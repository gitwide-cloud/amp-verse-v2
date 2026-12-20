# Search and sort sources

All three modules came from gitwide-cloud/amp-verse at commit `0312c7751c4af41de83697e278581619bbdf7c0e`.

- `apps/amp-player/src/library_search.rs` supplies the case-insensitive all-words query. The original browser snapshot tests retain the player and DJ membership cases.
- `apps/amp-player/src/track_columns.rs` supplies field values and display tests. Column layout and settings stay out of the engine.
- `apps/amp-player/src/track_sort.rs` supplies comparisons and the duplicate-membership test. A sort argument replaces egui toggle state. Numeric values accept the seconds and percent suffixes produced by the column formatter.

The default sort preserves input order. Prefix a key with `-` to reverse it. Equal values retain input order and missing values come last in either direction.

Keys include `#`, `title`, `artist`, `album`, `genre`, `year`, `track`, `bpm`, `key`, `length`, `energy`, `analysis`, `grid`, `rating`, `bitrate`, `sample_rate`, `channels`, `cues`, `beat_offset`, `tempo_confidence`, `key_confidence`, `engine` and `path`.
