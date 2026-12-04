//! Vergleicht die Rust-Pipeline mit den Ergebnissen der offiziellen
//! MediaPipe-Implementierung (tests/data/mediapipe_reference.json).

use std::collections::HashMap;
use std::path::PathBuf;

use cam_core::{CameraFrame, Handedness};
use cam_vision::{HandTracker, TrackerConfig};
use serde::Deserialize;

#[derive(Deserialize)]
struct RefHand {
    handedness: String,
    lm: Vec<[f32; 3]>,
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/data")
}

fn load(name: &str) -> CameraFrame {
    let img = image::open(data_dir().join(name)).unwrap().to_rgba8();
    CameraFrame {
        width: img.width(),
        height: img.height(),
        rgba: img.into_raw(),
        ts: 0.0,
        seq: 0,
    }
}

#[test]
fn matches_mediapipe_reference() {
    let refs: HashMap<String, Vec<RefHand>> = serde_json::from_str(
        &std::fs::read_to_string(data_dir().join("mediapipe_reference.json")).unwrap(),
    )
    .unwrap();
    let mut names: Vec<_> = refs.keys().cloned().collect();
    names.sort();
    for name in names {
        let expected = &refs[&name];
        let frame = load(&name);
        let mut tracker = HandTracker::new(TrackerConfig::default()).unwrap();
        // Zweimal verarbeiten: das zweite Mal läuft über die Landmark-ROI,
        // so wie im Live-Betrieb.
        let _ = tracker.process(&frame).unwrap();
        let out = tracker.process(&frame).unwrap();
        assert_eq!(
            out.hands.len(),
            expected.len(),
            "{name}: Anzahl Hände {} statt {}",
            out.hands.len(),
            expected.len()
        );
        let (w, h) = (frame.width as f32, frame.height as f32);
        for exp in expected {
            // Passende Hand über das Handgelenk finden.
            let ew = glam::Vec2::new(exp.lm[0][0] * w, exp.lm[0][1] * h);
            let hand = out
                .hands
                .iter()
                .min_by(|a, b| {
                    let da = (a.p(0) * h).distance(ew);
                    let db = (b.p(0) * h).distance(ew);
                    da.total_cmp(&db)
                })
                .unwrap();
            let mut err = 0.0f32;
            for (i, e) in exp.lm.iter().enumerate() {
                let p = hand.p(i) * h;
                err += p.distance(glam::Vec2::new(e[0] * w, e[1] * h));
            }
            err /= 21.0;
            let size = hand.size() * h;
            println!(
                "{name}: mittlerer Fehler {err:.2} px (Handgröße {size:.0} px), Händigkeit {:?} / {}",
                hand.handedness, exp.handedness
            );
            assert!(err < size * 0.08, "{name}: Fehler {err:.2} px zu groß");
            let exp_hand = if exp.handedness == "Right" {
                Handedness::Right
            } else {
                Handedness::Left
            };
            assert_eq!(hand.handedness, exp_hand, "{name}: Händigkeit");
        }
    }
}
