//! The application: connects hand tracking, instrument, sound, MIDI and graphics.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use cam_audio::{AudioOutput, Command, Pluck};
use cam_core::recording::Recorder;
use cam_core::{HandFrame, HandId};
use cam_gesture::{Gesture, GestureRecognizer, HandState};
use cam_instrument::{Event, Instrument, StringSet};
use cam_midi::{MidiOut, MidiPlayer};
use cam_render::{HandVisual, Scene, StringVisual, Theme};
use cam_vision::{HandSmoother, OneEuroParams};
use glam::Vec2;
use winit::application::ApplicationHandler;
use winit::event::{ElementState, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};
use winit::window::{Fullscreen, Window, WindowId};

use crate::config::{AppConfig, config_dir};
use crate::gfx::Gfx;
use crate::input::HandInput;
use crate::record::{Finished, RecordMode, Recording};
use crate::themes::ThemeLibrary;
use crate::ui;

/// How the app was started.
#[derive(Debug, Clone)]
pub enum InputMode {
    Camera,
    Image(PathBuf),
    Demo,
    Replay(PathBuf),
}

#[derive(Debug, Clone, Copy)]
pub struct PluckInfo {
    pub time: f32,
    pub t: f32,
    pub velocity: f32,
}

pub struct App {
    pub config: AppConfig,
    pub mode: InputMode,
    pub window: Option<Arc<Window>>,
    pub gfx: Option<Gfx>,
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,
    pub input: Option<HandInput>,
    pub smoother: HandSmoother,
    pub gestures: GestureRecognizer,
    pub instrument: Instrument,
    pub audio: Option<AudioOutput>,
    pub audio_error: Option<String>,
    pub midi: Option<MidiPlayer<MidiOut>>,
    pub midi_status: String,
    pub themes: ThemeLibrary,
    recorder: Option<Recorder>,
    pub record_path: Option<PathBuf>,
    pub last_frame: HandFrame,
    pub last_states: Vec<HandState>,
    hand_alpha: HashMap<HandId, f32>,
    pub plucks: HashMap<u32, PluckInfo>,
    pub last_velocity: f32,
    pub last_speed: f32,
    pending_bursts: Vec<(Vec2, Vec2, f32, f32, f32)>,
    pending_sparkles: Vec<(Vec2, f32, usize)>,
    pub show_settings: bool,
    pub ui: ui::UiState,
    thumbs_up_since: Option<f64>,
    thumbs_toggled: bool,
    pub fps: f32,
    last_draw: f64,
    camera_seq: u64,
    pub toast: Option<(String, f64)>,
    strings_dirty: bool,
    last_loop: u64,
    pub recording: Option<Recording>,
    finishing: Vec<crossbeam_channel::Receiver<anyhow::Result<Finished>>>,
    pub last_recording: Option<std::path::PathBuf>,
    /// Start recording as soon as the window is up.
    pub capture_on_start: bool,
    /// Quit after this many seconds.
    pub quit_after: Option<f64>,
    started: f64,
}

impl App {
    pub fn new(
        config: AppConfig,
        mode: InputMode,
        record: Option<PathBuf>,
        strings: Option<StringSet>,
    ) -> App {
        let mut instrument = Instrument::new(config.instrument.clone());
        let initial = strings.or_else(|| {
            matches!(mode, InputMode::Camera | InputMode::Image(_))
                .then(|| strings_path().and_then(|p| StringSet::load(&p).ok()))
                .flatten()
        });
        if let Some(set) = initial {
            let _ = instrument.set_strings(set);
        }
        let themes = ThemeLibrary::load();
        let smoother = HandSmoother::new(OneEuroParams {
            min_cutoff: config.tracking.smoothing_min_cutoff,
            beta: config.tracking.smoothing_beta,
            d_cutoff: 1.0,
        });
        let mut app = App {
            gestures: GestureRecognizer::new(config.gestures),
            config,
            mode,
            window: None,
            gfx: None,
            egui_ctx: egui::Context::default(),
            egui_state: None,
            input: None,
            smoother,
            instrument,
            audio: None,
            audio_error: None,
            midi: None,
            midi_status: "off".into(),
            themes,
            recorder: None,
            record_path: record,
            last_frame: HandFrame::default(),
            last_states: Vec::new(),
            hand_alpha: HashMap::new(),
            plucks: HashMap::new(),
            last_velocity: 0.0,
            last_speed: 0.0,
            pending_bursts: Vec::new(),
            pending_sparkles: Vec::new(),
            show_settings: false,
            ui: ui::UiState::default(),
            thumbs_up_since: None,
            thumbs_toggled: false,
            fps: 0.0,
            last_draw: 0.0,
            camera_seq: 0,
            toast: None,
            strings_dirty: false,
            last_loop: 0,
            recording: None,
            finishing: Vec::new(),
            last_recording: None,
            capture_on_start: false,
            quit_after: None,
            started: cam_core::time::now(),
        };
        app.start_audio();
        app.start_midi();
        if let Some(path) = app.record_path.clone() {
            match Recorder::create(&path) {
                Ok(r) => {
                    app.recorder = Some(r);
                    app.notify(format!("Recording to {}", path.display()));
                }
                Err(e) => app.notify(format!("Cannot record: {e:#}")),
            }
        }
        app
    }

    pub fn notify(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::info!("{msg}");
        self.toast = Some((msg, cam_core::time::now()));
    }

    pub fn theme(&self) -> &Theme {
        self.themes.get(&self.config.visual.theme)
    }

    pub fn start_audio(&mut self) {
        self.audio = None;
        self.audio_error = None;
        if !self.config.audio.enabled {
            return;
        }
        match AudioOutput::start(self.config.audio.buffer) {
            Ok(mut a) => {
                a.send(Command::SetVolume(self.config.audio.volume));
                a.send(Command::SetReverb(self.config.audio.reverb));
                a.send(Command::SetBody(self.config.audio.body));
                self.audio = Some(a);
            }
            Err(e) => {
                tracing::warn!("No sound: {e:#}");
                self.audio_error = Some(format!("{e:#}"));
            }
        }
    }

    pub fn apply_audio_settings(&mut self) {
        let c = self.config.audio.clone();
        if let Some(a) = &mut self.audio {
            a.send(Command::SetVolume(c.volume));
            a.send(Command::SetReverb(c.reverb));
            a.send(Command::SetBody(c.body));
        }
    }

    pub fn start_midi(&mut self) {
        if let Some(m) = &mut self.midi {
            m.all_notes_off();
        }
        self.midi = None;
        match MidiOut::open(&self.config.midi.target) {
            Ok(Some(out)) => {
                self.midi_status = out.description.clone();
                self.midi = Some(MidiPlayer::new(out, self.config.midi.player.clone()));
            }
            Ok(None) => self.midi_status = "off".into(),
            Err(e) => {
                tracing::warn!("MIDI: {e:#}");
                self.midi_status = format!("error: {e:#}");
            }
        }
    }

    pub fn start_input(&mut self) {
        self.input = None;
        let input = match &self.mode {
            InputMode::Camera => {
                if !cam_capture::request_permission(std::time::Duration::from_secs(30)) {
                    self.notify("No camera permission. Please allow it in System Settings.");
                }
                let c = &self.config.camera;
                HandInput::tracking(
                    cam_capture::Source::Camera {
                        index: c.index,
                        width: c.width,
                        height: c.height,
                        fps: c.fps,
                    },
                    &self.config,
                )
            }
            InputMode::Image(p) => HandInput::tracking(
                cam_capture::Source::Image {
                    path: p.clone(),
                    fps: 30,
                },
                &self.config,
            ),
            InputMode::Demo => HandInput::demo(),
            InputMode::Replay(p) => match cam_core::recording::load(p) {
                Ok(frames) => HandInput::replay(frames, p.display().to_string()),
                Err(e) => {
                    self.notify(format!("Cannot load recording: {e:#}"));
                    HandInput::demo()
                }
            },
        };
        self.input = Some(input);
    }

    /// Remove all strings.
    pub fn clear_strings(&mut self) {
        let ev = self.instrument.clear();
        for e in ev {
            self.handle_event(e);
        }
    }

    /// Starts or stops recording (mode from the settings).
    pub fn toggle_recording(&mut self) {
        if self.recording.is_some() {
            self.stop_recording();
        } else {
            self.start_recording();
        }
    }

    pub fn start_recording(&mut self) {
        if self.recording.is_some() {
            return;
        }
        let cfg = self.config.record.clone();
        let mut surface = None;
        if cfg.mode == RecordMode::Video {
            let Some(gfx) = self.gfx.as_mut() else {
                return;
            };
            if !gfx.set_capture(true) {
                self.notify("Cannot record video: this graphics driver cannot copy frames");
                return;
            }
            surface = Some((gfx.config.width, gfx.config.height, gfx.config.format));
        }
        let now = cam_core::time::now();
        match Recording::start(&cfg, now, self.audio.as_ref(), surface) {
            Ok(r) => {
                let what = match (r.mode, r.has_sound()) {
                    (RecordMode::Audio, _) => "Recording sound",
                    (RecordMode::Video, true) => "Recording video with sound",
                    (RecordMode::Video, false) => "Recording video (built-in sound is off)",
                };
                self.notify(format!("{what} (R to stop)"));
                self.recording = Some(r);
            }
            Err(e) => {
                if let Some(g) = self.gfx.as_mut() {
                    g.set_capture(false);
                }
                self.notify(format!("Cannot record: {e:#}"));
            }
        }
    }

    pub fn stop_recording(&mut self) {
        let Some(r) = self.recording.take() else {
            return;
        };
        let video = r.mode == RecordMode::Video;
        let rx = r.stop(self.gfx.as_ref().map(|g| &g.device));
        if let Some(g) = self.gfx.as_mut() {
            g.set_capture(false);
        }
        self.finishing.push(rx);
        self.notify(if video {
            "Recording stopped, finishing the video …"
        } else {
            "Recording stopped"
        });
    }

    /// Reports recordings that have been written completely.
    fn poll_recordings(&mut self) {
        let mut done = Vec::new();
        self.finishing.retain(|rx| match rx.try_recv() {
            Ok(r) => {
                done.push(r);
                false
            }
            Err(crossbeam_channel::TryRecvError::Empty) => true,
            Err(_) => false,
        });
        for r in done {
            match r {
                Ok(f) => {
                    self.notify(format!("Saved {:.0} s: {}", f.seconds, f.path.display()));
                    self.last_recording = Some(f.path);
                }
                Err(e) => self.notify(format!("Recording failed: {e:#}")),
            }
        }
        let failed = self.recording.as_ref().and_then(|r| r.error());
        if let Some(e) = failed {
            self.stop_recording();
            self.notify(format!("Recording failed: {e}"));
        }
    }

    /// Remove the most recently added string.
    pub fn remove_newest(&mut self) {
        let ev = self.instrument.remove_newest();
        if ev.is_empty() {
            self.notify("No strings to remove");
        } else {
            self.apply_events(ev);
            self.notify("String removed (Z to undo)");
        }
    }

    /// Bring back the most recently removed string.
    pub fn undo_remove(&mut self) {
        let ev = self.instrument.undo_remove();
        if ev.is_empty() {
            self.notify("Nothing to undo");
        } else {
            self.apply_events(ev);
            self.notify("String restored");
        }
    }

    pub fn apply_events(&mut self, events: Vec<Event>) {
        for e in events {
            self.handle_event(e);
        }
    }

    fn pitch_t(midi: u8) -> f32 {
        ((midi as f32 - 36.0) / 48.0).clamp(0.0, 1.0)
    }

    fn handle_event(&mut self, e: Event) {
        let now = cam_core::time::now();
        let aspect = self.scene_aspect();
        match e {
            Event::Pluck(p) => {
                let Some(s) = self.instrument.strings().get(p.string).copied() else {
                    return;
                };
                let pan = ((s.center().x / aspect) * 2.0 - 1.0).clamp(-1.0, 1.0) * 0.8;
                if let Some(a) = &mut self.audio {
                    a.send(Command::Pluck(Pluck {
                        string: p.string,
                        freq: p.note.freq(),
                        velocity: p.velocity,
                        position: p.t,
                        pan,
                    }));
                }
                if let Some(m) = &mut self.midi {
                    let brightness = 1.0 - 2.0 * p.t.min(1.0 - p.t);
                    m.pluck(
                        p.string,
                        p.note.midi,
                        p.note.cents,
                        p.velocity,
                        brightness,
                        now,
                    );
                }
                self.plucks.insert(
                    p.string,
                    PluckInfo {
                        time: now as f32,
                        t: p.t,
                        velocity: p.velocity,
                    },
                );
                self.last_velocity = p.velocity;
                self.last_speed = p.speed;
                self.pending_bursts.push((
                    p.pos,
                    s.normal(),
                    p.direction,
                    p.velocity,
                    Self::pitch_t(s.note.midi),
                ));
            }
            Event::Damp(id) => {
                if let Some(a) = &mut self.audio {
                    a.send(Command::Damp(id));
                }
                if let Some(m) = &mut self.midi {
                    m.stop_string(id);
                }
                if let Some(p) = self.plucks.get_mut(&id) {
                    p.velocity *= 0.2;
                }
            }
            Event::StringRemoved(id) => {
                if let Some(a) = &mut self.audio {
                    a.send(Command::Release(id));
                }
                if let Some(m) = &mut self.midi {
                    m.stop_string(id);
                }
                self.plucks.remove(&id);
                self.strings_dirty = true;
            }
            Event::StringAdded(s) => {
                for i in 0..=8 {
                    self.pending_sparkles.push((
                        s.point(i as f32 / 8.0),
                        Self::pitch_t(s.note.midi),
                        6,
                    ));
                }
                self.strings_dirty = true;
            }
            Event::StringChanged(_) => self.strings_dirty = true,
        }
    }

    fn scene_aspect(&self) -> f32 {
        if self.last_frame.aspect > 0.0 {
            self.last_frame.aspect
        } else if matches!(self.mode, InputMode::Demo) {
            crate::demo::ASPECT
        } else {
            16.0 / 9.0
        }
    }

    /// Process all new hand frames.
    fn process_input(&mut self) {
        let Some(input) = &self.input else { return };
        let frames: Vec<HandFrame> = input.rx.try_iter().collect();
        let smooth = input.smooth;
        let epoch = input.epoch;
        for raw in frames {
            if let Some(r) = &mut self.recorder
                && let Err(e) = r.write(&raw)
            {
                tracing::warn!("recording: {e:#}");
            }
            // Demo: start fresh at the beginning of each loop.
            if matches!(self.mode, InputMode::Demo) {
                let lp = crate::demo::Demo::loop_index(raw.ts - epoch);
                if lp != self.last_loop {
                    self.last_loop = lp;
                    self.clear_strings();
                }
            }
            let frame = if smooth {
                self.smoother.apply(&raw)
            } else {
                raw
            };
            let states = self.gestures.update(&frame);
            let events = self.instrument.update(&frame, &states);
            self.apply_events(events);
            self.check_thumbs_up(&states, frame.ts);
            self.last_frame = frame;
            self.last_states = states;
        }
    }

    /// Holding thumbs up for a second opens or closes the settings.
    fn check_thumbs_up(&mut self, states: &[HandState], now: f64) {
        let up = states.iter().any(|s| s.gesture == Gesture::ThumbsUp);
        if !up {
            self.thumbs_up_since = None;
            self.thumbs_toggled = false;
            return;
        }
        let since = *self.thumbs_up_since.get_or_insert(now);
        if !self.thumbs_toggled && now - since > 1.0 {
            self.thumbs_toggled = true;
            self.show_settings = !self.show_settings;
        }
    }

    fn build_scene(&mut self, now: f32, dt: f32) -> Scene {
        let aspect = self.scene_aspect();
        let preview = self.instrument.preview();
        let deflections = self.instrument.deflections().to_vec();
        let dragged = self.instrument.dragged();
        let grabbing = self.instrument.grab_progress();
        let hovered = self.ui.hovered_string;
        let deleting = self.instrument.delete_progress();
        let mut strings: Vec<StringVisual> = self
            .instrument
            .strings()
            .strings
            .iter()
            .map(|s| {
                let pl = self.plucks.get(&s.id).copied();
                let energy = match (&self.audio, pl) {
                    (Some(a), _) => a.meters().string_energy(s.id) * 2.0,
                    (None, Some(p)) => p.velocity * 0.6 * (-(now - p.time).max(0.0) * 1.2).exp(),
                    _ => 0.0,
                };
                let push = deflections
                    .iter()
                    .filter(|d| d.string == s.id)
                    .min_by(|a, b| a.offset.abs().total_cmp(&b.offset.abs()))
                    .map(|d| (d.t, d.offset));
                StringVisual {
                    id: s.id,
                    a: s.a,
                    b: s.b,
                    pitch_t: Self::pitch_t(s.note.midi),
                    energy,
                    last_pluck: pl.map(|p| p.time).unwrap_or(0.0),
                    pluck_t: pl.map(|p| p.t).unwrap_or(0.5),
                    push,
                    highlight: if dragged.contains(&s.id) || hovered == Some(s.id) {
                        1.0
                    } else {
                        grabbing
                            .iter()
                            .filter(|(id, ..)| *id == s.id)
                            .map(|(.., p)| p * 0.6)
                            .fold(0.0, f32::max)
                    },
                    delete: deleting
                        .iter()
                        .find(|(id, _)| *id == s.id)
                        .map(|(_, p)| *p)
                        .unwrap_or(0.0),
                    preview: false,
                }
            })
            .collect();
        if let Some(p) = preview {
            strings.push(StringVisual {
                id: u32::MAX,
                a: p.a,
                b: p.b,
                pitch_t: Self::pitch_t(p.note.midi),
                energy: 0.05,
                last_pluck: now,
                pluck_t: 0.5,
                push: None,
                highlight: 0.0,
                delete: 0.0,
                preview: true,
            });
            if p.valid && fastrand_bool(dt * 30.0) {
                let x = fastrand_f32();
                self.pending_sparkles
                    .push((p.a.lerp(p.b, x), Self::pitch_t(p.note.midi), 2));
            }
        }
        // Fade hands in and out smoothly.
        let present: Vec<HandId> = self.last_frame.hands.iter().map(|h| h.id).collect();
        for id in &present {
            let a = self.hand_alpha.entry(*id).or_insert(0.0);
            *a = (*a + dt * 6.0).min(1.0);
        }
        self.hand_alpha.retain(|id, _| present.contains(id));
        let hands = self
            .last_frame
            .hands
            .iter()
            .map(|h| HandVisual {
                landmarks: h.landmarks,
                handedness: h.handedness,
                pinching: self.last_states.iter().any(|s| s.id == h.id && s.pinching),
                alpha: *self.hand_alpha.get(&h.id).unwrap_or(&1.0),
            })
            .collect();
        Scene {
            aspect,
            strings,
            hands,
            show_skeleton: self.config.visual.show_skeleton,
            time: now,
        }
    }

    fn save_strings_if_dirty(&mut self) {
        if !self.strings_dirty || !matches!(self.mode, InputMode::Camera | InputMode::Image(_)) {
            return;
        }
        self.strings_dirty = false;
        if let Some(p) = strings_path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Err(e) = self.instrument.strings().save(&p) {
                tracing::warn!("Saving strings: {e:#}");
            }
        }
    }

    fn redraw(&mut self) {
        let now = cam_core::time::now();
        let dt = if self.last_draw > 0.0 {
            (now - self.last_draw) as f32
        } else {
            1.0 / 60.0
        };
        self.last_draw = now;
        if dt > 0.0 {
            self.fps = self.fps * 0.95 + (1.0 / dt) * 0.05;
        }
        self.process_input();
        if let Some(m) = &mut self.midi {
            m.tick(now);
        }
        self.save_strings_if_dirty();
        self.themes.poll_reload();
        self.poll_recordings();

        let scene = self.build_scene(now as f32, dt);
        let (Some(window), Some(_)) = (self.window.clone(), self.gfx.as_ref()) else {
            return;
        };

        // egui
        let raw_input = self
            .egui_state
            .as_mut()
            .map(|s| s.take_egui_input(&window))
            .unwrap_or_default();
        let ctx = self.egui_ctx.clone();
        let full = ctx.run_pass(raw_input, |ctx| {
            ui::draw(self, ctx, &scene);
        });
        if let Some(s) = &mut self.egui_state {
            s.handle_platform_output(&window, full.platform_output.clone());
        }
        let ppp = full.pixels_per_point;
        let paint_jobs = ctx.tessellate(full.shapes, ppp);

        let theme = self.theme().clone();
        let bursts = std::mem::take(&mut self.pending_bursts);
        let sparkles = std::mem::take(&mut self.pending_sparkles);
        let latest_cam = self
            .input
            .as_ref()
            .and_then(|i| i.frames.as_ref())
            .and_then(|f| f.latest());
        let gfx = self.gfx.as_mut().expect("graphics initialised");
        gfx.renderer.mirror = self.config.camera.mirror;
        gfx.renderer.bloom_enabled = self.config.visual.bloom;
        gfx.renderer.particle_amount = self.config.visual.particles;
        if let Some(f) = latest_cam
            && f.seq != self.camera_seq
        {
            self.camera_seq = f.seq;
            gfx.renderer.set_camera_frame(&gfx.device, &gfx.queue, &f);
        }
        for (pos, normal, dir, vel, pt) in bursts {
            gfx.renderer.pluck_burst(&theme, pos, normal, dir, vel, pt);
        }
        for (pos, pt, n) in sparkles {
            gfx.renderer.sparkle(&theme, pos, theme.string_color(pt), n);
        }

        // Always apply egui textures, even when no frame is drawn.
        let mut textures = full.textures_delta;
        for (id, deltas) in &textures.set {
            for delta in deltas {
                gfx.egui.update_texture(&gfx.device, &gfx.queue, *id, delta);
            }
        }
        let Some(frame) = gfx.acquire() else {
            for id in &textures.free {
                gfx.egui.free_texture(id);
            }
            textures.clear();
            window.request_redraw();
            return;
        };
        let (scene_view, ui_view) = gfx.views(&frame);
        let mut encoder = gfx.device.create_command_encoder(&Default::default());
        gfx.renderer.render(
            &gfx.device,
            &gfx.queue,
            &mut encoder,
            &scene_view,
            &scene,
            &theme,
            dt,
        );
        // Video recording: copy the frame, either the scene alone or
        // together with the user interface drawn below.
        let overlays = self.config.record.include_overlays;
        let copy = match &mut self.recording {
            Some(r) => {
                r.poll(&gfx.device);
                r.frame_due(&gfx.device, now, gfx.config.width, gfx.config.height)
            }
            None => None,
        };
        if let (Some(req), Some(r), false) = (&copy, &mut self.recording, overlays) {
            r.record_copy(req, &mut encoder, &frame.texture);
        }

        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [gfx.config.width, gfx.config.height],
            pixels_per_point: ppp,
        };
        let extra =
            gfx.egui
                .update_buffers(&gfx.device, &gfx.queue, &mut encoder, &paint_jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &ui_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            let mut pass = pass.forget_lifetime();
            gfx.egui.render(&mut pass, &paint_jobs, &screen);
        }
        for id in &textures.free {
            gfx.egui.free_texture(id);
        }
        textures.clear();
        if let (Some(req), Some(r), true) = (&copy, &mut self.recording, overlays) {
            r.record_copy(req, &mut encoder, &frame.texture);
        }
        gfx.queue
            .submit(extra.into_iter().chain(std::iter::once(encoder.finish())));
        if let Some(r) = &mut self.recording {
            r.after_submit();
        }
        window.pre_present_notify();
        gfx.queue.present(frame);
        window.request_redraw();
    }

    pub fn shutdown(&mut self) {
        if self.recording.is_some() {
            self.stop_recording();
        }
        // Let recordings finish writing (encoding can take a moment).
        for rx in std::mem::take(&mut self.finishing) {
            match rx.recv_timeout(std::time::Duration::from_secs(30)) {
                Ok(Ok(f)) => tracing::info!("Recording saved: {}", f.path.display()),
                Ok(Err(e)) => tracing::warn!("Recording failed: {e:#}"),
                Err(_) => tracing::warn!("Recording did not finish in time"),
            }
        }
        if let Some(m) = &mut self.midi {
            m.all_notes_off();
        }
        if let Some(r) = &mut self.recorder {
            let _ = r.flush();
        }
        self.strings_dirty = true;
        self.save_strings_if_dirty();
        if let Err(e) = self.config.save() {
            tracing::warn!("Saving settings: {e:#}");
        }
        self.input = None;
    }

    fn on_key(&mut self, event_loop: &ActiveEventLoop, key: &Key) {
        match key {
            Key::Named(NamedKey::Tab) | Key::Named(NamedKey::F1) => {
                self.show_settings = !self.show_settings
            }
            Key::Named(NamedKey::Backspace) | Key::Named(NamedKey::Delete) => self.remove_newest(),
            Key::Named(NamedKey::Escape) => {
                if self.show_settings {
                    self.show_settings = false;
                } else {
                    self.shutdown();
                    event_loop.exit();
                }
            }
            Key::Character(c) => match c.as_str() {
                "f" | "F" => {
                    if let Some(w) = &self.window {
                        let fs = w.fullscreen().is_some();
                        w.set_fullscreen(if fs {
                            None
                        } else {
                            Some(Fullscreen::Borderless(None))
                        });
                    }
                }
                "c" | "C" => {
                    self.clear_strings();
                    self.notify("All strings removed (Z to undo one by one)");
                }
                "z" | "Z" => self.undo_remove(),
                "r" | "R" => self.toggle_recording(),
                "s" | "S" => self.config.visual.show_skeleton = !self.config.visual.show_skeleton,
                "h" | "H" => self.config.visual.show_status = !self.config.visual.show_status,
                "t" | "T" => {
                    let next = self.themes.next_name(&self.config.visual.theme);
                    self.notify(format!("Theme: {next}"));
                    self.config.visual.theme = next;
                }
                "q" | "Q" => {
                    self.shutdown();
                    event_loop.exit();
                }
                _ => {}
            },
            _ => {}
        }
    }
}

fn fastrand_f32() -> f32 {
    use std::cell::Cell;
    thread_local!(static S: Cell<u32> = const { Cell::new(0x9E37_79B9) });
    S.with(|s| {
        let mut x = s.get();
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        s.set(x);
        x as f32 / u32::MAX as f32
    })
}

fn fastrand_bool(p: f32) -> bool {
    fastrand_f32() < p
}

pub fn strings_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("strings.toml"))
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("cam-instrument")
            .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 760.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                tracing::error!("Cannot open window: {e}");
                event_loop.exit();
                return;
            }
        };
        match Gfx::new(window.clone()) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                tracing::error!("Graphics failed to start: {e:#}");
                event_loop.exit();
                return;
            }
        }
        ui::setup_style(&self.egui_ctx);
        self.egui_state = Some(egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        ));
        self.window = Some(window.clone());
        if self.input.is_none() {
            self.start_input();
        }
        if std::mem::take(&mut self.capture_on_start) {
            self.start_recording();
        }
        window.request_redraw();
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let (Some(state), Some(window)) = (&mut self.egui_state, &self.window) {
            let r = state.on_window_event(window, &event);
            if r.consumed {
                return;
            }
        }
        match event {
            WindowEvent::CloseRequested => {
                self.shutdown();
                event_loop.exit();
            }
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
            }
            WindowEvent::KeyboardInput { event, .. }
                if event.state == ElementState::Pressed && !event.repeat =>
            {
                self.on_key(event_loop, &event.logical_key);
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                if self
                    .quit_after
                    .is_some_and(|q| cam_core::time::now() - self.started > q)
                {
                    self.shutdown();
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }
}
