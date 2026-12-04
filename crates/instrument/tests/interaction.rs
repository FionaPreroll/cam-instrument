//! Szenarien mit synthetischen Händen: Saite spannen, zupfen, löschen.

use cam_core::synth::SynthHand;
use cam_core::{HandFrame, Handedness, lm};
use cam_gesture::GestureRecognizer;
use cam_instrument::{Event, Instrument, InstrumentConfig, PluckEvent};
use glam::Vec2;

const FPS: f64 = 30.0;

struct Sim {
    rec: GestureRecognizer,
    inst: Instrument,
    frame: u64,
}

impl Sim {
    fn new() -> Self {
        Sim {
            rec: GestureRecognizer::default(),
            inst: Instrument::new(InstrumentConfig::default()),
            frame: 0,
        }
    }

    fn step(&mut self, hands: &[SynthHand]) -> Vec<Event> {
        let mut f = HandFrame::empty(self.frame as f64 / FPS, 16.0 / 9.0);
        self.frame += 1;
        for h in hands {
            f.hands.push(h.build());
        }
        let states = self.rec.update(&f);
        self.inst.update(&f, &states)
    }
}

fn left() -> SynthHand {
    SynthHand::new(1, Handedness::Left, Vec2::new(0.5, 0.9), 0.12)
}
fn right() -> SynthHand {
    SynthHand::new(2, Handedness::Right, Vec2::new(1.2, 0.9), 0.12)
}

/// Spannt eine Saite von `a` nach `b` und liefert alle Events.
fn span(sim: &mut Sim, a: Vec2, b: Vec2) -> Vec<Event> {
    let mut events = Vec::new();
    let mid = (a + b) * 0.5;
    // Hände nähern sich offen, pinchen nah beieinander.
    for i in 0..4 {
        let p = i as f32 / 3.0;
        events.extend(sim.step(&[
            left().with_pinch_at(mid - Vec2::X * 0.03).with_pinch(p),
            right().with_pinch_at(mid + Vec2::X * 0.03).with_pinch(p),
        ]));
    }
    // Auseinanderziehen.
    let steps = 12;
    for i in 0..=steps {
        let k = i as f32 / steps as f32;
        let pa = (mid - Vec2::X * 0.03).lerp(a, k);
        let pb = (mid + Vec2::X * 0.03).lerp(b, k);
        events.extend(sim.step(&[
            left().with_pinch_at(pa).with_pinch(1.0),
            right().with_pinch_at(pb).with_pinch(1.0),
        ]));
    }
    // Stillhalten, dann loslassen.
    for _ in 0..4 {
        events.extend(sim.step(&[
            left().with_pinch_at(a).with_pinch(1.0),
            right().with_pinch_at(b).with_pinch(1.0),
        ]));
    }
    for i in 0..4 {
        let p = 1.0 - i as f32 / 3.0;
        events.extend(sim.step(&[
            left().with_pinch_at(a).with_pinch(p),
            right().with_pinch_at(b).with_pinch(p),
        ]));
    }
    events
}

fn plucks(events: &[Event]) -> Vec<PluckEvent> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Pluck(p) => Some(*p),
            _ => None,
        })
        .collect()
}

/// Bewegt die Zeigefingerspitze der rechten Hand von `from` nach `to` in
/// `frames` Bildern (Zeigegeste).
fn swipe(sim: &mut Sim, from: Vec2, to: Vec2, frames: usize) -> Vec<Event> {
    let hand = right().with_curl([1.0, 0.0, 1.0, 1.0, 1.0]);
    let mut events = Vec::new();
    for i in 0..=frames {
        let p = from.lerp(to, i as f32 / frames as f32);
        events.extend(sim.step(&[hand.with_index_tip_at(p)]));
    }
    events
}

#[test]
fn spanning_creates_string_with_pitch_from_length() {
    let mut sim = Sim::new();
    let a = Vec2::new(0.4, 0.5);
    let b = Vec2::new(1.2, 0.5);
    let events = span(&mut sim, a, b);
    let added: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::StringAdded(s) => Some(*s),
            _ => None,
        })
        .collect();
    assert_eq!(added.len(), 1, "{events:?}");
    let s = added[0];
    assert!(s.a.distance(a) < 0.02 && s.b.distance(b) < 0.02, "{s:?}");
    let expected = sim.inst.config.pitch.note_for_length(0.8);
    assert_eq!(s.note, expected);
    assert!(plucks(&events).is_empty(), "Spannen darf nicht zupfen");
    assert!(sim.inst.preview().is_none());
}

#[test]
fn far_apart_pinches_do_not_span() {
    let mut sim = Sim::new();
    let mut events = Vec::new();
    for i in 0..10 {
        let p = (i as f32 / 3.0).min(1.0);
        events.extend(sim.step(&[
            left().with_pinch_at(Vec2::new(0.2, 0.5)).with_pinch(p),
            right().with_pinch_at(Vec2::new(1.5, 0.5)).with_pinch(p),
        ]));
    }
    assert!(events.is_empty());
    assert!(sim.inst.preview().is_none());
}

#[test]
fn finger_crossing_plucks_once_with_speed_dependent_velocity() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    // Hand außerhalb einschwingen lassen.
    swipe(&mut sim, Vec2::new(0.8, 0.3), Vec2::new(0.8, 0.3), 6);

    // Langsam durch die Saite.
    let slow = plucks(&swipe(
        &mut sim,
        Vec2::new(0.8, 0.3),
        Vec2::new(0.8, 0.7),
        20,
    ));
    assert_eq!(slow.len(), 1, "{slow:?}");
    // Schnell zurück.
    let fast = plucks(&swipe(
        &mut sim,
        Vec2::new(0.8, 0.7),
        Vec2::new(0.8, 0.3),
        3,
    ));
    assert_eq!(fast.len(), 1, "{fast:?}");
    assert!(
        fast[0].velocity > slow[0].velocity + 0.2,
        "{} vs {}",
        fast[0].velocity,
        slow[0].velocity
    );
    assert!(fast[0].direction != slow[0].direction);
    assert!((fast[0].t - 0.5).abs() < 0.05);
}

#[test]
fn jitter_on_string_does_not_retrigger() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    swipe(&mut sim, Vec2::new(0.8, 0.45), Vec2::new(0.8, 0.45), 6);
    let hand = right().with_curl([1.0, 0.0, 1.0, 1.0, 1.0]);
    let mut events = Vec::new();
    for i in 0..30 {
        let y = 0.5 + if i % 2 == 0 { 0.004 } else { -0.004 };
        events.extend(sim.step(&[hand.with_index_tip_at(Vec2::new(0.8, y))]));
    }
    assert_eq!(plucks(&events).len(), 1, "{events:?}");
}

#[test]
fn strum_plucks_every_string() {
    let mut sim = Sim::new();
    for y in [0.35, 0.45, 0.55, 0.65] {
        span(&mut sim, Vec2::new(0.4, y), Vec2::new(1.2, y));
    }
    assert_eq!(sim.inst.strings().strings.len(), 4);
    swipe(&mut sim, Vec2::new(0.8, 0.25), Vec2::new(0.8, 0.25), 6);
    let p = plucks(&swipe(
        &mut sim,
        Vec2::new(0.8, 0.25),
        Vec2::new(0.8, 0.75),
        6,
    ));
    assert_eq!(p.len(), 4, "{p:?}");
}

#[test]
fn fist_held_on_string_deletes_it() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let fist = right().with_curl([1.0; 5]);
    let palm = fist.build().palm_center();
    let fist = SynthHand {
        wrist: fist.wrist + (Vec2::new(0.8, 0.5) - palm),
        ..fist
    };
    let mut events = Vec::new();
    for _ in 0..40 {
        events.extend(sim.step(&[fist]));
    }
    assert!(
        events.iter().any(|e| matches!(e, Event::StringRemoved(_))),
        "{events:?}"
    );
    assert!(sim.inst.strings().strings.is_empty());
}

#[test]
fn pinching_an_endpoint_moves_it_and_retunes() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let before = sim.inst.strings().strings[0];
    // Rechte Hand greift Endpunkt b und zieht ihn nach innen.
    let mut events = Vec::new();
    for i in 0..4 {
        events.extend(
            sim.step(&[right()
                .with_pinch_at(Vec2::new(1.2, 0.5))
                .with_pinch(i as f32 / 3.0)]),
        );
    }
    for i in 0..=10 {
        let x = 1.2 - 0.4 * i as f32 / 10.0;
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(x, 0.5)).with_pinch(1.0)]));
    }
    for _ in 0..3 {
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(0.8, 0.5)).with_pinch(0.0)]));
    }
    let after = sim.inst.strings().strings[0];
    assert!(after.b.distance(Vec2::new(0.8, 0.5)) < 0.03, "{after:?}");
    assert!(after.note.midi > before.note.midi);
    assert!(events.iter().any(|e| matches!(e, Event::StringChanged(_))));
    assert!(plucks(&events).is_empty());
}

#[test]
fn still_open_palm_damps() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let palm_hand = right();
    let pc = palm_hand.build().palm_center();
    let palm_hand = SynthHand {
        wrist: palm_hand.wrist + (Vec2::new(0.8, 0.5) - pc),
        ..palm_hand
    };
    let mut events = Vec::new();
    for _ in 0..6 {
        events.extend(sim.step(&[palm_hand]));
    }
    let damps = events
        .iter()
        .filter(|e| matches!(e, Event::Damp(_)))
        .count();
    assert_eq!(damps, 1, "{events:?}");
    let _ = lm::WRIST;
}
