# Builds the tests in the Rust container and runs them here on Windows, since the code under test
# uses Windows APIs such as DPAPI.
$ErrorActionPreference = "Stop"
$repo = Split-Path -Parent $PSScriptRoot
docker build -q -t lokalschrift-rust (Join-Path $repo "docker") | Out-Null
if ($LASTEXITCODE -ne 0) { throw "couldn't build the Rust container" }

$command = @'
set -e
cargo test --no-run --lib --target x86_64-pc-windows-gnu 2>&1 | tee /tmp/build.log | grep -E '^(error|warning: unused)|^\s+--> ' | head -60 || true
exe=$(sed -n 's/.*Executable .*(\(.*\.exe\)).*/\1/p' /tmp/build.log | head -1)
if [ -z "$exe" ]; then tail -40 /tmp/build.log; exit 1; fi
mkdir -p /work/dist
cp "$exe" /work/dist/lokalschrift-tests.exe
'@ -replace "`r", ""
docker run --rm `
    -v "${repo}:/work" `
    -v lokalschrift-rust-target:/target `
    -v lokalschrift-rust-cargo:/usr/local/cargo/registry `
    -e CARGO_TARGET_DIR=/target `
    lokalschrift-rust sh -c $command
if ($LASTEXITCODE -ne 0) { throw "building the tests failed" }
& (Join-Path $repo "dist\lokalschrift-tests.exe") @args
if ($LASTEXITCODE -ne 0) { throw "tests failed" }
