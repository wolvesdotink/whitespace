//! Links libaom from the folder that `WS_LIBAOM_DIR` names, as
//! `packages/crypto/scripts/build-photo-wasm.sh` sets it. Every other build
//! leaves the encoder out, so that the workspace needs no C compiler for the web.

use std::env;
use std::path::PathBuf;

fn main() {
    println!("cargo::rustc-check-cfg=cfg(ws_libaom)");
    println!("cargo::rerun-if-env-changed=WS_LIBAOM_DIR");
    println!("cargo::rerun-if-changed=../ws-native/libaom/encode.c");
    let web = env::var("CARGO_CFG_TARGET_FAMILY").is_ok_and(|family| family == "wasm");
    let Some(folder) = env::var_os("WS_LIBAOM_DIR").map(PathBuf::from) else {
        return;
    };
    if !web {
        return;
    }
    cc::Build::new()
        .file("../ws-native/libaom/encode.c")
        .include(folder.join("include"))
        .flag("-Werror=implicit-function-declaration")
        .compile("ws_photo");
    println!("cargo::rustc-link-search=native={}", folder.display());
    println!("cargo::rustc-link-lib=static=aom");
    println!("cargo::rustc-cfg=ws_libaom");
}
