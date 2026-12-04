//! cam-instrument: stretch strings in mid-air with both hands and pluck
//! them with hand tracking. Sound from the built-in synthesizer and/or MIDI.

mod app;
mod config;
mod demo;
mod gfx;
mod input;
mod record;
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
    about = "Stretch strings in mid-air and play them with hand tracking"
)]
struct Args {
    /// Demo with animated hands, no camera.
    #[arg(long, conflicts_with_all = ["replay", "image"])]
    demo: bool,
    /// Play back a recording (JSON Lines) instead of the camera.
    #[arg(long, value_name = "FILE", conflicts_with = "image")]
    replay: Option<PathBuf>,
    /// Use a still image instead of the camera (for testing).
    #[arg(long, value_name = "IMAGE")]
    image: Option<PathBuf>,
    /// Record detected hand movements to a file (for --replay).
    #[arg(long, value_name = "FILE")]
    record: Option<PathBuf>,
    /// Start recording sound or video right away (see the Record settings).
    #[arg(long, value_name = "WHAT", value_parser = ["audio", "video"])]
    capture: Option<String>,
    /// Quit after this many seconds (stops a running recording).
    #[arg(long, value_name = "SECONDS")]
    quit_after: Option<f64>,
    /// Camera index (see --list).
    #[arg(long)]
    camera: Option<u32>,
    /// Theme (Neon, Aurora, Campfire, Ice, Mono or a custom one).
    #[arg(long)]
    theme: Option<String>,
    /// MIDI output: off, virtual or the name of an existing port.
    #[arg(long, value_name = "TARGET")]
    midi: Option<String>,
    /// Turn off the built-in sound (MIDI only).
    #[arg(long)]
    no_audio: bool,
    /// Load strings from this file.
    #[arg(long, value_name = "FILE")]
    strings: Option<PathBuf>,
    /// Use tract only (without ONNX Runtime).
    #[arg(long)]
    tract: bool,
    /// Lite hand model (faster, slightly less accurate).
    #[arg(long)]
    lite: bool,
    /// Open the settings window at startup.
    #[arg(long)]
    settings: bool,
    /// List cameras, MIDI ports and the settings folder, then exit.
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
            "off" => cam_midi::MidiTarget::Off,
            "virtual" => cam_midi::MidiTarget::Virtual,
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
    match args.capture.as_deref() {
        Some("audio") => config.record.mode = crate::record::RecordMode::Audio,
        Some("video") => config.record.mode = crate::record::RecordMode::Video,
        _ => {}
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
    app.capture_on_start = args.capture.is_some();
    app.quit_after = args.quit_after;
    event_loop.run_app(&mut app)?;
    Ok(())
}

fn list() {
    println!("Cameras:");
    let cams = cam_capture::list_cameras();
    if cams.is_empty() {
        println!("  (none found)");
    }
    for c in cams {
        println!("  {}: {}", c.index, c.name);
    }
    println!("MIDI outputs:");
    let ports = cam_midi::list_ports();
    if ports.is_empty() {
        println!("  (none found)");
    }
    for p in ports {
        println!("  {p}");
    }
    if let Some(d) = config::config_dir() {
        println!("Settings: {}", d.display());
    }
    if let Some(d) = themes::themes_dir() {
        println!("Custom themes: {}", d.display());
    }
}
