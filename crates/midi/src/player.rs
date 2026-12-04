use serde::{Deserialize, Serialize};

/// Ziel für rohe MIDI-Nachrichten.
pub trait MidiSink {
    fn send(&mut self, msg: &[u8]);
}

/// Speichert alle Nachrichten (für Tests).
#[derive(Debug, Default, Clone)]
pub struct RecordingSink {
    pub messages: Vec<Vec<u8>>,
}

impl MidiSink for RecordingSink {
    fn send(&mut self, msg: &[u8]) {
        self.messages.push(msg.to_vec());
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiConfig {
    /// Kanal 0..15 (angezeigt als 1..16), ohne MPE.
    pub channel: u8,
    /// MPE: jede Saite bekommt einen eigenen Kanal (2..16), Pitch Bend und
    /// Klangfarbe pro Saite getrennt.
    pub mpe: bool,
    /// Note-Off nach so vielen Sekunden, falls nicht vorher gedämpft.
    pub note_length: f32,
    /// Zupfposition als CC 74 (Brillanz) senden.
    pub brightness_cc: bool,
    /// Pitch-Bend-Bereich in Halbtönen (Standard 2, MPE üblich 48).
    pub bend_range: f32,
}

impl Default for MidiConfig {
    fn default() -> Self {
        MidiConfig {
            channel: 0,
            mpe: false,
            note_length: 1.5,
            brightness_cc: true,
            bend_range: 2.0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Active {
    string: u32,
    channel: u8,
    note: u8,
    off_at: f64,
}

/// Übersetzt Anschläge in MIDI-Noten und plant die Note-Offs.
pub struct MidiPlayer<S: MidiSink> {
    pub sink: S,
    pub config: MidiConfig,
    active: Vec<Active>,
    next_mpe_channel: u8,
}

impl<S: MidiSink> MidiPlayer<S> {
    pub fn new(sink: S, config: MidiConfig) -> Self {
        MidiPlayer {
            sink,
            config,
            active: Vec::new(),
            next_mpe_channel: 1,
        }
    }

    fn bend_range(&self) -> f32 {
        if self.config.mpe {
            self.config.bend_range.max(48.0)
        } else {
            self.config.bend_range.max(0.1)
        }
    }

    fn mpe_channel(&mut self, string: u32) -> u8 {
        // Ein Kanal, den die Saite schon hat, sonst der nächste freie.
        if let Some(a) = self.active.iter().find(|a| a.string == string) {
            return a.channel;
        }
        for _ in 0..15 {
            let ch = self.next_mpe_channel;
            self.next_mpe_channel = if ch >= 15 { 1 } else { ch + 1 };
            if !self.active.iter().any(|a| a.channel == ch) {
                return ch;
            }
        }
        // Alle belegt: den ältesten Kanal wiederverwenden.
        let oldest = self
            .active
            .iter()
            .min_by(|a, b| a.off_at.total_cmp(&b.off_at))
            .copied();
        if let Some(o) = oldest {
            self.note_off(o);
            o.channel
        } else {
            1
        }
    }

    fn note_off(&mut self, a: Active) {
        self.sink.send(&[0x80 | a.channel, a.note, 0]);
        self.active
            .retain(|x| !(x.string == a.string && x.channel == a.channel && x.note == a.note));
    }

    /// Eine Saite wurde gezupft.
    ///
    /// * `velocity` 0..1, `brightness` 0..1 (aus der Zupfposition)
    pub fn pluck(
        &mut self,
        string: u32,
        midi: u8,
        cents: f32,
        velocity: f32,
        brightness: f32,
        now: f64,
    ) {
        // Klingt die Saite noch, erst beenden (wie bei einer echten Saite).
        if let Some(prev) = self.active.iter().find(|a| a.string == string).copied() {
            self.note_off(prev);
        }
        let channel = if self.config.mpe {
            self.mpe_channel(string)
        } else {
            self.config.channel & 0x0F
        };
        if self.config.mpe || cents.abs() > 0.5 {
            let semis = cents / 100.0;
            let v = (8192.0 + semis / self.bend_range() * 8192.0)
                .round()
                .clamp(0.0, 16383.0) as u16;
            self.sink
                .send(&[0xE0 | channel, (v & 0x7F) as u8, (v >> 7) as u8]);
        }
        if self.config.brightness_cc || self.config.mpe {
            let cc = (brightness.clamp(0.0, 1.0) * 127.0).round() as u8;
            self.sink.send(&[0xB0 | channel, 74, cc]);
        }
        let vel = (1.0 + velocity.clamp(0.0, 1.0) * 126.0).round() as u8;
        self.sink.send(&[0x90 | channel, midi.min(127), vel]);
        self.active.push(Active {
            string,
            channel,
            note: midi.min(127),
            off_at: now + self.config.note_length as f64,
        });
    }

    /// Saite gedämpft oder entfernt: Note sofort beenden.
    pub fn stop_string(&mut self, string: u32) {
        let ended: Vec<Active> = self
            .active
            .iter()
            .filter(|a| a.string == string)
            .copied()
            .collect();
        for a in ended {
            self.note_off(a);
        }
    }

    /// Fällige Note-Offs senden. Regelmäßig aufrufen.
    pub fn tick(&mut self, now: f64) {
        let due: Vec<Active> = self
            .active
            .iter()
            .filter(|a| a.off_at <= now)
            .copied()
            .collect();
        for a in due {
            self.note_off(a);
        }
    }

    /// Alle Noten aus (z. B. beim Beenden).
    pub fn all_notes_off(&mut self) {
        let all: Vec<Active> = std::mem::take(&mut self.active);
        for a in &all {
            self.sink.send(&[0x80 | a.channel, a.note, 0]);
        }
        let channels: Vec<u8> = if self.config.mpe {
            (1..16).collect()
        } else {
            vec![self.config.channel & 0x0F]
        };
        for ch in channels {
            self.sink.send(&[0xB0 | ch, 123, 0]);
        }
    }

    pub fn active_notes(&self) -> usize {
        self.active.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn player(config: MidiConfig) -> MidiPlayer<RecordingSink> {
        MidiPlayer::new(RecordingSink::default(), config)
    }

    #[test]
    fn note_on_and_scheduled_off() {
        let mut p = player(MidiConfig {
            brightness_cc: false,
            ..Default::default()
        });
        p.pluck(1, 52, 0.0, 1.0, 0.5, 10.0);
        assert_eq!(p.sink.messages, vec![vec![0x90, 52, 127]]);
        p.tick(11.0);
        assert_eq!(p.active_notes(), 1);
        p.tick(11.6);
        assert_eq!(p.sink.messages.last().unwrap(), &vec![0x80, 52, 0]);
        assert_eq!(p.active_notes(), 0);
    }

    #[test]
    fn velocity_mapping() {
        let mut p = player(MidiConfig {
            brightness_cc: false,
            ..Default::default()
        });
        p.pluck(1, 60, 0.0, 0.0, 0.5, 0.0);
        p.pluck(2, 61, 0.0, 0.5, 0.5, 0.0);
        assert_eq!(p.sink.messages[0][2], 1);
        assert_eq!(p.sink.messages[1][2], 64);
    }

    #[test]
    fn replucking_ends_previous_note() {
        let mut p = player(MidiConfig {
            brightness_cc: false,
            ..Default::default()
        });
        p.pluck(1, 52, 0.0, 0.8, 0.5, 0.0);
        p.pluck(1, 52, 0.0, 0.8, 0.5, 0.2);
        assert_eq!(p.sink.messages[1], vec![0x80, 52, 0]);
        assert_eq!(p.active_notes(), 1);
        p.stop_string(1);
        assert_eq!(p.active_notes(), 0);
    }

    #[test]
    fn mpe_uses_separate_channels_and_bend() {
        let mut p = player(MidiConfig {
            mpe: true,
            ..Default::default()
        });
        p.pluck(1, 52, 25.0, 0.8, 0.2, 0.0);
        p.pluck(2, 55, 0.0, 0.8, 0.2, 0.0);
        let ons: Vec<&Vec<u8>> = p
            .sink
            .messages
            .iter()
            .filter(|m| m[0] & 0xF0 == 0x90)
            .collect();
        assert_eq!(ons.len(), 2);
        assert_ne!(ons[0][0] & 0x0F, ons[1][0] & 0x0F);
        assert!(
            ons.iter().all(|m| m[0] & 0x0F != 0),
            "Masterkanal bleibt frei"
        );
        // 25 Cent bei ±48 Halbtönen.
        let bend = &p.sink.messages[0];
        assert_eq!(bend[0] & 0xF0, 0xE0);
        let v = bend[1] as i32 | (bend[2] as i32) << 7;
        assert_eq!(v, 8192 + (0.25f32 / 48.0 * 8192.0).round() as i32);
    }

    #[test]
    fn all_notes_off_sends_cc123() {
        let mut p = player(MidiConfig::default());
        p.pluck(1, 52, 0.0, 0.8, 0.5, 0.0);
        p.all_notes_off();
        assert!(p.sink.messages.iter().any(|m| m == &vec![0xB0, 123, 0]));
        assert_eq!(p.active_notes(), 0);
    }
}
