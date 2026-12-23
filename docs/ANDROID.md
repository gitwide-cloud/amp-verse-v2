# Android phone and TV

The same app ID serves phone and TV. The UI engine selects layout from the client report. Lite and Full share an application ID. Both open the main UI and include basic Genius and the server client. Full also bundles Podcasts, Cast and Remote. Neither includes DJ, Lab, Downloader or the Quick and Deep analysis workers. The separate add-on APKs in hosts/android/editions.json are planned and not yet available.

Use PowerShell 7.3+, Node, pnpm, Rust, JDK 17, Android SDK with recent build tools, NDK, CMake, Perl and make. Set JAVA_HOME, ANDROID_HOME and NDK_HOME. Use a working directory supporting symlinks and consistent canonical paths. From the repository root run

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
./tools/build-android.ps1 -Edition lite
./tools/build-android.ps1 -Edition full
```

The script checks dependencies and launcher categories and expects an unsigned release APK for ARM64 and x86_64. It never installs the app. Run only the dependency checks with `node tools/check-android.mjs`.

The Unsigned Android workflow runs the same script for both editions on hosted Linux runners. Its artifacts are unsigned universal APKs. The script checks for the Rust host in both ABI directories before copying the output. No signing or device access is required to build.

## Manual signing by Pedro

Save only your trusted unsigned APKs in `target/android`. Verify downloads against the Android checksums on the release. Use PowerShell 7.3+, Java on PATH and Android SDK Build Tools 35 or newer. Set `ANDROID_HOME`, `ANDROID_BUILD_TOOLS_VERSION`, `AMP_ANDROID_KEYSTORE` (existing keystore outside the repository) and `AMP_ANDROID_ALIAS`. Use the same signing certificate for both editions and all add-on APKs.

From the repository root, preview the output names, then sign locally.

```powershell
./tools/sign-android.ps1 -Folder ./target/android -WhatIf
./tools/sign-android.ps1 -Folder ./target/android
```

The script prompts once, uses the keystore password on standard input, and expects the key to use that same password. Each signed APK appears next to its unsigned original after verification. Existing outputs block the batch. Choose one edition to install. Neither signing nor preview installs anything.

Android documents [alignment](https://developer.android.com/tools/zipalign) and [APK signing](https://developer.android.com/tools/apksigner). Align before signing. Emulator validation remains pending.

## GitHub downloads

After signing and verifying both editions, run `./tools/stage-android.ps1 -Folder <signed-folder> -Destination <release-folder> -Aapt <absolute-aapt-path>` using absolute paths. Publish the staged files and include each in SHA256SUMS.txt. Link only the versioned names in release notes and user downloads, for example `amp-verse-full-v2.0.0-alpha.20.apk` and `amp-verse-lite-v2.0.0-alpha.20.apk`. The identical unversioned files keep the Alpha 19 updater working.
