# Compiles the HLSL shaders of the vendored gpui-pre-windows into shaders_bytes.rs, the way its own
# build script would on Windows, so that the crate builds in the Linux container. Run it on Windows
# after bumping gpui, from the repo root:
#
#   powershell -ExecutionPolicy Bypass -File vendor\compile-shaders.ps1
#
# It needs fxc.exe from the Windows SDK. Pass -Fxc with its path if it isn't in the usual place.
param(
    [string]$Fxc = ""
)
$ErrorActionPreference = "Stop"

$crate = Join-Path $PSScriptRoot "gpui-pre-windows"
if (-not $Fxc) {
    $Fxc = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\fxc.exe" |
        Sort-Object { [version]$_.Directory.Parent.Name } |
        Select-Object -Last 1 -ExpandProperty FullName
}
if (-not $Fxc -or -not (Test-Path $Fxc)) {
    throw "fxc.exe wasn't found. Install the Windows SDK, or pass its path with -Fxc."
}

# The same modules, entry points, targets and constant names as upstream's build.rs.
$modules = "quad", "shadow", "path_rasterization", "path_sprite", "underline", "monochrome_sprite",
    "subpixel_sprite", "polychrome_sprite" | ForEach-Object { , @($_, "$crate\src\shaders.hlsl") }
$modules += , @("emoji_rasterization", "$crate\src\color_text_raster.hlsl")

$scratch = Join-Path ([IO.Path]::GetTempPath()) "lokalschrift-shaders"
New-Item -ItemType Directory -Force $scratch | Out-Null
$out = New-Object System.Text.StringBuilder
foreach ($module in $modules) {
    $name = $module[0]
    foreach ($stage in @(@("vertex", "vs_4_1", "VERTEX"), @("fragment", "ps_4_1", "FRAGMENT"))) {
        $constant = "$($name.ToUpper())_$($stage[2])_BYTES"
        $header = Join-Path $scratch "$($name)_$($stage[0]).h"
        & $Fxc /nologo /T $stage[1] /E "$($name)_$($stage[0])" /Fh $header /Vn $constant /O3 $module[1] | Out-Null
        if ($LASTEXITCODE -ne 0) { throw "fxc failed for $constant" }
        $text = Get-Content $header -Raw
        $array = $text.Substring($text.IndexOf("const BYTE"))
        $array = $array.Substring($array.IndexOf("=") + 1).Trim().Replace("{", "[").Replace("}", "]")
        [void]$out.Append("const ${constant}: &[u8] = &$array`n")
    }
}
[IO.File]::WriteAllText("$crate\shaders_bytes.rs", $out.ToString())
Remove-Item -Recurse -Force $scratch
Write-Host "Wrote $crate\shaders_bytes.rs with $Fxc"
