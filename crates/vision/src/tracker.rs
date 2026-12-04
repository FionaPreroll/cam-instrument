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
    /// Maximale Anzahl gleichzeitig getrackter Hände.
    pub max_hands: usize,
    /// Leichteres, schnelleres Landmark-Modell verwenden.
    pub lite: bool,
    /// Mindest-Präsenz, damit eine Hand weiter getrackt wird.
    pub presence_threshold: f32,
    /// Mindest-Score der Palm Detection.
    pub palm_threshold: f32,
    /// Fehlen Hände, läuft der Detektor spätestens alle n Bilder.
    pub redetect_interval: u32,
    /// Bevorzugtes Inferenz-Backend.
    pub backend: BackendKind,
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
        }
    }
}

struct Track {
    id: HandId,
    roi: RotRect,
    result: LandmarkResult,
}

/// Verfolgt mehrere Hände über eine Bildfolge.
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

    /// Verarbeitet ein Bild und liefert alle Hände im Aspekt-Raum,
    /// **ungespiegelt** (so wie die Kamera das Bild liefert).
    pub fn process(&mut self, frame: &CameraFrame) -> Result<HandFrame> {
        let start = Instant::now();
        let thr = self.config.presence_threshold;

        // 1. Bestehende Hände über ihre ROI aus dem letzten Bild weiterverfolgen,
        //    mehrere Hände parallel.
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
                        .unwrap_or_else(|_| Err(anyhow::anyhow!("Thread abgestürzt")))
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
                });
            }
        }
        self.tracks = kept;

        // 2. Fehlen Hände, nach neuen suchen.
        self.frames_since_detect = self.frames_since_detect.saturating_add(1);
        let need = self.tracks.len() < self.config.max_hands;
        if need
            && (self.tracks.is_empty() || self.frames_since_detect >= self.config.redetect_interval)
        {
            self.frames_since_detect = 0;
            for det in self.palm.detect(frame)? {
                if self.tracks.len() >= self.config.max_hands {
                    break;
                }
                let roi = det.roi();
                if self.tracks.iter().any(|t| t.roi.iou(&roi) > 0.3) {
                    continue;
                }
                let r = self.landmarks.run(frame, &roi)?;
                if r.presence < thr {
                    continue;
                }
                let id = self.next_id;
                self.next_id += 1;
                self.tracks.push(Track {
                    id,
                    roi: r.next_roi(),
                    result: r,
                });
            }
        }

        // 3. Doppelt verfolgte Hände entfernen (zwei ROIs auf derselben Hand).
        self.dedup();

        let h = frame.height.max(1) as f32;
        let mut out = HandFrame::empty(frame.ts, frame.aspect());
        for t in &self.tracks {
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

    /// Tatsächlich verwendetes Backend (ONNX Runtime oder tract).
    pub fn backend(&self) -> BackendKind {
        self.landmarks.backend()
    }

    /// Anzahl aktuell verfolgter Hände.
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
