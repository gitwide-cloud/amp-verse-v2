# Quick analysis

Phase G follows gitwide-cloud/amp-verse-v2 issue 10 and its revisions. No v1 worker, model, or analysis module was copied. The Symphonia probe, packet selection and bounds checks in src/scan.rs follow crates/engines/player/src/decode.rs at the start of Phase G. Quick keeps native rate mono PCM with a 256 MiB limit.

The tempo estimate uses autocorrelation of positive RMS differences, octave scoring and parabolic interpolation. Chroma correlation combines Krumhansl–Kessler and Temperley profiles. The loudness and true peak of the mono signal come from ebur128. rusty-chromaprint 0.3 uses the test2 preset, its own 11025 Hz resampler and compressed output for AcoustID. A SHA-256 digest identifies file contents independently of the acoustic fingerprint.

The release benchmark generates its own four-minute stereo PCM file. It times file reading, hashing, decoding, analysis and fingerprint compression. It excludes fixture creation, Core routing and network operations.
