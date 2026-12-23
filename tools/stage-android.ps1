#requires -Version 7.3
[CmdletBinding()]
param([Parameter(Mandatory)][string]$Folder,
      [Parameter(Mandatory)][string]$Destination,
      [Parameter(Mandatory)][string]$Aapt)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$config = Get-Content -Raw -LiteralPath "$PSScriptRoot/../hosts/android/tauri.conf.json" | ConvertFrom-Json
$version = $config.version
if ($version -notmatch '^2[.]\d+[.]\d+(-(alpha|beta|rc)[.]\d+)?$') { throw 'Invalid release version' }
$files = foreach ($edition in 'full','lite') {
    $stem = "amp-verse-$edition"
    $source = Join-Path $Folder "$stem.apk"
    $package = (& $Aapt dump badging $source)[0]
    if (!$package.Contains("name='$($config.identifier)'") -or
        !$package.Contains("versionName='$version'") -or
        !$package.Contains("versionCode='$($config.bundle.android.versionCode)'")) {
        throw "Wrong app or version for $edition"
    }
    # Alpha 19 checks the original filename. Keep it alongside the public download.
    foreach ($name in "$stem-v$version.apk","$stem.apk") {
        [pscustomobject]@{ Source = $source; Target = Join-Path $Destination $name }
    }
}
New-Item -ItemType Directory -Force -Path $Destination | Out-Null
foreach ($item in $files) {
    if (!(Test-Path -LiteralPath $item.Target)) {
        [IO.File]::Copy($item.Source, $item.Target, $false)
    }
    if ((Get-FileHash -LiteralPath $item.Target).Hash -ne (Get-FileHash -LiteralPath $item.Source).Hash) {
        throw "Conflicting release file: $($item.Target)"
    }
    $item.Target
}
