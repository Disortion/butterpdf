//! The classic interface's chrome, re-drawn as liquid glass.
//!
//! Every module here is the classic one from `crate::ui` — same layout,
//! same measurements, same controls — with its chrome surfaces painted by
//! [`butterglass`] instead of opaque fills. The engine modules (viewer,
//! whiteboard surface, gestures, ink, search) are shared outright; only
//! the chrome is mirrored here.

pub mod filepicker;
pub mod inkbar;
pub mod osk;
pub mod settings;
pub mod sidebar;
pub mod tabs;
pub mod toolbar;
pub mod toolpill;

use crate::ui::theme::Theme;
use butterglass::GlassStyle;

/// The glass material the pill, ledges and cards are made of: Apple's
/// "regular" glass, tinted the way the app's theme reads (a dark lift
/// for dark modes so the chrome still reads as chrome, not as holes).
pub fn chrome(theme: &Theme) -> GlassStyle {
    if theme.mode.is_dark() {
        GlassStyle::dark()
    } else {
        GlassStyle::regular()
    }
}

/// The sheet material for large surfaces (find panel, settings sheet):
/// plain frosted glass, theme-aware.
pub fn sheet(theme: &Theme) -> GlassStyle {
    if theme.mode.is_dark() {
        GlassStyle::panel_dark()
    } else {
        GlassStyle::panel()
    }
}

/// A smoke-test line, logged once per distinct value. The Android driver
/// taps what these lines name; a picker redrawing at 60 fps would
/// otherwise flood logcat (twice over: once for the off-screen pass).
pub fn log_once(line: String) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    if !seen
        .lock()
        .expect("glass rect log lock poisoned")
        .insert(line.clone())
    {
        return;
    }
    log::info!("{line}");
}

/// A `glass rect` line for the smoke test, deduplicated per distinct value.
pub fn log_rect(what: &str, rect: egui::Rect, suffix: &str) {
    log_once(format!(
        "glass rect {what} {:.0},{:.0},{:.0},{:.0}{suffix}",
        rect.left(),
        rect.top(),
        rect.width(),
        rect.height()
    ));
}
