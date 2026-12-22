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
use egui::{pos2, vec2, Color32, FontId, Rect, Response, Sense, Ui, Vec2};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::segmented::glide;
use crate::ui::theme::Theme;

/// The glass that lifts under a touch.
pub fn lozenge_style(theme: &Theme, tint: Option<Color32>) -> GlassStyle {
    let dark = theme.mode.is_dark();
    let base = if dark {
        GlassStyle::regular_dark()
    } else {
        GlassStyle::regular()
    };
    let selection = tint.is_some();
    let tint = tint.unwrap_or_else(|| resting(theme));
    GlassStyle {
        // A selection is a soft lozenge; a press is a clear drop of glass.
        blur: if selection { 8.0 } else { 2.0 },
        refraction: 11.0,
        edge_width: 0.0,
        chromatic: 0.06,
        tint,
        brightness: if dark { 1.15 } else { 1.04 },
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
    Color32::from_rgba_unmultiplied(r, g, b, 52)
}

/// How present (0..=1) and how lifted a control's glass is right now.
fn state(ui: &Ui, resp: &Response, lit: bool) -> (f32, f32) {
    let down = resp.is_pointer_button_down_on();
    let target = if lit || down {
        1.0
    } else if resp.hovered() {
        0.55
    } else {
        0.0
    };
    let ctx = ui.ctx();
    let appear = ctx.animate_value_with_time(resp.id.with("lens"), target, 0.16);
    let lift = ctx.animate_value_with_time(resp.id.with("lens-lift"), f32::from(down), 0.12);
    (appear, lift)
}

/// Paints the glass response of the control `resp` over `rect`: nothing
/// when idle, a faint glass under a hovering pointer, a lifted glass while
/// pressed, and a tinted glass while `lit` is set (a selected control).
/// Call it before drawing the control's label or icon, and [`cover_for`]
/// after, so they read as lying under the glass.
pub fn highlight(
    ui: &Ui,
    resp: &Response,
    rect: Rect,
    radius: f32,
    theme: &Theme,
    lit: Option<Color32>,
) {
    let (appear, lift) = state(ui, resp, lit.is_some());
    if appear <= 0.01 {
        return;
    }
    let grown = Rect::from_center_size(rect.center(), rect.size() * (1.0 + 0.14 * lift));
    let style = lozenge_style(theme, lit)
        .with_corner_radius(radius * (1.0 + 0.14 * lift))
        .with_appear(appear);
    butterglass::paint_glass(ui, grown, &style);
}

/// The light on the face of a lens: rim, sheen and a faint wash, with no
/// backdrop of its own, so whatever was drawn before shows through it.
pub fn cover(ui: &Ui, rect: Rect, radius: f32, theme: &Theme, appear: f32) {
    let dark = theme.mode.is_dark();
    let base = if dark {
        GlassStyle::regular_dark()
    } else {
        GlassStyle::regular()
    };
    let style = GlassStyle {
        overlay: true,
        tint: Color32::from_white_alpha(if dark { 10 } else { 18 }),
        specular: if dark { 0.45 } else { 1.0 },
        sheen: if dark { 0.2 } else { 0.4 },
        shadow: 0.0,
        size_adaptive: false,
        ..base
    }
    .with_corner_radius(radius)
    .with_appear(appear);
    butterglass::paint_glass(ui, rect, &style);
}

/// A rim of glass round a large card: the edge light without a sheen heavy
/// enough to wash out the words on it.
pub fn rim(ui: &Ui, rect: Rect, radius: f32, theme: &Theme) {
    let dark = theme.mode.is_dark();
    let style = GlassStyle {
        overlay: true,
        tint: Color32::TRANSPARENT,
        specular: if dark { 0.35 } else { 0.9 },
        sheen: if dark { 0.05 } else { 0.1 },
        shadow: 0.0,
        size_adaptive: false,
        ..GlassStyle::regular()
    }
    .with_corner_radius(radius);
    butterglass::paint_glass(ui, rect, &style);
}

/// [`cover`] for the control whose glass [`highlight`] painted.
pub fn cover_for(ui: &Ui, resp: &Response, rect: Rect, radius: f32, theme: &Theme, lit: bool) {
    let (appear, lift) = state(ui, resp, lit);
    if appear <= 0.01 {
        return;
    }
    let grown = Rect::from_center_size(rect.center(), rect.size() * (1.0 + 0.14 * lift));
    cover(ui, grown, radius * (1.0 + 0.14 * lift), theme, appear);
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
        // Pressed, the lens magnifies the icon lying under it.
        let lift = if enabled {
            state(ui, &resp, lit.is_some()).1
        } else {
            0.0
        };
        icons::paint(ui, icon, rect.center(), size * 0.5 * (1.0 + 0.18 * lift), c);
        if enabled {
            cover_for(ui, &resp, rect, size / 2.0, theme, lit.is_some());
        }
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

/// The quiet glass capsule a segmented pill sits in.
pub fn track_style(theme: &Theme) -> GlassStyle {
    let dark = theme.mode.is_dark();
    let base = if dark {
        GlassStyle::regular_dark()
    } else {
        GlassStyle::regular()
    };
    GlassStyle {
        tint: if dark {
            Color32::from_white_alpha(14)
        } else {
            Color32::from_white_alpha(36)
        },
        shadow: 0.05,
        shadow_radius: 8.0,
        shadow_offset: 2.0,
        size_adaptive: false,
        ..base
    }
    .capsule()
}

/// The thumb of a pill: a lens of glass over the chosen segment. While it is
/// held (`held` 0..=1, spring-eased by the caller or here) it lifts: it
/// grows past the track, magnifies and refracts harder, the way Apple's
/// controls rise under a finger. `tall` is how much taller than wide it
/// may grow (0 keeps it inside a strip that would clip it).
pub fn thumb(ui: &Ui, theme: &Theme, rect: Rect, held: f32, tall: f32) {
    ui.painter().add(thumb_shape(ui, theme, rect, held, tall));
}

/// Where a thumb held `held` (0..=1) is drawn.
pub fn lifted(rect: Rect, held: f32, tall: f32) -> Rect {
    let lift = super::ease_out_back(held).clamp(0.0, 1.15);
    Rect::from_center_size(
        rect.center(),
        rect.size() * vec2(1.0 + 0.16 * lift, 1.0 + tall * lift),
    )
}

/// [`thumb`] as a shape, for a paint slot reserved behind other widgets.
pub fn thumb_shape(ui: &Ui, theme: &Theme, rect: Rect, held: f32, tall: f32) -> egui::Shape {
    let grown = lifted(rect, held, tall);
    // The selection indicator: a lozenge of glass washed with the accent.
    let mut style = lozenge_style(theme, Some(selected(theme)));
    style.magnify = 0.02 + 0.06 * held;
    style.refraction *= 1.0 + 0.5 * held;
    style.shadow = 0.12 + 0.12 * held;
    butterglass::shape(ui, grown, &style.capsule())
}

/// Equal-width choices in a glass capsule. The thumb is a lens of glass:
/// press anywhere and it follows your finger (and lifts), let go and it
/// settles on the nearest choice. Returns the index chosen when it differs
/// from `selected`.
pub fn segmented(
    ui: &mut Ui,
    theme: &Theme,
    name: &str,
    labels: &[&str],
    selected: usize,
    size: Vec2,
) -> Option<usize> {
    let (track, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let inset = (size.y * 0.09).clamp(3.0, 4.0);
    let n = labels.len().max(1);
    let seg_w = (track.width() - 2.0 * inset) / n as f32;
    let last = (n - 1) as f32;
    let ctx = ui.ctx().clone();
    let held_t = resp.id.with("held-t");
    let down = resp.is_pointer_button_down_on();

    // Where on the track the finger is, in segments.
    if down {
        if let Some(pos) = resp.interact_pointer_pos() {
            let t = ((pos.x - track.left() - inset) / seg_w - 0.5).clamp(0.0, last);
            ctx.data_mut(|d| d.insert_temp(held_t, t));
        }
    }
    let mut chosen = None;
    if resp.drag_stopped() || resp.clicked() {
        let t = ctx
            .data(|d| d.get_temp::<f32>(held_t))
            .unwrap_or(selected as f32);
        let idx = (t.round().max(0.0) as usize).min(n - 1);
        if idx != selected {
            chosen = Some(idx);
        }
    }
    // The thumb chases the finger while held and the choice after it.
    let target = if down {
        ctx.data(|d| d.get_temp::<f32>(held_t))
            .unwrap_or(selected as f32)
    } else {
        chosen.map_or(selected as f32, |i| i as f32)
    };
    let t = glide(&ctx, name, target).clamp(-0.05, last + 0.05);
    let held = ctx.animate_value_with_time(resp.id.with("held"), f32::from(down), 0.14);

    if ui.is_rect_visible(track) {
        butterglass::paint_glass(ui, track, &track_style(theme));
        let thumb_rect = Rect::from_min_size(
            pos2(track.left() + inset + t * seg_w, track.top() + inset),
            vec2(seg_w, size.y - 2.0 * inset),
        );
        thumb(ui, theme, thumb_rect, held, 0.5);

        let font_size = (size.y * 0.33).clamp(13.0, 15.5);
        let shown = (t.round().max(0.0) as usize).min(n - 1);
        for (i, label) in labels.iter().enumerate() {
            let seg = Rect::from_min_size(
                pos2(track.left() + inset + i as f32 * seg_w, track.top()),
                vec2(seg_w, size.y),
            );
            let (font, color) = if i == shown {
                (FontId::new(font_size, uifont::semibold()), theme.accent)
            } else {
                (FontId::proportional(font_size), theme.bar_text_muted)
            };
            let galley = ui
                .painter()
                .layout_no_wrap((*label).to_owned(), font, color);
            let pos = seg.center() - galley.size() / 2.0;
            ui.painter().galley(pos, galley, color);
        }
        // The thumb's glass lies over the label.
        let over = lifted(thumb_rect, held, 0.5);
        cover(ui, over, over.height() / 2.0, theme, 1.0);
    }
    chosen
}
