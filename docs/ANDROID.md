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

Set AMP_ANDROID_KEYSTORE to your existing keystore path and AMP_ANDROID_ALIAS to its alias. Set ANDROID_BUILD_TOOLS_VERSION to the installed version, such as 35.0.0. Choose lite or full. Enter credentials interactively when prompted.

```powershell
$PSNativeCommandUseErrorActionPreference = $true
$ErrorActionPreference = "Stop"
$edition = "full"
$tools = Join-Path $env:ANDROID_HOME "build-tools/$env:ANDROID_BUILD_TOOLS_VERSION"
$base = "target/android/amp-verse-$edition"
& "$tools/zipalign.exe" -P 16 -v 4 "$base-unsigned.apk" "$base-aligned.apk"
& "$tools/apksigner.bat" sign --ks $env:AMP_ANDROID_KEYSTORE --ks-key-alias $env:AMP_ANDROID_ALIAS --out "$base.apk" "$base-aligned.apk"
& "$tools/apksigner.bat" verify --verbose "$base.apk"
```

Android documents [alignment](https://developer.android.com/tools/zipalign) and [APK signing](https://developer.android.com/tools/apksigner). Align before signing. Emulator validation remains pending.
