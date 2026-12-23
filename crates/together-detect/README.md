# together-detect

Everything runs locally on pixels already in memory. No file or network I/O.

- `find_tiles(FrameRef)`: camera tiles of a call window from one frame. Needs a
  flat call background and rounded tile corners. An empty result, or a missing
  tile, means manual selection.
- `FaceFinder` / `FaceTracker`: face box, five landmarks and score, then One
  Euro smoothing (Casiez et al., CHI 2012; cutoff 0.7 Hz at rest, beta 2.0 per
  eye distance per second, speed cutoff 0.3 Hz) and a 400 ms hold.
- Range: the lag stays within 2 samples from about 0.1 px per sample (30 px eye
  distance). Slower drift lags more (2.7 samples at 0.05 px, 15 Hz), which is
  below a pixel.
- Model, licence and source: `src/yunet/README.md`.
- Test image: `tests/fixtures/README.md`.
- Timings: `cargo run --release -p together-detect --example face_bench`.
