//! Synthetic hands for tests and the demo mode.
//!
//! Generates plausible MediaPipe landmarks from a few parameters
//! (position, size, rotation, finger curl, pinch).

use glam::{Vec2, Vec3};

use crate::{Hand, HandId, Handedness, NUM_LANDMARKS, lm};

/// Open right hand, wrist at the origin, fingers pointing up (−y),
/// distance wrist → middle finger MCP = 1.
const TEMPLATE: [[f32; 2]; NUM_LANDMARKS] = [
    [0.0, 0.0],
    [-0.35, -0.15],
    [-0.6, -0.35],
    [-0.78, -0.55],
    [-0.92, -0.72],
    [-0.3, -0.95],
    [-0.35, -1.35],
    [-0.38, -1.6],
    [-0.4, -1.82],
    [0.0, -1.0],
    [0.0, -1.45],
    [0.0, -1.72],
    [0.0, -1.95],
    [0.25, -0.93],
    [0.3, -1.33],
    [0.33, -1.57],
    [0.35, -1.78],
    [0.47, -0.82],
    [0.55, -1.12],
    [0.6, -1.3],
    [0.63, -1.47],
];

/// Parameters of a synthetic hand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynthHand {
    pub id: HandId,
    pub handedness: Handedness,
    /// Wrist position in aspect space.
    pub wrist: Vec2,
    /// Distance wrist → middle finger MCP.
    pub size: f32,
    /// Rotation in radians (0 = fingers point up).
    pub angle: f32,
    /// Curl per finger (thumb to pinky), 0 = straight, 1 = fist.
    pub curl: [f32; 5],
    /// 0 = open, 1 = thumb and index fingertips touch.
    pub pinch: f32,
}

impl SynthHand {
    pub fn new(id: HandId, handedness: Handedness, wrist: Vec2, size: f32) -> Self {
        SynthHand {
            id,
            handedness,
            wrist,
            size,
            angle: 0.0,
            curl: [0.0; 5],
            pinch: 0.0,
        }
    }

    /// Position of the pinch midpoint when `pinch = 1`.
    pub fn pinch_point(&self) -> Vec2 {
        self.with_pinch(1.0).build().pinch_mid()
    }

    pub fn with_pinch(mut self, pinch: f32) -> Self {
        self.pinch = pinch;
        self
    }

    pub fn with_curl(mut self, curl: [f32; 5]) -> Self {
        self.curl = curl;
        self
    }

    /// Moves the hand so that the pinch midpoint is at `p`.
    pub fn with_pinch_at(mut self, p: Vec2) -> Self {
        let current = self.with_pinch(1.0).build().pinch_mid();
        self.wrist += p - current;
        self
    }

    /// Moves the hand so that the index fingertip is at `p`.
    pub fn with_index_tip_at(mut self, p: Vec2) -> Self {
        let current = self.build().p(lm::INDEX_TIP);
        self.wrist += p - current;
        self
    }

    pub fn build(&self) -> Hand {
        let mut pts: [Vec2; NUM_LANDMARKS] = TEMPLATE.map(|[x, y]| Vec2::new(x, y));
        let wrist = pts[lm::WRIST];

        // Curl fingers: joints move towards the palm.
        let fingers: [[usize; 4]; 5] = [
            [lm::THUMB_CMC, lm::THUMB_MCP, lm::THUMB_IP, lm::THUMB_TIP],
            [lm::INDEX_MCP, lm::INDEX_PIP, lm::INDEX_DIP, lm::INDEX_TIP],
            [
                lm::MIDDLE_MCP,
                lm::MIDDLE_PIP,
                lm::MIDDLE_DIP,
                lm::MIDDLE_TIP,
            ],
            [lm::RING_MCP, lm::RING_PIP, lm::RING_DIP, lm::RING_TIP],
            [lm::PINKY_MCP, lm::PINKY_PIP, lm::PINKY_DIP, lm::PINKY_TIP],
        ];
        for (f, joints) in fingers.iter().enumerate() {
            let c = self.curl[f].clamp(0.0, 1.0);
            if c <= 0.0 {
                continue;
            }
            let mcp = pts[joints[0]];
            let pip = pts[joints[1]];
            let to_wrist = wrist - mcp;
            let (pip_c, dip_c, tip_c) = if f == 0 {
                // The thumb folds over the palm.
                let palm = Vec2::new(-0.1, -0.7);
                (
                    pts[joints[1]].lerp(Vec2::new(-0.45, -0.45), 0.6),
                    palm + Vec2::new(-0.2, 0.0),
                    palm,
                )
            } else {
                (
                    mcp + (pip - mcp) * 0.75,
                    mcp + (pip - mcp) * 0.55 + to_wrist * 0.15,
                    mcp + to_wrist * 0.35,
                )
            };
            pts[joints[1]] = pts[joints[1]].lerp(pip_c, c);
            pts[joints[2]] = pts[joints[2]].lerp(dip_c, c);
            pts[joints[3]] = pts[joints[3]].lerp(tip_c, c);
        }

        // Pinch: thumb and index fingertips meet.
        let p = self.pinch.clamp(0.0, 1.0);
        if p > 0.0 {
            let target = pts[lm::THUMB_TIP].lerp(pts[lm::INDEX_TIP], 0.55) + Vec2::new(0.05, 0.25);
            let off = Vec2::new(0.04, 0.0);
            pts[lm::THUMB_TIP] = pts[lm::THUMB_TIP].lerp(target - off, p);
            pts[lm::INDEX_TIP] = pts[lm::INDEX_TIP].lerp(target + off, p);
            pts[lm::THUMB_IP] =
                pts[lm::THUMB_IP].lerp((pts[lm::THUMB_MCP] + target) * 0.5, p * 0.6);
            pts[lm::INDEX_DIP] =
                pts[lm::INDEX_DIP].lerp((pts[lm::INDEX_PIP] + target) * 0.5, p * 0.6);
        }

        let mirror = if self.handedness == Handedness::Left {
            -1.0
        } else {
            1.0
        };
        let (s, c) = self.angle.sin_cos();
        let mut landmarks = [Vec3::ZERO; NUM_LANDMARKS];
        for (i, q) in pts.iter().enumerate() {
            let q = Vec2::new(q.x * mirror, q.y);
            let r = Vec2::new(c * q.x - s * q.y, s * q.x + c * q.y);
            let w = self.wrist + r * self.size;
            landmarks[i] = Vec3::new(w.x, w.y, 0.0);
        }
        Hand {
            id: self.id,
            handedness: self.handedness,
            score: 1.0,
            landmarks,
        }
    }
}

impl Hand {
    /// Midpoint between thumb and index fingertips.
    pub fn pinch_mid(&self) -> Vec2 {
        (self.p(lm::THUMB_TIP) + self.p(lm::INDEX_TIP)) * 0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn size_matches() {
        let h = SynthHand::new(1, Handedness::Right, Vec2::new(0.5, 0.8), 0.1).build();
        assert!((h.size() - 0.1).abs() < 0.015, "{}", h.size());
    }

    #[test]
    fn pinch_closes_gap() {
        let base = SynthHand::new(1, Handedness::Right, Vec2::new(0.5, 0.8), 0.1);
        let open = base.build();
        let closed = base.with_pinch(1.0).build();
        let d = |h: &Hand| h.p(lm::THUMB_TIP).distance(h.p(lm::INDEX_TIP)) / h.size();
        assert!(d(&open) > 0.6);
        assert!(d(&closed) < 0.15);
    }

    #[test]
    fn pinch_at_places_pinch_point() {
        let target = Vec2::new(0.7, 0.4);
        let h = SynthHand::new(1, Handedness::Left, Vec2::new(0.5, 0.8), 0.1)
            .with_pinch_at(target)
            .with_pinch(1.0)
            .build();
        assert!(h.pinch_mid().distance(target) < 1e-5);
    }
}
