# Podcast provenance

All ports use gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e (MIT).

- crates/amp-core/src/podcast_feed.rs → src/feed.rs, including RSS and Atom logic, ID generation and tests. Added ts-rs derives.
- crates/amp-core/src/lib.rs → src/lib.rs for the supported audio extension check.
- apps/amp-player/src/podcasts.rs → src/cache.rs, src/engine.rs, src/transfer.rs, fixtures/feed.xml and src/tests.rs. Preserves duration parsing, episode naming by ID, feed fixtures, local state, size limits and transfer tests. The network layer now uses validated redirects and HTTP ranges. The offline tests replace live publisher and loopback tests.
- apps/amp-player/src/podcast_cache.rs → src/cache.rs. Managed download checks now include a content digest. The cache tests exercise expiry and pinned files.

The engine omits egui, live directory search and rendering tests. It stores subscriptions and progress under its own profile. No v1 profile is imported.
