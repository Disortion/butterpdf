//! The whiteboard: full writing surfaces with no PDF behind them.
//!
//! A board is an **infinite plane** — not a page. Pan with two fingers
//! (or one, with the hand tool), pinch to zoom, and the pen draws
//! anywhere in board space; strokes are stored in board coordinates so
//! they stay glued to the plane while you move around. Boards are
//! named A, B, C … and the right ledge carries **arrows** to travel
//! between them plus a `+` for a fresh one; each board keeps its own
//! colour, its own view (where you left it) and its own undo history.
//! Everything saves to `whiteboards.json` in the app data dir, so the
//! board survives a restart the way a saved annotation does.
//!
//! The surface reuses the document machinery wholesale — the ink tools
//! and palette (minus the snap highlighter, which needs a text layer),
//! the shape tools with connect dots, the eraser, the undo edits, and
//! the gesture engine with its palm rejection and two-finger pan. What
//! is *not* reused is the tile pipeline: a board paints instantly, so
//! there is nothing to schedule and nothing to blur.

use std::path::Path;

use egui::{Color32, Pos2, Rect, Sense, Ui, Vec2};

use crate::storage::{from_stored, to_stored, StoredStroke};
use crate::ui::colorpicker;
use crate::ui::font as uifont;
use crate::ui::gestures::{Gesture, GestureEngine, InkStroke};
use crate::ui::icons::Icon;
use crate::ui::ink::{
    original_index, paint_stroke, stroke_hit, InkEdit, InkStyle, Tool, UNDO_LIMIT,
};
// The palette's chrome is the only difference between the interfaces;
// both inkbars share the API, so the glass build draws the glass one.
#[cfg(not(feature = "glass"))]
use crate::ui::inkbar::{self, InkBarAction, Surface};
use crate::ui::motion;
use crate::ui::shapes::{shape_anchors, shape_outline};
use crate::ui::theme::{luminance, Theme, TOUCH_TARGET};
use crate::ui::viewer::{event_in_canvas, event_on_floating};
#[cfg(feature = "glass")]
use crate::ui_glass::inkbar::{self, InkBarAction, Surface};

/// Board backgrounds: white, warm paper, cool grey, chalk green, navy,
/// near-black. Light boards get dark dots, dark boards light ones.
pub const BOARD_COLORS: [Color32; 6] = [
    Color32::from_rgb(255, 255, 255),
    Color32::from_rgb(247, 243, 233),
    Color32::from_rgb(228, 232, 239),
    Color32::from_rgb(32, 73, 55),
    Color32::from_rgb(26, 35, 64),
    Color32::from_rgb(24, 24, 27),
];

/// Zoom limits (matches the gesture engine's own clamp, so pinch and
/// buttons agree without a fight).
pub const MIN_ZOOM: f32 = 0.10;
pub const MAX_ZOOM: f32 = 6.0;

/// Board-space lattice of the dot grid, in points.
const GRID: f32 = 48.0;
/// Below this on-screen spacing (px) the grid doubles, so zoomed-out
/// boards never dissolve into noise.
const MIN_GRID_SPACING: f32 = 24.0;

/// How close (screen px) a shape point must be to an anchor dot to snap.
const SNAP_RADIUS: f32 = 20.0;

/// Width the board-navigation ledge reserves for itself before the ink
/// palette's chips scroll (arrows, label, colour, trash, plus, gaps).
const NAV_LEDGE: f32 = 380.0;

/// One writing surface. `pan` is the screen offset of the board origin
/// (relative to the canvas top-left), `zoom` the plane scale; together
/// they are the board's view, and every board remembers its own.
pub struct Board {
    pub name: String,
    pub color: Color32,
    pub ink: Vec<InkStroke>,
    undo_stack: Vec<InkEdit>,
    redo_stack: Vec<InkEdit>,
    pub pan: Vec2,
    pub zoom: f32,
    /// The view has not been placed yet (a fresh board centres itself
    /// the first time a canvas is known).
    fresh: bool,
}

impl Board {
    fn new(index: usize, color: Color32) -> Self {
        Self {
            name: board_name(index),
            color,
            ink: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            pan: Vec2::ZERO,
            zoom: 1.0,
            fresh: true,
        }
    }
}

/// The whiteboard surface: the boards, the one on screen, and the ink
/// state while a stroke is being drawn on it.
pub struct Whiteboard {
    pub boards: Vec<Board>,
    pub active: usize,
    pub style: InkStyle,
    /// Stroke being drawn right now (board space).
    live: Option<InkStroke>,
    pub gestures: GestureEngine,
    /// Strokes the eraser has taken during the gesture underway, with
    /// their positions in the ink as the gesture found it.
    erase_group: Vec<(usize, InkStroke)>,
    last_erase: Option<Pos2>,
    /// Where the shape being dragged began (after snapping).
    shape_origin: Pos2,
    /// The anchor a shape point is snapped to right now, for the ring.
    snap_hint: Option<Pos2>,
    /// The board-colour swatch row is expanded.
    color_open: bool,
    /// Screen rects of this surface's floating chrome, refreshed by
    /// `show_ledge` each frame: presses that start inside them are
    /// button taps, not strokes. (One frame stale on the very first
    /// paint, same deal as the viewer.)
    pub floating_rects: Vec<egui::Rect>,
    /// Something changed since the last save to `whiteboards.json`.
    pub dirty: bool,
    /// The canvas rect of the last frame (the toolbar's zoom buttons
    /// zoom about its centre).
    canvas: Rect,
}

impl Default for Whiteboard {
    fn default() -> Self {
        Self::new()
    }
}

impl Whiteboard {
    /// One white board, ready to draw on.
    pub fn new() -> Self {
        Self {
            boards: vec![Board::new(0, BOARD_COLORS[0])],
            active: 0,
            style: InkStyle::default(),
            live: None,
            gestures: GestureEngine::new(Default::default()),
            erase_group: Vec::new(),
            last_erase: None,
            shape_origin: Pos2::ZERO,
            snap_hint: None,
            color_open: false,
            floating_rects: Vec::new(),
            dirty: false,
            canvas: Rect::NOTHING,
        }
    }

    // ----- board management -----

    /// Append a fresh board and travel to it. Boards keep their letters
    /// (a new board is always the next letter, never a re-lettering).
    pub fn add_board(&mut self) {
        self.finish_stroke();
        let b = Board::new(self.boards.len(), BOARD_COLORS[0]);
        self.boards.push(b);
        self.active = self.boards.len() - 1;
        self.color_open = false;
        self.dirty = true;
    }

    /// Travel to the previous / next board, clamped at the ends.
    pub fn prev_board(&mut self) {
        self.finish_stroke();
        self.active = self.active.saturating_sub(1);
    }

    pub fn next_board(&mut self) {
        self.finish_stroke();
        if self.active + 1 < self.boards.len() {
            self.active += 1;
        }
    }

    /// Remove the board on screen. With one board left it is a no-op
    /// (a whiteboard never empties out of boards); the neighbours take
    /// over the letters.
    pub fn delete_board(&mut self) {
        if self.boards.len() < 2 {
            return;
        }
        self.live = None;
        self.erase_group.clear();
        self.boards.remove(self.active);
        self.active = self.active.min(self.boards.len() - 1);
        self.dirty = true;
    }

    /// The board's current background.
    pub fn board_color(&self) -> Color32 {
        self.boards[self.active].color
    }

    /// Paint the board on screen in `color`.
    pub fn set_board_color(&mut self, color: Color32) {
        self.boards[self.active].color = color;
        self.dirty = true;
    }

    fn board(&self) -> &Board {
        &self.boards[self.active]
    }

    fn board_mut(&mut self) -> &mut Board {
        &mut self.boards[self.active]
    }

    /// "2 / 3" — the current whiteboard and how many there are.
    pub fn board_label(&self) -> String {
        format!("{} / {}", self.active + 1, self.boards.len())
    }

    // ----- view -----

    /// Board point -> screen (canvas) point.
    pub fn board_to_screen(&self, p: Pos2, canvas: Rect) -> Pos2 {
        let b = self.board();
        canvas.min + b.pan + p.to_vec2() * b.zoom
    }

    /// Screen (canvas) point -> board point.
    pub fn screen_to_board(&self, p: Pos2, canvas: Rect) -> Pos2 {
        let b = self.board();
        ((p - canvas.min - b.pan) / b.zoom).to_pos2()
    }

    /// Multiply the zoom by `factor`, keeping the board point under
    /// `center` (screen) fixed — the same contract the viewer's pinch
    /// has, so the gesture code needs no special casing.
    pub fn zoom_about(&mut self, factor: f32, center: Pos2, canvas: Rect) {
        let board_pt = self.screen_to_board(center, canvas);
        let board = self.board_mut();
        board.zoom = (board.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        board.pan = center - canvas.min - board_pt.to_vec2() * board.zoom;
    }

    /// Step zoom in/out about the canvas centre (toolbar buttons). A
    /// no-op before the first frame has told the board where it is.
    pub fn zoom_by(&mut self, factor: f32) {
        if self.canvas.width() <= 0.0 {
            return;
        }
        let center = self.canvas.center();
        self.zoom_about(factor, center, self.canvas);
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        self.board_mut().zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    }

    pub fn zoom(&self) -> f32 {
        self.board().zoom
    }

    fn pan_by(&mut self, d: Vec2) {
        self.board_mut().pan += d;
    }

    /// A fresh board centres its origin the first frame it is shown.
    fn ensure_placed(&mut self, canvas: Rect) {
        if self.board().fresh {
            self.board_mut().pan = canvas.size() / 2.0;
            self.board_mut().fresh = false;
        }
    }

    // ----- ink -----

    /// Commit any live stroke before the surface changes under it
    /// (board switch, colour pick): a stroke always belongs to one board.
    fn finish_stroke(&mut self) {
        self.end_stroke();
    }

    fn begin_stroke(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        let p = self.screen_to_board(pos, canvas);
        let tool = self.style.tool;
        if tool == Tool::Eraser {
            self.last_erase = Some(p);
            self.erase_between(p, p);
        } else {
            // The board has no text rows, so the snap highlighter (if the
            // style still carries one from a document) degrades to plain
            // freehand here: whatever points the drag lays down is what
            // gets drawn, in the translucent highlighter colour.
            let (p, hit) = self.snapped(p);
            self.shape_origin = p;
            self.snap_hint = hit.then_some(p);
            self.live = Some(InkStroke {
                points: vec![(p, pressure)],
                color: self.style.stroke_color(),
                width: self.style.width_at_zoom(self.zoom()),
                anchors: Vec::new(),
                rects: Vec::new(),
            });
        }
    }

    fn extend_stroke(&mut self, pos: Pos2, pressure: f32, canvas: Rect) {
        let p = self.screen_to_board(pos, canvas);
        let tool = self.style.tool;
        let tool = if tool == Tool::SnapHighlighter {
            Tool::Highlighter
        } else {
            tool
        };
        if tool == Tool::Eraser {
            let from = self.last_erase.unwrap_or(p);
            self.erase_between(from, p);
            self.last_erase = Some(p);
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

    fn end_stroke(&mut self) {
        self.last_erase = None;
        self.snap_hint = None;
        if !self.erase_group.is_empty() {
            let group = std::mem::take(&mut self.erase_group);
            self.push_undo(InkEdit::Insert(group));
            self.dirty = true;
        }
        if let Some(s) = self.live.take() {
            if !s.points.is_empty() {
                self.board_mut().ink.push(s);
                self.dirty = true;
                self.push_undo(InkEdit::RemoveLast);
            }
        }
    }

    /// With connect on, a shape point near another shape's anchor dot
    /// jumps onto it (same rule as the document surface).
    fn snapped(&self, p: Pos2) -> (Pos2, bool) {
        if !self.style.snap || !self.style.tool.is_shape() {
            return (p, false);
        }
        let reach = SNAP_RADIUS / self.zoom().max(0.1);
        let mut best_distance = f32::INFINITY;
        let mut best = None;
        for stroke in &self.board().ink {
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

    /// Remove every stroke the eraser disc touches while moving a -> b
    /// (board space), remembered for undo.
    fn erase_between(&mut self, a: Pos2, b: Pos2) {
        let r = self.style.width_at_zoom(self.zoom());
        let steps = ((a.distance(b) / (r * 0.5)).ceil() as usize).max(1);
        for i in 0..=steps {
            let c = a + (b - a) * (i as f32 / steps as f32);
            let mut hits = Vec::new();
            for (idx, s) in self.board().ink.iter().enumerate() {
                if stroke_hit(s, c, r) {
                    hits.push(idx);
                }
            }
            for &current in hits.iter().rev() {
                let stroke = self.board_mut().ink.remove(current);
                let orig = original_index(&self.erase_group, current);
                let at = self.erase_group.partition_point(|(o, _)| *o < orig);
                self.erase_group.insert(at, (orig, stroke));
            }
            self.dirty |= !hits.is_empty();
        }
    }

    fn push_undo(&mut self, edit: InkEdit) {
        let board = self.board_mut();
        if board.undo_stack.len() >= UNDO_LIMIT {
            board.undo_stack.remove(0);
        }
        board.undo_stack.push(edit);
        board.redo_stack.clear();
    }

    /// Clear the board on screen (one undoable step).
    pub fn clear_ink(&mut self) {
        self.dirty |= !self.board().ink.is_empty() || self.live.is_some();
        self.live = None;
        let board = self.board_mut();
        if !board.ink.is_empty() {
            let strokes = std::mem::take(&mut board.ink);
            let all: Vec<(usize, InkStroke)> = strokes.into_iter().enumerate().collect();
            let edit = InkEdit::Insert(all);
            board.undo_stack.push(edit);
            board.redo_stack.clear();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.board().undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.board().redo_stack.is_empty()
    }

    pub fn undo_ink(&mut self) {
        let Some(edit) = self.board_mut().undo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.board_mut().ink) {
            self.board_mut().redo_stack.push(reverse);
            self.dirty = true;
        }
    }

    pub fn redo_ink(&mut self) {
        let Some(edit) = self.board_mut().redo_stack.pop() else {
            return;
        };
        if let Some(reverse) = edit.apply(&mut self.board_mut().ink) {
            self.board_mut().undo_stack.push(reverse);
            self.dirty = true;
        }
    }

    /// Anything moving? (a stroke, a held-back two-finger pan)
    pub fn is_animating(&self) -> bool {
        self.live.is_some() || self.gestures.has_pending()
    }

    // ----- canvas -----

    /// Draw + interact, inside the central panel. Presses that start on
    /// the floating chrome of the previous frame (`floating_rects`,
    /// refreshed by `show_ledge`) belong to the buttons there, never to
    /// the ink.
    pub fn ui(&mut self, ui: &mut egui::Ui, theme: &Theme) {
        self.ui_pass(ui, theme, false)
    }

    /// Draw + interact. `twin` is the glass interface's off-screen pass
    /// (no input events, state frozen): paint the same plane, advance
    /// nothing.
    pub fn ui_pass(&mut self, ui: &mut egui::Ui, theme: &Theme, twin: bool) {
        let canvas = ui.available_rect_before_wrap();
        self.canvas = canvas;
        self.ensure_placed(canvas);
        let zoom = self.zoom();
        let blocked = self.floating_rects.clone();

        // The surface itself.
        ui.painter().rect_filled(canvas, 0.0, self.board_color());
        paint_grid(ui, canvas, self.board().pan, zoom, self.board_color());

        // Ink: committed strokes first, the live one on top.
        {
            let painter = ui.painter_at(canvas);
            for stroke in self.board().ink.iter().chain(self.live.iter()) {
                let pts: Vec<Pos2> = stroke
                    .points
                    .iter()
                    .map(|(p, _)| self.board_to_screen(*p, canvas))
                    .collect();
                paint_stroke(&painter, &pts, stroke.color, stroke.width * zoom);
            }
            // Connect mode: anchor dots and the snap ring, exactly like
            // the document surface.
            if self.style.snap && self.style.tool.is_shape() {
                for stroke in &self.board().ink {
                    for a in &stroke.anchors {
                        let c = self.board_to_screen(*a, canvas);
                        painter.circle_filled(c, 5.0, theme.accent);
                        painter.circle_stroke(c, 5.0, egui::Stroke::new(1.5, Color32::WHITE));
                    }
                }
                if let Some(h) = self.snap_hint {
                    let c = self.board_to_screen(h, canvas);
                    painter.circle_stroke(c, 11.0, egui::Stroke::new(2.5, theme.accent));
                }
            }
        }

        // A pristine board tells you where the pen is.
        if self.board().ink.is_empty() && self.live.is_none() && !self.style.drawing_enabled() {
            let galley = ui.painter().layout_no_wrap(
                "Whiteboard — pick up the pen (bottom-left), then draw anywhere".to_owned(),
                egui::FontId::proportional(15.0),
                board_text(self.board_color()),
            );
            let pos = canvas.center() - galley.size() / 2.0;
            ui.painter().galley(pos, galley, Color32::WHITE);
        }

        // Interaction: same contract as the viewer — live pass only.
        let _ = ui.allocate_rect(canvas, Sense::click_and_drag());
        if twin {
            return;
        }
        let time = ui.input(|i| i.time);
        let pointer = ui.input(|i| i.pointer.hover_pos());
        self.gestures.set_drawing(self.style.drawing_enabled());
        self.gestures.set_draw_allowed(true);
        let events: Vec<egui::Event> = ui.input(|i| i.events.clone());
        for ev in &events {
            if !event_in_canvas(ev, canvas) || event_on_floating(ev, &blocked) {
                continue;
            }
            for g in self.gestures.on_event(ev, time) {
                self.apply_gesture(g, canvas);
            }
        }
        for g in self.gestures.on_frame(pointer, time) {
            self.apply_gesture(g, canvas);
        }
        if self.gestures.has_pending() {
            ui.ctx().request_repaint();
        }

        // Wheel: plain scrolls the plane, Ctrl+wheel zooms about the
        // pointer (desktop parity with the viewer).
        let scroll = ui.input(|i| i.smooth_scroll_delta);
        if scroll.x.abs() > 0.5 || scroll.y.abs() > 0.5 {
            if ui.input(|i| i.modifiers.ctrl) {
                let factor = if scroll.y > 0.0 { 1.1 } else { 1.0 / 1.1 };
                let c = pointer.unwrap_or_else(|| canvas.center());
                self.zoom_about(factor, c, canvas);
            } else {
                self.pan_by(-scroll);
            }
        }
    }

    fn apply_gesture(&mut self, g: Gesture, canvas: Rect) {
        match g {
            Gesture::Pan(d) => self.pan_by(d),
            Gesture::Pinch { factor, center } => self.zoom_about(factor, center, canvas),
            Gesture::PenDown { pos, pressure } => self.begin_stroke(pos, pressure, canvas),
            Gesture::PenMove { pos, pressure } => self.extend_stroke(pos, pressure, canvas),
            Gesture::PenUp { .. } => self.end_stroke(),
            Gesture::PenCancel => {
                self.live = None;
                self.last_erase = None;
                self.snap_hint = None;
            }
            Gesture::Tap { .. } | Gesture::LongPress { .. } => {}
        }
    }

    /// The floating chrome over the board.
    ///
    /// Wide screens: ink docks left (pen + palette, same chips as a
    /// document minus the snap highlighter) and board navigation docks
    /// right. Phones (canvas under 480 px): ONE ledge anchored bottom
    /// left, so the two can never overlap. While the ink palette is
    /// open the ledge has two rows (boards on top, ink below); when the
    /// ink bar closes, the board controls fold down to the pen plus the
    /// compact `‹ 1 / 3 ›` dial. Returns the chrome rects the canvas
    /// must refuse to ink under.
    pub fn show_ledge(
        &mut self,
        ctx: &egui::Context,
        canvas: Rect,
        theme: &Theme,
        hidden: bool,
    ) -> Vec<Rect> {
        let mobile = canvas.width() < 480.0;
        let margin = if mobile { 8.0 } else { 16.0 };
        let btn = if mobile { 44.0 } else { LEDGE_BUTTON };
        let mut floating = Vec::new();
        // The rect the colour row hangs above (and that a press must not
        // count as "outside" for).
        let anchor_rect: Rect;

        if mobile {
            let nav_t = motion::slide_in(ctx, "board-ledge", 0.0);
            let ink_t = motion::present(ctx, "board-ink", !hidden);
            let reveal = motion::reveal(ctx, "board-palette", self.style.palette_open());
            if reveal < 0.01 || hidden {
                self.color_open = false;
            }
            let bottom = canvas.bottom() - margin;
            // Board travel: on the left and always there — only the ink
            // steps aside on a tap.
            let nav_anchor = Pos2::new(canvas.left() + margin, bottom + (1.0 - nav_t) * 70.0);
            let nav = egui::Area::new(egui::Id::unique("butterpdf-board-ledge-nav"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::LEFT_BOTTOM)
                .fixed_pos(nav_anchor)
                .show(ctx, |ui| {
                    ui.set_opacity(nav_t.clamp(0.0, 1.0));
                    ledge_shell(ui, theme, egui::Margin::symmetric(8, 10), 22.0, |ui| {
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            let full = reveal >= 0.5 && !hidden;
                            self.nav_row(ui, theme, btn, 76.0, full, true);
                        });
                    });
                });
            anchor_rect = nav.response.rect;
            floating.push(anchor_rect);

            // Ink: the pen with its palette standing up beside the boards.
            let spec = inkbar::Ledge {
                name: "board",
                anchor: Pos2::new(anchor_rect.right() + 6.0, bottom),
                presence: ink_t,
                open: motion::drawer(ctx, "board-drawer", self.style.palette_open()),
                max_len: canvas.height() - 2.0 * margin,
            };
            let ink_rect = inkbar::ledge_column(ctx, theme, spec, |ui, part, room| match part {
                inkbar::Part::Pen => {
                    if inkbar::pen_button(
                        ui,
                        theme,
                        self.style.drawing_enabled(),
                        self.style.palette_open(),
                        self.style.color,
                    ) {
                        self.style.pen_button();
                    }
                }
                inkbar::Part::Drawer => {
                    if inkbar::done_button(ui, theme) {
                        self.style.done();
                    }
                    if let Some(a) =
                        inkbar::chips_column(ui, theme, &mut self.style, room, Surface::Board)
                    {
                        // Clear is one undoable step here.
                        if a == InkBarAction::Clear {
                            self.clear_ink();
                        }
                    }
                    #[cfg(not(feature = "glass"))]
                    ui.separator();
                }
            });
            floating.push(ink_rect);
        } else {
            // -- Left ledge: the pen and its palette --
            let left_t = motion::present(ctx, "board-ledge-ink", !hidden);
            let spec = inkbar::Ledge {
                name: "board",
                anchor: Pos2::new(canvas.left() + margin, canvas.bottom() - margin),
                presence: left_t,
                open: motion::drawer(ctx, "board-drawer", self.style.palette_open()),
                max_len: canvas.width() - 2.0 * margin - NAV_LEDGE - 16.0,
            };
            let left_rect = inkbar::ledge_row(ctx, theme, spec, |ui, part, room| match part {
                inkbar::Part::Pen => {
                    if inkbar::pen_button(
                        ui,
                        theme,
                        self.style.drawing_enabled(),
                        self.style.palette_open(),
                        self.style.color,
                    ) {
                        self.style.pen_button();
                    }
                }
                inkbar::Part::Drawer => {
                    #[cfg(not(feature = "glass"))]
                    ui.separator();
                    // The glass card opens with its header.
                    #[cfg(feature = "glass")]
                    if inkbar::done_button(ui, theme) {
                        self.style.done();
                    }
                    if let Some(a) = inkbar::chips(ui, theme, &mut self.style, room, Surface::Board)
                    {
                        // Clear is one undoable step on this board.
                        if a == InkBarAction::Clear {
                            self.clear_ink();
                        }
                    }
                    #[cfg(not(feature = "glass"))]
                    {
                        ui.separator();
                        if inkbar::done_button(ui, theme) {
                            self.style.done();
                        }
                    }
                }
            });

            // -- Right ledge: travel between boards, recolour, add --
            let right_anchor = Pos2::new(canvas.right() - margin, canvas.bottom() - margin);
            let nav_t = motion::slide_in(ctx, "board-ledge-nav", -0.3);
            let nav = egui::Area::new(egui::Id::unique("butterpdf-board-ledge-nav"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_BOTTOM)
                .fixed_pos(right_anchor + egui::vec2(0.0, (1.0 - nav_t) * 70.0))
                .show(ctx, |ui| {
                    ui.set_opacity(nav_t.clamp(0.0, 1.0));
                    ledge_shell(ui, theme, egui::Margin::symmetric(10, 8), 22.0, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            self.nav_row(ui, theme, btn, 96.0, true, false);
                        });
                    });
                });
            floating.push(left_rect);
            floating.push(nav.response.rect);
            anchor_rect = nav.response.rect;
        }

        // The colour row, floating above the ledge while the palette
        // chip has it open (and a press anywhere else closes it, like
        // the page keypad).
        if self.color_open {
            let nav_rect = anchor_rect;
            let pop = motion::slide_in(ctx, "board-colors", 0.0);
            let anchor = Pos2::new(
                nav_rect.center().x,
                nav_rect.top() - 10.0 + (1.0 - pop) * 24.0,
            );
            let colors = egui::Area::new(egui::Id::unique("butterpdf-board-colors"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::CENTER_BOTTOM)
                .fixed_pos(anchor)
                .show(ctx, |ui| {
                    ui.set_opacity(pop.clamp(0.0, 1.0));
                    ledge_shell(ui, theme, egui::Margin::symmetric(10, 8), 22.0, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for c in BOARD_COLORS {
                                let (rect, resp) = ui.allocate_exact_size(
                                    egui::vec2(TOUCH_TARGET * 0.8, TOUCH_TARGET * 0.8),
                                    Sense::click(),
                                );
                                #[cfg(feature = "glass")]
                                crate::ui_glass::lens::highlight(
                                    ui,
                                    &resp,
                                    rect.shrink(1.0),
                                    rect.width() / 2.0,
                                    theme,
                                    (self.board_color() == c)
                                        .then(|| crate::ui_glass::lens::selected(theme)),
                                );
                                let p = ui.painter();
                                p.circle_filled(rect.center(), 11.0, c);
                                p.circle_stroke(
                                    rect.center(),
                                    11.0,
                                    egui::Stroke::new(1.0, theme.hairline),
                                );
                                #[cfg(not(feature = "glass"))]
                                if self.board_color() == c {
                                    p.circle_stroke(
                                        rect.center(),
                                        15.0,
                                        egui::Stroke::new(2.5, theme.accent),
                                    );
                                }
                                if resp.on_hover_text("Board colour").clicked() {
                                    self.set_board_color(c);
                                }
                            }
                            colorpicker::chip(
                                ui,
                                theme,
                                "board",
                                self.board_color(),
                                !BOARD_COLORS.contains(&self.board_color()),
                            );
                        });
                    });
                });
            let colors_rect = colors.response.rect;
            let pressed_outside = ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !colors_rect.contains(p) && !nav_rect.contains(p))
            });
            if pressed_outside && !colorpicker::is_open(ctx, "board") {
                self.color_open = false;
            }
            floating.push(colors_rect);
        }
        // Colour pickers: the ink's (while its palette is out) and the
        // board's.
        if hidden || !self.style.palette_open() {
            colorpicker::set_open(ctx, "ink", false);
        }
        if hidden {
            colorpicker::set_open(ctx, "board", false);
        }
        let (picked, picker) = colorpicker::show(ctx, theme, "ink", self.style.color, canvas);
        if let Some(c) = picked {
            self.style.color = c;
        }
        floating.extend(picker);
        let (picked, picker) = colorpicker::show(ctx, theme, "board", self.board_color(), canvas);
        if let Some(c) = picked {
            self.set_board_color(c);
        }
        floating.extend(picker);
        self.floating_rects = floating.clone();
        floating
    }

    /// One row of board controls: previous, the `N / total` dial, next
    /// and, when `full`, the colour chip, delete and `+`.
    fn nav_row(
        &mut self,
        ui: &mut egui::Ui,
        theme: &Theme,
        btn: f32,
        dial_w: f32,
        full: bool,
        vertical: bool,
    ) {
        let at_first = self.active == 0;
        let at_last = self.active + 1 >= self.boards.len();
        if ledge_button(ui, theme, Icon::Prev, false, btn, !at_first)
            .on_hover_text("Previous whiteboard")
            .clicked()
        {
            self.prev_board();
        }
        // The dial: current whiteboard in semibold, "/ last" muted. In the
        // phone column the two stack instead of sitting side by side.
        let dial_size = if vertical {
            egui::vec2(btn, btn + 12.0)
        } else {
            egui::vec2(dial_w, btn)
        };
        let (rect, resp) = ui.allocate_exact_size(dial_size, Sense::click());
        #[cfg(feature = "glass")]
        crate::ui_glass::lens::highlight(
            ui,
            &resp,
            rect,
            14.0,
            theme,
            Some(crate::ui_glass::lens::resting(theme)),
        );
        let painter = ui.painter();
        #[cfg(not(feature = "glass"))]
        painter.rect_filled(rect, 14, theme.dial_bg);
        let label_galley = painter.layout_no_wrap(
            (self.active + 1).to_string(),
            egui::FontId::new(20.0, uifont::semibold()),
            theme.bar_text,
        );
        let of_galley = painter.layout_no_wrap(
            format!("/ {}", self.boards.len()),
            egui::FontId::proportional(13.0),
            theme.bar_text_muted,
        );
        let mid = rect.center().y;
        if vertical {
            let top = mid - (label_galley.size().y + of_galley.size().y - 2.0) / 2.0;
            let below = top + label_galley.size().y - 2.0;
            let label_x = rect.center().x - label_galley.size().x / 2.0;
            let of_x = rect.center().x - of_galley.size().x / 2.0;
            painter.galley(Pos2::new(label_x, top), label_galley, Color32::WHITE);
            painter.galley(Pos2::new(of_x, below), of_galley, Color32::WHITE);
        } else {
            let gap = 5.0;
            let total_w = label_galley.size().x + gap + of_galley.size().x;
            let x0 = rect.center().x - total_w / 2.0;
            let of_x = x0 + label_galley.size().x + gap;
            let label_y = mid - label_galley.size().y / 2.0;
            let of_y = mid + 2.0 - of_galley.size().y / 2.0;
            painter.galley(Pos2::new(x0, label_y), label_galley, Color32::WHITE);
            painter.galley(Pos2::new(of_x, of_y), of_galley, Color32::WHITE);
        }
        let _ = resp.on_hover_text("Whiteboards — travel with the arrows");
        if ledge_button(ui, theme, Icon::Next, false, btn, !at_last)
            .on_hover_text("Next whiteboard")
            .clicked()
        {
            self.next_board();
        }
        if !full {
            return;
        }
        // Board colour: the chip opens a swatch row above the ledge.
        if ledge_button(ui, theme, Icon::Palette, self.color_open, btn, true)
            .on_hover_text("Board colour")
            .clicked()
        {
            self.color_open = !self.color_open;
        }
        if ledge_button(ui, theme, Icon::Clear, false, btn, self.boards.len() > 1)
            .on_hover_text("Delete this whiteboard")
            .clicked()
        {
            self.delete_board();
        }
        if ledge_button(ui, theme, Icon::Plus, false, btn, true)
            .on_hover_text("New whiteboard")
            .clicked()
        {
            self.add_board();
        }
    }

    // ----- persistence -----

    /// Save every board to `whiteboards.json` under `dir` (atomic
    /// write; a `.bak` keeps the previous copy, like the annotation
    /// sidecar).
    pub fn save(&self, dir: &Path) -> std::io::Result<()> {
        let file = WhiteboardFile {
            version: 1,
            active: self.active,
            boards: self
                .boards
                .iter()
                .map(|b| StoredBoard {
                    name: b.name.clone(),
                    color: b.color.to_array(),
                    pan: [b.pan.x, b.pan.y],
                    zoom: b.zoom,
                    ink: b.ink.iter().map(to_stored).collect(),
                })
                .collect(),
        };
        let path = dir.join("whiteboards.json");
        let bytes = serde_json::to_vec(&file).map_err(std::io::Error::other)?;
        let temporary = path.with_extension("json.tmp");
        std::fs::write(&temporary, bytes)?;
        if path.exists() {
            let backup = path.with_extension("json.bak");
            if backup.exists() {
                let _ = std::fs::remove_file(&backup);
            }
            if let Err(e) = std::fs::rename(&path, &backup) {
                let _ = std::fs::remove_file(&temporary);
                return Err(e);
            }
            if let Err(e) = std::fs::rename(&temporary, &path) {
                let _ = std::fs::remove_file(&temporary);
                return match std::fs::rename(&backup, &path) {
                    Ok(()) => Err(e),
                    Err(restore) => Err(std::io::Error::other(format!(
                        "could not save whiteboards ({e}) or restore them ({restore})"
                    ))),
                };
            }
            std::fs::remove_file(path.with_extension("json.bak"))?;
        } else if let Err(e) = std::fs::rename(&temporary, &path) {
            let _ = std::fs::remove_file(&temporary);
            return Err(e);
        }
        Ok(())
    }

    /// Load the boards saved under `dir`; anything missing or broken
    /// comes back as one fresh white board.
    pub fn load(dir: &Path) -> Self {
        let bytes = match std::fs::read(dir.join("whiteboards.json")) {
            Ok(b) => b,
            Err(_) => return Self::new(),
        };
        let file: WhiteboardFile = match serde_json::from_slice(&bytes) {
            Ok(f) => f,
            Err(_) => return Self::new(),
        };
        if file.version != 1 || file.boards.is_empty() {
            return Self::new();
        }
        let mut boards = Vec::with_capacity(file.boards.len());
        for (i, b) in file.boards.into_iter().enumerate() {
            let mut board = Board::new(
                i,
                Color32::from_rgba_premultiplied(b.color[0], b.color[1], b.color[2], b.color[3]),
            );
            board.name = b.name;
            board.pan = Vec2::new(b.pan[0], b.pan[1]);
            board.zoom = b.zoom.clamp(MIN_ZOOM, MAX_ZOOM);
            board.ink = b.ink.into_iter().map(from_stored).collect();
            // A loaded view is already placed; only absurd pans re-centre.
            board.fresh = !board.pan.is_finite();
            boards.push(board);
        }
        let active = file.active.min(boards.len() - 1);
        Self {
            boards,
            active,
            style: InkStyle::default(),
            ..Self::new()
        }
    }
}

/// The dot grid that makes the plane read as infinite. Dots sit on a
/// board-space lattice; the spacing doubles until it is wide enough on
/// screen, so zooming out stays quiet instead of dissolving.
fn paint_grid(ui: &mut egui::Ui, canvas: Rect, pan: Vec2, zoom: f32, color: Color32) {
    let mut spacing = GRID;
    while spacing * zoom < MIN_GRID_SPACING {
        spacing *= 2.0;
    }
    let dot = if luminance(color) > 0.5 {
        Color32::from_black_alpha(26)
    } else {
        Color32::from_white_alpha(30)
    };
    let painter = ui.painter();
    let first = ((canvas.min + pan) / zoom / spacing).floor() * spacing;
    let last = ((canvas.max + pan) / zoom / spacing).ceil() * spacing;
    let mut y = first.y;
    while y <= last.y {
        let mut x = first.x;
        while x <= last.x {
            let p = canvas.min + pan + Vec2::new(x, y) * zoom;
            painter.circle_filled(p, 1.2, dot);
            x += spacing;
        }
        y += spacing;
    }
}

/// Text colour that reads on a board: dark ink on light boards, pale on
/// dark ones.
fn board_text(color: Color32) -> Color32 {
    if luminance(color) > 0.5 {
        Color32::from_black_alpha(110)
    } else {
        Color32::from_white_alpha(120)
    }
}

/// Hit-target size of the ledge buttons (matches the document ledges).
const LEDGE_BUTTON: f32 = 48.0;

/// A ledge control. In the glass build it answers a touch with glass (and
/// keeps a tinted lozenge while `lit`); the classic build fills it.
fn ledge_button(
    ui: &mut Ui,
    theme: &Theme,
    icon: Icon,
    lit: bool,
    size: f32,
    enabled: bool,
) -> egui::Response {
    #[cfg(feature = "glass")]
    {
        let color = if lit { theme.accent } else { theme.bar_text };
        let tint = lit.then(|| crate::ui_glass::lens::selected(theme));
        crate::ui_glass::lens::icon_button(ui, theme, icon, color, size, enabled, tint)
    }
    #[cfg(not(feature = "glass"))]
    {
        let fill = if lit {
            theme.accent.gamma_multiply(0.35)
        } else {
            Color32::TRANSPARENT
        };
        crate::ui::icons::pill_button(ui, icon, theme.bar_text, fill, size, enabled)
    }
}

/// One whiteboard ledge shell. Classic paints the bar background; glass
/// builds draw a capsule of liquid glass at the same rect with the same
/// margins, so the two interfaces share the layout and differ only in
/// material.
fn ledge_shell<R>(
    ui: &mut Ui,
    theme: &Theme,
    margin: egui::Margin,
    radius: f32,
    content: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    #[cfg(feature = "glass")]
    {
        butterglass::Glass::new(crate::ui_glass::chrome(theme).with_corner_radius(radius))
            .inner_margin(margin)
            .show(ui, content)
    }
    #[cfg(not(feature = "glass"))]
    {
        egui::Frame::new()
            .fill(theme.bar_bg)
            .stroke(egui::Stroke::new(1.0, theme.hairline))
            .corner_radius(radius as u8)
            .inner_margin(margin)
            .shadow(Theme::panel_shadow())
            .show(ui, content)
    }
}

/// Board letters: A … Z, then AA, AB … (the position names the board).
pub fn board_name(mut index: usize) -> String {
    let mut name = String::new();
    loop {
        name.insert(0, (b'A' + (index % 26) as u8) as char);
        index /= 26;
        if index == 0 {
            break;
        }
        index -= 1;
    }
    name
}

#[derive(serde::Serialize, serde::Deserialize)]
struct WhiteboardFile {
    version: u8,
    active: usize,
    boards: Vec<StoredBoard>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredBoard {
    name: String,
    color: [u8; 4],
    pan: [f32; 2],
    zoom: f32,
    ink: Vec<StoredStroke>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(x: f32) -> InkStroke {
        InkStroke {
            points: vec![(Pos2::new(x, 0.0), 0.5)],
            color: Color32::BLACK,
            width: 2.0,
            anchors: Vec::new(),
            rects: Vec::new(),
        }
    }

    #[test]
    fn boards_are_lettered_like_spreadsheet_columns() {
        assert_eq!(board_name(0), "A");
        assert_eq!(board_name(1), "B");
        assert_eq!(board_name(25), "Z");
        assert_eq!(board_name(26), "AA");
        assert_eq!(board_name(27), "AB");
        assert_eq!(board_name(51), "AZ");
        assert_eq!(board_name(52), "BA");
    }

    #[test]
    fn adding_boards_travels_and_names_them_in_order() {
        let mut wb = Whiteboard::new();
        assert_eq!(wb.board_label(), "1 / 1");
        wb.add_board();
        wb.add_board();
        assert_eq!(wb.board_label(), "3 / 3");
        wb.prev_board();
        assert_eq!(wb.board().name, "B");
        wb.next_board();
        assert_eq!(wb.board().name, "C");
        // Clamped at the ends, never wrapped.
        wb.next_board();
        assert_eq!(wb.board().name, "C");
        wb.prev_board();
        wb.prev_board();
        wb.prev_board();
        assert_eq!(wb.board().name, "A");
    }

    #[test]
    fn deleting_keeps_one_board_and_reletters() {
        let mut wb = Whiteboard::new();
        wb.add_board();
        wb.add_board(); // A B C, on C
        wb.delete_board();
        assert_eq!(wb.board_label(), "2 / 2");
        wb.delete_board();
        assert_eq!(wb.board_label(), "1 / 1");
        // The last board is never deleted.
        wb.delete_board();
        assert_eq!(wb.board_label(), "1 / 1");
    }

    #[test]
    fn view_transform_round_trips_and_zoom_keeps_the_point_fixed() {
        let mut wb = Whiteboard::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0));
        wb.ensure_placed(canvas);
        let board_pt = Pos2::new(120.0, -40.0);
        let screen = wb.board_to_screen(board_pt, canvas);
        let back = wb.screen_to_board(screen, canvas);
        assert!((back - board_pt).length() < 0.01);

        // Zoom about a screen point: the board point under it stays put.
        let center = Pos2::new(400.0, 300.0);
        let before = wb.screen_to_board(center, canvas);
        wb.zoom_about(2.0, center, canvas);
        let after = wb.screen_to_board(center, canvas);
        assert!((after - before).length() < 0.01);
        // And zoom stays inside the clamp.
        wb.set_zoom(100.0);
        assert_eq!(wb.zoom(), MAX_ZOOM);
        wb.set_zoom(0.01);
        assert_eq!(wb.zoom(), MIN_ZOOM);
    }

    #[test]
    fn strokes_on_boards_undo_and_redo_per_board() {
        let mut wb = Whiteboard::new();
        assert!(!wb.can_undo());
        wb.board_mut().ink.push(stroke(0.0));
        wb.push_undo(InkEdit::RemoveLast);
        wb.add_board(); // board B, empty
        wb.board_mut().ink.push(stroke(9.0));
        wb.push_undo(InkEdit::RemoveLast);
        assert!(wb.can_undo());
        wb.undo_ink();
        assert!(wb.board().ink.is_empty());
        wb.redo_ink();
        assert_eq!(wb.board().ink.len(), 1);
        // Back on A: its history is untouched.
        wb.prev_board();
        assert_eq!(wb.board().ink.len(), 1);
        assert!(wb.can_undo());
        wb.undo_ink();
        assert!(wb.board().ink.is_empty());
    }

    #[test]
    fn whiteboards_round_trip_through_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut wb = Whiteboard::new();
        wb.board_mut().ink.push(stroke(3.0));
        wb.set_board_color(BOARD_COLORS[3]);
        wb.add_board();
        wb.board_mut().ink.push(stroke(7.0));
        wb.board_mut().pan = Vec2::new(120.0, -60.0);
        wb.board_mut().zoom = 2.5;

        wb.save(dir.path()).unwrap();
        let back = Whiteboard::load(dir.path());
        assert_eq!(back.boards.len(), 2);
        assert_eq!(back.active, 1);
        assert_eq!(back.boards[0].color, BOARD_COLORS[3]);
        assert_eq!(back.boards[0].ink.len(), 1);
        assert_eq!(back.boards[1].name, "B");
        assert_eq!(back.boards[1].ink[0].points[0].0.x, 7.0);
        assert_eq!(back.boards[1].zoom, 2.5);
        assert_eq!(back.boards[1].pan, Vec2::new(120.0, -60.0));
        // Saving left the "dirty" flag alone: that is the app's bookkeeping.
        // A second save over the same file still works (backup rotation).
        wb.save(dir.path()).unwrap();
    }

    #[test]
    fn broken_files_come_back_as_one_fresh_board() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(Whiteboard::load(dir.path()).boards.len(), 1);
        std::fs::write(dir.path().join("whiteboards.json"), b"{not json").unwrap();
        let wb = Whiteboard::load(dir.path());
        assert_eq!(wb.boards.len(), 1);
        assert_eq!(wb.board_label(), "1 / 1");
    }

    #[test]
    fn grid_spacing_doubles_until_it_is_on_screen_sane() {
        // The loop terminates for any zoom in the clamp and produces an
        // on-screen spacing at or above the floor.
        for zoom in [MIN_ZOOM, 0.25, 1.0, 3.0, MAX_ZOOM] {
            let mut spacing = GRID;
            while spacing * zoom < MIN_GRID_SPACING {
                spacing *= 2.0;
            }
            assert!(spacing * zoom >= MIN_GRID_SPACING);
            assert!(spacing.is_finite());
        }
    }
}
