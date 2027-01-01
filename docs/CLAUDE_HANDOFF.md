# AMP Verse v2 historical handoff

> Archived requirements. Current ownership and scope are defined in [AGENTS.md](../AGENTS.md).

Read this with [ENGINE_API.md](ENGINE_API.md) and the linked issues. The decisions below reflect Pedro's latest instructions. Treat prospective features as design guidance. Check the active build's manifest before showing an action.

## Server ownership and migration

The first adult profile created in the native server setup on an empty installation becomes Super Admin. For older installations, confirm the original installer once on the local server using the hold button in Accounts. Check the account number and linked devices before confirming. Never infer ownership from a display name, device, or Jellyfin login.

The owner record in Remote's household.json retains the normal admin role for compatibility and carries a separate super_admin flag. After setup only the owner can promote or demote users. Keep at least one owner device linked. The server password alone cannot promote a user after setup.

For a server move, stop writes and retain a protected, restorable copy of the full AMP data tree, including Remote profiles and password records, Server identity, pairings, and ICQ storage. A media-folder copy alone is insufficient. Check key portability before cutover. Verify the owner account number, profile permissions, device access, and media paths on the destination before retiring the original host. Keep Jellyfin credentials and storage separate.

## Local metadata and issue 360 integration (PR #363, issue #344)

Status is **in development and release blocked**. Preserve the new look. The standalone SQLite experiment did not verify production clients.

- Read authorized song, book, profile, list and podcast metadata from local storage. Sync on pairing and subsequent authenticated handshakes. Opening a screen must not require another download. Show the last successful catalog during temporary outages. A denied or revoked pairing must remove access, including after restart.
- Fetch media only for playback, explicit offline use or the approved player buffer. Heavy DJ analysis belongs to the selected playlist, smart list or crate. Retain that scope only when pinned offline. Apply ordinary edits after active playback releases a record. Revocation takes priority.
- Bookshelf keeps local books distinct from server-only results. Use `server_list {offset,limit,query}`, the returned `total`, `next`, and `syncing`, and `bookshelf.changed`. A loading first sync is different from an empty shelf. Use `here` for location and `last_device` plus `last_played` for progress. Preserve the stream and download actions in the server strip.
- Test the real engine paths with 50,000 physical generated WAV files and 50,000 book records in temporary profiles. Verify offline restart, search under 200 ms, ordered lists including repeats, changed records only, checked-out edits, interruption recovery, revocation, no unauthorized profile data, paired streaming and downloads. Validate on desktop and Android before signing. Browser mocks do not certify this.
- Two UI items identified before release. The playlist Save button calls an empty action in Playlists.svelte. Make its effect verifiable or show that edits save automatically. SyncLine.svelte counts linked devices. Label that count “linked” until the engine confirms a successful sync for each device.
- Keep the catalog database in the app profile on local storage. In the Windows 50,000-book test the same offline lookup took 20.46 ms locally and 20.55 seconds on the shared development drive. Media can stay on the NAS.
- Still require proof of cross-engine delta delivery, add-on permissions, device timing and the complete issue 360 audit. Keep the previous release available until acceptance passes.

## Household profiles in development (#301 and #303)

These controls are being tested before signing. Refresh the profile list after each change. Never ask the phone to assert its device ID, role or admin status.

- New LAN and VPN controller pairings start with a private restricted profile. An authenticated server admin password unlock promotes the linked profile to admin. Password rotation alone preserves admin status. Only the local server admin can reassign a role. Show `pending` changes until the next authenticated Remote Sync handshake, with immediate denial of privileged actions while demotion is pending. An admin unlock applies to the profile and thus its linked devices.
- In Remote after pairing, call `remote.profiles {}`. Each row has `id, name, color, avatar_letter, visibility, me, can_view, role, child, counts, unlisted_count`. Linked device details, parents and limits can be absent. The row with `me: true` and `this_device: true` is the linked profile. Only `manage: true` permits parental controls. A redacted devices array is empty. Viewing another person does not relink the device.
- Any paired client can use New. A provisional profile becomes the named profile in place, preserving its restrictions and data. A non-admin creating a separate profile starts private and restricted. Server admins may create an unlinked profile for someone else.
- Use `remote.profile_link {profile, password?}` and clear the password. A pending reply is a request, not a successful link. An admin can link immediately. Otherwise a device already linked to the target profile or an admin answers `remote.profile_answer_link {profile, request, allow}`. Check `link_requests` on the target and `link_status` on the requester. A successful Sync completes an approved link before the ten-minute deadline.
- Server admin creates a profile with `remote.profile_create {name, child, color?}` returning `{id}`. Creating a child starts at All ages with unrated items off. The Remote screen in #310 uses `profile_set_parents {profile, parents: string[], child}` for both toggling child status and changing parents and `profile_set_limits {profile, max_rating, allow_unrated}`. Use `all`, `teen`, `explicit` or `adult`. Only show these controls on the server admin page.
- Use `playlists.list {as_profile}` or `remote.share_items {from_profile}`. Unlisted entries expose only id, name, kind and requested. Send `remote.share_request {kind,id,from_profile}` without a message. Owners call `remote.requests {status:"pending"}`, then `share_grant` or `share_decline` with the request ID in `{request}`. Refresh on completion. Private entries must stay hidden.

## What changed

- Alpha 47, #213. In Addons.svelte, exclude `server` from `builtIn`. The client engine exists even when hosting is absent. Use `addons.list` for installation state. Offer Get when absent, Enable after explicit grants, and Open when running. Open calls `addons.open_server {}` to focus the desktop launcher. See ENGINE_API.md for the permission sequence. Test with a fresh desktop profile and verify that viewing the card leaves LAN sharing off.
- Alpha 47, #206 and #209. Refresh the device list after manual catalog sync. Paired Bookshelf playback and downloads can reload the server catalog after service restart. Verify both after reopening Android with a paired server.
- Alpha 47, #256. Engine DJ imports reserve slot 17 for the main cue. A single configured music root is required for empty playlist import. Surface the preview reason when skipped.

- [Alpha 40](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.40) and [#242](https://github.com/gitwide-cloud/amp-verse-v2/pull/242) connect Add-on Manager to the server updater. `addons.app_status` returns edition `server`. Show Server in the Updates tab where the client currently falls back to Full. Windows asks for confirmation on the host. Linux installation is manual. Windows installers are unsigned.
- The launcher shows the scan state. On startup the index fills in batches. A count of zero can be temporary. The client refreshes provisional catalogs and the server keeps a page sequence stable during append-only scans. A visibility change must invalidate old pages.
- Remote → Manual search accepts a private IP and port or a private invitation. An explicit IP can be reached across a routed VPN. The server decides whether to allow the source. Errors appear above Connect. Discovery broadcasts may stay within one subnet.
- [Alpha 41 integration #246](https://github.com/gitwide-cloud/amp-verse-v2/pull/246) combines desktop hosting [#243](https://github.com/gitwide-cloud/amp-verse-v2/pull/243), away access [#244](https://github.com/gitwide-cloud/amp-verse-v2/pull/244), and playlist creation [#245](https://github.com/gitwide-cloud/amp-verse-v2/pull/245). Check the release tag and installed version before relying on these changes.
- Alpha 41 fixes paired `library.song` details. A catalog row had no nested `tags.artist`. Both playlist and player treated that as a failed lookup even when playback worked. Paired details now include tags, available preparation fields, empty cues when unavailable and no local path.
- In Library → Playlists, **+ New** opens **Playlist**, **Smart playlist** and **Crate**. The chooser opens the existing forms. Verify `playlists.create_crate` and related actions separately. The engine implementation is tracked under [#129](https://github.com/gitwide-cloud/amp-verse-v2/issues/129) and [#247](https://github.com/gitwide-cloud/amp-verse-v2/pull/247).

## Three separate relationships

| Relationship | Who joins | What is shared |
| --- | --- | --- |
| Personal device | Pair on the local LAN or a trusted VPN. Keep the private invitation option. | Browse, stream, keep offline, make lists and upload. Only the server can delete server files. |
| Partner | Server owners exchange an invitation and pin each other's identity. | Authorized files, lists, crates, tags, Genius and DJ data. No administrator rights. |
| Circle | Members join a data-sharing group. | Permitted metadata, list entries, rules, analysis and selected notes. No audio, video, PDFs, books, embedded media, local paths or credentials. |

### Desktop and away access

The optional **Server** add-on turns the desktop into a host while the app runs. It uses the current library and player. A separate server PC and second library setup are unnecessary. Keep hosting off until the owner enables it. Hide Server on phones. In Browse, use the Server mark S, show installed state and provide a way to open the launcher. See [#213](https://github.com/gitwide-cloud/amp-verse-v2/issues/213).

The launcher uses `server.launcher_status` and `server.set_launcher`. `trusted_vpn` accepts one network-aligned private IPv4 CIDR. Empty disables that extra range. Only trust a subnet dedicated to VPN clients. With LAN access enabled and `require_lan_code` off, anyone there can pair and download music. Revoked keys stay revoked. This does not grant browser or admin access.

In Alpha 41, `away_days` is 1–365, default 7. Signed sync at home or on the trusted VPN renews away access. A remote sync does not extend it. After expiry, reconnect at home or through the trusted VPN. Only authorized media sync and streaming are available away. A reachable direct address is still needed. Automatic peer discovery over the internet, NAT traversal and relay fallback are future work. Do not imply that saving a VPN range changes a router or firewall.

### Third pairing option proposed by Pedro

**Invite by link** should work from another town without joining the home VPN. The owner creates a short-lived invitation and sends it privately by text or email. A client opens it, verifies the server identity, sees the server and requested access, then taps Join. Only the authenticated exchange consumes the one-use invitation. Email previews and web crawlers must never consume it. Issue a distinct revocable key per device. Never put the server private key in the URL or log the invitation.

Under the proposed default, the invitation starts one away window. LAN or trusted VPN sync renews it. Pedro also wants explicit remote renewal, described below. A personal invite cannot create a partner or administrator. This needs an externally reachable authenticated endpoint or a rendezvous and relay service. Existing LAN links alone cannot do this.
## After Alpha 41 — explicit renewal

Remote → Sync calls `server.renew_access`. It asks the paired server for a fresh single-use challenge and sends a signed answer. The owner can set 3, 7 (default), 10, 30, custom 1–365 days or Off (`away_days: 0`). Expired devices can perform that handshake before receiving media. Ordinary away playback and background requests cannot refresh the deadline. Off still enforces signatures, anti-replay, media permission and revocation. A valid device key can renew from away, so a lost device must be revoked. This requires an existing pairing and a reachable server. It does not implement invitation delivery or NAT traversal.

## What to design and wire next

### Visibility and editing

Apply visibility to individual songs, folders, playlists, smart playlists, crates, mixes, books and notes. Offer **Privacy** and **Edit** in the list menu. Keep song-specific actions on each row. Support changing the recording for just one entry while preserving order, repeated entries and the original shared list.

- **Private** stays on this device. Exclude private items from shared search, counts, suggestions, direct ID requests, copies and outgoing backups.
- **Unlisted** is available at home. Partners may see a limited title and artist and ask for access. Circles see nothing. New music defaults to Unlisted.
- **Public** is eligible for permitted partners and circles. A public collection cannot publish a restricted child. Apply the child's own permissions before paging and counting.
- A book and its bookmark notes have separate visibility. New notes and mixes should default to Private. Sharing a book title does not share its notes. Do not assume support for named recipients.

See [Partners #57](https://github.com/gitwide-cloud/amp-verse-v2/issues/57) and [visibility #139](https://github.com/gitwide-cloud/amp-verse-v2/issues/139). Changes in the partner and item-visibility branches need integration and tests before UI rollout. Gate actions on working API methods. Keep transient catalog errors retryable instead of permanently caching a missing-song label.

### Partner copies

A phone paired with both servers can select a playlist or crate on one and choose **Copy to…** on the other. An owner can also browse a partner from the destination server. The servers transfer directly. The phone can close without stopping the job.

Show the destination, missing file count, bytes and space available before copying. Preserve order, metadata and analysis. Match existing recordings before copying. Keep cue and grid timing specific to the exact version. Register completed copies in the destination library so its paired devices can use them. Mirroring is additive. Never propagate deletions. Respect the owner's schedule, bandwidth cap, disk cap, pause, resume and cancel.

Pedro's reference is BitTorrent Sync, now Resilio Sync. The goal is private, encrypted, resumable peer transfers. With four servers, different authorized partners may supply verified pieces of the same byte-identical file. Verify each piece and the completed file before publication. A similar title, fingerprint or alternate encoding cannot substitute for the exact bytes. No public swarm or phone seeding. Pedro deferred general torrent support in Downloader. Keep it separate from private server transfers. This is a target design. Partner transport, copy estimates and visibility are in development. Multi-source downloads and automatic internet connectivity are not shipped.

### Circles and Downloader

[Circles #58](https://github.com/gitwide-cloud/amp-verse-v2/issues/58) depends on Partners identity and visibility. Keep the shared payload data-only regardless of transport. Discord or a shared database can coordinate updates. Peer sync is another option under consideration. Circle membership never grants partner file access.

Link matching local tracks immediately. Keep unresolved titles in place and offer **Send missing to Wanted** with the list name and source. Downloader should search only when requested. Recheck matches as files arrive. Offer **Choose version** per entry for studio, live, music video, remix or a manual alternative. Preserve the original reference so the owner can switch back. Never silently match on title alone. Avoid importing cues or grids onto a different version.

## Verification still needed

Test real VPN and off-network streaming, server self-update, desktop hosting, simultaneous partner copies, revocation during transfer, mixed-visibility nested lists, and missing-track resolution. On the Pixel 7, LAN pairing and catalog visibility were observed with 19,963 server songs and two local test tracks. This does not verify playback, audio output or a four-server sync.


## Family testing and optional actions

The providing add-on owns its feature. Add-on Manager should validate each contribution and report availability to Core. The UI should use Core to discover actions, refresh after install, grant changes, failure or removal, and hide unavailable destinations. Core must recheck authorization at invocation. Show one parent card for DJ and one for Lab. Keep DJ AI and Lab filters internal. Generic contribution registration is still pending.

- Bookshelf needs folder selection, skipped-file details and per-device play status. Test with two separate device profiles. Verify offline series playback after a restart. Never mark another listener finished. Treat a readable .mp3.download as audio without renaming it. Show any proposed disk repairs separately for approval.
- Downloader needs a provider picker, source review and a playlist preview with track counts. Verify a single song and an ordered playlist through a real provider before calling them ready. The Library path should retain import status. Lab receives its own editing copy without a Library import.
- Remote needs separate indicators for server playback, Discord control and Discord voice. A paired server or a running guest session does not prove the Discord gateway is connected. Show the permissions of the current session and enforce them server-side.
- Preserve normal Play. Show Send to DJ, Lab or Partner only when usable. For Lab, selecting a playlist opens it without rendering. Only explicit Prepare stems starts four-channel work after a storage estimate. Keep cancellation and progress visible. Never prepare stems during a library scan.

## Downloader portable direct audio

In `ui/app/src/screens/Downloader.svelte`, derive `direct = review?.runtime === 'direct'` and `inspectOnly = android && !direct`.

* Change the unconditional Android return in `addSource()` to `if (android && review?.runtime !== 'direct') return`. Use the original `pick_source` selection for both `inspect_source {path}` and `add_source {path}`. A second picker selection replaces the staged ZIP. If approval fails, ask the user to select and inspect it again. Refresh `providers {}` after success.
* Explain in Import that Android can install direct audio instructions and inspect desktop programs. In Review show “Direct audio instructions” for direct on every platform. Show sites, size and “Downloader fetches audio directly on this device. This source contains no program.” Keep program warnings only for executable formats.
* For direct, use the Add title and Cancel / Add source buttons, including on Android. Only show the close-only unsupported-runtime dialog for `inspectOnly`. Keep existing desktop Python/program confirmation.
* Prompt for a direct HTTPS audio file on one of the listed sites. Handle the engine's rejection of webpage URLs or text search. Preview gives one song with a filename-based title. Keep existing queue, cancel, delivery and destination controls. Original works without a converter. Only offer conversion formats supported on that device.
* The host APK and Downloader APK both need this update. Check successful import, replacement after inspection, removal, transfer cancellation, and byte-identical delivery to a temporary Library. Pairing is unnecessary for download. Android Library analysis is still deferred.

The test ZIP layout and URL restrictions are in the portable direct audio section of ENGINE_API.md.

## Phone Analysis queue

In `Analysis.svelte`, keep the full length returned by `genius.queue {}` before taking the first 30 rows for title lookup. Display that length as “Working or queued”. The independent `library.stats.waiting` count includes unfinished tracks that can already be queued. Do not combine those counts. An empty phone queue is local and no longer falls back to server-wide jobs.

Only the active row can have `stage: "uploading"` and `bytes_sent`, `bytes_total`. Display the percentage for that row. Pending phone jobs and submitted jobs waiting on the server use `queued`. Active server analysis reports `running`. Keep the title cache on progress changes instead of refetching 30 song details, setup status and learning data for each byte update. The `genius.progress` event includes id, stage, state, done (settled items), total, and for active steps current_title. On terminal `failed`, surface message and code next to that song and retain the error until dismissed or retried. Terminal rows leave the queue. `done` is per song. Refresh counts when the batch changes.

Uploads here are temporary analysis inputs with a 128 MiB limit. The server deletes inputs after processing. Never present these events as durable music backups.

### Paired playlist backup and browsing

Library schedules backup in the background. A paired client can call `server.device_playlists {}` for its own list, including private and unlisted items. Pass `{"device":"public"}` for public playlists from devices that still have media access. For details use `{"device":"<owner ID>","id":"<playlist ID>"}` with the owner returned on the list row. The server's local UI must specify the device. Paginate both calls with offset (default 0) and limit (default 100, maximum 200).

List results have items and total. Each item has device, id, kind, name and visibility. Details add song_ids in playback order and total. Owner details include matching local_ids, filters, options and crate state. A null song ID means the server has no matching music yet. Other devices get only public mapped membership, without private metadata. Do not treat these snapshots as permission to edit the source or delete music. Restore actions and a version chooser are separate work.

## Android Library storage (pending host and server release)

Add a Backed up marker only for exact copies verified with library.cleanup_preview. Distinguish waiting, matching recording, analyzed, and verified original. Settings → Storage should preview selection and bytes, then require hold-to-confirm for Free up space. Separate music and books. Use the dedicated Android system confirmation for originals, and a fresh verification for every deletion. Keep playlist records and playback history available when streaming. Show Keep on device for trips using full-quality originals. See the client backup section in ENGINE_API.md. No UI edits were made by Codex.

### Background music streaming in Alpha 50

Playing paired music warms the current track and up to four more queue entries, capped at 8 MiB per track in memory. Longer tracks can be partially cached. This is temporary buffering. Only explicit offline saves should show the offline badge. Compressed playback requests prefer 96 kbps on supported servers. Original quality remains available through playlist downloads.

Keep the current song selected after an interruption. The decoder retries established reads for up to 75 seconds. Play resumes an interrupted song. Authorization is refreshed in the background. An explicit denial clears that source, and an unreachable server cannot extend cached access beyond 90 seconds after the last successful check. Cellular still needs a working route to the server.

## Downloader direction from Pedro, December 26 (planned)

Android should accept a shared or pasted link and start a local download after matching the source automatically. Replace Android provider import once paired provider discovery works. Desktop can submit a source to the server for review. Paired clients sync matching rules from the server. Send portable provider rules during normal sync. Match and resolve shared or pasted links on the client without a required server round trip at paste time. Keep programs, credentials and cookies on the server. Leave the phone in charge of transfer, conversion and sending completed audio to Bookshelf or Library. Show a specific unsupported-source message for rules the device cannot run. The existing fetch-only provider interface needs an extension before this can work.

## Approved client sync and DJ behavior (planned, December 26)

- Standalone servers and desktops hosting through the Server add-on follow the same contract. The initial handshake mirrors the authorized catalog locally, including stable song IDs, titles, logical locations, playlists, crates, permitted profile data and lightweight analysis summaries. Search, filters and list browsing use that local database. Exclude unauthorized records, credentials and private server filesystem paths.
- On subsequent handshakes, resume from the last applied revision. While connected, push changes, removals and permission updates. Recover missed changes on reconnect. Enforce profile restrictions before transmission and invalidate inaccessible cached records on a profile change or revocation.
- Keep the revision in use by playback, a deck or an edit stable until it is released. Stage incoming changes and apply them after checkout ends. Access revocation still takes effect immediately. Preserve both conflicting offline playlist edits and offer a merge. Never silently overwrite either version.
- Request media on demand. Start with compact audio (96 kbps where supported), improve quality as buffer and bandwidth permit, and keep a rolling five-song cache during playback. Explicit offline downloads keep original quality.
- Sending a playlist, crate or smart playlist to DJ starts a Genius session scoped to that source. Prioritize the first playable song and the information needed for its first transition. Start without waiting for the whole playlist. Fetch upcoming beat grids, downbeats, phrases, sections, cue and mix points, energy and vocal information alongside the buffered audio. Prioritize the next transition over distant tracks. Reorder pending work on a skip or queue change. Keep active deck data stable through the mix.
- Scope the client DJ cache to the authorized profile, server, source type and source ID. Within that source, match tracks by ID and revision and preserve repeated positions, order, selected versions and mix decisions. Keep detailed Genius data temporary and release it after the last active deck or session finishes. Persist it only when that playlist, crate or smart playlist is explicitly marked offline. An offline song alone does not pin the source. Removing offline status releases the stored analysis after active use without affecting other offline sources or the server’s original analysis. Do not mirror all heavy analysis during ordinary sync or automatically prepare stems.
- Test the same track in an online crate and an offline smart playlist. After restart only the offline source should retain DJ details. Unmark it during playback and verify cleanup after deck release.
- Verify with a restricted profile, missed and live updates, competing offline edits and a generated playlist whose later analysis is deliberately delayed. Playback must begin before that delayed data arrives, and a live edit must not shift an active deck's grid.

## Shared catalog, transfer and playback decisions

- AMP is the catalog and permissions authority. Clients keep local text records, receive changes on handshake, and fetch audio on demand. Keep the active song and queue stable during refresh. Genius owns analysis, cues and station rules.
- Jellyfin delivery is optional for a shared library. Map the AMP root to the Jellyfin root and match the relative path. Respect both accounts. Prefer direct original audio with a verified size and requested range. Use native AMP if unavailable. Never put credentials in a handoff or sync them.
- Prefer original audio, Opus for efficient streaming, MP3 for compatibility and FLAC for lossless. Preserve existing AAC playback. No new AAC encoder. QUIC transports bytes. iroh provides an opt-in remote connection. Partner piece exchange is private, not a public torrent client.
- Server scans should run daily at a configurable off-hours time. Ingest new files individually and follow the user's analysis and sorting choices. Restarts must not force a whole NAS scan.
- Install provider programs on hosts. At authenticated sync, share validated direct or extractor rules only. Mobile downloads locally. See DOWNLOADER_SOURCES.md. No Metrolist dependency.
- The draft includes Stations, native Sonic descriptors, provider sync, scheduled scans and Jellyfin original-file handoff. See [the integration checklist](INTEGRATION_BATCH.md). Multiroom clock synchronization and third-party radio protocols remain design references.

### Moving the standalone server from OfficeComp to Sager

Use the native server launcher’s **Server backup and restore** section on a trusted machine. The older settings backup excludes pairing and identity. Confirm Dad as owner locally before exporting. Enter and repeat a strong unique passphrase, choose a new .age file outside the server profile and wait for completion. Keep the passphrase separately. Disable automatic restart on the old host before switching. Never run two copies of the same server identity.

On Sager use the same AMP build under the intended service account. Restore only your own trusted archive. Restore replaces settings.json, engines and secrets after authentication, retaining the previous trees under previous-* in the profile. If interrupted, restore-incomplete blocks normal startup. With the server stopped inspect the marker and recover a consistent set of all three entries from the previous directory before clearing it. Protect the previous copy as carefully as the live server.

For headless Linux, stop the service first. Run as its user with the same data directory. Use --backup-server instead of --restore-server for export. Supply the passphrase via standard input.

    read -rs -p 'Backup passphrase ' pass
    printf '%s\n' "$pass" | amp-server --restore-server /private/AMP-server.age
    unset pass

This copies server engine data, including local indexes, profiles, credentials and any embedded engine files, excluding cache and tmp folders and SQLite shared-memory files. External NAS media and external databases stay in place. Keep independent NAS backups. Preserve share paths and permissions, or map Windows paths before scanning on Linux. Reinstall host-specific add-ons if needed. Verify the server address, certificate, paired phone, playlists, book progress, and playback from the NAS before retiring OfficeComp. Network address changes may require updating client endpoints. Recheck revoked devices and permissions after restoring an older snapshot.

#### Optional NAS folder maps

Expand Remap NAS folders on restore and enter one mapping per line, such as \\NAS\Media => /mnt/media. On a headless server append --map '\\NAS\Media' '/mnt/media' to --restore-server FILE. Repeat --map for separate shares. Mount the same content first. The most specific folder wins. AMP edits only the staged music settings, music index, book exclusions and Bookshelf paths, preserving record IDs. No files on the share move. Blank maps preserve the original paths. Verify the mount actually contains the media before restoring. A readable empty mount point can pass validation.

### Local server working space and ICQ transfers

Keep the AMP server profile on local disk. Budget 20 GB (decimal) per server profile for active data. Allow additional space for server databases, staged restores, backups and previous-* directories. These limits govern payloads and leave headroom for overhead. They do not reserve disk space.

* 6 GB original music and 4 GB paired book audio in separate 1 MB block caches. The key includes source path, length, modification time and offset. Reads still require an accessible, authorized source. Collisions replace cache blocks, never source files. Up to 1 GB for compact playback variants. Jellyfin delivery remains separate.
* 5 GB total hosted ICQ files, 250 MB and 1,000 files per profile. The Files panel manages one persistent folder per profile. A link in a private chat grants that approved contact access to current and future files until revoked. Each request rechecks the grant. Remove files individually. Hosted data is included in server migration.
* 2 GB total temporary ICQ direct payloads. Direct offers accept one file up to 256 MiB. The server denies reads at 72 hours from the offer, with cleanup at startup and every minute. Declines discard the offer payload. Downloading leaves the counter active until the recipient confirms the save. No temporary transfers or playback caches in migration archives. The current download UI assembles the file in memory before invoking the browser download action. Reopen the chat and download again if confirmation was lost.
* The remaining 2 GB is headroom. Keep NAS originals and separately back up retained data. Restoring a snapshot also restores its historical access grants. Review them before enabling remote access.
