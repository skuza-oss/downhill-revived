//! Scale the HUD-free input to DLSS and restore the game's HUD after enhancement.
use crate::device::Gpu;
use std::sync::{Arc, Mutex};

const SHADER: &str = include_str!("composite_hud.wgsl");

struct Pipelines {
    device: wgpu::Device,
    resample: wgpu::ComputePipeline,
    overlay: wgpu::ComputePipeline,
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
}

impl Pipelines {
    fn get(device: &wgpu::Device) -> Arc<Self> {
        // The game has one device. GPU tests can create their own in the same process.
        static CACHE: Mutex<Option<Arc<Pipelines>>> = Mutex::new(None);
        let mut cache = CACHE.lock().unwrap();
        if let Some(p) = cache.as_ref().filter(|p| p.device == *device) {
            return Arc::clone(p);
        }
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("DLSS scaling and HUD"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = |label, entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: None,
                module: &shader,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let sampler = |filter| device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("DLSS scaling"),
            mag_filter: filter,
            min_filter: filter,
            ..Default::default()
        });
        let p = Arc::new(Self {
            device: device.clone(),
            resample: pipeline("DLSS resample", "resample"),
            overlay: pipeline("DLSS HUD", "overlay"),
            linear: sampler(wgpu::FilterMode::Linear),
            nearest: sampler(wgpu::FilterMode::Nearest),
        });
        *cache = Some(Arc::clone(&p));
        p
    }
}

fn dispatch(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    dest: &wgpu::Texture,
    entries: &[wgpu::BindGroupEntry<'_>],
) {
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("DLSS composite"),
        layout: &pipeline.get_bind_group_layout(0),
        entries,
    });
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("DLSS composite"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.dispatch_workgroups(dest.width().div_ceil(8), dest.height().div_ceil(8), 1);
}

fn view(binding: u32, v: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(v) }
}

pub(super) fn resample(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    source: &wgpu::Texture,
    dest: &wgpu::Texture,
) {
    let p = Pipelines::get(&gpu.device);
    dispatch(gpu, encoder, &p.resample, dest, &[
        view(0, &source.create_view(&Default::default())),
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&p.linear) },
        view(2, &dest.create_view(&Default::default())),
    ]);
}

pub(super) fn overlay(
    gpu: &Gpu,
    encoder: &mut wgpu::CommandEncoder,
    original: &wgpu::Texture,
    scene: &wgpu::Texture,
    enhanced: &wgpu::Texture,
    dest: &wgpu::Texture,
    sharp: bool,
) {
    debug_assert_eq!(original.size(), scene.size());
    debug_assert_eq!(enhanced.size(), dest.size());
    let p = Pipelines::get(&gpu.device);
    let sampler = if sharp { &p.nearest } else { &p.linear };
    dispatch(gpu, encoder, &p.overlay, dest, &[
        view(0, &original.create_view(&Default::default())),
        wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        view(2, &dest.create_view(&Default::default())),
        view(3, &scene.create_view(&Default::default())),
        view(4, &enhanced.create_view(&Default::default())),
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_composite_shader() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module).unwrap();
    }

    #[test]
    #[ignore = "requires a native GPU"]
    fn gpu_scales_and_restores_only_the_protected_hud() {
        let gpu = Gpu::create(&crate::device::DeviceOptions {
            dxc_path: std::env::var("DHDR_TEST_DXC").ok(),
            ..Default::default()
        }).unwrap();
        let texture = |width, height, data: &[u8]| {
            use wgpu::TextureUsages as U;
            let size = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
            let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: None, size, mip_level_count: 1, sample_count: 1,
                dimension: wgpu::TextureDimension::D2, format: wgpu::TextureFormat::Rgba8Unorm,
                usage: if data.is_empty() { U::STORAGE_BINDING | U::COPY_SRC }
                       else { U::TEXTURE_BINDING | U::COPY_DST },
                view_formats: &[],
            });
            if !data.is_empty() {
                gpu.queue.write_texture(t.as_image_copy(), data, wgpu::TexelCopyBufferLayout {
                    offset: 0, bytes_per_row: Some(width * 4), rows_per_image: None,
                }, size);
            }
            t
        };
        // A single blue step at (2, 0) protects columns 1..=3 in both rows.
        // The alpha-only difference at the left edge must not reach Warp.
        let mut pixels: Vec<u8> = (0..10).flat_map(|i| [20 + i % 5 * 40, 12 + i / 5 * 80, 17, 255]).collect();
        let original = texture(5, 2, &pixels);
        pixels[2 * 4 + 2] -= 1;
        pixels[3] = 0;
        let scene = texture(5, 2, &pixels);
        let background = [23, 31, 219, 197];
        let enhanced = texture(10, 3, &background.repeat(30));
        let scaled = texture(10, 3, &[]);
        let small = texture(1, 1, &[]);
        let sharp = texture(10, 3, &[]);
        let smooth = texture(10, 3, &[]);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        resample(&gpu, &mut encoder, &original, &scaled);
        resample(&gpu, &mut encoder, &original, &small);
        overlay(&gpu, &mut encoder, &original, &scene, &enhanced, &sharp, true);
        overlay(&gpu, &mut encoder, &original, &scene, &enhanced, &smooth, false);
        let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None, size: 10 * 256, mapped_at_creation: false,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        });
        for (row, t) in [(0, &scaled), (3, &sharp), (6, &smooth), (9, &small)] {
            let layout = wgpu::TexelCopyBufferLayout {
                offset: row * 256, bytes_per_row: Some(256), rows_per_image: None,
            };
            encoder.copy_texture_to_buffer(t.as_image_copy(), wgpu::TexelCopyBufferInfo { buffer: &buf, layout }, t.size());
        }
        gpu.queue.submit([encoder.finish()]);
        buf.map_async(wgpu::MapMode::Read, .., |v| v.unwrap());
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buf.get_mapped_range(..);
        let pixel = |x: usize, y: usize| &bytes[y * 256 + x * 4..y * 256 + x * 4 + 4];
        assert_eq!(pixel(0, 9), [100, 52, 17, 255]);
        for y in 0..3 {
            for x in 0..10 {
                let linear = [(10 + x as u8 * 20).clamp(20, 180), 12 + y as u8 * 40, 17, 255];
                let nearest = [20 + x as u8 / 2 * 40, if y == 0 { 12 } else { 92 }, 17, 255];
                let hud = (2..8).contains(&x);
                assert_eq!(pixel(x, y), linear, "resample at {x},{y}");
                assert_eq!(pixel(x, y + 3), if hud { nearest } else { background }, "sharp at {x},{y}");
                assert_eq!(pixel(x, y + 6), if hud { linear } else { background }, "smooth at {x},{y}");
            }
        }
    }
}
