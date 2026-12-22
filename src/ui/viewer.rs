//! The PDF canvas: scroll/zoom state, tile scheduling, painting, ink layer.
//!
//! Painting model per frame:
//! 1. Compute visible document-space band from scroll + zoom.
//! 2. For each visible page, ask the `TileCache` for each tile; missing
//!    tiles are (a) painted as paper-white placeholders now, (b) scheduled
//!    on the render pool, (c) a low-res *fallback* from a coarser ladder
//!    step (if cached) is upscaled meanwhile — this is what makes zooming
//!    feel continuous instead of flashing white. While the zoom is
//!    *settled* (scrolling, not pinching) MuPDF keeps up with the UI: the
//!    few missing visible tiles are rendered in-frame on this thread
//!    first, so plain scrolling paints crisp tiles instead of the
//!    upscaled fallback — see [`SyncPass`]. Whatever exceeds the pass's
//!    budget (fast flings, cold jumps, slow devices) takes the async
//!    path above.
//! 3. Ink strokes draw last, above page content.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Color32, Pos2, Rect, Response, Sense, Vec2};

use crate::core::layout::{LaidOutPage, PageLayout};
use crate::core::render::{render_tile, RenderPool, Source};
use crate::core::tile::{self, Done, Job, RenderedTile, TileCache, TileKey};
use crate::search::SearchHit;
use crate::ui::gestures::{Gesture, GestureEngine, InkStroke};
use crate::ui::ink::{
    original_index, paint_stroke, stroke_hit, InkEdit, InkStyle, Tool, UNDO_LIMIT,
};
use crate::ui::shapes::{shape_anchors, shape_outline};
use crate::ui::theme::Theme;

/// (page index, fraction down that page) of a document-space y.
fn anchor_at(layout: &PageLayout, y: f32) -> (usize, f32) {
    match layout.page_at_y(y) {
        Some(p) => (p.index, ((y - p.top) / p.height.max(1.0)).clamp(0.0, 1.0)),
        None => {
            let last = layout.pages.len().saturating_sub(1);
            (layout.pages.partition_point(|p| p.top < y).min(last), 0.0)
        }
    }
}

fn y_from_anchor(layout: &PageLayout, (index, frac): (usize, f32)) -> f32 {
    layout
        .pages
        .get(index)
        .map(|p| p.top + frac * p.height)
        .unwrap_or(0.0)
}

/// GPU textures for tiles. The handle must stay alive for as long as the tile
/// is drawn: dropping it frees the texture (tiles then vanish after a frame).
/// One tile on the GPU. Classic uploads egui textures (the handle frees
/// them); the glass interface uploads native wgpu textures so the live
/// backdrop's off-screen pass can mirror them, which it frees explicitly.
pub(crate) enum TileImage {
    Egui(Arc<Vec<u8>>, egui::TextureHandle),
    #[cfg(feature = "glass")]
    Native {
        /// The pixels this texture was uploaded from, so an unchanged
        /// tile reuses the GPU copy instead of re-uploading every frame.
        bytes: Arc<Vec<u8>>,
        /// Kept alive so the GPU texture outlives its `TextureId`.
        #[allow(dead_code)]
        texture: wgpu::Texture,
        id: egui::TextureId,
    },
}

impl TileImage {
    fn id(&self) -> egui::TextureId {
        match self {
            Self::Egui(_, handle) => handle.id(),
            #[cfg(feature = "glass")]
            Self::Native { id, .. } => *id,
        }
    }

    /// True when `rgba` is the pixel data this image was uploaded from.
    fn is_same_bytes(&self, rgba: &Arc<Vec<u8>>) -> bool {
        match self {
            Self::Egui(bytes, _) => Arc::ptr_eq(bytes, rgba),
            #[cfg(feature = "glass")]
            Self::Native { bytes, .. } => Arc::ptr_eq(bytes, rgba),
        }
    }

    /// Release the GPU side (egui handles do this on drop; native
    /// textures the glass interface frees through its renderer).
    #[cfg_attr(not(feature = "glass"), allow(unused_variables))]
    fn free(&self, tiles: &GlassTiles) {
        #[cfg(feature = "glass")]
        if let (Self::Native { id, .. }, Some(rs)) = (self, &tiles.rs) {
            butterglass::free_native_texture_id(rs, id);
        }
    }
}

/// How tiles reach the GPU. The glass interface fills `rs` (native wgpu
/// textures, mirrored into the live backdrop's off-screen renderer);
/// classic leaves it empty and uploads egui textures as before.
#[derive(Clone, Default)]
pub struct GlassTiles {
    #[cfg(feature = "glass")]
    pub(crate) rs: Option<egui_wgpu::RenderState>,
}

type TextureCache = HashMap<TileKey, TileImage>;

/// A text-row fetch in flight: which page it is for, and the worker's
/// answer channel. The answer is (page, char boxes in PDF points, y-up).
type RowFetch = (usize, flume::Receiver<RowFetchResult>);
type RowFetchResult = (usize, Vec<(f32, f32, f32, f32)>);

/// How close (screen px) a shape point must be to an anchor dot to snap.
const SNAP_RADIUS: f32 = 20.0;

/// In-frame tile renders while the zoom is settled (scrolling): at most
/// this many tiles per frame…
const SYNC_TILES_PER_FRAME: usize = 8;
/// …and at most this much wall time spent inside MuPDF before the rest
/// of the missing tiles falls back to the async pool + coarse
/// placeholder.
const SYNC_FRAME_BUDGET: Duration = Duration::from_millis(6);
/// A single tile slower than this smells like hardware MuPDF cannot keep
/// up on; [`Viewer::sync_overruns`] counts these and eventually parks the
/// in-frame pass.
const SYNC_TILE_OVERRUN: Duration = Duration::from_millis(12);
/// How many slow tiles in a row (per document) before the in-frame pass
/// is disabled: three strikes and the viewer keeps rendering entirely on
/// the pool again, like the pre-MuPDF days.
const SYNC_OVERRUN_LIMIT: u8 = 3;

/// One frame's in-frame tile-render pass (see the module doc). Created at
/// the top of `ui()`; disabled from the start while a pinch is animating
/// (the ladder step is a moving target, and scaled cached tiles are the
/// better show) or when no document is open, and it stops permanently
/// once either budget — tile count or wall clock — runs out.
#[derive(Debug)]
struct SyncPass {
    enabled: bool,
    tiles: usize,
    deadline: Instant,
}

impl SyncPass {
    fn new(enabled: bool) -> Self {
        Self {
            enabled,
            tiles: 0,
            deadline: Instant::now() + SYNC_FRAME_BUDGET,
        }
    }

    fn can_render(&self) -> bool {
        self.enabled && self.tiles < SYNC_TILES_PER_FRAME && Instant::now() < self.deadline
    }

    fn record(&mut self) {
        self.tiles += 1;
    }
}

/// One live snap-highlighter drag: which pages the sweep has visited and
/// the band the pointer has covered so far (document space, y-down).
#[derive(Debug, Clone)]
struct SnapDrag {
    pages: Vec<usize>,
    band: Rect,
}

impl SnapDrag {
    /// The rows the sweep has covered so far: a row is caught when the
    /// band's vertical span crosses it and the horizontal spans overlap
    /// (with a little tolerance so taps and near-misses still count).
    fn band_rects(&self, rows: &HashMap<usize, Vec<Rect>>) -> Vec<Rect> {
        let mut out = Vec::new();
        for &page in &self.pages {
            if let Some(page_rows) = rows.get(&page) {
                for r in page_rows {
                    let v_hit = self.band.bottom() + ROW_TOLERANCE >= r.top()
                        && self.band.top() - ROW_TOLERANCE <= r.bottom();
                    let h_hit = self.band.right() + ROW_TOLERANCE >= r.left()
                        && self.band.left() - ROW_TOLERANCE <= r.right();
                    if v_hit && h_hit {
                        out.push(*r);
                    }
                }
            }
        }
        out
    }
}

/// Coalesce the char boxes of one page into the text *rows* the snap
/// highlighter snaps to (document space, y-down): chars whose vertical
/// spans share a line merge into one bar spanning them all. `page_top`
/// and `height_pt` place the page's PDF space (y-up) into document space,
/// exactly the way `ui()` maps search-hit boxes.
fn text_rows_from_char_boxes(
    boxes: &[(f32, f32, f32, f32)],
    page_top: f32,
    height_pt: f32,
) -> Vec<Rect> {
    // 1. PDF-space boxes (y-up) -> document-space rects (y-down).
    let mut doc: Vec<Rect> = boxes
        .iter()
        .filter(|&&(x0, _, x1, _)| x1 > x0)
        .map(|&(x0, y0, x1, y1)| {
            let top = page_top + (height_pt - y1);
            let bottom = page_top + (height_pt - y0);
            Rect::from_min_max(Pos2::new(x0, top), Pos2::new(x1, bottom.max(top + 1.0)))
        })
        .collect();
    doc.sort_by_key(|r| (r.top() as i32, r.left() as i32));
    // 2. Glue boxes into rows: same line when their vertical spans mostly
    //    overlap, adjacent when the horizontal gap is under roughly half
    //    a line height (spaces glue; table columns stay separate rows).
    let mut rows: Vec<Rect> = Vec::new();
    for r in doc {
        let Some(last) = rows.last_mut() else {
            rows.push(r);
            continue;
        };
        let overlap = last.bottom().min(r.bottom()) - last.top().max(r.top());
        let same_line = overlap > 0.5 * last.height().min(r.height()).max(1.0);
        let gap_x = r.left() - last.right();
        let near_x = gap_x <= (last.height() + r.height()) * 0.25 + 2.0;
        if same_line && near_x {
            *last = last.union(r);
        } else {
            rows.push(r);
        }
    }
    rows
}

/// Vertical tolerance (document space) around a text row: a sweep that
/// merely brushes between two lines still catches the nearer one, while
/// a tap needs to land within this distance of the row.
const ROW_TOLERANCE: f32 = 2.0;

/// Render/optimization switches. All default on; the settings page flips
/// them. They are plain fields (not a strategy enum) because each gates an
/// independent, always-correct path: the viewer never *needs* a
/// placeholder or a prefetch — it only gets slower to first crisp paint
/// without them.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RenderOpts {
    /// Paint upscaled coarse cached tiles while the crisp ones render.
    /// Off = the paper waits blank until the real tile lands — never a
    /// low-detail blur, whatever the cost in waiting.
    pub placeholders: bool,
    /// Render missing visible tiles in-frame while the zoom is settled
    /// (the crisp-scrolling pass). Off = every tile comes from the async
    /// worker pool, placeholders (if on) bridging the gap.
    pub crisp_scrolling: bool,
    /// Render whole neighbouring pages (and the coarse preview band
    /// around the viewport) in the background so page turns land on
    /// pixels that are already there.
    pub prefetch: bool,
    /// Liquid Glass: frostier glass that hides more of what is behind it
    /// (Apple's Reduce Transparency). Only the glass interface reads it.
    pub glass_reduce_transparency: bool,
    /// Liquid Glass: near-opaque black or white glass with a contrasting
    /// border (Increase Contrast).
    pub glass_increase_contrast: bool,
    /// Liquid Glass: no touch glow and no materialize animation (Reduce
    /// Motion).
    pub glass_reduce_motion: bool,
}

impl Default for RenderOpts {
    fn default() -> Self {
        Self {
            placeholders: true,
            crisp_scrolling: true,
            prefetch: true,
            glass_reduce_transparency: false,
            glass_increase_contrast: false,
            glass_reduce_motion: false,
        }
    }
}

/// Zoom shown in the toolbar.
pub const FIT_WIDTH_LABEL: &str = "Fit width";

pub struct Viewer {
    pub doc: Option<Arc<crate::core::document::Document>>,
    pub layout: PageLayout,
    pub pool: Option<RenderPool>,
    /// The source the pool was spawned from — also what the UI thread's
    /// own engine handle (below) is (re)opened from.
    source: Source,
    /// This (UI) thread's private engine handle for the in-frame tile
    /// renders. MuPDF contexts are thread-local, so the sync pass needs a
    /// document opened *here*; it is created lazily on the first settled
    /// scroll that needs it and dropped with the document.
    sync_doc: Option<mupdf::Document>,
    /// Times a single in-frame tile exceeded [`SYNC_TILE_OVERRUN`] (weak
    /// hardware). At [`SYNC_OVERRUN_LIMIT`] the sync pass stays off for
    /// the rest of the document — scrolling then uses the async pool +
    /// coarse fallback again, which is smoother there than hitching.
    sync_overruns: u8,
    pub cache: TileCache,
    /// Scroll offset: document-space y of the top of the viewport.
    pub scroll_top: f32,
    /// Scroll velocity for inertia after a fling (doc px/frame).
    velocity: f32,
    pub zoom: f32,
    /// Pending zoom from an in-flight pinch, applied smoothly.
    zoom_display: f32,
    pub theme_mode: crate::ui::theme::Mode,
    /// Finished strokes, in document space.
    pub ink: Vec<InkStroke>,
    ink_dirty: bool,
    /// Edits that undo applies next, newest last.
    undo_stack: Vec<InkEdit>,
    /// Edits that redo applies next, newest last; cleared by new ink.
    redo_stack: Vec<InkEdit>,
    /// Strokes the eraser has taken in the gesture now underway, with
    /// their positions in the ink as the gesture found it.
    erase_group: Vec<(usize, InkStroke)>,
    /// Text rows per page (document space, y-down), for the snap
    /// highlighter. Fetched once per page on a background thread the
    /// first time the tool sweeps over it; empty until then, which the
    /// drag treats as "no text here".
    text_rows: HashMap<usize, Vec<Rect>>,
    /// Pages whose rows are being fetched right now.
    text_rows_pending: HashSet<usize>,
    /// Live fetches: one receiver per spawned thread (page, char boxes).
    /// Drained at the top of `ui()`; closed receivers drop off.
    text_rows_rx: Vec<RowFetch>,
    /// The snap-highlighter drag: pages swept so far, in order, plus the
    /// selection rectangle (document space) the pointer has covered.
    snap_drag: Option<SnapDrag>,
    /// Where the shape being dragged began (after snapping).
    shape_origin: Pos2,
    /// The anchor the shape point is snapped to right now, for the ring.
    snap_hint: Option<Pos2>,
    pub show_ink: bool,
    /// Active tool, colour and size.
    pub style: InkStyle,
    /// Stroke being drawn right now.
    live: Option<InkStroke>,
    last_erase: Option<Pos2>,
    /// Horizontal pan in screen px (only non-zero when wider than the view).
    scroll_x: f32,
    /// Scroll position and zoom the last on-screen pass painted with. The
    /// glass backdrop paints exactly this view, not the one input has since
    /// moved to, or newly panned-in areas with no tiles yet show as white.
    painted_view: Option<(f32, f32, f32)>,
    canvas_w: f32,
    canvas_h: f32,
    textures: TextureCache,
    /// Highlight boxes for the active search hit (page -> boxes in pt).
    pub active_hit: Option<SearchHit>,
    pub hit_boxes: Vec<(f32, f32, f32, f32)>,
    pub gestures: GestureEngine,
    /// Render/optimization switches (from the settings page).
    pub render: RenderOpts,
    /// The glass interface's tile uploads (native wgpu textures), or
    /// classic egui textures when unset.
    pub tiles: GlassTiles,
    /// Tiles scheduled this frame (dedup across frames).
    inflight: HashSet<TileKey>,
    /// Smooth-scroll target (doc y); eased toward each frame.
    scroll_target: Option<f32>,
    /// Screen rects of the floating chrome this frame (ink palette,
    /// ledges, page keypad, on-screen keyboard). Presses that start
    /// inside them are button taps, not strokes — the app refreshes
    /// this list right before the viewer's turn each frame.
    pub floating_rects: Vec<egui::Rect>,
    /// Kept so the pool can be rebuilt when real page sizes arrive.
    workers: usize,
}

impl Viewer {
    pub fn new(cache_budget_bytes: usize) -> Self {
        Self {
            doc: None,
            layout: PageLayout::from_infos(&[], 1.0, Default::default(), 24.0, 12.0),
            pool: None,
            // Placeholder until a document opens; `open_sync_doc` fails on
            // it and disables the sync pass, which is exactly right for the
            // empty viewer.
            source: Source::Bytes(Arc::new(Vec::new())),
            sync_doc: None,
            sync_overruns: 0,
            cache: TileCache::new(cache_budget_bytes),
            scroll_top: 0.0,
            velocity: 0.0,
            zoom: 1.0,
            zoom_display: 1.0,
            theme_mode: crate::ui::theme::Mode::default(),
            ink: Vec::new(),
            ink_dirty: false,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            erase_group: Vec::new(),
            text_rows: HashMap::new(),
            text_rows_pending: HashSet::new(),
            text_rows_rx: Vec::new(),
            snap_drag: None,
            shape_origin: Pos2::ZERO,
            snap_hint: None,
            show_ink: true,
            style: InkStyle::default(),
            live: None,
            last_erase: None,
            scroll_x: 0.0,
            painted_view: None,
            canvas_w: 0.0,
            canvas_h: 0.0,
            textures: HashMap::new(),
            active_hit: None,
            hit_boxes: Vec::new(),
            gestures: GestureEngine::new(Default::default()),
            render: RenderOpts::default(),
            tiles: GlassTiles::default(),
            inflight: HashSet::new(),
            scroll_target: None,
            floating_rects: Vec::new(),
            workers: 1,
        }
    }

    /// Open a document (replacing any previous one) and spin up its pool.
    pub fn open(&mut self, doc: crate::core::document::Document, workers: usize) {
        if let Some(pool) = self.pool.take() {
            pool.set_wanted_tiles(HashSet::new());
        }
        self.cache.clear();
        self.free_textures();
        self.inflight.clear();
        self.ink.clear();
        self.reset_history();
        self.ink_dirty = false;
        self.live = None;
        self.scroll_x = 0.0;
        self.active_hit = None;
        self.hit_boxes.clear();
        // A new document's text rows (and any in-flight fetches for the
        // old one) are meaningless now.
        self.text_rows.clear();
        self.text_rows_pending.clear();
        self.text_rows_rx.clear();
        self.snap_drag = None;
        self.scroll_top = 0.0;
        self.velocity = 0.0;
        self.zoom = 1.0;
        self.zoom_display = 1.0;
        let doc = Arc::new(doc);
        let source = match doc.path.as_ref() {
            Some(p) => Source::File(p.clone()),
            None => Source::Bytes(Arc::new(Vec::new())), // replaced below for byte docs
        };
        self.layout = PageLayout::compute(&doc, 1.0, Default::default(), 24.0, 12.0);
        let source = if let Source::Bytes(_) = source {
            // In-memory documents: read back through the engine on open.
            Source::File(
                doc.path
                    .clone()
                    .unwrap_or_else(|| std::path::PathBuf::from("in-memory.pdf")),
            )
        } else {
            source
        };
        self.pool = Some(RenderPool::spawn(source.clone(), workers));
        self.source = source;
        self.sync_doc = None;
        self.sync_overruns = 0;
        self.workers = workers;
        self.doc = Some(doc);
    }

    /// Replace the provisional page geometry (every page sized like page 1)
    /// with the measured one, keeping the reader exactly where they were.
    pub fn set_page_infos(&mut self, infos: Vec<crate::core::document::PageInfo>) {
        let Some(doc) = self.doc.clone() else { return };
        if infos.len() != doc.pages.len() || infos == doc.pages {
            return; // uniform pages: nothing moves, nothing re-renders
        }
        let top_anchor = anchor_at(&self.layout, self.scroll_top);
        let target_anchor = self.scroll_target.map(|y| anchor_at(&self.layout, y));
        let new_doc = Arc::new(doc.with_pages(infos));
        self.layout = PageLayout::compute(&new_doc, 1.0, Default::default(), 24.0, 12.0);
        self.doc = Some(new_doc.clone());
        self.scroll_top = y_from_anchor(&self.layout, top_anchor);
        self.scroll_target = target_anchor.map(|a| y_from_anchor(&self.layout, a));
        self.clamp_scroll();

        // Tiles and queued jobs were sized for the provisional geometry.
        self.cache.clear();
        self.free_textures();
        self.inflight.clear();
        if let Some(new_doc_path) = new_doc.path.clone() {
            if let Some(old) = self.pool.take() {
                old.set_wanted_tiles(HashSet::new());
            }
            let source = Source::File(new_doc_path);
            self.pool = Some(RenderPool::spawn(source.clone(), self.workers));
            self.source = source;
            self.sync_doc = None;
            self.sync_overruns = 0;
        }
    }

    /// Follow the memory governor: resize the tile cache, and under real
    /// pressure drop everything but a minimal working set.
    pub fn apply_memory(&mut self, reading: crate::core::memory::Reading) {
        use crate::core::memory::{Pressure, MIN_TILE_BUDGET};
        self.cache.set_budget(reading.budget);
        if reading.pressure == Pressure::Panic {
            self.cache.trim_to(MIN_TILE_BUDGET / 2);
        }
    }

    /// Zoom so the widest page fills the canvas (with a small margin).
    pub fn fit_width(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        let avail = (self.canvas_w - 48.0).max(120.0);
        self.set_zoom(avail / self.layout.content_width.max(1.0));
        self.scroll_to_page(page, 0.0);
    }

    /// Zoom so the current page fits the canvas entirely.
    pub fn fit_page(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        let Some(p) = self.layout.pages.get(page) else {
            return;
        };
        let by_h = (self.canvas_h - 48.0).max(120.0) / p.height.max(1.0);
        let by_w = (self.canvas_w - 48.0).max(120.0) / p.width.max(1.0);
        self.set_zoom(by_h.min(by_w));
        self.scroll_to_page(page, 0.0);
    }

    /// Reset to 100 %.
    pub fn actual_size(&mut self) {
        let page = self.current_page(self.canvas_h.max(1.0));
        self.set_zoom(1.0);
        self.scroll_to_page(page, 0.0);
    }

    pub fn close(&mut self) {
        if let Some(pool) = self.pool.take() {
            pool.set_wanted_tiles(HashSet::new());
        }
        self.doc = None;
        self.sync_doc = None;
        self.cache.clear();
        self.free_textures();
        self.ink.clear();
        self.reset_history();
        self.live = None;
        self.text_rows.clear();
        self.text_rows_pending.clear();
        self.text_rows_rx.clear();
        self.snap_drag = None;
        self.ink_dirty = false;
    }

    /// Release every GPU tile image — egui handles on drop, native wgpu
    /// textures through the glass renderer.
    pub fn free_textures(&mut self) {
        let tiles = self.tiles.clone();
        for (_, image) in self.textures.drain() {
            image.free(&tiles);
        }
    }

    /// Upload tiles as native wgpu textures through this renderer, so the
    /// glass interface's live backdrop can refract the pages. Classic
    /// never calls this and keeps uploading egui textures.
    #[cfg(feature = "glass")]
    pub fn set_native_tiles(&mut self, rs: egui_wgpu::RenderState) {
        self.tiles.rs = Some(rs);
    }

    /// Park this viewer as a background tab: stop scheduling work, free
    /// the GPU textures, and trim the tile cache to a small keep-warm
    /// budget (see `memory::BACKGROUND_TILE_BUDGET`). The document,
    /// scroll position, zoom and ink all survive; only the render
    /// pipeline sleeps.
    pub fn pause(&mut self) {
        if let Some(pool) = &self.pool {
            pool.set_wanted_tiles(HashSet::new());
        }
        self.free_textures();
        self.inflight.clear();
        self.cache
            .trim_to(crate::core::memory::BACKGROUND_TILE_BUDGET);
    }

    /// Bring a parked viewer back to the front. The RGBA cache survived
    /// the pause, so the page returns instantly; only the GPU textures
    /// need re-uploading, one per visible tile.
    pub fn resume(&mut self, budget_bytes: usize) {
        self.cache.set_budget(budget_bytes);
    }

    /// Is anything still animating or rendering? The app keeps
    /// repainting while this is true and lets the screen sleep
    /// otherwise (see `app::needs_repaint_soon`).
    pub fn is_animating(&self) -> bool {
        (self.zoom_display - self.zoom).abs() >= 0.005
            || self.scroll_target.is_some()
            || self.velocity.abs() > 0.4
            || self.live.is_some()
            || self.gestures.has_pending()
            || !self.inflight.is_empty()
            // Snap-highlighter rows still being fetched: the drag must
            // repaint to pick them up the moment they land.
            || !self.text_rows_rx.is_empty()
    }

    pub fn has_unsaved_ink(&self) -> bool {
        self.ink_dirty
    }

    pub fn load_ink(&mut self, ink: Vec<InkStroke>) {
        self.ink = ink;
        self.reset_history();
        self.ink_dirty = false;
    }

    pub fn mark_ink_saved(&mut self) {
        self.ink_dirty = false;
    }

    pub fn page_count(&self) -> usize {
        self.doc.as_ref().map(|d| d.page_count()).unwrap_or(0)
    }

    /// The canvas height of the last painted frame (logical px). The app's
    /// page keys need it before the viewer paints this frame.
    pub fn canvas_height(&self) -> f32 {
        self.canvas_h
    }

    // --- Test hooks (integration test: tests/snap_pipeline.rs) ---

    /// Drive the row-fetch pump from outside the paint loop (test only).
    #[doc(hidden)]
    pub fn poll_text_rows(&mut self) {
        Self::poll_rows_impl(self);
    }

    /// Begin a stroke with the active tool (test only).
    #[doc(hidden)]
    pub fn test_pen_down(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        self.begin_stroke(pos, pressure, canvas);
    }

    /// Extend the live stroke (test only).
    #[doc(hidden)]
    pub fn test_pen_move(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        self.extend_stroke(pos, pressure, canvas);
    }

    /// Commit or drop the live stroke (test only).
    #[doc(hidden)]
    pub fn test_pen_up(&mut self) {
        self.end_stroke();
    }

    /// Has at least one page's text rows landed? (test only)
    #[doc(hidden)]
    pub fn text_rows_fetched(&self) -> bool {
        !self.text_rows.is_empty()
    }

    /// How many pages have rows cached. (test only)
    #[doc(hidden)]
    pub fn text_rows_page_count(&self) -> usize {
        self.text_rows.len()
    }

    /// Committed strokes on the page. (test only)
    #[doc(hidden)]
    pub fn ink_len(&self) -> usize {
        self.ink.len()
    }

    /// The most recently committed stroke. (test only)
    #[doc(hidden)]
    pub fn last_stroke(&self) -> Option<InkStroke> {
        self.ink.last().cloned()
    }

    /// Clone of every committed stroke. (test only)
    #[doc(hidden)]
    pub fn strokes_clone(&self) -> Vec<InkStroke> {
        self.ink.clone()
    }

    pub fn current_page(&self, view_h: f32) -> usize {
        self.layout
            .dominant_page(
                self.scroll_top,
                self.scroll_top + view_h / self.zoom_display,
            )
            .unwrap_or(0)
    }

    /// The page to remember for this document (the one filling the view).
    pub fn resume_page(&self) -> usize {
        self.current_page(self.canvas_h.max(1.0))
    }

    /// Put the top of page `index` at the top of the view, at once.
    pub fn jump_to_page_now(&mut self, index: usize) {
        if let Some(top) = self.layout.page_top(index) {
            self.scroll_target = None;
            self.velocity = 0.0;
            self.scroll_top = (top - 8.0).max(0.0);
            self.clamp_scroll();
        }
    }

    pub fn zoom_about(&mut self, factor: f32, center: Pos2, canvas: Rect) {
        let new_zoom = (self.zoom * factor).clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        if new_zoom == self.zoom {
            return;
        }
        // Keep the document point under `center` fixed. Snap the displayed
        // zoom too: anchoring against a zoom that is still easing toward
        // the target would cancel itself out.
        let (bx, by) = self.screen_to_doc(center, canvas);
        self.zoom = new_zoom;
        self.zoom_display = new_zoom;
        self.scroll_top = by - (center.y - canvas.top()) / new_zoom;
        let spare = (canvas.width() - self.layout.content_width * new_zoom).max(0.0) / 2.0;
        self.scroll_x = canvas.left() + spare + bx * new_zoom - center.x;
        self.clamp_scroll();
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.zoom = zoom.clamp(PageLayout::MIN_ZOOM, PageLayout::MAX_ZOOM);
        self.clamp_scroll();
    }

    pub fn scroll_by(&mut self, delta: Vec2) {
        // delta in screen px -> doc px, inverted (drag down = move view up).
        self.scroll_target = None;
        self.scroll_top -= delta.y / self.zoom_display;
        self.scroll_x -= delta.x;
        self.clamp_scroll();
        self.velocity = -delta.y / self.zoom_display;
    }

    pub fn scroll_to_page(&mut self, index: usize, view_h: f32) {
        if let Some(top) = self.layout.page_top(index) {
            self.scroll_target = Some((top - 8.0).max(0.0));
            self.velocity = 0.0;
            let _ = view_h;
        }
    }

    fn clamp_scroll(&mut self) {
        // scroll_top is in document units, so the limit must be too.
        let view_h = if self.canvas_h > 0.0 {
            self.canvas_h
        } else {
            600.0
        };
        let max_y = (self.layout.content_height - view_h / self.zoom_display + 24.0).max(0.0);
        self.scroll_top = self.scroll_top.clamp(0.0, max_y);
        let max_x = (self.layout.content_width * self.zoom_display - self.canvas_w).max(0.0);
        self.scroll_x = self.scroll_x.clamp(0.0, max_x);
    }

    /// Screen x of document x = 0: page centring plus horizontal pan.
    fn origin_x(&self, canvas: Rect) -> f32 {
        let content_w = self.layout.content_width * self.zoom_display;
        let spare = (canvas.width() - content_w).max(0.0) / 2.0;
        canvas.left() + spare - self.scroll_x
    }

    /// Screen (canvas) point -> document space.
    pub fn screen_to_doc(&self, p: Pos2, canvas: Rect) -> (f32, f32) {
        let x = (p.x - self.origin_x(canvas)) / self.zoom_display;
        let y = self.scroll_top + (p.y - canvas.top()) / self.zoom_display;
        (x, y)
    }

    /// Document point -> screen.
    pub fn doc_to_screen(&self, x: f32, y: f32, canvas: Rect) -> Pos2 {
        Pos2::new(
            self.origin_x(canvas) + x * self.zoom_display,
            canvas.top() + (y - self.scroll_top) * self.zoom_display,
        )
    }

    pub fn page_screen_rect(&self, page: &LaidOutPage, canvas: Rect) -> Rect {
        let left = self.origin_x(canvas);
        let top = canvas.top() + (page.top - self.scroll_top) * self.zoom_display;
        Rect::from_min_size(
            Pos2::new(left, top),
            Vec2::new(
                page.width * self.zoom_display,
                page.height * self.zoom_display,
            ),
        )
    }

    /// In doc-space, which page band is at screen point p?
    pub fn page_at(&self, p: Pos2, canvas: Rect) -> Option<usize> {
        let (_, y) = self.screen_to_doc(p, canvas);
        self.layout.page_at_y(y).map(|lp| lp.index)
    }

    fn point_on_page(&self, p: Pos2, canvas: Rect) -> bool {
        let (x, y) = self.screen_to_doc(p, canvas);
        self.layout
            .page_at_y(y)
            .is_some_and(|page| (0.0..=page.width).contains(&x))
    }

    /// Draw + interact. Returns user-visible events (currently none; all
    /// handled internally).
    pub fn ui(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        self.ui_pass(ui, theme, false)
    }

    /// Draw and interact. `twin` is the glass interface's off-screen pass:
    /// the same page, laid out again for the liquid-glass backdrop, with
    /// every input event stripped — so it paints and does nothing else.
    pub fn ui_pass(&mut self, ui: &mut egui::Ui, theme: &Theme, twin: bool) {
        let canvas = ui.available_rect_before_wrap();
        self.canvas_w = canvas.width();
        self.canvas_h = canvas.height();
        // Canvas background
        ui.painter().rect_filled(canvas, 0.0, theme.canvas_bg);

        let Some(doc) = self.doc.clone() else {
            centered_hint(
                ui,
                canvas,
                "Open a PDF to begin — tap the folder button (Ctrl+O)",
                theme,
            );
            return;
        };

        // The twin pass paints the page again for the glass backdrop; it
        // must not advance any of the viewer's state.
        if !twin {
            // Smooth display zoom toward real zoom (pinch feels fluid).
            self.zoom_display += (self.zoom - self.zoom_display) * 0.35;
            if (self.zoom_display - self.zoom).abs() < 0.005 {
                self.zoom_display = self.zoom;
            }

            // Snap-highlighter row fetches landing this frame become rows.
            self.poll_rows_impl();
        }

        if !twin {
            // Inertia + eased target scroll.
            if let Some(target) = self.scroll_target {
                self.scroll_top += (target - self.scroll_top) * 0.22;
                self.clamp_scroll();
                // The ease must finish against the *clamped* position: a target
                // beyond the last page (or above 0) would otherwise never come
                // within 0.5 of scroll_top, keeping the app repainting forever
                // and the wheel dead while it eases toward an unreachable spot.
                let clamped_target = target.min(
                    (self.layout.content_height - self.canvas_h.max(1.0) / self.zoom_display
                        + 24.0)
                        .max(0.0),
                );
                if (self.scroll_top - clamped_target).abs() < 0.5
                    || self.scroll_top == clamped_target
                {
                    self.scroll_top = clamped_target;
                    self.scroll_target = None;
                }
            } else if self.velocity.abs() > 0.4 {
                self.scroll_top += self.velocity;
                // Frame-rate independent friction: 0.92/frame at 60 fps is
                // about e^(-5/s); apply the same decay per second of dt so a
                // fling travels the same distance on a 30 Hz board and a 144
                // Hz phone.
                let dt = ui.input(|i| i.stable_dt).min(0.1);
                self.velocity *= (-5.0 * dt).exp();
                self.clamp_scroll();
            } else {
                self.velocity = 0.0;
            }
            self.clamp_scroll();

            // Collect finished tiles.
            if let Some(pool) = &self.pool {
                while let Ok(done) = pool.done_rx.try_recv() {
                    match done {
                        Done::Ready(t) => {
                            self.inflight.remove(&t.key);
                            self.cache.insert(t);
                        }
                        Done::Failed { key, .. } => {
                            self.inflight.remove(&key);
                        }
                    }
                }
            }
        }

        // Whatever is painted from here on is protected from eviction.
        if !twin {
            self.cache.begin_frame();
        }

        let current_view = (self.scroll_top, self.scroll_x, self.zoom_display);
        if !twin {
            self.painted_view = Some(current_view);
        } else if let Some((top, x, zoom)) = self.painted_view {
            (self.scroll_top, self.scroll_x, self.zoom_display) = (top, x, zoom);
        }

        // ---- Paint visible pages ----
        let view_h_doc = canvas.height() / self.zoom_display;
        let scroll_direction = self
            .scroll_target
            .map(|target| target - self.scroll_top)
            .unwrap_or(self.velocity);
        let (prefetch_before, prefetch_after) = prefetch_extents(view_h_doc, scroll_direction);
        let (vy0, vy1) = (
            self.scroll_top - prefetch_before - 40.0,
            self.scroll_top + view_h_doc + prefetch_after + 40.0,
        );
        let prefetch_before_rect = Rect::from_min_max(
            Pos2::new(
                canvas.left(),
                canvas.top() - prefetch_before * self.zoom_display,
            ),
            canvas.min,
        );
        let prefetch_after_rect = Rect::from_min_max(
            Pos2::new(canvas.left(), canvas.bottom()),
            Pos2::new(
                canvas.right(),
                canvas.bottom() + prefetch_after * self.zoom_display,
            ),
        );

        let ctx = ui.ctx().clone();
        let render_zoom = (self.zoom * ctx.pixels_per_point()).min(4.0);
        let target_step = tile::snap_scale(render_zoom);
        let preview_step = target_step.min(tile::snap_scale(0.25));
        if !twin {
            self.cache.purge_scales(&[target_step, preview_step]);
        }
        let mut preview_jobs: Vec<(f32, Job)> = Vec::new();
        let mut target_jobs: Vec<(f32, Job)> = Vec::new();
        let mut prefetch_jobs: Vec<Job> = Vec::new();
        let mut wanted_tiles = HashSet::new();
        // While the zoom is settled — scrolling, never mid-pinch, where the
        // ladder step is still a moving target — MuPDF keeps up with the
        // UI, so the missing visible tiles are rendered right here and
        // painted in the same frame: no upscaled coarse placeholder
        // between "area exposed" and "tile ready". The pass's budgets keep
        // cold jumps and slow devices from hitching; whatever it does not
        // cover takes the async pool + fallback path exactly as before.
        let zoom_settled = (self.zoom - self.zoom_display).abs() < 0.005;
        let mut sync = SyncPass::new(
            !twin
                && zoom_settled
                && self.render.crisp_scrolling
                && self.pool.is_some()
                && self.sync_overruns < SYNC_OVERRUN_LIMIT,
        );
        for page_index in self.layout.visible_range(vy0, vy1) {
            let page = &self.layout.pages[page_index];
            let rect = self.page_screen_rect(page, canvas);
            let is_visible = rect.intersects(canvas);
            let prefetch_before_page = rect.intersects(prefetch_before_rect);
            let prefetch_after_page = rect.intersects(prefetch_after_rect);
            if !is_visible && !prefetch_before_page && !prefetch_after_page {
                continue;
            }
            if is_visible {
                ui.painter()
                    .rect_filled(rect.expand(1.0), 2.0, theme.page_shadow);
                ui.painter().rect_filled(rect, 2.0, theme.paper);
            }

            // Tiles for this page. Resolution follows the screen's pixel
            // density (capped) so text is sharp on phones; on-screen
            // geometry is in points either way (see `tile_screen_rect`).
            let pi = &doc.pages[page.index];
            let grid =
                tile::PageTileGrid::new(page.index as u32, pi.width_pt, pi.height_pt, render_zoom);
            let preview_grid = tile::PageTileGrid::new(
                page.index as u32,
                pi.width_pt,
                pi.height_pt,
                tile::ladder_scale(preview_step),
            );
            let visible_keys = if is_visible {
                visible_tile_keys(&grid, pi.rotation, rect, canvas, self.zoom_display)
            } else {
                Vec::new()
            };
            // In-frame pass: render this page's missing visible tiles now,
            // so the paint loop below finds them in the cache and never
            // has to show the upscaled fallback. Tiles already inflight
            // are left to the workers — no duplicated renders.
            if sync.can_render() {
                let missing: Vec<TileKey> = visible_keys
                    .iter()
                    .filter(|k| !self.cache.contains(k) && !self.inflight.contains(k))
                    .copied()
                    .collect();
                // Open this thread's engine handle only when there is
                // something to render with it, not on every settled frame.
                if !missing.is_empty() && self.sync_doc.is_none() {
                    self.sync_doc = open_sync_doc(&self.source);
                }
                for key in missing {
                    if !sync.can_render() {
                        break;
                    }
                    let Some(sync_doc) = self.sync_doc.as_ref() else {
                        // This thread cannot open its own handle (odd
                        // source); stop spending frame time on it.
                        sync.enabled = false;
                        break;
                    };
                    let started = Instant::now();
                    match render_tile(sync_doc, key, grid.w, grid.h, false) {
                        Ok(t) => {
                            self.cache.insert(t);
                            sync.record();
                            // One slow tile can be a cold start; three in
                            // one document is hardware that cannot keep
                            // up — park the pass and blur like before.
                            if started.elapsed() > SYNC_TILE_OVERRUN {
                                self.sync_overruns += 1;
                            }
                        }
                        Err(_) => {
                            sync.enabled = false;
                            break;
                        }
                    }
                }
            }
            let mut target_missing = false;
            for key in visible_keys {
                let t_rect = tile_screen_rect(&grid, &key, rect.min, self.zoom_display);
                match self.cache.get(&key) {
                    Some(t) => {
                        let id = tile_texture(&mut self.textures, &ctx, &self.tiles, &t);
                        paint_tile(ui, id, t_rect);
                    }
                    None => {
                        target_missing = true;
                        wanted_tiles.insert(key);
                        // Placeholder — the in-frame pass above did not
                        // cover this tile (budget spent, fast fling, or a
                        // device where it is parked): cached coarser tiles
                        // that cover this area, each drawn at its own
                        // (different) rect. With placeholders switched
                        // off in settings, the paper simply waits blank:
                        // no upscaled low-detail preview, ever.
                        if self.render.placeholders {
                            for step in (0..key.scale_step).rev() {
                                let g0 = tile::PageTileGrid::new(
                                    page.index as u32,
                                    pi.width_pt,
                                    pi.height_pt,
                                    tile::ladder_scale(step),
                                );
                                let mut found = false;
                                for fk in lower_scale_tiles(&key, &grid, &g0) {
                                    if let Some(ft) = self.cache.get(&fk) {
                                        let fr =
                                            tile_screen_rect(&g0, &fk, rect.min, self.zoom_display);
                                        let id = tile_texture(
                                            &mut self.textures,
                                            &ctx,
                                            &self.tiles,
                                            &ft,
                                        );
                                        paint_tile(ui, id, fr);
                                        found = true;
                                    }
                                }
                                if found {
                                    break;
                                }
                            }
                        }
                        // Same reasoning as the preview band below: no
                        // placeholders, nothing to wait for.
                        let preview_ready = !self.render.placeholders
                            || preview_step == target_step
                            || lower_scale_tiles(&key, &grid, &preview_grid)
                                .iter()
                                .all(|preview_key| self.cache.get(preview_key).is_some());
                        if preview_ready && !self.inflight.contains(&key) {
                            if !twin {
                                self.inflight.insert(key);
                            }
                            target_jobs.push((
                                t_rect.center().distance_sq(canvas.center()),
                                Job::Render {
                                    key,
                                    page_w: grid.w,
                                    page_h: grid.h,
                                    preview: false,
                                },
                            ));
                        }
                    }
                }
            }
            let mut preview_keys = Vec::new();
            // The visible-band coarse ladder exists to feed the upscaled
            // placeholders; with placeholders switched off it has nothing
            // to show, so the crisp tiles submit at once instead of
            // waiting for a preview nobody will paint.
            if target_missing && preview_step < target_step && self.render.placeholders {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    canvas,
                    self.zoom_display,
                ));
            }
            if prefetch_before_page
                && self.render.prefetch
                && (pi.rotation == 0 || pi.rotation == 180)
            {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    prefetch_before_rect,
                    self.zoom_display,
                ));
            }
            if prefetch_after_page
                && self.render.prefetch
                && (pi.rotation == 0 || pi.rotation == 180)
            {
                preview_keys.extend(visible_tile_keys(
                    &preview_grid,
                    pi.rotation,
                    rect,
                    prefetch_after_rect,
                    self.zoom_display,
                ));
            }
            preview_keys.sort_unstable();
            preview_keys.dedup();
            for key in preview_keys {
                if self.cache.get(&key).is_some() {
                    continue;
                }
                wanted_tiles.insert(key);
                if !self.inflight.contains(&key) {
                    if !twin {
                        self.inflight.insert(key);
                    }
                    let rect = tile_screen_rect(&preview_grid, &key, rect.min, self.zoom_display);
                    preview_jobs.push((
                        rect.center().distance_sq(canvas.center()),
                        Job::Render {
                            key,
                            page_w: preview_grid.w,
                            page_h: preview_grid.h,
                            preview: preview_step < target_step,
                        },
                    ));
                }
            }

            // Search hit highlight (boxes are PDF points, y-up).
            if is_visible && !self.hit_boxes.is_empty() {
                let pt_per_doc = 1.0; // layout base_scale = 1 => doc px == pt
                for &(x0, y0, x1, y1) in &self.hit_boxes {
                    // page-space (pt) -> doc space: y flipped.
                    let doc_x0 = x0 * pt_per_doc;
                    let doc_x1 = x1 * pt_per_doc;
                    let doc_y0 = page.top + (pi.height_pt - y1) * pt_per_doc;
                    let doc_y1 = page.top + (pi.height_pt - y0) * pt_per_doc;
                    let a = self.doc_to_screen(doc_x0, doc_y0, canvas);
                    let b = self.doc_to_screen(
                        doc_x1.max(doc_x0 + 1.0),
                        doc_y1.max(doc_y0 + 1.0),
                        canvas,
                    );
                    let r = Rect::from_two_pos(a, b);
                    ui.painter().rect_filled(r, 1.5, theme.find_highlight);
                }
            }
        }

        // Drop textures of tiles the cache has evicted.
        let stale: Vec<TileKey> = self
            .textures
            .keys()
            .filter(|k| !self.cache.contains(k))
            .copied()
            .collect();
        for key in stale {
            if let Some(image) = self.textures.remove(&key) {
                image.free(&self.tiles);
            }
        }

        // ---- Whole-page prefetch: make page turns instant ----
        // Once the visible band is scheduled, render the *entire* next
        // page (then the previous one) at the current scale in the
        // background, so a page turn lands on pixels that are already
        // cached instead of a white placeholder. The cache's headroom
        // gates it: a page is prefetched only when it fits without
        // evicting the working set, and it is skipped while a pinch is
        // still settling (the ladder step is a moving target then).
        // Settings can switch the whole thing off.
        if (self.zoom - self.zoom_display).abs() < 0.005 && self.render.prefetch {
            let dominant = self.current_page(canvas.height().max(1.0));
            let forward = scroll_direction >= 0.0;
            let mut headroom = self
                .cache
                .budget_bytes()
                .saturating_sub(self.cache.bytes_used());
            for page_index in neighbor_pages(dominant, self.layout.pages.len(), forward) {
                if page_index == dominant {
                    continue; // clamped at the first/last page
                }
                let Some(pi) = doc.pages.get(page_index) else {
                    continue;
                };
                let grid = tile::PageTileGrid::new(
                    page_index as u32,
                    pi.width_pt,
                    pi.height_pt,
                    render_zoom,
                );
                let missing: Vec<TileKey> = grid
                    .all_tiles()
                    .into_iter()
                    .filter(|k| !self.cache.contains(k) && !self.inflight.contains(k))
                    .collect();
                // Upper-bound cost: every missing tile at full size.
                let cost = missing.len() * tile::TILE as usize * tile::TILE as usize * 4;
                if cost > headroom {
                    continue; // would evict the working set; try the other side
                }
                headroom -= cost;
                for key in missing {
                    wanted_tiles.insert(key);
                    if !twin {
                        self.inflight.insert(key);
                    }
                    prefetch_jobs.push(Job::Render {
                        key,
                        page_w: grid.w,
                        page_h: grid.h,
                        preview: false,
                    });
                }
            }
        }

        // Keep only current viewport work; queued jobs that have gone stale
        // are skipped by workers, leaving them free for the latest position.
        // The twin pass neither submits nor prunes: it only paints.
        if !twin {
            self.inflight.retain(|key| wanted_tiles.contains(key));
        }

        // Render coarse previews before detailed tiles so every page appears
        // quickly and sharpens progressively as higher-quality work completes;
        // whole-page prefetch is last, filling the workers' idle time.
        if let (Some(pool), false) = (&self.pool, twin) {
            pool.set_wanted_tiles(wanted_tiles);
            preview_jobs.sort_by(|a, b| a.0.total_cmp(&b.0));
            target_jobs.sort_by(|a, b| a.0.total_cmp(&b.0));
            for (_, job) in preview_jobs
                .into_iter()
                .chain(target_jobs)
                .chain(prefetch_jobs.into_iter().map(|job| (0.0, job)))
            {
                let key = match &job {
                    Job::Render { key, .. } => *key,
                    Job::Drain => continue,
                };
                if !pool.submit(job) {
                    self.inflight.remove(&key);
                }
            }
        }

        // ---- Ink layer (document space -> screen, clipped to the canvas) ----
        if self.show_ink {
            let painter = ui.painter_at(canvas);
            for stroke in self.ink.iter().chain(self.live.iter()) {
                if !stroke.rects.is_empty() {
                    // Snap-highlighter bars: the page's own text rows.
                    for r in &stroke.rects {
                        let a = self.doc_to_screen(r.left(), r.top(), canvas);
                        let b = self.doc_to_screen(r.right(), r.bottom(), canvas);
                        painter.rect_filled(
                            egui::Rect::from_two_pos(a, b),
                            (r.height() * self.zoom_display * 0.22).clamp(1.5, 5.0),
                            stroke.color,
                        );
                    }
                    continue;
                }
                let pts: Vec<Pos2> = stroke
                    .points
                    .iter()
                    .map(|(p, _)| self.doc_to_screen(p.x, p.y, canvas))
                    .collect();
                paint_stroke(
                    &painter,
                    &pts,
                    stroke.color,
                    stroke.width * self.zoom_display,
                );
            }
            // Connect mode: show every anchor dot a shape can snap onto,
            // and ring the one the shape being dragged has caught.
            if self.style.snap && self.style.tool.is_shape() {
                for stroke in &self.ink {
                    for a in &stroke.anchors {
                        let c = self.doc_to_screen(a.x, a.y, canvas);
                        painter.circle_filled(c, 5.0, theme.accent);
                        painter.circle_stroke(c, 5.0, egui::Stroke::new(1.5, Color32::WHITE));
                    }
                }
                if let Some(h) = self.snap_hint {
                    let c = self.doc_to_screen(h.x, h.y, canvas);
                    painter.circle_stroke(c, 11.0, egui::Stroke::new(2.5, theme.accent));
                }
            }
        }

        // ---- Interaction ----
        let response = ui.allocate_rect(canvas, Sense::click_and_drag());
        if twin {
            (self.scroll_top, self.scroll_x, self.zoom_display) = current_view;
            return;
        }
        let time = ui.input(|i| i.time);
        let pointer = ui.input(|i| i.pointer.hover_pos());

        // Touch events -> gesture engine. A press only counts if it starts
        // on the canvas, so taps on the toolbars never leave ink behind;
        // presses on the floating chrome (ink palette, ledges, keypad,
        // on-screen keyboard) are refused the same way, so drawing stays
        // live even with the palette expanded — a chip tap is a chip tap,
        // not a stroke under the button.
        self.gestures.set_drawing(self.style.drawing_enabled());
        let blocked = self.floating_rects.clone();
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        for ev in &events {
            if !event_in_canvas(ev, canvas) || event_on_floating(ev, &blocked) {
                continue;
            }
            if let Some(pos) = event_start_pos(ev) {
                self.gestures
                    .set_draw_allowed(self.point_on_page(pos, canvas));
            }
            for g in self.gestures.on_event(ev, time) {
                self.apply_gesture(g, &response, canvas);
            }
        }
        for g in self.gestures.on_frame(pointer, time) {
            self.apply_gesture(g, &response, canvas);
        }
        if self.gestures.has_pending() {
            // Ink is briefly held back so a second finger can pan instead;
            // wake up again to release it when the window closes.
            ui.ctx().request_repaint();
        }

        // Wheel zoom (Ctrl+wheel) and plain-wheel scroll.
        // A wheel over floating chrome or a modal sheet belongs to that, not
        // to the page underneath.
        let wheel_blocked = pointer.is_some_and(|p| blocked.iter().any(|r| r.contains(p)));
        let scroll = if wheel_blocked {
            egui::Vec2::ZERO
        } else {
            ui.input(|i| i.smooth_scroll_delta)
        };
        if scroll.y.abs() > 0.5 {
            if ui.input(|i| i.modifiers.ctrl) {
                let factor = if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 };
                let c = pointer.unwrap_or_else(|| canvas.center());
                self.zoom_about(factor, c, canvas);
            } else {
                self.velocity = 0.0;
                self.scroll_target = None;
                self.scroll_top -= scroll.y / self.zoom_display;
                self.clamp_scroll();
            }
        }
        if scroll.x.abs() > 0.5 && !ui.input(|i| i.modifiers.ctrl) {
            self.scroll_x -= scroll.x;
            self.clamp_scroll();
        }
        let _ = &doc;
    }

    fn apply_gesture(&mut self, g: Gesture, _response: &Response, canvas: Rect) {
        match g {
            Gesture::Pan(d) => {
                self.scroll_by(d);
            }
            Gesture::Pinch { factor, center } => {
                self.zoom_about(factor, center, canvas);
            }
            Gesture::PenDown { pos, pressure } => self.begin_stroke(pos, pressure, canvas),
            Gesture::PenMove { pos, pressure } => self.extend_stroke(pos, pressure, canvas),
            Gesture::PenUp { .. } => self.end_stroke(),
            Gesture::PenCancel => {
                self.live = None;
                self.last_erase = None;
                self.snap_hint = None;
                self.snap_drag = None;
            }
            Gesture::Tap { .. } | Gesture::LongPress { .. } => {}
        }
    }

    fn doc_point(&self, pos: Pos2, canvas: Rect) -> Pos2 {
        let (x, y) = self.screen_to_doc(pos, canvas);
        Pos2::new(x, y)
    }

    /// Make sure the page under `p` has its text rows ready (or being
    /// fetched) for the snap highlighter, and that the drag knows which
    /// pages its band has reached. Cheap once a page is cached.
    fn ensure_text_rows(&mut self, p: Pos2) {
        let Some(page) = self
            .layout
            .page_at_y(p.y)
            .map(|lp| lp.index)
            .filter(|&i| self.doc.as_ref().is_some_and(|d| i < d.pages.len()))
        else {
            return;
        };
        if let Some(drag) = &mut self.snap_drag {
            if !drag.pages.contains(&page) {
                drag.pages.push(page);
            }
        }
        if self.text_rows.contains_key(&page) || self.text_rows_pending.contains(&page) {
            return;
        }
        let Some(doc) = self.doc.clone() else {
            return;
        };
        let Some(path) = doc.path.clone() else {
            return;
        };
        // Page height is read back at poll time, when the layout is current.
        self.text_rows_pending.insert(page);
        let (tx, rx) = flume::bounded::<RowFetchResult>(1);
        self.text_rows_rx.push((page, rx));
        std::thread::spawn(move || {
            // The thread's own MuPDF context opens the file: contexts are
            // thread-local, so this runs beside the render workers without
            // contention. Errors degrade to "no rows on this page".
            let boxes = match crate::core::document::engine_open(&path) {
                Ok(d) => match d.load_page(page as i32) {
                    Ok(pg) => {
                        let pt = crate::search::extract_page_text(&pg, page);
                        let boxes = pt.char_boxes;
                        drop(pg);
                        drop(d);
                        boxes
                    }
                    Err(_) => Vec::new(),
                },
                Err(_) => Vec::new(),
            };
            let _ = tx.send((page, boxes));
        });
    }

    /// Move fetched char boxes into the row cache, once per frame.
    fn poll_rows_impl(&mut self) {
        if self.text_rows_rx.is_empty() {
            return;
        }
        let mut arrived: Vec<(usize, Vec<Rect>)> = Vec::new();
        let mut lost: Vec<usize> = Vec::new();
        self.text_rows_rx
            .retain(|(fetched_page, rx)| match rx.try_recv() {
                Ok((page, boxes)) => {
                    // Same page-space -> document-space mapping the search
                    // highlight uses (`ui()`, hit-box branch).
                    let height = self
                        .doc
                        .as_ref()
                        .and_then(|d| d.pages.get(page))
                        .map(|pi| pi.height_pt)
                        .unwrap_or(0.0);
                    let top = self.layout.pages.get(page).map(|p| p.top).unwrap_or(0.0);
                    let rows = text_rows_from_char_boxes(&boxes, top, height);
                    arrived.push((page, rows));
                    false // done, drop the receiver
                }
                Err(flume::TryRecvError::Disconnected) => {
                    // Worker gone without an answer; let the next sweep retry.
                    lost.push(*fetched_page);
                    false
                }
                Err(flume::TryRecvError::Empty) => true, // still running
            });
        for (page, rows) in arrived {
            self.text_rows.insert(page, rows);
            self.text_rows_pending.remove(&page);
        }
        for page in lost {
            self.text_rows_pending.remove(&page);
        }
    }

    fn begin_stroke(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        let p = self.doc_point(pos, canvas);
        self.show_ink = true;
        if self.style.tool == Tool::Eraser {
            self.last_erase = Some(p);
            self.erase_between(p, p);
        } else if self.style.tool == Tool::SnapHighlighter {
            // No freehand stroke starts; the drag itself is just a sweep
            // whose covered band grows as the pointer moves. Rows come
            // from the page's own text layer, fetched per page on demand.
            self.live = None;
            self.snap_drag = Some(SnapDrag {
                pages: Vec::new(),
                band: Rect::from_min_size(p, Vec2::ZERO),
            });
            self.ensure_text_rows(p);
        } else {
            let (p, hit) = self.snapped(p);
            self.shape_origin = p;
            self.snap_hint = hit.then_some(p);
            self.live = Some(InkStroke {
                points: vec![(p, pressure)],
                color: self.style.stroke_color(),
                width: self.style.width_at_zoom(self.zoom_display),
                anchors: Vec::new(),
                rects: Vec::new(),
            });
        }
    }

    fn extend_stroke(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        let p = self.doc_point(pos, canvas);
        let tool = self.style.tool;
        if tool == Tool::Eraser {
            let from = self.last_erase.unwrap_or(p);
            self.erase_between(from, p);
            self.last_erase = Some(p);
        } else if tool == Tool::SnapHighlighter {
            // Grow the sweep band and pull in every row it now touches.
            self.ensure_text_rows(p);
            if let Some(drag) = &mut self.snap_drag {
                drag.band = drag.band.union(Rect::from_min_size(p, Vec2::ZERO));
                let rects = drag.band_rects(&self.text_rows);
                self.live = Some(InkStroke {
                    points: Vec::new(),
                    color: self.style.stroke_color(),
                    width: self.style.width_at_zoom(self.zoom_display),
                    anchors: Vec::new(),
                    rects,
                });
            }
        } else if tool.is_shape() {
            let origin = self.shape_origin;
            let (end, hit) = self.snapped(p);
            self.snap_hint = hit.then_some(end);
            if let Some(s) = &mut self.live {
                s.points = shape_outline(tool, origin, end, pressure);
                s.anchors = shape_anchors(tool, origin, end);
            }
        } else if let Some(s) = &mut self.live {
            s.points.push((p, pressure));
        }
    }

    /// With connect on, a shape point near another shape's anchor dot
    /// jumps onto it. Returns the point to use and whether it snapped.
    fn snapped(&self, p: Pos2) -> (Pos2, bool) {
        if !self.style.snap || !self.style.tool.is_shape() {
            return (p, false);
        }
        let reach = SNAP_RADIUS / self.zoom_display.max(0.1);
        let mut best_distance = f32::INFINITY;
        let mut best = None;
        for stroke in &self.ink {
            for &anchor in &stroke.anchors {
                let d = anchor.distance(p);
                if d <= reach && d < best_distance {
                    best_distance = d;
                    best = Some(anchor);
                }
            }
        }
        match best {
            Some(anchor) => (anchor, true),
            None => (p, false),
        }
    }

    fn end_stroke(&mut self) {
        self.last_erase = None;
        self.snap_hint = None;
        self.snap_drag = None;
        if !self.erase_group.is_empty() {
            let group = std::mem::take(&mut self.erase_group);
            self.push_undo(InkEdit::Insert(group));
        }
        if let Some(s) = self.live.take() {
            // Snap bars (no freehand points) count as a stroke too: the
            // drag decided the shape, not the pointer path.
            if !s.points.is_empty() || !s.rects.is_empty() {
                self.ink.push(s);
                self.ink_dirty = true;
                self.push_undo(InkEdit::RemoveLast);
            }
        }
    }

    /// Remove every stroke the eraser disc touches while moving a -> b.
    fn erase_between(&mut self, a: Pos2, b: Pos2) {
        let r = self.style.width_at_zoom(self.zoom_display);
        let steps = ((a.distance(b) / (r * 0.5)).ceil() as usize).max(1);
        for i in 0..=steps {
            let c = a + (b - a) * (i as f32 / steps as f32);
            self.erase_strokes_at(c, r);
        }
    }

    /// Take every stroke the eraser disc (centre `c`, radius `r`) touches
    /// off the page, remembering where each one sat for undo.
    fn erase_strokes_at(&mut self, c: Pos2, r: f32) {
        let mut hits = Vec::new();
        for (i, s) in self.ink.iter().enumerate() {
            if stroke_hit(s, c, r) {
                hits.push(i);
            }
        }
        for &current in hits.iter().rev() {
            let stroke = self.ink.remove(current);
            let orig = original_index(&self.erase_group, current);
            let at = self.erase_group.partition_point(|(o, _)| *o < orig);
            self.erase_group.insert(at, (orig, stroke));
        }
        self.ink_dirty |= !hits.is_empty();
    }

    /// Record an edit that has just been made so undo can reverse it.
    /// New edits end any redo.
    fn push_undo(&mut self, edit: InkEdit) {
        if self.undo_stack.len() >= UNDO_LIMIT {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push(edit);
        self.redo_stack.clear();
    }

    fn reset_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.erase_group.clear();
    }

    pub fn clear_ink(&mut self) {
        self.ink_dirty |= !self.ink.is_empty() || self.live.is_some();
        if !self.ink.is_empty() {
            let strokes = std::mem::take(&mut self.ink);
            let all: Vec<(usize, InkStroke)> = strokes.into_iter().enumerate().collect();
            self.push_undo(InkEdit::Insert(all));
        }
        self.live = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    /// Step the ink back: the last stroke, erase or clear is undone.
    pub fn undo_ink(&mut self) {
        let Some(edit) = self.undo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.ink) {
            self.redo_stack.push(reverse);
            self.ink_dirty = true;
        }
    }

    /// Put back what the last undo took away.
    pub fn redo_ink(&mut self) {
        let Some(edit) = self.redo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.ink) {
            self.undo_stack.push(reverse);
            self.ink_dirty = true;
        }
    }

    pub fn set_hit(&mut self, hit: Option<SearchHit>, boxes: Vec<(f32, f32, f32, f32)>) {
        self.active_hit = hit;
        self.hit_boxes = boxes;
    }
}

fn prefetch_extents(view_height: f32, direction: f32) -> (f32, f32) {
    if direction > 0.4 {
        (view_height * 0.25, view_height)
    } else if direction < -0.4 {
        (view_height, view_height * 0.25)
    } else {
        (view_height * 0.5, view_height * 0.5)
    }
}

/// The pages to prefetch whole while `dominant` is showing: the page
/// ahead in the travel direction first, then the one behind.
fn neighbor_pages(dominant: usize, page_count: usize, forward: bool) -> [usize; 2] {
    let ahead = dominant.saturating_add(1).min(page_count.saturating_sub(1));
    let behind = dominant.saturating_sub(1);
    if forward {
        [ahead, behind]
    } else {
        [behind, ahead]
    }
}

/// Open the UI thread's own engine handle for the in-frame tile renders.
/// Mirrors the render pool's `open`: file-backed documents go through the
/// same portable `engine_open`, byte documents open from memory. Returns
/// None on failure — the caller disables the sync pass and the viewer
/// carries on entirely on the pool.
fn open_sync_doc(source: &Source) -> Option<mupdf::Document> {
    match source {
        Source::File(p) => crate::core::document::engine_open(p).ok(),
        Source::Bytes(b) => mupdf::Document::from_bytes(b.as_slice(), "pdf").ok(),
    }
}

fn visible_tile_keys(
    grid: &tile::PageTileGrid,
    rotation: u16,
    page_rect: Rect,
    canvas: Rect,
    zoom: f32,
) -> Vec<TileKey> {
    if rotation == 90 || rotation == 270 {
        return grid.all_tiles();
    }

    let visible = page_rect.intersect(canvas);
    let raster_per_screen = grid.scale / zoom;
    let x0 = ((visible.left() - page_rect.left()) * raster_per_screen)
        .floor()
        .max(0.0) as u32;
    let y0 = ((visible.top() - page_rect.top()) * raster_per_screen)
        .floor()
        .max(0.0) as u32;
    let x1 = (((visible.right() - page_rect.left()) * raster_per_screen).ceil() as u32)
        .saturating_sub(1)
        .min(grid.w.saturating_sub(1));
    let y1 = (((visible.bottom() - page_rect.top()) * raster_per_screen).ceil() as u32)
        .saturating_sub(1)
        .min(grid.h.saturating_sub(1));
    grid.tiles_in(x0, y0, x1, y1)
}

fn lower_scale_tiles(
    key: &TileKey,
    grid: &tile::PageTileGrid,
    lower_grid: &tile::PageTileGrid,
) -> Vec<TileKey> {
    let (ox, oy) = key.origin();
    let ratio = lower_grid.scale / grid.scale;
    let x0 = (ox * ratio) as u32;
    let y0 = (oy * ratio) as u32;
    let x1 = (((ox + tile::TILE as f32) * ratio) as u32)
        .saturating_sub(1)
        .max(x0);
    let y1 = (((oy + tile::TILE as f32) * ratio) as u32)
        .saturating_sub(1)
        .max(y0);
    lower_grid.tiles_in(x0, y0, x1, y1)
}

/// On-screen rect (points) of one tile. Edge tiles are smaller than
/// `TILE`, so the size comes from the page, not the nominal tile size.
fn tile_screen_rect(grid: &tile::PageTileGrid, key: &TileKey, origin: Pos2, zoom: f32) -> Rect {
    let (ox, oy) = key.origin();
    let k = zoom / grid.scale;
    let tw = (grid.w as f32 - ox).clamp(1.0, tile::TILE as f32);
    let th = (grid.h as f32 - oy).clamp(1.0, tile::TILE as f32);
    Rect::from_min_size(
        Pos2::new(origin.x + ox * k, origin.y + oy * k),
        Vec2::new(tw * k, th * k),
    )
}

/// Upload (or reuse) the GPU texture for a tile. The handle is kept in
/// `textures`; letting it drop would free the texture.
fn tile_texture(
    textures: &mut TextureCache,
    ctx: &egui::Context,
    tiles: &GlassTiles,
    t: &RenderedTile,
) -> egui::TextureId {
    if let Some(image) = textures.get(&t.key) {
        if image.is_same_bytes(&t.rgba) {
            return image.id();
        }
    }
    let image = upload_tile(ctx, tiles, t);
    let id = image.id();
    // The replaced image (a tile re-rendered under the same key) must
    // release its GPU registration; egui handles do that on drop, native
    // textures only through the glass renderer.
    if let Some(old) = textures.insert(t.key, image) {
        old.free(tiles);
    }
    id
}

/// Upload one tile to the GPU, as an egui texture (classic) or a native
/// wgpu texture the glass interface's live backdrop can mirror.
fn upload_tile(ctx: &egui::Context, tiles: &GlassTiles, t: &RenderedTile) -> TileImage {
    #[cfg(feature = "glass")]
    if let Some(rs) = &tiles.rs {
        return TileImage::native(rs, t);
    }
    #[cfg(not(feature = "glass"))]
    {
        let _ = (ctx, tiles);
    }
    #[allow(clippy::chunks_exact_to_as_chunks)]
    let pixels: Vec<egui::Color32> = t
        .rgba
        .chunks_exact(4)
        .map(|px| egui::Color32::from_rgba_unmultiplied(px[0], px[1], px[2], px[3]))
        .collect();
    let img = egui::ColorImage::new([t.width as usize, t.height as usize], pixels);
    let name = format!(
        "butterpdf-tile-p{}-x{}-y{}-s{}",
        t.key.page, t.key.tx, t.key.ty, t.key.scale_step
    );
    let handle = ctx.load_texture(name, img, egui::TextureOptions::LINEAR);
    TileImage::Egui(Arc::clone(&t.rgba), handle)
}

#[cfg(feature = "glass")]
impl TileImage {
    /// A native wgpu texture, registered with egui in the app's renderer
    /// and (when a live backdrop exists) in its off-screen twin, so tiles
    /// also show through liquid glass. MuPDF emits opaque tiles, so the
    /// (gamma-encoded) bytes need no premultiplication pass.
    fn native(rs: &egui_wgpu::RenderState, t: &RenderedTile) -> TileImage {
        let bytes = Arc::clone(&t.rgba);
        let texture = rs.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("butterpdf-tile"),
            size: wgpu::Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            // egui expects its textures gamma-encoded and decodes them in
            // its own shader (the sRGB bytes MuPDF gives are exactly that).
            // An sRGB *view* would decode them in the sampler too, and the
            // page would come out darker the moment glass is on.
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        rs.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &t.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * t.width),
                rows_per_image: Some(t.height),
            },
            wgpu::Extent3d {
                width: t.width,
                height: t.height,
                depth_or_array_layers: 1,
            },
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let id = butterglass::register_native_texture(rs, &view);
        TileImage::Native { bytes, texture, id }
    }
}

fn paint_tile(ui: &mut egui::Ui, id: egui::TextureId, screen_rect: Rect) {
    ui.painter().image(
        id,
        screen_rect,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// Presses outside the canvas (toolbars, panels) are not ours. Shared
/// with the whiteboard surface, which plays by the same rules.
pub(crate) fn event_in_canvas(ev: &egui::Event, canvas: Rect) -> bool {
    match ev {
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            pos,
            ..
        } => canvas.contains(*pos),
        egui::Event::PointerButton {
            pressed: true, pos, ..
        } => canvas.contains(*pos),
        _ => true,
    }
}

fn event_start_pos(ev: &egui::Event) -> Option<Pos2> {
    match ev {
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            pos,
            ..
        }
        | egui::Event::PointerButton {
            pressed: true,
            button: egui::PointerButton::Primary,
            pos,
            ..
        } => Some(*pos),
        _ => None,
    }
}

/// True when a press lands inside one of the floating chrome rects
/// (ink palette, ledges, keypad, on-screen keyboard): those presses
/// belong to the buttons there, not to the ink layer. The whiteboard's
/// ledges are blocked the same way.
pub(crate) fn event_on_floating(ev: &egui::Event, blocked: &[Rect]) -> bool {
    if blocked.is_empty() {
        return false;
    }
    let pos = match ev {
        egui::Event::Touch {
            phase: egui::TouchPhase::Start,
            pos,
            ..
        }
        | egui::Event::PointerButton {
            pressed: true, pos, ..
        } => *pos,
        _ => return false,
    };
    blocked.iter().any(|r| r.contains(pos))
}

fn centered_hint(ui: &mut egui::Ui, rect: Rect, text: &str, theme: &Theme) {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(15.0),
        theme.bar_text_muted,
    );
    let pos = Pos2::new(
        rect.center().x - galley.size().x / 2.0,
        rect.center().y - galley.size().y / 2.0,
    );
    ui.painter().galley(pos, galley, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_clamps() {
        let mut v = Viewer::new(64 << 20);
        v.set_zoom(100.0);
        assert_eq!(v.zoom, PageLayout::MAX_ZOOM);
        v.set_zoom(0.001);
        assert_eq!(v.zoom, PageLayout::MIN_ZOOM);
    }

    #[test]
    fn sync_pass_stops_at_either_budget() {
        // Fresh, enabled pass renders.
        let mut s = SyncPass::new(true);
        assert!(s.can_render());

        // Tile cap: the pass stops after its per-frame tile count even
        // with time to spare.
        for _ in 0..SYNC_TILES_PER_FRAME {
            s.record();
        }
        assert!(!s.can_render(), "tile budget exhausted");

        // Wall-clock cap: an expired deadline stops a pass that is still
        // under the tile cap.
        let mut s = SyncPass::new(true);
        s.deadline = Instant::now() - Duration::from_millis(1);
        assert!(!s.can_render(), "time budget exhausted");

        // A pass disabled at construction (pinch animating, no pool, or
        // too many slow tiles) never renders.
        assert!(!SyncPass::new(false).can_render());
    }

    #[test]
    fn sync_pass_is_reset_fresh_each_frame() {
        // `ui()` builds a new pass every frame, so last frame's exhaustion
        // never bleeds into this one: same constructor, same budgets.
        let s = SyncPass::new(true);
        assert_eq!(s.tiles, 0);
        assert!(s.can_render());
    }

    #[test]
    fn eraser_hits_only_nearby_strokes() {
        let s = InkStroke {
            points: vec![(Pos2::new(0.0, 0.0), 0.5), (Pos2::new(100.0, 0.0), 0.5)],
            color: Color32::BLACK,
            width: 2.0,
            anchors: Vec::new(),
            rects: Vec::new(),
        };
        assert!(stroke_hit(&s, Pos2::new(50.0, 5.0), 10.0));
        assert!(!stroke_hit(&s, Pos2::new(50.0, 40.0), 10.0));
        assert!(stroke_hit(&s, Pos2::new(104.0, 0.0), 10.0));
    }

    fn stroke(x: f32) -> InkStroke {
        InkStroke {
            points: vec![(Pos2::new(x, 0.0), 0.5)],
            color: Color32::BLACK,
            width: 2.0,
            anchors: Vec::new(),
            rects: Vec::new(),
        }
    }

    fn xs(ink: &[InkStroke]) -> Vec<f32> {
        ink.iter().map(|s| s.points[0].0.x).collect()
    }

    #[test]
    fn ink_edits_reverse_and_replay() {
        let mut ink = vec![stroke(0.0), stroke(1.0), stroke(2.0), stroke(3.0)];

        // Take the 1st and 3rd off; the reverse puts them back in place.
        let reverse = InkEdit::Remove(vec![0, 2]).apply(&mut ink).unwrap();
        assert_eq!(xs(&ink), vec![1.0, 3.0]);
        let replay = reverse.apply(&mut ink).unwrap();
        assert_eq!(xs(&ink), vec![0.0, 1.0, 2.0, 3.0]);
        replay.apply(&mut ink).unwrap();
        assert_eq!(xs(&ink), vec![1.0, 3.0]);

        // Take the top stroke off and put it back.
        let back = InkEdit::RemoveLast.apply(&mut ink).unwrap();
        assert_eq!(xs(&ink), vec![1.0]);
        back.apply(&mut ink).unwrap();
        assert_eq!(xs(&ink), vec![1.0, 3.0]);
    }

    #[test]
    fn erased_strokes_map_back_to_their_original_slots() {
        let removed = vec![(1, stroke(1.0)), (2, stroke(2.0))];
        // With slots 1 and 2 gone, current slot 1 was originally slot 3.
        assert_eq!(original_index(&removed, 0), 0);
        assert_eq!(original_index(&removed, 1), 3);
        assert_eq!(original_index(&[], 5), 5);
    }

    #[test]
    fn undo_and_redo_walk_the_history() {
        let mut v = Viewer::new(64 << 20);
        assert!(!v.can_undo() && !v.can_redo());

        v.ink.push(stroke(0.0));
        v.push_undo(InkEdit::RemoveLast);
        v.ink.push(stroke(1.0));
        v.push_undo(InkEdit::RemoveLast);
        assert!(v.can_undo() && !v.can_redo());

        v.undo_ink();
        assert_eq!(xs(&v.ink), vec![0.0]);
        assert!(v.can_redo());
        v.redo_ink();
        assert_eq!(xs(&v.ink), vec![0.0, 1.0]);

        // Clearing is one undoable step, and new ink ends the redo chain.
        v.clear_ink();
        assert!(v.ink.is_empty());
        v.undo_ink();
        assert_eq!(xs(&v.ink), vec![0.0, 1.0]);
        v.undo_ink();
        assert_eq!(xs(&v.ink), vec![0.0]);
        assert!(v.can_redo());
        v.ink.push(stroke(9.0));
        v.push_undo(InkEdit::RemoveLast);
        assert!(!v.can_redo());
    }

    #[test]
    fn shape_points_snap_to_anchors_only_in_connect_mode() {
        let mut v = Viewer::new(64 << 20);
        let mut square = stroke(0.0);
        square.anchors = vec![Pos2::new(100.0, 100.0)];
        v.ink.push(square);
        v.style.tool = Tool::Line;

        // Off by default: the point stays where it is.
        let near = Pos2::new(110.0, 104.0);
        assert_eq!(v.snapped(near), (near, false));

        // On: close enough jumps onto the dot, far away does not.
        v.style.snap = true;
        assert_eq!(v.snapped(near), (Pos2::new(100.0, 100.0), true));
        let far = Pos2::new(160.0, 100.0);
        assert_eq!(v.snapped(far), (far, false));

        // Freehand tools never snap, and the reach shrinks as you zoom in.
        v.style.tool = Tool::Pen;
        assert_eq!(v.snapped(near), (near, false));
        v.style.tool = Tool::Line;
        v.zoom_display = 4.0;
        assert_eq!(v.snapped(near), (near, false));
    }

    #[test]
    fn erase_gesture_is_a_single_undo_step() {
        let mut v = Viewer::new(64 << 20);
        for x in [0.0, 50.0, 100.0] {
            v.ink.push(stroke(x));
            v.push_undo(InkEdit::RemoveLast);
        }
        v.erase_strokes_at(Pos2::new(0.0, 0.0), 5.0);
        v.erase_strokes_at(Pos2::new(100.0, 0.0), 5.0);
        v.end_stroke();
        assert_eq!(xs(&v.ink), vec![50.0]);

        v.undo_ink();
        assert_eq!(xs(&v.ink), vec![0.0, 50.0, 100.0]);
        v.redo_ink();
        assert_eq!(xs(&v.ink), vec![50.0]);
    }

    #[test]
    fn target_tiles_map_to_the_coarse_preview_tiles() {
        let target = tile::PageTileGrid::new(0, 1000.0, 1000.0, 1.5);
        let preview = tile::PageTileGrid::new(0, 1000.0, 1000.0, 0.25);
        let key = TileKey {
            page: 0,
            tx: 1,
            ty: 1,
            scale_step: target.scale_step,
        };
        assert_eq!(
            lower_scale_tiles(&key, &target, &preview),
            vec![TileKey {
                page: 0,
                tx: 0,
                ty: 0,
                scale_step: preview.scale_step,
            }]
        );
    }

    #[test]
    fn prefetch_favors_scroll_direction_and_covers_both_sides_when_idle() {
        assert_eq!(prefetch_extents(100.0, 1.0), (25.0, 100.0));
        assert_eq!(prefetch_extents(100.0, -1.0), (100.0, 25.0));
        assert_eq!(prefetch_extents(100.0, 0.0), (50.0, 50.0));
    }

    #[test]
    fn whole_page_prefetch_orders_neighbors_by_direction() {
        // Forward travel: next page first, previous second.
        assert_eq!(neighbor_pages(4, 10, true), [5, 3]);
        assert_eq!(neighbor_pages(4, 10, false), [3, 5]);
        // Idle (no direction) reads as forward: next page first.
        assert_eq!(neighbor_pages(0, 10, true), [1, 0]);
        // Clamped at the document edges: no wrap-around, and at the
        // first page the only sensible neighbour is the page ahead.
        assert_eq!(neighbor_pages(0, 10, false), [0, 1]);
        assert_eq!(neighbor_pages(9, 10, true), [9, 8]);
        assert_eq!(neighbor_pages(0, 1, true), [0, 0]);
    }

    #[test]
    fn strokes_stay_attached_to_the_page_when_scrolling() {
        let mut v = Viewer::new(64 << 20);
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 600.0));
        let a = v.screen_to_doc(Pos2::new(100.0, 100.0), canvas);
        v.scroll_top = 50.0;
        let b = v.screen_to_doc(Pos2::new(100.0, 100.0), canvas);
        assert!((b.1 - a.1 - 50.0).abs() < 0.01);
        let back = v.doc_to_screen(b.0, b.1, canvas);
        assert!((back.x - 100.0).abs() < 0.01 && (back.y - 100.0).abs() < 0.01);
    }

    #[test]
    fn page_hit_test_excludes_gray_canvas_margin() {
        let mut v = Viewer::new(64 << 20);
        v.layout = PageLayout::from_infos(
            &[crate::core::document::PageInfo {
                width_pt: 200.0,
                height_pt: 300.0,
                rotation: 0,
            }],
            1.0,
            Default::default(),
            24.0,
            12.0,
        );
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(400.0, 500.0));

        assert!(v.point_on_page(Pos2::new(200.0, 100.0), canvas));
        assert!(!v.point_on_page(Pos2::new(99.0, 100.0), canvas));
    }

    #[test]
    fn scroll_clamps_top() {
        let mut v = Viewer::new(64 << 20);
        v.scroll_by(Vec2::new(0.0, 300.0)); // drag down = negative scroll
        v.scroll_by(Vec2::new(0.0, -300.0));
        assert!(v.scroll_top >= -0.001, "{}", v.scroll_top);
    }

    #[test]
    fn char_boxes_merge_into_text_rows() {
        // Page 300pt tall, page_top 12: PDF y-up boxes at bottom=192,
        // top=204 land at document y 108..120 (y flipped). "abc" on one
        // line merges into one bar; the line below stays its own row.
        let boxes = [
            (60.0, 192.0, 70.0, 204.0), // a
            (70.0, 192.0, 80.0, 204.0), // b
            (81.0, 192.0, 92.0, 204.0), // c
            (60.0, 160.0, 90.0, 172.0), // next line down
        ];
        let rows = text_rows_from_char_boxes(&boxes, 12.0, 300.0);
        assert_eq!(rows.len(), 2, "{rows:?}");
        // Row 1: one merged bar over "abc", y flipped into document space.
        assert!((rows[0].left() - 60.0).abs() < f32::EPSILON);
        assert!((rows[0].right() - 92.0).abs() < f32::EPSILON);
        assert!((rows[0].center().y - 114.0).abs() < 1.0, "{rows:?}");
        // Row 2 below row 1 in document space (y-down).
        assert!(rows[1].center().y > rows[0].center().y);
    }

    #[test]
    fn distant_boxes_stay_separate_rows() {
        // A wide gap on the same line is two columns, not one row.
        let boxes = [(10.0, 690.0, 60.0, 710.0), (500.0, 690.0, 550.0, 710.0)];
        let rows = text_rows_from_char_boxes(&boxes, 0.0, 800.0);
        assert_eq!(rows.len(), 2, "{rows:?}");
    }

    #[test]
    fn snap_band_picks_rows_it_crosses() {
        let mut rows = HashMap::new();
        rows.insert(
            0_usize,
            vec![
                Rect::from_min_max(Pos2::new(10.0, 100.0), Pos2::new(200.0, 114.0)),
                Rect::from_min_max(Pos2::new(10.0, 150.0), Pos2::new(200.0, 164.0)),
            ],
        );
        let drag = SnapDrag {
            pages: vec![0],
            // A vertical sweep crossing only the first row.
            band: Rect::from_min_max(Pos2::new(50.0, 105.0), Pos2::new(60.0, 120.0)),
        };
        let mut rects = drag.band_rects(&rows);
        assert_eq!(rects.len(), 1);
        let r = rects.remove(0);
        assert!((r.top() - 100.0).abs() < f32::EPSILON);
        assert!((r.bottom() - 114.0).abs() < f32::EPSILON);
    }

    #[test]
    fn eraser_takes_snap_bars() {
        let bar = InkStroke {
            points: Vec::new(),
            color: Color32::BLACK,
            width: 16.0,
            anchors: Vec::new(),
            rects: vec![Rect::from_min_max(
                Pos2::new(10.0, 100.0),
                Pos2::new(200.0, 114.0),
            )],
        };
        // Inside the bar: hit.
        assert!(stroke_hit(&bar, Pos2::new(100.0, 107.0), 5.0));
        // Just outside it: miss.
        assert!(!stroke_hit(&bar, Pos2::new(100.0, 130.0), 5.0));
        // Near the edge, within the radius: hit.
        assert!(stroke_hit(&bar, Pos2::new(100.0, 120.0), 8.0));
    }
}
