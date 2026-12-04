use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

/// Anzahl der Landmarks pro Hand (MediaPipe-Topologie).
pub const NUM_LANDMARKS: usize = 21;

/// Indizes der MediaPipe-Hand-Landmarks.
pub mod lm {
    pub const WRIST: usize = 0;
    pub const THUMB_CMC: usize = 1;
    pub const THUMB_MCP: usize = 2;
    pub const THUMB_IP: usize = 3;
    pub const THUMB_TIP: usize = 4;
    pub const INDEX_MCP: usize = 5;
    pub const INDEX_PIP: usize = 6;
    pub const INDEX_DIP: usize = 7;
    pub const INDEX_TIP: usize = 8;
    pub const MIDDLE_MCP: usize = 9;
    pub const MIDDLE_PIP: usize = 10;
    pub const MIDDLE_DIP: usize = 11;
    pub const MIDDLE_TIP: usize = 12;
    pub const RING_MCP: usize = 13;
    pub const RING_PIP: usize = 14;
    pub const RING_DIP: usize = 15;
    pub const RING_TIP: usize = 16;
    pub const PINKY_MCP: usize = 17;
    pub const PINKY_PIP: usize = 18;
    pub const PINKY_DIP: usize = 19;
    pub const PINKY_TIP: usize = 20;

    /// Fingerspitzen von Daumen bis kleinem Finger.
    pub const TIPS: [usize; 5] = [THUMB_TIP, INDEX_TIP, MIDDLE_TIP, RING_TIP, PINKY_TIP];
}

/// Knochen als Paare von Landmark-Indizes, zum Zeichnen des Skeletts.
pub const BONES: [(usize, usize); 21] = [
    (0, 1),
    (1, 2),
    (2, 3),
    (3, 4),
    (0, 5),
    (5, 6),
    (6, 7),
    (7, 8),
    (5, 9),
    (9, 10),
    (10, 11),
    (11, 12),
    (9, 13),
    (13, 14),
    (14, 15),
    (15, 16),
    (13, 17),
    (17, 18),
    (18, 19),
    (19, 20),
    (0, 17),
];

/// Stabile Kennung einer getrackten Hand über mehrere Frames.
pub type HandId = u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Handedness {
    Left,
    #[default]
    Right,
}

impl Handedness {
    pub fn flipped(self) -> Self {
        match self {
            Handedness::Left => Handedness::Right,
            Handedness::Right => Handedness::Left,
        }
    }
}

/// Eine erkannte Hand mit 21 Landmarks im Aspekt-Raum (siehe Crate-Doku).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hand {
    pub id: HandId,
    pub handedness: Handedness,
    /// Konfidenz der Hand-Präsenz, 0..1.
    pub score: f32,
    pub landmarks: [Vec3; NUM_LANDMARKS],
}

impl Hand {
    /// Landmark als 2D-Punkt.
    #[inline]
    pub fn p(&self, i: usize) -> Vec2 {
        self.landmarks[i].truncate()
    }

    /// Referenzgröße der Hand: Abstand Handgelenk zum Mittelfinger-Grundgelenk.
    /// Alle Gesten-Schwellen werden relativ dazu angegeben, damit der Abstand
    /// zur Kamera keine Rolle spielt.
    pub fn size(&self) -> f32 {
        let a = self.p(lm::WRIST).distance(self.p(lm::MIDDLE_MCP));
        // Zusätzlich die Handbreite heranziehen, damit eine stark gekippte
        // Hand nicht zu klein geschätzt wird.
        let b = self.p(lm::INDEX_MCP).distance(self.p(lm::PINKY_MCP)) * 1.3;
        a.max(b).max(1e-4)
    }

    /// Mittelpunkt der Handfläche.
    pub fn palm_center(&self) -> Vec2 {
        (self.p(lm::WRIST)
            + self.p(lm::INDEX_MCP)
            + self.p(lm::MIDDLE_MCP)
            + self.p(lm::RING_MCP)
            + self.p(lm::PINKY_MCP))
            / 5.0
    }

    /// Horizontal gespiegelte Kopie (x -> aspect - x), Händigkeit getauscht.
    pub fn mirrored(&self, aspect: f32) -> Hand {
        let mut h = self.clone();
        for p in &mut h.landmarks {
            p.x = aspect - p.x;
        }
        h.handedness = h.handedness.flipped();
        h
    }
}

/// Ergebnis der Handerkennung für ein Kamerabild.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct HandFrame {
    /// Zeitpunkt der Aufnahme des Kamerabilds in Sekunden (siehe [`crate::time`]).
    pub ts: f64,
    /// Breite / Höhe des Kamerabilds.
    pub aspect: f32,
    pub hands: SmallVec<[Hand; 4]>,
    /// Laufzeit der Handerkennung für dieses Bild in Millisekunden.
    #[serde(default)]
    pub inference_ms: f32,
}

impl HandFrame {
    pub fn empty(ts: f64, aspect: f32) -> Self {
        HandFrame {
            ts,
            aspect,
            hands: SmallVec::new(),
            inference_ms: 0.0,
        }
    }

    pub fn hand(&self, id: HandId) -> Option<&Hand> {
        self.hands.iter().find(|h| h.id == id)
    }

    /// Horizontal gespiegelte Kopie.
    pub fn mirrored(&self) -> HandFrame {
        HandFrame {
            ts: self.ts,
            aspect: self.aspect,
            hands: self.hands.iter().map(|h| h.mirrored(self.aspect)).collect(),
            inference_ms: self.inference_ms,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hand() -> Hand {
        let mut landmarks = [Vec3::ZERO; NUM_LANDMARKS];
        landmarks[lm::WRIST] = Vec3::new(0.5, 0.8, 0.0);
        landmarks[lm::MIDDLE_MCP] = Vec3::new(0.5, 0.6, 0.0);
        landmarks[lm::INDEX_MCP] = Vec3::new(0.45, 0.6, 0.0);
        landmarks[lm::PINKY_MCP] = Vec3::new(0.58, 0.62, 0.0);
        Hand {
            id: 1,
            handedness: Handedness::Left,
            score: 1.0,
            landmarks,
        }
    }

    #[test]
    fn size_is_wrist_to_middle_mcp() {
        let h = hand();
        assert!((h.size() - 0.2).abs() < 1e-5);
    }

    #[test]
    fn mirror_roundtrip() {
        let h = hand();
        let m = h.mirrored(1.5);
        assert_eq!(m.handedness, Handedness::Right);
        assert!((m.landmarks[0].x - 1.0).abs() < 1e-6);
        let back = m.mirrored(1.5);
        assert_eq!(back.handedness, h.handedness);
        for (a, b) in back.landmarks.iter().zip(h.landmarks.iter()) {
            assert!((*a - *b).length() < 1e-6);
        }
    }
}
