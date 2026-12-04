//! Recording what you play: sound only (WAV) or the rendered picture with
//! sound (MP4).
//!
//! Sound comes straight from the synthesizer output (see
//! [`cam_audio::AudioRecording`]). For video, rendered frames are copied
//! from the GPU at a fixed frame rate and piped into `ffmpeg`, which must be
//! installed (`brew install ffmpeg` or `sudo apt install ffmpeg`). When the
//! recording stops, picture and sound are combined into one MP4 file in the
//! background.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Context, Result, anyhow, bail};
use cam_audio::AudioRecording;
use crossbeam_channel::{Receiver, Sender};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RecordMode {
    /// Sound only, as a WAV file.
    Audio,
    /// Rendered picture with sound, as an MP4 file.
    #[default]
    Video,
}

impl RecordMode {
    pub fn label(self) -> &'static str {
        match self {
            RecordMode::Audio => "Sound only (WAV)",
            RecordMode::Video => "Video with sound (MP4)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordConfig {
    pub mode: RecordMode,
    /// Target folder. Empty: the default folder (see [`default_folder`]).
    pub folder: String,
    /// Video frame rate.
    pub fps: u32,
    /// Larger videos are scaled down to this height (0 = original size).
    pub max_height: u32,
    /// Include note names, status panel and settings window in the video.
    pub include_overlays: bool,
    /// Keep the sound of a video recording as a separate WAV file.
    pub keep_wav: bool,
}

impl Default for RecordConfig {
    fn default() -> Self {
        RecordConfig {
            mode: RecordMode::Video,
            folder: String::new(),
            fps: 30,
            max_height: 1080,
            include_overlays: false,
            keep_wav: false,
        }
    }
}

impl RecordConfig {
    pub fn folder(&self) -> PathBuf {
        if self.folder.trim().is_empty() {
            default_folder()
        } else {
            PathBuf::from(self.folder.trim())
        }
    }
}

/// `~/Movies/cam-instrument` on macOS, `~/Videos/cam-instrument` on Linux.
pub fn default_folder() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|u| {
            u.video_dir()
                .map(Path::to_path_buf)
                .or_else(|| Some(u.home_dir().to_path_buf()))
        })
        .map(|d| d.join("cam-instrument"))
        .unwrap_or_else(|| PathBuf::from("cam-instrument-recordings"))
}

/// Finds `ffmpeg`. Apps started from the Finder do not see the shell's
/// `PATH`, so the usual install locations are checked as well.
pub fn find_ffmpeg() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("CAM_FFMPEG")
        && !p.is_empty()
    {
        return Some(PathBuf::from(p));
    }
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for d in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/snap/bin",
    ] {
        dirs.push(PathBuf::from(d));
    }
    dirs.into_iter()
        .map(|d| d.join("ffmpeg"))
        .find(|p| p.is_file())
}

/// The best available H.264 encoder and its options.
fn video_encoder(ffmpeg: &Path) -> Vec<String> {
    let list = Command::new(ffmpeg)
        .args(["-hide_banner", "-encoders"])
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let has = |name: &str| list.split_whitespace().any(|w| w == name);
    let args: &[&str] = if cfg!(target_os = "macos") && has("h264_videotoolbox") {
        &["-c:v", "h264_videotoolbox", "-b:v", "16M", "-allow_sw", "1"]
    } else if has("libx264") {
        &["-c:v", "libx264", "-preset", "veryfast", "-crf", "18"]
    } else {
        &["-c:v", "mpeg4", "-q:v", "2"]
    };
    args.iter().map(|s| s.to_string()).collect()
}

fn timestamp() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string()
}

/// Pixel layout of the captured frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    Bgra,
    Rgba,
}

impl PixelFormat {
    pub fn from_wgpu(f: wgpu::TextureFormat) -> Option<PixelFormat> {
        use wgpu::TextureFormat as F;
        match f {
            F::Bgra8Unorm | F::Bgra8UnormSrgb => Some(PixelFormat::Bgra),
            F::Rgba8Unorm | F::Rgba8UnormSrgb => Some(PixelFormat::Rgba),
            _ => None,
        }
    }

    fn ffmpeg(self) -> &'static str {
        match self {
            PixelFormat::Bgra => "bgra",
            PixelFormat::Rgba => "rgba",
        }
    }
}

struct VideoFrame {
    index: u64,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

const SLOT_FREE: u8 = 0;
const SLOT_PENDING: u8 = 1;
const SLOT_MAPPED: u8 = 2;
const SLOT_FAILED: u8 = 3;

/// A GPU buffer a frame is copied into and read back from.
struct Slot {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    index: u64,
    width: u32,
    height: u32,
    row: u32,
    /// Copy recorded, mapping not requested yet.
    queued: bool,
}

/// Frame copy that the renderer has to record into its command encoder.
pub struct CopyRequest {
    slot: usize,
}

struct VideoCapture {
    fps: u32,
    format: PixelFormat,
    next_index: u64,
    slots: Vec<Slot>,
    tx: Option<Sender<VideoFrame>>,
    writer: Option<JoinHandle<Result<u64>>>,
    path: PathBuf,
    error: Arc<Mutex<Option<String>>>,
    dropped: u64,
}

/// What a finished recording produced.
#[derive(Debug, Clone)]
pub struct Finished {
    pub path: PathBuf,
    pub seconds: f64,
}

/// A running recording.
pub struct Recording {
    pub mode: RecordMode,
    pub started: f64,
    base: PathBuf,
    audio: Option<AudioRecording>,
    video: Option<VideoCapture>,
    keep_wav: bool,
    ffmpeg: Option<PathBuf>,
}

impl Recording {
    /// Starts a recording. `audio` starts the sound recording (None when
    /// the built-in sound is off). `surface` is the size and format of the
    /// rendered frames (video only).
    pub fn start(
        cfg: &RecordConfig,
        now: f64,
        audio: Option<&cam_audio::AudioOutput>,
        surface: Option<(u32, u32, wgpu::TextureFormat)>,
    ) -> Result<Recording> {
        let folder = cfg.folder();
        std::fs::create_dir_all(&folder)
            .with_context(|| format!("cannot create {}", folder.display()))?;
        let base = folder.join(format!("cam-instrument_{}", timestamp()));
        match cfg.mode {
            RecordMode::Audio => {
                let audio = audio.ok_or_else(|| {
                    anyhow!("the built-in sound is off; turn it on under Sound to record it")
                })?;
                let rec = audio.record(&base.with_extension("wav"))?;
                Ok(Recording {
                    mode: RecordMode::Audio,
                    started: now,
                    base,
                    audio: Some(rec),
                    video: None,
                    keep_wav: true,
                    ffmpeg: None,
                })
            }
            RecordMode::Video => {
                let ffmpeg = find_ffmpeg().ok_or_else(|| {
                    anyhow!(
                        "video recording needs ffmpeg (macOS: brew install ffmpeg, Linux: sudo apt install ffmpeg)"
                    )
                })?;
                let (w, h, format) = surface.ok_or_else(|| anyhow!("no window to record"))?;
                let format = PixelFormat::from_wgpu(format)
                    .ok_or_else(|| anyhow!("cannot record this display format ({format:?})"))?;
                let video_path = with_suffix(&base, "video.mp4");
                let video = VideoCapture::start(
                    &ffmpeg,
                    &video_path,
                    w,
                    h,
                    cfg.fps.clamp(10, 60),
                    cfg.max_height,
                    format,
                )?;
                let audio = match audio {
                    Some(a) => Some(a.record(&with_suffix(&base, "wav"))?),
                    None => None,
                };
                Ok(Recording {
                    mode: RecordMode::Video,
                    started: now,
                    base,
                    audio,
                    video: Some(video),
                    keep_wav: cfg.keep_wav,
                    ffmpeg: Some(ffmpeg),
                })
            }
        }
    }

    pub fn elapsed(&self, now: f64) -> f64 {
        (now - self.started).max(0.0)
    }

    pub fn has_sound(&self) -> bool {
        self.audio.is_some()
    }

    /// An error that ended the video encoder early.
    pub fn error(&self) -> Option<String> {
        self.video
            .as_ref()
            .and_then(|v| v.error.lock().unwrap().clone())
    }

    /// Frames skipped because the encoder could not keep up.
    pub fn dropped_frames(&self) -> u64 {
        self.video.as_ref().map(|v| v.dropped).unwrap_or(0)
    }

    /// Hands finished GPU read-backs to the encoder. Call once per redraw.
    pub fn poll(&mut self, device: &wgpu::Device) {
        if let Some(v) = &mut self.video {
            v.poll(device);
        }
    }

    /// Should the current frame be captured? Returns the copy to record.
    pub fn frame_due(
        &mut self,
        device: &wgpu::Device,
        now: f64,
        width: u32,
        height: u32,
    ) -> Option<CopyRequest> {
        let started = self.started;
        self.video
            .as_mut()
            .and_then(|v| v.frame_due(device, now - started, width, height))
    }

    /// Records the copy of `texture` (the surface texture) into `encoder`.
    pub fn record_copy(
        &mut self,
        req: &CopyRequest,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) {
        if let Some(v) = &mut self.video {
            v.record_copy(req, encoder, texture);
        }
    }

    /// Requests mapping of copies recorded this frame. Call after submit.
    pub fn after_submit(&mut self) {
        if let Some(v) = &mut self.video {
            v.after_submit();
        }
    }

    /// Stops the recording. Finishing the files (encoding, combining
    /// picture and sound) runs in the background; the result arrives later
    /// through the returned receiver.
    pub fn stop(mut self, device: Option<&wgpu::Device>) -> Receiver<Result<Finished>> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        if let (Some(v), Some(d)) = (&mut self.video, device) {
            // Collect frames still on their way back from the GPU.
            let _ = d.poll(wgpu::PollType::wait_indefinitely());
            v.poll(d);
        }
        let audio = self.audio.take().map(|a| a.stop());
        let video = self.video.take().map(|v| v.finish());
        let base = self.base.clone();
        let keep_wav = self.keep_wav;
        let ffmpeg = self.ffmpeg.clone();
        std::thread::spawn(move || {
            let result = (|| -> Result<Finished> {
                let audio = audio.transpose()?;
                let Some(video) = video else {
                    let (path, seconds) = audio.ok_or_else(|| anyhow!("nothing recorded"))?;
                    return Ok(Finished { path, seconds });
                };
                let (video_path, frames, fps) = video.join()?;
                let seconds = frames as f64 / fps as f64;
                let out = base.with_extension("mp4");
                match (&audio, &ffmpeg) {
                    (Some((wav, _)), Some(ffmpeg)) => {
                        mux(ffmpeg, &video_path, wav, &out)?;
                        std::fs::remove_file(&video_path).ok();
                        if keep_wav {
                            std::fs::rename(wav, base.with_extension("wav")).ok();
                        } else {
                            std::fs::remove_file(wav).ok();
                        }
                    }
                    _ => {
                        std::fs::rename(&video_path, &out)
                            .with_context(|| format!("cannot write {}", out.display()))?;
                    }
                }
                Ok(Finished { path: out, seconds })
            })();
            let _ = tx.send(result);
        });
        rx
    }
}

fn with_suffix(base: &Path, suffix: &str) -> PathBuf {
    let mut s = base.as_os_str().to_owned();
    s.push(".");
    s.push(suffix);
    PathBuf::from(s)
}

/// Combines the silent video and the WAV into one MP4 file.
fn mux(ffmpeg: &Path, video: &Path, wav: &Path, out: &Path) -> Result<()> {
    let output = Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(video)
        .arg("-i")
        .arg(wav)
        .args([
            "-map",
            "0:v:0",
            "-map",
            "1:a:0",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "256k",
            "-movflags",
            "+faststart",
        ])
        .arg(out)
        .stdin(Stdio::null())
        .output()
        .context("cannot run ffmpeg")?;
    if !output.status.success() {
        bail!(
            "ffmpeg could not combine picture and sound: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}

/// ffmpeg filter: scale down to `max_height` (keeping even sizes, which
/// H.264 needs) and convert to the usual pixel format.
fn scale_filter(max_height: u32) -> String {
    let limit = if max_height == 0 {
        "1".to_string()
    } else {
        format!("min(1\\,{max_height}/ih)")
    };
    format!("scale=trunc(iw*{limit}/2)*2:trunc(ih*{limit}/2)*2:flags=bicubic,format=yuv420p")
}

/// Packed size of a row of `width` pixels in a GPU copy.
fn padded_row(width: u32) -> u32 {
    let row = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    row.div_ceil(align) * align
}

impl VideoCapture {
    fn start(
        ffmpeg: &Path,
        path: &Path,
        width: u32,
        height: u32,
        fps: u32,
        max_height: u32,
        format: PixelFormat,
    ) -> Result<VideoCapture> {
        let mut cmd = Command::new(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(["-f", "rawvideo", "-pix_fmt", format.ffmpeg()])
            .args(["-s", &format!("{width}x{height}")])
            .args(["-framerate", &fps.to_string(), "-i", "-", "-an"])
            .args(["-vf", &scale_filter(max_height)])
            .args(video_encoder(ffmpeg))
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        let child = cmd
            .spawn()
            .with_context(|| format!("cannot start {}", ffmpeg.display()))?;
        let (tx, rx) = crossbeam_channel::bounded::<VideoFrame>(6);
        let error = Arc::new(Mutex::new(None));
        let err = error.clone();
        let writer = std::thread::Builder::new()
            .name("video-writer".into())
            .spawn(move || {
                let r = write_frames(child, &rx, width, height);
                if let Err(e) = &r {
                    *err.lock().unwrap() = Some(format!("{e:#}"));
                }
                r
            })
            .context("cannot start the video thread")?;
        Ok(VideoCapture {
            fps,
            format,
            next_index: 0,
            slots: Vec::new(),
            tx: Some(tx),
            writer: Some(writer),
            path: path.to_path_buf(),
            error,
            dropped: 0,
        })
    }

    fn frame_due(
        &mut self,
        device: &wgpu::Device,
        elapsed: f64,
        width: u32,
        height: u32,
    ) -> Option<CopyRequest> {
        let index = (elapsed * self.fps as f64).floor() as u64;
        if index < self.next_index || self.tx.is_none() {
            return None;
        }
        let row = padded_row(width);
        let slot = match self
            .slots
            .iter()
            .position(|s| s.state.load(Ordering::Acquire) == SLOT_FREE)
        {
            Some(i) => i,
            None if self.slots.len() < 4 => {
                self.slots.push(Slot {
                    buffer: device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("video readback"),
                        size: row as u64 * height as u64,
                        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                        mapped_at_creation: false,
                    }),
                    state: Arc::new(AtomicU8::new(SLOT_FREE)),
                    index: 0,
                    width,
                    height,
                    row,
                    queued: false,
                });
                self.slots.len() - 1
            }
            None => {
                // GPU read-back is behind; this frame is filled in later.
                return None;
            }
        };
        let s = &mut self.slots[slot];
        if s.width != width || s.height != height {
            // The window was resized: new buffer for the new size.
            s.buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("video readback"),
                size: row as u64 * height as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            s.width = width;
            s.height = height;
            s.row = row;
        }
        s.index = index;
        s.state.store(SLOT_PENDING, Ordering::Release);
        self.next_index = index + 1;
        Some(CopyRequest { slot })
    }

    fn record_copy(
        &mut self,
        req: &CopyRequest,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) {
        let s = &mut self.slots[req.slot];
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &s.buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(s.row),
                    rows_per_image: Some(s.height),
                },
            },
            wgpu::Extent3d {
                width: s.width,
                height: s.height,
                depth_or_array_layers: 1,
            },
        );
        s.queued = true;
    }

    fn after_submit(&mut self) {
        for s in &mut self.slots {
            if !s.queued {
                continue;
            }
            s.queued = false;
            let state = s.state.clone();
            s.buffer.map_async(wgpu::MapMode::Read, .., move |r| {
                state.store(
                    if r.is_ok() { SLOT_MAPPED } else { SLOT_FAILED },
                    Ordering::Release,
                );
            });
        }
    }

    fn poll(&mut self, device: &wgpu::Device) {
        if self.slots.is_empty() {
            return;
        }
        let _ = device.poll(wgpu::PollType::Poll);
        // Send in frame order.
        let mut ready: Vec<usize> = (0..self.slots.len())
            .filter(|i| {
                let st = self.slots[*i].state.load(Ordering::Acquire);
                st == SLOT_MAPPED || st == SLOT_FAILED
            })
            .collect();
        ready.sort_by_key(|i| self.slots[*i].index);
        for i in ready {
            let s = &self.slots[i];
            if s.state.load(Ordering::Acquire) == SLOT_MAPPED {
                let frame = s.buffer.get_mapped_range(..).ok().map(|view| {
                    let (w, h) = (s.width as usize, s.height as usize);
                    let mut data = Vec::with_capacity(w * h * 4);
                    for y in 0..h {
                        let start = y * s.row as usize;
                        data.extend_from_slice(&view[start..start + w * 4]);
                    }
                    VideoFrame {
                        index: s.index,
                        width: s.width,
                        height: s.height,
                        data,
                    }
                });
                s.buffer.unmap();
                if let (Some(frame), Some(tx)) = (frame, &self.tx)
                    && tx.try_send(frame).is_err()
                {
                    self.dropped += 1;
                }
            }
            s.state.store(SLOT_FREE, Ordering::Release);
        }
    }

    fn finish(mut self) -> PendingVideo {
        self.tx.take();
        PendingVideo {
            writer: self.writer.take(),
            path: self.path.clone(),
            fps: self.fps,
            format: self.format,
        }
    }
}

/// A video whose encoder is still finishing.
struct PendingVideo {
    writer: Option<JoinHandle<Result<u64>>>,
    path: PathBuf,
    fps: u32,
    #[allow(dead_code)]
    format: PixelFormat,
}

impl PendingVideo {
    /// Waits for the encoder. Returns the file, frame count and rate.
    fn join(mut self) -> Result<(PathBuf, u64, u32)> {
        let frames = self
            .writer
            .take()
            .ok_or_else(|| anyhow!("no video"))?
            .join()
            .map_err(|_| anyhow!("video thread crashed"))??;
        if frames == 0 {
            bail!("no video frames were recorded");
        }
        Ok((self.path.clone(), frames, self.fps))
    }
}

/// Feeds frames to ffmpeg in order, repeating the previous frame for
/// frames that were skipped, so that the video keeps its timing.
fn write_frames(
    mut child: Child,
    rx: &Receiver<VideoFrame>,
    width: u32,
    height: u32,
) -> Result<u64> {
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("no pipe to ffmpeg"))?;
    let mut written = 0u64;
    let mut last: Option<Vec<u8>> = None;
    let mut fail = None;
    for f in rx.iter() {
        let data = if f.width == width && f.height == height {
            f.data
        } else {
            fit(&f.data, f.width, f.height, width, height)
        };
        if f.index < written {
            continue;
        }
        let mut write = |buf: &[u8]| stdin.write_all(buf);
        let mut res = Ok(());
        while written < f.index {
            res = write(last.as_deref().unwrap_or(&data));
            if res.is_err() {
                break;
            }
            written += 1;
        }
        if res.is_ok() {
            res = write(&data);
            written += 1;
        }
        if let Err(e) = res {
            fail = Some(e);
            break;
        }
        last = Some(data);
    }
    drop(stdin);
    let out = child.wait_with_output().context("ffmpeg did not finish")?;
    if !out.status.success() || fail.is_some() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        bail!(
            "video encoding failed: {}",
            if msg.is_empty() {
                fail.map(|e| e.to_string()).unwrap_or_default()
            } else {
                msg
            }
        );
    }
    Ok(written)
}

/// Scales a frame to the video size, keeping its aspect ratio (black bars).
fn fit(src: &[u8], sw: u32, sh: u32, dw: u32, dh: u32) -> Vec<u8> {
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    for px in out.iter_mut().skip(3).step_by(4) {
        *px = 255;
    }
    if sw == 0 || sh == 0 {
        return out;
    }
    let scale = (dw as f32 / sw as f32).min(dh as f32 / sh as f32);
    let (w, h) = ((sw as f32 * scale) as u32, (sh as f32 * scale) as u32);
    let (ox, oy) = ((dw - w.min(dw)) / 2, (dh - h.min(dh)) / 2);
    for y in 0..h.min(dh) {
        let sy = ((y as f32 / scale) as u32).min(sh - 1);
        for x in 0..w.min(dw) {
            let sx = ((x as f32 / scale) as u32).min(sw - 1);
            let s = ((sy * sw + sx) * 4) as usize;
            let d = (((y + oy) * dw + x + ox) * 4) as usize;
            out[d..d + 4].copy_from_slice(&src[s..s + 4]);
        }
    }
    out
}

/// Opens a folder in the file manager.
pub fn open_folder(path: &Path) {
    let cmd = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    if let Err(e) = Command::new(cmd).arg(path).spawn() {
        tracing::warn!("cannot open {}: {e}", path.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_letterboxes() {
        // 2×1 white image into 2×2: one row of black on top and bottom
        // would need half rows, so the image fills row 0 or 1 and the
        // rest stays black.
        let src = vec![255u8; 2 * 4];
        let out = fit(&src, 2, 1, 2, 2);
        let white = out.iter().step_by(4).filter(|v| **v == 255).count();
        assert_eq!(white, 2);
        assert!(out.iter().skip(3).step_by(4).all(|v| *v == 255));
    }

    #[test]
    fn rows_are_aligned() {
        assert_eq!(padded_row(64), 256);
        assert_eq!(padded_row(65), 512);
    }

    #[test]
    fn scale_filter_escapes_commas() {
        let f = scale_filter(1080);
        assert!(f.contains("min(1\\,1080/ih)"));
        assert!(f.ends_with("format=yuv420p"));
        assert!(!scale_filter(0).contains("min"));
    }

    /// Encodes a few frames with a real ffmpeg if one is installed.
    #[test]
    fn encodes_with_ffmpeg_when_available() {
        let Some(ffmpeg) = find_ffmpeg() else {
            eprintln!("ffmpeg not installed, skipped");
            return;
        };
        let dir = std::env::temp_dir().join(format!("cam-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("test.mp4");
        let v = VideoCapture::start(&ffmpeg, &path, 64, 48, 30, 1080, PixelFormat::Bgra).unwrap();
        let tx = v.tx.clone().unwrap();
        for (i, index) in [0u64, 1, 4].into_iter().enumerate() {
            tx.send(VideoFrame {
                index,
                width: 64,
                height: 48,
                data: vec![(i * 80) as u8; 64 * 48 * 4],
            })
            .unwrap();
        }
        // A frame from a resized window is fitted in.
        tx.send(VideoFrame {
            index: 5,
            width: 32,
            height: 32,
            data: vec![200; 32 * 32 * 4],
        })
        .unwrap();
        drop(tx);
        let (p, frames, fps) = v.finish().join().unwrap();
        assert_eq!(frames, 6, "gaps are filled");
        assert_eq!(fps, 30);
        assert!(std::fs::metadata(&p).unwrap().len() > 100);

        // Mux with a short WAV.
        let wav = dir.join("test.wav");
        let mut w = cam_audio::WavWriter::create(&wav, 48000, 2).unwrap();
        w.write(&vec![0.1; 48000 / 5 * 2]).unwrap();
        w.finish().unwrap();
        let out = dir.join("out.mp4");
        mux(&ffmpeg, &p, &wav, &out).unwrap();
        assert!(std::fs::metadata(&out).unwrap().len() > 100);
        std::fs::remove_dir_all(dir).ok();
    }
}
