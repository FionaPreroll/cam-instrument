//! One Euro filter (Casiez, Roussel, Vogel, CHI 2012): smooths strongly when
//! the hand is still and hardly at all during fast motion.

use std::collections::HashMap;

use cam_core::{HandFrame, HandId, NUM_LANDMARKS};
use glam::Vec3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OneEuroParams {
    /// Cutoff frequency at rest (Hz). Smaller = steadier but laggier.
    pub min_cutoff: f32,
    /// How much the cutoff frequency rises with speed.
    pub beta: f32,
    /// Cutoff frequency for the derivative (Hz).
    pub d_cutoff: f32,
}

impl Default for OneEuroParams {
    fn default() -> Self {
        OneEuroParams {
            min_cutoff: 1.2,
            beta: 8.0,
            d_cutoff: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct OneEuro {
    x: Vec3,
    dx: Vec3,
    initialized: bool,
}

fn alpha(cutoff: f32, dt: f32) -> f32 {
    let tau = 1.0 / (2.0 * std::f32::consts::PI * cutoff);
    1.0 / (1.0 + tau / dt)
}

impl OneEuro {
    pub fn filter(&mut self, x: Vec3, dt: f32, p: &OneEuroParams) -> Vec3 {
        if !self.initialized || dt <= 0.0 {
            self.x = x;
            self.dx = Vec3::ZERO;
            self.initialized = true;
            return x;
        }
        let dx = (x - self.x) / dt;
        self.dx = self.dx.lerp(dx, alpha(p.d_cutoff, dt));
        let cutoff = p.min_cutoff + p.beta * self.dx.length();
        self.x = self.x.lerp(x, alpha(cutoff, dt));
        self.x
    }
}

/// Smooths all landmarks of all hands in a stream of [`HandFrame`]s.
#[derive(Debug, Default)]
pub struct HandSmoother {
    pub params: OneEuroParams,
    filters: HashMap<HandId, [OneEuro; NUM_LANDMARKS]>,
    last_ts: Option<f64>,
}

impl HandSmoother {
    pub fn new(params: OneEuroParams) -> Self {
        HandSmoother {
            params,
            ..Default::default()
        }
    }

    pub fn apply(&mut self, frame: &HandFrame) -> HandFrame {
        let dt = self
            .last_ts
            .map(|t| (frame.ts - t) as f32)
            .unwrap_or(0.0)
            .clamp(0.0, 0.5);
        self.last_ts = Some(frame.ts);
        self.filters
            .retain(|id, _| frame.hands.iter().any(|h| h.id == *id));
        let mut out = frame.clone();
        for hand in &mut out.hands {
            let f = self
                .filters
                .entry(hand.id)
                .or_insert([OneEuro::default(); NUM_LANDMARKS]);
            for (i, p) in hand.landmarks.iter_mut().enumerate() {
                *p = f[i].filter(*p, dt, &self.params);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converges_on_constant_signal() {
        let mut f = OneEuro::default();
        let p = OneEuroParams::default();
        f.filter(Vec3::ZERO, 0.033, &p);
        let mut y = Vec3::ZERO;
        for _ in 0..200 {
            y = f.filter(Vec3::ONE, 0.033, &p);
        }
        assert!((y - Vec3::ONE).length() < 1e-3);
    }

    #[test]
    fn fast_motion_has_little_lag() {
        let p = OneEuroParams::default();
        let mut slow = OneEuro::default();
        let mut fast = OneEuro::default();
        slow.filter(Vec3::ZERO, 0.033, &p);
        fast.filter(Vec3::ZERO, 0.033, &p);
        let mut ys = Vec3::ZERO;
        let mut yf = Vec3::ZERO;
        for i in 1..=5 {
            ys = slow.filter(Vec3::X * 0.002 * i as f32, 0.033, &p);
            yf = fast.filter(Vec3::X * 0.1 * i as f32, 0.033, &p);
        }
        let lag_slow = (0.01 - ys.x) / 0.01;
        let lag_fast = (0.5 - yf.x) / 0.5;
        assert!(lag_fast < lag_slow, "{lag_fast} {lag_slow}");
    }
}
