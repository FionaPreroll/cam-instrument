// GPU-Partikel: Compute-Shader zum Bewegen, Instanzen zum Zeichnen.

struct Particle {
    pos: vec2f,
    vel: vec2f,
    color: vec4f,
    life: f32,
    max_life: f32,
    size: f32,
    drag: f32,
};

struct Sim {
    dt: f32,
    gravity: f32,
    count: u32,
    time: f32,
};

@group(0) @binding(0) var<storage, read_write> particles: array<Particle>;
@group(0) @binding(1) var<uniform> sim: Sim;

@compute @workgroup_size(64)
fn update(@builtin(global_invocation_id) id: vec3u) {
    if (id.x >= sim.count) {
        return;
    }
    var p = particles[id.x];
    if (p.life <= 0.0) {
        return;
    }
    p.vel = p.vel * exp(-p.drag * sim.dt);
    p.vel.y = p.vel.y + sim.gravity * sim.dt;
    // Leichtes Flirren.
    let s = sin(sim.time * 7.0 + f32(id.x) * 1.7) * 0.02;
    p.vel.x = p.vel.x + s * sim.dt;
    p.pos = p.pos + p.vel * sim.dt;
    p.life = p.life - sim.dt;
    particles[id.x] = p;
}

