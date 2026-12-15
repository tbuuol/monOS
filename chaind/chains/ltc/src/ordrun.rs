//! The Ordinals index on its own, in parts (user 2026-12-13: "nur das absolut nötige zuerst, den rest soll man dann
//! einzeln zuschalten können und dann auch eigenständig den index aufbauen lassen"; plan
//! /state/log/ord-split-plan-2026-12-13.md). One database (`<dir>/ord-parts.rocks`), one table and one thread per part,
//! each with its own writer lane, so the parts run side by side on several cores:
//!
//! - inscriptions (always): from the first inscription height; the amounts of the coins a block spent come from the
//!   coin index's amount log (kept for every block, as Core's rev files; user 2026-12-13), so Ord keeps no amounts
//!   of its own
//! - runes (always): from the first rune height; script and height of a spent coin through the txindex (commitment)
//! - sats (switch `ord_sats=on`): the sat index from block 0; it gives the new inscriptions their sat numbers
//! - protocols (switch `ord_protocols=ltc20,names,litemaps`): each its own table; they work out the inscriptions'
//!   moves themselves (way B, user 2026-12-15: chaind_ord::index::flow with an occupancy of their own and the coin
//!   index's amount log), Ord keeps no movement log
//!
//! Inscriptions and runes are mandatory (the admin pays fees only with coins that carry neither): they have the RAM
//! layer up to the tip, and Ord answers as far as both are. No undo (user 2026-12-06): a reorg deeper than LAG stops a
//! part loudly; deleting ord-parts.rocks rebuilds Ord.

use crate::index::Index;
use crate::txindex::TxIndex;
use arcade_chain::{Block, Hash256};
use chaind_core::kv::{Env, RwTxn};
use chaind_core::mempool::Coin;
use chaind_core::sink::{BlockSink, BlockSource};
use chaind_core::ChainView;
use chaind_ord::index::{OrdLayer, OrdSink, Part, LAG};
use chaind_ord::runes::Rune;
use chaind_protocols::sink::ProtocolsSink;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Blocks per write transaction, and at most this long, and at most this much in the sat buffer
const PIECE: u32 = 20_000;
const PIECE_TIME: Duration = Duration::from_secs(10);
const BUFFER_MAX: u64 = 1 << 30;
/// Blocks read and parsed ahead of a part
const PREFETCH: usize = 64;

/// The writer lane of each part (kv::Env::write_txn_lane); the protocols take PROTO_LANE + their index
const fn lane(part: Part) -> usize {
    match part {
        Part::Inscriptions => 1,
        Part::Runes => 2,
        Part::Sats => 3,
        Part::Query => 7,
    }
}
const PROTO_LANE: usize = 4;

/// What runs of Ord on a chain
pub struct OrdParts {
    pub insc: Arc<OrdSink>,
    pub runes: Arc<OrdSink>,
    /// the sat index, when switched on
    pub sats: Option<Arc<OrdSink>>,
    /// what the RPC and the protocols read through: every part's table, the RAM layers of inscriptions and runes
    pub query: Arc<OrdSink>,
    /// the protocols switched on, one sink each
    pub protos: Vec<Arc<ProtocolsSink>>,
    /// the RAM layers of inscriptions and runes; the query sink gets both together
    layers: Mutex<(Option<Arc<OrdLayer>>, Option<Arc<OrdLayer>>)>,
}

impl OrdParts {
    pub fn new(heights: chaind_ord::index::Heights, network: chaind_ord::runes::Network, sats: bool) -> OrdParts {
        let part = |p: Part| Arc::new(OrdSink::part(heights, p, matches!(p, Part::Runes | Part::Query).then_some(network), sats && p == Part::Query));
        OrdParts {
            insc: part(Part::Inscriptions),
            runes: part(Part::Runes),
            sats: sats.then(|| part(Part::Sats)),
            query: part(Part::Query),
            protos: Vec::new(),
            layers: Mutex::default(),
        }
    }

    /// Every sink of Ord (not the protocols), in the order they are opened
    fn sinks(&self) -> Vec<&Arc<OrdSink>> {
        let mut v = vec![&self.insc, &self.runes];
        v.extend(self.sats.as_ref());
        v.push(&self.query);
        v
    }

    /// The raw blocks for every sink's queries (txids of references)
    pub fn set_blocks(&self, blocks: impl Fn() -> Box<dyn BlockSource + Send + Sync>) {
        for s in self.sinks() {
            s.set_blocks(blocks());
        }
    }

    /// A new RAM layer of inscriptions (`insc`) or runes: the query sink reads both together
    fn set_layer(&self, part: Part, l: Option<Arc<OrdLayer>>) {
        let mut g = self.layers.lock().unwrap_or_else(|e| e.into_inner());
        match part {
            Part::Inscriptions => g.0 = l,
            _ => g.1 = l,
        }
        let merged = match (&g.0, &g.1) {
            (None, None) => None,
            // the references (height, position) are the inscriptions': their blocks count
            (Some(i), Some(r)) => Some(OrdLayer { layer: i.layer.merge(&r.layer), settled: i.settled, top: i.top, ids: i.ids.clone() }),
            (Some(x), None) | (None, Some(x)) => Some(OrdLayer { layer: x.layer.clone(), settled: x.settled, top: x.top, ids: x.ids.clone() }),
        };
        self.query.set_layer(merged);
    }

    fn layer_top(&self, part: Part) -> Option<u32> {
        let g = self.layers.lock().unwrap_or_else(|e| e.into_inner());
        match part {
            Part::Inscriptions => g.0.as_ref().map(|l| l.top),
            _ => g.1.as_ref().map(|l| l.top),
        }
    }
}

/// Open Ord's database and hand it to the sinks (before their RPC is used)
pub fn open(view: &ChainView, parts: &OrdParts) -> Result<(), String> {
    let path = view.dir.join("ord-parts.rocks");
    std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let env = Env::open(&path).map_err(|e| e.to_string())?;
    let mut w = env.write_txn().map_err(|e| e.to_string())?;
    for s in parts.sinks() {
        s.open(&env, &mut w)?;
    }
    for p in &parts.protos {
        p.open(&env, &mut w)?;
        // BRC2.0: a fresh EVM (brc20prog deleted) next to a filled table: the table replays with it
        if p.prog_fresh_check(&mut w)? {
            chaind_core::log::log(&view.chain, "protocols: the EVM is new, the table is cleared and replays from Ord's first inscription");
        }
    }
    w.commit().map_err(|e| e.to_string())
}

struct ViewBlocks<'a>(&'a ChainView);

impl BlockSource for ViewBlocks<'_> {
    fn block(&self, height: u32) -> Option<Block> {
        Block::parse_with(&self.0.block(height)?, &self.0.params.format).ok()
    }
}

/// The name of a part in the log and the monitor
fn name(part: Part) -> &'static str {
    match part {
        Part::Inscriptions => "ord-inscriptions",
        Part::Runes => "ord-runes",
        Part::Sats => "ord-sats",
        Part::Query => "ord",
    }
}

/// The spent coins of a block from the coin index's amount log: the amounts of the inputs of every transaction but
/// the coinbase, in block order (the inscriptions read only the amounts)
pub fn spent_from_amounts(b: &Block, amounts: &[u64], height: u32) -> Result<Vec<Vec<Coin>>, String> {
    let mut vals = amounts.iter().copied();
    let mut out = Vec::with_capacity(b.txs.len());
    for (i, tx) in b.txs.iter().enumerate() {
        if i == 0 {
            out.push(Vec::new());
            continue;
        }
        let mut coins = Vec::with_capacity(tx.inputs.len());
        for _ in &tx.inputs {
            let value = vals.next().ok_or_else(|| format!("amount log of block {height}: too few amounts"))?;
            coins.push(Coin { value, height: 0, coinbase: false, pegout: false, script: Vec::new() });
        }
        out.push(coins);
    }
    if vals.next().is_some() {
        return Err(format!("amount log of block {height}: too many amounts"));
    }
    Ok(out)
}

/// The spent coins of block `h` for the inscriptions: from the coin index's amount log
fn spent_of(idx: &Index, b: &Block, h: u32) -> Result<Vec<Vec<Coin>>, String> {
    let amounts = idx.amounts(h)?.ok_or_else(|| format!("the coin index has no amount log of block {h} (yet)"))?;
    spent_from_amounts(b, &amounts, h)
}

/// Lower the priority of this thread (the optional parts give way to the mandatory ones, Kotia's staking and the RPC)
fn give_way() {
    chaind_core::module::nice_thread(10);
}

/// Start the threads of Ord: one per part and one per protocol
pub fn spawn(view: &ChainView, parts: &Arc<OrdParts>, idx: &Arc<Index>, tx: &Arc<TxIndex>, handles: &mut Vec<std::thread::JoinHandle<()>>) -> Result<(), String> {
    let mut list = vec![Part::Inscriptions, Part::Runes];
    if parts.sats.is_some() {
        list.push(Part::Sats);
    }
    for part in list {
        let (v, p, i, t) = (view.clone(), parts.clone(), idx.clone(), tx.clone());
        let thread = format!("{}-{}", view.chain, name(part));
        handles.push(std::thread::Builder::new().name(thread).spawn(move || run(v, p, part, i, t)).map_err(|e| e.to_string())?);
    }
    for n in 0..parts.protos.len() {
        // way B (2026-12-15): the protocols work out the moves themselves, with the amounts of the coin index's log
        let i = idx.clone();
        parts.protos[n].set_spent(Box::new(move |b: &Block, h: u32| spent_of(&i, b, h)));
        let (v, p) = (view.clone(), parts.clone());
        let thread = format!("{}-proto{n}", view.chain);
        handles.push(std::thread::Builder::new().name(thread).spawn(move || run_protocol(v, p, n)).map_err(|e| e.to_string())?);
    }
    Ok(())
}

/// The thread of one part of Ord
fn run(view: ChainView, parts: Arc<OrdParts>, part: Part, idx: Arc<Index>, tx: Arc<TxIndex>) {
    let me: Arc<OrdSink> = match part {
        Part::Inscriptions => parts.insc.clone(),
        Part::Runes => parts.runes.clone(),
        Part::Sats => match &parts.sats {
            Some(s) => s.clone(),
            None => return,
        },
        Part::Query => return,
    };
    if part == Part::Sats {
        give_way();
    }
    let label = name(part);
    let say = |s: &str| chaind_core::log::log(&view.chain, &format!("{label}: {s}"));
    // script and height of a spent output, for a rune's commitment: through the txindex
    let lookup = |txid: &[u8; 32], vout: u32| -> Result<Option<(Vec<u8>, u32)>, String> {
        let found = tx.find(&Hash256(*txid), &|h, off| view.block_from(h, off), &view.params.format)?;
        Ok(found.and_then(|(h, _, t)| t.outputs.get(vout as usize).map(|o| (o.script_pubkey.clone(), h))))
    };
    let Ok((env, _)) = me.db().map(|(e, s)| (e.clone(), s)) else { return };
    let heights = me.heights();
    // the first block this part has work in: below it only its height moves
    let first = match part {
        Part::Inscriptions => heights.first_inscription,
        Part::Runes => me.runes_network().map_or(u32::MAX, Rune::first_rune_height),
        _ => 0,
    };
    let done_now = || -> Result<(u32, Option<[u8; 32]>), String> {
        let r = env.read_txn().map_err(|e| e.to_string())?;
        Ok((me.done(&r)?, me.done_id(&r)?))
    };
    let done_of = |p: Part| -> Result<u32, String> {
        let r = env.read_txn().map_err(|e| e.to_string())?;
        me.done_of(&r, p)
    };
    let report = |done: u32| {
        // inscriptions and runes: with their RAM layer (above the disk up to the tip), as Ord answers
        let shown = match part {
            Part::Inscriptions | Part::Runes => parts.layer_top(part).map_or(done, |t| t.max(done)),
            _ => done,
        };
        view.index_at(label, shown, 0);
        // "ord": as far as Ord answers (inscriptions and runes, with their RAM layers)
        if let Ok(r) = parts.query.read_txn() {
            if let Ok(d) = parts.query.done(&r) {
                view.index_at("ord", d, 0);
            }
        }
    };
    let again = |e: String| {
        view.index_error(label, Some(e.clone()));
        say(&format!("{e}; again in a minute"));
        view.wait_for_blocks(Duration::from_secs(60));
    };
    say(&format!("starts at block {}", done_now().map(|d| d.0).unwrap_or(0)));
    let (mut last_say, t_all) = (Instant::now(), Instant::now());
    // the RAM layer (inscriptions, runes): for which (disk, top, id of top) it was built last
    let layered = matches!(part, Part::Inscriptions | Part::Runes);
    let (mut layer_of, mut last_layer_say) = (None::<(u32, u32, Option<[u8; 32]>)>, Instant::now() - Duration::from_secs(3600));
    while !view.stopping() {
        let (done, id) = match done_now() {
            Ok(d) => d,
            Err(e) => {
                again(e);
                continue;
            }
        };
        report(done);
        // no undo: a block it holds that is not the best chain's any more stops it
        if done > 0 && id.is_some() && view.id_at(done).map(|x| x.0) != id {
            if layered {
                parts.set_layer(part, None);
            }
            again(format!("block {done} is not on the best chain any more; Ord has no undo: delete ord-parts.rocks to rebuild Ord"));
            continue;
        }
        let top = idx.indexed().min(tx.done().0);
        let chain_target = top.saturating_sub(LAG);
        // what this part may do now: the sats follow the inscriptions (their new sats); the inscriptions follow the coin
        // index (its amount log), as every part does through `top`
        let dep = match part {
            Part::Sats => done_of(Part::Inscriptions).map(|d| Some(d.max(heights.first_inscription.saturating_sub(1)))),
            _ => Ok(None),
        };
        let dep = match dep {
            Ok(d) => d,
            Err(e) => {
                again(e);
                continue;
            }
        };
        let target = dep.map_or(chain_target, |d| chain_target.min(d));
        if done >= target {
            if done >= chain_target && layered {
                // on disk at tip - LAG: the blocks above it into the RAM layer, built again when the disk, the top or
                // the chain under it changed
                let want = (done, top, view.id_at(top).map(|x| x.0));
                if layer_of != Some(want) || (top > done && parts.layer_top(part).is_none()) {
                    let t0 = Instant::now();
                    match build_layer(&view, &parts, part, &me, &idx, done, top, &lookup) {
                        Ok(None) => {
                            view.wait_for_blocks(Duration::from_millis(500));
                            continue;
                        }
                        Ok(Some(n)) => {
                            layer_of = Some(want);
                            if n > 0 && (last_layer_say.elapsed() > Duration::from_secs(600) || t0.elapsed() > Duration::from_secs(2)) {
                                say(&format!("RAM layer: blocks {}..={top} ({n} transactions) in {:.2} s", done + 1, t0.elapsed().as_secs_f32()));
                                last_layer_say = Instant::now();
                            }
                        }
                        Err(e) => {
                            // without a layer the queries answer from the disk (tip - LAG), as before
                            parts.set_layer(part, None);
                            layer_of = None;
                            again(format!("RAM layer above block {done}: {e}"));
                            continue;
                        }
                    }
                }
                report(done);
            }
            view.index_error(label, None);
            if done >= chain_target {
                view.wait_for_blocks(Duration::from_secs(2));
            } else {
                // waiting for the part it follows
                std::thread::sleep(Duration::from_millis(500));
            }
            continue;
        }
        let t0 = Instant::now();
        let bulk = target - done > PIECE;
        let piece = || -> Result<(u32, usize), String> {
            let mut w = env.write_txn_lane(lane(part)).map_err(|e| e.to_string())?;
            // below its first block a part has nothing to do: straight to the block before it
            if done + 1 < first {
                let to = (first - 1).min(target);
                let id = view.id_at(to).ok_or_else(|| format!("no block id at {to}"))?;
                me.skip_to(&mut w, to, id.0)?;
                w.commit().map_err(|e| e.to_string())?;
                return Ok((to, 0));
            }
            if bulk {
                me.buffer_begin();
            }
            let (mut h, mut n) = (done, 0usize);
            // the blocks are read and parsed ahead in a second thread (plan item 4) while this one writes
            let end = target.min(done.saturating_add(PIECE));
            let stop = std::sync::atomic::AtomicBool::new(false);
            std::thread::scope(|sc| -> Result<(), String> {
                let (tx_b, rx_b) = std::sync::mpsc::sync_channel::<Result<(u32, [u8; 32], Block), String>>(PREFETCH);
                let (view, stop_r) = (&view, &stop);
                sc.spawn(move || {
                    for next in done + 1..=end {
                        if stop_r.load(std::sync::atomic::Ordering::Relaxed) {
                            break;
                        }
                        let (Some(id), Some(raw)) = (view.id_at(next), view.block(next)) else { break };
                        let b = Block::parse_with(&raw, &view.params.format).map(|b| (next, id.0, b)).map_err(|e| format!("block {next} does not parse: {e}"));
                        if tx_b.send(b).is_err() {
                            break;
                        }
                    }
                });
                let r = (|| {
                    while h < end && t0.elapsed() < PIECE_TIME && me.buffered() < BUFFER_MAX && !view.stopping() {
                        let Ok(got) = rx_b.recv() else { break };
                        let (next, id, b) = got?;
                        connect(&me, part, &idx, &mut w, &b, next, id, &lookup).map_err(|e| format!("block {next}: {e}"))?;
                        n += b.txs.len();
                        h = next;
                    }
                    Ok(())
                })();
                // the reader stops at its next block (the channel is dropped with this scope)
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                drop(rx_b);
                r
            })?;
            me.buffer_flush(&mut w)?;
            if h > done {
                // the disk may go only as far as the RAM layer reaches (each of its keys holds the value of its top);
                // beyond it the layer goes first and is built again afterwards
                if layered && parts.layer_top(part).is_some_and(|t| h > t) {
                    parts.set_layer(part, None);
                }
                w.commit().map_err(|e| e.to_string())?;
            }
            Ok((h, n))
        };
        let result = piece();
        if result.is_err() {
            me.buffer_drop();
        }
        match result {
            Ok((top, _)) if top == done => view.wait_for_blocks(Duration::from_secs(2)),
            Ok((top, n)) => {
                report(top);
                view.index_error(label, None);
                if last_say.elapsed() > Duration::from_secs(60) || top == target && top - done > 1000 {
                    say(&format!("block {top} of {target}: {n} transactions in {:.1} s, {:.0} s since start, {} MB on disk", t0.elapsed().as_secs_f32(), t_all.elapsed().as_secs_f32(), env.size_on_disk() >> 20));
                    last_say = Instant::now();
                }
            }
            Err(e) => again(format!("stopped at block {}: {e}", done + 1)),
        }
    }
    say("stopped");
}

/// One block into a part: the inscriptions with the amounts of the coin index's log, the others with their own
fn connect(me: &OrdSink, part: Part, idx: &Index, w: &mut RwTxn, b: &Block, h: u32, id: [u8; 32], lookup: chaind_ord::index::updater::Lookup) -> Result<(), String> {
    if part == Part::Inscriptions {
        let spent = spent_of(idx, b, h)?;
        return me.connect_coins(w, b, h, id, &spent);
    }
    me.connect_own(w, b, h, id, lookup)
}

/// The RAM layer of inscriptions or runes (user 2026-12-11: Ord up to the tip): blocks done+1 ..= top, entered with the
/// same code as on disk into a write transaction that is never committed (the inscriptions' amounts from the coin
/// index's log, as on disk). Returns the transactions it took in (0: no blocks above the disk,
/// no layer), or None when the chain moved while it was built (nothing changed, build it again).
#[allow(clippy::too_many_arguments)]
fn build_layer(view: &ChainView, parts: &OrdParts, part: Part, me: &OrdSink, idx: &Index, done: u32, top: u32, lookup: chaind_ord::index::updater::Lookup) -> Result<Option<usize>, String> {
    if top <= done {
        parts.set_layer(part, None);
        return Ok(Some(0));
    }
    let (env, _) = me.db()?;
    let mut w = env.write_txn_lane(lane(part)).map_err(|e| e.to_string())?;
    let (mut ids, mut n) = (Vec::new(), 0usize);
    for h in done + 1..=top {
        let (Some(id), Some(raw)) = (view.id_at(h), view.block(h)) else { return Ok(None) };
        let b = Block::parse_with(&raw, &view.params.format).map_err(|e| format!("block {h} does not parse: {e}"))?;
        connect(me, part, idx, &mut w, &b, h, id.0, lookup).map_err(|e| format!("block {h}: {e}"))?;
        ids.push(id.0);
        n += b.txs.len();
    }
    // the chain may have moved while it was built: a layer only of blocks that are still the best chain's
    if view.id_at(top).map(|x| x.0) != ids.last().copied() {
        return Ok(None);
    }
    let layer = w.into_layer().map_err(|e| e.to_string())?;
    parts.set_layer(part, Some(Arc::new(OrdLayer { layer, settled: done, top, ids })));
    Ok(Some(n))
}

/// The thread of one protocol: it follows Ord on disk, a chunk per write
fn run_protocol(view: ChainView, parts: Arc<OrdParts>, n: usize) {
    let Some(p) = parts.protos.get(n).cloned() else { return };
    give_way();
    let label = p.name();
    let say = |s: &str| chaind_core::log::log(&view.chain, &format!("{label}: {s}"));
    let blocks = ViewBlocks(&view);
    let Ok((env, _)) = p.db().map(|(e, d)| (e.clone(), d)) else { return };
    say("starts");
    let mut last_say = Instant::now();
    while !view.stopping() {
        let t0 = Instant::now();
        let step = || -> Result<bool, String> {
            let mut w = env.write_txn_lane(PROTO_LANE + n).map_err(|e| e.to_string())?;
            let more = p.pending_work(&mut w, &blocks, 0)?;
            if w.bytes() > 0 {
                // BRC2.0: the EVM's state before the table's (a crash in between: it is ahead, taken back at start)
                p.prog_commit()?;
            }
            w.commit().map_err(|e| e.to_string())?;
            Ok(more)
        };
        match step() {
            Ok(more) => {
                view.index_error(label, None);
                if let Ok(Some(d)) = env.read_txn().map_err(|e| e.to_string()).and_then(|r| p.stored_done(&r)) {
                    // they follow Ord on disk, which stays LAG blocks behind the tip (its RAM layer): the monitor
                    // counts them done at blocks - LAG (2026-12-15: tBTC showed 100 % without done)
                    view.index_at(label, d, chaind_ord::index::LAG);
                    if more && last_say.elapsed() > Duration::from_secs(60) {
                        say(&format!("block {d}: last step {:.1} s", t0.elapsed().as_secs_f32()));
                        last_say = Instant::now();
                    }
                }
                if !more {
                    view.wait_for_blocks(Duration::from_secs(2));
                }
            }
            Err(e) => {
                view.index_error(label, Some(e.clone()));
                say(&format!("{e}; again in a minute"));
                view.wait_for_blocks(Duration::from_secs(60));
            }
        }
    }
    say("stopped");
}
