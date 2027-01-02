//! Links libaom, the encoder of `src/photo.rs`, from the folder that
//! `WS_LIBAOM_DIR` names, as `libaom/build.sh` prints it. Without that a build
//! for a developer's computer leaves the encoder out, and one for a phone fails.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ws_libaom)");
    println!("cargo::rerun-if-env-changed=WS_LIBAOM_DIR");
    println!("cargo::rerun-if-changed=libaom/encode.c");
    let system = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let Some(folder) = env::var_os("WS_LIBAOM_DIR").map(PathBuf::from) else {
        if matches!(system.as_str(), "android" | "ios") {
            println!(
                "cargo::error=ws-native for a phone needs libaom: build it with \
                 apps/mobile/scripts/build-native.sh, or set WS_LIBAOM_DIR to what \
                 crates/ws-native/libaom/build.sh build <target> prints"
            );
        }
        return;
    };
    cc::Build::new()
        .file("libaom/encode.c")
        .include(folder.join("include"))
        .flag("-Werror=implicit-function-declaration")
        .compile("ws_photo");
    println!("cargo::rustc-link-search=native={}", folder.display());
    println!("cargo::rustc-link-lib=static=aom");
    if system != "ios" {
        println!("cargo::rustc-link-lib=m");
    }
    println!("cargo::rustc-cfg=ws_libaom");
}
