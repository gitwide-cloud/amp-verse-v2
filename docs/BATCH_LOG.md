# AMP Verse v2 batch log

## Phase A · Foundations and Core

Candidate for alpha.1. Core routes API v1 requests to monitored engines. The desktop and local server share the demo and development console. TypeScript is generated from Rust. See [the contract](ENGINE_API.md).

Windows verification covered 11 Rust tests (five router, four API and SDK, two host), two Vitest checks and one Playwright scenario on both debug and release server binaries. The desktop checks captured [echo](desktop-echo.jpg) and [ping](desktop-ping.jpg) while the clock advanced. The read-only [v1 scan](LEGACY_SCAN.md) found 12 test matches. Cargo deny passed licenses and advisories.

GitHub rejected main protection with HTTP 403 on this private plan and secret scanning with HTTP 422. Push protection depends on that feature. Keep PRs gated on both CI jobs manually and run Gitleaks on the full history. Neither Windows certificate store had an available code-signing certificate and the new repo had no signing secrets. No keys were created. Signing remains blocked.
