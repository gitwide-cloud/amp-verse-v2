# AMP Verse v2

AMP Verse is a self-hosted music app. Rust engines communicate through Core, with a Svelte client shared by the desktop and web hosts. The first alpha provides a development console at /dev/engines.

Install Rust via rustup, Node 24, pnpm 11.25.0 and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/). From ui run `pnpm install --frozen-lockfile` and `pnpm -r build` before compiling Rust.

- For the server run `cargo run -p amp-server` at the repository root and open http://127.0.0.1:18790/dev/engines.
- For desktop run `cargo run -p amp-desktop`. On Windows build the NSIS installer from hosts/desktop with `pnpm dlx @tauri-apps/cli@2.13.1 build --bundles nsis`.
- See [Android](docs/ANDROID.md) for unsigned Lite and Full builds and manual signing.

Set AMP_TEST_PROFILE to an empty temporary directory for manual checks. Run `cargo test --workspace` at the root and `pnpm e2e` in ui with Chromium installed and the server running. See [the API](docs/ENGINE_API.md) and [batch log](docs/BATCH_LOG.md).

See [build notes](docs/BUILD_NOTES.md) for Remote, guest sessions, the web UI, Discord and DJ integration in the latest local test packages.
