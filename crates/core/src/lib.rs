//! Shared data types for all cam-instrument crates.
//!
//! Coordinate system ("aspect space"): y runs from 0 (top) to 1 (bottom),
//! x from 0 (left) to `aspect` (right), where `aspect = width / height` of
//! the camera frame. Distances in x and y are therefore scaled equally and
//! geometry (distances, angles) stays isotropic. Coordinates are already
//! mirrored (selfie view) once they leave the vision stage.

pub mod hand;
pub mod recording;
pub mod time;

pub use glam::{Vec2, Vec3};
pub use hand::*;
pub mod frame;
pub use frame::CameraFrame;
pub mod synth;
