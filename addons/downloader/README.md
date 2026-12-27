# AMP Verse Downloader

Enable this engine from Add-ons. Test with `providers` and `{}`. Disable it to stop the process. Data is stored separately from the built-in engine.

Original preserves source bytes. MP3, Opus and FLAC conversion runs on the downloading device. Existing M4A settings remain compatible. After a provider sync, Android uses the installed mobile runtime. Conversion accepts up to 12 hours of audio with a 30-minute processing deadline.

FLAC downloads already in FLAC retain their original bytes. Other inputs use AMP's 48 kHz stereo decoder and the Apache-2.0 licensed flacenc encoder, writing 24-bit samples one frame at a time. Converting a lossy file to FLAC cannot restore missing detail. Choose Original to preserve sample rate, channels and tags.

Only the exported API is available. Host calls require the listed grants. Native programs run with your account permissions.
