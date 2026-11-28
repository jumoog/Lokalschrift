# Builds dist\lokalschrift-setup-<version>.exe. Rust compiles in Docker, and the installer is made here,
# since Inno Setup is a Windows program. Needs Docker and Inno Setup 6.
param(
    [string] $Dist = "dist",
    [ValidateSet("admin", "lowest")] [string] $Privileges = "admin",  # "lowest" is for testing only
    [switch] $SkipCompile  # for CI, where an earlier job already compiled in Docker
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$Dist = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $Dist))

$iscc = @(
    (Get-Command iscc -ErrorAction SilentlyContinue).Source
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 wasn't found. Install it with: winget install JRSoftware.InnoSetup" }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value

if (-not $SkipCompile) {
    & (Join-Path $PSScriptRoot "..\docker\cargo.ps1") build --release --locked --bin lokalschrift
    & (Join-Path $PSScriptRoot "..\docker\notices.ps1")
}
& (Join-Path $PSScriptRoot "runtime.ps1") -Output (Join-Path $Dist "runtime")

Push-Location packaging
try {
    & $iscc /Q "/DAppVersion=$version" "/DDistDir=$Dist" "/DPrivileges=$Privileges" "/O$Dist" lokalschrift.iss
    if ($LASTEXITCODE -ne 0) { throw "the installer build failed" }
} finally {
    Pop-Location
}
Get-Item (Join-Path $Dist "lokalschrift-setup-$version.exe") | Select-Object Name, @{ n = "MB"; e = { [int]($_.Length / 1MB) } }
