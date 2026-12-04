use serde::{Deserialize, Serialize};

/// Scales for quantisation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum ScaleKind {
    #[default]
    Chromatic,
    Major,
    Minor,
    PentatonicMajor,
    PentatonicMinor,
    Dorian,
    Blues,
}

impl ScaleKind {
    pub const ALL: [ScaleKind; 7] = [
        ScaleKind::Chromatic,
        ScaleKind::Major,
        ScaleKind::Minor,
        ScaleKind::PentatonicMajor,
        ScaleKind::PentatonicMinor,
        ScaleKind::Dorian,
        ScaleKind::Blues,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ScaleKind::Chromatic => "Chromatic",
            ScaleKind::Major => "Major",
            ScaleKind::Minor => "Minor",
            ScaleKind::PentatonicMajor => "Major pentatonic",
            ScaleKind::PentatonicMinor => "Minor pentatonic",
            ScaleKind::Dorian => "Dorian",
            ScaleKind::Blues => "Blues",
        }
    }

    pub fn intervals(self) -> &'static [u8] {
        match self {
            ScaleKind::Chromatic => &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
            ScaleKind::Major => &[0, 2, 4, 5, 7, 9, 11],
            ScaleKind::Minor => &[0, 2, 3, 5, 7, 8, 10],
            ScaleKind::PentatonicMajor => &[0, 2, 4, 7, 9],
            ScaleKind::PentatonicMinor => &[0, 3, 5, 7, 10],
            ScaleKind::Dorian => &[0, 2, 3, 5, 7, 9, 10],
            ScaleKind::Blues => &[0, 3, 5, 6, 7, 10],
        }
    }
}

pub const NOTE_NAMES: [&str; 12] = [
    "C", "C♯", "D", "D♯", "E", "F", "F♯", "G", "G♯", "A", "A♯", "H",
];

/// Note name with octave, e.g. 40 → "E2".
pub fn note_name(midi: u8) -> String {
    format!(
        "{}{}",
        NOTE_NAMES[(midi % 12) as usize],
        midi as i32 / 12 - 1
    )
}

pub fn midi_to_freq(midi: f32) -> f32 {
    440.0 * 2f32.powf((midi - 69.0) / 12.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PitchConfig {
    /// Root note of the scale (0 = C, 4 = E, ...).
    pub root: u8,
    pub scale: ScaleKind,
    /// Round to the scale. Otherwise the deviation is kept in cents.
    pub quantize: bool,
    /// Length (in aspect space, image height = 1) that gives `ref_midi`.
    pub ref_length: f32,
    /// MIDI note at `ref_length`. 40 = E2, the lowest guitar string.
    pub ref_midi: f32,
    pub min_midi: u8,
    pub max_midi: u8,
}

/// The default is E minor pentatonic from E2 to E5: every combination of
/// strings sounds consonant, so playing is fun right away.
impl Default for PitchConfig {
    fn default() -> Self {
        PitchConfig {
            root: 4,
            scale: ScaleKind::PentatonicMinor,
            quantize: true,
            ref_length: 1.0,
            ref_midi: 40.0,
            min_midi: 40,
            max_midi: 76,
        }
    }
}

/// Pitch of a string.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub midi: u8,
    /// Deviation from `midi` in cents (only ≠ 0 without quantisation).
    pub cents: f32,
}

impl Note {
    pub fn freq(&self) -> f32 {
        midi_to_freq(self.midi as f32 + self.cents / 100.0)
    }

    pub fn name(&self) -> String {
        note_name(self.midi)
    }
}

impl PitchConfig {
    /// Like a real string: f ∝ 1/L, so half the length = one octave up.
    pub fn length_to_midi(&self, length: f32) -> f32 {
        let l = length.max(1e-4);
        self.ref_midi + 12.0 * (self.ref_length / l).log2()
    }

    pub fn note_for_length(&self, length: f32) -> Note {
        let m = self
            .length_to_midi(length)
            .clamp(self.min_midi as f32, self.max_midi as f32);
        if self.quantize {
            Note {
                midi: self.quantize_midi(m),
                cents: 0.0,
            }
        } else {
            let midi = m.round();
            Note {
                midi: midi as u8,
                cents: (m - midi) * 100.0,
            }
        }
    }

    /// Nearest note of the scale.
    pub fn quantize_midi(&self, m: f32) -> u8 {
        let mut best = self.min_midi;
        let mut best_d = f32::MAX;
        for n in self.min_midi..=self.max_midi {
            let pc = (n as i32 - self.root as i32).rem_euclid(12) as u8;
            if !self.scale.intervals().contains(&pc) {
                continue;
            }
            let d = (n as f32 - m).abs();
            if d < best_d {
                best_d = d;
                best = n;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_halving_is_octave() {
        let p = PitchConfig {
            scale: ScaleKind::Chromatic,
            ..Default::default()
        };
        assert_eq!(p.note_for_length(1.0).midi, 40);
        assert_eq!(p.note_for_length(0.5).midi, 52);
        assert_eq!(p.note_for_length(0.25).midi, 64);
        assert_eq!(note_name(40), "E2");
        assert_eq!(note_name(60), "C4");
        assert!((midi_to_freq(69.0) - 440.0).abs() < 1e-3);
    }

    #[test]
    fn quantizes_to_scale() {
        let p = PitchConfig {
            root: 0,
            scale: ScaleKind::Major,
            ..Default::default()
        };
        // C♯4 (61) is not in C major and is rounded to C or D.
        let q = p.quantize_midi(61.2);
        assert_eq!(q, 62);
        assert_eq!(p.quantize_midi(60.4), 60);
    }

    #[test]
    fn unquantized_keeps_cents() {
        let p = PitchConfig {
            quantize: false,
            ..Default::default()
        };
        let n = p.note_for_length(0.9);
        let expected = 40.0 + 12.0 * (1.0f32 / 0.9).log2();
        assert!((n.midi as f32 + n.cents / 100.0 - expected).abs() < 1e-3);
    }
}
