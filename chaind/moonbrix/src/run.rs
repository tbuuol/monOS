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

/// One block: its commands in block order, the shown keys of IP owners; writes go through St (undo of this height).
/// Returns how many commands it saw.
pub fn connect(s: &Store, w: &mut RwTxn, net: &'static Net, look: &dyn Lookup, h: u32, time: u32, txs: &[Tx]) -> Result<usize, String> {
    let mut st = St::new(s, w, h);
    let active = rules::active(&st)?;
    let mut n = 0usize;
    let mut ev = 0u32;
    for tx in txs {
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
        let mut event = |st: &mut St, op: Option<u64>, sender: &str, why: Result<(), String>| -> Result<(), String> {
            let v = json!({"txid": crate::cmd::id_hex(&txid), "op": op, "sender": sender, "ok": why.is_ok(), "why": why.err()});
            st.jput(&key(b'E', &[&h.to_be_bytes(), &ev.to_be_bytes()]), &v)?;
            ev += 1;
            Ok(())
        };
        let (via, payload) = match found {
            Ok(x) => x,
            Err(why) => {
                if active {
                    event(&mut st, None, "", Err(why.to_string()))?;
                }
                continue;
            }
        };
        let cmd = Cmd::parse(&payload, net.mono_ref);
        // before the activation only an activation counts, and nothing else is written
        if !active && !matches!(cmd, Ok(Cmd::Activate { .. })) {
            continue;
        }
        let sender = match via {
            Via::OpReturn => spent_addr(net, look, &tx.inputs[0])?,
            Via::Taproot(i) => match look.find(&tx.inputs[i].prevout.txid)? {
                Some((_, commit)) => match commit.inputs.first() {
                    Some(ci) => spent_addr(net, look, ci)?,
                    None => None,
                },
                None => None,
            },
        };
        let op = cmd.as_ref().ok().map(Cmd::op);
        let Some(sender) = sender else {
            event(&mut st, op, "", Err("the sender has no address".into()))?;
            continue;
        };
        let cmd = match cmd {
            Ok(c) => c,
            Err(why) => {
                event(&mut st, None, &sender, Err(why.to_string()))?;
                continue;
            }
        };
        let outs: Vec<(Option<String>, u64)> = tx.outputs.iter().map(|o| (addr(net, &o.script_pubkey), o.value)).collect();
        let mono = || mono_ok(look);
        let ctx = Ctx { net, h, time, txid, sender: sender.clone(), outs, mono_ok: &mono };
        if cmd.needs_target() && ctx.target().is_none() {
            event(&mut st, op, &sender, Err("no target".into()))?;
            continue;
        }
        let r = rules::apply(&mut st, &ctx, &cmd)?;
        event(&mut st, op, &sender, r)?;
    }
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
    let r = s.env.read_txn().map_err(crate::store::e)?;
    let (mut done, id) = s.done(&r)?;
    drop(r);
    // nothing before the floor: no activation can stand there
    if done + 1 < net.floor {
        done = net.floor - 1;
    }
    if done > 0 && id.is_some() && c.id_at(done).map(|x| x.0) != id {
        let mut w = s.env.write_txn().map_err(crate::store::e)?;
        s.take_back(&mut w, done)?;
        w.commit().map_err(crate::store::e)?;
        c.say(&format!("block {done} is not on the best chain: taken back"));
        return Ok(true);
    }
    let target = c.indexed();
    if done >= target {
        return Ok(false);
    }
    let t0 = Instant::now();
    let mut w = s.env.write_txn().map_err(crate::store::e)?;
    let (mut h, mut n) = (done + 1, 0usize);
    while h <= target && h <= done + PIECE && t0.elapsed() < PIECE_TIME && !c.stopping() {
        let raw = c.block(h).ok_or_else(|| format!("block {h} is not on disk"))?;
        let Some(bid) = c.id_at(h) else { break };
        if raw_maybe(&raw) {
            let b = Block::parse_with(&raw, c.format()).map_err(|e| format!("block {h} does not parse: {e}"))?;
            if b.id != bid {
                break;
            }
            n += connect(s, &mut w, net, c, h, b.header.time, &b.txs)?;
        }
        s.set_done(&mut w, h, bid.0)?;
        h += 1;
    }
    if h == done + 1 {
        return Ok(false);
    }
    w.commit().map_err(crate::store::e)?;
    if n > 0 || h - 1 == target {
        c.status(h - 1, None);
    }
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
}
