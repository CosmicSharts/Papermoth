//! Gives the Windows program its icon and description. `tools/package.sh` makes the file.
fn main() {
    println!("cargo:rerun-if-env-changed=PAPERMOTH_RES");
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Elsewhere the first thread has eight megabytes for its stack, on Windows one or two.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        println!("cargo:rustc-link-arg-bins=-Wl,--stack,8388608");
    }
    if let Ok(f) = std::env::var("PAPERMOTH_RES") {
        println!("cargo:rerun-if-changed={f}");
        println!("cargo:rustc-link-arg-bins={f}");
    }
}
