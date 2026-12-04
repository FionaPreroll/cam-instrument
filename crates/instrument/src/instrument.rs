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
    /// A pinch must stay on a string end this long (s) before it grabs
    /// it. Together with the other grab conditions this keeps fixed ends
    /// from moving by accident, e.g. while strumming.
    pub grab_hold: f32,
    /// A hand moving faster than this (hand sizes/s) cannot grab an end.
    pub grab_max_speed: f32,
    /// No grabbing for this long (s) after the hand plucked a string.
    pub grab_after_pluck: f32,
    /// Fix all string ends: no grabbing and moving at all.
    pub lock_strings: bool,
    /// Releasing a dragged end this close (image heights) to the image
    /// border, or losing the hand there, removes the string.
    pub edge_remove_margin: f32,
    /// How many removed strings can be restored.
    pub undo_depth: usize,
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
            grab_radius: 0.45,
            grab_hold: 0.2,
            grab_max_speed: 2.5,
            grab_after_pluck: 0.6,
            lock_strings: false,
            edge_remove_margin: 0.04,
            undo_depth: 16,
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
    /// Last position of the dragged end.
    pos: Vec2,
}

/// A pinch on a string end that has not been held long enough yet.
#[derive(Debug, Clone, Copy)]
struct PendingGrab {
    drag: Drag,
    since: f64,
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
    pending: HashMap<HandId, PendingGrab>,
    /// Hands whose current pinch may not grab anything (it started away
    /// from an end, too fast, or right after plucking).
    spent: HashSet<HandId>,
    last_hand_pluck: HashMap<HandId, f64>,
    removed: Vec<VString>,
    aspect: f32,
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
        let undo = std::mem::take(&mut self.removed);
        let mut ev = self.clear();
        self.removed = undo;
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
        self.removed.extend(self.strings.strings.iter().copied());
        self.trim_undo();
        self.strings.strings.clear();
        self.drags.clear();
        self.pending.clear();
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

    /// Deletion progress (0..1) per string. Dragged strings that would be
    /// removed on release (pushed together or pulled to the image border)
    /// show 1.
    pub fn delete_progress(&self) -> Vec<(StringId, f32)> {
        self.delete
            .values()
            .map(|(s, start)| {
                (
                    *s,
                    ((self.last_ts - start) as f32 / self.config.delete_hold).clamp(0.0, 1.0),
                )
            })
            .chain(
                self.drags
                    .values()
                    .filter(|d| self.drag_removes(d))
                    .map(|d| (d.string, 1.0)),
            )
            .collect()
    }

    /// Removes a string. It can be restored with [`Self::undo_remove`].
    pub fn remove(&mut self, id: StringId) -> Vec<Event> {
        let mut ev = Vec::new();
        self.remove_into(id, &mut ev);
        ev
    }

    /// Removes the most recently added string.
    pub fn remove_newest(&mut self) -> Vec<Event> {
        match self.strings.strings.iter().map(|s| s.id).max() {
            Some(id) => self.remove(id),
            None => Vec::new(),
        }
    }

    /// Restores the most recently removed string.
    pub fn undo_remove(&mut self) -> Vec<Event> {
        let Some(mut s) = self.removed.pop() else {
            return Vec::new();
        };
        if self.strings.get(s.id).is_some() {
            s.id = self.strings.next_id.max(s.id + 1);
        }
        s.retune(&self.config.pitch);
        self.strings.next_id = self.strings.next_id.max(s.id + 1);
        self.strings.strings.push(s);
        vec![Event::StringAdded(s)]
    }

    /// Number of removed strings that can be restored.
    pub fn removed_count(&self) -> usize {
        self.removed.len()
    }

    fn remove_into(&mut self, id: StringId, events: &mut Vec<Event>) {
        if let Some(s) = self.strings.remove(id) {
            self.drags.retain(|_, d| d.string != id);
            self.pending.retain(|_, p| p.drag.string != id);
            self.delete.retain(|_, (s, _)| *s != id);
            self.removed.push(s);
            self.trim_undo();
            events.push(Event::StringRemoved(id));
        }
    }

    fn trim_undo(&mut self) {
        let max = self.config.undo_depth;
        if self.removed.len() > max {
            let n = self.removed.len() - max;
            self.removed.drain(..n);
        }
    }

    /// Grabs that are still being confirmed: (string, end point, progress 0..1).
    pub fn grab_progress(&self) -> Vec<(StringId, Vec2, f32)> {
        let hold = self.config.grab_hold.max(1e-3);
        self.pending
            .values()
            .map(|p| {
                (
                    p.drag.string,
                    p.drag.pos,
                    ((self.last_ts - p.since) as f32 / hold).clamp(0.0, 1.0),
                )
            })
            .collect()
    }

    /// Is `p` so close to the image border that a string end released
    /// there is removed?
    fn at_edge(&self, p: Vec2) -> bool {
        let m = self.config.edge_remove_margin;
        let w = if self.aspect > 0.0 {
            self.aspect
        } else {
            f32::MAX
        };
        m > 0.0 && (p.x < m || p.y < m || p.x > w - m || p.y > 1.0 - m)
    }

    /// Would the dragged string be removed if it were released now?
    fn drag_removes(&self, d: &Drag) -> bool {
        self.strings
            .get(d.string)
            .is_some_and(|s| s.length() < self.config.min_length || self.at_edge(d.pos))
    }

    /// Processes a frame. `states` comes from gesture recognition for
    /// the same frame.
    pub fn update(&mut self, frame: &HandFrame, states: &[HandState]) -> Vec<Event> {
        let now = frame.ts;
        self.last_ts = now;
        if frame.aspect > 0.0 {
            self.aspect = frame.aspect;
        }
        let mut events = Vec::new();
        let state = |id: HandId| states.iter().find(|s| s.id == id);

        self.update_drags(frame, states, &mut events);
        self.update_span(frame, states, now, &mut events);
        self.update_grabs(states, now);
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
        // Strings that are being moved stay playable with their current note.
        for s in &self.strings.strings {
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
            self.last_hand_pluck.insert(hand, now);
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
        let mut ended = Vec::new();
        for (hand, drag) in self.drags.iter_mut() {
            let st = states.iter().find(|s| s.id == *hand);
            match st {
                Some(st) if st.pinching && frame.hand(*hand).is_some() => {
                    drag.pos = st.pinch_point;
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
            let Some(drag) = self.drags.get(&hand).copied() else {
                continue;
            };
            let remove = self.drag_removes(&drag);
            self.drags.remove(&hand);
            self.suppress_until.insert(hand, frame.ts + 0.25);
            if remove {
                self.remove_into(drag.string, events);
            } else if let Some(s) = self.strings.get(drag.string).copied() {
                events.push(Event::StringChanged(s));
            }
        }
    }

    /// Grabbing a string end needs a deliberate pinch: it has to start on
    /// the end (not slide onto it), the hand has to be calm, must not have
    /// plucked just before, and the pinch has to be held for a moment.
    fn update_grabs(&mut self, states: &[HandState], now: f64) {
        let cfg = self.config.clone();
        for st in states {
            let id = st.id;
            let in_span = self.span.as_ref().is_some_and(|s| s.h1 == id || s.h2 == id);
            if self.drags.contains_key(&id) || in_span {
                self.pending.remove(&id);
                continue;
            }
            if !st.pinching {
                self.pending.remove(&id);
                self.spent.remove(&id);
                continue;
            }
            if cfg.lock_strings || self.spent.contains(&id) {
                self.pending.remove(&id);
                continue;
            }
            let radius = cfg.grab_radius * st.size;
            if let Some(p) = self.pending.get(&id).copied() {
                let end = self.strings.get(p.drag.string).map(|s| match p.drag.end {
                    End::A => s.a,
                    End::B => s.b,
                });
                let ok = end.is_some_and(|e| e.distance(st.pinch_point) < radius * 1.3)
                    && st.speed <= cfg.grab_max_speed * 1.5;
                if !ok {
                    self.pending.remove(&id);
                    self.spent.insert(id);
                } else if (now - p.since) as f32 >= cfg.grab_hold {
                    self.pending.remove(&id);
                    if !self.drags.values().any(|d| d.string == p.drag.string) {
                        self.drags.insert(id, p.drag);
                    }
                }
                continue;
            }
            // Only a pinch that just started can begin a grab.
            let fresh = st.pinch_started || st.pinch_age < 0.1;
            let plucked = self
                .last_hand_pluck
                .get(&id)
                .is_some_and(|t| (now - t) < cfg.grab_after_pluck as f64);
            if !fresh || plucked || st.speed > cfg.grab_max_speed {
                self.spent.insert(id);
                continue;
            }
            let mut best: Option<(f32, Drag)> = None;
            for s in &self.strings.strings {
                if self.drags.values().any(|d| d.string == s.id) {
                    continue;
                }
                for (end, p) in [(End::A, s.a), (End::B, s.b)] {
                    let d = p.distance(st.pinch_point);
                    if d < radius && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((
                            d,
                            Drag {
                                string: s.id,
                                end,
                                pos: p,
                            },
                        ));
                    }
                }
            }
            match best {
                Some((_, drag)) if cfg.grab_hold <= 0.0 => {
                    self.drags.insert(id, drag);
                }
                Some((_, drag)) => {
                    self.pending.insert(id, PendingGrab { drag, since: now });
                }
                None => {
                    self.spent.insert(id);
                }
            }
        }
        self.pending
            .retain(|id, _| states.iter().any(|s| s.id == *id));
        self.spent.retain(|id| states.iter().any(|s| s.id == *id));
        self.last_hand_pluck
            .retain(|_, t| now - *t < cfg.grab_after_pluck as f64 + 1.0);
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
                self.remove_into(target, events);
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
