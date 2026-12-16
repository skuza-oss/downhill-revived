// Frame Warp's composite (finding 285). The PS2 draws its HUD into the frame; native/hud.rs keeps
// the frame's scene as it was before the HUD (`scene`), scanned out as the picture (`original`)
// is. NGX warped the scene alone (`warped`). Every pixel the HUD changed, and its neighbours, keeps
// the picture's own value: gauges, text, centred messages and markers never move. The rest is
// the warped scene, eased back to the picture over a thin band at the left and right sides, where
// a turn uncovers pixels the scene never drew.
@group(0) @binding(0) var original: texture_2d<f32>;
@group(0) @binding(1) var warped: texture_2d<f32>;
@group(0) @binding(2) var result: texture_storage_2d<rgba8unorm, write>;
@group(0) @binding(3) var scene: texture_2d<f32>;

// Below one 8-bit step: any colour the HUD wrote counts.
const CHANGED: f32 = 0.5 / 255.0;

fn hud(p: vec2<i32>, last: vec2<i32>) -> bool {
    let q = clamp(p, vec2<i32>(0), last);
    let d = abs(textureLoad(original, q, 0).rgb - textureLoad(scene, q, 0).rgb);
    return max(d.r, max(d.g, d.b)) > CHANGED;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(result);
    if any(id.xy >= size) { return; }
    let p = vec2<i32>(id.xy);
    let last = vec2<i32>(size) - 1;
    let here = textureLoad(original, p, 0);
    // One pixel around the HUD too: its faintest filtered edge may round to the scene's value.
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            if hud(p + vec2<i32>(x, y), last) {
                textureStore(result, p, here);
                return;
            }
        }
    }
    let side = min(f32(id.x) + 0.5, f32(size.x) - f32(id.x) - 0.5) / f32(size.x);
    textureStore(result, p, mix(here, textureLoad(warped, p, 0), smoothstep(0.0, 0.035, side)));
}
