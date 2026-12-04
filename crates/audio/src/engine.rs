use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use crate::dsp::Biquad;
use crate::reverb::Reverb;
use crate::voice::StringVoice;

/// Maximale Anzahl gleichzeitig klingender Saiten.
pub const MAX_VOICES: usize = 32;

const NO_STRING: u32 = u32::MAX;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pluck {
    /// Kennung der Saite. Dieselbe Saite regt dieselbe Stimme neu an.
    pub string: u32,
    pub freq: f32,
    /// 0..1
    pub velocity: f32,
    /// Zupfposition entlang der Saite 0..1.
    pub position: f32,
    /// Panorama −1 (links) .. 1 (rechts).
    pub pan: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Pluck(Pluck),
    /// Saite abdämpfen.
    Damp(u32),
    /// Saite entfernt: ausklingen lassen und Stimme freigeben.
    Release(u32),
    SetVolume(f32),
    SetReverb(f32),
    SetBody(f32),
    /// Alles sofort stumm.
    Panic,
}

/// Pegel, die der Audio-Thread für die Anzeige veröffentlicht.
#[derive(Debug)]
pub struct Meters {
    energy: [AtomicU32; MAX_VOICES],
    owner: [AtomicU32; MAX_VOICES],
    peak: AtomicU32,
}

impl Default for Meters {
    fn default() -> Self {
        Meters {
            energy: std::array::from_fn(|_| AtomicU32::new(0)),
            owner: std::array::from_fn(|_| AtomicU32::new(NO_STRING)),
            peak: AtomicU32::new(0),
        }
    }
}

impl Meters {
    /// Aktuelle Schwingungsenergie einer Saite (0 wenn still).
    pub fn string_energy(&self, string: u32) -> f32 {
        for i in 0..MAX_VOICES {
            if self.owner[i].load(Ordering::Relaxed) == string {
                return f32::from_bits(self.energy[i].load(Ordering::Relaxed));
            }
        }
        0.0
    }

    /// Spitzenpegel des letzten Audio-Blocks.
    pub fn peak(&self) -> f32 {
        f32::from_bits(self.peak.load(Ordering::Relaxed))
    }
}

/// Die Klang-Engine. Läuft im Audio-Thread oder offline (Tests, WAV).
pub struct Engine {
    voices: Vec<StringVoice>,
    owner: [u32; MAX_VOICES],
    pan: [(f32, f32); MAX_VOICES],
    body: [Biquad; 3],
    body_gain: [f32; 3],
    highpass: [Biquad; 2],
    reverb: Reverb,
    volume: f32,
    reverb_mix: f32,
    body_mix: f32,
    meters: Arc<Meters>,
    queue: Option<rtrb::Consumer<Command>>,
}

impl Engine {
    pub fn new(sample_rate: f32) -> Self {
        Engine {
            voices: (0..MAX_VOICES)
                .map(|i| StringVoice::new(sample_rate, i as u32 + 1))
                .collect(),
            owner: [NO_STRING; MAX_VOICES],
            pan: [(0.707, 0.707); MAX_VOICES],
            // Korpus-Resonanzen einer Akustikgitarre (Helmholtz, Decke, ...).
            body: [
                Biquad::bandpass(98.0, 6.0, sample_rate),
                Biquad::bandpass(204.0, 5.0, sample_rate),
                Biquad::bandpass(410.0, 3.0, sample_rate),
            ],
            body_gain: [1.4, 1.0, 0.6],
            highpass: [
                Biquad::highpass(45.0, 0.707, sample_rate),
                Biquad::highpass(45.0, 0.707, sample_rate),
            ],
            reverb: Reverb::new(sample_rate),
            volume: 0.6,
            reverb_mix: 0.25,
            body_mix: 0.5,
            meters: Arc::new(Meters::default()),
            queue: None,
        }
    }

    /// Engine mit Befehls-Queue (für den Echtzeit-Betrieb).
    pub fn with_queue(sample_rate: f32) -> (Self, rtrb::Producer<Command>) {
        let (tx, rx) = rtrb::RingBuffer::new(1024);
        let mut e = Engine::new(sample_rate);
        e.queue = Some(rx);
        (e, tx)
    }

    pub fn meters(&self) -> Arc<Meters> {
        self.meters.clone()
    }

    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.is_silent()).count()
    }

    pub fn handle(&mut self, cmd: Command) {
        match cmd {
            Command::Pluck(p) => {
                let i = self.voice_for(p.string);
                self.owner[i] = p.string;
                let angle = (p.pan.clamp(-1.0, 1.0) + 1.0) * std::f32::consts::FRAC_PI_4;
                self.pan[i] = (angle.cos(), angle.sin());
                self.voices[i].pluck(p.freq, p.velocity, p.position);
            }
            Command::Damp(s) => {
                if let Some(i) = self.owner.iter().position(|o| *o == s) {
                    self.voices[i].damp();
                }
            }
            Command::Release(s) => {
                if let Some(i) = self.owner.iter().position(|o| *o == s) {
                    self.voices[i].damp();
                    self.owner[i] = NO_STRING;
                }
            }
            Command::SetVolume(v) => self.volume = v.clamp(0.0, 2.0),
            Command::SetReverb(v) => self.reverb_mix = v.clamp(0.0, 1.0),
            Command::SetBody(v) => self.body_mix = v.clamp(0.0, 1.0),
            Command::Panic => {
                for v in &mut self.voices {
                    v.reset();
                }
                self.owner = [NO_STRING; MAX_VOICES];
            }
        }
    }

    /// Stimme für eine Saite: die eigene, sonst eine stille, sonst die leiseste.
    fn voice_for(&self, string: u32) -> usize {
        if let Some(i) = self.owner.iter().position(|o| *o == string) {
            return i;
        }
        if let Some(i) =
            (0..MAX_VOICES).find(|i| self.owner[*i] == NO_STRING && self.voices[*i].is_silent())
        {
            return i;
        }
        if let Some(i) = (0..MAX_VOICES).find(|i| self.voices[*i].is_silent()) {
            return i;
        }
        (0..MAX_VOICES)
            .min_by(|a, b| {
                self.voices[*a]
                    .energy()
                    .total_cmp(&self.voices[*b].energy())
            })
            .unwrap_or(0)
    }

    /// Füllt einen verschachtelten Puffer (`channels` Kanäle) mit Audio.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        if let Some(mut q) = self.queue.take() {
            while let Ok(cmd) = q.pop() {
                self.handle(cmd);
            }
            self.queue = Some(q);
        }
        let channels = channels.max(1);
        let mut peak = 0.0f32;
        for frame in out.chunks_mut(channels) {
            let mut l = 0.0;
            let mut r = 0.0;
            let mut mono = 0.0;
            for (i, v) in self.voices.iter_mut().enumerate() {
                if v.is_silent() {
                    continue;
                }
                let x = v.tick();
                l += x * self.pan[i].0;
                r += x * self.pan[i].1;
                mono += x;
            }
            let mut body = 0.0;
            for (f, g) in self.body.iter_mut().zip(self.body_gain) {
                body += f.process(mono) * g;
            }
            let wet = self.reverb.process(mono + body * 0.5);
            let l = self.highpass[0].process(l + body * self.body_mix) * self.volume
                + wet[0] * self.reverb_mix;
            let r = self.highpass[1].process(r + body * self.body_mix) * self.volume
                + wet[1] * self.reverb_mix;
            let (l, r) = (soft_clip(l), soft_clip(r));
            peak = peak.max(l.abs()).max(r.abs());
            if channels == 1 {
                frame[0] = (l + r) * 0.5;
            } else {
                frame[0] = l;
                frame[1] = r;
                for s in &mut frame[2..] {
                    *s = 0.0;
                }
            }
        }
        for i in 0..MAX_VOICES {
            self.meters.energy[i].store(self.voices[i].energy().to_bits(), Ordering::Relaxed);
            let owner = if self.voices[i].is_silent() {
                NO_STRING
            } else {
                self.owner[i]
            };
            self.meters.owner[i].store(owner, Ordering::Relaxed);
        }
        self.meters.peak.store(peak.to_bits(), Ordering::Relaxed);
    }
}

/// Sanfte Sättigung statt hartem Clipping.
#[inline]
fn soft_clip(x: f32) -> f32 {
    if x.abs() < 0.6 {
        x
    } else {
        x.signum() * (0.6 + 0.4 * ((x.abs() - 0.6) / 0.4).tanh())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48000.0;

    fn render_voice(freq: f32, velocity: f32, position: f32, secs: f32) -> Vec<f32> {
        let mut v = StringVoice::new(SR, 7);
        v.pluck(freq, velocity, position);
        (0..(secs * SR) as usize).map(|_| v.tick()).collect()
    }

    /// Grundfrequenz per Autokorrelation mit parabolischer Interpolation.
    fn detect_f0(x: &[f32], fmin: f32, fmax: f32) -> f32 {
        let min_lag = (SR / fmax) as usize;
        let max_lag = (SR / fmin) as usize;
        let ac = |lag: usize| -> f32 {
            x[..x.len() - lag]
                .iter()
                .zip(&x[lag..])
                .map(|(a, b)| a * b)
                .sum()
        };
        let mut best = min_lag;
        let mut best_v = f32::MIN;
        for lag in min_lag..=max_lag {
            let v = ac(lag);
            if v > best_v {
                best_v = v;
                best = lag;
            }
        }
        let (a, b, c) = (ac(best - 1), ac(best), ac(best + 1));
        let shift = 0.5 * (a - c) / (a - 2.0 * b + c);
        SR / (best as f32 + shift)
    }

    fn cents(a: f32, b: f32) -> f32 {
        1200.0 * (a / b).log2()
    }

    fn rms(x: &[f32]) -> f32 {
        (x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32).sqrt()
    }

    /// Anteil hochfrequenter Energie (über die erste Differenz).
    fn brightness(x: &[f32]) -> f32 {
        let d: Vec<f32> = x.windows(2).map(|w| w[1] - w[0]).collect();
        rms(&d) / rms(x)
    }

    #[test]
    fn pitch_is_accurate() {
        for freq in [82.41, 110.0, 196.0, 329.63, 659.25] {
            let x = render_voice(freq, 0.7, 0.2, 0.5);
            let f0 = detect_f0(&x[4800..], freq * 0.7, freq * 1.4);
            let c = cents(f0, freq);
            assert!(c.abs() < 3.0, "{freq} Hz: {f0} Hz ({c:.2} Cent)");
        }
    }

    #[test]
    fn harder_pluck_is_louder_and_brighter() {
        let soft = render_voice(196.0, 0.2, 0.25, 0.3);
        let hard = render_voice(196.0, 1.0, 0.25, 0.3);
        let w = 0..4800;
        assert!(rms(&hard[w.clone()]) > 3.0 * rms(&soft[w.clone()]));
        assert!(brightness(&hard[w.clone()]) > 1.3 * brightness(&soft[w]));
    }

    #[test]
    fn pluck_near_end_is_brighter_than_middle() {
        let end = render_voice(196.0, 0.8, 0.06, 0.2);
        let mid = render_voice(196.0, 0.8, 0.5, 0.2);
        let (be, bm) = (brightness(&end[..4800]), brightness(&mid[..4800]));
        assert!(be > bm, "Ende {be} Mitte {bm}");
    }

    #[test]
    fn low_strings_ring_longer() {
        let decay = |f: f32| {
            let x = render_voice(f, 0.8, 0.2, 2.0);
            rms(&x[(1.5 * SR) as usize..]) / rms(&x[..4800])
        };
        assert!(decay(82.4) > decay(659.0));
    }

    #[test]
    fn damping_silences_quickly() {
        let mut e = Engine::new(SR);
        e.handle(Command::Pluck(Pluck {
            string: 3,
            freq: 110.0,
            velocity: 1.0,
            position: 0.2,
            pan: 0.0,
        }));
        let mut buf = vec![0.0; 9600];
        e.render(&mut buf, 2);
        let before = rms(&buf);
        e.handle(Command::Damp(3));
        let mut buf = vec![0.0; 2 * 48000];
        e.render(&mut buf, 2);
        let after = rms(&buf[48000..]);
        assert!(after < before * 0.01, "{after} vs {before}");
    }

    #[test]
    fn polyphony_and_meters() {
        let mut e = Engine::new(SR);
        for s in 0..6 {
            e.handle(Command::Pluck(Pluck {
                string: s,
                freq: 110.0 * (1.0 + s as f32 * 0.25),
                velocity: 0.8,
                position: 0.3,
                pan: -1.0 + s as f32 * 0.4,
            }));
        }
        let mut buf = vec![0.0; 2 * 2400];
        e.render(&mut buf, 2);
        assert_eq!(e.active_voices(), 6);
        let m = e.meters();
        assert!(m.string_energy(0) > 0.0 && m.string_energy(5) > 0.0);
        assert_eq!(m.string_energy(99), 0.0);
        assert!(buf.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        // Erneutes Zupfen derselben Saite belegt keine neue Stimme.
        e.handle(Command::Pluck(Pluck {
            string: 0,
            freq: 110.0,
            velocity: 0.8,
            position: 0.3,
            pan: 0.0,
        }));
        e.render(&mut buf, 2);
        assert_eq!(e.active_voices(), 6);
    }

    #[test]
    fn queue_delivers_commands() {
        let (mut e, mut tx) = Engine::with_queue(SR);
        tx.push(Command::Pluck(Pluck {
            string: 1,
            freq: 220.0,
            velocity: 0.5,
            position: 0.3,
            pan: 0.0,
        }))
        .unwrap();
        let mut buf = vec![0.0; 512];
        e.render(&mut buf, 2);
        assert!(rms(&buf) > 0.0);
    }
}
