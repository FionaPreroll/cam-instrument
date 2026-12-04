//! Einstellungen, die zwischen zwei Starts erhalten bleiben.

use std::path::PathBuf;

use anyhow::Result;
use cam_gesture::GestureConfig;
use cam_instrument::InstrumentConfig;
use cam_midi::{MidiConfig, MidiTarget};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ModelChoice {
    /// Volles Modell mit ONNX Runtime, leichtes mit tract.
    #[default]
    Auto,
    Full,
    Lite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackendChoice {
    /// ONNX Runtime, falls installiert, sonst tract.
    #[default]
    Auto,
    Tract,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CameraConfig {
    pub index: u32,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    /// Selfie-Ansicht (gespiegelt).
    pub mirror: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        CameraConfig {
            index: 0,
            width: 1280,
            height: 720,
            fps: 60,
            mirror: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackingConfig {
    pub max_hands: usize,
    pub model: ModelChoice,
    pub backend: BackendChoice,
    /// Glättung: kleiner = ruhiger, größer = direkter.
    pub smoothing_min_cutoff: f32,
    pub smoothing_beta: f32,
}

impl Default for TrackingConfig {
    fn default() -> Self {
        TrackingConfig {
            max_hands: 2,
            model: ModelChoice::Auto,
            backend: BackendChoice::Auto,
            smoothing_min_cutoff: 1.2,
            smoothing_beta: 8.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AudioConfig {
    pub enabled: bool,
    pub volume: f32,
    pub reverb: f32,
    pub body: f32,
    /// Puffergröße in Samples (kleiner = weniger Latenz).
    pub buffer: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        AudioConfig {
            enabled: true,
            volume: 0.6,
            reverb: 0.25,
            body: 0.5,
            buffer: 256,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MidiSettings {
    pub target: MidiTarget,
    pub player: MidiConfig,
}

impl Default for MidiSettings {
    fn default() -> Self {
        MidiSettings {
            target: MidiTarget::Virtual,
            player: MidiConfig::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VisualConfig {
    pub theme: String,
    pub show_skeleton: bool,
    pub show_labels: bool,
    /// Statuszeile oben links.
    pub show_status: bool,
    pub bloom: bool,
    pub particles: f32,
}

impl Default for VisualConfig {
    fn default() -> Self {
        VisualConfig {
            theme: "Neon".into(),
            show_skeleton: true,
            show_labels: true,
            show_status: true,
            bloom: true,
            particles: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct AppConfig {
    pub camera: CameraConfig,
    pub tracking: TrackingConfig,
    pub gestures: GestureConfig,
    pub instrument: InstrumentConfig,
    pub audio: AudioConfig,
    pub midi: MidiSettings,
    pub visual: VisualConfig,
}

/// Verzeichnis für Einstellungen, Saiten und eigene Farbschemata.
pub fn config_dir() -> Option<PathBuf> {
    directories::ProjectDirs::from("de", "cam-instrument", "cam-instrument")
        .map(|d| d.config_dir().to_path_buf())
}

impl AppConfig {
    pub fn path() -> Option<PathBuf> {
        config_dir().map(|d| d.join("config.toml"))
    }

    pub fn load() -> AppConfig {
        let Some(path) = Self::path() else {
            return AppConfig::default();
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => match toml::from_str(&text) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!("{} ist ungültig, nehme Standardwerte: {e}", path.display());
                    AppConfig::default()
                }
            },
            Err(_) => AppConfig::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        if let Some(path) = Self::path() {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            std::fs::write(&path, toml::to_string_pretty(self)?)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip() {
        let mut c = AppConfig::default();
        c.midi.target = MidiTarget::Port("IAC".into());
        c.visual.theme = "Aurora".into();
        let text = toml::to_string_pretty(&c).unwrap();
        let back: AppConfig = toml::from_str(&text).unwrap();
        assert_eq!(back, c);
    }

    #[test]
    fn partial_config_uses_defaults() {
        let c: AppConfig = toml::from_str("[visual]\ntheme = \"Eis\"\n").unwrap();
        assert_eq!(c.visual.theme, "Eis");
        assert_eq!(c.camera, CameraConfig::default());
    }
}
