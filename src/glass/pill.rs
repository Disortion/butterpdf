//! The floating tool pill on glass: the controls the old top bar carried,
//! shown as a strip of liquid glass near the top of the screen — open,
//! undo, redo, zoom, find and a ⋯ button whose card carries the PDF /
//! Whiteboard switch, share and settings. Tapping the page puts the pill
//! away; with no page open it always shows.

use egui::Color32;
use rust_glass::geometry::{Rect, Vec2};
use rust_glass::prelude::*;

use crate::ui::icons::Icon;
use crate::ui::theme::Theme;
use crate::ui::toolbar::{ToolbarAction, TopState};

use super::icons::{button as icon_button, paint as icon};
use super::theme::{gc, log_rect};

/// Button size, gaps and the pill's measurements, in points.
const BTN: f32 = 40.0;
const GAP: f32 = 2.0;
const PAD_X: f32 = 8.0;
const PAD_Y: f32 = 6.0;
const HEIGHT: f32 = BTN + 2.0 * PAD_Y;
const ZOOM_W: f32 = 64.0;
/// Open, undo, redo, find and ⋯ are buttons; the zoom readout is wider.
const WIDTH: f32 = 2.0 * PAD_X + 5.0 * BTN + ZOOM_W + 5.0 * GAP;
/// Distance from the top edge of the screen.
const TOP: f32 = 10.0;
/// Where content that sits under the pill may begin (the pill's bottom
/// edge plus a gap), so panels never start beneath it.
pub const CLEAR: f32 = TOP + HEIGHT + 10.0;
/// The card under the pill.
const CARD_PAD: f32 = 14.0;
const ROW_H: f32 = 46.0;
/// The zoom card: the − NN% + row and three fit rows.
const ZOOM_CARD_H: f32 = 4.0 * ROW_H + 2.0 * CARD_PAD;
/// The ⋯ card: title, the surface switch, share and settings.
const MORE_CARD_H: f32 = 22.0 + 6.0 + 44.0 + 6.0 + 2.0 * ROW_H + 2.0 * CARD_PAD;

/// Which card hangs under the pill, if any.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Menu {
    #[default]
    None,
    Zoom,
    More,
}

/// The pill's remembered state (the open card).
#[derive(Default)]
pub struct PillState {
    pub menu: Menu,
}

/// What the pill shows and acts on.
pub struct PillView<'a> {
    /// The document or board name, shown at the top of the ⋯ card.
    pub title: &'a str,
    pub st: TopState,
    pub zoom: f32,
    /// A PDF is open (share and fit modes need one).
    pub has_doc: bool,
}

/// Draw the pill (and its card, when open). Returns the screen rects of
/// everything drawn (so the viewer refuses strokes under them), and
/// whether a tap that dismissed a card must be swallowed rather than
/// treated as "show / hide the chrome".
pub fn show(
    ctx: &mut Context,
    theme: &Theme,
    visible: bool,
    view: PillView<'_>,
    st: &mut PillState,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> (Vec<Rect>, bool) {
    let presence = ctx.animate_bool(Id::new("tool-pill"), visible, Tuning::SMOOTH);
    if !visible {
        st.menu = Menu::None;
    }
    if presence <= 0.002 {
        return (Vec::new(), false);
    }
    let mut swallowed = false;

    let screen = ctx.screen;
    let slide = -(1.0 - presence) * (HEIGHT + TOP + 24.0);
    // Wide or landscape screens: tucked into the top-left corner, out of
    // the way of the page. Portrait phones: centred under the thumb.
    let corner = screen.width() > screen.height() || screen.width() >= 700.0;
    let x0 = if corner {
        screen.min.x + 12.0
    } else {
        (screen.center().x - WIDTH / 2.0).max(screen.min.x + 4.0)
    };
    let pill = Rect::from_min_size(vec2(x0, TOP + slide), vec2(WIDTH, HEIGHT));
    let mut menu = st.menu;

    let mut open_clicked = false;
    let mut find_clicked = false;
    let mut zoom_clicked = false;
    let mut more_clicked = false;
    Panel::new("glass-tool-pill", pill)
        .order(Order::Window)
        .padding(PAD_Y)
        .corner(HEIGHT / 2.0)
        .adaptive()
        .show(ctx, |ui| {
            ui.spacing = GAP;
            ui.horizontal(|ui| {
                let r = icon_button(
                    ui,
                    theme,
                    Icon::Open,
                    theme.bar_text,
                    Color32::TRANSPARENT,
                    BTN,
                    true,
                    BTN / 2.0,
                );
                log_rect("open", r.rect);
                open_clicked = r.clicked();
                if icon_button(
                    ui,
                    theme,
                    Icon::Undo,
                    theme.bar_text,
                    Color32::TRANSPARENT,
                    BTN,
                    view.st.can_undo,
                    BTN / 2.0,
                )
                .clicked()
                {
                    on_action(ToolbarAction::Undo);
                }
                if icon_button(
                    ui,
                    theme,
                    Icon::Redo,
                    theme.bar_text,
                    Color32::TRANSPARENT,
                    BTN,
                    view.st.can_redo,
                    BTN / 2.0,
                )
                .clicked()
                {
                    on_action(ToolbarAction::Redo);
                }
                zoom_clicked =
                    zoom_readout(ui, theme, view.zoom, view.st.can_zoom, menu == Menu::Zoom);
                let find_icon = if view.st.search_open {
                    Icon::Close
                } else {
                    Icon::Search
                };
                let find_fill = if view.st.search_open {
                    theme.accent.gamma_multiply(0.30)
                } else {
                    Color32::TRANSPARENT
                };
                find_clicked = icon_button(
                    ui,
                    theme,
                    find_icon,
                    theme.bar_text,
                    find_fill,
                    BTN,
                    view.has_doc,
                    BTN / 2.0,
                )
                .clicked();
                let more = more_button(ui, theme, menu == Menu::More);
                log_rect("more", more.rect);
                more_clicked = more.clicked();
            });
        });
    if open_clicked {
        on_action(ToolbarAction::Open);
        menu = Menu::None;
    }
    if zoom_clicked {
        menu = if menu == Menu::Zoom {
            Menu::None
        } else {
            Menu::Zoom
        };
    }
    if find_clicked {
        on_action(ToolbarAction::SearchToggle(!view.st.search_open));
        menu = Menu::None;
    }
    if more_clicked {
        menu = if menu == Menu::More {
            Menu::None
        } else {
            Menu::More
        };
    }

    let mut rects = vec![pill];
    if menu != Menu::None {
        let card_anchor = vec2(pill.min.x, pill.max.y + 8.0);
        let card_rect = match menu {
            Menu::Zoom => {
                let h = ZOOM_CARD_H;
                let r = Rect::from_min_size(card_anchor, vec2(WIDTH, h));
                zoom_card(ctx, theme, &view, r, on_action);
                r
            }
            Menu::More => {
                let r = Rect::from_min_size(card_anchor, vec2(WIDTH, MORE_CARD_H));
                more_card(ctx, theme, &view, r, on_action);
                r
            }
            Menu::None => unreachable!(),
        };
        rects.push(card_rect);
        // A press anywhere else puts the card away — and that tap must
        // not also hide the pill.
        if menu == st.menu {
            let outside = ctx.input.pressed
                && ctx
                    .input
                    .pointer
                    .is_some_and(|p| !rects.iter().any(|r| r.contains(p)));
            if outside {
                menu = Menu::None;
                swallowed = true;
            }
        }
    }
    st.menu = menu;
    (rects, swallowed)
}

/// The zoom percentage, tappable: opens the zoom card.
fn zoom_readout(ui: &mut Ui, theme: &Theme, zoom: f32, enabled: bool, open: bool) -> bool {
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let resp = ui.allocate_response(vec2(ZOOM_W, BTN), sense);
    {
        let mut p = ui.painter();
        let fill = if open {
            theme.accent.gamma_multiply(0.30)
        } else if enabled && (resp.hovered || resp.held) {
            theme.hairline
        } else {
            Color32::TRANSPARENT
        };
        if fill.a() > 0 {
            p.fill(resp.rect, BTN / 2.0, gc(fill));
        }
    }
    let color = if enabled {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    let text = ui.layout_text(
        &format!("{:.0}%", zoom * 100.0),
        &TextStyle::new(13.5).weight(Weight::Semibold),
    );
    let mut p = ui.painter();
    p.text(
        vec2(
            resp.rect.center().x - text.size.x / 2.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(color),
    );
    enabled && resp.clicked()
}

/// Three dots: the menu with everything else.
fn more_button(ui: &mut Ui, theme: &Theme, open: bool) -> Response {
    let resp = ui.allocate_response(Vec2::splat(BTN), Sense::Click);
    let mut p = ui.painter();
    if open {
        super::theme::circle(
            &mut p,
            resp.rect.center(),
            BTN / 2.0,
            gc(theme.accent.gamma_multiply(0.30)),
        );
    } else if resp.hovered || resp.held {
        super::theme::circle(&mut p, resp.rect.center(), BTN / 2.0, gc(theme.hairline));
    }
    for dx in [-7.0, 0.0, 7.0] {
        super::theme::circle(
            &mut p,
            vec2(resp.rect.center().x + dx, resp.rect.center().y),
            2.2,
            gc(theme.bar_text),
        );
    }
    resp
}

/// A full-width tappable row with an icon and a label. Returns its
/// response; the caller decides what it did.
fn menu_row(ui: &mut Ui, theme: &Theme, glyph: Icon, label: &str, enabled: bool) -> Response {
    let width = ui.available_width();
    let sense = if enabled { Sense::Click } else { Sense::Hover };
    let resp = ui.allocate_response(vec2(width, ROW_H), sense);
    let mut p = ui.painter();
    if enabled && (resp.hovered || resp.held) {
        p.fill(resp.rect, Corner::Radius(14.0), gc(theme.hairline));
    }
    let color = if enabled {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    icon(
        &mut p,
        glyph,
        vec2(resp.rect.min.x + 26.0, resp.rect.center().y),
        9.5,
        color,
    );
    drop(p);
    let text = ui.layout_text(label, &TextStyle::new(15.5));
    let mut p = ui.painter();
    p.text(
        vec2(
            resp.rect.min.x + 52.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(color),
    );
    resp
}

fn zoom_card(
    ctx: &mut Context,
    theme: &Theme,
    view: &PillView<'_>,
    rect: Rect,
    on_action: &mut dyn FnMut(ToolbarAction),
) {
    let can_zoom = view.st.can_zoom;
    Panel::new("glass-zoom-card", rect)
        .order(Order::Window)
        .adaptive()
        .padding(CARD_PAD)
        .show(ctx, |ui| {
            // −  NN%  +  on one row.
            let inner_w = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing = 0.0;
                if icon_button(
                    ui,
                    theme,
                    Icon::ZoomOut,
                    theme.bar_text,
                    Color32::TRANSPARENT,
                    ROW_H,
                    can_zoom,
                    ROW_H * 0.3,
                )
                .clicked()
                {
                    on_action(ToolbarAction::ZoomOut);
                }
                let readout = ui.allocate_response(
                    vec2((inner_w - 2.0 * ROW_H).max(40.0), ROW_H),
                    Sense::Hover,
                );
                let pct = ui.layout_text(
                    &format!("{:.0}%", view.zoom * 100.0),
                    &TextStyle::new(18.0).weight(Weight::Semibold),
                );
                let mut p = ui.painter();
                p.text(
                    vec2(
                        readout.rect.center().x - pct.size.x / 2.0,
                        readout.rect.center().y - pct.size.y / 2.0,
                    ),
                    &pct,
                    gc(theme.bar_text),
                );
                if icon_button(
                    ui,
                    theme,
                    Icon::ZoomIn,
                    theme.bar_text,
                    Color32::TRANSPARENT,
                    ROW_H,
                    can_zoom,
                    ROW_H * 0.3,
                )
                .clicked()
                {
                    on_action(ToolbarAction::ZoomIn);
                }
            });
            if menu_row(ui, theme, Icon::File, "Actual size", can_zoom).clicked() {
                on_action(ToolbarAction::ActualSize);
            }
            if menu_row(ui, theme, Icon::FitWidth, "Fit width", view.has_doc).clicked() {
                on_action(ToolbarAction::FitWidth);
            }
            if menu_row(ui, theme, Icon::FitPage, "Fit page", view.has_doc).clicked() {
                on_action(ToolbarAction::FitPage);
            }
        });
}

fn more_card(
    ctx: &mut Context,
    theme: &Theme,
    view: &PillView<'_>,
    rect: Rect,
    on_action: &mut dyn FnMut(ToolbarAction),
) {
    Panel::new("glass-more-card", rect)
        .order(Order::Window)
        .adaptive()
        .padding(CARD_PAD)
        .show(ctx, |ui| {
            let width = ui.available_width();
            let trimmed = ellipsize(ui, view.title, width - 4.0);
            let title = ui.layout_text(&trimmed, &TextStyle::new(15.0).weight(Weight::Semibold));
            let at = ui.available().min;
            let mut p = ui.painter();
            p.text(at, &title, gc(theme.bar_text));
            drop(p);
            ui.reserve(vec2(0.0, title.size.y + 6.0));
            let mut surface = usize::from(view.st.board_on);
            if ui
                .add(Segmented::new(&mut surface, &["PDF", "Whiteboard"]).width(width))
                .changed
            {
                // The card stays up so the switch can be watched glide.
                on_action(ToolbarAction::BoardToggle);
            }
            ui.space(6.0);
            if menu_row(ui, theme, Icon::Share, "Share", view.has_doc).clicked() {
                on_action(ToolbarAction::Share);
            }
            let settings = menu_row(ui, theme, Icon::Settings, "Settings", true);
            log_rect("more-settings", settings.rect);
            if settings.clicked() {
                on_action(ToolbarAction::Settings);
            }
        });
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn ellipsize(ui: &mut Ui, text: &str, max_w: f32) -> String {
    let style = TextStyle::new(15.0).weight(Weight::Semibold);
    let mut s = text.to_owned();
    loop {
        let candidate = if s.chars().count() < text.chars().count() {
            format!("{s}\u{2026}")
        } else {
            s.clone()
        };
        let layout = ui.layout_text(&candidate, &style);
        if layout.size.x <= max_w || s.is_empty() {
            return candidate;
        }
        s.pop();
    }
}
