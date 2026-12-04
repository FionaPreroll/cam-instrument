# cam-instrument

Ein Saiteninstrument in Rust für macOS und Linux: Mit beiden Händen spannst du Saiten in die Luft, die dann im Kamerabild schweben, und zupfst sie mit den Fingern. Wie stark du zupfst, bestimmt Lautstärke und Klangfarbe, wie bei einer Akustikgitarre. Der Klang kommt aus einem eingebauten Saiten-Synthesizer und geht auf Wunsch per MIDI an Bitwig, FL Studio oder jede andere DAW.

![Demo im Farbschema Aurora](docs/vorschau.png)

## Funktionen

* Handtracking mit der Webcam für bis zu vier Hände, 21 Gelenkpunkte pro Hand, sichtbar als leuchtendes Skelett
* Gestenerkennung: Pinch, offene Hand, Faust, Zeigen, Daumen hoch
* Saite spannen: Mit beiden Händen nah beieinander pinchen und auseinanderziehen. Beim Loslassen bleibt die Saite an dieser Stelle hängen. Kürzere Saiten klingen höher.
* Zupfen mit Zeige- und Mittelfinger (einstellbar). Die Geschwindigkeit bestimmt Lautstärke und Helligkeit, die Stelle auf der Saite den Klangcharakter (nah am Ende eher hell und dünn, in der Mitte warm und rund).
* Mehrere Saiten gleichzeitig, auch mit beiden Händen und als Strumming über alle Saiten
* Saiten umhängen (Ende mit Pinch greifen und ziehen), löschen (Faust auf die Saite halten), abdämpfen (ruhige offene Hand auf die Saite legen)
* Eingebauter Klang: erweitertes Karplus-Strong mit Gitarrenkorpus und Hall
* MIDI-Ausgang mit Velocity, Notenlänge, Helligkeit als CC 74, optional MPE mit Feinstimmung per Pitch Bend
* Grafik mit wgpu: Bloom, GPU-Partikel beim Zupfen, schwingende Saiten, fünf Farbschemata und eigene Farbschemata als TOML-Datei, die beim Speichern sofort übernommen werden
* Einstellungsfenster für Optik, Stimmung (Grundton, Tonleiter), Spielgefühl (Anschlag kalibrieren), Klang, MIDI, Saiten und Tracking
* Demo-Modus ohne Kamera sowie Aufnahme und Wiedergabe von Handbewegungen

## Installation

Du brauchst [Rust](https://rustup.rs) 1.88 oder neuer.

### macOS

```sh
brew install onnxruntime   # empfohlen: schnelles Handtracking, nutzt CoreML
git clone https://github.com/FionaPreroll/cam-instrument
cd cam-instrument
cargo run --release
```

Beim ersten Start fragt macOS nach der Kamera-Berechtigung (für das Terminal, aus dem du startest). Für eine eigenständige App mit eigener Berechtigung:

```sh
scripts/macos-bundle.sh
open target/release/cam-instrument.app
```

Das Skript packt eine vorhandene ONNX Runtime gleich mit in die App.

### Linux

```sh
# Debian/Ubuntu
sudo apt install build-essential pkg-config libasound2-dev libudev-dev libv4l-dev libxkbcommon-dev libwayland-dev libclang-dev
git clone https://github.com/FionaPreroll/cam-instrument
cd cam-instrument
cargo run --release
```

Dein Benutzer muss die Kamera lesen dürfen (meist Gruppe `video`). Für schnelles Handtracking ONNX Runtime 1.20 oder neuer installieren, zum Beispiel aus den [GitHub-Releases](https://github.com/microsoft/onnxruntime/releases) (Datei `libonnxruntime.so` nach `/usr/local/lib` kopieren) oder per `pip install onnxruntime` und dann:

```sh
export ORT_DYLIB_PATH=$(python3 -c "import onnxruntime, os, glob; print(glob.glob(os.path.dirname(onnxruntime.__file__) + '/capi/libonnxruntime.so*')[0])")
```

### Ohne ONNX Runtime

Das Programm läuft auch ohne ONNX Runtime. Es rechnet dann mit [tract](https://github.com/sonos/tract) in reinem Rust und wählt automatisch das leichtere Handmodell. Das ist etwas langsamer und ungenauer, reicht aber zum Spielen. In der Statuszeile oben links steht, welches Rechenwerk läuft.

## Bedienung

| Geste | Wirkung |
| --- | --- |
| Beide Hände nah beieinander pinchen, auseinanderziehen, loslassen | Neue Saite spannen |
| Finger schnell durch eine Saite bewegen | Zupfen (schneller ist lauter und heller) |
| Ein Saitenende mit Pinch greifen und ziehen | Saite umhängen und neu stimmen |
| Faust etwa eine Sekunde auf eine Saite halten | Saite löschen |
| Offene Hand ruhig auf eine Saite legen | Saite abdämpfen |
| Daumen hoch etwa eine Sekunde halten | Einstellungen öffnen oder schließen |

| Taste | Wirkung |
| --- | --- |
| Tab oder F1 | Einstellungen |
| F | Vollbild |
| C | Alle Saiten löschen |
| T | Nächstes Farbschema |
| S | Hand-Skelett ein/aus |
| H | Statuszeile ein/aus |
| Esc oder Q | Beenden |

Die Saiten werden beim Beenden gespeichert und beim nächsten Start wiederhergestellt.

### Kommandozeile

```sh
cam-instrument --demo                    # ohne Kamera ausprobieren
cam-instrument --list                    # Kameras und MIDI-Ports anzeigen
cam-instrument --camera 1 --theme Aurora
cam-instrument --midi "IAC" --no-audio   # nur MIDI an einen vorhandenen Port
cam-instrument --record spiel.jsonl      # Handbewegungen aufnehmen
cam-instrument --replay spiel.jsonl      # und wiedergeben
cam-instrument --help                    # alle Optionen
```

## Mit der DAW verbinden

Standardmäßig legt cam-instrument einen virtuellen MIDI-Ausgang namens „cam-instrument“ an. In den Einstellungen unter MIDI kannst du stattdessen einen vorhandenen Port wählen, den Kanal ändern oder MPE einschalten. Wer nur über die DAW spielen will, schaltet unter Klang den eingebauten Klang aus (oder startet mit `--no-audio`).

**Bitwig Studio (macOS und Linux):** Settings, Controllers, „Add Controller“, „Generic“, „MIDI Keyboard“ und als Eingang „cam-instrument“ wählen. Dann auf einer Instrumentenspur spielen. Für MPE den Controller „MPE Keyboard“ nehmen und in cam-instrument MPE einschalten.

**FL Studio (macOS):** FL Studio sieht virtuelle Ports anderer Programme nicht immer. Sicherer ist der IAC-Treiber:

1. Programm „Audio-MIDI-Setup“ öffnen, Fenster, MIDI-Studio einblenden, „IAC-Treiber“ doppelklicken und „Gerät ist online“ anhaken.
2. In cam-instrument unter MIDI „Vorhandener Port“ und den IAC-Bus wählen (oder `--midi IAC`).
3. In FL Studio unter Options, MIDI Settings den IAC-Eingang aktivieren und einem Kanal zuweisen.

**Andere DAWs (Ableton Live, Reaper, Logic):** Den Port „cam-instrument“ (oder den IAC-Bus) als MIDI-Eingang aktivieren.

## Eigene Farbschemata

In den Einstellungen unter Optik lassen sich alle Farben, Bloom, Partikel und der Kamerahintergrund live verändern. „Als eigenes Farbschema speichern“ legt eine TOML-Datei im Ordner für eigene Farbschemata ab (`cam-instrument --list` zeigt ihn an, unter Linux meist `~/.config/cam-instrument/themes`, unter macOS `~/Library/Application Support/de.cam-instrument.cam-instrument/themes`). Änderungen an diesen Dateien werden beim Speichern sofort übernommen. Die mitgelieferten Schemata in [themes/](themes/) zeigen alle Felder.

## Entwicklung

```sh
cargo test --workspace                           # alle Tests
cargo run --release -p cam-vision --example bench   # Geschwindigkeit des Handtrackings
cargo run -p cam-render --example snapshot       # Szene ohne Fenster als PNG rendern
cargo run -p cam-audio --example demo_wav        # Klangbeispiel als WAV
```

| Crate | Aufgabe |
| --- | --- |
| `cam-core` | Gemeinsame Typen (Hände, Kamerabilder, Zeit, Aufnahmen) |
| `cam-capture` | Kamera über nokhwa (AVFoundation, V4L2), Standbilder |
| `cam-vision` | MediaPipe-Hands-Pipeline mit ONNX Runtime oder tract, Glättung |
| `cam-gesture` | Gestenerkennung mit Hysterese |
| `cam-instrument` | Saiten spannen, greifen, löschen, Zupf-Erkennung, Tonhöhe |
| `cam-audio` | Saiten-Synthese, Korpus, Hall, Ausgabe über cpal |
| `cam-midi` | MIDI-Ausgang über midir, Notenlängen, MPE |
| `cam-render` | wgpu-Renderer mit Bloom, Partikeln und Farbschemata |
| `cam-app` | Programm mit Fenster, Einstellungen und Demo-Modus |

Der ausführliche Architektur- und Umsetzungsplan steht in [docs/PLAN.md](docs/PLAN.md). Hinweise zu den mitgelieferten Modellen und Testbildern stehen in [NOTICE.md](NOTICE.md).
