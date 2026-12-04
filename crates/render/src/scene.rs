use cam_core::{Handedness, NUM_LANDMARKS};
use glam::{Vec2, Vec3};

/// Eine Saite, wie sie gezeichnet werden soll.
#[derive(Debug, Clone, Copy)]
pub struct StringVisual {
    pub id: u32,
    pub a: Vec2,
    pub b: Vec2,
    /// 0 (tief) .. 1 (hoch), wählt die Farbe aus dem Verlauf.
    pub pitch_t: f32,
    /// Schwingungsenergie aus der Audio-Engine (0 = ruhig).
    pub energy: f32,
    /// Zeitpunkt (s) und Position (0..1) des letzten Anschlags.
    pub last_pluck: f32,
    pub pluck_t: f32,
    /// Finger drückt die Saite aus (Position, Abstand).
    pub push: Option<(f32, f32)>,
    /// Hervorheben (gegriffen), 0..1.
    pub highlight: f32,
    /// Fortschritt des Löschens 0..1.
    pub delete: f32,
    /// Vorschau beim Spannen.
    pub preview: bool,
}

/// Eine Hand, wie sie gezeichnet werden soll.
#[derive(Debug, Clone, Copy)]
pub struct HandVisual {
    pub landmarks: [Vec3; NUM_LANDMARKS],
    pub handedness: Handedness,
    pub pinching: bool,
    /// Deckkraft (für Ein-/Ausblenden).
    pub alpha: f32,
}

/// Alles, was in einem Bild gezeichnet wird.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    /// Seitenverhältnis des Kamerabilds (Aspekt-Raum).
    pub aspect: f32,
    pub strings: Vec<StringVisual>,
    pub hands: Vec<HandVisual>,
    pub show_skeleton: bool,
    /// Sekunden seit Start.
    pub time: f32,
}

/// Punkte entlang einer schwingenden Saite.
///
/// Die Form ist die Summe der ersten Schwingungsmoden, gewichtet wie bei
/// einer an Position `pluck_t` gezupften Saite (sin(nπβ)/n²), mit der
/// Energie aus der Audio-Engine als Amplitude. Visuell langsam (einige Hz),
/// damit man das Schwingen sieht statt ein Flimmern.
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
            // Finger drückt: Dreiecksform mit Spitze am Finger.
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
