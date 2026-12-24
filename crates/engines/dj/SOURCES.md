# Two-deck DJ

Source revision [gitwide-cloud/amp-verse, 0312c7751c4af41de83697e278581619bbdf7c0e](https://github.com/gitwide-cloud/amp-verse/tree/0312c7751c4af41de83697e278581619bbdf7c0e) (MIT).

- `apps/amp-player/src/dj_match.rs` copied to `src/dj_match.rs` with its tests.
- `apps/amp-player/src/mixer.rs` ported the 200 Hz / 2 kHz band split, gain limits, cutoff filter and per-frame voice transport to `src/mixer.rs`. Equal-power crossfade follows `crates/amp-core/src/show.rs::crossfade_weights`.
- `apps/amp-player/src/hot_cues.rs::slot` and `apps/amp-player/src/sampler.rs` supplied numbered cue lookup, nine preloaded pads, the 30-second sample cap and 0.7 master gain. `src/lib.rs` resolves audio and cue data through Library. The real-time voice bank lives in `src/mixer.rs`.
- `crates/amp-dj-policy` supplies tempo matching. See the workspace policy crate for its source and tests.
- `../../amp-output/src/lib.rs` reuses the v2 Player CPAL adapter and tests. Its port notes are in `../player/output.SOURCES.md`. Audio decoding uses the shared amp-pcm crate.

The v1 egui widgets, subprocess decoders, six-channel stem path and native Signalsmith loader are coupled to the previous application. Deck control uses typed requests. Key lock uses stereo overlap-add with waveform matching. This implementation does not reproduce the full set of v1 performance routines, scratch gestures, broadcast encoder, or selectable transition styles. The scheduled transition is a clean equal-power fade. Headphone preview needs an explicitly selected output. Device names cannot guarantee the user has chosen a physically separate audio interface.
