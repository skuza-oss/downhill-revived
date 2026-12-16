// Directional FXAA (Lottes, FXAA Console). On the gamma-encoded final picture,
// before the touch controls. Only follow edges with significant local contrast.
@group(0) @binding(0) var linearSampler: sampler;
@group(0) @binding(1) var picture: texture_2d<f32>;

fn color(uv: vec2f) -> vec3f {
    return textureSampleLevel(picture, linearSampler, uv, 0.0).rgb;
}

fn luma(rgb: vec3f) -> f32 {
    return dot(rgb, vec3f(0.299, 0.587, 0.114));
}

@fragment
fn fragmentMain(input: VertexOutput) -> @location(0) vec4f {
    let uv = input.texCoord;
    let px = 1.0 / vec2f(textureDimensions(picture));
    let center = color(uv);
    let nw = luma(color(uv - px));
    let ne = luma(color(uv + vec2f(px.x, -px.y)));
    let sw = luma(color(uv + vec2f(-px.x, px.y)));
    let se = luma(color(uv + px));
    let low = min(luma(center), min(min(nw, ne), min(sw, se)));
    let high = max(luma(center), max(max(nw, ne), max(sw, se)));
    if (high - low < max(0.03125, high * 0.125)) {
        return vec4f(center, 1.0);
    }
    let tangent = vec2f(sw + se - nw - ne, nw + sw - ne - se);
    let damping = max((nw + ne + sw + se) / 32.0, 1.0 / 128.0);
    let span = clamp(tangent / (min(abs(tangent.x), abs(tangent.y)) + damping),
                     vec2f(-8.0), vec2f(8.0)) * px;
    let inner = 0.5 * (color(uv - span / 6.0) + color(uv + span / 6.0));
    let outer = inner * 0.5 + 0.25 * (color(uv - span * 0.5) + color(uv + span * 0.5));
    let y = luma(outer);
    return vec4f(select(outer, inner, y < low || y > high), 1.0);
}
