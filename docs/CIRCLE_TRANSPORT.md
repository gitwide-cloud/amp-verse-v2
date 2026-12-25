# Circles playlist repository transport

Part of #58 and #252. This is a Rust host integration boundary. There is no new screen method or enabled network route. Keep invitations and remote sharing hidden until enrollment, key storage and the live connector are available.

The Circles actor owns its own Core context. Only this actor can call `circles::transport::github::publish` with that context and a per-circle runtime signing key. Never accept a signing key, repository URL or trusted member list from an incoming playlist. An explicitly shared list is resolved again at publication time. Only public music rows can cross the boundary. Turning off list sharing produces an empty desired folder so that a later authorized sync can withdraw old entries. Leaving a circle is separate from publishing a withdrawal.

Each file at `members/<member>/playlists/<item>.json` contains `playlist` and a standard Base64 Ed25519 `signature`. Sign the compact UTF-8 serde_json tuple of domain string `ampverse-circle-playlist-v1`, circle id, exact path and the typed playlist in declaration order. Member, circle and item identifiers are 32 lowercase hexadecimal digits. A file is capped at 512 KiB, a playlist at 500 songs and a member at 50 playlists. No attachments, song file paths or extra JSON fields are accepted.

The Git Data adapter checks private repository status and rejects truncated trees. It reconciles only the enrolled member’s playlist files. It submits one tree and commit and updates main without force. A ref conflict triggers up to three fresh attempts. The initial read verifies each file using an independently pinned member key. Keep the last verified local copy if a read fails.

## Opt-in connector

The local actor can prepare a binding with `connector::enrollment::enroll` after explicit consent. It accepts an existing local circle and a private repository in owner/name form. The only remote operation during enrollment is a repository metadata read to confirm its name, numeric identity, private status, main branch and write access. Enrollment does not write a member profile, start sync or authorize other members. No screen or incoming Core request can invoke it.

The dedicated OS vault entry holds both the repository credential and per-member identity. Existing entries are never deliberately overwritten. SQLite holds the public binding only. If vault deletion fails, the binding remains revoked for a later cleanup attempt. Leaving a local-only circle skips vault access.

The host may open a single-use `connector::Connector::open_enrolled` with the trusted local circle id and explicit opt-in. It never falls back to personal GitHub, device or partner credentials. Repository identity is checked on every repository metadata read. Each outbound call requires a live local binding. Drop the connector immediately after the operation, on opt-out or revocation. Caller-controlled request fields must never determine enrollment or the enabled flag.

The connector accepts only the required Git Data routes at api.github.com over HTTPS. It rejects redirects, public repositories and repository name mismatches. It enforces response limits and keeps a rolling 600-request hourly budget and 403/429 backoff in the local Circles database. Both reads and writes consume the same budget. Tests substitute an in-memory sender, synthetic credentials and a temporary database. No code calls the connector on startup.

## Required before activation

- Establish a stable shared circle id and independently pinned roster across all servers. Remote join and owner approval remain unavailable.
- Wire the local credential prompt to host enrollment and opt-in. Do not expose the connector directly through Core.
- Serialize sync with changes to local sharing. Add compare-based incremental reads, replay protection, offline cache replacement, member revocation and user-visible sync errors.
- Keep Discord notifications and read-only attachment receipt separate. Do not send any file metadata until a user has enrolled and explicitly enabled sharing.

All transport tests use fake repositories and synthetic values. No credentials, account enrollment or external publication are involved.
