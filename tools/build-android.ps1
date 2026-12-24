#requires -Version 7.3
[CmdletBinding()]
param([ValidateSet("lite","full")][string]$Edition="lite")
$ErrorActionPreference="Stop"
$PSNativeCommandUseErrorActionPreference=$true
foreach ($name in "ANDROID_HOME","NDK_HOME","JAVA_HOME") {
    $path=[Environment]::GetEnvironmentVariable($name)
    if (!$path -or !(Test-Path -LiteralPath $path -PathType Container)) { throw "Missing $name" }
}
# The NDK supplies one LLVM archive indexer for both OpenSSL targets.
$ranlib = @(Get-ChildItem -Path "$env:NDK_HOME/toolchains/llvm/prebuilt/*/bin/llvm-ranlib*" -File |
    Where-Object Name -in 'llvm-ranlib','llvm-ranlib.exe')
if ($ranlib.Count -ne 1) { throw "Expected the NDK llvm-ranlib executable" }
$env:RANLIB_aarch64_linux_android = $ranlib[0].FullName
$env:RANLIB_x86_64_linux_android = $ranlib[0].FullName
$root=Split-Path $PSScriptRoot
Push-Location $root
try {
    node tools/check-android.mjs
    pnpm --dir ui install --frozen-lockfile
    pnpm --dir ui -r build
    if ($IsLinux) { bash tools/android-aidl.sh hosts/android/generated-aidl }
    Set-Location hosts/android
    $manifest="gen/android/app/src/main/AndroidManifest.xml"
    if (!(Test-Path -LiteralPath $manifest)) {
        pnpm dlx @tauri-apps/cli@2.13.1 android init --ci --skip-targets-install
    }
    $xml=Get-Content -LiteralPath $manifest -Raw
    if (!$xml.Contains("android.intent.category.LEANBACK_LAUNCHER") -or !$xml.Contains("android.intent.category.LAUNCHER")) {
        throw "Generated project lacks the TV or phone launcher"
    }
    if (!$xml.Contains("android.hardware.touchscreen")) {
        $xml=$xml.Replace("<application",'<uses-feature android:name="android.hardware.touchscreen" android:required="false" />'+"`n    <application")
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("android.permission.ACCESS_NETWORK_STATE")) {
        $xml=$xml.Replace("<application", '<uses-permission android:name="android.permission.ACCESS_NETWORK_STATE" />
    <application')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains('android:scheme="ampverse"')) {
        $pairManifest = [xml]$xml
        $pairNs = 'http://schemas.android.com/apk/res/android'
        $mainActivity = $pairManifest.SelectSingleNode('/manifest/application/activity[intent-filter/action[@*[.="android.intent.action.MAIN"]]]')
        if (!$mainActivity) { throw "Main Android activity missing" }
        $pairFilter = $mainActivity.AppendChild($pairManifest.CreateElement('intent-filter'))
        foreach ($part in @(
            @('action','name','android.intent.action.VIEW'),
            @('category','name','android.intent.category.DEFAULT'),
            @('category','name','android.intent.category.BROWSABLE'),
            @('data','scheme','ampverse')
        )) {
            $element = $pairFilter.AppendChild($pairManifest.CreateElement($part[0]))
            [void]$element.SetAttribute($part[1],$pairNs,$part[2])
        }
        $xml=$pairManifest.OuterXml
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("android.permission.ACCESS_LOCAL_NETWORK")) {
        $xml=$xml.Replace("<application", '<uses-permission android:name="android.permission.ACCESS_LOCAL_NETWORK" />
    <application')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("android.permission.READ_MEDIA_AUDIO")) {
        $xml=$xml.Replace("<application", '<uses-permission android:name="android.permission.CHANGE_WIFI_MULTICAST_STATE" />
    <uses-permission android:name="android.permission.READ_MEDIA_AUDIO" />
    <uses-permission android:name="android.permission.READ_EXTERNAL_STORAGE" android:maxSdkVersion="32" />
    <application')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    # Pedro's A⚡V launcher icon over Tauri's default one (Android 12+ also uses it on the splash screen).
    Copy-Item -Path res/* -Destination gen/android/app/src/main/res -Recurse -Force
    if (!(Test-Path -LiteralPath gen/android/app/src/main/res/mipmap-xxxhdpi/ic_launcher_foreground.png)) { throw "Launcher icon wasn't copied" }
    $kotlin="gen/android/app/src/main/java/cloud/gitwide/ampverse/v2"
    New-Item -ItemType Directory -Path $kotlin -Force | Out-Null
    if (!$IsLinux) {
        $aidl = Get-ChildItem "$env:ANDROID_HOME/build-tools/*/aidl.exe" | Sort-Object FullName -Descending | Select-Object -First 1
        New-Item -ItemType Directory -Force generated-aidl | Out-Null
        foreach ($file in Get-ChildItem service/cloud/gitwide/ampverse/addon/*.aidl) {
            $framework = Get-ChildItem "$env:ANDROID_HOME/platforms/*/framework.aidl" | Sort-Object FullName -Descending | Select-Object -First 1
            & $aidl.FullName "-p$($framework.FullName)" -Iservice -ogenerated-aidl $file.FullName
        }
    }
    Copy-Item generated-aidl/cloud/gitwide/ampverse/addon/*.java -Destination $kotlin -Force
    Copy-Item -LiteralPath UpdatesPlugin.kt,AmpPlaybackService.kt,OpenedFile.kt,PairDiscovery.kt,ServerViewActivity.kt -Destination $kotlin -Force
    $allowDj=($Edition -eq "full").ToString().ToLowerInvariant()
    "package cloud.gitwide.ampverse.v2`ninternal const val allowDj = $allowDj" | Set-Content "$kotlin/OpenEdition.kt" -Encoding utf8NoBOM
    if (!$xml.Contains(".OpenPlayer")) {
        $aliases=(Get-Content open-aliases.xml -Raw).Replace("<aliases>","").Replace("</aliases>","")
        $xml=$xml.Replace("</application>", "$aliases`n</application>")
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    $gradle='gen/android/app/build.gradle.kts'
    if (!(Select-String -LiteralPath $gradle -SimpleMatch 'androidx.media:media:')) {
        Add-Content -LiteralPath $gradle -Value 'dependencies { implementation("androidx.media:media:1.7.0") }'
    }
    Copy-Item -Path auto/*.java -Destination $kotlin -Force
    $debug="gen/android/app/src/debug/java/cloud/gitwide/ampverse/v2"
    $tests="gen/android/app/src/androidTest/java/cloud/gitwide/ampverse/v2"
    New-Item -ItemType Directory -Force $debug,$tests | Out-Null
    Copy-Item auto-tests/AutoFixtureService.java -Destination $debug -Force
    Copy-Item auto-tests/AutoBrowserTest.java -Destination $tests -Force
    $debugManifest="gen/android/app/src/debug/AndroidManifest.xml"
    if (!(Test-Path $debugManifest)) {
        '<manifest xmlns:android="http://schemas.android.com/apk/res/android"><application></application></manifest>' | Set-Content $debugManifest
    }
    [xml]$dm=Get-Content -Raw $debugManifest
    if (!$dm.SelectSingleNode("//service[@*[contains(., 'AutoFixtureService')]]")){
        $app=$dm.SelectSingleNode('//application')
        if (!$app) { $app=$dm.DocumentElement.AppendChild($dm.CreateElement('application')) }
        $fixture=$app.AppendChild($dm.CreateElement('service'))
        $ns='http://schemas.android.com/apk/res/android'
        [void]$fixture.SetAttribute('name',$ns,'cloud.gitwide.ampverse.v2.AutoFixtureService')
        [void]$fixture.SetAttribute('exported',$ns,'false')
        $filterNode=$fixture.AppendChild($dm.CreateElement('intent-filter'))
        $actionNode=$filterNode.AppendChild($dm.CreateElement('action'))
        [void]$actionNode.SetAttribute('name',$ns,'androidx.media3.session.MediaLibraryService')
        $dm.Save((Resolve-Path $debugManifest).Path)
    }
    if (!(Select-String -LiteralPath $gradle -SimpleMatch 'androidx.media3:media3-session:')) {
        Add-Content -LiteralPath $gradle -Value 'dependencies {
    implementation("androidx.media3:media3-session:1.6.1")
    androidTestImplementation("androidx.test:runner:1.6.2")
    androidTestImplementation("androidx.test.ext:junit:1.2.1")
}
android.defaultConfig.testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"'
    }
    if ($xml.Contains('@bool/amp_auto_enabled')) {
        $xml=$xml.Replace(' android:enabled="@bool/amp_auto_enabled"', '')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("AmpLibraryService")) {
        $xml=$xml.Replace("</application>", '<meta-data android:name="com.google.android.gms.car.application" android:resource="@xml/automotive_app_desc" />
        <meta-data android:name="com.google.android.gms.car.notification.SmallIcon" android:resource="@drawable/ic_stat_amp" />
        <service android:name="cloud.gitwide.ampverse.v2.AmpLibraryService" android:exported="true" android:foregroundServiceType="mediaPlayback">
            <intent-filter>
                <action android:name="androidx.media3.session.MediaLibraryService" />
                <action android:name="android.media.browse.MediaBrowserService" />
            </intent-filter>
        </service>
        <provider android:name="cloud.gitwide.ampverse.v2.AmpArtworkProvider" android:authorities="cloud.gitwide.ampverse.v2.artwork" android:exported="false" android:grantUriPermissions="true" />
    </application>')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("AmpPlaybackService")) {
        $xml=$xml.Replace("<application", '<uses-permission android:name="android.permission.FOREGROUND_SERVICE" />
    <uses-permission android:name="android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK" />
    <uses-permission android:name="android.permission.POST_NOTIFICATIONS" />
    <uses-permission android:name="android.permission.WAKE_LOCK" />
    <uses-permission android:name="android.permission.ACCESS_WIFI_STATE" />
    <application')
        $xml=$xml.Replace("</application>", '<service android:name="cloud.gitwide.ampverse.v2.AmpPlaybackService" android:exported="false" android:foregroundServiceType="mediaPlayback" />
    </application>')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("cloud.gitwide.ampverse.v2.UpdateProvider")) {
        $xml=$xml.Replace("<application", '<uses-permission android:name="android.permission.REQUEST_INSTALL_PACKAGES" />
    <uses-permission android:name="android.permission.REQUEST_DELETE_PACKAGES" />
    <permission android:name="cloud.gitwide.ampverse.v2.permission.ADDON" android:protectionLevel="signature" />
    <uses-permission android:name="cloud.gitwide.ampverse.v2.permission.ADDON" />
    <queries><intent><action android:name="cloud.gitwide.ampverse.ADDON" /></intent></queries>
    <application')
        $xml=$xml.Replace("</application>", '<provider android:name="cloud.gitwide.ampverse.v2.UpdateProvider"
        android:authorities="cloud.gitwide.ampverse.v2.updates" android:exported="false"
        android:grantUriPermissions="true">
        <meta-data android:name="android.support.FILE_PROVIDER_PATHS" android:resource="@xml/amp_updates" />
    </provider>
    </application>')
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    if (!$xml.Contains("cloud.gitwide.ampverse.v2.ServerViewActivity")) {
        $xml=$xml.Replace("</application>", '<activity android:name="cloud.gitwide.ampverse.v2.ServerViewActivity" android:configChanges="orientation|screenSize|keyboardHidden|screenLayout|smallestScreenSize|uiMode" android:exported="false" android:excludeFromRecents="true" /></application>')
        if (!$xml.Contains("android:networkSecurityConfig")) {
            $xml=$xml.Replace("<application ", '<application android:networkSecurityConfig="@xml/amp_network" ')
        }
        $xml | Set-Content -LiteralPath $manifest -Encoding utf8NoBOM
    }
    '<network-security-config><base-config cleartextTrafficPermitted="false"/><domain-config cleartextTrafficPermitted="true"><domain includeSubdomains="false">127.0.0.1</domain></domain-config></network-security-config>' | Set-Content -LiteralPath "gen/android/app/src/main/res/xml/amp_network.xml" -Encoding utf8NoBOM
    [xml]$parsed=Get-Content -LiteralPath $manifest -Raw
    if (!$parsed.manifest.application) { throw "Invalid Android application manifest" }
    $media = @($parsed.manifest.application.service | Where-Object { $_.name -eq 'cloud.gitwide.ampverse.v2.AmpPlaybackService' })
    if ($media.Count -ne 1 -or $media[0].exported -ne 'false' -or $media[0].foregroundServiceType -ne 'mediaPlayback') {
        throw 'Expected a private mediaPlayback service'
    }
    $config = Get-Content tauri.conf.json -Raw | ConvertFrom-Json
    $version = $config.version
    $code = $config.bundle.android.versionCode
    "tauri.android.versionName=$version","tauri.android.versionCode=$code" |
        Set-Content -LiteralPath gen/android/app/tauri.properties -Encoding ascii
    $started=[DateTime]::UtcNow.AddSeconds(-2)
    pnpm dlx @tauri-apps/cli@2.13.1 android build --apk --target aarch64 x86_64 --features $Edition
    $outputs=@(Get-ChildItem gen/android/app/build/outputs/apk -Recurse -Filter "*-release-unsigned.apk" -File | Where-Object LastWriteTimeUtc -ge $started)
    if ($outputs.Count -ne 1) { throw "Expected a single fresh unsigned universal APK" }
    $aapt = Get-ChildItem "$env:ANDROID_HOME/build-tools/*/aapt*" -File |
        Where-Object Name -in 'aapt','aapt.exe' | Sort-Object FullName -Descending | Select-Object -First 1
    if (!$aapt) { throw "Missing Android build tools" }
    $package = (& $aapt.FullName dump badging $outputs[0].FullName | Select-String '^package:').Line
    if (!$package -or !$package.Contains("versionCode='$code'") -or !$package.Contains("versionName='$version'") -or
        !$package.Contains("name='$($config.identifier)'")) { throw "Unexpected Android package metadata: $package" }
    $apk=[System.IO.Compression.ZipFile]::OpenRead($outputs[0].FullName)
    try {
        foreach ($abi in "arm64-v8a","x86_64") {
            $library=$apk.GetEntry("lib/$abi/libamp_android.so")
            if (!$library -or !$library.Length) { throw "Missing native host for $abi" }
        }
        if ($apk.Entries.FullName -match '^lib/[^/]+/libamp_addon_.*\.so$') {
            throw "Unexpected separate add-on in the main APK"
        }
    } finally {
        $apk.Dispose()
    }
    $destination=Join-Path $root "target/android"
    New-Item -ItemType Directory -Force $destination | Out-Null
    Copy-Item -LiteralPath $outputs[0].FullName -Destination (Join-Path $destination "amp-verse-$Edition-unsigned.apk") -PassThru
} finally {
    Pop-Location
}
