struct View {
    scale: vec2f,
    offset: vec2f,
    aspect: f32,
    time: f32,
    mirror: f32,
    px: f32,
    resolution: vec2f,
    _pad: vec2f,
};

// Aspekt-Raum (x 0..aspect, y 0..1, y nach unten) -> NDC.
fn to_ndc(p: vec2f, v: View) -> vec2f {
    return vec2f(((p.x / v.aspect) * 2.0 - 1.0) * v.scale.x, (1.0 - p.y * 2.0) * v.scale.y) + v.offset;
}
