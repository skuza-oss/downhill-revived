//! DLSS scene inputs (finding 292). Take the actual GS Z surface at the same
//! boundary as the HUD-free picture. Reproject it with that picture's camera
//! and refine the motion for independently moving objects in image space.
use super::camera::{self, Camera};
use crate::device::Gpu;
use crate::native::{convert::struct_bytes, hud::Hud, scale, shared::scoped};
use std::sync::Mutex;
use wgpu::{Texture, TextureFormat as Format, TextureUsages as Usage};

const SHADER: &str = include_str!("guides.wgsl");

/// Per GS colour surface. No depth resources are allocated for Reflex alone.
#[derive(Default)]
pub(crate) struct Capture {
    z: Option<Texture>,
    camera: Option<Camera>,
    failed: bool,
}

impl Capture {
    pub(crate) fn record(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder,
                         z: Option<&Texture>, size: wgpu::Extent3d) {
        self.camera = None;
        if self.failed || !super::hud_wanted() { return; }
        let Some(camera) = camera::current() else { return };
        let Some(z) = z.filter(|z| z.format() == Format::Depth32Float && z.size() == size) else { return };
        if self.z.as_ref().is_none_or(|copy| copy.size() != size) {
            let copy = scoped(gpu, "DLSS scene Z", || {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("DLSS scene Z"), size, mip_level_count: 1, sample_count: 1,
                    dimension: wgpu::TextureDimension::D2, format: z.format(),
                    usage: Usage::COPY_DST | Usage::TEXTURE_BINDING, view_formats: &[],
                })
            });
            match copy {
                Ok(texture) => self.z = Some(texture),
                Err(e) => {
                    crate::host::log(&format!("DLSS: no scene depth: {e}"));
                    camera::disable();
                    self.failed = true;
                    return;
                }
            }
        }
        let copy = self.z.as_ref().unwrap();
        // Depth textures are copied in full. In particular, neither the lens
        // flare's Z probe nor any of the original frame's draws are altered.
        encoder.copy_texture_to_texture(z.as_image_copy(), copy.as_image_copy(), size);
        self.camera = Some(camera);
    }
}

pub(crate) struct Guides {
    pub depth: Texture,
    pub motion: Texture,
    pub jitter: [f32; 2],
    pub reset: bool,
    pub camera: Camera,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Size {
    input: [u32; 2],
    display: [u32; 2],
}

struct History {
    serial: u64,
    jitter: [f32; 2],
}

struct Groups {
    z: Texture,
    scene: Texture,
    matching: wgpu::BindGroup,
    guides: wgpu::BindGroup,
}

struct Resources {
    device: wgpu::Device,
    size: Size,
    groups: Vec<Groups>,
    attachments: [wgpu::TextureView; 3],
    samples: u32,
    depth: Texture,
    motion: Texture,
    blocks: Texture,
    previous: Texture,
    params: wgpu::Buffer,
    sampler: wgpu::Sampler,
    matching: wgpu::RenderPipeline,
    make_guides: wgpu::RenderPipeline,
    history: Option<History>,
}

fn texture(gpu: &Gpu, label: &str, size: [u32; 2], format: Format, usage: Usage) -> Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: size[0], height: size[1], depth_or_array_layers: 1 },
        mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
        format, usage: Usage::TEXTURE_BINDING | usage, view_formats: &[],
    })
}

impl Resources {
    fn new(gpu: &Gpu, size: Size) -> Result<Self, String> {
        let d = &gpu.device;
        let (matching, make_guides) = scoped(gpu, "DLSS guide pipelines", || {
            let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("DLSS guides"), source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
            let pipeline = |entry: &str, targets: &[Option<wgpu::ColorTargetState>]| {
                d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some(entry), layout: None,
                    vertex: wgpu::VertexState { module: &module, entry_point: Some("vertex_main"),
                        compilation_options: Default::default(), buffers: &[] },
                    primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some(entry),
                        compilation_options: Default::default(), targets }),
                    multiview_mask: None, cache: None,
                })
            };
            (pipeline("match_motion", &[Some(Format::Rgba16Float.into())]),
             pipeline("guides", &[Some(Format::R32Float.into()), Some(Format::Rg16Float.into())]))
        })?;
        let outputs = Usage::RENDER_ATTACHMENT | Usage::COPY_SRC;
        scoped(gpu, "DLSS guide textures", || {
            let depth = texture(gpu, "DLSS reversed depth", size.input, Format::R32Float, outputs);
            let motion = texture(gpu, "DLSS pixel motion", size.input, Format::Rg16Float, outputs);
            let blocks = texture(gpu, "DLSS object motion", size.input.map(|v| v.div_ceil(4)),
                                 Format::Rgba16Float, Usage::RENDER_ATTACHMENT);
            let attachments = [&depth, &motion, &blocks].map(|t| t.create_view(&Default::default()));
            Self {
            device: d.clone(), size, matching, make_guides, history: None,
            groups: Vec::with_capacity(4), attachments, depth, motion, blocks,
            samples: if std::env::var("DHD_DLSS_GUIDE_STATS").as_deref() == Ok("1") { 0 } else { u32::MAX },
            previous: texture(gpu, "DLSS previous scene", size.display, Format::Rgba8Unorm, Usage::COPY_DST),
            params: d.create_buffer(&wgpu::BufferDescriptor {
                label: Some("DLSS camera"), size: 128, mapped_at_creation: false,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            }),
            sampler: d.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("DLSS reprojection"), mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear, ..Default::default()
            }),
            }
        })
    }

    // Opt-in QA only. Read three scanlines asynchronously on a few frames.
    fn sample(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, serial: u64, reset: bool) {
        let [width, height] = self.size.input;
        let stride = (width * 4).next_multiple_of(256);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("DLSS guide sample"), size: stride as u64 * 6,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        for (i, t) in [&self.depth, &self.motion].into_iter().enumerate() {
            for j in 0..3u32 {
                let mut src = t.as_image_copy();
                src.origin.y = (j + 1) * height / 4;
                let layout = wgpu::TexelCopyBufferLayout {
                    offset: (stride * (3 * i as u32 + j)) as u64, bytes_per_row: Some(stride), rows_per_image: None,
                };
                encoder.copy_texture_to_buffer(src, wgpu::TexelCopyBufferInfo { buffer: &buf, layout },
                    wgpu::Extent3d { width, height: 1, depth_or_array_layers: 1 });
            }
        }
        let handle = buf.clone();
        encoder.map_buffer_on_submit(&buf, wgpu::MapMode::Read, .., move |result| {
            if result.is_err() { return; }
            let data = handle.get_mapped_range(..);
            let (mut min, mut max, mut moving) = (1.0f32, 0.0f32, 0);
            for (i, row) in data.chunks_exact(stride as usize).enumerate() {
                for pixel in row[..(width * 4) as usize].chunks_exact(4) {
                    if i < 3 {
                        let z = f32::from_le_bytes(pixel.try_into().unwrap());
                        min = min.min(z);
                        max = max.max(z);
                    } else if pixel.chunks_exact(2).any(|v| {
                        // Binary16 magnitude in [1/16 pixel, infinity).
                        let m = u16::from_le_bytes([v[0], v[1]]) & 0x7fff;
                        (0x2c00..0x7c00).contains(&m)
                    }) { moving += 1; }
                }
            }
            drop(data);
            handle.unmap();
            crate::host::log(&format!("DLSS guide sample: serial={serial} reset={reset} Z={min:.7}..{max:.7} moving={moving}/{}", width * 3));
        });
    }

    fn bindings(&self, gpu: &Gpu, scene: &Texture, depth_texture: &Texture) -> Groups {
        let view = |t: &Texture| t.create_view(&Default::default());
        let (z, color, previous, blocks) = (view(depth_texture), view(scene), view(&self.previous), view(&self.blocks));
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: self.params.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&z) },
            wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&color) },
            wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&previous) },
            wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::Sampler(&self.sampler) },
            wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&blocks) },
        ];
        let bind = |label, pipeline: &wgpu::RenderPipeline, count: usize| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label), layout: &pipeline.get_bind_group_layout(0), entries: &entries[..count],
            })
        };
        Groups {
            z: depth_texture.clone(), scene: scene.clone(),
            matching: bind("DLSS residuals", &self.matching, 5),
            guides: bind("DLSS guides", &self.make_guides, 6),
        }
    }

    fn draw(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, scene: &Texture, z: &Texture,
            params: &[f32; 32]) {
        // Keep the common alternating colour buffers' bindings, never an unbounded history.
        let index = self.groups.iter().position(|g| g.z == *z && g.scene == *scene).unwrap_or_else(|| {
            if self.groups.len() == 4 { self.groups.remove(0); }
            self.groups.push(self.bindings(gpu, scene, z));
            self.groups.len() - 1
        });
        let groups = &self.groups[index];
        let [depth, motion, blocks] = &self.attachments;
        gpu.queue.write_buffer(&self.params, 0, struct_bytes(params));
        let mut draw = |label, pipeline: &wgpu::RenderPipeline, group: &wgpu::BindGroup, attachments: &[Option<wgpu::RenderPassColorAttachment>]| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label), color_attachments: attachments,
                depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.draw(0..3, 0..1);
        };
        fn target(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
            Some(wgpu::RenderPassColorAttachment {
                view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })
        }
        draw("DLSS residuals", &self.matching, &groups.matching, &[target(blocks)]);
        draw("DLSS guides", &self.make_guides, &groups.guides, &[target(depth), target(motion)]);
        encoder.copy_texture_to_texture(scene.as_image_copy(), self.previous.as_image_copy(), scene.size());
    }
}

fn uniforms(size: Size, scale: u32, words: &[u32; 12], matrix: [f32; 16],
            jitter: [f32; 2], previous: [f32; 2], reset: bool) -> [f32; 32] {
    let mut u = [0.; 32];
    u[..16].copy_from_slice(&matrix);
    for axis in 0..2 {
        u[16 + axis] = size.input[axis] as f32;
        u[18 + axis] = size.display[axis] as f32;
        u[20 + axis] = scale::px((words[3 + axis] & 2047) as i32, scale) as f32;
        u[24 + axis] = jitter[axis];
        u[26 + axis] = previous[axis];
    }
    u[22] = scale::px(2048, scale) as f32;
    u[23] = (1u32 << words[7]) as f32;
    u[28] = if reset { 1. } else { 0. };
    u
}

pub(crate) fn prepare(gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, scene: &Texture, hud: &Hud,
                      width: u32, height: u32) -> Option<Guides> {
    static CACHE: Mutex<Option<Resources>> = Mutex::new(None);
    static FAILED: std::sync::OnceLock<()> = std::sync::OnceLock::new();
    if FAILED.get().is_some() || width == 0 || height == 0 || scene.format() != Format::Rgba8Unorm { return None; }
    let (capture, scale, words) = hud.guide_source()?;
    let (camera, z) = (capture.camera?, capture.z.as_ref()?);
    if words[7] > 1 || !camera.clip_to_prev.iter().chain(&camera.jitter).all(|x| x.is_finite()) {
        return None;
    }
    let size = Size { input: [width, height], display: [scene.width(), scene.height()] };
    let mut cache = CACHE.lock().ok()?;
    if cache.as_ref().is_none_or(|r| r.size != size || r.device != gpu.device) {
        match Resources::new(gpu, size) {
            Ok(r) => {
                crate::host::log(&format!("DLSS guides: {}x{} Z and motion from {}x{} HUD-free picture",
                                         width, height, scene.width(), scene.height()));
                *cache = Some(r);
            }
            Err(e) => {
                crate::host::log(&format!("DLSS guides unavailable: {e}"));
                camera::disable();
                let _ = FAILED.set(());
                return None;
            }
        }
    }
    let r = cache.as_mut()?;
    let jitter = std::array::from_fn(|i| camera.jitter[i] * size.input[i] as f32 / size.display[i] as f32);
    let previous = r.history.as_ref().filter(|h| h.serial.wrapping_add(1) == camera.serial && !camera.reset);
    let reset = previous.is_none();
    let params = uniforms(size, scale, &words, camera.clip_to_prev, jitter,
                          previous.map_or(jitter, |h| h.jitter), reset);
    r.draw(gpu, encoder, scene, z, &params);
    r.samples = r.samples.saturating_add(1);
    if matches!(r.samples, 2 | 30 | 120 | 360) {
        r.sample(gpu, encoder, camera.serial, reset);
    }
    r.history = Some(History { serial: camera.serial, jitter });
    Some(Guides { depth: r.depth.clone(), motion: r.motion.clone(), jitter, reset, camera })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scanout_alignment_and_shader() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module).unwrap();
        let size = Size { input: [512, 448], display: [768, 672] };
        let mut words = [0; 12];
        words[3] = 2048 + 5;
        words[4] = 4;
        words[7] = 1;
        let u = uniforms(size, scale::QUARTERS | 6, &words, [0.; 16], [0.25, -0.5], [0.; 2], true);
        assert_eq!(&u[16..24], &[512., 448., 768., 672., 7., 6., 3072., 2.]);
        assert_eq!(&u[24..29], &[0.25, -0.5, 0., 0., 1.]);
    }

    #[test]
    #[ignore = "requires a native GPU"]
    fn depth_motion_and_history_reset() {
        let gpu = Gpu::create(&crate::device::DeviceOptions {
            dxc_path: std::env::var("DHDR_TEST_DXC").ok(), ..Default::default()
        }).unwrap();
        let size = Size { input: [64, 64], display: [64, 64] };
        let mut r = Resources::new(&gpu, size).unwrap();
        let scene = texture(&gpu, "test scene", size.input, Format::Rgba8Unorm, Usage::COPY_SRC | Usage::COPY_DST);
        let source = texture(&gpu, "GS Z", size.input, Format::Depth32Float, Usage::RENDER_ATTACHMENT | Usage::COPY_SRC);
        let z = texture(&gpu, "copy", size.input, Format::Depth32Float, Usage::COPY_DST);
        let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: 512, usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Reprojection shifts x by depth * 16 and y by 4, in current-to-previous pixels.
        let mut m = [0.; 16];
        for i in [0, 5, 10, 15] { m[i] = 1.; }
        m[8] = 0.5;
        m[13] = -0.125;
        for reset in [true, false] {
            let mut e = gpu.device.create_command_encoder(&Default::default());
            drop(e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("test Z"), color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &source.create_view(&Default::default()), stencil_ops: None,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.25), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
            }));
            e.copy_texture_to_texture(source.as_image_copy(), z.as_image_copy(), source.size());
            r.draw(&gpu, &mut e, &scene, &z, &uniforms(size, 1, &[0; 12], m, [0.25, -0.5], [0.; 2], reset));
            for (texture, offset) in [(&r.depth, 0), (&r.motion, 256)] {
                let layout = wgpu::TexelCopyBufferLayout { offset, bytes_per_row: Some(256), rows_per_image: None };
                e.copy_texture_to_buffer(texture.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &read, layout },
                    wgpu::Extent3d { width: 64, height: 1, depth_or_array_layers: 1 });
            }
            gpu.queue.submit([e.finish()]);
            read.map_async(wgpu::MapMode::Read, .., |v| v.unwrap());
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = read.get_mapped_range(..);
            for word in bytes[..256].chunks_exact(4) { assert_eq!(word, &0.25f32.to_le_bytes()); }
            // IEEE binary16 4.0 = 0x4400. Projection jitter must not leak into motion.
            for word in bytes[256..].chunks_exact(2) {
                assert_eq!(word, &(if reset { 0u16 } else { 0x4400 }).to_le_bytes());
            }
            drop(bytes);
            read.unmap();
        }
    }
}
