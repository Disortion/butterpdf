use std::sync::atomic::{AtomicU32, Ordering};

use egui::Rect;
use egui_wgpu::{CallbackResources, CallbackTrait, RenderState, ScreenDescriptor};
use wgpu::util::DeviceExt;

use crate::mipgen::MipGen;
use crate::GlassStyle;

const SLOT_SIZE: u64 = 256; // >= min_uniform_buffer_offset_alignment on all backends
const INITIAL_SLOTS: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    rect: [f32; 4],  // shape min, max (px)
    bd: [f32; 4],    // where the whole backdrop image sits on screen (px)
    tint: [f32; 4],  // straight alpha
    fill: [f32; 4],  // colour outside the backdrop rect
    shape: [f32; 4], // corner radius px, corner exponent, lens width px, refraction px
    fx1: [f32; 4],   // blur px, chroma, brightness, saturation
    fx2: [f32; 4],   // specular, border, shadow, shadow radius px
    fx3: [f32; 4],   // shadow offset px, shadow spread px, painter opacity, srgb out
    fx4: [f32; 4],   // light dir x, y, max lod, backdrop scale
    glow: [f32; 4],  // touch x, y (px), glow amount, appear
    extra: [f32; 4], // dim, glow radius px, magnify, 0
    fx5: [f32; 4],   // sheen, rim strength, rim ring width px, 0
}

/// Where and how strongly the glass is lit from within by a touch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Illum {
    /// The touch, in points.
    pub pos: egui::Pos2,
    /// 0..=1.
    pub amount: f32,
    /// Spread of the glow, in points.
    pub radius: f32,
}

/// GPU state shared by every glass surface. Lives in egui-wgpu's `CallbackResources`.
pub(crate) struct GlassResources {
    pub(crate) mipgen: std::sync::Arc<MipGen>,
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    backdrop_view: wgpu::TextureView,
    max_lod: f32,
    /// Off-screen backdrop from [`crate::LiveBackdrop`] and the live frame it belongs to.
    live: Option<(wgpu::TextureView, f32, u64, f32)>,
    /// Which live frame the bind group was built for, if it is bound to a live view.
    bound_live: Option<u64>,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    capacity: u32,
    next_slot: u32,
    last_pass: u64,
    /// Max mip level of whatever backdrop is bound for the current pass.
    current_lod: f32,
    current_backdrop_scale: f32,
    srgb_out: bool,
}

impl GlassResources {
    pub(crate) fn new(render_state: &RenderState, msaa_samples: u32) -> Self {
        let device = &render_state.device;
        let shader = device.create_shader_module(wgpu::include_wgsl!("glass.wgsl"));
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("butterglass"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: true,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<Uniforms>() as u64
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("butterglass"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("butterglass"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: render_state.target_format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState {
                count: msaa_samples.max(1),
                ..Default::default()
            },
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("butterglass"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        // 1x1 mid-grey placeholder until `set_backdrop` is called.
        let placeholder = device.create_texture_with_data(
            &render_state.queue,
            &wgpu::TextureDescriptor {
                label: Some("butterglass_placeholder"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            },
            Default::default(),
            &[128, 128, 128, 255],
        );
        let backdrop_view = placeholder.create_view(&Default::default());
        let uniforms = Self::create_uniforms(device, INITIAL_SLOTS);
        let bind_group =
            Self::create_bind_group(device, &layout, &uniforms, &backdrop_view, &sampler);
        Self {
            mipgen: std::sync::Arc::new(MipGen::new(device)),
            pipeline,
            layout,
            sampler,
            backdrop_view,
            max_lod: 0.0,
            live: None,
            bound_live: None,
            uniforms,
            bind_group,
            capacity: INITIAL_SLOTS,
            next_slot: 0,
            last_pass: u64::MAX,
            current_lod: 0.0,
            current_backdrop_scale: 1.0,
            srgb_out: render_state.target_format.is_srgb(),
        }
    }

    fn create_uniforms(device: &wgpu::Device, slots: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("butterglass_uniforms"),
            size: SLOT_SIZE * slots as u64,
            usage: wgpu::BufferUsages::UNIFORM
                | wgpu::BufferUsages::COPY_DST
                | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        })
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("butterglass"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                        buffer: uniforms,
                        offset: 0,
                        size: wgpu::BufferSize::new(std::mem::size_of::<Uniforms>() as u64),
                    }),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    pub(crate) fn set_backdrop(
        &mut self,
        device: &wgpu::Device,
        view: wgpu::TextureView,
        mip_levels: u32,
    ) {
        self.backdrop_view = view;
        self.max_lod = mip_levels.saturating_sub(1) as f32;
        self.bind_group = Self::create_bind_group(
            device,
            &self.layout,
            &self.uniforms,
            &self.backdrop_view,
            &self.sampler,
        );
        self.bound_live = None;
    }

    /// Use an off-screen render as the backdrop for the glass prepared after this call.
    pub(crate) fn set_live_backdrop(
        &mut self,
        view: wgpu::TextureView,
        mip_levels: u32,
        live_frame: u64,
        scale: f32,
    ) {
        self.live = Some((view, mip_levels.saturating_sub(1) as f32, live_frame, scale));
    }

    /// Binds the live view when one was produced this pass, else the static backdrop.
    fn bind_current(&mut self, device: &wgpu::Device) -> f32 {
        // The last off-screen render stays bound until a newer one replaces
        // it. Dropping it at the start of a pass left glass drawn before the
        // page (the tab strip), or a repaint that rendered no new page, with
        // the blank fallback: white glass.
        match &self.live {
            Some((view, lod, frame, scale)) => {
                self.current_backdrop_scale = *scale;
                if self.bound_live != Some(*frame) {
                    self.bind_group = Self::create_bind_group(
                        device,
                        &self.layout,
                        &self.uniforms,
                        view,
                        &self.sampler,
                    );
                    self.bound_live = Some(*frame);
                }
                *lod
            }
            None => {
                self.current_backdrop_scale = 1.0;
                if self.bound_live.is_some() {
                    self.bind_group = Self::create_bind_group(
                        device,
                        &self.layout,
                        &self.uniforms,
                        &self.backdrop_view,
                        &self.sampler,
                    );
                    self.bound_live = None;
                }
                self.max_lod
            }
        }
    }

    /// Hands out the next uniform slot for this pass, growing the buffer if needed.
    /// Earlier slots of this pass are copied over so their callbacks still paint.
    fn alloc_slot(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        pass_nr: u64,
    ) -> u32 {
        let new_pass = self.last_pass != pass_nr;
        if new_pass {
            self.last_pass = pass_nr;
            self.next_slot = 0;
        }
        if self.next_slot >= self.capacity {
            let old = std::mem::replace(
                &mut self.uniforms,
                Self::create_uniforms(device, self.capacity * 2),
            );
            encoder.copy_buffer_to_buffer(
                &old,
                0,
                &self.uniforms,
                0,
                SLOT_SIZE * self.capacity as u64,
            );
            self.capacity *= 2;
            self.bound_live = Some(u64::MAX); // force a rebuild against the new buffer
        }
        self.current_lod = self.bind_current(device);
        let slot = self.next_slot;
        self.next_slot += 1;
        slot
    }
}

/// Registers the glass pipeline with egui-wgpu. Call once, e.g. from `App::new`.
/// `msaa_samples` must match `NativeOptions::multisampling` (0 or 1 when unset).
pub fn init(render_state: &RenderState, msaa_samples: u32) {
    let resources = GlassResources::new(render_state, msaa_samples);
    render_state
        .renderer
        .write()
        .callback_resources
        .insert(resources);
}

/// One glass surface. Created by the widgets; see [`crate::paint_glass`].
pub(crate) struct GlassCallback {
    pub rect: Rect,
    pub backdrop_rect: Rect,
    pub fill: egui::Color32,
    pub style: GlassStyle,
    pub illum: Illum,
    /// The painter's opacity. egui cannot fade paint callbacks, so the shader applies it.
    pub opacity: f32,
    pub pass_nr: u64,
    slot: AtomicU32,
}

impl GlassCallback {
    pub fn new(
        rect: Rect,
        backdrop_rect: Rect,
        fill: egui::Color32,
        style: GlassStyle,
        illum: Illum,
        opacity: f32,
        pass_nr: u64,
    ) -> Self {
        Self {
            rect,
            backdrop_rect,
            fill,
            style,
            illum,
            opacity,
            pass_nr,
            slot: AtomicU32::new(0),
        }
    }

    fn uniforms(&self, ppp: f32, srgb_out: bool, max_lod: f32) -> Uniforms {
        let s = &self.style;
        let px = |r: Rect| [r.min.x * ppp, r.min.y * ppp, r.max.x * ppp, r.max.y * ppp];
        // Continuous corners: a p-norm corner with a radius widened a little,
        // so the curve eases into the edge. A capsule keeps true half circles.
        let half_min = 0.5 * self.rect.width().min(self.rect.height()) * ppp;
        let smoothing = s.corner_smoothing.clamp(0.0, 1.0);
        let radius = (s.corner_radius * ppp * (1.0 + 0.35 * smoothing)).min(half_min);
        let capsule = radius >= half_min * 0.98;
        let exponent = if capsule || smoothing <= 0.0 || radius < 1.0 {
            2.0
        } else {
            2.0 + 3.0 * smoothing
        };
        // The rim band: about half the corner radius, 8 to 20 points, and under
        // a third of the short side so the middle stays clear. A style that
        // names a width wins.
        let band = if s.edge_width > 0.0 {
            s.edge_width * ppp
        } else {
            (radius * 0.5).clamp(8.0 * ppp, 20.0 * ppp)
        }
        .min(half_min * 2.0 * 0.32)
        .max(1.0);
        // Color32 is premultiplied; the shader mixes towards straight colours.
        let unpremultiply = |c: egui::Color32| {
            let [r, g, b, a] = c.to_normalized_gamma_f32();
            if a > 0.0 {
                [r / a, g / a, b / a, a]
            } else {
                [0.0; 4]
            }
        };
        // The rim light leans towards a finger on the glass: lit from where
        // it is touched.
        let mut light = egui::vec2(-0.45, -1.0).normalized();
        let toward = self.illum.pos - self.rect.center();
        if self.illum.amount > 0.0 && toward.length() > 1.0 {
            let k = 0.55 * self.illum.amount.min(1.0);
            light = (light * (1.0 - k) + toward.normalized() * k).normalized();
        }
        Uniforms {
            rect: px(self.rect),
            bd: px(self.backdrop_rect),
            tint: unpremultiply(s.tint),
            fill: unpremultiply(self.fill),
            shape: [radius, exponent, band, s.refraction * ppp],
            fx1: [s.blur * ppp, s.chromatic, s.brightness, s.saturation],
            fx2: [s.specular, s.border, s.shadow, s.shadow_radius * ppp],
            fx3: [
                s.shadow_offset * ppp,
                s.shadow_spread * ppp,
                self.opacity,
                srgb_out as u32 as f32,
            ],
            fx4: [light.x, light.y, max_lod, 1.0],
            glow: [
                self.illum.pos.x * ppp,
                self.illum.pos.y * ppp,
                self.illum.amount,
                s.appear,
            ],
            extra: [
                s.dim,
                self.illum.radius * ppp,
                s.magnify,
                f32::from(s.overlay),
            ],
            fx5: [s.sheen, s.specular, ppp, 0.0],
        }
    }
}

impl CallbackTrait for GlassCallback {
    fn prepare(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        screen: &ScreenDescriptor,
        encoder: &mut wgpu::CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(res) = resources.get_mut::<GlassResources>() else {
            return Vec::new();
        };
        let slot = res.alloc_slot(device, encoder, self.pass_nr);
        self.slot.store(slot, Ordering::Relaxed);
        let mut uniforms = self.uniforms(screen.pixels_per_point, res.srgb_out, res.current_lod);
        uniforms.fx4[3] = res.current_backdrop_scale;
        queue.write_buffer(
            &res.uniforms,
            SLOT_SIZE * slot as u64,
            bytemuck::bytes_of(&uniforms),
        );
        Vec::new()
    }

    fn paint(
        &self,
        _info: egui::PaintCallbackInfo,
        pass: &mut wgpu::RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(res) = resources.get::<GlassResources>() else {
            return;
        };
        let offset = (SLOT_SIZE * self.slot.load(Ordering::Relaxed) as u64) as u32;
        pass.set_pipeline(&res.pipeline);
        pass.set_bind_group(0, &res.bind_group, &[offset]);
        pass.draw(0..3, 0..1);
    }
}
