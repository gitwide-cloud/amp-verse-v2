# AMP Verse Downloader

Enable this engine from Add-ons. Test with `providers` and `{}`. Disable it to stop the process. Data is stored separately from the built-in engine.

Original preserves the source bytes. MP3 and M4A conversion runs locally using AMP's streaming decoder and bundled Rust encoders. Android requires neither a server nor a separate converter installation. For unsupported input codecs choose Original. Conversion accepts up to 12 hours of source audio with a 30-minute processing deadline.

Only the exported API is available. Host calls require the listed grants. Native programs run with your account permissions.
