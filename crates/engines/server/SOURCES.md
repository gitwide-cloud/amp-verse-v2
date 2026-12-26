# Phase J sources

See src/auth.SOURCES.md for v1 device_auth.rs and Ed25519 differences, src/transport.SOURCES.md for TLS and backup.SOURCES.md for the recovery boundary. The new transport does not use v1 certificate negotiation, password forwarding, or the v1 service registry. HLS, peer catalog replication and updater integration remain pending.

## Compact music streaming

Playback encoding uses rusty_mp3 1.8.1 (Apache-2.0, MIT notices for libm). Cargo.lock pins the crate and LICENSES/ contains its notices. The selector, cache policy and tests are original v2 code. No external converter or third-party service receives audio.
