use std::time::Instant;

use anyhow::Result;
use cam_core::{CameraFrame, Hand, HandFrame, HandId, Handedness, NUM_LANDMARKS};
use glam::{Vec2, Vec3};

use crate::backend::BackendKind;
use crate::landmark::{LandmarkModel, LandmarkResult};
use crate::palm::PalmDetector;
use crate::roi::{RotRect, iou};

#[derive(Debug, Clone)]
pub struct TrackerConfig {
    /// Maximum number of hands tracked at the same time.
    pub max_hands: usize,
    /// Use the lighter, faster landmark model.
    pub lite: bool,
    /// Minimum presence for a hand to stay tracked.
    pub presence_threshold: f32,
    /// Minimum palm detection score.
    pub palm_threshold: f32,
    /// While hands are missing, the detector runs at least every n frames.
    pub redetect_interval: u32,
    /// Preferred inference backend.
    pub backend: BackendKind,
    /// Smallest hand that is picked up, as wrist to middle finger MCP
    /// distance relative to the image height. Filters out people far in
    /// the background.
    pub min_hand_size: f32,
    /// A new hand is reported only after it was seen in this many
    /// consecutive frames. Filters out short false detections.
    pub confirm_frames: u32,
    /// Only one player: a second hand must plausibly belong to the same
    /// person as the first (similar size, other handedness). Hands of
    /// other people and hand-like objects are ignored.
    pub single_player: bool,
}

impl Default for TrackerConfig {
    fn default() -> Self {
        TrackerConfig {
            max_hands: 2,
            lite: false,
            presence_threshold: 0.5,
            palm_threshold: 0.5,
            redetect_interval: 4,
            backend: BackendKind::Ort,
            min_hand_size: 0.03,
            confirm_frames: 1,
            single_player: false,
        }
    }
}

struct Track {
    id: HandId,
    roi: RotRect,
    result: LandmarkResult,
    /// Number of frames this hand has been tracked.
    age: u32,
}

/// Hand size in pixels (like [`Hand::size`]).
fn hand_size_px(r: &LandmarkResult) -> f32 {
    let p = |i: usize| r.landmarks[i].truncate();
    let a = p(0).distance(p(9));
    let b = p(5).distance(p(17)) * 1.3;
    a.max(b)
}

/// Confident handedness: `Some(true)` for right, `Some(false)` for left.
fn handedness(r: &LandmarkResult) -> Option<bool> {
    if r.right >= 0.8 {
        Some(true)
    } else if r.right <= 0.2 {
        Some(false)
    } else {
        None
    }
}

/// Tracks several hands across a sequence of frames.
pub struct HandTracker {
    pub config: TrackerConfig,
    palm: PalmDetector,
    landmarks: LandmarkModel,
    tracks: Vec<Track>,
    next_id: HandId,
    frames_since_detect: u32,
}

impl HandTracker {
    pub fn new(config: TrackerConfig) -> Result<Self> {
        let mut palm = PalmDetector::new(config.backend)?;
        palm.score_threshold = config.palm_threshold;
        Ok(HandTracker {
            landmarks: LandmarkModel::new(config.lite, config.backend)?,
            palm,
            config,
            tracks: Vec::new(),
            next_id: 1,
            frames_since_detect: u32::MAX,
        })
    }

    /// Processes a frame and returns all hands in aspect space,
    /// **unmirrored** (as the camera delivers the image).
    pub fn process(&mut self, frame: &CameraFrame) -> Result<HandFrame> {
        let start = Instant::now();
        let thr = self.config.presence_threshold;

        // 1. Follow existing hands via their ROI from the last frame,
        //    several hands in parallel.
        let landmarks = &self.landmarks;
        let results: Vec<Result<LandmarkResult>> = std::thread::scope(|s| {
            let handles: Vec<_> = self
                .tracks
                .iter()
                .map(|t| {
                    let roi = t.roi;
                    s.spawn(move || landmarks.run(frame, &roi))
                })
                .collect();
            handles
                .into_iter()
                .map(|h| {
                    h.join()
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("thread crashed")))
                })
                .collect()
        });
        let mut kept = Vec::with_capacity(self.tracks.len());
        for (t, r) in self.tracks.drain(..).zip(results) {
            let r = r?;
            if r.presence >= thr {
                kept.push(Track {
                    id: t.id,
                    roi: r.next_roi(),
                    result: r,
                    age: t.age.saturating_add(1),
                });
            }
        }
        self.tracks = kept;

        // 2. If hands are missing, look for new ones.
        self.frames_since_detect = self.frames_since_detect.saturating_add(1);
        let need = self.tracks.len() < self.config.max_hands;
        if need
            && (self.tracks.is_empty() || self.frames_since_detect >= self.config.redetect_interval)
        {
            self.frames_since_detect = 0;
            // Largest palms first: the player is usually closest to the camera.
            let mut detections = self.palm.detect(frame)?;
            detections.sort_by(|a, b| (b.size.x * b.size.y).total_cmp(&(a.size.x * a.size.y)));
            for det in detections {
                if self.tracks.len() >= self.config.max_hands {
                    break;
                }
                let roi = det.roi();
                if self.tracks.iter().any(|t| t.roi.iou(&roi) > 0.3) {
                    continue;
                }
                let r = self.landmarks.run(frame, &roi)?;
                if !self.accept_new(&r, frame.height.max(1) as f32) {
                    continue;
                }
                let id = self.next_id;
                self.next_id += 1;
                self.tracks.push(Track {
                    id,
                    roi: r.next_roi(),
                    result: r,
                    age: 0,
                });
            }
        }

        // 3. Remove hands tracked twice (two ROIs on the same hand).
        self.dedup();

        let h = frame.height.max(1) as f32;
        let mut out = HandFrame::empty(frame.ts, frame.aspect());
        let confirm = self.config.confirm_frames.max(1);
        for t in self.tracks.iter().filter(|t| t.age + 1 >= confirm) {
            let mut landmarks = [Vec3::ZERO; NUM_LANDMARKS];
            for (dst, src) in landmarks.iter_mut().zip(t.result.landmarks.iter()) {
                *dst = *src / h;
            }
            out.hands.push(Hand {
                id: t.id,
                handedness: if t.result.right >= 0.5 {
                    Handedness::Right
                } else {
                    Handedness::Left
                },
                score: t.result.presence,
                landmarks,
            });
        }
        out.inference_ms = start.elapsed().as_secs_f32() * 1000.0;
        Ok(out)
    }

    /// Should a newly detected hand be tracked?
    fn accept_new(&self, r: &LandmarkResult, height: f32) -> bool {
        // New hands need a bit more confidence than hands already tracked.
        let thr = (self.config.presence_threshold + 0.15).min(0.9);
        if r.presence < thr {
            return false;
        }
        let size = hand_size_px(r);
        if size / height < self.config.min_hand_size {
            return false;
        }
        if self.config.single_player {
            for t in &self.tracks {
                let ratio = size / hand_size_px(&t.result).max(1.0);
                if !(0.55..=1.8).contains(&ratio) {
                    return false;
                }
                if let (Some(a), Some(b)) = (handedness(r), handedness(&t.result))
                    && a == b
                {
                    return false;
                }
            }
        }
        true
    }

    /// Backend actually in use (ONNX Runtime or tract).
    pub fn backend(&self) -> BackendKind {
        self.landmarks.backend()
    }

    /// Number of hands currently tracked.
    pub fn num_tracked(&self) -> usize {
        self.tracks.len()
    }

    fn dedup(&mut self) {
        let bounds = |t: &Track| {
            let mut mn = Vec2::splat(f32::MAX);
            let mut mx = Vec2::splat(f32::MIN);
            for p in &t.result.landmarks {
                mn = mn.min(p.truncate());
                mx = mx.max(p.truncate());
            }
            (mn, mx)
        };
        let mut i = 0;
        while i < self.tracks.len() {
            let (a0, a1) = bounds(&self.tracks[i]);
            let dup = (0..i).any(|j| {
                let (b0, b1) = bounds(&self.tracks[j]);
                iou(a0, a1, b0, b1) > 0.5
            });
            if dup {
                self.tracks.remove(i);
            } else {
                i += 1;
            }
        }
    }
}
