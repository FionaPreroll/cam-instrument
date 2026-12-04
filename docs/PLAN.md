# cam-instrument: architecture and implementation plan

Last updated: 4 December 2026 · Status: implemented (see [README](../README.md)). This document records the plan, the decisions behind it and where the implementation differs.

## 1. Goal in one paragraph

A musical instrument in Rust for macOS and Linux. The webcam films one or more hands, neural hand tracking delivers 21 joint points per hand, shown as a skeleton over the (mirrored) camera image. Pinching (thumb to index finger) with both hands in mid-air and pulling the hands apart stretches a string between them. On release, the string stays in place in the image. Its length sets the pitch (long = low). When a finger moves through a string, it is plucked: as on an acoustic guitar, loudness and timbre depend on the plucking speed. Several strings can sound at once. Every pluck is also sent as MIDI to a virtual port so that Bitwig or FL Studio can play along. The visuals are customisable with themes and use particles and bloom.

## 2. Key decisions

| Topic | Decision | Reason |
|---|---|---|
| Hand tracking | MediaPipe Hands models (palm detection + hand landmarks) as ONNX, run with `ort` (ONNX Runtime) | Proven models, 21 3D landmarks, Apache 2.0, fast enough for real time on the CPU, CoreML on the Mac |
| Fallback inference | `tract-onnx` (pure Rust) behind the same interface | No native build trouble, good for CI and Linux systems without matching ORT binaries |
| Camera | `nokhwa` (AVFoundation / V4L2) | One API for both platforms |
| Graphics | `wgpu` + `winit`, custom WGSL shaders, `egui` for settings | Metal on macOS, Vulkan on Linux, compute shaders for particles, HDR for bloom |
| Sound | Custom Karplus-Strong engine (extended after Jaffe/Smith) on `cpal` | Physically plausible guitar sound, very cheap, full control over pluck dynamics |
| MIDI | `midir` with a virtual output, alternatively a connection to an existing port (e.g. the IAC bus) | Virtual ports work on macOS and Linux, IAC as a fallback for FL Studio |
| Structure | Cargo workspace with small, testable crates | Logic (gestures, strings, pluck detection) testable without camera and GPU |
| Testability | Recording and playback of landmark streams | Gesture and pluck detection can be tuned and tested deterministically |

## 3. Overall architecture

### 3.1 Threads and data flow

```
┌────────────┐  newest frame    ┌──────────────┐  HandFrame   ┌───────────────────┐
│  Capture   │ ───────────────▶ │   Vision     │ ───────────▶ │  Interaction      │
│  (nokhwa)  │  latest slot     │ (ort/tract)  │  crossbeam   │  (main/logic tick)│
└────────────┘                  └──────────────┘              │  gestures, strings│
      │ camera image (texture upload)                         │  pluck detection  │
      ▼                                                       └───────┬───────────┘
┌──────────────────────────────────────────────┐         PluckEvent  │  string snapshot
│  Render (wgpu, main thread with winit)       │ ◀───────────────────┤
│  camera · strings · skeleton · particles ·   │                     │
│  bloom                                       │                     ▼
└──────────────────────────────────────────────┘      ┌──────────────┴──────────┐
                         ▲ vibration energy           │ Audio (cpal, RT thread) │
                         └─────────────────────────── │ Karplus-Strong voices   │
                                (atomics)             └─────────────────────────┘
                                                      ┌─────────────────────────┐
                                     PluckEvent ────▶ │ MIDI (midir, note-off   │
                                                      │ scheduling)             │
                                                      └─────────────────────────┘
```

* The **capture thread** reads frames as fast as the camera delivers them. A latest-frame slot makes sure that vision and rendering always get the newest image and never wait for old frames (latest frame wins, no backlog).
* The **vision thread** runs the networks and sends one `HandFrame` per processed frame, stamped with the capture time of the camera image.
* **Interaction** runs on the main thread as a fixed logic step per incoming `HandFrame`. Filters, gestures, the string state machine and pluck detection live here. This is pure logic without I/O.
* **Audio** is a real-time callback of `cpal`. Communication only through a lock-free SPSC queue (`rtrb`), no allocation and no locks in the callback.
* **MIDI** receives the same `PluckEvent`s and takes care of note on, note off after the decay time and optional MPE.
* **Render** draws at the display refresh rate.

### 3.2 Core data types (sketch)

```rust
/// Aspect space: x 0..aspect (left to right), y 0..1 (top to bottom),
/// already mirrored (selfie view). z is relative depth from the model.
pub type P3 = glam::Vec3;

pub struct Hand {
    pub id: HandId,              // stable across frames
    pub handedness: Handedness,  // Left / Right (corrected after mirroring)
    pub landmarks: [P3; 21],     // MediaPipe topology
    pub score: f32,
}

pub struct HandFrame {
    pub ts: f64,                 // capture time
    pub hands: SmallVec<[Hand; 4]>,
}

pub struct VString {
    pub id: StringId,
    pub a: Vec2, pub b: Vec2,    // end points in aspect space
    pub note: Note,              // MIDI note + deviation in cents
}

pub struct PluckEvent {
    pub string: StringId,
    pub t: f32,                  // position along the string 0..1
    pub velocity: f32,           // 0..1, already calibrated
    pub direction: f32,          // ±1, which side it was plucked from
    pub ts: f64,
}
```

## 4. Camera

* **Crate:** `nokhwa` 0.10.x with `input-native` (AVFoundation on macOS, V4L2 on Linux).
* **Format:** 1280×720 at 30 fps by default (the target cameras, MacBook Air M3 to M5, Logitech C270 and current ThinkPad built-in cameras, deliver 30 fps). Higher frame rates can be requested in the settings. Tracking only needs a low resolution; a high frame rate and short exposure against motion blur while plucking matter more.
* **Pixel format:** MJPEG or YUYV, whichever is closest to the request; conversion to RGBA on the CPU.
* **Mirroring:** The image is shown mirrored and all coordinates live in mirrored space. The handedness from the model is swapped accordingly.
* **macOS permission:** Camera access needs approval. When run from a terminal, macOS asks for the terminal; a bundled `.app` must have `NSCameraUsageDescription` in its `Info.plist` (`scripts/macos-bundle.sh`).
* **Linux:** The user needs access to `/dev/video*` (group `video`).
* **Plan B** if `nokhwa` has trouble with a device: Linux directly with `v4l`, macOS directly with `objc2-av-foundation`.

## 5. Hand tracking

### 5.1 Options compared

| Option | Pros | Cons | Verdict |
|---|---|---|---|
| **`ort`** (ONNX Runtime 2.0, RC) + MediaPipe ONNX | Very fast, CoreML EP on macOS, CUDA/TensorRT possible on Linux, mature | Native library, 2.0 still a release candidate, binary size | **Primary** (loaded at run time) |
| **`tract-onnx`** + MediaPipe ONNX | Pure Rust, simple build, good for CI | CPU only, somewhat slower | **Fallback** |
| `candle` | Pure Rust, GPU via Metal | Models would have to be rebuilt | No |
| `mediapipe-rs` (WasmEdge) | Ready-made pipeline | Needs the WasmEdge runtime | No |
| `opencv` crate with DNN | Many helpers | Huge native dependency | No |
| Python MediaPipe as a sidecar (UDP/OSC) | Fastest prototype | Two runtimes, not "Rust" | Last resort only |

### 5.2 Models

* **Palm detection** (192×192, SSD with anchors) and **hand landmarks** full and lite (224×224, 21 points in 3D, handedness, presence score).
* The ONNX files are converted from the official MediaPipe TFLite models (Apache 2.0) with tf2onnx and are checked into `models/` and embedded into the binary (about 19 MB), so no download step is needed. See [NOTICE.md](../NOTICE.md).

### 5.3 Pipeline (as in MediaPipe, rebuilt in Rust)

1. **Palm detection** only when needed: at start, and while fewer hands are tracked than allowed (at most every few frames). Anchor decoding, weighted NMS.
2. **ROI computation:** A rotated, enlarged rectangle from the palm or the previous landmarks. Affine warp into 224×224 (bilinear).
3. **Landmark model** per hand, returning 21 points, transformed back into the image.
4. **Tracking without the detector:** The ROI for the next frame comes from the current landmarks. If the presence score drops below a threshold, the hand is lost and the detector runs again.
5. **Several hands:** Configurable as a number of players (two hands each). By default one player; see section 17.
6. **One player:** New hands must be detected with higher confidence, be large enough, be seen in two consecutive frames, and plausibly belong to the same person as an already tracked hand (similar size, other handedness). The largest palms are taken first. Hands of other people and hand-like objects are ignored.

Measured on the development machine: full landmark model a few milliseconds per hand with ONNX Runtime on the CPU; CoreML on Apple Silicon is expected to be faster. Goal: the whole vision stage under 12 ms for two hands.

### 5.4 Smoothing

* **One Euro filter** per landmark coordinate. It smooths strongly when the hand is still and hardly at all during fast motion, which is exactly right for this instrument.

### 5.5 Gesture recognition

Rule-based on the landmarks, all distances normalised to the hand size (wrist → middle finger MCP), so the distance to the camera does not matter.

| Gesture | Detection | Use |
|---|---|---|
| **Pinch** | Thumb tip (4) ↔ index tip (8) closer than 0.30 hand sizes, released only above 0.48 (hysteresis), stable for 2 frames, index finger not fully curled | Stretch a string, move an end point |
| **Open hand** | All fingers extended | Damp a string when the palm rests on it |
| **Fist** | All fingers curled | Holding it on a string for 0.8 s deletes the string |
| **Point** | Only the index finger extended | Preferred plucking finger |
| **Thumbs up** | Thumb extended upwards, rest curled | Settings overlay on/off |

Later, optionally: a small classifier (MLP, also ONNX) trained on recorded landmarks for more gestures. The rule-based version is enough to start and is explainable.

## 6. Stretching strings

### 6.1 State machine

```
            both hands pinch,
            pinch points close together
   Idle ───────────────────────────────▶ Stretching
    ▲                                     │  end points follow the pinch points,
    │                                     │  note shown live
    │   length < minimum or               │
    │   cancelled (hand lost > 300 ms)    │ one hand releases the pinch
    └─────────────────────────────────────┤
                                          ▼
                                      Fixed ──▶ string added to the list
```

* **Start:** Both pinch points must start close together (the string is "pulled out of a point"). This keeps two hands that happen to pinch from creating a string.
* **While stretching** the string is drawn with its note name.
* **Release:** As soon as one hand releases the pinch, the string is fixed with the last stable end points (a slightly older state, so that letting go does not distort the string).
* **Editing:** A pinch near an existing end point grabs and moves it; the pitch changes along with it. A fist on a string for 0.8 s deletes it. "Clear all" is in the settings.
* **Floating:** Strings are stored in aspect space and stay put no matter how the person or camera moves. String sets can be saved and loaded (TOML) and are restored on the next start.

### 6.2 Length → pitch

As on a real string, f ∝ 1/L: half the length = one octave higher.

* `f = f_ref · (L_ref / L)` with L as the length in aspect space (image height = 1).
* Default: L = 1.0 corresponds to E2 (82.4 Hz).
* **Quantisation** to a selectable scale (chromatic, major, minor, pentatonic, Dorian, blues) and root note. Optionally free (unquantised); the deviation is then sent as pitch bend.
* **Default sound:** E minor pentatonic from E2 to E5, so that every combination of strings sounds consonant and playing is fun right away (see section 17).

## 7. Pluck detection

### 7.1 Principle

Each string is a 2D segment. For each fingertip (index and middle finger of both hands by default, configurable up to all five) the **signed distance** to the string and the **projection t** onto the string are computed per frame.

1. **Contact:** When a fingertip comes closer than a capture band and t is within the string, the string is visibly pulled along.
2. **Trigger:** When the sign changes (the finger has passed through the string), the string snaps free: **PluckEvent**.
3. **Crossing between frames:** With fast motion the finger can jump completely through the string between two frames. Therefore the movement segment (old → new position) is also intersected with the string. The intersection gives t.
4. **Refractory time:** 80 ms per (finger, string) pair and 120 ms per (hand, string), and plucking again only after the finger has left the capture band. This prevents double triggers from tracking jitter.
5. **Pinching hands do not pluck**, and curled fingers do not pluck.
6. **Strumming** across several strings works automatically, since each string is checked independently.

### 7.2 Speed

* Speed = component of the fingertip velocity **perpendicular** to the string, in hand sizes per second (independent of the camera distance).
* Normalisation: `v_norm = clamp((v − v_min) / (v_max − v_min), 0, 1)` with calibration values. The settings can take the last pluck as the softest or hardest one.
* Velocity curve: `velocity = v_norm^γ` with an adjustable γ (default 0.8).

## 8. Sound synthesis (acoustic guitar)

### 8.1 Voice: extended Karplus-Strong

One voice per string (as on a real guitar: plucking again re-excites the same vibrating string instead of starting a second voice).

```
excitation ──▶ (+) ──▶ delay line (N samples) ──┬──▶ output
 (triangle at   ▲                               │
  pluck pos.,   └── allpass (fine tuning) ◀── loss filter ◀┘
  lowpassed)
```

* **Excitation:** The initial displacement of a plucked string, a triangle with its peak at the pluck position, rounded off by a lowpass whose cutoff rises with velocity, plus a little noise for the attack.
* **Pluck position:** The triangle's spectrum gives the typical missing overtones. Plucking near the end sounds bright and thin, in the middle soft and round.
* **Loss filter:** One-pole lowpass in the loop, decay time depending on pitch (low strings ring longer).
* **Fine tuning:** Fractional delay via a first-order allpass, so high notes are in tune.
* **Body:** Resonance filters of an acoustic guitar body, followed by a light reverb.
* **Stereo:** Pan from the x position of the string's center.
* **Damping:** An open palm on the string strongly increases the loop loss (the string goes quiet) and sends a note off over MIDI.

### 8.2 Velocity → loudness and timbre

| Parameter | Soft pluck | Hard pluck |
|---|---|---|
| Amplitude | quiet | loud, with gentle saturation (tanh) against clipping |
| Excitation lowpass | dull | brilliant |
| Loop lowpass | slightly darker | slightly brighter (overtones last longer) |

This matches a real acoustic guitar: harder plucks are not only louder but much richer in overtones.

### 8.3 Engine

* **Crate:** `cpal` 0.18.x, buffer 128 to 256 frames at 48 kHz (2.7 to 5.3 ms).
* **Polyphony:** Up to 24 strings sounding at once, each with its own voice. On overflow the quietest voice is stolen.
* **Commands** (`Pluck`, `Damp`, `Release`, volume, reverb, body) via `rtrb`. The engine reports the current vibration energy per string through atomics, so the renderer can make the string swing accordingly.
* **Optional:** The built-in sound can be switched off when only MIDI is wanted.

## 9. MIDI output

### 9.1 Implementation

* **Crate:** `midir` 0.11.x. On macOS (CoreMIDI) and Linux (ALSA sequencer, passed on automatically with PipeWire) a **virtual output** "cam-instrument" is created.
* **Alternatively** the app connects to an existing port, e.g. "IAC Driver Bus 1" on macOS. The choice is made in the settings.
* **Messages:**
  * Pluck → note on with velocity (1 to 127).
  * Note off after an adjustable hold time, when damped, or before a new note on of the same string.
  * Optionally CC 74 (brightness) from the pluck position.
  * Unquantised strings: pitch bend before the note on.
* **Channels:** By default everything on one channel (enough, see section 17). **MPE mode** optional: each string on its own channel (2 to 16), so pitch bend and timbre are separate per string.

### 9.2 DAW connection

* **Bitwig Studio** (macOS and Linux natively): the virtual port appears as a MIDI input; add it as a generic keyboard or MPE controller.
* **FL Studio on macOS:** There are reports that FL Studio on the Mac lists virtual ports created by apps but receives no data from them, while IAC buses work. That is why the IAC route is built in: enable the IAC driver in Audio MIDI Setup, select it in cam-instrument and enable this input in FL Studio. To be verified with the current FL version.
* **FL Studio on Linux:** There is no native Linux version. Under Wine, FL Studio sees ALSA MIDI devices through Wine's ALSA driver, so it should also see the virtual port. Untested and best effort; the recommendation on Linux remains Bitwig.
* Windows is not a target. There are no virtual ports via `midir` there (loopMIDI would be needed).

## 10. Graphics

### 10.1 Render pipeline (wgpu)

Everything is drawn into an **HDR target** (`Rgba16Float`), followed by bloom and tone mapping.

1. **Camera background:** Camera texture, mirrored, darkened, desaturated or tinted per theme so that the effects glow.
2. **Strings:** Polylines whose shape is the sum of the first vibration modes (amplitude from the audio energy, shape from the pluck position). When pushed, the string bends towards the finger. Bright core, soft glow, color by pitch from the theme. Note name as a small label.
3. **Hand skeleton:** 21 joints as glowing points, 20 bones as lines. Color by hand and state: a pinch lights up.
4. **Particles:** GPU particle system with a compute shader (storage buffer, ring buffer for spawning). Plucking sprays sparks at the contact point, amount and speed by velocity. Stretching sprinkles particles along the string. Additive blending.
5. **Bloom:** Brightness threshold with a soft knee, downsample chain over several mip levels (13-tap filter), upsample with a tent filter and accumulation (method from "Next Generation Post Processing in Call of Duty: Advanced Warfare"). Intensity and threshold per theme.
6. **Composite:** Tone mapping (ACES), vignette, then into the swapchain format.
7. **UI:** `egui` via `egui-wgpu` and `egui-winit` as an overlay: camera, theme, scale, root note, MIDI port, sensitivity, calibration, FPS display.

### 10.2 Themes

Themes are TOML files. The built-in ones live in `themes/`; custom ones in the settings folder are reloaded live when they change (`notify`), and the settings window can edit and save them.

```toml
name = "Neon"

[background]
color = "#05020f"
tint = "#2a0a5c"
tint_amount = 0.35
brightness = 0.45
desaturate = 0.85
vignette = 0.5

[strings]
colors = ["#00f0ff", "#7a5cff", "#ff00e5", "#ffe600"]
width = 0.0028
glow = 0.0132
intensity = 1.60

[skeleton]
left = "#38ffb0"
right = "#ff6a3d"
pinch = "#ffffff"
joint_radius = 0.0055
bone_width = 0.0016
glow = 0.014
intensity = 1.6

[particles]
colors = ["#ffffff", "#00f0ff", "#ff00e5"]
lifetime = 1.1
gravity = 0.35
amount = 1.0
size = 0.0045

[bloom]
threshold = 0.9
knee = 0.5
intensity = 1.1
radius = 1.0
```

Built-in themes: **Neon**, **Aurora** (green/violet), **Campfire** (amber/red, warm, inspired by an acoustic guitar), **Ice** (blue/white), **Mono** (restrained, no bloom, for weaker machines).

## 11. Project structure

```
cam-instrument/
├── Cargo.toml                 # workspace
├── crates/
│   ├── core/                  # shared types: hands, frames, time, recordings, synthetic hands
│   ├── capture/               # nokhwa camera, still images
│   ├── vision/                # ONNX Runtime / tract, palm detection, ROI/warp,
│   │                          # landmarks, hand tracking, One Euro filter
│   ├── gesture/               # gestures from landmarks, pinch with hysteresis
│   ├── instrument/            # strings, stretching state machine, pitch, scales,
│   │                          # pluck detection (pure logic)
│   ├── audio/                 # Karplus-Strong, body, reverb, voices, cpal output
│   ├── midi/                  # midir, port choice, note-off scheduling, MPE
│   ├── render/                # wgpu pipelines, bloom, particles, themes
│   │   └── src/shaders/       # *.wgsl
│   └── app/                   # binary: threads, egui, settings, demo mode
├── themes/                    # *.toml
├── models/                    # MediaPipe Hands as ONNX
├── packaging/macos/           # Info.plist
├── scripts/                   # macos-bundle.sh
├── tests/data/                # test images and MediaPipe reference results
└── docs/
    └── PLAN.md
```

`instrument` and `gesture` depend on neither camera, GPU nor audio. They are fully testable with unit tests and with synthetic or recorded landmark streams.

## 12. Dependencies

| Purpose | Crate | Version |
|---|---|---|
| Camera | `nokhwa` (`input-native`) | 0.10 |
| Inference, primary | `ort` (`load-dynamic`, CoreML EP on macOS) | 2.0.0-rc.13 |
| Inference, fallback | `tract-onnx` | 0.23 |
| Images | `image` | 0.25 |
| Math | `glam`, `smallvec` | 0.34, 1.x |
| Window | `winit` | 0.30 |
| GPU | `wgpu`, `bytemuck` | 30 |
| UI | `egui`, `egui-wgpu`, `egui-winit` | 0.38 |
| Audio | `cpal`, `rtrb` | 0.18, 0.4 |
| MIDI | `midir` | 0.11 |
| Threads | `crossbeam-channel`, `parking_lot` | current |
| Configuration | `serde`, `toml`, `directories`, `notify`, `clap` | current |
| Diagnostics | `tracing`, `tracing-subscriber`, `anyhow` | current |

## 13. Latency budget

For a string instrument, latency is the most important quality. Goal: **under 60 ms** from finger movement to sound.

| Stage | Target |
|---|---|
| Camera exposure to frame in memory (30 fps) | 33 to 50 ms |
| Vision (2 hands) | ≤ 12 ms |
| Logic and pluck detection | < 1 ms |
| Audio buffer | 3 to 6 ms |
| **Total** | **~50 to 70 ms** |

With the 30 fps target cameras the camera dominates. A 60 fps camera saves about 17 ms. Planned: measure the latency in the app (timestamps through the whole chain) and a test mode that flashes the screen on each pluck, so that image and sound can be compared with a phone camera in slow motion.

## 14. Milestones

Every milestone ends with something runnable and a clear acceptance criterion.

| # | Content | Acceptance |
|---|---|---|
| **M0** | Workspace, CI (GitHub Actions on macOS and Linux: fmt, clippy, tests), empty wgpu window | `cargo run` opens a window on both platforms |
| **M1** | Camera as a texture, mirrored, FPS display, camera selection | Smooth live image, ≥ 30 fps |
| **M2** | Hand tracking for one hand: load models, palm detection, ROI, landmarks, draw skeleton. Benchmark `ort` against `tract`. Recording/playback tool | Stable skeleton, measured inference time |
| **M3** | Several hands, stable ids, One Euro filter, gestures with hysteresis | Two hands without id swaps, pinch without flicker |
| **M4** | Stretch, fix, move and delete strings. Length → note, scales, save/load | Strings can be stretched reliably and show the right note |
| **M5** | Audio engine, pluck detection, velocity calibration, polyphony, damping | Several strings playable, soft/loud and dull/bright clearly audible |
| **M6** | MIDI: virtual port, port choice (IAC), note-off logic, MPE option. Test with Bitwig (macOS, Linux) and FL Studio (macOS) | Bitwig and FL Studio receive notes with velocity |
| **M7** | Visuals: HDR, bloom, particles, string vibration, themes with live reload, egui settings | All five themes run smoothly |
| **M8** | Polish: latency measurement and optimisation, calibration assistant, packaging (`.app` with `Info.plist`, Linux tarball/AppImage), documentation | Installable, latency on target |

M0 to M7 and parts of M8 (macOS bundle, documentation) are implemented. Still open: verification with real cameras, Bitwig and FL Studio (the first production test), latency measurement, Linux packaging.

## 15. Test strategy

* **Unit tests** for geometry (point–segment distance, segment intersection), pitch mapping, scale quantisation, pinch hysteresis, state machine.
* **Scenario tests:** Synthetic hands (e.g. "stretch a string, pluck it slowly and quickly, grab an end, delete it") run through `gesture` and `instrument`. A fixed sequence of events is expected. This allows thresholds to be tuned without standing in front of the camera. Recordings made with `--record` can be replayed with `--replay`.
* **Vision reference test:** For several test images, the landmarks are compared with the official MediaPipe Python implementation. Tolerance a few pixels. This catches errors in anchors, ROI rotation and normalisation. One-player filtering is tested with composed images.
* **Audio:** Offline rendering of a voice, checking the fundamental (deviation < 3 cents), decay and brightness.
* **MIDI:** Test with a recording sink that captures the sent messages.
* **App:** The demo mode is tested headless (stretching, plucking and deleting strings in one loop).

## 16. Risks and countermeasures

| Risk | Impact | Countermeasure |
|---|---|---|
| **Motion blur during fast plucking**: tracking may lose the fingertip exactly while plucking | Missed plucks | Good lighting, short exposure; segment intersection test between frames; plucking with more fingers allowed |
| **Latency** above 60 ms | Feels spongy | Latest-frame pipeline, small audio buffers, detector not every frame |
| **Rebuilding the MediaPipe pipeline** (anchors, ROI rotation, normalisation) is error-prone | Inaccurate or jumping landmarks | Reference test against the Python implementation |
| **`ort` 2.0 is still an RC**, native library, CoreML may not support all operators | Build or run-time problems | Version pinned, library loaded at run time, `tract` as automatic fallback |
| **No depth** (2D camera) | A hand passing by plucks unintentionally | Only selected fingers pluck, pinching hands and curled fingers excluded |
| **Other people or objects in view** | Wrong hands control the instrument | One-player mode (default): size, handedness and confirmation checks for new hands |
| **FL Studio** may not accept virtual ports on macOS, no native Linux version | No connection | IAC route built in; Linux: Bitwig recommended, Wine best effort only |
| **Version coupling** `egui-wgpu` ↔ `wgpu` | Updates block each other | Versions pinned together |
| **Camera quirks** (formats, drivers) with `nokhwa` | Some webcams do not work | Closest-format negotiation with fallbacks; direct backends as plan B |
| **macOS permissions** | App starts without a camera | Clear error message, bundled `.app` with `Info.plist` |
| **Load** (inference + bloom + particles) on older machines | Stutter | Lite model, "Mono" theme, particle amount and bloom adjustable |

## 17. Decisions on the open questions

Answered by Fiona on 4 December 2026:

1. **Hardware:** Macs with Apple Silicon only (MacBook Air M3 to M5 with the built-in camera). Linux with roughly a Radeon RX 6500 XT, a Logitech C270 or a current ThinkPad built-in camera. → Camera default 1280×720 at 30 fps; ONNX Runtime with CoreML on the Mac; Vulkan on Linux.
2. **Playing:** The plucking fingers are configurable (default index and middle finger). Strumming across several strings is supported and works automatically with the concept.
3. **Range and scale:** Configurable. By default the instrument should play harmonious notes; the main goal is that it sounds good and is fun out of the box. → Default E minor pentatonic, quantised, E2 to E5.
4. **MIDI:** One channel is enough. → Default one channel; MPE stays available as an option.
5. **Several people:** Configurable. Until the first production test one person is enough; further people should be ignored, and the tracking must not be confused by additional hands or other objects. → Setting "Players" (default 1) with one-player filtering, see section 5.3.

## 18. Feedback from the first test

Fiona tested the CI build on a MacBook Air M3 on 4 December 2026. Changes that followed:

1. **Snapshot release:** every push to `main` replaces a `snapshot` pre-release with a macOS app (Apple Silicon) and a Linux binary, both with ONNX Runtime included (`.github/workflows/snapshot.yml`).
2. **Strings being moved stay playable:** while one end is held, the string can be plucked with the other hand and sounds with its current note.
3. **Fixed ends move less easily by accident.** Strumming used to move ends because the thumb came close to the index finger. Now:
   * a pinch only starts when the fingertips meet (thumb tip closer to the index tip than to the side of the index finger), so a pick-like grip is no pinch;
   * grabbing needs a deliberate pinch: it must start on the end (a pinch that slides onto it does not count), the hand must be calm (below 2.5 hand sizes/s), must not have plucked in the last 0.6 s, and the pinch must be held for 0.2 s (the end lights up while it is being grabbed);
   * the grab radius is smaller (0.45 hand sizes), and "Lock string ends" turns moving off completely.
4. **Removing strings:** hold a fist on the string, pull one end out of the picture, or push both ends together (the string turns red before it goes). In the interface: per-string "Remove", "Remove newest", "Undo removal"; keys Backspace (remove newest) and Z (undo).
5. **Tracking at the image border:** the landmark crop now repeats edge pixels like MediaPipe does (it was black before, which lowers the hand score once the hand is partly outside); hands whose crop sticks out of the image are kept with a lower score; a lost hand is searched for at its predicted position for a few frames and comes back with the same id; the detector runs again right away. Dark images are brightened before inference, and the status panel shows the brightness so poor light is easy to spot. In a test that slides a hand out of the image, it now stays tracked until about 60 % of it is outside (54 % before).
6. **Recording:** sound only (32-bit float WAV straight from the synthesizer) or video as rendered with sound (MP4). Video frames are copied from the GPU at a fixed rate and encoded by ffmpeg (VideoToolbox on the Mac); afterwards picture and sound are combined. Start and stop in the "Record" settings, with R, or with `--capture`.

## 19. Sources

* `ort`: https://docs.rs/crate/ort/latest
* `nokhwa`: https://docs.rs/crate/nokhwa
* `midir` (virtual ports): https://docs.rs/crate/midir/0.11.0/source/src/os/unix.rs
* `cpal`: https://docs.rs/crate/cpal/latest
* `wgpu` releases: https://github.com/gfx-rs/wgpu/releases
* `winit`: https://lib.rs/crates/winit
* MediaPipe Hands models: https://github.com/google-ai-edge/mediapipe
* FL Studio and virtual ports on macOS: https://forum.juce.com/t/fl-studio-for-mac-doesnt-see-the-midiinput-created-with-juce/27739
* IAC driver: https://support.apple.com/guide/audio-midi-setup/ams1013/mac
* FL Studio under Wine: https://forum.image-line.com/viewtopic.php?p=723389
* Karplus-Strong extensions: D. Jaffe, J. O. Smith, "Extensions of the Karplus-Strong Plucked-String Algorithm", Computer Music Journal 7(2), 1983
* Bloom: J. Jimenez, "Next Generation Post Processing in Call of Duty: Advanced Warfare", SIGGRAPH 2014
* One Euro filter: G. Casiez, N. Roussel, D. Vogel, "1 € Filter", CHI 2012
