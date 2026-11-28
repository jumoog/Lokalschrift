# Vendored crates

## gpui-pre-windows

gpui's Windows platform layer, from crates.io, version 0.3.11, unchanged except for `build.rs` and the
added `shaders_bytes.rs`.

Upstream's build script compiles the renderer's HLSL shaders with `fxc.exe` from the Windows SDK, but
only when the build itself runs on Windows. Lokalschrift compiles in a Linux container, where the step
is skipped and the crate fails to build. The patched `build.rs` copies `shaders_bytes.rs` instead,
which holds the same shaders compiled once on Windows with the same flags.

`Cargo.toml` also turns off debug assertions for this crate in every profile, because with them the
renderer compiles the shaders from the source file's path on the computer that built it, which a user's
PC doesn't have.

When gpui is bumped:

1. Bump `gpui`, `gpui_platform` and `gpui-component` together in `Cargo.toml`, to the pair
   gpui-component itself uses.
2. Replace `vendor/gpui-pre-windows` with the new version from crates.io, keeping the patched
   `build.rs`.
3. On Windows, with the Windows SDK installed, run `vendor\compile-shaders.ps1`.
