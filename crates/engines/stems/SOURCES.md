# Stems provenance

Legacy reference gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e.

- apps/amp-player/src/playlist_stem_prep.rs provided the deduplication and 1,000-track batch limit. Core resolves playlists and songs in v2.
- crates/amp-stems/src/lib.rs and crates/amp-stem-worker/src/lib.rs informed cancellation and windowed separation. Their fixed multi-output SCNet buffers and external process protocol do not match the selected Spleeter vocals graph. The new Rust adapter uses the graph contract in sherpa-onnx scripts/spleeter/unet.py and separate_onnx.py.
- crates/amp-core/src/stem_mix.rs remains in Library data for legacy defaults. The new cache uses two-part Opus and keeps legacy SQLite stem_archive.rs files untouched.
- apps/amp-player/src/prepared_stem_playback.rs informed playback switching. See Player SOURCES.md.
- No model or runtime is embedded. Model provenance and CPU results are in docs/STEMS_MODELS.md.
