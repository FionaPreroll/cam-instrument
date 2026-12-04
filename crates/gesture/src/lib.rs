//! Rule-based gesture recognition on MediaPipe landmarks.
//!
//! All thresholds are relative to the hand size ([`Hand::size`])
//! so that the distance to the camera does not matter.

use std::collections::HashMap;

use cam_core::{Hand, HandFrame, HandId, lm};
use glam::Vec2;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum Gesture {
    #[default]
    None,
    /// Thumb and index fingertips touch.
    Pinch,
    /// All fingers extended.
    OpenPalm,
    /// All fingers curled.
    Fist,
    /// Only the index finger is extended.
    Point,
    /// Thumb up, the rest curled.
    ThumbsUp,
}

impl Gesture {
    pub fn label(self) -> &'static str {
        match self {
            Gesture::None => "–",
            Gesture::Pinch => "Pinch",
            Gesture::OpenPalm => "Open hand",
            Gesture::Fist => "Fist",
            Gesture::Point => "Point",
            Gesture::ThumbsUp => "Thumbs up",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GestureConfig {
    /// Pinch starts below this distance (in hand sizes).
    pub pinch_on: f32,
    /// Pinch only ends above this distance (hysteresis).
    pub pinch_off: f32,
    /// A gesture must be stable for this many frames before it counts.
    pub stable_frames: u32,
}

impl Default for GestureConfig {
    fn default() -> Self {
        GestureConfig {
            pinch_on: 0.30,
            pinch_off: 0.48,
            stable_frames: 2,
        }
    }
}

/// Recognised state of a hand in one frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HandState {
    pub id: HandId,
    pub gesture: Gesture,
    /// Pinch active (with hysteresis).
    pub pinching: bool,
    /// Pinch started in this frame.
    pub pinch_started: bool,
    /// Pinch was released in this frame.
    pub pinch_released: bool,
    /// Midpoint between thumb and index fingertips.
    pub pinch_point: Vec2,
    /// Thumb–index distance in hand sizes.
    pub pinch_distance: f32,
    pub size: f32,
    /// Extended fingers (thumb to pinky).
    pub extended: [bool; 5],
    pub palm_center: Vec2,
}

#[derive(Debug, Default, Clone)]
struct Track {
    pinching: bool,
    pinch_counter: u32,
    stable: Gesture,
    candidate: Gesture,
    candidate_frames: u32,
}

/// Tracks gestures per hand across frames.
#[derive(Debug, Default)]
pub struct GestureRecognizer {
    pub config: GestureConfig,
    tracks: HashMap<HandId, Track>,
}

impl GestureRecognizer {
    pub fn new(config: GestureConfig) -> Self {
        GestureRecognizer {
            config,
            tracks: HashMap::new(),
        }
    }

    pub fn update(&mut self, frame: &HandFrame) -> Vec<HandState> {
        self.tracks
            .retain(|id, _| frame.hands.iter().any(|h| h.id == *id));
        let cfg = self.config;
        frame
            .hands
            .iter()
            .map(|hand| {
                let t = self.tracks.entry(hand.id).or_default();
                analyze(hand, t, &cfg)
            })
            .collect()
    }
}

/// Is a finger (1 = index to 4 = pinky) extended?
fn finger_extended(hand: &Hand, finger: usize) -> bool {
    let base = 1 + finger * 4; // MCP index
    let (mcp, pip, dip, tip) = (
        hand.p(base),
        hand.p(base + 1),
        hand.p(base + 2),
        hand.p(base + 3),
    );
    let wrist = hand.p(lm::WRIST);
    let farther = wrist.distance(tip) > wrist.distance(pip) * 1.1;
    let a = (pip - mcp).normalize_or_zero();
    let b = (tip - dip).normalize_or_zero();
    farther && a.dot(b) > 0.3
}

fn thumb_extended(hand: &Hand) -> bool {
    let s = hand.size();
    let tip = hand.p(lm::THUMB_TIP);
    let ip = hand.p(lm::THUMB_IP);
    let mcp = hand.p(lm::THUMB_MCP);
    let away = tip.distance(hand.p(lm::INDEX_MCP)) > 0.55 * s
        && tip.distance(hand.p(lm::MIDDLE_MCP)) > 0.6 * s;
    let straight = (ip - mcp)
        .normalize_or_zero()
        .dot((tip - ip).normalize_or_zero())
        > 0.5;
    away && straight
}

fn classify(hand: &Hand, extended: &[bool; 5]) -> Gesture {
    let fingers = extended[1..].iter().filter(|e| **e).count();
    let s = hand.size();
    if fingers == 0 {
        // The thumb tip is the highest point of the hand and points up.
        let tip = hand.p(lm::THUMB_TIP);
        let highest = (0..21)
            .filter(|i| *i != lm::THUMB_TIP)
            .all(|i| hand.p(i).y > tip.y);
        let thumb_up = highest && hand.p(lm::THUMB_MCP).y - tip.y > 0.4 * s;
        if extended[0] && thumb_up {
            return Gesture::ThumbsUp;
        }
        return Gesture::Fist;
    }
    if fingers == 4 && extended[0] {
        return Gesture::OpenPalm;
    }
    if extended[1] && fingers == 1 {
        return Gesture::Point;
    }
    Gesture::None
}

fn analyze(hand: &Hand, t: &mut Track, cfg: &GestureConfig) -> HandState {
    let size = hand.size();
    let pinch_distance = hand.p(lm::THUMB_TIP).distance(hand.p(lm::INDEX_TIP)) / size;
    // In a fist the thumb and index finger are also close together,
    // but the index finger is fully curled. A pinch needs a
    // half-extended index finger.
    let index_reach = hand.p(lm::WRIST).distance(hand.p(lm::INDEX_TIP)) / size;
    let pinch_possible = index_reach > 0.9;

    // Pinch with hysteresis and a minimum duration.
    let was = t.pinching;
    if t.pinching {
        // Also ends when the index finger curls up completely (fist).
        if pinch_distance > cfg.pinch_off || index_reach < 0.75 {
            t.pinching = false;
            t.pinch_counter = 0;
        }
    } else if pinch_distance < cfg.pinch_on && pinch_possible {
        t.pinch_counter += 1;
        if t.pinch_counter >= cfg.stable_frames {
            t.pinching = true;
        }
    } else {
        t.pinch_counter = 0;
    }

    let extended = [
        thumb_extended(hand),
        finger_extended(hand, 1),
        finger_extended(hand, 2),
        finger_extended(hand, 3),
        finger_extended(hand, 4),
    ];
    let raw = if t.pinching {
        Gesture::Pinch
    } else {
        classify(hand, &extended)
    };
    // Accept gestures only after a few stable frames (pinch at once,
    // it has its own hysteresis).
    if raw == Gesture::Pinch || raw == t.stable {
        t.stable = raw;
        t.candidate = raw;
        t.candidate_frames = 0;
    } else if raw == t.candidate {
        t.candidate_frames += 1;
        if t.candidate_frames + 1 >= cfg.stable_frames {
            t.stable = raw;
        }
    } else {
        t.candidate = raw;
        t.candidate_frames = 0;
        if cfg.stable_frames <= 1 {
            t.stable = raw;
        }
    }
    if t.stable == Gesture::Pinch && !t.pinching {
        t.stable = raw;
    }

    HandState {
        id: hand.id,
        gesture: t.stable,
        pinching: t.pinching,
        pinch_started: t.pinching && !was,
        pinch_released: !t.pinching && was,
        pinch_point: hand.pinch_mid(),
        pinch_distance,
        size,
        extended,
        palm_center: hand.palm_center(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cam_core::Handedness;
    use cam_core::synth::SynthHand;

    fn frame(hands: &[SynthHand], ts: f64) -> HandFrame {
        let mut f = HandFrame::empty(ts, 4.0 / 3.0);
        for h in hands {
            f.hands.push(h.build());
        }
        f
    }

    fn settle(rec: &mut GestureRecognizer, h: SynthHand) -> HandState {
        let mut s = None;
        for i in 0..5 {
            s = Some(rec.update(&frame(&[h], i as f64 / 30.0))[0]);
        }
        s.unwrap()
    }

    fn base() -> SynthHand {
        SynthHand::new(1, Handedness::Right, Vec2::new(0.6, 0.8), 0.12)
    }

    #[test]
    fn classifies_basic_gestures() {
        let mut r = GestureRecognizer::default();
        assert_eq!(settle(&mut r, base()).gesture, Gesture::OpenPalm);
        let mut r = GestureRecognizer::default();
        assert_eq!(
            settle(&mut r, base().with_curl([1.0; 5])).gesture,
            Gesture::Fist
        );
        let mut r = GestureRecognizer::default();
        assert_eq!(
            settle(&mut r, base().with_curl([1.0, 0.0, 1.0, 1.0, 1.0])).gesture,
            Gesture::Point
        );
        let mut r = GestureRecognizer::default();
        assert_eq!(
            settle(
                &mut r,
                SynthHand {
                    angle: 0.9,
                    ..base().with_curl([0.0, 1.0, 1.0, 1.0, 1.0])
                }
            )
            .gesture,
            Gesture::ThumbsUp
        );
        let mut r = GestureRecognizer::default();
        let s = settle(&mut r, base().with_pinch(1.0));
        assert_eq!(s.gesture, Gesture::Pinch);
        assert!(s.pinching);
    }

    #[test]
    fn pinch_has_hysteresis() {
        let mut r = GestureRecognizer::default();
        let mut started = 0;
        let mut released = 0;
        // Close the pinch, then jitter between the thresholds.
        let seq = [0.0, 1.0, 1.0, 1.0, 0.55, 0.6, 0.55, 0.6, 1.0, 0.0, 0.0];
        for (i, p) in seq.iter().enumerate() {
            let s = r.update(&frame(&[base().with_pinch(*p)], i as f64 / 30.0))[0];
            started += s.pinch_started as u32;
            released += s.pinch_released as u32;
        }
        assert_eq!(started, 1);
        assert_eq!(released, 1);
    }

    #[test]
    fn closing_to_fist_ends_pinch() {
        let mut r = GestureRecognizer::default();
        // Pinch, then all fingers curl into a fist.
        let mut last = None;
        for i in 0..20 {
            let k = (i as f32 / 10.0).min(1.0);
            let h = SynthHand {
                pinch: 1.0 - k,
                ..base().with_curl([k; 5])
            };
            last = Some(r.update(&frame(&[h], i as f64 / 30.0))[0]);
        }
        let s = last.unwrap();
        assert!(!s.pinching);
        assert_eq!(s.gesture, Gesture::Fist);
    }

    #[test]
    fn single_frame_glitch_is_ignored() {
        let mut r = GestureRecognizer::default();
        for i in 0..5 {
            r.update(&frame(&[base()], i as f64));
        }
        let s = r.update(&frame(&[base().with_pinch(1.0)], 6.0))[0];
        assert!(!s.pinching, "a single frame must not trigger a pinch");
    }
}
