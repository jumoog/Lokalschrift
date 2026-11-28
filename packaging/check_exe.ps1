# Checks a built app runs by itself. Used by CI, whose machines have no NPU or sound devices, so
# audio is reported but not required, and no model is downloaded.
param([Parameter(Mandatory)] [string] $Exe)
$ErrorActionPreference = "Stop"

$Exe = (Resolve-Path $Exe).Path
$Report = Join-Path (Split-Path -Parent $Exe) "self-test.json"
Remove-Item $Report -ErrorAction SilentlyContinue

$Process = Start-Process -FilePath $Exe -ArgumentList "--self-test", "`"$Report`"" -PassThru
if (-not $Process.WaitForExit(180000)) {
    $Process | Stop-Process -Force
    throw "The exe didn't finish within 3 minutes"
}
if (-not (Test-Path $Report)) { throw "The exe wrote no report (exit code $($Process.ExitCode))" }

$Results = Get-Content $Report -Raw -Encoding utf8 | ConvertFrom-Json

$Failed = @()
foreach ($Name in "runtime", "openvino_devices", "audio", "audio_sessions", "windows_hello", "interface", "hotkey", "encryption", "language_model_runtime", "speaker_runtime") {
    $Check = $Results.$Name
    if ($null -eq $Check) { throw "The report has no '$Name' check" }
    "{0,-24} {1}" -f $Name, $(if ($Check.ok) { "ok: $($Check.result | ConvertTo-Json -Compress)" } else { "failed" })
    if (-not $Check.ok -and $Name -notin "audio", "audio_sessions", "windows_hello") {
        $Failed += $Name
        Write-Host $Check.error
    }
}
if ($Failed) { throw "Failed: $($Failed -join ', ')" }
Remove-Item $Report -ErrorAction SilentlyContinue
"The exe works."
