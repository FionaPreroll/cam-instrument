//! Sound synthesis in the style of an acoustic guitar.
//!
//! Each string is an extended Karplus-Strong model (after Jaffe and
//! Smith): a delay line with a loss filter and an allpass for fine
//! tuning, excited by a shaped pluck. The pluck strength sets loudness
//! **and** brightness, the pluck position sets the timbre.
//! Body resonances and a small reverb follow.
//!
//! The audio thread does not allocate or lock; commands arrive through
//! a lock-free queue ([`Command`]).

mod capture;
mod dsp;
mod engine;
mod output;
mod reverb;
mod voice;

pub use capture::{AudioRecording, CAPTURE_CHANNELS, WavWriter};
pub use engine::{Command, Engine, MAX_VOICES, Meters, Pluck};
pub use output::AudioOutput;
pub use voice::StringVoice;
