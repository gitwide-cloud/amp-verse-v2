# AMP Verse v2 · Full alpha.14 · 90570c9

## Remote

Remote is for controlling a desktop or server from another AMP Verse client. Its guest sessions let people request music without giving them control of the host. DJ and Discord extend Remote when available.

**What you can try today** — Use the developer console for guest sessions, permission changes, search, requests and QR delivery. The session link currently returns JSON. The Remote screen, guest web page and paired-client playback controls are unfinished.

| Feature | Available in this build | Still to come |
| --- | --- | --- |
| Client control | Off by default. The target can set or remove a password. The engine checks LAN addresses and limits repeated failed attempts. | A paired client controlling playback, queue and volume on a server or desktop over the LAN. Setting a password alone does not start a control listener. |
| Guest permissions | Search and requests start enabled. The host can independently allow viewing playlists, switching playlists, Play Next, Play Now and Skip. Approval before queueing is optional. | Hiding disabled actions on the guest page. The engine already rejects them. |
| Host controls | Start or end sessions, change permissions live, inspect guests, approve requests and block guests. Each guest can have three outstanding requests. | A host dashboard across devices. |
| Remote without DJ | Remote holds approved requests for the session. The host can play next, play now or remove a request. Player keeps the existing queue. Ending the session clears the waiting list. | Independent installation through the add-on manager. This Full package includes DJ. |
| Remote with DJ | Requests go to DJ⚡Ai. Session switches govern Play Next, Mix Now and Skip. During manual mixing the DJ decides when to play requests. | Direct paired-client deck and mixer controls. Guests do not receive those controls. |
| Guest web UI | Local polling endpoints, a session URL and a QR image URL. Stopping or replacing the session invalidates its link. | A phone-friendly song browser and request page. Guests will need neither an app nor device pairing. |
| External guest links | A Cloudflare Quick Tunnel adapter is available when a trusted cloudflared executable is configured. Sessions default to this computer only. | Live tunnel validation, custom domain setup and the temporary HTTPS port fallback with an IP exposure warning. |
| Discord | A simulated gateway tested one-time admin pairing, guild checks, role restrictions and guest command routing. Web and Discord requests use the same permission switches. | Live bot connection, slash-command registration and voice-channel radio. |

### Discord combinations

- **Remote alone** supports guest commands without Cast. The command paths are `/pair`, `/request`, `/playlists`, `/switch`, `/next`, `/playnow` and `/skip`.
- **Cast alone** is intended for radio. A request gets “Requests are off here”.
- **Both** share one bot. Turning off radio should leave an active guest session running. Stopping a session ends guest commands.
- **Without Discord**, Remote guest sessions still work through the web endpoints and QR link.

### Try a local guest session

1. On Windows start `Test-server.cmd` from the matching Windows test folder. Open `http://127.0.0.1:18790/dev/engines` and select `remote`. Use a disposable profile and generated audio.
2. Send `session_start` with `{}`. Open the returned `url` and `qr` on the same computer. Expect permission data and a QR image. Keep both links private.
3. Send `session_set` with `{"switches":{"request":false}}`. Refresh the session URL to see the change. This replaces the policy and resets omitted switches to defaults.
4. Send `session_stop` with `{}`. The old link should no longer work. Stop the server with Ctrl+C.

### Verification

The Windows server started 20 engines. All 18 browser tests passed, including guest polling, policy changes and session shutdown. Standalone Remote and Player tests used temporary profiles, simulated engine replies and null audio output. No public tunnel, live Discord bot or real guest device was used. The Linux x86-64 server passed static compatibility checks only. The Windows installer is unsigned. These packages remain local.

## Cast and optional extensions

Cast owns audio delivery. It should send one mix to multiple outputs at once and remember each output’s timing adjustment so you can line up rooms and devices by ear. DLNA and Google Cast audio belong in Cast. A separate plug-in should never be required for those functions.

In this build the engine accepts 48 kHz stereo audio through `push_pcm`, supports multiple outputs, and saves per-output delays. It can discover DLNA receivers and use explicitly configured Google Cast receivers. The live Player and DJ mix still needs to be connected. Physical speaker sync and long-running playback have not been verified.

The add-on manager is intended to install, update, disable and remove independent packages. An add-on can also offer extra functions to another installed add-on. Video and NDI are examples of possible third-party extensions. Neither is included in Cast. Removing an extension should leave audio casting, device settings and timing adjustments intact. Third-party installation is pending.
