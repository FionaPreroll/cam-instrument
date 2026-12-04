use std::collections::{HashMap, HashSet, VecDeque};

use cam_core::{HandFrame, HandId, lm};
use cam_gesture::{Gesture, HandState};
use glam::Vec2;
use serde::{Deserialize, Serialize};

use crate::geometry::{project_t, segment_distance, segment_intersection, signed_distance};
use crate::pitch::{Note, PitchConfig};
use crate::strings::{StringId, StringSet, VString};

/// Pluck detection settings. Distances in hand sizes,
/// speeds in hand sizes per second.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluckConfig {
    /// Landmark indices of the fingers allowed to pluck.
    pub fingers: Vec<usize>,
    /// Capture band around the string: inside it the string is visibly
    /// deflected, and only after leaving it can the same finger pluck again.
    pub band: f32,
    /// Refractory time per finger and string in seconds.
    pub refractory: f32,
    /// Speed that maps to the softest pluck.
    pub v_min: f32,
    /// Speed that maps to the hardest pluck.
    pub v_max: f32,
    /// Velocity curve: velocity = v_norm^gamma.
    pub gamma: f32,
    /// No plucking this close (0..0.5) to the ends.
    pub end_margin: f32,
}

impl Default for PluckConfig {
    fn default() -> Self {
        PluckConfig {
            fingers: vec![lm::INDEX_TIP, lm::MIDDLE_TIP],
            band: 0.3,
            refractory: 0.08,
            v_min: 1.0,
            v_max: 16.0,
            gamma: 0.8,
            end_margin: 0.03,
        }
    }
}

impl PluckConfig {
    /// Maps a speed (hand sizes/s) to 0..1.
    pub fn velocity(&self, speed: f32) -> f32 {
        let span = (self.v_max - self.v_min).max(1e-3);
        let n = ((speed - self.v_min) / span).clamp(0.0, 1.0);
        0.04 + 0.96 * n.powf(self.gamma)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstrumentConfig {
    pub pitch: PitchConfig,
    pub pluck: PluckConfig,
    /// Shortest allowed string (image height = 1).
    pub min_length: f32,
    /// Both pinch points must start closer than this many hand sizes
    /// for a string to be stretched.
    pub start_distance: f32,
    pub max_strings: usize,
    /// How long (s) a fist must rest on a string to delete it.
    pub delete_hold: f32,
    /// Grab radius (hand sizes) for grabbing a string end point.
    pub grab_radius: f32,
    /// Stretching is cancelled after this many seconds without a hand.
    pub lost_timeout: f32,
    /// A resting open hand on a string damps it.
    pub damping: bool,
}

impl Default for InstrumentConfig {
    fn default() -> Self {
        InstrumentConfig {
            pitch: PitchConfig::default(),
            pluck: PluckConfig::default(),
            min_length: 0.08,
            start_distance: 1.6,
            max_strings: 24,
            delete_hold: 0.8,
            grab_radius: 0.6,
            lost_timeout: 0.3,
            damping: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PluckEvent {
    pub string: StringId,
    pub note: Note,
    /// Position along the string, 0..1.
    pub t: f32,
    /// Pluck strength 0..1 (calibrated).
    pub velocity: f32,
    /// Raw speed perpendicular to the string in hand sizes/s.
    pub speed: f32,
    /// ±1, direction of the crossing.
    pub direction: f32,
    /// Contact point in aspect space.
    pub pos: Vec2,
    pub hand: HandId,
    pub ts: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    StringAdded(VString),
    StringChanged(VString),
    StringRemoved(StringId),
    Pluck(PluckEvent),
    Damp(StringId),
}

/// String currently being stretched.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SpanPreview {
    pub a: Vec2,
    pub b: Vec2,
    pub note: Note,
    /// Long enough for a string.
    pub valid: bool,
}

/// A finger pushing against a string (for display).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Deflection {
    pub string: StringId,
    pub t: f32,
    /// Signed distance of the finger to the string (aspect space).
    pub offset: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum End {
    A,
    B,
}

#[derive(Debug, Clone, Copy)]
struct Drag {
    string: StringId,
    end: End,
}

#[derive(Debug, Clone)]
struct Span {
    h1: HandId,
    h2: HandId,
    history: VecDeque<(Vec2, Vec2)>,
    last_seen: f64,
}

#[derive(Debug, Clone, Copy)]
struct Finger {
    pos: Vec2,
    vel: Vec2,
    ts: f64,
}

#[derive(Debug, Clone, Copy)]
struct Arm {
    armed: bool,
    last_pluck: f64,
}

/// The instrument state.
#[derive(Debug, Default)]
pub struct Instrument {
    pub config: InstrumentConfig,
    strings: StringSet,
    span: Option<Span>,
    drags: HashMap<HandId, Drag>,
    fingers: HashMap<(HandId, usize), Finger>,
    arms: HashMap<(HandId, usize, StringId), Arm>,
    delete: HashMap<HandId, (StringId, f64)>,
    damped: HashSet<(HandId, StringId)>,
    palms: HashMap<HandId, (Vec2, f64)>,
    suppress_until: HashMap<HandId, f64>,
    /// Last pluck per (hand, string), so that two fingers of the same hand
    /// do not pluck twice.
    hand_plucks: HashMap<(HandId, StringId), f64>,
    deflections: Vec<Deflection>,
    last_ts: f64,
}

impl Instrument {
    pub fn new(config: InstrumentConfig) -> Self {
        Instrument {
            config,
            ..Default::default()
        }
    }

    pub fn strings(&self) -> &StringSet {
        &self.strings
    }

    /// Replaces all strings (e.g. after loading). Returns the matching events.
    pub fn set_strings(&mut self, set: StringSet) -> Vec<Event> {
        let mut ev = self.clear();
        self.strings = set;
        for s in &mut self.strings.strings {
            s.retune(&self.config.pitch);
            ev.push(Event::StringAdded(*s));
        }
        ev
    }

    pub fn clear(&mut self) -> Vec<Event> {
        let ev = self
            .strings
            .strings
            .iter()
            .map(|s| Event::StringRemoved(s.id))
            .collect();
        self.strings.strings.clear();
        self.drags.clear();
        self.arms.clear();
        self.delete.clear();
        self.damped.clear();
        ev
    }

    /// Apply new pitch settings to all strings.
    pub fn set_pitch(&mut self, pitch: PitchConfig) -> Vec<Event> {
        self.config.pitch = pitch;
        self.strings
            .strings
            .iter_mut()
            .map(|s| {
                s.retune(&pitch);
                Event::StringChanged(*s)
            })
            .collect()
    }

    pub fn preview(&self) -> Option<SpanPreview> {
        let span = self.span.as_ref()?;
        let (a, b) = *span.history.back()?;
        let len = a.distance(b);
        Some(SpanPreview {
            a,
            b,
            note: self.config.pitch.note_for_length(len),
            valid: len >= self.config.min_length,
        })
    }

    pub fn deflections(&self) -> &[Deflection] {
        &self.deflections
    }

    /// Strings that are currently grabbed and moved.
    pub fn dragged(&self) -> Vec<StringId> {
        self.drags.values().map(|d| d.string).collect()
    }

    /// Deletion progress (0..1) per string.
    pub fn delete_progress(&self) -> Vec<(StringId, f32)> {
        self.delete
            .values()
            .map(|(s, start)| {
                (
                    *s,
                    ((self.last_ts - start) as f32 / self.config.delete_hold).clamp(0.0, 1.0),
                )
            })
            .collect()
    }

    /// Processes a frame. `states` comes from gesture recognition for
    /// the same frame.
    pub fn update(&mut self, frame: &HandFrame, states: &[HandState]) -> Vec<Event> {
        let now = frame.ts;
        self.last_ts = now;
        let mut events = Vec::new();
        let state = |id: HandId| states.iter().find(|s| s.id == id);

        self.update_drags(frame, states, &mut events);
        self.update_span(frame, states, now, &mut events);
        self.start_drags(states);
        self.update_delete(states, now, &mut events);
        if self.config.damping {
            self.update_damping(states, now, &mut events);
        }

        // Plucking.
        self.deflections.clear();
        let busy: HashSet<HandId> = self
            .drags
            .keys()
            .copied()
            .chain(self.span.iter().flat_map(|s| [s.h1, s.h2]))
            .collect();
        let cfg = self.config.pluck.clone();
        let mut seen = HashSet::new();
        for hand in &frame.hands {
            let Some(st) = state(hand.id) else { continue };
            let blocked = st.pinching
                || busy.contains(&hand.id)
                || self.suppress_until.get(&hand.id).is_some_and(|t| now < *t);
            let size = st.size;
            for &f in &cfg.fingers {
                let key = (hand.id, f);
                seen.insert(key);
                let pos = hand.p(f);
                // Curled fingers (e.g. in the pointing gesture) do not pluck.
                let finger_idx = (f / 4).saturating_sub(1).min(4);
                let blocked = blocked || (f % 4 == 0 && f > 0 && !st.extended[finger_idx]);
                let prev = self.fingers.get(&key).copied();
                let mut vel = Vec2::ZERO;
                if let Some(prev) = prev {
                    let dt = (now - prev.ts) as f32;
                    if dt > 0.0 && dt <= 0.15 {
                        let inst = (pos - prev.pos) / dt;
                        vel = inst * 0.7 + prev.vel * 0.3;
                        if !blocked {
                            self.check_crossings(
                                hand.id,
                                f,
                                prev.pos,
                                pos,
                                vel,
                                size,
                                now,
                                &mut events,
                            );
                        }
                    }
                }
                if !blocked {
                    self.collect_deflections(pos, size);
                }
                self.fingers.insert(key, Finger { pos, vel, ts: now });
            }
        }
        self.fingers.retain(|k, _| seen.contains(k));
        self.arms.retain(|(h, f, _), _| seen.contains(&(*h, *f)));
        self.suppress_until.retain(|_, t| now < *t + 1.0);
        self.hand_plucks.retain(|_, t| now - *t < 1.0);
        events
    }

    #[allow(clippy::too_many_arguments)]
    fn check_crossings(
        &mut self,
        hand: HandId,
        finger: usize,
        p0: Vec2,
        p1: Vec2,
        vel: Vec2,
        size: f32,
        now: f64,
        events: &mut Vec<Event>,
    ) {
        let cfg = &self.config.pluck;
        for s in &self.strings.strings {
            if self.drags.values().any(|d| d.string == s.id) {
                continue;
            }
            let arm = self.arms.entry((hand, finger, s.id)).or_insert(Arm {
                armed: true,
                last_pluck: f64::MIN,
            });
            let d0 = signed_distance(p0, s.a, s.b);
            let d1 = signed_distance(p1, s.a, s.b);
            if !arm.armed && d1.abs() > cfg.band * size {
                arm.armed = true;
            }
            if d0.signum() == d1.signum() && d1 != 0.0 {
                continue;
            }
            let Some((_, t)) = segment_intersection(p0, p1, s.a, s.b) else {
                continue;
            };
            if t < cfg.end_margin || t > 1.0 - cfg.end_margin {
                continue;
            }
            if !arm.armed || now - arm.last_pluck < cfg.refractory as f64 {
                continue;
            }
            arm.armed = false;
            arm.last_pluck = now;
            let last_hand = self.hand_plucks.entry((hand, s.id)).or_insert(f64::MIN);
            if now - *last_hand < (cfg.refractory as f64).max(0.12) {
                continue;
            }
            *last_hand = now;
            let speed = vel.dot(s.normal()).abs() / size.max(1e-4);
            events.push(Event::Pluck(PluckEvent {
                string: s.id,
                note: s.note,
                t,
                velocity: cfg.velocity(speed),
                speed,
                direction: (d1 - d0).signum(),
                pos: s.point(t),
                hand,
                ts: now,
            }));
        }
    }

    fn collect_deflections(&mut self, pos: Vec2, size: f32) {
        let band = self.config.pluck.band * size;
        let margin = self.config.pluck.end_margin;
        for s in &self.strings.strings {
            let t = project_t(pos, s.a, s.b);
            if t < margin || t > 1.0 - margin {
                continue;
            }
            let d = signed_distance(pos, s.a, s.b);
            if d.abs() < band {
                self.deflections.push(Deflection {
                    string: s.id,
                    t,
                    offset: d,
                });
            }
        }
    }

    fn update_drags(&mut self, frame: &HandFrame, states: &[HandState], events: &mut Vec<Event>) {
        let pitch = self.config.pitch;
        let min_len = self.config.min_length;
        let mut ended = Vec::new();
        for (hand, drag) in &self.drags {
            let st = states.iter().find(|s| s.id == *hand);
            match st {
                Some(st) if st.pinching && frame.hand(*hand).is_some() => {
                    if let Some(s) = self.strings.get_mut(drag.string) {
                        match drag.end {
                            End::A => s.a = st.pinch_point,
                            End::B => s.b = st.pinch_point,
                        }
                        s.retune(&pitch);
                    }
                }
                _ => ended.push(*hand),
            }
        }
        for hand in ended {
            let Some(drag) = self.drags.remove(&hand) else {
                continue;
            };
            self.suppress_until.insert(hand, frame.ts + 0.25);
            if let Some(s) = self.strings.get(drag.string).copied() {
                if s.length() < min_len {
                    self.strings.remove(s.id);
                    events.push(Event::StringRemoved(s.id));
                } else {
                    events.push(Event::StringChanged(s));
                }
            }
        }
    }

    fn start_drags(&mut self, states: &[HandState]) {
        for st in states {
            if !st.pinch_started || self.drags.contains_key(&st.id) {
                continue;
            }
            if self
                .span
                .as_ref()
                .is_some_and(|s| s.h1 == st.id || s.h2 == st.id)
            {
                continue;
            }
            let radius = self.config.grab_radius * st.size;
            let mut best: Option<(f32, Drag)> = None;
            for s in &self.strings.strings {
                if self.drags.values().any(|d| d.string == s.id) {
                    continue;
                }
                for (end, p) in [(End::A, s.a), (End::B, s.b)] {
                    let d = p.distance(st.pinch_point);
                    if d < radius && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, Drag { string: s.id, end }));
                    }
                }
            }
            if let Some((_, drag)) = best {
                self.drags.insert(st.id, drag);
            }
        }
    }

    fn update_span(
        &mut self,
        frame: &HandFrame,
        states: &[HandState],
        now: f64,
        events: &mut Vec<Event>,
    ) {
        let st = |id: HandId| states.iter().find(|s| s.id == id);
        if let Some(span) = &mut self.span {
            let s1 = st(span.h1).filter(|_| frame.hand(span.h1).is_some());
            let s2 = st(span.h2).filter(|_| frame.hand(span.h2).is_some());
            match (s1, s2) {
                (Some(a), Some(b)) if a.pinching && b.pinching => {
                    span.history.push_back((a.pinch_point, b.pinch_point));
                    if span.history.len() > 8 {
                        span.history.pop_front();
                    }
                    span.last_seen = now;
                }
                (Some(a), Some(b)) => {
                    // At least one hand released: fix the string in place.
                    // The last frames before releasing are often shaky,
                    // so use a slightly older state.
                    let n = span.history.len();
                    let (pa, pb) = span.history[n.saturating_sub(3)];
                    let _ = (a, b);
                    let (h1, h2) = (span.h1, span.h2);
                    self.span = None;
                    self.suppress_until.insert(h1, now + 0.3);
                    self.suppress_until.insert(h2, now + 0.3);
                    let len = pa.distance(pb);
                    if len >= self.config.min_length
                        && self.strings.strings.len() < self.config.max_strings
                    {
                        let note = self.config.pitch.note_for_length(len);
                        let s = self.strings.add(pa, pb, note);
                        events.push(Event::StringAdded(s));
                    }
                }
                _ => {
                    if now - span.last_seen > self.config.lost_timeout as f64 {
                        self.span = None;
                    }
                }
            }
            return;
        }

        // Two pinching hands close together start a new string.
        let free: Vec<&HandState> = states
            .iter()
            .filter(|s| s.pinching && !self.drags.contains_key(&s.id))
            .collect();
        let mut best: Option<(f32, HandId, HandId, Vec2, Vec2)> = None;
        for (i, a) in free.iter().enumerate() {
            for b in &free[i + 1..] {
                let d = a.pinch_point.distance(b.pinch_point);
                let limit = self.config.start_distance * 0.5 * (a.size + b.size);
                if d < limit && best.is_none_or(|(bd, ..)| d < bd) {
                    best = Some((d, a.id, b.id, a.pinch_point, b.pinch_point));
                }
            }
        }
        if let Some((_, h1, h2, p1, p2)) = best {
            let mut history = VecDeque::new();
            history.push_back((p1, p2));
            self.span = Some(Span {
                h1,
                h2,
                history,
                last_seen: now,
            });
        }
    }

    fn update_delete(&mut self, states: &[HandState], now: f64, events: &mut Vec<Event>) {
        let mut keep = HashSet::new();
        for st in states {
            if st.gesture != Gesture::Fist {
                continue;
            }
            let target = self
                .strings
                .strings
                .iter()
                .map(|s| (s.id, segment_distance(st.palm_center, s.a, s.b)))
                .filter(|(_, d)| *d < 0.8 * st.size)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(id, _)| id);
            let Some(target) = target else { continue };
            keep.insert(st.id);
            let entry = self.delete.entry(st.id).or_insert((target, now));
            if entry.0 != target {
                *entry = (target, now);
            }
            if (now - entry.1) as f32 >= self.config.delete_hold {
                self.delete.remove(&st.id);
                keep.remove(&st.id);
                if self.strings.remove(target).is_some() {
                    events.push(Event::StringRemoved(target));
                }
            }
        }
        self.delete.retain(|h, _| keep.contains(h));
    }

    fn update_damping(&mut self, states: &[HandState], now: f64, events: &mut Vec<Event>) {
        let mut touching = HashSet::new();
        for st in states {
            let prev = self.palms.insert(st.id, (st.palm_center, now));
            if st.gesture != Gesture::OpenPalm {
                continue;
            }
            let speed = prev
                .map(|(p, t)| {
                    let dt = (now - t) as f32;
                    if dt > 0.0 {
                        p.distance(st.palm_center) / dt / st.size
                    } else {
                        0.0
                    }
                })
                .unwrap_or(f32::MAX);
            if speed > 2.0 {
                continue;
            }
            for s in &self.strings.strings {
                if segment_distance(st.palm_center, s.a, s.b) < 0.5 * st.size {
                    touching.insert((st.id, s.id));
                    if self.damped.insert((st.id, s.id)) {
                        events.push(Event::Damp(s.id));
                    }
                }
            }
        }
        self.damped.retain(|k| touching.contains(k));
        self.palms
            .retain(|id, _| states.iter().any(|s| s.id == *id));
    }
}
