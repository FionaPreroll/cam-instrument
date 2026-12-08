# cam-instrument

[![CI](https://github.com/FionaPreroll/cam-instrument/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/FionaPreroll/cam-instrument/actions/workflows/ci.yml)
[![codecov](https://codecov.io/gh/FionaPreroll/cam-instrument/graph/badge.svg?branch=main)](https://codecov.io/gh/FionaPreroll/cam-instrument)

A string instrument in Rust for macOS and Linux: stretch strings in mid-air with both hands, where they then float in the camera image, and pluck them with your fingers. How hard you pluck sets loudness and timbre, as on an acoustic guitar. The sound comes from a built-in string synthesizer and, if you like, goes out via MIDI to Bitwig, FL Studio or any other DAW.

![Demo with the Aurora theme](docs/preview.png)

## Features

* Webcam hand tracking with 21 joints per hand, shown as a glowing skeleton
* One-player mode by default: hands of other people and hand-like objects are ignored (up to two players can be enabled)
* Gesture recognition: pinch, open hand, fist, point, thumbs up
* Stretch a string: pinch with both hands close together and pull them apart. On release, the string stays where it is. Shorter strings sound higher.
* Pluck with the index and middle finger (configurable). Speed sets loudness and brightness, the position on the string sets the character (bright and thin near the ends, warm and round in the middle).
* Several strings at once, with both hands, and strumming across all strings
* Strings being moved stay playable: hold one end, pluck with the other hand, and the string sounds with its current note
* Move strings (pinch an end, hold still briefly, drag), remove them (fist on the string, pull an end out of the picture, push both ends together, or in the settings) and damp them (rest an open hand on the string). Fixed ends are hard to move by accident, and "Lock string ends" fixes them completely.
* Recording: sound only (WAV) or the rendered picture with sound (MP4), started and stopped in the settings or with R
* Sounds good out of the box: strings snap to E minor pentatonic from E2 to E5, so every combination is consonant. Root note, scale and range are configurable.
* Built-in sound: extended Karplus-Strong with guitar body and reverb
* MIDI output on one channel with velocity, note length and brightness as CC 74; MPE with fine tuning via pitch bend as an option
* Graphics with wgpu: bloom, GPU particles when plucking, vibrating strings, five themes and custom themes as TOML files that are applied as soon as they are saved
* Settings window for visuals, tuning (root note, scale), playing feel (pluck calibration), sound, MIDI, strings and tracking
* Demo mode without a camera, plus recording and playback of hand movements

## Supported hardware

* macOS on Apple Silicon (tested target: MacBook Air M3 to M5 with the built-in camera). ONNX Runtime uses CoreML.
* Linux with a Vulkan-capable GPU (e.g. Radeon RX 6500 XT) and a V4L2 webcam (e.g. Logitech C270 or a ThinkPad built-in camera).

The camera runs at 1280×720 and 30 fps by default; a higher frame rate can be requested in the settings if the camera supports it.

## Download

Every change on `main` is published as a [snapshot release](https://github.com/FionaPreroll/cam-instrument/releases/tag/snapshot) with a macOS app (Apple Silicon) and a Linux binary (x86_64). Both include ONNX Runtime.

* **macOS:** unzip, then run `xattr -dr com.apple.quarantine cam-instrument.app` once (the app is not notarized) or open it with right-click and "Open".
* **Linux:** `tar xzf cam-instrument-linux-x86_64.tar.gz && ./cam-instrument-linux-x86_64/cam-instrument`

## Installation from source

You need [Rust](https://rustup.rs) 1.88 or newer.

### macOS

```sh
brew install onnxruntime   # recommended: fast hand tracking with CoreML
git clone https://github.com/FionaPreroll/cam-instrument
cd cam-instrument
cargo run --release
```

On first start, macOS asks for camera permission (for the terminal you start it from). For a standalone app with its own permission:

```sh
scripts/macos-bundle.sh
open target/release/cam-instrument.app
```

The script bundles an installed ONNX Runtime into the app.

CI also builds the app for every commit as a downloadable artifact (`cam-instrument-macos-app`, which contains `cam-instrument-macos.zip`). Unlike the snapshot release, that build does not include ONNX Runtime; install it with `brew install onnxruntime` and the app finds it in `/opt/homebrew/lib` (or set `ORT_DYLIB_PATH`). The status panel then shows "ONNX Runtime" instead of "tract". The CI app is only ad-hoc signed, so macOS blocks it after download. Unzip it and run this once, or open it with right-click and "Open":

```sh
xattr -dr com.apple.quarantine cam-instrument.app
```

### Linux

```sh
# Debian/Ubuntu
sudo apt install build-essential pkg-config libasound2-dev libudev-dev libv4l-dev libxkbcommon-dev libwayland-dev libclang-dev
git clone https://github.com/FionaPreroll/cam-instrument
cd cam-instrument
cargo run --release
```

Your user must be allowed to read the camera (usually group `video`). For fast hand tracking, install ONNX Runtime 1.20 or newer, for example from the [GitHub releases](https://github.com/microsoft/onnxruntime/releases) (copy `libonnxruntime.so` to `/usr/local/lib`) or with `pip install onnxruntime` and then:

```sh
export ORT_DYLIB_PATH=$(python3 -c "import onnxruntime, os, glob; print(glob.glob(os.path.dirname(onnxruntime.__file__) + '/capi/libonnxruntime.so*')[0])")
```

### Without ONNX Runtime

The program also runs without ONNX Runtime. It then uses [tract](https://github.com/sonos/tract) in pure Rust and automatically picks the lighter hand model. That is somewhat slower and less accurate but good enough to play. The status panel in the top left shows which inference engine is running.

## How to play

| Gesture | Effect |
| --- | --- |
| Pinch with both hands close together, pull apart, release | Stretch a new string |
| Move a finger quickly through a string | Pluck (faster is louder and brighter) |
| Pinch right on a string end, hold still briefly (the end lights up), drag | Move the string and retune it; it stays playable while you hold it |
| Hold a fist on a string for about a second | Remove the string |
| Drag an end out of the picture, or onto the other end, and release | Remove the string (it turns red first) |
| Rest an open hand calmly on a string | Damp the string |
| Hold thumbs up for about a second | Open or close the settings |

| Key | Effect |
| --- | --- |
| Tab or F1 | Settings |
| R | Start or stop recording |
| Backspace | Remove the newest string |
| Z | Undo the last removal |
| F | Fullscreen |
| C | Clear all strings |
| T | Next theme |
| S | Hand skeleton on/off |
| H | Status panel on/off |
| Esc or Q | Quit |

Strings are saved automatically and restored on the next start.

A pinch only counts when the thumb and index fingertips meet. Resting the thumb against the side of the index finger, as when holding a pick for strumming, is no pinch, so strumming does not move string ends.

### Tracking tips

Hand tracking needs to see most of the hand. Near the image border it holds on until roughly half of the hand is outside; in poor light it gets worse sooner. The status panel shows the camera brightness and whether the image is being brightened for tracking. If hands get lost often, more light from the front helps most.

## Recording

In the settings under Record (or with R) you can record:

* **Sound only:** a 32-bit WAV file straight from the built-in synthesizer.
* **Video with sound:** the picture as rendered, as an MP4 file with sound. By default without note names and panels; that can be switched on. This needs [ffmpeg](https://ffmpeg.org) (`brew install ffmpeg` or `sudo apt install ffmpeg`). On the Mac the video is encoded with the hardware encoder.

Recordings go to `~/Movies/cam-instrument` (macOS) or `~/Videos/cam-instrument` (Linux); the folder can be changed. MIDI output is not part of the recording; record it in your DAW.

### Command line

```sh
cam-instrument --demo                    # try it without a camera
cam-instrument --list                    # list cameras and MIDI ports
cam-instrument --camera 1 --theme Aurora
cam-instrument --midi "IAC" --no-audio   # MIDI only, to an existing port
cam-instrument --record session.jsonl    # record hand movements
cam-instrument --replay session.jsonl    # and play them back
cam-instrument --capture video           # start a video recording right away
cam-instrument --help                    # all options
```

## Connecting a DAW

By default cam-instrument creates a virtual MIDI output called "cam-instrument" and sends everything on channel 1. In the settings under MIDI you can choose an existing port instead, change the channel or enable MPE. To play only through your DAW, turn off the built-in sound under Sound (or start with `--no-audio`).

**Bitwig Studio (macOS and Linux):** Settings, Controllers, "Add Controller", "Generic", "MIDI Keyboard", and choose "cam-instrument" as the input. Then play on an instrument track. For MPE use the "MPE Keyboard" controller and enable MPE in cam-instrument.

**FL Studio (macOS):** FL Studio does not always see virtual ports of other programs. The IAC driver is more reliable:

1. Open "Audio MIDI Setup", Window, Show MIDI Studio, double-click "IAC Driver" and tick "Device is online".
2. In cam-instrument choose "Existing port" and the IAC bus under MIDI (or start with `--midi IAC`).
3. In FL Studio enable the IAC input under Options, MIDI Settings and assign it to a channel.

**Other DAWs (Ableton Live, Reaper, Logic):** Enable the "cam-instrument" port (or the IAC bus) as a MIDI input.

## Custom themes

In the settings under Visuals all colors, bloom, particles and the camera background can be changed live. "Save as custom theme" writes a TOML file to the folder for custom themes (`cam-instrument --list` shows it; on Linux usually `~/.config/cam-instrument/themes`, on macOS `~/Library/Application Support/de.cam-instrument.cam-instrument/themes`). Changes to these files are applied as soon as they are saved. The built-in themes in [themes/](themes/) show all fields.

## Development

```sh
cargo test --workspace                              # all tests
cargo llvm-cov --workspace --html                   # coverage report (needs cargo-llvm-cov)
cargo run --release -p cam-vision --example bench   # hand tracking speed
cargo run -p cam-render --example snapshot          # render a scene to PNG without a window
cargo run -p cam-audio --example demo_wav           # sound example as WAV
```

CI measures test coverage on Linux with `cargo llvm-cov` and uploads it to [Codecov](https://codecov.io/gh/FionaPreroll/cam-instrument).

| Crate | Purpose |
| --- | --- |
| `cam-core` | Shared types (hands, camera frames, time, recordings) |
| `cam-capture` | Camera via nokhwa (AVFoundation, V4L2), still images |
| `cam-vision` | MediaPipe Hands pipeline with ONNX Runtime or tract, one-player filtering, smoothing |
| `cam-gesture` | Gesture recognition with hysteresis |
| `cam-instrument` | Stretching, grabbing, deleting strings, pluck detection, pitch |
| `cam-audio` | String synthesis, body, reverb, output via cpal |
| `cam-midi` | MIDI output via midir, note lengths, MPE |
| `cam-render` | wgpu renderer with bloom, particles and themes |
| `cam-app` | The program with window, settings and demo mode |

The detailed architecture and implementation plan is in [docs/PLAN.md](docs/PLAN.md). Notes on the bundled models and test images are in [NOTICE.md](NOTICE.md).
