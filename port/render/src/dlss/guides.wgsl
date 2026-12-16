// DLSS inputs, in the HUD-free colour's coordinates. Ratios include non-square
// PS2 display pixels and resampling to the selected DLSS render size.
struct Params {
    clip_to_prev: mat4x4<f32>,
    input_size: vec2<f32>,
    display_size: vec2<f32>,
    origin: vec2<f32>,
    wrap: f32,
    row_divisor: f32,
    jitter: vec2<f32>,
    previous_jitter: vec2<f32>,
    reset: f32,
    pad0: f32, pad1: f32, pad2: f32,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var z_source: texture_depth_2d;
@group(0) @binding(2) var scene: texture_2d<f32>;
@group(0) @binding(3) var history: texture_2d<f32>;
@group(0) @binding(4) var bilinear: sampler;
@group(0) @binding(5) var blocks: texture_2d<f32>;

@vertex
fn vertex_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let v = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(v * 2.0 - 1.0, 0.0, 1.0);
}

// Same mapping as native_scanout_fast, including the two output rows sharing
// one input row on interlaced pictures. Z is already reversed and normalized.
fn z_at(pixel: vec2<f32>) -> f32 {
    let source = floor(pixel * p.display_size / p.input_size);
    let at = p.origin + vec2<f32>(source.x, floor(source.y / p.row_divisor));
    let xy = vec2<u32>(at) % vec2<u32>(u32(p.wrap));
    if (any(xy >= textureDimensions(z_source))) { return 0.0; }
    return clamp(textureLoad(z_source, xy, 0), 0.0, 1.0);
}

// Current-to-previous pixel displacement, never including projection jitter.
fn reproject(pixel: vec2<f32>, z: f32) -> vec2<f32> {
    if (p.reset != 0.0) { return vec2<f32>(0.0); }
    let now = (pixel - p.jitter) / p.input_size;
    let ndc = (now - 0.5) * vec2<f32>(2.0, -2.0);
    let prev = p.clip_to_prev * vec4<f32>(ndc, z, 1.0);
    if (!(prev.w > 0.000001)) { return vec2<f32>(0.0); }
    let uv = (prev.xy / prev.w) * vec2<f32>(0.5, -0.5) + 0.5;
    let delta = uv - now;
    if (!all(abs(delta) < vec2<f32>(1.0))) { return vec2<f32>(0.0); }
    return delta * p.input_size;
}

fn color(source: texture_2d<f32>, pixel: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(source, bilinear, pixel / p.input_size, 0.0).rgb;
}

fn error(a: vec3<f32>, b: vec3<f32>) -> f32 {
    return dot(abs(a - b), vec3<f32>(0.30, 0.55, 0.15));
}

const OFFSETS = array<vec2<f32>, 5>(vec2<f32>(0.0), vec2<f32>(1.5, 1.5),
    vec2<f32>(-1.5, 1.5), vec2<f32>(1.5, -1.5), vec2<f32>(-1.5, -1.5));

fn cost(samples: array<vec3<f32>, 5>, at: vec2<f32>) -> f32 {
    if (any(at < vec2<f32>(1.5)) || any(at > p.input_size - 1.5)) { return 5.0; }
    var sum = 0.0;
    for (var i = 0u; i < 5u; i++) {
        sum += error(samples[i], color(history, at + OFFSETS[i]));
    }
    return sum;
}

// The GS stream no longer identifies individual moving riders or particle
// emitters. Search for residual image motion only where the camera reprojection
// fails. Each tile compares five RGB samples to reject accidental matches.
@fragment
fn match_motion(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let zero = vec4<f32>(0.0);
    if (p.reset != 0.0) { return zero; }
    let pixel = min(pos.xy * 4.0, p.input_size - 0.5);
    let z = z_at(pixel);
    let base = reproject(pixel, z);
    let ref_at = pixel + base + (p.previous_jitter - p.jitter);
    var samples: array<vec3<f32>, 5>;
    for (var i = 0u; i < 5u; i++) { samples[i] = color(scene, pixel + OFFSETS[i]); }
    let original = cost(samples, ref_at);
    if (original < 0.16 || original >= 5.0) { return zero; }
    // Also test a screen-stationary subject (the rider in a chase camera).
    var best = vec2<f32>(0.0);
    var score = original;
    let still = cost(samples, ref_at - base);
    if (still < score) { score = still; best = -base; }
    for (var step_size = 4.0; step_size >= 1.0; step_size *= 0.5) {
        let center = best;
        for (var j = 0u; j < 8u; j++) {
            let axis = j + select(0u, 1u, j >= 4u);
            let d = vec2<f32>(f32(axis % 3u), f32(axis / 3u)) - 1.0;
            let candidate = center + d * step_size;
            let value = cost(samples, ref_at + candidate);
            if (value < score) { score = value; best = candidate; }
        }
    }
    if (score >= min(0.34, original * 0.55)) { return zero; }
    return vec4<f32>(best, z, 1.0);
}

struct Outputs {
    @location(0) depth: f32,
    @location(1) motion: vec2<f32>,
}

@fragment
fn guides(@builtin(position) pos: vec4<f32>) -> Outputs {
    let z = z_at(pos.xy);
    var motion = reproject(pos.xy, z);
    let tile = textureLoad(blocks, vec2<u32>(pos.xy) / 4u, 0);
    // Don't apply foreground motion across a depth edge, or when a corrected
    // vector worsens this pixel's history match.
    if (tile.w > 0.0 && abs(z - tile.z) < max(0.00003, z * 0.15)) {
        let here = color(scene, pos.xy);
        let there = pos.xy + motion + p.previous_jitter - p.jitter;
        if (error(here, color(history, there + tile.xy)) <= error(here, color(history, there)) + 0.01) {
            motion += tile.xy;
        }
    }
    return Outputs(z, motion);
}
