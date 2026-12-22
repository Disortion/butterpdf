//! A small touch-friendly colour picker: a saturation and brightness square,
//! a hue bar and a preview. It opens from a rainbow chip beside the preset
//! swatches (the ink bar, on documents and whiteboards, and the board-colour
//! row) and floats above the ledges until "Done".

use egui::{
    pos2, vec2, Align2, Color32, FontId, Id, Mesh, Order, Rect, Sense, Shape, Stroke, StrokeKind,
    Ui,
};

use crate::ui::font as uifont;
use crate::ui::theme::{Theme, TOUCH_TARGET};

const WIDTH: f32 = 248.0;
const SQUARE: f32 = 164.0;
const BAR: f32 = 30.0;

fn open_id(key: &str) -> Id {
    Id::unique("color-picker").with(key)
}

pub fn is_open(ctx: &egui::Context, key: &str) -> bool {
    ctx.data(|d| d.get_temp::<bool>(open_id(key)))
        .unwrap_or(false)
}

pub fn set_open(ctx: &egui::Context, key: &str, open: bool) {
    ctx.data_mut(|d| d.insert_temp(open_id(key), open));
}

/// `h`, `s`, `v` all 0..=1.
pub fn hsv_to_rgb(h: f32, s: f32, v: f32) -> Color32 {
    let h6 = h.rem_euclid(1.0) * 6.0;
    let f = h6 - h6.floor();
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match h6 as u32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgb(byte(r), byte(g), byte(b))
}

pub fn rgb_to_hsv(c: Color32) -> (f32, f32, f32) {
    let r = f32::from(c.r()) / 255.0;
    let g = f32::from(c.g()) / 255.0;
    let b = f32::from(c.b()) / 255.0;
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let h = if d <= f32::EPSILON {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

/// The rainbow chip that opens the picker; `custom` marks that the colour in
/// use is not one of the presets.
pub fn chip(ui: &mut Ui, theme: &Theme, key: &str, current: Color32, custom: bool) {
    let side = TOUCH_TARGET * 0.8;
    let (rect, resp) = ui.allocate_exact_size(vec2(side, side), Sense::click());
    let open = is_open(ui.ctx(), key);
    #[cfg(feature = "glass")]
    crate::ui_glass::lens::highlight(
        ui,
        &resp,
        rect.shrink(1.0),
        side / 2.0,
        theme,
        (open || custom).then(|| crate::ui_glass::lens::selected(theme)),
    );
    let p = ui.painter();
    #[cfg(not(feature = "glass"))]
    if open || custom {
        p.circle_stroke(rect.center(), 15.0, Stroke::new(2.5, theme.accent));
    }
    const DOTS: usize = 10;
    for i in 0..DOTS {
        let a = i as f32 / DOTS as f32;
        let at = a * std::f32::consts::TAU;
        p.circle_filled(
            rect.center() + 9.0 * vec2(at.cos(), at.sin()),
            2.9,
            hsv_to_rgb(a, 0.85, 0.95),
        );
    }
    let core = if custom {
        current
    } else {
        theme.bar_text_muted
    };
    p.circle_filled(rect.center(), 4.5, core);
    if resp.on_hover_text("Any colour").clicked() {
        set_open(ui.ctx(), key, !open);
    }
}

/// A grid of `cols` by `rows` cells whose corners are coloured by `color`.
fn gradient(rect: Rect, cols: u32, rows: u32, color: impl Fn(f32, f32) -> Color32) -> Shape {
    let mut mesh = Mesh::default();
    for j in 0..=rows {
        for i in 0..=cols {
            let (u, v) = (i as f32 / cols as f32, j as f32 / rows as f32);
            mesh.colored_vertex(
                pos2(
                    rect.left() + u * rect.width(),
                    rect.top() + v * rect.height(),
                ),
                color(u, v),
            );
        }
    }
    let stride = cols + 1;
    for j in 0..rows {
        for i in 0..cols {
            let a = j * stride + i;
            mesh.add_triangle(a, a + 1, a + stride + 1);
            mesh.add_triangle(a, a + stride + 1, a + stride);
        }
    }
    Shape::mesh(mesh)
}

/// The sheet the picker sits on: glass in the glass interface.
fn shell(ui: &mut Ui, theme: &Theme, add: impl FnOnce(&mut Ui)) {
    #[cfg(feature = "glass")]
    {
        butterglass::Glass::new(crate::ui_glass::sheet(theme).with_corner_radius(22.0))
            .inner_margin(egui::Margin::same(14))
            .show(ui, add);
    }
    #[cfg(not(feature = "glass"))]
    {
        egui::Frame::new()
            .fill(theme.bar_bg)
            .stroke(Stroke::new(1.0, theme.hairline))
            .corner_radius(22)
            .inner_margin(egui::Margin::same(14))
            .shadow(Theme::panel_shadow())
            .show(ui, add);
    }
}

/// Draws the picker if it is open. Returns the colour when the user changed
/// it, and the picker's screen rect (so a touch on it never draws ink).
pub fn show(
    ctx: &egui::Context,
    theme: &Theme,
    key: &str,
    current: Color32,
    canvas: Rect,
) -> (Option<Color32>, Option<Rect>) {
    let open = is_open(ctx, key);
    #[cfg(feature = "glass")]
    let t = crate::ui_glass::presence(ctx, &format!("picker-{key}"), open, 0.28);
    #[cfg(not(feature = "glass"))]
    let t = f32::from(open);
    if t <= 0.0 {
        return (None, None);
    }
    // Hue and saturation are kept beside the colour: black and grey have
    // none of their own, and the knobs must not jump while dragging.
    let memo = open_id(key).with("hsv");
    let (mut h, mut s, mut v) = match ctx.data(|d| d.get_temp::<(f32, f32, f32, Color32)>(memo)) {
        Some((h, s, v, made)) if made == current => (h, s, v),
        _ => rgb_to_hsv(current),
    };
    let mut changed = false;
    let mut done = false;
    let anchor = pos2(canvas.center().x, canvas.bottom() - 92.0);
    let area_id = open_id(key).with("area");
    #[cfg(feature = "glass")]
    crate::ui_glass::pop(ctx, Order::Foreground, area_id, anchor, t, 0.7);
    let area = egui::Area::new(area_id)
        .order(Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(anchor)
        .constrain(true)
        .interactable(open)
        .show(ctx, |ui| {
            ui.set_opacity(t);
            shell(ui, theme, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = 12.0;

                let (sq, resp) =
                    ui.allocate_exact_size(vec2(WIDTH, SQUARE), Sense::click_and_drag());
                if let Some(at) = resp.interact_pointer_pos() {
                    s = ((at.x - sq.left()) / sq.width()).clamp(0.0, 1.0);
                    v = 1.0 - ((at.y - sq.top()) / sq.height()).clamp(0.0, 1.0);
                    changed = true;
                }
                let p = ui.painter();
                p.add(gradient(sq, 16, 12, |x, y| hsv_to_rgb(h, x, 1.0 - y)));
                let knob = pos2(
                    sq.left() + s * sq.width(),
                    sq.top() + (1.0 - v) * sq.height(),
                );
                p.circle_filled(knob, 9.0, hsv_to_rgb(h, s, v));
                p.circle_stroke(knob, 9.0, Stroke::new(2.5, Color32::WHITE));
                p.circle_stroke(knob, 11.0, Stroke::new(1.0, Color32::from_black_alpha(90)));

                let (bar, resp) = ui.allocate_exact_size(vec2(WIDTH, BAR), Sense::click_and_drag());
                if let Some(at) = resp.interact_pointer_pos() {
                    h = ((at.x - bar.left()) / bar.width()).clamp(0.0, 0.999);
                    changed = true;
                }
                let p = ui.painter();
                let track = bar.shrink2(vec2(0.0, 6.0));
                p.add(gradient(track, 36, 1, |x, _| hsv_to_rgb(x, 0.9, 0.95)));
                let knob = pos2(bar.left() + h * bar.width(), bar.center().y);
                p.circle_filled(knob, 11.0, hsv_to_rgb(h, 0.9, 0.95));
                p.circle_stroke(knob, 11.0, Stroke::new(2.5, Color32::WHITE));
                p.circle_stroke(knob, 13.0, Stroke::new(1.0, Color32::from_black_alpha(90)));

                ui.horizontal(|ui| {
                    let (dot, _) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::hover());
                    ui.painter()
                        .circle_filled(dot.center(), 16.0, hsv_to_rgb(h, s, v));
                    ui.painter().circle_stroke(
                        dot.center(),
                        16.0,
                        Stroke::new(1.0, theme.hairline),
                    );
                    ui.add_space((ui.available_width() - 88.0).max(0.0));
                    let (btn, resp) = ui.allocate_exact_size(vec2(84.0, 36.0), Sense::click());
                    let p = ui.painter();
                    p.rect_filled(btn, 18.0, theme.accent);
                    p.rect_stroke(
                        btn,
                        18.0,
                        Stroke::new(1.0, Color32::from_white_alpha(110)),
                        StrokeKind::Inside,
                    );
                    p.text(
                        btn.center(),
                        Align2::CENTER_CENTER,
                        "Done",
                        FontId::new(15.0, uifont::semibold()),
                        theme.on_accent,
                    );
                    done = resp.clicked();
                });
            });
        });
    // Above the ink card, which shares its layer order.
    ctx.move_to_top(area.response.layer_id);
    let color = hsv_to_rgb(h, s, v);
    let kept = if changed { color } else { current };
    ctx.data_mut(|d| d.insert_temp(memo, (h, s, v, kept)));
    if done {
        set_open(ctx, key, false);
    }
    (changed.then_some(color), Some(area.response.rect))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hsv_round_trips_the_primaries_and_greys() {
        for c in [
            Color32::from_rgb(255, 0, 0),
            Color32::from_rgb(0, 255, 0),
            Color32::from_rgb(0, 0, 255),
            Color32::from_rgb(128, 128, 128),
            Color32::BLACK,
            Color32::WHITE,
        ] {
            let (h, s, v) = rgb_to_hsv(c);
            assert_eq!(hsv_to_rgb(h, s, v), c);
        }
    }
}
