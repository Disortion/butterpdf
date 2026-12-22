//! Chrome: a top strip (open, zoom cluster, title, find, theme, print)
//! and two floating ledges at the bottom of the board. **Ink docks left**
//! (the pen; a press expands the palette: tools and shapes, colours,
//! sizes, clear, done); **the page dial docks right** (small, tap it for the
//! keypad).
//!
//! A presenter at a board draws with one hand and turns pages with the
//! other, so the two jobs never share one strip — and every target stays
//! sized for fingers and pen tips (44 px+). The **page dial** leads the
//! right ledge: tap it and a keypad opens above it, so jumping to page
//! 128 needs neither a physical keyboard nor Windows' touch keyboard
//! (which egui text fields never summon). A real keyboard works too:
//! click the dial (or press Ctrl+G), type digits, press Enter.

use egui::{
    Align, Align2, Color32, Layout, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::ink::InkStyle;
use crate::ui::inkbar::{self, InkBarAction};
use crate::ui::motion;
use crate::ui::segmented::segmented;
use crate::ui::theme::{Theme, DIAL_SIZE, TOP_STRIP_HEIGHT};

/// Below this canvas width the ledges hug the screen edges more tightly.
const NARROW_WIDTH: f32 = 480.0;
/// Padding and stroke around the page dial (8 + 8 margin, 1 + 1 stroke).
const DIAL_FRAME: f32 = 18.0;
/// Clear space kept between the palette and the page dial.
const LEDGE_GAP: f32 = 16.0;

/// Everything the toolbar can ask the app to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ToolbarAction {
    Open,
    Share,
    SearchToggle(bool),
    /// Open the settings page (themes, rendering switches).
    Settings,
    /// Show/hide the whiteboard surface.
    BoardToggle,
    PageEnter(usize),
    PrevPage,
    NextPage,
    ZoomIn,
    ZoomOut,
    /// Back to 100 %.
    ActualSize,
    FitWidth,
    FitPage,
    InkClear,
    /// Step the ink back / forward (top strip and Ctrl+Z / Ctrl+Y).
    Undo,
    Redo,
    /// The pen button: expand the palette / put the tool away.
    PenButton,
    /// "Done" in the palette: close it and keep drawing.
    InkDone,
}

/// Single dispatcher callback (avoids overlapping `&mut self` borrows).
pub struct ToolbarCtx<'a> {
    pub on_action: &'a mut dyn FnMut(ToolbarAction),
}

/// The ink state the left ledge edits: the style in use plus the slot for
/// the palette-level action (clear / done), if one fires this frame.
pub struct LedgeInk<'a> {
    pub style: &'a mut InkStyle,
    pub action: &'a mut Option<InkBarAction>,
}

#[derive(Default)]
pub struct ToolbarState {
    /// The keypad above the dial is showing.
    pub keypad_open: bool,
    /// Digits typed so far (empty = nothing typed yet).
    pub keypad_value: String,
}

impl ToolbarState {
    pub fn open_keypad(&mut self) {
        self.keypad_open = true;
        self.keypad_value.clear();
    }

    pub fn close_keypad(&mut self) {
        self.keypad_open = false;
        self.keypad_value.clear();
    }

    /// Append a digit, respecting the page count's width and leading zeros.
    pub fn push_digit(&mut self, digit: char, pages: usize) {
        if !digit.is_ascii_digit() {
            return;
        }
        let max_len = pages.max(1).to_string().len();
        if self.keypad_value.len() >= max_len || (self.keypad_value.is_empty() && digit == '0') {
            return;
        }
        self.keypad_value.push(digit);
    }

    pub fn backspace(&mut self) {
        self.keypad_value.pop();
    }

    /// The zero-based page the typed digits name, if they name one.
    pub fn target(&self, pages: usize) -> Option<usize> {
        page_index_from_input(&self.keypad_value, pages)
    }
}

/// What the ledge needs to know about the document and the ink.
#[derive(Clone, Copy)]
pub struct LedgeView {
    pub page: usize,
    pub pages: usize,
    /// A drawing tool is active (palette may be open or closed).
    pub ink_on: bool,
    /// The palette is expanded over the page.
    pub palette_open: bool,
    /// Colour of the active ink, for the pen button's background.
    pub ink_color: Color32,
    /// The ink bar has stepped aside (a tap on the page with ink off).
    pub bar_hidden: bool,
}

// ---------------------------------------------------------------------------
// Top strip
// ---------------------------------------------------------------------------

/// What the top strip needs to know besides its inputs: the find
/// panel's and the whiteboard's open state (both drive button looks),
/// and which surface the zoom / ink controls act on.
#[derive(Clone, Copy)]
pub struct TopState {
    pub search_open: bool,
    /// The whiteboard surface is on screen (the board button stays lit).
    pub board_on: bool,
    /// There is ink to step back over / forward again, on whichever
    /// surface is on screen (document or board).
    pub can_undo: bool,
    pub can_redo: bool,
    /// The zoom cluster has something to act on (a document or a board).
    pub can_zoom: bool,
}

/// Slim strip across the top: open, zoom cluster, undo / redo, title,
/// find, whiteboard, settings, print.
///
/// Zoom lives here — the board stays clean, the readout has room, and
/// the old right ledge shrank to the page dial alone. Buttons shrink
/// with the screen (48 px on a big board is enormous on a phone) and
/// the title yields first — reading it is what the title bar is for,
/// but on a phone the strip degrades gracefully instead of crowding.
pub fn show_top(
    ui: &mut egui::Ui,
    theme: &Theme,
    title: &str,
    st: TopState,
    zoom: f32,
    has_doc: bool,
    ctx: ToolbarCtx<'_>,
) {
    let search_open = st.search_open;
    let board_on = st.board_on;
    let can_zoom = st.can_zoom;
    let can_undo = st.can_undo;
    let can_redo = st.can_redo;
    // Button size tracks the strip: full-size on a board, compact on a
    // phone. 34 px is still an easy target; the strip is 48 tall so the
    // icons always clear it.
    let width = ui.available_width();
    let btn = if width < 900.0 { 34.0 } else { 44.0 };
    let show_fits = width > 640.0;
    let show_title = width > 520.0;

    ui.set_min_height(TOP_STRIP_HEIGHT);

    // Phones: ten buttons never fit side by side, so the strip becomes a
    // sideways-scrolling row (drag it) with the most-used controls first
    // and nothing drawn on top of anything else.
    if width < 520.0 {
        let mut act = |a: ToolbarAction| (ctx.on_action)(a);
        egui::ScrollArea::horizontal()
            .id_salt("butterpdf-top-strip")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    icon_button(ui, theme, Icon::Open, "Open a PDF", btn, true, || {
                        act(ToolbarAction::Open);
                    });
                    if surface_switch(ui, theme, board_on, btn) {
                        act(ToolbarAction::BoardToggle);
                    }
                    icon_button(ui, theme, Icon::Undo, "Undo", btn, can_undo, || {
                        act(ToolbarAction::Undo);
                    });
                    icon_button(ui, theme, Icon::Redo, "Redo", btn, can_redo, || {
                        act(ToolbarAction::Redo);
                    });
                    icon_button(ui, theme, Icon::ZoomOut, "Zoom out", btn, can_zoom, || {
                        act(ToolbarAction::ZoomOut);
                    });
                    let pct = format!("{:.0}%", zoom * 100.0);
                    let pct_galley = ui.painter().layout_no_wrap(
                        pct.clone(),
                        egui::FontId::proportional(13.0),
                        theme.bar_text,
                    );
                    let pct_button =
                        egui::Button::new(RichText::new(pct).size(13.0).color(theme.bar_text))
                            .fill(Color32::TRANSPARENT)
                            .corner_radius(8)
                            .min_size(egui::vec2(pct_galley.size().x + 12.0, btn));
                    if ui
                        .add_enabled(can_zoom, pct_button)
                        .on_hover_text("Actual size (100%)")
                        .clicked()
                    {
                        act(ToolbarAction::ActualSize);
                    }
                    icon_button(ui, theme, Icon::ZoomIn, "Zoom in", btn, can_zoom, || {
                        act(ToolbarAction::ZoomIn);
                    });
                    icon_button(ui, theme, Icon::FitWidth, "Fit width", btn, has_doc, || {
                        act(ToolbarAction::FitWidth);
                    });
                    icon_button(ui, theme, Icon::FitPage, "Fit page", btn, has_doc, || {
                        act(ToolbarAction::FitPage);
                    });
                    let (icon, tip) = if search_open {
                        (Icon::Close, "Close find")
                    } else {
                        (Icon::Search, "Find in document")
                    };
                    let fill = if search_open {
                        theme.accent.gamma_multiply(0.35)
                    } else {
                        Color32::TRANSPARENT
                    };
                    if icons::button(ui, icon, theme.bar_text, fill, btn, has_doc)
                        .on_hover_text(tip)
                        .clicked()
                    {
                        act(ToolbarAction::SearchToggle(!search_open));
                    }
                    icon_button(ui, theme, Icon::Share, "Share", btn, has_doc, || {
                        act(ToolbarAction::Share);
                    });
                    icon_button(ui, theme, Icon::Settings, "Settings", btn, true, || {
                        act(ToolbarAction::Settings);
                    });
                });
            });
        return;
    }

    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let mut act = |a: ToolbarAction| (ctx.on_action)(a);
        icon_button(
            ui,
            theme,
            Icon::Open,
            "Open a PDF (Ctrl+O)",
            btn,
            true,
            || {
                act(ToolbarAction::Open);
            },
        );

        // Zoom + fit cluster: − % + (fit buttons only when there is room).
        icon_button(
            ui,
            theme,
            Icon::ZoomOut,
            "Zoom out (Ctrl+Minus)",
            btn,
            can_zoom,
            || {
                act(ToolbarAction::ZoomOut);
            },
        );
        let pct = format!("{:.0}%", zoom * 100.0);
        // Size the readout to its text instead of a fixed 52 px that
        // clips "1000%" and wastes space on "5%".
        let pct_galley = ui.painter().layout_no_wrap(
            pct.clone(),
            egui::FontId::proportional(13.0),
            theme.bar_text,
        );
        let pct_w = pct_galley.size().x + 16.0;
        let pct_button = egui::Button::new(RichText::new(pct).size(13.0).color(theme.bar_text))
            .fill(Color32::TRANSPARENT)
            .corner_radius(8)
            .min_size(egui::vec2(pct_w, btn));
        if ui
            .add_enabled(can_zoom, pct_button)
            .on_hover_text("Actual size (100%)")
            .clicked()
        {
            act(ToolbarAction::ActualSize);
        }
        icon_button(
            ui,
            theme,
            Icon::ZoomIn,
            "Zoom in (Ctrl+Plus)",
            btn,
            can_zoom,
            || {
                act(ToolbarAction::ZoomIn);
            },
        );
        if show_fits {
            icon_button(ui, theme, Icon::FitWidth, "Fit width", btn, has_doc, || {
                act(ToolbarAction::FitWidth);
            });
            icon_button(ui, theme, Icon::FitPage, "Fit page", btn, has_doc, || {
                act(ToolbarAction::FitPage);
            });
        }

        // Ink history sits up here with the other document controls, so
        // the ink palette stays just for choosing what to draw with.
        icon_button(
            ui,
            theme,
            Icon::Undo,
            "Undo last ink change (Ctrl+Z)",
            btn,
            can_undo,
            || {
                act(ToolbarAction::Undo);
            },
        );
        icon_button(
            ui,
            theme,
            Icon::Redo,
            "Redo last undone change (Ctrl+Y)",
            btn,
            can_redo,
            || {
                act(ToolbarAction::Redo);
            },
        );

        // Right-hand group first, so the title can take whatever is left.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.add_space(6.0);
            icon_button(
                ui,
                theme,
                Icon::Share,
                "Share (Ctrl+P)",
                btn,
                has_doc,
                || {
                    act(ToolbarAction::Share);
                },
            );
            // Find only makes sense on a document; the board has no text
            // layer to search.
            let (icon, tip) = if search_open {
                (Icon::Close, "Close find (Esc)")
            } else {
                (Icon::Search, "Find in document (Ctrl+F)")
            };
            let fill = if search_open {
                theme.accent.gamma_multiply(0.35)
            } else {
                Color32::TRANSPARENT
            };
            if icons::button(ui, icon, theme.bar_text, fill, btn, has_doc)
                .on_hover_text(tip)
                .clicked()
            {
                act(ToolbarAction::SearchToggle(!search_open));
            }
            // The whiteboard: a full writing surface with no PDF behind
            // it. It works on the empty screen too, so it is never
            // disabled: one tap from any state to a clean board. A pill
            // switch (PDF / Whiteboard); Ctrl+B still flips it.
            if surface_switch(ui, theme, board_on, btn) {
                act(ToolbarAction::BoardToggle);
            }
            // Themes moved off the strip into the settings page; the
            // gear opens it (themes, rendering switches).
            icon_button(
                ui,
                theme,
                Icon::Settings,
                "Settings — themes & rendering (Ctrl+,)",
                btn,
                true,
                || {
                    act(ToolbarAction::Settings);
                },
            );
            if show_title {
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let color = if has_doc || board_on {
                        theme.bar_text
                    } else {
                        theme.bar_text_muted
                    };
                    ui.add(
                        egui::Label::new(RichText::new(title).color(color).size(16.0)).truncate(),
                    );
                });
            }
        });
    });
}

// ---------------------------------------------------------------------------
// Ledges
// ---------------------------------------------------------------------------

/// A thin, even separator between control groups on a ledge.
fn sep(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(2.0);
}

/// Floating ledges at the bottom of `canvas`, plus the keypad when open.
///
/// The left ledge carries the pen: one press expands the palette (tools,
/// colours, sizes, clear) with a pinned Done; Done closes it and
/// drawing begins; the press toggles in the other direction too. The pen
/// button's background is the ink's colour, so the chosen colour reads
/// at a glance across the board. The right ledge is the page dial only,
/// tucked into the corner.
///
/// Returns the screen rects of the ledges (and the keypad when
/// open) so the viewer can refuse to start strokes on them: drawing
/// stays live with the palette open — you tap a chip with one hand and
/// keep annotating with the other; only presses ON the floating chrome
/// are eaten, so a stroke never lands under a button.
pub fn show_ledge(
    ctx: &egui::Context,
    canvas: Rect,
    theme: &Theme,
    st: &mut ToolbarState,
    view: LedgeView,
    ink: LedgeInk<'_>,
    mut hctx: ToolbarCtx<'_>,
) -> Vec<Rect> {
    let margin = if canvas.width() < NARROW_WIDTH {
        8.0
    } else {
        16.0
    };
    let mut dial_rect = Rect::NOTHING;
    let mut floating = Vec::new();

    // -- Left ledge: the pen, and the palette while it is expanded --
    // Wide screens lay the palette out in a row; phones stand it up in a
    // tall column so it never fights the page dial for width.
    let mut ink = ink;
    let left_rect = if canvas.width() < NARROW_WIDTH {
        ink_ledge_column(ctx, canvas, theme, margin, &view, &mut ink, &mut hctx)
    } else {
        ink_ledge_row(ctx, canvas, theme, margin, &view, &mut ink, &mut hctx)
    };

    // -- Right ledge: the page dial alone, on the corner --
    let right_anchor = Pos2::new(canvas.right() - margin, canvas.bottom() - margin);
    let nav_t = motion::slide_in(ctx, "ledge-nav", -0.3);
    let nav = egui::Area::new(egui::Id::unique("butterpdf-ledge-nav"))
        .order(egui::Order::Foreground)
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(right_anchor + egui::vec2(0.0, (1.0 - nav_t) * 70.0))
        .show(ctx, |ui| {
            ui.set_opacity(nav_t.clamp(0.0, 1.0));
            egui::Frame::new()
                .fill(theme.bar_bg)
                .stroke(Stroke::new(1.0, theme.hairline))
                .corner_radius(22)
                .inner_margin(Margin::symmetric(10, 8))
                .shadow(Theme::panel_shadow())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        dial_rect = page_dial(ui, theme, st, &view, &mut hctx);
                    });
                });
        });

    floating.push(left_rect);
    floating.push(nav.response.rect);
    // The ink's colour picker, open while the palette is.
    if !view.palette_open || view.bar_hidden {
        crate::ui::colorpicker::set_open(ctx, "ink", false);
    }
    let (picked, picker) = crate::ui::colorpicker::show(ctx, theme, "ink", ink.style.color, canvas);
    if let Some(c) = picked {
        ink.style.color = c;
    }
    floating.extend(picker);
    if st.keypad_open {
        let nav_top = nav.response.rect.top();
        let pad = keypad(ctx, theme, st, &view, dial_rect, nav_top, &mut hctx);
        floating.push(pad);
    }
    floating
}

/// The ink ledge on wide screens: pen, then the palette growing out in a row.
/// The bar and its chips are sized from one spring (see `inkbar::ledge_row`).
fn ink_ledge_row(
    ctx: &egui::Context,
    canvas: Rect,
    theme: &Theme,
    margin: f32,
    view: &LedgeView,
    ink: &mut LedgeInk<'_>,
    hctx: &mut ToolbarCtx<'_>,
) -> Rect {
    let spec = inkbar::Ledge {
        name: "doc",
        anchor: Pos2::new(canvas.left() + margin, canvas.bottom() - margin),
        presence: motion::present(ctx, "ledge-ink", !view.bar_hidden),
        open: motion::drawer(ctx, "ink-palette", view.palette_open),
        // Keep clear of the dial on the right.
        max_len: canvas.width() - 2.0 * margin - (DIAL_SIZE.x + DIAL_FRAME) - LEDGE_GAP,
    };
    inkbar::ledge_row(ctx, theme, spec, |ui, part, room| match part {
        inkbar::Part::Pen => {
            if inkbar::pen_button(ui, theme, view.ink_on, view.palette_open, view.ink_color) {
                (hctx.on_action)(ToolbarAction::PenButton);
            }
        }
        inkbar::Part::Drawer => {
            sep(ui);
            if let Some(a) = inkbar::chips(ui, theme, ink.style, room, inkbar::Surface::Document) {
                *ink.action = Some(a);
            }
            sep(ui);
            if inkbar::done_button(ui, theme) {
                *ink.action = Some(InkBarAction::Done);
            }
        }
    })
}

/// The ink ledge on phones: a tall column, the palette standing up above the
/// pen under the thumb.
fn ink_ledge_column(
    ctx: &egui::Context,
    canvas: Rect,
    theme: &Theme,
    margin: f32,
    view: &LedgeView,
    ink: &mut LedgeInk<'_>,
    hctx: &mut ToolbarCtx<'_>,
) -> Rect {
    let spec = inkbar::Ledge {
        name: "doc",
        anchor: Pos2::new(canvas.left() + margin, canvas.bottom() - margin),
        presence: motion::present(ctx, "ledge-ink", !view.bar_hidden),
        open: motion::drawer(ctx, "ink-palette", view.palette_open),
        max_len: canvas.height() - 2.0 * margin,
    };
    inkbar::ledge_column(ctx, theme, spec, |ui, part, room| match part {
        inkbar::Part::Pen => {
            if inkbar::pen_button(ui, theme, view.ink_on, view.palette_open, view.ink_color) {
                (hctx.on_action)(ToolbarAction::PenButton);
            }
        }
        inkbar::Part::Drawer => {
            if inkbar::done_button(ui, theme) {
                *ink.action = Some(InkBarAction::Done);
            }
            if let Some(a) =
                inkbar::chips_column(ui, theme, ink.style, room, inkbar::Surface::Document)
            {
                *ink.action = Some(a);
            }
            ui.separator();
        }
    })
}

/// The page indicator: current page in semibold, count in muted grey.
/// Returns its rectangle (the keypad hangs above it).
fn page_dial(
    ui: &mut egui::Ui,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    hctx: &mut ToolbarCtx<'_>,
) -> Rect {
    let (rect, resp) = ui.allocate_exact_size(DIAL_SIZE, Sense::click());
    if resp.clicked() {
        if st.keypad_open {
            st.close_keypad();
        } else {
            st.open_keypad();
        }
    }
    let hovered = resp.hovered();
    let _ = resp.on_hover_text("Go to page (Ctrl+G)");

    let typing = st.keypad_open && !st.keypad_value.is_empty();
    let invalid = typing && st.target(view.pages).is_none();
    let painter = ui.painter();
    painter.rect_filled(rect, 12, theme.dial_bg);
    if st.keypad_open {
        painter.rect_stroke(rect, 12, Stroke::new(2.0, theme.accent), StrokeKind::Inside);
    } else if hovered {
        painter.rect_stroke(
            rect,
            12,
            Stroke::new(1.0, theme.hairline),
            StrokeKind::Inside,
        );
    }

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
    // Measure both texts, then centre the pair as one unit: the number
    // and "of N" read as a single line instead of at fixed offsets from
    // the left edge (which the compact dial no longer fits).
    let painter = ui.painter();
    let number_galley = painter.layout_no_wrap(
        number,
        egui::FontId::new(22.0, uifont::semibold()),
        number_color,
    );
    let of_galley = painter.layout_no_wrap(
        format!("/ {}", view.pages),
        egui::FontId::new(13.0, egui::FontFamily::Proportional),
        theme.bar_text_muted,
    );
    let gap = 5.0;
    let total_w = number_galley.size().x + gap + of_galley.size().x;
    let x0 = rect.center().x - total_w / 2.0;
    let mid = rect.center().y;
    // galley() takes the top-left of the text block.
    let number_top = Pos2::new(x0, mid - number_galley.size().y / 2.0);
    let of_top = Pos2::new(
        x0 + number_galley.size().x + gap,
        mid + 2.0 - of_galley.size().y / 2.0,
    );
    painter.galley(number_top, number_galley, Color32::WHITE);
    painter.galley(of_top, of_galley, Color32::WHITE);

    // Keyboard: digits, Backspace, Enter, Esc.
    if st.keypad_open {
        handle_keys(ui.ctx(), st, view.pages, hctx);
    }
    rect
}

fn handle_keys(
    ctx: &egui::Context,
    st: &mut ToolbarState,
    pages: usize,
    hctx: &mut ToolbarCtx<'_>,
) {
    let events = ctx.input(|i| i.events.clone());
    for ev in events {
        match ev {
            egui::Event::Text(text) => {
                for c in text.chars() {
                    st.push_digit(c, pages);
                }
            }
            egui::Event::Key {
                key, pressed: true, ..
            } => match key {
                egui::Key::Backspace => st.backspace(),
                egui::Key::Enter => commit(st, pages, hctx),
                egui::Key::Escape => st.close_keypad(),
                _ => {}
            },
            _ => {}
        }
    }
}

fn commit(st: &mut ToolbarState, pages: usize, hctx: &mut ToolbarCtx<'_>) {
    if let Some(index) = st.target(pages) {
        (hctx.on_action)(ToolbarAction::PageEnter(index));
        st.close_keypad();
    }
}

/// Number pad that floats above the dial. Returns its screen rect.
fn keypad(
    ctx: &egui::Context,
    theme: &Theme,
    st: &mut ToolbarState,
    view: &LedgeView,
    dial: Rect,
    ledge_top: f32,
    hctx: &mut ToolbarCtx<'_>,
) -> Rect {
    const KEY: egui::Vec2 = egui::vec2(76.0, 56.0);
    let valid = st.target(view.pages).is_some();

    let t = motion::slide_in(ctx, "keypad", 0.0);
    let area = egui::Area::new(egui::Id::unique("butterpdf-keypad"))
        .order(egui::Order::Foreground)
        .pivot(Align2::CENTER_BOTTOM)
        .fixed_pos(Pos2::new(
            dial.center().x,
            ledge_top - 10.0 + (1.0 - t) * 30.0,
        ))
        .show(ctx, |ui| {
            ui.set_opacity(t.clamp(0.0, 1.0));
            egui::Frame::new()
                .fill(theme.bar_bg)
                .stroke(Stroke::new(1.0, theme.hairline))
                .corner_radius(20)
                .inner_margin(Margin::same(12))
                .shadow(Theme::panel_shadow())
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    ui.label(
                        RichText::new(format!("Pages 1 to {}", view.pages))
                            .size(13.0)
                            .color(theme.bar_text_muted),
                    );
                    for row in [["1", "2", "3"], ["4", "5", "6"], ["7", "8", "9"]] {
                        ui.horizontal(|ui| {
                            for label in row {
                                if key_button(ui, theme, label, KEY, true).clicked() {
                                    st.push_digit(label.chars().next().unwrap_or('0'), view.pages);
                                }
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        let can_delete = !st.keypad_value.is_empty();
                        if icon_key(
                            ui,
                            theme,
                            Icon::Backspace,
                            KEY,
                            can_delete,
                            theme.key_bg,
                            theme.bar_text,
                        )
                        .on_hover_text("Delete")
                        .clicked()
                        {
                            st.backspace();
                        }
                        if key_button(ui, theme, "0", KEY, true).clicked() {
                            st.push_digit('0', view.pages);
                        }
                        if icon_key(
                            ui,
                            theme,
                            Icon::Done,
                            KEY,
                            valid,
                            if valid { theme.accent } else { theme.key_bg },
                            if valid {
                                theme.on_accent
                            } else {
                                theme.bar_text_muted
                            },
                        )
                        .on_hover_text("Go to page")
                        .clicked()
                        {
                            commit(st, view.pages, hctx);
                        }
                    });
                });
        });

    // A press anywhere else dismisses the keypad.
    let keypad_rect = area.response.rect;
    let pressed_outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !keypad_rect.contains(p) && !dial.contains(p))
    });
    if pressed_outside {
        st.close_keypad();
    }
    keypad_rect
}

fn key_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    size: egui::Vec2,
    enabled: bool,
) -> egui::Response {
    let text = RichText::new(label)
        .size(if label.len() == 1 { 24.0 } else { 15.0 })
        .color(theme.bar_text);
    ui.add_enabled(
        enabled,
        egui::Button::new(text)
            .fill(theme.key_bg)
            .corner_radius(12)
            .min_size(size),
    )
}

/// A keypad key that carries a Lucide icon instead of a digit (Delete,
/// Go). Painted like `key_button`: quiet tile, tint on press, accent
/// fill reserved for the action key. Chain `on_hover_text` on the
/// response for the tooltip.
fn icon_key(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    size: egui::Vec2,
    enabled: bool,
    fill: Color32,
    icon_col: Color32,
) -> egui::Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if resp.hovered() || resp.is_pointer_button_down_on() {
            theme.hairline
        } else {
            fill
        };
        p.rect_filled(rect, 12, bg);
        let c = if enabled {
            icon_col
        } else {
            icon_col.gamma_multiply(0.4)
        };
        icons::paint(ui, icon, rect.center(), size.y * 0.22, c);
    }
    resp
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Parse the dial's digits into a zero-based page index.
pub fn page_index_from_input(input: &str, pages: usize) -> Option<usize> {
    let page = input.parse::<usize>().ok()?;
    if page == 0 || page > pages {
        None
    } else {
        Some(page - 1)
    }
}

/// Icon button; greyed out and inert when not `enabled`. `on_click` fires
/// when enabled and clicked (kept as a closure to stay under clippy's
/// argument limit).
fn icon_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    tooltip: &str,
    size: f32,
    enabled: bool,
    on_click: impl FnOnce(),
) {
    let r = icons::button(
        ui,
        icon,
        theme.bar_text,
        Color32::TRANSPARENT,
        size,
        enabled,
    )
    .on_hover_text(tooltip);
    if enabled && r.clicked() {
        on_click();
    }
}

/// The PDF / Whiteboard switch: the sliding pill, sized to the strip's
/// buttons. Returns `true` when the user tapped the surface that is not
/// showing.
fn surface_switch(ui: &mut egui::Ui, theme: &Theme, board_on: bool, btn: f32) -> bool {
    let width = if btn < 40.0 { 190.0 } else { 230.0 };
    segmented(
        ui,
        theme,
        "surface-switch",
        &["PDF", "Whiteboard"],
        usize::from(board_on),
        egui::vec2(width, btn),
    )
    .is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_input_accepts_only_existing_pages() {
        assert_eq!(page_index_from_input("1", 10), Some(0));
        assert_eq!(page_index_from_input("10", 10), Some(9));
        assert_eq!(page_index_from_input("0", 10), None);
        assert_eq!(page_index_from_input("11", 10), None);
        assert_eq!(page_index_from_input("", 10), None);
    }

    #[test]
    fn keypad_limits_digits_to_the_page_count_width() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        for c in "0128999".chars() {
            st.push_digit(c, 240);
        }
        assert_eq!(st.keypad_value, "128", "no leading zero, at most 3 digits");
        assert_eq!(st.target(240), Some(127));
        st.backspace();
        assert_eq!(st.keypad_value, "12");
    }

    #[test]
    fn keypad_rejects_pages_that_do_not_exist() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        for c in "999".chars() {
            st.push_digit(c, 240);
        }
        assert_eq!(st.target(240), None, "999 is past the last page");
        st.close_keypad();
        assert!(st.keypad_value.is_empty() && !st.keypad_open);
    }

    #[test]
    fn non_digits_are_ignored() {
        let mut st = ToolbarState::default();
        st.open_keypad();
        st.push_digit('x', 50);
        st.push_digit('-', 50);
        assert!(st.keypad_value.is_empty());
    }
}
