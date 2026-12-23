# Building catalog packages

Use a separate staging folder for each platform. Put the package manifest, README, icon, licenses and runtime files there. Include only the current platform in `entry` and place its built executable under `bin/<platform>/`. Keep source files, build caches and credentials out of staging.

Run `node tools/addon-stage.mjs addons lab linux-x64 target/release/lab stage` with a fresh destination. The tool takes the platform binary from the build output and copies only addon.json, README.md, icon.png, LICENSES, web and assets from the add-on source. Everything inside those runtime folders is public package content. The source manifest keeps the full platform list.

For example, to check a Linux x64 Lab build, run these commands with the output outside staging.

```sh
amp-addon pack stage --out lab-2.0.0-linux-x64.ampaddon --catalog-id lab
amp-addon check lab-2.0.0-linux-x64.ampaddon --catalog-id lab
```

The expected ID must match the package and be recognized by the host. Check prints JSON metadata to standard output and warnings to standard error. These commands never run the package. The catalog flag authorizes no installation. The host must verify the signed index, the release artifact digest, the manifest and the files before treating a package as official.

Community builders use ordinary `pack` and `check`. Local imports reject catalog IDs even if the package was built with the catalog flag.

## Preparing the index

Run `node tools/addon-index.mjs matrix addons` with Node 24 to list one job per platform in each `addons/<id>/addon.json`. The output includes the expected asset filename and runner. Use that filename when packing each single-platform build.

Collect only those packages into one directory. Run `node tools/addon-index.mjs index addons <directory> <path-to-amp-addon>` to produce the unsigned JSON on stdout. The tool checks every package against its source manifest, computes each SHA-256 over the complete ZIP and records the largest platform download as the catalog size. Empty catalogs, missing platforms, extra files and inconsistent metadata stop generation.

The tool does not publish anything. Only the release process may sign the exact output bytes with Pedro's configured signing key.

### CI build inputs

Each source directory uses an independent Rust workspace (an empty `[workspace]` in its Cargo.toml), a committed Cargo.lock, and one binary named after its ID. CI builds the native binary on a runner for each manifest platform. The entry path in the ZIP may rename it. An empty source list skips packaging. CI uploads checked packages and an unsigned catalog for inspection. No signing key or release write access is available to these jobs.

To run the same native build locally from the repo root, build `cargo build --locked -p amp-addon-cli`, then run `node tools/addon-build.mjs addons/lab target/debug/amp-addon .` (use amp-addon.exe on Windows). This compiles trusted sources only. It stages, packs and checks the native platform in a temporary folder before copying the package to the output directory. Existing files are never overwritten. This command does not sign or publish.

### Local publication

Run `amp-addon publish addons/lab --out .` at the trusted checkout root to build and check a native package without uploading. The CI jobs use this mode. Node 24 and Cargo are required. Add-on builds execute Rust build scripts, so never use this developer command on imported packages.

To upload the native package, run `amp-addon publish addons/lab` in a clean checkout with GitHub CLI authenticated for gitwide-cloud/amp-verse-v2. The command creates the versioned release at HEAD if absent, or adds the platform asset without overwriting existing files. It does not publish the signed index. Keep private files outside all runtime folders.

### Local catalog signing

Pedro supplies the public key in `addons/index.pub` and keeps the private key outside the checkout. From a clean trusted release checkout with Node 24, GitHub CLI and minisign, run `amp-addon index --sign <key-file>` after all platform packages have been published. The command downloads the exact versioned assets, checks the packages, signs the index, verifies it against the host public key, and publishes the pair and both builder files to `addon-index`. It refuses the placeholder public key. A partial upload may temporarily leave a mismatched pair. Clients reject that pair and retain the last verified catalog.

## Standalone engine tests

Cast, DJ, Downloader, Lab, Podcasts and Remote each build a native process. DJ includes its automation engine. Lab includes filters. Remote includes Discord. The manager starts the process only after enable. Each package has an isolated profile. The catalog requires a trusted minisign key before distribution through Browse.

For a local test, build amp-addon-cli and the requested amp-package-<id> with Cargo, then run Node 24 from the repository root with an existing empty output folder. For example, on Windows run
`node tools/addon-test.mjs lab target/debug/lab.exe target/debug/amp-addon.exe output`.
The command stages the actual binary under a Community test ID, checks the package, imports it into a temporary manager, enables it, calls a method and disables it. Only run it with a trusted build.

The test IDs do not replace built-in modules. The original screens remain bound to their existing IDs. Alpha 22 supports request/reply calls with a five-second proxy deadline. Live event forwarding, cross-module calls outside the host permission list and Android service execution are not covered by these packages. Downloader requires a configured provider for real downloads.
