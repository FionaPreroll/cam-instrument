//! Woher die Hände kommen: Kamera mit Handtracking, Demo oder Aufnahme.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::Duration;

use cam_capture::{Capture, LatestFrame, Source};
use cam_core::HandFrame;
use cam_vision::{BackendKind, HandTracker, TrackerConfig};
use crossbeam_channel::{Receiver, Sender};
use std::sync::Mutex;

use crate::config::{AppConfig, BackendChoice, ModelChoice};
use crate::demo::Demo;

/// Zustand der Handerkennung für die Anzeige.
#[derive(Debug, Clone, Default)]
pub struct InputStatus {
    pub source: String,
    pub backend: String,
    pub inference_ms: f32,
    pub tracking_fps: f32,
    pub error: Option<String>,
}

pub struct HandInput {
    pub rx: Receiver<HandFrame>,
    /// Kamerabilder (nur bei echter Kamera oder Standbild).
    pub frames: Option<Arc<LatestFrame>>,
    capture: Option<Capture>,
    pub status: Arc<Mutex<InputStatus>>,
    /// Glättung anwenden (nur bei echtem Tracking sinnvoll).
    pub smooth: bool,
    /// Startzeit der Demo (für den Rundenwechsel).
    pub epoch: f64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for HandInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.capture.take();
    }
}

fn channel() -> (Sender<HandFrame>, Receiver<HandFrame>) {
    crossbeam_channel::bounded(64)
}

impl HandInput {
    /// Kamera (oder Standbild) mit Handtracking.
    pub fn tracking(source: Source, config: &AppConfig) -> HandInput {
        let capture = Capture::start(source.clone());
        let frames = capture.latest.clone();
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: "Kamera startet …".into(),
            backend: "lädt …".into(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let mirror = config.camera.mirror;
        let tracking = config.tracking.clone();
        let (f, s, st) = (frames.clone(), status.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("vision".into())
            .spawn(move || vision_loop(&f, &tx, &s, &st, mirror, &tracking))
            .expect("Vision-Thread startet nicht");
        HandInput {
            rx,
            frames: Some(frames),
            capture: Some(capture),
            status,
            smooth: true,
            epoch: 0.0,
            stop,
            thread: Some(thread),
        }
    }

    /// Demo mit synthetischen Händen (60 Bilder/s).
    pub fn demo() -> HandInput {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: "Demo (ohne Kamera)".into(),
            backend: "synthetisch".into(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let start = cam_core::time::now();
        let thread = std::thread::Builder::new()
            .name("demo".into())
            .spawn(move || {
                let demo = Demo::default();
                while !st.load(Ordering::Relaxed) {
                    let now = cam_core::time::now();
                    let mut f = demo.frame(now - start);
                    f.ts = now;
                    if tx.send(f).is_err() {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(16));
                }
            })
            .expect("Demo-Thread startet nicht");
        HandInput {
            rx,
            frames: None,
            capture: None,
            status,
            smooth: false,
            epoch: start,
            stop,
            thread: Some(thread),
        }
    }

    /// Wiedergabe einer Aufnahme in Originalgeschwindigkeit, in Schleife.
    pub fn replay(frames: Vec<HandFrame>, name: String) -> HandInput {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: format!("Aufnahme {name}"),
            backend: "Wiedergabe".into(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let thread = std::thread::Builder::new()
            .name("replay".into())
            .spawn(move || {
                if frames.is_empty() {
                    return;
                }
                let t0 = frames[0].ts;
                let dur = (frames.last().map(|f| f.ts).unwrap_or(t0) - t0).max(0.1) + 0.5;
                let mut offset = cam_core::time::now();
                while !st.load(Ordering::Relaxed) {
                    for f in &frames {
                        let due = offset + (f.ts - t0);
                        loop {
                            let now = cam_core::time::now();
                            if now >= due || st.load(Ordering::Relaxed) {
                                break;
                            }
                            std::thread::sleep(Duration::from_secs_f64((due - now).min(0.01)));
                        }
                        let mut f = f.clone();
                        f.ts = due;
                        if tx.send(f).is_err() {
                            return;
                        }
                    }
                    offset += dur;
                }
            })
            .expect("Wiedergabe-Thread startet nicht");
        HandInput {
            rx,
            frames: None,
            capture: None,
            status,
            smooth: false,
            epoch: 0.0,
            stop,
            thread: Some(thread),
        }
    }

    pub fn capture_status(&self) -> Option<String> {
        self.capture.as_ref().map(|c| c.status())
    }
}

fn make_tracker(cfg: &crate::config::TrackingConfig) -> anyhow::Result<HandTracker> {
    let backend = match cfg.backend {
        BackendChoice::Auto => BackendKind::Ort,
        BackendChoice::Tract => BackendKind::Tract,
    };
    let lite = cfg.model == ModelChoice::Lite;
    let tc = TrackerConfig {
        max_hands: cfg.max_hands.clamp(1, 4),
        lite,
        backend,
        ..Default::default()
    };
    let tracker = HandTracker::new(tc.clone())?;
    // Ohne ONNX Runtime ist das volle Modell recht langsam: im Auto-Modus
    // auf das leichte wechseln.
    if cfg.model == ModelChoice::Auto && tracker.backend() == BackendKind::Tract {
        return HandTracker::new(TrackerConfig { lite: true, ..tc });
    }
    Ok(tracker)
}

fn vision_loop(
    frames: &LatestFrame,
    tx: &Sender<HandFrame>,
    status: &Mutex<InputStatus>,
    stop: &AtomicBool,
    mirror: bool,
    cfg: &crate::config::TrackingConfig,
) {
    let mut tracker = match make_tracker(cfg) {
        Ok(t) => t,
        Err(e) => {
            tracing::error!("Handtracking startet nicht: {e:#}");
            status.lock().unwrap().error = Some(format!("Handtracking startet nicht: {e:#}"));
            return;
        }
    };
    let backend = match tracker.backend() {
        BackendKind::Ort => "ONNX Runtime",
        BackendKind::Tract => "tract",
    };
    let model = if tracker.config.lite { "lite" } else { "full" };
    status.lock().unwrap().backend = format!("{backend} ({model})");
    tracing::info!("Handtracking mit {backend}, Modell {model}");
    let mut last = 0;
    let mut fps = 0.0f32;
    let mut last_ts = 0.0;
    while !stop.load(Ordering::Relaxed) {
        let Some(frame) = frames.wait_newer(last, Duration::from_millis(200)) else {
            continue;
        };
        last = frame.seq;
        match tracker.process(&frame) {
            Ok(hands) => {
                let hands = if mirror { hands.mirrored() } else { hands };
                {
                    let mut s = status.lock().unwrap();
                    s.inference_ms = s.inference_ms * 0.9 + hands.inference_ms * 0.1;
                    if last_ts > 0.0 {
                        let inst = 1.0 / ((frame.ts - last_ts) as f32).max(1e-3);
                        fps = fps * 0.9 + inst * 0.1;
                        s.tracking_fps = fps;
                    }
                    s.error = None;
                }
                last_ts = frame.ts;
                if tx.send(hands).is_err() {
                    return;
                }
            }
            Err(e) => {
                status.lock().unwrap().error = Some(format!("Tracking-Fehler: {e:#}"));
            }
        }
    }
}
