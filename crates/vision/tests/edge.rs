//! Hands moving out of the image: they should stay tracked as long as
//! enough of the hand is visible, and keep their id.

use std::path::PathBuf;

use cam_core::CameraFrame;
use cam_vision::{HandTracker, TrackerConfig};
use image::{RgbaImage, imageops};

fn data(name: &str) -> RgbaImage {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data")
        .join(name);
    image::open(p).unwrap().to_rgba8()
}

/// The hand image placed at horizontal offset `x` (may be negative) in a
/// gray 640×400 frame.
fn shifted(hand: &RgbaImage, x: i64, ts: f64, seq: u64) -> CameraFrame {
    let mut canvas = RgbaImage::from_pixel(640, 400, [128, 128, 128, 255].into());
    imageops::overlay(&mut canvas, hand, x, 20);
    CameraFrame {
        width: canvas.width(),
        height: canvas.height(),
        rgba: canvas.into_raw(),
        ts,
        seq,
    }
}

/// Slides the hand to the left out of the image and returns how far
/// (fraction of the image width cut off) it was still tracked.
fn tracked_until(config: TrackerConfig) -> (f32, usize) {
    let hand = data("victory.jpg");
    let w = hand.width() as i64;
    let mut t = HandTracker::new(config).unwrap();
    let mut last_ok = 0.0;
    let mut ids = Vec::new();
    for (i, x) in (0..).zip((-w + 10..=150).rev().step_by(8)) {
        let f = shifted(&hand, x, i as f64 / 30.0, i);
        let out = t.process(&f).unwrap();
        if let Some(h) = out.hands.first() {
            if !ids.contains(&h.id) {
                ids.push(h.id);
            }
            last_ok = (-x).max(0) as f32 / w as f32;
        } else if i > 3 {
            break;
        }
    }
    (last_ok, ids.len())
}

#[test]
fn hands_stay_tracked_at_the_edge() {
    let (cut, ids) = tracked_until(TrackerConfig::default());
    println!(
        "tracked until {:.0}% of the image was outside, {ids} id(s)",
        cut * 100.0
    );
    assert!(cut >= 0.3, "lost at {:.0}%", cut * 100.0);
    assert_eq!(ids, 1, "the hand kept its id");
}

fn darkened(img: &RgbaImage, f: f32) -> RgbaImage {
    let mut out = img.clone();
    for p in out.pixels_mut() {
        for v in p.0.iter_mut().take(3) {
            *v = (*v as f32 * f) as u8;
        }
    }
    out
}

/// Slides the hand down out of the image (wrist first).
fn tracked_until_bottom(config: TrackerConfig, dark: f32) -> f32 {
    let hand = darkened(&data("victory.jpg"), dark);
    let h = hand.height() as i64;
    let mut t = HandTracker::new(config).unwrap();
    let mut last_ok = 0.0;
    for (i, y) in (0..).zip((0..=h).step_by(8)) {
        let mut canvas = RgbaImage::from_pixel(
            640,
            400,
            [
                (128.0 * dark) as u8,
                (128.0 * dark) as u8,
                (128.0 * dark) as u8,
                255,
            ]
            .into(),
        );
        imageops::overlay(&mut canvas, &hand, 150, 400 - h + y);
        let f = CameraFrame {
            width: 640,
            height: 400,
            rgba: canvas.into_raw(),
            ts: i as f64 / 30.0,
            seq: i,
        };
        if t.process(&f).unwrap().hands.is_empty() {
            if i > 3 {
                break;
            }
        } else {
            last_ok = y as f32 / h as f32;
        }
    }
    last_ok
}

#[test]
fn hands_stay_tracked_at_the_bottom_edge() {
    let cut = tracked_until_bottom(TrackerConfig::default(), 1.0);
    println!("bottom: tracked until {:.0}% was outside", cut * 100.0);
    let dark = tracked_until_bottom(TrackerConfig::default(), 0.25);
    println!(
        "bottom, dark: tracked until {:.0}% was outside",
        dark * 100.0
    );
    assert!(cut >= 0.3, "lost at {:.0}%", cut * 100.0);
}
