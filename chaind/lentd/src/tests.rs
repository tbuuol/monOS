//! A small Pepecoin regtest chain, shared by made-up arcades: honest, slow, failing and lying ones.

use crate::chain::Chain;
use crate::fetch::Lender;
use crate::http::call;
use crate::mesh::{Arcades, Call, Sharer};
use crate::store::{Store, KEEP};
use arcade_chain::hash::{merkle_root, sha256d};
use arcade_chain::params::{ChainParams, PEPECOIN_REGTEST};
use arcade_chain::pow::{meets_target, pow_hash, PowAlgo};
use arcade_chain::{Block, Hash256, Header, Tx};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const P: &ChainParams = &PEPECOIN_REGTEST;

fn p2pkh(b: u8) -> Vec<u8> {
    let mut s = vec![0x76, 0xa9, 20];
    s.extend([b; 20]);
    s.extend([0x88, 0xac]);
    s
}

fn tx(inputs: &[(Hash256, u32)], coinbase: Option<u32>, outputs: &[(u64, Vec<u8>)]) -> Tx {
    let mut v = 1i32.to_le_bytes().to_vec();
    v.push(inputs.len() as u8 + coinbase.is_some() as u8);
    if let Some(n) = coinbase {
        v.extend([0u8; 32]);
        v.extend(u32::MAX.to_le_bytes());
        v.push(5);
        v.push(4);
        v.extend(n.to_le_bytes());
        v.extend(u32::MAX.to_le_bytes());
    }
    for (id, n) in inputs {
        v.extend(id.0);
        v.extend(n.to_le_bytes());
        v.push(0);
        v.extend(u32::MAX.to_le_bytes());
    }
    v.push(outputs.len() as u8);
    for (val, s) in outputs {
        v.extend(val.to_le_bytes());
        v.push(s.len() as u8);
        v.extend(s);
    }
    v.extend(0u32.to_le_bytes());
    Tx::parse(&v).unwrap()
}

fn mine(prev: Hash256, txs: &[Tx], time: u32) -> Vec<u8> {
    let root = merkle_root(&txs.iter().map(|t| t.txid).collect::<Vec<_>>());
    let mut h = Header { version: 1, prev, merkle_root: root, time, bits: 0x207fffff, nonce: 0 };
    while !meets_target(&pow_hash(PowAlgo::Scrypt, &h.encode()), h.bits) {
        h.nonce += 1;
    }
    let mut raw = h.encode().to_vec();
    raw.push(txs.len() as u8);
    txs.iter().for_each(|t| raw.extend(&t.raw));
    raw
}

/// Blocks 1..=n on `below` (heights start at `from`): each coinbase pays owner h%7, and every second block spends the
/// coinbase before it to two owners, sometimes spent again in the same block
fn grow(below: Hash256, from: u32, n: u32, salt: u32) -> Vec<(Hash256, Vec<u8>)> {
    let mut v: Vec<(Hash256, Vec<u8>)> = Vec::new();
    let mut last: Option<Tx> = None;
    let mut prev = below;
    for h in from..from + n {
        let cb = tx(&[], Some(h ^ salt), &[(1000 + h as u64, p2pkh((h % 7) as u8)), (0, vec![0x6a, 1, 1])]);
        let mut txs = vec![cb.clone()];
        if let Some(l) = last.take() {
            let a = tx(&[(l.txid, 0)], None, &[(600, p2pkh(20 + (h % 3) as u8)), (300, vec![0x51, 0x52])]);
            if h % 4 == 0 {
                txs.push(a.clone());
                txs.push(tx(&[(a.txid, 0)], None, &[(500, p2pkh(9))]));
            } else {
                txs.push(a);
            }
        } else {
            last = Some(cb);
        }
        let raw = mine(prev, &txs, 1_700_000_000 + h);
        prev = Block::parse_with(&raw, &P.format).unwrap().id;
        v.push((prev, raw));
    }
    v
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Honest,
    /// takes so long for a block question
    Slow(u64),
    /// every other question fails
    Shaky,
    /// says it is busy to two of three questions
    Busy,
    /// names its own ids
    OtherIds,
    /// serves blocks with a changed byte
    BadBlocks,
    /// refuses more than this many blocks at once
    Small(usize),
}

struct World {
    chain: Mutex<Vec<(Hash256, Vec<u8>)>>,
    who: Mutex<Vec<(String, Kind)>>,
    asked: AtomicUsize,
    blocks_from: Mutex<HashMap<String, usize>>,
}

impl World {
    fn new(chain: Vec<(Hash256, Vec<u8>)>, who: &[(&str, Kind)]) -> Arc<World> {
        Arc::new(World { chain: Mutex::new(chain), who: Mutex::new(who.iter().map(|(n, k)| (n.to_string(), *k)).collect()), asked: 0.into(), blocks_from: Default::default() })
    }
}

impl Arcades for World {
    fn sharers(&self, net: &str) -> Vec<Sharer> {
        assert_eq!(net, "main");
        let h = self.chain.lock().unwrap().len() as u32;
        self.who.lock().unwrap().iter().map(|(p, _)| Sharer { peer: p.clone(), height: h, rtt_ms: 1.0 }).collect()
    }
    fn ask(&self, peer: &str, _: &str, calls: &[Call]) -> Result<Vec<Value>, String> {
        assert!(calls.len() <= 500);
        let n = self.asked.fetch_add(1, Ordering::SeqCst);
        let kind = self.who.lock().unwrap().iter().find(|w| w.0 == peer).map(|w| w.1).ok_or("gone")?;
        let blocks = calls[0].0 == "getblock";
        match kind {
            Kind::Slow(ms) if blocks => std::thread::sleep(Duration::from_millis(ms)),
            Kind::Busy if n % 3 != 0 => return Err("busy".into()),
            Kind::Shaky if n % 2 == 0 => return Err("no answer".into()),
            Kind::Small(k) if blocks && calls.len() > k => return Err("answer too large (over 32 MB): ask for fewer calls at a time".into()),
            _ => {}
        }
        let c = self.chain.lock().unwrap();
        Ok(calls
            .iter()
            .map(|(m, p)| match *m {
                "getblockhash" => {
                    let h = p[0].as_u64().unwrap() as usize;
                    match h {
                        0 => json!({"r": P.genesis}),
                        h if h > c.len() => json!({"e": [-8, "Block height out of range"]}),
                        h if kind == Kind::OtherIds => json!({"r": sha256d(&h.to_le_bytes()).to_hex()}),
                        h => json!({"r": c[h - 1].0.to_hex()}),
                    }
                }
                "getblock" => {
                    assert_eq!(p[1], 0);
                    *self.blocks_from.lock().unwrap().entry(peer.into()).or_default() += 1;
                    match c.iter().find(|b| b.0.to_hex() == p[0].as_str().unwrap()) {
                        Some(b) => {
                            let mut raw = b.1.clone();
                            if kind == Kind::BadBlocks {
                                let at = raw.len() - 6;
                                raw[at] ^= 1;
                            }
                            json!({"r": hex::encode(raw)})
                        }
                        None => json!({"e": [-5, "Block not found"]}),
                    }
                }
                _ => panic!("{m}"),
            })
            .collect())
    }
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(n: &str) -> Tmp {
        let d = std::env::temp_dir().join(format!("lentd-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        Tmp(d)
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn chain_of(w: &Arc<World>, d: &Tmp) -> Arc<Chain> {
    Chain::new("PEP", Lender::quick("main", P, w.clone()), Store::open(&d.0, P).unwrap())
}

/// Until there is nothing to do or it says why not
fn go(c: &Arc<Chain>) -> Result<(), String> {
    let mut next = Default::default();
    while c.step(&mut next)? {}
    Ok(())
}

/// Every row of the tables that make up the coins and the transactions' places
fn rows(s: &Store) -> Vec<(String, Vec<(Vec<u8>, Vec<u8>)>)> {
    let r = s.idx.env.read_txn().unwrap();
    ["out", "addr", "note"].iter().map(|t| (t.to_string(), s.idx.env.open_table(t).unwrap().iter(&r).unwrap().map(|x| x.map(|(k, v)| (k.to_vec(), v.to_vec())).unwrap()).collect())).collect()
}

/// The same chain written block by block, without packs or memory buffer
fn plain(blocks: &[(Hash256, Vec<u8>)], d: &Tmp) -> Store {
    let s = Store::open(&d.0, P).unwrap();
    for (_, raw) in blocks {
        s.write(&[(Block::parse_with(raw, &P.format).unwrap(), raw.len())], false).unwrap();
    }
    s
}

#[test]
fn a_chain_comes_in_packs_from_good_and_bad_arcades_and_is_the_same_as_written_block_by_block() {
    let blocks = grow(P.genesis_hash(), 1, 2650, 0);
    let w = World::new(blocks.clone(), &[("h1", Kind::Honest), ("small", Kind::Small(7)), ("slow", Kind::Slow(400)), ("shaky", Kind::Shaky), ("other", Kind::OtherIds), ("bad", Kind::BadBlocks), ("h2", Kind::Honest)]);
    let (d, d2) = (Tmp::new("packs"), Tmp::new("plain"));
    let c = chain_of(&w, &d);
    go(&c).unwrap();
    assert_eq!(c.store.note().unwrap().id, blocks[2649].0);
    let p = plain(&blocks, &d2);
    assert!(rows(&c.store) == rows(&p), "packs and single blocks must leave the same coins");
    assert_eq!(c.store.idx.utxo_count(), p.idx.utxo_count());
    assert_eq!(c.store.idx.env.tables().iter().filter(|t| *t == "amounts").count(), 0, "no amounts on a borrowed chain");
    // the note's rows: only the last KEEP blocks
    assert_eq!(rows(&p)[2].1.len(), KEEP as usize);
    // who named other ids or sent a wrong block is not asked any more
    let left: Vec<String> = c.lender.sharers().into_iter().map(|s| s.peer).collect();
    assert!(!left.contains(&"other".into()) && !left.contains(&"bad".into()), "{left:?}");
    assert!(left.contains(&"h1".into()) && left.contains(&"small".into()));
    // ("other" may be asked for blocks of the first pack while its ids are still on the way: every block is checked
    // against the id most arcades name)
    assert!(w.blocks_from.lock().unwrap()["h1"] > 0);
    let s = c.status();
    assert_eq!((s["height"].clone(), s["top"].clone(), s["pct"].clone(), s["state"].clone()), (json!(2650), json!(2650), json!(100.0), json!("done")));
    assert!(s["agree"].as_u64().unwrap() >= 3);

    // started again: stands where it was
    drop(c);
    let c = chain_of(&w, &d);
    assert_eq!(c.store.note().unwrap().height, 2650);
    // coins and transactions through the door
    let (kind, addr) = chaind_core::addr::address_of(P, &p2pkh(9)).unwrap();
    assert!(!kind.is_empty());
    assert_eq!(call(&c, "getaddresscoins", &[json!(addr)]).unwrap_err().0, -28, "before it knows the tip it answers nothing");
    go(&c).unwrap();
    let v = call(&c, "getaddresscoins", &[json!(addr)]).unwrap();
    let list = v["coins"].as_array().unwrap();
    assert!(!list.is_empty());
    assert_eq!(call(&c, "getaddressbalance", &[json!(addr)]).unwrap(), json!({"height": v["height"], "sats": list.iter().map(|x| x["sats"].as_u64().unwrap()).sum::<u64>(), "coins": list.len()}));
    assert_eq!(call(&c, "getaddressbalance", &[json!("x")]).unwrap_err().0, -5);
    assert_eq!(v["coins"].as_array().unwrap().len(), 2650 / 4);
    assert!(v["coins"].as_array().unwrap().iter().all(|x| x["sats"] == 500));
    let one = &v["coins"][3];
    let out = call(&c, "gettxout", &[one["txid"].clone(), one["vout"].clone()]).unwrap();
    assert_eq!((out["sats"].clone(), out["confirmations"].clone()), (json!(500), one["confirmations"].clone()));
    let t = call(&c, "getrawtransaction", &[one["txid"].clone()]).unwrap();
    assert_eq!(t["height"], one["height"]);
    assert_eq!(Tx::parse(&hex::decode(t["hex"].as_str().unwrap()).unwrap()).unwrap().txid.to_hex(), one["txid"].as_str().unwrap());
    assert_eq!(call(&c, "getrawtransaction", &[json!("ab".repeat(32))]).unwrap_err().0, -5);
    assert_eq!(call(&c, "getblockhash", &[json!(2650)]).unwrap(), json!(blocks[2649].0.to_hex()));
    assert_eq!(call(&c, "getblockhash", &[json!(2650 - KEEP + 1)]).unwrap(), json!(blocks[(2650 - KEEP) as usize].0.to_hex()));
    assert_eq!((call(&c, "getblockhash", &[json!(5)]).unwrap_err().0, call(&c, "getblockhash", &[json!(2651)]).unwrap_err().0), (-8, -8));
    assert_eq!(call(&c, "sendrawtransaction", &[json!("00")]).unwrap_err().0, -32601);
}

#[test]
fn a_reorg_at_the_tip_is_taken_back_and_new_blocks_come_one_by_one() {
    let blocks = grow(P.genesis_hash(), 1, 40, 0);
    let w = World::new(blocks[..30].to_vec(), &[("a", Kind::Honest), ("b", Kind::Honest), ("c", Kind::Honest)]);
    let (d, d2) = (Tmp::new("reorg"), Tmp::new("reorg-plain"));
    let c = chain_of(&w, &d);
    go(&c).unwrap();
    for n in 31..=40 {
        *w.chain.lock().unwrap() = blocks[..n].to_vec();
        go(&c).unwrap();
        assert_eq!(c.store.note().unwrap().height, n as u32);
    }
    // another branch from block 35 on, one longer
    let mut other = blocks[..35].to_vec();
    other.extend(grow(blocks[34].0, 36, 6, 0x5555_0000));
    *w.chain.lock().unwrap() = other.clone();
    go(&c).unwrap();
    assert_eq!(c.store.note().unwrap().id, other[40].0);
    assert!(rows(&c.store) == rows(&plain(&other, &d2)));
    // a transaction of the branch left behind is not in the chain, one of the new branch is
    let id = |raw: &[u8]| json!(Block::parse_with(raw, &P.format).unwrap().txs[0].txid.to_hex());
    assert_eq!(call(&c, "getrawtransaction", &[id(&blocks[37].1)]).unwrap_err().0, -5);
    assert_eq!(call(&c, "getrawtransaction", &[id(&other[37].1)]).unwrap()["height"], 38);
}

#[test]
fn fewer_than_three_that_agree_write_nothing() {
    let blocks = grow(P.genesis_hash(), 1, 20, 0);
    let w = World::new(blocks, &[("a", Kind::Honest), ("b", Kind::Honest)]);
    let d = Tmp::new("few");
    let c = chain_of(&w, &d);
    go(&c).unwrap();
    assert_eq!((c.store.note().unwrap().height, c.status()["state"].clone()), (0, json!("waiting")));
    // a third one that contradicts does not help
    w.who.lock().unwrap().push(("x".into(), Kind::OtherIds));
    go(&c).unwrap();
    assert_eq!(c.status()["state"], "waiting");
    assert!(c.status()["why"].as_str().unwrap().contains("do not agree on block 1"));
    assert_eq!(c.store.note().unwrap().height, 0);
    // three that agree against one: on it goes
    w.who.lock().unwrap().push(("c".into(), Kind::Honest));
    go(&c).unwrap();
    assert_eq!(c.store.note().unwrap().height, 20);
}

/// With only three sharers each one counts: a busy one is waited for, not put aside
#[test]
fn a_busy_arcade_is_asked_again_and_not_put_aside() {
    let blocks = grow(P.genesis_hash(), 1, 1200, 0);
    let w = World::new(blocks, &[("a", Kind::Honest), ("b", Kind::Honest), ("c", Kind::Busy)]);
    let d = Tmp::new("busy");
    let c = chain_of(&w, &d);
    go(&c).unwrap();
    assert_eq!((c.store.note().unwrap().height, c.lender.sharers().len()), (1200, 3));
}

#[test]
fn a_pack_that_fails_leaves_nothing_behind() {
    let blocks = grow(P.genesis_hash(), 1, 30, 0);
    let made = |v: &[(Hash256, Vec<u8>)]| v.iter().map(|(_, r)| (Block::parse_with(r, &P.format).unwrap(), r.len())).collect::<Vec<_>>();
    let d = Tmp::new("fail");
    let s = Store::open(&d.0, P).unwrap();
    s.write(&made(&blocks[..10]), false).unwrap();
    let before = rows(&s);
    // its last block spends a coin that is not there
    let mut bad = blocks[10..20].to_vec();
    let raw = mine(bad[9].0, &[tx(&[], Some(99), &[(5, p2pkh(1))]), tx(&[(Hash256([7; 32]), 0)], None, &[(1, p2pkh(2))])], 1_700_000_999);
    bad.push((Hash256([0; 32]), raw));
    for settled in [true, false] {
        assert!(s.write(&made(&bad), settled).unwrap_err().contains("not in the set"));
        assert!(rows(&s) == before);
        assert_eq!(s.note().unwrap().height, 10);
    }
    // nor does one that does not stand on our last block
    assert!(s.write(&made(&blocks[11..15]), true).is_err());
    s.write(&made(&blocks[10..]), true).unwrap();
    assert_eq!(s.note().unwrap().height, 30);
}

#[test]
fn only_a_chain_the_operator_switched_on_is_borrowed() {
    let d = Tmp::new("switch");
    std::fs::create_dir_all(&d.0).unwrap();
    let f = d.0.join("borrow.json");
    assert!(!crate::switched_on(&f, "main"), "no file: nothing is borrowed");
    std::fs::write(&f, r#"{"main":true,"doge":false}"#).unwrap();
    assert!(crate::switched_on(&f, "main") && !crate::switched_on(&f, "doge") && !crate::switched_on(&f, "dgb"));
}

/// Real blocks of all six algorithms from the start to today, with SegWit and several transactions among them: every one
/// passes, none passes with a changed byte or as another block
#[test]
fn real_digibyte_blocks_of_every_algorithm_and_age_pass() {
    use arcade_chain::params::DIGIBYTE_MAIN as D;
    let (mut seen, mut addrs, mut segwit) = (std::collections::BTreeSet::new(), 0, 0);
    for l in include_str!("../testdata/dgb-blocks.txt").lines().filter(|l| !l.starts_with('#')) {
        let v: Vec<&str> = l.split(' ').collect();
        let (id, raw) = (Hash256::from_hex(v[2]).unwrap(), hex::decode(v[3]).unwrap());
        let b = crate::check::block(&D, &raw, &id).unwrap_or_else(|e| panic!("{} {}: {e}", v[0], v[1]));
        seen.insert(format!("{:?}", D.pow.algo(b.header.version, v[0].parse().unwrap()).unwrap().unwrap()));
        assert!(crate::check::block(&D, &raw, &b.header.prev).is_err());
        for at in [70, 85, raw.len() - 10] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            assert!(crate::check::block(&D, &bad, &id).is_err(), "{} byte {at}", v[0]);
        }
        for o in b.txs.iter().flat_map(|t| &t.outputs) {
            if let Some((_, a)) = chaind_core::addr::address_of(&D, &o.script_pubkey) {
                assert_eq!(chaind_core::addr::script_of(&D, &a).as_ref(), Some(&o.script_pubkey), "{a}");
                addrs += 1;
                segwit += a.starts_with("dgb1") as u32;
            }
        }
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), ["Groestl", "Odocrypt", "Qubit", "Scrypt", "Sha256d", "Skein"]);
    assert!(addrs > 30 && segwit >= 2, "{addrs} addresses, {segwit} SegWit");
}

/// Real Dogecoin blocks, mined alone and merge-mined (AuxPoW)
#[test]
fn real_dogecoin_blocks_pass() {
    use arcade_chain::params::DOGECOIN_MAIN as D;
    let (mut merged, mut alone) = (0, 0);
    for l in include_str!("../testdata/doge-blocks.txt").lines().filter(|l| !l.starts_with('#')) {
        let v: Vec<&str> = l.split(' ').collect();
        let (id, raw) = (Hash256::from_hex(v[1]).unwrap(), hex::decode(v[2]).unwrap());
        let b = crate::check::block(&D, &raw, &id).unwrap_or_else(|e| panic!("{}: {e}", v[0]));
        if b.auxpow.is_some() {
            merged += 1;
        } else {
            alone += 1;
        }
        // in the header, in the proof of work of the other chain, in the transactions
        for at in [70, 90, raw.len() - 10] {
            let mut bad = raw.clone();
            bad[at] ^= 1;
            assert!(crate::check::block(&D, &bad, &id).is_err(), "{} byte {at}", v[0]);
        }
    }
    assert!(merged >= 5 && alone >= 2, "{merged} merge-mined, {alone} alone");
}

/// A big sample of real blocks from a file (LENTD_BLOCKS: lines "height id hex", LENTD_BLOCKS_NET), run by hand before a
/// chain is read in
#[test]
#[ignore]
fn a_sample_of_real_blocks_passes() {
    let (_, _, p) = crate::known(&std::env::var("LENTD_BLOCKS_NET").unwrap()).unwrap();
    let (mut n, mut txs, mut bad) = (0, 0, Vec::new());
    for l in std::fs::read_to_string(std::env::var("LENTD_BLOCKS").unwrap()).unwrap().lines() {
        let v: Vec<&str> = l.split(' ').collect();
        match crate::check::block(p, &hex::decode(v[2]).unwrap(), &Hash256::from_hex(v[1]).unwrap()) {
            Ok(b) => (n, txs) = (n + 1, txs + b.txs.len()),
            Err(e) => bad.push(format!("{}: {e}", v[0])),
        }
    }
    println!("{n} blocks with {txs} transactions pass, {} do not: {:?}", bad.len(), &bad[..bad.len().min(20)]);
    assert!(bad.is_empty() && n > 0);
}

/// What the arcades we are linked to send today, against everything that is asked of a block that comes (it asks each of them
/// three times a chain, slowly: they answer 10 questions a minute, the services' own are among them):
/// REAL_MESH=/run/meshd/ext.sock REAL_NETS=dgb,doge,main, run by hand before the checks become stricter
#[test]
#[ignore]
fn what_the_linked_arcades_send_is_whole() {
    let m = crate::mesh::Mesh::new(&std::env::var("REAL_MESH").unwrap());
    let run = m.clone();
    std::thread::spawn(move || run.run());
    // (their offers come at once, how far away they are every 15 s)
    std::thread::sleep(Duration::from_secs(20));
    let ask = |peer: &str, net: &str, calls: &[Call]| {
        std::thread::sleep(Duration::from_secs(8));
        m.ask(peer, net, calls)
    };
    let mut bad = 0;
    for net in std::env::var("REAL_NETS").unwrap().split(',') {
        let (_, name, p) = crate::known(net).unwrap();
        let all = m.sharers(net);
        println!("{name}: {} arcades share it", all.len());
        for s in all {
            let calls: Vec<Call> = (s.height - 25..s.height - 5).map(|h| ("getblockhash", json!([h]))).collect();
            let ids: Vec<String> = match ask(&s.peer, net, &calls) {
                Ok(v) => v.iter().filter_map(|a| a["r"].as_str().map(String::from)).collect(),
                Err(e) => {
                    println!("  {}: {e}", &s.peer[..12]);
                    continue;
                }
            };
            let (mut n, mut witness, mut commits) = (0, 0, 0);
            for part in ids.chunks(10) {
                let calls: Vec<Call> = part.iter().map(|id| ("getblock", json!([id, 0]))).collect();
                let blocks = ask(&s.peer, net, &calls).unwrap_or_else(|e| {
                    println!("  {}: {e}", &s.peer[..12]);
                    Vec::new()
                });
                for (id, b) in part.iter().zip(blocks) {
                    let Some(raw) = b["r"].as_str().and_then(|x| hex::decode(x).ok()) else {
                        println!("  {} {id}: {b}", &s.peer[..12]);
                        continue;
                    };
                    match crate::check::block(p, &raw, &Hash256::from_hex(id).unwrap()) {
                        Ok(b) => {
                            n += 1;
                            witness += b.txs[1..].iter().any(Tx::has_witness) as u32;
                            commits += b.txs[0].outputs.iter().any(|o| o.script_pubkey.starts_with(&[0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed])) as u32;
                        }
                        Err(e) => {
                            bad += 1;
                            println!("  {} {id}: {e}", &s.peer[..12]);
                        }
                    }
                }
            }
            println!("  {} (block {}): {n} of {} pass, {commits} of them name their witnesses, {witness} carry some", &s.peer[..12], s.height, ids.len());
        }
    }
    assert_eq!(bad, 0);
}
