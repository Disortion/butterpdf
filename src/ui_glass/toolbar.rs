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

use egui::{Align2, Color32, Margin, Pos2, Rect, RichText, Sense};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::inkbar::InkBarAction;
use crate::ui::motion;
use crate::ui::theme::{Theme, DIAL_SIZE};
use crate::ui_glass::inkbar;

/// Below this canvas width the ledges hug the screen edges more tightly.
const NARROW_WIDTH: f32 = 480.0;
/// Padding and stroke around the page dial (8 + 8 margin, 1 + 1 stroke).
const DIAL_FRAME: f32 = 18.0;
/// Clear space kept between the palette and the page dial.
const LEDGE_GAP: f32 = 16.0;

// Every action, state struct and the keypad logic are shared with the
// classic interface; only the ledge drawing below is glass.
pub use crate::ui::toolbar::{
    page_index_from_input, LedgeInk, LedgeView, ToolbarAction, ToolbarCtx, ToolbarState, TopState,
};

fn sep(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    ui.separator();
    ui.add_space(2.0);
}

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
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_opacity(nav_t.clamp(0.0, 1.0));
            butterglass::Glass::new(super::chrome(theme).with_corner_radius(22.0))
                .inner_margin(Margin::symmetric(10, 8))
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
    let _ = resp.on_hover_text("Go to page (Ctrl+G)");

    let typing = st.keypad_open && !st.keypad_value.is_empty();
    let invalid = typing && st.target(view.pages).is_none();
    let style = super::chrome(theme).with_corner_radius(12.0);
    butterglass::paint_glass(
        ui,
        rect,
        &if st.keypad_open {
            style.with_tint(super::lens::selected(theme))
        } else {
            style
        },
    );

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
        // The dial sits in the bottom-right corner: a pad centred on it
        // would hang off the side of the screen. Hang it from the dial's
        // right edge instead, and keep it inside the screen whatever the
        // size.
        .pivot(Align2::RIGHT_BOTTOM)
        .fixed_pos(Pos2::new(
            (dial.right() + 10.0).min(ctx.input(|i| i.content_rect()).right() - 8.0),
            ledge_top - 10.0 + (1.0 - t) * 30.0,
        ))
        .constrain(true)
        .show(ctx, |ui| {
            ui.set_opacity(t.clamp(0.0, 1.0));
            butterglass::Glass::new(super::chrome(theme).with_corner_radius(20.0))
                .inner_margin(Margin::same(12))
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
        if enabled {
            let lit = (fill.a() != 0).then(|| super::lens::selected(theme));
            super::lens::highlight(ui, &resp, rect, 12.0, theme, lit);
        }
        let c = if enabled {
            icon_col
        } else {
            icon_col.gamma_multiply(0.4)
        };
        icons::paint(ui, icon, rect.center(), size.y * 0.22, c);
    }
    resp
}
