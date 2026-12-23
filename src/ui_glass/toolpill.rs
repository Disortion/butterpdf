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
/// How much room the pill takes at the top: what sits under it starts here.
pub const CLEAR: f32 = TOP + HEIGHT + 10.0;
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

/// Where the open (or closing) card grows from: the button that opened it.
fn source_id() -> Id {
    Id::unique("tool-pill-card-source")
}

/// The card being put away: which one, and since when.
fn closing_id() -> Id {
    Id::unique("tool-pill-card-closing")
}

/// How long the card takes to grow out of its button or shrink back.
const MORPH_OUT: f32 = 0.44;
const MORPH_IN: f32 = 0.26;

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
    // Where the page area begins: under the tab strip when it shows.
    top: f32,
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
    let slide = -(1.0 - presence) * (HEIGHT + TOP + 24.0 + top);
    // Wide or landscape screens: tucked into the top-left corner, out of the
    // way of the page. Portrait phones: centred under the thumb's reach.
    let corner = screen.width() > screen.height() || screen.width() >= 700.0;
    let x0 = if corner {
        screen.left() + 12.0
    } else {
        (screen.center().x - WIDTH / 2.0).max(screen.left() + 4.0)
    };
    // Below the tab strip, not on top of it.
    let pill = Rect::from_min_size(pos2(x0, top + TOP + slide), vec2(WIDTH, HEIGHT));
    let opacity = presence.clamp(0.0, 1.0);
    // Held, the pill lifts: the whole layer, glass included, scales up about
    // its middle with a springy overshoot, and settles back when let go.
    let held = ctx.input(|i| {
        i.pointer.any_down() && i.pointer.press_origin().is_some_and(|o| pill.contains(o))
    }) && !butterglass::accessibility(ctx).reduce_motion;
    let lift = ctx.animate_value_with_time(Id::unique("tool-pill-held"), f32::from(held), 0.16);
    let scale = 1.0 + 0.10 * super::ease_out_back(lift).clamp(0.0, 1.2);
    // Scaled about the point under the finger: about the pill's middle, the
    // buttons at its ends slid out from under the press and lost the tap.
    let pivot_id = Id::unique("tool-pill-pivot");
    if held {
        if let Some(o) = ctx.input(|i| i.pointer.press_origin()) {
            ctx.data_mut(|d| d.insert_temp(pivot_id, o));
        }
    }
    let pivot = ctx
        .data(|d| d.get_temp::<egui::Pos2>(pivot_id))
        .unwrap_or_else(|| pill.center());
    ctx.set_transform_layer(
        egui::LayerId::new(Order::Foreground, Id::unique("tool-pill")),
        egui::emath::TSTransform::new(pivot.to_vec2() * (1.0 - scale), scale),
    );
    let mut new_menu = menu;
    // The button that opened a card this frame: the card grows out of it.
    let mut opened_from: Option<Rect> = None;

    egui::Area::new(Id::unique("tool-pill"))
        .order(Order::Foreground)
        .fixed_pos(pill.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_opacity(opacity);
            ui.allocate_rect(pill, Sense::hover());
            butterglass::paint_glass(ui, pill, &super::chrome(theme).capsule());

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
            super::log_rect("open", open.rect, "");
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
            let zoom = zoom_readout(ui, theme, view.zoom, st.can_zoom, menu == Menu::Zoom);
            if zoom.clicked() {
                new_menu = if menu == Menu::Zoom {
                    Menu::None
                } else {
                    opened_from = Some(zoom.rect);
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
            super::log_rect("more", more.rect, "");
            if more.clicked() {
                new_menu = if menu == Menu::More {
                    Menu::None
                } else {
                    opened_from = Some(more.rect);
                    Menu::More
                };
            }
        });

    let mut rects = vec![pill];
    let now = ctx.input(|i| i.time);
    // A card that is on its way out keeps drawing, shrinking back into its
    // button, until the morph is over.
    let closing = ctx
        .data(|d| d.get_temp::<(Menu, f64)>(closing_id()))
        .filter(|(_, since)| menu == Menu::None && now - since < f64::from(MORPH_IN));
    let showing = if menu != Menu::None {
        Some((menu, false))
    } else {
        closing.map(|(m, _)| (m, true))
    };
    if let Some((card_menu, leaving)) = showing {
        let card_pos = pos2(pill.left(), pill.bottom() + 8.0);
        let from = ctx
            .data(|d| d.get_temp::<Rect>(source_id()))
            .unwrap_or(pill);
        // 0 = still the button, 1 = the card.
        let grow = if leaving {
            let left = ((now - closing.map_or(now, |(_, s)| s)) / f64::from(MORPH_IN)) as f32;
            ctx.request_repaint();
            1.0 - super::ease_out(left)
        } else {
            super::opening(ctx, "tool-pill-card", MORPH_OUT)
        };
        let card_id = Id::unique("tool-pill-card");
        super::pop(ctx, Order::Foreground, card_id, from.center(), grow, 0.55);
        let area = egui::Area::new(card_id)
            .order(Order::Foreground)
            .fixed_pos(card_pos)
            .constrain(false)
            .show(ctx, |ui| {
                ui.set_opacity(opacity * (grow * 1.6).clamp(0.0, 1.0));
                // A card that carries words keeps the full tint.
                butterglass::Glass::new(super::sheet(theme).with_corner_radius(22.0))
                    .inner_margin(Margin::same(CARD_PAD as i8))
                    .show(ui, |ui| {
                        ui.set_width(WIDTH - 2.0 * CARD_PAD);
                        ui.spacing_mut().item_spacing.y = 4.0;
                        // A card on its way out is not for pressing.
                        ui.add_enabled_ui(!leaving, |ui| match card_menu {
                            Menu::Zoom => zoom_card(ui, theme, &view, on_action),
                            Menu::More => more_card(ui, theme, &view, on_action, &mut new_menu),
                            Menu::None => {}
                        });
                    });
            });
        if !leaving {
            rects.push(area.response.rect);
        }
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
        ctx.data_mut(|d| {
            d.insert_temp(menu_id(), new_menu);
            if new_menu == Menu::None {
                // Put away: remember which card, so it can shrink back.
                d.insert_temp(closing_id(), (menu, now));
            } else if let Some(r) = opened_from {
                d.insert_temp(source_id(), r);
            }
        });
        ctx.request_repaint();
    }
    rects
}

/// A round icon button on the pill; `lit` washes it in the accent. Returns
/// `true` when tapped (never while disabled).
fn bar_button(ui: &mut Ui, theme: &Theme, icon: Icon, enabled: bool, lit: bool) -> egui::Response {
    super::lens::icon_button(
        ui,
        theme,
        icon,
        if lit { theme.accent } else { theme.bar_text },
        BTN,
        enabled,
        lit.then(|| super::lens::selected(theme)),
    )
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
    if enabled {
        super::lens::highlight(
            ui,
            &resp,
            rect,
            BTN / 2.0,
            theme,
            open.then(|| super::lens::selected(theme)),
        );
    }
    let p = ui.painter();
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
    if enabled {
        super::lens::cover_for(ui, &resp, rect, BTN / 2.0, theme, open);
    }
    resp
}

/// Three dots: the menu with everything else.
fn more_button(ui: &mut Ui, theme: &Theme, open: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(BTN, BTN), Sense::click());
    super::lens::highlight(
        ui,
        &resp,
        rect,
        BTN / 2.0,
        theme,
        open.then(|| super::lens::selected(theme)),
    );
    let p = ui.painter();
    for dx in [-7.0, 0.0, 7.0] {
        p.circle_filled(rect.center() + vec2(dx, 0.0), 2.2, theme.bar_text);
    }
    super::lens::cover_for(ui, &resp, rect, BTN / 2.0, theme, open);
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
    if enabled {
        super::lens::highlight(ui, &resp, rect, 14.0, theme, None);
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
    if enabled {
        super::lens::cover_for(ui, &resp, rect, 14.0, theme, false);
    }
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
        if super::lens::button(
            ui,
            theme,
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
        if super::lens::button(
            ui,
            theme,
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
    if super::lens::segmented(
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
    super::log_rect("more-settings", settings.rect, "");
    if settings.clicked() {
        on_action(ToolbarAction::Settings);
        *menu = Menu::None;
    }
}
