//! Embeds the icon in lokalschrift.exe, using the toolchain's resource compiler.

use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=assets/lokalschrift.ico");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let script = Path::new(&out).join("lokalschrift.rc");
    let object = Path::new(&out).join("lokalschrift-icon.o");
    let icon = Path::new(&std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets this"))
        .join("assets")
        .join("lokalschrift.ico");
    let icon = icon.to_string_lossy().replace('\\', "/");
    std::fs::write(&script, format!("1 ICON \"{icon}\"\n")).expect("the build folder is writable");
    let status = Command::new("x86_64-w64-mingw32-windres")
        .arg(&script)
        .arg("-O")
        .arg("coff")
        .arg("-o")
        .arg(&object)
        .status()
        .expect("windres comes with the MinGW toolchain");
    assert!(status.success(), "windres failed");
    println!("cargo:rustc-link-arg-bin=lokalschrift={}", object.display());
}
