//! The in-app file browser on glass: the classic picker — every PDF on
//! the device in one list, or one folder at a time; search (Arabic or
//! Latin), sort chips, storage-permission card, and the background
//! device-wide scan. The list logic is the classic one
//! (`ui::filepicker`); this is its glass face.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

use rust_glass::geometry::{Rect, Vec2};
use rust_glass::prelude::*;
use rust_glass::text::TextLayout;

use crate::storage;
use crate::ui::filepicker::{
    default_dir, dir_label, fmt_date, fmt_size, list_dir, scan_pdfs, sort_entries, Entry, SortDir,
    SortKey, SCAN_LIMIT,
};
use crate::ui::icons::Icon;
use crate::ui::osk::{OskEvent, OskState};
use crate::ui::theme::{Theme, TOUCH_TARGET};

use super::icons::{button as icon_button, paint as icon};
use super::osk;
use super::theme::{dragged, gc, touch_scroll};

/// What the picker shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    /// Every PDF on the device, in one flat list.
    #[default]
    AllPdfs,
    /// The classic folder browser.
    Folders,
}

/// The picker: what it lists, where it is, and what it has found.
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
    /// The on-screen keyboard (Arabic never arrives from the phone
    /// keyboard).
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

    /// Draw into `rect` (the canvas). Returns the PDF the user tapped.
    pub fn ui(&mut self, ctx: &mut Context, rect: Rect, theme: &Theme) -> Option<PathBuf> {
        let mut picked: Option<PathBuf> = None;
        let mut nav: Option<PathBuf> = None;
        let mut close = false;
        let pad = 14.0;

        // Collect the background scan when it lands.
        if let Some(rx) = &self.scan_rx {
            if let Ok(found) = rx.try_recv() {
                self.all = found;
                self.scan_done = true;
                self.scan_rx = None;
                self.resort();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(120));
            }
        }

        // After the user flips the Settings toggle and returns, notice it.
        if !self.has_access {
            let now = ctx.time;
            if now - self.last_check > 0.7 {
                self.last_check = now;
                if storage::has_access() {
                    self.has_access = true;
                    nav = Some(self.cwd.clone());
                    self.start_scan();
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(700));
        }

        let all_mode = self.mode == Mode::AllPdfs;
        let mut new_mode: Option<Mode> = None;
        let mut new_sort: Option<SortKey> = None;
        let mut flip_dir = false;
        let mut browse_folders = false;
        let mut osk_close = false;
        region(ctx, "glass-picker", rect, |ui| {
            ui.horizontal(|ui| {
                ui.spacing = 4.0;
                // Header: the way back (folders only), the title, close.
                let parent = if all_mode {
                    None
                } else {
                    self.cwd.parent().map(Path::to_path_buf)
                };
                if parent.is_some()
                    && icon_button(
                        ui,
                        theme,
                        Icon::Up,
                        theme.bar_text,
                        egui::Color32::TRANSPARENT,
                        TOUCH_TARGET,
                        true,
                        8.0,
                    )
                    .clicked()
                {
                    nav = parent;
                } else if all_mode {
                    ui.space(6.0);
                }
                let title = if all_mode {
                    "Open a PDF".to_owned()
                } else {
                    self.cwd
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| self.cwd.display().to_string())
                };
                let heading =
                    ui.layout_text(&title, &TextStyle::new(24.0).weight(Weight::Semibold));
                let at = vec2(
                    ui.available().min.x,
                    ui.available().center().y - heading.size.y / 2.0,
                );
                ui.painter().text(at, &heading, gc(theme.bar_text));
                ui.reserve(vec2(
                    (ui.available_width() - heading.size.x - TOUCH_TARGET - 8.0).max(4.0),
                    0.0,
                ));
                if icon_button(
                    ui,
                    theme,
                    Icon::Close,
                    theme.bar_text,
                    egui::Color32::TRANSPARENT,
                    TOUCH_TARGET,
                    true,
                    8.0,
                )
                .clicked()
                {
                    close = true;
                }
            });

            ui.space(10.0);

            // Search: one field, Arabic or Latin, with its own keyboard.
            let inner_w = (ui.available_width() - 2.0 * pad).max(120.0);
            ui.horizontal(|ui| {
                ui.spacing = 6.0;
                // Leave the keyboard button its room, or it lands off the
                // screen on a phone.
                let field_w = (ui.available_width() - 48.0 - 6.0).max(80.0);
                let hint = if self.osk.open && self.osk.arabic {
                    "ابحث…"
                } else {
                    "Search PDFs…"
                };
                if ui
                    .add(
                        TextEdit::new(&mut self.query)
                            .hint(hint)
                            .search()
                            .width(field_w),
                    )
                    .changed
                {
                    // The list below filters live; nothing else to arm.
                }
                let (kb_color, kb_fill) = if self.osk.open {
                    (theme.on_accent, theme.accent)
                } else {
                    (theme.bar_text, theme.dial_bg)
                };
                if icon_button(
                    ui,
                    theme,
                    Icon::Keyboard,
                    kb_color,
                    kb_fill,
                    48.0,
                    true,
                    48.0 * 0.3,
                )
                .clicked()
                {
                    self.osk.open = !self.osk.open;
                    if self.osk.open {
                        ui.ctx.set_focus(None);
                    }
                }
                let _ = inner_w;
            });

            ui.space(10.0);

            // What to list: everything on the device, or one folder.
            ui.horizontal(|ui| {
                let mut selected = usize::from(!all_mode);
                if ui
                    .add(
                        Segmented::new(&mut selected, &["All PDFs", "Folders"])
                            .width(inner_w.min(460.0)),
                    )
                    .changed
                {
                    new_mode = Some(if selected == 0 {
                        Mode::AllPdfs
                    } else {
                        Mode::Folders
                    });
                }
            });

            ui.space(8.0);

            // How to order it.
            ui.horizontal(|ui| {
                ui.spacing = 8.0;
                for (k, label) in [
                    (SortKey::Name, "Name"),
                    (SortKey::Date, "Date"),
                    (SortKey::Size, "Size"),
                ] {
                    if chip(ui, theme, label, self.sort == k).clicked() {
                        new_sort = Some(k);
                    }
                }
                if chip(ui, theme, dir_label(self.sort, self.dir), false).clicked() {
                    flip_dir = true;
                }
            });

            if !all_mode {
                ui.space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing = 8.0;
                    for (name, path) in &self.shortcuts {
                        if chip(ui, theme, name, self.cwd == *path).clicked() {
                            nav = Some(path.clone());
                        }
                    }
                });
                ui.caption(&self.cwd.display().to_string());
            }
            ui.space(4.0);

            if !self.has_access {
                ui.card(|ui| {
                    ui.label(
                        "To list your PDFs, allow ButterPDF to access storage. Turn the \
                         switch on in the Settings page that opens, then come back.",
                    );
                    ui.space(8.0);
                    if super::icons::text_button(ui, Icon::Shield, "Allow file access", theme, true)
                        .clicked()
                    {
                        storage::request_access();
                    }
                });
                ui.space(6.0);
            }

            // What the search box lets through.
            let q = crate::text::normalize_for_match(&self.query).to_lowercase();
            let source = if all_mode { &self.all } else { &self.entries };
            let list: Vec<&Entry> = source
                .iter()
                .filter(|e| q.is_empty() || e.key.contains(&q))
                .collect();

            if all_mode {
                if !self.scan_done {
                    ui.spinner();
                    ui.secondary("Looking for PDFs…");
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
                    ui.caption(&format!("{} PDFs", list.len()));
                }
            } else if let Some(err) = &self.error {
                ui.caption(err);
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

            // The list fills the whole width: one column on a phone,
            // columns as the screen gets wider.
            let height = ui.available_height() - if self.osk.open { 300.0 } else { 24.0 };
            let height = height.max(120.0);
            let view = Rect::from_min_size(ui.available().min, vec2(ui.available_width(), height));
            touch_scroll(ui, "picker-list", view, false);
            ScrollArea::new()
                .id("picker-list")
                .height(height)
                .show(ui, |ui| {
                    ui.spacing = 0.0;
                    let avail = ui.available_width();
                    let cols = ((avail / 400.0).floor() as usize).clamp(1, 4);
                    let cell_w = avail / cols as f32;
                    for chunk in list.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing = 0.0;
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
                });
        });

        // The keyboard floats over the bottom of the screen.
        if self.osk.open {
            let (ev, _osk_rect) = osk::show(ctx, theme, &mut self.osk, &mut self.query, 0.0);
            if matches!(ev, Some(OskEvent::Close)) {
                osk_close = true;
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
            if !(all_mode && dir == self.cwd) {
                self.mode = Mode::Folders;
            }
            self.go(dir);
        }
        if osk_close {
            self.osk.open = false;
        }
        if close || picked.is_some() {
            self.osk.open = false;
            self.open = false;
        }
        picked
    }
}

/// A pill the user can tap to pick a sort order or a place.
fn chip(ui: &mut Ui, theme: &Theme, label: &str, selected: bool) -> Response {
    let color = if selected {
        theme.accent
    } else {
        theme.bar_text
    };
    let text = ui.layout_text(label, &TextStyle::new(14.0));
    let size = vec2(text.size.x + 30.0, 38.0);
    let resp = ui.allocate_response(size, Sense::Click);
    let mut p = ui.painter();
    let fill = if selected {
        theme.accent.gamma_multiply(0.14)
    } else if resp.hovered || resp.held {
        theme.hairline
    } else {
        theme.dial_bg
    };
    p.fill(resp.rect, Corner::Radius(19.0), gc(fill));
    if selected {
        p.stroke(resp.rect, Corner::Radius(19.0), 1.5, gc(theme.accent));
    }
    p.text(
        vec2(
            resp.rect.center().x - text.size.x / 2.0,
            resp.rect.center().y - text.size.y / 2.0,
        ),
        &text,
        gc(color),
    );
    resp
}

/// A friendly nothing-here panel.
fn empty_state(
    ui: &mut Ui,
    theme: &Theme,
    glyph: Icon,
    title: &str,
    detail: &str,
    action: Option<&str>,
) -> bool {
    let mut tapped = false;
    ui.space(28.0);
    let tile = ui.allocate_response(Vec2::splat(68.0), Sense::Hover);
    {
        let mut p = ui.painter();
        p.fill(
            tile.rect,
            Corner::Radius(22.0),
            gc(theme.accent.gamma_multiply(0.12)),
        );
        icon(&mut p, glyph, tile.rect.center(), 14.0, theme.accent);
    }
    ui.space(12.0);
    ui.subheading(title);
    ui.space(2.0);
    ui.secondary(detail);
    if let Some(label) = action {
        ui.space(12.0);
        if super::icons::text_button(ui, Icon::Folder, label, theme, true).clicked() {
            tapped = true;
        }
    }
    tapped
}

/// One file or folder: a document tile, the name, where it lives, and its
/// size and date on the right. Returns `true` when tapped.
fn file_row(ui: &mut Ui, theme: &Theme, e: &Entry, show_parent: bool, width: f32) -> bool {
    let h = 70.0;
    let resp = ui.allocate_response(vec2(width, h), Sense::Click);
    let rect = resp.rect;
    log::info!(
        "glass rect browser-row {:.0},{:.0},{:.0},{:.0} {}",
        rect.min.x,
        rect.min.y,
        rect.width(),
        rect.height(),
        e.name
    );
    {
        let mut p = ui.painter();
        let down = resp.held;
        if down || resp.hovered {
            p.fill(
                rect.shrink2(vec2(6.0, 3.0)),
                Corner::Radius(14.0),
                gc(theme.accent.gamma_multiply(if down { 0.14 } else { 0.07 })),
            );
        }
    }

    // The tile: a document wears the accent, a folder stays neutral.
    let tile = Rect::from_center_size(
        vec2(rect.min.x + 18.0 + 21.0, rect.center().y),
        vec2(42.0, 48.0),
    );
    let (tile_fill, glyph, ic) = if e.is_dir {
        (theme.hairline, theme.bar_text, Icon::Folder)
    } else {
        (theme.accent.gamma_multiply(0.13), theme.accent, Icon::File)
    };
    {
        let mut p = ui.painter();
        p.fill(tile, Corner::Radius(11.0), gc(tile_fill));
        icon(&mut p, ic, tile.center(), 10.5, glyph);
    }

    // Everything the row says, measured before it is painted.
    let right_edge = rect.max.x - 18.0;
    let (size_g, date_g) = if e.is_dir {
        (None, None)
    } else {
        let size = fit_text(ui, &fmt_size(e.size), 13.5, 120.0);
        let date = fmt_date(e.modified);
        let laid = if date.is_empty() {
            None
        } else {
            Some(fit_text(ui, &date, 12.0, 120.0))
        };
        (Some(size), laid)
    };
    let text_limit = if e.is_dir {
        right_edge - 26.0
    } else {
        let col_w = size_g
            .as_ref()
            .map_or(0.0, |g| g.size.x)
            .max(date_g.as_ref().map_or(0.0, |g| g.size.x));
        right_edge - col_w - 14.0
    };
    let left = tile.max.x + 14.0;
    let text_w = (text_limit - left).max(24.0);
    let name = fit_text(ui, &e.name, 16.0, text_w);
    let place = if show_parent && !e.is_dir {
        e.path
            .parent()
            .and_then(|d| d.file_name())
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let place_g = fit_text(ui, &place, 12.5, text_w);
    let has_place = !place.is_empty();

    let mut p = ui.painter();
    if e.is_dir {
        icon(
            &mut p,
            Icon::Next,
            vec2(right_edge - 6.0, rect.center().y),
            8.0,
            theme.bar_text_muted,
        );
    } else if let Some(size) = &size_g {
        let date_h = date_g.as_ref().map_or(0.0, |g| 3.0 + g.size.y);
        let top = rect.center().y - (size.size.y + date_h) / 2.0;
        p.text(
            vec2(right_edge - size.size.x, top),
            size,
            gc(theme.bar_text),
        );
        if let Some(date) = &date_g {
            p.text(
                vec2(right_edge - date.size.x, top + size.size.y + 3.0),
                date,
                gc(theme.bar_text_muted),
            );
        }
    }
    let total = name.size.y + if has_place { 3.0 + place_g.size.y } else { 0.0 };
    let top = rect.center().y - total / 2.0;
    let name_x = if crate::text::has_rtl(&e.name) {
        left + text_w - name.size.x
    } else {
        left
    };
    p.text(vec2(name_x, top), &name, gc(theme.bar_text));
    if has_place {
        let place_x = if crate::text::has_rtl(&place) {
            left + text_w - place_g.size.x
        } else {
            left
        };
        p.text(
            vec2(place_x, top + name.size.y + 3.0),
            &place_g,
            gc(theme.bar_text_muted),
        );
    }
    p.line(
        vec2(left, rect.max.y - 0.5),
        vec2(rect.max.x - 18.0, rect.max.y - 0.5),
        1.0,
        gc(theme.hairline),
    );
    resp.clicked() && !dragged(ui)
}

/// Trim `text` with a trailing ellipsis so it paints inside `max_w`.
fn fit_text(ui: &mut Ui, text: &str, size: f32, max_w: f32) -> std::rc::Rc<TextLayout> {
    let style = TextStyle::new(size);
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
