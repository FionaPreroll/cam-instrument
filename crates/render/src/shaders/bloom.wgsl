// Bloom: brightness threshold, downsample chain (13 taps), upsample (tent).

@group(0) @binding(0) var src: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
@group(0) @binding(2) var<uniform> params: BloomParams;

struct BloomParams {
    threshold: f32,
    knee: f32,
    intensity: f32,
    radius: f32,
};

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let x = f32((i << 1u) & 2u);
    let y = f32(i & 2u);
    var out: VsOut;
    out.pos = vec4f(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0, 1.0);
    out.uv = vec2f(x, y);
    return out;
}

fn sample13(uv: vec2f) -> vec3f {
    let t = 1.0 / vec2f(textureDimensions(src));
    let a = textureSampleLevel(src, samp, uv + t * vec2f(-2.0, -2.0), 0.0).rgb;
    let b = textureSampleLevel(src, samp, uv + t * vec2f(0.0, -2.0), 0.0).rgb;
    let c = textureSampleLevel(src, samp, uv + t * vec2f(2.0, -2.0), 0.0).rgb;
    let d = textureSampleLevel(src, samp, uv + t * vec2f(-2.0, 0.0), 0.0).rgb;
    let e = textureSampleLevel(src, samp, uv, 0.0).rgb;
    let f = textureSampleLevel(src, samp, uv + t * vec2f(2.0, 0.0), 0.0).rgb;
    let g = textureSampleLevel(src, samp, uv + t * vec2f(-2.0, 2.0), 0.0).rgb;
    let h = textureSampleLevel(src, samp, uv + t * vec2f(0.0, 2.0), 0.0).rgb;
    let i = textureSampleLevel(src, samp, uv + t * vec2f(2.0, 2.0), 0.0).rgb;
    let j = textureSampleLevel(src, samp, uv + t * vec2f(-1.0, -1.0), 0.0).rgb;
    let k = textureSampleLevel(src, samp, uv + t * vec2f(1.0, -1.0), 0.0).rgb;
    let l = textureSampleLevel(src, samp, uv + t * vec2f(-1.0, 1.0), 0.0).rgb;
    let m = textureSampleLevel(src, samp, uv + t * vec2f(1.0, 1.0), 0.0).rgb;
    var o = e * 0.125;
    o = o + (a + c + g + i) * 0.03125;
    o = o + (b + d + f + h) * 0.0625;
    o = o + (j + k + l + m) * 0.125;
    return o;
}

@fragment
fn fs_prefilter(in: VsOut) -> @location(0) vec4f {
    let c = sample13(in.uv);
    let br = max(c.r, max(c.g, c.b));
    // Soft knee around the threshold.
    var soft = br - params.threshold + params.knee;
    soft = clamp(soft, 0.0, 2.0 * params.knee);
    soft = soft * soft / (4.0 * params.knee + 1e-4);
    let contrib = max(soft, br - params.threshold) / max(br, 1e-4);
    return vec4f(min(c * contrib, vec3f(64.0)), 1.0);
}

@fragment
fn fs_down(in: VsOut) -> @location(0) vec4f {
    return vec4f(sample13(in.uv), 1.0);
}

@fragment
fn fs_up(in: VsOut) -> @location(0) vec4f {
    let t = params.radius / vec2f(textureDimensions(src));
    var o = textureSampleLevel(src, samp, in.uv, 0.0).rgb * 4.0;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(-t.x, 0.0), 0.0).rgb * 2.0;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(t.x, 0.0), 0.0).rgb * 2.0;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(0.0, -t.y), 0.0).rgb * 2.0;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(0.0, t.y), 0.0).rgb * 2.0;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(-t.x, -t.y), 0.0).rgb;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(t.x, -t.y), 0.0).rgb;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(-t.x, t.y), 0.0).rgb;
    o = o + textureSampleLevel(src, samp, in.uv + vec2f(t.x, t.y), 0.0).rgb;
    return vec4f(o / 16.0, 1.0);
}
