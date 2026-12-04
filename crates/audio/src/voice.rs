use crate::dsp::{Noise, OnePole};

/// Longest delay in samples (enough down to ~12 Hz at 48 kHz).
pub const MAX_DELAY: usize = 4096;

/// A plucked string using the extended Karplus-Strong algorithm.
#[derive(Debug, Clone)]
pub struct StringVoice {
    sample_rate: f32,
    buf: Box<[f32; MAX_DELAY]>,
    scratch: Box<[f32; MAX_DELAY]>,
    write: usize,
    /// Integer part of the loop delay.
    n: usize,
    /// Loss filter: y = g * ((1 - s) x + s x_prev).
    s: f32,
    gain: f32,
    damp_gain: f32,
    damped: bool,
    loss_prev: f32,
    /// Allpass for the fractional part of the delay.
    ap_c: f32,
    ap_x1: f32,
    ap_y1: f32,
    dc_x1: f32,
    dc_y1: f32,
    noise: Noise,
    /// Output envelope (for display and voice stealing).
    env: f32,
    env_decay: f32,
    pub freq: f32,
}

impl StringVoice {
    pub fn new(sample_rate: f32, seed: u32) -> Self {
        StringVoice {
            sample_rate,
            buf: Box::new([0.0; MAX_DELAY]),
            scratch: Box::new([0.0; MAX_DELAY]),
            write: 0,
            n: 100,
            s: 0.5,
            gain: 0.99,
            damp_gain: 0.9,
            damped: false,
            loss_prev: 0.0,
            ap_c: 0.0,
            ap_x1: 0.0,
            ap_y1: 0.0,
            dc_x1: 0.0,
            dc_y1: 0.0,
            noise: Noise::new(seed.wrapping_mul(2_654_435_761).wrapping_add(17)),
            env: 0.0,
            env_decay: (-1.0 / (0.05 * sample_rate)).exp(),
            freq: 0.0,
        }
    }

    /// Current amplitude envelope.
    pub fn energy(&self) -> f32 {
        self.env
    }

    /// Sets delay, allpass and loss filter for a frequency.
    fn tune(&mut self, freq: f32, brightness: f32) {
        let freq = freq.clamp(
            self.sample_rate / (MAX_DELAY as f32 - 4.0),
            self.sample_rate / 8.0,
        );
        self.freq = freq;
        // Loss filter: s = 0.5 is darkest, smaller = brighter.
        self.s = 0.5 - 0.32 * brightness.clamp(0.0, 1.0);
        let period = self.sample_rate / freq;
        // Phase delay of the loss filter ≈ s samples.
        let d = period - self.s;
        let mut n = d.floor() as usize;
        let mut frac = d - n as f32;
        // The allpass is cleanest for delays around 0.1..1.1.
        if frac < 0.1 {
            n -= 1;
            frac += 1.0;
        }
        self.n = n.clamp(2, MAX_DELAY - 2);
        self.ap_c = (1.0 - frac) / (1.0 + frac);
        // Decay time like a guitar: low strings ring longer.
        let t60 = (7.0 * (82.0 / freq).powf(0.55)).clamp(0.8, 9.0);
        self.gain = 10f32.powf(-3.0 / (t60 * freq));
        self.damp_gain = 10f32.powf(-3.0 / (0.12 * freq));
        // Compensate the filter's loss at the fundamental so the T60 is right.
        let w = 2.0 * std::f32::consts::PI * freq / self.sample_rate;
        let h = ((1.0 - self.s) + self.s * w.cos()).hypot(self.s * w.sin());
        self.gain = (self.gain / h.max(0.5)).min(0.99995);
    }

    /// Plucks the string.
    ///
    /// * `velocity` 0..1: loudness and brightness.
    /// * `position` 0..1 along the string: near the end sounds bright and
    ///   thin, in the middle soft and round.
    pub fn pluck(&mut self, freq: f32, velocity: f32, position: f32) {
        let v = velocity.clamp(0.0, 1.0);
        self.tune(freq, 0.25 + 0.75 * v);
        self.damped = false;
        let n = self.n;

        // 1. Initial displacement like a pluck: a triangle with its peak at
        //    the pluck position. Its spectrum (sin(kπβ)/k²) gives the typical
        //    timbre: bright and thin near the end, round and hollow in the middle.
        let beta = position.clamp(0.0, 1.0);
        let beta = beta.min(1.0 - beta).clamp(0.04, 0.5);
        let apex = beta * n as f32;
        for i in 0..n {
            let x = i as f32 + 0.5;
            self.scratch[i] = if x < apex {
                x / apex
            } else {
                (n as f32 - x) / (n as f32 - apex)
            };
        }
        // A little noise for the attack (fingernail/fingertip).
        for i in 0..n {
            self.scratch[i] += self.noise.next() * (0.04 + 0.25 * v);
        }

        // 2. Soft fingers round off the peak: soft plucks are dull,
        //    hard ones brilliant. Filter circularly (two passes) because the
        //    displacement is periodic.
        let cutoff = 700.0 + 9000.0 * v.powf(1.5);
        let mut lp1 = OnePole::lowpass(cutoff, self.sample_rate);
        let mut lp2 = OnePole::lowpass(cutoff, self.sample_rate);
        for pass in 0..2 {
            for i in 0..n {
                let y = lp2.process(lp1.process(self.scratch[i]));
                if pass == 1 {
                    self.scratch[i] = y;
                }
            }
        }

        // 3. Remove DC and normalise.
        let mean = self.scratch[..n].iter().sum::<f32>() / n as f32;
        let mut peak = 1e-6f32;
        for x in &mut self.scratch[..n] {
            *x -= mean;
            peak = peak.max(x.abs());
        }
        let amp = 0.6 * v.powf(1.3).max(0.015);
        let scale = amp / peak;

        // 4. Add into the delay line (the next n samples read).
        //    A string that is still vibrating gets re-excited, as in reality.
        for i in 0..n {
            let idx = (self.write + MAX_DELAY - n + i) % MAX_DELAY;
            self.buf[idx] = self.buf[idx] * 0.5 + self.scratch[i] * scale;
        }
        self.env = self.env.max(amp);
    }

    /// Damps the string (palm on the string).
    pub fn damp(&mut self) {
        self.damped = true;
    }

    /// One output sample.
    #[inline]
    pub fn tick(&mut self) -> f32 {
        let read = (self.write + MAX_DELAY - self.n) % MAX_DELAY;
        let x = self.buf[read];
        // Loss filter.
        let g = if self.damped {
            self.damp_gain
        } else {
            self.gain
        };
        let lossy = g * ((1.0 - self.s) * x + self.s * self.loss_prev);
        self.loss_prev = x;
        // Allpass for the fraction.
        let y = self.ap_c * lossy + self.ap_x1 - self.ap_c * self.ap_y1;
        self.ap_x1 = lossy;
        self.ap_y1 = y;
        self.buf[self.write] = y;
        self.write = (self.write + 1) % MAX_DELAY;
        // DC blocker at the output.
        let out = x - self.dc_x1 + 0.995 * self.dc_y1;
        self.dc_x1 = x;
        self.dc_y1 = out;
        let a = out.abs();
        self.env = if a > self.env {
            a
        } else {
            self.env * self.env_decay
        };
        out
    }

    /// Has the voice practically died away?
    pub fn is_silent(&self) -> bool {
        self.env < 1e-4
    }

    /// Resets all state.
    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.loss_prev = 0.0;
        self.ap_x1 = 0.0;
        self.ap_y1 = 0.0;
        self.dc_x1 = 0.0;
        self.dc_y1 = 0.0;
        self.env = 0.0;
    }
}
