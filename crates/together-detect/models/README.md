# Face networks

Parts of MediaPipe Face Landmarker by Google, licensed under the Apache License 2.0
(<https://www.apache.org/licenses/LICENSE-2.0>).

- Source: `https://storage.googleapis.com/mediapipe-models/face_landmarker/face_landmarker/float16/latest/face_landmarker.task`, taken on 2026-12-23,
  SHA-256 `64184e229b263107bc2b804c6625db1341ff2bb731874b0bcc2fe6544e0bc9ff`. The two files are the unchanged members of that archive.
- `face_landmarks_detector.tflite`: 478 points in a 256 x 256 picture ([model card](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20MediaPipe%20Face%20Mesh%20V2.pdf)).
- `face_blendshapes.tflite`: 52 expression values from 146 points ([model card](https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Blendshape%20V2.pdf)).

They describe the shape of a face, not whose it is. Results are never stored or sent.
