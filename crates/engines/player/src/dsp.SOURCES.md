# Playback DSP

From gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e (MIT).

- crates/amp-core/src/limiter.rs copied to dsp/limiter.rs with its two tests. Stereo-linked 5 ms delay and 4× interpolated peak detection.
- crates/amp-core/src/loudness.rs and loudness_settings.rs supply the target range, gain limits and unity fallback. The original preparation reader and tests remain in amp-library-data. Playback measures decoded PCM in process with ebur128, replacing the external analysis probe for this path.
- apps/amp-player/src/player_sequence.rs supplies the linear envelope, converted to complementary frame gains for two streams. apps/amp-player/src/crossfade_settings.rs and loudness_settings.rs contain v1 preference and screen code. V2 settings use Core.
