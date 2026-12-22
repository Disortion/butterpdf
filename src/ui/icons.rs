//! Lucide icon set, rendered from point geometry at egui's painter.
//!
//! The shapes come from Lucide v1.92.0 (ISC license), tessellated to
//! polylines by `scripts/gen_lucide.py` into `lucide.rs`. Icons are
//! drawn as stroked polylines — no fonts, no glyph fallback, no
//! platform emoji roulette — so they look identical on every platform
//! (IWBs ship none of the emoji that a font-based icon set needs).
//!
//! Why polylines and not the SVG loader? Lucide strokes with round
//! caps and joins at 2px in a 24px box; our tables bake that geometry
//! in, so one `painter.line` per subpath is all a button needs, at any
//! size and any color, with zero runtime assets.

use egui::{Color32, Pos2, Response, Sense, Ui, Vec2};

use super::lucide::paths;
use super::theme::Theme;

/// Lucide viewBox is 24x24; drawn icons sit inside `size` with padding.
const PAD: f32 = 0.18;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    // Chrome.
    Open,
    Search,
    Close,
    Settings,
    Share,
    // The whiteboard surface.
    Board,
    Palette,
    // View.
    ZoomIn,
    ZoomOut,
    FitWidth,
    FitPage,
    // Ink.
    Pen,
    Marker,
    Highlighter,
    /// The snap highlighter: marks text rows, not freehand paths.
    TextSelect,
    Line,
    Rectangle,
    Circle,
    Triangle,
    Diamond,
    Arrow,
    Star,
    Heart,
    Cloud,
    /// The connect toggle: two dots joined by a line.
    Snap,
    Eraser,
    // Top-strip history, then palette actions.
    Undo,
    Redo,
    Clear,
    Done,
    Save,
    // Page.
    Prev,
    Next,
    // File browser + document tabs.
    Up,
    Folder,
    File,
    /// Open another PDF (new tab).
    Plus,
    /// Grant storage access (Android).
    Shield,
    // On-screen keyboard.
    Keyboard,
    Backspace,
}

/// A square icon button. `fill` is the background (use `Color32::TRANSPARENT`
/// for none). Returns the click response; disabled buttons never click.
pub fn button(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    fill: Color32,
    size: f32,
    enabled: bool,
) -> Response {
    button_rounded(ui, icon, color, fill, size, enabled, 6.0)
}

/// Rounded-square variant of [`button`] for the floating ledges.
pub fn pill_button(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    fill: Color32,
    size: f32,
    enabled: bool,
) -> Response {
    button_rounded(ui, icon, color, fill, size, enabled, size * 0.3)
}

fn button_rounded(
    ui: &mut Ui,
    icon: Icon,
    color: Color32,
    fill: Color32,
    size: f32,
    enabled: bool,
    radius: f32,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), sense);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let bg = if enabled && resp.is_pointer_button_down_on() {
            ui.visuals().widgets.active.bg_fill
        } else if enabled && resp.hovered() {
            ui.visuals().widgets.hovered.bg_fill
        } else {
            fill
        };
        p.rect_filled(rect, radius, bg);
        let c = if enabled {
            color
        } else {
            color.gamma_multiply(0.35)
        };
        paint(ui, icon, rect.center(), size * 0.5, c);
    }
    resp
}

/// Paint `icon` centred on `c`; `s` is the half-extent in pixels.
pub fn paint(ui: &Ui, icon: Icon, c: Pos2, s: f32, col: Color32) {
    // On a big screen (a tablet, a desktop touch screen) icons sized for a
    // phone look heavy: draw the glyph smaller. The touch targets around
    // them keep their size.
    let screen = ui.ctx().input(|i| i.content_rect());
    let s = if screen.width().min(screen.height()) >= 600.0 {
        s * 0.8
    } else {
        s
    };
    // Lucide draws with 2px strokes in a 24px box; keep that ratio so
    // small icons stay legible, floors prevent hairline collapse.
    let width = (s * 2.0 * 2.0 / 24.0).clamp(1.5, 8.0);
    let inner = s * (1.0 - PAD);
    let scale = inner / 12.0;
    let p = ui.painter();
    let stroke = egui::Stroke::new(width, col);
    for sub in paths(icon) {
        if sub.len() < 2 {
            continue;
        }
        // Most Lucide subpaths are a single stroke (chevrons, rays,
        // underlines): paint those without building a point Vec.
        if let [(x0, y0), (x1, y1)] = sub {
            p.line_segment(
                [
                    Pos2::new(c.x + (x0 - 12.0) * scale, c.y + (y0 - 12.0) * scale),
                    Pos2::new(c.x + (x1 - 12.0) * scale, c.y + (y1 - 12.0) * scale),
                ],
                stroke,
            );
            continue;
        }
        let pts: Vec<Pos2> = sub
            .iter()
            .map(|(x, y)| {
                Pos2::new(
                    c.x + (x - 12.0) * scale,
                    // SVG y grows down, same as screen: no flip needed.
                    c.y + (y - 12.0) * scale,
                )
            })
            .collect();
        p.line(pts, stroke);
    }
}

/// A pill button with a Lucide icon before its label — the painted
/// stand-in for `ui.add(Button::new(text))`, so even message-box
/// buttons carry icons. `primary` paints the accent fill. Touch-height
/// (44 px), like every target in the app.
pub fn text_button(ui: &mut Ui, icon: Icon, label: &str, theme: &Theme, primary: bool) -> Response {
    let font = egui::FontId::proportional(15.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, Color32::WHITE);
    let size = Vec2::new(galley.size().x + 62.0, 44.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hot = resp.hovered() || resp.is_pointer_button_down_on();
        let bg = if primary {
            if hot {
                theme.accent_hover
            } else {
                theme.accent
            }
        } else if hot {
            theme.hairline
        } else {
            theme.panel_bg
        };
        p.rect_filled(rect, 10, bg);
        if !primary {
            p.rect_stroke(
                rect,
                10,
                egui::Stroke::new(1.0, theme.hairline),
                egui::StrokeKind::Inside,
            );
        }
        let col = if primary {
            theme.on_accent
        } else {
            theme.bar_text
        };
        paint(
            ui,
            icon,
            Pos2::new(rect.left() + 22.0, rect.center().y),
            9.5,
            col,
        );
        p.galley(
            Pos2::new(rect.left() + 40.0, rect.center().y - galley.size().y / 2.0),
            galley,
            Color32::WHITE,
        );
    }
    resp
}
