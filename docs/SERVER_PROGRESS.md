# Local server work after 8f9cb31

## Sync contract

- `server.sync {since, catalog_offset?}` accepts LocalUi with a 130 second timeout. Signed paired requests enter through the existing Server-only incoming route and still require the paired device verification, revocation and away-access checks.
- Without an offset the response carries the server time, since and remote endpoint settings. Include `catalog_offset: 0` for the first page. The optional `catalog` result contains `total`, `songs` and `next_offset`. Request the next offset until null. Pages are limited to 100 tracks and a 512 KiB track budget. Rows contain only id, title, artist, size, BPM, key and energy. Paths, art paths and cue data stay local.
- Server obtains rows via Core through `library.songs` with Engine origin. The Library manifest now accepts LocalUi and Engine for that method, with its default 5 second timeout. Add-on policy is still separate.
- Pagination reads the current catalog at each request. It does not create a stable snapshot or filter tracks by since. Changes during pagination can shift rows. Repeat from zero after a rescan. Playlist replication, delta tracking, HLS, and persistent client-side library import remain outstanding.

## Connection behavior

A successful client sync stores the remote endpoint for the current pairing. A new pairing clears it. Normal sync and Genius client calls attempt the original LAN address first. When a different numeric socket address is configured in manual, direct or Tailscale mode, a failed LAN handshake or a two-second LAN timeout selects that endpoint. Both routes require the original TLS pin. A command is sent once after the handshake, with no fallback after transmission. Companion polling stays LAN-only.

This does not configure a router, provision a tunnel, discover addresses or open additional listeners. Public access still requires a reachable TLS endpoint. Tests use only local fixtures.

## Local verification

The server engine passed 19 standard tests plus the separately invoked Node Companion test. These include two-process endpoint updates, the path-free Core catalog request, fallback to a second loopback socket with pinned TLS, wrong-pin refusal, expiry, revocation, and restoration. No router, external relay or real device was contacted.
