use std::path::Path;

use anyhow::{Context, Result};
use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::pitch::{Note, PitchConfig};

pub type StringId = u32;

/// Eine im Raum aufgehängte Saite. Endpunkte im Aspekt-Raum.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct VString {
    pub id: StringId,
    pub a: Vec2,
    pub b: Vec2,
    pub note: Note,
}

impl VString {
    pub fn length(&self) -> f32 {
        self.a.distance(self.b)
    }

    pub fn center(&self) -> Vec2 {
        (self.a + self.b) * 0.5
    }

    pub fn dir(&self) -> Vec2 {
        (self.b - self.a).normalize_or_zero()
    }

    pub fn normal(&self) -> Vec2 {
        self.dir().perp()
    }

    pub fn point(&self, t: f32) -> Vec2 {
        self.a.lerp(self.b, t)
    }

    pub fn retune(&mut self, pitch: &PitchConfig) {
        self.note = pitch.note_for_length(self.length());
    }
}

/// Alle Saiten, speicher- und ladbar als TOML.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StringSet {
    pub strings: Vec<VString>,
    #[serde(default)]
    pub next_id: StringId,
}

impl StringSet {
    pub fn get(&self, id: StringId) -> Option<&VString> {
        self.strings.iter().find(|s| s.id == id)
    }

    pub fn get_mut(&mut self, id: StringId) -> Option<&mut VString> {
        self.strings.iter_mut().find(|s| s.id == id)
    }

    pub fn add(&mut self, a: Vec2, b: Vec2, note: Note) -> VString {
        self.next_id = self
            .next_id
            .max(self.strings.iter().map(|s| s.id + 1).max().unwrap_or(0));
        let s = VString {
            id: self.next_id,
            a,
            b,
            note,
        };
        self.next_id += 1;
        self.strings.push(s);
        s
    }

    pub fn remove(&mut self, id: StringId) -> Option<VString> {
        let i = self.strings.iter().position(|s| s.id == id)?;
        Some(self.strings.remove(i))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = toml::to_string_pretty(self)?;
        std::fs::write(path, text)
            .with_context(|| format!("{} kann nicht geschrieben werden", path.display()))
    }

    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("{} kann nicht gelesen werden", path.display()))?;
        Ok(toml::from_str(&text)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load() {
        let mut set = StringSet::default();
        let p = PitchConfig::default();
        set.add(
            Vec2::new(0.1, 0.5),
            Vec2::new(0.9, 0.5),
            p.note_for_length(0.8),
        );
        set.add(
            Vec2::new(0.2, 0.6),
            Vec2::new(0.6, 0.6),
            p.note_for_length(0.4),
        );
        let path = std::env::temp_dir().join(format!("cam-strings-{}.toml", std::process::id()));
        set.save(&path).unwrap();
        let loaded = StringSet::load(&path).unwrap();
        assert_eq!(loaded, set);
        std::fs::remove_file(path).ok();
    }
}
