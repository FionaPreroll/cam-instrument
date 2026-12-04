//! MIDI output for cam-instrument.
//!
//! On macOS (CoreMIDI) and Linux (ALSA) the app creates a virtual
//! port "cam-instrument" that DAWs such as Bitwig see as an input.
//! Alternatively it connects to an existing port, e.g. the
//! IAC bus on macOS (for FL Studio, which does not always accept
//! virtual app ports).

mod player;

use anyhow::{Result, anyhow};
use midir::{MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};

pub use player::{MidiConfig, MidiPlayer, MidiSink, RecordingSink};

pub const CLIENT_NAME: &str = "cam-instrument";

/// Where MIDI is sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MidiTarget {
    /// No MIDI.
    Off,
    /// Own virtual port "cam-instrument" (macOS, Linux).
    #[default]
    Virtual,
    /// Existing port with this name (a substring is enough).
    Port(String),
}

/// Names of all available MIDI outputs.
pub fn list_ports() -> Vec<String> {
    let Ok(out) = MidiOutput::new(CLIENT_NAME) else {
        return Vec::new();
    };
    out.ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
        .collect()
}

/// An open MIDI connection.
pub struct MidiOut {
    conn: MidiOutputConnection,
    pub description: String,
}

impl MidiOut {
    pub fn open(target: &MidiTarget) -> Result<Option<MidiOut>> {
        let out = MidiOutput::new(CLIENT_NAME).map_err(|e| anyhow!("MIDI not available: {e}"))?;
        match target {
            MidiTarget::Off => Ok(None),
            MidiTarget::Virtual => {
                #[cfg(unix)]
                {
                    use midir::os::unix::VirtualOutput;
                    let conn = out
                        .create_virtual(CLIENT_NAME)
                        .map_err(|e| anyhow!("cannot create virtual MIDI port: {e}"))?;
                    Ok(Some(MidiOut {
                        conn,
                        description: format!("virtual port \"{CLIENT_NAME}\""),
                    }))
                }
                #[cfg(not(unix))]
                {
                    let _ = out;
                    Err(anyhow!(
                        "virtual MIDI ports are only available on macOS and Linux"
                    ))
                }
            }
            MidiTarget::Port(name) => {
                let needle = name.to_lowercase();
                let ports = out.ports();
                let port = ports
                    .iter()
                    .find(|p| {
                        out.port_name(p)
                            .map(|n| n.to_lowercase().contains(&needle))
                            .unwrap_or(false)
                    })
                    .ok_or_else(|| anyhow!("MIDI port \"{name}\" not found"))?
                    .clone();
                let full = out.port_name(&port).unwrap_or_else(|_| name.clone());
                let conn = out
                    .connect(&port, CLIENT_NAME)
                    .map_err(|e| anyhow!("connecting to \"{full}\" failed: {e}"))?;
                Ok(Some(MidiOut {
                    conn,
                    description: full,
                }))
            }
        }
    }
}

impl MidiSink for MidiOut {
    fn send(&mut self, msg: &[u8]) {
        if let Err(e) = self.conn.send(msg) {
            tracing::warn!("sending MIDI failed: {e}");
        }
    }
}
