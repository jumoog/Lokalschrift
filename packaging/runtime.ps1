# Collects the native libraries Lokalschrift loads at runtime, from fixed official releases, verified by hash.
# Leaves out what Lokalschrift never uses: other model formats and GPU support, and the debug builds.
param([string] $Output = "dist\runtime")
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root
$Output = [IO.Path]::GetFullPath([IO.Path]::Combine($root, $Output))
$cache = Join-Path $root ".cache"
New-Item -ItemType Directory -Force $cache | Out-Null

$packages = @(
    @{
        Name = "genai.zip"
        Url = "https://storage.openvinotoolkit.org/repositories/openvino_genai/packages/2026.4.1/windows/openvino_genai_windows_2026.4.1.0_x86_64.zip"
        Sha256 = "437dc85e0fa60d2231b28f323c9b06ee27bc5eb4d3285fb266f9dd5fb012d0b8"
    },
    @{
        Name = "sherpa.tar.bz2"
        Url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.1/sherpa-onnx-v2.0.1-win-x64-shared-MD-Release-no-tts.tar.bz2"
        Sha256 = "11fd6a50b97eed38b54fb16d8219f49b16aa7f6a8e43a042316469ef47652e82"
    }
)
foreach ($package in $packages) {
    $file = Join-Path $cache $package.Name
    if (-not (Test-Path $file)) {
        curl.exe -sS -L -o $file $package.Url
        if ($LASTEXITCODE -ne 0) { throw "couldn't download $($package.Name)" }
    }
    $hash = (Get-FileHash $file -Algorithm SHA256).Hash.ToLower()
    if ($hash -ne $package.Sha256) {
        Remove-Item $file
        throw "$($package.Name) has the wrong hash: $hash"
    }
}

$work = Join-Path $cache "unpacked"
if (Test-Path $work) { Remove-Item $work -Recurse -Force }
New-Item -ItemType Directory -Force $work | Out-Null
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zip = [IO.Compression.ZipFile]::OpenRead((Join-Path $cache "genai.zip"))
try {
    foreach ($entry in $zip.Entries) {
        if ($entry.FullName -match "/runtime/(bin/intel64/Release|3rdparty/tbb/bin)/[^/]+$") {
            $target = Join-Path $work ($entry.FullName -replace "/", "\")
            New-Item -ItemType Directory -Force (Split-Path -Parent $target) | Out-Null
            [IO.Compression.ZipFileExtensions]::ExtractToFile($entry, $target, $true)
        }
    }
} finally {
    $zip.Dispose()
}
& "$env:SystemRoot\System32\tar.exe" -xf (Join-Path $cache "sherpa.tar.bz2") -C $work
if ($LASTEXITCODE -ne 0) { throw "couldn't unpack sherpa-onnx" }

if (Test-Path $Output) { Remove-Item $Output -Recurse -Force }
New-Item -ItemType Directory -Force $Output | Out-Null

$unused = @(
    "openvino_intel_gpu_plugin*",
    "openvino_tensorflow_frontend*",
    "openvino_tensorflow_lite_frontend*",
    "openvino_pytorch_frontend*",
    "openvino_paddle_frontend*",
    "openvino_gguf_frontend*",
    "openvino_jax_frontend*",
    "tbbmalloc_proxy*",
    "*_debug*"
)
$release = Get-ChildItem $work -Recurse -Directory | Where-Object { $_.FullName -match "runtime\\bin\\intel64\\Release$" } | Select-Object -First 1
$tbb = Get-ChildItem $work -Recurse -Directory | Where-Object { $_.FullName -match "runtime\\3rdparty\\tbb\\bin$" } | Select-Object -First 1
if (-not $release) { throw "OpenVINO's libraries weren't found in the package" }
foreach ($folder in @($release, $tbb) | Where-Object { $_ }) {
    Get-ChildItem $folder.FullName -File | Where-Object {
        $file = $_
        ($file.Extension -in ".dll", ".json", ".xml") -and -not ($unused | Where-Object { $file.Name -like $_ })
    } | Copy-Item -Destination $Output
}
$sherpa = Get-ChildItem $work -Recurse -File -Filter "sherpa-onnx-c-api.dll" | Select-Object -First 1
if (-not $sherpa) { throw "sherpa-onnx wasn't found in the package" }
Copy-Item $sherpa.FullName $Output
Copy-Item (Join-Path $sherpa.DirectoryName "onnxruntime.dll") $Output
Get-ChildItem $sherpa.DirectoryName -File -Filter "*.dll" | Where-Object { $_.Name -match "onnxruntime_providers_shared" } | Copy-Item -Destination $Output

Remove-Item $work -Recurse -Force
$files = Get-ChildItem $Output -File
"Runtime: $($files.Count) files, $([int](($files | Measure-Object Length -Sum).Sum / 1MB)) MB"
