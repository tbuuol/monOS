//! secp256k1-zkp aus Litecoin (secp256k1-zkp/) + glue.c bauen und ALLE secp256k1_*-Symbole in mwzkp_secp256k1_*
//! umbenennen: chaind enthaelt schon die secp256k1 von bitcoinconsensus mit denselben Namen.
use std::process::Command;

fn main() {
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let objs = cc::Build::new()
        .include("secp256k1-zkp/include")
        .include("secp256k1-zkp/src")
        .include("secp256k1-zkp")
        .flag_if_supported("-Wno-unused-function")
        .flag_if_supported("-Wno-unused-parameter")
        .flag("-include")
        .flag("string.h")
        .define("ECMULT_WINDOW_SIZE", "15")
        .define("ECMULT_GEN_PREC_BITS", "4")
        .define("ENABLE_MODULE_GENERATOR", "1")
        .define("ENABLE_MODULE_COMMITMENT", "1")
        .define("ENABLE_MODULE_BULLETPROOF", "1")
        .define("ENABLE_MODULE_SCHNORRSIG", "1")
        .define("ENABLE_MODULE_EXTRAKEYS", "1")
        .file("secp256k1-zkp/src/secp256k1.c")
        .file("secp256k1-zkp/src/precomputed_ecmult.c")
        .file("secp256k1-zkp/src/precomputed_ecmult_gen.c")
        .file("glue.c")
        .compile_intermediates();
    // ein Objekt aus allen, dann umbenennen, dann als Bibliothek
    let one = out.join("mwzkp-all.o");
    let ok = Command::new("ld").arg("-r").arg("-o").arg(&one).args(&objs).status().expect("ld");
    assert!(ok.success(), "ld -r failed");
    let nm = Command::new("nm").arg("-g").arg("--defined-only").arg(&one).output().expect("nm");
    let mut list = String::new();
    for l in String::from_utf8_lossy(&nm.stdout).lines() {
        if let Some(name) = l.split_whitespace().nth(2) {
            if name.starts_with("secp256k1_") {
                list.push_str(&format!("{name} mwzkp_{name}\n"));
            }
        }
    }
    assert!(list.contains("secp256k1_context_create"), "nm found no secp256k1 symbols");
    let map = out.join("rename.txt");
    std::fs::write(&map, list).unwrap();
    let ok = Command::new("objcopy").arg(format!("--redefine-syms={}", map.display())).arg(&one).status().expect("objcopy");
    assert!(ok.success(), "objcopy failed");
    let lib = out.join("libmwzkp.a");
    let _ = std::fs::remove_file(&lib);
    let ok = Command::new("ar").arg("rcs").arg(&lib).arg(&one).status().expect("ar");
    assert!(ok.success(), "ar failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=mwzkp");
    println!("cargo:rerun-if-changed=glue.c");
    println!("cargo:rerun-if-changed=secp256k1-zkp");
}
