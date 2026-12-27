# AMP Verse integration batch

This is a release checklist, not a report that the features passed. Keep one candidate across desktop, server, Android and official add-ons. Rebuild from the same revision after fixes. Do not sign for distribution or publish until the acceptance gates pass.

## Ownership and decisions

| Owner | Responsibility |
| --- | --- |
| Core | Route each request and verify its origin. Add-on Manager controls installed functionality. |
| Library | Keep a local metadata database, serve local searches, ingest arrivals and maintain the catalog. Android sends audio for server analysis. During playback, defer changes to the active item. |
| Server | Pairing, profile authorization, metadata changes and optional Jellyfin handoff. Both providers must authorize access. Native AMP delivery stays available. |
| Genius | Quick computes a compact 12-value sound description during normal analysis. Deep owns detailed music data. No AudioMuse dependency or automatic bulk reanalysis. |
| Playlists | Preserve smart IDs. A Station selects the library, folders, playlists or crates and applies Genre, Artist, Mood, Energy, Similar, Personal discovery or Custom rules. Use matching metadata and stable ordering from Library. |
| Player | Prefer original audio where appropriate. Use cached Opus for supported low-bandwidth playback, MP3 for older clients. Retain five upcoming prefixes. Keep active track bytes consistent when seeking. |
| Downloader | Server-managed routing definitions, client-local extraction and transfer. Signed Android add-on supplies the runtime. Original, Opus, MP3 and FLAC outputs. No new AAC encoding. |
| Cast | Distribute one mix to selected destinations. Icecast and Snapcast remain design references. Discord has its own voice transport. |
| Partners | Private, authorized, verified file pieces. No public torrent client. QUIC carries data. Optional iroh connectivity is independent of the music codec. |

## Setup

1. Map the host library root to the corresponding Jellyfin folder. Check both names on the actual system before enabling handoff. Sign in to Jellyfin separately on each client over HTTPS. Never sync credentials. A path or size mismatch falls back to native AMP. Jellyfin supplies original file ranges. It does not author AMP playlist or analysis data.
2. Select one daily scan time on the hosting server. Default 03:00, server local time. Disable scheduled scans if desired. Manual scans remain available. A restored folder cache avoids reopening every music file at startup. New downloads and uploads go through the individual ingest path.
3. Install a provider on the host and sync the paired device. See [the portable provider contract](DOWNLOADER_SOURCES.md). Desktop programs stay on the host. Unsupported extractors need an explicit compatible mobile definition or implementation.

## Acceptance gates

- [ ] Build, static checks, dependency and license audit, secret scan, engine tests and UI suites on one revision.
- [ ] Temporary profiles with 50,000 generated music files and 50,000 generated book records. Verify restart, loss of connectivity, paging, incremental updates, profile isolation, revocation and active playback.
- [ ] Scan at the selected time, restart during the scheduled minute, disable scheduling and verify no overlap. Simulate a missing share and verify no destructive change. Add a generated track and verify single-file analysis and organization.
- [ ] Verify all Station presets, multiple sources, membership changes, old playlist preservation, DJ handoff, restricted profiles and time to first page.
- [ ] Verify the same authorized synthetic media through both delivery paths, seek, fallback and denial. Verify Android background audio with screen off, network handoff and next-track cache. Check audio on physical hardware.
- [ ] Sync, revoke and re-enable Downloader. Test Android cold and warm shares, correct host selection, playlist preview, local file bytes, conversions and destination routing. Confirm no provider code or credentials cross sync.
- [ ] Verify Bookshelf, Podcasts, server administration, Cast and installed add-ons. Use temporary profiles only.
- [ ] Verify release signatures, checksums, catalog and updater from the accepted revision before delivery.

### Alpha 58 DJ cues and Remote setup

- Library reads the saved Genius duration, grid and sections and projects the DJ pads for existing and new songs. With no detected boundaries, Verse, Build and Drop use estimates at 1/8, 3/8 and 1/2 of the playable span, snapped to bars where possible. An unavailable duration leaves only existing cues. The original preparation and audio stay untouched.
- `dj_pads` contains [pad index, seconds, kind, label]. Zero is intro. Keep saved manual and imported positions. Put displaced defaults on spare pads when available. Clients get these markers with the authorized catalog. The larger DJ analysis remains scoped to the active source. Waveform height uses peaks, glow uses RMS and section hue follows cues.
- An empty local pad captures the playhead before opening the label dialog. Saving appends one cue with a revision check. A conflicting pad fails without overwriting the earlier edit.
- Remote offers Bitfocus Companion on the host and linked desktops. Stage `ampverse-core-2.0.0-alpha.58.tgz` from the matching commit's bitfocus-companion artifact as a GitHub release asset. Confirm the Remote download opens the exact published module and verify it in Bitfocus before declaring setup complete. See COMPANION.md.
