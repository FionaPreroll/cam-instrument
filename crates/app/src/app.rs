//! Die Anwendung: verbindet Handtracking, Instrument, Klang, MIDI und Grafik.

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
use crate::themes::ThemeLibrary;
use crate::ui;

/// Wie die App gestartet wurde.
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
            midi_status: "aus".into(),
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
            ui: ui::UiState {
                show_status: true,
                ..Default::default()
            },
            thumbs_up_since: None,
            thumbs_toggled: false,
            fps: 0.0,
            last_draw: 0.0,
            camera_seq: 0,
            toast: None,
            strings_dirty: false,
            last_loop: 0,
        };
        app.start_audio();
        app.start_midi();
        if let Some(path) = app.record_path.clone() {
            match Recorder::create(&path) {
                Ok(r) => {
                    app.recorder = Some(r);
                    app.notify(format!("Aufnahme läuft: {}", path.display()));
                }
                Err(e) => app.notify(format!("Aufnahme nicht möglich: {e:#}")),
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
                tracing::warn!("Kein Ton: {e:#}");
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
            Ok(None) => self.midi_status = "aus".into(),
            Err(e) => {
                tracing::warn!("MIDI: {e:#}");
                self.midi_status = format!("Fehler: {e:#}");
            }
        }
    }

    pub fn start_input(&mut self) {
        self.input = None;
        let input = match &self.mode {
            InputMode::Camera => {
                if !cam_capture::request_permission(std::time::Duration::from_secs(30)) {
                    self.notify(
                        "Keine Kamera-Berechtigung. Bitte in den Systemeinstellungen erlauben.",
                    );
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
                    self.notify(format!("Aufnahme kann nicht geladen werden: {e:#}"));
                    HandInput::demo()
                }
            },
        };
        self.input = Some(input);
    }

    /// Alle Saiten entfernen.
    pub fn clear_strings(&mut self) {
        let ev = self.instrument.clear();
        for e in ev {
            self.handle_event(e);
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

    /// Alle neuen Hand-Bilder verarbeiten.
    fn process_input(&mut self) {
        let Some(input) = &self.input else { return };
        let frames: Vec<HandFrame> = input.rx.try_iter().collect();
        let smooth = input.smooth;
        let epoch = input.epoch;
        for raw in frames {
            if let Some(r) = &mut self.recorder
                && let Err(e) = r.write(&raw)
            {
                tracing::warn!("Aufnahme: {e:#}");
            }
            // Demo: zu Beginn jeder Runde frisch anfangen.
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

    /// Daumen hoch für eine Sekunde öffnet oder schließt die Einstellungen.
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
                    highlight: if dragged.contains(&s.id) { 1.0 } else { 0.0 },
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
        // Hände sanft ein- und ausblenden.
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
                tracing::warn!("Saiten speichern: {e:#}");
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
        let gfx = self.gfx.as_mut().expect("Grafik vorhanden");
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

        // Texturen von egui immer übernehmen, auch wenn kein Bild gezeichnet wird.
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
        gfx.queue
            .submit(extra.into_iter().chain(std::iter::once(encoder.finish())));
        window.pre_present_notify();
        gfx.queue.present(frame);
        window.request_redraw();
    }

    pub fn shutdown(&mut self) {
        if let Some(m) = &mut self.midi {
            m.all_notes_off();
        }
        if let Some(r) = &mut self.recorder {
            let _ = r.flush();
        }
        self.strings_dirty = true;
        self.save_strings_if_dirty();
        if let Err(e) = self.config.save() {
            tracing::warn!("Einstellungen speichern: {e:#}");
        }
        self.input = None;
    }

    fn on_key(&mut self, event_loop: &ActiveEventLoop, key: &Key) {
        match key {
            Key::Named(NamedKey::Tab) | Key::Named(NamedKey::F1) => {
                self.show_settings = !self.show_settings
            }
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
                    self.notify("Alle Saiten entfernt");
                }
                "s" | "S" => self.config.visual.show_skeleton = !self.config.visual.show_skeleton,
                "h" | "H" => self.ui.show_status = !self.ui.show_status,
                "t" | "T" => {
                    let next = self.themes.next_name(&self.config.visual.theme);
                    self.notify(format!("Farbschema: {next}"));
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
    config_dir().map(|d| d.join("saiten.toml"))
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
                tracing::error!("Fenster kann nicht geöffnet werden: {e}");
                event_loop.exit();
                return;
            }
        };
        match Gfx::new(window.clone()) {
            Ok(g) => self.gfx = Some(g),
            Err(e) => {
                tracing::error!("Grafik startet nicht: {e:#}");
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
            WindowEvent::RedrawRequested => self.redraw(),
            _ => {}
        }
    }
}
