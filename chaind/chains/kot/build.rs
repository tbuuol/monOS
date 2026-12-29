//! The check of the signatures of Kotia's Q addresses (`src/mldsa44.c`) with OpenSSL's ML-DSA-44, linked statically: the
//! program has to run on the box, where there is no OpenSSL. Alpine: `apk add openssl-dev openssl-libs-static`.
//! `OPENSSL_DIR=<dir>` names another place (with `include/` and `lib/`).

use std::path::PathBuf;

fn main() {
    println!("cargo:rerun-if-changed=src/mldsa44.c");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=OPENSSL_DIR");
    let dir = PathBuf::from(std::env::var("OPENSSL_DIR").unwrap_or_else(|_| "/usr".into()));
    let crypto = dir.join("lib/libcrypto.a");
    assert!(crypto.exists(), "{} is missing (Alpine: apk add openssl-libs-static)", crypto.display());
    cc::Build::new().file("src/mldsa44.c").include(dir.join("include")).warnings(true).compile("kotia_mldsa44");
    // The linker sees this one library and not the directory it lies in: there it would find the shared libstdc++ as well,
    // before the static one the program needs, and the program would not start.
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets it"));
    let link = out.join("libcrypto.a");
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&crypto, &link).expect("a link to libcrypto.a");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=crypto");
}
