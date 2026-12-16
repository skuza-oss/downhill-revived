//! The native picture: the command loop, draw passes, submit (task N6).
//!
//! As the retired `gpu_wgpu_native.inc`'s (last at render/rust 3882d5576) native_picture /
//! native_render / native_draw_passes /
//! native_begin_pass / native_end_pass / native_set_pipeline / native_submit (the plan's
//! `:193-224,657-831`, now `:250-280,445-451,718-896,1561-1589`): `arenas.reserve` first, then
//! each command in order:
//! - ALPHA_UPLOAD, IMPORT, COPY: surfaces.rs's `transfer`, which counts them (an IMPORT or COPY
//!   on a surface without a texture, or an IMPORT on a Z surface, is skipped here, as in C);
//! - DRAW: the pass stays open while draws keep their target and Z surface (pass reuse); the
//!   texture is a surface (a copy in the scratch texture when it is the target), a replacement, a
//!   decoded texture or a conversion (run again whenever the conversion index changes); the draw
//!   is one draw (no As, or dual-source blending), or RGB with As / 128 then the alpha channel
//!   alone, the second in reverse triangle order for GREATER with Z writes;
//!
//! then the vertices, the scanout (or the movie frame; scanout.rs) and one submit. The counts go
//! to `DhdrPictureResult`.
//!
//! Surfaces as the picture sees them (depth, scale, texture size) come from the picture's
//! snapshot (`Picture::surfaces`, taken after C made or grew every surface through
//! `dhdr_native_surface`); a surface "has a texture" when its size there is not 0 x 0.
//!
//! The encoder: `Pass::encoder` opens one when none is open, so work recorded between pictures
//! (surfaces.rs growing a surface in `dhdr_native_surface`) goes into the encoder the next
//! picture continues and submits, before its draws, as in C where surfaces grow inside
//! native_render. Everything that records outside a draw pass (copies, uploads, conversions,
//! blits, scanout) takes the encoder through `Pass::encoder`, which ends the open pass first.
//!
//! From surfaces.rs (N4) it uses `Surfaces::{prepare, transfer, group, sample_target, get}`,
//! lending them the picture's encoder (with the draw pass ended), the arenas and the layouts
//! through a `Kit`; the grown surfaces' old contents go into the new textures (`prepare`) right
//! after `arenas.reserve`, before the commands, as C's native_prepare_surfaces. From N3 it uses
//! `Tex::group`, `Tex::view` and `NativeShared`'s dummies; from N5 `Converts::run` and
//! `Display::{scanout, movie, size}`.
//!
//! Referee: native_replay on the transfers traces, dual and no-dual (N6).
use crate::abi::*;
use crate::device::Gpu;
use crate::native::arenas::Arenas;
use crate::native::convert::{ConvertObjects, ConvertSource};
use crate::native::scale;
use crate::native::scanout::ScanoutObjects;
use crate::native::pipelines::{gputimes, without_kept_colour, MESH, MESH_TWO_SIDED, SPEC_SHIFT, TEXELS, TEXEL_SCALE_SHIFT, VARIANT_ALPHA_ONLY, VARIANT_DUAL, VARIANT_PLAIN, VARIANT_RGB_A128};
use crate::native::shared::NativeShared;
use crate::native::surfaces::Kit;
use crate::native::{Native, Picture};
use std::collections::HashSet;
#[path = "gpu_timing.rs"]
mod gpu_timing;

/// A picture's first encoder finished off the render thread (finding 195).
///
/// wgpu replays an encoder's recorded passes into the backend's commands inside `finish`, on the
/// calling thread and under a read lock only; on a phone that replay is the largest part of a race
/// picture (5.7 of the render thread's 13 ms at the race start on the throttled Mi 11i, on a little
/// core). So a large picture is recorded into two encoders (`cut_point`): the first is handed to
/// this helper thread, which finishes it while the render thread records, uploads and finishes the
/// second, and the picture's submit gives the queue both, in order. The cut is made where a pass
/// ends and another begins, so the GPU runs the same passes. Not in the browser, which has no
/// threads: one encoder there.
#[cfg(not(target_arch = "wasm32"))]
mod finisher {
    use std::sync::mpsc::{channel, Receiver, Sender};

    struct Helper {
        jobs: Sender<(wgpu::CommandEncoder, cores::Mask)>,
        done: Receiver<wgpu::CommandBuffer>,
    }

    /// The helper thread (made at the first cut) and the encoders it holds.
    #[derive(Default)]
    pub struct Finisher {
        helper: Option<Helper>,
        /// The thread could not be made (said once): pictures stay in one encoder.
        failed: bool,
        pending: usize,
    }

    impl Finisher {
        /// Encoders handed over and not taken back yet.
        pub fn pending(&self) -> usize {
            self.pending
        }

        /// Hands `encoder` to the helper thread to finish; gives it back when there is no helper.
        pub fn send(&mut self, encoder: wgpu::CommandEncoder) -> Result<(), wgpu::CommandEncoder> {
            if self.helper.is_none() && !self.failed {
                self.helper = Helper::start();
                self.failed = self.helper.is_none();
            }
            let Some(helper) = self.helper.as_ref() else { return Err(encoder) };
            match helper.jobs.send((encoder, cores::mine())) {
                Ok(()) => {
                    self.pending += 1;
                    Ok(())
                }
                Err(back) => {
                    self.helper = None;
                    self.failed = true;
                    Err(back.0 .0)
                }
            }
        }

        /// The command buffers of the encoders handed over since the last call, in that order
        /// (waits for the helper), followed by `last`.
        pub fn take(&mut self, last: wgpu::CommandBuffer) -> Vec<wgpu::CommandBuffer> {
            let mut all = Vec::with_capacity(self.pending + 1);
            for _ in 0..self.pending {
                match self.helper.as_ref().map(|h| h.done.recv()) {
                    Some(Ok(commands)) => all.push(commands),
                    // its commands are part of the picture: never carry on without them
                    _ => crate::guard::fatal("dhd_render: the encoder thread ended while it held a picture's encoder"),
                }
            }
            self.pending = 0;
            all.push(last);
            all
        }
    }

    impl Helper {
        fn start() -> Option<Helper> {
            let (jobs, inbox) = channel::<(wgpu::CommandEncoder, cores::Mask)>();
            let (outbox, done) = channel();
            let spawned = std::thread::Builder::new().name("dhd-encode".into()).spawn(move || {
                let mut placed = cores::Mask::default();
                // Ends when the Finisher (the sender) is dropped.
                while let Ok((encoder, mask)) = inbox.recv() {
                    cores::follow(&mask, &mut placed);
                    if outbox.send(encoder.finish()).is_err() {
                        break;
                    }
                }
            });
            match spawned {
                Ok(_) => Some(Helper { jobs, done }),
                Err(e) => {
                    crate::host::log(&format!("gs native: no encoder thread ({e}); a picture stays in one encoder"));
                    None
                }
            }
        }
    }

    /// The helper runs on the cores the render thread is allowed on. On Android the host keeps the
    /// render thread off a phone's one or two big cores, which the game and VU threads need (finding
    /// 149, android_perf.c), and places it again every few fields; the helper has no name there, so
    /// each encoder comes with the render thread's mask and the helper takes it when it changed.
    #[cfg(target_os = "android")]
    mod cores {
        /// A cpu_set_t (1024 CPUs).
        pub type Mask = [u64; 16];

        extern "C" {
            fn sched_getaffinity(pid: i32, size: usize, mask: *mut u64) -> i32;
            fn sched_setaffinity(pid: i32, size: usize, mask: *const u64) -> i32;
        }

        /// The calling thread's allowed cores (all zero when the system does not say).
        pub fn mine() -> Mask {
            let mut mask = Mask::default();
            // SAFETY: the mask is `size` writable bytes; pid 0 is the calling thread.
            if unsafe { sched_getaffinity(0, std::mem::size_of::<Mask>(), mask.as_mut_ptr()) } != 0 {
                mask = Mask::default();
            }
            mask
        }

        /// Puts the calling thread on `mask`'s cores when that is not where it was put last.
        pub fn follow(mask: &Mask, placed: &mut Mask) {
            if mask != placed && mask.iter().any(|&w| w != 0) {
                // SAFETY: the mask is `size` readable bytes; pid 0 is the calling thread.
                unsafe { sched_setaffinity(0, std::mem::size_of::<Mask>(), mask.as_ptr()) };
                *placed = *mask;
            }
        }
    }

    /// Elsewhere no thread is placed: nothing to follow.
    #[cfg(not(target_os = "android"))]
    mod cores {
        #[derive(Clone, Copy, Default)]
        pub struct Mask;
        pub fn mine() -> Mask {
            Mask
        }
        pub fn follow(_mask: &Mask, _placed: &mut Mask) {}
    }
}

/// What a command adds to its encoder's work, in draw commands (finding 195): one for a draw, and
/// `PASS_DRAWS` more when a pass ends and another begins with it (a draw into another target or Z
/// surface than the draw before it; a transfer). `last`: the draw pass open before the command.
/// An estimate from the commands alone: it places the cut, nothing else.
fn encode_work(k: &DhdrCommand, last: &mut Option<(i32, i32)>) -> usize {
    /// A pass's begin and end, in draws. A race picture is one scene pass of 300 to 400 draws, then
    /// some thirty short passes with 50 draws between them, and finishing those takes wgpu and the
    /// driver longer than the scene: on Direct3D 12 twice as long; on the throttled Mi 11i (Vulkan)
    /// weights of 5, 12 and 27 were timed, and 27 gave the two parts the same time mid-race (2.7
    /// and 2.8 ms) and the most fields a second in every scene.
    const PASS_DRAWS: usize = 27;
    if k.kind != DHDR_CMD_DRAW {
        *last = None;
        return PASS_DRAWS;
    }
    if k.count == 0 {
        return 0;
    }
    let pass = Some((k.target as i32, k.depth as i32));
    let begins = *last != pass;
    *last = pass;
    1 + if begins { PASS_DRAWS } else { 0 }
}

/// The work (`encode_work`) after which a picture of `draws` draw commands and `work` in all is cut
/// (`Pass::cut`) at the next pass that begins: `DHD_ENCODE_CUT` percent of it, 60 unless set (the
/// helper starts when the render thread is still recording, so the larger part is its; 0: never,
/// for a comparison). Only where a pass ends anyway: a cut inside the scene pass adds a pass (the
/// target stored and loaded again: 0.3 to 0.5 ms more of GPU a frame on the Mi 11i) and left the
/// helper a third of the work. None: not cut (a small picture, 0, the browser); a picture without
/// such a boundary stays in one encoder.
///
/// Not on Arm's Mali GPUs unless `DHD_ENCODE_CUT` asks (finding 198): the Redmi 9's Mali-G52 (driver
/// r26p0) loses its device within the first minute of every start whose pictures are cut (at the
/// title or entering the Bike Shop; five of five full routes, none with one encoder), and no other
/// Mali has run the cut.
fn cut_point(draws: usize, work: usize, vendor: u32) -> Option<usize> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        /// A picture of fewer draw commands than this stays in one encoder: handing a part over
        /// costs a wake-up, and the menus' pictures are finished in well under a millisecond.
        const CUT_MIN_DRAWS: usize = 96;
        thread_local! {
            static ASKED: Option<usize> = std::env::var("DHD_ENCODE_CUT").ok().and_then(|v| v.trim().parse().ok())
                .map(|v: usize| v.min(95));
        }
        let asked = ASKED.with(|p| *p);
        let mali = vendor == crate::device::VENDOR_ARM;
        if mali && asked.is_none() {
            static SAID: std::sync::Once = std::sync::Once::new();
            SAID.call_once(|| crate::host::log("gs native: a picture stays in one encoder on this GPU (Mali)"));
        }
        let percent = asked.unwrap_or(if mali { 0 } else { 60 });
        (percent != 0 && draws >= CUT_MIN_DRAWS).then(|| work * percent / 100)
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (draws, work, vendor);
        None
    }
}

/// D3D11's SRC_ALPHA and INV_SRC_ALPHA (native_core.inc's BLEND_SA, BLEND_ISA).
const BLEND_SA: u32 = 5;
const BLEND_ISA: u32 = 6;
/// D3D11's BLEND_FACTOR and INV_BLEND_FACTOR (pipelines.rs's `blend_factor`: the blend constant).
const BLEND_FACTOR: u32 = 14;
const BLEND_INV_FACTOR: u32 = 15;

/// The picture's encoder and the open render pass's state (target, depth, pipeline) between
/// commands, and the picture's counts.
pub struct Pass {
    encoder: Option<wgpu::CommandEncoder>,
    /// The picture's encoder cut off earlier, being finished on the helper thread (`cut`).
    #[cfg(not(target_arch = "wasm32"))]
    finisher: finisher::Finisher,
    timing: gpu_timing::Timing,
    /// The open draw pass (`forget_lifetime`: it holds the encoder until dropped, so it is always
    /// ended before the encoder is used or finished).
    pass: Option<wgpu::RenderPass<'static>>,
    /// The open pass's target and Z surface (-1: none); -2 when no pass is open.
    target: i32,
    depth: i32,
    /// The cache key of the pipeline set in the open pass (native_set_pipeline's pass_pipe).
    pipe: Option<u64>,
    /// The picture's counts (shown and the display size are filled at the end).
    drawn: DhdrPictureResult,
    /// Keys whose pipeline failed, reported once.
    failed: HashSet<u64>,
    /// What the open pass has set, so a draw sets only what changed (in the browser each WebGPU
    /// call is a call out to JavaScript; the blend constant builds a JS object). WebGPU keeps
    /// all of these for the rest of the pass, across pipeline changes. Cleared with the pass.
    state: PassState,
    /// The picture's last draw constants and their offset in the draw constants arena: a draw with
    /// the same bytes binds that offset again instead of a new copy (the arena is written once, at
    /// the submit, and nothing in it is overwritten during the picture).
    constants: Option<(DhdrNativeConstants, u32)>,
    /// A draw not issued yet (first vertex, count, its DHD_GPU_STATS kind): see `draw`.
    pending: Option<(u32, u32, u32)>,
    /// The next draw's DHD_GPU_STATS kind (`gpu_stats::class`).
    class: u32,
    #[cfg(not(target_arch = "wasm32"))]
    stats: crate::native::gpu_stats::Stats,
    /// The picture is indexed (`dhdr_native_picture_indexed`): a draw's first and count are
    /// indices into the index buffer, which every draw pass binds.
    indexed: bool,
}

/// The state set in the open draw pass (see `Pass::state`); None: not set yet.
#[derive(Default)]
struct PassState {
    /// The viewport's size (always at 0, 0 with depth 0..1).
    viewport: Option<[u32; 2]>,
    scissor: Option<[u32; 4]>,
    /// The blend constant's GS value (blend_fix: all four channels are blend_fix / 128).
    blend: Option<u32>,
    /// Group 0's dynamic offset (the group is the draw constants arena's: arenas.rs `draw_group`).
    offset: Option<u32>,
    /// Group 1, the draw's texture.
    group: Option<wgpu::BindGroup>,
    /// The union of the pass's draws' scissors (left, top, right, bottom) and its draw commands
    /// (DHD_PASS_TRACE).
    area: Option<[u32; 4]>,
    draws: u32,
    /// The union of the draws' vertex bounds inside their scissors, and the draws with a Z surface
    /// (DHD_PASS_TRACE only).
    bounds: Option<[u32; 4]>,
    zdraws: u32,
    /// The surfaces the pass's draws read (as textures, or through conversions), one bit each.
    reads: u64,
}

/// The pixels draw `first..first + count` of `vertices` (through `indices` when given) can touch: its
/// vertices' bounding box at scale code `code`, one pixel wider, cut to the scissor (left, top, width, height);
/// left, top, right, bottom. DHD_PASS_TRACE.
fn draw_bounds(vertices: &[DhdrVertex], indices: Option<&[u32]>, first: u32, count: u32, code: u32,
               scissor: [u32; 4]) -> Option<[u32; 4]> {
    let (mut l, mut t, mut r, mut b) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for i in first..first.saturating_add(count) {
        let v = match indices {
            Some(ix) => ix.get(i as usize).and_then(|&j| vertices.get(j as usize)),
            None => vertices.get(i as usize),
        }?;
        l = l.min(v.x); t = t.min(v.y); r = r.max(v.x); b = b.max(v.y);
    }
    let s = scale::factor(code);
    let clip = |v: f32, lo: u32, hi: u32| (v.max(lo as f32).min(hi as f32)) as u32;
    let [x, y, w, h] = scissor;
    let (l, t) = (clip((l * s).floor() - 1.0, x, x + w), clip((t * s).floor() - 1.0, y, y + h));
    let (r, b) = (clip((r * s).ceil() + 1.0, x, x + w), clip((b * s).ceil() + 1.0, y, y + h));
    (r > l && b > t).then_some([l, t, r, b])
}

impl Pass {
    pub fn new() -> Pass {
        Pass {
            encoder: None,
            #[cfg(not(target_arch = "wasm32"))]
            finisher: finisher::Finisher::default(),
            pass: None,
            timing: gpu_timing::Timing::default(),
            target: -2,
            depth: -2,
            pipe: None,
            drawn: DhdrPictureResult::default(),
            failed: HashSet::new(),
            state: PassState::default(),
            constants: None,
            pending: None,
            class: 0,
            #[cfg(not(target_arch = "wasm32"))]
            stats: crate::native::gpu_stats::Stats::new(),
            indexed: false,
        }
    }

    /// native_end_pass: ends the open draw pass, if any.
    pub fn end(&mut self) {
        self.end_reason("encoder/submit");
    }

    fn end_reason(&mut self, reason: &str) {
        self.flush();
        if let Some(pass) = self.pass.take() {
            if pass_trace::on() {
                let [l, t, r, b] = self.state.area.unwrap_or([0; 4]);
                let [bl, bt, br, bb] = self.state.bounds.unwrap_or([0; 4]);
                pass_trace::event(&format!("{reason} area={l},{t},{}x{} bounds={bl},{bt},{}x{} draws={} zdraws={} reads={:x}",
                                           r - l, b - t, br - bl, bb - bt, self.state.draws, self.state.zdraws,
                                           self.state.reads), self.target, self.depth);
            }
            drop(pass);
            self.target = -2;
            self.depth = -2;
            self.pipe = None;
            self.state = PassState::default();
        }
    }

    /// The constants' offset in the draw constants arena: the last draw's when the bytes are the
    /// same, else a new copy (`Arenas::draw_constants`).
    fn constants(&mut self, arenas: &mut Arenas, c: &DhdrNativeConstants) -> u32 {
        if let Some((last, offset)) = &self.constants {
            if constant_bytes(last) == constant_bytes(c) {
                return *offset;
            }
        }
        let offset = arenas.draw_constants(constant_bytes(c));
        rstat::tally(rstat::COPIES, 1);
        self.constants = Some((*c, offset));
        offset
    }

    /// The viewport (0, 0, w, h, depth 0..1), the scissor and the blend constant (None: the draw's
    /// blend does not read it) in the open pass, each set only when it differs from what the pass
    /// has.
    fn set_state(&mut self, w: u32, h: u32, scissor: [u32; 4], blend_fix: Option<u32>) {
        let s = &self.state;
        if s.viewport != Some([w, h]) || s.scissor != Some(scissor)
            || blend_fix.is_some_and(|b| s.blend != Some(b)) {
            self.flush();
        }
        let Some(pass) = self.pass.as_mut() else { return };
        let s = &mut self.state;
        if s.viewport != Some([w, h]) {
            pass.set_viewport(0.0, 0.0, w as f32, h as f32, 0.0, 1.0);
            s.viewport = Some([w, h]);
        }
        if s.scissor != Some(scissor) {
            pass.set_scissor_rect(scissor[0], scissor[1], scissor[2], scissor[3]);
            s.scissor = Some(scissor);
        }
        if let Some(blend_fix) = blend_fix.filter(|&b| s.blend != Some(b)) {
            let fix = blend_fix as f64 / 128.0;
            pass.set_blend_constant(wgpu::Color { r: fix, g: fix, b: fix, a: fix });
            s.blend = Some(blend_fix);
        }
    }

    /// Groups 0 (the constants arena's, at `offset`) and 1 in the open pass, each set only when it
    /// differs from what the pass has.
    fn set_groups(&mut self, uniforms: &wgpu::BindGroup, offset: u32, group: &wgpu::BindGroup) {
        if self.state.offset != Some(offset) || self.state.group.as_ref() != Some(group) {
            self.flush();
        }
        let Some(pass) = self.pass.as_mut() else { return };
        let s = &mut self.state;
        if s.offset != Some(offset) {
            pass.set_bind_group(0, uniforms, &[offset]);
            rstat::tally(rstat::BIND0, 1);
            s.offset = Some(offset);
        }
        if s.group.as_ref() != Some(group) {
            pass.set_bind_group(1, group, &[]);
            rstat::tally(rstat::BIND1, 1);
            s.group = Some(group.clone());
        }
    }

    /// The encoder, with the open draw pass ended; one is opened when none is (the next picture
    /// submits it).
    pub fn encoder(&mut self, gpu: &Gpu) -> &mut wgpu::CommandEncoder {
        self.split(gpu).0
    }

    /// The encoder (as `encoder`) and the picture's counts, for surfaces.rs's operations.
    fn split(&mut self, gpu: &Gpu) -> (&mut wgpu::CommandEncoder, &mut DhdrPictureResult) {
        self.end();
        let encoder = self.encoder.get_or_insert_with(|| {
            gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("native picture") })
        });
        (encoder, &mut self.drawn)
    }

    /// Whether the open pass draws into this target and Z surface.
    fn open_on(&self, target: i32, depth: i32) -> bool {
        self.pass.is_some() && self.target == target && self.depth == depth
    }

    /// native_begin_pass (once `open_on` said no): a pass into `color` (and `z`), loading and
    /// storing both, with the whole vertex buffer at slot 0 (and in an indexed picture the whole
    /// index buffer). `size`: the attachments' size (DHD_PASS_TRACE).
    #[allow(clippy::too_many_arguments)]
    fn begin(&mut self, gpu: &Gpu, target: i32, depth: i32, size: [u32; 2], color: &wgpu::TextureView,
             z: Option<&wgpu::TextureView>, vertices: &wgpu::Buffer, vertex_bytes: u64,
             indices: Option<&(wgpu::Buffer, u64)>) {
        self.end_reason(if self.target != target { "target-change" } else { "depth-change" });
        let keep = wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store };
        let times = gputimes::slot(gpu, gputimes::DRAW);
        let encoder = self.encoder(gpu);
        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: z.map(|view| wgpu::RenderPassDepthStencilAttachment {
                    view,
                    depth_ops: Some(keep),
                    stencil_ops: None,
                }),
                timestamp_writes: times.as_ref().map(gputimes::Slot::render),
                occlusion_query_set: None,
                multiview_mask: None,
            })
            .forget_lifetime();
        pass.set_vertex_buffer(0, vertices.slice(0..vertex_bytes));
        if let Some((buffer, bytes)) = indices {
            pass.set_index_buffer(buffer.slice(0..*bytes), wgpu::IndexFormat::Uint32);
        }
        self.pass = Some(pass);
        self.target = target;
        self.depth = depth;
        self.pipe = None;
        rstat::pass();
        #[cfg(not(target_arch = "wasm32"))]
        self.stats.pass();
        if pass_trace::on() {
            pass_trace::event(&format!("draw-begin:load/store {}x{}", size[0], size[1]), target, depth);
        }
    }

    /// native_set_pipeline in the open pass: false (reported once per key) when the key has no
    /// pipeline; the draw is then skipped.
    fn set_pipeline(&mut self, gpu: &'static Gpu, n: &mut crate::native::pipelines::Pipelines,
                    objects: &crate::native::init::Objects, key: u64) -> bool {
        if self.pipe == Some(key) {
            return true;
        }
        // The specialised pipeline, or the generic one while it is being built (the same picture).
        match n.get_special(gpu, objects, key) {
            Ok((given, _)) if self.pipe == Some(given) => true,
            Ok((given, pipe)) => {
                self.flush();
                if let Some(pass) = self.pass.as_mut() {
                    pass.set_pipeline(pipe);
                    rstat::tally(rstat::PIPES, 1);
                    #[cfg(not(target_arch = "wasm32"))]
                    crate::native::pipelines::pipelog::bind(key as u32);
                    #[cfg(not(target_arch = "wasm32"))]
                    self.stats.pipeline(given);
                }
                self.pipe = Some(given);
                true
            }
            Err(e) => {
                if self.failed.insert(key) {
                    crate::host::log(&format!("gs native: draw pipeline {key:X}: {e}"));
                }
                // a mesh pipeline the driver refuses: Native VU off for the session (finding 194)
                if key as u32 & MESH != 0 {
                    crate::native::init::refuse_meshes(Some("a mesh draw pipeline was refused"));
                }
                false
            }
        }
    }

    /// One draw of `vertices` (of indices, in an indexed picture) in the open pass. It waits in
    /// `pending`: a next draw that starts where it ends, with nothing set in the pass between
    /// them, extends it (draw(a..b) then draw(b..c) with the same state is draw(a..c): the
    /// triangles in the same order). Every call that sets state in the pass, and the pass's end,
    /// issues it first (`flush`).
    fn draw(&mut self, first: u32, count: u32) {
        if self.pass.is_none() {
            return;
        }
        if first.checked_add(count).is_some() {
            if let Some((f, c, k)) = self.pending.as_mut() {
                // whole triangles only, so no vertex of one draw joins a triangle of the other
                if c.is_multiple_of(3) && f.checked_add(*c) == Some(first) && *k == self.class {
                    *c += count;
                    return;
                }
            }
        }
        self.flush();
        self.pending = Some((first, count, self.class));
    }

    /// Issues the pending draw, if any.
    fn flush(&mut self) {
        if let Some((first, count, _class)) = self.pending.take() {
            if let Some(pass) = self.pass.as_mut() {
                #[cfg(not(target_arch = "wasm32"))]
                let q = self.stats.draw_begin(pass, _class);
                rstat::tally(rstat::DRAWS, 1);
                if self.indexed {
                    pass.draw_indexed(first..first.saturating_add(count), 0, 0..1);
                } else {
                    pass.draw(first..first.saturating_add(count), 0..1);
                }
                #[cfg(not(target_arch = "wasm32"))]
                self.stats.draw_end(pass, q);
            }
        }
    }

    /// Hands the picture's encoder so far to the helper thread to finish (`finisher`), its open pass
    /// ended (the caller is about to begin another); the next command opens a new encoder. Without
    /// a helper nothing is cut.
    fn cut(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.end_reason("encoder-cut");
            if let Some(encoder) = self.encoder.take() {
                if let Err(encoder) = self.finisher.send(encoder) {
                    self.encoder = Some(encoder);
                }
            }
        }
    }

    /// native_submit: ends the pass, writes the arenas the encoder's commands read, submits.
    fn submit(&mut self, gpu: &Gpu, arenas: &Arenas) {
        let _startup = crate::startup::step("native finish, helper wait and submit");
        self.end();
        #[cfg(not(target_arch = "wasm32"))]
        let cut = self.finisher.pending() != 0;
        #[cfg(target_arch = "wasm32")]
        let cut = false;
        if self.encoder.is_none() && !cut { return; }
        let t = rstat::T::new();
        arenas.write(&gpu.queue);
        t.add(rstat::AWRITE);
        let encoder = self.encoder.take().unwrap_or_else(|| {
            gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("native picture") })
        });
        #[cfg(not(target_arch = "wasm32"))]
        crate::native::pipelines::pipelog::submit();
        let t = rstat::T::new();
        #[cfg(not(target_arch = "wasm32"))]
        let mut encoder = encoder;
        #[cfg(not(target_arch = "wasm32"))]
        self.stats.resolve(&mut encoder);
        let commands = encoder.finish();
        // the part cut off earlier first (waiting for the helper counts as finishing), then this one
        #[cfg(not(target_arch = "wasm32"))]
        let commands = self.finisher.take(commands);
        #[cfg(target_arch = "wasm32")]
        let commands = [commands];
        t.add(rstat::FINISH);
        let t = rstat::T::new();
        crate::startup::submit(&gpu.queue, commands);
        t.add(rstat::QSUB);
        #[cfg(not(target_arch = "wasm32"))]
        self.stats.collect(gpu);
        self.timing.map();
    }
}

/// A surface of the picture's snapshot, or None for an absent index.
fn surface<'a>(p: &Picture<'a>, index: i16) -> Option<&'a DhdrSurfaceInfo> {
    if index < 0 {
        return None;
    }
    p.surfaces.get(index as usize)
}

/// The surface has a texture (its size is not 0 x 0).
fn has_texture(s: Option<&DhdrSurfaceInfo>) -> bool {
    s.is_some_and(|s| s.size != [0, 0])
}

/// Whether a draw's blend reads the blend constant: blending on, with BLEND_FACTOR or
/// INV_BLEND_FACTOR as the source or destination colour factor (pipelines.rs's `describe`; the
/// alpha factors are One and Zero, and the alpha-only second draw does not blend).
fn uses_constant(blend_key: u32) -> bool {
    let (src, dst) = (blend_key >> 1 & 31, blend_key >> 6 & 31);
    blend_key & 1 != 0 && (src == BLEND_FACTOR || src == BLEND_INV_FACTOR || dst == BLEND_FACTOR || dst == BLEND_INV_FACTOR)
}

/// The draw constants as the uniform block's bytes.
fn constant_bytes(c: &DhdrNativeConstants) -> &[u8] {
    // SAFETY: DhdrNativeConstants is repr(C) with 56 four-byte fields and no padding, so every
    // byte is initialised; the length is its size.
    unsafe { std::slice::from_raw_parts((c as *const DhdrNativeConstants).cast::<u8>(), std::mem::size_of_val(c)) }
}

impl Native {
    /// `dhdr_native_picture`: draws, scans out (or shows the movie) and submits.
    pub fn picture(&mut self, p: &Picture) -> Result<DhdrPictureResult, String> {
        self.picture_indexed(p, None)
    }

    /// `picture`, or with `indices` (`dhdr_native_picture_indexed`) an indexed picture: each
    /// DRAW's first and count are a range of `indices`, which index `p.vertices`. The triangles,
    /// their order and their vertices' bytes are those of the expanded picture.
    pub fn picture_indexed(&mut self, p: &Picture, indices: Option<&[u32]>) -> Result<DhdrPictureResult, String> {
        let _startup = crate::startup::step("native picture");
        #[cfg(not(target_arch = "wasm32"))]
        let _spike = crate::native::pipelines::SpikeTimer::new("picture", 0);
        let whole = rstat::T::new();
        let gpu = self.gpu;
        crate::native::init::test_refusal();
        gputimes::picture_begin(gpu);
        #[cfg(not(target_arch = "wasm32"))]
        self.pass.stats.picture_begin(gpu);
        let shared = NativeShared::get(gpu)?;
        let t = rstat::T::new();
        self.arenas.reserve(Some((gpu, &self.objects.uniform_layout)), p.commands, p.vertices.len() as u32)?;
        if let Some(indices) = indices {
            let count = u32::try_from(indices.len()).map_err(|_| format!("gs native: {} indices", indices.len()))?;
            self.arenas.reserve_indices(gpu, p.commands, count)?;
        }
        t.add(rstat::RESERVE);
        rstat::tally(rstat::COMMANDS, p.commands.len() as u64);
        rstat::tally(rstat::VERTICES, p.vertices.len() as u64);
        rstat::tally(rstat::INDICES, indices.map_or(0, |i| i.len() as u64));
        self.arenas.reserve_draws(gpu, &self.objects.draws_layout, p.commands)?;
        let uniforms = self.arenas.draw_group().cloned().ok_or("gs native: no draw constants bind group")?;
        let vertices = self.arenas.vertex_buffer().cloned().ok_or("gs native: no vertex buffer")?;
        let vertex_bytes = self.arenas.vertex_capacity();
        let index_buffer = match indices {
            Some(_) => Some((self.arenas.index_buffer().cloned().ok_or("gs native: no index buffer")?,
                             self.arenas.index_capacity())),
            None => None,
        };
        self.pass.end();
        self.pass.indexed = indices.is_some();
        self.pass.drawn = DhdrPictureResult::default();
        let mut timing = std::mem::take(&mut self.pass.timing);
        timing.begin(gpu, self.pass.encoder(gpu));
        self.pass.timing = timing;
        self.pass.constants = None; // reserve emptied the arena
        self.hud.begin(p.display_surface);
        // A picture that is shown from its surface only (finding 247) is copied to the display
        // texture before this one draws into that surface, unless this one shows a picture of its
        // own (a scanout, a movie, black), which replaces it.
        if self.display.uncopied() && !self.will_show(p) {
            let o = ScanoutObjects { pipeline: &self.objects.scanout_pipe,
                fast_pipeline: &self.objects.scanout_fast_pipe, layout: &self.objects.scanout_layout };
            let encoder = self.pass.encoder(gpu);
            self.display.materialize(gpu, encoder, &o, &self.objects.uniform_layout);
        }
        let t = rstat::T::new();
        {
            // native_prepare_surfaces: grown surfaces' old contents first, in the picture's encoder.
            let encoder = self.pass.encoder(gpu);
            let mut kit = Kit::new(gpu, &self.objects, shared, &mut self.arenas, encoder);
            self.surfaces.prepare(&mut kit)?;
        }
        t.add(rstat::SURFACES);
        let views = Views { shared, uniforms, vertices, vertex_bytes, indices: index_buffer };
        let t = rstat::T::new();
        self.render(p, indices, &views);
        t.add(rstat::RECORD);
        let t = rstat::T::new();
        self.pass.end_reason("picture-end/scanout");
        self.arenas.write_vertices(&gpu.queue, p.vertices);
        if let Some(indices) = indices {
            self.arenas.write_indices(&gpu.queue, indices);
        }
        t.add(rstat::WRITE);
        let t = rstat::T::new();
        let shown = match p.movie {
            Some((w, h, pixels)) => {
                self.hud.hide();
                self.display.movie(gpu, w, h, pixels)
            }
            None => self.scan_out(p),
        };
        t.add(rstat::SCANOUT);
        let t = rstat::T::new();
        let mut timing = std::mem::take(&mut self.pass.timing);
        timing.end(self.pass.encoder(gpu));
        self.pass.timing = timing;
        self.pass.submit(gpu, &self.arenas);
        t.add(rstat::SUBMIT);
        let mut r = self.pass.drawn;
        r.shown = shown as u32;
        (r.display_width, r.display_height) = self.display.size();
        whole.add(rstat::PICTURE);
        rstat::picture();
        pass_trace::picture();
        Ok(r)
    }

    /// native_render's command loop.
    fn render(&mut self, p: &Picture, indices: Option<&[u32]>, v: &Views) {
        let gpu = self.gpu;
        let mut last_convert: i32 = -1;
        let mut converted: Option<wgpu::BindGroup> = None;
        #[cfg(all(windows, feature = "native"))]
        let scene = crate::dlss::camera::begin(p, &self.hud);
        // Conversion inputs are immutable base textures plus up to four surfaces.
        // Reuse only while none of those surfaces has been written this picture.
        // Keep the existing consecutive-run rule (last_convert) exactly as before.
        let mut versions = vec![0u64; p.surfaces.len()];
        let mut conversions: Vec<Option<([u64; 4], wgpu::BindGroup)>> = vec![None; p.converts.len()];
        // Where the picture's encoder is cut and its first part handed to the helper thread
        // (finding 195): at the first pass that begins once this much of its work is behind.
        let mut last_pass = None;
        let all_work: usize = p.commands.iter().map(|k| encode_work(k, &mut last_pass)).sum();
        #[cfg(not(target_arch = "wasm32"))]
        let vendor = gpu.info.vendor;
        #[cfg(target_arch = "wasm32")]
        let vendor = 0;
        let mut cut_at = cut_point(p.commands.iter().filter(|k| k.kind == DHDR_CMD_DRAW && k.count != 0).count(), all_work, vendor);
        let (mut work, mut last_pass) = (0usize, None);
        for (i, k) in p.commands.iter().enumerate() {
            let cut_due = cut_at.is_some_and(|at| work >= at);
            work += encode_work(k, &mut last_pass);
            if k.kind != DHDR_CMD_IMPORT && self.surfaces.importing() {
                self.flush_imports(v.shared);
            }
            match k.kind {
                DHDR_CMD_ALPHA_UPLOAD => {
                    if let Some(v) = versions.get_mut(k.target as usize) { *v += 1; }
                    self.transfer(k, p.pixels(i), v.shared);
                    last_convert = -1;
                    continue;
                }
                DHDR_CMD_IMPORT => {
                    last_convert = -1;
                    let s = surface(p, k.target);
                    if !has_texture(s) || s.is_some_and(|s| s.depth != 0) {
                        continue;
                    }
                    if let Some(v) = versions.get_mut(k.target as usize) { *v += 1; }
                    self.transfer(k, p.pixels(i), v.shared);
                    continue;
                }
                DHDR_CMD_COPY => {
                    last_convert = -1;
                    if !has_texture(surface(p, k.source)) || !has_texture(surface(p, k.target)) {
                        continue;
                    }
                    if let Some(v) = versions.get_mut(k.target as usize) { *v += 1; }
                    self.transfer(k, None, v.shared);
                    continue;
                }
                _ => {}
            }
            if k.count == 0 {
                continue;
            }
            let Some(target) = surface(p, k.target).filter(|t| has_texture(Some(t)) && t.depth == 0) else { continue };
            // Frame Warp (finding 285): the scene, copied before the HUD is drawn over it (hud.rs).
            if self.hud.on() && self.hud.draw(k.target as usize, k.depth_key, k.color_mask, k.depth) {
                if let Some(texture) = self.surfaces.get(k.target as usize).and_then(|s| s.texture.clone()) {
                    self.pass.end_reason("frame-warp-hud");
                    let encoder = self.pass.encoder(gpu);
                    #[cfg(all(windows, feature = "native"))]
                    self.hud.snapshot_depth(gpu, encoder, k.target as usize, &self.surfaces, texture.size());
                    self.hud.snapshot(gpu, encoder, k.target as usize, &texture);
                }
            }
            let mut depth = if k.depth >= 0 && k.depth_key & 8 != 0 { surface(p, k.depth) } else { None };
            if depth.is_some_and(|d| !has_texture(Some(d)) || d.depth == 0 || d.size != target.size) {
                depth = None;
            }
            // At an attachment boundary, prepare independent conversions for the
            // upcoming draw run together. Their inputs cannot change in this run;
            // this keeps compute work outside the render pass instead of splitting
            // it once for every distinct converted texture. No draw is reordered.
            let wanted_depth = if depth.is_some() { k.depth as i32 } else { -1 };
            if !self.pass.open_on(k.target as i32, wanted_depth) {
                let mut prepared = HashSet::new();
                // ... and in one compute pass, a dispatch each (`convert_dispatch`).
                let (mut stamps, mut ready) = (Vec::new(), Vec::new());
                for (j, next) in p.commands.iter().enumerate().skip(i) {
                    if next.kind != DHDR_CMD_DRAW || next.target != k.target || next.depth != k.depth
                        || next.depth_key & 8 != k.depth_key & 8 { break; }
                    if next.convert < 0 || next.convert as i32 == last_convert
                        || next.texture_surface >= 0 || p.replacement(j).is_some()
                        || p.texture(j).is_some() || !prepared.insert(next.convert) { continue; }
                    let ci = next.convert as usize;
                    let Some(c) = p.converts.get(ci) else { continue };
                    if c.surface.iter().any(|&s| s >= 0 && (s == k.target || s == k.depth)) { continue; }
                    let stamp = c.surface.map(|s| versions.get(s as usize).copied().unwrap_or(0));
                    if conversions[ci].as_ref().is_some_and(|(old, _)| *old == stamp) { continue; }
                    if let Some(r) = self.convert_ready(p, ci, v.shared) {
                        stamps.push((ci, stamp));
                        ready.push(r);
                    }
                }
                self.convert_dispatch(&ready, v.shared);
                for ((ci, stamp), r) in stamps.into_iter().zip(ready) {
                    conversions[ci] = Some((stamp, r.draw));
                }
            }
            let (tw, th) = (target.size[0], target.size[1]);
            let big_t = target.scale;
            let mut big_s: u32 = 1;
            // Untextured, or a surface without a texture: zeros.
            let mut group = Some(v.shared.dummy_group.clone());
            // A decoded or converted texture's size, when that is what the draw reads (`spec`'s
            // `sized`; both are R32Uint texels).
            let mut decoded: Option<(u32, u32)> = None;
            if k.texture_surface >= 0 {
                let ts = k.texture_surface as usize;
                if let Some(s) = surface(p, k.texture_surface) {
                    big_s = s.scale;
                }
                if k.texture_surface == k.target {
                    // Sampling the target: draw from a copy of the region the texture can reach
                    // (in the scratch texture); none (C's `continue`) skips the draw.
                    let Some(g) = self.sample_target(ts, &k.constants, v.shared) else { continue };
                    group = Some(g);
                } else if let Some(g) = self.surface_group(ts, v.shared) {
                    group = Some(g);
                }
            } else if let Some(r) = p.replacement(i) {
                let c = &k.constants;
                let index = (c.flags >> 5 & 1) | ((c.wrap[0] != 0) as u32) << 1 | ((c.wrap[1] != 0) as u32) << 2;
                group = Some(r.group(index as usize).clone());
            } else if let Some(t) = p.texture(i) {
                group = Some(t.group(0).clone());
                let (w, h, _) = t.size();
                decoded = Some((w, h));
            } else if k.convert >= 0 {
                // Again for each run of draws: the surface may have changed since.
                if k.convert as i32 != last_convert {
                    let ci = k.convert as usize;
                    let stamp = p.converts.get(ci).map(|c| c.surface.map(|s|
                        versions.get(s as usize).copied().unwrap_or(0)));
                    converted = match (stamp, conversions.get(ci).and_then(Option::as_ref)) {
                        (Some(stamp), Some((old, group))) if stamp == *old => {
                            pass_trace::event("conversion-reused", k.target as i32, -1);
                            Some(group.clone())
                        }
                        _ => {
                            let group = self.convert(p, ci, v.shared);
                            if let (Some(stamp), Some(group), Some(slot)) = (stamp, group.as_ref(), conversions.get_mut(ci)) {
                                *slot = Some((stamp, group.clone()));
                            }
                            group
                        }
                    };
                    last_convert = k.convert as i32;
                }
                if converted.is_none() {
                    continue;
                }
                group = converted.clone();
                // Its texels, as a decoded texture's (convert.rs).
                decoded = Some(self.converts.size(k.convert as usize));
            }
            if k.convert < 0 {
                last_convert = -1;
            }
            let Some(group) = group else { continue };
            // A depth-disabled draw may retain the current attachment. Its pipeline uses
            // Always/no-write, including the alpha fallback, so no depth value is observed
            // or modified. Never attach a new surface or bridge a color-target change.
            let retained_depth = depth.is_none() && self.pass.target == k.target as i32
                && self.pass.pass.is_some() && self.pass.depth >= 0;
            let depth_index = if depth.is_some() { k.depth as i32 }
                else if retained_depth { self.pass.depth } else { -1 };
            if !self.pass.open_on(k.target as i32, depth_index) {
                let Some(color) = self.surface_view(k.target as usize) else { continue };
                let z = match depth {
                    Some(_) => match self.surface_view(k.depth as usize) {
                        Some(z) => Some(z),
                        None => continue,
                    },
                    None => None,
                };
                // The open pass ends here anyway: the place to cut, with no pass added.
                if cut_due {
                    self.pass.cut();
                    cut_at = None;
                }
                self.pass.begin(gpu, k.target as i32, depth_index, target.size, &color, z.as_ref(), &v.vertices,
                                v.vertex_bytes, v.indices.as_ref());
            }
            let mut constants = k.constants;
            // Scale codes (scale.rs): whole scales as target | texture << 8 | sampled << 16, as
            // always; a fractional one in quarters (finding 287).
            constants.scale = scale::draw_word(big_t, big_s);
            // The attachment's size in GS pixels: native_vertex maps GS pixels onto it (D3D11 keeps
            // a 2048 x 2048 GS pixel viewport, larger than the target; WebGPU allows no such one).
            let factor = scale::factor(big_t);
            constants.target = [tw as f32 / factor, th as f32 / factor];
            #[cfg(all(windows, feature = "native"))]
            if let Some(scene) = &scene {
                scene.jitter_draw(i, k, &mut constants);
            }
            let offset = self.pass.constants(&mut self.arenas, &constants);
            if self.pass.pass.is_none() {
                continue;
            }
            let left = scale::px_i(k.scissor[0], big_t).max(0);
            let top = scale::px_i(k.scissor[1], big_t).max(0);
            let right = scale::px_i(k.scissor[2], big_t).min(tw as i32);
            let bottom = scale::px_i(k.scissor[3], big_t).min(th as i32);
            if right <= left || bottom <= top {
                continue;
            }
            let scissor = [left as u32, top as u32, (right - left) as u32, (bottom - top) as u32];
            self.pass.set_state(tw, th, scissor, uses_constant(k.blend_key).then_some(k.blend_fix));
            if pass_trace::on() {
                let s = &mut self.pass.state;
                let [x, y, sw, sh] = scissor;
                s.area = Some(match s.area {
                    Some([l, t, r, b]) => [l.min(x), t.min(y), r.max(x + sw), b.max(y + sh)],
                    None => [x, y, x + sw, y + sh],
                });
                s.draws += 1;
                self.pass.state.zdraws += depth.is_some() as u32;
                let mut reads = 0u64;
                if k.texture_surface >= 0 { reads |= 1u64 << (k.texture_surface as u32 & 63); }
                if let Some(c) = (k.convert >= 0).then(|| p.converts.get(k.convert as usize)).flatten() {
                    for &s in c.surface.iter().filter(|&&s| s >= 0) { reads |= 1u64 << (s as u32 & 63); }
                }
                self.pass.state.reads |= reads;
                // a mesh draw's vertices are clip-space (its shader places them): its scissor
                let bounds = if k.constants.flags & 4096 != 0 {
                    Some([scissor[0], scissor[1], scissor[0] + scissor[2], scissor[1] + scissor[3]])
                } else {
                    draw_bounds(p.vertices, indices, k.first, k.count, big_t, scissor)
                };
                if let Some([l, t, r, b]) = bounds {
                    let s = &mut self.pass.state;
                    s.bounds = Some(match s.bounds {
                        Some([l0, t0, r0, b0]) => [l0.min(l), t0.min(t), r0.max(r), b0.max(b)],
                        None => [l, t, r, b],
                    });
                }
            }
            // Specialise decoded textures and scaled surface reads only when both
            // scale factors match and their division is an exact binary shift.
            let source_scale = constants.scale >> 8 & 255;
            let resolution = constants.scale >> 16 & 255;
            let texel_scale = if constants.flags & (1 | 2048) == 1 && source_scale == resolution
                && constants.scale & scale::DRAW_QUARTERS == 0
                && source_scale <= 8 && source_scale.is_power_of_two() { source_scale } else { 0 };
            let spec = if crate::native::pipelines::spec_enabled() {
                let c = &constants;
                // Powers of two (as the GS's): the gather's corner / size is then exact.
                let sized = decoded == Some((c.tex_size[0], c.tex_size[1]))
                    && c.tex_size[0].is_power_of_two() && c.tex_size[1].is_power_of_two();
                crate::native::pipelines::spec(c.flags, [c.wrap[0], c.wrap[1]], c.atst, sized, c.alpha_scale == 255.0)
            } else {
                0
            };
            // Decoded and converted textures are R32Uint texels: the `_u` entry points read them
            // (pipelines.rs TEXELS).
            let texels = if decoded.is_some() { TEXELS } else { 0 };
            self.draw_passes(k, p.vertices, indices, depth.is_some(), retained_depth, texel_scale | texels, spec,
                             offset, &v.uniforms, &group);
            self.pass.drawn.draws += 1;
            // Conservative even for masked/empty writes: a false invalidation costs
            // performance only. Depth also survives into later pictures/probes.
            if let Some(v) = versions.get_mut(k.target as usize) { *v += 1; }
            if depth.is_some() {
                if let Some(v) = versions.get_mut(k.depth as usize) { *v += 1; }
            }
        }
        if self.surfaces.importing() {
            self.flush_imports(v.shared);
        }
    }

    /// Upscaled IMPORT pages waiting in surfaces.rs's atlas drawn in one pass
    /// (`Surfaces::flush_imports`, finding 281), before the next other command and at the
    /// picture's end.
    fn flush_imports(&mut self, shared: &NativeShared) {
        let gpu = self.gpu;
        self.pass.end_reason("import");
        let (encoder, _) = self.pass.split(gpu);
        let mut kit = Kit::new(gpu, &self.objects, shared, &mut self.arenas, encoder);
        self.surfaces.flush_imports(&mut kit);
    }

    /// A COPY, IMPORT or ALPHA_UPLOAD through surfaces.rs (`Surfaces::transfer`, which counts
    /// it), recorded after the open pass ends.
    fn transfer(&mut self, k: &DhdrCommand, pixels: Option<&[u32]>, shared: &NativeShared) {
        let gpu = self.gpu;
        let kind = match k.kind {
            DHDR_CMD_COPY => "copy", DHDR_CMD_IMPORT => "import", _ => "alpha-upload",
        };
        self.pass.end_reason(kind);
        if pass_trace::on() {
            pass_trace::event(&format!("transfer:{kind} source={} at={},{} to={},{} size={}x{}", k.source, k.sx, k.sy,
                                       k.x, k.y, k.w, k.h), k.target as i32, -1);
        }
        let (encoder, drawn) = self.pass.split(gpu);
        let mut kit = Kit::new(gpu, &self.objects, shared, &mut self.arenas, encoder);
        self.surfaces.transfer(&mut kit, k, pixels, drawn);
    }

    /// native_surface_group: surface `index`'s draw bind group (init.rs's texture layout, the
    /// nearest sampler), made when first asked for; None for a Z surface or one without a texture.
    fn surface_group(&mut self, index: usize, shared: &NativeShared) -> Option<wgpu::BindGroup> {
        self.surfaces.group(self.gpu, &self.objects.texture_layout, &shared.nearest, index).cloned()
    }

    /// A draw sampling its own target, surface `index` (`Surfaces::sample_target`, which counts
    /// the self-copy): the scratch texture's bind group, or None to skip the draw. Recorded after
    /// the open pass ends.
    fn sample_target(&mut self, index: usize, c: &DhdrNativeConstants, shared: &NativeShared)
                     -> Option<wgpu::BindGroup> {
        let gpu = self.gpu;
        self.pass.end_reason("feedback-copy");
        let (encoder, drawn) = self.pass.split(gpu);
        let mut kit = Kit::new(gpu, &self.objects, shared, &mut self.arenas, encoder);
        self.surfaces.sample_target(&mut kit, index, c, drawn).cloned()
    }

    /// Surface `index`'s texture view (a draw pass's colour or Z attachment, what conversions and
    /// the scanout sample); None when it has no texture.
    fn surface_view(&self, index: usize) -> Option<wgpu::TextureView> {
        self.surfaces.get(index).and_then(|s| s.view.clone())
    }

    /// native_run_convert through convert.rs: conversion `i` with its base texture and its four
    /// source surfaces as they stand, recorded after the open pass ends; its draw bind group.
    fn convert(&mut self, p: &Picture, i: usize, shared: &NativeShared) -> Option<wgpu::BindGroup> {
        let ready = self.convert_ready(p, i, shared)?;
        self.convert_dispatch(std::slice::from_ref(&ready), shared);
        Some(ready.draw)
    }

    /// The prepared conversions in one compute pass (convert.rs's `dispatch`), the open draw pass
    /// ended first.
    fn convert_dispatch(&mut self, ready: &[crate::native::convert::Ready], shared: &NativeShared) {
        if ready.is_empty() {
            return;
        }
        let gpu = self.gpu;
        self.pass.end_reason("conversion");
        if pass_trace::on() {
            pass_trace::event(&format!("compute-convert x{}", ready.len()), -1, -1);
        }
        let o = ConvertObjects {
            pipeline: &self.objects.convert_pipe,
            layout: &self.objects.convert_layout,
            inverse: &self.objects.inverse,
            texels_layout: &shared.texels_layout,
            texels_sampler: &shared.repeat,
            dummy_view: &shared.dummy_view,
            dummy_texels_view: &shared.dummy_texels_view,
            dummy_depth_view: &shared.dummy_depth_view,
        };
        let encoder = self.pass.encoder(gpu);
        self.converts.dispatch(gpu, encoder, &self.arenas, &o, ready);
    }

    /// Conversion `i` of the picture made ready to run (convert.rs's `prepare`): its texture, its
    /// constants and its bind groups; nothing is recorded yet. None when it can't run.
    fn convert_ready(&mut self, p: &Picture, i: usize, shared: &NativeShared) -> Option<crate::native::convert::Ready> {
        let gpu = self.gpu;
        let v = p.converts.get(i)?;
        let base = p.convert_base(i).map(|t| &t.view);
        let mut views: [Option<wgpu::TextureView>; 4] = [None, None, None, None];
        let mut infos: [Option<&DhdrSurfaceInfo>; 4] = [None; 4];
        for k in 0..4 {
            if v.surface[k] >= 0 {
                infos[k] = surface(p, v.surface[k]);
                views[k] = infos[k].filter(|s| has_texture(Some(s))).and_then(|_| self.surface_view(v.surface[k] as usize));
            }
        }
        let sources: [Option<ConvertSource>; 4] = std::array::from_fn(|k| {
            (v.surface[k] >= 0).then(|| ConvertSource {
                view: views[k].as_ref(),
                depth: infos[k].is_some_and(|s| s.depth != 0),
                scale: infos[k].map_or(1, |s| s.scale),
            })
        });
        let o = ConvertObjects {
            pipeline: &self.objects.convert_pipe,
            layout: &self.objects.convert_layout,
            inverse: &self.objects.inverse,
            texels_layout: &shared.texels_layout,
            texels_sampler: &shared.repeat,
            dummy_view: &shared.dummy_view,
            dummy_texels_view: &shared.dummy_texels_view,
            dummy_depth_view: &shared.dummy_depth_view,
        };
        self.converts.prepare(gpu, &mut self.arenas, &o, i, v, base, &sources)
    }

    /// Whether the picture will show a picture of its own at its end (`scan_out`'s tests, or a
    /// movie frame), asked before it draws.
    fn will_show(&self, p: &Picture) -> bool {
        if p.movie.is_some() || p.display_surface == DISPLAY_OFF {
            return true;
        }
        p.display_surface >= 0
            && p.surfaces.get(p.display_surface as usize).is_some_and(|s| has_texture(Some(s)))
            && self.surface_view(p.display_surface as usize).is_some()
    }

    /// native_scanout through scanout.rs: the picture's display surface (with a texture) into the
    /// display texture, recorded after the open pass ends; false when nothing was scanned out. The
    /// display off (`DISPLAY_OFF`) makes the display texture black.
    fn scan_out(&mut self, p: &Picture) -> bool {
        let gpu = self.gpu;
        if p.display_surface == DISPLAY_OFF {
            self.hud.hide();
            let encoder = self.pass.encoder(gpu);
            return self.display.black(encoder);
        }
        if p.display_surface < 0 {
            return false;
        }
        let Some(info) = p.surfaces.get(p.display_surface as usize).filter(|s| has_texture(Some(s))) else {
            return false;
        };
        let Some(view) = self.surface_view(p.display_surface as usize) else { return false };
        let o = ScanoutObjects { pipeline: &self.objects.scanout_pipe,
            fast_pipeline: &self.objects.scanout_fast_pipe, layout: &self.objects.scanout_layout };
        let encoder = self.pass.encoder(gpu);
        pass_trace::event("compute-scanout", p.display_surface as i32, -1);
        let shown = self.display.scanout(gpu, encoder, &mut self.arenas, &o, &view, info.scale, &p.display);
        if self.hud.on() {
            let encoder = self.pass.encoder(gpu);
            if shown {
                self.hud.scan_out(gpu, encoder, &mut self.arenas, &o, &self.objects.uniform_layout,
                                  p.display_surface, view.texture().size(), info.scale, &p.display);
            } else {
                self.hud.hide();
            }
        }
        shown
    }

    /// native_draw_passes: one draw command into the open pass. GS blending wants As / 128 for SA
    /// and ISA; with dual-source blending that is the second output, as on D3D11. Without it, a
    /// draw whose blend uses As and whose alpha channel is written goes twice: RGB blended with
    /// As / 128 as the source alpha, then the alpha channel alone, unblended, on the pixels the
    /// first draw wrote. The second draw's Z test picks those pixels: with Z writes, EQUAL against
    /// what the first draw left (in reverse triangle order for GREATER, where a later triangle at
    /// an equal Z lost); without, the same test on the unchanged Z buffer.
    #[allow(clippy::too_many_arguments)]
    fn draw_passes(&mut self, k: &DhdrCommand, vertices: &[DhdrVertex], indices: Option<&[u32]>, has_depth: bool,
                   retained_depth: bool, texel_scale: u32, spec: u32, offset: u32, uniforms: &wgpu::BindGroup,
                   group: &wgpu::BindGroup) {
        let gpu = self.gpu;
        let (blend_key, mask) = without_kept_colour(k.blend_key, k.color_mask as u32);
        let dk = k.depth_key as u32;
        let (src, dst) = (blend_key >> 1 & 31, blend_key >> 6 & 31);
        let uses_as = blend_key & 1 != 0 && (src == BLEND_SA || src == BLEND_ISA || dst == BLEND_SA || dst == BLEND_ISA);
        let depth = if has_depth { 16 | if dk & 4 != 0 { 8 } else { 0 } | (dk & 3) } else if retained_depth { 17 } else { 0 };
        if mask == 0 && depth & 8 == 0 {
            // A blend that keeps the colour, its alpha masked and no Z write: nothing changes.
            return;
        }
        // texel_scale carries TEXELS (bit 29) above the scale itself.
        let texel_key = (texel_scale & 15) << TEXEL_SCALE_SHIFT | texel_scale & TEXELS;
        let texel_scale = texel_scale & 15;
        // A translated VU1 mesh (flag 4096): its own vertex stage and culling (pipelines.rs MESH).
        let mesh = if k.constants.flags & 4096 != 0 { MESH | if k.constants.flags & 8192 != 0 { MESH_TWO_SIDED } else { 0 } } else { 0 };
        let texel_key = texel_key | mesh;
        let base = blend_key | depth << 18 | texel_key;
        let special = (spec as u64) << SPEC_SHIFT;
        self.pass.set_groups(uniforms, offset, group);
        let flags = k.constants.flags;
        let blends = blend_key & 1 != 0;
        if !uses_as || (self.objects.dual && self.objects.dual_module.is_some()) {
            let variant = if uses_as { VARIANT_DUAL } else { VARIANT_PLAIN };
            self.pass.class = stats_class(flags, texel_scale, variant, depth, blends, mask & 8 != 0);
            if self.pass.set_pipeline(gpu, &mut self.pipelines, &self.objects,
                                      (base | mask << 14 | variant << 23) as u64 | special) {
                self.pass.draw(k.first, k.count);
            }
            return;
        }
        if mask & 7 != 0
            && self.pass.set_pipeline(gpu, &mut self.pipelines, &self.objects,
                                      (base | (mask & 7) << 14 | VARIANT_RGB_A128 << 23) as u64 | special)
        {
            self.pass.class = stats_class(flags, texel_scale, VARIANT_RGB_A128, depth, blends, false);
            self.pass.draw(k.first, k.count);
        }
        if mask & 8 == 0 {
            return;
        }
        self.pass.drawn.two_pass_draws += 1;
        let (mut second, mut first) = (if retained_depth { 17u32 } else { 0 }, k.first);
        if has_depth {
            second = 16 | if dk & 4 != 0 { 4 } else { dk & 3 }; // no write; EQUAL after a write
            let len = indices.map_or(vertices.len(), |i| i.len());
            let in_range = (k.first as u64 + k.count as u64) <= len as u64;
            if dk & 7 == (4 | 3) && k.count.is_multiple_of(3) && k.count > 3 && in_range {
                // GREATER with writes
                first = match indices {
                    Some(indices) => self.arenas.reverse_triangle_indices(indices, k.first, k.count),
                    None => self.arenas.reverse_triangles(vertices, k.first, k.count),
                };
            }
        }
        if self.pass.set_pipeline(gpu, &mut self.pipelines, &self.objects,
                                  (8 << 14 | second << 18 | VARIANT_ALPHA_ONLY << 23 | texel_key) as u64 | special) {
            self.pass.class = stats_class(flags, texel_scale, VARIANT_ALPHA_ONLY, second, false, true);
            self.pass.draw(first, k.count);
        }
    }
}

/// A draw's DHD_GPU_STATS kind (`gpu_stats::class`; 0 in the browser, which has no statistics).
fn stats_class(flags: u32, texel_scale: u32, variant: u32, depth: u32, blend: bool, alpha: bool) -> u32 {
    #[cfg(not(target_arch = "wasm32"))]
    return crate::native::gpu_stats::class(flags, texel_scale, variant, depth, blend, alpha);
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (flags, texel_scale, variant, depth, blend, alpha);
        0
    }
}

/// The picture-wide objects the draws bind: the shared dummies, the draw constants' group and
/// the vertex buffer (as `reserve` left them).
struct Views {
    shared: &'static NativeShared,
    uniforms: wgpu::BindGroup,
    vertices: wgpu::Buffer,
    vertex_bytes: u64,
    /// An indexed picture's index buffer and its bytes.
    indices: Option<(wgpu::Buffer, u64)>,
}

/// `len` elements at `p` (NULL only for 0; else fatal), as `ffi.rs`'s slice.
///
/// # Safety
/// A non-NULL `p` points at `len` readable elements, alive for `'a`.
unsafe fn slice<'a, T>(p: *const T, len: usize, export: &'static str) -> &'a [T] {
    if len == 0 {
        return &[];
    }
    if p.is_null() {
        crate::guard::fatal(&format!("dhd_render: {export}: NULL data for {len} elements"));
    }
    // SAFETY: the caller's contract.
    unsafe { std::slice::from_raw_parts(p, len) }
}

/// `dhdr_native_picture` for an indexed picture (`include/dhd_render_ext.h`, outside the frozen
/// v1 header): each DRAW's first and count are a range of `indices[0..index_count)`, and the
/// indices name the picture's `vertex_count` vertices. Everything else is as
/// `dhdr_native_picture` (`ffi.rs`), whose checks and conversion this repeats.
///
/// # Safety
/// As `dhdr_native_picture`; `indices` holds `index_count` indices, alive for the call.
#[no_mangle]
pub unsafe extern "C" fn dhdr_native_picture_indexed(n: *mut DhdrNative, p: *const DhdrPicture, indices: *const u32,
                                                     index_count: u32, out: *mut DhdrPictureResult) -> i32 {
    const E: &str = "dhdr_native_picture_indexed";
    let _g = crate::guard::Guard::enter(E);
    // SAFETY: p and out are a picture and an output (the header), or NULL (fatal).
    let (Some(p), Some(out)) = (unsafe { p.as_ref() }, unsafe { out.as_mut() }) else {
        crate::guard::fatal(&format!("dhd_render: {E}: NULL picture or result"))
    };
    if p.size as usize != std::mem::size_of::<DhdrPicture>() {
        crate::host::log(&format!("dhd_render: {E}: DhdrPicture.size {} (this library's is {})", p.size,
                                  std::mem::size_of::<DhdrPicture>()));
        return 0;
    }
    // SAFETY: native_snapshot.inc fills every array with its count, alive for the call; C keeps
    // `indices` alive for it too.
    let (pic, indices) = unsafe {
        (Picture {
            vertices: slice(p.vertices, p.vertex_count as usize, E),
            commands: slice(p.commands, p.command_count as usize, E),
            converts: slice(p.converts, p.convert_count as usize, E),
            surfaces: slice(p.surfaces, p.surface_count as usize, E),
            display_surface: p.display_surface,
            display: p.display,
            movie: (p.movie_on != 0).then(|| {
                (p.movie_width, p.movie_height, slice(p.movie, p.movie_width as usize * p.movie_height as usize, E))
            }),
            scale: p.scale,
        }, slice(indices, index_count as usize, E))
    };
    // SAFETY: n is a live DhdrNative (`ffi.rs`: an `Owned<Native>` behind the handle), or NULL.
    let Some(owned) = (unsafe { (n as *const crate::guard::Owned<Native>).as_ref() }) else {
        crate::guard::fatal(&format!("dhd_render: {E}: NULL handle"))
    };
    owned.with(E, |n| match n.picture_indexed(&pic, Some(indices)) {
        Ok(r) => {
            *out = r;
            1
        }
        Err(e) => {
            crate::host::log(&format!("dhd_render: {E}: {e}"));
            0
        }
    })
}

/// `DHD_RSTAT`: the render thread's per-picture budget (finding 108). C's DHD_RSTAT sets the
/// variable; the first picture reads it. One line every 240 pictures gives the mean milliseconds of
/// each part of the draw call and the present, which is what a 120 field/s frame's 8.33 ms is spent
/// in (DHD_SPIKES' timers only log parts above a threshold, too coarse for that budget). Off: one
/// cached branch per part and no clock read.
pub mod rstat {
    use std::cell::Cell;
    use std::fmt::Write as _;
    use std::time::Instant;

    /// `picture_indexed` as a whole, then its parts; `present` and its parts; the Z copies.
    pub const PICTURE: usize = 0;
    pub const RESERVE: usize = 1;
    pub const SURFACES: usize = 2;
    pub const RECORD: usize = 3;
    pub const WRITE: usize = 4;
    pub const SCANOUT: usize = 5;
    pub const SUBMIT: usize = 6;
    pub const PRESENT: usize = 7;
    pub const ACQUIRE: usize = 8;
    pub const PRESENT_RECORD: usize = 9;
    pub const PRESENT_SUBMIT: usize = 10;
    pub const ZREAD_START: usize = 11;
    pub const ZREAD_TAKE: usize = 12;
    /// Inside `submit`: the arenas' `queue.write_buffer`s, `encoder.finish`, `queue.submit`.
    pub const AWRITE: usize = 13;
    pub const FINISH: usize = 14;
    pub const QSUB: usize = 15;
    const PARTS: usize = 16;
    const NAMES: [&str; PARTS] = [
        "picture", "reserve", "surfaces", "record", "write", "scanout", "submit", "present", "acquire",
        "precord", "psubmit", "zstart", "ztake", "awrite", "finish", "qsub",
    ];
    /// Pictures per log line (about two seconds at 120 field/s).
    pub const EVERY: u32 = 240;

    /// What a picture records, counted (`tally`): draw calls, constants copies, group 0 and group 1
    /// binds, pipeline binds, commands, vertices and indices.
    pub const DRAWS: usize = 0;
    pub const COPIES: usize = 1;
    pub const BIND0: usize = 2;
    pub const BIND1: usize = 3;
    pub const PIPES: usize = 4;
    pub const COMMANDS: usize = 5;
    pub const VERTICES: usize = 6;
    pub const INDICES: usize = 7;
    const TALLIES: usize = 8;
    const TALLY_NAMES: [&str; TALLIES] = ["draws", "copies", "bind0", "bind1", "pipes", "commands", "vertices", "indices"];

    thread_local! {
        static ON: Cell<u8> = const { Cell::new(0) };
        static ACC: Cell<[u64; PARTS]> = const { Cell::new([0; PARTS]) };
        static COUNT: Cell<u32> = const { Cell::new(0) };
        /// Draw passes begun since the last line (each one creates a VkFramebuffer).
        static PASSES: Cell<u32> = const { Cell::new(0) };
        static TALLY: Cell<[u64; TALLIES]> = const { Cell::new([0; TALLIES]) };
    }

    /// Counts a draw pass (`Pass::begin`).
    #[inline]
    pub fn pass() {
        if on() {
            PASSES.with(|c| c.set(c.get() + 1));
        }
    }

    /// Adds `n` to tally `k` (DRAWS, COPIES, ...).
    #[inline]
    pub fn tally(k: usize, n: u64) {
        if on() {
            TALLY.with(|c| {
                let mut v = c.get();
                v[k] = v[k].saturating_add(n);
                c.set(v);
            });
        }
    }

    #[inline]
    fn on() -> bool {
        ON.with(|c| match c.get() {
            0 => {
                let v = std::env::var_os("DHD_RSTAT").is_some();
                c.set(if v { 1 } else { 2 });
                v
            }
            1 => true,
            _ => false,
        })
    }

    /// One part's stopwatch: reads the clock only while on, and adds nothing when off.
    pub struct T(Option<Instant>);

    impl T {
        #[inline]
        pub fn new() -> T {
            T(if on() { Some(Instant::now()) } else { None })
        }

        /// Adds the time since `new` to `part`.
        #[inline]
        pub fn add(self, part: usize) {
            if let Some(start) = self.0 {
                let ns = start.elapsed().as_nanos() as u64;
                ACC.with(|c| {
                    let mut v = c.get();
                    v[part] = v[part].saturating_add(ns);
                    c.set(v);
                });
            }
        }
    }

    /// Counts a picture (the render thread's frame) and, every `EVERY`, logs the means.
    pub fn picture() {
        if !on() {
            return;
        }
        let n = COUNT.with(|c| {
            c.set(c.get() + 1);
            c.get()
        });
        if n % EVERY != 0 {
            return;
        }
        let v = ACC.with(|c| {
            let v = c.get();
            c.set([0; PARTS]);
            v
        });
        let mut line = format!("rstat: pictures={EVERY} mean_ms");
        for (i, name) in NAMES.iter().enumerate() {
            let _ = write!(line, " {name}={:.3}", v[i] as f64 / 1e6 / EVERY as f64);
        }
        let passes = PASSES.with(|c| c.replace(0));
        let _ = write!(line, " passes={:.1}", passes as f64 / EVERY as f64);
        let tally = TALLY.with(|c| c.replace([0; TALLIES]));
        for (i, name) in TALLY_NAMES.iter().enumerate() {
            let _ = write!(line, " {name}={:.1}", tally[i] as f64 / EVERY as f64);
        }
        crate::host::log(&line);
    }
}

/// Opt-in boundary transcript; one representative picture per 240, no clock reads.
/// RSTAT counts draw passes only; these records also identify auxiliary work.
pub mod pass_trace {
    use std::cell::Cell;
    thread_local! {
        static ON: bool = std::env::var_os("DHD_PASS_TRACE").is_some();
        static PICTURE: Cell<u32> = const { Cell::new(0) };
    }
    /// Whether DHD_PASS_TRACE is set (a caller builds a line's text only then).
    pub fn on() -> bool { ON.with(|v| *v) }
    pub fn event(reason: &str, target: i32, depth: i32) {
        if on() {
            let n = PICTURE.with(Cell::get);
            if n % 240 == 0 {
                crate::host::log(&format!("pass-trace: picture={n} {reason} target={target} depth={depth}"));
            }
        }
    }
    pub fn picture() { PICTURE.with(|v| v.set(v.get().wrapping_add(1))); }
}
