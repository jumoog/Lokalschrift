// Patched: the shaders are compiled once on Windows with fxc.exe into `shaders_bytes.rs`, so the
// crate builds from any host. Upstream gates the fxc step on the host OS, which skips it on Linux.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=shaders_bytes.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
        std::fs::copy("shaders_bytes.rs", out.join("shaders_bytes.rs")).unwrap();
    }
}
