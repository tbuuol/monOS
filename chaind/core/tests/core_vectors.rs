//! Bitcoin Core's own test data (src/test/data of 32.2) against the script library here with the flags a node asks for.
//! CORE_TEST_DATA=<that folder>; without it there is nothing to check.

use arcade_chain::{Hash256, Tx};
use bitcoinconsensus::{verify_tx, Utxo};
use serde_json::Value;
use std::collections::HashMap;

/// Flags by Core's names; SIGPUSHONLY and what came after Core 26 the library does not take
const FLAGS: [(&str, u32); 21] = [
    ("P2SH", 0), ("STRICTENC", 1), ("DERSIG", 2), ("LOW_S", 3), ("NULLDUMMY", 4), ("SIGPUSHONLY", 5), ("MINIMALDATA", 6),
    ("DISCOURAGE_UPGRADABLE_NOPS", 7), ("CLEANSTACK", 8), ("CHECKLOCKTIMEVERIFY", 9), ("CHECKSEQUENCEVERIFY", 10), ("WITNESS", 11),
    ("DISCOURAGE_UPGRADABLE_WITNESS_PROGRAM", 12), ("MINIMALIF", 13), ("NULLFAIL", 14), ("WITNESS_PUBKEYTYPE", 15), ("CONST_SCRIPTCODE", 16),
    ("TAPROOT", 17), ("DISCOURAGE_UPGRADABLE_TAPROOT_VERSION", 18), ("DISCOURAGE_OP_SUCCESS", 19), ("DISCOURAGE_UPGRADABLE_PUBKEYTYPE", 20),
];
const ALL: u32 = (1 << 21) - 1 - (1 << 5);

fn flags(s: &str) -> Option<u32> {
    s.split(',').filter(|w| !w.is_empty() && *w != "NONE").map(|w| FLAGS.iter().find(|f| f.0 == w).map(|f| 1u32 << f.1)).try_fold(0, |a, f| Some(a | f?))
}

fn data(name: &str) -> Option<Vec<Value>> {
    let dir = std::env::var("CORE_TEST_DATA").ok()?;
    serde_json::from_str(&std::fs::read_to_string(format!("{dir}/{name}")).unwrap()).unwrap()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn push(d: &[u8]) -> Vec<u8> {
    match d.len() {
        n @ 0..=75 => [&[n as u8][..], d].concat(),
        n @ 76..=255 => [&[0x4c, n as u8][..], d].concat(),
        n => [&[0x4d][..], &(n as u16).to_le_bytes(), d].concat(),
    }
}

/// ParseScript
fn script(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for w in s.split_ascii_whitespace() {
        if let Ok(n) = w.parse::<i64>() {
            match n {
                0 => out.push(0),
                -1 | 1..=16 => out.push((0x50 + n) as u8),
                _ => {
                    let (mut a, mut b) = (n.unsigned_abs(), Vec::new());
                    while a > 0 {
                        b.push(a as u8);
                        a >>= 8;
                    }
                    if b[b.len() - 1] & 0x80 != 0 {
                        b.push(0);
                    }
                    if n < 0 {
                        *b.last_mut().unwrap() |= 0x80;
                    }
                    out.extend(push(&b));
                }
            }
        } else if let Some(h) = w.strip_prefix("0x") {
            out.extend(unhex(h));
        } else if let Some(t) = w.strip_prefix('\'') {
            out.extend(push(t.strip_suffix('\'').unwrap().as_bytes()));
        } else {
            let name = w.strip_prefix("OP_").unwrap_or(w);
            let op = (0x4c..=0xbau8).find(|o| chaind_core::script_asm::op_name(*o).strip_prefix("OP_") == Some(name)).unwrap_or_else(|| panic!("{w}?"));
            out.push(op);
        }
    }
    out
}

fn check(raw: &[u8], coins: &[(Vec<u8>, i64)], flags: u32) -> bool {
    let spent: Vec<Utxo> = coins.iter().map(|(s, v)| Utxo { script_pubkey: s.as_ptr(), script_pubkey_len: s.len() as u32, value: *v }).collect();
    verify_tx(&spent, raw, true, flags, None, None).is_ok()
}

/// What the library can be asked: some flags need others
fn fill(mut f: u32) -> u32 {
    if f & (1 << 8) != 0 {
        f |= 1 << 11;
    }
    if f & (1 << 11) != 0 {
        f |= 1;
    }
    f
}

#[test]
fn transactions() {
    for (file, good) in [("tx_valid.json", true), ("tx_invalid.json", false)] {
        let Some(tests) = data(file) else { return };
        let (mut n, mut left) = (0, 0);
        for t in tests.iter().filter(|t| t[0].is_array()) {
            let (raw, word) = (unhex(t[1].as_str().unwrap()), t[2].as_str().unwrap());
            if word == "BADTX" {
                continue; // no script question (CheckTransaction)
            }
            let Some(f) = flags(word) else { left += 1; continue };
            let coins: HashMap<(String, u32), (Vec<u8>, i64)> = t[0].as_array().unwrap().iter().map(|i| {
                ((i[0].as_str().unwrap().to_string(), i[1].as_i64().unwrap() as u32), (script(i[2].as_str().unwrap()), i[3].as_i64().unwrap_or(0)))
            }).collect();
            let tx = Tx::parse(&raw).unwrap();
            let spent: Vec<_> = tx.inputs.iter().map(|i| coins[&(Hash256::to_hex(&i.prevout.txid), i.prevout.vout)].clone()).collect();
            // valid: the flags are those left out; invalid: those that make it so
            if !good && f & (1 << 5) != 0 {
                left += 1;
                continue;
            }
            let f = if good { !f & ALL } else { f };
            assert_eq!(check(&raw, &spent, f), good, "{file}: {t}");
            n += 1;
        }
        println!("{file}: {n} as Core says, {left} left out");
        assert!(n > 80 && left < 10);
    }
}

#[test]
fn scripts() {
    let Some(tests) = data("script_tests.json") else { return };
    let (mut n, mut left, mut wrong) = (0, 0, Vec::new());
    for t in tests.iter().map(|t| t.as_array().unwrap()).filter(|t| t.len() >= 4) {
        let (wit, amount, at) = match t[0].as_array() {
            Some(w) => (w[..w.len() - 1].iter().map(|x| x.as_str().unwrap().to_string()).collect::<Vec<_>>(), (w[w.len() - 1].as_f64().unwrap() * 1e8).round() as i64, 1),
            None => (vec![], 0, 0),
        };
        let s = |i: usize| t[at + i].as_str().unwrap();
        // (Taproot's are written with placeholders: tx_valid.json and the real blocks have some)
        let Some(f) = flags(s(2)).filter(|f| f & (1 << 5) == 0 && !wit.iter().any(|w| w.starts_with('#')) && !s(1).contains('#')) else { left += 1; continue };
        let (sig, spk) = (script(s(0)), script(s(1)));
        let var = |n: usize| if n < 253 { vec![n as u8] } else { [&[253][..], &(n as u16).to_le_bytes()].concat() };
        let credit = [&1i32.to_le_bytes()[..], &[1], &[0; 32], &[0xff; 4], &[2, 0, 0], &[0xff; 4], &[1], &amount.to_le_bytes(), &var(spk.len()), &spk, &[0; 4]].concat();
        let from = Tx::parse(&credit).unwrap().txid;
        let body = [&[1][..], &from.0, &[0; 4], &var(sig.len()), &sig, &[0xff; 4], &[1], &amount.to_le_bytes(), &[0]].concat();
        let raw = if wit.is_empty() {
            [&1i32.to_le_bytes()[..], &body, &[0; 4]].concat()
        } else {
            let w: Vec<u8> = wit.iter().flat_map(|x| { let b = unhex(x); [var(b.len()), b].concat() }).collect();
            [&1i32.to_le_bytes()[..], &[0, 1], &body, &var(wit.len()), &w, &[0; 4]].concat()
        };
        if check(&raw, &[(spk, amount)], fill(f)) != (s(3) == "OK") {
            wrong.push(format!("{t:?}"));
        }
        n += 1;
    }
    println!("script_tests.json: {n} checked, {left} left out");
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(n > 1_000 && left < 120, "{n} {left}");
}
