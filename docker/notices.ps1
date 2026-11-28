# Writes dist\THIRD-PARTY-NOTICES.txt: the licences of the Rust libraries in the app, generated in
# the container, followed by the native libraries that ship beside it.
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
docker build -q -t lokalschrift-rust (Join-Path $root "docker") | Out-Null
if ($LASTEXITCODE -ne 0) { throw "couldn't build the Rust container" }
docker run --rm `
    -v "${root}:/work" `
    -v lokalschrift-rust-target:/target `
    -v lokalschrift-rust-cargo:/usr/local/cargo/registry `
    -e CARGO_TARGET_DIR=/target `
    lokalschrift-rust sh -c "mkdir -p /work/dist && cargo about generate --locked --config /work/packaging/about.toml --target x86_64-pc-windows-gnu /work/packaging/about.hbs -o /work/dist/THIRD-PARTY-NOTICES.txt"
if ($LASTEXITCODE -ne 0) { throw "generating the licence notices failed" }
Get-Content (Join-Path $root "packaging\native-notices.txt") -Raw -Encoding utf8 |
    Add-Content -Path (Join-Path $root "dist\THIRD-PARTY-NOTICES.txt") -Encoding utf8
