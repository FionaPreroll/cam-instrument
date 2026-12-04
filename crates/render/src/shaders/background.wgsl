// Camera image as background, tinted according to the theme.

@group(0) @binding(0) var<uniform> view: View;
@group(0) @binding(1) var cam_tex: texture_2d<f32>;
@group(0) @binding(2) var cam_sampler: sampler;
@group(0) @binding(3) var<uniform> bg: Background;

struct Background {
    color: vec4f,      // color outside the camera image
    tint: vec4f,       // rgb = tint, a = tint strength
    params: vec4f,     // x = brightness, y = desaturation, z = camera present, w = vignette
};

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) ndc: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VsOut {
    let x = f32((i << 1u) & 2u) * 2.0 - 1.0;
    let y = f32(i & 2u) * 2.0 - 1.0;
    var out: VsOut;
    out.pos = vec4f(x, y, 0.0, 1.0);
    out.ndc = vec2f(x, y);
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let n = (in.ndc - view.offset) / view.scale;
    let uv = vec2f((n.x + 1.0) * 0.5, (1.0 - n.y) * 0.5);
    var col = bg.color.rgb;
    if (uv.x >= 0.0 && uv.x <= 1.0 && uv.y >= 0.0 && uv.y <= 1.0) {
        var su = uv.x;
        if (view.mirror > 0.5) {
            su = 1.0 - uv.x;
        }
        var c = bg.color.rgb;
        if (bg.params.z > 0.5) {
            c = textureSampleLevel(cam_tex, cam_sampler, vec2f(su, uv.y), 0.0).rgb;
        }
        let lum = dot(c, vec3f(0.2126, 0.7152, 0.0722));
        c = mix(c, vec3f(lum), bg.params.y);
        c = mix(c, lum * bg.tint.rgb * 2.0, bg.tint.a);
        c = c * bg.params.x;
        // Slight vignette in the camera image.
        let d = length((uv - 0.5) * vec2f(1.0, 0.8));
        c = c * (1.0 - bg.params.w * smoothstep(0.35, 0.85, d));
        col = c;
    }
    return vec4f(col, 1.0);
}
