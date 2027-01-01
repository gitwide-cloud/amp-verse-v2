# AMP Verse engine API v1

Each message is one JSON object. The sender chooses a unique unsigned 64-bit request ID per connection. JavaScript callers should stay within the safe integer range. Built-in engine IDs match `[a-z][a-z0-9.]{0,31}` including `dj.ai`. The reserved `community.<publisher>.<name>` namespace permits up to 64 ASCII characters. Both components must be nonempty and use lowercase letters or digits. Keep the engine and method fields separate, including for methods such as `settings.get`.

```json
{"kind":"request","id":1,"engine":"demo","method":"echo","params":{"hello":"v2"}}
{"kind":"reply","id":1,"ok":{"hello":"v2"}}
{"kind":"request","id":2,"engine":"demo","method":"fail","params":{}}
{"kind":"reply","id":2,"error":{"code":"failed","message":"Demo failure."}}
{"kind":"subscribe","topics":["demo.*","core.engines"]}
{"kind":"announcement","engine":"demo","topic":"demo.clock","seq":1,"data":{"unix_ms":1700000000000}}
{"kind":"unsubscribe","topics":["demo.*"]}
```

A reply carries exactly one of `ok` and `error`. Error messages are user-facing and must omit paths and secrets. Codes are `not_found`, `bad_params`, `not_installed`, `not_implemented`, `busy`, `denied`, `timeout` and `failed`. Announcement sequence numbers increase by one per engine across all its topics. A gap can indicate missed events or a filtered subscription.

The host and Core assign the origin. Request decoding ignores any origin supplied by a client. Origin kinds are `local_ui`, `paired_device` (device ID), `guest` (session), `companion`, `discord` (optional session) and `engine` (engine ID).

## Methods

All methods below allow only `local_ui`. Timeouts are in milliseconds.

| Engine | Method | Parameters | Result | Timeout |
| --- | --- | --- | --- | ---: |
| core | manifest | {} | Array of manifests with state | 5000 |
| core | ping | {} | `"pong"` | 5000 |
| core | settings.get | {engine} | Settings object for that engine | 5000 |
| core | settings.set | {engine, value} | Replaces one section with the supplied object and returns null | 5000 |
| core | log.tail | {limit?} | Recent records in chronological order, default 100, maximum 1000 | 5000 |
| demo | echo | Any JSON | Same JSON | 5000 |
| demo | fail | {} | Error `failed` | 5000 |
| demo | slow | {} | Error `timeout` during a ten-second sleep | 1000 |
| demo | panic | {} | Triggers engine recovery | 5000 |

Each manifest has an `id`, semantic `version`, `methods` (each with `name`, `allowed` and `timeout_ms`), `topics` and `depends_on` engine IDs. Core adds the current `state` alongside these fields.

## Topics

- `core.engines` sends `{id,state}` when an engine starts, stops, restarts or fails. Refresh `core.manifest` to retrieve the full registry.
- `demo.clock` sends `{unix_ms}` once per second.

## Engine lifecycle

The [SDK](../crates/amp-engine-sdk/src/lib.rs) defines the asynchronous `Engine` trait. An engine exposes `manifest()`, receives its context in `start(ctx)`, answers `handle(req, &ctx)` with an outcome and releases resources in `stop()`. Dependencies start first. Use `ctx.ask(engine, method, params)` for all engine calls and `ctx.announce(topic, data)` for events. `ctx.settings()` accesses only the engine's section and `ctx.data_dir()` points to `<profile>/engines/<id>/`. Tests can supply a `FakeCore` with configured replies.

Core checks installation and origin permissions before routing to each engine's task. A full 256-request inbox returns `busy` immediately. Core drops late replies after the method deadline. It restarts the engine once after a panic. Another panic within 60 seconds marks the engine failed.

Core writes `<profile>/settings.json` by atomic replacement and preserves unknown sections. The log at `<profile>/logs/core.log` rotates at 5 MB with three files. Entries contain engine, method, origin kind, outcome code and elapsed time. Keep parameters out of logs.

## Transports and bindings

The TypeScript client in `ui/api/client.ts` chooses the transport for `request(engine, method, params)` and `subscribe(topics, cb)`. Tauri uses the command `api_send(envelope)` and event `api` for replies and announcements on desktop and, from Phase Q, Android. Browsers open a WebSocket at `GET /api` and send one envelope per text frame. After a disconnect, the next request or nonempty subscription reconnects and restores active topics. Interrupted commands reject and are never replayed. Missed announcements are not buffered. Until Phase J the server binds only to `127.0.0.1:18790`.

Edit [amp-api](../crates/amp-api/src/lib.rs) for wire changes. Run `bash tools/gen-ts.sh` to regenerate `ui/api/types.ts` with ts-rs and commit the result. CI checks for drift.

## Library

The scan_apply and share_catalog methods are engine-only. The song, songs and folders methods also allow Engine for playback and sync. The timeout is 5,000 ms except `sync_catalog` at 300,000 ms. See [the generated types](../ui/api/library.ts). Pass an empty object when no fields are required.

| Method | Parameters | Result |
| --- | --- | --- |
| add_folder | {path, scan?} absolute directory | {folder, job}. Starts scanning by default. Pass scan=false to register only (job is null). |
| remove_folder | {path} | null. Drops the index and registration without removing files. |
| folders | {} | Array of registered paths |
| browse | {path?} | BrowseResult. LocalUi only. Empty path lists places on the host, registered folders first. An absolute path returns its canonical path, parent, up to 2,000 naturally sorted directories, audio_here and truncated. Direct song counts stop at 999 and are null for links or when the 300 ms budget expires. Drive timeout is 3 s. |
| rescan | {folder?} | {job, folders}. Returns immediately for one or all registered folders. |
| scans | {} | Active and queued Scan records |
| scan_cancel | {job} | null. Stops pending work and retains indexed songs. |
| scan_apply | {} | Internal Library worker notification through Core. Returns null. |
| songs | {query?, sort?, offset, limit} | Page with total and songs. Offset starts at zero. Limit is 1 to 1,000. |
| song | {id} | Song with tags, manual cues and preparation summary |
| set_tags | {id, tags} | null. Partial update. Pass null for an individual field to clear its override. Rating is 0 to 5. |
| set_cues | {id, cues} | null. Replaces up to 128 manual cues and preserves automatic cues. |
| artwork | {id, size} | PNG data URL bounded to size in pixels (1 to 1,024). Missing stored artwork returns not_found. |
| stats | {} | Folder count, song count, total bytes and last scan in Unix milliseconds or null |

Search matches all query words without case sensitivity across v1 columns. See [sort fields](../crates/engines/library/src/search/SOURCES.md). Prefix a field with a minus sign for descending order. Song IDs use the registered ID when available and a path-derived ID otherwise. Moving an unregistered file changes its ID.

`library.scan` reports job, folder, state, files_done, files_total (nullable), added, updated, removed, queued, skipped_folders, skipped_paths, skipped_files, code and message. The final event also carries changed (the updated count). If a subfolder cannot be read, the first three skipped paths are included, readable songs are still indexed and existing rows under the skipped folder are retained. Root failures report state failed with denied, not_found or failed. The server writes OS errors and paths at WARN level to its own log. Saved folders scan in the background at startup. `library.changed` carries added, changed and removed ID arrays. Engines receive a separate context for each build profile. Edits use the v1 revision guard so concurrent writes cannot silently replace a newer preparation.

## Player

### Playback memory

- `player.memory {}` (LocalUi, 5 s) returns `{music,bookshelf,podcasts}`. Each entry is null or its latest saved `PlaybackMemory` with owner, item ID, seconds, IDs in play order, zero-based queue index, playlist ID, smart flag, shuffle and repeat. Reading this does not change playback.
- `player.restore {owner,id?}` (LocalUi, 60 s) opens a saved session **paused** and returns the player state. Use `music`, `bookshelf`, or `podcasts`. Omit ID for the latest item, or pass a book ID without the `book:` prefix or an episode ID. Missing snapshots return `not_found`. A missing or unavailable recording leaves current playback alone. Call `player.play {}` explicitly to resume.
- Player checkpoints the outgoing source on a playback switch, pause, stop and orderly shutdown. Music retains the playlist, queue, shuffle permutation, repeat mode, track and position. Each book and downloaded episode keeps its own position and speed. The private player profile stores playback metadata including source paths for reopening spoken media. No PCM or stems are stored. `player.memory_error {message}` reports a failed save.
- Startup and navigation never trigger a restore. Temporary previews and opened external files have no saved slot. DJ decks own their separate transports and are unaffected.

### Cast output

Only the Cast engine can call `player.cast_tap {enabled:boolean}` (5 s, returns null). Enable it while routing audio and disable it after stopping the last output. Repeated enabling is safe. While playing, Player sends the rendered mix through Core to `cast.push_pcm {samples:number[]}` as signed 16-bit stereo at 48 kHz, left sample first. Temporary previews stay local. The tap buffers at most 200 ms in memory, drops old samples on overload and stops on engine shutdown.

### Player methods

The following methods allow LocalUi. Engine may also call play, set_queue and enqueue. Remote alone among engines may call next. A Remote play with a song inserts it after the current entry and starts it, retaining the rest of the queue. Calls time out after 5,000 ms except play, next and previous, which allow 60,000 ms for opening and decoding. Indices start at zero. Commands return null and getters return the [generated types](../ui/api/player.ts).

| Method | Parameters | Effect or result |
| --- | --- | --- |
| play | {song?} or {queue_index?} | Start a single Library ID, select a queue entry or resume with {} |
| pause | {} | Keep position |
| stop | {} | Stop and rewind the current selection |
| seek | {seconds} | Set position in a loaded track |
| next | {} | Play the next queue entry |
| previous | {} | Play the preceding entry |
| queue | {} | Queue with ids and current index under start |
| set_shuffle | {on} | Shuffle remaining entries or restore the original order while keeping the current occurrence. |
| set_repeat | {mode} | off, all (wrap after last) or one (loop the current song). Manual Next and Previous ignore one. |
| set_queue | {ids, start} | Replace the queue and stop. Call play to start. Empty ids with start 0 clears it. |
| enqueue | {ids, position} | Insert next or append at end |
| remove | {queue_index} | Remove one occurrence. Removing the current track stops it. |
| move | {from, to} | Reorder without changing the selected occurrence |
| set_volume | {volume} | Linear gain from 0 to 1 |
| outputs | {} | Array of IDs starting with default and null, followed by connected outputs. |
| set_output | {device_id} | Open a device. The null sink advances in real time without audible output. |
| set_crossfade | {seconds} | Overlap 0.5 to 30 seconds, or 0 for gapless handoff |
| set_loudness | {on, target_lufs} | Apply integrated gain from −24 to −9 LUFS. Gain is bounded to −12 through +9 dB. |
| state | {} | State with playing, paused or stopped, song and queue_index |
| position | {} | Seconds and duration |
| settings | {} | Volume, device ID, crossfade and loudness settings |

The player emits player.state with State on transport changes, player.position with Position at 4 Hz during playback and on seek, and player.queue with Queue on edits. Device, DSP, shuffle and repeat preferences persist in Core settings. State adds shuffle, repeat and repeat_all_available. Smart playlists randomize the first pick only and restart their ordered results automatically. Repeat all is unavailable there. A list applies its saved modes (default off/off), with a one-play shuffle override. Player bar changes also save to the active list. Playlists and Player synchronize through Core using the list ID.

## Playlists · alpha.4

All methods use a 120,000 ms timeout because the v1 reader can scan network folders. LocalUi can call every method. Engine callers can also use list, get, play and record_play. Library now allows Engine calls to folders. The generated [wire types](../ui/api/playlists.ts) include the filter fields and shapes.

A playlist belongs to one registered Library root. IDs are opaque and include the root identity and playlist kind. Use the optional folder from library.folders for creation, import and preview. If omitted, those methods use the first available root in Library order. List includes all available roots unless filtered. Positions are zero-based. Smart playlists use v1 eligibility rules and saved membership. Their positions cannot be edited directly.

| Method | Parameters | Result |
|---|---|---|
| list | {folder?} | Summary[] with id, name, smart and folder |
| get | {id} | Details with playlist summary, song_ids and filters |
| create | {name, folder?} | {id} for an empty playlist |
| rename | {id, name} | {id} |
| delete | {id} | {id} of removed playlist |
| add | {id, song_ids, position?} | {id}, appending by default |
| remove | {id, positions} | {id}, removing each selected position once |
| move | {id, from, to} | {id}, using the final index for to |
| create_smart | {name, filters, folder?} | {id} of saved rules |
| smart_preview | {filters, limit, folder?} | {song_ids} in library order |
| import | {path, folder?} | {id} of matched songs from an absolute UTF-8 M3U, M3U8, PLS or TXT file up to 4 MiB. Unmatched entries are skipped. |
| export | {id, format, path} | {ok: true} for a new absolute path matching m3u, m3u8, pls or txt. Existing files are refused. |
| set_options | {id, shuffle?, repeat?} | Save list options in profile settings and announce playlists.changed. Applies to the active list immediately. |
| play | {id, shuffle?} | {song_ids} after player.set_queue and player.play succeed through Core |
| record_play | {id, song, minute, energy?, skipped?} | {id} after updating the v1 learning file unless learning is frozen. Song is a member ID and energy ranges from 1 to 10. |

The playlists.changed announcement carries {id} after each saved edit or learning change. Refresh list after deletion. Filters are combined with AND. For example, a numeric tempo filter is {"type":"Number","field":"Bpm","min":110,"max":130}.

## Podcasts · alpha.5

All podcasts methods require LocalUi. The [generated types](../ui/api/podcasts.ts) cover feed summaries, episodes, saved progress and events. IDs are opaque. Inputs are public HTTP(S) feeds without credentials. Private addresses, redirects to private networks and HTTPS downgrades are refused. Feed documents are limited to 8 MiB and 200 episodes. Downloaded content is untrusted.

| Method | Parameters | Result | Timeout ms |
|---|---|---|---|
| subscribe | {url} | Subscription with id and summary | 120000 |
| unsubscribe | {id} | null. Offline copies remain available. | 5000 |
| list | {} | Subscription[] | 5000 |
| episodes | {id} | Item[] with episode metadata, seconds and downloaded | 5000 |
| refresh | {id?} | null after refreshing one feed or all subscriptions | 600000 |
| download | {episode} | null after a verified transfer into the profile cache, up to 2 GiB | 3600000 |
| downloads | {} | Item[] including retained episodes from unsubscribed feeds | 5000 |
| delete_download | {episode} | null after deleting the unchanged managed file | 120000 |
| play | {episode} | null after downloading if necessary and starting Player at the saved position | 3600000 |
| set_progress | {episode, seconds} | null after saving a nonnegative position | 5000 |

The podcasts.changed topic carries {ids} for affected feed or episode IDs. The podcasts.download topic carries {episode, bytes, total}, with null total for unknown lengths. Repeating download resumes a partial file when the server confirms the same entity and byte range. The client reports progress through set_progress.

Player adds play_episode {episode, path, seconds} returning null, with a 60000 ms timeout. Only the podcasts Engine origin may use it. Player requires a file under the profile podcast download directory and streams it in bounded blocks. The music queue is retained. During an episode, player.state has the episode ID in song and a null queue_index. Unknown duration reports zero.

## UI engine · alpha.6

LocalUi only. Every method has a 5000 ms timeout. See [generated types](../ui/api/ui.ts). This engine contains no screens.

| Method | Params | Result |
|---|---|---|
| layout | {client: {id, width, height, input, tv?, web?}} | desktop, phone, tv or web |
| theme | {} | {name}, initially system |
| set_theme | {name} | null after saving the selected theme in the ui section |
| screen_state | {client} | JSON object for this client ID, initially empty |
| set_screen_state | {client, key, value} | null after atomically replacing one key |

Layout uses positive dimensions in logical pixels and input touch, pointer, remote or keyboard. Core settings for ui can supply layouts keyed by client ID, then a global layout. The value auto selects device detection. A TV flag or remote input gives tv. Touch with a shorter side below 720 gives phone. Otherwise the web flag gives web and the default is desktop.

Client IDs, theme names and state keys are nonblank, at most 128 UTF-8 bytes and free of control characters. The complete serialized JSON state must fit in 65,536 bytes per client. A rejected update leaves previous values intact. A saved theme change emits ui.theme with {name}.

## Library row fields · alpha.7

The optional `library.songs` filters apply together before paging. `total` counts all matching rows. `device` uses the displayed location. `analysis` accepts `done` (including yours and new_cues), `waiting` (including running), or `failed`. `genre` matches part of one genre separated by semicolon, slash or comma. `tag` matches part of title, artist, album, album artist, year, genre, comment or grouping. Both ignore case. `bpm_min`, `bpm_max`, `energy_min` and `energy_max` include both endpoints and exclude unknown measurements. Energy uses 1–10. `keys` matches any listed Camelot key. Rows expose nullable strings `genre`, `album` and `year`. Older paired catalogs lack these tags until refreshed.

Local screens can request `library.songs_by_ids {ids}` for up to 2,000 IDs. It returns `{songs, missing}` from the local and paired indexes. Each array keeps input order and repeats. `playlists.get {id, with_songs: N}` adds matching SongRow objects for the first N IDs (0–2,000) and preserves the original song_ids. Missing IDs have no row. Local `library.stats` adds device_names for location filters even if the first page is from one device. In `icq.profiles`, each visible device has a boolean `this` from the authenticated device ID.

The library.songs page adds did_you_mean, null until a correction is available. Each SongRow adds nullable artist, bpm, Camelot key, energy on a 1–10 scale and art. Art is a PNG data URL generated at scan time, bounded to 48 pixels per side. Identical artwork in a scan shares one thumbnail. Cues is a count on the row, while library.song keeps its cues array. cues_yours indicates manual cues. Match is exact until the shared matcher finds fuzzy hits.

Until Genius is installed, analysis is waiting, stats.analysed is null and stats.waiting equals the song count. The analysis type also accepts running, done, yours, new_cues and failed. Until Server is installed, on contains This PC and stats.devices is 1. Existing origins and timeouts are unchanged.

## Shared search · alpha.8

library.songs now ranks normalized query words across title, artist, album, genre and file name. Camelot codes require an exact harmonic key. Numeric searches can also match exact BPM. Matches without edits precede typo hits, then total weighted score, then the requested sort or source order. Rows that need typo correction return match "fuzzy". When the best row needs correction, did_you_mean contains the corrected normalized query. Offsets apply after ranking.

playlists.list, podcasts.list, podcasts.episodes and podcasts.downloads accept an optional query string. No query retains the previous order and result shape. Smart text filters keep semicolon alternatives. Exact filters compare normalized values and non-exact filters use the shared matcher. Camelot uses exact matching. No permission, timeout or topic changes.

## Genius (alpha.9, issue #10)

Desktop Lite, Desktop Full and Server load Genius, Quick and Deep under Library. Android loads the basic Genius manager only. Desktop Lite requires an enabled Remote add-on to pair, sync and stream from another server. Hosting is separately opt-in through Server. See ui/api/genius.ts for generated types. All calls below have a 125 s timeout unless stated otherwise. Genius handles local UI and engine requests. The on-device manager owns the queue, the active server owns learning when paired.

| genius method | Input | Result |
| --- | --- | --- |
| analyze | ids, priority (deck, playlist, recent, normal) | queued count |
| need | ids, within_s | queued count and requested deadline. Use Quick for a safe transition if Deep misses the deadline. |
| queue | {} | Job[] in priority order |
| cancel | id | true |
| result | id, optional content_hash for offline lookup | fields by name, each with value, confidence and source (quick, deep, manual, online). Empty until available. |
| set_grid | id, grid containing bpm and beat_offset in seconds, optional beats and downbeats | updated fields |
| set_key | id, key in Camelot notation | updated fields |
| set_tags | id, tags | updated fields |
| accept_id | id, candidate from the result or a MusicBrainz recording ID or recording/release URL | manually locked identity |
| reject_id | id | updated fields with manual rejection |
| identify_by_sound | id | updated fields. Requires online opt-in. |
| feedback | id, kind, before, after, features | Learning counts and weights |
| learning.status | {} | corrections, weights, outbox |
| recheck | filter with optional genre, artist, folder, field | queued count. A field limits matches to non-manual confidence below 0.8. |
| setup_status | {} | first_run, online, key (set or not set), registration_url, write_tags, organize. Local UI only. |
| setup | optional online, key, clear_key, write_tags, organize, share_keys, target | setup status. Skip sends online false without a key. A typed key requires online true. |
| undo | {} | id, path and state after restoring the latest journaled file change. Local UI only. |

For first run use **Identify songs online**, default **Skip**. **Get a free key** opens https://acoustid.org/new-application. Validate with setup before displaying **Key works ✓**. Desktop uses the OS keychain. Server uses the profile secrets directory, excluded from exports. AMP_ACOUSTID_KEY overrides storage. Generic settings.set cannot configure Genius. Do not persist setup arguments in UI history. Online lookups try embedded IDs, MusicBrainz metadata search and then AcoustID. Search sends metadata terms that may be inferred from file and folder names. No audio is sent. Manual changes take precedence.

On desktop, genius.setup and genius.setup_status default to this computer. Use target "server" for the paired server. Remote changes require an unlocked LAN admin session. Phones never receive keys. Status includes key_source ("own", "shared" or null), key_from, share_keys (default true), server_has_key, can_share_to_server and reason ("admin" or "permission" if blocked). clear_key removes a saved key. Shared credentials have separate vault entries. An own credential always wins. Disabling sharing clears shared credentials only.

The server owner uses server.set_desktop_keys({device,on}) from the local server UI. This is a per-desktop permission independent of admin and media access. server.devices includes desktop and key_access. A signed desktop report only makes the permission available to the owner. Unrecognised devices have no access. The LAN-only signed key_status, shared_keys and offer_key calls use the pinned pairing channel and are restricted to the desktop Genius engine. No key travels in a sync page. Offers also need an unlocked admin session, a keyless server and successful AcoustID validation. Server announces server.keys_changed with has_acoustid_key and updated, never the credential. The desktop checks on startup, pairing, unlock and every 60 seconds because the paired transport is request/reply. Internal genius.key_exchange accepts only Server and genius.key_sync only Genius.

Feedback kinds are grid_shift, tempo_double, tempo_half, key_fix, section_rename, section_move, cue_move, id_accept, id_reject, tag_edit, mix_kept, mix_skipped, mix_redone and mix_manual_override. Include genre, artist, folder, section and bars when known. Mix feedback needs four normalized features in features.mix.

Announcements are genius.progress and genius.done with id and stage, genius.needs_check with id and reason, and genius.relearned with rule and songs. Done stages are quick, identified and deep. Check the identify field for the match outcome. A phone without a server receives a pairing prompt on analyze and need.

Internal only, routed through Core:

- Quick accepts only Genius. scan(id, priors) returns tempo, key, energy, loudness, silence, duration, hash and a transient fingerprint. identify(id, online, key?, fingerprint?, duration?, by_sound?) returns identify and candidates. validate_key(key) returns valid and a message. Timeout 120 s.
- Deep accepts only Genius. analyze(id, priors, weights, quick) returns pending until the grid, sections, vocal map and mix points are ready. cancel(id) requests cancellation. Timeout 5 s per poll.
- Library accepts apply_analysis(id, state, fields?, tags?, write_tags?, organize?) and undo_analysis({}) only from Genius. Both return id, path, state and announce library.changed. Timeout 120 s.
- genius.set_live(live) is restricted to dj and dj.ai. It suspends non-deck Deep jobs. genius.complete(serial, stage, data, features?) acknowledges only manager callbacks. genius.relay(paired?, id?, fields?, stage?) accepts Server only and flushes queued corrections. Clients batch server.has_songs({ids}) calls into at most 2,000 ids per request. Server returns one boolean per input using library.has_songs (Server only), preserving order and hiding unshared ids. Controllers without media access receive all false. Desktop analyses missing songs locally.

Phones send one missing song at a time over Wi-Fi. genius.progress includes done, total, current_title and state during uploading and running. Unpaired analysis returns not_found. The authenticated paired-device upload method takes audio {sha256,size} to obtain a resume offset. Additional requests include offset and Base64 data (192 KiB decoded per chunk, 128 MiB per file). Server limits incoming data to one file per device and four files overall. Partial uploads expire after 15 minutes of inactivity. The analyze and result methods use the same audio descriptor, scoped to the authenticated device. Quick and Deep read a temporary file in the Genius cache. Server removes the input after completion or failure and never indexes it. Phone applies the returned fields to its own library. Internal genius.expire_input({id}) only accepts Genius itself.

Paired devices may read queue, setup_status and learning.status. Changing setup requires an unlocked LAN admin session. The transport preserves engine error codes and non-empty messages.

## Phase H — Stems

Live stems use only the current decoded track in RAM. No analysis job prepares stems. The lightweight centered vocal estimate may include centered instruments. Backing is the original minus that estimate. Custom aligned tracks can be selected explicitly. Lab owns detailed preparation.

All methods below are LocalUi with a 5 s timeout.

| Method | Params | Reply |
| --- | --- | --- |
| stems.status | {} | Idle Progress, running false |
| stems.cache | {} | Legacy bytes, cap 0, quality live |
| stems.clear_cache | {} | null, removes recognized legacy AMPSTEM1 files only |
| player.set_stem | part, original or vocals or instrumental | null, switches the current library track in place |

## Phase I — DJ and DJ⚡Ai

Full desktop, server and Android register dj and dj.ai separately. The deck ID is a or b. Local UI actions return null unless noted. The timeout is 5 seconds except load, preview and sample_load which allow 120 seconds.

| DJ method | Input and result |
| --- | --- |
| load | deck, song ID |
| play, pause | deck |
| cue | deck, index (0 for cue-in, positive for hot cues) |
| sync | deck to match the other deck |
| set_tempo | deck, rate from 0.5 to 2 |
| brake | deck, duration_ms (integer 10–5000). Slows a playing deck linearly to a stop with descending pitch and a final 5 ms fade. Repeated triggers during braking leave the original stop time intact. Pause or seek cancels braking. Play after stopping resumes at the saved tempo and key lock. |
| set_key_lock | deck, on |
| set_eq | deck, low, mid, high in dB from −24 to 12 |
| load_stems | deck, song, vocals?, drums? (Library IDs). LocalUi, 120 s. Estimates vocals live if vocals is omitted. Supply an aligned drums track for three channels or include drums in set_stem_gains to estimate percussion from live attacks. Omit drums for two live channels. Replaces the deck only after all parts load and match the original length. |
| set_stem_gains | deck, vocals, backing, drums? (0–1). Include drums for a custom drums track or to enable live percussion. The deck reports stem_gains in that order, empty for an ordinary track. Backing is the original minus the supplied parts. |
| filters | {} returns the ordered method names for the DJ Filters panel. Read-only, leaves automatic mode active. Use this response for availability. The generated filters and FilterMethod exports in ui/api/dj.ts describe all supported controls. EQ, bipolar filter, Echo and Brake are native. Installing Lab adds Auto-Tune, Robot, Lo-Fi, Flanger and Reverb. |
| set_auto_tune | deck, strength (0 bypasses through 1 for full correction). Uses the Camelot key of the loaded song, or nearest chromatic note without a key. The deck reports auto_tune_strength and auto_tune_key. Designed for a single pitched voice. |
| set_filter | deck and either filter (Lab knob from −1 to 1) or hz (existing low-pass cutoff 20–20000). Negative sweeps low-pass down to 80 Hz, positive sweeps high-pass up to 12000 Hz, zero bypasses. Read filter_hz and filter_high_pass on each deck. |
| set_robot | deck, hz (whole 20–2000), mix (0–1). Sets stereo ring modulation after filtering. Mix 0 bypasses it. |
| set_lofi | deck, bits (whole 2–16), hold_frames (whole 1–48), mix (0–1). Quantizes and holds stereo frames after robot and before the fader. Mix 0 bypasses it. |
| set_flanger | deck, rate_hz (0.05–5), depth_ms (0–9), mix (0–1). Sweeps a stereo delay from 1 ms to 1 + depth_ms after lo-fi. Mix 0 clears and bypasses it. |
| set_reverb | deck, decay_ms (whole 100–5000), mix (0–1). Uses the Lab stereo reverb after echo and before the fader. Mix 0 clears and bypasses the effect. A seek clears its tail. |
| set_echo | deck, delay_ms (whole 1–2000), feedback (0–0.95), mix (0–1). Adds delayed stereo after flanger and before the fader. Mix 0 clears and bypasses echo. |
| set_fader | deck, value from 0 to 1 |
| sample_volume | value from 0 to 1. Sampler level for every pad; default 1. |
| side_load, side_play, side_pause, side_cue, side_fader, side_sync, side_loop, side_move, side_eject | Pro decks 3–6: `slot` 3 to 6, plus `song` (load), `index` (cue, 0 = first cue), `value` 0–1 (fader), `beats` 0/1/2/4/8/16 (loop from the current place; 0 clears) or `to` a/b (move the song, place and tempo into a stopped main deck). They mix after the crossfader and never take over from DJ⚡Ai. `state.side` lists each with `slot`, `deck` and `loop_beats`. |
| transition (filter) | Optional `filter` on `transition`: off (default), low_pass, high_pass, sweep or echo_out. The mixer shapes the blend with it and resets both decks' filters and the echo when the blend ends. |
| set_crossfader | value from −1 to 1 |
| outputs | {} returns output names |
| set_output, set_preview_output | device_id |
| preview, stop_preview | song ID to preview, {} to stop |
| sample_load | pad from 0 to 8, song ID |
| sample_trigger, sample_stop | pad |
| state | {} returns a, b, manual, crossfader, scheduled, transitioning |

Player and DJ return strings from outputs. Send these IDs as device_id. Both also offer outputs_named {} returning [{id, name}]. The default ID follows the system media output. The null ID is the silent sink. Multi-channel outputs expose stereo pairs. An unavailable pinned device falls back to automatic and the original preference is retained for reconnection. player.output_changed {from, to, reason} and dj.output_changed {which, from, to, reason} use disconnected, reconnected or automatic. DJ identifies the mix or headphones. Android excludes the call earpiece.

Automatic headphones prefer a separate connected headset. Otherwise the preview is summed into the mix. dj.set_cue_level {value} adjusts cue gain from 0 to 1, initially 0.5. A stopped deck cue auditions through the headphone route without starting the deck. A playing deck cue seeks the live deck. An explicit headphone choice that collides with the mix fails.

Android calls player.refresh_outputs {} and dj.refresh_outputs {} on device changes. DJ announces dj.outputs_changed {outputs, main, preview}. dj.audio {playing, resumable} covers decks, sampler and headphones. Android uses dj.media_transport {action} with play, pause or stop to suspend and resume only previously active voices. These methods accept LocalUi, time out after 5 seconds and return null unless documented otherwise. DJ can also refresh its own outputs.

dj.decks carries both decks at 10 Hz during playback. Each deck reports brake_remaining_ms rounded up to whole milliseconds (0 when inactive). Each deck reports robot_hz and robot_mix. Loading a track resets these to 100 Hz and zero mix. Seeking restarts oscillator phase. Tempo changes leave the modulation frequency unchanged. The deck fields lofi_bits, lofi_hold_frames and lofi_mix default to 8, 3 and 0 on load. A seek or a new lo-fi setting releases any held sample. The deck reports flanger_rate_hz, flanger_depth_ms and flanger_mix (defaults 0.5, 4 and 0). Seeking clears its history and resets the sweep. The deck reports reverb_decay_ms and reverb_mix (defaults 1000 and 0). The deck reports echo_delay_ms, echo_feedback and echo_mix (defaults 250, 0 and 0). Echo keeps the dry signal and adds the delayed signal at the selected mix. Each repeat is multiplied by feedback. Timing follows output frames regardless of tempo. Seeking, changing delay or loading a new track clears delay history. Pausing freezes the buffer and playback ending silences it. dj.ai may call load, play, pause and state. Only dj.ai can call set_auto {on}, transition {deck, at_seconds, duration, cue_seconds} and cancel_transition {}. Transition timing uses the outgoing track position and the incoming cue in seconds.

dj.ai methods allow LocalUi and authorized engine callers, with a 120 s timeout. External guest sessions require Remote. Actions return null unless noted.

`dj.ai.set_filter {filter}` sets the filter shape DJ⚡Ai passes with each mix (off, low_pass, high_pass, sweep or echo_out) and re-plans the next mix; it returns `{filter}`. `dj.ai.filter {}` returns the current `{filter}`. The setting lasts until the engine restarts.

| Automatic DJ method | Input and result |
| --- | --- |
| start | playlist_id, energy_style (steady, chill or hype), returns Plan |
| stop, skip | {} |
| plan | {} returns running, manual, current, next (up to three transitions, including safe_mode) |
| requests | {} returns pending SongRequest entries |
| add_request | song, from, optional replay ID id, returns SongRequest |
| play_next, mix_now, remove_request | request ID in request |
| block | guest |
| tick | {} internal timer, only dj.ai |

dj.ai.plan and dj.ai.requests mirror plan and requests. Request history is local to the profile. Manual takeover stops automatic scheduling. Missing Deep data calls for a shorter safe mix. A future song with unknown duration uses 180 seconds until loaded. See ui/api/dj.ts and ui/api/dj-ai.ts for generated payloads.

## Phase J — Server

### Paired music contributions

- Client LocalUi calls `server.upload_song {id}` with a local Library song id. The 600-second timeout covers all chunks. `server.upload_progress {id,bytes,total}` counts acknowledged bytes. The reply is `{id,song_id,analysis_queued}`. The first id identifies the managed copy. Use the returned server `song_id` with `genius.result {id: song_id}` over the existing relay. Genius receives an automatic normal priority analysis request through Core after Library registration. A false queue flag means the file was saved but Genius did not accept the job.
- Each `music_chunk` uses the pinned pairing transport and signed device request with nonce and timestamp. Only authenticated LAN partners or controllers can contribute. No Companion, Guest, Discord or add-on upload method exists. The client sends sequential 256 KiB chunks with a server-generated transfer id after the first chunk. The receiver checks final SHA-256 and probes for a playable audio block. Current bounds are 256 MiB per song, eight pending transfers (one per device), a 180-second inactivity limit on the next request, and 10 GiB for managed uploads. Allowed extensions are mp3, wav, flac, m4a, ogg, aac and opus.
- The server stores verified copies in its own `engines/server/received-music` folder. Server calls `library.add_folder` with scanning off, then the engine-only `library.register_upload {file,title}` returns `{id}`. Only Server can invoke this method and `library.forget_upload {file}` (5 seconds each). No user-supplied destination path is accepted.
- Server LocalUi alone can call `server.uploads {offset?,limit?}` (defaults 0 and 100, maximum 500 rows) to get `[{id,song_id,title,size,device,name,uploaded_at}]` in reverse date order. Size is bytes. Time is Unix seconds. Device is the verified pairing identity. Name is the display label from the pairing record, if present. Attribution stays in the server database and does not travel in the media or catalog.
- Server LocalUi alone can call `server.delete_upload {id}` to remove that recorded, unchanged copy and its Library row. Returns null. Both management calls have a 130-second timeout. Neither is a wire or remote administration command. Originals on the sending device are untouched.


Full hosts load server. Methods have a 130 s timeout. Public calls are LocalUi only. Only server can call incoming, and only genius can call genius_request, has_song and has_songs. The browser console remains loopback HTTP on port 18790. Device requests use a separate TLS 1.3 JSON Lines channel on 127.0.0.1:18791 unless AMP_PAIR_BIND selects a private interface and port. This protocol is not a public web endpoint. No router settings are changed.

For manual phone or desktop control across a routed private VPN, issue `pair_start` with `{"controller":true}` on the host. Transfer the resulting `ampverse://<ip>:<port>?fp=<sha256>&code=<8 digits>` link privately and pass it directly to `connect`. Use a reachable private address and the pairing port (normally 18791). The address override changes only the socket, never the trusted fingerprint. The first TLS connection obtains the public certificate and aborts without sending application data. The client checks the full fingerprint and connects again using normal pinned TLS 1.3 before transmitting the one-time code. The device receives control and the existing revocable media permissions. Partner invitations cannot authorize controllers. For manual app pairing, server.set_launcher accepts trusted_vpn, a private IPv4 network in CIDR notation. The default empty string disables VPN trust. server.launcher_status returns this setting. With network access on and require_lan_code off, app pairing accepts the local subnet and this additional source range. Every device on that range can pair and download music. The range does not grant server administration or password-free browser access. Do not publish, persist or log the invitation.

| Server method | Input | Result |
| --- | --- | --- |
| pair_start | controller? (default false) | code, address, certificate, fingerprint, qr_svg and link (null for partner pairing). The local host issues one invitation valid for five minutes and five attempts. |
| pair_finish | code, device_key (Base64 public key) | device ID. LAN-only over the pairing channel. |
| connect | For a controller, link with optional address override, or address, fingerprint and code. For a partner, address, certificate and code. | Paired device ID. Controller responses also include name, admin_set and has_acoustid_key. |
| devices | {} | id, paired_at, last_sync, revoked per device |
| revoke | device | null |
| sync | since (Unix seconds) | time and remote address settings |
| backup_now | {} | backup digest, created, bytes |
| backups | {} | backup entries |
| restore | backup digest in backup | restart_required and backup |
| remote_status | {} | host, paired, remote, address |
| set_remote | mode (off, direct, manual, tailscale, tunnel), settings with optional address | null. Publishes the address on sync. Routing must already exist. |
| connection_log | limit (up to 500) | last 500 entries persisted across restarts, newest first, with peer IP, operation, allowed and time |
| set_admin | password (6 to 4,096 Unicode characters) | null. Store Argon2id hash. |

A device signs each packet. Replay state and revocation survive restart. After seven days without sync only LAN access remains, and a LAN sync renews access. Network admin calls require an authenticated device on a private interface and an admin password. Server and Remote each limit failed checks to five per IP in a rolling minute. From ten consecutive failures, lockout doubles from one minute to a maximum of 64 minutes. Do not put a forwarding proxy in front of this endpoint. The server uses the actual TCP peer address for the LAN check.

Internal incoming takes peer and packet. has_song takes id and returns a boolean. genius_request takes method and params and routes with the authenticated device origin. A signed stream request takes id and offset and reads at most 256 KiB, returning Base64 data, offset and length. Local-only desktop analysis uploads are staged separately from server-owned results.

## Phase P — Companion

See COMPANION.md for the action table. The signed companion packet wraps an API request for the server or server.command {device, engine, method, params} for a client. Companion never selects its origin. LocalUi grants with server.allow_companion {device,on} on the server and enables polling with server.accept_commands {on} on a paired desktop. Both return null and have 130 s timeouts. server.command announces {id,ok} at the recipient. Controller requests use the existing engine timeouts. Companion is an additional allowed origin for player.play, player.seek, player.pause, player.next, playlists.play, dj.load, dj.play and dj.cue.

## Local Full builds with independent engines

Full and Server include Cast, Discord and Remote. Full also includes DJ. The browser test host explicitly enables DJ, Lab, Downloader and Podcasts for integration coverage. Lab, Downloader and Podcasts are excluded from default editions. Android Full omits Discord. Companion remains external. Lite includes slow background stems. Desktop Lite includes Genius in Library. Android has the Genius manager only. See [server catalog and fallback](SERVER_PROGRESS.md), [DJ timing](DJ_PROGRESS.md), [Genius](GENIUS_PROGRESS.md) and [local model setup](STEMS_MODELS.md).

The following methods take LocalUi requests with 5,000 ms timeouts unless noted. Empty inputs use {}. The only topics in these five manifests are cast.outputs and cast.state. Both carry output lists.

### Cast

| Method | Input | Result |
| --- | --- | --- |
| outputs | {discover?, watch?} | Output list with id, name, kind, note, active, volume and ms. Set discover to true for LAN Google Cast and DLNA discovery. Starts five-minute Google refreshes. Send watch=false on closing the last picker to pause them. 12 s. |
| forget | {output} | Stop one discovered Google output, clear its stored identity and return outputs. Manual pins stay configured. |
| start | {outputs} list of IDs | Output list. 10 s. A failed output does not stop successful ones. |
| stop | {output?} | Output list. Omit the ID to stop all. |
| set_delay | {output,ms} | Saved offset from −5000 to +5000 ms and updated list. Negative offsets delay the other feeds. |
| obs_feed_url, amp_feed_url | {} | Current WAV stream URL. OBS stays on loopback. AMP uses a private LAN interface when available and accepts only private peers there. Treat the random URL as private. |
| push_pcm | {samples} | null. Feed interleaved signed 16-bit stereo at 48 kHz in blocks up to one second. |

Player sends interleaved stereo PCM via Core to cast.push_pcm while outputs are active. LocalUi can also supply PCM. Cast calls player.cast_tap {enabled} through Core to toggle delivery. The local AMP feed is a pull endpoint. It does not enroll another server. See [Google Cast configuration and transport limitations](CAST_PROGRESS.md).

### Discord

| Method | Input | Result |
| --- | --- | --- |
| pair_code | {} | {code,expires_in} for a five-minute single-use pairing challenge |
| status | {} | {paired,guild} |
| connect | {guild,register?} | {guild,state}. Explicit local start, with optional guild command registration |
| gateway_status | {} | {guild,state}. Poll for connected or an error |
| disconnect | {} | null, keeps the pairing and role rules |
| unpair | {} | null, removes the credential and guild roles |
| set_roles | {command,roles} | null, stores the allowed role IDs for one command. An empty list permits all roles. |

The new methods are LocalUi only with a 5 s deadline. Standalone Remote exports these as `remote.discord.connect`, `remote.discord.gateway_status` and `remote.discord.disconnect`. See [gateway integration](DISCORD_PROGRESS.md). No LocalUi endpoint accepts a bot token or verified member identity.

### Remote

| Method | Input | Result |
| --- | --- | --- |
| enable_control | {password} | null, sets an Argon2id verifier. The LAN command listener is pending. |
| disable_control | {} | null, removes the verifier |
| session_start | {switches?} | {url,qr,local_only}. 20 s. LocalUi or Companion. A new session invalidates the old one. |
| session_stop | {} | null. LocalUi or Companion. Stops the listener and tunnel. |
| session_link | {} | {url,qr,local_only} |
| session_status | {} | {running,switches,link?}. LocalUi only. |
| session_set | {switches} | null. Replaces the entire policy. |
| guests | {} | {guests,pending,waiting,blocked}. Waiting lists standalone requests in arrival order as {id,song,from}. |
| play_next | {request} | LocalUi. Queue a standalone request immediately after the current Player entry. Returns {accepted:true}. |
| play_now | {request} | LocalUi, 65 s. Start a standalone request in Player. Returns {accepted:true}. |
| remove_request | {request} | LocalUi. Drop a standalone request. Returns {accepted:true}. |
| approve | {id} | {accepted} on successful queue insertion |
| block | {guest} | null, denies future commands and removes pending approvals |
| guest_command | {session,command,guest,item?} | Remote engine only, 65 s. Poll returns switches. Other commands use the shared policy below. |
| discord_command | {command,guest,item?} | Discord engine only, 65 s. Same policy. |

Switches are request (default true), see_playlists, switch_playlist, play_next, play_now, skip and approve_first (default false). Commands request and search require request permission. Results are an acceptance, a pending ID, a filtered playlist list or a path-free song page. Each guest can have three outstanding requests. When DJ AI is absent, Remote validates song IDs with Library and holds approved requests in the current session. Acceptance includes a request ID for next and playnow. Skip goes to Player. Blocking a guest clears their standalone requests. Failed Player calls leave requests waiting. Ending the session clears the list. A busy or failed DJ does not trigger fallback. The remote.guests event carries the guests result when someone joins, is blocked or a request is queued or handled. The session HTTP API supports polling with GET on the returned URL, POST on its /command suffix and an SVG at the QR URL. No SSE. By default the guest listener binds to a private LAN address when available. Without one, local_only is true and the session stays on loopback. Test profiles stay on loopback. LAN guest and AMP feed URLs use HTTP, so use only on trusted networks. Configure AMP_CLOUDFLARED with an absolute trusted executable path to launch a Quick Tunnel when starting sessions. The guest screen is pending.

### Lab

See [all Lab methods, inputs, outputs, permissions and timeouts](LAB_PROGRESS.md). `lab.import_song {song}` resolves a Library ID through Core and returns `{recording}` for a 48 kHz stereo 16-bit WAV. LocalUi only, 120 s. Songs over 60 minutes are refused. For a raw clip WAV use `exportWav({ recording: clip.recording, start_frame: clip.offset, frames: clip.frames })` from @amp/api. Each request uses the same frame range and advances byte_offset from the start of the exported WAV. Project timeline start, effects and fades are excluded. On Android, Lab needs its Library read grant. The app resolves the selected ID through Core and sends a read-only file descriptor to Lab. A paired song uses its verified offline copy, or starts a Library download that stays available offline until explicitly removed. Import waits up to 90 seconds for that copy. If it takes longer, retry after the download finishes. The temporary handoff is removed after import. The Lab APK keeps its own finalized WAV in private files and verifies it before replying. Use `lab.project_read {project,offset,fx?}` for one second of preview PCM. LocalUi only, 5 s. Lab asks `lab.filters.preview` through Core (Lab only, 5 s). Feed the recorder through push_pcm. Recording does not open a microphone automatically.

### Downloader

| Method | Input | Result |
| --- | --- | --- |
| providers | {details?} | Available provider names by default. With details set to true, returns objects with name and audio_streams. |
| detect | {url} | {provider}: the name of the first source whose hosts and path prefixes accept the link, or null. The screen uses it to pick the source for a pasted link. |
| upload_source | {name,size,offset,data,done,upload?} | Local UI or authenticated server admin. Send contiguous base64 chunks of up to 1 MiB decoded, at most 50 MiB total. Reuse the returned upload ID. The final reply includes path for inspection. |
| inspect_source | {path} | LocalUi, 30 s. Check one absolute folder or ZIP, returning name, description, hosts, runtime, files and size. Never executes the source. |
| add_source | {path} | LocalUi, 30 s. After LocalUi approval, repeat validation and require unchanged package contents. Ping the staged program once with an eight-second deadline, require a successful response, verify contents again and publish atomically. Return the source review. Android refuses this call until a compatible runtime is available. |
| remove_source | {name} | LocalUi, 5 s. Removes only an imported copy with a valid file receipt. Returns null. Active jobs return busy. Manual providers and additional files are protected. |
| search | {provider,query} | Up to 100 accepted HTTPS items from the provider, or a direct matching URL. 30 s. |
| download | {provider,item,format?} | {job}. Original keeps the source bytes. MP3 and AAC-LC in M4A use the built-in local converter. |
| queue | {} | List with job, phase, done, total, failed, title (provider and link without query or fragment), detail and files (count). Provider errors show a failure count. No local paths. |
| cancel | {job} | null |

The Android host command `pick_source {folder?}` opens the system ZIP picker by default or a folder picker for true. Cancel returns null. Use the returned private path once for inspection, then select again if needed. Import limits are 50 MiB compressed and expanded, 200 files and 40 characters per source name.

A provider may declare `audio_streams` in provider.json. Use `audio_stream` on resolve, import_playlist and download to select the incoming stream (auto, aac, opus or mp3). Auto preserves the provider default. Explicit selections apply to both resolve and fetch. For a preference with fallback, pass `stream` to download (opus, m4a or mp3). M4A selects AAC. Omit it for Best. If the provider does not advertise the preferred stream, the engine uses its default. The strict audio_stream field takes precedence. The queue reports the input container in job.stream when available. Output format is independent. AMP uses the shared `amp_pcm::codecs()` registry for playback, conversion and Genius. To add a built-in decoder, register its Symphonia adapter there, check container support and add a generated conversion fixture. A source package cannot load a native decoder into the player.

The `downloader.providers` event sends `{name, action}` with action `added` or `removed` after successful changes. Refresh `providers` to get the new list. The `downloader.queue` event sends `{job, phase}` on every job phase change. Refresh `queue` for details.

No providers ship in the engine. AMP_TRUSTED_PROVIDERS must be an absolute directory of manually vetted executables. These run with the current user permissions. Never point it at untrusted downloads. On desktop an explicit AMP_CONVERTER can override the built-in converter. Android always converts locally in the add-on. Encodes are 48 kHz stereo at a 256 kbps target. A source must be decodable by AMP and at most 12 hours long. Completed files stay inside the engine profile.

### Lab filter management and add-on boundaries

Lab owns lab.filters. Lab must be installed with that sub-engine. DJ can start without either one. The current local Full host includes both for testing.

| Method | Input and result | Allowed | Timeout |
| --- | --- | --- | --- |
| lab.filters (engine lab, method filters) | {} returns the available specialty controls | LocalUi or DJ through Core | 5 s |
| lab.filters.list | {} returns the control names | Lab only | 5 s |
| lab.filters.render | Lab supplies its own project directory and render settings. Returns a new recording ID. | Lab only | 60 s |
| lab.project_from_stems | vocals, drums, bass, melody as four distinct Lab recording IDs of equal duration. Returns a project with four aligned tracks in that order. | LocalUi | 5 s |

The official live processor uses the host-provided amp-filter-api interface. The DJ engine asks the provider through Core for availability. A standalone DJ has no required effects provider. Local playback uses independent per-deck state and makes no network or engine calls in the audio callback. Prepared stem mixing does not perform three- or four-way source separation.

### Add-on manager handoff for issue #17

An add-on must run with the base package alone. Package its own sub-engines alongside it. Other add-ons can supply optional capabilities. Disabling a provider must remove its controls without disabling a consumer. A third-party filter pack should work independently of Lab and DJ. The manager should generate a self-contained guide and prompt from the installed host capabilities, usable with Gemini or another AI. The output is an importable .ampaddon with source. Keep external code isolated from the realtime audio callback. The current trusted processor interface is internal. Third-party transport, installation, removal and permission checks are pending manager work.

### Paired LAN control (development)
- `server.control` accepts `ControlCommand { engine, method, params, password }` from LocalUi on a paired client (130 s). It sends a signed request over pinned TLS to the paired LAN address only. Never save the password with presets or history.
- `remote.apply_control` accepts `{ ip, command, controller? }` only from Server (123 s). Server supplies the peer address and determines controller status after authentication. Other callers on the transport need Remote enabled and the control password. Local screens, add-ons and guests cannot call this internal export. An absent optional engine returns `not_installed`.
- Standalone Remote requires `player.read` for playback status, volume and queue, `player.control` for playback changes, and `library.read` for shared song metadata. `player.settings` returns only `{volume}` to add-ons. The playlist picker requests `playlists.read` and shows public playlists. Starting one reads the public song IDs, then calls `player.set_queue` and `player.play` using the live playback grant. This path starts at the first track and does not apply saved playlist shuffle or repeat options. The Remote update needs approval for the new read permissions. Discord commands use the optional gateway described above. Voice streaming is unavailable.
- Library supports song with an id and returns only title, artist and art (256 px PNG data URL or null). Player supports state, position, settings, queue, play, pause, stop, next, previous, seek, enqueue and set_volume. Playlists supports list and play. DJ supports state, load, play, pause, cue, sync, set_tempo, set_fader, set_crossfader, set_eq and set_filter. DJ AI supports requests, plan, skip, play_next, mix_now and remove_request. Guest and Discord commands remain separate.

### Library catalog sharing
`library.share_catalog { offset, revision?, digest? }` accepts only the Server engine through Core (5 s). Library returns `CatalogPage { revision, total, songs, next_offset }` in default song order with at most 100 tracks and a 512 KiB serialized track budget. Only id, title, artist, size, BPM, key and energy leave Library. A null next offset ends pagination. Pass the returned revision to `server.sync` as `catalog_revision` with each subsequent `catalog_offset`. On `busy` discard partial results and restart at offset zero without a revision. Omitting the revision retains legacy pagination.

### Client catalog cache
- `library.sync_catalog {}` (LocalUi, 300 s) requests a complete snapshot from the paired server. It returns `CatalogSummary { revision, total }` and announces `library.catalog` with the same fields after a successful atomic replacement. Failed imports leave the previous snapshot available.
- `library.cached_catalog { offset, revision? }` (LocalUi, 5 s) returns a cached `CatalogPage` without network access. Start at zero and use the exact next_offset returned. A missing cache returns not_found. A stale revision returns busy. These are remote metadata rows, separate from local files.
- `server.fetch_catalog { source, since: 0, catalog_offset, catalog_revision?, catalog_digest? }` (Library engine only on a paired client, 130 s) carries one signed sync request and returns the catalog page. Library checks each revision, count, continuation and track identity before committing. Each paired server has its own snapshot limited to 500,000 tracks and 128 MiB. A different certificate selects a separate cache. The earlier unscoped development cache is ignored because its source cannot be verified.
- `server.catalog_source {}` (Library engine only on a paired client, 130 s) returns a local identifier derived from the pinned certificate without contacting the host. Library supplies it to each fetch. Server rejects mismatched sources before sending a request.

### Incremental catalog transfers
Library supplies the SHA-256 digest of the previous page’s ordered public tracks (lowercase hex over compact serde_json serialization of the CatalogTrack array) as `catalog_digest` through Server. The serving Library compares it with the current page. A match returns `reused_digest`, an empty songs array and the current revision, total and next_offset. The client restores that page from the matching local rows before validation and atomic publication. A mismatched reuse response fails the refresh. Omitting a digest always requests the full page. Normal cached reads always return materialized tracks.


### Module discovery (issue #21)

`core.modules {}` accepts LocalUi requests with a 5000 ms timeout. It returns an ordered array of `ModuleInfo` from ui/api/types.ts. Each row identifies the host edition (lite, server or full). Cast and Remote are built in on Server and Full. Discord belongs to Remote. The owning engine supplies the module state. A running owner keeps the module available when a sub-engine is missing. The engines array contains running member IDs. Refresh after `core.engines`. Music belongs to Player, Library groups library management, playlists and installed analysis engines, DJ groups its decks and automation, and Settings belongs to UI. The contributions_in list stays empty until extension registration lands.

### Add-on access through Core

Hosts install a proxy with its declared engine version ranges, requested permissions and approved grants. Core stamps dynamic proxy calls as Addon, checks the target in uses, checks the method permission and documentation, then checks the current grant. An unlisted method is denied. The limit is 50 requests per second with a burst of 200. Exhaustion returns rate_limited. Ranges without an explicit prerelease compare AMP alpha engines by their base version.

Player exposes state, position and queue under player.read. It exposes play, pause, stop, next, previous, seek and set_queue under player.control. Each exposed method includes JSON Schemas and examples in addon_doc. Event delivery requires player.read plus events.subscribe:player.* or a grant for the individual topic. A grant change applies to the next authorization check. The external process bridge is still pending.

### Community add-on manager

Desktop and server hosts register `addons` for LocalUi only. The manager is available in Lite because issue #21 adds optional desktop packages to Lite. Installed modules remain protected. Default timeout is 5000 ms. Import, enable and retry allow 120000 ms. Inspect, install and update allow 180000 ms for catalog and package downloads.

| Method | Parameters | Result |
|---|---|---|
| list | {} | Installed package details as an array |
| install | {id} | Official catalog ID only. Returns stopped AddonInfo with no grants or {needs: EngineId[]} without installing when dependencies are missing. |
| inspect | {path} or {id} | Package details with missing dependencies, permission changes and trust notice. A catalog ID requires a verified index, platform asset digest and matching manifest. A local file is always Community. |
| import | {path} | Verified community package details. Starts disabled |
| enable, retry | {id} | null after process handshake and registration |
| disable | {id} | null after removal from Core. Keeps the package and data |
| grant | {id, permission, on} | null. Persists a declared permission and updates the running process |
| remove | {id, keep_data} | null after uninstall. Set keep_data to retain its data directory |
| update | {id, approve?} | Official packages only. Returns updated AddonInfo, {needs}, or {approval_required: AddonInfo}. To approve, repeat with approve set to {version, permissions} using the exact new permission names in manifest order. New grants stay off until explicitly enabled through grant. |

Package details include id, name, version, publisher, description, official, enabled, state, permissions, size_bytes, runs_on, uses, needs, provides and trust. Each permission includes name, why, label, granted and new. Show the trust notice and permission explanations before approval. Imported packages start without any newly requested grants.

The manager announces `addons.changed` with the affected id and `addons.unavailable` with id and reason on startup failure. During installation and updates, `addons.progress` sends `{id, stage, pct}` for download, verify and unpack. Percentages run from 0 to 100 within each stage. A download without a known length reports only its start and end. Desktop and server `addons.app_check` refresh the signed catalog alongside the app feed, including checks forwarded by an authorized server administrator. The app check reply remains the app update or null. A failed app feed request returns an error independently. `addons.catalog_status {cached, warning}` reports the catalog result, including failed verification or an offline fallback. `addons.app_status.catalog_status` on these hosts returns that latest result or null before a check. A failed catalog refresh preserves verified cached entries without announcing them as new. Withdrawing the last pending update still triggers `addons.changed {id}` to clear the previous card. Successful manual and daily catalog checks announce `addons.update_ready {id, version}` for newer official releases on this platform, followed by `addons.changed {id}` so the Updates list reloads. The list reports `update_ready` from the verified local cache unless the process is unavailable. Running processes receive `addons.grants` with their current list of grants. Refresh list on `core.engines` to see a proxy go unavailable after a protocol failure.

#### Add-on call history

`addons.log {id}` is LocalUi only with a 5000 ms deadline. It returns at most 500 retained calls for the installed add-on, newest first. Each AddonCall has unix_ms, method, outcome and elapsed_ms. Only registered built-in method names are recorded. Unrecognized targets appear as unlisted. The host counts stderr bytes in the shared logs/addons.log, which rotates at 5 MB with two older files.

`addons.output {id, lines?}` is LocalUi only with a 5000 ms deadline. It returns `{lines: [{t, text}]}` in chronological order for this host session. The default is the latest 200 lines and the maximum is 500 per installed add-on. Each t is Unix milliseconds. The `addons.output {id, line}` event carries one such record, at most ten per second per add-on. Refresh with the method for the full recent history. The host strips ANSI color escapes, retains only recognized lifecycle messages (Starting add-on, Ready, Stopping add-on, Startup failed), and replaces all other stderr lines with [redacted]. Sanitized JSON lines rotate under `logs/addons/<id>.log` at 1 MB with two older files.

### Testing community engines

Declare Library in `uses` and request `library.read` to call `stats`, `songs`, `song` and `artwork`. Their manifest entries include parameter and reply schemas and examples. Folder access and metadata writes remain closed to add-ons.

Run `amp-addon run example.ampaddon --fake-core` to import, start and stop a trusted native package in a temporary profile. Append `--call ping '{}'` to invoke an export and print its JSON result. The fixture queues one generated WAV on a null output. It grants only requested permissions among `library.read`, `player.read` and `player.control`. The native executable still has your account's OS access.

### Local add-on catalog

Run `amp-addon serve-index <folder>` in a dedicated test folder containing index.json, an optional index.json.minisig and the packages. Open http://127.0.0.1:18791/index.json on the same machine. Use flat package URLs such as http://127.0.0.1:18791/example.ampaddon in the index. Stop with Ctrl+C.

The server streams the files unchanged. It does not sign or verify them. Only use a directory you control and keep it unchanged during the test. Any local client can read those files. Subdirectories, links and unrelated files are excluded.

### Resolved skin CSS

The skins engine belongs to Settings in every edition. Both methods accept LocalUi only and have a 5,000 ms deadline.

- `skins.set_resolved {device, mode, tokens}` saves a device-specific object and returns null. Mode is dark or light. Token keys come from the skin contract. Values must be nonempty, at most 64 ASCII characters and contain only letters, digits, whitespace and `#(),.%-_`. URL functions are forbidden. Omit complex CSS values that fail these rules. Changing the stored set emits `skins.changed {device, mode}`. Identical submissions are silent.
- `skins.css {device}` returns a CSS string with the stored declarations or Modern black defaults. The loopback server exposes it at `/_amp/skin.css?device=this`. The companion `/_amp/kit.css` includes default tokens and button styles without external font imports.

This first slice leaves the existing UI theme fallback active. Package import, selection and forwarding from the UI still need the rest of the skins API.

### App updates in Manage add-ons

Windows desktop and Android Full and Lite use the following LocalUi-only methods. The manager routes them through Core to the updater. Installed add-ons still use `addons.update {id}`. App updates never accept an ID, URL, path or command from the caller.

| Method | Params | Result | Timeout |
| --- | --- | --- | --- |
| addons.app_status | {} | installed, edition, channel, available, catalog_status (desktop and server) | 6 s |
| addons.app_set_channel | {channel} | null | 6 s |
| addons.app_check | {} | Update or null | 26 s |
| addons.app_install | {tag} | null after handoff for local confirmation | 331 s |

Use the updater events below for progress. Android selects only the matching signed Full or Lite APK. The host verifies the GitHub release digest and checks the package, signing identity and higher version code before requesting Android confirmation. Android lists installed add-on services with API 1 in the v2 add-on namespace. Service control and desktop package installation are unavailable on Android.

### Updater compatibility methods

Windows x64 Lite and Full release builds check the public GitHub feed on launch. Debug builds and AMP_TEST_PROFILE sessions skip automatic checks. The host asks before downloading and again before closing the app to install. Declining discards the temporary download. The installer is unsigned. Its byte count and SHA-256 must match the GitHub asset, which protects against corrupted downloads but relies on GitHub and repository publisher access.

Updater methods accept LocalUi and the addons engine only. No caller supplies a download URL, path or installer arguments.

| Method | Params | Result | Timeout |
|---|---|---|---|
| updater.status | {} | installed version, edition, channel, available Update or null | 5 s |
| updater.set_channel | {channel} | null. Stable excludes prereleases. Alpha includes eligible prereleases and stable promotions. | 5 s |
| updater.check | {} | Update or null | 25 s |
| updater.install | {tag} | null once the verified installer is ready for local confirmation. Requires a matching result from check. | 330 s |

Update contains tag, filename in name, size in bytes, sha256 and release notes in notes. Events are updater.available with the Update and updater.progress with tag and pct. The last confirmation closes the app and launches the matching NSIS installer with update, passive and relaunch flags after engine shutdown. Add-ons and server binaries are outside this flow.

### Official catalog preview

`addons.catalog {}` accepts LocalUi only with a 25,000 ms timeout. It returns `{addons, cached, warning}`. Entries include the published ID, name, version, minimum app version, providers, permissions, package size and per-platform release assets. This endpoint never starts or installs a program. With a configured public key, the manager also refreshes in the background when the verified cache reaches 24 hours old or is missing. A failed background attempt waits a day before retrying. Manual checks remain available.

The desktop and server fetch the official GitHub release index and its detached minisign signature on demand. The host verifies the raw bytes before reading the JSON. Offline fallback rechecks the signed cache using the current embedded public key. Invalid responses leave the cache untouched. Without a public key the result is empty with a warning. The desktop and server embed Pedro's Ed25519 verification key from addons/index.pub. Run cargo test -p amp-addons --lib published_catalog_round_trip -- --ignored --nocapture to check the live signature, platform packages and offline cache with a temporary profile. The private key stays outside the repository.

### Alpha 20

- playlists.get accepts optional offset and limit and returns total alongside song_ids. Manual paths and smart rules resolve against the in-memory Library index. Concurrent page reads are capped at eight per engine.
- podcasts.search accepts {query} and podcasts.suggested accepts {}. Both return up to 25 discovery results with title, author, artwork, feed_url and url. Local UI, 65 seconds. Suggestions cache for a day.
- Android asks for music access on folder browsing, adding or rescanning. addons.catalog reports published Android packages and distinguishes an empty catalog from a connection error.

### Library folder discovery

- LocalUi can call library.find_music {} with a 60 second timeout. It returns { folders: [{ path, songs, added }], partial }. At most 20 results, with counts capped at 999. Network drives have a null count. A partial result means the 30 second search budget expired.
- Desktop and Android expose pick_folder { title, start } through Tauri. Cancellation returns null. On Android the selection must be an external storage document tree and audio access must be granted.
- Add-on manifests, list and catalog rows support optional icon_letter with one or two uppercase ASCII letters or digits.

### DJ automation

dj.ai.resume {} returns the updated plan after a manual takeover. LocalUi or Engine, 120 seconds. It requires the previous song playing on exactly one active deck with no transition in progress. It preserves the queue without issuing play.

### Cast, Remote and Updates

- cast.set_volume {output, volume} accepts a gain from 0 to 1, saves it by output ID and returns the outputs list. LocalUi, five seconds. cast.outputs and cast.state include kind, volume and nullable note.
- remote.control_status {} reports on and last_connection (Unix milliseconds or null since start). LocalUi, five seconds. session_status includes started for live sessions. Standalone waiting requests carry via (qr or discord), at in Unix milliseconds and nullable fit.
- addons.list supplies update with version, notes and new_permissions for update_ready rows. Other rows have null. Only signed catalog data can create an update offer.

### Song visibility (#139)

`library.folder_visibility {}` returns `{folders:[{path,visibility}]}` for every registered folder. The value is `public`, `unlisted`, `private`, or null for an inherited setting. Only LocalUi can call it. The timeout is 5 seconds. Set a folder override with `library.set_visibility {folder,visibility}`. Private folders are excluded from backup.

`library.songs` rows and `library.song` include nullable `analysis_error` and `analysis_error_code`. Show the message directly. The code is one of `unreadable`, `decode`, `timeout`, `changed`, or `internal`. Successful analysis clears both fields. Retry with `genius.analyze {ids:[id]}`. A failed optional enrichment step does not discard a valid analysis.

Local UI only, 5 seconds per call. `library.visibility_default {}` returns `{visibility}` (initially `unlisted`). `library.set_visibility_default {visibility}` accepts `public`, `unlisted`, or `private` and returns the selected value. `library.set_visibility {ids, visibility}` accepts 1–20,000 local IDs and also allows null to inherit the default. It returns `{changed}` and announces `library.changed` once with `ids` and `changed` after a successful change. A default change invalidates the whole view. Song rows show each override or null.

The paired catalog, existence check and stream exclude private tracks. Partner and circle endpoints and forwarding remote edits to the owning device are pending. Changing a setting cannot recall previously downloaded files.

### LAN controller devices (#116)

Local UI uses server.set_lan with {on:boolean} on a host. Enable only on a trusted private subnet. Any device there may pair while enabled, and the first paired controller to claim an unset admin password becomes admin. The listener uses port 18791 unless configured otherwise. On the client, server.discover takes no parameters and returns name, address, fingerprint and version per server after a three-second browse (four-second deadline outside Android). Android allows 130 seconds for discovery including the permission dialog. On Android 17 and later when targeting API 37 or higher, server.discover, server.pair_lan and server.connect wait for Local network access before contacting the LAN. Refusal returns denied. server.pair_lan accepts a discovered address and fingerprint, verifies the pinned TLS connection and registers the device key. server.unpair takes no parameters and revokes the device before clearing the active local pairing. Codes remain for partner connections.

Signed LAN controllers call server.control with engine, method and params. Password fallback remains for existing partner connections. server.admin_claim and server.admin_unlock take a password. Unlock grants access until host restart, role change or revocation. server.admin takes engine, method and params for permitted settings, folders, backups, devices and add-on actions. server.set_role takes device and role (control or admin). Device list entries include name, role and last_seen. Remote status includes name, admin_set and admin. These methods use the existing 130-second server deadline except discovery outside Android.
### Launcher QR pairing (#200)

`server.launcher_status` includes the display name in `server_name`. On the server host, `server.set_launcher {name}` trims the name (1–40 characters) and updates the LAN advertisement. The loopback UI stays first in addresses. When LAN access is enabled the next three entries are pairing links by slug, IP and .local hostname. Each includes the full SHA-256 fingerprint of the TLS certificate as 64 hexadecimal digits in `fp`. These are pairing links for AMP Verse. The web player address awaits HTTPS hosting (#132).

On Android, subscribe to `host.pair_link` before invoking Tauri `take_pair_link` once. The native Android prompt requires confirmation before delivery. Both a fresh launch and an existing activity use the same event data. Public links carry `{link:string,host:string,port:number|null,fp:string|null}`. A missing port means a name slug. A missing fingerprint means an unpinned link. Private invitations carry `{link:string,address:string}` and must never be logged. The client forwards confirmed links to `server.connect`, which validates the target again. Invalid links return `{error:string}` without starting a connection.

Call `server.resolve_pair_link` with the unchanged payload (client LocalUi, 130 s deadline including the Android network permission prompt, up to 5 s of discovery). It returns a list of `{name,address,fingerprint,version}` candidates. Show a name and address picker for multiple matches. Display the API message on no match or a fingerprint mismatch. Do not fall back to an unpinned retry. After confirmation pass only the selected `{address,fingerprint}` to `server.pair_lan`. It checks the LAN, discovery cache and TLS peer before sending credentials. Existing Remote discovery and media grants are independent.

### Controller media access

Only the server host's LocalUi can call `server.set_controller_media {device, on}` (Grant, 130 s). Use the exact device ID from `server.devices`. Success returns null. A client, network admin, partner, unknown or revoked device cannot issue or receive this grant. New and existing LAN controllers have `devices[].media_access` by default. Anyone who can pair on the subnet can browse and download shared songs. Explicit denials survive restarts and promotion to admin. The grant persists across restarts. Setting on to false blocks subsequent pages and chunks while retaining playback control. Revoking a device clears the grant. Partner access remains independent.

A granted controller may request signed LAN `sync` (shared catalog only, without remote address settings) and `stream` (up to 256 KiB per request). Library sharing rules still apply. Playback on the server via `server.control` stays separate. To play on the client, page through `server.auto_catalog {offset:0}`, carrying the returned source and revision on later pages. Queue `server:<source>:<song id>` IDs via the local Player and play the chosen queue index.

### Skipping songs (#159)

Local UI can set `library.set_skip {ids, skip}` for 1–20,000 local song IDs. The engine validates the entire batch before committing, returns `{changed}`, and announces one `library.changed` with affected IDs if a value changed. The `library.songs` skip filter is optional. False returns playable rows, true returns skipped rows. Omit it to browse both. Results and paired catalog pages contain a boolean skip flag.

Player calls `library.skipped {ids}` through Core when building a queue. `player.set_queue {ids,start,source}` accepts optional source. Use single for explicit playback of an individual song, including a skipped song. Other values or an omitted source filter skipped IDs and adjust start. Smart playlist selection and crate matching also exclude skipped IDs. A change applies to subsequently built queues.

### Podcast ad skipping (#175)

Time values are seconds. Skipping starts off globally. Each show inherits the global setting until explicitly overridden. Unknown setting fields return `bad_params`.

| Method | Params | Result | Origin | Timeout |
| --- | --- | --- | --- | --- |
| podcasts.settings | {} | {skip_ads: boolean} | LocalUi | 5 s |
| podcasts.set_settings | {skip_ads?: boolean} | null | LocalUi | 5 s |
| podcasts.show_settings | {id} | {skip_ads: "default" or "on" or "off"} | LocalUi | 5 s |
| podcasts.set_show_settings | {id, skip_ads?: "default" or "on" or "off"} | null | LocalUi | 5 s |
| podcasts.ad_segments | {episode} | [{start,end,source,confidence}] | LocalUi | 3600 s |
| podcasts.analysis_done | {episode,analysis} | null | Engine podcasts | 5 s |
| podcasts.transcript_ready | {episode,sha256,cues: [{start,text,topic_shift?}]}. A topic_shift marker may omit text. Adjacent cues can complete phrases within eight seconds. | null | Bookshelf engine or official Bookshelf with podcasts.transcript | 5 s |
| podcasts.set_progress | {episode,seconds} | null | LocalUi or Engine player | 5 s |
| player.set_skip_segments | {episode?,segments: [{start,end,confidence}]} | null | Engine podcasts | 60 s |

Podcasts caches a file before playback. A background job reads it without editing the audio. The file digest invalidates stale results even for equal-length replacements. Chapter markers (chapters, 0.95) take priority over repeated audio in the same show (repeat, 0.8), then sponsor cues (transcript, 0.7). Bookshelf can supply up to 10,000 timed cues after file analysis. Automatic Bookshelf transcription of podcast episodes is not connected yet. Only the inferred ranges are stored.

Skipping defaults to off. Show settings can override the global switch. An explicit ID3 chapter end takes precedence over the next chapter start. Player skips segments of 10–180 seconds at confidence 0.7 or greater and retains the playback speed. After a jump it saves the new position and emits `player.skipped {start,end,reason:"ad"}`. Undo calls `player.seek {seconds:start}` to play that segment normally for the rest of this play, even if background analysis revises its boundaries.

## Open With

The local app receives the initial selection once via Tauri command `take_opened_file`. Subsequent selections arrive as `host.open_file` on the api channel. Each selection has `mode` (player, preview or dj), `name` and a local `path`. On Android the path references a retained descriptor. Never persist or sync this path. DJ uses a duplicate descriptor passed through Binder.

| LocalUi method | Params | Reply | Timeout |
| --- | --- | --- | --- |
| player.play_file | path | null | 60 s |
| player.preview | path | null | 60 s |
| player.preview_control | action (pause, resume or seek), seconds for seek | null | 5 s |
| player.preview_stop | resume_main (boolean) | null | 5 s |
| dj.load_file | path, deck (empty, A or B) | deck (A or B) in an object | 120 s |

Play replaces the queue with one ephemeral file ID and sends title and artist on player.state. Preview keeps the queue and frame position, announces player.preview with state, seconds and duration every 250 ms and when stopped, and resumes previously active playback on completion. DJ chooses an empty deck first, then a stopped off-air deck. If neither is available the automatic choice returns busy. These methods do not register files in Library.

## Android Auto (#174)

`library.auto_page {offset, limit}` is a LocalUi-only projection for the car browser, using the default five-second timeout. The result contains `total` and `songs` with id, title, artist, album and skip. No paths or image payloads are returned. The host sorts once per refresh and exposes at most 50 entries per MediaBrowser page.

`player.set_speed {rate}` also applies to downloaded podcast episodes and survives seeking within the same episode. The supported range is 0.5–3. The Android Auto action cycles through 1, 1.25, 1.5 and 2.

Read the optional boolean `resume_on_connect` with `core.settings.get {"engine":"auto"}`. When absent, books and podcasts resume by default and music waits for Play. Preserve unrelated keys on save. The car browser uses content URIs for artwork and preserves the source tab in hierarchical media IDs and metadata. Queued tracks inherit their source browse parent. The media service can resolve saved folder and show IDs after a cold start or catalog eviction. A show voice match selects a playable episode with spoken controls and a Podcasts parent. The car host controls how it displays tabs and restores navigation.

The Android build stages `AutoBrowserTest` under androidTest and a private fake media service under debug. Use an isolated emulator for instrumentation and DHU. Release builds exclude the fake service. The catalog fixture uses a generated list and a fake Core and can run on a JVM with org.json and assertions enabled.

### Paired audio from Android Auto

`server.auto_catalog {offset, revision?, source?}` is a LocalUi-only client operation. A signed sync probes the paired server with a three-second network deadline. It returns a catalog page with a locally derived source ID tied to the pinned certificate. Use Library's cached pages only for the same revision and server. If the server cannot be reached, browse the phone's own library.

`player.play` and queue methods also accept an ID in the form `server:<source>:<song-id>`. The player opens a seekable stream from Core via `server.stream_read {source,id,offset}`. Only the Player engine may call it. The reply contains offset, total length and at most 256 KiB of audio as Base64. The decoder retains one compressed chunk and a bounded PCM read-ahead buffer. It creates no file on the phone. Queued streams advance via `player.advance_stream {song,index}`, a private self-call that checks the stopped stream still matches. Playback of a stale ID fails after switching servers.

### Installation and first run (#179, #181)

- `core.setup_status {}` returns `{done: boolean}`. `core.set_setup_done {}` persists completion and returns null. LocalUi only, 5 s. Existing profiles with folders count as configured. Servers also require a local admin credential.
- `library.home {}` returns `{path,free_bytes,same_drive_as}`. The first folder is the default. Free space is null when unavailable. `library.set_home {path}` verifies write access with a disposable probe, stores a preference and returns null. Both accept LocalUi and authenticated server admin requests via the Server engine, 5 s. Existing audio and per-root metadata stay in place.
- On the server, `server.admin_claim {password}` from LocalUi sets the first admin password only (130 s). The controller path retains LAN and signed-device checks. `remote.enable_control {password}` uses the same new password policy, LocalUi only. Both return null.
- The Windows installer sends the folders, home, network choice and password to `--setup` over an anonymous UTF-16LE stdin pipe. Silent installs and upgrades defer to first run. Private desktop setup and Lite omit the password. The server applies its LAN switch. Desktop stores the preference for future hosting, without enabling Companion.

## Server launcher (#177)

Only the local UI of the server host can request these methods. The ordinary admin UI remains on loopback. Network access uses the authenticated TLS pairing listener, separate from the admin HTTP port. An ampverse:// address identifies the pairing endpoint, not a browser page. The LAN web player is tracked in #132.

- server.launcher_status {} returns state, message, version, uptime_s, songs, devices, addresses [{label,url}], lan_enabled, port, start_with_os and update {available,version}. The device count uses non-revoked partners seen in the last 60 seconds because partner requests use short connections.
- server.set_launcher {start_with_os?,lan_enabled?,port?} returns the updated status. The port must be between 1024 and 65535. A busy port leaves the running listener intact.
- server.launcher announces status changes. Both methods use the server default timeout of 130 seconds.
- The launcher window accepts restart_server, open_logs, open_in_browser {url}, hide_launcher and quit. The browser command only opens the local server UI, and a hide_launcher {probe:true} call is a no-op.

On Windows use --background for a hidden launcher or --console for console diagnostics. AMP_CONSOLE=1 also enables console logging. The current UTC log is logs/server.log. Daily archives use server.YYYY-MM-DD.log, retained for seven days including today. Linux builds for desktop sessions can opt into the GTK tray with --features linux-tray. The ordinary Linux package runs headless without GTK.
On paired clients, server.remote_status refreshes admin_set over signed, pinned LAN requests at most once every 30 seconds. Offline or older servers retain the last known value. The flag is informational and grants no admin access.

### Paired music catalog (Alpha 34)

After startup, pairing or admin authentication, Server tells Library to refresh the paired catalog through Core. The existing media grant is required on each page and stream read. Local UI calls to `library.songs` include searchable server rows. The `on` list contains This phone on Android, This PC on desktop or the server name. Server-only rows have an empty path. Pass their opaque id unchanged to Player. The server certificate pin scopes playback. Local files take precedence when their SHA-256 matches. `library.stats` counts unique songs and includes the connected server once a catalog finishes. Analysis waiting counts remain local. `library.changed` signals clients to reload after sync or unpair. Internal attach_catalog, publish_catalog and publish_copies calls accept only Server or Library as appropriate. Shared catalog pages never re-export a paired library.

### Bookshelf folder ownership (#206)

The official Bookshelf add-on exposes three folder methods with a default five-second timeout.

- Local UI calls `bookshelf.add_folder {path}` with an absolute directory and gets `{job}`. The root is saved before scanning. Repeating it refreshes the scan.
- Local UI and Library call `bookshelf.folders {}` to get a list of absolute paths. The `bookshelf.folders` event carries `{paths: string[]}` at startup and on changes.
- Local UI calls `bookshelf.remove_folder {path}` and gets `{removed: number}`. Books still owned by another scanned root remain. Source files stay untouched. Folder changes during scanning return Busy.

Library caches the roots in `book_roots.json` and filters the music index before search, playback, analysis and catalog export. Its internal `book_roots` method accepts only a request routed from Library. Disabling Bookshelf preserves its exclusions. Removing the add-on clears them. A file returns to the music index only if it also belongs to a music folder.

Earlier Bookshelf versions kept track paths without the selected parent folder. Migration uses the immediate parent of each known track. For older locked AAX records without a track path, add their folder again.

### Android Bookshelf folders

The Android host routes the existing `pick_folder` command with title `Add books` to the installed, signature-matched Bookshelf APK. Keep that command title stable. Android's system folder chooser runs under the add-on's identity. Selecting a local phone or SD card folder persists a read-only tree grant there, independent of the main app's music access. Both host and Bookshelf require this update.

Call `bookshelf.add_folder {path}` with the returned path. Android accepts a selected folder or a directory beneath it. For a moved or revoked folder choose Browse again. The scanner reads through the system document provider, including complete .mp3.download files. Playback opens one descriptor at a time for the requested range. No copy is made and no URI or descriptor is sent to Player. Removing the root releases its grant unless another selected subfolder relies on it. Existing tracks with legacy media access can still play. Third-party cloud document providers are outside this local picker.

### Bookshelf scan and reading tools (#204)

New books take series and volume from tags, sibling folders and numbered titles. Bookshelf keeps existing records and user edits during a rescan. `bookshelf.scan` adds `folders_done` and `folders_total`. The total increases as subfolders are discovered.

The following Local UI calls use the default five-second reply deadline.

- `bookshelf.list` skips unreadable records and still returns the ordinary array. An actual database failure remains an error. Skipped records stay in place. A local report, `Bookshelf-skipped.txt`, lives in the Bookshelf engine data folder when records are skipped.
- `bookshelf.issues {offset?,limit?}` (LocalUi, 5 seconds) returns `{total,items:[{id,title,file,reason}]}`. Offset starts at zero, limit defaults to 50 and accepts 1 through 100. Title and file name can be null. Display the record ID if neither is recoverable. The file field omits directory names. Unreadable audio files (including .mp3.download) and inaccessible folders persist in the issue list and skipped-record report across restarts. The next scan replaces the findings for its selected folder, and removing the folder clears its findings. A rescan can append newly readable tracks to the end of an unchanged, untranscribed book with generated file chapters. Edited chapters, existing listening progress and bookmarks stay intact.
- `bookshelf.settings {}` returns `{auto_transcribe: boolean}`. Desktop and server can call `bookshelf.set_auto_transcribe {on: boolean}` to update the Bookshelf setting `auto_transcribe`, which defaults to false. This queues newly scanned unlocked books only. The existing local speech worker and a model are required to complete those jobs.
- `bookshelf.find_chapters {id}` returns `{state: "running"}`. On completion `bookshelf.changed` includes `{id, chapters: "done" | "failed"}`. A single file is decoded in blocks to find pauses of at least two seconds. Multiple files produce one chapter per file. A concurrent chapter edit takes precedence over background results.
- `bookshelf.export {id, format, include?}` returns `{path}` on the machine running Bookshelf. TXT, Markdown and DOCX accept `format` values `txt`, `md`, and `docx`. Optional `include` booleans `transcript`, `notes`, `chapters` default to true. `srt` exports transcript subtitles only. Output goes under Downloads/AMP Verse/Bookshelf. PDF, summary generation and sending to Google Drive are outside this change.

### Paired in-app server view

From a paired LAN controller, call `server.ui_session {}` and pass its `{url, fingerprint}` to the native `open_server_ui` command with `name`. The fragment may change to another in-app route. Never save, log, or open the URL in a browser. The URL is useless without the separate proof held by the native client. Opening a new link invalidates the previous pending client handoff.

The server starts its dedicated LAN TLS listener at 18793 on demand, only when LAN access is enabled and the web host is installed. The pairing connection conveys a per-install constrained CA, server leaf pin and single-use proof. The native adapter validates the authority, address and SHA-256 leaf before each LAN HTTP and WSS connection. A 60-second ticket binds to the peer, IP and proof. Redemption redirects to the clean home URL with a 12-hour Secure HttpOnly SameSite=Strict cookie held inside Rust. Revoking or changing the device role invalidates its tickets and sessions. Disabling LAN closes the listener.

Native windows reach a per-view loopback adapter with a one-time launch URL. Local app commands are disabled there. The adapter forwards no credentials from the browser and sends no pairing credentials back to it. Settings and management calls are denied by default. The web socket forwards subscribed player, library, playlists, decks and DJ plan/request updates only. Server management and native host events never enter the view. An admin session can use the allowlisted settings, folder and backup operations with the existing admin checks. Add-on installs, arbitrary file input, shell control and local server lifecycle calls are unavailable. The standalone PWA pairing, setup pages and media endpoints remain separate #132 work.

The paired server view requires an active unlock on the current server process to issue or dispatch admin calls. A restart always clears that authority. Settings access in the view is limited to UI and Player. Library totals and pages cover shared songs only. Library change announcements carry no IDs and trigger a fresh filtered read. A view close drops its loopback listener, terminates its WebSocket and sends a pinned session deletion. A page reload or a dropped WebSocket can reconnect within the same native view. Reconnection never extends the original 12-hour expiry. If deletion cannot be delivered, the same hard limit applies. Paired playback sessions can also manage the DJ request queue through the same Remote controller checks. An actively unlocked administrator can list installed add-ons and check app updates. Installation stays local.

### Desktop Server in Add-ons (#213)

Desktop Lite and Full add a local Server card to `addons.catalog` using the desktop version, icon S and zero additional download bytes. The add-on uses this desktop’s existing Core and Library. The separately installed Windows tray server has a different profile and lifecycle. Its presence does not mean this desktop shares its own library. Android and standalone Server omit this card. A legacy Windows installer entry in the signed index is replaced on desktop.

For this card only, ignore the base server client in `core.manifest` when checking whether the add-on is installed. Use `addons.list` instead. A client that can connect to another server is not necessarily hosting. Offer Get when absent. Inspect and install `server`, grant the approved `net.lan`, `files` and `library.read` permissions individually, then enable only on request. If installed and disabled, show its permission switches and Enable. Removing any required permission turns sharing off. Server updates with the desktop.

When running, Open calls `addons.open_server {}` from the local UI. The desktop opens or focuses one local `#/launcher` window and returns null. Opening never installs Server, grants permissions, or turns LAN access on. Disabling Server closes the launcher. This window can use only server launcher settings, device pairing, web pairing, and the library scan indicator. It cannot issue general app commands. Shared song totals come from Library. Hide standalone tray, port, startup and browser-launch actions on the desktop launcher.

A published app tag triggers the Add-on packages workflow. For a draft, rerun with the matching release_tag after uploading the Windows Server setup asset. Each package uses the app version in its filename and its staged manifest. The unsigned-catalog artifact binds the exact installer size and SHA-256 to that release. The workflow cannot sign or change the live catalog. For the existing offline publishing and signing steps, set AMP_RELEASE_TAG to the same full app tag in the release checkout. Publish the matching platform packages before signing. The signed index is the source of trust for the installer, independent of Windows Authenticode.

### Explicit offline songs and mixed playlists

Only LocalUi may call these methods (five-second request deadline).

- `library.download {id}` takes a paired Library row ID (`server:<pin>:<song>`). Returns `{"state":"downloading"}` or `{"state":"done"}`. One explicit song at a time, up to 2 GiB. Other songs return `busy`. Repeat the call after an interruption to resume. Ordinary playback streams without saving files.
- `library.downloads {}` returns `{"ids":["server:…"],"active":null}` with completed IDs and the active ID, if any. `library.remove_download {id}` removes the local copy or partial download and returns `{"removed":true}` for a previously completed copy. It leaves the server file and playlist membership untouched.
- `library.download` announces `{id,state,got,size}` in bytes, with states `downloading`, `done`, or `failed`. Refresh after `library.changed`. Saved rows include the local device in `on`. Use the same ID for Player, including offline seeks.
- Engine-only calls use Core. Library asks Player for `download_chunk {source,id,offset}` (60 seconds) using the existing pinned stream protocol. Player asks Library for `download_path {id}` (five seconds, private path or null). Only Library itself may send `download_finished {id,track,ok}` (five seconds). Audio is published under the Library profile after size and SHA-256 verification.
- Manual `playlists.add` accepts scoped server IDs mixed with local IDs. The local track array remains paths only. Optional `_amp_server_songs` stores ordered [zero-based position, scoped ID] pairs. With no music folders, create a manual list without a folder to use app storage. File-path export rejects mixed lists because a paired ID isn't a portable file.

### LAN pairing in Alpha 38

On the server, local launcher_status reports require_lan_code (default false). Local set_launcher accepts the same boolean. Turning it on requires a private invitation for new app clients and a browser code for new web sessions. Existing devices keep their grants. With it off, any device on the same private subnet can pair and download the library. Routed pairing still requires verification.

Android Pair server accepts IP:port, an ampverse:// short address, or an invitation. The app asks for confirmation and passes the link to server.connect. A plain IP uses first-use trust on the local subnet. A short name or local device ID uses LAN discovery. Short addresses cannot replace a saved server identity. Full invitation links keep their pin and single-use code.



### Staged downloads

The local host writes a new audio file under the Library engine’s inbox and calls `library.receive_download {path}` with its filename only (LocalUi, 120 seconds). The reply is `{id,pending:true}`. A durable queue submits desktop downloads to Genius. Android waits for a paired server and Wi-Fi, then calls `server.upload_song` with the local ID, content SHA-256 and paired server fingerprint. This engine-only form checks the inbox path and hash. The existing local UI form still accepts a song ID.

Internal `server.upload_result {source,song_id,id}` (Library only, 130 seconds) returns the server fingerprint, song ID and analysis fields. Internal `library.inbox_update` (Library only, 120 seconds) records the receipt, checks completed analysis and rechecks the local file before applying it. Only manual or high-confidence online tags with artist and title enable organizing. Pending entries retry every 30 seconds.

### Personal paired Bookshelf (#209)

Bookshelf uses the signed server pairing with media access. This gives personal devices access to the server's unlocked books including those marked private for social sharing. Device revocations and explicit media denials apply. Guests, partners, circles and Companion have no route here. Local file paths, transcripts, private notes and bookmark quotes stay on the source device. Last position and bookmark times are separated by paired device in the profile's database.

- `bookshelf.server_list {}` returns null without a pairing, otherwise `{name,books}` with offline status, got and size. On the server the internal `share` route returns at most 12 items per page. Local permission library.read is required for the client add-on. Android transfers large list and server_list replies internally in bounded Binder messages (up to 32 MiB combined) and returns the same single result to the screen. Reopen Bookshelf after installing the updated service APK and host. Offline copies stay private to Bookshelf and never register as selected folders. Removing an offline book from the shelf resets its download status and retains the cached media for reuse. Server browsing uses the size captured at scan time when available. Track details and downloads verify current metadata.
- `bookshelf.play {id,from_server:true,from?}` streams chapters through Player using signed range reads of at most 256 KiB. An explicit start in seconds overrides saved progress. Streaming uses the newer position from this pairing or its pending local update, with the same five-second rewind after ten minutes as local playback. Local playback still works from a completed copy.
- `bookshelf.download {id}` and `download_series {series}` return `{queued}` after a shelf refresh. One transfer at a time writes under Bookshelf app storage. Each queued book checks free space for the remaining bytes before fetching audio. After interruption, retry the same ID or series. Completed books are skipped and unchanged tracks resume at their stored byte count. A blank series is refused. Completed paired downloads also expose `offline:"done"`, `size` and `got` in local `list` rows and `get.book`, including after restart without a server connection. `bookshelf.download` announces ID, state, got and size.
- `bookshelf.set_download_on_mobile_data {on}` opts into mobile data on Android. Wi-Fi is the default. The mobile data preference applies to downloads only.

### Library file organization (#255)

These Library methods require LocalUi. Each kind (`music`, `videos`, `mixes`, `books`) starts in `leave` mode with `library` tags. Identification corrections live in the profile SQLite database under the stable song id. A rescan overlays them on the file metadata. Explicit manual edits take precedence. Existing analysis data still uses preparation files.

| Method | Input | Reply | Deadline |
| --- | --- | --- | --- |
| `organize_rules` | {} | Four kind records plus presets | 5 s |
| `set_organize_rules` | Partial records keyed by kind | Updated rules and presets | 300 s |
| `organize_preview` | kind, optional pattern, mode, root, tags, fill_missing, fix_case, strip_junk, limit (default 20, max 100) | examples with from, to, from_path, to_path, tag_changes, plus conflict, unknown_tags and skipped counts | 300 s |
| `organize_plan` | kind, scope (all, folder or ids), corresponding folder or ids | job, moves, unchanged, conflicts, bytes, skipped | 300 s |
| `organize_run` | job returned by plan | job, followed by library.organize announcements | 5 s |
| `tag_proposals` | offset, limit (default 50, max 1000) | Array of id, title, field, from, to, source and confidence | 5 s |
| `tag_apply` | ids or all=true and accept boolean | reviewed count of fields | 5 s |

Rules include `mode` (leave, rename, sort, copy), `tags` (library, write, ask), `root` (folder or null), `pattern`, `on`, `fill_missing`, `fix_case`, `strip_junk` and `artwork` (keep, add_missing, replace). The on switch governs automatic sorting. A manual plan uses the saved mode. Rename stays in the current directory. Copy retains the source. Sort publishes the verified destination before removing the source. The profile journal records completed items for batch undo through Genius. The private Library self-call `organize_step` takes job and index with a 600 s deadline. `library.organize` carries job, done, total, state, current and cumulative skipped and failed counts after each step.

Bookshelf supports manual desktop and server book organization through the Library planner. Choose an existing Bookshelf folder as the books root. A null root keeps each book in its own shelf root so the music home stays separate. Leave mode is the default. A multi-file book uses one folder, preserving its track names. A duplicate destination gets a numbered suffix. Groups containing unrelated files, locked books, unregistered destinations, active playback, and scans cannot be moved. Existing IDs and chapter, progress and bookmark data survive sorting. Only Library can request `bookshelf.organize_transfer {job,entry,undo}` from the desktop add-on through Core (540 s deadline). A successful transfer returns `{moved:true}`. A receipt records SHA-256 per track and allows a repeated request to complete source cleanup. If publication stops before the index update, retry the same job. Bookshelf checks the saved operation, file identity and audio digest, reuses verified outputs and stages missing tracks again. An unrelated or changed destination stops the retry even when the replacement contains identical bytes. Filesystems without stable file IDs may require manual conflict resolution. Undo refuses changed audio. Android and older Bookshelf add-ons remain preview-only.

For a move or copy between music roots, Library verifies the song’s referenced artwork against its SHA-256 content ID and keeps one matching blob in the destination artwork store. A missing or corrupt referenced image with no usable destination copy stops that item before deleting its original. The same checks apply to pending publication recovery. A shared artwork blob can remain after an interrupted job or undo. Library leaves adjacent cover images, lyrics and other directory-level sidecars untouched because they can belong to several recordings.

Current limits include no artwork replacement and manual runs for cross-root or copy organization. Active, unknown-playback and unsupported items must stay in place. Retry the latest journal job to resume a batch. Music receipts bind the original and published files to volume and file IDs, SHA-256 and preparation revisions. If publication was journaled but source cleanup was interrupted, retry verifies both files and the song ID before retiring the source. Copy mode keeps the original. Undo refuses an unrelated replacement even with identical audio. Copy undo also refuses to discard later preparation edits. If receipt creation fails the original remains and the verified new audio file is rolled back. Earlier music receipts without recorded file identities cannot authorize deletion. Filesystems without stable identities can require manual conflict resolution. Partial files cannot resume mid-byte. For new forward music jobs, Library writes a pending record before publishing audio. If interrupted before receipt creation, retry the same job through organize_run. A missing output is staged again. An existing output must match the recorded file identity and hash. Recovery completes missing preparation data only if the prior metadata revision is unchanged. Already saved cues and tags must match the original. Changed files or cues stop recovery, and unresolved pending entries block batch undo. Crashes before publication can still leave temporary audio files. Recovery leaves those files alone. Older unclaimed outputs without a pending record require manual inspection.

### Visibility and nested playlists (#57, #129)

The local Library methods `default_visibility {}` and `visibility_summary {}` return the current default and counts by effective song visibility. `set_default_visibility {visibility}` uses the same policy as `set_visibility_default`. The default is unlisted. Use `set_visibility` with one selector (`ids`, a registered `folder`, or `playlist` containing any regular, smart or crate ID) and a visibility value. Null removes that override. Song overrides precede the registered folder, then the default. Lists use their own override or the default.

Only Playlists can call `library.playlist_access {public_only,lists,songs}`. It returns allowed IDs, preserving order. Unknown song IDs are omitted. Server list/get/play use home access. Remote and Discord guest calls use public-only access. Both the container and its members must pass. Shared details omit folder paths, smart filters and hidden counts. Internal server-only `library.partner_catalog` and `library.circle_catalog` take offset and limit (1–100). Partner rows for unlisted songs have only ID, title, artist and request status.

`playlists.create_crate {name,folder?}` returns a summary with kind crate. Use `add` for direct songs or `crate_add_playlist {id,playlist_id,position?}` for a live regular or smart source. Nested crates are rejected. Existing rename, delete, remove and move operate on entries. Get and play expand and deduplicate in entry order. `crate_settings {id,play_limit?,auto_reset?}` stores limits (1–99) and reset preference. `crate_reset {id}` clears counts. Automatic player completion and reset integration remains pending.
Local UI can call `playlists.replace_song {id,position,song_id}` (120 s) to replace a single zero-based song slot in a regular playlist or crate and receive `{id}`. The write preserves duplicates and emits `playlists.changed`. Smart rules and nested playlist entries cannot be replaced this way.
Only Server can resolve `library.partner_song {id}`. It returns the local song record for public tracks only. The server must never forward local paths or the raw record to the peer.

## Circles local playlist API (#58 and #252)

The server crate registers `circles` on the standalone server and desktop with hosting support. Check the manifest before offering these actions. This is the local database and preview stage. A row in this feed has not been sent to another server. There is no contact discovery, partner grant, remote delivery, private GitHub access, Discord relay, signing, member invitation or package installation in these methods. Hide invitation, join, external publication and automatic sync actions until a transport is available. Do not display a last sync when it is null.

All calls below require LocalUi with a 120-second deadline. A change to circle settings or shares announces `circles.changed {id}`. Member IDs and item IDs are opaque. Never substitute a partner, device or filesystem ID for a circle item.

| Method | Input | Output |
|---|---|---|
| circles.list | {} | Circle[] |
| circles.create | {name} | Circle with transport database, one local member and every share switch off |
| circles.set | {id,share} | Updated Circle. Send all six boolean fields from CircleShare. Only lists can be enabled in this stage. Turning lists off withdraws all references. |
| circles.leave | {id} | {}. Removes this local circle and its shares. Private imports remain local. |
| playlists.share_to_circle | {playlist,circle} | {item,entries}. Equivalent to circles.share_playlist {id:circle,playlist}. Stages an opted-in public playlist. Repeating it reuses the same item. |
| circles.feed | {id,offset,limit} | {items:CircleFeedItem[],total}. Page size 1 to 50. |
| circles.playlist | {id,item} | {id,name,visibility:"public",updated,songs:[{audio_hash,title,artist,duration_ms}]}. A 16-digit hex string preserves the full hash. |
| circles.withdraw | {id,item} | {}. Stops including that list in the feed. |
| circles.import | {item} | {playlist,matched,missing}. Creates a local read-only snapshot, never starts a download. Repetition keeps the original references. |

A circle stores at most 50 outgoing list references. Every preview and feed read rechecks public access to the list and every song through Core. Titles and artists have bounded text checks. Only public music with a recording hash and duration qualifies. Private or unlisted entries, unresolved source tracks, podcasts, books and non-audio files are omitted. There are no raw tags, filenames, album art, fingerprints, notes or media bytes in the projected playlist. Empty or withdrawn lists become unavailable. The first version supports 500 projected songs per list. Never treat this local projection as an authenticated incoming document.

The Playlists engine exposes circle snapshots only in the local list. For a `circle:` ID use `playlists.get` and render `entries` in index order. Each slot has `{index,reference,song}`. Null song means unresolved. The extra `entry_total` counts all references. The usual `song_ids` and `total` cover playable entries only. A unique matching public music hash and exact duration resolve a slot. A duplicate match stays unresolved. Playback uses the current local matches only. Removing an imported copy is allowed. The original references remain read-only. Manual version selection, Wanted and learning exchange remain pending.

Internal calls use only Core. Only Playlists may invoke circles.share_playlist on behalf of a local request. Only Circles may invoke library.circle_tracks and playlists.receive_circle. Only Playlists may invoke library.circle_matches. None of these grant partner access.

## Partner servers and playlist transfers

The following server calls require LocalUi on a hosting server. Their deadline is 130 seconds. Pairing uses separate pinned TLS identities and single-use invitations. A partner cannot administer or control the host, or write a playlist or file directly to it. Each side must enable network access. A server accepts up to four partners.

| Method | Parameters | Result |
| --- | --- | --- |
| `server.partner_invite` | `{}` | `{role,address,certificate,code,fingerprint,text,qr_svg}`. Pass the text or QR privately. |
| `server.partner_connect` | `{text}` or `{address,certificate,code,name?}` | `{role:"partner",id}` |
| `server.partners` | `{}` | Partner rows including id, name, sharing, receive_playlists, sync, online and last_seen. Treat an absent receive_playlists as false. |
| `server.partner_set` | `{id,name?,sharing?:"on" or "paused",receive_playlists?:boolean,tailscale?,sync?}` | null. Receiving confirmed playlists requires individual opt-in on each destination. |
| `server.partner_unpair` | `{id}` | null. Revokes the key and removes this pairing even if the other server is offline. |
| `server.partner_playlists` | `{id}` | Empty list when offline or when the peer does not publish a list. Confirmed offers use a separate private queue. |
| `server.copy_estimate` | `{partner,scope:{all:true}}` | `{songs,bytes,free_bytes,fits}` for public files deduplicated by SHA-256. |
| `server.playlist_targets` | `{}` | `[{id,name}]` of reachable, eligible, opted-in partners. |
| `server.send_playlist` | `{partner,playlist,confirm?}` | Preview returns `{playlist,name,matched,missing,skipped,bytes,confirm}`. Repeat the call with that confirm string for this destination. Success also includes `{id,state:"queued"}`. |

The source rechecks the pairing, permissions, list and file hashes before confirming. The recipient polls every 20 seconds for offers while receiving is enabled. It verifies each chunk and complete file, probes audio, and registers missing songs under the server's received-music directory using the existing upload and analysis pipeline. A local playlist crate retains the ordered song IDs and duplicates across folders. Confirmation queues a copy. Listen for `server.partners` with `{id,state:"copied",playlist}` or `{id,state:"retrying",name}` on the receiving server. Pairing and configuration changes also invalidate this topic.

The current limit is 500 visible slots per list and 256 MiB per file. Only public audio is eligible for transfer and matching. Private items are hidden before preview. Counts for matched and missing refer to unique files. Skipped counts visible but ineligible entries. The server upload pool has a 10 GiB limit alongside each partner's configured disk cap. A changed source requires a fresh preview.

`library.playlist_visibility {playlist}` is a LocalUi read returning `{visibility}` with the playlist override or library default. `library.circle_catalog` accepts an optional sizes array of at most 500 file sizes for public matching. `playlists.receive_partner {id,name,song_ids,partner,playlist}` accepts only the local Server engine and returns `{id}`. It remembers receipts even after local deletion.

### Forget a paired server
`server.unpair {}` (LocalUi, paired client) clears the saved peer, routes and session before attempting signed revocation over the pinned LAN endpoint. The network attempt is limited to two seconds. A reply of `{"revoked":false}` means the phone forgot the server but could not confirm server-side revocation. Revoke the old device entry on the server if necessary. Local music is untouched.

### Explicit away access renewal
`server.renew_access {}` (LocalUi on a paired client, 130000 ms) uses signed
`renew_start` and `renew_finish` messages with a single-use 60-second challenge.
Success returns `{"renewed":true}`. The server requires a current media grant and
an unrevoked device. Set `away_days` to 1–365 (default 7) or 0 to disable expiry.

## Partner screen follow-up (#252)

These methods require LocalUi on a hosting server and use a 130-second deadline. Partner network calls authenticate with an existing pinned partner identity. Personal-device invitations remain separate. `server.device_invite` returns `not_implemented` until there is a reachable, crawler-safe rendezvous.

- `server.partner_invite` includes `expires_at` in Unix milliseconds and the single-use partner invitation expires after 15 minutes. Personal pairing codes keep their previous lifetime.
- `server.partner_connect` and `server.partner_set` return the updated Partner. `server.partners` and these methods include the short fingerprint, availability, partner engine version, public counts, peer limits and revocation status. Offline peers can have unknown limits. `server.partner_unpair` returns an empty object, drops pending requests and grants, and cancels that partner's jobs. A status refresh announces `server.partner_status {id,online,last_seen}`.
- `server.partner_set {id,share?:{analysis,learn_from}}` stores preferences. Both default to false. Learning exchange stays disabled until Genius can emit anonymized examples, restrict song cues to matching permitted recordings, and accept inbound cues as suggestions with explicit review and undo (#256). It must never send paths or audio as learning data.
- `server.partner_playlists {id}` returns public summaries with id, name, kind, songs and bytes. Public playlists include only public members. `server.partner_catalog {id,offset,limit,query?}` returns songs, total and seq, paging up to 1,000 rows. The receiver matches recording fingerprints locally; titles alone never mark something present. Unlisted entries show only ID, title, artist and request status before the local match field is added.
- `server.access_ask {id,songs}` returns a request ID. The other server emits `server.access_request {request}` and the compatibility event `server.access`. `server.access_requests {}` lists pending requests. `server.access_answer {request,allow}` accepts once, always or no, then returns an empty object. A one-time grant allows one sequential read per song. The owner checks visibility on each range and refuses private music even if it was approved before.
- `server.copy_estimate` and `server.copy` accept either `{partner,scope:{all:true}}`, `{partner,scope:{playlists:[...]}}` or `{from,playlists?,songs?,folders?}`. Omitting filters on the new shape means all. An explicitly empty selection fails. Supply the opaque folder IDs from `server.partner_folders {id}`. This local host method returns `{id,name,songs,bytes}[]` for public folders containing public songs. Names are generated aliases. Handles are scoped to one authenticated partner. The API never exposes paths. Folder, playlist and song selections are combined and deduplicated. A missing or stale handle fails the request. `sync.mode=playlists` can mirror folders alone or alongside playlists. The estimate reports songs, bytes, already_have, other_version, free_bytes and fits. Copy accepts schedule now or window and returns a numeric job ID.
- `server.jobs {}` returns in-memory jobs. `server.job_control {job,action}` accepts pause, resume or cancel and returns the updated job. The current screen can also use `copy_pause`, `copy_resume` and `copy_cancel` with `{job}`. The worker publishes `server.job` with a TransferJob and `server.copy` with legacy progress at most twice per second per job. Transfers obey the configured local-time window if requested and cap the download speed. The current worker uses one authenticated source, verifies each piece and the full file, and registers it through the server audio upload pipeline. Pausing or waiting for a scheduled window preserves the verified prefix while the worker remains alive. A failed, busy or timed-out range is retried at its original offset up to three times, with fresh sharing and job checks each time. Refused access and invalid data stop the transfer. Progress counts accepted bytes, and the final piece enters verification before registration. A cancelled or failed worker drops its temporary file. Cross-phone orchestration and multi-source transfers remain pending.

Server copy and mirror jobs preserve their numeric ID, selection, window and paused state across process restarts. A local SQLite journal stores normalized requests and the current public track's complete nonfinal pieces. It stores no credentials, titles or filesystem paths. Startup checks the partner identity, sharing flag and any saved mirror schedule. A resumed worker runs the regular authenticated planner and current disk checks again. This refreshes collection membership and the whole-file SHA-256 before any saved piece is reused. Completed tracks are deduplicated by the normal planner, so totals after restart describe the remaining selection. Changed identity, disabled sharing, cancellation and terminal completion discard the journal entry. An unlisted song, a source without explicit public status and an inbound playlist offer never reuse stored pieces. Each saved piece is verified again, and a missing or damaged range is fetched anew. The final range always comes from the authorized source. Publication still requires a verified whole file and playable audio. Reassembly may temporarily need an additional copy of the current track.

### Opt-in partner mirrors

`server.partner_set {id,sync}` enables an additive mirror only for explicit `mode:"all"` or `mode:"playlists"` with a nonempty list of playlist IDs. Unselected folders or playlists never turn into a whole-library job. A host checks due schedules every 30 seconds. Mirror jobs use the same copy controls, storage cap, local-time window and verified download pipeline as manual jobs. The next due time persists across restarts. Completion schedules the next run after `every_days`; failure retries after 15 minutes. A cancelled run waits for its next interval. Disabling sync or changing its scope cancels the pending mirror. Unpairing and pausing stop partner transfers without deleting songs. The scheduler never propagates deletions. `server.partner_tick` is reserved for the server engine and cannot be invoked by a UI or partner.

### Read-only DJ export preview (#256)

LocalUi can preview a supported DJ software folder without saving changes to either library. One scan runs at a time. The most recent job and preview live in memory until replaced or the host stops.

| Method | Input | Result | Timeout |
|---|---|---|---|
| `library.dj_sources` | {} | Array with app, name, path, found, tracks, crates, playlists and cues. Checks each reader's default folder. | 120 s |
| `library.dj_scan` | app set to virtualdj, mixxx, serato, rekordbox, traktor or engine_dj and optional absolute export folder path (also accepts the export file for rekordbox, Traktor and Engine DJ) | job | 5 s |
| `library.dj_import_plan` | job | While scanning returns state scanning. Ready results include state ready, matched, unmatched, other_version, crates, playlists, cues, grids, bpm_key and up to ten example tracks. | 5 s |

The `engine_dj` reader detects Music/Engine Library/Database2/m.db. Close Engine DJ first. Pass the absolute path to Engine Library, Database2 or m.db. The reader only opens a temporary read-only SQLite snapshot, rejects a WAL or active journal, and treats paths relative to Engine Library as identifiers. Tracks supply titles, artists and BPM. PerformanceData supplies named quick cues in slots 1–8, independent loops in slots 9–16, RGB colors and grid markers in seconds using the export sample rate. The adjusted grid wins when present. The main cue uses slot 17 to keep both pad banks free. The adjusted offset wins, with the default used for a negative adjusted offset. An absent tail or two zero offsets are treated as unset. Playlist names include parent folders. Entries follow nextEntityId order, and a foreign database UUID never resolves against local track IDs. Empty leaf playlists retain their names and import into the sole configured music folder. With no folder or multiple folders the preview explains why they are skipped. Parent folders and nonempty playlists without a matched song do not create empty playlists.

Supported layouts use Track, PerformanceData, Information, Playlist and PlaylistEntity tables with the [Engine DJ Database2 conventions](https://support.denondj.com/en/support/solutions/articles/69000834165-engine-dj-v3-0-support-for-third-party-database-tools) and [documented binary layouts](https://github.com/haivala/dj-usb-tkit/blob/main/docs/ENGINE_DJ.md). Other schemas may be refused. Limits include a 512 MiB snapshot, 100,000 tracks, 4096 playlists, 200,000 entries, 32 folder levels, 1 MiB expanded per compressed field and a shared 128 MiB budget for decoded data and references. Invalid linked lists or malformed marker records fail preview before import.

The `rekordbox` reader detects `rekordbox.xml` under Music or Documents. Export XML from rekordbox first. The encrypted master.db is unsupported. The reader decodes file URLs, reads title, artist, tonality, BPM, TEMPO offsets, named POSITION_MARK cues and loops in seconds, RGB cue colors and playlists by TrackID or file URL.

The `traktor` reader detects the most recently modified `collection.nml` among Traktor version folders under Documents/Native Instruments. Select a specific file or its parent to override detection. It reads LOCATION and PRIMARYKEY paths, title, artist, TEMPO BPM, MUSICAL_KEY, CUE_V2 markers and playlist entries. START and LEN convert milliseconds to seconds. Grid markers contribute offsets and retain any assigned hot slot. Both readers convert zero-based hot slots to one-based slots, preserve unnumbered cues, and flatten nested playlist names with ` / ` while retaining track order and duplicates. Neither export supplies a reliable audio hash. Unmatched paths stay unmatched. Preview, conflict resolution, lock provenance and undo use the existing DJ import methods.

Both readers accept UTF-8 exports up to 64 MiB, one million XML nodes, 32 levels including the document node, 4096 bytes per attribute, 100,000 unique tracks, 200,000 markers (1024 cues per track) and 4096 playlists. Expanded playlist references have a separate 64 MiB budget counting path bytes plus 128 bytes each. Duplicate track identities or playlist names, DTDs, symlink inputs and malformed XML are rejected.

The VirtualDJ reader accepts UTF-8 database.xml, M3U and M3U8 selections, XML and VDJFolder lists under Playlists, MyLists and Folders. Filters return their explicit members with a note. The scan limits input to 128 MiB total, 4096 files and nested folder entries, depth eight and two million XML nodes per document. DTDs and symbolic links are refused.

Path matching normalizes Windows case, extended drive prefixes and mapped shares. A unique SHA-256 can match a renamed file when both sides provide one. A match using only an audio ID counts as another version and contributes no cues or grids. When a path points at a file with a different hash, the importer checks for a unique exact hash elsewhere before trying audio ID. With neither match it reports the conflicting version and omits the slot. An audio-only match can fill a collection slot but never receives imported metadata. Multiple exact aliases keep their collection slots and produce one metadata change per recording, preferring a populated row at the current path. No file names in export contents are opened. A matching title alone is insufficient. The preview reports conflicts per matched song with existing cues. SHA256 and AudioId attributes are optional and cannot be assumed to exist in a VirtualDJ export.

These previews do not apply imports, generate cue suggestions or send information to peers.

For `app: "mixxx"`, select the folder containing a closed mixxxdb.sqlite. Auto-detection uses the usual Mixxx local application data folder on Windows and macOS or ~/.mixxx on Linux. The reader refuses an active WAL or journal and opens a temporary copy in read-only mode. The database limit is 512 MiB. Previews include active library tracks, cue/loop times in seconds, labels, RGB colors, crates, playlists, BPM, key and recognized BeatGrid/BeatMap frame offsets. A missing or unrecognized beat blob yields no grid. One-based hot cue slots are shown for the first eight slots. The original database never receives a SQLite connection.

Format references are the [Mixxx database schema](https://github.com/mixxxdj/mixxx/blob/main/res/schema.xml), [cue types](https://github.com/mixxxdj/mixxx/blob/main/src/track/cueinfo.h) and [beat messages](https://github.com/mixxxdj/mixxx/blob/main/src/proto/beats.proto).

For `app: "serato"`, choose the _Serato_ folder containing database V2 or Subcrates. Automatic discovery checks the user's music folder. Select external volumes explicitly. The reader handles UTF-16BE track paths in legacy database and crate records and preserves crate order. It inspects MP3 tags only at exact matches in AMP Verse's existing library. It never opens a path supplied by a crate. Track examples can include Markers2 hot cues, loops, labels, colors and BPM lock, BeatGrid markers and Autotags BPM. Metadata errors appear in the plan's warnings list. The source counts omit embedded MP3 cues until the full scan. Unsupported sources include newer Serato databases and embedded MP4, FLAC and Ogg metadata. Limits are 128 MiB of database and crate files, 4096 crates and 16 MiB per ID3 tag.

Format references are the [Serato database layout](https://github.com/mixxxdj/mixxx/wiki/Serato-Database-Format), [Markers2 structure](https://github.com/Holzhaus/serato-tags/blob/main/docs/serato_markers2.md) and [BeatGrid structure](https://github.com/Holzhaus/serato-tags/blob/main/docs/serato_beatgrid.md).

### DJ metadata import and undo (#256)

Local UI only. DJ methods have a 600 second deadline. Poll `dj_import_plan` until ready. The most recent scan lives in memory. Source files and audio are never written.

* `library.dj_import {job, include, on_conflict}` applies fields enabled in `include`. Set individual booleans `cues`, `loops`, `colors`, `grids`, `bpm_key`, `tags` (title and artist). Omitted flags are off. Colors include cue colors only for selected cues and loops. Enable `playlists` or `crates` to import matched entries in source order, including repeated tracks. Empty and unmatched collections are skipped. Filters import as snapshots of explicit members only. Playlists must fit a single music root. A crate can span multiple roots. Duplicate names of the same kind receive numbered display suffixes in source order. The preview reserves literal names such as `Set (2)` before numbering. Long names are shortened at a UTF-8 boundary to fit 256 bytes. The default conflict policy is `keep_mine`. Other policies are `replace` and `ask`. Imported cue and loop records use manual cue storage, carry `locked: true`, `set_by: "import:<app>"`, and retain position in seconds and loop length. Imported tempo, beat offsets and key are protected during automatic analysis. A repeat of a completed job returns `{job,state:"already_imported"}`.
* With `ask`, a `{job,state:"conflicts"}` response leaves all songs unchanged. `library.dj_conflicts {job}` returns an array of `{song,field,mine,theirs}`. Send those same records with a `choice` of `replace` or `keep_mine` in `library.dj_resolve {job,choices}`. You can answer a subset at a time. The engine keeps earlier decisions for the same job while the proposed and existing values still match. Unresolved and changed conflicts require another review. This includes clearing a cue during review, which returns a fresh conflict with a null mine value. Duplicate answers for the same song and field in one reply and unknown choices are rejected. Starting dj_import again starts a fresh review. The default keep_mine policy leaves a missing offset or tempo in a manually corrected Genius grid untouched. The ask policy requests a decision even for an empty field in that grid. Explicit replace still opts into overwriting it.
* `library.dj_import_undo {job}` returns `{}`. The local journal survives restart. Each changed field is compared before undo. A newer conflicting edit stops undo with `busy` and leaves that song untouched. Import and undo commit one song or collection at a time. After an interrupted import use undo before retrying. A scan in progress blocks writing.
* Watch `library.dj_import {job,done,total,state}` for conflicts, importing, undoing, failed, done or undone. Counts cover songs and collections with changes.

Library calls `playlists.dj_plan_list` with a stable hash of the app, export location, collection kind and original name, plus the matched song IDs. Subsequent same-name lists also include their occurrence number in the hash. An unchanged export produces stable IDs. Reordering same-name lists in an export can change which list occupies each numbered slot. Playlists also get the validated library root and relative track paths. The returned before/after snapshot is journaled locally before calling `playlists.dj_apply_list` with that snapshot and `undo`. Both methods require Library engine origin and have a 120 second timeout. The stable ID permits reimport in place. A changed local collection stops reimport and undo with `busy`. User-created lists with matching names retain their own IDs.

### Cue review and learning (#256)

Claude can wire the Analysis screen to these methods. Only the local UI can answer or undo a suggestion. Reanalysis and partner updates can propose cues. Neither may add, move or delete a saved cue.

| Method | Parameters | Result |
|---|---|---|
| `library.cue_suggestions_summary` | `{}` | `{songs,total}` counts songs and pending suggestions |
| `library.cue_suggestions` | `{song?,offset?,limit?}` | Newest first, default 50, maximum 500 |
| `library.cue_suggestion_answer` | `{suggestion,action}` | `{suggestion}` for undo |
| `library.cue_suggestion_undo` | `{suggestion}` | Reopens the item and withdraws that decision's learning example. A conflicting edit returns `busy` and keeps the edit. |
| `player.preview` | `{song,from}` | Play from the supplied seconds for up to five seconds using the current output. The existing `{path}` form still plays a file preview. |
| `player.preview_stop` | `{resume_main:true}` | Ends the preview and resumes previously playing audio |
| `genius.learning.status` | `{}` | Existing counters plus `cues: {examples,accepted,rejected,imported,by_app}` when Library is available |

Each item contains `suggestion`, `song`, `kind` (add, move or replace), `cue` (position in seconds, kind, name and optional slot or loop length), `reason`, `confidence` and `source`. For moves and replacements, `replaces` has the existing id, slot, position, name and set_by. Use `player.preview` with the same song and either position to compare. Subscribe to `library.cue_suggestions {song,count}` for badge updates. Library review methods use the default 5 s timeout. Player preview uses its existing timeout.

- `add` takes the first free slot 1–8. A full deck returns `busy`. `replace` requires the exact cue shown in the proposal. A changed cue also returns `busy`.
- `skip` hides just this recommendation. `never_for_song` hides pending recommendations and stops new recommendations on that song. Both can be undone by suggestion ID.
- Profile-local cue history records decisions and imported cues. Matching phrase and bar features and energy influence future local intro/outro ranking. Imported examples have twice the weight of ordinary examples. Peer tuning has one quarter of the local weight.
- `library.cue_learning` is restricted to Genius. `library.cue_share` and `library.cue_receive` are restricted to Server. During partner catalog browsing, the sender must enable `share.analysis` and the receiver must enable `share.learn_from`. Both default off. Signed partner requests are checked against server-side grants. Public songs and explicitly granted Unlisted songs can send up to eight cue positions keyed by the audio ID. Private songs never contribute to the export. No labels, file paths or media are sent with cues.
- Peer reception requires an exact audio version. Remote timing is only a suggestion. A paused or removed peer, or disabling learn_from, drops the received tuning and pending suggestions from that peer. Anonymized tuning uses only Public examples, with reduced bar, energy and phrase features. The Library guard for Circle export permits Public only. Circle transport is still pending.
### Lab recording labels (#74)

Both methods require LocalUi and have a 5 s timeout.

- `lab.recordings_info {}` returns `RecordingInfo[]` in recording ID order. Each item has
  `recording`, `name`, `frames` (48 kHz stereo frames) and `source` (mic, render, song or stems).
  The older `recordings` and `projects` methods still return IDs. The list skips unreadable WAVs.
  A recording with missing or unreadable metadata displays as Recording plus its short ID,
  using mic as the legacy fallback. Stems is reserved for future stem output.
- `lab.rename {recording, name}` or `lab.rename {project, name}` returns null.
  Send exactly one ID and a trimmed display label of 1–160 characters without controls.
  Refresh the list after success. Recording labels live in a sibling JSON file.
  Renames leave the audio untouched and refuse to replace unknown or damaged metadata.
  Projects return optional `name` in `project_get`. Project saves preserve the last explicit rename.
  Existing renders retain their labels after a project rename.

### Bookshelf speech handoff to Podcasts (#175)

Desktop and server speech jobs offer timed text through Core after saving a transcript. The official Bookshelf package declares Podcasts as an optional target. Its new `podcasts.transcript` grant requires approval. Declining or revoking it leaves local transcription available. An update approval alone never enables sharing. The host retains a grant on update only when the prior package declared it and the user granted it. The standalone process checks the handshake grants and live grant changes before sending text. Core checks the active grant again before routing. Disabling either add-on stops new deliveries.

#### Add-ons screen handoff for Claude

On desktop and server, show a separate, initially off switch in Bookshelf permissions. Android has no speech worker and omits this permission. Explain that enabling it sends timed text for matching downloaded episodes to Podcasts on this computer for sponsor detection. Skip this permission in bulk grants. Neither turning on automatic transcription nor enabling ad skipping gives permission to share.

Only after the user explicitly turns on transcript sharing, call `addons.grant` from the local app with this payload.

```json
{"id":"bookshelf","permission":"podcasts.transcript","on":true,"confirm_transcript_sharing":true}
```

A confirmed change returns `null`. Refresh `addons.list` and use the permission’s `granted` field for the switch. Revoke with `{"id":"bookshelf","permission":"podcasts.transcript","on":false}` without confirmation. A legacy bulk grant with `on:true` but no explicit confirmation leaves the current value unchanged and returns `{"granted":false,"confirmation_required":true}` when off. This lets installation finish normally. An older registry grant without a recorded explicit choice is treated as off until the user opts in.

Only audio already indexed by Bookshelf under a managed `engines/podcasts/downloads/<episode>.<ext>` path qualifies. Bookshelf sends the episode ID, SHA-256 and episode-relative text cues, omitting paths, word timing, book metadata and sentences crossing a file boundary. It skips batches above 10,000 cues or 900 KiB. Podcasts checks the caller, current analyzed download, digest and on-disk file before retaining derived ad intervals only. The two add-ons and host must all support this route. Delivery is best effort when a job finishes. No existing transcripts are uploaded or replayed, and this does not start a library scan or a speech job.

### Registering Lab audiobooks in Bookshelf (#145)

These methods run on desktop and server only. The caller must be the Lab engine or the official Lab add-on with the `bookshelf.create` grant. Bookshelf is optional. If absent, return `not_installed` to Lab before rendering. Neither method starts a speech job or encodes audio.

- `bookshelf.made_folder {}` returns `{path}` in 5 seconds or less under normal operation. This is the canonical, private Bookshelf output directory. Use the exact returned path with native path separators. Never overwrite an existing book.
- `bookshelf.add_made {path,title?,author?,text,chapters}` returns `{id}`, with a 120-second deadline. After writing and closing the book, pass its absolute path as `<made_folder>/<Title>/<Title>.m4b`. Choose a portable filename of up to 180 UTF-8 bytes. Use a local profile volume that provides reliable file link counts. Network profiles are unsupported because some SMB servers hide hard links. Bookshelf rejects detected links, other locations and unfinished MP4 containers. Audio is limited to 4 GiB.
- For a large transcript, send `{path,sidecar:true}`. Write the other fields as one UTF-8 JSON object in the same directory named `<Title>.json` (32 MiB maximum). The caller owns this staging file. Keep it until registration succeeds. All IPC frames remain limited to 1 MiB.
- `text` is a nonempty array of up to 100,000 ordered, nonoverlapping `{start,end,text,words:[{w,t}]}` segments, each at most 20 seconds long. Each segment requires 1–1,024 ordered words. All times are absolute seconds from the beginning of the book.
- `chapters` is a nonempty array of up to 4,096 contiguous `{title,start,end}` ranges from zero to the encoded duration. The final boundary allows 100 ms for encoder padding.
- Registration sets `kind: "tts"`, `visibility: "private"` and `transcript: "aligned"`, indexes chapters and text, and announces `bookshelf.changed` and `bookshelf.folders`. Retrying the same request with identical audio and metadata returns the existing ID without replacing user changes. Conflicting registrations are refused. No source document is copied.

### Lab narration jobs (#145)

All methods below are LocalUi only, unavailable on Android, and require Bookshelf plus the official Lab add-on's bookshelf.create grant. Cancellation remains available if Bookshelf goes offline. The selected document and voice stay local.

| Method | Request | Result | Timeout |
| --- | --- | --- | --- |
| lab.tts_voices | {} | [{id,name,language,gender,size_mb,installed}] | 5 s |
| lab.tts_preview | {voice,speed,path?} | {audio} with an Ogg data URL, up to ten seconds | 360 s |
| lab.make_audiobook | {path,title,author?,voice,speed,chapters_at_headings,skip_notes} | {job,pages,minutes} with estimated minutes | 360 s |
| lab.cancel | {job} | null | 5 s |

Use an absolute local PDF, EPUB, DOCX, TXT or Markdown path. Speed is 0.75–1.5. A missing voice returns failed. This version requires Windows media components for encoding. Lab accepts one audiobook job at a time. It announces lab.job {job,state,done,total,book?,message?} with states queued, running, done, failed and cancelled. Units are normalized text characters. Done includes the private Bookshelf book ID. Before final publication, cancellation abandons the output. A native encode already in progress can finish privately and its temporary output is discarded. Once publication starts, cancellation returns busy. No existing book directory is overwritten.

The private job journal contains normalized text so restarting Lab can render again from the beginning without reopening the source. If publication finished before a crash, Lab retries registration of the matching job instead. A normal terminal result clears the text journal. If registration fails after publication, Lab retains a compact receipt with the job ID, title, output root, voice settings, timing estimate, and SHA-256 hashes of both output files. Repeat make_audiobook with the same title to retry only registration, without reopening the source or synthesizing any audio. Lab refuses a changed file or unrelated title collision. A successful registration clears the receipt.

### Downloader source preview

The LocalUi method `downloader.resolve {provider,url}` allows 60 seconds. It asks an approved source to inspect the HTTPS link and supports legacy resolve responses. The result contains title, provider, kind (song, album or playlist), optional PNG/JPEG artwork as a data URL and up to 1,000 tracks. Each track has item, title, artist, seconds and Library status. Only available tracks with URLs accepted by that same source can be queued. Without matching, the preview treats tracks as missing. A preview never starts a download. The existing screen submits individual tracks to `download` and hands completed files to Library while the screen is open. Duplicate deliveries reuse only byte-identical files in the Library inbox.

To verify the generated test provider on a staged desktop, set AMPD_PYTHON to the bundled interpreter executable and run `cargo test -p amp-common --no-default-features --features downloader --lib provider_to_library -- --ignored`. The test works in a temporary profile and needs no network, account or user media.

### Source playlist import and delivery (#103)

The LocalUi call `downloader.import_playlist {provider,url}` immediately returns `{import,name}` and queues the import. It reuses one of the eight most recent resolved lists for that provider and URL for 15 minutes, or reads it in the background. Poll `downloader.imports {}` for the last 24 jobs or subscribe to `downloader.import_progress`. Each row has `{import,name,step,done,total,playlist?,code?,message?}`. Steps are reading, matching, saving, done and failed. Only done means the playlist is saved. Use its playlist ID to open it. Downloader passes labels and source links through Core to `playlists.import_source {body}` with the playlists.write grant. The host validates the source format, stores the file under Downloads/Playlists and creates a local multi-folder playlist. The internal Playlists reply includes id, file and songs. Android keeps exported lists in app-private storage. Local `playlists.get` on a source list also returns `wanted` rows with position, label and seconds. These placeholders do not enter the playable queue. Playlist-level #AMP-PLAYLIST identifies reimports. #AMP-SOURCE per row binds matching deliveries. No playlist data is executed or fetched. A new filename gets a numerical suffix if the original is taken. A changed export or manually edited list blocks replacement. Import is explicit and does not start downloads.

With library.read, the official Downloader can also use `playlists.preview_source {body}` for preview matches. Both handoff methods allow only Downloader and have a 120 s outer deadline. Playlists asks Library for `source_matches {rows}`, using the existing text import matcher and prior source bindings. Imported lists use a unique artist and title match as a playable alternate when the exact version is unavailable. Local matches take priority over the paired server's cached catalog. Preview marks alternates as `check`. An exact download replaces an alternate in its original position if membership was not edited. Without the read grant the screen falls back to unmatched rows. Missing positions remain in the private profile, outside the playable queue, and fill in source order when the host delivers a matching song. `library.wanted {}` returns up to 500 pending rows through `playlists.source_wanted`. These rows are for the existing fallback flow. Arbitrary replacement-link search, dismissing a wanted position and changing a match still need separate work. `playlists.source_arrived {key,id}` is a local host call after successful delivery. For a folder delivery the host first asks Library to register the file with `receive_download {path,watched_folder}` using a filename and an existing music root. If the file is not indexed yet, `playlists.source_arrived {key,path}` stores its absolute path privately until a local list, get or play resolves the Library ID. It never overwrites edited membership. Reopening an M3U8 through the generic file picker retains its existing text-import behavior.

### Portable direct audio source

A ZIP contains just `provider.json` at its root (one wrapper directory also accepted). A source folder is equivalent. The following manifest demonstrates the full field set.

```json
{"name":"Direct audio","amp_runtime":"direct","description":"Tracks on my music site","hosts":["audio.example.org"],"path_prefixes":["/tracks/"]}
```

Replace the example host with your own public audio host. Description and path prefixes are optional. Supply 1–32 exact lowercase DNS names. Prefixes are literal URL path starts, up to 32 entries of 256 ASCII characters each, starting with a slash. No credentials, custom headers, scripts, binaries or extra files are supported. Names use the existing source rules. Inspection, preview and approval do not contact the site. Add compares the selected files with the approved snapshot. Android only installs direct sources. Desktop keeps its separate program and Python adapters.

Use existing LocalUi methods `inspect_source`, `add_source`, `providers`, `resolve`, `download`, `queue`, `read_completed`, `cancel` and `remove_source`. The review reports `runtime: "direct"`. A direct file URL can also be passed to `search`. Text search, playlist scraping and service login are unsupported. Downloader performs its own HTTPS GET after queueing. The URL must end in mp3, m4a, wav, ogg, flac, opus, aac or webm before the optional query. Only port 443 is accepted. DNS must resolve exclusively to public addresses and the transfer uses those addresses. Redirects and proxy settings are ignored. Content must be HTTP 200, have audio MIME or application/ogg, and match a basic container signature. Maximum 512 MiB and 180 seconds including lookup. These header checks do not guarantee decodability. Destination and conversion use the existing local pipeline, subject to installed converter and destination format support. No paired server or remote provider execution is involved.

### Paired music stream variants

Request playback with playback=true and offset=0. The first response selects variant "original" or "mp3-<digest>" (96 kbps stereo, 48 kHz). Reuse that exact token on all subsequent chunks and seeks. Treat an unavailable token as a reason to restart playback from offset zero. Length and offset are bytes of the selected representation. Bytes per request default to 262144 and clamp to 16384–262144.

The server waits up to 1.2 seconds for a compact copy, or 8 seconds when low_bandwidth=true, then selects the original if needed. Two background workers share duplicate requests. Completed server-local playback copies are capped at 96 MiB and 32 files. Hash checks, downloads without playback=true, and legacy requests with a nonzero offset and no token always use original bytes.

### Device playlist snapshots

* `server.backup_playlists {source}` is for the Library engine only. Run it outside the Library request handler because Playlists reads Library metadata through Core. It requires the active catalog source certificate digest and the upload Wi-Fi policy. Returns `{playlists,bytes,changed}`. The signed paired connection carries playlist metadata only. Each device with media access owns a separate SQLite history under device-playlists. Snapshots include private items and are stored without additional encryption. Identical versions are deduplicated. A changed head never deletes prior versions. Limits are 4096 items, 16 MiB per snapshot, 256 MiB of unique history per device. Once the archive fills, a separate live slot keeps the latest snapshot (up to 16 MiB). Further uploads replace that slot and preserve the archive.
* `playlists.backup_snapshot {}` is for the Server engine only. It supplies ordered playlist, smart playlist and crate documents with separate public membership. Audio and local source paths are excluded.
* `server.device_playlists {device?,id?,offset?,limit?}` is a local UI entry point. Paired requests require media access. Omit device for self or use "public" for public browsing. Server local administration requires an explicit owner for private data. List returns `{items:[{device,id,name,kind,visibility}],total}`. Supplying the owner and id returns one detail with total and song_ids. Owner views include local_ids, filters, options and crate state. Nulls retain positions for unmapped songs. Public views omit hidden or unmapped members. Offset defaults to 0, limit to 100 (1-200). Crate definitions and filters are not paginated. Details over 850000 encoded bytes are rejected.

## Client backup and Android storage cleanup (in development)

Library runs a background pass every 30 seconds after the previous pass, asking Server through Core. It skips private music, Bookshelf roots, recognized network shares, and app-managed content. Android transfer requires Wi-Fi. Permanent copies use the signed device protocol on LAN or a configured VPN. The existing 256 MiB per song and 10 GiB server upload limits apply. No stems are included. Only the Server can delete a server copy. The upload staging folder uses ordinary files under Server data. Each offer compares 256 KiB SHA-256 blocks and the complete file must match before registration. A verified song enters the server Library and Genius queue. A same-version fingerprint may reuse an existing recording for playback but never proves that an original can be removed.

- Local UI calls library.backup_status {} for aggregate state, playlist count, exact receipts (verified), fingerprint matches (matched), analyzed and pending counts. Listen for library.backup. Receipts are scoped to server, song and file revision. A receipt is historical. Recheck before cleanup.
- Local UI calls library.cleanup_candidates {} for app-managed music copies. Use normal Library rows for original songs. Call library.cleanup_preview {id} for each selection. A successful response returns backed_up, bytes and sha256. Failures, offline status or changed content must keep the local copy. Never infer backup from Genius progress. Keep playlists, notes and listening positions.
- For an app-managed download, hold to confirm, then library.cleanup_remove {id,sha256,confirm:true}. The server hash and local file are checked again. Never pass paths from the screen.
- For an original with android_confirmation true, call the Android host command request_music_cleanup {id,sha256,confirm:true} after explicit confirmation. Android 11+ MediaStore shows its own prompt. confirmation_requested means the prompt opened. Refresh the library after returning and verify removal before showing success. Do not use this route for book files.
- library.backup_item, backup_match, backup_page and backup_apply are internal only. server.backup_audio accepts only Library on a client pinned to the requested server source. The signed server assigns ownership from the authenticated device. The server maps device-local song IDs to its song IDs in backup_links for playlist lookup. No cleanup operation removes a backup or calls server.delete_upload.

### Original-quality offline playlist transfers

- `library.download_playlist {playlist_id}` (LocalUi, 5 s) starts an explicit batch. Resolves the selected playlist via Core's playlists.get in pages of 256. Up to 10,000 entries, deduplicated in playlist order. Local-only entries are skipped. One paired track transfers at a time and failed items do not block later ones. Concurrent downloads return busy.
- The reply, `library.playlist_download` events and the optional `batch` field in `library.downloads {}` contain `{playlist_id,state,total,saved,reused,skipped,failed}`. State is resolving, downloading, done, partial or failed. A failed resolution yields failed with total 0. Per-track events still use library.download. Core-only `download_batch_resolved` accepts results solely from Library. Re-request after a restart to resume unfinished copies.
- Both single and playlist transfers use original file bytes via player.download_chunk. Each private .blocks map binds 256 KiB SHA-256 records to the whole-file SHA-256, size and block size. A retry rechecks each saved block, retaining intact regions on both sides of a hole. A different server digest invalidates the map. Legacy contiguous partials can resume. Publication always requires a complete SHA-256 match against the paired server. The map and partial are never playable. This is client/server only.

### Android Bookshelf cleanup

Three LocalUi methods (5 s to start or poll). `bookshelf.cleanup_preview {id}` starts an opt-in byte comparison of a single app-managed download against its paired original. `cleanup_status {job}` returns the current `{id,job,state,size,checked}` in bytes. States checking, ready, removing, removed and failed. Only ready enables `cleanup_remove {id,job,confirm:true}`. This repeats the entire verification before removal and rejects changed or unavailable sources, incomplete files, symlinks, non-managed paths, old job IDs and local transcripts. One active check or removal at a time. Each pass reads the entire original via the paired server, respecting the mobile data preference. No server file is changed.

A successful removal announces bookshelf.download with state none, preserves the book's local history, notes and markers in the paired profile and restores them on the next download. No scan, sync or server action starts cleanup.

### Explicit Lab stem preparation (desktop and server)

Local UI, 5000 ms to enqueue or query. This is asynchronous and never starts from a scan, analysis, deck load or playlist change. Windows and Linux Lab packages include the CPU worker. Android has no preparation command.

- `lab.stems_estimate` and `lab.stems_prepare` each take exactly one of `{song_id}`, `{song_ids: string[]}` or `{playlist_id}`. Both return the initial `StemJob`. Playlist selection reads pages of 256 via `playlists.get` with playlists.read. Up to 10,000 nonempty IDs before deduplication. No whole-library selector.
- `lab.stems_status {}` returns `{available,jobs}` with up to 32 in-memory jobs. `stems_status {job}` and `stems_cancel {job}` return a job. Cancellation is asynchronous. Poll for the terminal state or subscribe to `lab.stems` (full StemJob). States are queued, resolving, estimating or preparing, then done, partial, failed or cancelled. One song at a time. A partial job includes failure count and the last failed ID and message. Cancelling preserves earlier completed songs.
- Estimates exclude reusable sets. Each second requires 768,000 bytes plus 176 bytes per song for four WAV headers. Show unknown_duration as a warning before a user commits to preparation. A four-minute song needs about 176 MiB. Estimates do not reserve space or infer on audio.
- Lab alone may call `library.stem_source {id}` returning local path, duration_ms, revision and optional stems, then `library.register_stems {id,revision,stems}` returning {}. Both require library.read for installed Lab and time out in 5 s. Library checks current source identity and the four equal-sized, locally staged stereo PCM16 WAV files at 48 kHz. It stores only a revision and directory reference in the local profile. Missing or stale sets require a new explicit preparation. The music tree, analysis records and remote catalogues receive no stem data.
- DJ alone receives available local `lab_stems` paths via `library.song`. Request `dj.load_stems {deck,song,prepared:true}` to opt in (120 s, local UI). Omit explicit vocals/drums IDs in this mode. Missing sets return not_found. Send all four gains via `dj.set_stem_gains {deck,vocals,backing,drums,bass}`, range 0–1. The deck reports those four values in that order. Backing is melody, reconstructed from the original less the three isolated parts to preserve the source at unity. The normal two- and three-part in-memory paths are unchanged.

## Paired library and streaming requirements (target behavior)

- Build search indexes, identity and seek information during import. Update affected records and indexes on edits. Browsing must not initiate a media scan or require a complete catalog download.
- Ask the server for visible rows and counts using the current profile, filters and sort. Search the full authorized catalog even if the phone has cached only one page. Invalidate cached pages on identity, permission or revision changes.
- Fetch extra metadata by selected song IDs in batches. DJ and Lab request cue points, beat grids, waveform regions and seek information through Core as needed.
- Map requested playback time to decodable audio ranges with codec headers and preroll. Prioritize the active playback or seek over speculative reads. Cache compressed audio temporarily, with a rolling five-song window during playlist playback.
- An explicit offline save keeps the files and corresponding metadata. Verify completeness before reporting offline availability. Temporary playback data never counts as an offline copy or backup.
- Genius updates are additive. Preserve manual edits and unknown fields. Queue background work per recording, use expiring writer checkouts and verify the revision at commit. On conflict, reload and merge compatible fields or requeue. Do not hold a writer lock throughout playback.
- Active readers retain a consistent analysis snapshot through the current playback or edit. Publish a validated replacement atomically for later reads. Authorization changes still apply immediately.

### Household device links
- Paired LAN or trusted VPN clients use `icq.profile_create {name}` and receive `{id, linked}`. New personal profiles start restricted. Naming a provisional profile retains its ID. Admin-created profiles start unlinked.
- `icq.profile_link {profile, password?}` returns `{profile, pending:true}` when approval is needed. Admins can bypass it. The optional profile password is checked before creating a request.
- `icq.profiles {}` includes `can_bypass`, requester-only `link_status` (pending or approved), and `link_requests [{request, name, expires}]` for linked devices and admins. Expiry is Unix milliseconds.
- `icq.profile_answer_link {profile, request, allow}` consumes a pending decision once. The requesting device automatically completes a signed handshake within ten minutes of requesting. A password change cancels outstanding approvals. Profile methods use LocalUi and a 135-second deadline. The server derives identity from the verified pairing.

### Profile playlists

Only LocalUi may call `playlists.copy {id,from_profile}` or `playlists.play {id,as_profile,shuffle?}` (120 s). Use the opaque id from `playlists.list {as_profile}`. The profile identifies the owner, never the viewer. A requested or private item without an active grant cannot be used. The server rechecks sharing and the viewer's content limits when fetching pages. Copy returns a new local summary containing a snapshot of available tracks, synchronized by the normal device backup. Play returns `{song_ids}` and queues tracks without the owner's playlist identifier. An empty playable selection returns not_found.

Client backup registers each list against the device's current linked profile. Host snapshots refresh in the background, using the host's linked profile or the first adult administrator if unlinked. Unlisted names remain requestable. Stale registrations disappear from People after device reassignment.
