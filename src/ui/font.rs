//! Font setup for the app's own text (chrome, file names, dialogs):
//!
//! * **Figtree**: the UI face. A clean, friendly geometric sans with open
//!   shapes that stays legible on glass.
//! * **Outfit SemiBold**: titles (the start page, "Settings").
//! * **Noto Sans Arabic**: every Arabic glyph, in the weight that matches the
//!   Latin face around it. Page content itself is rasterized by MuPDF, which
//!   does its own font handling, so this only affects chrome text.
//!
//! egui's built-in shaper already applies Arabic joining when the font has
//! the glyph variants (Noto Sans Arabic does); this module just makes the
//! faces available and puts Arabic first in the fallback chain after the
//! default.

use std::sync::Arc;

pub const LATIN_REGULAR: &[u8] = include_bytes!("../../assets/fonts/Figtree-Regular.ttf");
pub const LATIN_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Figtree-SemiBold.ttf");
pub const DISPLAY_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Outfit-SemiBold.ttf");
pub const ARABIC_REGULAR: &[u8] = include_bytes!("../../assets/fonts/NotoSansArabic-Regular.ttf");
pub const ARABIC_BOLD: &[u8] = include_bytes!("../../assets/fonts/NotoSansArabic-Bold.ttf");

/// Family for numerals and short labels that need more weight than body
/// text (the zoom readout, the chosen tab): Figtree SemiBold, with
/// Arabic Bold behind it for Arabic names.
pub fn semibold() -> egui::FontFamily {
    egui::FontFamily::Name("semibold".into())
}

/// Family for titles: Outfit SemiBold, then Arabic Bold.
pub fn display() -> egui::FontFamily {
    egui::FontFamily::Name("display".into())
}

/// Install the UI faces into the given egui font definitions.
///
/// Call once at startup before the first frame.
pub fn install(fonts: &mut egui::FontDefinitions) {
    for (name, bytes) in [
        ("Figtree", LATIN_REGULAR),
        ("Figtree SemiBold", LATIN_SEMIBOLD),
        ("Outfit SemiBold", DISPLAY_SEMIBOLD),
        ("Noto Sans Arabic", ARABIC_REGULAR),
        ("Noto Sans Arabic Bold", ARABIC_BOLD),
    ] {
        fonts.font_data.insert(
            name.to_owned(),
            std::sync::Arc::new(egui::FontData::from_static(bytes)),
        );
    }
    // Arabic glyph fallback resolves right after the Latin face.
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        if let Some(list) = fonts.families.get_mut(&family) {
            list.insert(1, "Noto Sans Arabic".to_owned());
            list.push("Noto Sans Arabic Bold".to_owned());
        }
    }
    // Figtree leads the proportional family; egui's bundled face stays
    // behind it for symbols these faces do not carry.
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "Figtree".to_owned());
    }
    fonts.families.insert(
        semibold(),
        vec![
            "Figtree SemiBold".to_owned(),
            "Noto Sans Arabic Bold".to_owned(),
            "Figtree".to_owned(),
        ],
    );
    fonts.families.insert(
        display(),
        vec![
            "Outfit SemiBold".to_owned(),
            "Noto Sans Arabic Bold".to_owned(),
            "Figtree SemiBold".to_owned(),
        ],
    );
}

/// Face size probe used by tests — real assertion happens through egui, so
/// here we just sanity check the TTF parses with ttf-parser.
pub fn faces_parse() -> bool {
    for bytes in [
        LATIN_REGULAR,
        LATIN_SEMIBOLD,
        DISPLAY_SEMIBOLD,
        ARABIC_REGULAR,
        ARABIC_BOLD,
    ] {
        if ttf_parser::Face::parse(bytes, 0).is_err() {
            return false;
        }
    }
    true
}

/// Shared font bytes for the ink-canvas HUD when we draw text via
/// epaint outside egui's layout (kept for future use).
#[allow(dead_code)]
pub fn arabic_regular_arc() -> Arc<&'static [u8]> {
    Arc::new(ARABIC_REGULAR)
}

#[cfg(test)]
mod tests {
    #[test]
    fn embedded_fonts_parse() {
        assert!(super::faces_parse());
    }

    #[test]
    fn faces_are_ttf_magic() {
        assert_eq!(&super::ARABIC_REGULAR[..4], b"\x00\x01\x00\x00");
        assert_eq!(&super::ARABIC_BOLD[..4], b"\x00\x01\x00\x00");
        assert_eq!(&super::LATIN_REGULAR[..4], b"\x00\x01\x00\x00");
        assert_eq!(&super::LATIN_SEMIBOLD[..4], b"\x00\x01\x00\x00");
    }
}
