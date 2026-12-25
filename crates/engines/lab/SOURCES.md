From gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e
- crates/amp-core/src/lab_processing.rs → src/processing.rs
- crates/amp-core/src/stem_mix.rs → src/stem_mix.rs (gains and changed)
- apps/amp-player/src/lab_recorder.rs → src/lib.rs (wav_has_audio)

- Windows audiobook output uses the system Media Foundation AAC encoder via Windows.Media.Transcoding and the windows crate (MIT OR Apache-2.0). No encoder binaries or third-party audio are bundled. The profile requests mono AAC at 48 kHz and 64 kb/s. Chapter verification uses the shared Bookshelf Nero chapter parser.
