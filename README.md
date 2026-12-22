# AMP Verse v2

AMP Verse is a self-hosted music app. Rust engines communicate through Core, with a Svelte client shared by the desktop and web hosts. The first alpha provides a development console at /dev/engines.

Install Rust via rustup, Node 24, pnpm 11.25.0 and the [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/). From ui run `pnpm install --frozen-lockfile` and `pnpm -r build` before compiling Rust.

- For the server run `cargo run -p amp-server` at the repository root and open http://127.0.0.1:18790/dev/engines.
- For desktop run `cargo run -p amp-desktop`. On Windows build the NSIS installer from hosts/desktop with `pnpm dlx @tauri-apps/cli@2.13.1 build --bundles nsis`.
- See [Android](docs/ANDROID.md) for unsigned Lite and Full builds and manual signing.

### Running desktop and server together

The desktop keeps its existing profile. The standalone server now starts with a separate profile under the same user data directory. On Windows the folders are `%APPDATA%\AMP Verse v2` and `%APPDATA%\AMP Verse v2 Server`. On Linux the defaults are `~/.local/share/amp-verse-v2` and `~/.local/share/amp-verse-v2-server`.

**Upgrading from alpha.14 or earlier** — Those builds used one folder for both hosts. No files are moved or copied automatically. The standalone server starts fresh, so plan to set up server folders and pairing again. Keep the old profile intact. A separate profile does not isolate changes to shared music files.

Set AMP_TEST_PROFILE to a different empty temporary directory per process for manual checks. This override bypasses automatic profile separation. Run `cargo test --workspace` at the root and `pnpm e2e` in ui with Chromium installed and the server running. See [the API](docs/ENGINE_API.md) and [batch log](docs/BATCH_LOG.md).

See [build notes](docs/BUILD_NOTES.md) for Cast, optional extensions, Remote, guest sessions, the web UI, Discord and DJ integration in the latest local test packages.

### Testing add-ons independently

For a local development build, select only the add-ons you want on top of Lite. For example, run `cargo test --locked -p amp-common --no-default-features --features remote --lib` to check the Remote host without DJ. Use `--features remote,dj` to test the combination. The desktop and server packages accept the same feature names with `--no-default-features`. Options are `remote`, `cast`, `dj`, `lab` and `downloader`. DJ includes DJ⚡Ai, Lab includes lab.filters, and Cast and Remote share one Discord adapter on desktop and server. These are developer build options. Installing external packages through the manager is still pending.
