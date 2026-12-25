# Shared Discord command gateway

Desktop and server Remote include a Discord command client. It stays disconnected at launch. No Engine API method accepts a credential or unverified role claims.

1. Use a dedicated Discord application with bot and application command access in one guild. The host must have its bot credential provisioned out of band in the OS keyring for service `cloud.gitwide.ampverse.discord`, account `bot`. No token picker or account setup is included.
2. Grant Remote `discord` and `net.internet`. Call `remote.discord.connect` with a numeric guild ID as a string. The optional `register` flag defaults to false. Setting it true creates missing [guild commands](https://docs.discord.com/developers/interactions/application-commands) for this bot. It skips existing names, does not delete commands, and can leave a partial set if rate limited. Reconnect with registration after resolving the issue.
3. Poll `remote.discord.gateway_status`. States are `stopped`, `registering`, `registration_failed`, `connecting`, `connected`, `reconnecting`, and `rejected`. Confirm the paired guild using `remote.discord.status`. A connection alone grants no control.
4. For first pairing, use `remote.discord.pair_code` and have a guild administrator enter the five-minute code through /pair. Start a Remote guest session and enable the desired switches. /request autocomplete uses the same request permission and public search as the session.
5. `remote.discord.disconnect` keeps the pairing. Unpairing disconnects, clears roles and removes the credential. Removing either network or Discord consent disconnects the standalone gateway. Regranting alone never starts it.

On Linux the standalone Remote executable looks only for the current user's private `/run/user/<uid>/bus` Unix socket. Before starting its runtime it re-executes the same binary with the three AMP variables and the derived D-Bus address. It never copies the desktop environment, reads a credential from a file, or launches a session bus. The session must already provide an unlocked Secret Service collection. A headless account without a user session can use the rest of Remote. A custom session bus path is unsupported in standalone mode.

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

The transport verifies TLS with the OS trust store, uses fixed Discord hosts, caps inbound frames at 1 MiB and forbids HTTP redirects. Callback requests have no bot Authorization header. A simulated WebSocket peer and in-memory REST adapter exercise transport routing without accounts or external requests. Live service interoperability remains unverified. Voice-channel audio, Android hosting, bulk command updates, resumable sessions and automatic startup are outside this implementation.
Pairing requires the [Discord administrator permission](https://docs.discord.com/developers/topics/permissions). The gateway checks the member permission bits before consuming the passkey.
