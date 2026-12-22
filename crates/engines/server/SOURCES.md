# Phase J sources

See src/auth.SOURCES.md for v1 device_auth.rs and Ed25519 differences, src/transport.SOURCES.md for TLS and backup.SOURCES.md for the recovery boundary. The new transport does not use v1 certificate negotiation, password forwarding, or the v1 service registry. HLS, peer catalog replication and updater integration remain pending.
