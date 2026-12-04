//! Scenarios with synthetic hands: stretch, pluck, delete strings.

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

/// Stretches a string from `a` to `b` and returns all events.
fn span(sim: &mut Sim, a: Vec2, b: Vec2) -> Vec<Event> {
    let mut events = Vec::new();
    let mid = (a + b) * 0.5;
    // Hands approach open and pinch close together.
    for i in 0..4 {
        let p = i as f32 / 3.0;
        events.extend(sim.step(&[
            left().with_pinch_at(mid - Vec2::X * 0.03).with_pinch(p),
            right().with_pinch_at(mid + Vec2::X * 0.03).with_pinch(p),
        ]));
    }
    // Pull apart.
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
    // Hold still, then release.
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

/// Moves the right index fingertip from `from` to `to` in
/// `frames` frames (pointing gesture).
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
    assert!(plucks(&events).is_empty(), "stretching must not pluck");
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
    // Let the hand settle outside.
    swipe(&mut sim, Vec2::new(0.8, 0.3), Vec2::new(0.8, 0.3), 6);

    // Slowly through the string.
    let slow = plucks(&swipe(
        &mut sim,
        Vec2::new(0.8, 0.3),
        Vec2::new(0.8, 0.7),
        20,
    ));
    assert_eq!(slow.len(), 1, "{slow:?}");
    // Quickly back.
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
    // Right hand grabs end point b and pulls it inwards.
    let mut events = Vec::new();
    grab(&mut sim, &mut events, Vec2::new(1.2, 0.5));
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

/// The right hand pinches at `p` and holds still long enough to grab.
fn grab(sim: &mut Sim, events: &mut Vec<Event>, p: Vec2) {
    for i in 0..4 {
        events.extend(sim.step(&[right().with_pinch_at(p).with_pinch(i as f32 / 3.0)]));
    }
    for _ in 0..8 {
        events.extend(sim.step(&[right().with_pinch_at(p).with_pinch(1.0)]));
    }
}

/// Drags with the right hand from `from` to `to`, then releases there.
fn drag(sim: &mut Sim, from: Vec2, to: Vec2) -> Vec<Event> {
    let mut events = Vec::new();
    grab(sim, &mut events, from);
    for i in 0..=10 {
        let p = from.lerp(to, i as f32 / 10.0);
        events.extend(sim.step(&[right().with_pinch_at(p).with_pinch(1.0)]));
    }
    for i in 0..4 {
        let k = 1.0 - i as f32 / 3.0;
        events.extend(sim.step(&[right().with_pinch_at(to).with_pinch(k)]));
    }
    events
}

#[test]
fn quick_pinch_while_moving_does_not_grab() {
    // A hand that sweeps over a string end (as when strumming) and
    // happens to close thumb and index finger does not move the end.
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let before = sim.inst.strings().strings[0];
    let mut events = Vec::new();
    for i in 0..=12 {
        let y = 0.3 + 0.4 * i as f32 / 12.0;
        let pinch = if (4..9).contains(&i) { 1.0 } else { 0.0 };
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(1.2, y)).with_pinch(pinch)]));
    }
    assert_eq!(sim.inst.strings().strings[0], before, "{events:?}");
}

#[test]
fn pinch_sliding_onto_an_end_does_not_grab() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let before = sim.inst.strings().strings[0];
    let mut events = Vec::new();
    // Pinch away from the string, then move slowly onto the end and hold.
    grab(&mut sim, &mut events, Vec2::new(1.2, 0.2));
    for i in 0..=20 {
        let y = 0.2 + 0.3 * i as f32 / 20.0;
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(1.2, y)).with_pinch(1.0)]));
    }
    for _ in 0..10 {
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(1.1, 0.5)).with_pinch(1.0)]));
    }
    assert_eq!(sim.inst.strings().strings[0], before);
}

#[test]
fn no_grab_right_after_plucking() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let before = sim.inst.strings().strings[0];
    swipe(&mut sim, Vec2::new(1.1, 0.3), Vec2::new(1.1, 0.3), 4);
    let p = plucks(&swipe(
        &mut sim,
        Vec2::new(1.1, 0.3),
        Vec2::new(1.1, 0.6),
        4,
    ));
    assert_eq!(p.len(), 1);
    let mut events = Vec::new();
    grab(&mut sim, &mut events, Vec2::new(1.2, 0.5));
    for i in 0..=5 {
        let x = 1.2 - 0.2 * i as f32 / 5.0;
        events.extend(sim.step(&[right().with_pinch_at(Vec2::new(x, 0.5)).with_pinch(1.0)]));
    }
    assert_eq!(sim.inst.strings().strings[0], before);
}

#[test]
fn locked_strings_cannot_be_moved() {
    let mut sim = Sim::new();
    sim.inst.config.lock_strings = true;
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let before = sim.inst.strings().strings[0];
    drag(&mut sim, Vec2::new(1.2, 0.5), Vec2::new(0.9, 0.5));
    assert_eq!(sim.inst.strings().strings[0], before);
}

#[test]
fn string_being_moved_can_be_plucked_with_its_current_note() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let mut events = Vec::new();
    grab(&mut sim, &mut events, Vec2::new(1.2, 0.5));
    // Pull end b in to 0.9 and keep holding it.
    let held = right().with_pinch_at(Vec2::new(0.9, 0.5)).with_pinch(1.0);
    for i in 0..=6 {
        let x = 1.2 - 0.3 * i as f32 / 6.0;
        sim.step(&[right().with_pinch_at(Vec2::new(x, 0.5)).with_pinch(1.0)]);
    }
    assert_eq!(sim.inst.dragged().len(), 1);
    // The left index finger plucks the string while it is held.
    let pointer = left().with_curl([1.0, 0.0, 1.0, 1.0, 1.0]);
    let mut p = Vec::new();
    for i in 0..=8 {
        let y = 0.35 + 0.3 * i as f32 / 8.0;
        let ev = sim.step(&[held, pointer.with_index_tip_at(Vec2::new(0.65, y))]);
        p.extend(plucks(&ev));
    }
    assert_eq!(p.len(), 1, "{p:?}");
    let s = sim.inst.strings().strings[0];
    assert_eq!(p[0].note, sim.inst.config.pitch.note_for_length(0.5));
    assert_eq!(p[0].note, s.note);
}

#[test]
fn pulling_an_end_out_of_the_image_removes_the_string() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.5), Vec2::new(1.2, 0.5));
    let events = drag(
        &mut sim,
        Vec2::new(1.2, 0.5),
        Vec2::new(16.0 / 9.0 - 0.01, 0.5),
    );
    assert!(
        events.iter().any(|e| matches!(e, Event::StringRemoved(_))),
        "{events:?}"
    );
    assert!(sim.inst.strings().strings.is_empty());
    // Undo brings it back.
    let ev = sim.inst.undo_remove();
    assert!(matches!(ev[..], [Event::StringAdded(_)]));
    assert_eq!(sim.inst.strings().strings.len(), 1);
}

#[test]
fn pushing_the_ends_together_removes_the_string() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.6, 0.5), Vec2::new(1.0, 0.5));
    drag(&mut sim, Vec2::new(1.0, 0.5), Vec2::new(0.62, 0.5));
    assert!(sim.inst.strings().strings.is_empty());
}

#[test]
fn remove_newest_and_undo() {
    let mut sim = Sim::new();
    span(&mut sim, Vec2::new(0.4, 0.4), Vec2::new(1.2, 0.4));
    span(&mut sim, Vec2::new(0.4, 0.6), Vec2::new(1.0, 0.6));
    let newest = sim.inst.strings().strings[1];
    sim.inst.remove_newest();
    assert_eq!(sim.inst.strings().strings.len(), 1);
    sim.inst.undo_remove();
    assert!(sim.inst.strings().strings.contains(&newest));
    assert_eq!(sim.inst.removed_count(), 0);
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
