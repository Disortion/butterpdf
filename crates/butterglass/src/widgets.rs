use egui::{Color32, Context, Id, InnerResponse, Margin, Pos2, Rect, Sense, Shape, Ui};

use crate::backdrop::backdrop_state;
use crate::renderer::{GlassCallback, Illum};
use crate::style::Accessibility;
use crate::GlassStyle;

/// Sets the system accessibility settings every glass surface honours.
/// Call it when they change (it is cheap to call every frame).
pub fn set_accessibility(ctx: &Context, accessibility: Accessibility) {
    ctx.data_mut(|d| d.insert_temp(Id::unique("butterglass::accessibility"), accessibility));
}

/// The accessibility settings last given to [`set_accessibility`].
pub fn accessibility(ctx: &Context) -> Accessibility {
    ctx.data(|d| d.get_temp::<Accessibility>(Id::unique("butterglass::accessibility")))
        .unwrap_or_default()
}

/// Paints a glass surface filling `rect`. Building block for custom widgets.
pub fn paint_glass(ui: &Ui, rect: Rect, style: &GlassStyle) {
    ui.painter().add(glass_shape(ui, rect, style));
}

/// The last touch that began on a small glass surface.
#[derive(Clone, Copy)]
struct Touch {
    pass: u64,
    pos: Pos2,
}

/// Illumination: where glass is touched it lights up from within, and the
/// glow reaches the glass near the touch too. Only small controls light up
/// (a scrolling sheet does not glow under the finger); the amount rises and
/// settles over a short time. Reduced Motion turns it off.
fn illumination(ctx: &Context, rect: Rect, off: bool) -> Illum {
    let idle = Illum {
        pos: rect.center(),
        amount: 0.0,
        radius: 80.0,
    };
    if off || rect.width().min(rect.height()) > 120.0 {
        return idle;
    }
    let id = Id::unique("butterglass::touch");
    let pass = ctx.cumulative_pass_nr();
    let (down, pos, origin) = ctx.input(|i| {
        (
            i.pointer.any_down(),
            i.pointer.interact_pos(),
            i.pointer.press_origin(),
        )
    });
    if down {
        if let (Some(pos), Some(origin)) = (pos, origin) {
            if rect.contains(origin) {
                ctx.data_mut(|d| d.insert_temp(id, Touch { pass, pos }));
            }
        }
    }
    let (target, at) = match ctx.data(|d| d.get_temp::<Touch>(id)) {
        Some(t) => {
            // The touch is live while it was refreshed this pass or the one
            // before (glass painted earlier in a pass sees the last value).
            let live = down && t.pass + 1 >= pass;
            let dx = (rect.min.x - t.pos.x).max(0.0).max(t.pos.x - rect.max.x);
            let dy = (rect.min.y - t.pos.y).max(0.0).max(t.pos.y - rect.max.y);
            let k = (dx.hypot(dy) / 220.0).clamp(0.0, 1.0);
            let fall = 1.0 - k * k * (3.0 - 2.0 * k);
            (if live { fall } else { 0.0 }, t.pos)
        }
        None => (0.0, rect.center()),
    };
    let key = Id::unique("butterglass::glow").with((
        (rect.min.x / 4.0) as i32,
        (rect.min.y / 4.0) as i32,
        (rect.width() / 4.0) as i32,
        (rect.height() / 4.0) as i32,
    ));
    let amount = ctx.animate_value_with_time(key, target, 0.16);
    Illum {
        pos: at,
        amount,
        radius: (rect.width().min(rect.height()) * 0.9).clamp(48.0, 180.0),
    }
}

/// Touched glass flexes: it swells a little and leans towards the finger,
/// and settles back as the glow does. Only the surface that holds the
/// touch moves; the glass near it only glows.
fn flexed(rect: Rect, illum: &Illum) -> Rect {
    if illum.amount <= 0.001 || !rect.contains(illum.pos) {
        return rect;
    }
    let a = illum.amount;
    let half = rect.size() * 0.5;
    let lean = ((illum.pos - rect.center()) / half.max(egui::vec2(1.0, 1.0)))
        .clamp(egui::vec2(-1.0, -1.0), egui::vec2(1.0, 1.0));
    rect.expand2(egui::vec2(3.5, 2.5) * a)
        .translate(lean * (2.0 * a))
}

/// The glass shape for `rect`, to put into a reserved paint slot (behind
/// controls that are laid out afterwards) with `Painter::set`.
pub fn shape(ui: &Ui, rect: Rect, style: &GlassStyle) -> Shape {
    glass_shape(ui, rect, style)
}

fn glass_shape(ui: &Ui, rect: Rect, style: &GlassStyle) -> Shape {
    let ctx = ui.ctx();
    let acc = accessibility(ctx);
    // A layer that is drawn scaled or moved (a pill that is held, lifting)
    // carries its glass with it: the shader works in screen space, so the
    // shape is mapped through the layer's transform, and its lengths grow
    // with the scale.
    let transform = ctx
        .layer_transform_to_global(ui.layer_id())
        .unwrap_or_default();
    // Thickness grows with size, then the accessibility settings modify it.
    let style = style
        .for_size(rect.size())
        .with_accessibility(acc)
        .scaled(transform.scaling);
    let illum = illumination(ctx, rect, acc.reduce_motion);
    let rect = flexed(rect, &illum);
    let screen_rect = transform * rect;
    let (backdrop_rect, fill) = match crate::live::live_state(ctx) {
        Some(live) => (live.screen_rect, Color32::TRANSPARENT),
        None => backdrop_state(ctx)
            .map(|s| (s.rect, s.fill))
            .unwrap_or((screen_rect, Color32::TRANSPARENT)),
    };
    let margin = style.shadow_radius * 1.5 + style.shadow_offset;
    let callback = GlassCallback::new(
        screen_rect,
        backdrop_rect,
        fill,
        style,
        Illum {
            pos: transform * illum.pos,
            amount: illum.amount,
            radius: illum.radius * transform.scaling,
        },
        ui.painter().opacity(),
        ctx.cumulative_pass_nr(),
    );
    // egui maps the callback's viewport through the layer transform itself,
    // so it is given in the layer's own coordinates.
    Shape::Callback(egui_wgpu::Callback::new_paint_callback(
        rect.expand(margin / transform.scaling.max(0.01)),
        callback,
    ))
}

fn expand_margin(rect: Rect, m: Margin, sign: f32) -> Rect {
    Rect::from_min_max(
        rect.min - sign * egui::vec2(m.left as f32, m.top as f32),
        rect.max + sign * egui::vec2(m.right as f32, m.bottom as f32),
    )
}

/// Flat widget visuals for controls sitting on glass: transparent idle
/// background, soft translucent highlight, capsule corners, no strokes.
/// Apple never stacks glass on glass: what sits on glass uses fills,
/// transparency and vibrancy, like a thin overlay that is part of it.
fn flat_visuals(ui: &mut Ui, style: &GlassStyle) {
    let fg = text_color(ui, style);
    let widgets = &mut ui.style_mut().visuals.widgets;
    for w in [
        &mut widgets.inactive,
        &mut widgets.hovered,
        &mut widgets.active,
        &mut widgets.open,
    ] {
        w.bg_stroke = egui::Stroke::NONE;
        w.corner_radius = egui::CornerRadius::same(u8::MAX);
        w.expansion = 0.0;
        w.fg_stroke.color = fg;
    }
    widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
    widgets.inactive.bg_fill = Color32::TRANSPARENT;
    // No flat hover or press fill: a control on glass answers a touch with
    // glass of its own (see the app's `ui_glass::lens`), never a grey wash.
    widgets.hovered.weak_bg_fill = Color32::TRANSPARENT;
    widgets.hovered.bg_fill = Color32::TRANSPARENT;
    widgets.active.weak_bg_fill = Color32::TRANSPARENT;
    widgets.active.bg_fill = Color32::TRANSPARENT;
    ui.style_mut().visuals.selection.bg_fill = if style.is_dark() {
        Color32::from_white_alpha(56)
    } else {
        Color32::from_black_alpha(26)
    };
    ui.style_mut().visuals.selection.stroke.color = fg;
}

/// Text colour that reads on this glass: light on dark schemes, else the theme's strong text.
fn text_color(ui: &Ui, style: &GlassStyle) -> Color32 {
    if style.is_dark() {
        Color32::WHITE
    } else {
        ui.visuals().strong_text_color()
    }
}

/// A glass container: card, section, sidebar, sheet.
pub struct Glass {
    style: GlassStyle,
    inner_margin: Margin,
    preserve_theme: bool,
    morph: Option<(Rect, f32)>,
}

impl Default for Glass {
    /// [`GlassStyle::regular`]: the tuned default for cards and small surfaces.
    fn default() -> Self {
        Self::new(GlassStyle::regular())
    }
}

impl Glass {
    /// Creates a container with `style` and a 16-point inner margin.
    pub fn new(style: GlassStyle) -> Self {
        Self {
            style,
            inner_margin: Margin::same(16),
            preserve_theme: false,
            morph: None,
        }
    }

    /// Sets the space between the glass edge and its contents.
    pub fn inner_margin(mut self, margin: impl Into<Margin>) -> Self {
        self.inner_margin = margin.into();
        self
    }

    /// Keeps the parent UI's control visuals instead of applying flat glass visuals.
    /// Defaults to `false`. Glass material and padding are unaffected; choose a tint
    /// that provides enough contrast with the preserved text colours.
    pub fn preserve_theme(mut self, preserve: bool) -> Self {
        self.preserve_theme = preserve;
        self
    }

    /// Morphs the glass: its shape is `t` of the way from `from` (the control
    /// it grows out of, or shrinks back into) to its laid-out rect, corner
    /// radius included. `t` may overshoot 1 a little for a springy landing.
    /// The contents are laid out at their final place regardless; fade them
    /// in yourself.
    pub fn morph_from(mut self, from: Rect, t: f32) -> Self {
        self.morph = Some((from, t));
        self
    }

    /// Lays out contents and paints glass behind them, applying flat control visuals
    /// unless [`Self::preserve_theme`] is enabled.
    /// Returns the closure's result and the container's hover response.
    pub fn show<R>(self, ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let background = ui.painter().add(Shape::Noop);
        let max_rect = expand_margin(ui.available_rect_before_wrap(), self.inner_margin, -1.0);
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(max_rect));
        if !self.preserve_theme {
            flat_visuals(&mut content, &self.style);
        }
        let inner = add_contents(&mut content);
        let rect = expand_margin(content.min_rect(), self.inner_margin, 1.0);
        let (paint_rect, style) = match self.morph {
            Some((from, t)) if (t - 1.0).abs() > 1e-3 => {
                let lerp = |a: f32, b: f32| a + (b - a) * t;
                let shape = Rect::from_min_max(
                    egui::pos2(lerp(from.min.x, rect.min.x), lerp(from.min.y, rect.min.y)),
                    egui::pos2(lerp(from.max.x, rect.max.x), lerp(from.max.y, rect.max.y)),
                );
                let from_radius = 0.5 * from.width().min(from.height());
                let to_radius = if self.style.corner_radius.is_finite() {
                    self.style.corner_radius
                } else {
                    0.5 * rect.width().min(rect.height())
                };
                (
                    shape,
                    self.style
                        .with_corner_radius(lerp(from_radius, to_radius).max(0.0)),
                )
            }
            _ => (rect, self.style),
        };
        ui.painter()
            .set(background, glass_shape(ui, paint_rect, &style));
        let response = ui.allocate_rect(rect, Sense::hover());
        InnerResponse::new(inner, response)
    }
}
