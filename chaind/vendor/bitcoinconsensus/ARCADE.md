# bitcoinconsensus 0.106.0+26.0, patched for Arcade V1

A copy of the crates.io crate (MIT; Bitcoin Core 26.0's libbitcoinconsensus) with one addition,
marked `ARCADE PATCH`:

- `depend/bitcoin/src/script/interpreter.cpp`: `arcade_set_sighash_prefix`, a per-thread 32-byte
  prefix that `SignatureHash` writes ahead of the message (legacy and witness v0), as Luckycoin's
  interpreter writes its `CHAIN_ID` from block 276,500 ("revival" signatures).
- `src/lib.rs`: `verify_with_flags_and_sighash_prefix`, which sets the prefix for one call.

With no prefix set every hash is Bitcoin's own. Wired in by `[patch.crates-io]` in the workspace
Cargo.toml.

## chaind additions (ArcadeOS)

- `interpreter.cpp`: `arcade_set_tx_time`, a per-thread transaction time written after `nVersion` in the legacy
  signature hash (Kotia, PPCoin-style transactions); `ARCADE_VERIFY_DERKEY` (1 << 29), Kotia's pubkey encoding rule.
- `bitcoinconsensus.cpp`: the flag check also lets LOW_S (1 << 3) and DERKEY (1 << 29) through.
- `src/lib.rs`: `verify_with_flags_and_tx_time`.
- Kotia v28.4.0, written after `src/script/interpreter.cpp` of its own node (qKotia; the rules are in `doc/kotia-rules.md`
  and `doc/p2mr.md` there): `ARCADE_VERIFY_CHECKPQ` (1 << 27), OP_NOP4 checks the ML-DSA-44 signature of a Q address;
  `ARCADE_VERIFY_P2MR` (1 << 28), witness version 2 with 32 bytes is a tree of scripts with Schnorr and ML-DSA-44 keys
  (`SigVersion::P2MR`). With a transaction time set, the hashes of SegWit and Taproot have it behind the version, and
  the tags `KotiaTapSighash` and `KotiaP2MRSighash`. Without these flags and without a time everything is as before.
  The ML-DSA-44 check itself comes from outside (`arcade_set_mldsa44`, `set_mldsa44` in `src/lib.rs`), so this library
  needs no other one; without it both flags are refused. Some copies of stack elements became moves, as in qKotia.
- `bitcoinconsensus.cpp`: `arcade_verify_tx`, every input of one transaction in one call (the transaction read and its
  `PrecomputedTransactionData` built once, as Core's `CheckInputScripts`); the same result, failing input and error
  code as one `verify_script` per input. `src/lib.rs`: `verify_tx` (with the sighash prefix or tx time per thread).
- `build.rs`: `rerun-if-changed` for the C++ sources (the cc crate's `rerun-if-env-changed` turned off cargo's default
  rerun, so a patch in `depend/` was not rebuilt).
