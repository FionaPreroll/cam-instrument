//! MIDI-Ausgang für cam-instrument.
//!
//! Auf macOS (CoreMIDI) und Linux (ALSA) legt die App einen virtuellen
//! Port „cam-instrument“ an, den DAWs wie Bitwig als Eingang sehen.
//! Alternativ verbindet sie sich mit einem bestehenden Port, z. B. dem
//! IAC-Bus auf macOS (für FL Studio, das virtuelle App-Ports nicht immer
//! annimmt).

mod player;

use anyhow::{Result, anyhow};
use midir::{MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};

pub use player::{MidiConfig, MidiPlayer, MidiSink, RecordingSink};

pub const CLIENT_NAME: &str = "cam-instrument";

/// Wohin MIDI gesendet wird.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum MidiTarget {
    /// Kein MIDI.
    Off,
    /// Eigener virtueller Port „cam-instrument“ (macOS, Linux).
    #[default]
    Virtual,
    /// Bestehender Port mit diesem Namen (Teilstring genügt).
    Port(String),
}

/// Namen aller verfügbaren MIDI-Ausgänge.
pub fn list_ports() -> Vec<String> {
    let Ok(out) = MidiOutput::new(CLIENT_NAME) else {
        return Vec::new();
    };
    out.ports()
        .iter()
        .filter_map(|p| out.port_name(p).ok())
        .collect()
}

/// Eine offene MIDI-Verbindung.
pub struct MidiOut {
    conn: MidiOutputConnection,
    pub description: String,
}

impl MidiOut {
    pub fn open(target: &MidiTarget) -> Result<Option<MidiOut>> {
        let out = MidiOutput::new(CLIENT_NAME).map_err(|e| anyhow!("MIDI nicht verfügbar: {e}"))?;
        match target {
            MidiTarget::Off => Ok(None),
            MidiTarget::Virtual => {
                #[cfg(unix)]
                {
                    use midir::os::unix::VirtualOutput;
                    let conn = out
                        .create_virtual(CLIENT_NAME)
                        .map_err(|e| anyhow!("virtueller MIDI-Port nicht möglich: {e}"))?;
                    Ok(Some(MidiOut {
                        conn,
                        description: format!("virtueller Port „{CLIENT_NAME}“"),
                    }))
                }
                #[cfg(not(unix))]
                {
                    let _ = out;
                    Err(anyhow!(
                        "virtuelle MIDI-Ports gibt es nur auf macOS und Linux"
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
                    .ok_or_else(|| anyhow!("MIDI-Port „{name}“ nicht gefunden"))?
                    .clone();
                let full = out.port_name(&port).unwrap_or_else(|_| name.clone());
                let conn = out
                    .connect(&port, CLIENT_NAME)
                    .map_err(|e| anyhow!("Verbindung zu „{full}“ fehlgeschlagen: {e}"))?;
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
            tracing::warn!("MIDI senden fehlgeschlagen: {e}");
        }
    }
}
