# AMP Verse V2 engineering handoff

Last verified 2027-01-01 against Alpha 74. Start with [AGENTS.md](AGENTS.md) and current open [codex issues](https://github.com/gitwide-cloud/amp-verse-v2/issues?q=is%3Aissue+is%3Aopen+label%3Acodex), including comments. Treat this as a dated operational snapshot. Recheck versions, devices and service health before changing anything.

## Independent workspace and new Codex sessions

Select **V:\AMPVerse-v2\Import333** as the local Codex project folder. Name it **AMPverse V2**. Start a new local chat in that folder. Read [AGENTS.md](AGENTS.md) and this document. No previous chat, combined project or V1 files are required. Pedro owns the project. ChatGPT leads architecture, design and independent review. Local Codex implements and tests all layers, builds, signs and deploys.

```powershell
. V:\AMPVerse-v2\Enter-Import333.ps1
Get-Location
git status -sb
git rev-parse HEAD
git rev-parse --git-common-dir
git worktree list
git ls-remote origin HEAD
```

Workspace branch at separation **docs/v2-workspace** was created from **04bd70f267f64c6ec83ba83ea39d976121f7a991**, the handoff on top of tested Alpha 74. Use the live HEAD command above for the documentation commit and subsequent changes. The previous local branch alpha/73-stream-roaming at 4127a8a remains available. It was two commits ahead of its tracking branch and backed by fix/73-cache-ci. Avoid switching to stale main or merging other work automatically.

### What is shared intentionally

- V: maps to `\\LAG-qnap\Dev`. Import333 is an existing linked worktree of the dedicated AMPverse V2 Git repository. The shared object store and refs live in `V:\AMPVerse-v2\Source\.git`. Keep that directory intact. Source itself was on codex/source-upload-319 with an unresolved merge in remote/src/profiles.rs and server/src/lib.rs and web_server.rs. Do not resolve, prune, reset or clean those worktrees as part of setup.
- The local parent AGENTS.md enforces V: storage. The machine-local Enter-Import333.ps1 wraps the legacy Enter.ps1 which selects Source and redirects TEMP, TMP, Cargo, Rust, pnpm, Playwright and LOCALAPPDATA to Build. The wrapper returns to Import333, trusts only the extra specific worktree path in this process, selects the installed Android tools and allocates a fresh test profile path. Do not run the legacy script alone for current work. Use a fresh shell for production diagnostics so development redirects do not obscure installed state.
- The Windows account, Git credential helper, protected signing identities, Visual Studio tools, Node, GitHub Actions and separate GitWide hosting remain external. OFFICECOMP and authorized Android devices are runtime/test endpoints. Credentials do not belong in the checkout. No tracked application or build-script path to the old combined workspace was found.
- If the share cannot create pnpm links, use the hosted clean CI build from the pushed branch. Do not change global Git safety, Windows permissions or pnpm settings to work around share limitations. Keep temporary local experiments under Build. The app workflow runs on pushes, while release artifacts and publication are separate steps.

## Where to start

| Resource | Role |
| --- | --- |
| ROG Windows laptop | Build/signing machine and client. Restarting it should not take down the household server. Avoid interrupting media use. |
| `V:\AMPVerse-v2\Import333` | Active Codex root. Keep builds on V: or GitHub Actions. |
| `V:\AMPVerse-v2\Build` | External build cache, Rust homes (`cargo`, `rustup`), targets, Android tools and artifacts. Keep outside Git. |
| `Build\android` | JDK in `jdk`, SDK in `sdk`, NDK in `sdk\ndk\29.0.14206865`, ADB in `sdk\platform-tools`. Build Tools 36.0.0 used for verification. Ignore obsolete V1 downloader SDK paths. |
| `Build\artifacts\AMP74-3e2f997` | Verified CI ZIPs, extracted packages, APK signing work area, signed catalog and final `publish` directory. Alpha 71 reference files are under `AMP71-df11dbf\publish`. Never reuse a release staging folder for another SHA. |
| OFFICECOMP | Household server. Last directly verified on Alpha 72. Check actual installed version before deploying. |
| `%APPDATA%\AMP Verse v2` | Windows user data. Preserve settings.json, engines, add-ons, profile data and pairing state. Inspect `logs\core.log` locally. Check the running account before looking for data. |
| GitWide Software | Separate hosted source. [Install page](https://gitwide-software.beadeddeer33.chatgpt.site/#install). Both download surfaces were updated in website commit `56130a0`. |

### Source of truth

- [Repository](https://github.com/gitwide-cloud/amp-verse-v2) defaults to `main`. [PR #368](https://github.com/gitwide-cloud/amp-verse-v2/pull/368) was open from `alpha/74-icq-reconnect` to `alpha/73-stream-roaming`. Do not assume main contains the release. Older draft #367 is superseded.
- [Alpha 74](https://github.com/gitwide-cloud/amp-verse-v2/releases/tag/v2.0.0-alpha.74) is a published prerelease built at `3e2f99777e211531e1230e95d140faa8e2050002`. The subsequent PR head `d9eef5bee283d9bf73884de0bc75634ad04544e0` changed only `ui/tests/icq.spec.ts`. Use that tested head for follow-up work. The test manifest must include both server and ICQ.
- Alpha 73 playback changes from `fix/73-cache-ci` are included. The Alpha 72/73 release drafts were never the public update channel. Do not promote them over 74.
- Only for disaster recovery in a separate empty location under the V2 tree, run the following. Compare main and the current PR before integrating. Do not reset an existing checkout.

```powershell
git clone https://github.com/gitwide-cloud/amp-verse-v2.git amp-v2-work
Set-Location amp-v2-work
git fetch origin --tags
git status -sb
git switch -c work/next origin/docs/v2-workspace
git log --oneline HEAD..origin/main
git diff --stat v2.0.0-alpha.74 HEAD
```

## Build and CI

Use PowerShell 7.3+, Git, Node 24, pnpm 11.25.0, Rust 1.100.1 with rustfmt and Clippy, Python, FFmpeg, CMake and platform build tools. Windows needs MSVC C++ tools, Windows SDK, WebView2 and NSIS. Linux packages are listed in [test-build.yml](.github/workflows/test-build.yml), including WebKitGTK 4.1, GTK dependencies, ALSA, D-Bus and Opus. For Android use Java 17, SDK, NDK, both Rust targets and the environment in [ANDROID.md](docs/ANDROID.md). CI is authoritative for exact flags and staging. On the ROG, Enter.ps1 redirects CARGO_TARGET_DIR. For clean builds set it to a fresh directory under Build. Workflow-relative target paths assume the default Cargo target directory on hosted runners.

```powershell
# Repository root. Check exit status after each command.
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$env:CMAKE_POLICY_VERSION_MINIMUM = '3.5'
Push-Location ui
pnpm install --frozen-lockfile
pnpm -r test
pnpm -r build
Pop-Location
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --workspace
cargo build --locked --release -p amp-server
```

On Linux, archive the executable as shown in test-build.yml. On Windows, stage each NSIS output immediately because both editions can produce the same filename.

```powershell
Push-Location hosts/desktop
pnpm dlx @tauri-apps/cli@2.13.1 build --bundles nsis --features full -- --no-default-features
# Move the Full output outside bundle/nsis before the Lite build.
pnpm dlx @tauri-apps/cli@2.13.1 build --bundles nsis --features lite --config lite-installer.json -- --no-default-features
Pop-Location
# Server installer uses hosts/server/windows.nsi and the staged amp-server.exe.
# Follow the workflow's makensis arguments and extracted payload hash check.
```

```powershell
$tools = 'V:\AMPVerse-v2\Build\android'
$env:ANDROID_HOME = "$tools\sdk"
$env:NDK_HOME = "$tools\sdk\ndk\29.0.14206865"
$env:ANDROID_NDK_HOME = $env:NDK_HOME
$env:JAVA_HOME = "$tools\jdk"
$env:PATH = "$env:JAVA_HOME\bin;$env:ANDROID_HOME\platform-tools;$env:PATH"
rustup target add aarch64-linux-android x86_64-linux-android
./tools/build-android.ps1 -Edition full
./tools/build-android.ps1 -Edition lite
./tools/sign-android.ps1 -Folder ./target/android -WhatIf
# Run the service build in the Bash environment described in android.yml.
bash tools/android-addons.sh
```

| Workflow | Trigger and output |
| --- | --- |
| [CI](.github/workflows/ci.yml) | Push and PR both run. Parallel Windows/Linux jobs include lint, Rust, UI, generated media, browser and packaging tests. A branch with an open PR can run twice. Check existing jobs before dispatching more. |
| [Test builds](.github/workflows/test-build.yml) | Alpha/nightly pushes or manual dispatch. Download `windows` and `linux-server`. |
| [Unsigned Android](.github/workflows/android.yml) | Path-filtered push/PR or manual dispatch. Download `android-full-unsigned`, `android-lite-unsigned`, `android-services-unsigned`. The signing preview does not sign. |
| [Add-ons](.github/workflows/addons.yml) | Published v2 release or manual dispatch. Produces desktop packages and unsigned catalog for separate review/signing. |
| [Companion](.github/workflows/companion.yml) | Bitfocus integration, separate from Android service APKs. |

Alpha 74 evidence on [GitHub Actions](https://github.com/gitwide-cloud/amp-verse-v2/actions): Android 53102344260, desktop/Linux 53102344239, final branch CI 53105128573, PR CI 53105132608, add-ons 53112672573. Both final CI runs passed. [Build notes](docs/BUILD_NOTES.md) provide additional context. For a rerun inspect the failed step first. Cache upload can continue long after tests finish.

## Signing on the ROG

Keep the original signer. Never commit credentials, local signing helpers, keystores, tokens, password output, pairing links or user databases. GitHub authentication uses the configured Git credential helper. Use the signed-in Windows account and OS credential storage. Stop if a credential is missing. Do not rerun setup, generate a new identity or move private keys into CI.

### Android automatic signing

1. Check the workflow run's repository, head SHA, conclusion and artifact names. Compare each downloaded ZIP's SHA-256 to GitHub Actions' artifact digest **before** extracting. Extract to a new directory. Copy just the nine expected unsigned APKs into a clean signing inbox. Reject duplicates and unexpected inputs.
2. The signing machine has `$HOME\.android\amp-verse-v2\Sign.ps1` and `Credential.ps1`. The wrapper uses the saved local credential and verifies the filename-to-digest map. Use `-Preview` first. The tracked [manual signing tool](tools/sign-android.ps1) uses `AMP_ANDROID_KEYSTORE`, `AMP_ANDROID_ALIAS`, `ANDROID_HOME`, `ANDROID_BUILD_TOOLS_VERSION` and a secure prompt. See [Android instructions](docs/ANDROID.md). Do not supply passwords on the command line.
3. Example for a fresh, verified inbox. Hashing the files here protects against later changes and does not replace verifying the ZIPs.

```powershell
# Set $inbox to the new release signing directory first.
$signer = "$HOME\.android\amp-verse-v2\Sign.ps1"
$hashes = @{}
foreach ($apk in Get-ChildItem -LiteralPath $inbox -File -Filter '*-unsigned.apk') {
    $hashes[$apk.Name] = (Get-FileHash -LiteralPath $apk.FullName -Algorithm SHA256).Hash
}
if ($hashes.Count -ne 9) { throw 'Check edition and service inputs' }
& $signer -Folder $inbox -Hashes $hashes -Preview
# After checking the output paths
& $signer -Folder $inbox -Hashes $hashes
$bt = "$env:ANDROID_HOME\build-tools\36.0.0"
foreach ($apk in Get-ChildItem -LiteralPath $inbox -File -Filter '*.apk') {
    if ($apk.Name -like '*-unsigned.apk') { continue }
    & "$bt\zipalign.exe" -c 4 $apk.FullName
    & "$bt\apksigner.bat" verify --verbose --print-certs $apk.FullName
    & "$bt\aapt.exe" dump badging $apk.FullName | Select-String '^package:'
}
```

Compare each signed output with the corresponding published Alpha 71 APK and the installed package. Full and Lite share `cloud.gitwide.ampverse.v2` and replace one another. Keep each device on its edition. All nine Alpha 74 packages retained their respective IDs and signer, versionCode 74. Require a higher code on future upgrades. Public certificate SHA-256 (not a file checksum):

```text
9cc2af752f14783dd823eae6a8013ff28929de531945ff907ccdbbba0b850875
```

### Windows EXE signing and release integrity

- [sign-windows.ps1](tools/sign-windows.ps1) automates Authenticode signing, timestamping and verification for original Tauri `AMP Verse v2_*-setup.exe` files. Run it separately on each extracted edition **before** renaming. Use `./tools/sign-windows.ps1 -Installer $installer` and publish only the returned file after `Get-AuthenticodeSignature` reports Valid with the intended signer and timestamp.
- Requires Windows SDK x64 SignTool and a valid code-signing certificate with a private key in `Cert:\CurrentUser\My` or `Cert:\LocalMachine\My`. Use `-Thumbprint` to disambiguate. The script rejects the separate server installer and raw executable. There is no confirmed unattended end-to-end Windows signing pipeline. Alpha 74 Full, Lite, Server setup and amp-server.exe all returned **NotSigned**.
- Minisign authenticates the checksum list and updater catalog separately. Local helper `$HOME\.minisign\Sign-Catalog.ps1 -Catalog <path-to-index.json>` uses `CatalogCredential.ps1`. It expects a catalog. For SHA256SUMS.txt use the local Minisign tool and existing protected signing identity. Never print or export the unlock material. Verify both with the repository public key, for example `minisign -Vm SHA256SUMS.txt -p addons/index.pub` from the repository root with the correct manifest path. Recompute hashes after any signing or modification.

## Publish and deploy

1. Reconcile source, version in manifests, Android versionCode and CI head. Keep the release draft private until checks pass. Use matching source for all binaries. For a test-only follow-up, record and inspect the exact diff. Verify reference assets against GitHub digests.
2. Stage only intended release assets. Alpha 74 contained nine versioned APKs, two identical-content Full/Lite aliases (each matching its corresponding versioned APK), three Windows installers, standalone amp-server.exe, Linux x86_64 tarball, three builder/capability files, SHA256SUMS.txt and its detached signature. Hash the 19 payloads, excluding the checksum list and its signature. Never upload signing inputs, logs or a whole work directory.
3. Verify uploaded asset digests, then publish the versioned GitHub prerelease. Check anonymous downloads, signatures and file hashes again. Do not replace an already published binary under the same version. A fix ships with a higher version.
4. Review the separate desktop add-on workflow output. Alpha 74 kept seven desktop add-ons at 71. Android companions ship separately. Verify catalog URLs, versions, byte counts and hashes against published files. Sign index.json locally. Stage both files under temporary names on the `addon-index` release, check that the live pair has not changed, retain the previous pair, then promote the signature and index. These renames are not atomic. Restore both previous names on failure. Download and verify the public pair again, including through the normal updater. Never disable signature checks.
5. Update both the GitWide install area and V2 download dialog in the current website source. Preserve legacy links. Confirm deployed HTML and JS point to the exact case-sensitive asset URLs and test each redirect. Verify Manager → Updates with test releases enabled. Website deployment and the signed updater are separate.
6. Before rollout, capture a recoverable, access-controlled backup of server and client application state, including profile stores, requests, playlists, settings and pairings. Use a consistent export or a quiescent snapshot under the correct account. Schedule server restart around streams. Upgrade OFFICECOMP in place, verify its listeners and data, then update one client at a time. Preserve the install location and edition. If validation fails, halt rollout, keep the backup and diagnose. Never uninstall, clear app storage, reset pairing or downgrade.

## Diagnostics and device acceptance

Run server checks on OFFICECOMP. The local web UI uses 18790 and the paired listener normally uses 18791. Check actual bind settings. A reachable port alone does not prove authorization or successful sync.

```powershell
Get-Process amp-server -ErrorAction SilentlyContinue
Get-NetTCPConnection -State Listen -LocalPort 18790,18791
(Invoke-WebRequest 'http://127.0.0.1:18790/' -TimeoutSec 5).StatusCode
Get-Content "$env:APPDATA\AMP Verse v2\logs\core.log" -Tail 500 |
    Select-String 'backup_snapshot|backup_playlists|renew_access|bad_params|timeout'
# From a LAN client
Test-NetConnection OFFICECOMP -Port 18791
```

Check timestamps on both ends. Compare active ICQ identity and linked server, permissions, backup result and local mirror freshness. Prior failures included a rejected energy style, a 256 MiB backup-history limit and a transient timeout. The latest snapshot path was separated from retained archives. Preserve the history. An unchanged hash can legitimately skip upload. Redact profile details, URLs and tokens before sharing logs.

### ADB

Use a lab device and generated media for active tests. Never test against personal music, tags, cues or playlists. Pixel 7 and Pixel 10 Pro XL were on different profiles. The Pixel 10 matched the ROG during earlier checks. Confirm the actual device and profile each time. Wireless ports change. Use USB when testing network loss.

```powershell
$adb = 'V:\AMPVerse-v2\Build\android\sdk\platform-tools\adb.exe'
& $adb devices -l
& $adb mdns services
# Set $serial from the authorized device list. Verify model and version.
$pkg = 'cloud.gitwide.ampverse.v2'
& $adb -s $serial shell getprop ro.product.model
& $adb -s $serial shell dumpsys package $pkg | Select-String 'versionCode|versionName'
& $adb -s $serial shell dumpsys media_session | Select-String $pkg
& $adb -s $serial shell dumpsys audio | Select-String $pkg
& $adb -s $serial shell dumpsys power | Select-String 'AMPVerse'
& $adb -s $serial shell getprop sys.boot.reason
# Only for an authorized in-place upgrade after signer, edition and version checks
& $adb -s $serial install -r $verifiedApk
```

- Use an isolated server with a fresh `AMP_TEST_PROFILE` temporary directory and unused ports. Follow ci.yml for the debug server features and isolated pairing network. In ui run `pnpm exec playwright install chromium`, then `pnpm e2e`. For ICQ only, use `pnpm exec playwright test tests/icq.spec.ts --workers=1`.
- Seed synthetic profiles, a pending request, playlists, settings and pairing before upgrade. Compare after upgrade and restart. Verify both directions on two linked clients, including a same-count reorder, an offline edit, reconnect and a disallowed share. Confirm requests remain pending and unrelated profiles cannot see private data.
- Play at least three generated tracks longer than the crossfade, then a long stream beyond 8 MiB. Switch Wi-Fi to mobile data and back with screen locked. Record playback position, track transitions, cache progress, route changes and audio focus with timestamps. Wireless ADB loss alone says nothing about audio. Distinguish a real focus loss from a stalled stream. Respect explicit pauses. Inspect system boot reason separately for device restarts.

## Architecture and recent changes

- Rust engines live in `crates/engines`. Hosts package capabilities for desktop, server and Android. Svelte UI lives in `ui/app` with shared `ui/kit`. Use the core module/engine manifest for availability. ICQ tests must advertise both server and ICQ. Keep real access controls on the server.
- ICQ now owns profile/social operations, requests and sharing. Remote handles playback control. Alpha 74 migrates credentials while retaining originals and renews existing pairing access. Inspect `crates/engines/icq/src`, `crates/engines/server/src/icq.rs` and `ui/app/src/screens/Icq.svelte`. Avoid duplicating identity state in Remote.
- Local playlist reads use cached data. Snapshot probes avoid redundant uploads. Inspect `crates/engines/server/src/playlist_backup.rs`. Full local-first replication of all personal data remains a goal. A device catalog, playlist membership and locally available audio are separate.
- Streaming targets Opus, with local/offline MP3 playback. Android foreground playback reacts to default-network changes. `player/src/paired.rs` and `rolling.rs` under the engines tree handle range recovery and bounded buffering. Preserve the queue order after initial shuffle so prefetch remains useful. DJ planning, analysis and audio delivery can fail independently.

## Outstanding work and known reports

| Priority | Evidence and next check |
| --- | --- |
| ICQ shared playlists | [#370](https://github.com/gitwide-cloud/amp-verse-v2/issues/370) reports missing entries are dropped before copy. Preserve ordered unresolved slots even when all are unavailable. Review server playlist_backup.rs and playlists/src/people.rs and crates.rs. Keep forbidden entries private. Genius substitutions apply only to missing recordings, never replace playable tracks or modify the owner’s original. |
| Device upgrade and roaming | [#369](https://github.com/gitwide-cloud/amp-verse-v2/issues/369) release assets are live. Signature compatibility and CI passed. Alpha 74 was not installed on household devices in this release session. Verify live migration, background playback past track two and locked-screen handoff. A previous Pixel reboot recorded an IF-PMIC UVLO event. Root cause remains unconfirmed. |
| Sync and Bookshelf | Reproduce open reports [#344](https://github.com/gitwide-cloud/amp-verse-v2/issues/344), [#336](https://github.com/gitwide-cloud/amp-verse-v2/issues/336) and [#341](https://github.com/gitwide-cloud/amp-verse-v2/issues/341) with synthetic accounts. Check the actual paired Bookshelf call even if Library succeeds. |
| Release engineering | Confirm Windows certificate availability, extend signing coverage to server packages if authorized, and test the installed updater. Review PR #368 integration separately. Avoid unnecessary duplicate workflow dispatches. |
