#!/bin/sh
# mweb.wasm fuer die Arcade-Seite (MWEB senden, Nutzer 2026-12-21): secp256k1-zkp aus Litecoin (../secp256k1-zkp, dieselben
# Quellen wie chaind) + glue.c + libc.c (kleiner Speicher, kein libc). Braucht clang mit wasm32 und wasm-ld (Alpine: lld22).
# Ergebnis: mweb.wasm hier; auf die Seite als mweb.wasm (mit mwebzkp.js). Die live Datei (sha256 48dfa50d) wurde aus
# litecoin-24/src/secp256k1 gebaut; von hier gebaut weicht sie nur in den eingebauten Dateinamen (__FILE__) ab.
set -e
cd "$(dirname "$0")"
Z=../secp256k1-zkp
O=$(mktemp -d)
F="--target=wasm32 -include string.h -O2 -nostdlib -ffreestanding -Iinc -I$Z -I$Z/src -I$Z/include -DUSE_EXTERNAL_DEFAULT_CALLBACKS=1 -DUSE_FORCE_WIDEMUL_INT64=1 -DECMULT_WINDOW_SIZE=15 -DECMULT_GEN_PREC_BITS=4 -DENABLE_MODULE_GENERATOR=1 -DENABLE_MODULE_COMMITMENT=1 -DENABLE_MODULE_BULLETPROOF=1 -DENABLE_MODULE_SCHNORRSIG=1 -DENABLE_MODULE_EXTRAKEYS=1 -Wno-unused-function"
clang $F -c $Z/src/secp256k1.c -o $O/secp.o
clang $F -c $Z/src/precomputed_ecmult.c -o $O/pre1.o
clang $F -c $Z/src/precomputed_ecmult_gen.c -o $O/pre2.o
clang $F -c glue.c -o $O/glue.o
clang --target=wasm32 -O2 -nostdlib -ffreestanding -Iinc -c libc.c -o $O/libc.o
clang --target=wasm32 -O2 -nostdlib -Wl,--no-entry -Wl,--export=mw_reset -Wl,--export=mw_mark -Wl,--allow-undefined-file=/dev/null -Wl,-z,stack-size=1048576 -o mweb.wasm $O/secp.o $O/pre1.o $O/pre2.o $O/glue.o $O/libc.o
rm -r "$O"
ls -la mweb.wasm
