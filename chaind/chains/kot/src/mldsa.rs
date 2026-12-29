//! The signatures of Kotia's Q addresses (and of the keys in `qkot1z...` scripts): ML-DSA-44, checked by OpenSSL
//! (`mldsa44.c`). The script verifier is C++ that all chains share and knows nothing of OpenSSL: it gets this check
//! handed in, and it refuses Kotia's rules as long as it has none.

use std::ffi::{c_int, c_uchar};
use std::sync::OnceLock;

extern "C" {
    fn kotia_mldsa44_init() -> c_int;
    fn kotia_mldsa44_verify(pubkey: *const c_uchar, hash: *const c_uchar, signature: *const c_uchar) -> c_int;
}

pub const KEY_SIZE: usize = 1312;
pub const SIGNATURE_SIZE: usize = 2420;

/// One key, one hash and its signature out of qKotia's test vectors (`src/test/data/p2mr_vectors.json`, the first
/// transaction), which were made by an implementation that shares no code with OpenSSL's caller here.
static KNOWN: &[u8; KEY_SIZE + 32 + SIGNATURE_SIZE] = include_bytes!("../testdata/mldsa44.bin");

/// Whether this signature of this hash was made with the key behind `pubkey`.
fn verify(pubkey: &[u8; KEY_SIZE], hash: &[u8; 32], signature: &[u8; SIGNATURE_SIZE]) -> bool {
    unsafe { kotia_mldsa44_verify(pubkey.as_ptr(), hash.as_ptr(), signature.as_ptr()) == 1 }
}

/// Makes the check ready and hands it to the script verifier, once per program. Before that it has to say yes to a
/// signature that is right and no to the same one with a single bit changed: a build whose library does not work must
/// not judge blocks.
pub fn ready() -> Result<(), String> {
    static DONE: OnceLock<Result<(), String>> = OnceLock::new();
    DONE.get_or_init(|| {
        if unsafe { kotia_mldsa44_init() } != 1 {
            return Err("OpenSSL does not start: Kotia's Q signatures cannot be checked".into());
        }
        let key: &[u8; KEY_SIZE] = KNOWN[..KEY_SIZE].try_into().expect("size");
        let hash: &[u8; 32] = KNOWN[KEY_SIZE..KEY_SIZE + 32].try_into().expect("size");
        let mut signature: [u8; SIGNATURE_SIZE] = KNOWN[KEY_SIZE + 32..].try_into().expect("size");
        let right = verify(key, hash, &signature);
        signature[1000] ^= 1;
        if !right || verify(key, hash, &signature) {
            return Err("OpenSSL's ML-DSA-44 gives wrong answers: Kotia's Q signatures cannot be checked".into());
        }
        bitcoinconsensus::set_mldsa44(kotia_mldsa44_verify);
        Ok(())
    })
    .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_signature_counts() {
        ready().unwrap();
        let part = |from: usize, len: usize| KNOWN[from..from + len].to_vec();
        let (key, hash, sig) = (part(0, KEY_SIZE), part(KEY_SIZE, 32), part(KEY_SIZE + 32, SIGNATURE_SIZE));
        let ok = |k: &[u8], h: &[u8], s: &[u8]| verify(k.try_into().unwrap(), h.try_into().unwrap(), s.try_into().unwrap());
        assert!(ok(&key, &hash, &sig));
        // every part counts, at its start, in the middle and at its end
        for (which, len) in [(0, KEY_SIZE), (1, 32), (2, SIGNATURE_SIZE)] {
            for at in [0, len / 2, len - 1] {
                let mut p = [key.clone(), hash.clone(), sig.clone()];
                p[which][at] ^= 1;
                assert!(!ok(&p[0], &p[1], &p[2]), "part {which}, byte {at}");
            }
        }
        assert!(!ok(&[0; KEY_SIZE], &hash, &sig) && !ok(&key, &hash, &[0; SIGNATURE_SIZE]));
        // from several threads at once, as blocks are checked
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| (0..20).for_each(|_| assert!(ok(&key, &hash, &sig))));
            }
        });
    }
}
