//! The ink card: the pen button sits in the corner and opens a compact
//! card above it, organised in sections (draw, shapes, colour, size) with
//! Done at hand. Undo and redo live in the top pill. All Lucide icons and
//! painted swatches, no icon fonts (see `icons.rs`).

use egui::{
    pos2, vec2, Align2, Color32, FontId, Id, Order, Rect, RichText, Sense, Stroke, Ui, UiBuilder,
};

use crate::ui::font as uifont;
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

/// Width of the card's content: six chips a row.
const CARD_W: f32 = 6.0 * CHIP + 5.0 * CHIP_GAP;
const CHIP: f32 = TOUCH_TARGET * 0.8;
const CHIP_GAP: f32 = 6.0;

/// The card's content. Tool, colour and size picks apply to `style` at
/// once; clear is reported back for the app to act on. `surface` picks the
/// tool list: a whiteboard has no text layer, so it leaves out the snap
/// highlighter (which only marks text rows).
pub fn chips(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    _room: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    card_body(ui, theme, style, surface)
}

/// Same as [`chips`]; the card has one layout on every screen.
pub fn chips_column(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    _room: f32,
    surface: Surface,
) -> Option<InkBarAction> {
    card_body(ui, theme, style, surface)
}

fn section(ui: &mut Ui, theme: &Theme, title: &str) {
    ui.add_space(4.0);
    ui.label(
        RichText::new(title)
            .font(FontId::new(12.0, uifont::semibold()))
            .color(theme.bar_text_muted),
    );
}

/// A wrapped grid of chips.
fn grid(ui: &mut Ui, chips: impl FnOnce(&mut Ui)) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(CHIP_GAP, CHIP_GAP);
        chips(ui);
    });
}

fn card_body(
    ui: &mut Ui,
    theme: &Theme,
    style: &mut InkStyle,
    surface: Surface,
) -> Option<InkBarAction> {
    let mut action = None;
    ui.spacing_mut().item_spacing.y = 4.0;

    section(ui, theme, "Draw");
    let mut draw = vec![Tool::Pen, Tool::Marker, Tool::Highlighter];
    if surface == Surface::Document {
        draw.push(Tool::SnapHighlighter);
    }
    draw.push(Tool::Eraser);
    grid(ui, |ui| {
        for t in draw {
            if icon_chip(ui, theme, tool_icon(t), t.label(), style.tool == t) {
                style.select(t);
            }
        }
    });

    section(ui, theme, "Shapes");
    grid(ui, |ui| {
        for t in [
            Tool::Line,
            Tool::Arrow,
            Tool::Rectangle,
            Tool::Circle,
            Tool::Triangle,
            Tool::Diamond,
            Tool::Star,
            Tool::Heart,
            Tool::Cloud,
        ] {
            if icon_chip(ui, theme, tool_icon(t), t.label(), style.tool == t) {
                style.select(t);
            }
        }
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
    });

    if style.tool != Tool::Eraser {
        section(ui, theme, "Colour");
        grid(ui, |ui| {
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
        });
    }

    section(ui, theme, "Size");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = CHIP_GAP;
        for i in 0..3 {
            if size_chip(ui, theme, style, i) {
                style.size = i;
            }
        }
        ui.add_space((ui.available_width() - CHIP).max(0.0));
        if icon_chip(ui, theme, Icon::Clear, "Clear", false) {
            action = Some(InkBarAction::Clear);
        }
    });
    action
}

/// The card's header: its name, and the "Done" button that closes it and
/// starts drawing.
pub fn done_button(ui: &mut Ui, theme: &Theme) -> bool {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Ink")
                .font(FontId::new(17.0, uifont::semibold()))
                .color(theme.bar_text),
        );
        ui.add_space((ui.available_width() - 76.0).max(0.0));
        let (rect, resp) = ui.allocate_exact_size(vec2(72.0, 32.0), Sense::click());
        super::lens::highlight(
            ui,
            &resp,
            rect,
            16.0,
            theme,
            Some(super::lens::prominent(theme)),
        );
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Done",
            FontId::new(14.0, uifont::semibold()),
            theme.on_accent,
        );
        super::lens::cover_for(ui, &resp, rect, 16.0, theme, true);
        resp.on_hover_text("Done — close the palette and draw")
            .clicked()
    })
    .inner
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
    super::lens::cover_for(ui, &resp, rect, 12.0, theme, selected);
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
    super::lens::cover_for(
        ui,
        &resp,
        rect.shrink(1.0),
        rect.width() / 2.0,
        theme,
        selected,
    );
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
    super::lens::cover_for(ui, &resp, rect, 12.0, theme, selected);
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

/// The wide layout. The card is the same on every screen; see [`ledge`].
pub fn ledge_row(
    ctx: &egui::Context,
    theme: &Theme,
    l: Ledge<'_>,
    body: impl FnMut(&mut Ui, Part, f32),
) -> Rect {
    ledge(ctx, theme, l, body)
}

/// The phone layout; see [`ledge`].
pub fn ledge_column(
    ctx: &egui::Context,
    theme: &Theme,
    l: Ledge<'_>,
    body: impl FnMut(&mut Ui, Part, f32),
) -> Rect {
    ledge(ctx, theme, l, body)
}

/// The pen button on its own glass disc in the corner, and the ink card that
/// grows out of it while the palette is open. `body` is called once for the
/// pen and once for the card. Returns what the two cover, so a touch there
/// never draws, or nothing when hidden.
fn ledge(
    ctx: &egui::Context,
    theme: &Theme,
    l: Ledge<'_>,
    mut body: impl FnMut(&mut Ui, Part, f32),
) -> Rect {
    let pad = 8.0;
    let pen = LEDGE_BUTTON;
    let side = pen + 2.0 * pad;
    let slide = (1.0 - l.presence) * 70.0;
    let bar = Rect::from_min_size(
        pos2(l.anchor.x, l.anchor.y - side + slide),
        vec2(side, side),
    );

    egui::Area::new(Id::unique(("ink-ledge", l.name)))
        .order(Order::Foreground)
        .fixed_pos(bar.min)
        .constrain(false)
        .interactable(l.presence > 0.002)
        .show(ctx, |ui| {
            ui.set_opacity(l.presence.clamp(0.0, 1.0));
            ui.allocate_rect(bar, Sense::hover());
            butterglass::paint_glass(ui, bar, &super::chrome(theme).capsule());
            let pen_rect = bar.shrink(pad);
            let mut pen_ui = ui.new_child(UiBuilder::new().max_rect(pen_rect));
            body(&mut pen_ui, Part::Pen, 0.0);
        });

    if l.presence <= 0.002 {
        return Rect::NOTHING;
    }
    let open = l.open.clamp(0.0, 1.0);
    if open <= 0.002 {
        return bar;
    }
    let screen = ctx.input(|i| i.content_rect());
    let bottom = bar.top() - 8.0;
    // Stop under the top pill; past that the card scrolls.
    let max_h = (bottom - screen.top() - 76.0).min(l.max_len).max(160.0);
    let card = egui::Area::new(Id::unique(("ink-card", l.name)))
        .order(Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(pos2(bar.left(), bottom))
        .constrain(true)
        .show(ctx, |ui| {
            ui.set_opacity(l.presence.clamp(0.0, 1.0));
            butterglass::Glass::new(super::sheet(theme).with_corner_radius(24.0))
                .morph_from(bar, super::ease_out_back(open))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    // The contents arrive once the glass has mostly grown.
                    let fade = ((open - 0.4) / 0.5).clamp(0.0, 1.0);
                    ui.multiply_opacity(fade);
                    ui.set_width(CARD_W);
                    egui::ScrollArea::vertical()
                        .id_salt("ink-card-scroll")
                        .max_height(max_h - 28.0)
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| body(ui, Part::Drawer, 0.0));
                });
        });
    bar.union(card.response.rect)
}
