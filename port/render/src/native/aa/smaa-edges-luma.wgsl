// Adapted from dmnsgn/shaders-smaa (MIT, see LICENSE.md). Shared fullscreen vertex,
// SMAA 1x, globals for all textures and samplers for Mali drivers (finding 153).
// SMAA pass 1: edge detection. Writes the left/top edge pair, and discards
// where there is none: the stencil-like early out the reference relies on.

const SMAA_THRESHOLD: f32 = 0.1;
const SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR: f32 = 2.0;

// Neighbor coordinates for the edge detection functions. Affine in texCoord,
// so they can be computed in the vertex stage and interpolated.
fn smaaEdgeDetectionOffsets(texCoord: vec2f, texelSize: vec2f) -> array<vec4f, 3> {
  return array<vec4f, 3>(
    texelSize.xyxy * vec4f(-1.0, 0.0, 0.0, -1.0) + texCoord.xyxy,
    texelSize.xyxy * vec4f(1.0, 0.0, 0.0, 1.0) + texCoord.xyxy,
    texelSize.xyxy * vec4f(-2.0, 0.0, 0.0, -2.0) + texCoord.xyxy
  );
}

fn smaaSampleColor(texCoord: vec2f) -> vec3f {
  return textureSampleLevel(uColorTexture, uPointSampler, texCoord, 0.0).rgb;
}

fn smaaLumaEdgeDetection(
  texCoord: vec2f,
  offset0: vec4f,
  offset1: vec4f,
  offset2: vec4f,
  threshold: vec2f
) -> vec2f {
  let weights = vec3f(0.2126, 0.7152, 0.0722);
  let L = dot(smaaSampleColor(texCoord), weights);

  let Lleft = dot(smaaSampleColor(offset0.xy), weights);
  let Ltop = dot(smaaSampleColor(offset0.zw), weights);

  var delta = vec4f(abs(L - vec2f(Lleft, Ltop)), 0.0, 0.0);
  var edges = step(threshold, delta.xy);

  if (dot(edges, vec2f(1.0)) == 0.0) {
    discard;
  }

  let Lright = dot(smaaSampleColor(offset1.xy), weights);
  let Lbottom = dot(smaaSampleColor(offset1.zw), weights);
  delta = vec4f(delta.xy, abs(L - vec2f(Lright, Lbottom)));

  // Maximum delta in the direct neighborhood
  var maxDelta = max(delta.xy, delta.zw);

  let Lleftleft = dot(smaaSampleColor(offset2.xy), weights);
  let Ltoptop = dot(smaaSampleColor(offset2.zw), weights);
  delta = vec4f(delta.xy, abs(vec2f(Lleft, Ltop) - vec2f(Lleftleft, Ltoptop)));

  maxDelta = max(maxDelta, delta.zw);
  let finalDelta = max(maxDelta.x, maxDelta.y);

  // Local contrast adaptation
  edges *= step(vec2f(finalDelta), SMAA_LOCAL_CONTRAST_ADAPTATION_FACTOR * delta.xy);

  return edges;
}
@group(0) @binding(0) var uPointSampler: sampler;
@group(0) @binding(1) var uColorTexture: texture_2d<f32>;

@fragment
fn fragmentMain(input: VertexOutput) -> @location(0) vec4f {
  let texelSize = 1.0 / vec2f(textureDimensions(uColorTexture));
  let offsets = smaaEdgeDetectionOffsets(input.texCoord, texelSize);

  let edges = smaaLumaEdgeDetection(
    input.texCoord,
    offsets[0],
    offsets[1],
    offsets[2],
    vec2f(SMAA_THRESHOLD)
  );

  return vec4f(edges, 0.0, 1.0);
}
