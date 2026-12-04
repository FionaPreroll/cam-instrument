//! Zeitstempel als Sekunden seit Programmstart. Einheitlich als `f64`, damit
//! Aufnahmen und Wiedergaben deterministisch sind und nicht an `Instant`
//! hängen.

use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

/// Sekunden seit dem ersten Aufruf dieser Funktion im Prozess.
pub fn now() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
