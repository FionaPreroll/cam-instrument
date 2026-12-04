// Draw particles.

struct Particle {
    pos: vec2f,
    vel: vec2f,
    color: vec4f,
    life: f32,
    max_life: f32,
    size: f32,
    drag: f32,
};

@group(0) @binding(0) var<uniform> view: View;
@group(1) @binding(0) var<storage, read> draw_particles: array<Particle>;

struct VsOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
};

@vertex
fn vs_draw(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> VsOut {
    let p = draw_particles[ii];
    var corner = array<vec2f, 6>(
        vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, 1.0),
        vec2f(-1.0, 1.0), vec2f(1.0, -1.0), vec2f(1.0, 1.0),
    );
    let c = corner[vi];
    var out: VsOut;
    if (p.life <= 0.0) {
        out.pos = vec4f(2.0, 2.0, 2.0, 1.0);
        out.uv = vec2f(0.0);
        out.color = vec4f(0.0);
        return out;
    }
    let k = clamp(p.life / max(p.max_life, 1e-4), 0.0, 1.0);
    let size = p.size * (0.35 + 0.65 * k);
    // Slightly stretched in the direction of motion.
    let speed = length(p.vel);
    var dir = vec2f(1.0, 0.0);
    if (speed > 1e-5) {
        dir = p.vel / speed;
    }
    let nrm = vec2f(-dir.y, dir.x);
    let stretch = 1.0 + min(speed * 6.0, 2.5);
    let local = p.pos + dir * c.x * size * stretch + nrm * c.y * size;
    out.pos = vec4f(to_ndc(local, view), 0.0, 1.0);
    out.uv = c;
    out.color = vec4f(p.color.rgb * p.color.a * k * k, 1.0);
    return out;
}

@fragment
fn fs_draw(in: VsOut) -> @location(0) vec4f {
    let d = length(in.uv);
    let a = max(1.0 - d, 0.0);
    return vec4f(in.color.rgb * a * a, 0.0);
}
