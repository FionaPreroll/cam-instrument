# Third-party components

## MediaPipe Hands models

`models/palm_detection_full.onnx`, `models/hand_landmark_full.onnx` and
`models/hand_landmark_lite.onnx` are converted from the TensorFlow Lite models
of [MediaPipe](https://github.com/google-ai-edge/mediapipe) (Google LLC)
(tflite → ONNX with tf2onnx, weights unchanged).
License: Apache License 2.0, https://www.apache.org/licenses/LICENSE-2.0

Model card: https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Hand%20Tracking%20(Lite_Full)%20with%20Fairness%20Oct%202021.pdf

## Test images

The images in `tests/data/*.jpg` come from the MediaPipe test assets
(`storage.googleapis.com/mediapipe-assets`, Apache License 2.0).
`tests/data/mediapipe_reference.json` contains the results of the official
MediaPipe Python library on these images and serves as the reference for the
tests of the Rust pipeline.
