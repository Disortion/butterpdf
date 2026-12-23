//! ButterPDF — the Liquid Glass application shell.
//!
//! This is the classic shell (`crate::app`) with its chrome re-drawn as
//! liquid glass: the same state machine, the same tabs, the same
//! viewer, the same find and settings — one `butterglass::LiveBackdrop`
//! under the central panel makes every floating surface (pill, ledges,
//! sheets, the on-screen keyboard) refract the page beneath it, and the
//! chrome modules come from `crate::ui_glass` instead of `crate::ui`.
//!
//! Everything here is platform-agnostic. The desktop entry point lives in
//! `src/main.rs`; the Android entry point (`android_main`) lives in
//! `src/platform/android.rs`. Both create the same `App`.
//!
//! Documents open as **tabs**: the first PDF fills the screen exactly as
//! it always did, and a second one grows a tab strip under the top bar
//! (Edge-style). Every tab owns its viewer (scroll, zoom, ink, tile
//! cache) and its find state; background tabs are parked
//! (`Viewer::pause`) so an idle open PDF costs a few MiB, not a render
//! pipeline.
use crate::core::engine;
use crate::core::loader::{self, OpenEvent};
use crate::core::memory::{self, Governor, Pressure};
use crate::search;
use crate::ui::filedialog::FileDialog;
use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::inkbar::InkBarAction;
use crate::ui::theme::{Mode, Theme, TOP_STRIP_HEIGHT};
use crate::ui::toolbar::{LedgeInk, LedgeView, ToolbarAction, ToolbarCtx, ToolbarState};
use crate::ui::viewer::RenderOpts;
use crate::ui::whiteboard::Whiteboard;
use crate::ui::Viewer;
use crate::ui_glass::filepicker::FilePicker;
use crate::ui_glass::sidebar::{self as glass_sidebar, SidebarEvent, SidebarState};
use eframe::egui;

/// Shared viewport options for every entry point.
/// The glass interface's window: the same app window, but on the wgpu
/// renderer — liquid glass is a wgpu paint callback, so glow cannot draw
/// it (the classic interface keeps glow for the old IWB GPUs).
pub fn glass_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 780.0])
            .with_min_inner_size([480.0, 360.0])
            .with_icon(egui::IconData {
                rgba: icon_rgba(),
                width: ICON_SIZE,
                height: ICON_SIZE,
            })
            .with_app_id("butterpdf-glass"),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    }
}

/// Common startup: install fonts, bring the MuPDF engine up (compiled
/// in), build the `App`, and open `start_files` (PDFs handed to us by the
/// OS, if any — each in its own tab).
///
/// Cannot fail: the engine is part of the binary, so there is no library
/// to find or load.
pub fn bootstrap_glass(
    start_files: Vec<std::path::PathBuf>,
    cc: &eframe::CreationContext,
) -> Result<GlassApp, String> {
    // Liquid glass is a wgpu paint callback: no wgpu renderer, no glass.
    let rs = cc
        .wgpu_render_state
        .clone()
        .ok_or("the glass interface needs the wgpu renderer (eframe Renderer::Wgpu)")?;
    let mut fonts = egui::FontDefinitions::default();
    uifont::install(&mut fonts);
    // Glass init compiles the shaders once; the sample count must match
    // the host. Our windows never ask for MSAA, so the renderer runs at
    // one sample (butterglass treats 0 and 1 alike).
    butterglass::init(&rs, 1);
    // The live backdrop lays the page out a second time in a twin egui
    // context; it must shape the same Arabic fonts, so it takes the
    // installed definitions.
    let live = butterglass::LiveBackdrop::new(&rs, Some(fonts.clone()));
    cc.egui_ctx.set_fonts(fonts);
    // A flat fallback backdrop in the canvas colour, so glass drawn
    // before (or outside) the live page still has something to refract
    // instead of sampling stale pixels.
    let flat = egui::ColorImage::filled([1, 1], Theme::new(Mode::default()).canvas_bg);
    butterglass::set_backdrop(&cc.egui_ctx, &rs, &flat);
    // Bring the compiled-in MuPDF engine up. The handle is a marker —
    // MuPDF contexts are thread-local and created on demand — so it is
    // not stored.
    let _engine = engine::load_engine();
    let mut app = GlassApp::new_glass(rs, live)?;
    for f in start_files {
        app.open_path(f);
    }
    Ok(app)
}

const ICON_SIZE: u32 = 64;

fn icon_rgba() -> Vec<u8> {
    let png: &[u8] = include_bytes!("../assets/icons/icon-64.png");
    image::load_from_memory(png)
        .map(|img| img.to_rgba8().into_raw())
        .unwrap_or_else(|_| {
            // Solid brand-blue square so the window still gets an icon if the
            // PNG is missing (CI regenerates it; this is a safety net).
            let n = (ICON_SIZE * ICON_SIZE * 4) as usize;
            let mut v = Vec::with_capacity(n);
            for i in 0..n {
                v.push(match i % 4 {
                    0 => 37,
                    1 => 99,
                    2 => 235,
                    _ => 255,
                });
            }
            v
        })
}
/// Persisted preferences. `dark` is a legacy flag from before themes were
/// explicit; it is only written for old settings-file compatibility and never
/// read for theme resolution — a missing/never-chosen `theme` means the
/// default (Light).
#[derive(serde::Serialize, serde::Deserialize, Default)]
#[serde(default)]
struct Settings {
    dark: bool,
    theme: Option<Mode>,
    sidebar_open: bool,
    last_dir: Option<String>,
    recent: Vec<String>,
    /// Where each PDF was left, most recent first: (key, 0-based page).
    /// A PDF has two keys — a content fingerprint (survives moves and
    /// renames) and its path (covers a file that was edited in place).
    reading_spots: Vec<(String, usize)>,
    /// Render switches (placeholder previews, crisp scrolling, page
    /// prefetch). Old settings files predate this field; they load with
    /// every optimization on, exactly the behavior they had.
    render: RenderOpts,
}

/// How many (key, page) entries are kept.
const MAX_SPOTS: usize = 300;

impl Settings {
    /// The remembered page for a document, by the first key that is known.
    fn spot(&self, keys: &[String]) -> Option<usize> {
        keys.iter().find_map(|k| {
            self.reading_spots
                .iter()
                .find(|(s, _)| s == k)
                .map(|(_, page)| *page)
        })
    }

    /// Remember `page` under every key. Returns whether anything changed.
    fn set_spot(&mut self, keys: &[String], page: usize) -> bool {
        let known = self.spot(keys);
        if known == Some(page) || (known.is_none() && page == 0) {
            return false;
        }
        self.reading_spots.retain(|(s, _)| !keys.contains(s));
        for k in keys.iter().rev() {
            self.reading_spots.insert(0, (k.clone(), page));
        }
        self.reading_spots.truncate(MAX_SPOTS);
        true
    }

    fn path() -> Option<std::path::PathBuf> {
        // Desktop: the OS per-user data dir. Android: NativeActivity sets
        // no HOME, so `ProjectDirs` is None there and recents/themes would
        // silently never persist — fall back to the app's private files
        // dir, registered by `platform_android` at startup.
        #[cfg(target_os = "android")]
        {
            if let Some(dir) = android_data_dir() {
                return Some(dir.join("settings.json"));
            }
        }
        directories::ProjectDirs::from("", "", "ButterPDF")
            .map(|d| d.data_dir().join("settings.json"))
    }
    fn legacy_path() -> Option<std::path::PathBuf> {
        // Settings written before the rename (the "PDFium" data dir);
        // consulted only when the new file is missing, then saved under
        // the new name.
        directories::ProjectDirs::from("", "", "PDFium").map(|d| d.data_dir().join("settings.json"))
    }
    fn load() -> Self {
        let bytes = Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .or_else(|| Self::legacy_path().and_then(|p| std::fs::read(p).ok()));
        bytes
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self) {
        if let Some(p) = Self::path() {
            if let Some(dir) = p.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(json) = serde_json::to_vec_pretty(self) {
                let _ = std::fs::write(p, json);
            }
        }
    }
}

/// The app's persistent private directory on Android (set once from
/// `android_main`, before any settings load). `ui_mode` keeps its saved
/// interface choice here as well.
#[cfg(target_os = "android")]
pub(crate) fn android_data_dir() -> Option<std::path::PathBuf> {
    ANDROID_DATA_DIR.get().cloned()
}

#[cfg(target_os = "android")]
static ANDROID_DATA_DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Register where settings live on Android (call from `android_main`).
#[cfg(target_os = "android")]
pub fn set_android_data_dir(dir: Option<std::path::PathBuf>) {
    if let Some(dir) = dir {
        let _ = ANDROID_DATA_DIR.set(dir);
    }
}

/// One open PDF: its viewer (document, scroll, zoom, ink, tile cache and
/// render pool), its find state, and the loader that is still reading the
/// file for it, if any.
struct Tab {
    viewer: Viewer,
    sidebar: SidebarState,
    /// Countdown before the debounced find runs (per-tab: typing then
    /// switching tabs must still search the tab that was typed into).
    find_debounce: f64,
    /// Answer from this tab's background search, while it runs.
    find_rx: Option<flume::Receiver<Vec<search::SearchHit>>>,
    /// Answers from this tab's background loader.
    open_rx: Option<flume::Receiver<loader::OpenMessage>>,
    /// Bumped per load attempt so stale loader answers are ignored.
    gen: u64,
    /// Display name of the file being opened (None when idle).
    opening: Option<String>,
    /// Path of the file being opened, recorded as "recent" once it loads.
    opening_path: Option<std::path::PathBuf>,
    /// Page to jump to once the document has loaded (its last-read page).
    restore_page: Option<usize>,
    /// Keys the reading position is filed under (fingerprint, path).
    spot_keys: Vec<String>,
}

impl Tab {
    fn new(theme_mode: Mode, render: RenderOpts, rs: &egui_wgpu::RenderState) -> Self {
        let mut viewer = Viewer::new(memory::FALLBACK_TILE_BUDGET);
        viewer.theme_mode = theme_mode;
        viewer.render = render;
        // Native tiles: the live backdrop's off-screen pass mirrors them,
        // so glass over the page refracts the page itself.
        viewer.set_native_tiles(rs.clone());
        Self {
            viewer,
            sidebar: SidebarState::default(),
            find_debounce: 0.0,
            find_rx: None,
            open_rx: None,
            gen: 0,
            opening: None,
            opening_path: None,
            restore_page: None,
            spot_keys: Vec::new(),
        }
    }
}

/// What the save-confirmation dialog was opened for.
#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfirmTarget {
    /// The window is closing and ink in one or more tabs is unsaved.
    Exit,
    /// The tab with this source PDF is being closed with unsaved ink. The
    /// path — not the index — identifies the tab: another tab closing
    /// while the dialog is up shifts indices, never paths.
    Tab { path: std::path::PathBuf },
}

pub struct GlassApp {
    tabs: Vec<Tab>,
    /// Index of the tab on screen (valid whenever `tabs` is not empty).
    active: usize,
    toolbar: ToolbarState,
    theme: Theme,
    theme_mode: Mode,
    search_open: bool,
    /// The ink bar stepped aside after a tap on the page with ink off.
    ink_bar_hidden: bool,
    settings: Settings,
    /// The settings page is over whatever screen is showing.
    settings_open: bool,
    /// The whiteboard surface (boards, ink, per-board views). It is not
    /// a tab: it is a mode the board button (or Ctrl+B) flips to, and it
    /// works on the empty screen too — a board that never needs a PDF.
    board: Whiteboard,
    board_mode: bool,
    /// When the whiteboard last changed and is still unsaved.
    boards_dirty_since: Option<f64>,
    status_message: String,
    picker: FilePicker,
    exit_confirmation: Option<ConfirmTarget>,
    exit_error: String,
    allow_exit: bool,
    /// When the remembered page last changed and is still unsaved.
    pages_dirty_since: Option<f64>,
    governor: Governor,
    /// Native open-file dialog running on its own thread, if any.
    dialog: Option<FileDialog>,
    theme_dirty: bool,
    /// The off-screen pass that gives the chrome something to refract.
    live: butterglass::LiveBackdrop,
    /// eframe's wgpu state: the viewers upload their tiles through it as
    /// native textures, so the live backdrop can refract pages.
    rs: egui_wgpu::RenderState,
    /// Time of the previous frame; a gap means the app was suspended and
    /// the surface (possibly a font atlas) was rebuilt behind our back.
    last_frame: f64,
    /// Where the tool pill was last frame, and whether it is showing the
    /// opposite scheme to the theme because of what is behind it.
    pill_rect: Option<egui::Rect>,
    pill_flip: bool,
}

/// What the empty screen asked for.
enum EmptyAction {
    Open,
    Whiteboard,
    Recent(String),
}

impl GlassApp {
    /// Whether the tool pill should wear the opposite scheme to the theme.
    /// Small glass adapts to what is behind it: over light content it is
    /// light with dark labels, over dark content dark with light labels, and
    /// large glass keeps the theme's scheme. Behind the pill is the page
    /// (paper) where the page reaches and the canvas elsewhere; a margin
    /// between flipping and flipping back keeps it from flickering at the
    /// threshold.
    fn pill_flipped(&mut self, canvas: egui::Rect) -> bool {
        let Some(r) = self.pill_rect else {
            return self.pill_flip;
        };
        let luma = |c: egui::Color32| {
            (0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b()))
                / 255.0
        };
        let covered = match self.viewer() {
            Some(v) if v.doc.is_some() && !self.board_mode => {
                const SAMPLES: usize = 7;
                let hit = (0..SAMPLES)
                    .filter(|i| {
                        let x = r.left() + r.width() * (*i as f32 + 0.5) / SAMPLES as f32;
                        v.page_at(egui::pos2(x, r.center().y), canvas).is_some()
                    })
                    .count();
                hit as f32 / SAMPLES as f32
            }
            _ => 0.0,
        };
        let behind =
            luma(self.theme.canvas_bg) * (1.0 - covered) + luma(self.theme.paper) * covered;
        self.pill_flip = if self.theme.mode.is_dark() {
            // Dark scheme; light content behind flips it light.
            behind > if self.pill_flip { 0.55 } else { 0.70 }
        } else {
            behind < if self.pill_flip { 0.50 } else { 0.35 }
        };
        self.pill_flip
    }

    fn new_glass(
        rs: egui_wgpu::RenderState,
        live: butterglass::LiveBackdrop,
    ) -> Result<Self, String> {
        let settings = Settings::load();
        // No explicit theme pick (never chosen, or a pre-theme settings
        // file) means the default: Light. Users who picked a theme keep it.
        let theme_mode = settings.theme.unwrap_or_default();
        let board = Self::data_dir()
            .map(|d| Whiteboard::load(&d))
            .unwrap_or_default();
        let app = Self {
            tabs: Vec::new(),
            active: 0,
            toolbar: ToolbarState::default(),
            theme: Theme::new(theme_mode),
            theme_mode,
            search_open: settings.sidebar_open,
            ink_bar_hidden: false,
            settings,
            settings_open: false,
            board,
            board_mode: false,
            boards_dirty_since: None,
            status_message: String::new(),
            picker: FilePicker::default(),
            dialog: None,
            exit_confirmation: None,
            exit_error: String::new(),
            allow_exit: false,
            pages_dirty_since: None,
            governor: Governor::new(),
            theme_dirty: true,
            live,
            rs,
            last_frame: 0.0,
            pill_rect: None,
            pill_flip: false,
        };
        Ok(app)
    }

    /// The directory settings (and the whiteboard file) live in.
    fn data_dir() -> Option<std::path::PathBuf> {
        Settings::path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
    }

    pub fn set_status_message(&mut self, message: String) {
        self.status_message = message;
    }

    /// The tab on screen, if any.
    fn tab(&self) -> Option<&Tab> {
        self.tabs.get(self.active)
    }

    /// Its viewer — the one the toolbar, ledge, sidebar and shortcuts act on.
    fn viewer(&self) -> Option<&Viewer> {
        self.tab().map(|t| &t.viewer)
    }

    /// Start opening `path` in a new tab. Returns at once: a background
    /// thread reads the first page and the rest of the bookkeeping (see
    /// `core::loader`), and `poll_open` swaps the result in as it arrives.
    /// Re-opening a file that already has a tab just activates it.
    fn open_path(&mut self, path: std::path::PathBuf) {
        // Opening a document from anywhere (empty screen, board) shows
        // the document: the board gives way.
        self.board_mode = false;
        let already = self.tabs.iter().position(|t| {
            t.viewer
                .doc
                .as_ref()
                .and_then(|d| d.path.as_ref())
                .is_some_and(|p| *p == path)
        });
        if let Some(i) = already {
            self.activate_tab(i);
            return;
        }
        // The previously active tab parks while the new one takes the
        // stage (and its tile budget).
        if let Some(cur) = self.tabs.get_mut(self.active) {
            cur.viewer.pause();
        }
        let mut tab = Tab::new(self.theme_mode, self.settings.render, &self.rs);
        tab.gen = self.tabs.iter().map(|t| t.gen).max().unwrap_or(0) + 1;
        tab.opening = Some(file_label(&path));
        tab.opening_path = Some(path.clone());
        // Filed by content fingerprint first, so the page survives the file
        // being moved or renamed; the path is the fallback.
        tab.spot_keys = crate::storage::fingerprint(&path)
            .into_iter()
            .chain(std::iter::once(format!("path:{}", path.display())))
            .collect();
        tab.restore_page = self.settings.spot(&tab.spot_keys).filter(|&p| p > 0);
        tab.open_rx = Some(loader::spawn(path, tab.gen));
        self.status_message.clear();
        self.tabs.push(tab);
        self.active = self.tabs.len() - 1;
    }

    /// Bring tab `i` to the front, parking the one that was showing.
    /// Clicking a tab is a "show me the document" gesture — the board
    /// gives way here too.
    fn activate_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.active {
            return;
        }
        self.board_mode = false;
        if let Some(cur) = self.tabs.get_mut(self.active) {
            cur.viewer.pause();
        }
        self.active = i;
        let budget = self.tile_budget();
        self.tabs[self.active].viewer.resume(budget);
    }

    /// Close tab `i`; if it has unsaved ink, confirm first.
    fn close_tab(&mut self, i: usize) {
        let Some(tab) = self.tabs.get(i) else {
            return;
        };
        if tab.viewer.has_unsaved_ink() {
            if let Some(path) = tab.viewer.doc.as_ref().and_then(|d| d.path.clone()) {
                self.exit_confirmation = Some(ConfirmTarget::Tab { path });
                self.exit_error.clear();
                return;
            }
        }
        self.close_tab_now(i);
    }

    /// Remember the page the active tab is on, so the same PDF reopens
    /// there. The settings file is written a moment after the last page
    /// change rather than on every page turn.
    fn track_page(&mut self, ctx: &egui::Context, now: f64) {
        self.record_page(self.active, now);
        if let Some(since) = self.pages_dirty_since {
            if now - since >= 0.8 {
                self.flush_pages();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(900));
            }
        }
    }

    /// Note tab `i`'s current page in the settings (memory only).
    fn record_page(&mut self, i: usize, now: f64) {
        let Some(tab) = self.tabs.get(i) else {
            return;
        };
        // Still loading (or restoring): its page is not known yet and must
        // not overwrite the saved one.
        if tab.opening.is_some()
            || tab.restore_page.is_some()
            || tab.spot_keys.is_empty()
            || tab.viewer.doc.is_none()
        {
            return;
        }
        let page = tab.viewer.resume_page();
        if self.settings.set_spot(&tab.spot_keys, page) {
            self.pages_dirty_since = Some(now);
        }
    }

    fn flush_pages(&mut self) {
        if self.pages_dirty_since.take().is_some() {
            self.settings.save();
        }
    }

    /// Save the whiteboard a moment after it changes (strokes, board
    /// added/deleted, colour picked), like reading spots do; and right
    /// away on exit.
    fn track_boards(&mut self, ctx: &egui::Context, now: f64) {
        if self.board.dirty {
            self.boards_dirty_since = Some(now);
            self.board.dirty = false;
        }
        if let Some(since) = self.boards_dirty_since {
            if now - since >= 0.8 {
                self.flush_boards();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(900));
            }
        }
    }

    fn flush_boards(&mut self) {
        if self.boards_dirty_since.take().is_some() {
            if let Some(dir) = Self::data_dir() {
                let _ = std::fs::create_dir_all(&dir);
                if let Err(e) = self.board.save(&dir) {
                    self.status_message = format!("Could not save the whiteboard: {e}");
                }
            }
        }
    }

    /// Remove tab `i` outright, promoting its neighbour to the front.
    fn close_tab_now(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.record_page(i, 0.0);
        self.flush_pages();
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            self.active = 0;
        } else {
            if i < self.active {
                self.active -= 1;
            }
            self.active = self.active.min(self.tabs.len() - 1);
            // The promoted tab may arrive from the background.
            let budget = self.tile_budget();
            self.tabs[self.active].viewer.resume(budget);
        }
    }

    /// The tile budget the active tab may use right now.
    fn tile_budget(&self) -> usize {
        self.governor
            .last
            .as_ref()
            .map(|r| r.budget)
            .unwrap_or(memory::FALLBACK_TILE_BUDGET)
    }

    /// Handle loader answers for every tab that has one pending.
    fn poll_open(&mut self) {
        let mut failures: Vec<(usize, String)> = Vec::new();
        let mut ink_error: Option<String> = None;
        for i in 0..self.tabs.len() {
            let Some(rx) = self.tabs[i].open_rx.clone() else {
                continue;
            };
            while let Ok((generation, event)) = rx.try_recv() {
                if generation != self.tabs[i].gen {
                    continue;
                }
                match event {
                    OpenEvent::First { doc, preview, ink } => {
                        let workers = std::thread::available_parallelism()
                            .map(|n| n.get().clamp(1, 2))
                            .unwrap_or(2);
                        let tab = &mut self.tabs[i];
                        tab.viewer.open(doc, workers);
                        for tile in preview {
                            tab.viewer.cache.insert(tile);
                        }
                        match ink {
                            Ok(strokes) => tab.viewer.load_ink(strokes),
                            Err(e) => {
                                tab.viewer.load_ink(Vec::new());
                                ink_error =
                                    Some(format!("Your saved drawings could not be loaded: {e}"));
                            }
                        }
                        tab.sidebar.hits.clear();
                        tab.sidebar.selected = None;
                        tab.sidebar.last_query.clear();
                        if let Some(path) = tab.opening_path.take() {
                            let path_str = path.display().to_string();
                            self.settings.recent.retain(|r| *r != path_str);
                            self.settings.recent.insert(0, path_str);
                            self.settings.recent.truncate(8);
                            self.settings.last_dir = path.parent().map(|p| p.display().to_string());
                            self.settings.save();
                        }
                        if let Some(page) = tab.restore_page.take() {
                            if page < tab.viewer.page_count() {
                                tab.viewer.jump_to_page_now(page);
                            }
                        }
                        // The smoke test's "the PDF opened" signal.
                        log::info!(
                            "glass: opened {} pages ({})",
                            tab.viewer.page_count(),
                            tab.viewer
                                .doc
                                .as_ref()
                                .map(|d| d.display_name())
                                .unwrap_or_default()
                        );
                        tab.opening = None;
                    }
                    OpenEvent::Pages(infos) => {
                        self.tabs[i].viewer.set_page_infos(infos);
                        self.tabs[i].open_rx = None;
                    }
                    OpenEvent::Failed(reason) => {
                        if !failures.iter().any(|(j, _)| *j == i) {
                            failures.push((i, reason));
                        }
                    }
                }
            }
        }
        // Removals shift indices, so failed tabs close from the end.
        if !failures.is_empty() {
            failures.sort_by_key(|&(i, _)| std::cmp::Reverse(i));
            let mut names = Vec::with_capacity(failures.len());
            let mut reasons = Vec::with_capacity(failures.len());
            for (i, reason) in &failures {
                let name = self
                    .tabs
                    .get(*i)
                    .and_then(|t| t.opening.clone())
                    .unwrap_or_else(|| "that file".into());
                names.push(name);
                reasons.push(reason.clone());
            }
            for (i, _) in &failures {
                self.close_tab_now(*i);
            }
            let detail: Vec<String> = names
                .into_iter()
                .zip(reasons)
                .map(|(n, r)| format!("Couldn't open {n}. {r}"))
                .collect();
            self.status_message = detail.join("  ");
        }
        if let Some(e) = ink_error {
            self.status_message = e;
        }
    }

    /// Collect the answer from the native open-file dialog, if it has one.
    /// Called every frame; the UI thread is never blocked (see
    /// `ui::filedialog`).
    fn poll_dialog(&mut self) {
        if let Some(d) = &self.dialog {
            match d.poll() {
                Ok(Some(path)) => {
                    self.dialog = None;
                    self.open_path(path);
                }
                Ok(None) => self.dialog = None, // cancelled
                Err(std::sync::mpsc::TryRecvError::Empty) => {} // still open
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.dialog = None,
            }
        }
    }

    /// Open the native "pick a PDF" dialog off the UI thread.
    fn open_file_dialog(&mut self) {
        // Replacing any dialog still running is fine: the worker thread
        // outlives its receiver being dropped.
        self.dialog = Some(FileDialog::open());
    }

    /// Run (or schedule) the debounced find for every tab, and collect
    /// finished searches. Searches live per-tab so leaving a tab to load
    /// never loses it.
    fn poll_search(&mut self, dt: f64) {
        for i in 0..self.tabs.len() {
            if self.tabs[i].find_debounce > 0.0 {
                self.tabs[i].find_debounce -= dt;
                if self.tabs[i].find_debounce <= 0.0 {
                    self.run_search(i);
                }
            }
            let Some(rx) = self.tabs[i].find_rx.clone() else {
                continue;
            };
            if let Ok(hits) = rx.try_recv() {
                let first = hits.first().cloned();
                self.tabs[i].sidebar.hits = hits;
                self.tabs[i].find_rx = None;
                if let Some(f) = first {
                    self.select_hit(i, &f);
                    self.tabs[i].sidebar.selected = Some(0);
                }
            }
        }
    }

    fn run_search(&mut self, i: usize) {
        let Some(doc) = self.tabs.get(i).and_then(|t| t.viewer.doc.clone()) else {
            return;
        };
        let q = self.tabs[i].sidebar.query.trim().to_string();
        self.tabs[i].sidebar.last_query = q.clone();
        self.tabs[i].sidebar.hits.clear();
        self.tabs[i].sidebar.selected = None;
        if q.is_empty() {
            self.tabs[i].viewer.set_hit(None, Vec::new());
            return;
        }
        let path = doc.path.clone();
        let (tx, rx) = flume::bounded::<Vec<search::SearchHit>>(1);
        self.tabs[i].find_rx = Some(rx);
        std::thread::spawn(move || {
            // The thread's own MuPDF context opens the file (contexts are
            // thread-local), extracts every page and matches.
            let hits = path
                .as_deref()
                .and_then(|p| crate::core::document::engine_open(p).ok())
                .map(|d| search::find_all(&d, &q))
                .unwrap_or_default();
            let _ = tx.send(hits);
        });
    }

    fn select_hit(&mut self, i: usize, hit: &search::SearchHit) {
        if let Some(tab) = self.tabs.get_mut(i) {
            tab.viewer.scroll_to_page(hit.page, 600.0);
        }
        let Some(doc) = self.tabs.get(i).and_then(|t| t.viewer.doc.clone()) else {
            return;
        };
        let Some(path) = doc.path.clone() else { return };
        let boxes = match crate::core::document::engine_open(&path) {
            Ok(d) => match d.load_page(hit.page as i32) {
                Ok(page) => {
                    let pt = search::extract_page_text(&page, hit.page);
                    search::hit_boxes(&pt, hit)
                }
                Err(_) => Vec::new(),
            },
            Err(_) => Vec::new(),
        };
        if let Some(tab) = self.tabs.get_mut(i) {
            tab.viewer.set_hit(Some(hit.clone()), boxes);
        }
    }

    /// Follow the memory governor: the active tab gets the fresh budget,
    /// parked tabs are kept small, and real pressure trims everything.
    fn apply_memory(&mut self, reading: memory::Reading) {
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if i == self.active {
                tab.viewer.cache.set_budget(reading.budget);
            } else if reading.pressure != Pressure::Panic {
                tab.viewer.cache.trim_to(memory::BACKGROUND_TILE_BUDGET);
            }
            if reading.pressure == Pressure::Panic {
                tab.viewer.cache.trim_to(memory::MIN_TILE_BUDGET / 2);
            }
        }
    }

    /// Switch the whole app to `mode` and remember it (what the theme
    /// button used to do, one card at a time on the settings page).
    fn apply_theme(&mut self, mode: Mode) {
        self.theme_mode = mode;
        self.theme = Theme::new(mode);
        self.theme_dirty = true;
        for tab in &mut self.tabs {
            tab.viewer.theme_mode = mode;
        }
        self.settings.theme = Some(mode);
        self.settings.dark = mode.is_dark();
        self.settings.save();
    }

    /// Push the render switches from settings into every viewer (new
    /// tabs inherit them at `Tab::new`).
    fn apply_render(&mut self) {
        for tab in &mut self.tabs {
            tab.viewer.render = self.settings.render;
        }
    }

    /// Anything on screen still moving or loading? Used to decide whether
    /// to keep repainting or let the screen sleep (a board at rest should
    /// burn no CPU on 60fps repaints of a static page).
    fn needs_repaint_soon(&self) -> bool {
        (self.board_mode && self.board.is_animating())
            || self
                .tab()
                .is_some_and(|t| t.viewer.is_animating() || t.find_debounce > 0.0)
            || self
                .tabs
                .iter()
                .any(|t| t.open_rx.is_some() || t.find_rx.is_some())
            || self.exit_confirmation.is_some()
            || self.dialog.is_some()
    }

    fn tick(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let dt = ctx.input(|i| i.predicted_dt) as f64;

        // A long gap between frames means the app was suspended (HOME,
        // screen off, a call) and just resumed. egui sends font-atlas
        // changes only once, so the off-screen twin — whose texture
        // updates are hand-carried between renderers — can end up
        // without its atlas and silently skip every text mesh. A fresh
        // twin starts from the same known-good path as the first frame:
        // its full first delta is applied on its first render.
        let now = ctx.input(|i| i.time);
        if self.last_frame > 0.0 && now - self.last_frame > 0.5 {
            let mut fonts = egui::FontDefinitions::default();
            uifont::install(&mut fonts);
            ctx.set_fonts(fonts.clone());
            self.live = butterglass::LiveBackdrop::new(&self.rs, Some(fonts));
            log::info!("glass: resumed after a pause; the twin was rebuilt");
        }
        self.last_frame = now;
        if self.theme_dirty {
            self.theme.apply(&ctx);
            self.theme_dirty = false;
        }
        self.poll_open();
        self.poll_dialog();
        self.poll_search(dt);
        let now = ctx.input(|i| i.time);
        self.track_page(&ctx, now);
        self.track_boards(&ctx, now);
        let total_cache: usize = self.tabs.iter().map(|t| t.viewer.cache.bytes_used()).sum();
        if let Some(reading) = self.governor.poll(now, total_cache) {
            self.apply_memory(reading);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.flush_pages();
            self.flush_boards();
        }
        if ctx.input(|i| i.viewport().close_requested()) && !self.allow_exit {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if self.tabs.iter().any(|t| t.viewer.has_unsaved_ink()) {
                self.exit_confirmation = Some(ConfirmTarget::Exit);
                self.exit_error.clear();
            } else {
                self.allow_exit = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        // egui 0.38 invokes App::ui with the root Ui already borrowed.
        // Calling ctx.root_ui here panics ("root Ui was already borrowed"),
        // which under panic=abort is an instant SIGABRT on the first frame
        // — the on-device "keeps crashing". Draw into the Ui we were given.
        // `floating` collects this frame's floating-chrome rects (ink
        // palette, ledges, keypad, status banner); it is declared
        // here at fn scope so it survives the draw block below and can
        // be published to the viewer afterwards.
        let mut floating: Vec<egui::Rect> = Vec::new();
        {
            let title = if self.board_mode {
                format!("Whiteboard {}", self.board.board_label())
            } else {
                match self.tabs.get(self.active) {
                    Some(t) if t.opening.is_some() => {
                        format!(
                            "Opening {}\u{2026}",
                            t.opening.as_deref().unwrap_or_default()
                        )
                    }
                    Some(t) => t
                        .viewer
                        .doc
                        .as_ref()
                        .map(|d| d.display_name())
                        .unwrap_or_else(|| "ButterPDF".to_owned()),
                    None => "ButterPDF".to_owned(),
                }
            };
            // Document tabs: the strip appears with the second open PDF.
            if self.tabs.len() > 1 {
                let infos: Vec<crate::ui::tabs::TabInfo> = self
                    .tabs
                    .iter()
                    .map(|t| crate::ui::tabs::TabInfo {
                        label: t
                            .viewer
                            .doc
                            .as_ref()
                            .map(|d| d.display_name())
                            .or_else(|| t.opening.clone())
                            .unwrap_or_else(|| "document".into()),
                        loading: t.open_rx.is_some(),
                        dirty: t.viewer.has_unsaved_ink(),
                    })
                    .collect();
                // The tabs sit under the floating pill: leave it room at
                // the top while it is out.
                let lead = crate::ui_glass::toolpill::CLEAR
                    * ctx.animate_bool_with_time(
                        egui::Id::unique("tabbar-lead"),
                        self.pill_rect.is_some(),
                        0.2,
                    );
                egui::Panel::top("tabbar-panel")
                    .exact_size(lead + crate::ui_glass::tabs::HEIGHT)
                    .frame(egui::Frame::new())
                    .show(ui, |ui| {
                        // The strip itself: one square-edged bar of liquid
                        // glass, edge to edge, the tabs sit on.
                        let mut strip = ui.max_rect();
                        strip.min.y += lead;
                        butterglass::paint_glass(
                            ui,
                            strip,
                            &crate::ui_glass::sheet(&self.theme).with_corner_radius(0.0),
                        );
                        let mut row = ui.new_child(
                            egui::UiBuilder::new().max_rect(strip.shrink2(egui::vec2(8.0, 0.0))),
                        );
                        if let Some(a) =
                            crate::ui_glass::tabs::show(&mut row, &self.theme, &infos, self.active)
                        {
                            match a {
                                crate::ui::tabs::TabAction::Activate(i) => self.activate_tab(i),
                                crate::ui::tabs::TabAction::Close(i) => self.close_tab(i),
                                crate::ui::tabs::TabAction::NewTab => {
                                    self.apply_action(ToolbarAction::Open)
                                }
                            }
                        }
                    });
            }

            // Phones: the find sidebar takes nearly the whole width instead
            // of squeezing the page (and the ledges) into a sliver.
            let screen_w = ctx.input(|i| i.content_rect().width());
            let sidebar_w = if screen_w < 600.0 {
                (screen_w - 48.0).max(200.0)
            } else {
                280.0
            };
            if self.search_open && !self.board_mode {
                let mut sidebar_event = None;
                egui::Panel::left("sidebar")
                    .exact_size(sidebar_w)
                    .frame(egui::Frame::NONE)
                    .show(ui, |ui| {
                        let Some(tab) = self.tabs.get_mut(self.active) else {
                            return;
                        };
                        tab.sidebar.searching = tab.find_rx.is_some();
                        sidebar_event = glass_sidebar::show(ui, &self.theme, &mut tab.sidebar);
                    });
                if let Some(ev) = sidebar_event {
                    match ev {
                        // The TextEdit has already written the query; only
                        // the debounce is the app's business.
                        SidebarEvent::QueryChanged(_) => {
                            if let Some(t) = self.tabs.get_mut(self.active) {
                                t.find_debounce = 0.25;
                            }
                        }
                        SidebarEvent::HitSelected(i) => {
                            let hit = self
                                .tabs
                                .get(self.active)
                                .and_then(|t| t.sidebar.hits.get(i).cloned());
                            if let Some(h) = hit {
                                self.select_hit(self.active, &h);
                            }
                            // On a phone the panel hides the page: get out
                            // of the way so the match is actually visible.
                            if screen_w < 600.0 {
                                self.apply_action(ToolbarAction::SearchToggle(false));
                            }
                        }
                        SidebarEvent::Close => {
                            self.apply_action(ToolbarAction::SearchToggle(false));
                        }
                    }
                }
            }

            let mut picked: Option<std::path::PathBuf> = None;
            let mut empty_action: Option<EmptyAction> = None;
            let mut ledge_actions: Vec<ToolbarAction> = Vec::new();
            let mut ink_action: Option<InkBarAction> = None;
            let mut ledge_view: Option<LedgeView> = None;
            let mut canvas_rect = egui::Rect::NOTHING;
            // The central panel is the page the glass refracts: it runs
            // through the live backdrop (which draws it once on screen
            // and once off screen for the glass shader), then the
            // floating chrome — ledges, pill, sheets — is drawn after
            // and on top. The closure is laid out twice (once visible,
            // once in the twin context with no input events); the twin
            // flag tells the viewers to paint and advance nothing.
            let live = self.live.clone();
            // The glass is clear enough to read through, so the copy it
            // refracts is rendered at full resolution (a half-size copy
            // showed as a blur of its own). An unchanged page is not drawn
            // again, so this costs nothing while the page is still.
            let quality = butterglass::LiveBackdropQuality::Full;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(self.theme.canvas_bg))
                .show(ui, |ui| {
                    canvas_rect = ui.max_rect();
                    let main_ctx = ui.ctx().clone();
                    live.run_with_quality(ui, self.theme.canvas_bg, quality, |ui| {
                        let twin = *ui.ctx() != main_ctx;
                        if self.picker.is_open() {
                            // Only the pass that sees input may report a
                            // tap: the off-screen pass runs second with no
                            // events and would overwrite it with nothing.
                            let choice = self.picker.ui(ui, &self.theme);
                            if !twin {
                                picked = choice;
                            }
                        } else if self.board_mode {
                            // The whiteboard: an infinite writing surface with
                            // no PDF behind it (its own ledges dock over it).
                            self.board.ui_pass(ui, &self.theme, twin);
                        } else if self
                            .tabs
                            .get(self.active)
                            .is_none_or(|t| t.viewer.doc.is_none())
                        {
                            // No tabs, or the active tab is still loading: the
                            // empty screen (its `opening` branch shows the
                            // spinner instead of the chooser).
                            let action = empty_state(
                                ui,
                                &self.theme,
                                &self.settings.recent,
                                self.tabs
                                    .get(self.active)
                                    .and_then(|t| t.opening.as_deref()),
                                twin,
                            );
                            if !twin {
                                empty_action = action;
                            }
                        } else {
                            let Some(tab) = self.tabs.get_mut(self.active) else {
                                return;
                            };
                            tab.viewer.ui_pass(ui, &self.theme, twin);
                            let view = LedgeView {
                                page: tab.viewer.current_page(600.0),
                                pages: tab.viewer.page_count(),
                                ink_on: tab.viewer.style.tool.draws(),
                                palette_open: tab.viewer.style.palette_open(),
                                ink_color: tab.viewer.style.color,
                                bar_hidden: self.ink_bar_hidden,
                            };
                            // Too narrow for the ledges (find sidebar open on a
                            // phone): leave them out rather than stack them.
                            if canvas_rect.width() >= 160.0 {
                                ledge_view = Some(view);
                            }
                        }
                    });
                    // The ledges are chrome: drawn after the page, on top,
                    // as glass.
                    if self.board_mode {
                        floating = self.board.show_ledge(
                            &ctx,
                            canvas_rect,
                            &self.theme,
                            self.ink_bar_hidden,
                        );
                    } else if let Some(view) = ledge_view {
                        if let Some(tab) = self.tabs.get_mut(self.active) {
                            let mut push = |a: ToolbarAction| ledge_actions.push(a);
                            floating = crate::ui_glass::toolbar::show_ledge(
                                &ctx,
                                canvas_rect,
                                &self.theme,
                                &mut self.toolbar,
                                view,
                                LedgeInk {
                                    style: &mut tab.viewer.style,
                                    action: &mut ink_action,
                                },
                                ToolbarCtx {
                                    on_action: &mut push,
                                },
                            );
                        }
                    }
                });
            for a in ledge_actions.drain(..) {
                self.apply_action(a);
            }
            // The ink palette lives inside the left ledge; its chips report
            // clear / done here.
            match ink_action {
                Some(InkBarAction::Clear) => {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        t.viewer.clear_ink();
                    }
                }
                Some(InkBarAction::Done) => {
                    if let Some(t) = self.tabs.get_mut(self.active) {
                        t.viewer.style.done();
                    }
                }
                None => {}
            }
            match empty_action {
                Some(EmptyAction::Open) => self.apply_action(ToolbarAction::Open),
                Some(EmptyAction::Whiteboard) => self.apply_action(ToolbarAction::BoardToggle),
                Some(EmptyAction::Recent(path)) => self.open_path(std::path::PathBuf::from(path)),
                None => {}
            }
            if let Some(p) = picked {
                self.open_path(p);
            }

            // With ink off, a tap on the page sends the ink bar away and
            // the next tap brings it back (both animated by the bar).
            let on_page = self.board_mode
                || self
                    .tabs
                    .get(self.active)
                    .is_some_and(|t| t.viewer.doc.is_some());
            let ink_active = if self.board_mode {
                self.board.style.drawing_enabled()
            } else {
                self.tabs
                    .get(self.active)
                    .is_some_and(|t| t.viewer.style.tool.draws())
            };
            // The tool pill: open, undo, redo, zoom, find and a menu. It
            // hangs over the page while the chrome is showing and goes away
            // with a tap on the page; with no page open it always shows.
            {
                // Out of the way of the file picker, the settings sheet and the
                // find panel (which has its own close button).
                let chrome_hidden = (self.ink_bar_hidden && on_page && !ink_active)
                    || self.picker.is_open()
                    || self.settings_open
                    || self.search_open;
                // Changing screen dissolves in.
                let has_doc = self.viewer().is_some_and(|v| v.doc.is_some());
                let screen_key = u64::from(self.board_mode)
                    | u64::from(self.picker.is_open()) << 1
                    | u64::from(has_doc) << 2
                    | (self.active as u64) << 3;
                crate::ui_glass::transition(&ctx, canvas_rect, screen_key, self.theme.canvas_bg);
                // Content that scrolls under the pill dissolves into the
                // page colour instead of being cut off at the glass.
                if on_page && !chrome_hidden && self.tabs.len() <= 1 {
                    crate::ui_glass::scroll_edge(&ctx, canvas_rect, 104.0, self.theme.canvas_bg);
                }
                // Small glass adapts to what is behind it.
                let flip = self.pill_flipped(canvas_rect);
                let flipped_theme = Theme::new(if self.theme.mode.is_dark() {
                    Mode::Light
                } else {
                    Mode::Dark
                });
                let pill_theme = if flip { &flipped_theme } else { &self.theme };
                // Handled right below, in the frame the pill is drawn.
                let mut pill_actions: Vec<ToolbarAction> = Vec::new();
                let mut on_action = |a: ToolbarAction| pill_actions.push(a);
                let rects = crate::ui_glass::toolpill::show(
                    &ctx,
                    pill_theme,
                    !chrome_hidden,
                    0.0,
                    crate::ui::toolpill::PillView {
                        title: &title,
                        st: crate::ui::toolbar::TopState {
                            search_open: self.search_open,
                            board_on: self.board_mode,
                            // Undo/redo act on whichever ink is on screen,
                            // the board's or the document's.
                            can_undo: if self.board_mode {
                                self.board.can_undo()
                            } else {
                                self.viewer().is_some_and(|v| v.can_undo())
                            },
                            can_redo: if self.board_mode {
                                self.board.can_redo()
                            } else {
                                self.viewer().is_some_and(|v| v.can_redo())
                            },
                            // The zoom controls drive the board while it is
                            // on screen.
                            can_zoom: self.board_mode
                                || self.viewer().is_some_and(|v| v.doc.is_some()),
                        },
                        zoom: if self.board_mode {
                            self.board.zoom()
                        } else {
                            self.viewer().map(|v| v.zoom).unwrap_or(1.0)
                        },
                        has_doc: self.viewer().is_some_and(|v| v.doc.is_some()) && !self.board_mode,
                    },
                    &mut on_action,
                );
                self.pill_rect = rects.first().copied();
                floating.extend(rects);
                for a in pill_actions.drain(..) {
                    self.apply_action(a);
                }
            }

            if ink_active {
                self.ink_bar_hidden = false;
            } else if on_page
                && !self.picker.is_open()
                && !self.settings_open
                && self.exit_confirmation.is_none()
            {
                let tapped = ctx.input(|i| {
                    i.pointer.button_clicked(egui::PointerButton::Primary)
                        && i.pointer.interact_pos().is_some_and(|p| {
                            canvas_rect.contains(p) && !floating.iter().any(|r| r.contains(p))
                        })
                });
                if tapped && !crate::ui_glass::toolpill::swallowed_tap(&ctx) {
                    self.ink_bar_hidden = !self.ink_bar_hidden;
                }
            }

            if !self.status_message.is_empty() {
                let mut dismissed = false;
                let drop_t = crate::ui::motion::slide_in(&ctx, "banner", 0.0);
                let banner_y = TOP_STRIP_HEIGHT + 20.0 - (1.0 - drop_t) * 40.0;
                let banner = egui::Area::new(egui::Id::unique("status-banner"))
                    .order(egui::Order::Foreground)
                    .anchor(egui::Align2::CENTER_TOP, [0.0, banner_y])
                    .show(&ctx, |ui| {
                        ui.set_opacity(drop_t.clamp(0.0, 1.0));
                        butterglass::Glass::new(
                            crate::ui_glass::chrome(&self.theme).with_corner_radius(18.0),
                        )
                        .inner_margin(egui::Margin::symmetric(16, 10))
                        .show(ui, |ui| {
                            ui.set_max_width((screen_w - 48.0).max(160.0));
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    egui::RichText::new(&self.status_message)
                                        .size(15.0)
                                        .color(self.theme.bar_text),
                                );
                                if icons::button(
                                    ui,
                                    Icon::Close,
                                    self.theme.bar_text,
                                    egui::Color32::TRANSPARENT,
                                    32.0,
                                    true,
                                )
                                .on_hover_text("Dismiss")
                                .clicked()
                                {
                                    dismissed = true;
                                }
                            });
                        });
                    });
                floating.push(banner.response.rect);
                if dismissed {
                    self.status_message.clear();
                }
            }

            // The settings page floats over whatever screen is showing.
            let settings_t = crate::ui_glass::presence(&ctx, "settings", self.settings_open, 0.3);
            if self.settings_open || settings_t > 0.0 {
                // Its scrim swallows every touch: nothing under it may scroll,
                // pan or draw (the viewer and the board refuse events here).
                floating.push(ctx.input(|i| i.content_rect()));
                let render_before = self.settings.render;
                if let Some(mode) = crate::ui_glass::settings::show(
                    &ctx,
                    &self.theme,
                    self.theme_mode,
                    &mut self.settings.render,
                    &mut self.settings_open,
                    settings_t,
                ) {
                    self.apply_theme(mode);
                }
                if self.settings.render != render_before {
                    self.apply_render();
                    self.settings.save();
                }
                // The Liquid Glass switch: restart into the other interface with
                // every open document.
                let switch = ctx.data_mut(|d| {
                    d.remove_temp::<bool>(crate::ui_glass::settings::glass_switch_id())
                });
                if switch.unwrap_or(false) {
                    let files: Vec<std::path::PathBuf> = self
                        .tabs
                        .iter()
                        .filter_map(|t| t.viewer.doc.as_ref().and_then(|d| d.path.clone()))
                        .collect();
                    if crate::ui_mode::switch_to(crate::ui_mode::UiMode::Classic, &files) {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    } else {
                        self.set_status_message(
                            "Could not start the classic interface.".to_owned(),
                        );
                    }
                }
            }

            if let Some(target) = self.exit_confirmation.clone() {
                let mut exit_action = None;
                let mut confirmation_open = true;
                // Resolve the tab target by path (indices shift when
                // another tab closes while the dialog is up).
                let tab_index: Option<usize> = match &target {
                    ConfirmTarget::Tab { path } => self.tabs.iter().position(|t| {
                        t.viewer.doc.as_ref().and_then(|d| d.path.as_ref()) == Some(path)
                    }),
                    ConfirmTarget::Exit => None,
                };
                if matches!(target, ConfirmTarget::Tab { .. }) && tab_index.is_none() {
                    // The tab is gone already (closed another way); drop it.
                    self.exit_confirmation = None;
                } else {
                    let dirty_count = match &target {
                        ConfirmTarget::Tab { .. } => 1,
                        ConfirmTarget::Exit => self
                            .tabs
                            .iter()
                            .filter(|t| t.viewer.has_unsaved_ink())
                            .count(),
                    };
                    let (body, save_label) = if dirty_count > 1 {
                        (
                            format!("You drew on {dirty_count} PDFs and have not saved yet."),
                            "Save all",
                        )
                    } else {
                        (
                            "You drew on this PDF and have not saved yet.\n\
                             Save your drawings next to the PDF so they are here next time?"
                                .to_owned(),
                            "Save",
                        )
                    };
                    egui::Window::new("Save changes?")
                        .collapsible(false)
                        .resizable(false)
                        .open(&mut confirmation_open)
                        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                        .show(ui, |ui| {
                            ui.label(body);
                            if !self.exit_error.is_empty() {
                                ui.colored_label(egui::Color32::RED, &self.exit_error);
                            }
                            ui.horizontal_wrapped(|ui| {
                                if icons::text_button(ui, Icon::Save, save_label, &self.theme, true)
                                    .on_hover_text("Save your drawings")
                                    .clicked()
                                {
                                    exit_action = Some(Some(true));
                                }
                                if icons::text_button(
                                    ui,
                                    Icon::Close,
                                    "Don't save",
                                    &self.theme,
                                    false,
                                )
                                .on_hover_text("Close without saving")
                                .clicked()
                                {
                                    exit_action = Some(Some(false));
                                }
                                if icons::text_button(
                                    ui,
                                    Icon::Pen,
                                    "Keep editing",
                                    &self.theme,
                                    false,
                                )
                                .on_hover_text("Back to the document")
                                .clicked()
                                {
                                    exit_action = Some(None);
                                }
                            });
                        });
                    if !confirmation_open {
                        // The window's X was clicked: treat it as "keep editing".
                        self.exit_confirmation = None;
                        self.exit_error.clear();
                    }
                    if let Some(action) = exit_action {
                        match action {
                            Some(true) => match target {
                                ConfirmTarget::Exit => match self.save_all_annotations() {
                                    Ok(()) => {
                                        self.request_exit(&ctx);
                                        self.exit_confirmation = None;
                                    }
                                    Err(e) => self.exit_error = e,
                                },
                                ConfirmTarget::Tab { .. } => match tab_index {
                                    Some(i) => match self.save_tab_annotations(i) {
                                        Ok(()) => {
                                            self.exit_confirmation = None;
                                            self.close_tab_now(i);
                                        }
                                        Err(e) => self.exit_error = e,
                                    },
                                    None => self.exit_confirmation = None,
                                },
                            },
                            Some(false) => {
                                self.exit_confirmation = None;
                                match target {
                                    ConfirmTarget::Exit => self.request_exit(&ctx),
                                    ConfirmTarget::Tab { .. } => {
                                        if let Some(i) = tab_index {
                                            self.close_tab_now(i);
                                        }
                                    }
                                }
                            }
                            None => {
                                self.exit_confirmation = None;
                                self.exit_error.clear();
                            }
                        }
                    }
                }
            }
        }
        // Publish this frame's floating-chrome rects to the viewer (one
        // frame late at worst on the very first paint, which is fine:
        // they are static for a given palette/keypad state).
        if let Some(tab) = self.tabs.get_mut(self.active) {
            tab.viewer.floating_rects = floating.clone();
        }
        self.board.floating_rects = floating;
        let ctrl = ctx.input(|i| i.modifiers.ctrl);
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::F)) && !self.board_mode {
            // Same path as the toolbar's find button, so the on-screen
            // keyboard can never outlive the find panel it edits.
            self.apply_action(ToolbarAction::SearchToggle(!self.search_open));
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::O)) {
            self.open_file_dialog();
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::B)) {
            // The whiteboard: a writing surface with no PDF behind it.
            self.apply_action(ToolbarAction::BoardToggle);
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::Comma)) {
            self.apply_action(ToolbarAction::Settings);
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::T)) {
            // New tab: the tab bar's + chip, from the keyboard.
            self.apply_action(ToolbarAction::Open);
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::W)) {
            self.close_tab(self.active);
        }
        if ctrl && ctx.input(|i| i.key_pressed(egui::Key::P)) && !self.board_mode {
            share_current(self);
        }
        if ctrl
            && ctx.input(|i| i.key_pressed(egui::Key::G))
            && !self.board_mode
            && self.viewer().is_some()
        {
            self.toolbar.open_keypad();
        }
        // Ctrl+Tab / Ctrl+Shift+Tab cycle tabs; Ctrl+1..9 jump to one.
        if self.tabs.len() > 1 && ctx.input(|i| i.key_pressed(egui::Key::Tab)) && ctrl {
            let shift = ctx.input(|i| i.modifiers.shift);
            let len = self.tabs.len();
            let next = if shift {
                (self.active + len - 1) % len
            } else {
                (self.active + 1) % len
            };
            self.activate_tab(next);
        }
        for slot in 1..=9usize {
            if ctrl
                && slot <= self.tabs.len()
                && ctx.input(|i| {
                    i.key_pressed(match slot {
                        1 => egui::Key::Num1,
                        2 => egui::Key::Num2,
                        3 => egui::Key::Num3,
                        4 => egui::Key::Num4,
                        5 => egui::Key::Num5,
                        6 => egui::Key::Num6,
                        7 => egui::Key::Num7,
                        8 => egui::Key::Num8,
                        _ => egui::Key::Num9,
                    })
                })
            {
                self.activate_tab(slot - 1);
            }
        }
        // Zoom shortcuts back the toolbar tooltips: both the Equals row
        // (with or without Shift, i.e. "+" too) and Minus.
        if self.board_mode || self.viewer().is_some_and(|v| v.doc.is_some()) {
            let zoom_in_key =
                ctx.input(|i| i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::Plus));
            if ctrl && zoom_in_key {
                self.apply_action(ToolbarAction::ZoomIn);
            }
            if ctrl && ctx.input(|i| i.key_pressed(egui::Key::Minus)) {
                self.apply_action(ToolbarAction::ZoomOut);
            }
        }
        if ctrl && (self.board_mode || self.viewer().is_some_and(|v| v.doc.is_some())) {
            let shift = ctx.input(|i| i.modifiers.shift);
            let key_z = ctx.input(|i| i.key_pressed(egui::Key::Z));
            let key_y = ctx.input(|i| i.key_pressed(egui::Key::Y));
            if key_y || (key_z && shift) {
                self.apply_action(ToolbarAction::Redo);
            } else if key_z {
                self.apply_action(ToolbarAction::Undo);
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            // Esc peels one layer at a time: settings first, then find.
            if self.settings_open {
                self.settings_open = false;
            } else if self.search_open {
                self.search_open = false;
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::PageUp)) {
            if self.board_mode {
                // On the board, the page keys travel between boards —
                // same direction as the arrows.
                self.board.prev_board();
            } else if let Some(v) = self.tabs.get_mut(self.active) {
                // Use the real viewport height, not a hardcoded 600: on a
                // tall board the dominant page was measured as if the view
                // were 600 px, so PageUp could skip a page or land on the
                // page already filling the screen.
                let h = v.viewer.canvas_height().max(1.0);
                let p = v.viewer.current_page(h);
                if p > 0 {
                    v.viewer.scroll_to_page(p - 1, h);
                }
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::PageDown)) {
            if self.board_mode {
                self.board.next_board();
            } else if let Some(t) = self.tabs.get_mut(self.active) {
                let h = t.viewer.canvas_height().max(1.0);
                let p = t.viewer.current_page(h);
                if p + 1 < t.viewer.page_count() {
                    t.viewer.scroll_to_page(p + 1, h);
                }
            }
        }
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if let Some(p) = dropped.into_iter().next() {
            self.open_path(p);
        }
    }

    /// Save the annotations of every tab that has unsaved ink; stops at the
    /// first failure so the message names the file.
    fn save_all_annotations(&mut self) -> Result<(), String> {
        for i in 0..self.tabs.len() {
            if self.tabs[i].viewer.has_unsaved_ink() {
                self.save_tab_annotations(i)?;
            }
        }
        Ok(())
    }

    /// Save one tab's annotations next to its PDF.
    fn save_tab_annotations(&mut self, i: usize) -> Result<(), String> {
        let path = self
            .tabs
            .get(i)
            .and_then(|t| t.viewer.doc.as_ref())
            .and_then(|doc| doc.path.clone())
            .ok_or_else(|| "Cannot save annotations without a source PDF.".to_owned())?;
        let ink = self.tabs[i].viewer.ink.clone();
        crate::storage::save_annotations(&path, &ink)
            .map_err(|e| format!("{}: {e}", path.display()))?;
        if let Some(t) = self.tabs.get_mut(i) {
            t.viewer.mark_ink_saved();
        }
        Ok(())
    }

    fn request_exit(&mut self, ctx: &egui::Context) {
        self.allow_exit = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn apply_action(&mut self, a: ToolbarAction) {
        match a {
            ToolbarAction::Open => {
                if cfg!(target_os = "android") {
                    // No native dialog reachable from a pure-native app:
                    // use the in-app browser.
                    let start = self
                        .settings
                        .last_dir
                        .as_deref()
                        .map(std::path::PathBuf::from)
                        .unwrap_or_else(crate::storage::start_dir);
                    self.picker.open(start);
                } else {
                    self.open_file_dialog();
                }
            }
            ToolbarAction::Share => share_current(self),
            ToolbarAction::SearchToggle(v) => {
                self.search_open = v;
                self.settings.sidebar_open = v;
                self.settings.save();
            }
            ToolbarAction::Settings => {
                self.settings_open = true;
            }
            ToolbarAction::BoardToggle => {
                // Leaving the board commits nothing (it saves on its own
                // debounce) but the pen palette folds away with it.
                self.board_mode = !self.board_mode;
                if !self.board_mode {
                    self.board.style.done();
                }
            }
            ToolbarAction::PageEnter(n) => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.scroll_to_page(n, 600.0);
                }
            }
            ToolbarAction::PrevPage => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    let p = t.viewer.current_page(600.0);
                    if p > 0 {
                        t.viewer.scroll_to_page(p - 1, 600.0);
                    }
                }
            }
            ToolbarAction::NextPage => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    let p = t.viewer.current_page(600.0);
                    if p + 1 < t.viewer.page_count() {
                        t.viewer.scroll_to_page(p + 1, 600.0);
                    }
                }
            }
            ToolbarAction::ZoomIn => {
                if self.board_mode {
                    self.board.zoom_by(1.25);
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    let z = t.viewer.zoom * 1.25;
                    t.viewer.set_zoom(z);
                }
            }
            ToolbarAction::ZoomOut => {
                if self.board_mode {
                    self.board.zoom_by(1.0 / 1.25);
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    let z = t.viewer.zoom / 1.25;
                    t.viewer.set_zoom(z);
                }
            }
            ToolbarAction::ActualSize => {
                if self.board_mode {
                    self.board.set_zoom(1.0);
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.actual_size();
                }
            }
            ToolbarAction::FitWidth => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.fit_width();
                }
            }
            ToolbarAction::FitPage => {
                if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.fit_page();
                }
            }
            ToolbarAction::InkClear => {
                if self.board_mode {
                    self.board.clear_ink();
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.clear_ink();
                }
            }
            ToolbarAction::Undo => {
                if self.board_mode {
                    self.board.undo_ink();
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.undo_ink();
                }
            }
            ToolbarAction::Redo => {
                if self.board_mode {
                    self.board.redo_ink();
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.redo_ink();
                }
            }
            ToolbarAction::PenButton => {
                if self.board_mode {
                    self.board.style.pen_button();
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.style.pen_button();
                }
            }
            ToolbarAction::InkDone => {
                if self.board_mode {
                    self.board.style.done();
                } else if let Some(t) = self.tabs.get_mut(self.active) {
                    t.viewer.style.done();
                }
            }
        }
    }
}

/// File name without the `.pdf` extension, for titles and the recent list.
fn file_label(path: &std::path::Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// The screen with no document: recent files first, then the open button.
fn empty_state(
    ui: &mut egui::Ui,
    theme: &Theme,
    recent: &[String],
    opening: Option<&str>,
    twin: bool,
) -> Option<EmptyAction> {
    let area = ui.max_rect();
    // The ground drifts and the mark floats; still under Reduce Motion.
    // Thirty frames a second is plenty for a slow drift.
    let still = butterglass::accessibility(ui.ctx()).reduce_motion;
    let clock = if still {
        0.0
    } else {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(33));
        ui.input(|i| i.time) as f32
    };
    ambient(ui.painter(), area, theme, clock);
    // The glass refracts what the off-screen pass draws: the background
    // only, or every control would show a ghost of itself.
    if twin {
        return None;
    }
    let mut action = None;
    let column = (area.width() - 32.0).clamp(240.0, 420.0);
    let shown = recent.len().min(4);
    let stack = if opening.is_some() {
        70.0
    } else {
        let recent_h = if shown == 0 {
            0.0
        } else {
            20.0 + 16.0 + 24.0 + shown as f32 * 56.0
        };
        84.0 + 18.0 + 46.0 + 24.0 + 24.0 + 52.0 + recent_h
    };
    // The pieces arrive one after another, each rising into place.
    let elapsed = crate::ui_glass::opening(ui.ctx(), "start-page", 1.2) * 1.2;
    let stage = |n: f32| crate::ui_glass::ease_out(((elapsed - n * 0.09) / 0.55).clamp(0.0, 1.0));
    let t = stage(0.0);
    let top = area.top() + ((area.height() - stack) * 0.5).max(72.0);
    let column_rect = egui::Rect::from_min_size(
        egui::pos2(area.center().x - column / 2.0, top),
        egui::vec2(column, (area.bottom() - top).max(200.0)),
    );
    ui.scope_builder(egui::UiBuilder::new().max_rect(column_rect), |ui| {
        ui.set_opacity(t);
        let rise = |s: f32| egui::vec2(0.0, (1.0 - s) * 22.0);
        ui.vertical_centered(|ui| {
            if let Some(name) = opening {
                ui.add(egui::Spinner::new().size(32.0).color(theme.accent));
                ui.add_space(12.0);
                ui.label(
                    egui::RichText::new(format!("Opening {name}\u{2026}"))
                        .size(18.0)
                        .color(theme.bar_text_muted),
                );
                return;
            }
            // A drop of glass with the app's mark under it: press it to
            // open a file.
            let (slot, resp) = ui.allocate_exact_size(egui::vec2(84.0, 84.0), egui::Sense::click());
            let float = egui::vec2(0.0, (clock * 1.6).sin() * 4.0);
            let badge = slot.translate(float + rise(t));
            // Two slow rings ripple out from it.
            for k in 0..2 {
                let phase = (clock * 0.45 + k as f32 * 0.5).fract();
                if !still {
                    ui.painter().circle_stroke(
                        badge.center(),
                        42.0 + phase * 34.0,
                        egui::Stroke::new(1.5, theme.accent.gamma_multiply(0.3 * (1.0 - phase))),
                    );
                }
            }
            butterglass::paint_glass(ui, badge, &crate::ui_glass::chrome(theme).capsule());
            crate::ui_glass::lens::highlight(ui, &resp, badge, 42.0, theme, None);
            icons::paint(ui, Icon::Open, badge.center(), 24.0, theme.accent);
            crate::ui_glass::lens::cover(ui, badge, 42.0, theme, 1.0);
            if resp.on_hover_text("Open a PDF").clicked() {
                action = Some(EmptyAction::Open);
            }
            ui.add_space(18.0);
            ui.set_opacity(stage(1.0));
            ui.label(
                egui::RichText::new("ButterPDF")
                    .font(egui::FontId::new(40.0, uifont::display()))
                    .color(theme.bar_text),
            );
            ui.set_opacity(stage(2.0));
            ui.label(
                egui::RichText::new("Read, annotate and sketch.")
                    .size(16.0)
                    .color(theme.bar_text_muted),
            );
            ui.add_space(24.0);
            ui.set_opacity(stage(3.0));
            let wide = egui::vec2((column - 12.0) / 2.0, 52.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                if start_button(ui, theme, wide, Icon::Open, "Open PDF", true) {
                    action = Some(EmptyAction::Open);
                }
                if start_button(ui, theme, wide, Icon::Pen, "Whiteboard", false) {
                    action = Some(EmptyAction::Whiteboard);
                }
            });
            if shown == 0 {
                return;
            }
            ui.add_space(20.0);
            ui.set_opacity(stage(4.0));
            butterglass::Glass::new(crate::ui_glass::sheet(theme).with_corner_radius(24.0))
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(column - 16.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("   Recent")
                            .font(egui::FontId::new(13.0, uifont::semibold()))
                            .color(theme.bar_text_muted),
                    );
                    ui.add_space(4.0);
                    for path in recent.iter().take(shown) {
                        let p = std::path::Path::new(path);
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(column - 16.0, 56.0),
                            egui::Sense::click(),
                        );
                        crate::ui_glass::lens::highlight(ui, &resp, rect, 16.0, theme, None);
                        let painter = ui.painter_at(rect);
                        painter.text(
                            rect.left_center() + egui::vec2(14.0, -9.0),
                            egui::Align2::LEFT_CENTER,
                            file_label(p),
                            egui::FontId::new(16.0, egui::FontFamily::Proportional),
                            theme.bar_text,
                        );
                        painter.text(
                            rect.left_center() + egui::vec2(14.0, 11.0),
                            egui::Align2::LEFT_CENTER,
                            p.parent()
                                .map(|d| d.display().to_string())
                                .unwrap_or_default(),
                            egui::FontId::new(12.5, egui::FontFamily::Proportional),
                            theme.bar_text_muted,
                        );
                        crate::ui_glass::lens::cover_for(ui, &resp, rect, 16.0, theme, false);
                        if resp.clicked() {
                            action = Some(EmptyAction::Recent(path.clone()));
                        }
                    }
                });
        });
    });
    action
}

/// One of the start page's two glass buttons; `primary` is the tinted one.
fn start_button(
    ui: &mut egui::Ui,
    theme: &Theme,
    size: egui::Vec2,
    icon: Icon,
    label: &str,
    primary: bool,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let tint = if primary {
        crate::ui_glass::lens::prominent(theme)
    } else {
        crate::ui_glass::lens::resting(theme)
    };
    crate::ui_glass::lens::highlight(ui, &resp, rect, size.y / 2.0, theme, Some(tint));
    let color = if primary {
        theme.on_accent
    } else {
        theme.bar_text
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::new(16.0, uifont::semibold()),
        color,
    );
    let left = rect.center().x - (galley.size().x + 28.0) / 2.0;
    icons::paint(
        ui,
        icon,
        egui::pos2(left + 9.0, rect.center().y),
        9.0,
        color,
    );
    let at = egui::pos2(left + 28.0, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    crate::ui_glass::lens::cover_for(ui, &resp, rect, size.y / 2.0, theme, true);
    resp.clicked()
}

/// The start page's ground: soft pools of colour and a few discs, so the
/// glass over it has something to bend.
fn ambient(p: &egui::Painter, area: egui::Rect, theme: &Theme, clock: f32) {
    let dark = theme.mode.is_dark();
    let reach = area.width().max(area.height());
    let colors = [
        egui::Color32::from_rgb(110, 150, 255),
        egui::Color32::from_rgb(255, 130, 175),
        egui::Color32::from_rgb(90, 215, 195),
        egui::Color32::from_rgb(255, 185, 100),
    ];
    let at = |x: f32, y: f32| area.min + egui::vec2(area.width() * x, area.height() * y);
    let pools = [(0.1, 0.15), (0.95, 0.3), (0.15, 0.8), (0.85, 0.85)];
    for (i, (x, y)) in pools.into_iter().enumerate() {
        const SIDES: u32 = 40;
        let phase = i as f32 * 1.7;
        let centre = at(
            x + 0.08 * (clock * 0.23 + phase).sin(),
            y + 0.06 * (clock * 0.31 + phase).cos(),
        );
        let core = colors[i].gamma_multiply(if dark { 0.26 } else { 0.42 });
        let mut mesh = egui::epaint::Mesh::default();
        mesh.colored_vertex(centre, core);
        for k in 0..SIDES {
            let a = k as f32 / SIDES as f32 * std::f32::consts::TAU;
            mesh.colored_vertex(
                centre + reach * 0.42 * egui::vec2(a.cos(), a.sin()),
                egui::Color32::TRANSPARENT,
            );
        }
        for k in 0..SIDES {
            mesh.add_triangle(0, 1 + k, 1 + (k + 1) % SIDES);
        }
        p.add(egui::Shape::mesh(mesh));
    }
    for (i, (x, y, r)) in [(0.3, 0.3, 26.0), (0.74, 0.5, 40.0), (0.22, 0.62, 18.0)]
        .into_iter()
        .enumerate()
    {
        let phase = i as f32 * 2.3;
        p.circle_filled(
            at(x, y)
                + egui::vec2(
                    14.0 * (clock * 0.5 + phase).sin(),
                    18.0 * (clock * 0.4 + phase).cos(),
                ),
            r,
            colors[i].gamma_multiply(if dark { 0.35 } else { 0.55 }),
        );
    }
}

/// Share the open PDF.
///
/// * Android: the system share sheet (Gmail, WhatsApp, Drive...).
/// * Windows: the file goes on the clipboard, ready to paste into an
///   email or chat (a native share sheet needs a window handle we do not
///   have here).
/// * Elsewhere: the file's folder opens in the file manager.
fn share_current(app: &mut GlassApp) {
    let Some(p) = app
        .tabs
        .get(app.active)
        .and_then(|t| t.viewer.doc.as_ref())
        .and_then(|d| d.path.clone())
    else {
        return;
    };
    #[cfg(target_os = "android")]
    {
        if let Err(e) = crate::platform_android::share_pdf(&p) {
            app.set_status_message(format!("Could not share: {e}"));
        }
    }
    #[cfg(target_os = "windows")]
    {
        // CREATE_NO_WINDOW: the helper must never flash a console.
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let quoted = p.display().to_string().replace('\'', "''");
        let ok = std::process::Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!("Set-Clipboard -LiteralPath '{quoted}'"),
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .is_ok_and(|s| s.success());
        app.set_status_message(if ok {
            "File copied. Paste it into an email or a chat to share it.".to_owned()
        } else {
            "Could not copy the file to the clipboard.".to_owned()
        });
    }
    #[cfg(not(any(target_os = "android", target_os = "windows")))]
    {
        let dir = p.parent().map(std::path::Path::to_path_buf).unwrap_or(p);
        let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
    }
}

impl eframe::App for GlassApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let render = self.settings.render;
        butterglass::set_accessibility(
            ui.ctx(),
            butterglass::Accessibility {
                reduce_transparency: render.glass_reduce_transparency,
                increase_contrast: render.glass_increase_contrast,
                reduce_motion: render.glass_reduce_motion,
            },
        );
        self.tick(ui);
        // Repaint continuously only while something is actually moving
        // (zoom easing, page-turn easing, inertia, a stroke, rendering or
        // loading); otherwise the screen sleeps between events, which on a
        // shared board or a tablet is the difference between a warm and a
        // cold machine at the end of a lesson.
        if self.needs_repaint_soon() {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(16));
        }
    }
}
