//! Misst die Laufzeit der Handerkennung: `cargo run --release -p cam-vision --example bench`
use std::time::Instant;

use cam_core::CameraFrame;
use cam_vision::{BackendKind, HandTracker, TrackerConfig};

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/data/right_hands.jpg"
        )
        .into()
    });
    let img = image::open(path)?.to_rgba8();
    let frame = CameraFrame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        ts: 0.0,
        seq: 0,
    };
    for (lite, backend) in [
        (false, BackendKind::Ort),
        (true, BackendKind::Ort),
        (false, BackendKind::Tract),
        (true, BackendKind::Tract),
    ] {
        let mut t = HandTracker::new(TrackerConfig {
            lite,
            backend,
            ..Default::default()
        })?;
        t.process(&frame)?;
        let n = 30;
        let start = Instant::now();
        let mut hands = 0;
        for _ in 0..n {
            hands = t.process(&frame)?.hands.len();
        }
        println!(
            "{:?} lite={lite}: {:.1} ms pro Bild (Tracking, {hands} Hände)",
            t.backend(),
            start.elapsed().as_secs_f64() * 1000.0 / n as f64
        );
    }
    let mut det = cam_vision::PalmDetector::new(BackendKind::Ort)?;
    let start = Instant::now();
    for _ in 0..30 {
        det.detect(&frame)?;
    }
    println!(
        "Palm Detection: {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.0 / 30.0
    );
    Ok(())
}
