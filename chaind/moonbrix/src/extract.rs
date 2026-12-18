//! Where a command stands in a transaction (spec §2): a Taproot envelope in an input's witness (it goes first), or
//! OP_RETURN outputs. Only bytes are looked at here; who sent it needs the spent coins (run.rs).

use crate::cmd::MARKER;
use arcade_chain::Tx;

/// Where the payload came from
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Via {
    /// the envelope in the witness of input `i` (the reveal); the sender paid the commit that input spends
    Taproot(usize),
    OpReturn,
}

/// A transaction's payload: (where, payload with the marker). Err: it carries the marker but breaks the form.
pub type Found = Result<(Via, Vec<u8>), &'static str>;

/// The pushes of a script, or None at the first opcode that is not a push (and at a cut-off push)
fn pushes(s: &[u8]) -> Option<Vec<&[u8]>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let (data, next) = push_at(s, i)?;
        out.push(data);
        i = next;
    }
    Some(out)
}

/// The push at `i`: (its data, where the next opcode starts), None if the opcode there is no push
fn push_at(s: &[u8], i: usize) -> Option<(&[u8], usize)> {
    let op = *s.get(i)?;
    let (len, at) = match op {
        0x00 => (0, i + 1),
        0x01..=0x4b => (op as usize, i + 1),
        0x4c => (*s.get(i + 1)? as usize, i + 2),
        0x4d => (u16::from_le_bytes(s.get(i + 1..i + 3)?.try_into().ok()?) as usize, i + 3),
        0x4e => (u32::from_le_bytes(s.get(i + 1..i + 5)?.try_into().ok()?) as usize, i + 5),
        _ => return None,
    };
    Some((s.get(at..at.checked_add(len)?)?, at + len))
}

/// The tapscript of a script-path spend: the witness without its annex, then [.., script, control block]
fn tapscript(w: &[Vec<u8>]) -> Option<&[u8]> {
    let mut n = w.len();
    if n >= 2 && w[n - 1].first() == Some(&0x50) {
        n -= 1;
    }
    if n < 2 {
        return None;
    }
    let control = &w[n - 1];
    if control.len() < 33 || (control.len() - 33) % 32 != 0 || control[0] & 0xfe != 0xc0 {
        return None;
    }
    Some(&w[n - 2])
}

/// The first MoonBrix envelope in a tapscript: OP_FALSE OP_IF "MB" <pushes> OP_ENDIF -> "MB" ‖ the pushes
fn envelope(script: &[u8]) -> Option<Vec<u8>> {
    let mut i = 0;
    while i + 1 < script.len() {
        if script[i] == 0x00 && script[i + 1] == 0x63 {
            if let Some((tag, mut at)) = push_at(script, i + 2) {
                if tag == MARKER {
                    let mut payload = MARKER.to_vec();
                    loop {
                        match script.get(at) {
                            Some(0x68) => return Some(payload),
                            Some(_) => match push_at(script, at) {
                                Some((d, next)) => {
                                    payload.extend_from_slice(d);
                                    at = next;
                                }
                                None => break,
                            },
                            None => break,
                        }
                    }
                }
            }
        }
        // on to the next opcode (skipping push data)
        i = match push_at(script, i) {
            Some((_, next)) => next,
            None => i + 1,
        };
    }
    None
}

/// The payload of a transaction, if it carries one (Taproot first, then OP_RETURN)
pub fn payload(tx: &Tx) -> Option<Found> {
    for (i, inp) in tx.inputs.iter().enumerate() {
        if let Some(p) = tapscript(&inp.witness).and_then(envelope) {
            return Some(Ok((Via::Taproot(i), p)));
        }
    }
    let mut out: Option<Vec<u8>> = None;
    for o in &tx.outputs {
        let s = &o.script_pubkey;
        if s.first() != Some(&0x6a) {
            continue;
        }
        let ps = pushes(&s[1..]);
        match &mut out {
            None => {
                // the first OP_RETURN whose first push starts with the marker
                if !starts_with_marker_push(&s[1..]) {
                    continue;
                }
                match ps {
                    Some(ps) => out = Some(ps.concat()),
                    None => return Some(Err("an OP_RETURN holds more than data pushes")),
                }
            }
            Some(acc) => match ps {
                Some(ps) => acc.extend(ps.concat()),
                None => return Some(Err("an OP_RETURN after the command holds more than data pushes")),
            },
        }
    }
    out.map(|p| Ok((Via::OpReturn, p)))
}

/// Whether a script's first push starts with the marker (to tell a broken MoonBrix OP_RETURN from someone else's)
fn starts_with_marker_push(s: &[u8]) -> bool {
    push_at(s, 0).is_some_and(|(d, _)| d.starts_with(&MARKER))
}

/// Quick look whether a transaction can carry a payload at all (before anything is parsed further)
pub fn maybe(tx: &Tx) -> bool {
    tx.outputs.iter().any(|o| o.script_pubkey.first() == Some(&0x6a) && o.script_pubkey.windows(2).any(|w| w == MARKER))
        || tx.inputs.iter().any(|i| i.witness.iter().any(|w| w.windows(5).any(|x| x == [0x00, 0x63, 0x02, b'M', b'B'])))
}

/// The public key an input shows when it spends (P2PKH scriptSig, P2WPKH and P2SH-P2WPKH witness): compressed only
pub fn shown_key(inp: &arcade_chain::TxIn) -> Option<[u8; 33]> {
    let k = if inp.witness.len() == 2 {
        inp.witness[1].as_slice()
    } else {
        let ps = pushes(&inp.script_sig)?;
        if ps.len() != 2 {
            return None;
        }
        ps[1]
    };
    (k.len() == 33 && (k[0] == 2 || k[0] == 3)).then(|| k.try_into().expect("33 bytes"))
}

/// The OP_RETURN outputs that carry `payload` (MARKER included), at most `max_bytes` of data each and `max_count`
/// of them; for building (run.rs never uses limits when reading)
pub fn op_returns(payload: &[u8], max_bytes: usize, max_count: usize) -> Option<Vec<Vec<u8>>> {
    let max_bytes = max_bytes.max(1);
    let parts: Vec<&[u8]> = payload.chunks(max_bytes).collect();
    if parts.len() > max_count {
        return None;
    }
    Some(parts.into_iter().map(|d| {
        let mut s = vec![0x6a];
        push(&mut s, d);
        s
    }).collect())
}

/// A data push (shortest form)
pub fn push(s: &mut Vec<u8>, d: &[u8]) {
    match d.len() {
        0..=0x4b => s.push(d.len() as u8),
        0x4c..=0xff => s.extend([0x4c, d.len() as u8]),
        0x100..=0xffff => {
            s.push(0x4d);
            s.extend((d.len() as u16).to_le_bytes());
        }
        _ => {
            s.push(0x4e);
            s.extend((d.len() as u32).to_le_bytes());
        }
    }
    s.extend_from_slice(d);
}

/// The tapscript of a MoonBrix envelope (for building a commit): `<key> OP_CHECKSIG OP_FALSE OP_IF "MB" <pieces of at
/// most 520 bytes> OP_ENDIF`; `key` an x-only key, or None for a leaf anyone can spend (tests)
pub fn envelope_script(key: Option<&[u8; 32]>, payload: &[u8]) -> Vec<u8> {
    let mut s = Vec::new();
    if let Some(k) = key {
        push(&mut s, k);
        s.push(0xac);
    }
    s.extend([0x00, 0x63]);
    push(&mut s, &MARKER);
    for piece in payload[MARKER.len()..].chunks(520) {
        push(&mut s, piece);
    }
    s.push(0x68);
    if key.is_none() {
        s.push(0x51);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Hash256, OutPoint, TxIn, TxOut};

    fn tx(inputs: Vec<TxIn>, outputs: Vec<Vec<u8>>) -> Tx {
        Tx {
            version: 2,
            time: None,
            inputs,
            outputs: outputs.into_iter().map(|s| TxOut { value: 0, script_pubkey: s }).collect(),
            lock_time: 0,
            txid: Hash256::ZERO,
            raw: vec![],
            hogex: false,
        }
    }

    fn input(witness: Vec<Vec<u8>>) -> TxIn {
        TxIn { prevout: OutPoint { txid: Hash256::ZERO, vout: 0 }, script_sig: vec![], sequence: 0, witness }
    }

    #[test]
    fn op_returns_are_joined_from_the_first_with_the_marker() {
        let cmd = b"MB\x03\x04moon".to_vec();
        let outs = op_returns(&cmd, 4, 5).unwrap();
        assert_eq!(outs.len(), 2);
        // an Omni OP_RETURN before it is passed over
        let mut all = vec![vec![0x6a, 4, b'o', b'm', b'n', b'i']];
        all.extend(outs);
        all.push(vec![0x76, 0xa9]);
        let t = tx(vec![input(vec![])], all);
        assert!(maybe(&t));
        assert_eq!(payload(&t), Some(Ok((Via::OpReturn, cmd))));
        // OP_1 in a later OP_RETURN rejects it
        let t = tx(vec![input(vec![])], vec![vec![0x6a, 2, b'M', b'B'], vec![0x6a, 0x51]]);
        assert!(payload(&t).unwrap().is_err());
        // nothing of ours
        assert_eq!(payload(&tx(vec![input(vec![])], vec![vec![0x6a, 2, b'X', b'Y']])), None);
    }

    #[test]
    fn a_taproot_envelope_goes_before_op_return() {
        let big: Vec<u8> = [b"MB".to_vec(), vec![13], vec![7; 1500]].concat();
        let script = envelope_script(Some(&[2; 32]), &big);
        let control = [vec![0xc0], vec![1; 32]].concat();
        let t = tx(vec![input(vec![]), input(vec![vec![1; 64], script, control])], vec![vec![0x6a, 4, b'M', b'B', 3, 0]]);
        assert!(maybe(&t));
        assert_eq!(payload(&t), Some(Ok((Via::Taproot(1), big))));
    }

    #[test]
    fn shown_keys() {
        let pk = [vec![2], vec![5; 32]].concat();
        let mut ss = Vec::new();
        push(&mut ss, &[1; 71]);
        push(&mut ss, &pk);
        let i = TxIn { prevout: OutPoint { txid: Hash256::ZERO, vout: 0 }, script_sig: ss, sequence: 0, witness: vec![] };
        assert_eq!(shown_key(&i).map(|k| k.to_vec()), Some(pk.clone()));
        assert_eq!(shown_key(&input(vec![vec![1; 71], pk.clone()])).map(|k| k.to_vec()), Some(pk));
    }
}
