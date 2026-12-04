use glam::Vec2;

/// Parameter t (0 = a, 1 = b) des Punkts auf der Geraden durch a, b, der p am
/// nächsten liegt. Nicht auf 0..1 begrenzt.
pub fn project_t(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 <= f32::EPSILON {
        return 0.0;
    }
    (p - a).dot(ab) / len2
}

/// Vorzeichenbehafteter Abstand von p zur Geraden a→b (positiv = links).
pub fn signed_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len = ab.length();
    if len <= f32::EPSILON {
        return p.distance(a);
    }
    ab.perp_dot(p - a) / len
}

/// Abstand von p zur Strecke a–b.
pub fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let t = project_t(p, a, b).clamp(0.0, 1.0);
    p.distance(a.lerp(b, t))
}

/// Schnitt der Strecken p0–p1 und a–b. Liefert (s, t) mit Schnittpunkt
/// `p0 + s (p1 - p0) = a + t (b - a)`, beide in 0..1.
pub fn segment_intersection(p0: Vec2, p1: Vec2, a: Vec2, b: Vec2) -> Option<(f32, f32)> {
    let r = p1 - p0;
    let q = b - a;
    let denom = r.perp_dot(q);
    if denom.abs() <= 1e-12 {
        return None;
    }
    let d = a - p0;
    let s = d.perp_dot(q) / denom;
    let t = d.perp_dot(r) / denom;
    if (0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&t) {
        Some((s, t))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distances() {
        let a = Vec2::new(0.0, 0.0);
        let b = Vec2::new(2.0, 0.0);
        assert!((signed_distance(Vec2::new(1.0, 1.0), a, b) - 1.0).abs() < 1e-6);
        assert!((signed_distance(Vec2::new(1.0, -1.0), a, b) + 1.0).abs() < 1e-6);
        assert!((project_t(Vec2::new(1.5, 3.0), a, b) - 0.75).abs() < 1e-6);
        assert!((segment_distance(Vec2::new(3.0, 0.0), a, b) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn intersection() {
        let (s, t) = segment_intersection(
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(0.0, 0.0),
            Vec2::new(4.0, 0.0),
        )
        .unwrap();
        assert!((s - 0.5).abs() < 1e-6 && (t - 0.25).abs() < 1e-6);
        assert!(
            segment_intersection(
                Vec2::new(5.0, -1.0),
                Vec2::new(5.0, 1.0),
                Vec2::ZERO,
                Vec2::new(4.0, 0.0)
            )
            .is_none()
        );
    }
}
