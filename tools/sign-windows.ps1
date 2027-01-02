# Use only after checking the CI archive digest and matching the checkout to the build.
# Desktop: ./tools/sign-windows.ps1 -Installer <original Tauri installer>
# Server:  ./tools/sign-windows.ps1 -ServerBinary <amp-server.exe> -ExpectedSha256 <payload hash>
# Server mode requires the cached Tauri NSIS compiler and 7z on PATH.
[CmdletBinding(DefaultParameterSetName='Desktop')]
param(
    [Parameter(Mandatory,ParameterSetName='Desktop')][string]$Installer,
    [Parameter(Mandatory,ParameterSetName='Server')][string]$ServerBinary,
    [Parameter(Mandatory,ParameterSetName='Server')][ValidatePattern('^[0-9a-fA-F]{64}$')][string]$ExpectedSha256,
    [ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint
)
$ErrorActionPreference = 'Stop'
$server = $PSCmdlet.ParameterSetName -eq 'Server'
if ($server) {
    $file = Get-Item -LiteralPath $ServerBinary
    if ($file.PSIsContainer -or $file.Name -cne 'amp-server.exe') { throw 'Expected amp-server.exe.' }
    if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $ExpectedSha256) { throw 'Server input mismatch.' }
} else {
    $file = Get-Item -LiteralPath $Installer
    if ($file.Name -notlike 'AMP Verse v2_*-setup.exe' -or $file.PSIsContainer) {
        throw 'Expected the AMP Verse v2 NSIS installer.'
    }
    $ExpectedSha256 = (Get-FileHash -LiteralPath $file.FullName).Hash
}
if ((Get-AuthenticodeSignature -LiteralPath $file.FullName).Status -ne 'NotSigned') {
    throw 'Expected an unsigned input.'
}
$tool = Get-Item 'C:\Program Files (x86)\Windows Kits\10\bin\*\x64\signtool.exe' |
    Sort-Object { [version]$_.Directory.Parent.Name } -Descending | Select-Object -First 1
if (!$tool) { throw 'Install Windows SDK Signing Tools.' }

$now = Get-Date
$certs = @(Get-ChildItem Cert:\CurrentUser\My, Cert:\LocalMachine\My -CodeSigningCert |
    Where-Object {
        $_.HasPrivateKey -and $_.NotBefore -le $now -and $_.NotAfter -gt $now -and
        (!$Thumbprint -or $_.Thumbprint -eq $Thumbprint)
    })
if (!$certs.Count) { throw 'No matching Windows code-signing certificate with a private key.' }
if ($certs.Count -gt 1) { throw 'Multiple certificates found. Specify -Thumbprint.' }
$cert = $certs[0]
$store = @()
if ($cert.PSParentPath -like '*LocalMachine\My') { $store = @('/sm') }

function Protect-AmpExecutable([string]$stage) {
    & $tool.FullName sign /q @store /sha1 $cert.Thumbprint /fd SHA256 /tr https://timestamp.digicert.com /td SHA256 $stage
    if ($LASTEXITCODE -ne 0) { throw 'Signing or timestamping failed.' }
    & $tool.FullName verify /q /pa /tw $stage
    if ($LASTEXITCODE -ne 0) { throw 'Authenticode verification failed.' }
    $sig = Get-AuthenticodeSignature -LiteralPath $stage
    if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
        $sig.SignerCertificate.Thumbprint -ne $cert.Thumbprint) {
        throw 'Unexpected signer or missing trusted timestamp.'
    }
}

$dest = Join-Path $file.DirectoryName 'signed'
if ($server) {
    $root = Split-Path -Parent $PSScriptRoot
    $version = (Select-String -LiteralPath "$root\hosts\server\Cargo.toml" -Pattern '^version = "([0-9a-zA-Z.+-]+)"$').Matches[0].Groups[1].Value
    if (!$version) { throw 'Missing server version.' }
    $nsis = Get-ChildItem "$env:LOCALAPPDATA\tauri\NSIS-*\makensis.exe" | Sort-Object FullName -Descending | Select-Object -First 1
    if (!$nsis) { throw 'Missing Tauri NSIS compiler.' }
    $extractor = (Get-Command 7z.exe -CommandType Application -ErrorAction Stop).Source
    $setupName = "AMP-Verse-Server-v$version-x64-setup.exe"
    if (Test-Path -LiteralPath $dest) { throw 'Server signing requires a fresh staging folder.' }
} elseif (Test-Path -LiteralPath (Join-Path $dest $file.Name)) {
    throw 'Signed output already exists.'
}

$work = Join-Path $file.DirectoryName ([guid]::NewGuid().ToString('N'))
$publish = Join-Path $work 'outputs'
$null = New-Item -ItemType Directory -Path $publish
$setup = $null
$stage = Join-Path $publish $file.Name
try {
    [IO.File]::Copy($file.FullName, $stage)
    if ((Get-FileHash -LiteralPath $stage).Hash -ne $ExpectedSha256) { throw 'Input changed before signing.' }
    Protect-AmpExecutable $stage
    if ($server) {
        $setup = Join-Path $publish $setupName
        & $nsis.FullName /V2 "/DVERSION=$version" "/DBINARY=$stage" "/DOUTPUT=$setup" "$root\hosts\server\windows.nsi" | Out-Null
        if ($LASTEXITCODE -or !(Test-Path -LiteralPath $setup)) { throw 'Server packaging failed.' }
        Protect-AmpExecutable $setup
        & $extractor e $setup amp-server.exe "-o$work\check" -y | Out-Null
        if ($LASTEXITCODE -or (Get-FileHash -LiteralPath $stage).Hash -ne (Get-FileHash -LiteralPath "$work\check\amp-server.exe").Hash) {
            throw 'Server installer payload mismatch.'
        }
        [IO.Directory]::Move($publish, $dest)
        Join-Path $dest $file.Name
        Join-Path $dest $setupName
    } else {
        $null = [IO.Directory]::CreateDirectory($dest)
        $output = Join-Path $dest $file.Name
        [IO.File]::Move($stage, $output)
        $output
    }
} finally {
    # Only remove known, private staging files. No recursive deletion.
    foreach ($tmp in @($stage, "$work\check\amp-server.exe", $setup)) {
        if ($tmp -and (Test-Path -LiteralPath $tmp -PathType Leaf)) {
            Remove-Item -LiteralPath $tmp
        }
    }
    foreach ($dir in @("$work\check", $publish, $work)) {
        if ([IO.Directory]::Exists($dir)) { [IO.Directory]::Delete($dir, $false) }
    }
}
