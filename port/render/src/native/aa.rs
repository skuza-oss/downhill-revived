//! Optional spatial anti-aliasing at the final output resolution. The normal present
//! pass (including direct scanout and any warp) targets color, then the last AA
//! pass writes the acquired frame and draws the touch overlay at full sharpness.
//! No extra GPU objects, submits or passes with AA off.
use crate::device::Gpu;
use super::shared::scoped;
use wgpu::{TextureFormat, TextureView};

const FXAA: &str = include_str!("aa/fxaa.wgsl");
const EDGES: &str = include_str!("aa/smaa-edges-luma.wgsl");
const WEIGHTS: &str = include_str!("aa/smaa-weights.wgsl");
const BLEND: &str = include_str!("aa/smaa-blend.wgsl");

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode { Off, Fxaa, Smaa }

pub(super) struct Filter {
    mode: Mode,
    resources: Option<Resources>,
}

impl Filter {
    pub fn new() -> Self {
        let mode = match std::env::var("DHD_AA").as_deref() {
            Ok("fxaa") => Mode::Fxaa,
            Ok("smaa") => Mode::Smaa,
            _ => Mode::Off,
        };
        Self { mode, resources: None }
    }

    pub fn prepare(&mut self, gpu: &Gpu, w: u32, h: u32, format: TextureFormat) -> Option<&Resources> {
        if self.mode == Mode::Off { return None; }
        if self.resources.as_ref().is_none_or(|r| r.size != (w, h, format)) {
            self.resources = None;
            match Resources::new(gpu, w, h, format, self.mode) {
                Ok(r) => self.resources = Some(r),
                Err(e) => {
                    crate::host::log(&format!("gs: {:?} disabled for this session: {e}", self.mode));
                    self.mode = Mode::Off;
                }
            }
        }
        self.resources.as_ref()
    }
}

pub(super) struct Resources {
    size: (u32, u32, TextureFormat),
    pub color: TextureView,
    // Each intermediate pass owns the render target bound as input by its successor.
    intermediate: Vec<(Pass, TextureView)>,
    resolve: Pass,
}

impl Resources {
    fn new(gpu: &Gpu, w: u32, h: u32, format: TextureFormat, mode: Mode) -> Result<Self, String> {
        let target = |label, format| scoped(gpu, label, || {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT
                    | if cfg!(test) { wgpu::TextureUsages::COPY_DST } else { wgpu::TextureUsages::empty() },
                view_formats: &[],
            }).create_view(&Default::default())
        });
        let color = target("AA picture", format)?;
        let mut intermediate = Vec::new();
        let resolve = if mode == Mode::Smaa {
            let edges = target("SMAA edges", TextureFormat::Rg8Unorm)?;
            let weights = target("SMAA weights", TextureFormat::Rgba8Unorm)?;
            let area = lookup(gpu, include_bytes!("aa/area.png"), 160, 560)?;
            let search = lookup(gpu, include_bytes!("aa/search.png"), 64, 16)?;
            let edge_pass = Pass::new(gpu, "SMAA edges", EDGES, TextureFormat::Rg8Unorm, &[&color], true)?;
            let weight_pass = Pass::new(gpu, "SMAA weights", WEIGHTS, TextureFormat::Rgba8Unorm,
                                        &[&edges, &area, &search], false)?;
            let blend = Pass::new(gpu, "SMAA blend", BLEND, format, &[&color, &weights], false)?;
            intermediate.push((edge_pass, edges));
            intermediate.push((weight_pass, weights));
            blend
        } else {
            Pass::new(gpu, "FXAA", FXAA, format, &[&color], false)?
        };
        crate::host::log(&format!("gs: {mode:?} at {w}x{h}"));
        Ok(Self { size: (w, h, format), color, intermediate, resolve })
    }

    pub fn draw<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, target: &TextureView) -> wgpu::RenderPass<'a> {
        for (pass, view) in &self.intermediate {
            drop(pass.draw(encoder, view));
        }
        self.resolve.draw(encoder, target)
    }
}

/// The reference tables are top-left, raw data. Do not apply an sRGB conversion.
fn lookup(gpu: &Gpu, bytes: &[u8], width: u32, height: u32) -> Result<TextureView, String> {
    let mut pixels = vec![0; (width * height * 4) as usize];
    crate::png_decode::decode(bytes, &mut pixels, width, height, 255)?;
    scoped(gpu, "SMAA lookup", || {
        let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("SMAA lookup"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(texture.as_image_copy(), &pixels, wgpu::TexelCopyBufferLayout {
            offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None,
        }, size);
        texture.create_view(&Default::default())
    })
}

struct Pass {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    label: &'static str,
}

fn source(fragment: &str) -> String {
    format!("{}\n{fragment}", include_str!("aa/fullscreen.wgsl"))
}

impl Pass {
    fn new(gpu: &Gpu, label: &'static str, fragment: &str, format: TextureFormat,
           inputs: &[&TextureView], point: bool) -> Result<Self, String> {
        let d = &gpu.device;
        let pipeline = scoped(gpu, label, || {
            let module = d.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label), source: wgpu::ShaderSource::Wgsl(source(fragment).into()),
            });
            d.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label), layout: None,
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vertexMain"),
                    compilation_options: Default::default(), buffers: &[] },
                primitive: Default::default(), depth_stencil: None, multisample: Default::default(),
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fragmentMain"),
                    compilation_options: Default::default(), targets: &[Some(format.into())] }),
                multiview_mask: None, cache: None,
            })
        })?;
        let group = scoped(gpu, label, || {
            let filter = if point { wgpu::FilterMode::Nearest } else { wgpu::FilterMode::Linear };
            let sampler = d.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label), min_filter: filter, mag_filter: filter, ..Default::default()
            });
            let mut entries = vec![wgpu::BindGroupEntry {
                binding: 0, resource: wgpu::BindingResource::Sampler(&sampler),
            }];
            entries.extend(inputs.iter().enumerate().map(|(i, view)| wgpu::BindGroupEntry {
                binding: i as u32 + 1, resource: wgpu::BindingResource::TextureView(view),
            }));
            d.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(label), layout: &pipeline.get_bind_group_layout(0), entries: &entries,
            })
        })?;
        Ok(Self { pipeline, group, label })
    }

    fn draw<'a>(&self, encoder: &'a mut wgpu::CommandEncoder, view: &TextureView) -> wgpu::RenderPass<'a> {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(self.label),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view, depth_slice: None, resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None, timestamp_writes: None, occlusion_query_set: None, multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
        pass
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_all_stages_and_lookup_tables() {
        for fragment in [FXAA, EDGES, WEIGHTS, BLEND] {
            let wgsl = source(fragment);
            let module = naga::front::wgsl::parse_str(&wgsl)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&wgsl)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
                .validate(&module).unwrap();
        }
        assert_eq!(crate::png_decode::size(include_bytes!("aa/area.png")).unwrap(), (160, 560));
        assert_eq!(crate::png_decode::size(include_bytes!("aa/search.png")).unwrap(), (64, 16));
    }

    #[test]
    #[ignore = "requires a native GPU"]
    fn diagonal_is_smoothed_and_flat_regions_unchanged() {
        let gpu = Gpu::create(&crate::device::DeviceOptions {
            dxc_path: std::env::var("DHDR_TEST_DXC").ok(),
            ..Default::default()
        }).unwrap();
        let size = wgpu::Extent3d { width: 128, height: 64, depth_or_array_layers: 1 };
        let layout = wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(512), rows_per_image: None };
        let pixels: Vec<u8> = (0..128 * 64).flat_map(|i| {
            let value = if i % 128 > 32 + (i / 128) * 2 / 3 { 255 } else { 0 };
            [value, value, value, 255]
        }).collect();
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: pixels.len() as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
        });
        for mode in [Mode::Fxaa, Mode::Smaa] {
            let format = TextureFormat::Rgba8Unorm;
            let aa = Resources::new(&gpu, size.width, size.height, format, mode).unwrap();
            let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None, size, mip_level_count: 1, sample_count: 1, dimension: wgpu::TextureDimension::D2,
                format, usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            gpu.queue.write_texture(aa.color.texture().as_image_copy(), &pixels, layout, size);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            drop(aa.draw(&mut encoder, &target.create_view(&Default::default())));
            encoder.copy_texture_to_buffer(target.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout }, size);
            gpu.queue.submit([encoder.finish()]);
            buf.map_async(wgpu::MapMode::Read, .., |v| v.unwrap());
            gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = buf.get_mapped_range(..);
            let mixed = bytes.chunks_exact(4).filter(|pixel| (1..255).contains(&pixel[0])).count();
            eprintln!("{mode:?}: {mixed} mixed pixels");
            assert!(mixed > 20 && mixed < 500);
            for row in bytes.chunks_exact(512) {
                assert_eq!(&row[0..4], &[0, 0, 0, 255]);
                assert_eq!(&row[508..], &[255; 4]);
            }
            drop(bytes);
            buf.unmap();
        }
    }
}
