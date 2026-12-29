//! The checks on a node's real blocks and its real index, only read (ignored: they need the files of a node).
//!
//!   REAL_CHAIN=ltctest REAL_BLOCKS=<directory of headers.dat> REAL_RANGES=1-2000,2215000-2217000 REAL_STEP=1
//!   REAL_INDEX=<…/mweb.rocks>   (only the MWEB tests; `rules`: the directory of index.rocks and txindex.rocks)
//!   … cargo test -p chaind-ltc --test real_blocks -- --ignored --nocapture

use arcade_chain::params::{ChainParams, ALL_CHAINS, BITCOIN_TEST4};
use arcade_chain::{Block, Tx};
use chaind_core::consensus::{self, Spent};
use chaind_core::kv::Env;
use chaind_core::mempool::Coin;
use chaind_core::store::ChainStore;
use chaind_core::txindex::TxIndex;
use chaind_mweb::mmr::State;
use chaind_mweb::run::whole;
use chaind_mweb::store::Store;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::SeqCst};
use std::time::Instant;

#[allow(dead_code)]
#[path = "../src/owner.rs"]
mod owner;

/// as chaind: musl's own allocator is slow with several threads
#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn var(n: &str) -> Option<String> {
    std::env::var(n).ok().filter(|v| !v.is_empty())
}

fn chain() -> (&'static ChainParams, ChainStore) {
    let name = var("REAL_CHAIN").expect("REAL_CHAIN");
    let p = ALL_CHAINS.iter().copied().chain([&BITCOIN_TEST4]).find(|p| p.key == name).expect("a chain of ours");
    let s = ChainStore::open(Path::new(&var("REAL_BLOCKS").expect("REAL_BLOCKS"))).unwrap();
    assert_eq!(s.id_at(0), Some(p.genesis_hash()), "these are the blocks of another chain");
    (p, s)
}

/// (from, to, every how many)
fn heights(tip: u32) -> Vec<u32> {
    let step = var("REAL_STEP").map_or(1, |s| s.parse().unwrap());
    var("REAL_RANGES").expect("REAL_RANGES").split(',').flat_map(|r| {
        let (a, b) = r.split_once('-').unwrap();
        (a.parse::<u32>().unwrap()..=b.parse::<u32>().unwrap_or(tip).min(tip)).step_by(step)
    }).collect()
}

/// Every block passes what is checked when it comes
#[test]
#[ignore]
fn arrival() {
    let (p, s) = chain();
    let hs = heights(s.read_state().1);
    let t = Instant::now();
    let (at, bytes, bad) = (AtomicU32::new(0), AtomicU64::new(0), AtomicU32::new(0));
    std::thread::scope(|sc| {
        for _ in 0..var("REAL_THREADS").map_or(2, |x| x.parse().unwrap()) {
            sc.spawn(|| loop {
                let Some(h) = hs.get(at.fetch_add(1, SeqCst) as usize) else { return };
                let (id, raw) = (s.id_at(*h).unwrap(), s.block(*h).unwrap_or_default());
                bytes.fetch_add(raw.len() as u64, SeqCst);
                if let Err(e) = chaind_core::sync::check_raw(p, id, &raw) {
                    if bad.fetch_add(1, SeqCst) < 20 {
                        println!("{} {h} {}: {e}", p.key, id.to_hex());
                    }
                }
            });
        }
    });
    println!("{}: {} blocks, {} MB, {} refused, {:.1} s", p.key, hs.len(), bytes.into_inner() >> 20, bad.load(SeqCst), t.elapsed().as_secs_f32());
    assert_eq!(bad.into_inner(), 0);
}

fn index() -> Store {
    let env = Env::open_read_only(Path::new(&var("REAL_INDEX").expect("REAL_INDEX"))).unwrap();
    let t = |n| env.open_table(n).unwrap();
    Store { t: t("mw"), ids: t("mw_id"), spent: t("mw_spent"), meta: t("mw_meta"), env: env.clone() }
}

/// The index's rows give the state the headers name: at its own height and at every height of REAL_RANGES
#[test]
#[ignore]
fn state_from_the_index() {
    let (p, s) = chain();
    let i = index();
    let r = i.env.read_txn().unwrap();
    let done = i.done(&r).unwrap().0;
    for h in heights(done).into_iter().chain([done]) {
        let t = Instant::now();
        let st = State::read(&i, &r, h).unwrap();
        let ms = t.elapsed().as_millis();
        let b = Block::parse_with(&s.block(h).unwrap(), &p.format).unwrap();
        let m = whole(&b, h, p.block_rules.unwrap().mweb_from).unwrap().expect("a block with MWEB");
        println!("{} {h}: {} outputs, {} unspent, read in {ms} ms: {}", p.key, st.outputs.leaves(), st.unspent(), st.is_after(&m));
        assert!(st.is_after(&m), "{h}");
    }
}

/// Block after block from the state before the first one, each checked in full (what is checked when it comes, too).
/// Without REAL_INDEX from nothing (then the first height must be the chain's first MWEB block)
#[test]
#[ignore]
fn block_after_block() {
    let (p, s) = chain();
    let from = p.block_rules.unwrap().mweb_from;
    let hs = heights(s.read_state().1);
    let mut st = match var("REAL_INDEX") {
        Some(_) => {
            let i = index();
            let r = i.env.read_txn().unwrap();
            State::read(&i, &r, hs[0] - 1).unwrap()
        }
        None => {
            assert_eq!(Some(hs[0]), from);
            State::default()
        }
    };
    let (t0, mut worst, mut all, mut with, mut last) = (Instant::now(), (0u128, 0), 0u128, 0u32, Instant::now());
    let (tx, rx) = std::sync::mpsc::sync_channel::<(u32, arcade_chain::Hash256, Vec<u8>)>(64);
    let arrival = std::thread::spawn(move || {
        for (h, id, raw) in rx {
            chaind_core::sync::check_raw(p, id, &raw).unwrap_or_else(|e| panic!("{h}, when it comes: {e}"));
        }
    });
    for h in &hs {
        let raw = s.block(*h).unwrap();
        let b = Block::parse_with(&raw, &p.format).unwrap();
        tx.send((*h, s.id_at(*h).unwrap(), raw)).expect("a block refused when it comes");
        let t = Instant::now();
        let m = whole(&b, *h, from).unwrap_or_else(|e| panic!("{h}: {e}")).unwrap_or_else(|| panic!("{h}: no MWEB"));
        let n = st.next(&m).unwrap_or_else(|e| panic!("{h}: {e}"));
        st.take(n);
        let us = t.elapsed().as_micros();
        with += u32::from(!m.outputs.is_empty() || !m.inputs.is_empty() || !m.kernels.is_empty());
        all += us;
        worst = worst.max((us, *h));
        if last.elapsed().as_secs() >= 60 {
            println!("{} at {h}, {} outputs", p.key, st.outputs.leaves());
            last = Instant::now();
        }
    }
    drop(tx);
    arrival.join().unwrap();
    println!("{}: {} blocks ({with} with MWEB data) all right in {:.0} s; {} outputs, {} unspent; check {} us a block, at most {} us (block {})",
        p.key, hs.len(), t0.elapsed().as_secs_f32(), st.outputs.leaves(), st.unspent(), all / hs.len() as u128, worst.0, worst.1);
}

/// What the index kept to take the block back holds the coins it spent, in the order of its inputs: what the running check
/// is given. None: not one of the last 300 blocks.
fn from_the_undo(env: &Env, b: &Block, h: u32) -> Option<Vec<Vec<Coin>>> {
    let r = env.read_txn().unwrap();
    let u = env.open_table("undo").unwrap().get(&r, &h.to_be_bytes()).unwrap()?;
    let n = |at: usize| u32::from_be_bytes(u[at..at + 4].try_into().unwrap()) as usize;
    let (mut at, mut left) = (8, n(0));
    let coins = b.txs.iter().map(|t| {
        if t.is_coinbase() {
            return Vec::new();
        }
        t.inputs.iter().map(|i| {
            assert!(left > 0 && u[at..at + 32] == i.prevout.txid.0 && u[at + 32..at + 36] == i.prevout.vout.to_be_bytes(), "{h}: the undo record is of another block");
            let r = &u[at + 40..at + 40 + n(at + 36)];
            at += 40 + r.len();
            left -= 1;
            let owner: owner::Owner = r[..33].try_into().unwrap();
            Coin {
                value: u64::from_be_bytes(r[33..41].try_into().unwrap()),
                height: u32::from_be_bytes(r[41..45].try_into().unwrap()),
                coinbase: r[45] & 1 != 0,
                pegout: r[45] & 2 != 0,
                script: owner::script_of_owner(&owner).unwrap_or_else(|| r[46..].to_vec()),
            }
        }).collect()
    }).collect();
    assert_eq!(left, 0, "{h}");
    Some(coins)
}

/// The coins of any block, each transaction looked up
fn from_the_txindex(tx: &TxIndex, s: &ChainStore, p: &ChainParams, b: &Block, h: u32) -> Vec<Vec<Coin>> {
    let mut seen: std::collections::HashMap<arcade_chain::Hash256, (u32, Tx)> = b.txs.iter().map(|t| (t.txid, (h, t.clone()))).collect();
    b.txs.iter().map(|t| {
        if t.is_coinbase() {
            return Vec::new();
        }
        t.inputs.iter().map(|i| {
            let (height, from) = seen.entry(i.prevout.txid).or_insert_with(|| {
                let (at, _, t) = tx.find(&i.prevout.txid, &|h, o| s.block_from(h, o), &p.format).unwrap().unwrap_or_else(|| panic!("{h}: {} is nowhere", i.prevout.txid.to_hex()));
                (at, t)
            });
            let o = &from.outputs[i.prevout.vout as usize];
            Coin { value: o.value, height: *height, coinbase: from.is_coinbase(), pegout: from.hogex && i.prevout.vout > 0, script: o.script_pubkey.clone() }
        }).collect()
    }).collect()
}

/// Every rule of a block (amounts, signatures, sizes, what the coinbase takes), as `rules=check` runs them on new blocks;
/// and the same blocks with one coin made smaller or another's: each of those has to be refused
#[test]
#[ignore]
fn rules() {
    let (p, s) = chain();
    let dir = std::path::PathBuf::from(var("REAL_INDEX").expect("REAL_INDEX"));
    let coins = Env::open_read_only(&dir.join("index.rocks")).unwrap();
    let tx = {
        let env = Env::open_read_only(&dir.join("txindex.rocks")).unwrap();
        let mut w = env.write_txn().unwrap();
        TxIndex::open_in(&env, &mut w, "meta").unwrap()
    };
    let hs = heights(tx.done().0);
    let mtp = |h: u32| {
        let mut t: Vec<u32> = (0..11u32.min(h + 1)).map(|i| s.header(h - i).map(|x| x.1.time)).collect::<Option<_>>()?;
        t.sort_unstable();
        t.get(t.len() / 2).copied()
    };
    let t0 = Instant::now();
    let (at, bad, undo, spends, us, worst) = (AtomicU32::new(0), AtomicU32::new(0), AtomicU32::new(0), AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0));
    let (forged, missed) = (AtomicU32::new(0), AtomicU32::new(0));
    std::thread::scope(|sc| {
        for _ in 0..var("REAL_THREADS").map_or(2, |x| x.parse().unwrap()) {
            sc.spawn(|| loop {
                let Some(&h) = hs.get(at.fetch_add(1, SeqCst) as usize) else { return };
                let Ok(b) = Block::parse_with(&s.block(h).unwrap(), &p.format) else { panic!("{h} does not parse") };
                let c = match from_the_undo(&coins, &b, h) {
                    Some(c) => {
                        undo.fetch_add(1, SeqCst);
                        c
                    }
                    None => from_the_txindex(&tx, &s, p, &b, h),
                };
                let check = |c: &[Vec<Coin>]| {
                    let spent: Vec<Vec<Spent>> = c.iter().map(|v| v.iter().map(|c| Spent { value: c.value, script: &c.script, height: c.height, coinbase: c.coinbase, pegout: c.pegout }).collect()).collect();
                    consensus::check_all(p, &b, h, &spent, &mtp, 1)
                };
                let t = Instant::now();
                let r = check(&c);
                let took = t.elapsed().as_micros() as u64;
                us.fetch_add(took, SeqCst);
                worst.fetch_max(took, SeqCst);
                spends.fetch_add(c.iter().map(|v| v.len() as u64).sum(), SeqCst);
                if let Err(e) = r {
                    if bad.fetch_add(1, SeqCst) < 20 {
                        println!("{} {h}: tx {}: {}", p.key, e.tx.to_hex(), e.why);
                    }
                }
                // (which one: any, but the same each time)
                let n = c.iter().map(Vec::len).sum::<usize>();
                if n > 0 {
                    let k = h as usize * 7919 % n;
                    let mut smaller = c.clone();
                    let coin = smaller.iter_mut().flatten().nth(k).unwrap();
                    coin.value /= 2;
                    // (a coin worth nothing cannot be made smaller; a coinbase that leaves fees lying is allowed to)
                    let counts = coin.value > 0 && !(coin.script.first() != Some(&0) && leaves_fees(p, &b, h, &c, coin.value));
                    let mut other = c.clone();
                    other.iter_mut().flatten().nth(k).unwrap().script = vec![0x00];
                    for (what, forged_coins, counts) in [("a smaller coin", smaller, counts), ("a coin of somebody else", other, true)] {
                        if counts {
                            forged.fetch_add(1, SeqCst);
                            if check(&forged_coins).is_ok() && missed.fetch_add(1, SeqCst) < 20 {
                                println!("{} {h}: {what} (input {k}) went through", p.key);
                            }
                        }
                    }
                }
            });
        }
    });
    let n = hs.len() as u64;
    println!("{}: {n} blocks ({} with the coins of the undo records), {} spends: {} break a rule; {} forged ones, {} of them went through; check {} us a block, at most {} us; {:.0} s",
        p.key, undo.into_inner(), spends.into_inner(), bad.load(SeqCst), forged.into_inner(), missed.load(SeqCst), us.into_inner() / n, worst.into_inner(), t0.elapsed().as_secs_f32());
    assert_eq!((bad.into_inner(), missed.into_inner()), (0, 0));
}

/// The coinbase takes at least so much less than it may
fn leaves_fees(p: &ChainParams, b: &Block, h: u32, coins: &[Vec<Coin>], less: u64) -> bool {
    let out = |t: &Tx| t.outputs.iter().map(|o| o.value).sum::<u64>();
    let fees: u64 = b.txs.iter().zip(coins).skip(1).map(|(t, c)| c.iter().map(|c| c.value).sum::<u64>().saturating_sub(out(t))).sum();
    (p.value_rules.unwrap().subsidy)(h, &b.header.prev) + fees >= out(&b.txs[0]) + less
}

/// What a start needs to know every block's id, and what one read for each costs (as it was until 2026-12-27): time on the
/// clock (with the disk, if headers.dat is not in memory: the first of the two pays for that) and on the processor.
/// REAL_OLD=1: the old way first
#[test]
#[ignore]
fn ids_at_a_start() {
    let (p, s) = chain();
    let htip = s.read_state().0;
    let cpu = || std::fs::read_to_string("/proc/thread-self/schedstat").unwrap().split(' ').next().unwrap().parse::<u64>().unwrap() as f64 / 1e9;
    let timed = |what: &str, f: &dyn Fn()| {
        let (t, c) = (Instant::now(), cpu());
        f();
        println!("{}: {} ids, {what}: {:.2} s, {:.2} s of them on the processor", p.key, htip + 1, t.elapsed().as_secs_f64(), cpu() - c);
    };
    let old = || {
        let mut m = std::collections::HashMap::new();
        (0..=htip).for_each(|h| {
            m.insert(u64::from_le_bytes(s.id_at(h).unwrap().0[..8].try_into().unwrap()), h);
        });
        assert!(m.len() as u32 > htip);
    };
    if var("REAL_OLD").is_some() {
        timed("one by one", &old);
    }
    timed("in pieces", &|| s.load_ids(htip));
    if var("REAL_OLD").is_none() {
        timed("one by one", &old);
    }
    assert!((0..=htip).step_by(1 + htip as usize / 100_000).all(|h| s.height_of(&s.id_at(h).unwrap()) == Some(h)));
}
