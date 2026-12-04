// HDR image + bloom, tone mapping, output.

@group(0) @binding(0) var hdr: texture_2d<f32>;
@group(0) @binding(1) var bloom: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;
@group(0) @binding(3) var<uniform> params: CompositeParams;

struct CompositeParams {
    bloom_intensity: f32,
    exposure: f32,
    srgb_output: f32,
    vignette: f32,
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

// ACES approximation (Narkowicz).
fn aces(x: vec3f) -> vec3f {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3f(0.0), vec3f(1.0));
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let base = textureSampleLevel(hdr, samp, in.uv, 0.0).rgb;
    let b = textureSampleLevel(bloom, samp, in.uv, 0.0).rgb;
    var c = (base + b * params.bloom_intensity) * params.exposure;
    c = aces(c);
    let d = length(in.uv - 0.5);
    c = c * (1.0 - params.vignette * smoothstep(0.45, 0.9, d));
    if (params.srgb_output < 0.5) {
        c = pow(c, vec3f(1.0 / 2.2));
    }
    return vec4f(c, 1.0);
}
