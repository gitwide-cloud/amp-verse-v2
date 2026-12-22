# AMP Verse and Bitfocus Companion

Install the Node module from integrations/companion separately. No AMP Verse installer includes the module. This is an opt-in controller. It only works with a paired device explicitly authorized for Companion. It cannot configure engines or call arbitrary APIs.

## Pairing

1. Use a dedicated, user-provisioned Ed25519 PKCS#8 PEM key stored in an owner-only location outside this repository. Keep its private bytes off the server. From the module directory run `node public-key.js <absolute-key-path>` using the existing path.
2. In the local server call server.pair_start with {}. Transfer the base64 DER certificate directly to the controller over a trusted channel. Confirm the address. The WebSocket endpoint uses wss:// followed by that address and /api.
3. On the host call server.pair_finish with the one-time code and the public device_key from step 1. Grant the returned device ID using server.allow_companion with device and on=true. The invitation expires in five minutes.
4. Configure endpoint, certificate and keyPath in Companion. Leave the target blank for the host. To control a paired desktop, enable server.accept_commands with on=true on that desktop and use its device ID as the target.
5. Disable the grant with on=false or revoke the device. A disabled Companion ID stays restricted. Grant changes purge commands queued for that recipient. Keep the controller on a private network.

## Actions

| Companion action | Core method | Parameters |
| --- | --- | --- |
| play_song | player.play | song |
| play_playlist | playlists.play | id, shuffle |
| seek | player.seek | seconds |
| pause | player.pause | {} |
| next | player.next | {} |
| load_deck | dj.load | deck, song |
| cue | dj.cue | deck, index |
| play_deck | dj.play | deck |
| session_start | remote.session_start | switches |
| session_stop | remote.session_stop | {} |

Guest session actions require Remote. The add-on host and Remote are deferred. Unavailable actions cannot start a guest session.

## Delivery

Each signed WebSocket packet carries a request envelope under params. Core stamps Companion after verification. The endpoint rejects browser origins. The server verifies the device, timestamp, nonce, signature and explicit grant on every call. See crates/engines/server/src/auth.SOURCES.md for signing details.

A target wraps the single action in server.command with device, engine, method and params. The server accepts only the actions in the table. Queued means accepted for delivery. The paired client polls over pinned TLS and emits server.command with id and ok on execution. Delivery is at most once. Commands expire after 30 seconds, with 32 pending per client and 256 total. No queued commands survive server restart.
