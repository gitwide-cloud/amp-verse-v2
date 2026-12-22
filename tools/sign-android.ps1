#requires -Version 7.3
[CmdletBinding(SupportsShouldProcess)]
param([string]$Folder = "target/android")
$ErrorActionPreference = "Stop"
$PSNativeCommandUseErrorActionPreference = $true
$inputs = @(Get-ChildItem -LiteralPath $Folder -File -Filter "*-unsigned.apk")
if (!$inputs.Count) { throw "No unsigned APKs found" }
$jobs = foreach ($apk in $inputs) {
    $output = Join-Path $apk.DirectoryName ($apk.Name -replace '-unsigned\.apk$', '.apk')
    if (Test-Path -LiteralPath $output) { throw "Signed output already exists: $output" }
    [pscustomobject]@{ Input = $apk.FullName; Output = $output }
}
if (!$PSCmdlet.ShouldProcess(($jobs.Output -join ', '), 'Align, sign and verify')) { return }
foreach ($name in 'AMP_ANDROID_KEYSTORE','AMP_ANDROID_ALIAS','ANDROID_HOME','ANDROID_BUILD_TOOLS_VERSION') {
    if (![Environment]::GetEnvironmentVariable($name)) { throw "Set $name before signing" }
}
$tools = Join-Path $env:ANDROID_HOME "build-tools/$env:ANDROID_BUILD_TOOLS_VERSION"
$align = Join-Path $tools $(if ($IsWindows) { 'zipalign.exe' } else { 'zipalign' })
$jar = Join-Path $tools 'lib/apksigner.jar'
$java = (Get-Command java -CommandType Application | Select-Object -First 1).Source
$store = (Get-Item -LiteralPath $env:AMP_ANDROID_KEYSTORE).FullName
foreach ($file in $align,$jar,$store) {
    if (!(Test-Path -LiteralPath $file -PathType Leaf)) { throw 'Check the Android build tools and keystore settings' }
}
$secret = Read-Host 'Keystore password' -AsSecureString
try {
    foreach ($job in $jobs) {
        $work = Join-Path (Split-Path -Parent $job.Output) ([guid]::NewGuid().ToString('N'))
        $aligned = "$work-aligned.apk"
        $signed = "$work-signed.apk"
        try {
            & $align -P 16 -v 4 $job.Input $aligned
            $info = [Diagnostics.ProcessStartInfo]::new($java)
            $info.UseShellExecute = $false
            $info.CreateNoWindow = $true
            $info.RedirectStandardInput = $true
            $info.StandardInputEncoding = [Text.UTF8Encoding]::new($false)
            foreach ($arg in '-Dfile.encoding=UTF-8','-jar',$jar,'sign','--ks',$store,'--ks-key-alias',$env:AMP_ANDROID_ALIAS,'--ks-pass','stdin','--v4-signing-enabled','false','--out',$signed,$aligned) {
                $info.ArgumentList.Add($arg)
            }
            $process = [Diagnostics.Process]::Start($info)
            try {
                $ptr = [Runtime.InteropServices.Marshal]::SecureStringToGlobalAllocUnicode($secret)
                try {
                    for ($i = 0; $i -lt $secret.Length; $i++) {
                        $process.StandardInput.Write([char]([Runtime.InteropServices.Marshal]::ReadInt16($ptr, 2 * $i) -band 0xffff))
                    }
                    $process.StandardInput.WriteLine()
                } finally {
                    [Runtime.InteropServices.Marshal]::ZeroFreeGlobalAllocUnicode($ptr)
                    $process.StandardInput.Close()
                }
                $process.WaitForExit()
                if ($process.ExitCode) { throw 'APK signing failed' }
            } finally { $process.Dispose() }
            & $java -jar $jar verify --verbose $signed
            & $align -c -P 16 4 $signed
            [IO.File]::Move($signed, $job.Output)
            $job.Output
        } finally {
            foreach ($path in $aligned,$signed) {
                if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path -Force }
            }
        }
    }
} finally { $secret.Dispose() }
