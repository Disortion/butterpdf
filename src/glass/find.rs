//! The find panel on glass: the query field and its results — the classic
//! left sidebar, quiet and paper-like, with one input and the matches as
//! plain snippets. The selected row wears a soft accent wash and a small
//! accent bar.

use rust_glass::geometry::Rect;
use rust_glass::prelude::*;
use rust_glass::text::TextLayout;

use crate::search::SearchHit;

use crate::ui::osk::OskEvent;
use crate::ui::sidebar::SidebarEvent;
use crate::ui::theme::Theme;

use super::icons::button as icon_button;
use super::osk;
use super::theme::{dragged, gc, rect_between, touch_scroll};
use crate::ui::icons::Icon;

/// Draw the find panel into `rect`. Returns what the user did, and the
/// rects of the floating chrome (the on-screen keyboard).
#[allow(clippy::too_many_arguments)]
pub fn show(
    ctx: &mut Context,
    rect: Rect,
    theme: &Theme,
    st: &mut crate::ui::sidebar::SidebarState,
) -> (Option<SidebarEvent>, Vec<Rect>) {
    let mut event = None;
    let mut floating = Vec::new();
    Panel::new("glass-find", rect)
        .order(Order::Bar)
        .padding(12.0)
        .adaptive()
        .show(ctx, |ui| {
            // -- The find field: input with its clear button, then the
            //    keyboard toggle and close. It stays put while the results
            //    scroll below it. --
            let hint = if st.query.is_empty() {
                if crate::text::has_rtl(&st.last_query) || (st.osk.open && st.osk.arabic) {
                    "ابحث…"
                } else {
                    "Search…"
                }
            } else {
                ""
            };
            // The field would take the whole row and push the two buttons
            // off the panel: leave them their room.
            let field_w = (ui.available_width() - 44.0 - 36.0 - 12.0).max(80.0);
            ui.horizontal(|ui| {
                ui.spacing = 6.0;
                if ui
                    .add(
                        TextEdit::new(&mut st.query)
                            .hint(hint)
                            .search()
                            .width(field_w),
                    )
                    .changed
                {
                    event = Some(SidebarEvent::QueryChanged(st.query.clone()));
                }
                // Arabic from the phone keyboard never reaches this
                // app, so the field carries its own keys.
                let (kb_color, kb_fill) = if st.osk.open {
                    (theme.on_accent, theme.accent)
                } else {
                    (theme.bar_text_muted, egui::Color32::TRANSPARENT)
                };
                if icon_button(
                    ui,
                    theme,
                    Icon::Keyboard,
                    kb_color,
                    kb_fill,
                    44.0,
                    true,
                    8.0,
                )
                .clicked()
                {
                    st.osk.open = !st.osk.open;
                }
                if icon_button(
                    ui,
                    theme,
                    Icon::Close,
                    theme.bar_text_muted,
                    egui::Color32::TRANSPARENT,
                    36.0,
                    true,
                    8.0,
                )
                .clicked()
                {
                    st.osk.open = false;
                    event = Some(SidebarEvent::Close);
                }
            });
            ui.space(8.0);

            // -- Results --
            let view = ui.available();
            touch_scroll(ui, "find-scroll", view, false);
            ScrollArea::new().id("find-scroll").show(ui, |ui| {
                if !st.hits.is_empty() {
                    ui.caption(&format!("{} results", st.hits.len()));
                    ui.space(4.0);
                    for (i, hit) in st.hits.iter().enumerate() {
                        if result_row(ui, theme, Some(i) == st.selected, hit) {
                            st.selected = Some(i);
                            event = Some(SidebarEvent::HitSelected(i));
                        }
                    }
                } else if st.searching {
                    ui.caption("Searching…");
                } else if !st.last_query.is_empty() {
                    ui.caption(&format!("No matches for “{}”", st.last_query));
                }
                // Keep the last rows clear of the keyboard while it is up.
                if st.osk.open {
                    ui.space(300.0);
                }
            });
        });

    // The keyboard floats over the bottom of the screen.
    if st.osk.open {
        let half = ctx.screen.width() * 0.5 + 1.0;
        let (ev, osk_rect) = osk::show(ctx, theme, &mut st.osk, &mut st.query, half);
        match ev {
            Some(OskEvent::Changed | OskEvent::Search) => {
                event = Some(SidebarEvent::QueryChanged(st.query.clone()));
            }
            Some(OskEvent::Close) => st.osk.open = false,
            None => {}
        }
        floating.push(osk_rect);
    }
    (event, floating)
}

/// One search result: snippet, soft wash when selected.
fn result_row(ui: &mut Ui, theme: &Theme, selected: bool, hit: &SearchHit) -> bool {
    let h = 52.0;
    let resp = ui.allocate_response(vec2(ui.available_width(), h), Sense::Click);
    let rect = resp.rect;
    let mut p = ui.painter();
    if selected {
        p.fill(
            rect,
            Corner::Radius(10.0),
            gc(theme.accent.gamma_multiply(0.10)),
        );
        // Small accent bar on the left edge, clear of the rounded corners.
        let bar = rect_between(
            vec2(rect.min.x, rect.min.y + 10.0),
            vec2(rect.min.x + 3.0, rect.max.y - 10.0),
        );
        p.fill(bar, Corner::Radius(1.0), gc(theme.accent));
    } else if resp.hovered {
        p.fill(rect, Corner::Radius(10.0), gc(theme.key_bg));
    }
    drop(p);
    let snippet = fit_text(ui, &hit.snippet, (rect.width() - 28.0).max(20.0));
    let mut p = ui.painter();
    p.text(
        vec2(rect.min.x + 14.0, rect.center().y - snippet.size.y / 2.0),
        &snippet,
        gc(theme.bar_text),
    );
    resp.clicked() && !dragged(ui)
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn fit_text(ui: &mut Ui, text: &str, max_w: f32) -> std::rc::Rc<TextLayout> {
    let style = TextStyle::new(13.0);
    let mut s = text.to_owned();
    loop {
        let candidate = if s.len() < text.len() {
            format!("{s}…")
        } else {
            s.clone()
        };
        let layout = ui.layout_text(&candidate, &style);
        if layout.size.x <= max_w || s.is_empty() {
            return layout;
        }
        s.pop();
    }
}
