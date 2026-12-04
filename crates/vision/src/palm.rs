use anyhow::Result;
use cam_core::CameraFrame;
use glam::Vec2;

use crate::anchors::{Anchor, palm_anchors};
use crate::backend::{BackendKind, Model, ModelKind};
use crate::roi::{Border, Levels, RotRect, iou, normalize_angle, warp_to_tensor};

/// A detected palm in pixel coordinates.
#[derive(Debug, Clone)]
pub struct PalmDetection {
    /// Axis-aligned rectangle around the palm.
    pub center: Vec2,
    pub size: Vec2,
    /// 7 keypoints: 0 wrist, 2 middle finger MCP, ...
    pub keypoints: [Vec2; 7],
    pub score: f32,
}

impl PalmDetection {
    /// ROI for the landmark model, as MediaPipe computes it from a palm
    /// (rotated towards the fingers, shifted up, scaled 2.6x).
    pub fn roi(&self) -> RotRect {
        let p0 = self.keypoints[0];
        let p2 = self.keypoints[2];
        let rotation =
            normalize_angle(std::f32::consts::FRAC_PI_2 - (-(p2.y - p0.y)).atan2(p2.x - p0.x));
        RotRect {
            center: self.center,
            w: self.size.x,
            h: self.size.y,
            rotation,
        }
        .transformed(2.6, Vec2::new(0.0, -0.5))
    }

    fn bounds(&self) -> (Vec2, Vec2) {
        (self.center - self.size * 0.5, self.center + self.size * 0.5)
    }
}

pub struct PalmDetector {
    model: Model,
    anchors: Vec<Anchor>,
    buf: Vec<f32>,
    pub score_threshold: f32,
    pub nms_threshold: f32,
}

impl PalmDetector {
    pub fn new(backend: BackendKind) -> Result<Self> {
        let model = Model::load(ModelKind::PalmDetection, backend)?;
        let anchors = palm_anchors(model.input_size());
        Ok(PalmDetector {
            model,
            anchors,
            buf: Vec::new(),
            score_threshold: 0.5,
            nms_threshold: 0.3,
        })
    }

    pub fn backend(&self) -> BackendKind {
        self.model.backend()
    }

    pub fn detect(&mut self, frame: &CameraFrame) -> Result<Vec<PalmDetection>> {
        self.detect_with(frame, &Levels::default())
    }

    /// Like [`Self::detect`], with a brightness mapping for the input.
    pub fn detect_with(
        &mut self,
        frame: &CameraFrame,
        levels: &Levels,
    ) -> Result<Vec<PalmDetection>> {
        let size = self.model.input_size();
        let side = frame.width.max(frame.height) as f32;
        // Letterbox: fit the whole image into a square.
        let letterbox = RotRect {
            center: Vec2::new(frame.width as f32 * 0.5, frame.height as f32 * 0.5),
            w: side,
            h: side,
            rotation: 0.0,
        };
        warp_to_tensor(frame, &letterbox, size, Border::Zero, levels, &mut self.buf);
        let out = self.model.run(&self.buf)?;
        let (regs, scores) = if out[0].len() > out[1].len() {
            (&out[0], &out[1])
        } else {
            (&out[1], &out[0])
        };
        let n = self.anchors.len();
        anyhow::ensure!(
            scores.len() == n && regs.len() == n * 18,
            "unexpected output shape"
        );
        let s = size as f32;
        let mut dets = Vec::new();
        for (i, a) in self.anchors.iter().enumerate() {
            let score = sigmoid(scores[i].clamp(-100.0, 100.0));
            if score < self.score_threshold {
                continue;
            }
            let r = &regs[i * 18..(i + 1) * 18];
            let c = Vec2::new(r[0] / s + a.cx, r[1] / s + a.cy);
            let wh = Vec2::new(r[2] / s, r[3] / s);
            let mut keypoints = [Vec2::ZERO; 7];
            for (k, kp) in keypoints.iter_mut().enumerate() {
                let uv = Vec2::new(r[4 + 2 * k] / s + a.cx, r[5 + 2 * k] / s + a.cy);
                *kp = letterbox.to_image(uv);
            }
            dets.push(PalmDetection {
                center: letterbox.to_image(c),
                size: wh * side,
                keypoints,
                score,
            });
        }
        Ok(weighted_nms(dets, self.nms_threshold))
    }
}

fn sigmoid(x: f32) -> f32 {
    1.0 / (1.0 + (-x).exp())
}

/// Weighted non-maximum suppression as in MediaPipe: overlapping
/// detections are averaged weighted by score.
fn weighted_nms(mut dets: Vec<PalmDetection>, threshold: f32) -> Vec<PalmDetection> {
    dets.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut out = Vec::new();
    while !dets.is_empty() {
        let top = dets[0].clone();
        let (t0, t1) = top.bounds();
        let (cluster, rest): (Vec<_>, Vec<_>) = dets.into_iter().partition(|d| {
            let (d0, d1) = d.bounds();
            iou(t0, t1, d0, d1) > threshold
        });
        dets = rest;
        let total: f32 = cluster.iter().map(|d| d.score).sum();
        if cluster.len() <= 1 || total <= 0.0 {
            out.push(top);
            continue;
        }
        let mut merged = top.clone();
        merged.center = Vec2::ZERO;
        merged.size = Vec2::ZERO;
        merged.keypoints = [Vec2::ZERO; 7];
        for d in &cluster {
            let w = d.score / total;
            merged.center += d.center * w;
            merged.size += d.size * w;
            for k in 0..7 {
                merged.keypoints[k] += d.keypoints[k] * w;
            }
        }
        out.push(merged);
    }
    out
}
