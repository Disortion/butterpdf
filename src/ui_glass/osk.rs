//! On-screen keyboard for the find field.
//!
//! egui text fields never summon the OS keyboard (neither Windows' touch
//! keyboard nor Android's IME), and a board or a tablet in a classroom has
//! no keyboard at all — the page dial already worked around this for page
//! numbers with its keypad; find gets the same treatment here.
//!
//! Arabic ships first (this viewer exists for Arabic documents) with a
//! Latin mode one tap away, plus digits, a wide space key, backspace, and a
//! key that runs the search immediately. Keys are painted text and vector
//! icons only — no emoji or Unicode arrows, which render as tofu on
//! Android (see `icons.rs`); Arabic labels draw through the embedded Noto
//! Sans Arabic face so they join properly (see `font.rs`).

use egui::{vec2, Align2, Pos2, Sense, Vec2};

use crate::ui::icons::{self, Icon};
use crate::ui::motion;
use crate::ui::theme::{Theme, TOUCH_TARGET};

// The keyboard's state and events are shared with the classic interface;
// only the keys below are drawn on glass.
pub use crate::ui::osk::{OskEvent, OskState};

/// Standard Arabic keyboard rows. "لا" is the lam-alef pair, one key just
/// like on a physical Arabic keyboard.
const AR_ROWS: [&[&str]; 3] = [
    &["ض", "ص", "ث", "ق", "ف", "غ", "ع", "ه", "خ", "ح", "ج", "د"],
    &["ش", "س", "ي", "ب", "ل", "ا", "ت", "ن", "م", "ك", "ط"],
    &["ئ", "ء", "ؤ", "ر", "لا", "ى", "ة", "و", "ز", "ظ", "ذ"],
];

/// Lower-case Latin rows; the matcher is case-insensitive, so no shift key.
const EN_ROWS: [&[&str]; 3] = [
    &["q", "w", "e", "r", "t", "y", "u", "i", "o", "p"],
    &["a", "s", "d", "f", "g", "h", "j", "k", "l"],
    &["z", "x", "c", "v", "b", "n", "m"],
];

const DIGITS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// Draw the keyboard above the bottom ledges, editing `query` in place.
/// `left` is the x the keyboard must keep clear of (the open find sidebar).
/// Returns this frame's action, if any, and the keyboard's screen rect
/// (empty when closed) so the viewer can refuse strokes started on it.
pub fn show(
    ctx: &egui::Context,
    theme: &Theme,
    st: &mut OskState,
    query: &mut String,
    left: f32,
) -> (Option<OskEvent>, egui::Rect) {
    let mut event = None;
    let screen = ctx.input(|i| i.content_rect());
    // Keys size from the widest row (12 Arabic keys), clamped so the
    // keyboard fits a phone and never grows past finger size.
    let gap = if screen.width() < 600.0 { 4.0 } else { 6.0 };
    let avail = (screen.width() - 24.0).max(120.0);
    let key = ((avail - 11.0 * gap) / 12.0).clamp(18.0, TOUCH_TARGET);
    let row_w = 12.0 * key + 11.0 * gap;
    let est_w = row_w + 24.0;
    let x = (left + 8.0)
        .min(screen.right() - est_w)
        .max(screen.left() + 8.0);
    // Phones (sidebar fills the width): no ledges below, so sit low.
    let bottom_gap = if left > screen.width() * 0.5 {
        12.0
    } else {
        88.0
    };
    let anchor = Pos2::new(x, screen.bottom() - bottom_gap);

    let t = motion::slide_in(ctx, "osk", 0.0);
    let area = egui::Area::new(egui::Id::unique("butterpdf-osk"))
        .order(egui::Order::Foreground)
        .pivot(Align2::LEFT_BOTTOM)
        .fixed_pos(anchor + vec2(0.0, (1.0 - t) * 40.0))
        .show(ctx, |ui| {
            ui.set_opacity(t.clamp(0.0, 1.0));
            egui::Frame::new()
                .fill(theme.bar_bg)
                .stroke(egui::Stroke::new(1.0, theme.hairline))
                .corner_radius(18)
                .inner_margin(egui::Margin::same(12))
                .shadow(Theme::panel_shadow())
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(gap, gap);

                    let rows: [&[&str]; 3] = if st.arabic { AR_ROWS } else { EN_ROWS };
                    // Capture the labels this frame opened with, so tapping
                    // the alphabet toggle flips every key on the SAME frame
                    // (evaluating them after the click would flip the bottom
                    // row one frame earlier than the letter rows).
                    let lang = if st.arabic { "ABC" } else { "عربي" };
                    let space_label = if st.arabic { "مسافة" } else { "Space" };
                    let go_label = if st.arabic { "ابحث" } else { "Find" };
                    for row in rows {
                        ui.horizontal(|ui| {
                            // Every row stretches to the full width so the
                            // frame never reflows when the alphabet flips.
                            ui.set_min_width(row_w);
                            for label in row {
                                if key_button(ui, theme, label, Vec2::splat(key))
                                    .on_hover_text(format!("Type {label}"))
                                    .clicked()
                                {
                                    query.push_str(label);
                                    event = Some(OskEvent::Changed);
                                }
                            }
                        });
                    }

                    // Arabic documents number years, suras, verses, pages.
                    ui.horizontal(|ui| {
                        ui.set_min_width(row_w);
                        for d in DIGITS {
                            if key_button(ui, theme, d, Vec2::splat(key * 0.85)).clicked() {
                                query.push_str(d);
                                event = Some(OskEvent::Changed);
                            }
                        }
                    });

                    // Close, alphabet, space, backspace, search.
                    ui.horizontal(|ui| {
                        ui.set_min_width(row_w);
                        if icon_key(ui, theme, Icon::Close, 40.0, key, false)
                            .on_hover_text("Close keyboard (Esc)")
                            .clicked()
                        {
                            event = Some(OskEvent::Close);
                        }
                        let lang_tip = if st.arabic {
                            "Switch to Latin letters"
                        } else {
                            "Switch to Arabic letters"
                        };
                        if word_key(ui, theme, lang, 88.0, key, false)
                            .on_hover_text(lang_tip)
                            .clicked()
                        {
                            st.arabic = !st.arabic;
                        }
                        let space_w = (row_w - (40.0 + 88.0 + 48.0 + 64.0) - 4.0 * gap).max(64.0);
                        if word_key(ui, theme, space_label, space_w, key, false)
                            .on_hover_text("Space")
                            .clicked()
                        {
                            query.push(' ');
                            event = Some(OskEvent::Changed);
                        }
                        if icon_key(ui, theme, Icon::Backspace, 48.0, key, false)
                            .on_hover_text("Backspace")
                            .clicked()
                        {
                            query.pop();
                            event = Some(OskEvent::Changed);
                        }
                        let go_tip = if st.arabic { "Search now" } else { "Find now" };
                        if word_key(ui, theme, go_label, 64.0, key, true)
                            .on_hover_text(go_tip)
                            .clicked()
                        {
                            event = Some(OskEvent::Search);
                        }
                    });
                });
        });
    (event, area.response.rect)
}

/// One painted key with a text label (a letter, digit, or short word).
fn key_button(ui: &mut egui::Ui, theme: &Theme, label: &str, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        paint_key(
            ui,
            theme,
            rect,
            resp.hovered() || resp.is_pointer_button_down_on(),
            false,
        );
        let pt = if label.chars().count() > 2 {
            15.0
        } else {
            20.0
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(pt),
            theme.bar_text,
        );
    }
    resp
}

/// A wide key with a word on it (language toggle, space, search).
fn word_key(
    ui: &mut egui::Ui,
    theme: &Theme,
    label: &str,
    w: f32,
    h: f32,
    accent: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        paint_key(
            ui,
            theme,
            rect,
            resp.hovered() || resp.is_pointer_button_down_on(),
            accent,
        );
        let col = if accent {
            theme.on_accent
        } else {
            theme.bar_text
        };
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(15.0),
            col,
        );
    }
    resp
}

/// A key with a painted vector icon on it (close, backspace).
fn icon_key(
    ui: &mut egui::Ui,
    theme: &Theme,
    icon: Icon,
    w: f32,
    h: f32,
    accent: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if ui.is_rect_visible(rect) {
        paint_key(
            ui,
            theme,
            rect,
            resp.hovered() || resp.is_pointer_button_down_on(),
            accent,
        );
        let col = if accent {
            theme.on_accent
        } else {
            theme.bar_text
        };
        icons::paint(ui, icon, rect.center(), w.min(h) * 0.28, col);
    }
    resp
}

/// The key surface: a quiet tile that tints on hover/press, accent when the
/// key is the search action.
fn paint_key(ui: &egui::Ui, theme: &Theme, rect: egui::Rect, hot: bool, accent: bool) {
    // The tile itself stays quiet; under a finger it gains glass, and the
    // search key is the one tinted action.
    ui.painter().rect_filled(rect, 8.0, theme.key_bg);
    if accent {
        butterglass::paint_glass(
            ui,
            rect,
            &super::lens::lozenge_style(theme, Some(super::lens::prominent(theme)))
                .with_corner_radius(8.0),
        );
    } else if hot {
        butterglass::paint_glass(
            ui,
            rect,
            &super::lens::lozenge_style(theme, None).with_corner_radius(8.0),
        );
    }
}
