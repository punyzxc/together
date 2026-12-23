# Vendored: libfacedetection_rs (YuNet face detector)

- Source: https://github.com/ShiqiYu/YuNet, directory `rust/`
- Commit: `6e55db2de7f008c093048cc69384d98780a60cb4`
- Licence: BSD-3-Clause, Copyright (c) 2015-2019 Shiqi Yu (see `LICENSE` here).
  Binary distributions must reproduce the notice, so the application has to
  show it among its third-party licences.
- Model: the YuNet weights as `f32` tables in `generated/model_data.rs`,
  generated upstream from `src/facedetectcnn-data.cpp`. Embedded in the binary;
  nothing is loaded or downloaded at run time.

Changes against upstream:

- `ffi.rs`, `error.rs`, `build.rs`, examples and the `image` dependency are not
  taken. No build script runs.
- `detector.rs` is cut down to one BGR entry point that returns a borrowed
  slice; `result.rs` is cut down to the `Face` record; `mod.rs` replaces
  `lib.rs`.
- `crate::` paths are rewritten to `crate::yunet::` (edition 2021).
- Everything else is byte for byte apart from that path rewrite. The module is
  excluded from rustfmt and clippy, and is the only place allowed to use
  `unsafe` (AVX2 kernels behind a run-time CPU check, scalar code otherwise).

The network runs on the calling thread; there is no thread pool.
