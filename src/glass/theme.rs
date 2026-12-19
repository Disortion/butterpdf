//! Classic tokens on glass.
//!
//! The Liquid Glass interface is the classic one (same layout, same
//! controls, same behaviour) with its chrome re-drawn as glass. The
//! colour tokens still come from [`crate::ui::theme`] so both interfaces
//! read the same; this module converts those tokens to the glass
//! toolkit's types and pushes the theme into it (dark mode, accent,
//! tint), and carries the small helpers every glass module needs (rect
//! conversion between the egui-shaped ink model and the glass painter,
//! and the smoke-test's rect log).

use rust_glass::geometry::{Rect as GRect, Vec2 as GVec2};

#[allow(unused_imports)]
use rust_glass::geometry::{rect, vec2};
use rust_glass::paint::Painter;
use rust_glass::prelude::*;
use rust_glass::widgets::scroll::{scroll_offset, set_scroll_offset};

use crate::ui::theme::Theme;

/// An egui-shaped colour (the ink model's) as a glass colour.
pub fn gc(c: egui::Color32) -> Color {
    let [r, g, b, a] = c.to_array();
    Color::rgba(
        r as f32 / 255.0,
        g as f32 / 255.0,
        b as f32 / 255.0,
        a as f32 / 255.0,
    )
}

/// A glass point from the ink model's.
pub fn gv(p: egui::Pos2) -> GVec2 {
    vec2(p.x, p.y)
}

/// An ink-model point from a glass one.
pub fn ev(p: GVec2) -> egui::Pos2 {
    egui::pos2(p.x, p.y)
}

/// A glass rect from the ink model's.
pub fn gr(r: egui::Rect) -> GRect {
    rect_between(gv(r.min), gv(r.max))
}

/// A glass rect from two corners. (Glass rects build from a corner and a
/// size; the ink model's math is all corners.)
pub fn rect_between(a: GVec2, b: GVec2) -> GRect {
    GRect { min: a, max: b }
}

/// The ink model's rect from a glass one.
pub fn eg(r: GRect) -> egui::Rect {
    egui::Rect::from_min_max(ev(r.min), ev(r.max))
}

/// A filled circle (the glass painter has no circle primitive: a rounded
/// rect at half-size is one).
pub fn circle(p: &mut Painter, center: GVec2, radius: f32, color: Color) {
    p.fill(
        GRect::from_center_size(center, GVec2::splat(radius * 2.0)),
        Corner::Circular(radius),
        color,
    );
}

/// A stroked circle.
pub fn ring(p: &mut Painter, center: GVec2, radius: f32, width: f32, color: Color) {
    p.stroke(
        GRect::from_center_size(center, GVec2::splat(radius * 2.0)),
        Corner::Circular(radius),
        width,
        color,
    );
}

/// One stroked polyline, as the classic `paint_stroke` draws it: a line
/// per segment with round caps. Opaque strokes look identical; a
/// translucent highlighter shows a whisper of overlap at the joins, which
/// the glass renderer's round caps keep small.
pub fn polyline(p: &mut Painter, pts: &[GVec2], width: f32, color: Color) {
    let width = width.max(1.0);
    match pts {
        [] => {}
        [one] => circle(p, *one, width / 2.0, color),
        many => {
            for pair in many.windows(2) {
                p.line(pair[0], pair[1], width, color);
            }
        }
    }
}

/// Push a theme into the glass toolkit: dark mode follows the palette,
/// and the accent colours its controls. The glass tint stays where the
/// user left it (a glass look is the point of this interface).
pub fn apply(ctx: &mut Context, theme: &Theme) {
    install_fonts(ctx);
    // No press swell or stretch on the toolkit's controls: they keep the
    // toolkit's own hover and nothing else pulls at the glass.
    ctx.theme.reduce_motion = true;
    ctx.theme.dark = theme.mode.is_dark();
    ctx.theme.accent = gc(theme.accent);
}

/// The interface face of the classic app: Source Sans 3, with Noto Sans
/// Arabic behind it for Arabic text. Glass would otherwise pick whatever
/// the system offers (on a phone, a face whose spacing and weights do not
/// match the classic look). Runs once; later calls find the family set.
fn install_fonts(ctx: &mut Context) {
    const FAMILY: &str = "Source Sans 3";
    if ctx.text.sans == FAMILY {
        return;
    }
    for bytes in [
        crate::ui::font::LATIN_REGULAR,
        crate::ui::font::LATIN_SEMIBOLD,
        crate::ui::font::ARABIC_REGULAR,
        crate::ui::font::ARABIC_BOLD,
    ] {
        ctx.text.add_font(bytes.to_vec());
    }
    ctx.text.sans = FAMILY.to_owned();
}

/// How far a finger or pointer travels before a press counts as a drag.
const DRAG_SLOP: f32 = 10.0;

/// Whether the press that is ending (or going on) travelled far enough to
/// be a scroll drag, so a row under it must not also count it as a tap.
pub fn dragged(ui: &Ui) -> bool {
    let i = &ui.ctx.input;
    i.pointer
        .is_some_and(|p| (p - i.press_origin).length() >= DRAG_SLOP)
}

/// Finger-drag scrolling for the scroll area `id` (shown later in `ui`)
/// whose visible part is `view`. The toolkit scrolls with the wheel only,
/// so on a touch screen nothing below the first screenful of a list could
/// be reached. Call it before the area is shown, like the page scroll.
pub fn touch_scroll(ui: &mut Ui, id: &'static str, view: GRect, horizontal: bool) {
    let (down, origin, delta) = {
        let i = &ui.ctx.input;
        (i.down, i.press_origin, i.delta)
    };
    if !down || !view.contains(origin) || !dragged(ui) {
        return;
    }
    let by = if horizontal {
        vec2(delta.x, 0.0)
    } else {
        vec2(0.0, delta.y)
    };
    let off = scroll_offset(ui, id);
    set_scroll_offset(ui, id, off - by);
}

/// Where a widget sits, for logcat: the Android smoke test reads these
/// and taps (`x,y,w,h` in points; a native window exposes no widget tree
/// to uiautomator). Latest line wins — it is the settled layout.
pub fn log_rect(what: &str, r: GRect) {
    log::info!(
        "glass rect {what} {:.0},{:.0},{:.0},{:.0}",
        r.min.x,
        r.min.y,
        r.width(),
        r.height()
    );
}
