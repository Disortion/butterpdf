//! How a control answers a touch in the glass interface: with glass.
//!
//! A button on a Liquid Glass bar has no fill of its own and no hover
//! colour. When a finger (or a pointer) is on it, a small piece of real
//! glass materializes under it: it lenses and catches a rim light like the
//! bar does, swells a little and lights up from within where it is touched.
//! A selected control keeps that glass, tinted. That is the toolkit's own
//! hover and press (`butterglass` flexes and illuminates touched glass), so
//! nothing here draws a flat highlight.

use butterglass::GlassStyle;
use egui::{Color32, Rect, Response, Sense, Ui, Vec2};

use crate::ui::icons::{self, Icon};
use crate::ui::theme::Theme;

/// The glass that lifts under a touch.
pub fn lozenge_style(theme: &Theme, tint: Option<Color32>) -> GlassStyle {
    let dark = theme.mode.is_dark();
    let base = if dark {
        GlassStyle::regular_dark()
    } else {
        GlassStyle::regular()
    };
    let tint = tint.unwrap_or_else(|| resting(theme));
    GlassStyle {
        blur: 4.0,
        refraction: 12.0,
        edge_width: 9.0,
        chromatic: 0.3,
        tint,
        brightness: if dark { 1.25 } else { 1.08 },
        specular: 0.95,
        border: 0.55,
        shadow: 0.14,
        shadow_radius: 10.0,
        shadow_offset: 2.5,
        size_adaptive: false,
        ..base
    }
}

/// The plain glass tint of a control that keeps its glass at rest.
pub fn resting(theme: &Theme) -> Color32 {
    if theme.mode.is_dark() {
        Color32::from_white_alpha(34)
    } else {
        Color32::from_white_alpha(70)
    }
}

/// The tint of a primary action: the accent, nearly solid.
pub fn prominent(theme: &Theme) -> Color32 {
    let [r, g, b, _] = theme.accent.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, 205)
}

/// `color` as glass tint: nearly solid, for a control that wears a colour
/// (the pen button in the ink colour).
pub fn tinted(color: Color32) -> Color32 {
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, 215)
}

/// An accent wash for a selected control: the accent as glass tint.
pub fn selected(theme: &Theme) -> Color32 {
    let [r, g, b, _] = theme.accent.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, 84)
}

/// Paints the glass response of the control `resp` over `rect`: nothing
/// when idle, a faint glass under a hovering pointer, a lifted glass while
/// pressed, and a tinted glass while `lit` is set (a selected control).
/// Call it before drawing the control's label or icon, so they sit on top.
pub fn highlight(
    ui: &Ui,
    resp: &Response,
    rect: Rect,
    radius: f32,
    theme: &Theme,
    lit: Option<Color32>,
) {
    let down = resp.is_pointer_button_down_on();
    let target = if lit.is_some() || down {
        1.0
    } else if resp.hovered() {
        0.55
    } else {
        0.0
    };
    let ctx = ui.ctx();
    let appear = ctx.animate_value_with_time(resp.id.with("lens"), target, 0.16);
    let lift = ctx.animate_value_with_time(resp.id.with("lens-lift"), f32::from(down), 0.12);
    if appear <= 0.01 {
        return;
    }
    let grown = Rect::from_center_size(rect.center(), rect.size() * (1.0 + 0.14 * lift));
    let style = lozenge_style(theme, lit)
        .with_corner_radius(radius * (1.0 + 0.14 * lift))
        .with_appear(appear);
    butterglass::paint_glass(ui, grown, &style);
}

/// A round icon button for glass bars: no fill, glass under a touch.
/// `lit` keeps a tinted glass under it (open menu, active mode).
pub fn icon_button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    color: Color32,
    size: f32,
    enabled: bool,
    lit: Option<Color32>,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    if ui.is_rect_visible(rect) {
        if enabled {
            highlight(ui, &resp, rect, size / 2.0, theme, lit);
        }
        let c = if enabled {
            color
        } else {
            color.gamma_multiply(0.35)
        };
        icons::paint(ui, icon, rect.center(), size * 0.5, c);
    }
    resp
}

/// Drop-in for the classic `icons::button`: the old `fill` says what the
/// control is. None: a bar button (glass under a touch). The accent: a
/// primary action (tinted glass). Anything else: a standalone control that
/// keeps its glass at rest.
pub fn button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    color: Color32,
    fill: Color32,
    size: f32,
    enabled: bool,
) -> Response {
    let lit = if fill.a() == 0 {
        None
    } else if fill == theme.accent {
        Some(prominent(theme))
    } else {
        Some(resting(theme))
    };
    icon_button(ui, theme, icon, color, size, enabled, lit)
}
