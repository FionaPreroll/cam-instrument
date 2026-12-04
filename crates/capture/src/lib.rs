//! Camera input via nokhwa (AVFoundation on macOS, V4L2 on Linux),
//! plus a still image as a fallback source.
//!
//! Capture runs on its own thread. New frames land in a
//! [`LatestFrame`] slot: readers always get the newest frame, older
//! frames are dropped (no backlog, minimal latency).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use cam_core::CameraFrame;
use parking_lot::{Condvar, Mutex};

/// A slot that only ever holds the newest frame.
#[derive(Default)]
pub struct LatestFrame {
    slot: Mutex<Option<Arc<CameraFrame>>>,
    cond: Condvar,
}

impl LatestFrame {
    pub fn publish(&self, frame: CameraFrame) {
        *self.slot.lock() = Some(Arc::new(frame));
        self.cond.notify_all();
    }

    pub fn latest(&self) -> Option<Arc<CameraFrame>> {
        self.slot.lock().clone()
    }

    /// Waits for a frame with a higher sequence number than `after`.
    pub fn wait_newer(&self, after: u64, timeout: Duration) -> Option<Arc<CameraFrame>> {
        let deadline = Instant::now() + timeout;
        let mut slot = self.slot.lock();
        loop {
            if let Some(f) = slot.as_ref()
                && f.seq > after
            {
                return Some(f.clone());
            }
            if self.cond.wait_until(&mut slot, deadline).timed_out() {
                return None;
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraInfo {
    pub index: u32,
    pub name: String,
}

/// All cameras on the system.
pub fn list_cameras() -> Vec<CameraInfo> {
    let Some(backend) = nokhwa::native_api_backend() else {
        return Vec::new();
    };
    match nokhwa::query(backend) {
        Ok(list) => list
            .into_iter()
            .enumerate()
            .map(|(i, c)| CameraInfo {
                index: match c.index() {
                    nokhwa::utils::CameraIndex::Index(n) => *n,
                    _ => i as u32,
                },
                name: c.human_name(),
            })
            .collect(),
        Err(e) => {
            tracing::warn!("cannot query cameras: {e}");
            Vec::new()
        }
    }
}

/// Asks for camera permission on macOS (blocks until the
/// answer, at most `timeout`). No effect on Linux.
pub fn request_permission(timeout: Duration) -> bool {
    #[cfg(target_os = "macos")]
    {
        if nokhwa::nokhwa_check() {
            return true;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = Mutex::new(tx);
        nokhwa::nokhwa_initialize(move |ok| {
            let _ = tx.lock().send(ok);
        });
        rx.recv_timeout(timeout).unwrap_or(false)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = timeout;
        true
    }
}

/// Where the frames come from.
#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Camera {
        index: u32,
        width: u32,
        height: u32,
        fps: u32,
    },
    /// A still image, repeated at `fps`.
    Image { path: PathBuf, fps: u32 },
    /// No image (background color only), e.g. for demo mode.
    Blank { width: u32, height: u32, fps: u32 },
}

/// Running capture.
pub struct Capture {
    pub latest: Arc<LatestFrame>,
    status: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Capture {
    pub fn start(source: Source) -> Capture {
        let latest = Arc::new(LatestFrame::default());
        let status = Arc::new(Mutex::new("starting …".to_string()));
        let stop = Arc::new(AtomicBool::new(false));
        let (l, s, st) = (latest.clone(), status.clone(), stop.clone());
        let handle = std::thread::Builder::new()
            .name("capture".into())
            .spawn(move || run(source, &l, &s, &st))
            .expect("cannot start camera thread");
        Capture {
            latest,
            status,
            stop,
            handle: Some(handle),
        }
    }

    /// Short description for the UI (camera, format or error).
    pub fn status(&self) -> String {
        self.status.lock().clone()
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(source: Source, latest: &LatestFrame, status: &Mutex<String>, stop: &AtomicBool) {
    let mut seq = 0u64;
    match source {
        Source::Camera {
            index,
            width,
            height,
            fps,
        } => {
            while !stop.load(Ordering::Relaxed) {
                match camera_loop(index, width, height, fps, latest, status, stop, &mut seq) {
                    Ok(()) => break,
                    Err(e) => {
                        tracing::warn!("camera: {e:#}");
                        *status.lock() = format!("camera error: {e:#}");
                        // Retry later (e.g. camera plugged in again).
                        for _ in 0..20 {
                            if stop.load(Ordering::Relaxed) {
                                return;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                    }
                }
            }
        }
        Source::Image { path, fps } => match load_image(&path) {
            Ok(frame) => {
                *status.lock() = format!("still image {}", path.display());
                static_loop(frame, fps, latest, stop, &mut seq);
            }
            Err(e) => *status.lock() = format!("image error: {e:#}"),
        },
        Source::Blank { width, height, fps } => {
            *status.lock() = "no camera".into();
            static_loop(
                CameraFrame::solid(width, height, [0, 0, 0, 255]),
                fps,
                latest,
                stop,
                &mut seq,
            );
        }
    }
}

fn static_loop(
    mut frame: CameraFrame,
    fps: u32,
    latest: &LatestFrame,
    stop: &AtomicBool,
    seq: &mut u64,
) {
    let period = Duration::from_secs_f64(1.0 / fps.max(1) as f64);
    while !stop.load(Ordering::Relaxed) {
        *seq += 1;
        frame.seq = *seq;
        frame.ts = cam_core::time::now();
        latest.publish(frame.clone());
        std::thread::sleep(period);
    }
}

pub fn load_image(path: &std::path::Path) -> Result<CameraFrame> {
    let img = image::open(path)
        .with_context(|| format!("cannot load {}", path.display()))?
        .to_rgba8();
    Ok(CameraFrame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        ts: 0.0,
        seq: 0,
    })
}

#[allow(clippy::too_many_arguments)]
fn camera_loop(
    index: u32,
    width: u32,
    height: u32,
    fps: u32,
    latest: &LatestFrame,
    status: &Mutex<String>,
    stop: &AtomicBool,
    seq: &mut u64,
) -> Result<()> {
    use nokhwa::Camera;
    use nokhwa::pixel_format::RgbAFormat;
    use nokhwa::utils::{
        CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType,
    };

    let wanted = [
        RequestedFormatType::Closest(CameraFormat::new_from(
            width,
            height,
            FrameFormat::MJPEG,
            fps,
        )),
        RequestedFormatType::Closest(CameraFormat::new_from(
            width,
            height,
            FrameFormat::YUYV,
            fps,
        )),
        RequestedFormatType::AbsoluteHighestFrameRate,
        RequestedFormatType::None,
    ];
    let mut last_err = None;
    let mut camera = None;
    for w in wanted {
        match Camera::new(
            CameraIndex::Index(index),
            RequestedFormat::new::<RgbAFormat>(w),
        ) {
            Ok(c) => {
                camera = Some(c);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let mut camera = camera.ok_or_else(|| {
        anyhow!(
            "cannot open camera {index}: {}",
            last_err.map(|e| e.to_string()).unwrap_or_default()
        )
    })?;
    camera
        .open_stream()
        .context("camera stream failed to start")?;
    let fmt = camera.camera_format();
    let desc = format!(
        "{} · {}×{} @ {} fps ({:?})",
        camera.info().human_name(),
        fmt.resolution().width(),
        fmt.resolution().height(),
        fmt.frame_rate(),
        fmt.format()
    );
    tracing::info!("camera: {desc}");
    *status.lock() = desc;
    while !stop.load(Ordering::Relaxed) {
        let buf = camera.frame().context("no frame from camera")?;
        let ts = cam_core::time::now();
        let img = buf
            .decode_image::<RgbAFormat>()
            .context("cannot decode camera frame")?;
        *seq += 1;
        latest.publish(CameraFrame {
            width: img.width(),
            height: img.height(),
            rgba: img.into_raw(),
            ts,
            seq: *seq,
        });
    }
    let _ = camera.stop_stream();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latest_frame_skips_old_frames() {
        let slot = LatestFrame::default();
        for i in 1..=3 {
            let mut f = CameraFrame::solid(2, 2, [0; 4]);
            f.seq = i;
            slot.publish(f);
        }
        let f = slot.wait_newer(0, Duration::from_millis(10)).unwrap();
        assert_eq!(f.seq, 3);
        assert!(slot.wait_newer(3, Duration::from_millis(10)).is_none());
    }

    #[test]
    fn blank_source_produces_frames() {
        let cap = Capture::start(Source::Blank {
            width: 8,
            height: 6,
            fps: 100,
        });
        let f = cap.latest.wait_newer(0, Duration::from_secs(2)).unwrap();
        assert_eq!((f.width, f.height), (8, 6));
    }
}
