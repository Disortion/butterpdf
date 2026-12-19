//! The floating tool pill: the controls the old top bar carried, shown only
//! when the page is tapped.
//!
//! A small rounded pill hangs near the top of the screen with the handful of
//! things you reach for most (open, undo, redo, zoom, find) and a ⋯ button.
//! The zoom readout and ⋯ each open a card under the pill: zoom steps and
//! fit modes; the PDF / Whiteboard switch, print and settings. Tapping the
//! page puts the pill away, so the page gets the whole screen; the pill is
//! always there when no page is open.
//!
//! Like the ink ledge, the pill is placed from fixed measurements in the same
//! frame it is painted, so it slides in and out as one piece.

use egui::{
    pos2, vec2, Align, Color32, FontId, Id, Layout, Margin, Order, Rect, RichText, Sense, Ui,
    UiBuilder,
};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::motion;
use crate::ui::segmented::segmented;
use crate::ui::theme::Theme;
use crate::ui::toolbar::ToolbarAction;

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
/// The card under the pill.
const CARD_PAD: f32 = 14.0;
const ROW_H: f32 = 46.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Menu {
    #[default]
    None,
    Zoom,
    More,
}

fn menu_id() -> Id {
    Id::unique("tool-pill-menu")
}

fn swallow_id() -> Id {
    Id::unique("tool-pill-swallow")
}

/// `true` just after a tap closed a card: the page must not treat that tap
/// as "show / hide the chrome".
pub fn swallowed_tap(ctx: &egui::Context) -> bool {
    let now = ctx.input(|i| i.time);
    ctx.data(|d| d.get_temp::<f64>(swallow_id()))
        .is_some_and(|t| now - t < 0.5)
}

// What the pill shows is shared with the classic interface.
pub use crate::ui::toolpill::PillView;

/// Draw the pill (and its card, when open). `visible` is false while the
/// user has tapped the chrome away. Returns the screen rects of everything
/// drawn, so the viewer can refuse strokes and taps under them.
pub fn show(
    ctx: &egui::Context,
    theme: &Theme,
    visible: bool,
    view: PillView<'_>,
    on_action: &mut dyn FnMut(ToolbarAction),
) -> Vec<Rect> {
    let presence = motion::present(ctx, "tool-pill", visible);
    let mut menu: Menu = ctx.data(|d| d.get_temp(menu_id())).unwrap_or_default();
    if !visible && menu != Menu::None {
        menu = Menu::None;
        ctx.data_mut(|d| d.insert_temp(menu_id(), menu));
    }
    if presence <= 0.002 {
        return Vec::new();
    }

    let screen = ctx.input(|i| i.content_rect());
    let slide = -(1.0 - presence) * (HEIGHT + TOP + 24.0);
    // Wide or landscape screens: tucked into the top-left corner, out of the
    // way of the page. Portrait phones: centred under the thumb's reach.
    let corner = screen.width() > screen.height() || screen.width() >= 700.0;
    let x0 = if corner {
        screen.left() + 12.0
    } else {
        (screen.center().x - WIDTH / 2.0).max(screen.left() + 4.0)
    };
    let pill = Rect::from_min_size(pos2(x0, TOP + slide), vec2(WIDTH, HEIGHT));
    let opacity = presence.clamp(0.0, 1.0);
    let mut new_menu = menu;

    egui::Area::new(Id::unique("tool-pill"))
        .order(Order::Foreground)
        .fixed_pos(pill.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            ui.allocate_rect(pill, Sense::hover());
            egui_glass::paint_glass(ui, pill, &super::chrome(theme).capsule());

            let inner = pill.shrink2(vec2(PAD_X, PAD_Y));
            let mut row = ui.new_child(
                UiBuilder::new()
                    .max_rect(inner)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            row.spacing_mut().item_spacing.x = GAP;
            let ui = &mut row;

            let st = view.st;
            let open = bar_button(ui, theme, Icon::Open, true, false);
            log::info!(
                "glass rect open {:.0},{:.0},{:.0},{:.0}",
                open.rect.left(),
                open.rect.top(),
                open.rect.width(),
                open.rect.height()
            );
            if open.clicked() {
                on_action(ToolbarAction::Open);
                new_menu = Menu::None;
            }
            if bar_button(ui, theme, Icon::Undo, st.can_undo, false).clicked() {
                on_action(ToolbarAction::Undo);
            }
            if bar_button(ui, theme, Icon::Redo, st.can_redo, false).clicked() {
                on_action(ToolbarAction::Redo);
            }
            if zoom_readout(ui, theme, view.zoom, st.can_zoom, menu == Menu::Zoom).clicked() {
                new_menu = if menu == Menu::Zoom {
                    Menu::None
                } else {
                    Menu::Zoom
                };
            }
            let find_icon = if st.search_open {
                Icon::Close
            } else {
                Icon::Search
            };
            if bar_button(ui, theme, find_icon, view.has_doc, st.search_open).clicked() {
                on_action(ToolbarAction::SearchToggle(!st.search_open));
                new_menu = Menu::None;
            }
            let more = more_button(ui, theme, menu == Menu::More);
            log::info!(
                "glass rect more {:.0},{:.0},{:.0},{:.0}",
                more.rect.left(),
                more.rect.top(),
                more.rect.width(),
                more.rect.height()
            );
            if more.clicked() {
                new_menu = if menu == Menu::More {
                    Menu::None
                } else {
                    Menu::More
                };
            }
        });

    let mut rects = vec![pill];
    if menu != Menu::None {
        let card_pos = pos2(pill.left(), pill.bottom() + 8.0);
        let area = egui::Area::new(Id::unique("tool-pill-card"))
            .order(Order::Foreground)
            .fixed_pos(card_pos)
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_opacity(opacity);
                egui_glass::Glass::new(super::chrome(theme).with_corner_radius(22.0))
                    .inner_margin(Margin::same(CARD_PAD as i8))
                    .show(ui, |ui| {
                        ui.set_width(WIDTH - 2.0 * CARD_PAD);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        match menu {
                            Menu::Zoom => zoom_card(ui, theme, &view, on_action),
                            Menu::More => more_card(ui, theme, &view, on_action, &mut new_menu),
                            Menu::None => {}
                        }
                    });
            });
        rects.push(area.response.rect);
    }

    // A press anywhere else puts the card away.
    if menu != Menu::None && new_menu == menu {
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rects.iter().any(|r| r.contains(p)))
        });
        if outside {
            new_menu = Menu::None;
            // The tap that dismissed the card must not also hide the pill.
            let now = ctx.input(|i| i.time);
            ctx.data_mut(|d| d.insert_temp(swallow_id(), now));
        }
    }
    if new_menu != menu {
        ctx.data_mut(|d| d.insert_temp(menu_id(), new_menu));
        ctx.request_repaint();
    }
    rects
}

/// A round icon button on the pill; `lit` washes it in the accent. Returns
/// `true` when tapped (never while disabled).
fn bar_button(ui: &mut Ui, theme: &Theme, icon: Icon, enabled: bool, lit: bool) -> egui::Response {
    let fill = if lit {
        theme.accent.gamma_multiply(0.30)
    } else {
        Color32::TRANSPARENT
    };
    icons::button(ui, icon, theme.bar_text, fill, BTN, enabled)
}

/// The zoom percentage, tappable: opens the zoom card.
fn zoom_readout(
    ui: &mut Ui,
    theme: &Theme,
    zoom: f32,
    enabled: bool,
    open: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ZOOM_W, BTN),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    if open {
        p.rect_filled(rect, BTN / 2.0, theme.accent.gamma_multiply(0.30));
    } else if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
        p.rect_filled(rect, BTN / 2.0, theme.hairline);
    }
    let color = if enabled {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    let galley = p.layout_no_wrap(
        format!("{:.0}%", zoom * 100.0),
        FontId::new(13.5, uifont::semibold()),
        color,
    );
    p.galley(rect.center() - galley.size() / 2.0, galley, color);
    resp
}

/// Three dots: the menu with everything else.
fn more_button(ui: &mut Ui, theme: &Theme, open: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(BTN, BTN), Sense::click());
    let p = ui.painter();
    if open {
        p.circle_filled(rect.center(), BTN / 2.0, theme.accent.gamma_multiply(0.30));
    } else if resp.hovered() || resp.is_pointer_button_down_on() {
        p.circle_filled(rect.center(), BTN / 2.0, theme.hairline);
    }
    for dx in [-7.0, 0.0, 7.0] {
        p.circle_filled(rect.center() + vec2(dx, 0.0), 2.2, theme.bar_text);
    }
    resp
}

/// A full-width tappable row with an icon and a label.
fn menu_row(ui: &mut Ui, theme: &Theme, icon: Icon, label: &str, enabled: bool) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(
        vec2(width, ROW_H),
        if enabled {
            Sense::click()
        } else {
            Sense::hover()
        },
    );
    let p = ui.painter();
    if enabled && (resp.hovered() || resp.is_pointer_button_down_on()) {
        p.rect_filled(rect, 14.0, theme.hairline);
    }
    let color = if enabled {
        theme.bar_text
    } else {
        theme.bar_text_muted
    };
    icons::paint(
        ui,
        icon,
        pos2(rect.left() + 26.0, rect.center().y),
        9.5,
        color,
    );
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(15.5), color);
    ui.painter().galley(
        pos2(rect.left() + 52.0, rect.center().y - galley.size().y / 2.0),
        galley,
        color,
    );
    resp
}

fn zoom_card(
    ui: &mut Ui,
    theme: &Theme,
    view: &PillView<'_>,
    on_action: &mut dyn FnMut(ToolbarAction),
) {
    let can_zoom = view.st.can_zoom;
    let inner_w = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        if icons::button(
            ui,
            Icon::ZoomOut,
            theme.bar_text,
            Color32::TRANSPARENT,
            ROW_H,
            can_zoom,
        )
        .clicked()
        {
            on_action(ToolbarAction::ZoomOut);
        }
        ui.allocate_ui_with_layout(
            vec2(inner_w - 2.0 * ROW_H, ROW_H),
            Layout::centered_and_justified(egui::Direction::LeftToRight),
            |ui| {
                ui.label(
                    RichText::new(format!("{:.0}%", view.zoom * 100.0))
                        .font(FontId::new(18.0, uifont::semibold()))
                        .color(theme.bar_text),
                );
            },
        );
        if icons::button(
            ui,
            Icon::ZoomIn,
            theme.bar_text,
            Color32::TRANSPARENT,
            ROW_H,
            can_zoom,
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
}

fn more_card(
    ui: &mut Ui,
    theme: &Theme,
    view: &PillView<'_>,
    on_action: &mut dyn FnMut(ToolbarAction),
    menu: &mut Menu,
) {
    ui.add(
        egui::Label::new(
            RichText::new(view.title)
                .font(FontId::new(15.0, uifont::semibold()))
                .color(theme.bar_text),
        )
        .truncate(),
    );
    ui.add_space(6.0);
    let width = ui.available_width();
    if segmented(
        ui,
        theme,
        "surface-switch",
        &["PDF", "Whiteboard"],
        usize::from(view.st.board_on),
        vec2(width, 44.0),
    )
    .is_some()
    {
        // The card stays up so the switch can be watched glide, and flipped
        // back.
        on_action(ToolbarAction::BoardToggle);
    }
    ui.add_space(6.0);
    if menu_row(ui, theme, Icon::Share, "Share", view.has_doc).clicked() {
        on_action(ToolbarAction::Share);
        *menu = Menu::None;
    }
    let settings = menu_row(ui, theme, Icon::Settings, "Settings", true);
    log::info!(
        "glass rect more-settings {:.0},{:.0},{:.0},{:.0}",
        settings.rect.left(),
        settings.rect.top(),
        settings.rect.width(),
        settings.rect.height()
    );
    if settings.clicked() {
        on_action(ToolbarAction::Settings);
        *menu = Menu::None;
    }
}
