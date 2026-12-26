From gitwide-cloud/amp-downloader at 82fd1f170324d970258f0baf62ac798243b9d092 (MIT). Copied src/engine.rs, src/transcode.rs, src/provider/mod.rs, src/provider/process.rs, src/plugin_queue.rs, src/name_match.rs and src/name_fold.rs. Removed CLI derives and process-wide notifications, restricted file types and error reporting. No provider payload is included.
Copied tests/name_matches.json from the same revision for the original matching tests.

Local conversion uses AMP PCM and these pinned crates. SHA-256 checksums are recorded in Cargo.lock and license texts are distributed under addons/downloader/LICENSES.

- rusty_mp3 1.8.1 (Apache-2.0, bundled libm terms included), streaming stereo CBR.
- rusty_aac 2.3.1 (Apache-2.0), streaming AAC-LC.
- mp4 0.14.0 (MIT), audio-only M4A muxing.

The legacy Android FFmpegKit dependency is excluded. The local path starts no external process.
