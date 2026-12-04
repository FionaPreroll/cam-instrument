//! Gemeinsame Datentypen für alle Crates von cam-instrument.
//!
//! Koordinatensystem ("Aspekt-Raum"): y läuft von 0 (oben) bis 1 (unten),
//! x von 0 (links) bis `aspect` (rechts), wobei `aspect = Breite / Höhe` des
//! Kamerabilds ist. Dadurch sind Abstände in x und y gleich skaliert und die
//! Geometrie (Abstände, Winkel) bleibt isotrop. Die Koordinaten sind bereits
//! gespiegelt (Selfie-Ansicht), sobald sie die Vision-Stufe verlassen haben.

pub mod hand;
pub mod recording;
pub mod time;

pub use glam::{Vec2, Vec3};
pub use hand::*;
pub mod frame;
pub use frame::CameraFrame;
pub mod synth;
