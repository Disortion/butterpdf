//! The settings sheet on glass: theme cards and rendering switches, in
//! one modal over whatever screen is showing — the classic page, with
//! theme cards that preview each palette with its own tokens. Changes
//! apply immediately; persistence is the shell's business.

use rust_glass::geometry::Rect;
use rust_glass::prelude::*;

use crate::ui::icons::Icon;
use crate::ui::theme::{Mode, Theme};
use crate::ui::viewer::RenderOpts;

use super::icons::{button as icon_button, paint as icon};
use super::theme::{circle, gc, log_rect, rect_between, touch_scroll};

/// The settings sheet. Returns the theme the user picked, if any, and
/// sets `glass_switch` when the user flipped the Liquid Glass interface
/// switch (the shell restarts into the other interface).
pub fn show(
    ctx: &mut Context,
    theme: &Theme,
    current: Mode,
    render: &mut RenderOpts,
    open: &mut bool,
    glass_switch: &mut bool,
) -> Option<Mode> {
    let mut picked = None;
    let mut close = false;
    // The modal grows to fit what it holds; a scroll area with no height of
    // its own would take the modal's whole (unbounded) budget and push the
    // sheet far off the screen. Give it a height that fits the window.
    let height = (ctx.screen.height() * 0.8 - 40.0).clamp(240.0, 720.0);
    modal(ctx, Id::new("glass-settings"), open, 460.0, |ui| {
        let width = ui.available_width();
        let view = Rect::from_min_size(ui.available().min, vec2(width, height));
        touch_scroll(ui, "settings-scroll", view, false);
        ScrollArea::new()
            .id("settings-scroll")
            .height(height)
            .show(ui, |ui| {
                ui.spacing = 8.0;
                header(ui, theme, &mut close);
                ui.space(4.0);
                ui.caption("Theme");
                picked = theme_cards(ui, current, theme);
                ui.space(10.0);
                ui.caption("Page rendering");
                ui.card(|ui| {
                    ui.spacing = 0.0;
                    toggle(
                        ui,
                        theme,
                        "Blurred preview",
                        "Show a low-detail page while the sharp one renders. Off keeps \
                     pages blank until they are fully sharp.",
                        &mut render.placeholders,
                    );
                    ui.separator();
                    toggle(
                        ui,
                        theme,
                        "Crisp scrolling",
                        "Draw missing tiles while scrolling so text never blurs. Turn \
                     off on very slow devices.",
                        &mut render.crisp_scrolling,
                    );
                    ui.separator();
                    toggle(
                        ui,
                        theme,
                        "Page prefetch",
                        "Render the next and previous pages in the background so page \
                     turns are instant.",
                        &mut render.prefetch,
                    );
                });
                if crate::ui_mode::available(crate::ui_mode::UiMode::Classic) {
                    // This interface's switch goes back the other way.
                    ui.space(10.0);
                    ui.caption("Interface");
                    ui.card(|ui| {
                        ui.spacing = 0.0;
                        let mut on = false;
                        let resp = toggle(
                            ui,
                            theme,
                            "Classic interface",
                            "The original egui interface: the same features, drawn the \
                         classic way. The app restarts.",
                            &mut on,
                        );
                        log_rect("glass-switch", resp.rect);
                        if on {
                            *glass_switch = true;
                        }
                    });
                }
                ui.space(6.0);
                let _ = width;
                ui.caption(&format!(
                    "ButterPDF {}. Tile memory adapts to the device on its own.",
                    env!("CARGO_PKG_VERSION")
                ));
            });
    });
    if close {
        *open = false;
    }
    picked
}

/// Title row with a close button.
fn header(ui: &mut Ui, theme: &Theme, close: &mut bool) {
    ui.horizontal(|ui| {
        ui.heading("Settings");
        ui.with_max_width(ui.available_width(), |ui| {
            ui.horizontal_right(|ui| {
                if icon_button(
                    ui,
                    theme,
                    Icon::Close,
                    theme.bar_text,
                    egui::Color32::TRANSPARENT,
                    40.0,
                    true,
                    8.0,
                )
                .clicked()
                {
                    *close = true;
                }
            });
        });
    });
}

/// Two cards per row, one per mode, each drawn with that mode's own
/// tokens.
fn theme_cards(ui: &mut Ui, current: Mode, theme: &Theme) -> Option<Mode> {
    let mut picked = None;
    let gap = 10.0;
    let width = ((ui.available_width() - gap) / 2.0).floor();
    let modes = [Mode::Light, Mode::Dark, Mode::Sepia, Mode::Midnight];
    for pair in modes.chunks(2) {
        ui.horizontal(|ui| {
            ui.spacing = gap;
            for &mode in pair {
                if theme_card(ui, mode, width, mode == current, theme) {
                    picked = Some(mode);
                }
            }
        });
    }
    picked
}

/// A miniature of the app in one palette.
fn theme_card(ui: &mut Ui, mode: Mode, width: f32, selected: bool, chrome: &Theme) -> bool {
    let preview = Theme::new(mode);
    let resp = ui.allocate_response(vec2(width, 96.0), Sense::Click);
    let rect = resp.rect;
    let mut p = ui.painter();
    p.fill(rect, Corner::Radius(14.0), gc(preview.canvas_bg));
    // The page on the canvas.
    let page = Rect::from_min_size(
        rect.min + vec2(14.0, 16.0),
        vec2(rect.width() * 0.34, rect.height() - 16.0 - 34.0),
    );
    p.fill(page, Corner::Radius(3.0), gc(preview.paper));
    for i in 0..3 {
        let y = page.min.y + 8.0 + i as f32 * 8.0;
        p.line(
            vec2(page.min.x + 5.0, y),
            vec2(page.max.x - 5.0 - i as f32 * 6.0, y),
            2.0,
            gc(preview.bar_text_muted.gamma_multiply(0.5)),
        );
    }
    // The accent, as a button on the canvas.
    let chip = Rect::from_min_size(
        vec2(page.max.x + 14.0, page.min.y + 4.0),
        vec2(rect.width() * 0.26, 18.0),
    );
    p.fill(chip, Corner::Radius(9.0), gc(preview.accent));
    // The name, on the theme's own bar.
    let bar = rect_between(vec2(rect.min.x, rect.max.y - 30.0), rect.max);
    p.fill(
        Rect::from_min_size(vec2(bar.min.x, bar.min.y), vec2(bar.width(), 14.0)),
        Corner::Radius(0.0),
        gc(preview.bar_bg),
    );
    p.fill(bar, Corner::Radius(0.0), gc(preview.bar_bg));
    p.fill(
        rect_between(
            vec2(bar.min.x, bar.min.y),
            vec2(bar.max.x, bar.min.y + 14.0),
        ),
        Corner::Radius(0.0),
        gc(preview.bar_bg),
    );
    drop(p);
    let name = ui.layout_text(mode.name(), &TextStyle::new(14.0).weight(Weight::Semibold));
    let mut p = ui.painter();
    p.text(
        vec2(bar.min.x + 14.0, bar.center().y - name.size.y / 2.0),
        &name,
        gc(preview.bar_text),
    );
    if selected {
        p.stroke(rect, Corner::Radius(14.0), 3.0, gc(chrome.accent));
        let dot = vec2(rect.max.x - 20.0, bar.center().y);
        circle(&mut p, dot, 10.0, gc(chrome.accent));
        icon(&mut p, Icon::Done, dot, 6.0, chrome.on_accent);
    } else {
        let ring_col = if resp.hovered {
            chrome.bar_text_muted
        } else {
            chrome.hairline
        };
        p.stroke(rect, Corner::Radius(14.0), 1.5, gc(ring_col));
    }
    resp.clicked()
}

/// One switch row: label and a wrapped hint on the left, the switch on
/// the right, the whole row one touch target. Flips `on`. Returns the
/// row's response (the smoke test taps it).
fn toggle(ui: &mut Ui, theme: &Theme, label: &str, hint: &str, on: &mut bool) -> Response {
    let width = ui.available_width();
    let (pad_x, pad_y) = (16.0, 14.0);
    let switch = vec2(52.0, 30.0);
    let text_w = (width - 2.0 * pad_x - switch.x - 14.0).max(80.0);
    let label_layout = ui.layout_text(
        label,
        &TextStyle::new(16.0).weight(Weight::Semibold).wrap(text_w),
    );
    let hint_layout = ui.layout_text(hint, &TextStyle::new(13.5).wrap(text_w));
    let height = (2.0 * pad_y + label_layout.size.y + 4.0 + hint_layout.size.y).max(64.0);
    let resp = ui.allocate_response(vec2(width, height), Sense::Click);
    let rect = resp.rect;
    let mut p = ui.painter();
    if resp.held {
        p.fill(
            rect,
            Corner::Radius(14.0),
            gc(theme.hairline.gamma_multiply(0.5)),
        );
    }
    let top = rect.min.y + pad_y;
    p.text(
        vec2(rect.min.x + pad_x, top),
        &label_layout,
        gc(theme.bar_text),
    );
    p.text(
        vec2(rect.min.x + pad_x, top + label_layout.size.y + 4.0),
        &hint_layout,
        gc(theme.bar_text_muted),
    );
    // The switch: a track with a knob.
    let track = Rect::from_center_size(
        vec2(rect.max.x - pad_x - switch.x / 2.0, rect.center().y),
        switch,
    );
    let knob_r = switch.y / 2.0 - 3.0;
    let knob_x = if *on {
        track.max.x - 3.0 - knob_r
    } else {
        track.min.x + 3.0 + knob_r
    };
    p.fill(
        track,
        Corner::Radius(switch.y / 2.0),
        gc(if *on { theme.accent } else { theme.key_bg }),
    );
    if !*on {
        p.stroke(
            track,
            Corner::Radius(switch.y / 2.0),
            1.5,
            gc(theme.hairline),
        );
    }
    circle(
        &mut p,
        vec2(knob_x, track.center().y),
        knob_r,
        gc(if *on {
            theme.on_accent
        } else {
            theme.bar_text_muted
        }),
    );
    if resp.clicked() {
        *on = !*on;
    }
    resp
}
