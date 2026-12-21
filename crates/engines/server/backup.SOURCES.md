# Server profile snapshots

The v1 file gitwide-cloud/amp-verse at 0312c7751c4af41de83697e278581619bbdf7c0e, apps/amp-cast/src/recovery.rs, implements replay of recent encoded stream chunks. It has no profile backup logic. The v2 snapshot implementation is new.

Snapshots live under the active profile's backups directory. The filename is the SHA-256 digest of the versioned JSON document. The digest checks integrity. No publisher identity is verified. Treat the backup directory as local private state. A snapshot can include guest display names and song IDs.

Included data

- Player volume, crossfade, normalization switch and target loudness
- Stems quality and cache limit
- Standard UI layout and theme
- DJ requests, replay history and guest block list
- Genius numeric mix weights
- Podcast playback positions keyed by hashed episode ID

No library or playlist files are accessed. Playlist learning lives inside the music library. Snapshots omit device identities, keys, credentials, paths, arbitrary settings, per-client screen state, feeds, episode URLs, downloaded audio, cached analysis and network outbox data. JSON inputs and outputs are limited to 16 MiB each.

Restore validates and schedules a snapshot for the next start. Before opening Core, call apply_pending with exclusive access to the profile. It merges the selected preferences and podcast progress with local private data, stages all changes in the destination directories, atomically replaces each file and rolls back previous replacements on failure. A pending marker remains after interruption so the operation can be replayed at startup. A missing optional snapshot section leaves that engine's data alone.
