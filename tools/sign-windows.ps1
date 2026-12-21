# Run after verifying the CI artifact digest. Only publish the returned path.
# ./tools/sign-windows.ps1 -Installer <setup.exe> [-Thumbprint <certificate thumbprint>]
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Installer,
    [ValidatePattern('^[0-9a-fA-F]{40}$')][string]$Thumbprint
)
$ErrorActionPreference = 'Stop'
$file = Get-Item -LiteralPath $Installer
if ($file.Name -notlike 'AMP Verse v2_*-setup.exe' -or $file.PSIsContainer) {
    throw 'Expected the AMP Verse v2 NSIS installer.'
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

$dir = Join-Path $file.DirectoryName 'signed'
$dest = Join-Path $dir $file.Name
if (Test-Path -LiteralPath $dest) { throw 'Signed output already exists.' }
[void][IO.Directory]::CreateDirectory($dir)
$stage = Join-Path $dir ([guid]::NewGuid().ToString() + '.tmp.exe')
[IO.File]::Copy($file.FullName, $stage)
try {
    & $tool.FullName sign /q @store /sha1 $cert.Thumbprint /fd SHA256 /tr https://timestamp.digicert.com /td SHA256 $stage
    if ($LASTEXITCODE -ne 0) { throw 'Signing or timestamping failed.' }
    & $tool.FullName verify /q /pa /tw $stage
    if ($LASTEXITCODE -ne 0) { throw 'Authenticode verification failed.' }
    $sig = Get-AuthenticodeSignature -LiteralPath $stage
    if ($sig.Status -ne 'Valid' -or !$sig.TimeStamperCertificate -or
        $sig.SignerCertificate.Thumbprint -ne $cert.Thumbprint) {
        throw 'Unexpected signer or missing trusted timestamp.'
    }
    [IO.File]::Move($stage, $dest)
    $dest
} finally {
    if (Test-Path -LiteralPath $stage) { Remove-Item -LiteralPath $stage }
}
