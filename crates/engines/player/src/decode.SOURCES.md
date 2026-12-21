# Decoder sources

The output contract follows gitwide-cloud/amp-verse commit 0312c7751c4af41de83697e278581619bbdf7c0e, apps/amp-player/src/mixer.rs around line 2525. That mixer starts FFmpeg for interleaved stereo f32 PCM at the selected output rate. No decoder implementation was copied. The v2 local decoder uses Symphonia with a fixed 48 kHz mixer rate and linear interpolation. It accepts mono and stereo files. Its decoded PCM buffer is limited to 256 MiB per track.
