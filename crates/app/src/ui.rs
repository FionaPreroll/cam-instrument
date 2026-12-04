//! User interface with egui: status panel, note names, hints and the
//! settings window.

use cam_audio::Command;
use cam_capture::CameraInfo;
use cam_instrument::{PitchConfig, ScaleKind, StringSet, pitch::NOTE_NAMES};
use cam_midi::MidiTarget;
use cam_render::{Rgb, Scene, ViewTransform};
use egui::{Align2, Color32, FontId, RichText};
use glam::Vec2;

use crate::app::{App, InputMode};
use crate::config::{BackendChoice, ModelChoice};
use crate::record::RecordMode;

/// Which page of the settings window is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Visuals,
    Tuning,
    Playing,
    Sound,
    Midi,
    Strings,
    Tracking,
    Record,
}

/// State that only the user interface needs.
#[derive(Default)]
pub struct UiState {
    pub tab: Tab,
    pub midi_ports: Vec<String>,
    pub cameras: Vec<CameraInfo>,
    pub strings_file: String,
    /// String under the mouse in the strings list (highlighted).
    pub hovered_string: Option<u32>,
}

pub fn setup_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|s| {
        s.visuals.window_fill = Color32::from_rgba_unmultiplied(14, 12, 24, 235);
        s.visuals.panel_fill = Color32::from_rgba_unmultiplied(14, 12, 24, 235);
        s.spacing.item_spacing = egui::vec2(8.0, 6.0);
    });
}

fn panel_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgba_unmultiplied(8, 6, 16, 170))
        .corner_radius(8.0)
        .inner_margin(10.0)
}

fn to_screen(view: &ViewTransform, ppp: f32, p: Vec2) -> egui::Pos2 {
    let px = view.to_pixels(p) / ppp;
    egui::pos2(px.x, px.y)
}

fn color(c: Rgb) -> Color32 {
    let [r, g, b] = c.to_srgb8();
    Color32::from_rgb(r, g, b)
}

pub fn draw(app: &mut App, ctx: &egui::Context, scene: &Scene) {
    let view = app
        .gfx
        .as_ref()
        .map(|g| g.renderer.view_transform(scene.aspect));
    if let Some(view) = &view {
        draw_labels(app, ctx, scene, view);
    }
    if app.config.visual.show_status {
        draw_status(app, ctx);
    }
    draw_hints(app, ctx);
    draw_recording(app, ctx);
    if app.show_settings {
        draw_settings(app, ctx);
    }
}

/// Note names at the strings and gestures at the hands.
fn draw_labels(app: &App, ctx: &egui::Context, scene: &Scene, view: &ViewTransform) {
    if !app.config.visual.show_labels {
        return;
    }
    let ppp = ctx.pixels_per_point();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let theme = app.theme();
    let font = FontId::proportional(15.0);
    for s in &scene.strings {
        let note = if s.preview {
            app.instrument.preview().map(|p| (p.note, p.valid))
        } else {
            app.instrument.strings().get(s.id).map(|v| (v.note, true))
        };
        let Some((note, valid)) = note else { continue };
        // Label at the upper end, slightly beyond the string.
        let (top, other) = if s.a.y < s.b.y {
            (s.a, s.b)
        } else {
            (s.b, s.a)
        };
        let dir = (top - other).normalize_or_zero();
        let pos = to_screen(view, ppp, top + dir * 0.03);
        let mut text = note.name();
        if !app.instrument.config.pitch.quantize && note.cents.abs() >= 1.0 {
            text = format!("{text} {:+.0}¢", note.cents);
        }
        if s.preview && !valid {
            text = format!("{text} (too short)");
        }
        let c = color(theme.string_color(s.pitch_t));
        let alpha = if s.preview { 160 } else { 230 };
        painter.text(
            pos + egui::vec2(1.0, 1.0),
            Align2::CENTER_CENTER,
            &text,
            font.clone(),
            Color32::from_black_alpha(alpha),
        );
        painter.text(
            pos,
            Align2::CENTER_CENTER,
            &text,
            font.clone(),
            c.gamma_multiply(alpha as f32 / 255.0),
        );
    }
    let small = FontId::proportional(12.0);
    for st in &app.last_states {
        if st.gesture == cam_gesture::Gesture::None {
            continue;
        }
        let Some(hand) = app.last_frame.hand(st.id) else {
            continue;
        };
        let wrist = hand.p(cam_core::lm::WRIST);
        let pos = to_screen(view, ppp, wrist + Vec2::new(0.0, 0.04));
        painter.text(
            pos,
            Align2::CENTER_TOP,
            st.gesture.label(),
            small.clone(),
            Color32::from_white_alpha(170),
        );
    }
}

fn draw_status(app: &App, ctx: &egui::Context) {
    let status = app
        .input
        .as_ref()
        .map(|i| i.status.lock().unwrap().clone())
        .unwrap_or_default();
    let cam = app.input.as_ref().and_then(|i| i.capture_status());
    egui::Area::new(egui::Id::unique("status"))
        .anchor(Align2::LEFT_TOP, egui::vec2(12.0, 12.0))
        .interactable(false)
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.label(RichText::new("cam-instrument").strong().size(16.0));
                ui.small(format!("Source: {}", cam.unwrap_or(status.source.clone())));
                if !matches!(app.mode, InputMode::Demo | InputMode::Replay(_)) {
                    ui.small(format!(
                        "Tracking: {} · {:.0} fps · {:.1} ms",
                        status.backend, status.tracking_fps, status.inference_ms
                    ));
                    let dark = status.light > 0.0 && status.light < 0.22;
                    let text = format!(
                        "Light: {:.0}%{}",
                        status.light * 100.0,
                        if status.light_gain > 1.05 {
                            format!(" · brightened ×{:.1}", status.light_gain)
                        } else {
                            String::new()
                        }
                    );
                    if dark {
                        ui.small(
                            RichText::new(format!("{text} · more light helps tracking"))
                                .color(Color32::from_rgb(255, 200, 120)),
                        );
                    } else {
                        ui.small(text);
                    }
                }
                let gpu = app
                    .gfx
                    .as_ref()
                    .map(|g| g.adapter_name.as_str())
                    .unwrap_or("–");
                ui.small(format!("Graphics: {:.0} fps · {gpu}", app.fps));
                match (&app.audio, &app.audio_error) {
                    (Some(a), _) => ui.small(format!(
                        "Sound: {} · {} Hz{}",
                        a.device_name,
                        a.sample_rate,
                        a.buffer_frames
                            .map(|b| format!(" · {b} samples"))
                            .unwrap_or_default()
                    )),
                    (None, Some(e)) => ui.small(
                        RichText::new(format!("Sound: {e}"))
                            .color(Color32::from_rgb(255, 140, 120)),
                    ),
                    (None, None) => ui.small("Sound: off"),
                };
                ui.small(format!("MIDI: {}", app.midi_status));
                ui.small(format!(
                    "Strings: {} · Hands: {}",
                    app.instrument.strings().strings.len(),
                    app.last_frame.hands.len()
                ));
                if let Some(e) = &status.error {
                    ui.small(RichText::new(e).color(Color32::from_rgb(255, 140, 120)));
                }
            });
        });
}

fn draw_hints(app: &mut App, ctx: &egui::Context) {
    let now = cam_core::time::now();
    let mut lines: Vec<String> = Vec::new();
    if app.instrument.strings().strings.is_empty() && app.instrument.preview().is_none() {
        lines.push(
            "Pinch with both hands (thumb + index finger) and pull them apart to stretch a string."
                .into(),
        );
    } else if app.instrument.preview().is_some() {
        lines.push("Release to fix the string in place.".into());
    }
    if matches!(app.mode, InputMode::Camera)
        && app.last_frame.hands.is_empty()
        && app
            .input
            .as_ref()
            .is_some_and(|i| i.status.lock().unwrap().error.is_none())
    {
        lines.push("No hand in view.".into());
    }
    if let Some((msg, t)) = &app.toast {
        if now - t < 3.0 {
            lines.push(msg.clone());
        } else {
            app.toast = None;
        }
    }
    egui::Area::new(egui::Id::unique("hints"))
        .anchor(Align2::CENTER_BOTTOM, egui::vec2(0.0, -14.0))
        .interactable(false)
        .show(ctx, |ui| {
            ui.vertical_centered(|ui| {
                for l in &lines {
                    panel_frame().show(ui, |ui| {
                        ui.label(RichText::new(l).size(15.0));
                    });
                }
                ui.label(
                    RichText::new(
                        "Tab: settings · R: record · Backspace: remove newest string · Z: undo removal · C: clear · F: fullscreen · T: theme · S: skeleton · H: status · Esc: quit",
                    )
                    .small()
                    .color(Color32::from_white_alpha(120)),
                );
            });
        });
}

fn format_time(secs: f64) -> String {
    let s = secs as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Recording indicator with a stop button in the top right corner.
fn draw_recording(app: &mut App, ctx: &egui::Context) {
    let Some(rec) = &app.recording else { return };
    let now = cam_core::time::now();
    let elapsed = rec.elapsed(now);
    let blink = (now * 2.0).fract() < 0.6;
    let what = match rec.mode {
        RecordMode::Audio => "sound",
        RecordMode::Video => "video",
    };
    let dropped = rec.dropped_frames();
    let offset = if app.show_settings { -410.0 } else { -12.0 };
    let mut stop = false;
    egui::Area::new(egui::Id::unique("recording"))
        .anchor(Align2::RIGHT_TOP, egui::vec2(offset, 12.0))
        .show(ctx, |ui| {
            panel_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    let dot = if blink { "●" } else { "○" };
                    ui.label(
                        RichText::new(format!("{dot} REC {} · {what}", format_time(elapsed)))
                            .color(Color32::from_rgb(255, 80, 80))
                            .strong(),
                    );
                    if ui.button("Stop").clicked() {
                        stop = true;
                    }
                });
                if dropped > 0 {
                    ui.small(format!("{dropped} frames repeated (encoder busy)"));
                }
            });
        });
    if stop {
        app.stop_recording();
    }
}

fn record_tab(app: &mut App, ui: &mut egui::Ui) {
    let recording = app.recording.is_some();
    ui.add_enabled_ui(!recording, |ui| {
        ui.radio_value(
            &mut app.config.record.mode,
            RecordMode::Audio,
            RecordMode::Audio.label(),
        );
        ui.radio_value(
            &mut app.config.record.mode,
            RecordMode::Video,
            RecordMode::Video.label(),
        );
    });
    ui.horizontal(|ui| {
        if recording {
            let t = app
                .recording
                .as_ref()
                .map(|r| r.elapsed(cam_core::time::now()))
                .unwrap_or(0.0);
            if ui
                .button(RichText::new(format!("■ Stop ({})", format_time(t))).size(16.0))
                .clicked()
            {
                app.stop_recording();
            }
        } else if ui
            .button(
                RichText::new("● Start recording")
                    .size(16.0)
                    .color(Color32::from_rgb(255, 90, 90)),
            )
            .clicked()
        {
            app.start_recording();
        }
        ui.small("or press R");
    });
    if app.audio.is_none() {
        ui.small(
            RichText::new("The built-in sound is off: videos are recorded without sound, sound recording is not possible.")
                .color(Color32::from_rgb(255, 200, 120)),
        );
    }
    ui.separator();
    let cfg = &mut app.config.record;
    ui.horizontal(|ui| {
        ui.label("Folder");
        let hint = crate::record::default_folder().display().to_string();
        ui.add(egui::TextEdit::singleline(&mut cfg.folder).hint_text(hint));
    });
    let folder = cfg.folder();
    ui.horizontal(|ui| {
        if ui.button("Open folder").clicked() {
            let _ = std::fs::create_dir_all(&folder);
            crate::record::open_folder(&folder);
        }
        if let Some(p) = &app.last_recording {
            ui.small(format!(
                "Last: {}",
                p.file_name()
                    .map(|n| n.to_string_lossy())
                    .unwrap_or_default()
            ));
        }
    });
    ui.separator();
    ui.label(RichText::new("Video").strong());
    let cfg = &mut app.config.record;
    ui.add_enabled_ui(!recording, |ui| {
        egui::ComboBox::from_label("Frame rate")
            .selected_text(format!("{} fps", cfg.fps))
            .show_ui(ui, |ui| {
                for f in [24, 30, 60] {
                    ui.selectable_value(&mut cfg.fps, f, format!("{f} fps"));
                }
            });
        egui::ComboBox::from_label("Size")
            .selected_text(match cfg.max_height {
                0 => "Window size".to_string(),
                h => format!("up to {h} p"),
            })
            .show_ui(ui, |ui| {
                for h in [720, 1080, 1440, 0] {
                    let label = if h == 0 {
                        "Window size".to_string()
                    } else {
                        format!("up to {h} p")
                    };
                    ui.selectable_value(&mut cfg.max_height, h, label);
                }
            });
        ui.checkbox(
            &mut cfg.include_overlays,
            "Include note names, status panel and settings",
        );
        ui.checkbox(&mut cfg.keep_wav, "Also keep the sound as a WAV file");
    });
    match crate::record::find_ffmpeg() {
        Some(p) => ui.small(format!("Video encoder: {}", p.display())),
        None => ui.small(
            RichText::new(
                "Video recording needs ffmpeg: on macOS brew install ffmpeg, on Linux sudo apt install ffmpeg.",
            )
            .color(Color32::from_rgb(255, 200, 120)),
        ),
    };
    ui.small("Sound is recorded straight from the built-in synthesizer as 32-bit WAV. MIDI output is not part of the recording.");
}

fn draw_settings(app: &mut App, ctx: &egui::Context) {
    let mut open = true;
    egui::Window::new("Settings")
        .open(&mut open)
        .default_width(380.0)
        .default_height(560.0)
        .anchor(Align2::RIGHT_TOP, egui::vec2(-12.0, 12.0))
        .vscroll(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tab = &mut app.ui.tab;
                ui.selectable_value(tab, Tab::Visuals, "Visuals");
                ui.selectable_value(tab, Tab::Tuning, "Tuning");
                ui.selectable_value(tab, Tab::Playing, "Playing");
                ui.selectable_value(tab, Tab::Sound, "Sound");
                ui.selectable_value(tab, Tab::Midi, "MIDI");
                ui.selectable_value(tab, Tab::Strings, "Strings");
                ui.selectable_value(tab, Tab::Tracking, "Tracking");
                ui.selectable_value(tab, Tab::Record, "Record");
            });
            ui.separator();
            match app.ui.tab {
                Tab::Visuals => visuals_tab(app, ui),
                Tab::Tuning => pitch_tab(app, ui),
                Tab::Playing => playing_tab(app, ui),
                Tab::Sound => sound_tab(app, ui),
                Tab::Midi => midi_tab(app, ui),
                Tab::Strings => strings_tab(app, ui),
                Tab::Tracking => tracking_tab(app, ui),
                Tab::Record => record_tab(app, ui),
            }
        });
    if !open {
        app.show_settings = false;
    }
}

fn visuals_tab(app: &mut App, ui: &mut egui::Ui) {
    let names = app.themes.names();
    egui::ComboBox::from_label("Theme")
        .selected_text(app.theme().name.clone())
        .show_ui(ui, |ui| {
            for n in names {
                ui.selectable_value(&mut app.config.visual.theme, n.clone(), n);
            }
        });
    let v = &mut app.config.visual;
    ui.checkbox(&mut v.show_skeleton, "Show hand skeleton");
    ui.checkbox(&mut v.show_labels, "Show note names and gestures");
    ui.checkbox(&mut v.show_status, "Show status panel");
    ui.checkbox(&mut v.bloom, "Bloom");
    ui.add(egui::Slider::new(&mut v.particles, 0.0..=3.0).text("Particle amount"));
    let mut mirror = app.config.camera.mirror;
    if ui
        .checkbox(&mut mirror, "Mirrored (selfie view)")
        .on_hover_text("Restarts the camera")
        .changed()
    {
        app.config.camera.mirror = mirror;
        if matches!(app.mode, InputMode::Camera | InputMode::Image(_)) {
            app.start_input();
        }
    }

    ui.separator();
    ui.label(RichText::new("Edit theme").strong());
    let name = app.config.visual.theme.clone();
    let t = app.themes.get_mut(&name);
    ui.horizontal(|ui| {
        ui.label("String colors (low to high)");
        for c in t.strings.colors.iter_mut() {
            ui.color_edit_button_rgb(&mut c.0);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Hands");
        ui.color_edit_button_rgb(&mut t.skeleton.left.0);
        ui.color_edit_button_rgb(&mut t.skeleton.right.0);
        ui.label("Pinch");
        ui.color_edit_button_rgb(&mut t.skeleton.pinch.0);
    });
    ui.horizontal(|ui| {
        ui.label("Sparks");
        for c in t.particles.colors.iter_mut() {
            ui.color_edit_button_rgb(&mut c.0);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Background");
        ui.color_edit_button_rgb(&mut t.background.color.0);
        ui.label("Tint");
        ui.color_edit_button_rgb(&mut t.background.tint.0);
    });
    ui.add(egui::Slider::new(&mut t.background.brightness, 0.0..=1.0).text("Camera brightness"));
    ui.add(egui::Slider::new(&mut t.background.desaturate, 0.0..=1.0).text("Desaturation"));
    ui.add(egui::Slider::new(&mut t.background.tint_amount, 0.0..=1.0).text("Tint"));
    ui.add(egui::Slider::new(&mut t.background.vignette, 0.0..=1.0).text("Vignette"));
    ui.add(egui::Slider::new(&mut t.strings.intensity, 0.2..=4.0).text("String intensity"));
    ui.add(
        egui::Slider::new(&mut t.strings.width, 0.0005..=0.01)
            .text("String width")
            .fixed_decimals(4),
    );
    ui.add(
        egui::Slider::new(&mut t.strings.glow, 0.0..=0.04)
            .text("String glow")
            .fixed_decimals(4),
    );
    ui.add(egui::Slider::new(&mut t.skeleton.intensity, 0.2..=4.0).text("Skeleton intensity"));
    ui.add(egui::Slider::new(&mut t.particles.lifetime, 0.2..=4.0).text("Spark lifetime"));
    ui.add(egui::Slider::new(&mut t.particles.gravity, -1.0..=2.0).text("Gravity"));
    ui.add(egui::Slider::new(&mut t.bloom.intensity, 0.0..=4.0).text("Bloom intensity"));
    ui.add(egui::Slider::new(&mut t.bloom.threshold, 0.0..=3.0).text("Bloom threshold"));
    ui.add(egui::Slider::new(&mut t.bloom.radius, 0.2..=2.0).text("Bloom radius"));
    let theme = t.clone();
    ui.horizontal(|ui| {
        if ui.button("Save as custom theme").clicked() {
            match app.themes.save_user(&theme) {
                Ok(p) => app.notify(format!("Saved: {}", p.display())),
                Err(e) => app.notify(format!("Saving failed: {e:#}")),
            }
        }
        if ui.button("Reset").clicked() {
            app.themes.reload();
        }
    });
    if let Some(dir) = &app.themes.user_dir {
        ui.small(format!(
            "Custom themes (TOML) in {} are reloaded as soon as they are saved.",
            dir.display()
        ));
    }
    for e in &app.themes.errors {
        ui.small(RichText::new(e).color(Color32::from_rgb(255, 140, 120)));
    }
}

fn pitch_tab(app: &mut App, ui: &mut egui::Ui) {
    let mut p: PitchConfig = app.instrument.config.pitch;
    egui::ComboBox::from_label("Root note")
        .selected_text(NOTE_NAMES[p.root as usize % 12])
        .show_ui(ui, |ui| {
            for (i, n) in NOTE_NAMES.iter().enumerate() {
                ui.selectable_value(&mut p.root, i as u8, *n);
            }
        });
    egui::ComboBox::from_label("Scale")
        .selected_text(p.scale.label())
        .show_ui(ui, |ui| {
            for s in ScaleKind::ALL {
                ui.selectable_value(&mut p.scale, s, s.label());
            }
        });
    ui.checkbox(&mut p.quantize, "Snap to scale");
    ui.add(
        egui::Slider::new(&mut p.ref_length, 0.2..=2.0).text("Reference length (image heights)"),
    );
    ui.add(
        egui::Slider::new(&mut p.ref_midi, 24.0..=72.0)
            .text("Note at reference length")
            .custom_formatter(|v, _| cam_instrument::pitch::note_name(v.round() as u8)),
    );
    let mut min = p.min_midi as f32;
    let mut max = p.max_midi as f32;
    let fmt =
        |v: f64, _: std::ops::RangeInclusive<usize>| cam_instrument::pitch::note_name(v as u8);
    ui.add(
        egui::Slider::new(&mut min, 12.0..=96.0)
            .text("Lowest note")
            .custom_formatter(fmt),
    );
    ui.add(
        egui::Slider::new(&mut max, 12.0..=108.0)
            .text("Highest note")
            .custom_formatter(fmt),
    );
    p.min_midi = min as u8;
    p.max_midi = (max as u8).max(p.min_midi + 1);
    ui.small("Shorter strings sound higher, like a real string (half the length = one octave up).");
    if p != app.instrument.config.pitch {
        app.config.instrument.pitch = p;
        let ev = app.instrument.set_pitch(p);
        app.apply_events(ev);
    }
}

fn playing_tab(app: &mut App, ui: &mut egui::Ui) {
    let mut c = app.instrument.config.clone();
    ui.label(RichText::new("Plucking").strong());
    ui.add(egui::Slider::new(&mut c.pluck.v_min, 0.0..=10.0).text("Softest pluck (hand sizes/s)"));
    ui.add(egui::Slider::new(&mut c.pluck.v_max, 2.0..=40.0).text("Hardest pluck (hand sizes/s)"));
    ui.add(egui::Slider::new(&mut c.pluck.gamma, 0.3..=2.5).text("Velocity curve"));
    ui.horizontal(|ui| {
        let speed = app.last_speed;
        let vel = app.last_velocity;
        ui.label(format!("Last pluck: {speed:.1} hand sizes/s"));
        ui.add(
            egui::ProgressBar::new(vel)
                .desired_width(100.0)
                .text(format!("{:.0}", vel * 127.0)),
        );
    });
    ui.horizontal(|ui| {
        if ui
            .button("Use as softest")
            .on_hover_text("Pluck a string gently, then click")
            .clicked()
            && app.last_speed > 0.0
        {
            c.pluck.v_min = (app.last_speed * 0.9).min(c.pluck.v_max - 0.5);
        }
        if ui
            .button("Use as hardest")
            .on_hover_text("Pluck a string hard, then click")
            .clicked()
            && app.last_speed > 0.0
        {
            c.pluck.v_max = (app.last_speed * 1.05).max(c.pluck.v_min + 0.5);
        }
    });
    ui.label("Plucking fingers");
    ui.horizontal(|ui| {
        use cam_core::lm;
        for (tip, name) in [
            (lm::THUMB_TIP, "Thumb"),
            (lm::INDEX_TIP, "Index"),
            (lm::MIDDLE_TIP, "Middle"),
            (lm::RING_TIP, "Ring"),
            (lm::PINKY_TIP, "Pinky"),
        ] {
            let mut on = c.pluck.fingers.contains(&tip);
            if ui.checkbox(&mut on, name).changed() {
                if on {
                    c.pluck.fingers.push(tip);
                } else {
                    c.pluck.fingers.retain(|f| *f != tip);
                }
            }
        }
    });
    ui.add(egui::Slider::new(&mut c.pluck.band, 0.05..=0.8).text("Capture band (hand sizes)"));
    ui.add(egui::Slider::new(&mut c.pluck.refractory, 0.0..=0.4).text("Refractory time (s)"));
    ui.separator();
    ui.label(RichText::new("Strings").strong());
    ui.checkbox(&mut c.lock_strings, "Lock string ends (no moving)")
        .on_hover_text("Ends can no longer be grabbed. Removing still works.");
    ui.add(egui::Slider::new(&mut c.grab_hold, 0.0..=1.0).text("Hold pinch on an end to grab (s)"))
        .on_hover_text("Longer = ends move less easily by accident");
    ui.add(
        egui::Slider::new(&mut c.grab_max_speed, 0.5..=10.0)
            .text("Grab only below hand speed (hand sizes/s)"),
    );
    ui.checkbox(&mut c.damping, "Resting open hand damps the string");
    ui.add(egui::Slider::new(&mut c.delete_hold, 0.2..=3.0).text("Hold fist to delete (s)"));
    ui.add(egui::Slider::new(&mut c.min_length, 0.02..=0.4).text("Shortest string"));
    ui.add(egui::Slider::new(&mut c.max_strings, 1..=48).text("Maximum strings"));
    ui.separator();
    ui.label(RichText::new("Gestures").strong());
    let mut g = app.gestures.config;
    ui.add(egui::Slider::new(&mut g.pinch_on, 0.1..=0.6).text("Pinch starts below (hand sizes)"));
    ui.add(egui::Slider::new(&mut g.pinch_off, 0.15..=0.9).text("Pinch ends above (hand sizes)"));
    g.pinch_off = g.pinch_off.max(g.pinch_on + 0.05);
    if g != app.gestures.config {
        app.gestures.config = g;
        app.config.gestures = g;
    }
    if c != app.instrument.config {
        app.config.instrument = c.clone();
        app.instrument.config = c;
    }
}

fn sound_tab(app: &mut App, ui: &mut egui::Ui) {
    let before = app.config.audio.clone();
    let a = &mut app.config.audio;
    ui.checkbox(&mut a.enabled, "Built-in sound");
    ui.add(egui::Slider::new(&mut a.volume, 0.0..=1.0).text("Volume"));
    ui.add(egui::Slider::new(&mut a.reverb, 0.0..=1.0).text("Reverb"));
    ui.add(egui::Slider::new(&mut a.body, 0.0..=1.0).text("Body (guitar resonance)"));
    egui::ComboBox::from_label("Buffer (latency)")
        .selected_text(format!("{} samples", a.buffer))
        .show_ui(ui, |ui| {
            for b in [64, 128, 256, 512, 1024] {
                ui.selectable_value(&mut a.buffer, b, format!("{b} samples"));
            }
        });
    let after = app.config.audio.clone();
    if after.enabled != before.enabled || after.buffer != before.buffer {
        app.start_audio();
    } else if after != before {
        app.apply_audio_settings();
    }
    match (&app.audio, &app.audio_error) {
        (Some(a), _) => {
            ui.small(format!("Output: {} · {} Hz", a.device_name, a.sample_rate));
        }
        (None, Some(e)) => {
            ui.small(RichText::new(e).color(Color32::from_rgb(255, 140, 120)));
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        if ui.button("Restart").clicked() {
            app.start_audio();
        }
        if ui.button("Test tone").clicked()
            && let Some(a) = &mut app.audio
        {
            a.send(Command::Pluck(cam_audio::Pluck {
                string: u32::MAX - 1,
                freq: 110.0,
                velocity: 0.7,
                position: 0.2,
                pan: 0.0,
            }));
        }
    });
    ui.small("Tip: to play only through your DAW, turn off the built-in sound.");
}

fn midi_tab(app: &mut App, ui: &mut egui::Ui) {
    if app.ui.midi_ports.is_empty() {
        app.ui.midi_ports = cam_midi::list_ports();
    }
    let mut target = app.config.midi.target.clone();
    ui.radio_value(&mut target, MidiTarget::Off, "Off");
    ui.radio_value(
        &mut target,
        MidiTarget::Virtual,
        "Virtual port \"cam-instrument\" (Bitwig, Linux, macOS)",
    );
    let port_name = match &target {
        MidiTarget::Port(p) => p.clone(),
        _ => String::new(),
    };
    ui.horizontal(|ui| {
        let mut is_port = matches!(target, MidiTarget::Port(_));
        if ui.radio(is_port, "Existing port").clicked() {
            is_port = true;
            target = MidiTarget::Port(
                app.ui
                    .midi_ports
                    .iter()
                    .find(|p| p.contains("IAC"))
                    .or(app.ui.midi_ports.first())
                    .cloned()
                    .unwrap_or_default(),
            );
        }
        if is_port {
            egui::ComboBox::from_id_salt("midi-port")
                .selected_text(if port_name.is_empty() {
                    "–".into()
                } else {
                    port_name.clone()
                })
                .show_ui(ui, |ui| {
                    for p in &app.ui.midi_ports {
                        if ui.selectable_label(*p == port_name, p).clicked() {
                            target = MidiTarget::Port(p.clone());
                        }
                    }
                });
        }
        if ui.button("Rescan").clicked() {
            app.ui.midi_ports = cam_midi::list_ports();
        }
    });
    if target != app.config.midi.target {
        app.config.midi.target = target;
        app.start_midi();
    }
    ui.small(format!("Status: {}", app.midi_status));
    ui.separator();
    let before = app.config.midi.player.clone();
    let p = &mut app.config.midi.player;
    let mut ch = p.channel as u32 + 1;
    ui.add(egui::Slider::new(&mut ch, 1..=16).text("Channel"));
    p.channel = (ch - 1) as u8;
    ui.checkbox(
        &mut p.mpe,
        "MPE (one channel per string, fine tuning via pitch bend)",
    );
    ui.add(egui::Slider::new(&mut p.note_length, 0.1..=8.0).text("Note length (s)"));
    ui.checkbox(&mut p.brightness_cc, "Pluck position as CC 74 (brightness)");
    ui.add(egui::Slider::new(&mut p.bend_range, 1.0..=96.0).text("Pitch bend range (semitones)"));
    if *p != before {
        let cfg = p.clone();
        if let Some(m) = &mut app.midi {
            m.config = cfg;
        }
    }
    ui.separator();
    ui.small(
        "Bitwig: Settings, Controllers, \"Generic MIDI Keyboard\" with input \"cam-instrument\".\n\
         FL Studio (macOS): enable the IAC driver in Audio MIDI Setup, choose \"Existing port\" and IAC here, \
         then enable the IAC input in FL under Options, MIDI Settings.",
    );
}

fn strings_tab(app: &mut App, ui: &mut egui::Ui) {
    let strings = app.instrument.strings().clone();
    ui.label(format!("{} strings", strings.strings.len()));
    let mut remove = None;
    let mut hovered = None;
    egui::Grid::new("strings").striped(true).show(ui, |ui| {
        for s in &strings.strings {
            ui.label(s.note.name());
            ui.label(format!("{:.0} Hz", s.note.freq()));
            ui.label(format!("length {:.2}", s.length()));
            let b = ui.small_button("Remove");
            if b.hovered() {
                hovered = Some(s.id);
            }
            if b.clicked() {
                remove = Some(s.id);
            }
            ui.end_row();
        }
    });
    app.ui.hovered_string = hovered;
    if let Some(id) = remove {
        let ev = app.instrument.remove(id);
        app.apply_events(ev);
    }
    ui.horizontal(|ui| {
        let n = app.instrument.removed_count();
        if ui
            .add_enabled(n > 0, egui::Button::new(format!("Undo removal ({n})")))
            .clicked()
        {
            app.undo_remove();
        }
        if ui
            .add_enabled(
                !strings.strings.is_empty(),
                egui::Button::new("Remove newest"),
            )
            .clicked()
        {
            app.remove_newest();
        }
    });
    ui.separator();
    if app.ui.strings_file.is_empty() {
        app.ui.strings_file = crate::app::strings_path()
            .map(|p| p.with_file_name("my-strings.toml").display().to_string())
            .unwrap_or_else(|| "strings.toml".into());
    }
    ui.horizontal(|ui| {
        ui.label("File");
        ui.text_edit_singleline(&mut app.ui.strings_file);
    });
    ui.horizontal(|ui| {
        let path = std::path::PathBuf::from(&app.ui.strings_file);
        if ui.button("Save").clicked() {
            match app.instrument.strings().save(&path) {
                Ok(()) => app.notify(format!("Strings saved: {}", path.display())),
                Err(e) => app.notify(format!("Saving failed: {e:#}")),
            }
        }
        if ui.button("Load").clicked() {
            match StringSet::load(&path) {
                Ok(set) => {
                    let ev = app.instrument.set_strings(set);
                    app.apply_events(ev);
                    app.notify("Strings loaded");
                }
                Err(e) => app.notify(format!("Loading failed: {e:#}")),
            }
        }
        if ui.button("Clear all").clicked() {
            app.clear_strings();
        }
    });
    ui.small("Strings are saved automatically and restored on the next start.");
    ui.small(
        "Remove a string with a gesture: hold a fist on it, pull one end out of the picture, \
         or push both ends together. Pinch an end and hold still briefly to move it.",
    );
}

fn tracking_tab(app: &mut App, ui: &mut egui::Ui) {
    let before = app.config.clone();
    if app.ui.cameras.is_empty() && matches!(app.mode, InputMode::Camera) {
        app.ui.cameras = cam_capture::list_cameras();
    }
    let cfg = &mut app.config;
    let cam_name = app
        .ui
        .cameras
        .iter()
        .find(|c| c.index == cfg.camera.index)
        .map(|c| c.name.clone())
        .unwrap_or_else(|| format!("Camera {}", cfg.camera.index));
    egui::ComboBox::from_label("Camera")
        .selected_text(cam_name)
        .show_ui(ui, |ui| {
            for c in &app.ui.cameras {
                ui.selectable_value(&mut cfg.camera.index, c.index, &c.name);
            }
        });
    egui::ComboBox::from_label("Resolution")
        .selected_text(format!("{}×{}", cfg.camera.width, cfg.camera.height))
        .show_ui(ui, |ui| {
            for (w, h) in [(640, 480), (960, 540), (1280, 720), (1920, 1080)] {
                if ui
                    .selectable_label(
                        cfg.camera.width == w && cfg.camera.height == h,
                        format!("{w}×{h}"),
                    )
                    .clicked()
                {
                    cfg.camera.width = w;
                    cfg.camera.height = h;
                }
            }
        });
    ui.add(egui::Slider::new(&mut cfg.camera.fps, 15..=120).text("Frames/s (requested)"));
    ui.separator();
    ui.add(egui::Slider::new(&mut cfg.tracking.players, 1..=2).text("Players"))
        .on_hover_text("With one player, hands of other people and hand-like objects are ignored.");
    egui::ComboBox::from_label("Model")
        .selected_text(match cfg.tracking.model {
            ModelChoice::Auto => "Automatic",
            ModelChoice::Full => "Full (more accurate)",
            ModelChoice::Lite => "Lite (faster)",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut cfg.tracking.model, ModelChoice::Auto, "Automatic");
            ui.selectable_value(
                &mut cfg.tracking.model,
                ModelChoice::Full,
                "Full (more accurate)",
            );
            ui.selectable_value(&mut cfg.tracking.model, ModelChoice::Lite, "Lite (faster)");
        });
    egui::ComboBox::from_label("Inference")
        .selected_text(match cfg.tracking.backend {
            BackendChoice::Auto => "ONNX Runtime, else tract",
            BackendChoice::Tract => "tract only (pure Rust)",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut cfg.tracking.backend,
                BackendChoice::Auto,
                "ONNX Runtime, else tract",
            );
            ui.selectable_value(
                &mut cfg.tracking.backend,
                BackendChoice::Tract,
                "tract only (pure Rust)",
            );
        });
    ui.separator();
    ui.add(
        egui::Slider::new(&mut cfg.tracking.smoothing_min_cutoff, 0.1..=10.0)
            .logarithmic(true)
            .text("Steadiness (smaller = steadier)"),
    );
    ui.add(
        egui::Slider::new(&mut cfg.tracking.smoothing_beta, 0.0..=40.0)
            .text("Response to fast motion"),
    );
    ui.checkbox(
        &mut app.config.tracking.low_light_boost,
        "Brighten dark camera images for tracking",
    );
    app.smoother.params.min_cutoff = app.config.tracking.smoothing_min_cutoff;
    app.smoother.params.beta = app.config.tracking.smoothing_beta;
    let restart = app.config.camera != before.camera
        || app.config.tracking.players != before.tracking.players
        || app.config.tracking.model != before.tracking.model
        || app.config.tracking.backend != before.tracking.backend
        || app.config.tracking.low_light_boost != before.tracking.low_light_boost;
    if restart && matches!(app.mode, InputMode::Camera | InputMode::Image(_)) {
        app.start_input();
    }
    ui.horizontal(|ui| {
        if ui.button("Restart camera").clicked() {
            app.ui.cameras = cam_capture::list_cameras();
            app.start_input();
        }
    });
}
