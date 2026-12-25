# Circles playlist repository transport

Part of #58 and #252. This is a Rust host integration boundary. There is no new screen method or enabled network route. Keep invitations and remote sharing hidden until enrollment, key storage and the live connector are available.

The Circles actor owns its own Core context. Only this actor can call `circles::transport::github::publish` with that context and a per-circle runtime signing key. Never accept a signing key, repository URL or trusted member list from an incoming playlist. An explicitly shared list is resolved again at publication time. Only public music rows can cross the boundary. Turning off list sharing produces an empty desired folder so that a later authorized sync can withdraw old entries. Leaving a circle is separate from publishing a withdrawal.

Each file at `members/<member>/playlists/<item>.json` contains `playlist` and a standard Base64 Ed25519 `signature`. Sign the compact UTF-8 serde_json tuple of domain string `ampverse-circle-playlist-v1`, circle id, exact path and the typed playlist in declaration order. Member, circle and item identifiers are 32 lowercase hexadecimal digits. A file is capped at 512 KiB, a playlist at 500 songs and a member at 50 playlists. No attachments, song file paths or extra JSON fields are accepted.

The Git Data adapter checks private repository status and rejects truncated trees. It reconciles only the enrolled member’s playlist files. It submits one tree and commit and updates main without force. A ref conflict triggers up to three fresh attempts. The initial read verifies each file using an independently pinned member key. Keep the last verified local copy if a read fails.

## Opt-in connector

The host may open a single-use `connector::Connector::open_enrolled` for an enrolled circle with an explicitly enabled local record. Pass the trusted circle id and repository as owner/name. The connector looks up only the matching OS vault entry under service `cloud.gitwide.ampverse.v2` and account `circle-<lowercase-owner>/<lowercase-name>`. It never falls back to personal GitHub, device or partner credentials. Drop it immediately after the operation, on opt-out or revocation. Caller-controlled request fields must never determine enrollment or the enabled flag.

The connector accepts only the required Git Data routes at api.github.com over HTTPS. It rejects redirects, public repositories and repository name mismatches. It enforces response limits and keeps a rolling 600-request hourly budget and 403/429 backoff in the local Circles database. Both reads and writes consume the same budget. Tests substitute an in-memory sender, synthetic credentials and a temporary database. No code calls the connector on startup.

## Required before activation

- Enroll a member with a stable shared circle id and separately pinned roster. Use the OS vault for member keys and single-repository credentials.
- Wire verified enrollment, local opt-in and account revocation to the host. Do not expose the connector directly through Core.
- Serialize sync with changes to local sharing. Add compare-based incremental reads, replay protection, offline cache replacement, member revocation and user-visible sync errors.
- Keep Discord notifications and read-only attachment receipt separate. Do not send any file metadata until a user has enrolled and explicitly enabled sharing.

All transport tests use fake repositories and synthetic values. No credentials, account enrollment or external publication are involved.
