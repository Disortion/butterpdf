//! Text input that handles Arabic properly.
//!
//! The find box and the file picker's search box used to be egui's
//! `TextEdit`, whose caret, selection and IME handling break on right-to-left
//! runs. This field is built on `cosmic-text` instead: it shapes with a real
//! OpenType engine, runs the Unicode bidirectional algorithm, moves the caret
//! in visual order (so the left arrow always moves left, in Arabic too), and
//! hit-tests taps against the shaped glyphs.
//!
//! egui only paints rectangles and textures, so the glyphs are rasterised by
//! cosmic-text into one small alpha texture per field. The texture is only
//! rebuilt when the text, the size or the screen density changes; a frame in
//! which nothing changed paints a single quad.
//!
//! Alignment follows the text: a line that starts with Arabic hugs the right
//! edge of the field, a Latin line hugs the left.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Duration;

use cosmic_text::{
    Action, Attrs, Buffer, Color as GlyphColor, Cursor, Edit, Editor, Fallback, Family, FontSystem,
    Metrics, Motion, Selection, Shaping, SwashCache, Wrap,
};
use egui::{
    pos2, vec2, Color32, ColorImage, CornerRadius, CursorIcon, Event, EventFilter, Id, ImeEvent,
    Key, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui,
};
use parking_lot::Mutex;

use crate::ui::font as uifont;
use crate::ui::icons::{self, Icon};
use crate::ui::theme::Theme;

/// The family every field line is set in; Arabic falls back to Noto Sans Arabic.
const FAMILY: &str = "Figtree";

/// Line height as a multiple of the font size. Arabic needs room for marks.
const LINE_FACTOR: f32 = 1.4;

/// Font fallback that only ever uses the faces the app embeds, so the field
/// looks the same on a phone, a StarBoard and a desktop, whatever is installed.
struct UiFallback;

impl Fallback for UiFallback {
    fn common_fallback(&self) -> &[&'static str] {
        &["Figtree", "Noto Sans Arabic"]
    }

    fn forbidden_fallback(&self) -> &[&'static str] {
        &[]
    }

    fn script_fallback(&self, script: unicode_script::Script, _locale: &str) -> &[&'static str] {
        match script {
            unicode_script::Script::Arabic => &["Noto Sans Arabic"],
            _ => &[],
        }
    }
}

/// The shaping engine, the glyph cache and every field's editing state.
struct Engine {
    fonts: FontSystem,
    swash: SwashCache,
    fields: HashMap<Id, Field>,
}

fn engine() -> &'static Mutex<Engine> {
    static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut db = fontdb::Database::new();
        for bytes in [
            uifont::LATIN_REGULAR,
            uifont::ARABIC_REGULAR,
            uifont::ARABIC_BOLD,
        ] {
            db.load_font_data(bytes.to_vec());
        }
        let fonts =
            FontSystem::new_with_locale_and_db_and_fallback("en-US".to_owned(), db, UiFallback);
        Mutex::new(Engine {
            fonts,
            swash: SwashCache::new(),
            fields: HashMap::new(),
        })
    })
}

fn attrs() -> Attrs<'static> {
    Attrs::new().family(Family::Name(FAMILY))
}

/// One glyph texture and what it was drawn from.
struct Raster {
    key: (String, u32),
    tex: TextureHandle,
    size: [usize; 2],
    /// Blank margin around the glyphs, in pixels (marks overhang the line).
    pad: i32,
}

/// What the shaper says about the first (only) line.
#[derive(Clone, Copy, Default)]
struct LineInfo {
    width: f32,
    rtl: bool,
}

struct Field {
    editor: Editor<'static>,
    hint_buf: Buffer,
    hint_text: String,
    /// Horizontal scroll in physical pixels.
    scroll_x: f32,
    /// Byte range of the IME composition inside the line, if one is open.
    preedit: Option<(usize, usize)>,
    ink: Option<Raster>,
    hint: Option<Raster>,
    size_px: f32,
}

impl Field {
    fn new(fonts: &mut FontSystem) -> Self {
        let metrics = Metrics::new(16.0, 16.0 * LINE_FACTOR);
        let mut buffer = Buffer::new(fonts, metrics);
        buffer.set_wrap(Wrap::None);
        let mut hint_buf = Buffer::new(fonts, metrics);
        hint_buf.set_wrap(Wrap::None);
        Self {
            editor: Editor::new(buffer),
            hint_buf,
            hint_text: String::new(),
            scroll_x: 0.0,
            preedit: None,
            ink: None,
            hint: None,
            size_px: 0.0,
        }
    }

    fn set_size_px(&mut self, px: f32) {
        if (px - self.size_px).abs() < f32::EPSILON {
            return;
        }
        self.size_px = px;
        let m = Metrics::new(px, (px * LINE_FACTOR).round());
        self.editor.with_buffer_mut(|b| b.set_metrics(m));
        self.hint_buf.set_metrics(m);
    }

    fn set_hint(&mut self, hint: &str) {
        if self.hint_text != hint {
            self.hint_text = hint.to_owned();
            self.hint_buf
                .set_text(hint, &attrs(), Shaping::Advanced, None);
        }
    }

    /// Replace everything and put the caret at the end.
    fn set_text(&mut self, text: &str) {
        self.editor
            .with_buffer_mut(|b| b.set_text(text, &attrs(), Shaping::Advanced, None));
        self.editor.set_selection(Selection::None);
        self.editor.set_cursor(Cursor::new(0, text.len()));
        self.preedit = None;
    }

    /// The text without any IME composition still in flight.
    fn committed_text(&self) -> String {
        let mut s: String = self.editor.with_buffer(|b| {
            b.lines
                .iter()
                .map(|l| l.text())
                .collect::<Vec<_>>()
                .join("")
        });
        if let Some((start, len)) = self.preedit {
            if start + len <= s.len()
                && s.is_char_boundary(start)
                && s.is_char_boundary(start + len)
            {
                s.replace_range(start..start + len, "");
            }
        }
        s
    }

    fn insert(&mut self, text: &str) {
        let clean = sanitize(text);
        if !clean.is_empty() {
            self.editor.insert_string(&clean, None);
        }
    }

    fn clear_preedit(&mut self) {
        if let Some((start, len)) = self.preedit.take() {
            let a = Cursor::new(0, start);
            self.editor.delete_range(a, Cursor::new(0, start + len));
            self.editor.set_cursor(a);
        }
    }

    fn set_preedit(&mut self, text: &str) {
        self.clear_preedit();
        let clean = sanitize(text);
        if clean.is_empty() {
            return;
        }
        self.editor.delete_selection();
        let at = self.editor.cursor();
        let end = self.editor.insert_at(at, &clean, None);
        self.editor.set_cursor(end);
        self.preedit = Some((at.index, clean.len()));
    }

    fn motion(&mut self, fonts: &mut FontSystem, m: Motion, extend: bool) {
        if extend {
            if matches!(self.editor.selection(), Selection::None) {
                self.editor
                    .set_selection(Selection::Normal(self.editor.cursor()));
            }
        } else {
            self.editor.set_selection(Selection::None);
        }
        self.editor.action(fonts, Action::Motion(m));
    }

    fn select_all(&mut self) {
        let len = self
            .editor
            .with_buffer(|b| b.lines.first().map_or(0, |l| l.text().len()));
        self.editor
            .set_selection(Selection::Normal(Cursor::new(0, 0)));
        self.editor.set_cursor(Cursor::new(0, len));
    }

    fn line_info(&self) -> LineInfo {
        self.editor.with_buffer(|b| {
            b.layout_runs()
                .next()
                .map_or(LineInfo::default(), |r| LineInfo {
                    width: r.line_w,
                    rtl: r.rtl,
                })
        })
    }

    /// Apply one egui event. Returns `true` when the user pressed Enter.
    fn event(&mut self, fonts: &mut FontSystem, ctx: &egui::Context, ev: &Event) -> bool {
        match ev {
            Event::Text(s) => {
                self.clear_preedit();
                self.insert(s);
            }
            Event::Ime(ImeEvent::Preedit { text, .. }) => self.set_preedit(text),
            Event::Ime(ImeEvent::Commit(s)) => {
                self.clear_preedit();
                self.insert(s);
            }
            Event::Ime(ImeEvent::DeleteSurrounding {
                before_chars,
                after_chars,
            }) => {
                for _ in 0..*before_chars {
                    self.editor.action(fonts, Action::Backspace);
                }
                for _ in 0..*after_chars {
                    self.editor.action(fonts, Action::Delete);
                }
            }
            Event::Copy => {
                if let Some(s) = self.editor.copy_selection() {
                    ctx.copy_text(s);
                }
            }
            Event::Cut => {
                if let Some(s) = self.editor.copy_selection() {
                    ctx.copy_text(s);
                    self.editor.delete_selection();
                }
            }
            Event::Paste(s) => {
                self.clear_preedit();
                self.insert(s);
            }
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let word = modifiers.command;
                let shift = modifiers.shift;
                match key {
                    Key::Backspace => {
                        if word && matches!(self.editor.selection(), Selection::None) {
                            self.motion(fonts, Motion::PreviousWord, true);
                        }
                        self.editor.action(fonts, Action::Backspace);
                    }
                    Key::Delete => {
                        if word && matches!(self.editor.selection(), Selection::None) {
                            self.motion(fonts, Motion::NextWord, true);
                        }
                        self.editor.action(fonts, Action::Delete);
                    }
                    Key::ArrowLeft => {
                        let m = if word { Motion::LeftWord } else { Motion::Left };
                        self.motion(fonts, m, shift);
                    }
                    Key::ArrowRight => {
                        let m = if word {
                            Motion::RightWord
                        } else {
                            Motion::Right
                        };
                        self.motion(fonts, m, shift);
                    }
                    Key::Home => self.motion(fonts, Motion::Home, shift),
                    Key::End => self.motion(fonts, Motion::End, shift),
                    Key::A if word => self.select_all(),
                    Key::Enter => return true,
                    _ => {}
                }
            }
            _ => {}
        }
        false
    }
}

/// Newlines and tabs become spaces, other control characters vanish: the
/// field is a single line.
fn sanitize(s: &str) -> String {
    s.chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}

/// Rasterise the first line of `buf` into a white alpha mask.
/// Returns the pixels, their size and the margin that was added.
fn rasterize(
    buf: &mut Buffer,
    fonts: &mut FontSystem,
    swash: &mut SwashCache,
    px: f32,
    max_side: usize,
) -> (Vec<u8>, [usize; 2], i32) {
    buf.shape_until_scroll(fonts, false);
    let (line_w, line_h) = buf
        .layout_runs()
        .next()
        .map_or((0.0, (px * LINE_FACTOR).round()), |r| {
            (r.line_w, r.line_height)
        });
    let pad = (px * 0.3).ceil() as i32;
    let w = ((line_w.ceil() as i32 + 2 * pad).max(1) as usize).min(max_side.max(1));
    let h = (line_h.ceil() as i32 + 2 * pad).max(1) as usize;
    let mut alpha = vec![0u8; w * h];
    buf.draw(
        fonts,
        swash,
        GlyphColor::rgb(0xFF, 0xFF, 0xFF),
        |x, y, gw, gh, c| {
            let a = c.a();
            if a == 0 {
                return;
            }
            for dy in 0..gh as i32 {
                for dx in 0..gw as i32 {
                    let (ix, iy) = (x + dx + pad, y + dy + pad);
                    if ix >= 0 && iy >= 0 && (ix as usize) < w && (iy as usize) < h {
                        let i = iy as usize * w + ix as usize;
                        alpha[i] = alpha[i].max(a);
                    }
                }
            }
        },
    );
    (alpha, [w, h], pad)
}

fn to_image(alpha: &[u8], size: [usize; 2]) -> ColorImage {
    ColorImage::new(
        size,
        alpha
            .iter()
            .map(|a| Color32::from_white_alpha(*a))
            .collect(),
    )
}

/// Refresh `slot` when its source text or size changed.
#[allow(clippy::too_many_arguments)]
fn refresh_raster(
    ctx: &egui::Context,
    name: &str,
    slot: &mut Option<Raster>,
    text: &str,
    px: f32,
    buf: &mut Buffer,
    fonts: &mut FontSystem,
    swash: &mut SwashCache,
) {
    let key = (text.to_owned(), px.to_bits());
    if slot.as_ref().is_some_and(|r| r.key == key) {
        return;
    }
    let max_side = ctx.input(|i| i.max_texture_side);
    let (alpha, size, pad) = rasterize(buf, fonts, swash, px, max_side);
    let image = to_image(&alpha, size);
    match slot {
        Some(r) => {
            r.tex.set(image, TextureOptions::LINEAR);
            r.key = key;
            r.size = size;
            r.pad = pad;
        }
        None => {
            *slot = Some(Raster {
                key,
                tex: ctx.load_texture(name, image, TextureOptions::LINEAR),
                size,
                pad,
            });
        }
    }
}

/// What a frame of the field produced.
pub struct FieldOutput {
    pub response: Response,
    /// The text changed this frame (typing, paste, clear).
    pub changed: bool,
    /// Enter was pressed.
    pub submitted: bool,
}

/// A single-line text input with a search look: a rounded track, an optional
/// leading icon, a hint, and a clear button once there is text.
pub struct TextField<'a> {
    text: &'a mut String,
    id: Id,
    hint: &'a str,
    size: f32,
    height: f32,
    leading: Option<Icon>,
    autofocus: bool,
}

impl<'a> TextField<'a> {
    pub fn new(text: &'a mut String, id: Id) -> Self {
        Self {
            text,
            id,
            hint: "",
            size: 16.0,
            height: 48.0,
            leading: None,
            autofocus: false,
        }
    }

    pub fn hint(mut self, hint: &'a str) -> Self {
        self.hint = hint;
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    pub fn leading(mut self, icon: Icon) -> Self {
        self.leading = Some(icon);
        self
    }

    /// Take the keyboard focus (once per call: pass `true` only the first frame).
    pub fn autofocus(mut self, yes: bool) -> Self {
        self.autofocus = yes;
        self
    }

    /// Draw the field `width` points wide.
    pub fn show(self, ui: &mut Ui, theme: &Theme, width: f32) -> FieldOutput {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let id = self.id;
        let (_, rect) = ui.allocate_space(vec2(width, self.height));
        let resp = ui.interact(rect, id, Sense::click_and_drag());

        if self.autofocus {
            ui.memory_mut(|m| m.request_focus(id));
        }
        if resp.clicked() || resp.drag_started() {
            resp.request_focus();
        }
        let focused = ui.memory(|m| m.has_focus(id));
        if focused {
            ui.memory_mut(|m| {
                m.set_focus_lock_filter(
                    id,
                    EventFilter {
                        tab: false,
                        horizontal_arrows: true,
                        vertical_arrows: false,
                        escape: false,
                    },
                );
            });
        }
        if resp.hovered() {
            ctx.set_cursor_icon(CursorIcon::Text);
        }

        // Layout of the track: [lead icon] text [clear].
        let h = self.height;
        let lead_w = if self.leading.is_some() {
            h * 0.95
        } else {
            16.0
        };
        let clear_shown = !self.text.is_empty();
        let trail_w = if clear_shown { h * 0.95 } else { 16.0 };
        let inner = Rect::from_min_max(
            pos2(rect.left() + lead_w, rect.top()),
            pos2(
                (rect.right() - trail_w).max(rect.left() + lead_w + 8.0),
                rect.bottom(),
            ),
        );
        let clear_rect = Rect::from_center_size(
            pos2(rect.right() - h * 0.5, rect.center().y),
            vec2(h * 0.8, h * 0.8),
        );
        let clear_resp = if clear_shown {
            Some(ui.interact(clear_rect, id.with("clear"), Sense::click()))
        } else {
            None
        };

        let mut changed = false;
        let mut submitted = false;
        let cleared = clear_resp.as_ref().is_some_and(|r| r.clicked());
        if cleared {
            self.text.clear();
            changed = true;
        }

        let size_px = (self.size * ppp).round().max(1.0);
        let events = if focused {
            ui.input(|i| i.events.clone())
        } else {
            Vec::new()
        };
        let pointer = ui.input(|i| i.pointer.interact_pos());
        let press_origin = ui.input(|i| i.pointer.press_origin());
        let time = ui.input(|i| i.time);

        let mut eng = engine().lock();
        let Engine {
            fonts,
            swash,
            fields,
        } = &mut *eng;
        let f = fields.entry(id).or_insert_with(|| Field::new(fonts));
        f.set_size_px(size_px);
        f.set_hint(self.hint);

        // Somebody else (clear button, a reset) wrote the string.
        if f.committed_text() != *self.text {
            f.set_text(self.text);
        }

        for ev in &events {
            if f.event(fonts, &ctx, ev) {
                submitted = true;
            }
        }
        f.editor.shape_as_needed(fonts, false);

        // Pointer: tap places the caret, drag selects, double tap picks a word.
        let vis_w = inner.width() * ppp;
        let info = f.line_info();
        let align_off = if info.rtl && info.width < vis_w {
            vis_w - info.width
        } else {
            0.0
        };
        let line_h_pt = (size_px * LINE_FACTOR).round() / ppp;
        let text_top = rect.center().y - line_h_pt / 2.0;
        let to_buffer = |p: egui::Pos2| -> (i32, i32) {
            let x = (p.x - inner.left()) * ppp + f.scroll_x - align_off;
            let y = (p.y - text_top) * ppp;
            (x.round() as i32, y.round() as i32)
        };
        let on_clear = clear_resp
            .as_ref()
            .is_some_and(|r| r.hovered() || r.clicked());
        if !on_clear {
            if resp.double_clicked() {
                if let Some(p) = pointer {
                    let (x, y) = to_buffer(p);
                    f.editor.action(fonts, Action::DoubleClick { x, y });
                }
            } else if resp.drag_started() {
                if let Some(p) = press_origin.or(pointer) {
                    let (x, y) = to_buffer(p);
                    f.editor.action(fonts, Action::Click { x, y });
                }
            } else if resp.dragged() {
                if let Some(p) = pointer {
                    let (x, y) = to_buffer(p);
                    f.editor.action(fonts, Action::Drag { x, y });
                }
            } else if resp.clicked() {
                if let Some(p) = pointer {
                    let (x, y) = to_buffer(p);
                    f.editor.action(fonts, Action::Click { x, y });
                }
            }
        }
        f.editor.shape_as_needed(fonts, false);

        // Keep the caret in view.
        let info = f.line_info();
        let align_off = if info.rtl && info.width < vis_w {
            vis_w - info.width
        } else {
            0.0
        };
        let caret_x = f.editor.cursor_position().map_or(0.0, |(x, _)| x as f32);
        let margin = 2.0 * ppp;
        if caret_x - f.scroll_x < 0.0 {
            f.scroll_x = caret_x;
        } else if caret_x - f.scroll_x > vis_w - margin {
            f.scroll_x = caret_x - vis_w + margin;
        }
        let max_scroll = (info.width - vis_w + 4.0 * ppp).max(0.0);
        f.scroll_x = f.scroll_x.clamp(0.0, max_scroll);

        // Write back what the user typed.
        let now_text = f.committed_text();
        if now_text != *self.text {
            *self.text = now_text;
            changed = true;
        }

        // Glyph textures.
        let has_text = !self.text.is_empty() || f.preedit.is_some();
        if has_text {
            let shown = f.editor.with_buffer(|b| {
                b.lines
                    .iter()
                    .map(|l| l.text())
                    .collect::<Vec<_>>()
                    .join("")
            });
            let Field { editor, ink, .. } = &mut *f;
            editor.with_buffer_mut(|b| {
                refresh_raster(
                    &ctx,
                    &format!("field-ink-{id:?}"),
                    ink,
                    &shown,
                    size_px,
                    b,
                    fonts,
                    swash,
                );
            });
        } else if !self.hint.is_empty() {
            let hint = f.hint_text.clone();
            let Field {
                hint_buf,
                hint: slot,
                ..
            } = &mut *f;
            refresh_raster(
                &ctx,
                &format!("field-hint-{id:?}"),
                slot,
                &hint,
                size_px,
                hint_buf,
                fonts,
                swash,
            );
        }

        // ---- paint ----
        let painter = ui.painter();
        let radius = CornerRadius::same((h / 2.0).round().min(255.0) as u8);
        painter.rect_filled(rect, radius, theme.dial_bg);
        let stroke = if focused {
            Stroke::new(2.0, theme.accent)
        } else {
            Stroke::new(1.0, theme.hairline)
        };
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
        if let Some(icon) = self.leading {
            icons::paint(
                ui,
                icon,
                pos2(rect.left() + h * 0.5, rect.center().y),
                9.0,
                if focused {
                    theme.accent
                } else {
                    theme.bar_text_muted
                },
            );
        }

        let snap = |v: f32| (v * ppp).round() / ppp;
        let clip = inner.expand2(vec2(2.0, 0.0));
        let tpaint = ui.painter().with_clip_rect(clip);
        if has_text {
            // Selection under the glyphs.
            if let Some((a, b)) = f.editor.selection_bounds() {
                let sel = theme.accent.gamma_multiply(0.30);
                f.editor.with_buffer(|buf| {
                    for run in buf.layout_runs() {
                        for (x, w) in run.highlight(a, b) {
                            let x0 = inner.left() + (align_off - f.scroll_x + x) / ppp;
                            let r = Rect::from_min_size(
                                pos2(x0, text_top),
                                vec2((w / ppp).max(1.0), line_h_pt),
                            );
                            tpaint.rect_filled(r, 2.0, sel);
                        }
                    }
                });
            }
            if let Some(r) = &f.ink {
                let pos = pos2(
                    snap(inner.left() + (align_off - f.scroll_x - r.pad as f32) / ppp),
                    snap(text_top - r.pad as f32 / ppp),
                );
                let img =
                    Rect::from_min_size(pos, vec2(r.size[0] as f32 / ppp, r.size[1] as f32 / ppp));
                tpaint.image(
                    r.tex.id(),
                    img,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    theme.bar_text,
                );
            }
        } else if let Some(r) = &f.hint {
            let hint_rtl = f.hint_buf.layout_runs().next().is_some_and(|run| run.rtl);
            let hint_w = f
                .hint_buf
                .layout_runs()
                .next()
                .map_or(0.0, |run| run.line_w);
            let off = if hint_rtl && hint_w < vis_w {
                vis_w - hint_w
            } else {
                0.0
            };
            let pos = pos2(
                snap(inner.left() + (off - r.pad as f32) / ppp),
                snap(text_top - r.pad as f32 / ppp),
            );
            let img =
                Rect::from_min_size(pos, vec2(r.size[0] as f32 / ppp, r.size[1] as f32 / ppp));
            tpaint.image(
                r.tex.id(),
                img,
                Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                theme.bar_text_muted,
            );
        }

        // Caret, blinking while the field is idle.
        if focused {
            let blink_on = ((time * 1.6) % 1.0) < 0.65;
            let moving = !events.is_empty() || resp.dragged();
            let cx = inner.left() + (align_off - f.scroll_x + caret_x) / ppp;
            if blink_on || moving {
                let caret = Rect::from_min_size(
                    pos2(snap(cx), text_top + line_h_pt * 0.08),
                    vec2(1.5, line_h_pt * 0.84),
                );
                tpaint.rect_filled(caret, 0.75, theme.bar_text);
            }
            ctx.request_repaint_after(Duration::from_millis(250));
            let to_global = ctx
                .layer_transform_to_global(ui.layer_id())
                .unwrap_or_default();
            let cursor_rect = Rect::from_min_size(pos2(cx, text_top), vec2(1.5, line_h_pt));
            ui.output_mut(|o| {
                o.ime = Some(egui::output::IMEOutput {
                    purpose: egui::IMEPurpose::Normal,
                    rect: to_global * rect,
                    cursor_rect: to_global * cursor_rect,
                    should_interrupt_composition: false,
                });
            });
        }
        drop(eng);

        if let Some(cr) = &clear_resp {
            let hot = cr.hovered() || cr.is_pointer_button_down_on();
            if hot {
                ui.painter()
                    .circle_filled(clear_rect.center(), h * 0.3, theme.hairline);
            }
            icons::paint(
                ui,
                Icon::Close,
                clear_rect.center(),
                7.5,
                theme.bar_text_muted,
            );
        }

        FieldOutput {
            response: resp,
            changed,
            submitted,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_keeps_one_line() {
        assert_eq!(sanitize("a\nb\tc\u{7}d"), "a b cd");
    }

    #[test]
    fn arabic_is_shaped_edited_and_drawn() {
        let mut eng = engine().lock();
        let Engine { fonts, swash, .. } = &mut *eng;
        let mut f = Field::new(fonts);
        f.set_size_px(32.0);
        f.set_text("مرحبا بالعالم");
        f.editor.shape_as_needed(fonts, false);
        let info = f.line_info();
        assert!(info.rtl, "an Arabic line runs right to left");
        assert!(info.width > 40.0, "the line was shaped with real glyphs");

        // Typing appends in logical order, the committed text round-trips.
        f.insert("!");
        assert_eq!(f.committed_text(), "مرحبا بالعالم!");
        f.editor.action(fonts, Action::Backspace);
        assert_eq!(f.committed_text(), "مرحبا بالعالم");

        // The glyphs are really rasterised from the embedded Arabic face.
        let Field { editor, .. } = &mut f;
        let (alpha, size, _) = editor.with_buffer_mut(|b| rasterize(b, fonts, swash, 32.0, 4096));
        assert!(size[0] > 40 && size[1] > 20);
        assert!(alpha.iter().any(|a| *a > 0), "Arabic glyphs were drawn");
    }

    #[test]
    fn composition_is_not_part_of_the_text() {
        let mut eng = engine().lock();
        let Engine { fonts, .. } = &mut *eng;
        let mut f = Field::new(fonts);
        f.set_size_px(20.0);
        f.set_text("ab");
        f.set_preedit("كت");
        assert_eq!(f.committed_text(), "ab");
        f.clear_preedit();
        f.insert("كتاب");
        assert_eq!(f.committed_text(), "abكتاب");
    }
}
