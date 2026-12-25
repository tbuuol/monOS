//! Blocks in and out. MoonBrix follows the chain's txindex (never ahead of it): it reads the raw blocks itself, looks
//! for the marker in the raw bytes first (a block without it is not even parsed), and finds a sender by looking up the
//! coin the transaction spends (txindex). One block = one undo record; a reorg takes blocks back one by one.

use crate::cmd::{id_of, Cmd};
use crate::extract::{self, Via};
use crate::rules::{self, Ctx};
use crate::store::{key, St, Store};
use crate::Net;
use arcade_chain::{Block, Hash256, Tx};
use chaind_core::kv::RwTxn;
use serde_json::json;
use std::time::{Duration, Instant};

/// Finds a transaction of the best chain: (height, the transaction)
pub trait Lookup {
    fn find(&self, txid: &Hash256) -> Result<Option<(u32, Tx)>, String>;
}

/// Whether raw bytes can hold a MoonBrix command: an OP_RETURN whose first push starts with "MB", or the envelope's
/// `OP_FALSE OP_IF "MB"`. A block without it is passed over unparsed.
pub fn raw_maybe(b: &[u8]) -> bool {
    let mut i = 0;
    while let Some(p) = b.get(i..).and_then(|s| s.windows(2).position(|w| w == b"MB")) {
        let at = i + p;
        let before = |n: usize| at.checked_sub(n).and_then(|x| b.get(x)).copied();
        let hit = (before(2) == Some(0x6a) && before(1).is_some_and(|l| (2..=0x4b).contains(&l)))
            || (before(3) == Some(0x6a) && before(2) == Some(0x4c))
            || (before(4) == Some(0x6a) && before(3) == Some(0x4d))
            || (before(6) == Some(0x6a) && before(5) == Some(0x4e))
            || (before(3) == Some(0x00) && before(2) == Some(0x63) && before(1) == Some(0x02));
        if hit {
            return true;
        }
        i = at + 1;
    }
    false
}

/// The address an output pays (None: none, e.g. OP_RETURN)
fn addr(net: &Net, script: &[u8]) -> Option<String> {
    chaind_core::addr::address_of(net.params(), script).map(|(_, a)| a)
}

/// The address of the coin an input spends
fn spent_addr(net: &Net, look: &dyn Lookup, inp: &arcade_chain::TxIn) -> Result<Option<String>, String> {
    let Some((_, prev)) = look.find(&inp.prevout.txid)? else { return Ok(None) };
    Ok(prev.outputs.get(inp.prevout.vout as usize).and_then(|o| addr(net, &o.script_pubkey)))
}

/// Whether "Mono was here" stands where it should: the transaction in block 1,236,675, its first output's OP_RETURN
/// data 15 zero bytes, then the text
pub fn mono_ok(look: &dyn Lookup) -> bool {
    let id = Hash256::from_hex(crate::MONO_TXID).expect("hex");
    let Ok(Some((h, tx))) = look.find(&id) else { return false };
    let Some(o) = tx.outputs.first() else { return false };
    let s = &o.script_pubkey;
    if h != crate::MONO_HEIGHT || s.first() != Some(&0x6a) {
        return false;
    }
    let Some(len) = s.get(1).copied() else { return false };
    let data = match len {
        1..=0x4b => s.get(2..2 + len as usize),
        0x4c => s.get(2).and_then(|n| s.get(3..3 + *n as usize)),
        _ => None,
    };
    data.is_some_and(|d| d.len() >= 15 + crate::MONO_TEXT.len() && d[..15] == [0; 15] && d[15..].starts_with(crate::MONO_TEXT))
}

/// The messages (command 22) among waiting transactions, sent to one of `to` (TLD, IP), as `rules::message` would take
/// them from a block: the same form as in the index, with "h": null. `ip_there`: is this IP given out?
pub fn waiting(net: &Net, look: &dyn Lookup, txs: &[Tx], to: &[(String, [u8; 4])], ip_there: &dyn Fn(&str, [u8; 4]) -> bool) -> Vec<serde_json::Value> {
    let mut out = Vec::new();
    for tx in txs.iter().filter(|t| extract::maybe(t)) {
        let Some(Ok((via, payload))) = extract::payload(tx) else { continue };
        let Ok(Cmd::Message { tld, ip, cipher }) = Cmd::parse(&payload, net.mono_ref) else { continue };
        let Some(t) = rules::tld_name(&tld).filter(|t| to.iter().any(|x| x.0 == *t && x.1 == ip)) else { continue };
        if cipher.is_empty() || !ip_there(&t, ip) {
            continue;
        }
        // a sender still unknown (its coin's transaction is not here): the message comes with the block
        let Ok(Some(from)) = sender_of(net, look, tx, &via) else { continue };
        out.push(json!({"tld": t, "ip": crate::wire::ip_text(ip), "from": from, "txid": crate::cmd::id_hex(&id_of(&tx.txid)), "h": null, "cipher": rules::hex(&cipher)}));
    }
    out
}

/// Who sent the command: the address its first input spends from; in a Taproot envelope the one that paid the commit
fn sender_of(net: &Net, look: &dyn Lookup, tx: &Tx, via: &Via) -> Result<Option<String>, String> {
    match via {
        Via::OpReturn => spent_addr(net, look, &tx.inputs[0]),
        Via::Taproot(i) => match look.find(&tx.inputs[*i].prevout.txid)? {
            Some((_, commit)) => match commit.inputs.first() {
                Some(ci) => spent_addr(net, look, ci),
                None => Ok(None),
            },
            None => Ok(None),
        },
    }
}

/// One block: its commands in block order, the shown keys of IP owners; writes go through St (undo of this height).
/// Returns how many commands it saw.
pub fn connect(s: &Store, w: &mut RwTxn, net: &'static Net, look: &dyn Lookup, h: u32, time: u32, txs: &[Tx]) -> Result<usize, String> {
    let mut st = St::new(s, w, h);
    let active = rules::active(&st)?;
    let mut n = 0usize;
    let mut ev = 0u32;
    for (pos, tx) in txs.iter().enumerate() {
        let pos = pos as u32;
        if tx.is_coinbase() {
            continue;
        }
        if active {
            // the keys IP owners show (to encrypt messages to them when the IP has no message key)
            for inp in &tx.inputs {
                if let Some(k) = extract::shown_key(inp) {
                    for a in shown_addrs(net, &k, inp) {
                        let mut pre = vec![b'O'];
                        pre.extend_from_slice(a.as_bytes());
                        pre.push(0);
                        if s.t.prefix_iter(st.w, &pre).map_err(crate::store::e)?.next().is_some() {
                            st.put(&key(b'K', &[a.as_bytes()]), &k)?;
                        }
                    }
                }
            }
        }
        if !extract::maybe(tx) {
            continue;
        }
        let Some(found) = extract::payload(tx) else { continue };
        n += 1;
        let txid = id_of(&tx.txid);
        let mut note = serde_json::Value::Null;
        let mut event = |st: &mut St, note: &serde_json::Value, op: Option<u64>, sender: &str, why: Result<(), String>| -> Result<(), String> {
            let mut v = json!({"txid": crate::cmd::id_hex(&txid), "op": op, "sender": sender, "ok": why.is_ok(), "why": why.err()});
            if !note.is_null() {
                v["note"] = note.clone();
            }
            st.jput(&key(b'E', &[&h.to_be_bytes(), &ev.to_be_bytes()]), &v)?;
            ev += 1;
            Ok(())
        };
        let (via, payload) = match found {
            Ok(x) => x,
            Err(why) => {
                if active {
                    event(&mut st, &note, None, "", Err(why.to_string()))?;
                }
                continue;
            }
        };
        let cmd = Cmd::parse(&payload, net.mono_ref);
        // before the activation only an activation counts, and nothing else is written
        if !active && !matches!(cmd, Ok(Cmd::Activate { .. })) {
            continue;
        }
        let sender = sender_of(net, look, tx, &via)?;
        let op = cmd.as_ref().ok().map(Cmd::op);
        let Some(sender) = sender else {
            event(&mut st, &note, op, "", Err("the sender has no address".into()))?;
            continue;
        };
        let cmd = match cmd {
            Ok(c) => c,
            Err(why) => {
                event(&mut st, &note, None, &sender, Err(why.to_string()))?;
                continue;
            }
        };
        let outs: Vec<(Option<String>, u64)> = tx.outputs.iter().map(|o| (addr(net, &o.script_pubkey), o.value)).collect();
        let mono = || mono_ok(look);
        let ctx = Ctx { net, h, pos, time, txid, sender: sender.clone(), outs, mono_ok: &mono, note: Default::default() };
        let r = rules::apply(&mut st, &ctx, &cmd)?;
        note = ctx.note.into_inner();
        event(&mut st, &note, op, &sender, r)?;
    }
    // a DEX acceptance not paid by the end of its last block
    crate::dex::expire(&mut st, h)?;
    Ok(n)
}

/// The addresses a shown key stands for at this input (P2PKH, P2WPKH, P2SH-P2WPKH)
fn shown_addrs(net: &Net, k: &[u8; 33], inp: &arcade_chain::TxIn) -> Vec<String> {
    let h = arcade_chain::hash::hash160(k);
    let script = if !inp.witness.is_empty() {
        let wpkh = [&[0x00, 20][..], &h].concat();
        if inp.script_sig.is_empty() {
            wpkh
        } else {
            [&[0xa9, 20][..], &arcade_chain::hash::hash160(&wpkh), &[0x87]].concat()
        }
    } else {
        [&[0x76, 0xa9, 20][..], &h, &[0x88, 0xac]].concat()
    };
    addr(net, &script).into_iter().collect()
}

/// What the thread needs from the chain
pub trait Chain: Lookup {
    fn stopping(&self) -> bool;
    /// how far the txindex is
    fn indexed(&self) -> u32;
    fn block(&self, h: u32) -> Option<Vec<u8>>;
    fn id_at(&self, h: u32) -> Option<Hash256>;
    fn format(&self) -> &arcade_chain::Format;
    fn say(&self, s: &str);
    fn wait(&self, d: Duration);
    fn status(&self, done: u32, error: Option<String>);
}

/// Blocks per write transaction, and at most this long
const PIECE: u32 = 5_000;
const PIECE_TIME: Duration = Duration::from_secs(10);

/// One round: take a block back (reorg) or go on. Ok(true): it did something.
pub fn step(s: &Store, net: &'static Net, c: &dyn Chain) -> Result<bool, String> {
    let known = { let r = s.env.read_txn().map_err(crate::store::e)?; s.rules_ok(&r)? };
    if !known {
        let mut w = s.env.write_txn().map_err(crate::store::e)?;
        let from = s.follow_rules(&mut w)?;
        w.commit().map_err(crate::store::e)?;
        if let Some(h) = from {
            c.say(&format!("moonbrix: new rules, reads again from block {}", h + 1));
        }
    }
    let r = s.env.read_txn().map_err(crate::store::e)?;
    let (done, id) = s.done(&r)?;
    drop(r);
    if done > 0 && id.is_some() && c.id_at(done).map(|x| x.0) != id {
        let mut w = s.env.write_txn().map_err(crate::store::e)?;
        s.take_back(&mut w, done)?;
        w.commit().map_err(crate::store::e)?;
        c.say(&format!("block {done} is not on the best chain: taken back"));
        return Ok(true);
    }
    // the height every round, as Omni does (also when it is at the tip from the start: the monitor shows it)
    c.status(done, None);
    let target = c.indexed();
    if done >= target {
        return Ok(false);
    }
    let t0 = Instant::now();
    let mut w = s.env.write_txn().map_err(crate::store::e)?;
    let mut h = done + 1;
    while h <= target && h <= done + PIECE && t0.elapsed() < PIECE_TIME && !c.stopping() {
        let raw = c.block(h).ok_or_else(|| format!("block {h} is not on disk"))?;
        let Some(bid) = c.id_at(h) else { break };
        if raw_maybe(&raw) {
            let b = Block::parse_with(&raw, c.format()).map_err(|e| format!("block {h} does not parse: {e}"))?;
            if b.id != bid {
                break;
            }
            connect(s, &mut w, net, c, h, b.header.time, &b.txs)?;
        } else if s.t.prefix_iter(&w, &crate::dex::ending(h)).map_err(crate::store::e)?.next().is_some() {
            // a block without commands, but the last one of a DEX acceptance
            crate::dex::expire(&mut St::new(s, &mut w, h), h)?;
        }
        s.set_done(&mut w, h, bid.0)?;
        h += 1;
    }
    if h == done + 1 {
        return Ok(false);
    }
    w.commit().map_err(crate::store::e)?;
    c.status(h - 1, None);
    Ok(true)
}

/// The thread
pub fn run(s: &Store, net: &'static Net, c: &dyn Chain) {
    c.say("moonbrix: starts");
    while !c.stopping() {
        match step(s, net, c) {
            Ok(true) => {}
            Ok(false) => c.wait(Duration::from_secs(2)),
            Err(e) => {
                c.say(&format!("moonbrix: {e}; again in a minute"));
                c.status(0, Some(e));
                c.wait(Duration::from_secs(60));
            }
        }
    }
    c.say("moonbrix: stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_filter() {
        assert!(raw_maybe(&[1, 2, 0x6a, 0x05, b'M', b'B', 3, 4, 5]));
        assert!(raw_maybe(&[0x6a, 0x4c, 200, b'M', b'B']));
        assert!(raw_maybe(&[0x00, 0x63, 0x02, b'M', b'B']));
        assert!(!raw_maybe(b"xxMBxx"));
        assert!(!raw_maybe(&[0x6a, 0x01, b'M', b'B']));
    }

    /// Transactions by id, as the pool and the chain give them
    struct Known(Vec<Tx>);
    impl Lookup for Known {
        fn find(&self, txid: &Hash256) -> Result<Option<(u32, Tx)>, String> {
            Ok(self.0.iter().find(|t| t.txid == *txid).map(|t| (1, t.clone())))
        }
    }

    fn tx(id: u8, spends: u8, scripts: Vec<Vec<u8>>) -> Tx {
        use arcade_chain::{OutPoint, TxIn, TxOut};
        Tx {
            version: 1, time: None, lock_time: 0, txid: Hash256([id; 32]), raw: vec![], hogex: false,
            inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([spends; 32]), vout: 0 }, script_sig: vec![], sequence: 0, witness: vec![] }],
            outputs: scripts.into_iter().map(|s| TxOut { value: 1, script_pubkey: s }).collect(),
        }
    }

    #[test]
    fn waiting_messages_look_like_the_ones_of_a_block() {
        let net = crate::net_of("kot").unwrap();
        let pay = [&[0x76, 0xa9, 20][..], &[5; 20], &[0x88, 0xac]].concat();
        let from = addr(net, &pay).unwrap();
        let cmd = |c: Cmd| extract::op_returns(&c.encode(), 15_000, 6).unwrap();
        let msg = |tld: &str, ip: [u8; 4], cipher: Vec<u8>| cmd(Cmd::Message { tld: tld.into(), ip, cipher });
        let ip = [10, 0, 0, 1];
        let txs = vec![
            tx(1, 90, msg("Moon", ip, vec![8; 60])),
            tx(2, 90, msg("moon", [10, 0, 0, 2], vec![8; 60])), // another IP
            tx(3, 90, msg("moon", ip, vec![])),                   // empty
            tx(4, 91, msg("moon", ip, vec![9; 60])),              // its coin is not known here
            tx(5, 90, cmd(Cmd::ListClear { tld: "moon".into() })),  // another command
            tx(6, 90, vec![pay.clone()]),
        ];
        let look = Known(vec![tx(90, 0, vec![pay.clone()])]);
        let to = [("moon".to_string(), ip)];
        let got = waiting(net, &look, &txs, &to, &|_, _| true);
        assert_eq!(got.len(), 1, "{got:?}");
        assert_eq!(got[0], json!({"tld": "moon", "ip": "10.0.0.1", "from": from, "txid": "01".repeat(32), "h": null, "cipher": "08".repeat(60)}));
        assert!(waiting(net, &look, &txs, &to, &|_, _| false).is_empty(), "an IP nobody has");
        assert!(waiting(net, &look, &txs, &[], &|_, _| true).is_empty());
    }
}
