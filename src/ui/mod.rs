//! Edge-inspired UI. Modules:
//!
//! * [`theme`] — the color/sizing tokens (Edge chrome palette).
//! * [`filepicker`] — in-app file browser (Android has no native dialog).
//! * [`filedialog`] — native desktop open-file dialog, off the UI thread.
//! * [`field`] — the text input (find box, file search), shaped and edited
//!   by cosmic-text so Arabic carets, selection and IME behave.
//! * [`ink`] / [`inkbar`] — pen tools, colours, the chip palette the left
//!   ledge shows while a tool is active, and the edit history / hit
//!   testing shared by every ink surface.
//! * [`shapes`] — outlines for the line, arrow, circle, cloud and other
//!   shape tools.
//! * [`toolpill`] — the floating tool pill that replaced the top bar: shown
//!   when the page is tapped, with zoom and ⋯ cards under it.
//! * [`segmented`] — the sliding pill switch shared by the file picker, the
//!   PDF / Whiteboard switch and the tabs.
//! * [`osk`] — the on-screen Arabic / Latin keyboard: the phone keyboard
//!   never delivers Arabic to a native-activity app, so the fields carry
//!   their own keys.
//! * [`font`] — Source Sans 3 (UI), Source Serif 4 (titles) and Noto Sans
//!   Arabic for RTL UI strings.
//! * [`viewer`] — the PDF canvas: scroll, zoom, tile scheduling, ink.
//! * [`whiteboard`] — the writing surfaces: infinite boards, no PDF
//!   behind them, arrows to travel between them.
//! * [`toolbar`] — top strip plus the two bottom ledges (ink docks left,
//!   navigation docks right).
//! * [`settings`] — the settings page: theme cards and render switches.
//! * [`tabs`] — the document-tab strip (shown with 2+ open PDFs).
//! * [`sidebar`] — thumbnails + search results panel.
//! * [`gestures`] — StarBoard/touch handling: pan, pinch, two-finger,
//!   pen-with-barrel, palm rejection.
//! * [`icons`] / [`lucide`] — Lucide icon geometry, stroked as polylines.

pub mod colorpicker;
pub mod field;
pub mod filedialog;
pub mod filepicker;
pub mod font;
pub mod gestures;
pub mod icons;
pub mod ink;
pub mod inkbar;
pub mod lucide;
pub mod motion;
pub mod osk;
pub mod segmented;
pub mod settings;
pub mod shapes;
pub mod sidebar;
pub mod splash;
pub mod tabs;
pub mod theme;
pub mod toolbar;
pub mod toolpill;
pub mod viewer;
pub mod whiteboard;

pub use viewer::Viewer;
