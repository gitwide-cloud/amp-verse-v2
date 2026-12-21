# Local Windows x64 staging only. Do not redistribute the model without license review.
param(
    [Parameter(Mandatory)][string]$SourceDir,
    [Parameter(Mandatory)][string]$DestinationDir
)
$ErrorActionPreference = "Stop"
$files = [ordered]@{
    "vocals.fp16.onnx" = "24cef84aedcd1fe87c0b743ef3370ad34dc1fabf6c9014d6128a75a538c7b668"
    "onnxruntime/capi/onnxruntime.dll" = "c7151fd9844ad7c7d18525f1177e9ef62d91e4a6ac3583d0be700554a2b2b1d6"
    "onnxruntime/LICENSE" = "c250d6278f0b47a6439fb7592b08b58a55eb9f535aa49a1db63211c3f982b674"
    "onnxruntime/ThirdPartyNotices.txt" = "e00f828e0a33de591a355ae6606d2625f5758da7d2c844db7821c9dd3e3647b6"
    "onnxruntime/Privacy.md" = "bfb7712b075f3f07e3ebee5dc2a296d1de32dbf71ad28663f73d1538cb6c3b08"
}
$target = Join-Path (Resolve-Path -LiteralPath $DestinationDir).Path "stems"
foreach ($relative in $files.Keys) {
    $source = Join-Path $SourceDir $relative
    if ((Get-FileHash -LiteralPath $source -Algorithm SHA256).Hash -ne $files[$relative]) {
        throw "Unexpected source hash for $relative"
    }
}
if (!(Test-Path -LiteralPath $target)) {
    New-Item -ItemType Directory -Path $target | Out-Null
}
if ((Get-Item -LiteralPath $target).Attributes -band [IO.FileAttributes]::ReparsePoint) {
    throw "Refusing to stage into a linked folder."
}
foreach ($relative in $files.Keys) {
    $source = Join-Path $SourceDir $relative
    $file = Join-Path $target (Split-Path -Leaf $relative)
    if (!(Test-Path -LiteralPath $file)) {
        [IO.File]::Copy((Resolve-Path -LiteralPath $source).Path, $file, $false)
    }
    if ((Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash -ne $files[$relative]) {
        throw "Invalid staged file $file. Choose a clean destination."
    }
}
Write-Output "Verified local stems assets in $target"
