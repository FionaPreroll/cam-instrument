//! Recording the synthesizer output to a WAV file.
//!
//! The audio callback copies its output into a lock-free ring buffer while
//! a recording is armed; a writer thread drains it into the file. The audio
//! thread never blocks or allocates for this.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};

/// Channels written to the file (stereo).
pub const CAPTURE_CHANNELS: usize = 2;

/// Shared between the audio callback and the recorder.
pub(crate) struct Tap {
    pub armed: AtomicBool,
    pub dropped: AtomicU64,
    consumer: Mutex<rtrb::Consumer<f32>>,
}

/// The audio callback's side of the tap.
pub(crate) struct TapWriter {
    tap: Arc<Tap>,
    producer: rtrb::Producer<f32>,
}

pub(crate) fn tap(sample_rate: u32) -> (Arc<Tap>, TapWriter) {
    // Two seconds of stereo audio.
    let (producer, consumer) = rtrb::RingBuffer::new(sample_rate as usize * CAPTURE_CHANNELS * 2);
    let tap = Arc::new(Tap {
        armed: AtomicBool::new(false),
        dropped: AtomicU64::new(0),
        consumer: Mutex::new(consumer),
    });
    (tap.clone(), TapWriter { tap, producer })
}

impl TapWriter {
    /// Called from the audio callback with interleaved samples.
    #[inline]
    pub fn push(&mut self, buf: &[f32], channels: usize) {
        if !self.tap.armed.load(Ordering::Relaxed) || channels == 0 {
            return;
        }
        let frames = buf.len() / channels;
        if self.producer.slots() < frames * CAPTURE_CHANNELS {
            self.tap.dropped.fetch_add(frames as u64, Ordering::Relaxed);
            return;
        }
        for f in buf.chunks_exact(channels) {
            let l = f[0];
            let r = if channels > 1 { f[1] } else { f[0] };
            let _ = self.producer.push(l);
            let _ = self.producer.push(r);
        }
    }
}

/// A running audio recording. Stop it with [`AudioRecording::stop`].
pub struct AudioRecording {
    tap: Arc<Tap>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<Result<u64>>>,
    path: PathBuf,
    sample_rate: u32,
}

impl AudioRecording {
    pub(crate) fn start(tap: Arc<Tap>, sample_rate: u32, path: &Path) -> Result<AudioRecording> {
        if tap.armed.load(Ordering::Relaxed) {
            return Err(anyhow!("a sound recording is already running"));
        }
        let mut wav = WavWriter::create(path, sample_rate, CAPTURE_CHANNELS as u16)?;
        // Discard anything left from an earlier recording.
        {
            let mut c = tap.consumer.lock().unwrap();
            let n = c.slots();
            if let Ok(chunk) = c.read_chunk(n) {
                chunk.commit_all();
            }
        }
        tap.dropped.store(0, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        let (t, s) = (tap.clone(), stop.clone());
        let thread = std::thread::Builder::new()
            .name("audio-recorder".into())
            .spawn(move || -> Result<u64> {
                let mut scratch = Vec::with_capacity(8192);
                loop {
                    let done = s.load(Ordering::Relaxed);
                    {
                        let mut c = t.consumer.lock().unwrap();
                        let n = c.slots();
                        if n > 0
                            && let Ok(chunk) = c.read_chunk(n)
                        {
                            scratch.clear();
                            let (a, b) = chunk.as_slices();
                            scratch.extend_from_slice(a);
                            scratch.extend_from_slice(b);
                            chunk.commit_all();
                        } else {
                            scratch.clear();
                        }
                    }
                    if !scratch.is_empty() {
                        wav.write(&scratch)?;
                    }
                    if done {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                wav.finish()
            })
            .context("cannot start the recording thread")?;
        tap.armed.store(true, Ordering::Relaxed);
        Ok(AudioRecording {
            tap,
            stop,
            thread: Some(thread),
            path: path.to_path_buf(),
            sample_rate,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Audio frames lost because the writer could not keep up.
    pub fn dropped_frames(&self) -> u64 {
        self.tap.dropped.load(Ordering::Relaxed)
    }

    /// Stops recording and finishes the file. Returns the path and the
    /// recorded length in seconds.
    pub fn stop(mut self) -> Result<(PathBuf, f64)> {
        self.finish()
    }

    fn finish(&mut self) -> Result<(PathBuf, f64)> {
        self.tap.armed.store(false, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
        let frames = match self.thread.take() {
            Some(t) => t
                .join()
                .map_err(|_| anyhow!("recording thread crashed"))??,
            None => 0,
        };
        Ok((
            self.path.clone(),
            frames as f64 / self.sample_rate.max(1) as f64,
        ))
    }
}

impl Drop for AudioRecording {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.finish();
        }
    }
}

/// Minimal writer for 32-bit float WAV files.
pub struct WavWriter {
    out: BufWriter<File>,
    channels: u16,
    samples: u64,
}

impl WavWriter {
    pub fn create(path: &Path, sample_rate: u32, channels: u16) -> Result<WavWriter> {
        let file =
            File::create(path).with_context(|| format!("cannot create {}", path.display()))?;
        let mut out = BufWriter::new(file);
        let block = channels as u32 * 4;
        out.write_all(b"RIFF")?;
        out.write_all(&0u32.to_le_bytes())?; // patched in finish()
        out.write_all(b"WAVE")?;
        out.write_all(b"fmt ")?;
        out.write_all(&18u32.to_le_bytes())?;
        out.write_all(&3u16.to_le_bytes())?; // IEEE float
        out.write_all(&channels.to_le_bytes())?;
        out.write_all(&sample_rate.to_le_bytes())?;
        out.write_all(&(sample_rate * block).to_le_bytes())?;
        out.write_all(&(block as u16).to_le_bytes())?;
        out.write_all(&32u16.to_le_bytes())?;
        out.write_all(&0u16.to_le_bytes())?; // cbSize
        out.write_all(b"fact")?;
        out.write_all(&4u32.to_le_bytes())?;
        out.write_all(&0u32.to_le_bytes())?; // frames, patched
        out.write_all(b"data")?;
        out.write_all(&0u32.to_le_bytes())?; // data size, patched
        Ok(WavWriter {
            out,
            channels,
            samples: 0,
        })
    }

    /// Writes interleaved samples.
    pub fn write(&mut self, samples: &[f32]) -> Result<()> {
        for s in samples {
            self.out.write_all(&s.to_le_bytes())?;
        }
        self.samples += samples.len() as u64;
        Ok(())
    }

    /// Fixes up the header. Returns the number of frames written.
    pub fn finish(mut self) -> Result<u64> {
        let data = (self.samples * 4).min(u32::MAX as u64 - 64) as u32;
        let frames = self.samples / self.channels.max(1) as u64;
        self.out.flush()?;
        let mut f = self
            .out
            .into_inner()
            .map_err(|e| anyhow!("cannot write WAV: {e}"))?;
        // Header: RIFF(4) size(4) WAVE(4) fmt(4) len(4) fmt-body(18) fact(4) len(4) frames(4) data(4) size(4)
        f.seek(SeekFrom::Start(4))?;
        f.write_all(&(data + 50).to_le_bytes())?;
        f.seek(SeekFrom::Start(46))?;
        f.write_all(&(frames.min(u32::MAX as u64) as u32).to_le_bytes())?;
        f.seek(SeekFrom::Start(54))?;
        f.write_all(&data.to_le_bytes())?;
        f.flush()?;
        Ok(frames)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header_is_valid() {
        let path = std::env::temp_dir().join(format!("cam-wav-{}.wav", std::process::id()));
        let mut w = WavWriter::create(&path, 48000, 2).unwrap();
        w.write(&[0.0, 0.5, -0.5, 1.0]).unwrap();
        assert_eq!(w.finish().unwrap(), 2);
        let b = std::fs::read(&path).unwrap();
        assert_eq!(b.len(), 58 + 16);
        assert_eq!(&b[0..4], b"RIFF");
        assert_eq!(
            u32::from_le_bytes(b[4..8].try_into().unwrap()) as usize,
            b.len() - 8
        );
        assert_eq!(&b[38..42], b"fact");
        assert_eq!(u32::from_le_bytes(b[46..50].try_into().unwrap()), 2);
        assert_eq!(&b[50..54], b"data");
        assert_eq!(u32::from_le_bytes(b[54..58].try_into().unwrap()), 16);
        assert_eq!(f32::from_le_bytes(b[62..66].try_into().unwrap()), 0.5);
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn tap_records_while_armed() {
        let path = std::env::temp_dir().join(format!("cam-tap-{}.wav", std::process::id()));
        let (tap, mut writer) = tap(1000);
        // Not armed yet: ignored.
        writer.push(&[1.0; 20], 1);
        let rec = AudioRecording::start(tap, 1000, &path).unwrap();
        writer.push(&[0.25; 100], 1);
        writer.push(&[0.5; 200], 2);
        std::thread::sleep(Duration::from_millis(50));
        let (p, secs) = rec.stop().unwrap();
        // 100 mono frames + 100 stereo frames.
        assert!((secs - 0.2).abs() < 1e-9, "{secs}");
        writer.push(&[1.0; 20], 1);
        let b = std::fs::read(&p).unwrap();
        assert_eq!(b.len(), 58 + 200 * 2 * 4);
        std::fs::remove_file(p).ok();
    }
}
