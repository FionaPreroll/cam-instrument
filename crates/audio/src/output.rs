use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};

use crate::capture::{AudioRecording, Tap, TapWriter, tap};
use crate::engine::{Command, Engine, Meters};

/// Running audio output. Must stay on the thread that created it.
pub struct AudioOutput {
    _stream: cpal::Stream,
    tx: rtrb::Producer<Command>,
    meters: Arc<Meters>,
    tap: Arc<Tap>,
    pub sample_rate: u32,
    pub buffer_frames: Option<u32>,
    pub device_name: String,
}

impl AudioOutput {
    /// Starts output on the default device with the smallest possible buffer.
    pub fn start(buffer_frames: u32) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("no audio output device found"))?;
        let device_name = device
            .description()
            .map(|d| d.to_string())
            .unwrap_or_else(|_| "default output".into());
        let supported = device
            .default_output_config()
            .context("audio device reports no configuration")?;
        let sample_format = supported.sample_format();
        let buffer_size = match supported.buffer_size() {
            SupportedBufferSize::Range { min, max } => {
                BufferSize::Fixed(buffer_frames.clamp(*min, *max))
            }
            SupportedBufferSize::Unknown => BufferSize::Default,
        };
        let config = StreamConfig {
            channels: supported.channels(),
            sample_rate: supported.sample_rate(),
            buffer_size,
        };
        type Started = (cpal::Stream, rtrb::Producer<Command>, Arc<Meters>, Arc<Tap>);
        let attempt = |config: &StreamConfig| -> Result<Started> {
            let (engine, tx) = Engine::with_queue(config.sample_rate as f32);
            let meters = engine.meters();
            let (tap, tw) = tap(config.sample_rate);
            let stream = match sample_format {
                SampleFormat::F32 => build::<f32>(&device, config, engine, tw),
                SampleFormat::I16 => build::<i16>(&device, config, engine, tw),
                SampleFormat::I32 => build::<i32>(&device, config, engine, tw),
                SampleFormat::U16 => build::<u16>(&device, config, engine, tw),
                other => Err(anyhow!("unsupported sample format {other:?}")),
            }?;
            Ok((stream, tx, meters, tap))
        };
        let ((stream, tx, meters, tap), config) = match attempt(&config) {
            Ok(started) => (started, config),
            Err(e) => {
                // Some devices reject fixed buffer sizes: retry with the default.
                tracing::warn!("audio with fixed buffer size failed ({e:#}), trying default");
                let config = StreamConfig {
                    buffer_size: BufferSize::Default,
                    ..config
                };
                (attempt(&config)?, config)
            }
        };
        stream.play().context("audio stream failed to start")?;
        let sample_rate = config.sample_rate;
        tracing::info!(
            "Audio: {device_name}, {sample_rate} Hz, buffer {:?}",
            config.buffer_size
        );
        Ok(AudioOutput {
            _stream: stream,
            tx,
            meters,
            tap,
            sample_rate,
            buffer_frames: match config.buffer_size {
                BufferSize::Fixed(n) => Some(n),
                BufferSize::Default => None,
            },
            device_name,
        })
    }

    pub fn send(&mut self, cmd: Command) {
        if self.tx.push(cmd).is_err() {
            tracing::warn!("audio queue full, command dropped");
        }
    }

    pub fn meters(&self) -> &Arc<Meters> {
        &self.meters
    }

    /// Starts recording everything this output plays (stereo, 32-bit float
    /// WAV at the device sample rate).
    pub fn record(&self, path: &std::path::Path) -> Result<AudioRecording> {
        AudioRecording::start(self.tap.clone(), self.sample_rate, path)
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut engine: Engine,
    mut tap: TapWriter,
) -> Result<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    let mut scratch = vec![0.0f32; 8192 * channels.max(1)];
    let stream = device.build_output_stream(
        *config,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if scratch.len() < data.len() {
                // Only if the device delivers larger blocks than expected.
                scratch.resize(data.len(), 0.0);
            }
            let buf = &mut scratch[..data.len()];
            engine.render(buf, channels);
            tap.push(buf, channels);
            for (d, s) in data.iter_mut().zip(buf.iter()) {
                *d = T::from_sample(*s);
            }
        },
        |err| tracing::warn!("audio error: {err}"),
        None,
    )?;
    Ok(stream)
}
