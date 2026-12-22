# Shared Discord command gateway

The host supplies a bounded authenticated Discord socket and callback transport via `GatewayIo`. Call `Discord::serve_gateway` with the instance that issued the pairing code. This is a Rust adapter only. No Engine API method accepts a credential or unverified role claims.

The [Gateway](https://docs.discord.com/developers/events/gateway) loop handles Hello, Identify, heartbeat requests and acknowledgements, Ready, sequence replay suppression, and disconnects on Reconnect or Invalid Session. The caller handles reconnect backoff and a fresh session. A duplicate sequence cannot submit a second song.

The [interaction callback](https://docs.discord.com/developers/interactions/receiving-and-responding) is deferred ephemerally before invoking Core. Final replies disable mentions. Only a guild member from the ready application may issue commands. Pair uses the one-time invite and stores the bot credential through the supplied vault. The interaction token stays in the transport layer.

| Command | String option | Route |
|---|---|---|
| /pair | code | Discord invite |
| /request | song | Remote request |
| /playlists | none | Remote playlists |
| /switch | playlist | Remote switch |
| /next | request | Remote next |
| /playnow | request | Remote playnow |
| /skip | none | Remote skip |

Remote enforces session switches after Discord checks the guild and configured roles. A missing Remote engine produces the Cast-only request message.

The fake gateway test uses local frames and a memory vault. It exercises pairing, pre-Ready rejection, duplicate suppression, guild validation, a heartbeat, ephemeral responses, Cast-only behavior, and a second session with Remote enabled. No Discord credentials or external connections are required.

The network socket, REST callback implementation, slash-command registration, production token provisioning, concurrent host driver and voice-channel audio remain unconnected. This module alone does not launch a live bot.
Pairing requires the [Discord administrator permission](https://docs.discord.com/developers/topics/permissions). The gateway checks the member permission bits before consuming the passkey.
