# Genius follow-up to issue 10

Paired clients check manual edits and learning feedback before adding them to the durable outbox. Invalid Camelot keys, grids, tag shapes, MusicBrainz strings and feedback kinds are rejected locally. The server still checks candidate membership against its own results. This does not migrate previously queued invalid records.

Windows server setup replaces the secrets directory DACL and verifies that one inheritable full-control rule belongs to the current Windows user before creating a temporary key file. A Windows profile on storage that cannot enforce that ACL must use AMP_ACOUSTID_KEY or move to a protected profile. The environment variable takes precedence. Existing malformed key files are ignored.

Local Windows verification ran cargo test -p amp-genius. Six tests passed, including the outbox restart and malformed file checks. The positive test setup_never_exposes_key still fails on V because the NAS cannot retain the required DACL. A separate directory probe reproduced the mismatch. Rerun on owner-ACL-capable Windows storage before release. No live key or network lookup was used. Rust formatting and diff checks passed. First-run screens, automatic server result delivery and upload reconciliation are outside this change.

## Android server catalog analysis

For a Library row named `server:<source>:<song id>`, pass the entire row ID to `genius.need`, `genius.analyze` or `genius.result`. The phone retains that qualified ID in its jobs, progress and result cache. It sends the original song ID to its paired server, checking the SHA-256 fingerprint of the pinned certificate on every analysis and polling request. A stale source fails before transmission.

The phone skips local file lookup, analysis, upload and preparation-file writes for these rows. The server owns preparation data. Catalog metadata updates on catalog refresh. Mixed selections still use the normal availability check and transfer flow for phone files only.
