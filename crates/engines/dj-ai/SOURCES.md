# DJ⚡Ai provenance

Adapted from gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e (MIT).

- apps/amp-cast/src/song_requests.rs → src/queue.rs. Preserves FIFO order, replay checks, the 100-request and 256-history limits, and adapts the bounded queue test. Core supplies the caller. Guest authorization and session lifetime belong to Remote. The v1 axum station test is specific to the old station endpoint and is replaced with engine routing tests.
- See planner.SOURCES.md for transition selection.

The orchestration loop, durable queue file and TypeScript generator are new.
