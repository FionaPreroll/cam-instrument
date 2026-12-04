//! Demo-Modus: synthetische Hände spielen ein kurzes Stück, ganz ohne Kamera.
//! Gut zum Ausprobieren von Klang, MIDI und Optik.

use cam_core::synth::SynthHand;
use cam_core::{HandFrame, Handedness};
use glam::Vec2;

pub const ASPECT: f32 = 16.0 / 9.0;
pub const LOOP: f32 = 22.0;

#[derive(Clone, Copy)]
enum Anchor {
    Pinch(Vec2),
    Index(Vec2),
    Palm(Vec2),
}

#[derive(Clone, Copy)]
struct Key {
    t: f32,
    anchor: Anchor,
    pinch: f32,
    curl: [f32; 5],
    visible: bool,
}

const OPEN: [f32; 5] = [0.0; 5];
const POINT: [f32; 5] = [1.0, 0.0, 1.0, 1.0, 1.0];
const FIST: [f32; 5] = [1.0; 5];

fn key(t: f32, anchor: Anchor, pinch: f32, curl: [f32; 5]) -> Key {
    Key {
        t,
        anchor,
        pinch,
        curl,
        visible: true,
    }
}

fn hidden(t: f32, anchor: Anchor) -> Key {
    Key {
        t,
        anchor,
        pinch: 0.0,
        curl: OPEN,
        visible: false,
    }
}

/// Handgelenk, damit der Ankerpunkt an der gewünschten Stelle liegt.
fn wrist_for(base: SynthHand, k: &Key) -> SynthHand {
    let h = SynthHand {
        pinch: k.pinch,
        curl: k.curl,
        ..base
    };
    match k.anchor {
        Anchor::Pinch(p) => {
            let cur = h.build().pinch_mid();
            SynthHand {
                wrist: h.wrist + (p - cur),
                ..h
            }
        }
        Anchor::Index(p) => h.with_index_tip_at(p),
        Anchor::Palm(p) => {
            let cur = h.build().palm_center();
            SynthHand {
                wrist: h.wrist + (p - cur),
                ..h
            }
        }
    }
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn sample(base: SynthHand, keys: &[Key], t: f32) -> Option<SynthHand> {
    let i = keys.iter().rposition(|k| k.t <= t)?;
    let a = &keys[i];
    let Some(b) = keys.get(i + 1) else {
        return a.visible.then(|| wrist_for(base, a));
    };
    if !a.visible && !b.visible {
        return None;
    }
    let x = smooth((t - a.t) / (b.t - a.t).max(1e-4));
    let ha = wrist_for(base, a);
    let hb = wrist_for(base, b);
    if !a.visible {
        return (x > 0.0).then_some(hb).map(|h| SynthHand {
            wrist: hb.wrist + Vec2::new(0.0, 0.6 * (1.0 - x)),
            ..h
        });
    }
    if !b.visible {
        return (x < 1.0).then_some(SynthHand {
            wrist: ha.wrist + Vec2::new(0.0, 0.6 * x),
            ..ha
        });
    }
    // Pinch und Beugung linear, Position mit weicher Kurve.
    let lin = ((t - a.t) / (b.t - a.t).max(1e-4)).clamp(0.0, 1.0);
    Some(SynthHand {
        wrist: ha.wrist.lerp(hb.wrist, x),
        pinch: a.pinch + (b.pinch - a.pinch) * lin,
        curl: std::array::from_fn(|f| a.curl[f] + (b.curl[f] - a.curl[f]) * lin),
        ..base
    })
}

fn span_keys(start: f32, y: f32, x0: f32, x1: f32, left: bool) -> Vec<Key> {
    let mid = (x0 + x1) * 0.5;
    let near = if left { mid - 0.035 } else { mid + 0.035 };
    let far = if left { x0 } else { x1 };
    let p = |x: f32| Anchor::Pinch(Vec2::new(x, y));
    vec![
        key(start, p(near), 0.0, OPEN),
        key(start + 0.35, p(near), 1.0, OPEN),
        key(start + 0.5, p(near), 1.0, OPEN),
        key(start + 1.3, p(far), 1.0, OPEN),
        key(start + 1.55, p(far), 1.0, OPEN),
        key(start + 1.8, p(far), 0.0, OPEN),
    ]
}

fn script() -> (Vec<Key>, Vec<Key>) {
    let mut left = vec![hidden(0.0, Anchor::Pinch(Vec2::new(0.8, 0.9)))];
    let mut right = vec![hidden(0.0, Anchor::Pinch(Vec2::new(1.0, 0.9)))];
    // Drei Saiten spannen.
    let strings = [(0.32, 0.35, 1.45), (0.48, 0.5, 1.3), (0.64, 0.65, 1.15)];
    for (i, (y, x0, x1)) in strings.iter().enumerate() {
        let s = 0.8 + i as f32 * 2.1;
        left.extend(span_keys(s, *y, *x0, *x1, true));
        right.extend(span_keys(s, *y, *x0, *x1, false));
    }
    // Linke Hand geht, rechte zupft.
    left.push(hidden(7.6, Anchor::Pinch(Vec2::new(0.35, 0.8))));
    let ix = |x: f32, y: f32| Anchor::Index(Vec2::new(x, y));
    let mut t = 7.4;
    right.push(key(t, ix(1.0, 0.2), 0.0, POINT));
    // Langsam durch alle Saiten (leise), schnell zurück (laut).
    t += 0.5;
    right.push(key(t, ix(0.95, 0.22), 0.0, POINT));
    t += 1.6;
    right.push(key(t, ix(0.92, 0.78), 0.0, POINT));
    t += 0.25;
    right.push(key(t, ix(0.92, 0.78), 0.0, POINT));
    t += 0.22;
    right.push(key(t, ix(0.9, 0.2), 0.0, POINT));
    // Einzelne Saiten anzupfen.
    for (i, (y, x0, x1)) in strings.iter().enumerate() {
        let x = x0 + (x1 - x0) * (0.25 + 0.2 * i as f32);
        t += 0.35;
        right.push(key(t, ix(x, y - 0.06), 0.0, POINT));
        t += 0.12;
        right.push(key(t, ix(x, y + 0.06), 0.0, POINT));
    }
    for (y, x0, x1) in strings.iter().rev() {
        let x = x0 + (x1 - x0) * 0.6;
        t += 0.3;
        right.push(key(t, ix(x, y + 0.06), 0.0, POINT));
        t += 0.09;
        right.push(key(t, ix(x, y - 0.06), 0.0, POINT));
    }
    // Strummen mit offener Hand.
    let pi = |x: f32, y: f32| Anchor::Index(Vec2::new(x, y));
    t += 0.4;
    right.push(key(t, pi(0.85, 0.22), 0.0, OPEN));
    for k in 0..4 {
        t += if k % 2 == 0 { 0.18 } else { 0.3 };
        let y = if k % 2 == 0 { 0.8 } else { 0.22 };
        right.push(key(t, pi(0.85 + 0.03 * k as f32, y), 0.0, OPEN));
        t += 0.25;
        right.push(key(t, pi(0.85 + 0.03 * k as f32, y), 0.0, OPEN));
    }
    // Faust auf die mittlere Saite: löschen.
    t += 0.4;
    right.push(key(t, Anchor::Palm(Vec2::new(0.95, 0.4)), 0.0, FIST));
    t += 0.4;
    right.push(key(t, Anchor::Palm(Vec2::new(0.95, 0.49)), 0.0, FIST));
    t += 1.3;
    right.push(key(t, Anchor::Palm(Vec2::new(0.95, 0.49)), 0.0, FIST));
    t += 0.5;
    right.push(key(t, Anchor::Palm(Vec2::new(1.1, 0.7)), 0.0, OPEN));
    right.push(hidden(t + 0.6, Anchor::Palm(Vec2::new(1.2, 0.9))));
    right.push(hidden(LOOP, Anchor::Palm(Vec2::new(1.2, 0.9))));
    left.push(hidden(LOOP, Anchor::Pinch(Vec2::new(0.35, 0.9))));
    (left, right)
}

pub struct Demo {
    left: Vec<Key>,
    right: Vec<Key>,
}

impl Default for Demo {
    fn default() -> Self {
        let (left, right) = script();
        Demo { left, right }
    }
}

impl Demo {
    /// Hände zum Zeitpunkt `t` (Sekunden, läuft in einer Schleife).
    /// Liefert außerdem, ob gerade eine neue Runde begonnen hat.
    pub fn frame(&self, t: f64) -> HandFrame {
        let lt = (t % LOOP as f64) as f32;
        let mut f = HandFrame::empty(t, ASPECT);
        let l = SynthHand::new(1, Handedness::Left, Vec2::new(0.6, 0.9), 0.13);
        let r = SynthHand::new(2, Handedness::Right, Vec2::new(1.2, 0.9), 0.13);
        if let Some(h) = sample(l, &self.left, lt) {
            f.hands.push(h.build());
        }
        if let Some(h) = sample(r, &self.right, lt) {
            f.hands.push(h.build());
        }
        f
    }

    pub fn loop_index(t: f64) -> u64 {
        (t / LOOP as f64) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cam_gesture::GestureRecognizer;
    use cam_instrument::{Event, Instrument, InstrumentConfig};

    #[test]
    fn demo_spans_plucks_and_deletes() {
        let demo = Demo::default();
        let mut rec = GestureRecognizer::default();
        let mut inst = Instrument::new(InstrumentConfig::default());
        let (mut added, mut plucks, mut removed) = (0, 0, 0);
        let mut t = 0.0;
        while t < LOOP as f64 {
            let f = demo.frame(t);
            let s = rec.update(&f);
            for e in inst.update(&f, &s) {
                match e {
                    Event::StringAdded(_) => added += 1,
                    Event::Pluck(_) => plucks += 1,
                    Event::StringRemoved(_) => removed += 1,
                    _ => {}
                }
            }
            t += 1.0 / 60.0;
        }
        assert_eq!(added, 3, "Saiten gespannt");
        assert!(plucks >= 15, "nur {plucks} Anschläge");
        assert_eq!(removed, 1, "Saite gelöscht");
    }
}
