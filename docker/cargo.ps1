# Runs cargo inside the Lokalschrift Rust container for the Windows target, e.g.
#   docker\cargo.ps1 build --release
# Build output and the crate cache live in Docker volumes, because they're slow on a Windows bind mount.
$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot

docker build -q -t lokalschrift-rust (Join-Path $repo "docker") | Out-Null
if ($LASTEXITCODE -ne 0) { throw "couldn't build the Rust container" }

$command = "cargo $($args -join ' ') --target x86_64-pc-windows-gnu"
if ($args[0] -in "build", "rustc") {
    $profile = if ($args -contains "--release") { "release" } else { "debug" }
    # Only what this command built. The volume also keeps older builds of everything else.
    $bins = @(for ($i = 0; $i -lt $args.Count - 1; $i++) { if ($args[$i] -eq "--bin") { $args[$i + 1] } })
    if (-not $bins) { $bins = @("lokalschrift", "model_check") }
    $files = ($bins | ForEach-Object { "/target/x86_64-pc-windows-gnu/$profile/$_.exe" }) -join " "
    $command += " && mkdir -p /work/dist && cp $files /work/dist/"
}
docker run --rm `
    -v "${repo}:/work" `
    -v lokalschrift-rust-target:/target `
    -v lokalschrift-rust-cargo:/usr/local/cargo/registry `
    -e CARGO_TARGET_DIR=/target `
    lokalschrift-rust sh -c $command
if ($LASTEXITCODE -ne 0) { throw "cargo failed" }
