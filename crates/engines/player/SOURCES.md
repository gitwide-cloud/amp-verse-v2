# Player sources

The v1 source is gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e under the MIT license.

- [Audio output and mixer](output.SOURCES.md)
- [Limiter, gain and transitions](src/dsp.SOURCES.md)
- [Decoder](src/decode.SOURCES.md)
- Stem switching follows the verification and source-time alignment behavior of `apps/amp-player/src/prepared_stem_playback.rs` at the revision above. No code copied. The v1 six-channel FFmpeg graph and disk cache are specific to three prepared parts. Stems renders the selected stereo part through Core. Player keeps the active clip on failure and switches at the current output frame on success.

The file apps/amp-player/src/engine.rs at this revision is the optional analysis process adapter. It contains no playback core. The v2 playback task combines the ported mixer behavior with queue state and asks Library for each song through Core. The existing loudness metadata types and validation tests live in the Library data crate. DJ and station handoff depend on engines that come later.
