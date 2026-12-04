//! Bedienoberfläche mit egui: Statuszeile, Notennamen, Hinweise und das
//! Einstellungsfenster.

use cam_audio::Command;
use cam_capture::CameraInfo;
use cam_instrument::{PitchConfig, ScaleKind, StringSet, pitch::NOTE_NAMES};
use cam_midi::MidiTarget;
use cam_render::{Rgb, Scene, ViewTransform};
use egui::{Align2, Color32, FontId, RichText};
use glam::Vec2;

use crate::app::{App, InputMode};
use crate::config::{BackendChoice, ModelChoice};

/// Welche Seite im Einstellungsfenster offen ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Optik,
    Stimmung,
    Spielen,
    Klang,
    Midi,
    Saiten,
    Tracking,
}

/// Zustand, der nur für die Oberfläche gebraucht wird.
#[derive(Default)]
pub struct UiState {
    pub tab: Tab,
    pub midi_ports: Vec<String>,
    pub cameras: Vec<CameraInfo>,
    pub strings_file: String,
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
    if app.show_settings {
        draw_settings(app, ctx);
    }
}

/// Notennamen an den Saiten und Gesten an den Händen.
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
        // Beschriftung am oberen Ende, etwas neben der Saite.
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
            text = format!("{text} (zu kurz)");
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
                ui.small(format!("Quelle: {}", cam.unwrap_or(status.source.clone())));
                if !matches!(app.mode, InputMode::Demo | InputMode::Replay(_)) {
                    ui.small(format!(
                        "Tracking: {} · {:.0} Bilder/s · {:.1} ms",
                        status.backend, status.tracking_fps, status.inference_ms
                    ));
                }
                let gpu = app
                    .gfx
                    .as_ref()
                    .map(|g| g.adapter_name.as_str())
                    .unwrap_or("–");
                ui.small(format!("Grafik: {:.0} Bilder/s · {gpu}", app.fps));
                match (&app.audio, &app.audio_error) {
                    (Some(a), _) => ui.small(format!(
                        "Ton: {} · {} Hz{}",
                        a.device_name,
                        a.sample_rate,
                        a.buffer_frames
                            .map(|b| format!(" · {b} Samples"))
                            .unwrap_or_default()
                    )),
                    (None, Some(e)) => ui.small(
                        RichText::new(format!("Ton: {e}")).color(Color32::from_rgb(255, 140, 120)),
                    ),
                    (None, None) => ui.small("Ton: aus"),
                };
                ui.small(format!("MIDI: {}", app.midi_status));
                ui.small(format!(
                    "Saiten: {} · Hände: {}",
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
            "Mit beiden Händen pinchen (Daumen + Zeigefinger) und auseinanderziehen, um eine Saite zu spannen."
                .into(),
        );
    } else if app.instrument.preview().is_some() {
        lines.push("Loslassen, um die Saite festzusetzen.".into());
    }
    if matches!(app.mode, InputMode::Camera)
        && app.last_frame.hands.is_empty()
        && app
            .input
            .as_ref()
            .is_some_and(|i| i.status.lock().unwrap().error.is_none())
    {
        lines.push("Keine Hand im Bild.".into());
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
                        "Tab: Einstellungen · F: Vollbild · C: Saiten löschen · T: Farbschema · S: Skelett · H: Status · Esc: Ende",
                    )
                    .small()
                    .color(Color32::from_white_alpha(120)),
                );
            });
        });
}

fn draw_settings(app: &mut App, ctx: &egui::Context) {
    let mut open = true;
    egui::Window::new("Einstellungen")
        .open(&mut open)
        .default_width(380.0)
        .default_height(560.0)
        .anchor(Align2::RIGHT_TOP, egui::vec2(-12.0, 12.0))
        .vscroll(true)
        .show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                let tab = &mut app.ui.tab;
                ui.selectable_value(tab, Tab::Optik, "Optik");
                ui.selectable_value(tab, Tab::Stimmung, "Stimmung");
                ui.selectable_value(tab, Tab::Spielen, "Spielgefühl");
                ui.selectable_value(tab, Tab::Klang, "Klang");
                ui.selectable_value(tab, Tab::Midi, "MIDI");
                ui.selectable_value(tab, Tab::Saiten, "Saiten");
                ui.selectable_value(tab, Tab::Tracking, "Tracking");
            });
            ui.separator();
            match app.ui.tab {
                Tab::Optik => visuals_tab(app, ui),
                Tab::Stimmung => pitch_tab(app, ui),
                Tab::Spielen => playing_tab(app, ui),
                Tab::Klang => sound_tab(app, ui),
                Tab::Midi => midi_tab(app, ui),
                Tab::Saiten => strings_tab(app, ui),
                Tab::Tracking => tracking_tab(app, ui),
            }
        });
    if !open {
        app.show_settings = false;
    }
}

fn visuals_tab(app: &mut App, ui: &mut egui::Ui) {
    let names = app.themes.names();
    egui::ComboBox::from_label("Farbschema")
        .selected_text(app.theme().name.clone())
        .show_ui(ui, |ui| {
            for n in names {
                ui.selectable_value(&mut app.config.visual.theme, n.clone(), n);
            }
        });
    let v = &mut app.config.visual;
    ui.checkbox(&mut v.show_skeleton, "Hand-Skelett anzeigen");
    ui.checkbox(&mut v.show_labels, "Notennamen und Gesten anzeigen");
    ui.checkbox(&mut v.show_status, "Statuszeile anzeigen");
    ui.checkbox(&mut v.bloom, "Bloom");
    ui.add(egui::Slider::new(&mut v.particles, 0.0..=3.0).text("Partikelmenge"));
    let mut mirror = app.config.camera.mirror;
    if ui
        .checkbox(&mut mirror, "Gespiegelt (Selfie-Ansicht)")
        .on_hover_text("Wirkt nach Neustart der Kamera")
        .changed()
    {
        app.config.camera.mirror = mirror;
        if matches!(app.mode, InputMode::Camera | InputMode::Image(_)) {
            app.start_input();
        }
    }

    ui.separator();
    ui.label(RichText::new("Farbschema bearbeiten").strong());
    let name = app.config.visual.theme.clone();
    let t = app.themes.get_mut(&name);
    ui.horizontal(|ui| {
        ui.label("Saitenfarben (tief bis hoch)");
        for c in t.strings.colors.iter_mut() {
            ui.color_edit_button_rgb(&mut c.0);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Hände");
        ui.color_edit_button_rgb(&mut t.skeleton.left.0);
        ui.color_edit_button_rgb(&mut t.skeleton.right.0);
        ui.label("Pinch");
        ui.color_edit_button_rgb(&mut t.skeleton.pinch.0);
    });
    ui.horizontal(|ui| {
        ui.label("Funken");
        for c in t.particles.colors.iter_mut() {
            ui.color_edit_button_rgb(&mut c.0);
        }
    });
    ui.horizontal(|ui| {
        ui.label("Hintergrund");
        ui.color_edit_button_rgb(&mut t.background.color.0);
        ui.label("Tönung");
        ui.color_edit_button_rgb(&mut t.background.tint.0);
    });
    ui.add(egui::Slider::new(&mut t.background.brightness, 0.0..=1.0).text("Kamerahelligkeit"));
    ui.add(egui::Slider::new(&mut t.background.desaturate, 0.0..=1.0).text("Entsättigung"));
    ui.add(egui::Slider::new(&mut t.background.tint_amount, 0.0..=1.0).text("Tönung"));
    ui.add(egui::Slider::new(&mut t.background.vignette, 0.0..=1.0).text("Vignette"));
    ui.add(egui::Slider::new(&mut t.strings.intensity, 0.2..=4.0).text("Saiten-Leuchtkraft"));
    ui.add(
        egui::Slider::new(&mut t.strings.width, 0.0005..=0.01)
            .text("Saitenstärke")
            .fixed_decimals(4),
    );
    ui.add(
        egui::Slider::new(&mut t.strings.glow, 0.0..=0.04)
            .text("Saiten-Glühen")
            .fixed_decimals(4),
    );
    ui.add(egui::Slider::new(&mut t.skeleton.intensity, 0.2..=4.0).text("Skelett-Leuchtkraft"));
    ui.add(egui::Slider::new(&mut t.particles.lifetime, 0.2..=4.0).text("Funken-Lebensdauer"));
    ui.add(egui::Slider::new(&mut t.particles.gravity, -1.0..=2.0).text("Schwerkraft"));
    ui.add(egui::Slider::new(&mut t.bloom.intensity, 0.0..=4.0).text("Bloom-Stärke"));
    ui.add(egui::Slider::new(&mut t.bloom.threshold, 0.0..=3.0).text("Bloom-Schwelle"));
    ui.add(egui::Slider::new(&mut t.bloom.radius, 0.2..=2.0).text("Bloom-Radius"));
    let theme = t.clone();
    ui.horizontal(|ui| {
        if ui.button("Als eigenes Farbschema speichern").clicked() {
            match app.themes.save_user(&theme) {
                Ok(p) => app.notify(format!("Gespeichert: {}", p.display())),
                Err(e) => app.notify(format!("Speichern fehlgeschlagen: {e:#}")),
            }
        }
        if ui.button("Zurücksetzen").clicked() {
            app.themes.reload();
        }
    });
    if let Some(dir) = &app.themes.user_dir {
        ui.small(format!(
            "Eigene Farbschemata (TOML) in {} werden beim Speichern sofort geladen.",
            dir.display()
        ));
    }
    for e in &app.themes.errors {
        ui.small(RichText::new(e).color(Color32::from_rgb(255, 140, 120)));
    }
}

fn pitch_tab(app: &mut App, ui: &mut egui::Ui) {
    let mut p: PitchConfig = app.instrument.config.pitch;
    egui::ComboBox::from_label("Grundton")
        .selected_text(NOTE_NAMES[p.root as usize % 12])
        .show_ui(ui, |ui| {
            for (i, n) in NOTE_NAMES.iter().enumerate() {
                ui.selectable_value(&mut p.root, i as u8, *n);
            }
        });
    egui::ComboBox::from_label("Tonleiter")
        .selected_text(p.scale.label())
        .show_ui(ui, |ui| {
            for s in ScaleKind::ALL {
                ui.selectable_value(&mut p.scale, s, s.label());
            }
        });
    ui.checkbox(&mut p.quantize, "Auf Tonleiter einrasten");
    ui.add(egui::Slider::new(&mut p.ref_length, 0.2..=2.0).text("Referenzlänge (Bildhöhen)"));
    ui.add(
        egui::Slider::new(&mut p.ref_midi, 24.0..=72.0)
            .text("Ton bei Referenzlänge")
            .custom_formatter(|v, _| cam_instrument::pitch::note_name(v.round() as u8)),
    );
    let mut min = p.min_midi as f32;
    let mut max = p.max_midi as f32;
    let fmt =
        |v: f64, _: std::ops::RangeInclusive<usize>| cam_instrument::pitch::note_name(v as u8);
    ui.add(
        egui::Slider::new(&mut min, 12.0..=96.0)
            .text("Tiefster Ton")
            .custom_formatter(fmt),
    );
    ui.add(
        egui::Slider::new(&mut max, 12.0..=108.0)
            .text("Höchster Ton")
            .custom_formatter(fmt),
    );
    p.min_midi = min as u8;
    p.max_midi = (max as u8).max(p.min_midi + 1);
    ui.small("Kürzere Saiten klingen höher, wie bei einer echten Saite (Länge halbiert = eine Oktave höher).");
    if p != app.instrument.config.pitch {
        app.config.instrument.pitch = p;
        let ev = app.instrument.set_pitch(p);
        app.apply_events(ev);
    }
}

fn playing_tab(app: &mut App, ui: &mut egui::Ui) {
    let mut c = app.instrument.config.clone();
    ui.label(RichText::new("Anschlag").strong());
    ui.add(
        egui::Slider::new(&mut c.pluck.v_min, 0.0..=10.0).text("Leisester Anschlag (Handgrößen/s)"),
    );
    ui.add(
        egui::Slider::new(&mut c.pluck.v_max, 2.0..=40.0).text("Lautester Anschlag (Handgrößen/s)"),
    );
    ui.add(egui::Slider::new(&mut c.pluck.gamma, 0.3..=2.5).text("Anschlagskurve"));
    ui.horizontal(|ui| {
        let speed = app.last_speed;
        let vel = app.last_velocity;
        ui.label(format!("Letzter Anschlag: {speed:.1} Handgrößen/s"));
        ui.add(
            egui::ProgressBar::new(vel)
                .desired_width(100.0)
                .text(format!("{:.0}", vel * 127.0)),
        );
    });
    ui.horizontal(|ui| {
        if ui
            .button("Als leise festlegen")
            .on_hover_text("Saite sanft zupfen, dann klicken")
            .clicked()
            && app.last_speed > 0.0
        {
            c.pluck.v_min = (app.last_speed * 0.9).min(c.pluck.v_max - 0.5);
        }
        if ui
            .button("Als laut festlegen")
            .on_hover_text("Saite kräftig zupfen, dann klicken")
            .clicked()
            && app.last_speed > 0.0
        {
            c.pluck.v_max = (app.last_speed * 1.05).max(c.pluck.v_min + 0.5);
        }
    });
    ui.label("Zupfende Finger");
    ui.horizontal(|ui| {
        use cam_core::lm;
        for (tip, name) in [
            (lm::THUMB_TIP, "Daumen"),
            (lm::INDEX_TIP, "Zeige"),
            (lm::MIDDLE_TIP, "Mittel"),
            (lm::RING_TIP, "Ring"),
            (lm::PINKY_TIP, "Kleiner"),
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
    ui.add(egui::Slider::new(&mut c.pluck.band, 0.05..=0.8).text("Fangband (Handgrößen)"));
    ui.add(egui::Slider::new(&mut c.pluck.refractory, 0.0..=0.4).text("Sperrzeit (s)"));
    ui.separator();
    ui.label(RichText::new("Saiten").strong());
    ui.checkbox(&mut c.damping, "Ruhige offene Hand dämpft die Saite");
    ui.add(egui::Slider::new(&mut c.delete_hold, 0.2..=3.0).text("Faust halten zum Löschen (s)"));
    ui.add(egui::Slider::new(&mut c.min_length, 0.02..=0.4).text("Kürzeste Saite"));
    ui.add(egui::Slider::new(&mut c.max_strings, 1..=48).text("Höchstens Saiten"));
    ui.separator();
    ui.label(RichText::new("Gesten").strong());
    let mut g = app.gestures.config;
    ui.add(egui::Slider::new(&mut g.pinch_on, 0.1..=0.6).text("Pinch beginnt (Handgrößen)"));
    ui.add(egui::Slider::new(&mut g.pinch_off, 0.15..=0.9).text("Pinch endet (Handgrößen)"));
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
    ui.checkbox(&mut a.enabled, "Eingebauter Klang");
    ui.add(egui::Slider::new(&mut a.volume, 0.0..=1.0).text("Lautstärke"));
    ui.add(egui::Slider::new(&mut a.reverb, 0.0..=1.0).text("Hall"));
    ui.add(egui::Slider::new(&mut a.body, 0.0..=1.0).text("Korpus (Gitarrenresonanz)"));
    egui::ComboBox::from_label("Puffer (Latenz)")
        .selected_text(format!("{} Samples", a.buffer))
        .show_ui(ui, |ui| {
            for b in [64, 128, 256, 512, 1024] {
                ui.selectable_value(&mut a.buffer, b, format!("{b} Samples"));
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
            ui.small(format!("Ausgabe: {} · {} Hz", a.device_name, a.sample_rate));
        }
        (None, Some(e)) => {
            ui.small(RichText::new(e).color(Color32::from_rgb(255, 140, 120)));
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        if ui.button("Neu starten").clicked() {
            app.start_audio();
        }
        if ui.button("Testton").clicked()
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
    ui.small("Tipp: Wer nur über die DAW spielen will, schaltet den eingebauten Klang aus.");
}

fn midi_tab(app: &mut App, ui: &mut egui::Ui) {
    if app.ui.midi_ports.is_empty() {
        app.ui.midi_ports = cam_midi::list_ports();
    }
    let mut target = app.config.midi.target.clone();
    ui.radio_value(&mut target, MidiTarget::Off, "Aus");
    ui.radio_value(
        &mut target,
        MidiTarget::Virtual,
        "Virtueller Port „cam-instrument“ (Bitwig, Linux, macOS)",
    );
    let port_name = match &target {
        MidiTarget::Port(p) => p.clone(),
        _ => String::new(),
    };
    ui.horizontal(|ui| {
        let mut is_port = matches!(target, MidiTarget::Port(_));
        if ui.radio(is_port, "Vorhandener Port").clicked() {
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
        if ui.button("Neu suchen").clicked() {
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
    ui.add(egui::Slider::new(&mut ch, 1..=16).text("Kanal"));
    p.channel = (ch - 1) as u8;
    ui.checkbox(
        &mut p.mpe,
        "MPE (eine Saite pro Kanal, Feinstimmung per Pitch Bend)",
    );
    ui.add(egui::Slider::new(&mut p.note_length, 0.1..=8.0).text("Notenlänge (s)"));
    ui.checkbox(&mut p.brightness_cc, "Zupfposition als CC 74 (Helligkeit)");
    ui.add(egui::Slider::new(&mut p.bend_range, 1.0..=96.0).text("Pitch-Bend-Bereich (Halbtöne)"));
    if *p != before {
        let cfg = p.clone();
        if let Some(m) = &mut app.midi {
            m.config = cfg;
        }
    }
    ui.separator();
    ui.small(
        "Bitwig: Settings, Controllers, „Generic MIDI Keyboard“ mit Eingang „cam-instrument“.\n\
         FL Studio (macOS): Im Audio-MIDI-Setup den IAC-Treiber aktivieren, hier „Vorhandener Port“ und IAC wählen, \
         in FL unter Options, MIDI Settings den IAC-Eingang aktivieren.",
    );
}

fn strings_tab(app: &mut App, ui: &mut egui::Ui) {
    let strings = app.instrument.strings().clone();
    ui.label(format!("{} Saiten", strings.strings.len()));
    let mut remove = None;
    egui::Grid::new("strings").striped(true).show(ui, |ui| {
        for s in &strings.strings {
            ui.label(s.note.name());
            ui.label(format!("{:.0} Hz", s.note.freq()));
            ui.label(format!("Länge {:.2}", s.length()));
            if ui.small_button("Entfernen").clicked() {
                remove = Some(s.id);
            }
            ui.end_row();
        }
    });
    if let Some(id) = remove {
        let mut set = strings.clone();
        set.remove(id);
        let ev = app.instrument.set_strings(set);
        app.apply_events(ev);
    }
    ui.separator();
    if app.ui.strings_file.is_empty() {
        app.ui.strings_file = crate::app::strings_path()
            .map(|p| p.with_file_name("meine-saiten.toml").display().to_string())
            .unwrap_or_else(|| "saiten.toml".into());
    }
    ui.horizontal(|ui| {
        ui.label("Datei");
        ui.text_edit_singleline(&mut app.ui.strings_file);
    });
    ui.horizontal(|ui| {
        let path = std::path::PathBuf::from(&app.ui.strings_file);
        if ui.button("Speichern").clicked() {
            match app.instrument.strings().save(&path) {
                Ok(()) => app.notify(format!("Saiten gespeichert: {}", path.display())),
                Err(e) => app.notify(format!("Speichern fehlgeschlagen: {e:#}")),
            }
        }
        if ui.button("Laden").clicked() {
            match StringSet::load(&path) {
                Ok(set) => {
                    let ev = app.instrument.set_strings(set);
                    app.apply_events(ev);
                    app.notify("Saiten geladen");
                }
                Err(e) => app.notify(format!("Laden fehlgeschlagen: {e:#}")),
            }
        }
        if ui.button("Alle löschen").clicked() {
            app.clear_strings();
        }
    });
    ui.small("Saiten werden beim Beenden automatisch gesichert und beim nächsten Start wiederhergestellt.");
    ui.small("Faust auf eine Saite halten löscht sie. Ein Ende mit Pinch greifen verschiebt es.");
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
        .unwrap_or_else(|| format!("Kamera {}", cfg.camera.index));
    egui::ComboBox::from_label("Kamera")
        .selected_text(cam_name)
        .show_ui(ui, |ui| {
            for c in &app.ui.cameras {
                ui.selectable_value(&mut cfg.camera.index, c.index, &c.name);
            }
        });
    egui::ComboBox::from_label("Auflösung")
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
    ui.add(egui::Slider::new(&mut cfg.camera.fps, 15..=120).text("Bilder/s (Wunsch)"));
    ui.separator();
    ui.add(egui::Slider::new(&mut cfg.tracking.max_hands, 1..=4).text("Höchstens Hände"));
    egui::ComboBox::from_label("Modell")
        .selected_text(match cfg.tracking.model {
            ModelChoice::Auto => "Automatisch",
            ModelChoice::Full => "Voll (genauer)",
            ModelChoice::Lite => "Leicht (schneller)",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut cfg.tracking.model, ModelChoice::Auto, "Automatisch");
            ui.selectable_value(&mut cfg.tracking.model, ModelChoice::Full, "Voll (genauer)");
            ui.selectable_value(
                &mut cfg.tracking.model,
                ModelChoice::Lite,
                "Leicht (schneller)",
            );
        });
    egui::ComboBox::from_label("Rechenwerk")
        .selected_text(match cfg.tracking.backend {
            BackendChoice::Auto => "ONNX Runtime, sonst tract",
            BackendChoice::Tract => "nur tract (reines Rust)",
        })
        .show_ui(ui, |ui| {
            ui.selectable_value(
                &mut cfg.tracking.backend,
                BackendChoice::Auto,
                "ONNX Runtime, sonst tract",
            );
            ui.selectable_value(
                &mut cfg.tracking.backend,
                BackendChoice::Tract,
                "nur tract (reines Rust)",
            );
        });
    ui.separator();
    ui.add(
        egui::Slider::new(&mut cfg.tracking.smoothing_min_cutoff, 0.1..=10.0)
            .logarithmic(true)
            .text("Ruhe (kleiner = ruhiger)"),
    );
    ui.add(
        egui::Slider::new(&mut cfg.tracking.smoothing_beta, 0.0..=40.0)
            .text("Reaktion bei schneller Bewegung"),
    );
    app.smoother.params.min_cutoff = app.config.tracking.smoothing_min_cutoff;
    app.smoother.params.beta = app.config.tracking.smoothing_beta;
    let restart = app.config.camera != before.camera
        || app.config.tracking.max_hands != before.tracking.max_hands
        || app.config.tracking.model != before.tracking.model
        || app.config.tracking.backend != before.tracking.backend;
    if restart && matches!(app.mode, InputMode::Camera | InputMode::Image(_)) {
        app.start_input();
    }
    ui.horizontal(|ui| {
        if ui.button("Kamera neu starten").clicked() {
            app.ui.cameras = cam_capture::list_cameras();
            app.start_input();
        }
    });
}
