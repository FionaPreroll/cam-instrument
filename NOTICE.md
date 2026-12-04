# Fremde Bestandteile

## MediaPipe-Hands-Modelle

`models/palm_detection_full.onnx`, `models/hand_landmark_full.onnx` und
`models/hand_landmark_lite.onnx` sind aus den TensorFlow-Lite-Modellen von
[MediaPipe](https://github.com/google-ai-edge/mediapipe) (Google LLC)
konvertiert (tflite → ONNX mit tf2onnx, Gewichte unverändert).
Lizenz: Apache License 2.0, https://www.apache.org/licenses/LICENSE-2.0

Model Card: https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Hand%20Tracking%20(Lite_Full)%20with%20Fairness%20Oct%202021.pdf

## Testbilder

Die Bilder in `tests/data/*.jpg` stammen aus den Test-Assets von MediaPipe
(`storage.googleapis.com/mediapipe-assets`, Apache License 2.0).
`tests/data/mediapipe_reference.json` enthält die Ergebnisse der offiziellen
MediaPipe-Python-Bibliothek auf diesen Bildern und dient als Referenz für die
Tests der Rust-Pipeline.
