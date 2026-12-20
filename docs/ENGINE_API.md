# AMP Verse engine API v1

Each message is one JSON object. The sender chooses a unique unsigned 64-bit request ID per connection. JavaScript callers should stay within the safe integer range. Engine IDs match `[a-z][a-z0-9.]{0,31}` including `dj.ai`. Keep the engine and method fields separate, including for methods such as `settings.get`.

```json
{"kind":"request","id":1,"engine":"demo","method":"echo","params":{"hello":"v2"}}
{"kind":"reply","id":1,"ok":{"hello":"v2"}}
{"kind":"request","id":2,"engine":"demo","method":"fail","params":{}}
{"kind":"reply","id":2,"error":{"code":"failed","message":"Demo failure."}}
{"kind":"subscribe","topics":["demo.*","core.engines"]}
{"kind":"announcement","engine":"demo","topic":"demo.clock","seq":1,"data":{"unix_ms":1700000000000}}
{"kind":"unsubscribe","topics":["demo.*"]}
```

A reply carries exactly one of `ok` and `error`. Error messages are user-facing and must omit paths and secrets. Codes are `not_found`, `bad_params`, `not_installed`, `not_implemented`, `busy`, `denied`, `timeout` and `failed`. Announcement sequence numbers increase by one per engine across all its topics. A gap can indicate missed events or a filtered subscription.

The host and Core assign the origin. Request decoding ignores any origin supplied by a client. Origin kinds are `local_ui`, `paired_device` (device ID), `guest` (session), `companion`, `discord` (optional session) and `engine` (engine ID).

## Methods

All methods below allow only `local_ui`. Timeouts are in milliseconds.

| Engine | Method | Parameters | Result | Timeout |
| --- | --- | --- | --- | ---: |
| core | manifest | {} | Array of manifests with state | 5000 |
| core | ping | {} | `"pong"` | 5000 |
| core | settings.get | {engine} | Settings object for that engine | 5000 |
| core | settings.set | {engine, value} | Replaces one section with the supplied object and returns null | 5000 |
| core | log.tail | {limit?} | Recent records in chronological order, default 100, maximum 1000 | 5000 |
| demo | echo | Any JSON | Same JSON | 5000 |
| demo | fail | {} | Error `failed` | 5000 |
| demo | slow | {} | Error `timeout` during a ten-second sleep | 1000 |
| demo | panic | {} | Triggers engine recovery | 5000 |

Each manifest has an `id`, semantic `version`, `methods` (each with `name`, `allowed` and `timeout_ms`), `topics` and `depends_on` engine IDs. Core adds the current `state` alongside these fields.

## Topics

- `core.engines` sends `{id,state}` when an engine starts, stops, restarts or fails. Refresh `core.manifest` to retrieve the full registry.
- `demo.clock` sends `{unix_ms}` once per second.

## Engine lifecycle

The [SDK](../crates/amp-engine-sdk/src/lib.rs) defines the asynchronous `Engine` trait. An engine exposes `manifest()`, receives its context in `start(ctx)`, answers `handle(req, &ctx)` with an outcome and releases resources in `stop()`. Dependencies start first. Use `ctx.ask(engine, method, params)` for all engine calls and `ctx.announce(topic, data)` for events. `ctx.settings()` accesses only the engine's section and `ctx.data_dir()` points to `<profile>/engines/<id>/`. Tests can supply a `FakeCore` with configured replies.

Core checks installation and origin permissions before routing to each engine's task. A full 256-request inbox returns `busy` immediately. Core drops late replies after the method deadline. It restarts the engine once after a panic. Another panic within 60 seconds marks the engine failed.

Core writes `<profile>/settings.json` by atomic replacement and preserves unknown sections. The log at `<profile>/logs/core.log` rotates at 5 MB with three files. Entries contain engine, method, origin kind, outcome code and elapsed time. Keep parameters out of logs.

## Transports and bindings

The TypeScript client in `ui/api/client.ts` chooses the transport for `request(engine, method, params)` and `subscribe(topics, cb)`. Tauri uses the command `api_send(envelope)` and event `api` for replies and announcements on desktop and, from Phase Q, Android. Browsers open a WebSocket at `GET /api` and send one envelope per text frame. Until Phase J the server binds only to `127.0.0.1:18790`.

Edit [amp-api](../crates/amp-api/src/lib.rs) for wire changes. Run `bash tools/gen-ts.sh` to regenerate `ui/api/types.ts` with ts-rs and commit the result. CI checks for drift.
