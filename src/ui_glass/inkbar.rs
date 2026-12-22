//! Ink palette rendered INSIDE the left ledge while it is expanded:
//! tool icons, colour swatches, sizes, clear / done. Undo and redo live
//! in the top strip. All Lucide
//! icons and painted swatches — no icon fonts (see `icons.rs`).
//!
//! The chips scroll sideways within the width the ledge gives them (see
//! `toolbar::show_ledge`), so a small board never pushes the palette over
//! the page dial on the other side of the screen.

use egui::{pos2, vec2, Align, Color32, Id, Layout, Order, Rect, Sense, Stroke, Ui, UiBuilder};

use crate::ui::icons::{self, Icon};
use crate::ui::ink::{InkStyle, Tool, PALETTE};
use crate::ui::theme::{luminance, Theme, LEDGE_BUTTON, TOUCH_TARGET};

// The palette-level action and the surface it edits are shared with the
// classic interface; the chips below are drawn on glass.
pub use crate::ui::inkbar::{InkBarAction, Surface};

/// The pen button that leads the left ledge, on documents and boards
/// alike: it wears the current ink's colour, flips its glyph for
/// contrast when that ink is dark, and the tooltip explains what the
/// next press does.
pub fn pen_button(
    ui: &mut Ui,
    theme: &Theme,
    ink_on: bool,
    palette_open: bool,
    ink_color: Color32,
) -> bool {
    let (fill, color, tip) = if ink_on {
        let glyph = if luminance(ink_color) < 0.55 {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        (
            ink_color,
            glyph,
            if palette_open {
                "Pen: hide the ink palette"
            } else {
                "Pen: show the ink palette"
            },
        )
    } else {
        (
            Color32::TRANSPARENT,
            theme.bar_text,
            "Pen: choose a tool, colour and size",
        )
    };
    // The pen wears the ink as tinted glass.
    let lit = (fill.a() != 0).then(|| super::lens::tinted(fill));
    super::lens::icon_button(ui, theme, Icon::Pen, color, LEDGE_BUTTON, true, lit)
        .on_hover_text(tip)
        .clicked()
}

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

/// Draw the ink palette chips, scrolling horizontally inside `max_w`.
/// Tool/colour/size picks apply to `style` immediately; clear / done are
/// reported back for the app to act on. `surface` picks the tool list:
/// a whiteboard has no text layer, so its palette leaves out the snap
/// highlighter (which only marks text rows).
pub fn chips(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    max_w: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    let mut action = None;
    // Pan sideways instead of clipping, same trick as the old full-width bar.
    let out = egui::ScrollArea::horizontal()
        .id_salt("ink-chips")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .auto_shrink([false, true])
        .max_width(max_w)
        .show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                ui.add_space(4.0);
                chip_body(ui, theme, style, surface, &mut action);
                ui.add_space(4.0);
            });
        });
    // The ledge sizes itself to this next frame: no empty stretch of bar.
    let natural = out.content_size.x;
    ui.ctx()
        .data_mut(|d| d.insert_temp(natural_id(false), natural));
    action
}

/// The same palette stacked top to bottom, scrolling vertically inside
/// `max_h` — the phone layout, where a tall thin bar beats a wide one.
pub fn chips_column(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    max_h: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    let mut action = None;
    let out = egui::ScrollArea::vertical()
        .id_salt("ink-chips-column")
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .max_height(max_h)
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(4.0);
                chip_body(ui, theme, style, surface, &mut action);
                ui.add_space(4.0);
            });
        });
    let natural = out.content_size.y;
    ui.ctx()
        .data_mut(|d| d.insert_temp(natural_id(true), natural));
    action
}

/// Every chip, in order, in whatever layout `ui` is (row or column).
fn chip_body(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
    action: &mut Option<InkBarAction>,
) {
    let tools = match surface {
        Surface::Document => vec![
            Tool::Pen,
            Tool::Marker,
            Tool::Highlighter,
            Tool::SnapHighlighter,
        ],
        Surface::Board => vec![Tool::Pen, Tool::Marker, Tool::Highlighter],
    };
    let mut list = tools;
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
    for t in list {
        if icon_chip(ui, theme, tool_icon(t), t.label(), style.tool == t) {
            style.select(t);
        }
    }
    ui.separator();
    // Connect: shapes snap onto each other's anchor dots.
    if icon_chip(
        ui,
        theme,
        Icon::Snap,
        "Connect: snap shapes and lines together at their dots",
        style.snap,
    ) {
        style.snap = !style.snap;
    }
    ui.separator();
    if style.tool != Tool::Eraser {
        for c in PALETTE {
            if swatch(ui, theme, c, style.color == c) {
                style.color = c;
            }
        }
        crate::ui::colorpicker::chip(
            ui,
            theme,
            "ink",
            style.color,
            !PALETTE.contains(&style.color),
        );
        ui.separator();
    }
    for i in 0..3 {
        if size_chip(ui, theme, style, i) {
            style.size = i;
        }
    }
    ui.separator();
    if icon_chip(ui, theme, Icon::Clear, "Clear", false) {
        *action = Some(InkBarAction::Clear);
    }
}

/// Where the chips leave their natural length (width for the row layout,
/// height for the column), so the ledge can fit itself around them.
fn natural_id(vertical: bool) -> Id {
    Id::unique(("ink-chips-natural", vertical))
}

/// The "Done" button that closes the palette and starts drawing.
/// Kept outside `chips` so the ledge can pin it at the end of the row,
/// always visible even when the chips are scrolled sideways.
pub fn done_button(ui: &mut Ui, theme: &Theme) -> bool {
    let size = TOUCH_TARGET * 0.9;
    let r = super::lens::button(
        ui,
        theme,
        Icon::Done,
        theme.on_accent,
        theme.accent,
        size,
        true,
    );
    r.on_hover_text("Done — close the palette and draw")
        .clicked()
}

fn icon_chip(ui: &mut Ui, theme: &Theme, icon: Icon, tooltip: &str, selected: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    super::lens::highlight(
        ui,
        &resp,
        rect,
        12.0,
        theme,
        selected.then(|| super::lens::selected(theme)),
    );
    icons::paint(
        ui,
        icon,
        rect.center(),
        TOUCH_TARGET * 0.8 * 0.30,
        theme.bar_text,
    );
    resp.on_hover_text(tooltip).clicked()
}

fn swatch(ui: &mut Ui, theme: &Theme, color: Color32, selected: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    // The chosen colour sits in a lozenge of glass.
    super::lens::highlight(
        ui,
        &resp,
        rect.shrink(1.0),
        rect.width() / 2.0,
        theme,
        selected.then(|| super::lens::selected(theme)),
    );
    let p = ui.painter();
    p.circle_filled(rect.center(), 11.0, color);
    p.circle_stroke(rect.center(), 11.0, Stroke::new(1.0, theme.hairline));
    resp.clicked()
}

fn size_chip(ui: &mut Ui, theme: &Theme, style: &InkStyle, i: usize) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8), Sense::click());
    let selected = style.size.min(2) == i;
    super::lens::highlight(
        ui,
        &resp,
        rect,
        12.0,
        theme,
        selected.then(|| super::lens::selected(theme)),
    );
    let p = ui.painter();
    let radius = [3.0, 5.0, 7.5][i];
    let dot = if style.tool == Tool::Eraser {
        theme.bar_text
    } else {
        style.color
    };
    p.circle_filled(rect.center(), radius, dot);
    resp.clicked()
}

// ---------------------------------------------------------------------------
// The ink ledge: one shell for documents and boards
// ---------------------------------------------------------------------------
//
// The bar is drawn by hand from two numbers: how present it is (it slides in
// from below) and how open its palette is (a quick spring). Its rectangle is
// worked out from those numbers in the same frame it is painted, and the
// palette is laid out at its final size and clipped to the bar. So the frame
// and every chip on it move together, frame by frame; nothing waits for last
// frame's measurement, and nothing fades in behind the bar.

/// Which part of the ledge the caller is asked to draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// The pen button, which never moves.
    Pen,
    /// Everything the pen opens: separators, chips, Done.
    Drawer,
}

/// Where and how far along the ledge is.
pub struct Ledge<'a> {
    /// Names the ledge for its ids and remembered size.
    pub name: &'a str,
    /// Bottom-left corner of the bar once it is fully shown.
    pub anchor: egui::Pos2,
    /// 0 hidden below the screen, 1 shown. May overshoot a little.
    pub presence: f32,
    /// 0 pen only, 1 palette fully open.
    pub open: f32,
    /// The most the bar may measure along its long axis.
    pub max_len: f32,
}

/// Space the drawer needs around its chips (two separators, Done, gaps):
/// only a first guess, the real figure is measured after the first frame.
const ROW_EXTRAS: f32 = 120.0;
const COLUMN_EXTRAS: f32 = 96.0;

fn paint_shell(ui: &Ui, theme: &Theme, bar: Rect) {
    let radius = egui::CornerRadius::same(22);
    let p = ui.painter();
    let _ = radius;
    // The ledge is a capsule of liquid glass; the material carries its
    // own shadow and rim.
    butterglass::paint_glass(ui, bar, &super::chrome(theme).capsule());
    p.rect_stroke(
        bar,
        radius,
        Stroke::new(1.0, theme.hairline),
        egui::StrokeKind::Inside,
    );
}

/// The wide layout: the pen, then the palette growing out to the right.
/// `body` is called once for the pen and once for the drawer (with the width
/// the chips may use). Returns the bar's rectangle, or nothing when hidden.
pub fn ledge_row(
    ctx: &egui::Context,
    theme: &Theme,
    l: Ledge<'_>,
    mut body: impl FnMut(&mut Ui, Part, f32),
) -> Rect {
    let (pad_x, pad_y, gap) = (10.0, 8.0, 8.0);
    let pen = LEDGE_BUTTON;
    let bar_h = pen + 2.0 * pad_y;
    let collapsed = 2.0 * pad_x + pen;

    let size_id = Id::unique(("ink-ledge-extent", l.name, false));
    let chips_max = (l.max_len - collapsed - gap - ROW_EXTRAS).max(56.0);
    let natural: Option<f32> = ctx.data(|d| d.get_temp(natural_id(false)));
    let chips_w = natural.map_or(chips_max, |n| n.min(chips_max)).max(56.0);
    let content_w: f32 = ctx
        .data(|d| d.get_temp(size_id))
        .unwrap_or(chips_w + ROW_EXTRAS);
    let full = (collapsed + gap + content_w).min(l.max_len.max(collapsed));

    let open = l.open.clamp(0.0, 1.0);
    let width = collapsed + (full - collapsed) * open;
    let slide = (1.0 - l.presence) * 70.0;
    let bar = Rect::from_min_size(
        pos2(l.anchor.x, l.anchor.y - bar_h + slide),
        vec2(width, bar_h),
    );

    egui::Area::new(Id::unique(("ink-ledge", l.name, false)))
        .order(Order::Foreground)
        .fixed_pos(bar.min)
        .constrain(false)
        .interactable(l.presence > 0.002)
        .show(ctx, |ui| {
            ui.set_opacity(l.presence.clamp(0.0, 1.0));
            ui.allocate_rect(bar, Sense::hover());
            paint_shell(ui, theme, bar);

            let pen_rect = Rect::from_min_size(
                pos2(bar.left() + pad_x, bar.bottom() - pad_y - pen),
                vec2(pen, pen),
            );
            let mut pen_ui = ui.new_child(UiBuilder::new().max_rect(pen_rect));
            body(&mut pen_ui, Part::Pen, chips_w);

            if open > 0.002 {
                let rect = Rect::from_min_size(
                    pos2(bar.left() + pad_x + pen + gap, bar.top() + pad_y),
                    vec2(content_w, pen),
                );
                let mut drawer = ui.new_child(
                    UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::left_to_right(Align::Center)),
                );
                let visible =
                    Rect::from_min_max(bar.min, pos2(bar.right() - pad_x * open, bar.bottom()));
                drawer.set_clip_rect(visible.intersect(ui.clip_rect()));
                drawer.spacing_mut().item_spacing.x = 4.0;
                body(&mut drawer, Part::Drawer, chips_w);
                let used = drawer.min_rect().width();
                ctx.data_mut(|d| d.insert_temp(size_id, used));
            }
        });

    if l.presence > 0.002 {
        bar
    } else {
        Rect::NOTHING
    }
}

/// The phone layout: the pen at the bottom, the palette standing up above it.
/// Same contract as [`ledge_row`], with heights instead of widths.
pub fn ledge_column(
    ctx: &egui::Context,
    theme: &Theme,
    l: Ledge<'_>,
    mut body: impl FnMut(&mut Ui, Part, f32),
) -> Rect {
    let (pad_x, pad_y, gap) = (8.0, 10.0, 6.0);
    let pen = LEDGE_BUTTON;
    let bar_w = 2.0 * pad_x + pen;
    let collapsed = 2.0 * pad_y + pen;

    let size_id = Id::unique(("ink-ledge-extent", l.name, true));
    let chips_max = (l.max_len - collapsed - gap - COLUMN_EXTRAS).max(56.0);
    let natural: Option<f32> = ctx.data(|d| d.get_temp(natural_id(true)));
    let chips_h = natural.map_or(chips_max, |n| n.min(chips_max)).max(56.0);
    let content_h: f32 = ctx
        .data(|d| d.get_temp(size_id))
        .unwrap_or(chips_h + COLUMN_EXTRAS);
    let full = (collapsed + gap + content_h).min(l.max_len.max(collapsed));

    let open = l.open.clamp(0.0, 1.0);
    let height = collapsed + (full - collapsed) * open;
    let slide = (1.0 - l.presence) * 70.0;
    let bar = Rect::from_min_max(
        pos2(l.anchor.x, l.anchor.y + slide - height),
        pos2(l.anchor.x + bar_w, l.anchor.y + slide),
    );

    egui::Area::new(Id::unique(("ink-ledge", l.name, true)))
        .order(Order::Foreground)
        .fixed_pos(bar.min)
        .constrain(false)
        .interactable(l.presence > 0.002)
        .show(ctx, |ui| {
            ui.set_opacity(l.presence.clamp(0.0, 1.0));
            ui.allocate_rect(bar, Sense::hover());
            paint_shell(ui, theme, bar);

            let pen_rect = Rect::from_min_size(
                pos2(bar.left() + pad_x, bar.bottom() - pad_y - pen),
                vec2(pen, pen),
            );
            let mut pen_ui = ui.new_child(UiBuilder::new().max_rect(pen_rect));
            body(&mut pen_ui, Part::Pen, chips_h);

            if open > 0.002 {
                let bottom = pen_rect.top() - gap;
                let rect = Rect::from_min_max(
                    pos2(bar.left() + pad_x, bottom - content_h),
                    pos2(bar.left() + pad_x + pen, bottom),
                );
                let mut drawer = ui.new_child(
                    UiBuilder::new()
                        .max_rect(rect)
                        .layout(Layout::top_down(Align::Center)),
                );
                let visible =
                    Rect::from_min_max(pos2(bar.left(), bar.top() + pad_y * open), bar.max);
                drawer.set_clip_rect(visible.intersect(ui.clip_rect()));
                drawer.spacing_mut().item_spacing.y = 4.0;
                body(&mut drawer, Part::Drawer, chips_h);
                let used = drawer.min_rect().height();
                ctx.data_mut(|d| d.insert_temp(size_id, used));
            }
        });

    if l.presence > 0.002 {
        bar
    } else {
        Rect::NOTHING
    }
}
