# AMP Verse v2 batch log

## Phase A · Foundations and Core

Candidate for alpha.1. Core routes API v1 requests to monitored engines. The desktop and local server share the demo and development console. TypeScript is generated from Rust. See [the contract](ENGINE_API.md).

Windows verification covered 11 Rust tests (five router, four API and SDK, two host), two Vitest checks and one Playwright scenario on both debug and release server binaries. The desktop checks captured [echo](desktop-echo.jpg) and [ping](desktop-ping.jpg) while the clock advanced. The read-only [v1 scan](LEGACY_SCAN.md) found 12 test matches. Cargo deny passed licenses and advisories.

GitHub rejected main protection with HTTP 403 on this private plan and secret scanning with HTTP 422. Push protection depends on that feature. Keep PRs gated on both CI jobs manually and run Gitleaks on the full history. Neither Windows certificate store had an available code-signing certificate and the new repo had no signing secrets. No keys were created. Signing remains blocked.

[Alpha 1](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.1) shipped the CI server after [PR #1](https://github.com/gitwide-cloud/amp-verse-v2/pull/1) passed both platforms. The unsigned desktop installer stayed in CI.

## Phase B · Library

Alpha.2 adds all ten Library methods to Lite, Full and Server. The [v1 source inventory](../crates/engines/library/SOURCES.md) covers storage, metadata, search and sorting. The original validators also require shared policy, grid and playlist types. Those dependencies landed early. The legacy ffplay prototype stays outside Library.

Local Windows checks passed 426 data tests, 25 policy tests, 10 Library tests, and two Playwright scenarios including a console scan of a temporary WAV. A 20-tone folder round-tripped edits through the v1 reader. Cargo deny passed. The release engine test filtered and sorted 10,000 indexed synthetic tracks and produced 50 JSON rows in 13.6 ms. This single measurement excludes initial scanning and WebSocket transfer. Reproduce with `cargo test --release -p amp-library --lib first_page_through_engine -- --nocapture`.

Artwork returns an inline PNG data URL to avoid exposing a filesystem route. Unregistered IDs change on file moves. The signing and GitHub plan restrictions from A still apply.

Windows workspace total was 472 passed. Desktop library.stats returned zero counts on a fresh profile. CI caught missing Node type declarations for the generated WAV test. Adding the types to the test workspace fixed local lint without changing the app.
