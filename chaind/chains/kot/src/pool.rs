//! What Kotia's nodes ask of a transaction that waits for a block (Kotia Core 28 policy.cpp, AcceptToMemoryPool), as far as
//! it is new with the Q addresses and SegWit. The core checks everything else as on every chain (`mempool.rs`).
//!
//! - A coin of a Q address is spent in the one form that is standard: the key in three pieces and the signature in five.
//! - Before SegWit is on (`switch.rs`) nothing that belongs to it: no witness, no output only a witness could spend, no
//!   coin of such an output. Until then anyone could take what is paid there.
//! - After that no witness program without rules of its own: anyone could take what is paid there.

use crate::switch;
use arcade_chain::sigops::{is_kotia_q, is_p2sh, last_push, witness_program, KOTIA_Q_COST};
use arcade_chain::Tx;
use chaind_core::mempool::Coin;

/// The pieces of an ML-DSA-44 key (1312 bytes) and signature (2420) in the input that spends a coin of a Q address: a
/// script element has at most 520 bytes.
pub const Q_PARTS: [usize; 8] = [520, 520, 272, 520, 520, 520, 520, 340];

/// Is this the input script of such a coin: exactly those eight pushes, each in its shortest form (OP_PUSHDATA2)?
pub fn is_q_input(script_sig: &[u8]) -> bool {
    let mut rest = script_sig;
    for n in Q_PARTS {
        let [lo, hi] = (n as u16).to_le_bytes();
        match rest.strip_prefix(&[0x4d, lo, hi]).and_then(|r| r.split_at_checked(n)) {
            Some((_, r)) => rest = r,
            None => return false,
        }
    }
    rest.is_empty()
}

/// Has Kotia rules for this witness program? Without them it can be spent by anyone.
fn known(program: (u8, &[u8])) -> bool {
    matches!((program.0, program.1.len()), (0, 20) | (0, 32) | (1, 32) | (2, 32))
}

/// Could anyone take what is paid to this script in the block at `height`? A witness program that no rule guards (yet).
pub fn unguarded(script: &[u8], height: u32) -> bool {
    witness_program(script).is_some_and(|p| !switch::on(height) || !known(p))
}

/// The rule for a transaction that could go into the block at `height`, given the coins it spends. What it counts beyond
/// the signature operations of its scripts, or why it is not taken.
pub fn rule(tx: &Tx, spent: &[Coin], height: u32) -> Result<u64, String> {
    let on = switch::on(height);
    if tx.has_witness() && !on {
        return Err("no-witness-yet".into());
    }
    if let Some(i) = tx.outputs.iter().position(|o| unguarded(&o.script_pubkey, height)) {
        return Err(format!("scriptpubkey (output {i}: anyone could spend it{})", if on { "" } else { " until SegWit is on" }));
    }
    let mut cost = 0;
    for (i, (input, coin)) in tx.inputs.iter().zip(spent).enumerate() {
        if is_kotia_q(&coin.script) {
            if !is_q_input(&input.script_sig) {
                return Err(format!("bad-txns-nonstandard-inputs (input {i}: a coin of a Q address is spent with the key in three pieces and the signature in five)"));
            }
            cost += KOTIA_Q_COST;
        }
        // a P2SH script can hold a witness program too, but only one of version 0
        let wrapped = is_p2sh(&coin.script).then(|| last_push(&input.script_sig)).flatten().and_then(witness_program);
        let ok = match (witness_program(&coin.script), wrapped) {
            (Some(p), _) => on && known(p),
            (None, Some(p)) => on && known(p) && p.0 == 0,
            (None, None) => true,
        };
        if !ok {
            return Err(format!("bad-txns-nonstandard-inputs (input {i}: {})", if on { "a witness program without rules" } else { "no-witness-yet" }));
        }
    }
    Ok(cost)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Hash256, OutPoint, TxIn, TxOut};

    fn coin(script: &[u8]) -> Coin {
        Coin { value: 100, script: script.to_vec(), height: 1, coinbase: false, pegout: false }
    }

    fn tx(inputs: &[(Vec<u8>, Vec<Vec<u8>>)], outputs: &[Vec<u8>]) -> Tx {
        Tx {
            version: 2,
            time: Some(1),
            inputs: inputs.iter().map(|(s, w)| TxIn { prevout: OutPoint { txid: Hash256([1; 32]), vout: 0 }, script_sig: s.clone(), sequence: u32::MAX, witness: w.clone() }).collect(),
            outputs: outputs.iter().map(|s| TxOut { value: 1, script_pubkey: s.clone() }).collect(),
            lock_time: 0,
            txid: Hash256([2; 32]),
            raw: vec![],
            hogex: false,
        }
    }

    pub(crate) fn q_input() -> Vec<u8> {
        Q_PARTS.iter().flat_map(|n| [&[0x4d][..], &(*n as u16).to_le_bytes(), &vec![7; *n]].concat()).collect()
    }

    const P2PKH: [u8; 25] = [0x76, 0xa9, 0x14, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 0x88, 0xac];

    fn q() -> Vec<u8> {
        [&[0x14][..], &[5; 20], &[0xb3]].concat()
    }

    fn program(version: u8, len: usize) -> Vec<u8> {
        [&[if version == 0 { 0 } else { 0x50 + version }, len as u8][..], &vec![3; len]].concat()
    }

    #[test]
    fn a_coin_of_a_q_address_is_spent_in_one_form_only() {
        let good = q_input();
        assert_eq!(good.len(), 3756);
        let pay = |s: &[u8]| rule(&tx(&[(s.to_vec(), vec![])], &[P2PKH.to_vec()]), &[coin(&q())], 5);
        assert_eq!(pay(&good), Ok(400));
        // two of them count twice, one next to an ordinary coin once
        let two = tx(&[(good.clone(), vec![]), (good.clone(), vec![])], &[q()]);
        assert_eq!(rule(&two, &[coin(&q()), coin(&q())], 5), Ok(800));
        let mixed = tx(&[(good.clone(), vec![]), (vec![1, 2], vec![])], &[q()]);
        assert_eq!(rule(&mixed, &[coin(&q()), coin(&P2PKH)], 5), Ok(400));
        // more or less than the eight pieces, other sizes, another form of a push
        let mut bad = vec![vec![], good[..good.len() - 1].to_vec(), [&good[..], &[0x51]].concat(), good[523..].to_vec()];
        let mut other = good.clone();
        other[1] -= 1;
        bad.push(other);
        bad.push([&[0x4e, 8, 2, 0, 0][..], &good[3..]].concat());
        for b in bad {
            assert!(pay(&b).unwrap_err().contains("nonstandard-inputs"), "{} bytes", b.len());
        }
    }

    #[test]
    fn nothing_of_segwit_gets_in_before_it_is_on() {
        let wrapped = [&[0xa9, 0x14][..], &[4; 20], &[0x87]].concat();
        let redeem = |p: Vec<u8>| [&[p.len() as u8][..], &p].concat();
        let sig = vec![vec![1; 71], vec![2; 33]];
        let plain = || (vec![1, 2], vec![]);
        // (transaction, coin): what SegWit brings
        let new = [
            (tx(&[(vec![], sig.clone())], &[P2PKH.to_vec()]), coin(&program(0, 20))),
            (tx(&[(vec![], vec![])], &[P2PKH.to_vec()]), coin(&program(0, 32))),
            (tx(&[(vec![], vec![vec![1; 64]])], &[P2PKH.to_vec()]), coin(&program(1, 32))),
            (tx(&[(vec![], vec![vec![1; 64]])], &[P2PKH.to_vec()]), coin(&program(2, 32))),
            (tx(&[(redeem(program(0, 20)), vec![])], &[P2PKH.to_vec()]), coin(&wrapped)),
            (tx(&[plain()], &[program(0, 20)]), coin(&P2PKH)),
            (tx(&[plain()], &[P2PKH.to_vec(), program(1, 32)]), coin(&P2PKH)),
            (tx(&[plain()], &[program(2, 32)]), coin(&P2PKH)),
        ];
        switch::tests::with_start(1000, || {
            for (i, (t, c)) in new.iter().enumerate() {
                let c = std::slice::from_ref(c);
                assert!(rule(t, c, 999).is_err(), "{i}");
                assert_eq!(rule(t, c, 1000), Ok(0), "{i}");
            }
            // these never: nothing says who may spend them
            for p in [program(0, 21), program(1, 33), program(1, 20), program(2, 20), program(3, 32), program(16, 2)] {
                assert!(rule(&tx(&[plain()], &[p.clone()]), &[coin(&P2PKH)], 1000).unwrap_err().contains("scriptpubkey"), "{p:02x?}");
                assert!(rule(&tx(&[(vec![], vec![])], &[P2PKH.to_vec()]), &[coin(&p)], 1000).is_err(), "{p:02x?}");
            }
            assert!(rule(&tx(&[(redeem(program(1, 32)), vec![])], &[P2PKH.to_vec()]), &[coin(&wrapped)], 1000).is_err());
            // and what was there before goes on as before
            for h in [999, 1000] {
                assert_eq!(rule(&tx(&[plain()], &[P2PKH.to_vec(), vec![0x6a, 1, 1], wrapped.clone()]), &[coin(&P2PKH)], h), Ok(0));
                assert_eq!(rule(&tx(&[(redeem(vec![0x51, 0x52, 0x93]), vec![])], &[P2PKH.to_vec()]), &[coin(&wrapped)], h), Ok(0));
            }
        });
    }
}
