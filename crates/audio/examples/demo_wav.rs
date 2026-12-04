//! Rendert ein kurzes Klangbeispiel in eine WAV-Datei, ganz ohne Kamera:
//! `cargo run --release -p cam-audio --example demo_wav -- demo.wav`

use cam_audio::{Command, Engine, Pluck};

const SR: u32 = 48000;

fn main() -> anyhow::Result<()> {
    let path = std::env::args().nth(1).unwrap_or_else(|| "demo.wav".into());
    let mut engine = Engine::new(SR as f32);
    // E-Moll-Akkord wie auf einer Gitarre: E2 B2 E3 G3 B3 E4.
    let notes = [40.0, 47.0, 52.0, 55.0, 59.0, 64.0];
    let freq = |m: f32| 440.0 * 2f32.powf((m - 69.0) / 12.0);
    let mut events: Vec<(f32, Pluck)> = Vec::new();
    // Einzeln, leise bis laut.
    for (i, m) in notes.iter().enumerate() {
        events.push((
            i as f32 * 0.45,
            Pluck {
                string: i as u32,
                freq: freq(*m),
                velocity: 0.2 + 0.15 * i as f32,
                position: 0.2,
                pan: -0.6 + 0.24 * i as f32,
            },
        ));
    }
    // Zwei Anschläge über alle Saiten: sanft am Hals, kräftig nah am Steg.
    for (start, vel, pos) in [(3.2, 0.35, 0.45), (5.2, 1.0, 0.08)] {
        for (i, m) in notes.iter().enumerate() {
            events.push((
                start + i as f32 * 0.018,
                Pluck {
                    string: i as u32,
                    freq: freq(*m),
                    velocity: vel,
                    position: pos,
                    pan: -0.6 + 0.24 * i as f32,
                },
            ));
        }
    }
    let total = (8.5 * SR as f32) as usize;
    let block = 64;
    let mut out = vec![0.0f32; total * 2];
    let mut next = 0;
    events.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (b, chunk) in out.chunks_mut(block * 2).enumerate() {
        let t = (b * block) as f32 / SR as f32;
        while next < events.len() && events[next].0 <= t {
            engine.handle(Command::Pluck(events[next].1));
            next += 1;
        }
        engine.render(chunk, 2);
    }
    write_wav(&path, &out)?;
    println!("{path} geschrieben ({:.1} s)", total as f32 / SR as f32);
    Ok(())
}

fn write_wav(path: &str, samples: &[f32]) -> std::io::Result<()> {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + data_len as usize);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&SR.to_le_bytes());
    b.extend_from_slice(&(SR * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    std::fs::write(path, b)
}
