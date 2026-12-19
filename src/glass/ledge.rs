//! The floating ledges on glass: the ink dock on the left (the pen, and
//! the palette it opens — tools, shapes, colours, sizes, clear, done)
//! and the page dial on the right, with the keypad that taps of it open.
//! A faithful port of the classic `toolbar` ledges and `inkbar` palette;
//! the bar is a strip of liquid glass that grows with the palette.

use egui::Color32;
use rust_glass::geometry::{Rect, Vec2};
use rust_glass::input::Key;
use rust_glass::prelude::*;

use crate::ui::icons::Icon;
use crate::ui::ink::{InkStyle, Tool, PALETTE};
use crate::ui::inkbar::{InkBarAction, Surface};
use crate::ui::theme::{luminance, Theme, DIAL_SIZE, LEDGE_BUTTON, TOUCH_TARGET};
use crate::ui::toolbar::{LedgeView, ToolbarAction, ToolbarState};

use super::icons::paint as icon;
use super::pill;
use super::theme::{circle, dragged, gc, rect_between, ring, touch_scroll};

/// Below this canvas width the ledges hug the screen edges more tightly.
const NARROW_WIDTH: f32 = 480.0;
/// Clear space kept between the palette and the page dial.
const LEDGE_GAP: f32 = 16.0;
/// One palette chip's footprint (touch-sized).
const CHIP: f32 = TOUCH_TARGET * 0.8;
const CHIP_GAP: f32 = 4.0;
/// Padding and stroke around the page dial.
const DIAL_FRAME: f32 = 18.0;

/// The icon each drawing tool shows on its chip.
fn tool_icon(t: Tool) -> Icon {
    match t {
        Tool::Hand => Icon::Pen, // unreachable: the palette lists draw tools only
        Tool::Pen => Icon::Pen,
        Tool::Marker => Icon::Marker,
        Tool::Highlighter => Icon::Highlighter,
        Tool::SnapHighlighter => Icon::TextSelect,
        Tool::Line => Icon::Line,
        Tool::Arrow => Icon::Arrow,
        Tool::Rectangle => Icon::Rectangle,
        Tool::Circle => Icon::Circle,
        Tool::Triangle => Icon::Triangle,
        Tool::Diamond => Icon::Diamond,
        Tool::Star => Icon::Star,
        Tool::Heart => Icon::Heart,
        Tool::Cloud => Icon::Cloud,
        Tool::Eraser => Icon::Eraser,
    }
}

/// The tools a palette lists, in order: the document's list has the snap
/// highlighter; a board has no text layer, so it stops at the freehand
/// highlighter.
fn tools_for(surface: Surface) -> Vec<Tool> {
    let mut list = match surface {
        Surface::Document => vec![
            Tool::Pen,
            Tool::Marker,
            Tool::Highlighter,
            Tool::SnapHighlighter,
        ],
        Surface::Board => vec![Tool::Pen, Tool::Marker, Tool::Highlighter],
    };
    list.extend([
        Tool::Line,
        Tool::Arrow,
        Tool::Rectangle,
        Tool::Circle,
        Tool::Triangle,
        Tool::Diamond,
        Tool::Star,
        Tool::Heart,
        Tool::Cloud,
        Tool::Eraser,
    ]);
    list
}

/// Rough length the palette's chips need along its long axis, so the
/// ledge can size itself before the first frame measures anything.
fn natural_len(style: &InkStyle, surface: Surface) -> f32 {
    let tools = tools_for(surface).len();
    let colors = if style.tool != Tool::Eraser {
        PALETTE.len()
    } else {
        0
    };
    let chips = tools + colors + 3 + 1; // + connect, sizes, clear
    chips as f32 * (CHIP + CHIP_GAP) + 3.0 * 9.0 + 4.0 * 2.0
}

/// Draw both ledges (and the keypad when open). Returns the chrome
/// rects the canvas must refuse to ink under, and the palette-level
/// action (clear / done), if any fired this frame.
#[allow(clippy::too_many_arguments)]
pub fn show_ledge(
    ctx: &mut Context,
    canvas: Rect,
    theme: &Theme,
    st: &mut ToolbarState,
    view: LedgeView,
    style: &mut InkStyle,
    surface: Surface,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> (Vec<Rect>, Option<InkBarAction>) {
    let margin = if canvas.width() < NARROW_WIDTH {
        8.0
    } else {
        16.0
    };
    let mut ink_action = None;
    let mut floating = Vec::new();
    let mut dial_rect = Rect::from_min_size(canvas.max - Vec2::splat(1.0), Vec2::ZERO);

    // -- Left ledge: the pen, and the palette while it is expanded --
    // Wide screens lay the palette out in a row; phones stand it up in a
    // tall column so it never fights the page dial for width.
    let column = canvas.width() < NARROW_WIDTH;
    let left_rect = ink_ledge(
        ctx,
        theme,
        canvas,
        margin,
        &view,
        style,
        surface,
        column,
        &mut ink_action,
        on_action,
    );

    // -- Right ledge: the page dial alone, on the corner --
    let nav_t = ctx.animate(Id::new("ledge-nav"), 1.0, Tuning::SMOOTH);
    let nav_size = vec2(DIAL_SIZE.x + DIAL_FRAME, DIAL_SIZE.y + DIAL_FRAME);
    let nav = Rect::from_min_size(
        canvas.max - vec2(margin, margin) - nav_size + vec2(0.0, (1.0 - nav_t) * 70.0),
        nav_size,
    );
    Panel::new("glass-ledge-nav", nav)
        .order(Order::Window)
        .adaptive()
        .show(ctx, |ui| {
            dial_rect = page_dial(ui, theme, st, &view, on_action);
        });
    floating.push(left_rect);
    floating.push(nav);

    if st.keypad_open {
        let pad = keypad(ctx, theme, st, &view, dial_rect, nav.top(), on_action);
        floating.push(pad);
    }
    (floating, ink_action)
}

/// The ink ledge: the pen button, then the palette growing out of it.
#[allow(clippy::too_many_arguments)]
pub(super) fn ink_ledge(
    ctx: &mut Context,
    theme: &Theme,
    canvas: Rect,
    margin: f32,
    view: &LedgeView,
    style: &mut InkStyle,
    surface: Surface,
    column: bool,
    ink_action: &mut Option<InkBarAction>,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> Rect {
    let presence = ctx.animate_bool(Id::new("ledge-ink"), !view.bar_hidden, Tuning::BOUNCY);
    let open = ctx.animate_bool(Id::new("ink-palette"), view.palette_open, Tuning::SMOOTH);
    let (pad_x, pad_y, gap) = if column {
        (8.0, 10.0, 6.0)
    } else {
        (10.0, 8.0, 8.0)
    };
    let pen = LEDGE_BUTTON;
    let collapsed = if column {
        2.0 * pad_y + pen
    } else {
        2.0 * pad_x + pen
    };
    let max_len = if column {
        // The tall palette stops under the floating pill.
        canvas.height() - 2.0 * margin - pill::CLEAR
    } else {
        canvas.width() - 2.0 * margin - (DIAL_SIZE.x + DIAL_FRAME) - LEDGE_GAP
    };
    let natural = natural_len(style, surface) + 130.0; // separators + Done + gaps
    let full = (collapsed + gap + natural).min(max_len.max(collapsed));
    let open = open.clamp(0.0, 1.0);
    let slide = (1.0 - presence) * 70.0;
    let bar = if column {
        let height = collapsed + (full - collapsed) * open;
        rect_between(
            vec2(
                canvas.min.x + margin,
                canvas.max.y - margin + slide - height,
            ),
            vec2(
                canvas.min.x + margin + 2.0 * pad_x + pen,
                canvas.max.y - margin + slide,
            ),
        )
    } else {
        let width = collapsed + (full - collapsed) * open;
        Rect::from_min_size(
            vec2(
                canvas.min.x + margin,
                canvas.max.y - margin + slide - (pen + 2.0 * pad_y),
            ),
            vec2(width, pen + 2.0 * pad_y),
        )
    };
    if presence <= 0.002 {
        return Rect::from_min_size(bar.min, Vec2::ZERO);
    }
    Panel::new(
        if column {
            "glass-ink-ledge-col"
        } else {
            "glass-ink-ledge"
        },
        bar,
    )
    .order(Order::Window)
    .adaptive()
    .show(ctx, |ui| {
        // The pen button, bottom-left of the bar.
        let pen_rect = Rect::from_min_size(
            vec2(bar.min.x + pad_x, bar.max.y - pad_y - pen),
            Vec2::splat(pen),
        );
        ui.in_rect(Id::new("ledge-pen"), pen_rect, |ui| {
            if pen_button(ui, theme, view.ink_on, view.palette_open, view.ink_color) {
                on_action(ToolbarAction::PenButton);
            }
        });
        // The palette: laid out at full size, clipped to the bar.
        if open > 0.002 {
            let drawer = if column {
                rect_between(
                    vec2(bar.min.x + pad_x, bar.min.y + pad_y),
                    vec2(bar.min.x + pad_x + pen, pen_rect.min.y - gap),
                )
            } else {
                rect_between(
                    vec2(bar.min.x + pad_x + pen + gap, bar.min.y + pad_y),
                    vec2(bar.max.x - pad_x * open, bar.max.y - pad_y),
                )
            };
            ui.clip = ui.clip.intersect(drawer);
            ui.in_rect(Id::new("ledge-drawer"), drawer, |ui| {
                ui.spacing = CHIP_GAP;
                if column {
                    let mut action: Option<InkBarAction> = None;
                    ui.vertical(drawer.width(), |ui| {
                        if done_button(ui, theme) {
                            action = Some(InkBarAction::Done);
                        }
                        let room = (drawer.height() - TOUCH_TARGET * 0.9 - CHIP_GAP).max(40.0);
                        chips_column(ui, theme, style, surface, room, &mut action);
                    });
                    *ink_action = ink_action.or(action);
                } else {
                    ui.horizontal(|ui| {
                        let room =
                            (drawer.width() - TOUCH_TARGET * 0.9 - 3.0 * CHIP_GAP - 2.0).max(60.0);
                        let a = chips(ui, theme, style, surface, room);
                        if a.is_some() {
                            *ink_action = a;
                        }
                        ui.separator();
                        if done_button(ui, theme) {
                            *ink_action = Some(InkBarAction::Done);
                        }
                    });
                }
            });
        }
    });
    bar
}

/// The pen button that leads the left ledge: it wears the current ink's
/// colour, and the glyph flips for contrast when that ink is dark.
pub fn pen_button(
    ui: &mut Ui,
    theme: &Theme,
    ink_on: bool,
    _palette_open: bool,
    ink_color: Color32,
) -> bool {
    let (fill, color) = if ink_on {
        let glyph = if luminance(ink_color) < 0.55 {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        (ink_color, glyph)
    } else {
        (Color32::TRANSPARENT, theme.bar_text)
    };
    let resp = ui.allocate_response(Vec2::splat(LEDGE_BUTTON), Sense::Click);
    let mut p = ui.painter();
    if fill.a() > 0 {
        p.fill(resp.rect, Corner::Radius(LEDGE_BUTTON * 0.3), gc(fill));
    } else if resp.hovered || resp.held {
        p.fill(
            resp.rect,
            Corner::Radius(LEDGE_BUTTON * 0.3),
            gc(theme.hairline),
        );
    }
    icon(
        &mut p,
        Icon::Pen,
        resp.rect.center(),
        LEDGE_BUTTON * 0.28,
        color,
    );
    resp.clicked()
}

/// The "Done" button that closes the palette and starts drawing.
pub fn done_button(ui: &mut Ui, theme: &Theme) -> bool {
    let size = TOUCH_TARGET * 0.9;
    let resp = ui.allocate_response(Vec2::splat(size), Sense::Click);
    let mut p = ui.painter();
    p.fill(resp.rect, Corner::Radius(size * 0.3), gc(theme.accent));
    icon(
        &mut p,
        Icon::Done,
        resp.rect.center(),
        size * 0.28,
        theme.on_accent,
    );
    resp.clicked()
}

/// The palette chips in a row, scrolling horizontally inside `max_w`.
fn chips(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
    max_w: f32,
) -> Option<InkBarAction> {
    let mut action = None;
    let view = Rect::from_min_size(ui.available().min, vec2(max_w, ui.available_height()));
    touch_scroll(ui, "ink-chips", view, true);
    ScrollArea::horizontal()
        .id("ink-chips")
        .width(max_w)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.space(4.0);
                chip_body(ui, theme, style, surface, &mut action);
                ui.space(4.0);
            });
        });
    action
}

/// The same palette stacked top to bottom, scrolling vertically.
fn chips_column(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
    max_h: f32,
    out: &mut Option<InkBarAction>,
) {
    let view = Rect::from_min_size(ui.available().min, vec2(ui.available_width(), max_h));
    touch_scroll(ui, "ink-chips-column", view, false);
    ScrollArea::new()
        .id("ink-chips-column")
        .height(max_h)
        .show(ui, |ui| {
            ui.vertical(ui.available_width(), |ui| {
                ui.space(4.0);
                chip_body(ui, theme, style, surface, out);
                ui.space(4.0);
            });
        });
}

/// Every chip, in order, in whatever layout `ui` is (row or column).
fn chip_body(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
    action: &mut Option<InkBarAction>,
) {
    for t in tools_for(surface) {
        if icon_chip(ui, theme, tool_icon(t), style.tool == t) {
            style.select(t);
        }
    }
    ui.separator();
    // Connect: shapes snap onto each other's anchor dots.
    if icon_chip(ui, theme, Icon::Snap, style.snap) {
        style.snap = !style.snap;
    }
    ui.separator();
    if style.tool != Tool::Eraser {
        for c in PALETTE {
            if swatch(ui, theme, c, style.color == c) {
                style.color = c;
            }
        }
        ui.separator();
    }
    for i in 0..3 {
        if size_chip(ui, theme, style, i) {
            style.size = i;
        }
    }
    ui.separator();
    if icon_chip(ui, theme, Icon::Clear, false) {
        *action = Some(InkBarAction::Clear);
    }
}

fn icon_chip(ui: &mut Ui, theme: &Theme, glyph: Icon, selected: bool) -> bool {
    let resp = ui.allocate_response(Vec2::splat(CHIP), Sense::Click);
    let mut p = ui.painter();
    let bg = if selected {
        theme.accent.gamma_multiply(0.25)
    } else if resp.hovered || resp.held {
        theme.hairline
    } else {
        Color32::TRANSPARENT
    };
    if bg.a() > 0 {
        p.fill(resp.rect, Corner::Radius(8.0), gc(bg));
    }
    if selected {
        p.stroke(resp.rect, Corner::Radius(8.0), 2.0, gc(theme.accent));
    }
    icon(
        &mut p,
        glyph,
        resp.rect.center(),
        CHIP * 0.30,
        theme.bar_text,
    );
    resp.clicked() && !dragged(ui)
}

fn swatch(ui: &mut Ui, theme: &Theme, color: Color32, selected: bool) -> bool {
    let resp = ui.allocate_response(Vec2::splat(CHIP), Sense::Click);
    let mut p = ui.painter();
    circle(&mut p, resp.rect.center(), 11.0, gc(color));
    ring(&mut p, resp.rect.center(), 11.0, 1.0, gc(theme.hairline));
    if selected {
        ring(&mut p, resp.rect.center(), 15.0, 2.5, gc(theme.accent));
    }
    resp.clicked() && !dragged(ui)
}

fn size_chip(ui: &mut Ui, theme: &Theme, style: &InkStyle, i: usize) -> bool {
    let resp = ui.allocate_response(Vec2::splat(CHIP), Sense::Click);
    let selected = style.size.min(2) == i;
    let mut p = ui.painter();
    if selected {
        p.fill(resp.rect, Corner::Radius(8.0), gc(theme.hairline));
    }
    let radius = [3.0, 5.0, 7.5][i];
    let dot = if style.tool == Tool::Eraser {
        theme.bar_text
    } else {
        style.color
    };
    circle(&mut p, resp.rect.center(), radius, gc(dot));
    resp.clicked() && !dragged(ui)
}

/// The page indicator: current page in semibold, count in muted grey.
/// Returns its rectangle (the keypad hangs above it).
fn page_dial(
    ui: &mut Ui,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> Rect {
    let resp = ui.allocate_response(vec2(DIAL_SIZE.x, DIAL_SIZE.y), Sense::Click);
    let rect = resp.rect;
    if resp.clicked() {
        if st.keypad_open {
            st.close_keypad();
        } else {
            st.open_keypad();
        }
    }
    let typing = st.keypad_open && !st.keypad_value.is_empty();
    let invalid = typing && st.target(view.pages).is_none();
    let number = if typing {
        st.keypad_value.clone()
    } else {
        (view.page + 1).to_string()
    };
    let number_color = if invalid {
        theme.danger
    } else if st.keypad_open {
        theme.accent
    } else {
        theme.bar_text
    };
    // Measure both texts, then centre the pair as one unit.
    let number_g = ui.layout_text(&number, &TextStyle::new(22.0).weight(Weight::Semibold));
    let of_g = ui.layout_text(&format!("/ {}", view.pages), &TextStyle::new(13.0));
    let mut p = ui.painter();
    p.fill(rect, Corner::Radius(12.0), gc(theme.dial_bg));
    if st.keypad_open {
        p.stroke(rect, Corner::Radius(12.0), 2.0, gc(theme.accent));
    } else if resp.hovered {
        p.stroke(rect, Corner::Radius(12.0), 1.0, gc(theme.hairline));
    }
    let gap = 5.0;
    let total_w = number_g.size.x + gap + of_g.size.x;
    let x0 = rect.center().x - total_w / 2.0;
    let mid = rect.center().y;
    p.text(
        vec2(x0, mid - number_g.size.y / 2.0),
        &number_g,
        gc(number_color),
    );
    p.text(
        vec2(x0 + number_g.size.x + gap, mid + 2.0 - of_g.size.y / 2.0),
        &of_g,
        gc(theme.bar_text_muted),
    );

    // Keyboard: digits, Backspace, Enter, Esc.
    if st.keypad_open {
        for c in ui.ctx.input.text.chars() {
            st.push_digit(c, view.pages);
        }
        if ui.ctx.input.take_key(Key::Backspace) {
            st.backspace();
        }
        if ui.ctx.input.take_key(Key::Enter) {
            if let Some(index) = st.target(view.pages) {
                on_action(ToolbarAction::PageEnter(index));
            }
            st.close_keypad();
        }
        if ui.ctx.input.take_key(Key::Escape) {
            st.close_keypad();
        }
    }
    rect
}

/// Number pad that floats above the dial. Returns its screen rect.
#[allow(clippy::too_many_arguments)]
fn keypad(
    ctx: &mut Context,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    dial: Rect,
    ledge_top: f32,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> Rect {
    const KEY: Vec2 = vec2(76.0, 56.0);
    const PAD: f32 = 12.0;
    let valid = st.target(view.pages).is_some();
    // 1 label + 4 key rows, 8pt gaps.
    let w = 3.0 * KEY.x + 2.0 * 8.0 + 2.0 * PAD;
    let h = 20.0 + 4.0 * KEY.y + 3.0 * 8.0 + 2.0 * PAD;
    let t = ctx.animate(Id::new("keypad"), 1.0, Tuning::SMOOTH);
    let anchor = vec2(
        (dial.center().x - w / 2.0).clamp(ctx.screen.min.x + 4.0, ctx.screen.max.x - w - 4.0),
        ledge_top - 10.0 - h + (1.0 - t) * 30.0,
    );
    let rect = Rect::from_min_size(anchor, vec2(w, h));
    Panel::new("glass-keypad", rect)
        .order(Order::Window)
        .adaptive()
        .show(ctx, |ui| {
            ui.caption(&format!("Pages 1 to {}", view.pages));
            for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]] {
                ui.horizontal(|ui| {
                    ui.spacing = 8.0;
                    for label in row {
                        if key_button(ui, theme, label, KEY, true, false).clicked() {
                            st.push_digit(label.chars().next().unwrap_or('0'), view.pages);
                        }
                    }
                });
            }
            ui.horizontal(|ui| {
                ui.spacing = 8.0;
                let can_delete = !st.keypad_value.is_empty();
                if icon_key(ui, theme, Icon::Backspace, KEY, can_delete, false).clicked() {
                    st.backspace();
                }
                if key_button(ui, theme, "0", KEY, true, false).clicked() {
                    st.push_digit('0', view.pages);
                }
                if icon_key(ui, theme, Icon::Done, KEY, valid, valid).clicked() {
                    if let Some(index) = st.target(view.pages) {
                        on_action(ToolbarAction::PageEnter(index));
                    }
                    st.close_keypad();
                }
            });
        });
    // A press anywhere else dismisses the keypad.
    let pressed_outside = ctx.input.pressed
        && ctx
            .input
            .pointer
            .is_some_and(|p| !rect.contains(p) && !dial.contains(p));
    if pressed_outside {
        st.close_keypad();
    }
    rect
}

/// One keypad key; the Go key is accent-filled when its number names a
/// page. Icon keys draw their glyph after (the caller paints over the
/// same rect).
fn key_button(
    ui: &mut Ui,
    theme: &Theme,
    label: &str,
    size: Vec2,
    enabled: bool,
    accent: bool,
) -> Response {
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let resp = ui.allocate_response(size, sense);
    let mut p = ui.painter();
    let bg = if accent {
        theme.accent
    } else if resp.hovered || resp.held {
        theme.hairline
    } else {
        theme.key_bg
    };
    p.fill(resp.rect, Corner::Radius(12.0), gc(bg));
    drop(p);
    if !label.is_empty() {
        let text = ui.layout_text(label, &TextStyle::new(24.0));
        let col = if accent {
            theme.on_accent
        } else {
            theme.bar_text
        };
        let mut p = ui.painter();
        p.text(
            vec2(
                resp.rect.center().x - text.size.x / 2.0,
                resp.rect.center().y - text.size.y / 2.0,
            ),
            &text,
            gc(col),
        );
    }
    resp
}

/// A key with a painted vector icon on it (backspace, go).
fn icon_key(
    ui: &mut Ui,
    theme: &Theme,
    glyph: Icon,
    size: Vec2,
    enabled: bool,
    accent: bool,
) -> Response {
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let resp = ui.allocate_response(size, sense);
    let mut p = ui.painter();
    let bg = if accent {
        theme.accent
    } else if resp.hovered || resp.held {
        theme.hairline
    } else {
        theme.key_bg
    };
    p.fill(resp.rect, Corner::Radius(12.0), gc(bg));
    let col = if !enabled {
        theme.bar_text_muted
    } else if accent {
        theme.on_accent
    } else {
        theme.bar_text
    };
    icon(
        &mut p,
        glyph,
        resp.rect.center(),
        size.y.min(size.x) * 0.22,
        col,
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_input_accepts_only_existing_pages() {
        use crate::ui::toolbar::page_index_from_input;
        assert_eq!(page_index_from_input("1", 10), Some(0));
        assert_eq!(page_index_from_input("10", 10), Some(9));
        assert_eq!(page_index_from_input("0", 10), None);
        assert_eq!(page_index_from_input("11", 10), None);
        assert_eq!(page_index_from_input("", 10), None);
    }

    #[test]
    fn boards_and_documents_list_their_own_tools() {
        assert!(
            tools_for(Surface::Document).contains(&Tool::SnapHighlighter),
            "documents have the snap highlighter"
        );
        assert!(
            !tools_for(Surface::Board).contains(&Tool::SnapHighlighter),
            "a board has no text rows to snap to"
        );
        assert_eq!(tools_for(Surface::Board).last(), Some(&Tool::Eraser));
    }
}
