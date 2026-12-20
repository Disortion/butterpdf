//! In-app file browser.
//!
//! Android has no native file dialog we can reach from a pure-native app
//! (the system picker returns its result through Java's `onActivityResult`),
//! so the app brings its own: a touch-sized list of folders and PDFs drawn
//! straight into the central panel. It is platform-agnostic; permission
//! handling lives in [`crate::storage`].

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use egui::{pos2, vec2, FontId, Rect, RichText, Sense, Stroke, Ui};

use crate::storage;
use crate::ui::field::TextField;
use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::osk::{self, OskState};
use crate::ui::segmented::segmented;
use crate::ui::theme::{Theme, TOUCH_TARGET};

/// One visible row: a sub-folder or a `.pdf` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    /// File size in bytes (0 for folders).
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Lower-cased, diacritic-free name, so the search box matches Arabic
    /// and Latin names however they were typed.
    pub key: String,
}

fn match_key(name: &str) -> String {
    crate::text::normalize_for_match(name).to_lowercase()
}

/// What the list is ordered by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortKey {
    #[default]
    Name,
    Date,
    Size,
}

/// Which way: ascending (A to Z, oldest, smallest) or descending.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortDir {
    #[default]
    Asc,
    Desc,
}

impl SortDir {
    pub fn flipped(self) -> Self {
        match self {
            SortDir::Asc => SortDir::Desc,
            SortDir::Desc => SortDir::Asc,
        }
    }
}

/// The direction people expect first for each key: A to Z, newest, largest.
pub fn default_dir(key: SortKey) -> SortDir {
    match key {
        SortKey::Name => SortDir::Asc,
        SortKey::Date | SortKey::Size => SortDir::Desc,
    }
}

/// The words on the direction button.
pub fn dir_label(key: SortKey, dir: SortDir) -> &'static str {
    match (key, dir) {
        (SortKey::Name, SortDir::Asc) => "A to Z",
        (SortKey::Name, SortDir::Desc) => "Z to A",
        (SortKey::Date, SortDir::Asc) => "Oldest first",
        (SortKey::Date, SortDir::Desc) => "Newest first",
        (SortKey::Size, SortDir::Asc) => "Smallest first",
        (SortKey::Size, SortDir::Desc) => "Largest first",
    }
}

/// What the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    /// Every PDF on the device, in one flat list.
    #[default]
    AllPdfs,
    /// The classic folder browser.
    Folders,
}

fn is_pdf(path: &Path) -> bool {
    path.extension()
        .and_then(|x| x.to_str())
        .is_some_and(|x| x.eq_ignore_ascii_case("pdf"))
}

/// Order `v` by `key` in direction `dir`. With `dirs_first`, folders stay
/// above files.
pub fn sort_entries(v: &mut [Entry], key: SortKey, dir: SortDir, dirs_first: bool) {
    v.sort_by(|a, b| {
        let by_name = a.name.to_lowercase().cmp(&b.name.to_lowercase());
        let ord = match key {
            SortKey::Name => by_name,
            SortKey::Date => a.modified.cmp(&b.modified).then(by_name),
            SortKey::Size => a.size.cmp(&b.size).then(by_name),
        };
        let ord = if dir == SortDir::Desc {
            ord.reverse()
        } else {
            ord
        };
        if dirs_first {
            b.is_dir.cmp(&a.is_dir).then(ord)
        } else {
            ord
        }
    });
}

/// Hard stop for the device-wide scan, so a huge disk cannot stall the list.
pub const SCAN_LIMIT: usize = 20_000;
const SCAN_DEPTH: usize = 8;

/// Every `.pdf` under `root` (hidden folders and symlinks skipped).
/// `skip` names folders that are never worth entering.
pub fn scan_pdfs(root: &Path, skip: &[PathBuf]) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            let path = e.path();
            if ft.is_dir() {
                if depth < SCAN_DEPTH && !skip.contains(&path) {
                    stack.push((path, depth + 1));
                }
            } else if ft.is_file() && is_pdf(&path) {
                let meta = e.metadata().ok();
                out.push(Entry {
                    key: match_key(&name),
                    name,
                    path,
                    is_dir: false,
                    size: meta.as_ref().map_or(0, |m| m.len()),
                    modified: meta.and_then(|m| m.modified().ok()),
                });
                if out.len() >= SCAN_LIMIT {
                    return out;
                }
            }
        }
    }
    out
}

/// `1.4 MB`, `820 KB`, `12 B`.
pub fn fmt_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b >= KB * KB * KB {
        format!("{:.1} GB", b / (KB * KB * KB))
    } else if b >= KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

/// `2026-12-16` (UTC), or an empty string when the time is unknown.
pub fn fmt_date(t: Option<SystemTime>) -> String {
    let Some(secs) = t
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
    else {
        return String::new();
    };
    // Days since 1970-01-01 to a civil date (Howard Hinnant's algorithm).
    let z = secs.div_euclid(86_400) + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}")
}

/// Folders and PDFs directly inside `dir` (hidden entries skipped),
/// folders first, then case-insensitive by name.
pub fn list_dir(dir: &Path) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir)? {
        let Ok(e) = e else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let path = e.path();
        let is_dir = path.is_dir();
        if is_dir || is_pdf(&path) {
            let meta = e.metadata().ok();
            out.push(Entry {
                key: match_key(&name),
                name,
                path,
                is_dir,
                size: if is_dir {
                    0
                } else {
                    meta.as_ref().map_or(0, |m| m.len())
                },
                modified: meta.and_then(|m| m.modified().ok()),
            });
        }
    }
    out.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(out)
}

#[derive(Default)]
pub struct FilePicker {
    open: bool,
    cwd: PathBuf,
    entries: Vec<Entry>,
    error: Option<String>,
    has_access: bool,
    last_check: f64,
    shortcuts: Vec<(String, PathBuf)>,
    mode: Mode,
    sort: SortKey,
    dir: SortDir,
    /// The search box: filters by name, Arabic or Latin.
    query: String,
    /// The search field has been focused once since the picker opened.
    field_focused: bool,
    /// The on-screen keyboard (Arabic never arrives from the phone keyboard).
    osk: OskState,
    /// Every PDF found by the device-wide scan.
    all: Vec<Entry>,
    scan_rx: Option<Receiver<Vec<Entry>>>,
    scan_done: bool,
}

impl FilePicker {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Show the picker, starting in `start` (falls back to the default
    /// start folder if `start` is not a directory).
    pub fn open(&mut self, start: PathBuf) {
        self.open = true;
        self.field_focused = false;
        self.osk.open = false;
        self.has_access = storage::has_access();
        self.shortcuts = storage::shortcuts();
        let dir = if start.is_dir() {
            start
        } else {
            storage::start_dir()
        };
        self.go(dir);
        self.mode = Mode::AllPdfs;
        self.query.clear();
        self.start_scan();
    }

    /// Look for every PDF on the device in the background.
    fn start_scan(&mut self) {
        self.all.clear();
        self.scan_done = false;
        let roots = storage::scan_roots();
        let skip = storage::scan_skip();
        let (tx, rx) = channel();
        self.scan_rx = Some(rx);
        std::thread::spawn(move || {
            let mut found = Vec::new();
            for root in roots {
                found.extend(scan_pdfs(&root, &skip));
                if found.len() >= SCAN_LIMIT {
                    break;
                }
            }
            let _ = tx.send(found);
        });
    }

    fn resort(&mut self) {
        let (key, dir) = (self.sort, self.dir);
        sort_entries(&mut self.all, key, dir, false);
        sort_entries(&mut self.entries, key, dir, true);
    }

    fn go(&mut self, dir: PathBuf) {
        match list_dir(&dir) {
            Ok(entries) => {
                self.entries = entries;
                sort_entries(&mut self.entries, self.sort, self.dir, true);
                self.error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.error = Some(format!("Can't read this folder ({e})."));
            }
        }
        self.cwd = dir;
    }

    /// Draw into `ui` (the central panel). Returns the PDF the user tapped.
    pub fn ui(&mut self, ui: &mut Ui, theme: &Theme) -> Option<PathBuf> {
        let mut picked: Option<PathBuf> = None;
        let mut nav: Option<PathBuf> = None;
        let mut close = false;

        // Collect the background scan when it lands.
        if let Some(rx) = &self.scan_rx {
            if let Ok(found) = rx.try_recv() {
                log::info!("picker: scan delivered {} PDFs", found.len());
                self.all = found;
                self.scan_done = true;
                self.scan_rx = None;
                self.resort();
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(120));
            }
        }

        // After the user flips the Settings toggle and returns, notice it.
        if !self.has_access {
            let now = ui.input(|i| i.time);
            if now - self.last_check > 0.7 {
                self.last_check = now;
                if storage::has_access() {
                    self.has_access = true;
                    nav = Some(self.cwd.clone());
                    self.start_scan();
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(700));
        }

        let all_mode = self.mode == Mode::AllPdfs;
        let pad = 14.0;

        // The picker's state, logged once per distinct combination: the
        // CI smoke reads it from logcat when the browser lists nothing.
        super::log_once(format!(
            "picker: mode={} access={} scan={} all={} dirs={}",
            if all_mode { "all" } else { "folders" },
            self.has_access,
            if self.scan_done {
                "done"
            } else if self.scan_rx.is_some() {
                "running"
            } else {
                "never"
            },
            self.all.len(),
            self.entries.len(),
        ));

        // Header: the way back (folders only), the title, close — a
        // strip of liquid glass over the list.
        let appear = super::materialize(ui.ctx(), "file-picker");
        butterglass::Glass::new(super::sheet(theme).with_appear(appear))
            .inner_margin(egui::Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let parent = if all_mode {
                        None
                    } else {
                        self.cwd.parent().map(Path::to_path_buf)
                    };
                    if parent.is_some()
                        && super::lens::button(
                            ui,
                            theme,
                            Icon::Up,
                            theme.bar_text,
                            egui::Color32::TRANSPARENT,
                            TOUCH_TARGET,
                            true,
                        )
                        .on_hover_text("Up one folder")
                        .clicked()
                    {
                        nav = parent;
                    } else if all_mode {
                        ui.add_space(6.0);
                    }
                    let title = if all_mode {
                        "Open a PDF".to_owned()
                    } else {
                        self.cwd
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| self.cwd.display().to_string())
                    };
                    // Leave room for the close button on the right.
                    let w = (ui.available_width() - TOUCH_TARGET - 8.0).max(40.0);
                    ui.allocate_ui_with_layout(
                        vec2(w, TOUCH_TARGET),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title)
                                        .font(FontId::new(24.0, uifont::display()))
                                        .color(theme.bar_text),
                                )
                                .truncate(),
                            );
                        },
                    );
                    if super::lens::button(
                        ui,
                        theme,
                        Icon::Close,
                        theme.bar_text,
                        egui::Color32::TRANSPARENT,
                        TOUCH_TARGET,
                        true,
                    )
                    .on_hover_text("Close")
                    .clicked()
                    {
                        close = true;
                    }
                });
            });

        ui.add_space(10.0);

        // Search: one rounded track, Arabic or Latin.
        let inner_w = (ui.available_width() - 2.0 * pad).max(120.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(pad);
            let focus_now = !self.field_focused;
            self.field_focused = true;
            let id = ui.scope_id().with("picker-search");
            TextField::new(&mut self.query, id)
                .hint(if self.osk.open && self.osk.arabic {
                    "ابحث…"
                } else {
                    "Search PDFs…"
                })
                .size(16.0)
                .height(48.0)
                .leading(Icon::Search)
                .autofocus(focus_now && !self.osk.open)
                .show(ui, theme, inner_w - 54.0);
            ui.add_space(6.0);
            // Arabic from the phone keyboard never reaches this app, so the
            // field carries its own keys: Arabic, Latin and digits.
            let (kb_color, kb_fill) = if self.osk.open {
                (theme.on_accent, theme.accent)
            } else {
                (theme.bar_text, theme.dial_bg)
            };
            if super::lens::button(ui, theme, Icon::Keyboard, kb_color, kb_fill, 48.0, true)
                .on_hover_text("Keyboard: Arabic / Latin / digits")
                .clicked()
            {
                self.osk.open = !self.osk.open;
                if self.osk.open {
                    // Hide the phone keyboard; ours takes over.
                    ui.memory_mut(|m| m.surrender_focus(id));
                }
            }
        });

        ui.add_space(10.0);

        // What to list: everything on the device, or one folder at a time.
        let mut new_mode: Option<Mode> = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.add_space(pad);
            let selected = usize::from(!all_mode);
            if let Some(i) = segmented(
                ui,
                theme,
                "picker-view",
                &["All PDFs", "Folders"],
                selected,
                vec2(inner_w.min(460.0), 46.0),
            ) {
                new_mode = Some(if i == 0 { Mode::AllPdfs } else { Mode::Folders });
            }
        });

        ui.add_space(8.0);

        // How to order it. The chips scroll sideways on a narrow screen
        // instead of wrapping into each other.
        let mut new_sort: Option<SortKey> = None;
        let mut flip_dir = false;
        egui::ScrollArea::horizontal()
            .id_salt("picker-sort")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.add_space(pad - 8.0);
                    for (k, label) in [
                        (SortKey::Name, "Name"),
                        (SortKey::Date, "Date"),
                        (SortKey::Size, "Size"),
                    ] {
                        if chip(ui, theme, label, self.sort == k).clicked() {
                            new_sort = Some(k);
                        }
                    }
                    if chip(ui, theme, dir_label(self.sort, self.dir), false)
                        .on_hover_text("Reverse the order")
                        .clicked()
                    {
                        flip_dir = true;
                    }
                    ui.add_space(pad - 8.0);
                });
            });

        if !all_mode {
            ui.add_space(6.0);
            egui::ScrollArea::horizontal()
                .id_salt("picker-places")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_space(pad - 8.0);
                        for (name, path) in &self.shortcuts {
                            if chip(ui, theme, name, self.cwd == *path).clicked() {
                                nav = Some(path.clone());
                            }
                        }
                        ui.add_space(pad - 8.0);
                    });
                });
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.add(
                    egui::Label::new(
                        RichText::new(self.cwd.display().to_string())
                            .color(theme.bar_text_muted)
                            .size(12.0),
                    )
                    .truncate(),
                );
            });
        }
        ui.add_space(4.0);

        if !self.has_access {
            // A top-down Frame (not inside a horizontal row) so the text wraps
            // at the frame's width instead of running off the screen.
            egui::Frame::new()
                .outer_margin(egui::Margin::symmetric(pad as i8, 0))
                .show(ui, |ui| {
                    butterglass::Glass::new(super::chrome(theme).with_corner_radius(14.0))
                        .inner_margin(egui::Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width((inner_w - 28.0).max(100.0));
                            ui.add(
                                egui::Label::new(
                                    RichText::new(
                                        "To list your PDFs, allow ButterPDF to access storage. \
                                         Turn the switch on in the Settings page that opens, \
                                         then come back.",
                                    )
                                    .color(theme.bar_text),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            if icons::text_button(
                                ui,
                                Icon::Shield,
                                "Allow file access",
                                theme,
                                true,
                            )
                            .on_hover_text("Opens the system storage-settings page")
                            .clicked()
                            {
                                storage::request_access();
                            }
                        });
                });
            ui.add_space(6.0);
        }

        // What the search box lets through.
        let q = crate::text::normalize_for_match(&self.query).to_lowercase();
        let source = if all_mode { &self.all } else { &self.entries };
        let list: Vec<&Entry> = source
            .iter()
            .filter(|e| q.is_empty() || e.key.contains(&q))
            .collect();

        let mut browse_folders = false;
        if all_mode {
            if !self.scan_done {
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.add(egui::Spinner::new().size(16.0).color(theme.bar_text_muted));
                    ui.label(RichText::new("Looking for PDFs…").color(theme.bar_text_muted));
                });
            } else if self.all.is_empty() {
                if empty_state(
                    ui,
                    theme,
                    Icon::File,
                    "No PDFs found",
                    "Nothing on this device ends in .pdf. Browse your folders to look yourself.",
                    Some("Browse folders"),
                ) {
                    browse_folders = true;
                }
            } else if list.is_empty() {
                empty_state(
                    ui,
                    theme,
                    Icon::Search,
                    "No PDFs match",
                    "Try a shorter name, or clear the search.",
                    None,
                );
            } else {
                ui.horizontal(|ui| {
                    ui.add_space(pad);
                    ui.label(
                        RichText::new(format!("{} PDFs", list.len()))
                            .color(theme.bar_text_muted)
                            .size(12.5),
                    );
                });
            }
        } else if let Some(err) = &self.error {
            ui.horizontal(|ui| {
                ui.add_space(pad);
                ui.colored_label(theme.danger, err);
            });
        } else if self.entries.is_empty() {
            empty_state(
                ui,
                theme,
                Icon::Folder,
                "Nothing here",
                "This folder has no PDFs and no sub-folders.",
                None,
            );
        } else if list.is_empty() {
            empty_state(
                ui,
                theme,
                Icon::Search,
                "Nothing matches",
                "Try a shorter name, or clear the search.",
                None,
            );
        }

        // The list fills the whole width: one column on a phone, columns
        // as the screen gets wider.
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let avail = ui.available_width();
                let cols = ((avail / 400.0).floor() as usize).clamp(1, 4);
                let cell_w = avail / cols as f32;
                for chunk in list.chunks(cols) {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for e in chunk {
                            if file_row(ui, theme, e, all_mode, cell_w) {
                                if e.is_dir {
                                    nav = Some(e.path.clone());
                                } else {
                                    picked = Some(e.path.clone());
                                }
                            }
                        }
                    });
                }
                // Keep the last rows clear of the keyboard while it is up.
                ui.add_space(if self.osk.open { 300.0 } else { 24.0 });
            });

        // The keyboard floats over the bottom of the screen.
        if self.osk.open {
            let half = ui.ctx().input(|i| i.content_rect().width()) * 0.5 + 1.0;
            let (ev, _) = osk::show(ui.ctx(), theme, &mut self.osk, &mut self.query, half);
            if let Some(osk::OskEvent::Close) = ev {
                self.osk.open = false;
            }
        }

        if let Some(m) = new_mode {
            self.mode = m;
        }
        if browse_folders {
            self.mode = Mode::Folders;
        }
        if let Some(k) = new_sort {
            self.sort = k;
            self.dir = default_dir(k);
            self.resort();
        }
        if flip_dir {
            self.dir = self.dir.flipped();
            self.resort();
        }
        if let Some(dir) = nav {
            // Opening a folder (or the access poll) means browsing folders.
            if !(all_mode && dir == self.cwd) {
                self.mode = Mode::Folders;
            }
            self.go(dir);
        }
        if close || picked.is_some() {
            self.osk.open = false;
            self.open = false;
        }
        picked
    }
}

/// A pill the user can tap to pick a sort order or a place. The chosen one
/// wears an accent wash and outline; the rest sit quietly on the track.
fn chip(ui: &mut Ui, theme: &Theme, label: &str, selected: bool) -> egui::Response {
    let color = if selected {
        theme.accent
    } else {
        theme.bar_text
    };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::proportional(14.0), color);
    let size = vec2(galley.size().x + 30.0, 38.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        // Filter chips are little controls of their own: glass at rest,
        // tinted when chosen.
        super::lens::highlight(
            ui,
            &resp,
            rect,
            19.0,
            theme,
            Some(if selected {
                super::lens::selected(theme)
            } else {
                super::lens::resting(theme)
            }),
        );
        let p = ui.painter();
        if selected {
            p.rect_stroke(
                rect,
                19.0,
                Stroke::new(1.5, theme.accent),
                egui::StrokeKind::Inside,
            );
        }
        let pos = rect.center() - galley.size() / 2.0;
        p.galley(pos, galley, color);
    }
    resp
}

/// A friendly nothing-here panel; the optional action returns `true` when
/// tapped.
fn empty_state(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    title: &str,
    detail: &str,
    action: Option<&str>,
) -> bool {
    let mut tapped = false;
    ui.add_space(28.0);
    ui.vertical_centered(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(68.0, 68.0), Sense::hover());
        ui.painter()
            .rect_filled(rect, 22.0, theme.accent.gamma_multiply(0.12));
        icons::paint(ui, icon, rect.center(), 14.0, theme.accent);
        ui.add_space(12.0);
        ui.label(
            RichText::new(title)
                .font(FontId::new(20.0, uifont::display()))
                .color(theme.bar_text),
        );
        ui.add_space(2.0);
        ui.scope(|ui| {
            ui.set_max_width(320.0);
            ui.label(RichText::new(detail).size(14.0).color(theme.bar_text_muted));
        });
        if let Some(label) = action {
            ui.add_space(12.0);
            if icons::text_button(ui, Icon::Folder, label, theme, true).clicked() {
                tapped = true;
            }
        }
    });
    tapped
}

/// One file or folder: a document tile, the name, where it lives, and its
/// size and date on the right. Arabic names hug the right edge of their
/// column. Returns `true` when tapped.
fn file_row(ui: &mut Ui, theme: &Theme, e: &Entry, show_parent: bool, width: f32) -> bool {
    let h = 70.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp.clicked();
    }
    // A native window exposes no widget tree to uiautomator, so the
    // smoke test reads this line from logcat and taps.
    super::log_rect(
        "browser-row",
        egui::Rect::from_min_size(rect.min, vec2(width, h)),
        &format!(" {}", e.name),
    );
    let p = ui.painter_at(rect);
    super::lens::highlight(ui, &resp, rect.shrink2(vec2(6.0, 3.0)), 14.0, theme, None);

    // The tile: a document wears the accent, a folder stays neutral.
    let tile = Rect::from_center_size(
        pos2(rect.left() + 18.0 + 21.0, rect.center().y),
        vec2(42.0, 48.0),
    );
    let (tile_fill, glyph, icon) = if e.is_dir {
        (theme.hairline, theme.bar_text, Icon::Folder)
    } else {
        (theme.accent.gamma_multiply(0.13), theme.accent, Icon::File)
    };
    p.rect_filled(tile, 11.0, tile_fill);
    icons::paint(ui, icon, tile.center(), 10.5, glyph);

    // Size and date, right-aligned.
    let one_line = |text: &str, font: FontId, color: egui::Color32, max_w: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
        job.wrap.max_width = max_w;
        job.wrap.max_rows = 1;
        job.wrap.break_anywhere = true;
        p.layout_job(job)
    };
    let right_edge = rect.right() - 18.0;
    let text_limit = if e.is_dir {
        icons::paint(
            ui,
            Icon::Next,
            pos2(right_edge - 6.0, rect.center().y),
            8.0,
            theme.bar_text_muted,
        );
        right_edge - 26.0
    } else {
        let size_g = one_line(
            &fmt_size(e.size),
            FontId::proportional(13.5),
            theme.bar_text,
            120.0,
        );
        let date = fmt_date(e.modified);
        let date_g = one_line(
            &date,
            FontId::proportional(12.0),
            theme.bar_text_muted,
            120.0,
        );
        let date_h = if date.is_empty() {
            0.0
        } else {
            3.0 + date_g.size().y
        };
        let top = rect.center().y - (size_g.size().y + date_h) / 2.0;
        let col_w = size_g.size().x.max(date_g.size().x);
        let size_pos = pos2(right_edge - size_g.size().x, top);
        let date_pos = pos2(right_edge - date_g.size().x, top + size_g.size().y + 3.0);
        p.galley(size_pos, size_g, theme.bar_text);
        if !date.is_empty() {
            p.galley(date_pos, date_g, theme.bar_text_muted);
        }
        right_edge - col_w - 14.0
    };

    // Name, and the folder it sits in when the list spans every folder.
    let left = tile.right() + 14.0;
    let text_w = (text_limit - left).max(24.0);
    let name = one_line(&e.name, FontId::proportional(16.0), theme.bar_text, text_w);
    let place = if show_parent && !e.is_dir {
        e.path
            .parent()
            .and_then(|d| d.file_name())
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let place_g = one_line(
        &place,
        FontId::proportional(12.5),
        theme.bar_text_muted,
        text_w,
    );
    let has_place = !place.is_empty();
    let total = name.size().y
        + if has_place {
            3.0 + place_g.size().y
        } else {
            0.0
        };
    let top = rect.center().y - total / 2.0;
    let name_x = if crate::text::has_rtl(&e.name) {
        left + text_w - name.size().x
    } else {
        left
    };
    let name_h = name.size().y;
    p.galley(pos2(name_x, top), name, theme.bar_text);
    if has_place {
        let place_x = if crate::text::has_rtl(&place) {
            left + text_w - place_g.size().x
        } else {
            left
        };
        p.galley(
            pos2(place_x, top + name_h + 3.0),
            place_g,
            theme.bar_text_muted,
        );
    }

    p.line_segment(
        [
            pos2(left, rect.bottom() - 0.5),
            pos2(rect.right() - 18.0, rect.bottom() - 0.5),
        ],
        Stroke::new(1.0, theme.hairline),
    );
    resp.clicked()
}
