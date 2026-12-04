use cam_core::{Handedness, NUM_LANDMARKS};
use glam::{Vec2, Vec3};

/// A string as it should be drawn.
#[derive(Debug, Clone, Copy)]
pub struct StringVisual {
    pub id: u32,
    pub a: Vec2,
    pub b: Vec2,
    /// 0 (low) .. 1 (high), picks the color from the gradient.
    pub pitch_t: f32,
    /// Vibration energy from the audio engine (0 = still).
    pub energy: f32,
    /// Time (s) and position (0..1) of the last pluck.
    pub last_pluck: f32,
    pub pluck_t: f32,
    /// Finger pushes the string out (position, distance).
    pub push: Option<(f32, f32)>,
    /// Highlight (grabbed), 0..1.
    pub highlight: f32,
    /// Deletion progress 0..1.
    pub delete: f32,
    /// Preview while stretching.
    pub preview: bool,
}

/// A hand as it should be drawn.
#[derive(Debug, Clone, Copy)]
pub struct HandVisual {
    pub landmarks: [Vec3; NUM_LANDMARKS],
    pub handedness: Handedness,
    pub pinching: bool,
    /// Opacity (for fading in and out).
    pub alpha: f32,
}

/// Everything drawn in one frame.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    /// Aspect ratio of the camera image (aspect space).
    pub aspect: f32,
    pub strings: Vec<StringVisual>,
    pub hands: Vec<HandVisual>,
    pub show_skeleton: bool,
    /// Seconds since start.
    pub time: f32,
}

/// Points along a vibrating string.
///
/// The shape is the sum of the first vibration modes, weighted like a
/// string plucked at position `pluck_t` (sin(nπβ)/n²), with the
/// energy from the audio engine as amplitude. Visually slow (a few Hz)
/// so that you see the swinging instead of flicker.
pub fn string_points(s: &StringVisual, time: f32, segments: usize) -> Vec<Vec2> {
    let len = s.a.distance(s.b).max(1e-4);
    let normal = (s.b - s.a).perp() / len;
    let beta = s.pluck_t.clamp(0.05, 0.95);
    let since = (time - s.last_pluck).max(0.0);
    let amp = (s.energy * 0.5).min(0.08) * len.min(1.0) * 0.6;
    let mut pts = Vec::with_capacity(segments + 1);
    for i in 0..=segments {
        let x = i as f32 / segments as f32;
        let mut y = 0.0;
        for n in 1..=4 {
            let nf = n as f32;
            let w = (nf * std::f32::consts::PI * beta).sin() / (nf * nf);
            let phase = std::f32::consts::TAU * (7.0 + 3.0 * nf) * since;
            y += w * (nf * std::f32::consts::PI * x).sin() * phase.cos();
        }
        let mut d = y * amp;
        if let Some((pt, off)) = s.push {
            // Finger pushes: triangle shape with its peak at the finger.
            let pt = pt.clamp(0.02, 0.98);
            let tri = if x < pt {
                x / pt
            } else {
                (1.0 - x) / (1.0 - pt)
            };
            d += off * tri * 0.85;
        }
        pts.push(s.a.lerp(s.b, x) + normal * d);
    }
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sv() -> StringVisual {
        StringVisual {
            id: 0,
            a: Vec2::new(0.2, 0.5),
            b: Vec2::new(1.0, 0.5),
            pitch_t: 0.5,
            energy: 0.0,
            last_pluck: 0.0,
            pluck_t: 0.5,
            push: None,
            highlight: 0.0,
            delete: 0.0,
            preview: false,
        }
    }

    #[test]
    fn resting_string_is_straight() {
        let pts = string_points(&sv(), 1.0, 16);
        assert_eq!(pts.len(), 17);
        assert!(pts.iter().all(|p| (p.y - 0.5).abs() < 1e-6));
    }

    #[test]
    fn push_bends_towards_finger() {
        let s = StringVisual {
            push: Some((0.5, 0.02)),
            ..sv()
        };
        let pts = string_points(&s, 1.0, 16);
        assert!((pts[8].y - 0.5).abs() > 0.01);
        assert!((pts[0].y - 0.5).abs() < 1e-6 && (pts[16].y - 0.5).abs() < 1e-6);
    }
}
