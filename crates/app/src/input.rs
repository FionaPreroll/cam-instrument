//! Where the hands come from: camera with hand tracking, demo or recording.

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

/// Hand tracking state for display.
#[derive(Debug, Clone, Default)]
pub struct InputStatus {
    pub source: String,
    pub backend: String,
    pub inference_ms: f32,
    pub tracking_fps: f32,
    pub error: Option<String>,
    /// Mean camera brightness 0..1.
    pub light: f32,
    /// Brightening applied for hand tracking (1 = none).
    pub light_gain: f32,
}

pub struct HandInput {
    pub rx: Receiver<HandFrame>,
    /// Camera frames (only for a real camera or a still image).
    pub frames: Option<Arc<LatestFrame>>,
    capture: Option<Capture>,
    pub status: Arc<Mutex<InputStatus>>,
    /// Apply smoothing (only useful for real tracking).
    pub smooth: bool,
    /// Demo start time (for detecting a new loop).
    pub epoch: f64,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for HandInput {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Close the channel first: a producer blocked on a full channel
        // (nobody reads while the app shuts down) then wakes up and ends.
        drop(std::mem::replace(&mut self.rx, crossbeam_channel::never()));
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
    /// Camera (or still image) with hand tracking.
    pub fn tracking(source: Source, config: &AppConfig) -> HandInput {
        let capture = Capture::start(source.clone());
        let frames = capture.latest.clone();
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: "Camera starting …".into(),
            backend: "loading …".into(),
            ..Default::default()
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let mirror = config.camera.mirror;
        let tracking = config.tracking.clone();
        let (f, s, st) = (frames.clone(), status.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("vision".into())
            .spawn(move || vision_loop(&f, &tx, &s, &st, mirror, &tracking))
            .expect("cannot start vision thread");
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

    /// Demo with synthetic hands (60 frames/s).
    pub fn demo() -> HandInput {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: "Demo (no camera)".into(),
            backend: "synthetic".into(),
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
            .expect("cannot start demo thread");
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

    /// Plays back a recording at original speed, looping.
    pub fn replay(frames: Vec<HandFrame>, name: String) -> HandInput {
        let (tx, rx) = channel();
        let status = Arc::new(Mutex::new(InputStatus {
            source: format!("recording {name}"),
            backend: "playback".into(),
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
            .expect("cannot start playback thread");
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
    let players = cfg.players.clamp(1, 2);
    let tc = TrackerConfig {
        max_hands: players * 2,
        single_player: players == 1,
        confirm_frames: 2,
        min_hand_size: 0.04,
        low_light_boost: cfg.low_light_boost,
        lite,
        backend,
        ..Default::default()
    };
    let tracker = HandTracker::new(tc.clone())?;
    // Without ONNX Runtime the full model is rather slow: in auto mode
    // switch to the lite one.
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
            tracing::error!("Hand tracking failed to start: {e:#}");
            status.lock().unwrap().error = Some(format!("Hand tracking failed to start: {e:#}"));
            return;
        }
    };
    let backend = match tracker.backend() {
        BackendKind::Ort => "ONNX Runtime",
        BackendKind::Tract => "tract",
    };
    let model = if tracker.config.lite { "lite" } else { "full" };
    status.lock().unwrap().backend = format!("{backend} ({model})");
    tracing::info!("Hand tracking with {backend}, model {model}");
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
                    let light = tracker.light();
                    s.light = light.mean;
                    s.light_gain = light.gain;
                }
                last_ts = frame.ts;
                if tx.send(hands).is_err() {
                    return;
                }
            }
            Err(e) => {
                status.lock().unwrap().error = Some(format!("Tracking error: {e:#}"));
            }
        }
    }
}
