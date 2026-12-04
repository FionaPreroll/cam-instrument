// Leuchtende Linien und Punkte (Saiten, Knochen, Gelenke) als Instanzen.

@group(0) @binding(0) var<uniform> view: View;

struct Inst {
    @location(0) p0: vec2f,
    @location(1) p1: vec2f,
    @location(2) color: vec4f,   // rgb * Intensität (HDR), a = Deckkraft
    @location(3) width: vec4f,   // x = halbe Kernbreite, y = Glühradius, z = 1: ohne Kappen (Polylinie)
};

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,
    @location(1) p0: vec2f,
    @location(2) p1: vec2f,
    @location(3) color: vec4f,
    @location(4) width: vec4f,
};

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: Inst) -> VsOut {
    var dir = inst.p1 - inst.p0;
    let len = length(dir);
    if (len < 1e-6) {
        dir = vec2f(1.0, 0.0);
    } else {
        dir = dir / len;
    }
    let nrm = vec2f(-dir.y, dir.x);
    let ext = max(inst.width.y, inst.width.x) + view.px * 2.0;
    // Zwei Dreiecke: Ecken (0,0) (1,0) (0,1) (0,1) (1,0) (1,1)
    var corner = array<vec2f, 6>(
        vec2f(0.0, -1.0), vec2f(1.0, -1.0), vec2f(0.0, 1.0),
        vec2f(0.0, 1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    );
    let c = corner[vi];
    // Segmente einer Polylinie überlappen sich nicht (sonst addiert sich das Glühen).
    let cap = select(ext, 0.0, inst.width.z > 0.5);
    let base = select(inst.p0 - dir * cap, inst.p1 + dir * cap, c.x > 0.5);
    let local = base + nrm * ext * c.y;
    var out: VsOut;
    out.pos = vec4f(to_ndc(local, view), 0.0, 1.0);
    out.local = local;
    out.p0 = inst.p0;
    out.p1 = inst.p1;
    out.color = inst.color;
    out.width = inst.width;
    return out;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4f {
    let ab = in.p1 - in.p0;
    let l2 = dot(ab, ab);
    var t = 0.0;
    if (l2 > 1e-12) {
        t = dot(in.local - in.p0, ab) / l2;
        if (in.width.z < 0.5) {
            t = clamp(t, 0.0, 1.0);
        }
    }
    let d = length(in.local - (in.p0 + ab * t));
    let core_w = max(in.width.x, view.px * 0.75);
    let aa = view.px * 1.2;
    let core = 1.0 - smoothstep(core_w - aa, core_w + aa, d);
    let g = max(in.width.y, 1e-5);
    let glow = exp(-(d * d) / (g * g * 0.18)) * 0.55;
    let a = (core + glow) * in.color.a;
    return vec4f(in.color.rgb * a, 0.0);
}
