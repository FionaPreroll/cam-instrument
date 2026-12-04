//! Core of the instrument: stretching strings, pitch from length,
//! pluck detection with pluck speed.
//!
//! Everything here is pure logic without camera, GPU or audio and therefore
//! fully testable with synthetic or recorded hands.

pub mod geometry;
pub mod instrument;
pub mod pitch;
pub mod strings;

pub use instrument::{
    Deflection, Event, Instrument, InstrumentConfig, PluckConfig, PluckEvent, SpanPreview,
};
pub use pitch::{Note, PitchConfig, ScaleKind};
pub use strings::{StringId, StringSet, VString};
