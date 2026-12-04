//! cam-instrument: Saiten mit beiden Händen in die Luft spannen und per
//! Handtracking zupfen. Klang über den eingebauten Synthesizer und/oder MIDI.

mod app;
mod config;
mod demo;
mod gfx;
mod input;
mod themes;
mod ui;

use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use winit::event_loop::{ControlFlow, EventLoop};

use crate::app::{App, InputMode};
use crate::config::{AppConfig, BackendChoice, ModelChoice};

#[derive(Parser, Debug)]
#[command(
    name = "cam-instrument",
    version,
    about = "Saiten in die Luft spannen und per Handtracking spielen"
)]
struct Args {
    /// Demo mit animierten Händen, ohne Kamera.
    #[arg(long, conflicts_with_all = ["replay", "image"])]
    demo: bool,
    /// Eine Aufnahme (JSON Lines) wiedergeben statt der Kamera.
    #[arg(long, value_name = "DATEI", conflicts_with = "image")]
    replay: Option<PathBuf>,
    /// Ein Standbild statt der Kamera verwenden (zum Testen).
    #[arg(long, value_name = "BILD")]
    image: Option<PathBuf>,
    /// Erkannte Hände in eine Datei aufnehmen (für --replay).
    #[arg(long, value_name = "DATEI")]
    record: Option<PathBuf>,
    /// Kamera-Nummer (siehe --list).
    #[arg(long)]
    camera: Option<u32>,
    /// Farbschema (Neon, Aurora, Lagerfeuer, Eis, Mono oder ein eigenes).
    #[arg(long)]
    theme: Option<String>,
    /// MIDI-Ausgang: off, virtual oder der Name eines vorhandenen Ports.
    #[arg(long, value_name = "ZIEL")]
    midi: Option<String>,
    /// Eingebauten Klang ausschalten (nur MIDI).
    #[arg(long)]
    no_audio: bool,
    /// Saiten aus dieser Datei laden.
    #[arg(long, value_name = "DATEI")]
    strings: Option<PathBuf>,
    /// Nur tract verwenden (ohne ONNX Runtime).
    #[arg(long)]
    tract: bool,
    /// Leichtes Handmodell (schneller, etwas ungenauer).
    #[arg(long)]
    lite: bool,
    /// Einstellungsfenster gleich beim Start öffnen.
    #[arg(long)]
    settings: bool,
    /// Kameras, MIDI-Ports und Einstellungsordner anzeigen und beenden.
    #[arg(long)]
    list: bool,
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,wgpu_core=warn,wgpu_hal=error,naga=warn,ort=warn".into()),
        )
        .init();
    let args = Args::parse();

    if args.list {
        list();
        return Ok(());
    }

    let mut config = AppConfig::load();
    if let Some(i) = args.camera {
        config.camera.index = i;
    }
    if let Some(t) = args.theme {
        config.visual.theme = t;
    }
    if let Some(m) = args.midi {
        config.midi.target = match m.to_lowercase().as_str() {
            "off" | "aus" => cam_midi::MidiTarget::Off,
            "virtual" | "virtuell" => cam_midi::MidiTarget::Virtual,
            _ => cam_midi::MidiTarget::Port(m),
        };
    }
    if args.no_audio {
        config.audio.enabled = false;
    }
    if args.tract {
        config.tracking.backend = BackendChoice::Tract;
    }
    if args.lite {
        config.tracking.model = ModelChoice::Lite;
    }
    let mode = if args.demo {
        InputMode::Demo
    } else if let Some(p) = args.replay {
        InputMode::Replay(p)
    } else if let Some(p) = args.image {
        InputMode::Image(p)
    } else {
        InputMode::Camera
    };
    let strings = match args.strings {
        Some(p) => Some(cam_instrument::StringSet::load(&p)?),
        None => None,
    };

    let event_loop = EventLoop::new()?;
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = App::new(config, mode, args.record, strings);
    app.show_settings = args.settings;
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn list() {
    println!("Kameras:");
    let cams = cam_capture::list_cameras();
    if cams.is_empty() {
        println!("  (keine gefunden)");
    }
    for c in cams {
        println!("  {}: {}", c.index, c.name);
    }
    println!("MIDI-Ausgänge:");
    let ports = cam_midi::list_ports();
    if ports.is_empty() {
        println!("  (keine gefunden)");
    }
    for p in ports {
        println!("  {p}");
    }
    if let Some(d) = config::config_dir() {
        println!("Einstellungen: {}", d.display());
    }
    if let Some(d) = themes::themes_dir() {
        println!("Eigene Farbschemata: {}", d.display());
    }
}
