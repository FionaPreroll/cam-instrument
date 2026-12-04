//! Hand tracking with the MediaPipe Hands models (palm detection and hand
//! landmarks), run with ONNX Runtime or `tract` (pure Rust, no native
//! dependencies).
//!
//! The pipeline matches MediaPipe's:
//! 1. Palm detection on the whole (letterboxed) image, only while fewer
//!    hands are tracked than allowed.
//! 2. Each palm yields a rotated rectangle (ROI), which is passed as a
//!    224×224 crop to the landmark model.
//! 3. In the next frame the ROI comes straight from the landmarks and the
//!    detector is skipped.

mod anchors;
mod backend;
mod filter;
mod landmark;
mod palm;
mod roi;
mod tracker;

pub use backend::{BackendKind, Model, ModelKind};
pub use filter::{HandSmoother, OneEuro, OneEuroParams};
pub use landmark::{LandmarkModel, LandmarkResult};
pub use palm::{PalmDetection, PalmDetector};
pub use roi::{Border, Levels, LightStats, RotRect};
pub use tracker::{HandTracker, LightInfo, TrackerConfig};
