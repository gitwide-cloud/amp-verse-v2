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

[Alpha 2](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.2) shipped the verified CI server after [PR #2](https://github.com/gitwide-cloud/amp-verse-v2/pull/2) passed both platforms.

## Phase C · Player

Alpha.3 adds playback, a queue, output selection, crossfade and loudness in Lite, Full and Server. See [the port notes](../crates/engines/player/SOURCES.md). At this revision engine.rs is an analysis adapter, so the playback port uses mixer.rs. CPAL handles output and Symphonia decodes audio without spawning FFmpeg. Library song lookup now permits Engine origins through Core. No screen signature changed.

Ten Player tests passed, including a paced null output, seek within 20 ms, four seconds of measured stereo overlap within 50 ms and normalized −8 and −20 LUFS tones within one LU of −14. Three browser tests passed. A temporary two-second WAV played through the server. Core logged the engine-origin lookup and the paused seek returned 1.22 s. Clippy and cargo deny passed.

Hardware was not exercised. This decoder accepts mono and stereo and limits each decoded buffer to 256 MiB (about 11 minutes 39 seconds). Long podcasts need streaming playback. Handoff to DJ and station receivers belongs with those engines. Windows signing and GitHub plan limits remain open.

[Alpha 3](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.3) followed [PR #5](https://github.com/gitwide-cloud/amp-verse-v2/pull/5). Pedro approved unsigned Windows installers for testing. Alpha 1 through 3 now include the matching unsigned CI installers with SHA-256 hashes. Future alphas follow this practice until signing is available.

## Phase D · Playlists

[Alpha 4](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.4) adds normal and smart playlists, learning, four import and export formats and playback via Core in every host. The engine shares the v1 data crate with Library and obtains configured roots via library.folders. See [sources](../crates/engines/playlists/SOURCES.md). Each playlist uses one library root. Reading members currently scans that root, so large network libraries may be slow. Learning updates are explicit via record_play.

Five playlist tests passed on Windows. The shared suite passed 433 of 434 on V. The remaining queue fixture passed separately after fixing the fixture timestamp to avoid network filesystem timestamp changes. No queue behavior changed. The browser scenario checks the engine-origin player.set_queue log entry using a generated tone and the null device.

Phase D CI passed 497 Rust tests on Ubuntu and 495 on Windows. Both ran two Vitest tests and four browser scenarios. The packaged Windows server played a temporary WAV through the null sink. Core logged player.set_queue with Engine origin. PR #9 merged before publishing alpha.4.

## Phase E · Podcasts and Lite

[Alpha 5](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.5) adds public RSS and Atom feeds, managed offline downloads, progress and playback through Core. See [podcast sources](../crates/engines/podcasts/SOURCES.md). The Player decodes episodes in bounded blocks so long shows can play without the music buffer limit. Lite and Full now have separate unsigned Windows installer assets. They share the app identity and use the same engines at this phase.

Nine offline podcast tests passed on Windows. Tests cover resume, changed validators, guarded deletion, non-public address rejection, RSS/Atom fixtures, cache and progress after restart and routing via FakeCore. Live providers and audio hardware were not used. Download runs in the Podcasts inbox and playback waits for the complete file. Progress is saved when the client calls set_progress. A decode error during playback currently stops the episode like end-of-file. The UI engine follows in F as ordered in the brief.

Phase E [PR #11](https://github.com/gitwide-cloud/amp-verse-v2/pull/11) passed 508 Rust tests on Ubuntu and 506 on Windows, including 12 Player tests. Both platforms passed two Vitest tests and five browser scenarios. The release server responded to Podcasts and played a generated playlist. The three uploads matched their hashes.

## Phase F · UI engine

[Alpha 6](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.6) adds per-client layout selection, persistent themes and isolated 64 KiB screen state. No design kit or screen changes. The phone threshold is a shorter side below 720 logical pixels on touch devices. Settings can override detection. The default theme name is system. The API package now exports the generated playlists, podcasts and ui modules.

Three Windows UI engine tests passed, covering device reports, theme announcements, setting preservation, state isolation, exact byte limits and restart. Added a Playwright console scenario for TV and per-client state.

Phase F [PR #12](https://github.com/gitwide-cloud/amp-verse-v2/pull/12) passed 511 Rust tests on Ubuntu and 509 on Windows. Both passed two Vitest and six browser scenarios. The release server selected the phone layout for a touch client and persisted screen state.

## Issue 7 · Library rows

[Alpha 7](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.7) supplies the Music page fields, stats and generated types. Preserved the full song cue array and added scan-time thumbnails. The artwork URL uses the existing inline data format with image-only CSP permission. Match and suggestion are populated by issue 6 next. Server and Genius values use the temporary defaults requested in issue 7. Release-mode CI now runs the 10,000-track page budget.

Issue 7 [PR #14](https://github.com/gitwide-cloud/amp-verse-v2/pull/14) passed 511 Rust tests plus two release latency reruns on Ubuntu and 509 Rust tests on Windows. Both passed two Vitest tests and six browser scenarios. The Ubuntu release engine page took 10.8 ms. The packaged server returned all ten new fields.

## Issue 6 · Shared search

[Alpha 8](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.8) adds amp-search to Library, Playlists, smart text filters, podcast subscriptions, episodes and downloads. The same matcher is intended for DJ, Remote and Discord when those engines land. Normalized Library fields are indexed at scan and refreshed after metadata edits. Damerau distance is bounded to words of at most 128 characters to limit the cost of pathological inputs. Longer terms still support exact and substring matching. Exact smart filters retain their explicit equality semantics.

## Shared search verification

PR #15, alpha.8. Ubuntu passed 516 workspace tests and three release repeats. Windows passed 514 workspace tests. Each ran two Vitest and six Playwright tests. The 10,000-song indexed typo query took 2.22 ms on the Linux release runner.

## Phase G — Genius (issue #10)

The revised brief replaces the original ONNX and Python workflow. Added the manager, Quick and Deep, file journal, Library preparation updates, generated types and console coverage. Local Windows tests passed 9 Quick and 18 Deep cases. One legacy throughput microbenchmark was ignored. Dedicated four-minute benchmarks run in CI.

Pending integration: the first-run screen and installer destination need Claude's route. The Server transport arrives in J and Android in Q. Until then the client contract uses a fake Server and the Android check covers the common dependency tree. Identification tests use synthetic HTTP responses, without live keys. The journal refuses file operations on registry-enrolled tracks to protect v1 identity. Undo retains preparation sidecars, which can prevent reusing a destination. Deep currently uses 4/4, heuristic vocals and a one-hour input cap.

PR #16 CI blocker: GitHub refused both push and PR jobs on Windows and Ubuntu before startup, citing account billing or a spending limit. The repository exposes zero self-hosted runners. Local Windows checks continue on V. WSL is unavailable. Merge and alpha.9 remain gated on green CI.

Local verification for #16 on Windows: strict Clippy passed for all four changed engine crates. Quick passed 9 tests, Deep 18, Library 13 across the initial run and corrected scan fixture, manager 5. The sixth manager test could not store a mock key on V. A separate icacls probe reported unsupported owner-only ACLs. Storage fails closed and the test remains enabled on CI. No real key used. Four-minute release benchmarks on V measured Deep 1.907 s. Quick with other builds active measured 1.514, 1.070, 1.600 and 1.200 s. With builds stopped it passed three consecutive runs at 1.062, 0.986 and 0.919 s. The 1.5 s limit can be missed under NAS contention.

## Phase H — Light stems (local branch phase-h)

Branched from the unmerged Phase G work per Pedro. CI, PRs, merges and release packaging remain pending while GitHub Actions is unavailable. Add-on manager #17 deferred at Pedro's request, including after its five comments.

Benchmarked three CPU model variants before implementation. See STEMS_MODELS.md. Added opt-in single-worker preparation, Lite delay, FIFO Opus cache, generated API, explicit playback switching and the shared amp-pcm decoder. Local Windows tests passed 7 Stems including verified FP16 inference and prepare/play, 11 Player and 2 PCM. Reconstruction noise power was below one millionth of input power for every quality. No real songs used.

Limitations: the external runtime and verified model must be installed separately. No Pixel or laptop test. The Lite delay throttles starting songs, without changing OS thread priority. V1 three-part prepared archives are not modified or converted. Fresh preparations use the two-part cache. The new console scenario still needs a host run.

## Phase I — DJ and DJ⚡Ai (local branch phase-i)

Local Windows tests passed 25 DJ policy, 9 DJ, 8 DJ⚡Ai, 6 Core router and 2 Lite host tests. The two-tone scheduled handoff began on frame 48,000 at 48 kHz across uneven audio callbacks. The automation tests cover restart persistence, manual takeover and upgrading a safe plan after Deep finishes. Core now checks the complete engine ID on announcements to keep dj.ai topics separate from dj.

The mixer uses Rust waveform overlap for key lock. Advanced v1 scratch, broadcast and transition-style routines remain outside this port. The shared decoder caps PCM at 256 MiB per song. Preview requires explicit device selection. Physical output and headphone checks remain pending. The test fixture uses null output. The Phase H strict Clippy rerun passed.
The Full host passed both tests including engine registration and private method rejection. Strict DJ and DJ⚡Ai Clippy passed. Both TypeScript files were regenerated. Playwright and release packaging remain pending.

## Phase J — Server (local branch phase-j)

The first loopback run passed 11 server tests, including two-process pairing and address propagation, wrong-pin refusal, tamper, replay, revocation, seven-day expiry, admin lockout, restore on restart and rollback. Device TLS is separate from the original loopback developer UI. No real keys, administrator passwords, router mappings, public listeners or user data were used.

Current boundaries: the desktop OS vault and protected production certificate directory need a supported filesystem. Local tests use memory-only identities because V does not support the required ACLs. Remote mode records an address for synchronization. Automatic UPnP/NAT-PMP, Tailscale and tunnel provisioning, address discovery and multi-path fallback are pending. No unverified external access is enabled by default. A private IP is required for LAN administration. The connection log retains the last 500 operations in memory. Sync currently carries endpoint metadata, without full HLS, playlist and catalog replication. Chunks are available by authenticated song ID. Genius forwards requests with device identity and flushes on sync, but automatic result push, local upload reconciliation and Android Keystore integration are pending. See backup.SOURCES.md for the backup allowlist. The existing loopback browser console is unchanged.
Final TLS provider run passed the same 11 tests. Full host registration and subscription tests passed (2). Strict server engine Clippy passed. Windows CI and releases remain pending.

## Phases K through O — deferred

Issue #17 requires the add-on host before Cast, Discord, Remote, Lab and Downloader. Pedro has paused that host pending Claude’s update. The open Codex issues and their comments were rechecked before moving to the independent Companion module. No add-on binaries have been put in the default hosts.

## Phase P — Companion (local branch phase-p)

The external Node module uses paired signing and pinned WebSockets. Desktop command delivery is opt-in with a short-lived at-most-once queue. The first Windows run passed 16 Rust tests. The action table is in COMPANION.md. Session actions require Remote, which is deferred. The module is independent of the default builds. No live Bitfocus hardware was used.
Final verification passed 17 Rust tests, including an actual Node 22 to Rust signed seek through the pinned WebSocket and Core. Five Node module tests passed, covering all ten actions. Strict server Clippy passed.

## Phase Q — Android host (local, partial)

Added a shared Tauri command/event bridge, Android app data directory, phone/TV host, Lite and Full dependency checks in CI, unsigned build script and manual signing instructions in ANDROID.md. Both Cargo graph checks passed for ARM64. No APK or emulator claim. This machine lacks the Android SDK, NDK, JDK and emulator. The build stopped at ANDROID_HOME. A separate Tauri init attempt hit AssetDirOutsideOfAppRoot on both mapped and UNC paths. No devices or signing keys used.

The V drive rejected pnpm project symlinks. Used a disposable UI copy with npm dependencies resolved from the package manifests. Vite built and both Vitest API tests passed. Frozen pnpm verification still needs CI. No release or merge.
Windows debug server built with cargo build --locked -p amp-server. All 10 Playwright console tests passed in Edge against that server using a disposable profile, including Genius, Stems, DJ, DJ AI and Server. These checks cover the browser transport only.

### Local Windows follow-up — server connection history

The device registry now retains the latest 500 connection records across server restarts. Only timestamp, peer IP, allowlisted operation and outcome are stored. A logging failure is reported separately so callers do not retry completed commands. Server engine tests passed (17 regular and 1 optional Node Companion integration). The earlier in-memory limit in Phase J is superseded. No change to the API shape.

## Local Windows alpha.14 — independent engines

Pedro clarified that engines must be usable before installer management. For local testing the Full and Server hosts register Cast, Discord, Remote, Lab and Downloader directly. Companion remains separate. This supersedes the earlier K–O hold. Add-on installation, third-party integration and updates are still deferred. Desktop Lite includes Genius analysis under the current plan. Android gets the manager without the local analysis workers.

- K. Cast passed six tests, including fake DLNA, Google control and relative PCM delays. Google receiver enrollment is manual. The OBS and AMP endpoints need a PCM producer. Automatic mix routing, a paired remote Cast receiver, live hardware and radio remain outstanding.
- L. Discord passed two fake gateway tests. The authenticated command adapter, role gating and pairing are present. Socket and REST hosting, slash command registration and voice are pending.
- M. Remote supports session switches, guest search, approval, blocking, a local polling API and QR, and optional Quick Tunnel process support. No production LAN control listener, custom-domain provisioning, HTTPS fallback or finished guest screen. Real tunnels were not opened.
- N. Lab passed five tests including a tone round trip, split and mix, and blind audio. Live input, independent four-stem separation, all effects and compressed exports are incomplete.
- O. Downloader passed eight tests with fake providers and matching fixtures. Trusted provider programs and a converter are external dependencies. No provider is bundled. Installer management, account integration and the v1 station queue bridge are pending.
- Stems passed six tests plus two real model tests. Local x64 portable builds can load pinned model/runtime files from an adjacent stems folder. The installer omits these pending redistribution review.
- DJ and DJ AI passed 20 tests. Genius passed six tests. The positive server key-storage test still fails on network storage lacking owner-only ACL support. No fallback to plaintext without owner protection was introduced.
- Windows Full and server compiled with optimizations. The unsigned NSIS package built. Two common-host tests and all 15 Playwright console tests passed. The desktop executable passed WebView2 Echo, clock and ping with 19 manifest entries including Demo. UI dependencies used the temporary npm copy described under Phase Q. No installed-package test or CI release.
- Android Lite and Full dependency checks passed. JDK 17 and Rust ARM64/x86_64 targets were verified. Using an extended UNC path for the Tauri process cleared the earlier path check. SDK and NDK installation awaits license acceptance. No APK or emulator test.
Server passed 21 tests including paired catalog sync, the 256-bit TLS 1.3 suite check and Node Companion. See SERVER_PROGRESS.md for remaining connectivity gaps.
Remote passed five tests including a fake tunnel process, QR fetching, role and switch enforcement, request limits, path filtering, password lockout and disabling. Strict Clippy passed for all five new engines and the common host. Android SDK licensing is still pending.

### Linux server alpha.14 local package
Built d8aace6 with the server feature for x86_64-unknown-linux-gnu using Debian 12 libraries. The archive under Build/artifacts/Linux-alpha14 passed SHA-256, executable mode and ELF checks. All 394 required dynamic symbol names were present across the seven linked libraries and the Linux loader (Build/linux-x64/imports.py). Highest referenced glibc version is 2.35. These are static checks only. Linux startup, audio and optional stems runtime remain unverified.

### Remote guest polling on Windows alpha.14
Expanded the existing session smoke test to poll over loopback, fetch QR SVG, search a temporary empty library, disable requests through Core, confirm HTTP 403 and verify access ends on stop. The focused test and all 15 Playwright tests passed against the local server. No external tunnel or guest screen was used.
The loopback test also confirmed that re-enabling requests leaves a blocked guest ID denied (403) while a second guest ID can search (200). All 15 Playwright checks passed. This tests ID-level blocking only.
Remote now sends Cache-Control no-store across the guest router, including command replies and errors. The malformed JSON regression failed before the change and all six Remote tests passed after it. Local source only, existing alpha.14 packages predate this change.

### Server refresh at 89529ea
Both optimized server builds now include guest no-store handling in Build/artifacts/Servers-alpha14-89529ea with SHA-256 checksums. Windows passed all 15 Playwright checks including 200 and 403 command response headers. Linux passed archive, ELF and 394 symbol checks, with no Linux runtime available. Desktop installer and original packages remain unchanged.

### Standalone server package check
Added tools/check-server.mjs beside the refreshed server packages. With Node 22.15 or later run node check-server.mjs ./amp-server after extracting on Linux, or node check-server.mjs ./amp-server.exe on Windows. The Windows release served the embedded console, answered ping and echo, reported all 19 registry entries running and wrote an isolated Core log. The check refused an occupied port. Linux runtime remains untested.

### Lab rendering
All six Lab tests passed. A generated stereo fixture verified both channels sample by sample through a five-frame crossfade centered on the 4096-frame render block boundary. This checks the offline editor only.

### Lab project discovery
Added LocalUi lab.projects and regenerated the Lab IdList type. The regression first reproduced the missing API, then all seven Lab tests passed, including project discovery after restart and separation of recordings and projects. All 16 Playwright tests passed against the rebuilt Windows release server, including create/list/open through the console. Previously staged packages predate this change.

### Server packages at 5a25a56
Build/artifacts/Servers-alpha14-5a25a56 includes Windows and Linux x64 servers, checksums and an updated Node smoke test. The packaged Windows server passed create/list/reopen in a fresh Lab profile and all 19 engine checks. The Linux archive passed permission, checksum, ELF and 394 symbol checks. Linux startup still needs a Linux runtime.

### Lab master processing
project_render accepts optional fx for three-band EQ and low-pass or high-pass processing of the mix. Existing requests bypass the processor. The renderer shares its DSP with blind playback and keeps independent stereo state across blocks. Generated Render and Processing declarations in ui/api/lab.ts. All eight Lab tests and strict all-target Lab Clippy passed. The regression reproduced ignored settings before implementation, then verified channel isolation, filter continuity, invalid settings rejection and an unchanged project. Staged servers and desktop predate this change.

### Windows Full and server refresh 8d3a645
Staged unsigned NSIS, portable desktop, Windows server, test launchers and checksums in Build/artifacts/Windows-alpha14-8d3a645. All 16 Playwright tests passed. Desktop WebView2 passed echo, clock, ping and Lab project checks. Both hosts rendered the expected half-amplitude stereo samples through project_render with master EQ. Standalone server smoke passed, checksums verified and Gitleaks reported no findings in the staged folder. Installer was built without installing it. Linux package still predates master processing.

### Linux master processing refresh
Built Linux x86-64 from 165f44b (same engine code as 8d3a645) and staged both servers under Build/artifacts/Servers-alpha14-8d3a645 with checksums and check-server.mjs. Windows passed the packaged smoke check. Linux verified 394 required symbol names including loader support and all 393 versioned imports against the specific Debian 12 libraries (Build/linux-x64/versions.py). Archive permissions and checksum passed. Gitleaks reported no findings in scanned text only. Linux launch remains untested.

### Lab stereo echo
Added optional echo to project_render with bounded delay, decay and repeat count, including the final repeat after the last clip. Regenerated the TypeScript contract. The new regression first reproduced ignored echo settings, then checked all 9,601 stereo frames and invalid inputs. Nine Lab tests and strict all-target Clippy passed. Local source only, staged packages predate echo.

### Lab lo-fi
Added optional lo-fi bit reduction and stereo sample hold to project_render before echo. Regenerated TypeScript. The regression first reproduced ignored settings and now checks channel values across a block boundary, saturation, the echo tail and input bounds. All ten Lab tests and strict all-target Clippy passed. Local source only, staged builds predate echo and lo-fi.

### Lab robot effect
Optional project_render robot applies stereo ring modulation after the master filter and before lo-fi and echo. Regenerated TypeScript. The test first reproduced ignored robot settings and now verifies both channels at five oscillator phases across a block boundary plus invalid input rejection. All eleven Lab tests and strict all-target Clippy passed. Existing packages still predate echo, lo-fi and robot.

### Lab effects package refresh 23ecd33
Staged Windows Full, unsigned NSIS and Windows Server under Build/artifacts/Windows-alpha14-23ecd33 and both x64 servers under Servers-alpha14-23ecd33. The combined robot, lo-fi and echo console regression failed against the older build and passed with exact stereo samples on Windows Server and desktop WebView2. All 16 browser tests and the packaged server smoke test passed. Checksums verified and Gitleaks found no leaks in scanned content. Linux archive, permissions, 394 symbol names and 393 versioned imports checked. No Linux launch or installer execution.

### Lab stereo reverb
Added optional project_render reverb after echo and regenerated TypeScript. The impulse regression first reproduced the missing tail. It now checks stereo decay, exact bypass duration and samples, and invalid settings. All 12 Lab tests and strict all-target Clippy passed. Local source only. Listening quality and packaged builds with reverb remain unverified.

### Lab WAV export
LocalUi export_wav returns original file bytes in resumable chunks up to 64 KiB. Destination selection stays with the client. The regression first reproduced the missing method and now verifies two-chunk reassembly, exact decoded samples, EOF and path rejection. All 13 Lab tests and strict all-target Clippy passed. Regenerated TypeScript and rebuilt Windows Full and Server. All 16 Playwright tests passed on the rebuilt server including WAV export and reverb. Staged packages still predate both features.

### WAV and reverb package refresh 8a1086f
Staged portable Windows Full, unsigned NSIS and server in Build/artifacts/Windows-alpha14-8a1086f and both servers in Servers-alpha14-8a1086f. Desktop WebView2 and all 16 packaged Windows server browser tests passed, including Lab reverb and WAV byte checks. Server smoke, checksums, Linux archive, 394 symbol names and 393 versioned imports passed. Gitleaks found nothing in the content it scanned. Linux execution and installer execution remain untested. The console returns WAV chunks and has no file-save dialog.

### Streaming WAV client
Added exportWav to @amp/api so a screen can pull validated WAV chunks, stop and resume without buffering a whole recording. Seven client tests and strict TypeScript passed. A local Node harness against packaged Windows Server 8a1086f stopped after 65,536 bytes, resumed over the WebSocket client and verified all 34,000 generated samples. No screens changed. File selection and writing remain with the caller.

### Browser subscription recovery
Fixed silent topic loss after a socket disconnect. The next request or subscription restores remaining listeners without repeating interrupted commands. The regression failed first, then all eight client tests and strict TypeScript passed. A loopback client against Windows Server 8a1086f recovered live clock announcements after a forced disconnect and ping. WAV resume still matched all 34,000 samples. Local client source only. Existing embedded consoles predate this fix.

### Browser recovery package refresh beb02b1
Added a Playwright socket disconnect test. The old console stopped updating its clock after reconnecting. The rebuilt console restored the clock on the next Echo request. Svelte checks passed with zero warnings and errors, all 17 browser tests passed, and desktop WebView2 and Windows server smoke checks passed. Staged Windows-alpha14-beb02b1 and Servers-alpha14-beb02b1 under Build/artifacts. Verified the new asset name in both server binaries plus Linux archive, ELF, and Debian import checks. Linux startup and the unsigned installer remain untested.

### DJ deck robot
Added LocalUi set_robot and per-deck robot_hz and robot_mix, including generated types and API docs. The initial test reproduced an unknown command. All 11 DJ and 10 DJ⚡Ai tests now pass, including deck isolation, invalid settings, stereo phase across callback boundaries, double tempo and bypass. Strict DJ Clippy passed. Local source only. Hardware listening and packaged console checks remain pending.

### DJ deck lo-fi
Added LocalUi set_lofi and deck state fields with generated TypeScript. The new regression reproduced the missing control before implementation. It verifies channel isolation, immediate fader response during sample hold, release on seek and reload, and invalid ranges. All 12 DJ and 10 DJ⚡Ai tests passed plus strict DJ Clippy. The portable builds still predate DJ robot and lo-fi.

### DJ deck effects packaging f3d1537
Staged unsigned Windows Full and Server under Windows-alpha14-f3d1537 and both servers under Servers-alpha14-f3d1537. Desktop WebView2 and browser console confirmed separate robot and lo-fi settings and bypass. All 18 Playwright checks passed on a fresh retry. The first run during the Linux build had 17 passes and one playlist failure. Core logged playlists.add failed after 758 ms, so the missing second announcement was not just a UI timeout. Cause unresolved. Linux ELF and archive checks passed, including 393 versioned imports. Hardware audio, Linux startup and installer execution remain untested.

### Windows playlist publication follow-up
The failed temporary playlist session retained an outbox document and the original empty playlist. The exact OS error was not recorded. A controlled Windows reader holding a generated record without delete sharing reproduced error 5 at atomic rename. Loose records now close the synced temporary file and reuse the catalog writer’s bounded rename retries on Windows. This does not repeat playlist edits or bypass revision checks. All four targeted publication tests, six Playlists tests and formatting passed. The original intermittent cause remains unconfirmed. Staged builds predate the change.

### Windows playlist contention verification 8c4e4b4
A loopback harness held a generated playlist open without delete sharing for 650 ms during playlists.add. Server f3d1537 failed with zero tracks on disk. Rebuilt Windows Server 8c4e4b4 passed three fresh-profile runs (858, 784 and 825 ms), each with exactly one track through the API and on disk. This confirms the controlled conflict fix, not the original incident cause. Added an exact membership assertion to Playwright. All 18 browser tests and desktop WebView2 smoke passed. Staged Windows-alpha14-8c4e4b4 with portable hosts, unsigned NSIS and verified checksums. Gitleaks reported no findings in scanned content. Installer execution remains untested.

### Live DJ echo
Added LocalUi set_echo with independent per-deck stereo delays, generated TypeScript and deck state fields. The regression first reproduced the missing command. It now checks exact repeats across irregular audio callback boundaries at double playback rate, stereo feedback, deck isolation, seek clearing and rejected settings. All 13 DJ and 10 DJ⚡Ai tests passed plus strict DJ Clippy. Hardware listening and packaging remain pending.

### Live DJ flanger

Added per-deck stereo flanging before echo, generated TypeScript and documented the API. A synthetic impulse test first failed on the missing control and now checks both channels at the sweep peak across callback boundaries, invalid parameters, independent deck settings and seek reset. Passed 14 DJ and 10 DJ AI tests plus strict DJ Clippy across all targets. Local source only. Packaging and listening tests remain pending.

### Local Windows and Linux packages at 4aae641

Built the unsigned Windows x64 desktop installer and server in Build/artifacts/Windows-alpha14-4aae641 and the matching server pair in Build/artifacts/Servers-alpha14-4aae641. Windows server reported 19 engines running. All 18 Playwright checks passed including independent DJ echo and flanger settings. The desktop WebView passed those controls plus clock, ping, echo and Lab checks with a disposable profile. Linux x86_64 passed static Debian checks for 394 required symbols and 393 versioned imports. Native Linux execution, installer execution and listening remain unverified. SHA256 manifests generated. Gitleaks reported no findings on scanned files and skipped binary content. No publishing.

### DJ brake

Added LocalUi brake and generated its TypeScript request and countdown field. Chose a 10–5000 ms range with a final 5 ms fade. A generated tone at 1.5x with key lock enabled stopped on output frame 4800 for a 100 ms brake across uneven callback sizes. The test checks midpoint, final position, silence, deck isolation, preserved settings and rejected parameters. Passed 15 DJ tests, 10 DJ AI tests and strict DJ Clippy. Local source only. Hardware listening and refreshed packages remain pending.

### Live DJ reverb

Moved Lab stereo reverb into amp-pcm so DJ decks and Lab exports share the same 48 kHz processing. Added set_reverb, deck state and generated types. Each deck defaults to bypass with a 1000 ms decay. Verified reflection timing across uneven buffers, isolation, invalid settings, seek reset and bypass (1e-6 tolerance for the running EQ). Passed 16 DJ, 10 DJ AI, 13 Lab and 2 PCM tests. Strict Clippy passed on DJ, Lab and PCM. Local source only. Listening tests and refreshed packages remain pending.

### DJ stop announcements between clock ticks

A 10 ms brake finishing before the first 100 ms clock tick left the last published deck state playing. The regression reproduced one event instead of two. The clock now uses the live state shared with command handlers and emits the final stopped state once. Passed 17 DJ and 10 DJ AI tests plus strict DJ Clippy. No API changes. Local source only, pending packaging.

### Independent DJ and Lab effects and prepared stems

Local host registers lab.filters with Lab. The DJ production dependency tree uses amp-filter-api without Lab, verified with cargo tree -e normal. Lab runs without DJ. The host supplies the optional processor and DJ checks availability through Core. Advanced processing belongs to Lab. Added bipolar filtering and prepared two- or three-channel DJ mixing, plus independent four-track Lab projects from existing recordings. Auto-Tune targets single pitched sources and was measured on generated audio. See ENGINE_API.md and LAB_PROGRESS.md for the provider handoff and channel choices.

Passed 50 library tests (2 common host, 20 DJ, 10 DJ AI, 15 Lab, 1 Lab DSP and 2 PCM), strict Clippy for DJ, Lab, Lab DSP and the filter API, and strict TypeScript checks on both regenerated modules. ts-rs ignores deny_unknown_fields when generating the filter union. Rust rejects ambiguous requests. No fresh installer or hardware listening check.

Pending independence work includes Remote guest request handling without DJ AI (remote/src/lib.rs currently asks dj.ai for the queue), real third-party filter transport and manager installation under #17, and automatic three- and four-part source separation. The local Full host still bundles the official engines for testing. Keep the add-on manager deferred pending Claude.

### Remote without DJ

When DJ AI is absent, Remote now validates guest song IDs through Library and keeps an ordered queue for the session. Host controls support play next, play now and removal. Approvals, limits and blocks still apply. Failed dispatch leaves requests available for retry. The Player regression reproduced play now replacing the existing queue. Remote requests now insert after the current entry and preserve the other songs. Only Remote among engines may call player.next.

Passed 12 Player and 7 Remote tests, strict Clippy for both and strict TypeScript for regenerated remote.ts. The tests used FakeCore, temporary profiles and null output. No live gateway, real devices or refreshed packages. Third-party installation and the add-on manager remain deferred.

### Local Full packages at 90570c9

Staged the Windows desktop, unsigned NSIS installer and server under Build/artifacts/Windows-alpha14-90570c9. Matching server binaries are under Build/artifacts/Servers-alpha14-90570c9. The Windows server started all 20 engines including lab.filters. All 18 browser checks passed. Desktop WebView and browser tests verified the DJ filter catalog, high-pass, Auto-Tune, Reverb and isolated deck settings. Tested with temporary profiles. Verified 395 Linux imports and 394 symbol versions against the Debian sysroot. SHA256 manifests generated. Gitleaks reported no findings in scanned content and skipped binaries.

Local only. The Full test packages still include the optional engines together. The manager, native Linux launch, installer execution and hardware listening remain unverified.

### Remote build notes for 90570c9

Added docs/BUILD_NOTES.md and linked it from the README. Copies sit alongside both current local test packages in Windows-alpha14-90570c9 and Servers-alpha14-90570c9. Verified the original SHA256 manifests, added the notes and verified all entries again. No binaries changed. The notes separate client control, DJ extensions, guest permissions, QR and web access, and Discord combinations. The password guard is present but client control still needs LAN transport. The current guest link returns JSON. Live Discord, public tunnel validation and the guest screen remain pending.

Keep the Remote section in future build notes and stage the matching notes with both local packages before generating checksums.

### Host add-on selection and Cast build notes

Desktop, server and Android host manifests now expose individual development features for Cast, Remote, DJ, Lab and Downloader. The default Full and server selections are unchanged. The common host now registers the matching engine set and supplies the Lab processor to DJ only when both are selected. Windows Remote-only common host passed 2 tests, including a manifest check with DJ, Cast, Lab and Downloader absent. Checked the declared dependencies for all 32 subsets per host and Full before platform exclusions. Other subsets and Android have not been runtime-tested. Dynamic package installation remains deferred.

Added the distinction between Cast audio functions and optional third-party extensions to both copies of the 90570c9 notes. Verified both checksum manifests. No video or NDI implementation. The binaries still predate the new feature selections. The next Remote implementation priority is opt-in paired-client control of a desktop or server over LAN, with DJ actions available only when installed. Keep guest and Discord privileges separate.

### Routing decision and Remote work in progress
Pedro clarified that Library owns synchronization, sharing and catalog information. Server handles pairing and shared storage. Clients go through the server for library data, with desktop providing local functions when a dedicated server is absent. Cast and explicitly enabled LAN Remote retain direct device paths. This is the intended ownership, migration is pending. The paired server control test uses disposable profiles and loopback only.
Paired LAN Remote now routes client commands to the paired server via Core. DJ 20, Player 12, Remote 7 and Server 21 tests passed, one ignored. Loopback covered wrong password, disabled control, optional DJ, revocation and credential exclusion from Core logs. Desktop as a target and physical LAN testing remain pending. Clippy passed for all four crates. The first generated control type referenced an undeclared JsonValue. The generator now emits that declaration and strict TypeScript checking passed.

### Library catalog sharing
Library now prepares public rows and pagination for paired sync. Server retains the transport and a second field allowlist. The existing sync request and response stay compatible. Library passed 13 tests and Server passed 21 with one ignored. Checks cover a generated tone page, caller restrictions and local field exclusion. Generated Library TypeScript passed strict checking. Persistent imports, deltas and stable snapshots remain pending.

### Catalog revision checks
Library reuses one sorted index across pages. Paired clients can supply catalog_revision to detect changes and restart pagination without mixing two versions. Tests cover reuse, a tag edit invalidating the revision and Server forwarding the guard. Library passed 13 tests and Server passed 21 with one ignored. Both generated TypeScript files passed strict checking. Older clients omitting the revision retain unguarded pagination. Persistent client import and deltas remain pending.

### Paired catalog cache
Library fetches signed pages through Server via Core and atomically publishes a metadata-only snapshot. The last successful import remains separate from local songs and readable after restart. FakeCore covered restart and invalid continuation rollback. Library 14 and Server 21 passed serially, one ignored. The parallel run had a profile write failure at backup.rs line 406. Five extra isolated restore runs passed, cause unresolved. Rust formatting and strict generated Library TypeScript passed. No physical device tests. Full refresh only, one snapshot per profile, no per-server partition or deltas yet.

### Per-server offline catalogs
Library now stores separate snapshots by the paired certificate. The client Server engine resolves that identity locally, checks it before each page request and rejects a switched pairing. The old development snapshot has no verified source and remains untouched and unread. A first refresh populates the new cache. Library passed 14 tests, Server passed 22 with one ignored, and both passed Clippy. Tests covered changed addresses, changed certificates, stale requests and offline cache isolation with temporary profiles. No physical device tests or incremental sync yet.

### Offline catalog paging
Library remembers byte offsets for visited pages of the current server snapshot. Sequential browsing avoids repeatedly decoding all earlier pages. A successful refresh or server switch clears the index. The first jump to an unseen page can still scan earlier rows. All 15 Library tests and Clippy passed, including variable page sizes, forward and backward navigation, stale revisions and invalid offsets. No wire changes or hardware testing.

### Incremental catalog transfer
Library now compares public page digests to avoid transferring unchanged track rows. Server forwards optional fields and keeps validating the response shape. Library tests cover a matching page, rejection of an incorrect digest and reuse under a new revision. Library 15 and Server 22 passed with one ignored. Both generated TypeScript files passed strict checks. This still requests each page and writes a complete local snapshot. Physical network traffic and per-track deltas remain untested or pending.

### Paired catalog integration
Extended the paired two-process test with independent Library engines and 101 generated WAV fixtures. The client fetched two pages through Core and pinned loopback TLS, checked local path and artwork exclusion, verified an unchanged tail transferred zero rows, refreshed again and read the preserved tail. Server tests passed serially and in parallel (22 each). The separately enabled Node Companion test also passed, for 23 distinct Server tests. The intermittent backup failure did not recur. Formatting and diff checks passed. No physical LAN test, packaging or publication in this change.

### Windows Full alpha.14 refresh at f81b835
Local artifacts in V:\AMPVerse-v2\Build\artifacts\Windows-alpha14-f81b835 include portable desktop and server, unsigned NSIS desktop installer, isolated launchers, notes and verified SHA256SUMS. The staged server started 20 engines and passed the embedded console and Lab checks. All 18 Playwright tests passed. Portable desktop passed Echo, clock, ping, Lab and DJ FX checks. Gitleaks reported no findings in the staged directory. Installer execution, physical LAN and Android are unverified. Linux refresh remains pending. No publication.

### Linux x86-64 server refresh for f81b835
Built the Linux release from 804bd27, whose only differences from f81b835 are Windows notes and the batch log. Staged the Linux tar.gz and matching Windows server in V:\AMPVerse-v2\Build\artifacts\Servers-alpha14-f81b835 with notes, smoke script and four verified hashes. Checked archive bytes and executable mode, ELF architecture, loader, dependencies and maximum required GLIBC symbol version 2.35. The Linux sysroot satisfied all 395 required symbols. No Linux distribution was registered here, so Linux execution remains unverified. The Windows server passed the smoke test with 20 engines. Gitleaks reported no findings on the text files it scanned. No publication.

### Issue 17 resumed after the revised specification
The seventh comment directs Codex to use the consolidated issue body. The initial Add-ons crate defines 22 permission entries including scoped event subscriptions, their display labels and the native program trust notice. API now accepts community IDs through 64 characters and keeps the 32-character built-in limit. Add-ons 2, API 4 and Core 6 tests passed. Clippy passed on all three crates. This defines names only. No executable loading or grants are enabled. Core enforcement, package inspection, dynamic lifecycle, builder guide and installer separation remain pending. The earlier local Full artifacts still include the built-in engines.

### Issue 17 community manifest validation
Added a bounded addon.json parser with community namespace, version syntax, permission reason, platform entry, web entry and portable file checks. Adapted the v1 relative path policy and recorded provenance in the engine SOURCES.md. Tests cover 64 KiB manifest size, declared package size, unsupported API, unknown permissions, unsafe names, duplicate paths and file versus directory collisions. Five Add-ons tests and strict Clippy passed. This checks manifest declarations only. ZIP contents, actual hashes, icon dimensions, host version compatibility and runtime permission enforcement still need checks before installation can be enabled.

### Issue 17 ZIP verification and CLI
Implemented community package pack and check in amp-addon-cli. Both paths use the same archive validator and never start package code. The packer fills in hashes and size in the archived manifest only. The files map and size_bytes cover all uncompressed payload files except addon.json itself, which cannot hash itself. The expanded archive cap includes addon.json. Validation checks the 256 by 256 PNG, declared file set and hashes, paths, links, duplicate names, overlaps and size limits. Tests passed for seven library cases and one CLI round trip, including failed overwrite and invalid ZIP exit status. Both crates passed strict Clippy. Official verification, compatibility and grant checks, installation and runtime are pending. The existing public PR 16 is separate from this local work.

### PR 20 CI recovery
Both hosted runners failed while configuring audiopus_sys with CMake 4 before Clippy could run. Ubuntu now installs libopus-dev for pkg-config. The job sets CMAKE_POLICY_VERSION_MINIMUM to 3.5 for bundled Opus builds, following the diagnostic on both runners. Hosted verification pending.

### Public alpha.9
Merged Genius #16 at 88149e3 and UI #3 at 5564313 after both Windows and Ubuntu checks passed on each branch and PR. The desktop host opens the Music shell. The merged release tree matches a68f1d0. Published https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.9 with unsigned Windows Full and Lite installers, Windows server, Linux x86-64 server and SHA256SUMS.txt. CI run 50956532059 supplied the Windows artifacts. All 17 browser tests passed on the packaged Windows server. Linux cross-build used pinned direct UI dependencies via npm in a temporary copy. ELF checks resolved 358 symbols and verified the executable archive. Linux execution and Windows installer execution remain unverified. All five GitHub asset digests matched and anonymous URLs returned 200. The later work in #20 is outside this release.

### PR 20 dependency audit
Merged the released Music UI and Genius changes from main into the development branch. Updated zip to 9.10.0 and ed25519-dalek to 3.0.0 with curve25519-dalek 5.1.0 after the hosted dependency audit failed. Archive inspection now propagates filename decoding errors. Pairing continues to use OS randomness and the existing device key format. No advisory exceptions added. Local tests and Clippy are running in session 46217 with deps20-tests.log and deps20-clippy.log under the build temp directory. Hosted verification pending.

### Issue 17 starter project and local audit follow-up
The PR 20 dependency update passed 22 Server tests, the separate Node Companion check, seven Add-ons tests, one CLI test and strict Clippy. On the follow-up branch, amp-addon new generates a standalone Rust engine and optional screen.web package for the native target. It requests no permissions. Seven Add-ons tests and two CLI tests passed along with Clippy. In a temporary folder the generated Windows example built offline, packed and checked successfully, then answered hello, ping and stop in a direct protocol test. Full manager launch and Linux starter execution remain untested.

### #17 dynamic Core registration

Core accepts boxed proxy engines and cancels active and queued calls with NotInstalled on removal. Static engines keep their restart policy and cannot be removed. Seven Core routing tests and strict all-target Core Clippy passed on Windows. Process hosting and grant enforcement remain separate work.

### #21 edition modules and LocalUi discovery

Added core.modules, manifest membership and generated TypeScript. Applied the latest #17 and #21 corrections. Server includes Cast, Remote, Discord and Genius. Full adds DJ. Lite omits Genius. Lab, Downloader and Podcasts are excluded from shipping configurations. The Playwright test server explicitly enables the test engines. Full passed two Windows host tests. Extension registration, downloadable packages and the Lite Server add-on remain pending. Existing profile files are unchanged.

### #21 community contribution checks

All six module discovery host checks passed across Full, Server and Lite. The package checker now validates nine extension points, including music.views. It rejects cross-engine targets, missing owner access, malformed controls and incomplete service contracts. The API generator exports the contribution shapes. Ten add-on tests, two CLI tests and strict Clippy passed locally. Activation, grants, manifest schema generation and live updates remain pending.

### #17 community ZIP staging

Added temporary extraction on the install filesystem. The checker hashes the bytes written, checks the staged icon and saves the original manifest. It never launches the payload. Failed checks discard the temporary directory. Eleven add-on tests and strict all-target Clippy passed on Windows. Registry activation and process launch are still pending.

### #17 community registry storage

Verified imports install disabled with no new grants. The registry is locked during version checks and atomic replacement. Reimports require a newer version and keep data and still-requested grants. Twelve tests and strict Clippy passed on Windows, including duplicate import, rejected staging and successful upgrade. Engine routing and launch remain pending.

### #17 desktop add-on process protocol

Added a bounded JSON Lines reader and writer, plus an explicit community launch path on non-Android hosts. It checks the approved manifest and executable hash, clears inherited environment variables, requires a matching hello within five seconds and kills unresponsive children after two seconds on stop. Windows passed 13 unit tests, a real child-process integration executable and strict Clippy. The child test covered mismatch, timeout, retry, normal and forced stop, and executable tampering. Core routing, grant enforcement and sanitized stderr logging are pending. The process host is not exposed to the UI yet.

### #17 Core add-on permissions and Player access

Core checks uses, version, method exposure, permissions and live grants for add-on origins. Added rate limiting, event authorization, Player schemas and generated wire types. Local Windows verification passed 4 API, 9 Core and 12 Player tests plus strict Clippy for those crates and workspace formatting. Other engines remain closed to add-ons pending explicit method documentation. The process bridge and persisted live-grant updates are still pending.

### #17 Core process bridge

After a verified community handshake the host can register a proxy with Core. The proxy checks export callers, stamps inbound child requests, filters event delivery, bounds in-flight work and marks broken connections unavailable. A real Windows child test verified spoofed-origin denial, caller checks, a late reply after timeout, malformed output, explicit retry and removal. Twelve add-on and nine Core tests and strict Clippy passed. The manager screen API, official packages and persistent runtime controls are still pending.

### #17 community manager API

Desktop and server hosts register the manager including desktop Lite per the #21 edition correction. Community inspection, disabled import, listing, explicit enable and retry, disabling, grant updates and uninstall with optional data retention use Core. The manager refuses built-in removal and updates. Local Windows verification passed 13 add-on tests, 9 Core tests, 2 Lite host tests and the child-process executable. Full host CI, generated manager types, official catalog and Android support are pending.

### #17 generated manager types

Generated ui/api/addons.ts from the Rust input and result types, exported as @amp/api/addons. Community package inspection now rejects ambiguous path and id requests. The 13 add-on tests, real child test and strict Clippy passed on Windows. Lite host Clippy also passed.

### #17 package-to-process integration

The Windows integration test now packs its own generated fixture, inspects and imports it through Core, checks that import did not launch it, then enables it and observes a grant change in the live child. Restart restored both the enabled state and the grant. Disable and removal kept the requested data. The test and strict add-on Clippy passed.

### #17 call history and child diagnostics

Added per-add-on call history and generated AddonCall types. Child stderr is drained and recorded as byte counts only because untrusted messages may include credentials. Windows passed 13 add-on and 10 Core tests, the real package and child process test, and strict Clippy. Covered log rotation reads, newest-first limits, package separation, denied calls and private stderr exclusion.

### 2026-12-22 · #17 · Add-on CLI fixture

Added a temporary Core profile with a generated WAV, null Player output and a one-song queue. The CLI imports and enables a community package, optionally calls an export, then disables it. Library exposes four read methods with generated JSON schemas. All 19 Library and CLI tests passed on Windows. This exercises native programs with the current account's privileges. The fixture isolates AMP Verse data only. The official catalog and media bridge remain pending.

### 2026-12-22 · #17 · Builder guide preview

Added amp-addon guide --access and a CI regeneration check. The native-engine preview lists 14 methods from Library and Player, three events, 22 permission definitions and 48 theme variables. All four Windows CLI tests passed, strict Clippy passed and a second generation was byte-identical. The preview excludes unimplemented host abilities from the callable API. The three complete worked examples, screen and broker support, and release attachments are pending.

### 2026-12-22 · #17 · Local catalog server

Added amp-addon serve-index on loopback port 18791. Five Windows CLI tests and strict Clippy passed. A live check downloaded a fixture index and package and confirmed an unrelated file returned 404. This serves test assets only. Client signature verification and official installation are still pending.

### 2026-12-22 · #17 and #28 · Add-on skin parts

Packages may declare named skin parts with a description. The manager exposes them through AddonInfo. Added generated TypeScript and builder instructions. All 14 add-on unit tests and strict Clippy passed on Windows. Skin token mapping, CSS delivery and iframe integration remain pending.

### 2026-12-22 · #28 · Skin contract integration

Refreshed the add-on guide against all 56 theme variables from the merged skins UI. CI now checks the companion skin guide. The Node check passed directly on Windows. Local pnpm could not create a workspace symlink on the network share.

### 2026-12-22 · Linux release packaging

CI now builds a release server on both platforms, archives the x86-64 Linux executable, extracts it outside the checkout and checks the embedded web UI with a fresh profile. The shell syntax check passed locally. The Linux run must pass before publication.

### 2026-12-22 · #17 and #28 · Skin token aliases

The package validator and AddonInfo now support skin_tokens with direct and on: sources. The guide lists valid sources separately from the CSS defaults because the contract includes focus controls and excludes two motion variables. Generated the allowlist from the kit contract and regenerated TypeScript. All 15 add-on tests passed, along with strict add-on Clippy and CLI guide generation. CSS delivery and iframe integration are pending.

### 2026-12-22 · #17 and #28 · Device skin stylesheets

Added a Settings engine for resolved skin values and two loopback CSS endpoints. One focused test passed for validation, device isolation and duplicate updates. Strict Clippy passed on the skins crate and Lite server. Added a Playwright console test for CI. The screens still use the existing theme fallback until list, active and apply are available. The UI will need to omit values outside the specified character set, including quoted fonts and slash-separated shorthand.

### 2026-12-22 · #17 · Add-on colour warnings

The archive reader now counts hex and common functional colour literals in web CSS files during hashing. More than ten triggers a nonblocking warning in amp-addon check, inspect, import and the installed list. The check is advisory and excludes inline HTML styles and named colours. All 16 add-on tests, five CLI tests and strict add-on Clippy passed. Packed inert fixtures confirmed exactly ten colours passed silently and eleven warned without rejection.

### 2026-12-22 · Windows updater and host profiles

Windows x64 Lite and Full use the v2 GitHub feed and the installer for their own edition. The app checks at launch and asks before download and restart. Stable and alpha channels are supported. The updater rejects downgrades and validates the asset size and SHA-256 before offering to install and again on exit. Unsigned installers rely on the publisher's GitHub account and HTTPS. No key was created. Alpha 14 needs one manual upgrade to receive the updater.

The standalone server defaults to a separate sibling profile. Desktop keeps the old location. No library, pairing or profile data is automatically copied or moved.

Five Windows updater tests and one profile isolation test passed. A separate live test downloaded both public installers into a temporary profile, checked the asset digests and discarded the files without launching them. End-to-end replacement and relaunch on Windows remain unverified.

### 2026-12-22 · #17 · Official catalog preview

Added the catalog endpoint, signed-byte verification, an atomic last-good cache, URL and permission checks and generated types. All 18 add-on tests passed on Windows. The placeholder in addons/index.pub deliberately disables remote trust until Pedro supplies his public key. Live signed-index verification, daily refresh, package installation and updates remain pending. No signing key was created.

### 2026-12-22 · #17 · Daily catalog checks

The manager checks a verified cache's age at startup and refreshes in the background after 24 hours. Missing keys disable automatic requests. Failures wait a day before retrying. All 19 add-on unit tests passed on Windows, including the refresh cutoff. Live signed downloads and official installation remain pending.

### 2026-12-22 · #17 · Official package inspection

Catalog inspection downloads to a bounded temporary file and verifies the platform digest, ZIP contents and manifest against the index before returning the official trust notice. Local imports still reject plain IDs. All 21 add-on unit tests passed on Windows. The placeholder key prevents a live catalog test. Installation and rollback remain separate work.

### 2026-12-22 · #17 · Initial official installation

Added addons.install using the verified download and the existing staged registry transaction. Missing dependencies return needs. Successful installs start disabled with zero grants. Community imports cannot claim official IDs. All 22 Windows unit tests passed including identity mismatch, duplicate installation and removal with retained data. Live signed catalog installation and update rollback remain pending.

### 2026-12-22 · #17 · Official package updates

The previous registry entry stays active until the replacement passes validation and, when enabled, its startup handshake. Disabled packages stay disabled. Added permissions require explicit version-specific approval and are initially ungranted. The existing data directory is shared across versions. Rollback restores the program and registry, but cannot undo data edits by a running native add-on. All 22 unit tests and the Windows process harness passed. The staged fixture covers abandoning and publishing an update and retaining data. A live signed swap and process restart remain unverified.

### 2026-12-22 · #17 · Install progress and available updates

The manager reports download, verification and unpacking progress. Manual and daily catalog checks announce newer official versions for the current platform. The list reads verified cached updates offline. All 23 Windows unit tests passed along with the process harness and Clippy. The live signed feed remains untested.

### 2026-12-22 · #49 · Host folder browser

LocalUi can browse host folders without changing the library. Three Windows tests passed including the 2,500-folder fixture, natural ordering and origin restrictions. Unix link coverage runs in CI. Paired devices stay denied because server.set_admin currently sets a password and has no per-device flag. The Browse button belongs to Claude.

## Alpha 16 desktop integration

Windows reported a hang after a five-minute rescan timeout. Saved folders now scan outside startup and the Library worker sends incremental batches through Core. The UI can query and cancel work. Claude's UI includes folder selection, progress, reconnect and the playback icon. Desktop handles icon frames from the main window. Windows packages use the new artwork and retain the startup updater.

Local checks passed for 19 Library tests (large catalog benchmark excluded) and the production UI build. Svelte reported 20 warnings and zero errors. The original music collection was not used to reproduce the hang. Windows installers remain unsigned.

### Windows server installer

Per-user x64 NSIS package with Start menu shortcuts for launching the console and opening http://127.0.0.1:18790/. Stop with Ctrl+C before updating. Uninstall is designed to keep the server profile. CI compares the extracted executable with the staged server. Live install and removal still need verification.

### 2026-12-22 · #17 · Catalog package builds

Added explicit catalog ID checks to amp-addon pack and check for release builders. The CLI emits package metadata for index generation. The ordinary checker and local importer still reject plain IDs. Windows passed 23 manager tests, five CLI tests and the process harness. Signing and publication are separate steps.

### 2026-12-22 · #17 · Catalog assembly

Added job discovery and unsigned index generation using the actual package checker. One local Node integration test passed with a temporary package, digest validation, metadata mismatch, missing assets and three-platform discovery. No official source folders are present yet. Packaging jobs, signing and publication remain pending.

### Alpha 17 desktop and server

Includes Claude's DJ screen and single startup animation from #61. CI generates temporary MP3 tones with FFmpeg and waits for background indexing before testing the DJ decks on null output. All 32 browser tests passed on Ubuntu before the version bump. The Windows server installer now ships alongside the portable binary. Add-on publishing commands are available for release builders. The official catalog still needs Pedro's public key and signed packages. Android packaging is separate.

### Alpha 20 candidate

Integrated #88 and #90. Local Core, Library, Playlists and Podcasts run passed 46 tests before the additional paging assertion. Discovery uses fixture responses. Android add-on listings depend on separately published packages. No device validation claimed.

### Alpha 21 candidate

Combines DJ Resume (#92), folder discovery and native pickers (#93 and #94), and add-on letter metadata and artwork (#95 and #96). Local tests passed for DJ automation (11), add-ons (24), catalog packaging (3) and folder discovery (1). The generated folder fixture contained 25 matching tracks. APK packaging for standalone add-ons, fallback PNG generation and OS shortcuts remain open. Device validation pending.

### Alpha 22 candidate

Integrates #98 and #100. Local tests passed for Cast (7), Remote (7), Add-ons (24) and catalog assembly (3). Per-output gain, Remote status and update details are available. Automatic installation, partner update reports, scheduled server updates and DJ fit labels remain open.

### Setup and password policy (#179, #181)

Control and admin passwords accept 6 to 4,096 Unicode characters. Both guards use Argon2id with a unique salt. Each allows five failed checks per IP per rolling minute. Consecutive failures trigger a growing lockout from failure ten. Existing short multibyte passwords can still unlock.
Windows setup collects music folders, library home, startup and network choices. Existing profiles keep their settings. Desktop currently operates as a paired client and records its network preference for future hosting. Lite has no Remote engine and stays private.

### Library scan recovery (#137)

A missing root reports its cause. An inaccessible child or broken preparation record no longer stops listing other tracks. Unreadable areas retain existing rows. The final event counts skipped folders and reports up to three paths. Detailed operating-system diagnostics go to the server log. Analysis still requires opt-in. All 28 Library tests passed locally with temporary fixtures. The CI-only ACL test performs its permission change on Windows and Linux runners. No live NAS credentials or production music were used.

### Alpha 40 and 41 handoff

Read [Claude handoff](CLAUDE_HANDOFF.md) for the server updater, launcher, playlist chooser, paired song details and the distinction between personal devices, Partners and Circles. It separates shipped changes from work in progress and proposed UI behavior.
