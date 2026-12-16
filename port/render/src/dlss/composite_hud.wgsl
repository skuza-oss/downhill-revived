// The original scanout and the snapshot just before the HUD have the same
// dimensions. The enhanced scene and the result share the output dimensions.
@group(0) @binding(0) var original: texture_2d<f32>;
@group(0) @binding(1) var scaling: sampler;
@group(0) @binding(2) var result: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var scene: texture_2d<f32>;
@group(0) @binding(4) var enhanced: texture_2d<f32>;

@compute @workgroup_size(8, 8)
fn resample(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result);
    if any(id.xy >= size) { return; }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
    textureStore(result, id.xy, textureSampleLevel(original, scaling, uv, 0.0));
}

// As in Frame Warp, protect even a one-step RGB change and one source pixel
// around it. Compare unfiltered texels so a faint edge cannot round away.
fn protected_pixel(p: vec2<i32>, last: vec2<i32>) -> bool {
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let q = clamp(p + vec2<i32>(x, y), vec2<i32>(0), last);
            if any(textureLoad(original, q, 0).rgb != textureLoad(scene, q, 0).rgb) {
                return true;
            }
        }
    }
    return false;
}

@compute @workgroup_size(8, 8)
fn overlay(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result);
    if any(id.xy >= size) { return; }
    let src = textureDimensions(original);
    let p = (2u * id.xy + 1u) * src / (2u * size);
    if protected_pixel(vec2<i32>(p), vec2<i32>(src) - 1) {
        let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(size);
        textureStore(result, id.xy, textureSampleLevel(original, scaling, uv, 0.0));
    } else {
        // Warp detects the HUD by comparing this result with enhanced.
        textureStore(result, id.xy, textureLoad(enhanced, id.xy, 0));
    }
}
