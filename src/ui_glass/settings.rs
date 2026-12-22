//! The settings page: theme cards and rendering switches, in one modal
//! window over whatever screen is showing (document, board or empty).
//!
//! Everything here is painted, like the rest of the chrome — the theme
//! cards preview each palette with its real tokens (strip, canvas,
//! paper, accent), and the switches are drawn tracks with a knob, so the
//! page reads identically on every platform and stays finger-sized. The
//! changes apply immediately: a theme click repaints the whole app, a
//! switch flips its render path the same frame (nothing to restart).
//! Persistence is the caller's business — `app.rs` writes the settings
//! file the moment something here changes.

use egui::{
    pos2, vec2, Align, Align2, Color32, FontId, Order, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, Vec2,
};

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::{Mode, Theme};
use crate::ui::viewer::RenderOpts;

/// Set (in egui's temp data) when the user flips the Liquid Glass switch; the
/// app reads and clears it, then restarts into the other interface.
pub fn glass_switch_id() -> egui::Id {
    egui::Id::unique("settings-switch-glass")
}

/// The settings sheet. Returns the theme the user picked, if any: applying
/// it (rebuilding tokens, repainting, saving) is the app's job.
///
/// A dimmed scrim covers the screen behind it. It swallows every touch,
/// so nothing underneath scrolls or draws while the sheet is up, and a tap
/// on it closes the sheet.
pub fn show(
    ctx: &egui::Context,
    theme: &Theme,
    current: Mode,
    render: &mut RenderOpts,
    open: &mut bool,
    t: f32,
) -> Option<Mode> {
    let mut picked = None;
    let screen = ctx.input(|i| i.content_rect());

    let scrim = egui::Area::new(egui::Id::unique("settings-scrim"))
        .order(Order::Foreground)
        .fixed_pos(screen.min)
        .interactable(*open)
        .show(ctx, |ui| {
            let r = ui.allocate_rect(screen, Sense::click_and_drag());
            let alpha = if theme.mode.is_dark() { 150 } else { 90 };
            ui.painter().rect_filled(
                screen,
                0.0,
                Color32::from_black_alpha((f32::from(alpha as u8) * t) as u8),
            );
            r
        });
    if scrim.inner.clicked() {
        *open = false;
    }

    // Fit phones: never wider or taller than the screen; the sheet is as
    // tall as what it holds, and past the screen the rows scroll under the
    // title.
    let width = (screen.width() - 24.0).clamp(260.0, 480.0);
    let height = (screen.height() - 24.0).max(200.0);
    let margin = 18.0;
    // It springs up from the middle of the screen and sinks back into it.
    let page = egui::Id::unique("settings-page");
    super::pop(ctx, Order::Foreground, page, screen.center(), t, 0.86);
    let leaving = !*open;
    let sheet = egui::Area::new(page)
        .order(Order::Foreground)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .interactable(!leaving)
        .show(ctx, |ui| {
            ui.set_opacity(super::ease_out(t));
            // One sheet of liquid glass, sized to its content.
            butterglass::Glass::new(super::sheet(theme))
                .inner_margin(egui::Margin::same(margin as i8))
                .show(ui, |ui| {
                    ui.set_width(width - 2.0 * margin);
                    ui.spacing_mut().item_spacing.y = 8.0;
                    header(ui, theme, open);
                    ui.add_space(2.0);
                    egui::ScrollArea::vertical()
                        .max_height((height - 2.0 * margin - 56.0).max(120.0))
                        .auto_shrink([false, true])
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            picked = body(ui, ctx, theme, current, render);
                        });
                });
        });
    // The scrim and the sheet are two areas of one order, and egui raises
    // whichever was last pressed: after closing by a click outside, the
    // scrim would sit above the sheet next time and swallow every click.
    ctx.move_to_top(sheet.response.layer_id);
    picked
}

/// The rows of the sheet.
fn body(
    ui: &mut Ui,
    ctx: &egui::Context,
    theme: &Theme,
    current: Mode,
    render: &mut RenderOpts,
) -> Option<Mode> {
    section_label(ui, theme, "Theme");
    let picked = theme_cards(ui, current, theme);
    ui.add_space(10.0);

    section_label(ui, theme, "Page rendering");
    card(ui, theme, |ui| {
        toggle(
            ui,
            theme,
            "Blurred preview",
            "Show a low-detail page while the sharp one renders. Off keeps \
             pages blank until they are fully sharp.",
            &mut render.placeholders,
        );
        divider(ui, theme);
        toggle(
            ui,
            theme,
            "Crisp scrolling",
            "Draw missing tiles while scrolling so text never blurs. Turn \
             off on very slow devices.",
            &mut render.crisp_scrolling,
        );
        divider(ui, theme);
        toggle(
            ui,
            theme,
            "Page prefetch",
            "Render the next and previous pages in the background so page \
             turns are instant.",
            &mut render.prefetch,
        );
    });

    ui.add_space(10.0);
    section_label(ui, theme, "Liquid Glass");
    card(ui, theme, |ui| {
        toggle(
            ui,
            theme,
            "Reduce transparency",
            "Frostier glass that hides more of what is behind it.",
            &mut render.glass_reduce_transparency,
        );
        divider(ui, theme);
        toggle(
            ui,
            theme,
            "Increase contrast",
            "Nearly solid black or white glass with a contrasting border.",
            &mut render.glass_increase_contrast,
        );
        divider(ui, theme);
        toggle(
            ui,
            theme,
            "Reduce motion",
            "No glow under your finger and no materialize animation.",
            &mut render.glass_reduce_motion,
        );
    });

    // The classic interface: on the desktop a second program beside this
    // one; on Android both interfaces are inside this app and releases
    // carry both.
    if crate::ui_mode::available(crate::ui_mode::UiMode::Classic) {
        ui.add_space(10.0);
        section_label(ui, theme, "Interface");
        card(ui, theme, |ui| {
            let mut on = false;
            let resp = toggle(
                ui,
                theme,
                "Classic interface",
                "The original interface: the same features, drawn the classic \
                 way. The app restarts.",
                &mut on,
            );
            super::log_rect("glass-switch", resp.rect, "");
            if on {
                ctx.data_mut(|d| d.insert_temp(glass_switch_id(), true));
            }
        });
    }
    ui.add_space(6.0);
    ui.add(
        egui::Label::new(
            RichText::new(format!(
                "ButterPDF {}. Tile memory adapts to the device on its own.",
                env!("CARGO_PKG_VERSION")
            ))
            .size(12.5)
            .color(theme.bar_text_muted),
        )
        .wrap(),
    );
    picked
}

/// A group of rows on the sheet: a see-through fill and a hairline, content
/// rather than another sheet of glass (glass never stacks on glass).
fn card(ui: &mut Ui, theme: &Theme, rows: impl FnOnce(&mut Ui)) {
    let card = egui::Frame::new()
        .fill(theme.bar_bg.gamma_multiply(0.3))
        .corner_radius(16)
        .show(ui, |ui| {
            // The frame hugs its rows, so claim the full width first.
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            rows(ui);
        });
    super::lens::rim(ui, card.response.rect, 16.0, theme);
}

/// Title row with a close button (the window itself is chrome-less).
fn header(ui: &mut Ui, theme: &Theme, open: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Settings")
                .font(FontId::new(26.0, uifont::display()))
                .color(theme.bar_text),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if super::lens::button(
                ui,
                theme,
                Icon::Close,
                theme.bar_text,
                Color32::TRANSPARENT,
                40.0,
                true,
            )
            .on_hover_text("Close settings (Esc)")
            .clicked()
            {
                *open = false;
            }
        });
    });
}

fn section_label(ui: &mut Ui, theme: &Theme, text: &str) {
    ui.label(
        RichText::new(text)
            .font(FontId::new(14.0, uifont::semibold()))
            .color(theme.bar_text_muted),
    );
}

fn divider(ui: &mut Ui, theme: &Theme) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [
            pos2(rect.left() + 16.0, rect.center().y),
            pos2(rect.right() - 16.0, rect.center().y),
        ],
        Stroke::new(1.0, theme.hairline),
    );
}

/// Two cards per row, one per mode, each drawn with that mode's own tokens.
fn theme_cards(ui: &mut Ui, current: Mode, theme: &Theme) -> Option<Mode> {
    let mut picked = None;
    let gap = 10.0;
    let width = ((ui.available_width() - gap) / 2.0).floor();
    let modes = [Mode::Light, Mode::Dark, Mode::Sepia, Mode::Midnight];
    for pair in modes.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for &mode in pair {
                if theme_card(ui, mode, width, mode == current, theme) {
                    picked = Some(mode);
                }
            }
        });
    }
    picked
}

/// A miniature of the app in one palette: chrome strip, canvas, a page, the
/// accent, and the theme's name on its own bar. The chosen one wears an
/// accent ring and a tick.
fn theme_card(ui: &mut Ui, mode: Mode, width: f32, selected: bool, chrome: &Theme) -> bool {
    let preview = Theme::new(mode);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, 96.0), Sense::click());
    if ui.is_rect_visible(rect) {
        // The chosen palette sits on a halo of tinted glass.
        super::lens::highlight(
            ui,
            &resp,
            rect.expand(4.0),
            18.0,
            chrome,
            selected.then(|| super::lens::selected(chrome)),
        );
        let p = ui.painter();
        p.rect_filled(rect, 14, preview.canvas_bg);
        // The page on the canvas.
        let page = Rect::from_min_size(
            rect.min + vec2(14.0, 16.0),
            vec2(rect.width() * 0.34, rect.height() - 16.0 - 34.0),
        );
        p.rect_filled(page, 3, preview.paper);
        for i in 0..3 {
            let y = page.top() + 8.0 + i as f32 * 8.0;
            p.line_segment(
                [
                    pos2(page.left() + 5.0, y),
                    pos2(page.right() - 5.0 - i as f32 * 6.0, y),
                ],
                Stroke::new(2.0, preview.bar_text_muted.gamma_multiply(0.5)),
            );
        }
        // The accent, as a button on the canvas.
        let chip = Rect::from_min_size(
            pos2(page.right() + 14.0, page.top() + 4.0),
            vec2(rect.width() * 0.26, 18.0),
        );
        p.rect_filled(chip, 9, preview.accent);
        // The name, on the theme's own bar.
        let bar = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 30.0), rect.max);
        p.rect_filled(
            bar,
            egui::CornerRadius {
                nw: 0,
                ne: 0,
                sw: 14,
                se: 14,
            },
            preview.bar_bg,
        );
        p.text(
            pos2(bar.left() + 14.0, bar.center().y),
            Align2::LEFT_CENTER,
            mode.name(),
            FontId::new(14.0, uifont::semibold()),
            preview.bar_text,
        );
        if selected {
            let dot = pos2(rect.right() - 20.0, bar.center().y);
            p.circle_filled(dot, 10.0, chrome.accent);
            icons::paint(ui, Icon::Done, dot, 6.0, chrome.on_accent);
        } else {
            let ring = if resp.hovered() {
                chrome.bar_text_muted
            } else {
                chrome.hairline
            };
            p.rect_stroke(rect, 14, Stroke::new(1.5, ring), StrokeKind::Inside);
        }
    }
    resp.on_hover_text(format!("Theme: {}", mode.name()))
        .clicked()
}

/// One switch row: label and a wrapped hint on the left, the switch on the
/// right, the whole row one touch target. Flips `on`.
fn toggle(ui: &mut Ui, theme: &Theme, label: &str, hint: &str, on: &mut bool) -> egui::Response {
    let width = ui.available_width();
    let (pad_x, pad_y) = (16.0, 14.0);
    let switch = vec2(52.0, 30.0);
    let text_w = (width - 2.0 * pad_x - switch.x - 14.0).max(80.0);
    let painter = ui.painter();
    let label_g = painter.layout(
        label.to_owned(),
        FontId::new(16.0, uifont::semibold()),
        theme.bar_text,
        text_w,
    );
    let hint_g = painter.layout(
        hint.to_owned(),
        FontId::proportional(13.5),
        theme.bar_text_muted,
        text_w,
    );
    let height = (2.0 * pad_y + label_g.size().y + 4.0 + hint_g.size().y).max(64.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        if resp.is_pointer_button_down_on() {
            p.rect_filled(rect, 14, theme.hairline.gamma_multiply(0.5));
        }
        let top = rect.top() + pad_y;
        let hint_y = top + label_g.size().y + 4.0;
        p.galley(pos2(rect.left() + pad_x, top), label_g, theme.bar_text);
        p.galley(
            pos2(rect.left() + pad_x, hint_y),
            hint_g,
            theme.bar_text_muted,
        );
        // The switch: a track with a knob.
        let track = Rect::from_center_size(
            pos2(rect.right() - pad_x - switch.x / 2.0, rect.center().y),
            switch,
        );
        let knob_r = switch.y / 2.0 - 3.0;
        let pressed = resp.is_pointer_button_down_on();
        // While held, the knob lifts out of the track and stretches: it
        // turns into a little piece of glass you can see the track through.
        let lift = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("lift"), pressed, 0.14);
        let knob_w = 2.0 * knob_r * (1.0 + 0.45 * lift);
        let knob_x = if *on {
            track.right() - 3.0 - knob_w / 2.0
        } else {
            track.left() + 3.0 + knob_w / 2.0
        };
        p.rect_filled(
            track,
            switch.y / 2.0,
            if *on { theme.accent } else { theme.key_bg },
        );
        if !*on {
            p.rect_stroke(
                track,
                switch.y / 2.0,
                Stroke::new(1.5, theme.hairline),
                StrokeKind::Inside,
            );
        }
        let knob =
            Rect::from_center_size(pos2(knob_x, track.center().y), vec2(knob_w, 2.0 * knob_r));
        let solid = if *on {
            theme.on_accent
        } else {
            theme.bar_text_muted
        };
        if lift > 0.01 {
            // Shadow, a see-through body, and a bright rim.
            p.rect_filled(
                knob.translate(vec2(0.0, 1.5)).expand(1.0),
                knob_r,
                Color32::from_black_alpha((38.0 * lift) as u8),
            );
            p.rect_filled(knob, knob_r, solid.gamma_multiply(1.0 - 0.72 * lift));
            p.rect_filled(knob, knob_r, Color32::from_white_alpha((46.0 * lift) as u8));
            p.rect_stroke(
                knob,
                knob_r,
                Stroke::new(1.3, Color32::from_white_alpha((200.0 * lift) as u8)),
                StrokeKind::Inside,
            );
        } else {
            p.circle_filled(knob.center(), knob_r, solid);
        }
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if resp.clicked() {
        *on = !*on;
    }
    resp
}
