//! Aufnahme und Wiedergabe von Landmark-Streams als JSON-Lines.
//!
//! Jede Zeile ist ein [`HandFrame`]. Aufnahmen machen Gesten- und
//! Zupf-Erkennung reproduzierbar testbar, ganz ohne Kamera.

use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::Path;

use anyhow::{Context, Result};

use crate::HandFrame;

pub struct Recorder {
    out: BufWriter<File>,
}

impl Recorder {
    pub fn create(path: &Path) -> Result<Self> {
        let f = File::create(path)
            .with_context(|| format!("Aufnahme {} kann nicht angelegt werden", path.display()))?;
        Ok(Recorder {
            out: BufWriter::new(f),
        })
    }

    pub fn write(&mut self, frame: &HandFrame) -> Result<()> {
        serde_json::to_writer(&mut self.out, frame)?;
        self.out.write_all(b"\n")?;
        Ok(())
    }

    pub fn flush(&mut self) -> Result<()> {
        self.out.flush()?;
        Ok(())
    }
}

/// Liest eine komplette Aufnahme.
pub fn load(path: &Path) -> Result<Vec<HandFrame>> {
    let f = File::open(path)
        .with_context(|| format!("Aufnahme {} kann nicht geöffnet werden", path.display()))?;
    parse(BufReader::new(f))
}

pub fn parse(reader: impl BufRead) -> Result<Vec<HandFrame>> {
    let mut frames = Vec::new();
    for (i, line) in reader.lines().enumerate() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let frame: HandFrame = serde_json::from_str(&line)
            .with_context(|| format!("Zeile {} der Aufnahme ist ungültig", i + 1))?;
        frames.push(frame);
    }
    Ok(frames)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Hand, Handedness, NUM_LANDMARKS};
    use glam::Vec3;

    #[test]
    fn roundtrip() {
        let mut frame = HandFrame::empty(1.25, 4.0 / 3.0);
        frame.hands.push(Hand {
            id: 7,
            handedness: Handedness::Left,
            score: 0.9,
            landmarks: [Vec3::new(0.1, 0.2, 0.3); NUM_LANDMARKS],
        });
        let dir = std::env::temp_dir().join(format!("cam-rec-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rec.jsonl");
        let mut rec = Recorder::create(&path).unwrap();
        rec.write(&frame).unwrap();
        rec.write(&HandFrame::empty(2.0, 1.0)).unwrap();
        rec.flush().unwrap();
        drop(rec);
        let frames = load(&path).unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], frame);
        std::fs::remove_dir_all(dir).ok();
    }
}
