//! Klangerzeugung im Stil einer Akustikgitarre.
//!
//! Jede Saite ist ein erweitertes Karplus-Strong-Modell (nach Jaffe und
//! Smith): eine Verzögerungsleitung mit Verlustfilter und Allpass zur
//! Feinstimmung, angeregt durch geformtes Rauschen. Die Anschlagsstärke
//! bestimmt Lautstärke **und** Helligkeit, die Zupfposition die Klangfarbe.
//! Dahinter liegen Korpus-Resonanzen und ein kleiner Hall.
//!
//! Der Audio-Thread allokiert nicht und sperrt nichts; Befehle kommen über
//! eine lock-freie Queue ([`Command`]).

mod dsp;
mod engine;
mod output;
mod reverb;
mod voice;

pub use engine::{Command, Engine, MAX_VOICES, Meters, Pluck};
pub use output::AudioOutput;
pub use voice::StringVoice;
