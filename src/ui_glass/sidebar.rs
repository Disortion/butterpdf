//! Left panel: the find field and its results — nothing else.
//!
//! Quiet and paper-like: one input, then the matches as plain snippets
//! (ellipsised by hand, since the painter has no truncation); the selected
//! row gets a soft accent wash and a small accent bar.

use egui::{pos2, vec2, Align2, Color32, FontId, Rect, RichText, Sense};

use crate::search::SearchHit;
use crate::ui::field::TextField;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::Theme;
use crate::ui_glass::osk;

// The find state and its events are shared with the classic interface;
// the panel below is a sheet of glass.
pub use crate::ui::sidebar::{SidebarEvent, SidebarState};

/// Draw the sidebar inside the given panel body.
pub fn show(ui: &mut egui::Ui, theme: &Theme, st: &mut SidebarState) -> Option<SidebarEvent> {
    let mut event = None;

    // The panel is one sheet of frosted glass; the shell's side panel
    // carries no background of its own.
    let appear = super::materialize(ui.ctx(), "find-sidebar");
    butterglass::paint_glass(ui, ui.max_rect(), &super::sheet(theme).with_appear(appear));

    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // -- The find field: input with its clear button, then close --
            let hint = if st.query.is_empty() {
                if crate::text::has_rtl(&st.last_query) || (st.osk.open && st.osk.arabic) {
                    "ابحث…"
                } else {
                    "Search…"
                }
            } else {
                ""
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                // Room for the close button; the field carries its own clear.
                let field_w = (ui.available_width() - 100.0).max(80.0);
                // Focus the field the frame after the panel opens, so
                // typing (Arabic included) starts without a click.
                let focus_now = !st.was_focused && !st.osk.open;
                st.was_focused = true;
                let field_id = ui.scope_id().with("find-field");
                let out = TextField::new(&mut st.query, field_id)
                    .hint(hint)
                    .size(15.0)
                    .height(44.0)
                    .leading(Icon::Search)
                    .autofocus(focus_now)
                    .show(ui, theme, field_w);
                if out.changed {
                    event = Some(SidebarEvent::QueryChanged(st.query.clone()));
                }
                // Arabic from the phone keyboard never reaches this app, so
                // the field carries its own keys: Arabic, Latin and digits.
                let (kb_color, kb_fill) = if st.osk.open {
                    (theme.on_accent, theme.accent)
                } else {
                    (theme.bar_text_muted, Color32::TRANSPARENT)
                };
                if super::lens::button(ui, theme, Icon::Keyboard, kb_color, kb_fill, 44.0, true)
                    .on_hover_text("Keyboard: Arabic / Latin / digits")
                    .clicked()
                {
                    st.osk.open = !st.osk.open;
                    if st.osk.open {
                        ui.memory_mut(|m| m.surrender_focus(field_id));
                    }
                }
                if super::lens::button(
                    ui,
                    theme,
                    Icon::Close,
                    theme.bar_text_muted,
                    Color32::TRANSPARENT,
                    36.0,
                    true,
                )
                .on_hover_text("Close find")
                .clicked()
                {
                    st.osk.open = false;
                    event = Some(SidebarEvent::Close);
                }
            });

            // -- Results --
            if !st.hits.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("{} results", st.hits.len()))
                        .size(12.0)
                        .color(theme.bar_text_muted),
                );
                ui.add_space(4.0);
                for (i, hit) in st.hits.iter().enumerate() {
                    if result_row(ui, theme, Some(i) == st.selected, hit) {
                        st.selected = Some(i);
                        event = Some(SidebarEvent::HitSelected(i));
                    }
                }
            } else if st.searching {
                ui.add_space(8.0);
                ui.label(
                    RichText::new("Searching…")
                        .size(13.0)
                        .color(theme.bar_text_muted),
                );
            } else if !st.last_query.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("No matches for “{}”", st.last_query))
                        .size(13.0)
                        .color(theme.bar_text_muted),
                );
            }
            // Keep the last rows clear of the keyboard while it is up.
            if st.osk.open {
                ui.add_space(300.0);
            }
        });

    // The keyboard floats over the bottom of the screen.
    if st.osk.open {
        let half = ui.ctx().input(|i| i.content_rect().width()) * 0.5 + 1.0;
        let (ev, _) = osk::show(ui.ctx(), theme, &mut st.osk, &mut st.query, half);
        match ev {
            Some(osk::OskEvent::Changed | osk::OskEvent::Search) => {
                event = Some(SidebarEvent::QueryChanged(st.query.clone()));
            }
            Some(osk::OskEvent::Close) => st.osk.open = false,
            None => {}
        }
    }

    event
}

/// One search result: page column, snippet, soft wash when selected.
fn result_row(ui: &mut egui::Ui, theme: &Theme, selected: bool, hit: &SearchHit) -> bool {
    let h = 52.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter_at(rect);
        super::lens::highlight(
            ui,
            &resp,
            rect,
            14.0,
            theme,
            selected.then(|| super::lens::selected(theme)),
        );
        if selected {
            // small accent bar on the left edge, clear of the rounded corners
            let bar = Rect::from_min_max(
                pos2(rect.left(), rect.top() + 10.0),
                pos2(rect.left() + 3.0, rect.bottom() - 10.0),
            );
            p.rect_filled(bar, 1.0, theme.accent);
        }
        let snippet_font = FontId::proportional(13.0);
        let max_w = (rect.width() - 28.0).max(20.0);
        let snippet = fit_text(&p, &hit.snippet, &snippet_font, theme.bar_text, max_w);
        p.text(
            rect.left_top() + vec2(14.0, rect.height() * 0.5),
            Align2::LEFT_CENTER,
            snippet,
            snippet_font,
            theme.bar_text,
        );
    }
    resp.clicked()
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn fit_text(p: &egui::Painter, text: &str, font: &FontId, color: Color32, max_w: f32) -> String {
    let mut s = text.to_owned();
    loop {
        let candidate = if s.len() < text.len() {
            format!("{s}…")
        } else {
            s.clone()
        };
        let g = p.layout_no_wrap(candidate.clone(), font.clone(), color);
        if g.size().x <= max_w {
            return candidate;
        }
        if s.is_empty() {
            return String::new();
        }
        s.pop();
    }
}
