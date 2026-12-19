//! The classic interface's chrome, re-drawn as liquid glass.
//!
//! Every module here is the classic one from `crate::ui` — same layout,
//! same measurements, same controls — with its chrome surfaces painted by
//! [`egui_glass`] instead of opaque fills. The engine modules (viewer,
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
use egui_glass::GlassStyle;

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
