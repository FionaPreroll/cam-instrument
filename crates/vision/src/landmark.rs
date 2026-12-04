use anyhow::Result;
use cam_core::{CameraFrame, NUM_LANDMARKS, lm};
use glam::{Vec2, Vec3};

use crate::backend::{BackendKind, Model, ModelKind};
use crate::roi::{Border, Levels, RotRect, normalize_angle, warp_to_tensor};

/// Output of the landmark model for one ROI, in pixel coordinates.
#[derive(Debug, Clone)]
pub struct LandmarkResult {
    /// x, y in image pixels; z relative to the wrist, same scale as x.
    pub landmarks: [Vec3; NUM_LANDMARKS],
    /// Probability that there really is a hand in the crop.
    pub presence: f32,
    /// Probability of a right hand (in the unmirrored image).
    pub right: f32,
}

impl LandmarkResult {
    /// ROI for the next frame, like MediaPipe's `HandLandmarksToRectCalculator`
    /// (followed by scaling by 2.0 and a shift of −0.1).
    pub fn next_roi(&self) -> RotRect {
        let p = |i: usize| self.landmarks[i].truncate();
        let p0 = p(lm::WRIST);
        let mut x1 = (p(lm::INDEX_MCP).x + p(lm::RING_MCP).x) * 0.5;
        x1 = (x1 + p(lm::MIDDLE_MCP).x) * 0.5;
        let mut y1 = (p(lm::INDEX_MCP).y + p(lm::RING_MCP).y) * 0.5;
        y1 = (y1 + p(lm::MIDDLE_MCP).y) * 0.5;
        let rotation =
            normalize_angle(std::f32::consts::FRAC_PI_2 - (-(y1 - p0.y)).atan2(x1 - p0.x));

        const PARTIAL: [usize; 12] = [0, 1, 2, 3, 5, 6, 9, 10, 13, 14, 17, 18];
        let mut mn = Vec2::splat(f32::MAX);
        let mut mx = Vec2::splat(f32::MIN);
        for &i in &PARTIAL {
            mn = mn.min(p(i));
            mx = mx.max(p(i));
        }
        let axis_center = (mn + mx) * 0.5;
        let (s, c) = (-rotation).sin_cos();
        let mut pmn = Vec2::splat(f32::MAX);
        let mut pmx = Vec2::splat(f32::MIN);
        for &i in &PARTIAL {
            let d = p(i) - axis_center;
            let r = Vec2::new(c * d.x - s * d.y, s * d.x + c * d.y);
            pmn = pmn.min(r);
            pmx = pmx.max(r);
        }
        let pc = (pmn + pmx) * 0.5;
        let (s, c) = rotation.sin_cos();
        let center = Vec2::new(c * pc.x - s * pc.y, s * pc.x + c * pc.y) + axis_center;
        RotRect {
            center,
            w: pmx.x - pmn.x,
            h: pmx.y - pmn.y,
            rotation,
        }
        .transformed(2.0, Vec2::new(0.0, -0.1))
    }
}

pub struct LandmarkModel {
    model: Model,
}

impl LandmarkModel {
    pub fn new(lite: bool, backend: BackendKind) -> Result<Self> {
        let kind = if lite {
            ModelKind::LandmarkLite
        } else {
            ModelKind::LandmarkFull
        };
        Ok(LandmarkModel {
            model: Model::load(kind, backend)?,
        })
    }

    pub fn backend(&self) -> BackendKind {
        self.model.backend()
    }

    /// Runs with `&self` so that several hands can be evaluated in parallel.
    pub fn run(&self, frame: &CameraFrame, roi: &RotRect) -> Result<LandmarkResult> {
        self.run_with(frame, roi, &Levels::default())
    }

    /// Like [`Self::run`], with a brightness mapping for the crop.
    pub fn run_with(
        &self,
        frame: &CameraFrame,
        roi: &RotRect,
        levels: &Levels,
    ) -> Result<LandmarkResult> {
        let size = self.model.input_size();
        let mut buf = Vec::new();
        warp_to_tensor(frame, roi, size, Border::Replicate, levels, &mut buf);
        let out = self.model.run(&buf)?;
        anyhow::ensure!(
            out.len() == 4,
            "landmark model returns {} outputs",
            out.len()
        );
        // Outputs: [0] landmarks (63), [1] presence, [2] handedness, [3] world landmarks.
        let raw = &out[0];
        anyhow::ensure!(raw.len() == 63, "unexpected landmark output");
        let s = size as f32;
        let mut landmarks = [Vec3::ZERO; NUM_LANDMARKS];
        for (i, l) in landmarks.iter_mut().enumerate() {
            let uv = Vec2::new(raw[i * 3] / s, raw[i * 3 + 1] / s);
            let p = roi.to_image(uv);
            *l = Vec3::new(p.x, p.y, raw[i * 3 + 2] / s * roi.w);
        }
        Ok(LandmarkResult {
            landmarks,
            presence: prob(out[1][0]),
            right: prob(out[2][0]),
        })
    }
}

/// Some conversions output logits, some probabilities.
fn prob(x: f32) -> f32 {
    if (0.0..=1.0).contains(&x) {
        x
    } else {
        1.0 / (1.0 + (-x).exp())
    }
}
