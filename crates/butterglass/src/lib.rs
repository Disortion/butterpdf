//! Apple Liquid Glass for egui, drawn through egui-wgpu paint callbacks.
//!
//! Derived from `egui_glass` (MIT, heonny) and reduced to what this app
//! needs, then reworked to follow Apple's description of the material
//! (HIG "Materials", WWDC25 "Meet Liquid Glass"): lensing, highlights, a
//! shadow that adapts to the content behind it, illumination from touch,
//! materialize-by-lensing, thickness that grows with size, the Regular and
//! Clear variants and the three accessibility modifiers.
//!
//! Glass refracts a *backdrop*: either an image registered with
//! [`set_backdrop`], or a [`LiveBackdrop`], which renders the page content a
//! second time off screen, because egui paints in a single pass and the
//! pixels behind a widget are not available to a shader in the same frame.
//!
//! Call [`init`] once per renderer, create the [`LiveBackdrop`] if needed,
//! upload the backdrop and register native textures, draw the backdrop
//! before the glass each frame. The MSAA count passed to [`init`] must match
//! the host renderer (0 is treated as 1).

mod backdrop;
mod live;
mod live_quality;
mod mipgen;
mod renderer;
mod style;
mod widgets;

pub use backdrop::{
    backdrop_rect, backdrop_size, free_native_texture_id, register_native_texture, set_backdrop,
    show_backdrop, show_backdrop_mapped,
};
pub use live::LiveBackdrop;
pub use live_quality::LiveBackdropQuality;
pub use renderer::init;
pub use style::{Accessibility, GlassStyle};
pub use widgets::{accessibility, paint_glass, set_accessibility, shape, Glass};
