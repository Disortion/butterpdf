//! Document tabs, Edge-style: one tab per open PDF.
//!
//! The strip appears as soon as a second PDF is open; with a single
//! document the chrome stays exactly as it was before tabs existed.
//! Each tab carries the Lucide file icon, a truncated file name and a
//! close chip (plus a `+` at the end to open another PDF). Background
//! tabs are parked — see `Viewer::pause` — so every extra open PDF
//! costs a few MiB of cache, not a live render pipeline.
//!
//! All drawing is painted (like the rest of the chrome): the tabs are
//! not egui widgets but sized rects with hover feedback, so the strip
//! renders identically on every platform and stays touch-friendly.

use egui::{vec2, Align2, Color32, Rect, Sense};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::segmented::glide;
use crate::ui::theme::Theme;

// Tab metadata and actions are shared with the classic interface.
pub use crate::ui::tabs::{TabAction, TabInfo};

/// Height of the floating strip, and of the chips in it.
pub const HEIGHT: f32 = 56.0;
const CHIP_H: f32 = 44.0;
/// Tabs are as round as the strip they sit in.
const RADIUS: f32 = CHIP_H / 2.0;

/// The tab strip as a second floating pill under the tool pill: the same
/// liquid glass, the same colours. `presence` 0..=1 slides it in and out
/// with the pill. Returns where it is and what was asked.
pub fn floating(
    ctx: &egui::Context,
    theme: &Theme,
    tabs: &[TabInfo],
    active: usize,
    presence: f32,
) -> (Rect, Option<TabAction>) {
    let screen = ctx.input(|i| i.content_rect());
    let top = super::toolpill::CLEAR;
    let slide = -(1.0 - presence) * (top + HEIGHT + 24.0);
    let room = screen.width() - 24.0;
    // As wide as its tabs need, never narrower than the tool pill.
    let width = (tabs.len() as f32 * 160.0 + 64.0).max(290.0).min(room);
    // Lined up with the tool pill: in the corner on wide screens, centred
    // on phones.
    let corner = screen.width() > screen.height() || screen.width() >= 700.0;
    let x = if corner {
        screen.left() + 12.0
    } else {
        screen.center().x - width / 2.0
    };
    let strip = Rect::from_min_size(egui::pos2(x, top + slide), vec2(width, HEIGHT));
    let mut action = None;
    egui::Area::new(egui::Id::unique("doc-tabs-float"))
        .order(egui::Order::Foreground)
        .fixed_pos(strip.min)
        .constrain(false)
        .show(ctx, |ui| {
            ui.set_opacity(presence.clamp(0.0, 1.0));
            ui.allocate_rect(strip, Sense::hover());
            butterglass::paint_glass(ui, strip, &super::chrome(theme).capsule());
            let mut row =
                ui.new_child(egui::UiBuilder::new().max_rect(strip.shrink2(vec2(6.0, 0.0))));
            action = show(&mut row, theme, tabs, active);
        });
    (strip, action)
}

/// Draw the tab strip. Returns the action, if any, that the user's clicks
/// (or middle-clicks) asked for. The app's panel frame provides the
/// background; everything here is painted, not egui widgets.
pub fn show(
    ui: &mut egui::Ui,
    theme: &Theme,
    tabs: &[TabInfo],
    active: usize,
) -> Option<TabAction> {
    let mut action = None;
    let plus_w = 52.0;
    ui.set_min_height(HEIGHT);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = vec2(6.0, 0.0);
        // Tabs share the width and shrink as more open (Edge
        // behaviour); past the 72 px floor the row scrolls
        // instead of crowding.
        let n = tabs.len().max(1) as f32;
        let avail = (ui.available_width() - plus_w).max(72.0);
        let tab_w = ((avail - (n - 1.0) * 6.0) / n).clamp(128.0, 280.0);
        egui::ScrollArea::horizontal()
            .id_salt("doc-tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .max_width(avail)
            .show(ui, |ui| {
                // The thumb is painted behind the chips: reserve its place
                // in the paint order, fill it once the chips have said
                // where they are.
                let thumb_slot = ui.painter().add(egui::Shape::Noop);
                let mut first: Option<Rect> = None;
                for (i, tab) in tabs.iter().enumerate() {
                    let (a, rect) = tab_chip(ui, theme, tab, i, i == active, tab_w);
                    if a.is_some() {
                        action = a;
                    }
                    first = first.or(Some(rect));
                }
                if let Some(f) = first {
                    let step = tab_w + ui.spacing().item_spacing.x;
                    let ctx = ui.ctx().clone();
                    let n_tabs = tabs.len();
                    // The thumb is a lens of glass you can pick up: hold it
                    // and it lifts, drag it along the strip, and the tab it
                    // is over when you let go comes to the front. Its hit
                    // area is where it was last frame (the close chips on
                    // its right edge stay clear of it).
                    let thumb_id = ui.auto_id_with("tab-thumb");
                    let drag_id = thumb_id.with("t");
                    let mut dragging = false;
                    let mut target = active as f32;
                    if let Some(hit) = ctx.data(|d| d.get_temp::<Rect>(thumb_id)) {
                        let r = ui.interact(hit, thumb_id, Sense::drag());
                        if r.dragged() {
                            if let Some(pos) = r.interact_pointer_pos() {
                                let t = ((pos.x - f.left()) / step - 0.5)
                                    .clamp(0.0, (n_tabs.max(1) - 1) as f32);
                                ctx.data_mut(|d| d.insert_temp(drag_id, t));
                            }
                            dragging = true;
                        }
                        if dragging {
                            target = ctx
                                .data(|d| d.get_temp::<f32>(drag_id))
                                .unwrap_or(active as f32);
                        } else if r.drag_stopped() {
                            let t = ctx
                                .data(|d| d.get_temp::<f32>(drag_id))
                                .unwrap_or(active as f32);
                            let idx = (t.round().max(0.0) as usize).min(n_tabs.max(1) - 1);
                            if idx != active {
                                action = Some(TabAction::Activate(idx));
                                target = idx as f32;
                            }
                        }
                    }
                    let t = glide(&ctx, "doc-tabs", target);
                    let held = ctx.animate_value_with_time(
                        thumb_id.with("held"),
                        f32::from(dragging),
                        0.14,
                    );
                    let thumb = Rect::from_min_size(
                        egui::pos2(f.left() + t * step, f.top()),
                        vec2(tab_w, f.height()),
                    );
                    ctx.data_mut(|d| {
                        d.insert_temp(
                            thumb_id,
                            Rect::from_min_max(
                                thumb.min,
                                egui::pos2(thumb.max.x - 40.0, thumb.max.y),
                            ),
                        )
                    });
                    // The selected tab wears the same lozenge of glass as a
                    // selected button on the pill, over its name.
                    let thumb_shape = super::lens::thumb_shape(ui, theme, thumb, held, 0.12);
                    ui.painter().set(thumb_slot, thumb_shape);
                    let over = super::lens::lifted(thumb, held, 0.12);
                    super::lens::cover(ui, over, over.height() / 2.0, theme, 1.0);
                }
            });
        // The + chip sits after the scroll area, pinned to the
        // bar, so it is reachable even mid-scroll.
        if new_tab_button(ui, theme) {
            action = Some(TabAction::NewTab);
        }
    });
    action
}

/// One tab: icon, name, dirty dot, close chip.
fn tab_chip(
    ui: &mut egui::Ui,
    theme: &Theme,
    tab: &TabInfo,
    index: usize,
    is_active: bool,
    w: f32,
) -> (Option<TabAction>, Rect) {
    let h = CHIP_H;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let close_rect = Rect::from_center_size(
        egui::pos2(rect.right() - 21.0, rect.center().y),
        vec2(38.0, h),
    );
    let close = ui.interact(
        close_rect,
        ui.auto_id_with(("tab-close", index)),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // The thumb under the active tab is painted by `show`; the others
        // are bare on the glass and gain a drop of it under the pointer.
        if !is_active {
            super::lens::highlight(ui, &resp, rect, RADIUS, theme, None);
        }

        // File icon (muted while the tab is still loading).
        let icon_c = egui::pos2(rect.left() + 21.0, rect.center().y);
        let icon_col = if is_active {
            theme.accent
        } else {
            theme.bar_text_muted
        }
        .gamma_multiply(if tab.loading { 0.5 } else { 1.0 });
        icons::paint(ui, Icon::File, icon_c, 10.0, icon_col);

        // Name, ellipsised to whatever the close chip leaves.
        let label = if tab.loading {
            format!("{}\u{2026}", tab.label)
        } else {
            tab.label.clone()
        };
        let text_x0 = rect.left() + 40.0;
        let max_w = (close_rect.left() - text_x0 - (if tab.dirty { 14.0 } else { 6.0 })).max(16.0);
        let font = if is_active {
            egui::FontId::new(16.0, uifont::semibold())
        } else {
            egui::FontId::proportional(16.0)
        };
        let shown = ellipsize(ui.painter(), &label, &font, max_w);
        ui.painter().text(
            egui::pos2(text_x0, rect.center().y),
            Align2::LEFT_CENTER,
            shown,
            font,
            if is_active {
                theme.accent
            } else {
                theme.bar_text
            },
        );

        // Unsaved-ink dot, Edge-style.
        if tab.dirty {
            p.circle_filled(
                egui::pos2(close_rect.left() - 7.0, rect.center().y),
                3.0,
                theme.accent,
            );
        }

        // Close chip: an X that tints on hover.
        let x_col = if is_active {
            theme.accent
        } else if close.hovered() || close.is_pointer_button_down_on() {
            theme.bar_text
        } else {
            theme.bar_text_muted
        };
        icons::paint(ui, Icon::Close, close_rect.center(), 8.0, x_col);
    }

    let action = if close.clicked() || resp.middle_clicked() {
        Some(TabAction::Close(index))
    } else if resp.clicked() {
        Some(TabAction::Activate(index))
    } else {
        None
    };
    (action, rect)
}

/// The `+` chip: open another PDF in its own tab.
fn new_tab_button(ui: &mut egui::Ui, theme: &Theme) -> bool {
    let (rect, resp) = ui.allocate_exact_size(vec2(46.0, CHIP_H), Sense::click());
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        super::lens::highlight(ui, &resp, rect, RADIUS, theme, None);
        icons::paint(
            ui,
            Icon::Plus,
            rect.center(),
            11.0,
            if hot {
                theme.bar_text
            } else {
                theme.bar_text_muted
            },
        );
    }
    resp.on_hover_text("Open another PDF in a new tab (Ctrl+T)")
        .clicked()
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn ellipsize(p: &egui::Painter, text: &str, font: &egui::FontId, max_w: f32) -> String {
    let mut s = text.to_owned();
    loop {
        let candidate = if s.chars().count() < text.chars().count() {
            format!("{s}\u{2026}")
        } else {
            s.clone()
        };
        let g = p.layout_no_wrap(candidate.clone(), font.clone(), Color32::WHITE);
        if g.size().x <= max_w || s.is_empty() {
            return candidate;
        }
        s.pop();
    }
}
