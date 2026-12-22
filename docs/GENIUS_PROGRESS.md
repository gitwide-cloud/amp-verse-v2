# Genius follow-up to issue 10

Paired clients check manual edits and learning feedback before adding them to the durable outbox. Invalid Camelot keys, grids, tag shapes, MusicBrainz strings and feedback kinds are rejected locally. The server still checks candidate membership against its own results. This does not migrate previously queued invalid records.

Windows server setup replaces the secrets directory DACL and verifies that one inheritable full-control rule belongs to the current Windows user before creating a temporary key file. A Windows profile on storage that cannot enforce that ACL must use AMP_ACOUSTID_KEY or move to a protected profile. The environment variable takes precedence. Existing malformed key files are ignored.

Local Windows verification ran cargo test -p amp-genius. Six tests passed, including the outbox restart and malformed file checks. The positive test setup_never_exposes_key still fails on V because the NAS cannot retain the required DACL. A separate directory probe reproduced the mismatch. Rerun on owner-ACL-capable Windows storage before release. No live key or network lookup was used. Rust formatting and diff checks passed. First-run screens, automatic server result delivery and upload reconciliation are outside this change.
