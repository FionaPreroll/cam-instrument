//! One-player mode: hands of other people and confirmations.

use std::path::PathBuf;

use cam_core::{CameraFrame, Handedness};
use cam_vision::{HandTracker, TrackerConfig};
use image::{RgbaImage, imageops};

fn data(name: &str) -> RgbaImage {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/data")
        .join(name);
    image::open(p).unwrap().to_rgba8()
}

fn frame(img: RgbaImage) -> CameraFrame {
    CameraFrame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        ts: 0.0,
        seq: 0,
    }
}

/// Two copies of `victory.jpg` side by side, the right one mirrored
/// (so it becomes a left hand) and scaled by `scale`.
fn two_hands(scale: f32) -> CameraFrame {
    let a = data("victory.jpg");
    let mut b = imageops::flip_horizontal(&a);
    if scale != 1.0 {
        let (w, h) = (
            (b.width() as f32 * scale) as u32,
            (b.height() as f32 * scale) as u32,
        );
        b = imageops::resize(&b, w, h, imageops::FilterType::Triangle);
    }
    let mut canvas =
        RgbaImage::from_pixel(a.width() * 2 + 40, a.height(), [128, 128, 128, 255].into());
    imageops::overlay(&mut canvas, &a, 0, 0);
    let y = (a.height() - b.height()) as i64;
    imageops::overlay(&mut canvas, &b, a.width() as i64 + 40, y);
    frame(canvas)
}

fn single_player() -> TrackerConfig {
    TrackerConfig {
        single_player: true,
        confirm_frames: 2,
        ..Default::default()
    }
}

fn run(config: TrackerConfig, f: &CameraFrame) -> Vec<Handedness> {
    let mut t = HandTracker::new(config).unwrap();
    let mut out = Vec::new();
    for _ in 0..3 {
        out = t
            .process(f)
            .unwrap()
            .hands
            .iter()
            .map(|h| h.handedness)
            .collect();
    }
    out
}

#[test]
fn ignores_second_right_hand() {
    let f = frame(data("right_hands.jpg"));
    assert_eq!(run(TrackerConfig::default(), &f).len(), 2);
    assert_eq!(run(single_player(), &f).len(), 1);
}

#[test]
fn accepts_left_and_right_hand_of_one_player() {
    let mut hands = run(single_player(), &two_hands(1.0));
    hands.sort_by_key(|h| *h as u8);
    assert_eq!(hands, vec![Handedness::Left, Handedness::Right]);
}

#[test]
fn ignores_much_smaller_hand_in_background() {
    let f = two_hands(0.5);
    assert_eq!(run(TrackerConfig::default(), &f).len(), 2);
    assert_eq!(run(single_player(), &f).len(), 1);
}

#[test]
fn new_hands_need_confirmation() {
    let f = frame(data("victory.jpg"));
    let mut t = HandTracker::new(single_player()).unwrap();
    assert_eq!(t.process(&f).unwrap().hands.len(), 0);
    assert_eq!(t.process(&f).unwrap().hands.len(), 1);
}
