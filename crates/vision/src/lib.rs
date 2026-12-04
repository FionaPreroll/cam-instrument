//! Handtracking mit den MediaPipe-Hands-Modellen (Palm Detection und Hand
//! Landmark), ausgeführt mit `tract` (reines Rust, keine nativen
//! Abhängigkeiten).
//!
//! Die Pipeline entspricht der von MediaPipe:
//! 1. Palm Detection auf dem ganzen (letterboxed) Bild, nur wenn weniger
//!    Hände getrackt werden als erlaubt.
//! 2. Aus jeder Handfläche wird ein gedrehtes Rechteck (ROI) berechnet und
//!    als 224×224-Ausschnitt an das Landmark-Modell gegeben.
//! 3. Im nächsten Bild kommt die ROI direkt aus den Landmarks, der Detektor
//!    wird übersprungen.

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
pub use roi::RotRect;
pub use tracker::{HandTracker, TrackerConfig};
