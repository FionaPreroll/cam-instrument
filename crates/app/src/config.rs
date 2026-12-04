//! Settings that persist between runs.

use std::path::PathBuf;

use anyhow::Result;
use cam_gesture::GestureConfig;
use cam_instrument::InstrumentConfig;
use cam_midi::{MidiConfig, MidiTarget};
use serde::{Deserialize, Serialize};

use crate::record::RecordConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ModelChoice {
    /// Full model with ONNX Runtime, lite model with tract.
    #[default]
    Auto,
    Full,
    Lite,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackendChoice {
    /// ONNX Runtime if installed, otherwise tract.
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
    /// Selfie view (mirrored).
    pub mirror: bool,
}

impl Default for CameraConfig {
    fn default() -> Self {
        CameraConfig {
            index: 0,
            width: 1280,
            height: 720,
            fps: 30,
            mirror: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TrackingConfig {
    /// Number of players (two hands each). With one player, hands of
    /// other people and hand-like objects are ignored.
    pub players: usize,
    pub model: ModelChoice,
    pub backend: BackendChoice,
    /// Smoothing: smaller = steadier, larger = more direct.
    pub smoothing_min_cutoff: f32,
    pub smoothing_beta: f32,
    /// Brighten dark camera images before hand tracking.
    pub low_light_boost: bool,
}

impl Default for TrackingConfig {
    fn default() -> Self {
        TrackingConfig {
            players: 1,
            model: ModelChoice::Auto,
            backend: BackendChoice::Auto,
            smoothing_min_cutoff: 1.2,
            smoothing_beta: 8.0,
            low_light_boost: true,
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
    /// Buffer size in samples (smaller = less latency).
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
    /// Status panel in the top left.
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
    pub record: RecordConfig,
}

/// Directory for settings, strings and custom themes.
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
                    tracing::warn!("{} is invalid, using defaults: {e}", path.display());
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
        let c: AppConfig = toml::from_str("[visual]\ntheme = \"Ice\"\n").unwrap();
        assert_eq!(c.visual.theme, "Ice");
        assert_eq!(c.camera, CameraConfig::default());
    }
}
