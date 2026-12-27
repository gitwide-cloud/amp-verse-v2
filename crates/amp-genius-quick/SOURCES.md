# Quick analysis

Phase G follows gitwide-cloud/amp-verse-v2 issue 10 and its revisions. No v1 worker, model, or analysis module was copied. The Symphonia probe, packet selection and bounds checks in src/scan.rs follow crates/engines/player/src/decode.rs at the start of Phase G. Quick keeps native rate mono PCM with a 256 MiB limit.

The tempo estimate uses autocorrelation of positive RMS differences, octave scoring and parabolic interpolation. Chroma correlation combines Krumhansl–Kessler and Temperley profiles. The loudness and true peak of the mono signal come from ebur128. rusty-chromaprint 0.3 uses the test2 preset, its own 11025 Hz resampler and compressed output for AcoustID. A SHA-256 digest identifies file contents independently of the acoustic fingerprint.

The release benchmark generates its own four-minute stereo PCM file. It times file reading, hashing, decoding, analysis and fingerprint compression. It excludes fixture creation, Core routing and network operations.

## Sonic v1

Quick reuses the mono samples, FFT and 5 ms RMS envelope from the middle of the active audio, up to 60 seconds. It adds a 12-number descriptor to the existing Genius field map. Library stores a copy in `preparation.extensions["sonic"]`. Existing tracks can omit this field until they receive a fresh Quick scan.

- Values 0–5 average the amplitude shares for 30–125, 125–250, 250–500, 500–1500, 1500–4000 and 4000–12000 Hz, limited by the input sample rate.
- Values 6–8 measure spectral centroid relative to 12 kHz, flatness and change in band shares between frames.
- Values 9–11 measure dynamic contrast, attacks per second relative to 12, and confidence in a regular pulse.

Each value is rounded to four decimals in the range 0 to 1. Skip absent and all-zero vectors in similarity comparisons. This signal descriptor does not establish song identity, genre or ownership.
