//! Kern des Instruments: Saiten aufspannen, Tonhöhe aus der Länge,
//! Zupf-Erkennung mit Anschlagsgeschwindigkeit.
//!
//! Alles hier ist reine Logik ohne Kamera, GPU oder Audio und deshalb
//! vollständig mit synthetischen oder aufgezeichneten Händen testbar.

pub mod geometry;
pub mod instrument;
pub mod pitch;
pub mod strings;

pub use instrument::{
    Deflection, Event, Instrument, InstrumentConfig, PluckConfig, PluckEvent, SpanPreview,
};
pub use pitch::{Note, PitchConfig, ScaleKind};
pub use strings::{StringId, StringSet, VString};
