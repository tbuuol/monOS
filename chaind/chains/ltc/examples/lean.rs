//! The protocols' tables without history (user 2026-12-24): turn the ones from before into the new ones, and check them.
//! Works on ord-parts.rocks while no chaind has it open (the chain switched off, or a copy).
//!   lean convert <chain> <dir>              every `protocols-x` with history -> `protocols-x-lean` next to it
//!   lean check   <chain> <dir> [<blocks>]   old table = new table, row by row, at the same block; the places of names and
//!                                           maps as the old table had them = Ord's (with <blocks>)
//!   lean replay  <chain> <dir> <blocks>     the new tables go on to Ord's last block, as chaind does it (needs
//!                                           index.rocks, txindex.rocks; on Bitcoin the EVM in brc20prog)
//!   lean anew    <chain> <dir> <blocks>     the same from the first block, into tables (and an EVM) of its own next to
//!                                           them; `check` compares these too
//!   lean sample  <chain> <dir> <blocks> <height>  as `anew`, but only up to about <height>; there the running hash over
//!                                           all events = the old table's of that block
//!   lean copy    <chain> <dir> <from dir>   the new tables of another copy into this one
//!   lean drop    <chain> <dir>              the old tables away
//! <dir> = the chain's index directory, <blocks> = its directory of raw blocks (only read).
use arcade_chain::Block;
use chaind_core::kv::{Env, RwTxn};
use chaind_core::module::Progress;
use chaind_core::sink::{BlockSink, BlockSource};
use chaind_core::store::ChainStore;
use chaind_core::ChainView;
use chaind_ltc::ordrun::{spent_from_amounts, OrdParts};
use chaind_ord::index::entry::{key as ordkey, Loc as OrdLoc};
use chaind_ord::index::updater::parse_inscriptions;
use chaind_protocols::brc20::{key_trace, ProgKind, ProgNote, Trace};
use chaind_protocols::ltc20::Reservation;
use chaind_protocols::place::Places;
use chaind_protocols::rpc::parse_id;
use chaind_protocols::sink::{followed, LEAN_TABLE};
use chaind_protocols::store::{be32, k, key_did, seq_of, u32_at, BlockHash, Db, Did, Insc, Loc, Plugin, DONE, PLUGINS, R};
use chaind_protocols::{Chain, Config, ProtocolsSink};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

const CHECK: &str = "-check";
const ANEW: &str = "-anew";
/// Rows per write
const BATCH: u64 = 64 << 20;

fn s<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

struct Net {
    params: &'static arcade_chain::params::ChainParams,
    heights: chaind_ord::index::Heights,
    runes: chaind_ord::runes::Network,
    cfg: Config,
}

fn net(chain: &str) -> Net {
    use chaind_core::module::ChainModule;
    let (m, heights, runes, cfg): (&dyn ChainModule, _, _, _) = match chain {
        "ltcmain" => (&chaind_ltc::Ltc, chaind_ord::index::LTC_MAINNET, chaind_ord::runes::Network::Bitcoin, chaind_protocols::LTC_MAINNET),
        "ltctest" => (&chaind_ltc::Ltc, chaind_ord::index::LTC_TESTNET, chaind_ord::runes::Network::Testnet, chaind_protocols::LTC_TESTNET),
        "btctest" => (&chaind_ltc::Btc, chaind_ord::index::BTC_TESTNET4, chaind_ord::runes::Network::Testnet4, chaind_protocols::BTC_TESTNET4),
        x => panic!("chain {x}: ltcmain, ltctest or btctest"),
    };
    Net { params: m.params(chain).expect("parameters"), heights, runes, cfg }
}

/// The records of the table from before
#[derive(Deserialize)]
struct OldReg {
    seq: u32,
    number: i32,
    height: u32,
    id: String,
}
#[derive(Deserialize)]
struct OldNamespace {
    namespace: String,
    id: String,
}
#[derive(Deserialize)]
struct OldReservation {
    ticker: String,
    original: String,
    sender: String,
    amount: String,
    settled: bool,
    insc: Insc,
}
#[derive(Deserialize)]
struct OldNote {
    kind: ProgKind,
    source: String,
    data: Option<String>,
    base64: Option<String>,
    byte_len: u64,
    used: bool,
}

struct Out<'e> {
    env: &'e Env,
    db: Db,
    w: Option<RwTxn<'e>>,
    n: u64,
}

impl<'e> Out<'e> {
    fn put(&mut self, k: &[u8], v: &[u8]) -> R<()> {
        self.n += 1;
        self.db.put(self.w.as_mut().unwrap(), k, v)?;
        if self.w.as_ref().unwrap().bytes() > BATCH {
            self.flush()?;
        }
        Ok(())
    }

    fn flush(&mut self) -> R<()> {
        self.w.take().unwrap().commit().map_err(s)?;
        self.w = Some(self.env.write_txn().map_err(s)?);
        Ok(())
    }
}

/// The old table of `p` as a new one into table `to`; the done height last
fn convert(env: &Env, cfg: &Config, p: Plugin, to: &str) -> R<()> {
    let name = p.table(cfg.chain);
    let old = Db::open_there(env, name).ok_or_else(|| format!("{name}: no such table"))?;
    let ord = chaind_ord::index::store::Store::open_part(env, &mut env.write_txn().map_err(s)?, chaind_ord::index::store::Part::Query)?;
    let r = env.read_txn().map_err(s)?;
    let done = old.get(&r, DONE)?.ok_or_else(|| format!("{name}: nothing in it"))?;
    let height = seq_of(&done)?;
    let mut w = env.write_txn().map_err(s)?;
    let db = Db::open(env, &mut w, to)?;
    if db.get(&w, DONE)?.is_some() {
        return Err(format!("{to}: already there"));
    }
    db.clear(&mut w)?;
    let mut o = Out { env, db, w: Some(w), n: 0 };
    let seq_by_id = |id: &str| -> R<u32> {
        let v = ord.get(&r, &ordkey::id(&parse_id(id).ok_or("an id that is none")?))?.ok_or_else(|| format!("{id}: not in Ord"))?;
        seq_of(&v)
    };
    let json = |v: &[u8]| -> R<Value> { serde_json::from_slice(v).map_err(s) };

    // the running hash: the last block's record
    let h = old.get(&r, &p.key(b'h', &[&be32(height)]))?.filter(|v| v.len() == 68).ok_or("the last block's hash record is missing")?;
    let hash = BlockHash::load(&[&be32(height)[..], &h].concat()).ok_or("hash record")?;
    o.put(&p.key_hash(), &hash.store())?;

    match p {
        Plugin::Names => {
            old.prefix(&r, b"nR", &mut |key, v| {
                let x: OldReg = serde_json::from_slice(v).map_err(s)?;
                o.put(key, &be32(x.seq)).map(|_| true)
            })?;
            old.prefix(&r, b"nI", &mut |key, v| o.put(key, v).map(|_| true))?;
            old.prefix(&r, b"nS", &mut |key, v| {
                let x: OldNamespace = serde_json::from_slice(v).map_err(s)?;
                o.put(key, &[&be32(seq_by_id(&x.id)?)[..], x.namespace.as_bytes()].concat()).map(|_| true)
            })?;
        }
        Plugin::Litemaps => {
            old.prefix(&r, b"mR", &mut |key, v| {
                let x: OldReg = serde_json::from_slice(v).map_err(s)?;
                o.put(key, &be32(x.seq)).map(|_| true)
            })?;
            old.prefix(&r, b"mI", &mut |key, v| o.put(key, v).map(|_| true))?;
        }
        Plugin::Ltc20 => {
            for pre in [b"tT", b"tB", b"tW", b"tn", b"tN", b"tP", b"tC", b"tM", b"tL"] {
                old.prefix(&r, pre, &mut |key, v| o.put(key, v).map(|_| true))?;
            }
            // decimals, and the deploys whose mints name them as parent
            let (mut dec, mut follow) = (BTreeMap::new(), HashSet::new());
            for t in chaind_protocols::state::tokens(&r, &old)? {
                if t.self_mint && cfg.chain == Chain::Litecoin {
                    follow.insert(seq_by_id(&t.deployment)?);
                }
                dec.insert(t.ticker, t.dec);
            }
            old.prefix(&r, b"tR", &mut |key, v| {
                let x: OldReservation = serde_json::from_slice(v).map_err(s)?;
                if !x.settled {
                    follow.insert(x.insc.seq);
                    let n = Reservation { ticker: x.ticker, original: x.original, sender: x.sender, amount: x.amount.parse().map_err(s)?, insc: x.insc };
                    o.put(key, &serde_json::to_vec(&n).map_err(s)?)?;
                }
                Ok(true)
            })?;
            old.prefix(&r, b"tG", &mut |key, v| {
                let x: OldNote = serde_json::from_slice(v).map_err(s)?;
                if !x.used {
                    let seq = u32_at(key, 2);
                    follow.insert(seq);
                    let i: Insc = old.get_json(&r, &k(&[b"K", &be32(seq)]))?.ok_or("a BRC2.0 inscription without its record")?;
                    let n = ProgNote { id: i.id, kind: x.kind, source: x.source, data: x.data, base64: x.base64, byte_len: x.byte_len };
                    o.put(key, &serde_json::to_vec(&n).map_err(s)?)?;
                }
                Ok(true)
            })?;
            // what is not followed any more (MWEB boundary script)
            old.prefix(&r, b"X", &mut |key, _| {
                follow.remove(&u32_at(key, 1));
                Ok(true)
            })?;
            old.prefix(&r, b"O", &mut |key, v| {
                if let Some(v) = followed(v, &|seq| follow.contains(&seq))? {
                    o.put(key, &v)?;
                }
                Ok(true)
            })?;
            if let Some(v) = old.get(&r, &k(&[b"tE", &be32(height)]))? {
                let x = json(&v)?;
                let t = |f: &str| x[f].as_str().unwrap_or_default().to_string();
                let t = Trace { height, block: t("block"), cumulative: t("cumulative") };
                o.put(&key_trace(), &serde_json::to_vec(&t).map_err(s)?)?;
            }
            // the events, with the numbers of their inscriptions
            let mut of: Vec<(u32, u32, u32)> = Vec::new();
            old.prefix(&r, b"ti", &mut |key, _| {
                of.push((u32_at(key, 6), u32_at(key, 10), u32_at(key, 2)));
                Ok(true)
            })?;
            of.sort_unstable();
            let mut at = of.into_iter();
            old.prefix(&r, b"te", &mut |key, v| {
                let (h, i, seq) = at.next().ok_or("an event without an inscription")?;
                if (h, i) != (u32_at(key, 2), u32_at(key, 6)) {
                    return Err("events and inscriptions do not match".into());
                }
                let x = json(v)?;
                let kind = match x["event_type"].as_str().unwrap_or("") {
                    "deploy-inscribe" => Did::DEPLOY,
                    "mint-inscribe" => Did::MINT,
                    "transfer-inscribe" => Did::TRANSFER,
                    "transfer-transfer" => return Ok(true),
                    "predeploy-inscribe" => Did::PREDEPLOY,
                    "brc20prog-deploy-inscribe" => Did::PROG_DEPLOY,
                    "brc20prog-call-inscribe" => Did::PROG_CALL,
                    "brc20prog-transact-inscribe" => Did::PROG_TRANSACT,
                    "brc20prog-withdraw-inscribe" => Did::PROG_WITHDRAW,
                    e if e.starts_with("brc20prog-") && e.ends_with("-transfer") => {
                        let d = o.db.get(o.w.as_ref().unwrap(), &key_did(seq))?.and_then(|v| Did::load(&v)).ok_or("a move before its inscription")?;
                        return o.put(&key_did(seq), &Did { moved: true, ..d }.store()).map(|_| true);
                    }
                    e => return Err(format!("event {e:?}")),
                };
                let amount = match (kind, x["amount"].as_str()) {
                    (Did::MINT | Did::TRANSFER | Did::PROG_WITHDRAW, Some(a)) => {
                        let d = *dec.get(x["tick"].as_str().unwrap_or("")).ok_or("an event of an unknown token")?;
                        a.parse::<u128>().map_err(s)? / 10u128.pow(18 - u32::from(d))
                    }
                    _ => 0,
                };
                let original = if matches!(kind, Did::PREDEPLOY | Did::PROG_DEPLOY | Did::PROG_CALL | Did::PROG_TRANSACT) { "" } else { x["original_tick"].as_str().unwrap_or("") };
                o.put(&key_did(seq), &Did::new(kind, amount, original).store()).map(|_| true)
            })?;
        }
    }
    o.put(b"lean-v1", &[1])?;
    o.flush()?;
    o.put(DONE, &done)?;
    let n = o.n;
    o.w.take().unwrap().commit().map_err(s)?;
    println!("{name}: converted at block {height}: {n} rows");
    Ok(())
}

/// Two tables row by row; the first differences printed
fn same(env: &Env, a: &str, b: &str) -> R<u64> {
    let (x, y) = (env.open_table(a).ok_or("no table")?, env.open_table(b).ok_or("no table")?);
    let r = env.read_txn().map_err(s)?;
    let (mut i, mut j) = (x.iter(&r).map_err(s)?, y.iter(&r).map_err(s)?);
    let (mut p, mut q) = (i.next().transpose().map_err(s)?, j.next().transpose().map_err(s)?);
    let (mut n, mut diff) = (BTreeMap::<String, u64>::new(), 0u64);
    while p.is_some() || q.is_some() {
        let o = match (&p, &q) {
            (Some(p), Some(q)) => p.0.cmp(&q.0),
            (Some(_), None) => std::cmp::Ordering::Less,
            _ => std::cmp::Ordering::Greater,
        };
        let key = if o.is_le() { &p } else { &q }.as_ref().unwrap().0.clone();
        let kind = if matches!(key[0], b'O') { 1 } else { 2 };
        *n.entry(String::from_utf8_lossy(&key[..kind.min(key.len())]).into_owned()).or_default() += 1;
        if o.is_ne() || p != q {
            diff += 1;
            if diff <= 8 {
                let show = |x: &Option<(Vec<u8>, Vec<u8>)>| x.as_ref().map(|(k, v)| format!("{:?} = {:?}", String::from_utf8_lossy(k), String::from_utf8_lossy(v)));
                println!("  DIFFERENT\n   {a}: {:?}\n   {b}: {:?}", show(&p), show(&q));
            }
        }
        if o.is_le() {
            p = i.next().transpose().map_err(s)?;
        }
        if o.is_ge() {
            q = j.next().transpose().map_err(s)?;
        }
    }
    println!("{a} / {b}: {} rows, {diff} differ; {n:?}", n.values().sum::<u64>());
    Ok(diff)
}

/// Names and maps: number, height and place in the old table = Ord's now
fn places(env: &Env, cfg: &Config, p: Plugin, store: &ChainStore, format: &arcade_chain::params::ChainParams) -> R<u64> {
    let old = Db::open_there(env, p.table(cfg.chain)).ok_or("no table")?;
    let ord = chaind_ord::index::store::Store::open_part(env, &mut env.write_txn().map_err(s)?, chaind_ord::index::store::Part::Query)?;
    let r = env.read_txn().map_err(s)?;
    let get = |h: u32| store.block(h).and_then(|b| Block::parse_with(&b, &format.format).ok());
    let mut at = Places::new(&r, &ord, &get);
    let (mut n, mut diff, mut ids, mut full) = (0u64, 0u64, 0u64, 0u64);
    old.prefix(&r, if p == Plugin::Names { b"nR" } else { b"mR" }, &mut |_, v| {
        let x: OldReg = serde_json::from_slice(v).map_err(s)?;
        let i: Insc = old.get_json(&r, &k(&[b"K", &be32(x.seq)]))?.ok_or("a registration without its record")?;
        let e = at.entry(x.seq)?;
        n += 1;
        let mut bad = (e.inscription_number, e.height, e.index) != (x.number, x.height, i.index) || x.id != i.id;
        // id <-> number in Ord
        bad |= ord.get(&r, &ordkey::id(&parse_id(&x.id).ok_or("id")?))?.map(|v| seq_of(&v)).transpose()? != Some(x.seq);
        ids += 1;
        // the output it is on, from Ord's own table of outputs: the same output has the same owner
        let place = ord.get(&r, &ordkey::satpoint(x.seq))?.and_then(|v| OrdLoc::load(&v)).ok_or("place")?;
        match (&i.loc, place) {
            (Loc::Output { txid, vout, offset }, OrdLoc::At { vout: v2, offset: o2, .. }) => {
                let out = chaind_ord::index::entry::OutPoint { txid: chaind_ord::inscriptions::inscription_id::txid_from_hex(txid)?, vout: *vout };
                let on = ord.get(&r, &ordkey::utxo(&out))?.map(|v| parse_inscriptions(&v)).transpose()?.unwrap_or_default();
                bad |= (*vout, *offset) != (v2, o2) || !on.contains(&(x.seq, *offset));
            }
            (Loc::Output { .. }, _) => bad = true,
            _ => {}
        }
        // completely, with the blocks: everything that is not on an output, and every 500th
        if bad || !matches!(i.loc, Loc::Output { .. }) || n % 500 == 0 {
            full += 1;
            let now = at.insc(x.seq)?;
            if now != i {
                bad = true;
                if diff < 8 {
                    println!("  DIFFERENT\n   old {i:?}\n   Ord {now:?}");
                }
            }
        }
        diff += u64::from(bad);
        if n % 200_000 == 0 {
            println!("  {n} so far, {full} completely, {diff} differ");
        }
        Ok(true)
    })?;
    println!("{}: {n} registrations against Ord ({ids} ids, {full} completely from the blocks), {diff} differ", p.table(cfg.chain));
    Ok(diff)
}

struct Blocks(Arc<ChainStore>, &'static arcade_chain::params::ChainParams);

impl BlockSource for Blocks {
    fn block(&self, h: u32) -> Option<Block> {
        Block::parse_with(&self.0.block(h)?, &self.1.format).ok()
    }
}

fn replay(net: &Net, chain: &str, dir: &Path, blocks: &Path, anew: bool, to: u32) -> R<()> {
    let store = Arc::new(ChainStore::open(blocks)?);
    let idx = Arc::new(chaind_ltc::Index::open(dir)?);
    let env = Env::open(&dir.join("ord-parts.rocks")).map_err(s)?;
    let parts = OrdParts::new(net.heights, net.runes, false);
    let mut w = env.write_txn().map_err(s)?;
    for o in [&parts.insc, &parts.runes, &parts.query] {
        o.set_blocks(Box::new(Blocks(store.clone(), net.params)));
        o.open(&env, &mut w)?;
    }
    let mut sinks = Vec::new();
    for p in PLUGINS {
        let name = p.table(net.cfg.chain);
        if !env.tables().iter().any(|t| t == name || *t == format!("{name}{LEAN_TABLE}")) {
            continue;
        }
        let mut sink = ProtocolsSink::new(net.cfg, parts.query.clone()).with_plugin(p);
        if anew {
            sink = sink.with_table(Box::leak(format!("{name}{ANEW}").into_boxed_str()));
        }
        let i = idx.clone();
        sink.set_spent(Box::new(move |b: &Block, h: u32| spent_from_amounts(b, &i.amounts(h)?.ok_or_else(|| format!("no amounts of block {h}"))?, h)));
        if p == Plugin::Ltc20 && net.cfg.chain == Chain::Bitcoin {
            let progress = Arc::new(Progress::default());
            let top = idx.indexed();
            for x in [&progress.htip, &progress.stored, &progress.indexed] {
                x.store(top, Ordering::SeqCst);
            }
            let pool = Arc::new(chaind_core::ram::Pool::new(1 << 28));
            let view = ChainView {
                chain: chain.to_string(),
                params: net.params,
                dir: dir.to_path_buf(),
                store: store.clone(),
                progress,
                mem: pool.clone(),
                mempool: Arc::new(Mutex::new(chaind_core::mempool::Mempool::new(chain, pool, 1000))),
                blocks_out: Default::default(),
            };
            let tx = Arc::new(chaind_core::txindex::TxIndex::open(dir)?);
            let source = Arc::new(chaind_prog::ChainSource { view, tx, network: bitcoin::Network::Testnet4 });
            sink.set_prog(Arc::new(chaind_prog::Evm::open(&dir.join(if anew { "brc20prog-anew" } else { "brc20prog" }), net.cfg.network, source)?));
        }
        sink.open(&env, &mut w)?;
        sink.prog_fresh_check(&mut w)?;
        sinks.push(Arc::new(sink));
    }
    w.commit().map_err(s)?;
    std::thread::scope(|sc| {
        let mut all = Vec::new();
        for (n, p) in sinks.iter().enumerate() {
            let (env, src) = (env.clone(), Blocks(store.clone(), net.params));
            all.push(sc.spawn(move || -> R<()> {
                let (t0, mut said) = (Instant::now(), Instant::now());
                loop {
                    let mut w = env.write_txn_lane(4 + n).map_err(s)?;
                    let more = p.pending_work(&mut w, &src, 0)?;
                    let d = p.stored_done(&w)?;
                    let more = more && d.is_none_or(|d| d < to);
                    p.prog_commit()?;
                    w.commit().map_err(s)?;
                    if !more || said.elapsed().as_secs() > 60 {
                        println!("{}: block {d:?} after {} s", p.name(), t0.elapsed().as_secs());
                        said = Instant::now();
                    }
                    if !more {
                        return Ok(());
                    }
                }
            }));
        }
        all.into_iter().try_for_each(|t| t.join().map_err(|_| "a thread failed".to_string())?)
    })
}

fn run() -> R<u64> {
    // without it RocksDB reads the same index and filter blocks again and again
    chaind_core::kv::set_block_cache(2 << 30);
    let a: Vec<String> = std::env::args().collect();
    let (what, chain, dir) = (a[1].as_str(), a[2].as_str(), PathBuf::from(&a[3]));
    let net = net(chain);
    let cfg = net.cfg;
    let t0 = Instant::now();
    let mut diff = 0;
    if what == "replay" || what == "anew" || what == "sample" {
        let to = a.get(5).map_or(Ok(u32::MAX), |x| x.parse::<u32>()).map_err(s)?;
        replay(&net, chain, &dir, Path::new(&a[4]), what != "replay", to)?;
        if what == "sample" {
            let env = Env::open(&dir.join("ord-parts.rocks")).map_err(s)?;
            let r = env.read_txn().map_err(s)?;
            for p in PLUGINS {
                let name = p.table(cfg.chain);
                let (Some(old), Some(new)) = (Db::open_there(&env, name), Db::open_there(&env, &format!("{name}{ANEW}{LEAN_TABLE}"))) else { continue };
                let new = new.get(&r, &p.key_hash())?.and_then(|v| BlockHash::load(&v)).ok_or("no hash record")?;
                let v = old.get(&r, &p.key(b'h', &[&be32(new.height)]))?.ok_or("the old table has no hash of that block")?;
                let was = BlockHash::load(&[&be32(new.height)[..], &v].concat()).ok_or("hash record")?;
                let mut events = 0;
                old.visit(&r, std::ops::Bound::Included(&p.key(b'h', &[&be32(0)])), std::ops::Bound::Included(&p.key(b'h', &[&be32(new.height)])), false, &mut |_, v| {
                    events += u64::from(u32_at(v, 64));
                    Ok(true)
                })?;
                println!("{name}: block {}, {events} events, old {} new {}: {}", new.height, was.cumulative, new.cumulative, if was == new { "the same" } else { "DIFFERENT" });
                diff += u64::from(was != new);
            }
        }
        println!("{} s", t0.elapsed().as_secs());
        return Ok(diff);
    }
    let env = Env::open(&dir.join("ord-parts.rocks")).map_err(s)?;
    let there: Vec<Plugin> = PLUGINS.into_iter().filter(|p| env.tables().iter().any(|t| t == p.table(cfg.chain))).collect();
    chaind_protocols::with_config(&cfg, || -> R<()> {
        for p in there {
            let (name, lean) = (p.table(cfg.chain), format!("{}{LEAN_TABLE}", p.table(cfg.chain)));
            match what {
                "convert" => convert(&env, &cfg, p, &lean)?,
                "check" => {
                    let check = format!("{name}{CHECK}");
                    if env.tables().contains(&check) {
                        env.drop_table(&check).map_err(s)?;
                    }
                    convert(&env, &cfg, p, &check)?;
                    let anew = format!("{name}{ANEW}{LEAN_TABLE}");
                    for t in [&lean, &anew] {
                        if env.tables().contains(t) {
                            diff += same(&env, &check, t)?;
                        }
                    }
                    if p != Plugin::Ltc20 && a.len() > 4 {
                        diff += places(&env, &cfg, p, &ChainStore::open(Path::new(&a[4]))?, net.params)?;
                    }
                }
                "copy" => {
                    let from = Env::open_read_only(&Path::new(&a[4]).join("ord-parts.rocks")).map_err(s)?;
                    let t = from.open_table(&lean).ok_or_else(|| format!("{lean}: not in {}", a[4]))?;
                    let r = from.read_txn().map_err(s)?;
                    let mut w = env.write_txn().map_err(s)?;
                    let db = Db::open(&env, &mut w, &lean)?;
                    if db.get(&w, DONE)?.is_some() {
                        return Err(format!("{lean}: already there"));
                    }
                    db.clear(&mut w)?;
                    let mut o = Out { env: &env, db, w: Some(w), n: 0 };
                    let mut done = None;
                    for x in t.iter(&r).map_err(s)? {
                        let (k, v) = x.map_err(s)?;
                        if k == DONE {
                            done = Some(v);
                        } else {
                            o.put(&k, &v)?;
                        }
                    }
                    o.flush()?;
                    o.put(DONE, &done.ok_or("nothing in it")?)?;
                    println!("{lean}: {} rows copied", o.n);
                    o.w.take().unwrap().commit().map_err(s)?;
                }
                "drop" => {
                    if !env.tables().contains(&lean) {
                        return Err(format!("{name}: there is no {lean}, it stays"));
                    }
                    let mb = env.disk_bytes(name) >> 20;
                    env.drop_table(name).map_err(s)?;
                    for t in [CHECK.to_string(), format!("{ANEW}{LEAN_TABLE}")] {
                        env.drop_table(&format!("{name}{t}")).map_err(s)?;
                    }
                    println!("{name}: dropped ({mb} MB)");
                }
                x => return Err(format!("unknown command {x}")),
            }
        }
        Ok(())
    })?;
    if what == "convert" || what == "copy" {
        // least space at once
        for t in env.tables().iter().filter(|t| t.ends_with(LEAN_TABLE)) {
            env.compact_table(t).map_err(s)?;
            println!("{t}: {} MB", env.disk_bytes(t) >> 20);
        }
    }
    println!("{} s", t0.elapsed().as_secs());
    Ok(diff)
}

fn main() {
    match run() {
        Ok(0) => println!("ok"),
        Ok(n) => {
            println!("{n} DIFFERENCES");
            std::process::exit(1);
        }
        Err(e) => {
            println!("ERROR: {e}");
            std::process::exit(2);
        }
    }
}
