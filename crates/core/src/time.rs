//! Timestamps as seconds since program start. Uniformly `f64` so that
//! recordings and playback are deterministic and do not depend on
//! `Instant`.

use std::sync::OnceLock;
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();

/// Seconds since the first call of this function in the process.
pub fn now() -> f64 {
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}
