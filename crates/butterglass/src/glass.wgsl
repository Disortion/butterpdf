// Liquid Glass, one pass. One instance = one glass shape drawn as a
// full-viewport triangle; egui-wgpu sets the viewport to the callback rect.
// All coordinates are physical pixels (framebuffer space).
//
// The layers follow Apple's description of the material:
//   lensing      inside a rim band the glass shows content from further
//                INWARD, strongest at the outline (a thick lens edge), with a
//                very slight colour fringe
//   highlights   an uneven rim ring (bright upper-left, faint on the sides,
//                bright again lower-right) and a sheen over the top third
//   shadow       grounds the shape; stronger over busy content (text),
//                weaker over a plain light background
//   illumination the material glows from within where it is touched
//   materialize  glass appears by modulating its lensing, not by fading
//   variants     Clear gets its dimming layer; accessibility modes arrive
//                as plain style numbers (frost, contrast) from the CPU
// Everything is vec4s so the layout is the same on every backend.

struct Uniforms {
    rect: vec4<f32>,   // shape min.xy, max.xy
    bd: vec4<f32>,     // where the whole backdrop image sits on screen, min.xy max.xy
    tint: vec4<f32>,   // straight alpha
    fill: vec4<f32>,   // colour where a sample falls outside the backdrop rect
    shape: vec4<f32>,  // corner radius, corner exponent, lens width, refraction
    fx1: vec4<f32>,    // blur, chroma, brightness, saturation
    fx2: vec4<f32>,    // specular, border, shadow, shadow radius
    fx3: vec4<f32>,    // shadow offset, shadow spread, painter opacity, srgb out
    fx4: vec4<f32>,    // light dir x, y, max lod, backdrop scale
    glow: vec4<f32>,   // touch x, y, glow amount, appear (0 = not yet, 1 = there)
    extra: vec4<f32>,  // dim, glow radius, magnify, overlay
    fx5: vec4<f32>,    // sheen, rim strength, rim ring width px, 0
};

@group(0) @binding(0) var<uniform> u: Uniforms;
@group(0) @binding(1) var bd_tex: texture_2d<f32>;
@group(0) @binding(2) var bd_samp: sampler;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // Full-viewport triangle.
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Signed distance to a box with continuous (squircle-like) corners, negative
// inside. The corner is a p-norm "circle": exponent 2 is a plain arc, larger
// is squarer, and the caller widens the radius a little so the curve eases
// into the edge the way Apple's continuous corners do. Two pow() calls per
// pixel instead of a loop over a polyline.
fn sd_shape(pos: vec2<f32>, half: vec2<f32>, r: f32, n: f32) -> f32 {
    let q = abs(pos) - (half - vec2<f32>(r));
    let a = max(q, vec2<f32>(0.0));
    var outer: f32;
    if (n <= 2.001) {
        outer = length(a);
    } else {
        outer = pow(pow(a.x, n) + pow(a.y, n), 1.0 / n);
    }
    return outer + min(max(q.x, q.y), 0.0) - r;
}

// Smooth outward normal of the same shape (analytic, so the lens and the
// rim light have no seams).
fn shape_normal(pos: vec2<f32>, half: vec2<f32>, r: f32, n: f32) -> vec2<f32> {
    let q = abs(pos) - (half - vec2<f32>(r));
    var g: vec2<f32>;
    if (q.x > 0.0 && q.y > 0.0) {
        g = vec2<f32>(pow(q.x, n - 1.0), pow(q.y, n - 1.0));
    } else if (q.x > q.y) {
        g = vec2<f32>(1.0, 0.0);
    } else {
        g = vec2<f32>(0.0, 1.0);
    }
    g = g / max(length(g), 1e-6);
    let sgn = select(vec2<f32>(-1.0), vec2<f32>(1.0), pos >= vec2<f32>(0.0));
    return g * sgn;
}

// One backdrop tap at a screen position (px). Beyond the image it fades to the
// fill colour over the blur radius, so a blurred image edge stays smooth. A
// transparent fill means "nothing is outside" (the backdrop is the whole
// screen): clamp to the edge instead of fading.
fn tap(p: vec2<f32>, lod: f32) -> vec3<f32> {
    let bmin = u.bd.xy;
    let bmax = u.bd.zw;
    let uv = (p - bmin) / (bmax - bmin);
    let edge = min(min(p.x - bmin.x, bmax.x - p.x), min(p.y - bmin.y, bmax.y - p.y));
    let r = max(u.fx1.x * 0.5, 0.5);
    let inside = select(smoothstep(-r, r, edge), 1.0, u.fill.a < 0.001);
    return mix(u.fill.rgb, textureSampleLevel(bd_tex, bd_samp, uv, lod).rgb, inside);
}

// The frost: a centre tap and four diagonal taps on top of the (already
// smooth) mip level. Six taps read as a Gaussian without banding.
fn sample_backdrop(p: vec2<f32>, lod: f32) -> vec3<f32> {
    let s = max(u.fx1.x, 0.0) * 0.35;
    var sum = tap(p, lod) * 2.0;
    sum += tap(p + vec2<f32>(s, s), lod);
    sum += tap(p + vec2<f32>(-s, s), lod);
    sum += tap(p + vec2<f32>(s, -s), lod);
    sum += tap(p + vec2<f32>(-s, -s), lod);
    return sum / 6.0;
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let lo = c / 12.92;
    let hi = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(hi, lo, c <= vec3<f32>(0.04045));
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let p = frag.xy;
    let center = (u.rect.xy + u.rect.zw) * 0.5;
    let half = (u.rect.zw - u.rect.xy) * 0.5;
    let r = u.shape.x;
    let n = u.shape.y;
    let edge_w = max(u.shape.z, 1.0);
    let appear = clamp(u.glow.w, 0.0, 1.0);

    let d = sd_shape(p - center, half, r, n);
    let mask = 1.0 - smoothstep(-0.5, 0.5, d);

    // Glass appears by gaining its lensing; its body only needs to be
    // present a little earlier so it never looks like a fade.
    let body = smoothstep(0.0, 0.5, appear);

    // Shadow (outside the shape only): the shape pushed down and grown.
    var shadow = 0.0;
    if (u.fx2.z > 0.0) {
        let ds = sd_shape(p - center - vec2<f32>(0.0, u.fx3.x), half, r, n) - u.fx3.y;
        let sh_t = 1.0 - smoothstep(-u.fx2.w * 0.25, u.fx2.w, ds);
        shadow = u.fx2.z * sh_t * sh_t * (1.0 - mask);
        if (shadow > 0.0) {
            // The shadow knows what is behind it: it deepens over busy
            // content (text) and thins out over a plain light page. Busy =
            // how much a mid-blur differs from a wide blur at this spot.
            let l2 = luma(tap(p, min(2.0, u.fx4.z)));
            let l5 = luma(tap(p, min(5.0, u.fx4.z)));
            let busy = clamp(abs(l2 - l5) * 6.0, 0.0, 1.0);
            shadow = shadow * mix(0.45, 1.0, busy) * body;
        }
    }

    if (mask <= 0.0 && shadow <= 0.0) {
        discard;
    }

    // A lens laid over content: only the light on its surface.
    if (u.extra.w > 0.5) {
        let depth_o = max(-d, 0.0);
        let q_o = (p - u.rect.xy) / max(u.rect.zw - u.rect.xy, vec2<f32>(1.0));
        let s_o = clamp((q_o.x + q_o.y) * 0.5, 0.0, 1.0);
        let rim_o = select(mix(0.9, 0.16, s_o / 0.45), mix(0.16, 0.55, (s_o - 0.45) / 0.55), s_o > 0.45);
        let w_o = max(u.fx5.z, 1.0);
        let ring_o = 1.0 - smoothstep(w_o * 0.4, w_o * 1.1, abs(d + w_o * 0.5));
        let h_o = q_o.y;
        let sg = select(mix(1.0, 0.2, h_o / 0.34), mix(0.2, 0.0, (h_o - 0.34) / 0.28), h_o > 0.34);
        let sheen_o = clamp(u.fx5.x * select(sg, 0.0, h_o > 0.62), 0.0, 1.0);
        var a = u.tint.a;
        var c = u.tint.rgb * a;
        // the thick edge shades what is under it a little
        let shade = 0.12 * pow(clamp(1.0 - depth_o / edge_w, 0.0, 1.0), 3.0);
        c = c * (1.0 - shade);
        a = a + shade * (1.0 - a);
        let ra = clamp(rim_o * ring_o * u.fx5.y, 0.0, 1.0);
        c = c * (1.0 - ra) + vec3<f32>(ra);
        a = a + ra * (1.0 - a);
        c = c * (1.0 - sheen_o) + vec3<f32>(sheen_o);
        a = a + sheen_o * (1.0 - a);
        var straight = c / max(a, 1e-4);
        if (u.fx3.w > 0.5) {
            straight = srgb_to_linear(straight);
        }
        let m_o = mask * body;
        return vec4<f32>(straight * a * m_o, a * m_o) * u.fx3.z;
    }

    let nrm = shape_normal(p - center, half, r, n);
    let depth = max(-d, 0.0);

    // The bend. Inside the rim band (the "bezel") every pixel samples the
    // backdrop from further inward: 1 at the outline, 0 at the inner edge of
    // the band, a steep curve like the rim of a thick convex lens, so content
    // near the edge looks pulled outward and curved while the middle stays
    // clear.
    let t = clamp(1.0 - depth / edge_w, 0.0, 1.0);
    let lens = pow(t * t * (3.0 - 2.0 * t), 1.6) * appear;
    let disp = -nrm * u.shape.w * lens;
    // An optional slight zoom across the whole surface.
    let pm = center + (p - center) * (1.0 - u.extra.z);

    // Blur happens after the bend (the pyramid level and the diagonal taps).
    let lod = clamp(log2(max(u.fx1.x * u.fx4.w * 0.2, 1.0)), 0.0, u.fx4.z);
    var col: vec3<f32>;
    if (u.fx1.y > 0.001) {
        // Colour fringe: red is bent by the full amount, green and blue by
        // slightly less.
        let k = u.fx1.y;
        col = vec3<f32>(
            tap(pm + disp, lod).r,
            sample_backdrop(pm + disp * (1.0 - k), lod).g,
            tap(pm + disp * (1.0 - 2.0 * k), lod).b,
        );
    } else {
        col = sample_backdrop(pm + disp, lod);
    }

    // Vibrancy: saturation + brightness; the Clear variant's dimming layer
    // (35% at full strength); then the tint.
    col = mix(vec3<f32>(luma(col)), col, u.fx1.w) * u.fx1.z;
    col = col * (1.0 - u.extra.x * 0.35);
    col = mix(col, u.tint.rgb, u.tint.a);

    // The rim: a thin ring just inside the outline whose brightness runs
    // along a 135 degree gradient: 0.9 at the upper-left, 0.16 along the
    // sides (at 45%), 0.55 at the lower-right. A uniform white border reads
    // as a sticker; this uneven one reads as a bevel catching light.
    let q = (p - u.rect.xy) / max(u.rect.zw - u.rect.xy, vec2<f32>(1.0));
    let s = clamp((q.x + q.y) * 0.5, 0.0, 1.0);
    let rim_a = select(mix(0.9, 0.16, s / 0.45), mix(0.16, 0.55, (s - 0.45) / 0.55), s > 0.45);
    let ring_w = max(u.fx5.z, 1.0);
    let ring = 1.0 - smoothstep(ring_w * 0.4, ring_w * 1.1, abs(d + ring_w * 0.5));
    col = mix(col, vec3<f32>(1.0), clamp(rim_a * ring * u.fx5.y, 0.0, 1.0));

    // The sheen: white over the top of the glass, 100% of its strength at
    // the top, 20% at a third of the height, gone by 62%.
    let h = clamp((p.y - u.rect.y) / max(u.rect.w - u.rect.y, 1.0), 0.0, 1.0);
    let sheen_g = select(mix(1.0, 0.2, h / 0.34), mix(0.2, 0.0, (h - 0.34) / 0.28), h > 0.34);
    let sheen_f = select(sheen_g, 0.0, h > 0.62);
    col = mix(col, vec3<f32>(1.0), clamp(u.fx5.x * sheen_f, 0.0, 1.0));

    // A faint dark contour at the very edge (a hard one under Increase
    // Contrast) reads as the plate's thickness.
    col *= 1.0 - (0.3 * u.fx2.y + 0.5 * max(u.fx2.y - 0.6, 0.0)) * pow(t, 8.0);

    // Illumination: where the glass is touched it lights up from within; the
    // glow starts under the finger and spreads through the element (and, with
    // a smaller amount, onto neighbours). It is a light, not a paint: it
    // lifts the material and gathers a little towards the rim.
    if (u.glow.z > 0.001) {
        let gr = max(u.extra.y, 1.0);
        let dist = length(p - u.glow.xy);
        let fall = exp(-(dist * dist) / (2.0 * gr * gr));
        let lit = u.glow.z * fall;
        col += vec3<f32>(1.0) * lit * (0.16 + 0.22 * t);
        col = mix(col, vec3<f32>(1.0), lit * 0.08);
    }

    col = clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
    if (u.fx3.w > 0.5) {
        col = srgb_to_linear(col);
    }

    // Premultiplied output: glass over shadow, faded like the rest of a
    // disabled or translucent UI.
    let m = mask * body;
    let alpha = m + shadow;
    // The shadow is a cool near-black, not neutral grey.
    let rgb = col * m + vec3<f32>(0.01, 0.03, 0.09) * shadow;
    return vec4<f32>(rgb, alpha) * u.fx3.z;
}
