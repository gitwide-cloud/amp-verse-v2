#!/usr/bin/env bash
set -euo pipefail
tools=$(find "$ANDROID_HOME/build-tools" -mindepth 1 -maxdepth 1 -type d | sort -V | tail -1)
sdk=$(find "$ANDROID_HOME/platforms" -name android.jar | sort -V | tail -1)
export PATH="$tools:$JAVA_HOME/bin:$PATH"
out=$PWD/target/android-services
mkdir -p "$out/classes" "$out/test"
javac --release 17 -d "$out/test" hosts/android/service/cloud/gitwide/ampverse/addon/SourceArchive.java tools/SourceArchiveTest.java
java -ea -cp "$out/test" cloud.gitwide.ampverse.addon.SourceArchiveTest
javac --release 17 -d "$out/test" hosts/android/service/cloud/gitwide/ampverse/addon/BookTree.java tools/BookTreeTest.java
java -ea -cp "$out/test" cloud.gitwide.ampverse.addon.BookTreeTest
bash tools/android-aidl.sh "$out/java"
javac --release 17 -classpath "$sdk" -d "$out/classes" $(find "$out/java" hosts/android/service -name '*.java')
d8 --min-api 26 --lib "$sdk" --output "$out" $(find "$out/classes" -name '*.class')
ids=$(jq -r '.addon_apks[]' hosts/android/editions.json)
version=$(jq -r .version hosts/android/tauri.conf.json)
code=$(jq -r .bundle.android.versionCode hosts/android/tauri.conf.json)
args=()
for id in $ids; do args+=(-p "amp-package-$id"); done
export RANLIB_aarch64_linux_android="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ranlib"
export RANLIB_x86_64_linux_android="$RANLIB_aarch64_linux_android"
export RUSTFLAGS="-C link-arg=-Wl,-z,max-page-size=16384"
export CARGO_PROFILE_RELEASE_STRIP=symbols
bin="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin"
for arch in aarch64 x86_64; do
  target=$arch-linux-android
  abi=x86_64
  if [[ $arch == aarch64 ]]; then abi=arm64-v8a; fi
  export "CC_${arch}_linux_android=$bin/${target}26-clang"
  export "CXX_${arch}_linux_android=$bin/${target}26-clang++"
  export "AR_${arch}_linux_android=$bin/llvm-ar"
  export "CARGO_TARGET_${arch^^}_LINUX_ANDROID_LINKER=$bin/${target}26-clang"
  cargo build --target "$target" --locked --release --lib "${args[@]}"
  mkdir -p "$out/lib/$abi"
  for id in $ids; do
    "$bin/llvm-nm" -D "target/$target/release/libamp_addon_$id.so" > "$out/$id.symbols"
    for method in boot dispatch; do
      grep -F "Java_cloud_gitwide_ampverse_addon_AmpAddonService_$method" "$out/$id.symbols"
    done
  done
  for id in $ids; do cp "target/$target/release/libamp_addon_$id.so" "$out/lib/$abi/"; done
done
python3 tools/test-mobile-extract.py
python3 tools/android-extractor.py "$out"
for id in $ids; do
  stage="$out/$id"
  mkdir -p "$stage/res/"{values,raw,mipmap-anydpi-v26}
  cp -r hosts/android/addon-res/"$id"/mipmap-* "$stage/res/"
  cp hosts/android/res/mipmap-anydpi-v26/ic_launcher.xml "$stage/res/mipmap-anydpi-v26/"
  cp hosts/android/res/values/amp_launcher.xml "$stage/res/values/"
  cp "addons/$id/addon.json" "$stage/res/raw/addon.json"
  name=$(jq -r .name "$stage/res/raw/addon.json")
  if [[ $id == lab ]]; then name=Labs; fi
  permissions='<uses-permission android:name="android.permission.INTERNET"/>'
  picker=""
  if [[ $id == bookshelf ]]; then
    picker='<activity android:name="cloud.gitwide.ampverse.addon.BookFolderActivity" android:exported="true" android:permission="cloud.gitwide.ampverse.v2.permission.ADDON" android:excludeFromRecents="true" android:theme="@android:style/Theme.Translucent.NoTitleBar"/>'
    permissions='<uses-permission android:name="android.permission.READ_MEDIA_AUDIO"/>
  <uses-permission android:name="android.permission.READ_EXTERNAL_STORAGE" android:maxSdkVersion="32"/>'
  fi
  cat >"$stage/AndroidManifest.xml" <<EOF
<manifest xmlns:android="http://schemas.android.com/apk/res/android" package="cloud.gitwide.ampverse.v2.addon.$id" android:versionName="$version" android:versionCode="$code">
  <uses-sdk android:minSdkVersion="26" android:targetSdkVersion="37"/>
  $permissions
  <queries><package android:name="cloud.gitwide.ampverse.v2"/></queries>
  <application android:allowBackup="false" android:extractNativeLibs="true" android:icon="@mipmap/ic_launcher" android:label="AMP Verse $name">
    $picker
    <service android:name="cloud.gitwide.ampverse.addon.AmpAddonService" android:exported="true" android:permission="cloud.gitwide.ampverse.v2.permission.ADDON">
      <intent-filter><action android:name="cloud.gitwide.ampverse.ADDON"/></intent-filter>
      <meta-data android:name="amp.addon.id" android:value="$id"/>
      <meta-data android:name="amp.addon.api" android:value="1"/>
      <meta-data android:name="amp.addon.manifest" android:resource="@raw/addon"/>
    </service>
  </application>
</manifest>
EOF
  apk="$out/amp-addon-$id-$version-unsigned.apk"
  aapt2 compile --dir "$stage/res" -o "$stage/res.zip"
  aapt2 link -I "$sdk" --manifest "$stage/AndroidManifest.xml" -o "$apk" "$stage/res.zip"
  (cd "$out" && zip -q "$apk" classes.dex lib/{arm64-v8a,x86_64}/libamp_addon_"$id".so)
  if [[ "$id" == downloader ]]; then
    (cd "$out" && zip -q -0 "$apk" lib/{arm64-v8a,x86_64}/{libpython,libqjs,libamp_runtime}.so)
    test "$(unzip -Z1 "$apk" | grep -c '/libamp_runtime.so')" = 2
  fi
  unzip -tq "$apk"
  test "$(unzip -Z1 "$apk" | grep -c '/libamp_addon_')" = 2
  if [[ "$id" == bookshelf ]]; then
    aapt dump xmltree "$apk" AndroidManifest.xml > "$stage/manifest"
    grep -F "cloud.gitwide.ampverse.addon.BookFolderActivity" "$stage/manifest"
    aapt dump permissions "$apk" > "$stage/permissions"
    grep -F "android.permission.READ_MEDIA_AUDIO" "$stage/permissions"
    grep -F "android.permission.READ_EXTERNAL_STORAGE" "$stage/permissions"
    if grep -F "android.permission.INTERNET" "$stage/permissions"; then exit 1; fi
  fi
  aapt dump badging "$apk" > "$stage/badging"
  grep -F "name='cloud.gitwide.ampverse.v2.addon.$id' versionCode='$code'" "$stage/badging"
done
