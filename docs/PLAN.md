# cam-instrument: Architektur- und Umsetzungsplan

Stand: 4. Dezember 2026 · Status: Entwurf zur Abstimmung, noch keine Implementierung

## 1. Ziel in einem Absatz

Ein Musikinstrument in Rust für macOS und Linux. Die Webcam filmt eine oder mehrere Hände, ein neuronales Handtracking liefert pro Hand 21 Gelenkpunkte, die als Skelett über dem (gespiegelten) Kamerabild sichtbar sind. Greift man mit beiden Händen per Pinch-Geste (Daumen an Zeigefinger) in die Luft und zieht die Hände auseinander, spannt sich zwischen ihnen eine Saite auf. Lässt man los, bleibt die Saite an dieser Stelle im Bild hängen. Ihre Länge bestimmt die Tonhöhe (lang = tief). Fährt ein Finger durch eine Saite, wird sie gezupft: Lautstärke und Klangfarbe hängen wie bei einer Akustikgitarre von der Zupfgeschwindigkeit ab. Mehrere Saiten klingen gleichzeitig. Jeder Anschlag geht außerdem als MIDI an einen virtuellen Port, damit Bitwig oder FL Studio mitspielen können. Die Optik ist über Farbschemata anpassbar und nutzt Partikel und Bloom.

## 2. Leitentscheidungen

| Thema | Entscheidung | Begründung |
|---|---|---|
| Handtracking | MediaPipe-Hands-Modelle (Palm Detection + Hand Landmark) als ONNX, ausgeführt mit `ort` (ONNX Runtime) | Bewährte Modelle, 21 3D-Landmarks, Apache-2.0, schnell genug für Echtzeit auf CPU, CoreML auf dem Mac |
| Fallback-Inferenz | `tract-onnx` (reines Rust) hinter demselben Trait | Kein nativer Build-Ärger, gut für CI und Linux-Systeme ohne passende ORT-Binaries |
| Kamera | `nokhwa` (AVFoundation / V4L2) | Ein API für beide Plattformen |
| Grafik | `wgpu` + `winit`, eigene WGSL-Shader, `egui` für Einstellungen | Metal auf macOS, Vulkan auf Linux, Compute-Shader für Partikel, HDR für Bloom |
| Klang | Eigene Karplus-Strong-Engine (erweitert nach Jaffe/Smith) über `cpal` | Physikalisch plausibler Gitarrenklang, sehr günstig, volle Kontrolle über Anschlagsdynamik |
| MIDI | `midir` mit virtuellem Ausgang, alternativ Verbindung zu einem bestehenden Port (z. B. IAC-Bus) | Virtuelle Ports gehen auf macOS und Linux, IAC als Ausweichweg für FL Studio |
| Struktur | Cargo-Workspace mit kleinen, testbaren Crates | Logik (Gesten, Saiten, Zupf-Erkennung) ohne Kamera und GPU testbar |
| Testbarkeit | Aufnahme und Wiedergabe von Landmark-Streams | Gestenerkennung und Zupf-Erkennung lassen sich deterministisch tunen und testen |

## 3. Gesamtarchitektur

### 3.1 Threads und Datenfluss

```
┌────────────┐  neuestes Bild   ┌──────────────┐  HandFrame   ┌───────────────────┐
│  Capture   │ ───────────────▶ │   Vision     │ ───────────▶ │  Interaktion      │
│  (nokhwa)  │  triple_buffer   │ (ort/tract)  │  crossbeam   │  (Main/Logic-Tick)│
└────────────┘                  └──────────────┘              │  Gesten, Saiten,  │
      │ Kamerabild (Textur-Upload)                            │  Zupf-Erkennung   │
      ▼                                                       └───────┬───────────┘
┌──────────────────────────────────────────────┐         PluckEvent  │  Saiten-Snapshot
│  Render (wgpu, Main-Thread mit winit)        │ ◀───────────────────┤
│  Kamera · Saiten · Skelett · Partikel · Bloom│                     │
└──────────────────────────────────────────────┘                     ▼
                         ▲ Schwingungs-Energie        ┌──────────────┴──────────┐
                         └─────────────────────────── │ Audio (cpal, RT-Thread) │
                                (atomics)             │ Karplus-Strong-Stimmen  │
                                                      └─────────────────────────┘
                                                      ┌─────────────────────────┐
                                     PluckEvent ────▶ │ MIDI (midir, eigener    │
                                                      │ Thread, Note-Off-Timer) │
                                                      └─────────────────────────┘
```

* **Capture-Thread** liest Frames so schnell die Kamera liefert. Ein Triple-Buffer (`triple_buffer`) sorgt dafür, dass Vision und Render immer das neueste Bild bekommen und nie auf alte Frames warten (Latest-Frame-wins, kein Rückstau).
* **Vision-Thread** führt die Netze aus und schickt pro verarbeitetem Frame ein `HandFrame` mit Zeitstempel des Kamerabilds.
* **Interaktion** läuft im Main-Thread als fester Logik-Schritt pro eingehendem `HandFrame`. Hier sitzen Filter, Gesten, Saiten-Zustandsmaschine und Zupf-Erkennung. Das ist reine Logik ohne I/O.
* **Audio** ist ein Echtzeit-Callback von `cpal`. Kommunikation nur über eine lock-freie SPSC-Queue (`rtrb`), keine Allokation und keine Locks im Callback (in Debug-Builds mit `assert_no_alloc` geprüft).
* **MIDI** bekommt dieselben `PluckEvent`s über einen Channel und kümmert sich um Note-On, Note-Off nach Abklingzeit und optional MPE.
* **Render** zeichnet mit Bildschirmfrequenz und interpoliert Skelett und Saiten-Animation zwischen Tracking-Frames.

### 3.2 Zentrale Datentypen (Skizze)

```rust
/// Normierte Bildschirmkoordinaten: (0,0) oben links, (1,1) unten rechts,
/// bereits gespiegelt (Selfie-Ansicht). z ist relative Tiefe aus dem Modell.
pub type P3 = glam::Vec3;

pub struct Hand {
    pub id: HandId,              // stabil über Frames
    pub handedness: Handedness,  // Left / Right (nach Spiegelung korrigiert)
    pub landmarks: [P3; 21],     // MediaPipe-Topologie
    pub score: f32,
}

pub struct HandFrame {
    pub capture_ts: Instant,     // Zeitpunkt der Belichtung (so gut bekannt)
    pub hands: SmallVec<[Hand; 4]>,
}

pub struct Saite {
    pub id: SaitenId,
    pub a: Vec2, pub b: Vec2,    // Endpunkte in normierten Koordinaten
    pub note: Note,              // MIDI-Note + Cent-Abweichung
    pub farbe_idx: u8,
}

pub struct PluckEvent {
    pub saite: SaitenId,
    pub t: f32,                  // Position entlang der Saite 0..1
    pub velocity: f32,           // 0..1, bereits kalibriert
    pub richtung: f32,           // ±1, von welcher Seite gezupft
    pub ts: Instant,
}
```

## 4. Kamera

* **Crate:** `nokhwa` 0.10.x mit `input-native` (AVFoundation auf macOS, V4L2 auf Linux).
* **Format:** 640×480 oder 1280×720 bei möglichst **60 fps**. Für das Tracking reicht niedrige Auflösung, wichtiger sind hohe Bildrate und kurze Belichtungszeit gegen Bewegungsunschärfe beim Zupfen.
* **Pixelformat:** Bevorzugt NV12/YUYV roh übernehmen. Die Umrechnung nach RGB passiert für die Anzeige im Shader. Für die Netze wird nur der benötigte Ausschnitt auf CPU konvertiert und skaliert (`fast_image_resize`). MJPEG nur als Fallback, weil das Dekodieren CPU kostet.
* **Spiegelung:** Das Bild wird gespiegelt angezeigt, alle Koordinaten leben im gespiegelten Raum. Die Händigkeit aus dem Modell wird entsprechend getauscht.
* **macOS-Berechtigung:** Kamerazugriff braucht eine Freigabe. Im Terminal-Betrieb fragt macOS für das Terminal, für ein gebündeltes `.app` ist `NSCameraUsageDescription` in der `Info.plist` Pflicht (`cargo-bundle` oder `cargo-packager`).
* **Linux:** Nutzer braucht Zugriff auf `/dev/video*` (Gruppe `video`).
* **Plan B**, falls `nokhwa` bei einem Gerät hakt: Linux direkt mit `v4l`, macOS direkt mit `objc2-av-foundation`. Die Kamera sitzt deshalb hinter einem eigenen Trait `FrameSource`, der auch die Wiedergabe von Videodateien für Tests abdeckt.

## 5. Handtracking

### 5.1 Optionen im Vergleich

| Option | Vorteile | Nachteile | Urteil |
|---|---|---|---|
| **`ort`** (ONNX Runtime 2.0, RC) + MediaPipe-ONNX | Sehr schnell, CoreML-EP auf macOS, CUDA/TensorRT auf Linux möglich, ausgereift | Native Bibliothek, 2.0 noch Release Candidate, Binärgröße | **Primär** |
| **`tract-onnx`** + MediaPipe-ONNX | Reines Rust, einfacher Build, gut für CI | Nur CPU, etwas langsamer, nicht jeder Operator | **Fallback** (Feature-Flag) |
| `candle` | Reines Rust, GPU via Metal | Modelle müssten nachgebaut werden | Nein |
| `mediapipe-rs` (WasmEdge) | Fertige Pipeline | Braucht WasmEdge-Runtime | Nein |
| `opencv`-Crate mit DNN | Viele Hilfsfunktionen | Riesige native Abhängigkeit | Nein |
| Python-MediaPipe als Sidecar (UDP/OSC) | Schnellster Prototyp | Zwei Laufzeiten, nicht „Rust“ | Nur als Notnagel |

### 5.2 Modelle

* **Palm Detection** (192×192, SSD mit Ankern) und **Hand Landmark full** (224×224, 21 Punkte in 3D, Händigkeit, Präsenz-Score).
* Quellen für ONNX-Konvertierungen: OpenCV Zoo auf Hugging Face (`palm_detection_mediapipe`, `handpose_estimation_mediapipe`), Luxonis Model Zoo, PINTO Model Zoo. Lizenz jeweils Apache-2.0. Die int8-Varianten liefern laut OpenCV Zoo teils ungültige Ergebnisse, daher fp32/fp16 verwenden.
* Modelle werden **nicht** ins Repo eingecheckt, sondern per Skript (`xtask fetch-models`) mit SHA-256-Prüfung geladen.

### 5.3 Pipeline (wie MediaPipe, in Rust nachgebaut)

1. **Palm Detection** nur, wenn nötig: beim Start, wenn weniger Hände getrackt werden als erlaubt, und sonst etwa alle 10 Frames. Dekodieren der Anker, Weighted-NMS.
2. **ROI-Berechnung:** Aus Handfläche bzw. vorherigen Landmarks ein gedrehtes, vergrößertes Rechteck. Affine Warp in 224×224 (eigene bilineare Warp-Funktion, später optional als Compute-Shader).
3. **Landmark-Modell** pro Hand, liefert 21 Punkte. Rücktransformation ins Bild.
4. **Tracking ohne Detektor:** Die ROI des nächsten Frames kommt aus den aktuellen Landmarks. Fällt der Präsenz-Score unter eine Schwelle, ist die Hand verloren und der Detektor läuft wieder.
5. **IDs:** Zuordnung neuer zu bestehenden Händen per Greedy-Matching über Handgelenk-Position und Händigkeit. IDs bleiben stabil, solange eine Hand nicht länger als ~150 ms verschwindet.
6. **Mehrere Hände:** Standard 2, konfigurierbar bis 4 (zwei Personen). Die Landmark-Inferenzen mehrerer Hände laufen als Batch.

Erwartete Laufzeit pro Frame (zu messen in Meilenstein 2): Landmark-Modell im einstelligen Millisekundenbereich pro Hand auf einem aktuellen Mac (CoreML) bzw. moderner x86-CPU. Ziel: gesamte Vision-Stufe unter 12 ms bei zwei Händen.

### 5.4 Glättung

* **One-Euro-Filter** pro Landmark-Koordinate. Er glättet stark bei ruhiger Hand und kaum bei schneller Bewegung, genau richtig für dieses Instrument.
* Zwei Ausgaben: **geglättet** für Anzeige und Gesten, **gering gefiltert** für die Zupf-Erkennung (dort zählt Latenz mehr als Ruhe).

### 5.5 Gestenerkennung

Regelbasiert auf den Landmarks, alle Abstände normiert auf die Handgröße (Handgelenk → Mittelfinger-Grundgelenk), damit der Abstand zur Kamera egal ist.

| Geste | Erkennung | Verwendung |
|---|---|---|
| **Pinch** | Abstand Daumenspitze (4) ↔ Zeigefingerspitze (8) < 0,25 Handgrößen, Lösen erst > 0,40 (Hysterese), mindestens 2 Frames stabil | Saite aufspannen, Endpunkt verschieben |
| **Offene Hand** | Alle Finger gestreckt (Winkel an PIP/DIP) | Saite abdämpfen, wenn die Handfläche auf der Saite liegt |
| **Faust** | Alle Fingerspitzen nahe Handfläche | 1 s auf einer Saite halten = Saite löschen |
| **Zeigen** | Nur Zeigefinger gestreckt | Bevorzugter Zupf-Finger (konfigurierbar) |
| **Daumen hoch** | Daumen gestreckt nach oben, Rest gebeugt | Einstellungs-Overlay ein/aus |

Später optional: ein kleiner Klassifikator (MLP, ebenfalls ONNX) auf aufgezeichneten Landmarks für weitere Gesten. Die Regel-Variante reicht für den Start und ist erklärbar.

## 6. Saiten aufspannen

### 6.1 Zustandsmaschine

```
            beide Hände pinchen,
            Abstand der Pinch-Punkte < 0,08
   Idle ───────────────────────────────▶ Spannen
    ▲                                     │  Endpunkte folgen den Pinch-Punkten,
    │                                     │  Note wird live angezeigt
    │   Länge < Minimum oder              │
    │   Abbruch (Hand verloren > 300 ms)  │ eine Hand löst Pinch
    └─────────────────────────────────────┤
                                          ▼
                                     Festgesetzt ──▶ Saite wird in die Liste übernommen
```

* **Start:** Beide Pinch-Punkte müssen nah beieinander beginnen (die Saite wird „aus einem Punkt herausgezogen“). Das verhindert, dass zwei zufällig pinchende Hände eine Saite erzeugen.
* **Während des Spannens** wird die Saite gezeichnet, leicht vibrierend, mit Notenname und optional Einrast-Feedback, sobald die Länge auf einen Skalenton fällt.
* **Loslassen:** Sobald eine Hand den Pinch löst, wird die Saite mit den letzten stabilen Endpunkten (Mittel der letzten 3 Frames vor dem Lösen, damit das Loslassen die Saite nicht verzieht) festgesetzt.
* **Bearbeiten:** Pinch in der Nähe eines bestehenden Endpunkts greift diesen und verschiebt ihn, die Tonhöhe ändert sich mit. Faust auf Saite für 1 s löscht sie. Ein „Alles löschen“ gibt es im Overlay.
* **Schweben:** Saiten sind in normierten Bildschirmkoordinaten gespeichert und bleiben dort stehen, egal wie sich Person oder Kamera bewegen. Saiten-Sets lassen sich speichern und laden (TOML).

### 6.2 Länge → Tonhöhe

Wie bei einer echten Saite gilt f ∝ 1/L: halbe Länge = eine Oktave höher.

* `f = f_ref · (L_ref / L)` mit L als Länge in normierten Einheiten (bezogen auf die Bilddiagonale).
* Voreinstellung: L = 1,0 entspricht E2 (82,4 Hz), L = 0,125 entspricht E5. Das ergibt drei Oktaven auf natürlichem Weg.
* **Quantisierung** auf eine wählbare Skala (chromatisch, Dur, Moll, Pentatonik, Dorisch …) und Grundton. Optional frei (unquantisiert), dann wird die Abweichung als Pitch Bend gesendet.
* Mindestlänge 0,06, damit keine winzigen Saiten entstehen.

## 7. Zupf-Erkennung

### 7.1 Prinzip

Jede Saite ist ein 2D-Segment. Für jede Fingerspitze (standardmäßig Zeigefinger und Mittelfinger beider Hände, konfigurierbar bis alle fünf) wird pro Frame der **vorzeichenbehaftete Abstand** zur Saite und die **Projektion t** auf die Saite berechnet.

1. **Kontakt:** Kommt eine Fingerspitze näher als ein Fangband (z. B. 0,15 Handgrößen) und liegt t in [0,02; 0,98], „greift“ sie die Saite. Die Saite wird visuell mitgezogen (Auslenkung folgt dem Finger).
2. **Auslösung:** Wechselt das Vorzeichen (Finger ist durch die Saite durch) oder überschreitet die Auslenkung ein Maximum, schnappt die Saite los: **PluckEvent**.
3. **Durchschuss zwischen Frames:** Bei schnellen Bewegungen kann der Finger zwischen zwei Frames komplett durch die Saite springen. Deshalb wird zusätzlich geprüft, ob das Bewegungssegment (Position alt → neu) die Saite schneidet. Der Schnittpunkt liefert t.
4. **Sperrzeit:** Pro Paar (Finger, Saite) 80 ms Refraktärzeit, und ein erneutes Zupfen erst, nachdem der Finger das Fangband verlassen hat. Das verhindert Doppeltrigger durch Tracking-Zittern.
5. **Pinch-Hände zupfen nicht:** Eine Hand, die gerade spannt oder einen Endpunkt hält, ist von der Zupf-Erkennung ausgenommen.

### 7.2 Geschwindigkeit

* Geschwindigkeit = Komponente der Fingerspitzen-Geschwindigkeit **senkrecht** zur Saite, in Handgrößen pro Sekunde (unabhängig vom Kameraabstand), berechnet aus dem gering gefilterten Signal über die letzten 2 bis 3 Frames mit echten Zeitstempeln.
* Normierung: `v_norm = clamp((v − v_min) / (v_max − v_min), 0, 1)` mit Kalibrierwerten. Ein kurzer **Kalibriermodus** („zupfe 5× sanft, 5× kräftig“) setzt v_min und v_max.
* Anschlagskurve: `velocity = v_norm^γ` mit einstellbarem γ (Standard 0,8).

## 8. Klangerzeugung (Akustikgitarre)

### 8.1 Stimme: erweitertes Karplus-Strong

Pro Saite eine Stimme (wie bei einer echten Gitarre: neues Zupfen regt dieselbe schwingende Saite neu an, statt eine zweite Stimme zu starten).

```
Anregung ──▶ [Zupf-Position-Kammfilter] ──▶ (+) ──▶ Verzögerungsleitung (N Samples) ──┬──▶ Ausgang
 (Rauschen,                                   ▲                                       │
  tiefpass-                                   └── Allpass (Feinstimmung) ◀── Verlust- ◀┘
  gefiltert)                                                                   filter
```

* **Anregung:** Kurzer Rauschimpuls (Länge ≈ eine Periode), durch einen Tiefpass geformt, dessen Grenzfrequenz mit der Velocity steigt.
* **Zupf-Position:** Kammfilter mit Verzögerung `t · N` erzeugt die typischen fehlenden Obertöne. Zupfen nahe am Ende (t klein) klingt hell und dünn, in der Mitte weich und rund.
* **Verlustfilter:** Einpoliger Tiefpass in der Schleife, Abklingzeit abhängig von der Tonhöhe (tiefe Saiten klingen länger).
* **Feinstimmung:** Fraktionale Verzögerung über einen Allpass erster Ordnung, damit hohe Töne sauber stimmen.
* **Korpus:** Drei bis vier Resonanzfilter (etwa 100, 200, 400 Hz) oder eine kurze Impulsantwort eines Gitarrenkorpus per Faltung. Danach ein leichter Hall.
* **Stereo:** Panorama aus der x-Position der Saitenmitte.
* **Dämpfen:** Offene Handfläche auf der Saite erhöht den Verlust der Schleife stark (die Saite verstummt) und erzeugt bei MIDI ein Note-Off.

### 8.2 Velocity → Lautstärke und Klangfarbe

| Parameter | Leise gezupft | Kräftig gezupft |
|---|---|---|
| Amplitude | `velocity^1,5`, leise | laut, mit sanfter Sättigung (tanh) gegen Clipping |
| Anregungs-Tiefpass | ~800 Hz, dumpf | ~9 kHz, brillant |
| Schleifen-Tiefpass | etwas dunkler | etwas heller (mehr Obertöne halten länger) |
| Tonhöhe | — | kurzes Hochziehen um wenige Cent, das in ~50 ms zurückfällt (Saitenspannung bei großer Auslenkung) |

Das entspricht dem Verhalten einer echten Akustikgitarre: Härtere Anschläge sind nicht nur lauter, sondern deutlich obertonreicher.

### 8.3 Engine

* **Crate:** `cpal` 0.18.x, Puffer 128 bis 256 Frames bei 48 kHz (2,7 bis 5,3 ms).
* **Polyphonie:** Bis zu 24 Saiten gleichzeitig klingend, jede mit eigener Stimme. Bei Überlauf wird die leiseste Stimme gestohlen.
* **Befehle** (`Pluck`, `Damp`, `SetPitch`, `AddString`, `RemoveString`) über `rtrb`. Die Engine meldet pro Saite die aktuelle Schwingungsenergie über Atomics zurück, damit der Renderer die Saite passend schwingen lässt.
* **Eigenständig:** Der interne Klang lässt sich abschalten, wenn nur MIDI gewünscht ist.

## 9. MIDI-Ausgang

### 9.1 Umsetzung

* **Crate:** `midir` 0.11.x. Auf macOS (CoreMIDI) und Linux (ALSA-Sequencer, mit PipeWire automatisch weitergereicht) wird ein **virtueller Ausgang** „cam-instrument“ angelegt (`VirtualOutput::create_virtual`).
* **Alternativ** verbindet sich die App mit einem vorhandenen Port, z. B. „IAC-Treiber Bus 1“ auf macOS. Die Auswahl erfolgt im Overlay.
* **Nachrichten:**
  * Zupfen → Note-On mit Velocity (1 bis 127 aus `velocity`).
  * Note-Off nach einstellbarer Haltezeit, beim Dämpfen oder vor einem erneuten Note-On derselben Saite.
  * Optional CC 74 (Brillanz) aus der Zupf-Position.
  * Unquantisierte Saiten: Pitch Bend vor dem Note-On.
* **Kanäle:** Standard alles auf Kanal 1. **MPE-Modus** optional: jede Saite auf eigenem Kanal (2 bis 16), damit Pitch Bend und Timbre pro Saite getrennt sind.

### 9.2 DAW-Anbindung

* **Bitwig Studio** (macOS und Linux nativ): Der virtuelle Port erscheint als MIDI-Eingang, anlegen als „Generic Keyboard“ bzw. MPE-Controller. Erwartet problemlos.
* **FL Studio auf macOS:** Es gibt Berichte, dass FL Studio auf dem Mac von Apps erzeugte virtuelle Ports zwar anzeigt, aber keine Daten empfängt, während IAC-Busse funktionieren. Darum ist der IAC-Weg von Anfang an eingeplant: In „Audio-MIDI-Setup“ den IAC-Treiber aktivieren, in cam-instrument „IAC-Treiber Bus 1“ wählen, in FL Studio diesen Eingang aktivieren. Wird in Meilenstein 6 mit der aktuellen FL-Version verifiziert.
* **FL Studio auf Linux:** Es gibt keine native Linux-Version. Unter Wine sieht FL Studio ALSA-MIDI-Geräte über Wines ALSA-Treiber, also auch den virtuellen Port. Das ist ungetestet und wird als „Best Effort“ behandelt, die Empfehlung auf Linux bleibt Bitwig.
* Windows ist kein Ziel. Dort gäbe es keine virtuellen Ports über `midir` (loopMIDI wäre nötig).

## 10. Grafik

### 10.1 Render-Pipeline (wgpu)

Alles wird in ein **HDR-Ziel** (`Rgba16Float`) gezeichnet, danach Bloom und Tonemapping.

1. **Kamerahintergrund:** YUV-Textur, Umrechnung im Fragment-Shader, Spiegelung. Pro Farbschema abdunkeln, entsättigen oder einfärben, damit die Effekte leuchten.
2. **Saiten:** Als Dreiecksstreifen mit ~64 Segmenten. Der Vertex-Shader berechnet die Auslenkung als Summe der ersten Schwingungsmoden (Amplitude aus der Audio-Energie, Form aus der Zupf-Position). Beim Greifen folgt die Saite als Knick dem Finger. Kern hell, Rand weich (SDF), Farbe nach Tonhöhe aus dem Schema. Notenname als kleines Label.
3. **Handskelett:** 21 Gelenke als instanzierte Kreise (SDF), 20 Knochen als Linien. Farbe nach Hand und Zustand: Pinch leuchtet auf, die zupfenden Fingerspitzen haben einen Schweif.
4. **Partikel:** GPU-Partikelsystem mit Compute-Shader (Storage-Buffer, z. B. 64 000 Partikel, Ringpuffer zum Spawnen). Beim Zupfen sprühen Funken am Kontaktpunkt, Anzahl und Tempo nach Velocity. Beim Spannen rieseln Partikel entlang der Saite. Additive Mischung.
5. **Bloom:** Helligkeitsschwelle mit weichem Knie, Downsample-Kette über 5 bis 6 Mip-Stufen (13-Tap-Filter), Upsample mit Tent-Filter und Aufaddieren (Verfahren aus „Next Generation Post Processing in Call of Duty: Advanced Warfare“). Stärke und Schwelle pro Schema.
6. **Komposit:** Tonemapping (ACES oder AgX), optional Vignette und leichte chromatische Aberration, dann ins Swapchain-Format.
7. **UI:** `egui` über `egui-wgpu` und `egui-winit` als Overlay: Kamera, Farbschema, Skala, Grundton, MIDI-Port, Empfindlichkeit, Kalibrierung, FPS- und Latenzanzeige.

### 10.2 Farbschemata

Schemata sind TOML-Dateien in `themes/`, werden beim Start geladen und bei Änderung live neu geladen (`notify`).

```toml
name = "Neon"
background = { tint = "#0a0420", dim = 0.65, desaturate = 0.8 }
strings = { gradient = ["#00f0ff", "#ff00e5", "#ffe600"], core_intensity = 4.0 }
skeleton = { left = "#38ffb0", right = "#ff6a3d", joint_radius = 0.006 }
particles = { palette = ["#ffffff", "#00f0ff", "#ff00e5"], lifetime = 1.2, gravity = 0.15 }
bloom = { threshold = 1.0, knee = 0.5, intensity = 0.9 }
```

Mitgelieferte Schemata: **Neon**, **Aurora** (Grün/Violett), **Lagerfeuer** (Bernstein/Rot, warm, an eine Akustikgitarre angelehnt), **Eis** (Blau/Weiß), **Mono** (zurückhaltend, ohne Bloom, für schwächere Rechner).

## 11. Projektstruktur

```
cam-instrument/
├── Cargo.toml                 # Workspace
├── crates/
│   ├── capture/               # FrameSource-Trait, nokhwa-Backend, Video-Datei-Backend
│   ├── vision/                # InferenceBackend-Trait (ort, tract), Palm Detection,
│   │                          # ROI/Warp, Landmarks, Hand-IDs, One-Euro-Filter
│   ├── gesture/               # Gesten aus Landmarks, Pinch mit Hysterese
│   ├── instrument/            # Saiten, Spann-Zustandsmaschine, Tonhöhe, Skalen,
│   │                          # Zupf-Erkennung, Velocity-Kalibrierung (reine Logik)
│   ├── audio/                 # Karplus-Strong, Korpus, Hall, Stimmen, cpal-Ausgabe
│   ├── midi/                  # midir, Port-Wahl, Note-Off-Planung, MPE
│   ├── render/                # wgpu-Pipelines, Bloom, Partikel, Themes
│   │   └── shaders/           # *.wgsl
│   └── app/                   # Binary: Threads verdrahten, egui, Konfiguration
├── themes/                    # *.toml
├── models/                    # nur .gitignore, Modelle per xtask geladen
├── recordings/                # aufgezeichnete Landmark-Streams für Tests
├── xtask/                     # fetch-models, bundle-macos, record/replay
└── docs/
    └── PLAN.md
```

`instrument` und `gesture` hängen weder von Kamera noch GPU noch Audio ab. Damit sind sie mit Unit-Tests und mit aufgezeichneten Landmark-Streams vollständig testbar.

## 12. Abhängigkeiten

Versionen sind der Stand der Recherche (Dezember 2026) und werden beim Projekt-Setup gegen crates.io geprüft und gepinnt.

| Zweck | Crate | Version (ca.) |
|---|---|---|
| Kamera | `nokhwa` (`input-native`) | 0.10.x |
| Inferenz primär | `ort` (`download-binaries`, CoreML-EP auf macOS) | 2.0.0-rc.13 (ONNX Runtime 1.28) |
| Inferenz Fallback | `tract-onnx` | aktuell |
| Bildverarbeitung | `fast_image_resize`, `image` | aktuell |
| Mathe | `glam`, `smallvec` | aktuell |
| Fenster | `winit` | 0.30.x (0.31 ist noch Beta) |
| GPU | `wgpu`, `bytemuck` | 30.x oder neuer, abgestimmt auf `egui-wgpu` |
| UI | `egui`, `egui-wgpu`, `egui-winit` | passend zu `wgpu` |
| Audio | `cpal`, `rtrb`, `assert_no_alloc` (Debug) | cpal 0.18.x |
| MIDI | `midir` | 0.11.x |
| Threads | `crossbeam-channel`, `triple_buffer`, `arc-swap` | aktuell |
| Konfiguration | `serde`, `toml`, `directories`, `notify` | aktuell |
| Diagnose | `tracing`, `tracing-subscriber`, `anyhow`, `thiserror` | aktuell |

## 13. Latenzbudget

Für ein Saiteninstrument ist Latenz das wichtigste Qualitätsmerkmal. Ziel: **unter 60 ms** von der Fingerbewegung bis zum Ton.

| Stufe | Ziel |
|---|---|
| Kamera-Belichtung bis Frame im Speicher (60 fps) | 17 bis 30 ms |
| Vision (2 Hände) | ≤ 12 ms |
| Logik und Zupf-Erkennung | < 1 ms |
| Audio-Puffer | 3 bis 6 ms |
| **Summe** | **~35 bis 50 ms** |

Bei einer 30-fps-Webcam kommen etwa 17 ms dazu. Die App misst und zeigt die Latenz im Overlay (Zeitstempel durch die ganze Kette). Für Messungen gibt es einen Testmodus, der beim Zupfen den Bildschirm aufblitzen lässt, damit man mit einer Handykamera (Zeitlupe) Bild und Ton vergleichen kann.

## 14. Meilensteine

Jeder Meilenstein endet mit etwas Lauffähigem und einem klaren Abnahmekriterium.

| # | Inhalt | Abnahme |
|---|---|---|
| **M0** | Workspace, CI (GitHub Actions auf macOS und Linux: fmt, clippy, Tests), leeres wgpu-Fenster | `cargo run` öffnet ein Fenster auf beiden Plattformen |
| **M1** | Kamera als Textur, gespiegelt, FPS-Anzeige, Kamera-Auswahl | Flüssiges Live-Bild, ≥ 30 fps |
| **M2** | Handtracking eine Hand: Modelle laden, Palm Detection, ROI, Landmarks, Skelett zeichnen. Benchmark `ort` gegen `tract`. Aufnahme-/Wiedergabe-Werkzeug | Stabiles Skelett, gemessene Inferenzzeit, Entscheidung CoreML/CPU |
| **M3** | Mehrere Hände, stabile IDs, One-Euro-Filter, Gesten mit Hysterese, Debug-Overlay | Zwei Hände ohne ID-Wechsel, Pinch ohne Flackern |
| **M4** | Saiten spannen, festsetzen, verschieben, löschen. Länge → Note, Skalen, Speichern/Laden | Saiten lassen sich zuverlässig aufspannen und zeigen die richtige Note |
| **M5** | Audio-Engine, Zupf-Erkennung, Velocity-Kalibrierung, Polyphonie, Dämpfen | Mehrere Saiten spielbar, leise/laut und dumpf/hell hörbar unterscheidbar |
| **M6** | MIDI: virtueller Port, Port-Wahl (IAC), Note-Off-Logik, MPE-Option. Test mit Bitwig (macOS, Linux) und FL Studio (macOS) | Bitwig und FL Studio empfangen Noten mit Velocity |
| **M7** | Optik: HDR, Bloom, Partikel, Saitenschwingung, Farbschemata mit Live-Reload, egui-Einstellungen | Alle fünf Schemata laufen flüssig mit 60 fps |
| **M8** | Feinschliff: Latenzmessung und -optimierung, Kalibrierassistent, Paketierung (`.app` mit `Info.plist`, Linux-Tarball/AppImage), Dokumentation | Installierbar, Latenz im Ziel |

M1 bis M3 sind der riskanteste Teil (Tracking-Qualität und -Tempo) und kommen deshalb zuerst. Ab M4 kann parallel an Audio (M5) und Grafik (M7) gearbeitet werden, weil beide nur über definierte Events am Kern hängen.

## 15. Teststrategie

* **Unit-Tests** für Geometrie (Abstand Punkt–Segment, Segment-Schnitt), Tonhöhen-Mapping, Skalen-Quantisierung, Pinch-Hysterese, Zustandsmaschine.
* **Replay-Tests:** Aufgezeichnete Landmark-Streams (z. B. „zwei Saiten spannen, je fünfmal zupfen“) laufen durch `gesture` und `instrument`. Erwartet wird eine feste Folge von Events. So lassen sich Schwellen anpassen, ohne vor der Kamera zu stehen.
* **Vision-Referenztest:** Für einige Testbilder werden die Landmarks mit der Python-Referenzimplementierung (OpenCV Zoo bzw. MediaPipe) verglichen. Toleranz wenige Pixel. Das fängt Fehler bei Ankern, ROI-Drehung und Normierung ab.
* **Audio:** Offline-Rendering einer Stimme in eine WAV-Datei, Prüfung der Grundfrequenz (Abweichung < 3 Cent) und der Abklingzeit.
* **MIDI:** Test mit virtuellem Eingang, der die gesendeten Nachrichten mitliest.

## 16. Risiken und Gegenmaßnahmen

| Risiko | Auswirkung | Gegenmaßnahme |
|---|---|---|
| **Bewegungsunschärfe beim schnellen Zupfen**: Gerade im Moment des Zupfens kann das Tracking die Fingerspitze verlieren | Verpasste Anschläge | 60 fps, gute Beleuchtung, kurze Belichtung; Segment-Schnitt-Test zwischen Frames; kurz verlorene Hände (< 100 ms) per Extrapolation überbrücken; Zupfen auch über Fingermittelglieder zulassen |
| **Latenz** über 60 ms | Fühlt sich schwammig an | Latest-Frame-Pipeline, kleine Audio-Puffer, Messung in der App, Detektor nicht jeden Frame |
| **Nachbau der MediaPipe-Pipeline** (Anker, ROI-Drehung, Normierung) ist fehleranfällig | Ungenaue oder springende Landmarks | Referenztest gegen Python-Implementierung ab M2 |
| **`ort` 2.0 ist noch RC**, native Bibliothek, CoreML unterstützt evtl. nicht alle Operatoren | Build- oder Laufzeitprobleme | Version pinnen, CPU-EP als Standard-Fallback, `tract` hinter Feature-Flag |
| **Tiefe fehlt** (2D-Kamera) | Hand, die nur vorbeifährt, zupft ungewollt | Nur ausgewählte Finger zupfen, Pinch-Hände ausgenommen, optional Gating über relative z-Werte und Fingerhaltung |
| **FL Studio** nimmt virtuelle Ports auf macOS evtl. nicht an, keine native Linux-Version | Keine Verbindung | IAC-Weg eingebaut; Linux: Bitwig empfohlen, Wine nur Best Effort |
| **Versionskopplung** `egui-wgpu` ↔ `wgpu` | Updates blockieren sich gegenseitig | Versionen gemeinsam pinnen, egui notfalls eine Version zurück |
| **Kamera-Eigenheiten** (Formate, Treiber) bei `nokhwa` | Manche Webcams laufen nicht | `FrameSource`-Trait mit direkten Backends als Plan B |
| **macOS-Berechtigungen** | App startet ohne Kamera | Klare Fehlermeldung, gebündelte `.app` mit `Info.plist` |
| **Rechenlast** (Inferenz + Bloom + Partikel) auf älteren Rechnern | Ruckeln | Qualitätsstufen, Schema „Mono“, Partikelanzahl und Bloom-Stufen begrenzbar |

## 17. Offene Fragen

1. **Hardware:** Mac mit Apple Silicon? Welche Linux-GPU? Welche Webcam (schafft sie 60 fps)?
2. **Spielweise:** Sollen alle Finger zupfen können oder nur Zeige- und Mittelfinger? Soll man auch „strummen“ (über mehrere Saiten streichen) können? Das funktioniert mit dem Konzept automatisch.
3. **Tonumfang und Skala:** Ist E2 bis E5 mit chromatischer Quantisierung ein guter Start, oder lieber eine feste Skala wie Pentatonik?
4. **MIDI:** Reicht ein Kanal, oder ist MPE (pro Saite eigener Kanal) gewünscht?
5. **Mehrere Personen:** Sollen zwei Personen gleichzeitig spielen können (4 Hände)?

## 18. Quellen

* `ort`: https://docs.rs/crate/ort/latest
* `nokhwa`: https://docs.rs/crate/nokhwa
* `midir` (virtuelle Ports): https://docs.rs/crate/midir/0.11.0/source/src/os/unix.rs
* `cpal`: https://docs.rs/crate/cpal/latest
* `wgpu`-Releases: https://github.com/gfx-rs/wgpu/releases
* `winit`: https://lib.rs/crates/winit
* Palm Detection (ONNX, OpenCV Zoo): https://huggingface.co/opencv/palm_detection_mediapipe
* Hand Landmarks (ONNX, OpenCV Zoo): https://huggingface.co/opencv/opencv_zoo/tree/main/models/handpose_estimation_mediapipe
* Luxonis Hand Landmarker: https://models.luxonis.com/luxonis/mediapipe-hand-landmarker/aim_RzL7sdeEnsZ9Kbi1XDbXqb
* FL Studio und virtuelle Ports auf macOS: https://forum.juce.com/t/fl-studio-for-mac-doesnt-see-the-midiinput-created-with-juce/27739
* IAC-Treiber: https://support.apple.com/guide/audio-midi-setup/ams1013/mac
* FL Studio unter Wine: https://forum.image-line.com/viewtopic.php?p=723389
* Karplus-Strong-Erweiterungen: D. Jaffe, J. O. Smith, „Extensions of the Karplus-Strong Plucked-String Algorithm“, Computer Music Journal 7(2), 1983
* Bloom: J. Jimenez, „Next Generation Post Processing in Call of Duty: Advanced Warfare“, SIGGRAPH 2014
* One-Euro-Filter: G. Casiez, N. Roussel, D. Vogel, „1 € Filter“, CHI 2012
