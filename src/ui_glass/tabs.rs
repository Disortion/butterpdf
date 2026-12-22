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
use crate::ui::theme::{Theme, TAB_BAR_HEIGHT};

// Tab metadata and actions are shared with the classic interface.
pub use crate::ui::tabs::{TabAction, TabInfo};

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
    let plus_w = 44.0;
    ui.set_min_height(TAB_BAR_HEIGHT);
    ui.horizontal_centered(|ui| {
        ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
        // Tabs share the width and shrink as more open (Edge
        // behaviour); past the 72 px floor the row scrolls
        // instead of crowding.
        let n = tabs.len().max(1) as f32;
        let avail = (ui.available_width() - plus_w).max(72.0);
        let tab_w = (avail / n).clamp(72.0, 240.0);
        egui::ScrollArea::horizontal()
            .id_salt("doc-tabs")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, false])
            .max_width(avail)
            .show(ui, |ui| {
                // The pill track and its thumb are painted behind the chips:
                // reserve their place in the paint order, fill it once the
                // chips have said where they are.
                let track_slot = ui.painter().add(egui::Shape::Noop);
                let thumb_slot = ui.painter().add(egui::Shape::Noop);
                let mut first: Option<Rect> = None;
                let mut last: Option<Rect> = None;
                for (i, tab) in tabs.iter().enumerate() {
                    let (a, rect) = tab_chip(ui, theme, tab, i, i == active, tab_w);
                    if a.is_some() {
                        action = a;
                    }
                    first = first.or(Some(rect));
                    last = Some(rect);
                }
                if let (Some(f), Some(l)) = (first, last) {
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
                    let track = Rect::from_min_max(f.min, l.max);
                    let thumb = Rect::from_min_size(
                        egui::pos2(f.left() + t * step, f.top()),
                        vec2(tab_w, f.height()),
                    )
                    .shrink(3.0);
                    ctx.data_mut(|d| {
                        d.insert_temp(
                            thumb_id,
                            Rect::from_min_max(
                                thumb.min,
                                egui::pos2(thumb.max.x - 34.0, thumb.max.y),
                            ),
                        )
                    });
                    let track_shape =
                        butterglass::shape(ui, track, &super::lens::track_style(theme));
                    ui.painter().set(track_slot, track_shape);
                    let thumb_shape = super::lens::thumb_shape(ui, theme, thumb, held, 0.12);
                    ui.painter().set(thumb_slot, thumb_shape);
                    // ...and over the label: the tab's name lies under it.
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
    // A hairline under the strip separates it from the canvas.
    let clip = ui.painter().clip_rect();
    let hairline = Rect::from_min_max(
        egui::pos2(clip.left(), clip.bottom() - 1.0),
        egui::pos2(clip.right(), clip.bottom()),
    );
    ui.painter().rect_filled(hairline, 0.0, theme.hairline);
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
    let h = TAB_BAR_HEIGHT - 10.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    let close_rect = Rect::from_center_size(
        egui::pos2(rect.right() - 17.0, rect.center().y),
        vec2(28.0, h),
    );
    let close = ui.interact(
        close_rect,
        ui.auto_id_with(("tab-close", index)),
        Sense::click(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        // The thumb under the active tab is painted by `show`; a tab the
        // pointer is over (not the active one) gets a faint pill.
        if !is_active {
            super::lens::highlight(ui, &resp, rect.shrink(3.0), h / 2.0 - 3.0, theme, None);
        }

        // File icon (muted while the tab is still loading).
        let icon_c = egui::pos2(rect.left() + 18.0, rect.center().y);
        let icon_col = if is_active {
            theme.bar_text
        } else {
            theme.bar_text_muted
        }
        .gamma_multiply(if tab.loading { 0.5 } else { 1.0 });
        icons::paint(ui, Icon::File, icon_c, 8.5, icon_col);

        // Name, ellipsised to whatever the close chip leaves.
        let label = if tab.loading {
            format!("{}\u{2026}", tab.label)
        } else {
            tab.label.clone()
        };
        let text_x0 = rect.left() + 36.0;
        let max_w = (close_rect.left() - text_x0 - (if tab.dirty { 14.0 } else { 6.0 })).max(16.0);
        let font = if is_active {
            egui::FontId::new(13.5, uifont::semibold())
        } else {
            egui::FontId::proportional(13.5)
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
                theme.bar_text_muted
            },
        );

        // Unsaved-ink dot, Edge-style.
        if tab.dirty {
            p.circle_filled(
                egui::pos2(close_rect.left() - 7.0, rect.center().y),
                2.5,
                theme.accent,
            );
        }

        // Close chip: an X that tints on hover.
        let x_col = if close.hovered() || close.is_pointer_button_down_on() {
            theme.bar_text
        } else {
            theme.bar_text_muted
        };
        icons::paint(ui, Icon::Close, close_rect.center(), 6.5, x_col);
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
    let (rect, resp) = ui.allocate_exact_size(vec2(40.0, TAB_BAR_HEIGHT - 10.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        super::lens::highlight(ui, &resp, rect, 14.0, theme, None);
        icons::paint(
            ui,
            Icon::Plus,
            rect.center(),
            9.0,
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
