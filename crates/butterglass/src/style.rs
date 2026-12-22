use egui::{Color32, Vec2};

/// System accessibility settings that modify the material (Apple: Reduced
/// Transparency, Increased Contrast, Reduced Motion). Set them once with
/// [`crate::set_accessibility`]; every glass surface picks them up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Accessibility {
    /// Frostier glass that hides more of what is behind it.
    pub reduce_transparency: bool,
    /// Predominantly black or white glass with a contrasting border.
    pub increase_contrast: bool,
    /// Less intense effects and no elastic properties (no touch glow).
    pub reduce_motion: bool,
}

/// Visual parameters of a glass surface. All lengths are in logical points.
///
/// The values are for a *small* control (a pill, a button). Surfaces that
/// are [`size_adaptive`](Self::size_adaptive) get thicker as they grow:
/// deeper shadow, stronger lensing, softer scatter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GlassStyle {
    /// Corner radius. Use [`f32::INFINITY`] for a capsule.
    pub corner_radius: f32,
    /// Continuous-corner smoothing, 0 = circular arc, 1 = fully smoothed.
    /// 0.6 matches the look of iOS continuous corners.
    pub corner_smoothing: f32,
    /// Backdrop blur radius.
    pub blur: f32,
    /// Maximum displacement of the backdrop at the edge (lens effect).
    pub refraction: f32,
    /// Width of the rim band that bends the backdrop, measured inwards from
    /// the edge. 0 = automatic: about half the corner radius, 8 to 20 points,
    /// under a third of the short side.
    pub edge_width: f32,
    /// How much the glass magnifies what is behind it, as a fraction (0.03
    /// = 3% closer). A thicker lens (held, lifted) magnifies more.
    pub magnify: f32,
    /// Chromatic dispersion inside the lens zone, 0..=1.
    pub chromatic: f32,
    /// Tint mixed over the backdrop; alpha is the mix amount.
    pub tint: Color32,
    /// Backdrop brightness multiplier.
    pub brightness: f32,
    /// Backdrop saturation multiplier.
    pub saturation: f32,
    /// Rim strength, 0..=1: how bright the uneven rim ring is (bright at the
    /// upper-left, faint on the sides, bright again at the lower-right).
    pub specular: f32,
    /// Sheen over the top third of the glass, 0..=1.
    pub sheen: f32,
    /// Inner border strength, 0..=1.
    pub border: f32,
    /// Drop shadow strength, 0..=1. The shadow adapts to what is behind it.
    pub shadow: f32,
    /// Drop shadow blur radius.
    pub shadow_radius: f32,
    /// How far the shadow is pushed down.
    pub shadow_offset: f32,
    /// How far the shadow shape grows beyond the glass before it is blurred.
    pub shadow_spread: f32,
    /// The Clear variant's dimming layer, 0..=1 (1 = the 35% black layer
    /// Apple recommends over bright content).
    pub dim: f32,
    /// 0..=1: how far the glass has materialized. Glass appears by gaining
    /// its lensing rather than by fading; animate this from 0 to 1.
    pub appear: f32,
    /// Surface light only (rim, sheen, a faint tint): no backdrop, so what
    /// was painted before stays visible underneath. For a lens laid *over*
    /// a label or icon.
    pub overlay: bool,
    /// Light-on-dark scheme: labels on it are light, hover fills are white.
    pub dark_scheme: bool,
    /// Whether the material gets thicker with size ([`Self::for_size`]).
    pub size_adaptive: bool,
}

impl Default for GlassStyle {
    fn default() -> Self {
        Self::regular()
    }
}

impl GlassStyle {
    /// Apple's *Regular* variant, light scheme: the versatile one. It blurs
    /// and lifts the content behind it so anything can sit on top, lenses
    /// the edge, catches a rim light and grounds itself with a shadow that
    /// is stronger over busy content.
    pub const fn regular() -> Self {
        Self {
            corner_radius: 22.0,
            corner_smoothing: 0.6,
            // Blur happens after the bend, so the bend shows in the soft
            // picture's shapes and colour edges.
            blur: 2.5,
            refraction: 14.0,
            edge_width: 0.0,
            magnify: 0.0,
            chromatic: 0.06,
            // The tint while the glass is bending (a lighter one than a
            // flat frosted pane needs, so the bend reads).
            tint: Color32::from_rgba_unmultiplied_const(252, 252, 254, 68),
            brightness: 1.0,
            saturation: 1.7,
            specular: 1.0,
            sheen: 0.22,
            border: 0.35,
            shadow: 0.10,
            shadow_radius: 26.0,
            shadow_offset: 8.0,
            shadow_spread: 0.0,
            dim: 0.0,
            appear: 1.0,
            overlay: false,
            dark_scheme: false,
            size_adaptive: true,
        }
    }

    /// *Regular*, dark scheme: dimmed content with a faint white lift, so
    /// chrome still reads as chrome on a dark page, not as a hole in it.
    pub const fn regular_dark() -> Self {
        // Authored for the dark scheme, not the light one at another
        // opacity: a dark tint, a faint white rim, half the sheen, a deep
        // shadow.
        Self {
            tint: Color32::from_rgba_unmultiplied_const(30, 30, 34, 92),
            specular: 0.26,
            sheen: 0.15,
            shadow: 0.5,
            shadow_radius: 34.0,
            shadow_offset: 10.0,
            dark_scheme: true,
            ..Self::regular()
        }
    }

    /// Apple's *Clear* variant: permanently more transparent, no frost, for
    /// controls over media-rich content. Give it [`Self::with_dim`] over
    /// bright content or its labels lose legibility. Never mix it with
    /// *Regular* in one interface.
    pub const fn clear() -> Self {
        Self {
            blur: 0.5,
            refraction: 14.0,
            chromatic: 0.06,
            tint: Color32::from_rgba_unmultiplied_const(255, 255, 255, 20),
            sheen: 0.18,
            ..Self::regular()
        }
    }

    /// *Regular* for large surfaces with a lot of text on them (sidebars,
    /// sheets, menus): more frost for legibility, a gentle lens at the
    /// edge, a deeper, softer shadow. Thickness is already built in, so it
    /// is not size-adaptive.
    pub const fn panel() -> Self {
        // Glass that carries words keeps the full tint so its labels hold
        // their contrast over bright content.
        Self {
            corner_radius: 28.0,
            blur: 12.0,
            refraction: 12.0,
            chromatic: 0.04,
            tint: Color32::from_rgba_unmultiplied_const(252, 252, 254, 158),
            saturation: 1.4,
            specular: 0.8,
            sheen: 0.22,
            shadow: 0.12,
            shadow_radius: 30.0,
            shadow_offset: 10.0,
            size_adaptive: false,
            ..Self::regular()
        }
    }

    /// [`Self::panel`], dark scheme.
    pub const fn panel_dark() -> Self {
        Self {
            tint: Color32::from_rgba_unmultiplied_const(38, 38, 43, 162),
            specular: 0.22,
            sheen: 0.12,
            shadow: 0.55,
            dark_scheme: true,
            ..Self::panel()
        }
    }

    /// Alias of [`Self::regular_dark`].
    pub const fn dark() -> Self {
        Self::regular_dark()
    }

    /// Sets the corner radius in logical points; infinity requests a capsule.
    pub const fn with_corner_radius(mut self, radius: f32) -> Self {
        self.corner_radius = radius;
        self
    }

    /// Rounds the ends to half the surface's shorter dimension.
    pub const fn capsule(self) -> Self {
        self.with_corner_radius(f32::INFINITY)
    }

    /// Sets the overlay colour; alpha controls how much tint is mixed in.
    /// Tint only the one primary action of a screen.
    pub const fn with_tint(mut self, tint: Color32) -> Self {
        self.tint = tint;
        self
    }

    /// Sets the Clear variant's dimming layer, 0..=1.
    pub const fn with_dim(mut self, dim: f32) -> Self {
        self.dim = dim;
        self
    }

    /// Sets how far the glass has materialized, 0..=1.
    pub const fn with_appear(mut self, appear: f32) -> Self {
        self.appear = appear;
        self
    }

    /// True when labels on this glass must be light.
    pub fn is_dark(&self) -> bool {
        let [r, g, b, a] = self.tint.to_array();
        self.dark_scheme
            || (a >= 60
                && (0.2126 * r as f32 + 0.7152 * g as f32 + 0.0722 * b as f32) < 0.5 * a as f32)
    }

    /// The material at a given size. Small glass stays light; as it grows
    /// it simulates a thicker slab: deeper, richer shadow, more pronounced
    /// lensing and refraction, a softer scattering of light.
    pub fn for_size(mut self, size: Vec2) -> Self {
        if !self.size_adaptive {
            return self;
        }
        let t = ((size.x.min(size.y) - 56.0) / (360.0 - 56.0)).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        self.refraction *= 1.0 + 0.5 * t;
        self.edge_width *= 1.0 + 0.8 * t;
        self.sheen *= 1.0 + 0.2 * t;
        self.blur *= 1.0 + 0.6 * t;
        self.shadow *= 1.0 + 0.6 * t;
        self.shadow_radius *= 1.0 + 0.8 * t;
        self.shadow_offset *= 1.0 + t;
        self
    }

    /// The same material on a surface drawn `s` times larger (a layer scaled
    /// up while it is held): every length grows with it.
    pub fn scaled(mut self, s: f32) -> Self {
        if (s - 1.0).abs() < 1e-4 {
            return self;
        }
        self.corner_radius *= s;
        self.blur *= s;
        self.refraction *= s;
        self.edge_width *= s;
        self.shadow_radius *= s;
        self.shadow_offset *= s;
        self.shadow_spread *= s;
        self
    }

    /// The material under the system accessibility settings: Reduced
    /// Transparency makes it frostier, Increased Contrast makes it
    /// predominantly black or white with a contrasting border, Reduced
    /// Motion drops the materialize animation.
    pub fn with_accessibility(mut self, a: Accessibility) -> Self {
        let (r, g, b): (u8, u8, u8) = if self.dark_scheme {
            (32, 32, 36)
        } else {
            (252, 252, 254)
        };
        if a.reduce_transparency {
            // Bending is part of the transparency: off, along with the
            // see-through. The glass becomes a near-solid pane (about 92%).
            self.blur = self.blur.max(40.0);
            self.refraction = 0.0;
            self.magnify = 0.0;
            self.chromatic = 0.0;
            self.saturation = 1.0;
            self.tint = Color32::from_rgba_unmultiplied(r, g, b, 235);
        }
        if a.increase_contrast {
            self.refraction = 0.0;
            self.magnify = 0.0;
            self.chromatic = 0.0;
            self.specular = 0.0;
            self.sheen = 0.0;
            self.saturation = 1.0;
            self.border = 1.0;
            self.tint = Color32::from_rgba_unmultiplied(r, g, b, 242);
        }
        if a.reduce_motion {
            // The bend is never animated.
            self.appear = 1.0;
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bigger_glass_is_thicker() {
        let small = GlassStyle::regular().for_size(Vec2::splat(44.0));
        let big = GlassStyle::regular().for_size(Vec2::splat(400.0));
        assert_eq!(small, GlassStyle::regular());
        assert!(big.refraction > small.refraction);
        assert!(big.shadow_radius > small.shadow_radius);
        assert!(big.blur > small.blur);
    }

    #[test]
    fn panels_keep_their_own_thickness() {
        let p = GlassStyle::panel();
        assert_eq!(p.for_size(Vec2::splat(400.0)), p);
    }

    #[test]
    fn increased_contrast_is_nearly_opaque_with_a_border() {
        let s = GlassStyle::regular().with_accessibility(Accessibility {
            increase_contrast: true,
            ..Default::default()
        });
        assert!(s.tint.a() > 200);
        assert_eq!(s.border, 1.0);
        assert_eq!(s.refraction, 0.0);
    }

    #[test]
    fn dark_scheme_wants_light_labels() {
        assert!(GlassStyle::regular_dark().is_dark());
        assert!(!GlassStyle::regular().is_dark());
    }
}
