use std::sync::Arc;

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};

use crate::engine::{Command, Engine, Meters};

/// Laufender Audio-Ausgang. Muss im Thread bleiben, der ihn erzeugt hat.
pub struct AudioOutput {
    _stream: cpal::Stream,
    tx: rtrb::Producer<Command>,
    meters: Arc<Meters>,
    pub sample_rate: u32,
    pub buffer_frames: Option<u32>,
    pub device_name: String,
}

impl AudioOutput {
    /// Startet die Ausgabe auf dem Standardgerät mit möglichst kleinem Puffer.
    pub fn start(buffer_frames: u32) -> Result<Self> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| anyhow!("kein Audio-Ausgabegerät gefunden"))?;
        let device_name = device
            .description()
            .map(|d| d.to_string())
            .unwrap_or_else(|_| "Standardausgang".into());
        let supported = device
            .default_output_config()
            .context("Audio-Gerät liefert keine Konfiguration")?;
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
        let attempt = |config: &StreamConfig| -> Result<(cpal::Stream, rtrb::Producer<Command>, Arc<Meters>)> {
            let (engine, tx) = Engine::with_queue(config.sample_rate as f32);
            let meters = engine.meters();
            let stream = match sample_format {
                SampleFormat::F32 => build::<f32>(&device, config, engine),
                SampleFormat::I16 => build::<i16>(&device, config, engine),
                SampleFormat::I32 => build::<i32>(&device, config, engine),
                SampleFormat::U16 => build::<u16>(&device, config, engine),
                other => Err(anyhow!("nicht unterstütztes Sample-Format {other:?}")),
            }?;
            Ok((stream, tx, meters))
        };
        let (stream, tx, meters, config) = match attempt(&config) {
            Ok((s, t, m)) => (s, t, m, config),
            Err(e) => {
                // Manche Geräte lehnen feste Puffergrößen ab: mit Standard erneut versuchen.
                tracing::warn!(
                    "Audio mit fester Puffergröße fehlgeschlagen ({e:#}), versuche Standard"
                );
                let config = StreamConfig {
                    buffer_size: BufferSize::Default,
                    ..config
                };
                let (s, t, m) = attempt(&config)?;
                (s, t, m, config)
            }
        };
        stream.play().context("Audio-Stream startet nicht")?;
        let sample_rate = config.sample_rate;
        tracing::info!(
            "Audio: {device_name}, {sample_rate} Hz, Puffer {:?}",
            config.buffer_size
        );
        Ok(AudioOutput {
            _stream: stream,
            tx,
            meters,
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
            tracing::warn!("Audio-Queue voll, Befehl verworfen");
        }
    }

    pub fn meters(&self) -> &Arc<Meters> {
        &self.meters
    }
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut engine: Engine,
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
                // Nur falls das Gerät größere Blöcke liefert als erwartet.
                scratch.resize(data.len(), 0.0);
            }
            let buf = &mut scratch[..data.len()];
            engine.render(buf, channels);
            for (d, s) in data.iter_mut().zip(buf.iter()) {
                *d = T::from_sample(*s);
            }
        },
        |err| tracing::warn!("Audio-Fehler: {err}"),
        None,
    )?;
    Ok(stream)
}
