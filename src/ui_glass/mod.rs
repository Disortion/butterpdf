//! The classic interface's chrome, re-drawn as liquid glass.
//!
//! Every module here is the classic one from `crate::ui` — same layout,
//! same measurements, same controls — with its chrome surfaces painted by
//! [`butterglass`] instead of opaque fills. The engine modules (viewer,
//! whiteboard surface, gestures, ink, search) are shared outright; only
//! the chrome is mirrored here.

pub mod filepicker;
pub mod inkbar;
pub mod lens;
pub mod osk;
pub mod settings;
pub mod sidebar;
pub mod tabs;
pub mod toolbar;
pub mod toolpill;

use crate::ui::theme::Theme;
use butterglass::GlassStyle;

/// The glass material the pill, ledges and cards are made of: Apple's
/// "regular" glass, tinted the way the app's theme reads (a dark lift
/// for dark modes so the chrome still reads as chrome, not as holes).
pub fn chrome(theme: &Theme) -> GlassStyle {
    if theme.mode.is_dark() {
        GlassStyle::dark()
    } else {
        GlassStyle::regular()
    }
}

/// The sheet material for large surfaces (find panel, settings sheet):
/// plain frosted glass, theme-aware.
pub fn sheet(theme: &Theme) -> GlassStyle {
    if theme.mode.is_dark() {
        GlassStyle::panel_dark()
    } else {
        GlassStyle::panel()
    }
}

/// Linear progress 0..=1 of an appearance that began when the surface was
/// first drawn after not being drawn: `duration` seconds long. Call it every
/// frame the surface is up; it starts over whenever the surface was not
/// drawn the frame before. Always 1 under Reduce Motion.
pub fn opening(ctx: &egui::Context, name: &str, duration: f32) -> f32 {
    let key = egui::Id::unique("glass-opening").with(name);
    let now = ctx.input(|i| i.time);
    let pass = ctx.cumulative_pass_nr();
    let (start, last) = ctx
        .data(|d| d.get_temp::<(f64, u64)>(key))
        .unwrap_or((now, 0));
    let start = if pass > last + 1 { now } else { start };
    ctx.data_mut(|d| d.insert_temp(key, (start, pass)));
    if butterglass::accessibility(ctx).reduce_motion {
        return 1.0;
    }
    let t = ((now - start) / f64::from(duration.max(0.01))) as f32;
    if t < 1.0 {
        ctx.request_repaint();
    }
    t.clamp(0.0, 1.0)
}

/// Ease-out cubic.
pub fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Ease-out with a small overshoot, the springy landing of a morph.
pub fn ease_out_back(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0) - 1.0;
    const C1: f32 = 1.2;
    const C3: f32 = C1 + 1.0;
    1.0 + C3 * t * t * t + C1 * t * t
}

/// How far a surface that has just opened has materialized, 0..=1. Glass
/// does not fade in: it appears by gaining its lensing (feed this to
/// [`GlassStyle::with_appear`]). See [`opening`] for when it restarts.
pub fn materialize(ctx: &egui::Context, name: &str) -> f32 {
    ease_out(opening(ctx, name, 0.34))
}

/// 0..=1 for a surface that comes and goes: it runs up while `open` and back
/// down afterwards, from wherever it was. Call it every frame the surface
/// could be showing and keep drawing while it is above 0. Under Reduce
/// Motion it is simply 0 or 1.
pub fn presence(ctx: &egui::Context, name: &str, open: bool, duration: f32) -> f32 {
    let key = egui::Id::unique("glass-presence").with(name);
    let now = ctx.input(|i| i.time);
    let pass = ctx.cumulative_pass_nr();
    let full = f64::from(duration.max(0.01));
    let value = |up: bool, since: f64, from: f32| {
        let k = (((now - since) / full) as f32).clamp(0.0, 1.0);
        from + (f32::from(up) - from) * k
    };
    let (since, from) = match ctx.data(|d| d.get_temp::<(bool, f64, f32, u64)>(key)) {
        Some((was, since, from, last)) if was == open && pass <= last + 1 => (since, from),
        Some((was, since, from, _)) if was != open => (now, value(was, since, from)),
        _ => (now, 0.0),
    };
    ctx.data_mut(|d| d.insert_temp(key, (open, since, from, pass)));
    if butterglass::accessibility(ctx).reduce_motion {
        return f32::from(open);
    }
    let v = value(open, since, from);
    if (open && v < 1.0) || (!open && v > 0.0) {
        ctx.request_repaint();
    }
    v
}

/// The popup motion: the whole layer, glass and contents together, springs
/// out from `anchor` as `t` goes 0 to 1 and sinks back into it. Call it
/// every frame before the area with that order and id is shown.
pub fn pop(
    ctx: &egui::Context,
    order: egui::Order,
    id: egui::Id,
    anchor: egui::Pos2,
    t: f32,
    from_scale: f32,
) {
    let s = from_scale + (1.0 - from_scale) * ease_out_back(t);
    ctx.set_transform_layer(
        egui::LayerId::new(order, id),
        egui::emath::TSTransform::new(anchor.to_vec2() * (1.0 - s), s),
    );
}

/// A screen change (another tab, the whiteboard, the start page) dissolves
/// in: a veil of the page colour over the canvas that fades out.
pub fn transition(ctx: &egui::Context, canvas: egui::Rect, screen: u64, color: egui::Color32) {
    let key = egui::Id::unique("glass-transition");
    let now = ctx.input(|i| i.time);
    let (shown, since) = ctx
        .data(|d| d.get_temp::<(u64, f64)>(key))
        .unwrap_or((screen, f64::NEG_INFINITY));
    let since = if shown == screen { since } else { now };
    ctx.data_mut(|d| d.insert_temp(key, (screen, since)));
    let k = ((now - since) / 0.28) as f32;
    if k >= 1.0 || butterglass::accessibility(ctx).reduce_motion {
        return;
    }
    ctx.request_repaint();
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("glass-transition-veil"),
    ))
    .rect_filled(canvas, 0, color.gamma_multiply(1.0 - ease_out(k)));
}

/// The scroll-edge effect: content that scrolls under floating controls
/// dissolves into the page colour at the top edge instead of being cut off
/// by them, which keeps the glass legible without a hard bar. `height` runs
/// from the top of `canvas`.
pub fn scroll_edge(ctx: &egui::Context, canvas: egui::Rect, height: f32, color: egui::Color32) {
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::unique("glass-scroll-edge"),
    ));
    // Eased ramp: strong under the controls, long soft tail.
    const STOPS: [(f32, f32); 4] = [(0.0, 0.80), (0.45, 0.50), (0.8, 0.14), (1.0, 0.0)];
    let mut mesh = egui::epaint::Mesh::default();
    for (at, alpha) in STOPS {
        let y = canvas.top() + height * at;
        let c = color.gamma_multiply(alpha);
        mesh.colored_vertex(egui::pos2(canvas.left(), y), c);
        mesh.colored_vertex(egui::pos2(canvas.right(), y), c);
    }
    for row in 0..(STOPS.len() as u32 - 1) {
        let i = row * 2;
        mesh.add_triangle(i, i + 1, i + 3);
        mesh.add_triangle(i, i + 3, i + 2);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// A smoke-test line, logged once per distinct value. The Android driver
/// taps what these lines name; a picker redrawing at 60 fps would
/// otherwise flood logcat (twice over: once for the off-screen pass).
pub fn log_once(line: String) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if !seen
        .lock()
        .expect("glass rect log lock poisoned")
        .insert(line.clone())
    {
        return;
    }
    log::info!("{line}");
}

/// A `glass rect` line for the smoke test, deduplicated per distinct value.
pub fn log_rect(what: &str, rect: egui::Rect, suffix: &str) {
    log_once(format!(
        "glass rect {what} {:.0},{:.0},{:.0},{:.0}{suffix}",
        rect.left(),
        rect.top(),
        rect.width(),
        rect.height()
    ));
}
