# Bitfocus Companion in Remote

Companion support is part of Remote. Install the AMP Verse connection module inside Bitfocus Companion. The server or hosting desktop authorizes each controller. A paired desktop can separately opt in to receiving its commands. Neither setup requires a guest session.

## Connect a controller

1. On the host itself open **Remote → Control this device from another device**. Turn on **Bitfocus Companion** below the password fields. Turning it off stops Companion commands and clears queued commands while preserving paired controllers. For a controller on a separate computer, enable LAN access first. Check that the displayed server address points at this host.
2. Click **Download AMP Verse module (.tgz)**. In Bitfocus Companion open **Modules → Import module package**, select the downloaded file without unpacking it and add an AMP Verse connection. Choose a Companion build with the Node 22 module runtime and API 2.0.4 support.
3. Copy the displayed Server URL and pinned server certificate directly from the trusted host into the connection. Set the absolute path of a dedicated Ed25519 PKCS#8 PEM private key accessible only to the Companion account. Keep that file on the controller and outside this repository.
4. In Companion copy the **amp_pairing_key** variable for the AMP Verse connection. Paste only that public value into Remote and choose **Pair and allow control**. The host checks the key and registers it for Companion only. Already paired or revoked keys cannot be registered again.
5. Leave the target empty for the server. For a paired desktop, open its Remote page, enable **Accept Companion commands** and copy its Target device ID into the button. The controller must reach the host over a trusted local network.
6. Switch off an individual controller in Remote to disable commands without restoring normal client access. Revoke lost devices in server settings. Replacing the host certificate requires checking and updating the pinned certificate.

## Build and release

In integrations/companion with Node 22.22.x run npm ci --ignore-scripts, npm test and npm run build. The official Bitfocus packager builds the importable module with its runtime dependencies and license inventory. The companion.yml workflow checks the download path, imports the extracted module, and stages the bitfocus-companion artifact for release. Publish ampverse-core-2.0.0-alpha.58.tgz alongside the app under v2.0.0-alpha.58 after the batch passes. Bump the download path together with the package and manifest versions when shipping a new module.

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

Guest session actions require Remote. Only installed engines can receive their actions.

## Delivery

Each signed WebSocket packet carries a request envelope under params. Core stamps Companion after verification. The endpoint rejects browser origins. The server verifies the device, timestamp, nonce, signature and explicit grant on every call. See crates/engines/server/src/auth.SOURCES.md for signing details.

A target wraps the single action in server.command with device, engine, method and params. The server accepts only the actions in the table. Queued means accepted for delivery. The paired client polls over pinned TLS and emits server.command with id and ok on execution. Delivery is at most once. Commands expire after 30 seconds, with 32 pending per client and 256 total. No queued commands survive server restart.
