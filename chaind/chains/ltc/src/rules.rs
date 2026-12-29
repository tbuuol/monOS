//! The rules of a new block that need the coins it spends (amounts, signatures, sizes, what the coinbase takes) on a chain
//! whose parameters know them but do not enforce them (`enforced: false`: Litecoin, Bitcoin and their testnets). There the
//! work behind a block was all that spoke for it. What to do says the chain's conf, `rules=`, as `stake=` does:
//!
//!   (no word), off  they are not checked
//!   check           every new block is checked, on a thread of its own that never holds the index up; what breaks a rule is
//!                   only written into the log
//!   live            a block that breaks a rule does not go into the index and its branch is dropped, as on Kotia
//!
//! First `check`, for about two weeks; `live` when none of them was a false alarm (user 2026-12-26): a false alarm in `live`
//! stops the chain here.

use crate::index::mtp;
use arcade_chain::Block;
use chaind_core::consensus::{self, Spent};
use chaind_core::mempool::Coin;
use chaind_core::ChainView;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// So many bytes of blocks wait for the thread at most (some hours of blocks, all of them there at once after a stop). What is
/// more goes by unchecked and is counted: the index does not wait.
const WAITING: u64 = 32 << 20;
/// How often the log says how many were checked
const SAY: Duration = Duration::from_secs(24 * 3600);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Check,
    Live,
}

impl Mode {
    pub fn from_conf(v: Option<&str>) -> Result<Option<Mode>, String> {
        match v.unwrap_or("off") {
            "off" => Ok(None),
            "check" => Ok(Some(Mode::Check)),
            "live" => Ok(Some(Mode::Live)),
            x => Err(format!("rules={x}: off, check or live")),
        }
    }
}

/// The coins each transaction of a block spends, as the checks want them
pub fn spent(coins: &[Vec<Coin>]) -> Vec<Vec<Spent<'_>>> {
    coins.iter().map(|v| v.iter().map(|c| Spent { value: c.value, script: &c.script, height: c.height, coinbase: c.coinbase, pegout: c.pegout }).collect()).collect()
}

type Job = (u32, Arc<Block>, Vec<Vec<Coin>>);

fn size(b: &Block) -> u64 {
    b.txs.iter().map(|t| t.raw.len() as u64).sum()
}

#[derive(Default)]
struct Counts {
    /// bytes of the blocks that wait
    waiting: AtomicU64,
    /// blocks that went by
    missed: AtomicU32,
}

/// `rules=check`: the thread that checks what the index has taken
pub struct Report {
    to: Sender<Job>,
    counts: Arc<Counts>,
    thread: std::thread::JoinHandle<()>,
}

impl Report {
    pub fn start(view: ChainView) -> std::io::Result<Report> {
        let (to, from) = channel();
        let counts = Arc::new(Counts::default());
        let c = counts.clone();
        let thread = std::thread::Builder::new().name(format!("{}-rules", view.chain)).spawn(move || {
            // (the signatures of a Bitcoin block take seconds: the index and the peers go first)
            chaind_core::module::nice_thread(10);
            let say = |s: &str| chaind_core::log::log(&view.chain, &format!("rules: {s}"));
            say("every new block is checked beside the index; what breaks a rule is only reported (rules=check)");
            watch(&view, from, &c, SAY, &say);
        })?;
        Ok(Report { to, counts, thread })
    }

    /// The index has taken this block, spending these coins (None: they were not kept, it goes by)
    pub fn block(&self, height: u32, b: Arc<Block>, coins: Option<Vec<Vec<Coin>>>) {
        let bytes = size(&b);
        match coins {
            Some(c) if self.counts.waiting.fetch_add(bytes, Ordering::SeqCst) + bytes <= WAITING => {
                let _ = self.to.send((height, b, c));
            }
            c => {
                if c.is_some() {
                    self.counts.waiting.fetch_sub(bytes, Ordering::SeqCst);
                }
                self.counts.missed.fetch_add(1, Ordering::SeqCst);
            }
        }
    }

    pub fn end(self) {
        drop(self.to);
        let _ = self.thread.join();
    }
}

fn watch(view: &ChainView, from: Receiver<Job>, counts: &Counts, every: Duration, say: &dyn Fn(&str)) {
    let (mut n, mut broke, mut said) = (0u32, 0u32, Instant::now());
    for (h, b, coins) in from {
        if view.stopping() {
            return;
        }
        let r = consensus::check_all(view.params, &b, h, &spent(&coins), &|x| mtp(view, x), 1);
        counts.waiting.fetch_sub(size(&b), Ordering::SeqCst);
        // a reorg took it back meanwhile: the headers under it may be others now, what was found says nothing
        if view.id_at(h) != Some(b.id) {
            continue;
        }
        n += 1;
        if let Err(e) = r {
            broke += 1;
            say(&format!("block {h} {} breaks a rule (only reported): tx {}: {}", b.id.to_hex(), e.tx.to_hex(), e.why));
        }
        if said.elapsed() >= every {
            say(&format!("{n} blocks checked since the start, {broke} of them break a rule; {} went by unchecked", counts.missed.load(Ordering::SeqCst)));
            said = Instant::now();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::LITECOIN_TEST;
    use arcade_chain::{Hash256, Header, Tx};
    use chaind_core::module::Progress;
    use chaind_core::ram::Pool;
    use chaind_core::store::ChainStore;

    #[test]
    fn the_word_in_the_conf() {
        for (w, want) in [(None, Ok(None)), (Some("off"), Ok(None)), (Some("check"), Ok(Some(Mode::Check))), (Some("live"), Ok(Some(Mode::Live)))] {
            assert_eq!(Mode::from_conf(w), want);
        }
        assert!(Mode::from_conf(Some("on")).unwrap_err().contains("off, check or live"));
    }

    fn tx(ins: &[(u8, Vec<u8>)], outs: &[u64]) -> Tx {
        let ins: Vec<u8> = ins.iter().flat_map(|(k, s)| [&[*k; 32][..], &[0; 4], &[s.len() as u8], s, &[0xff; 4]].concat()).collect();
        let n = (ins.len() / 41) as u8;
        let outs: Vec<u8> = outs.iter().flat_map(|v| [&v.to_le_bytes()[..], &[1, 0x51]].concat()).collect();
        Tx::parse(&[&[1, 0, 0, 0, n][..], &ins, &[(outs.len() / 10) as u8], &outs, &[0; 4]].concat()).unwrap()
    }

    fn coin(value: u64, script: &[u8]) -> Coin {
        Coin { value, height: 1, coinbase: false, pegout: false, script: script.to_vec() }
    }

    /// What is wrong is said with its block, transaction and reason; what a reorg has taken back is not
    #[test]
    fn what_breaks_a_rule_is_said_and_nothing_else() {
        let d = std::env::temp_dir().join(format!("chaind-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let pool = Arc::new(Pool::new(1 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(chaind_core::mempool::Mempool::new("t", pool.clone(), 1000)));
        let view = ChainView { chain: "t".into(), params: &LITECOIN_TEST, dir: d.clone(), store: Arc::new(ChainStore::open(&d).unwrap()), progress: Arc::new(Progress::default()), mem: pool, mempool, blocks_out: Default::default() };
        view.progress.htip.store(100, Ordering::SeqCst);
        let mut coinbase = tx(&[(0, vec![1, 60])], &[5_000_000_000]);
        coinbase.inputs[0].prevout.vout = u32::MAX;
        let block = |h: u32, txs: Vec<Tx>, there: bool| {
            let header = Header { version: 1, prev: Hash256::ZERO, merkle_root: Hash256::ZERO, time: h, bits: 0, nonce: h };
            let id = Hash256([h as u8; 32]);
            view.store.put_header(h, &if there { id } else { Hash256([99; 32]) }, &header).unwrap();
            (h, Arc::new(Block { header, id, auxpow: None, txs: [vec![coinbase.clone()], txs].concat(), sig: None, extra: Vec::new() }))
        };
        // (Litecoin's testnet: P2SH and nothing more this low)
        let fine = tx(&[(1, vec![])], &[900]);
        let more = tx(&[(2, vec![])], &[1_001]);
        let unsigned = tx(&[(3, vec![])], &[900]);
        let jobs = [
            (block(50, vec![fine.clone()], true), vec![vec![], vec![coin(1_000, &[0x51])]]),
            (block(51, vec![fine.clone(), more.clone()], true), vec![vec![], vec![coin(1_000, &[0x51])], vec![coin(1_000, &[0x51])]]),
            (block(52, vec![unsigned.clone()], true), vec![vec![], vec![coin(1_000, &[0x00])]]),
            (block(53, vec![more.clone()], false), vec![vec![], vec![coin(1_000, &[0x51])]]),
        ];
        let (to, from) = channel();
        let counts = Counts { waiting: jobs.iter().map(|j| size(&j.0 .1)).sum::<u64>().into(), missed: 7.into() };
        for ((h, b), c) in jobs {
            to.send((h, b, c)).unwrap();
        }
        drop(to);
        let said = std::sync::Mutex::new(Vec::new());
        watch(&view, from, &counts, Duration::ZERO, &|s: &str| said.lock().unwrap().push(s.to_string()));
        let said = said.into_inner().unwrap();
        assert_eq!((said.len(), counts.waiting.into_inner()), (5, 0), "{said:#?}");
        assert_eq!(said[0], "1 blocks checked since the start, 0 of them break a rule; 7 went by unchecked");
        assert!(said[1].starts_with(&format!("block 51 {} breaks a rule (only reported): tx {}: ", "33".repeat(32), more.txid.to_hex())) && said[1].ends_with("(bad-txns-in-belowout)"), "{}", said[1]);
        assert!(said[3].contains(&unsigned.txid.to_hex()) && said[3].contains("script check failed"), "{}", said[3]);
        assert!(said[4].starts_with("3 blocks checked since the start, 2 of them"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A thread that is behind never holds the index up: what is too much goes by, and is counted
    #[test]
    fn too_much_at_once_goes_by() {
        let (to, from) = channel();
        let r = Report { to, counts: Default::default(), thread: std::thread::spawn(|| {}) };
        let mut t = tx(&[(1, vec![])], &[900]);
        t.raw = vec![0; 15 << 20];
        let b = Arc::new(Block { header: Header { version: 1, prev: Hash256::ZERO, merkle_root: Hash256::ZERO, time: 0, bits: 0, nonce: 0 }, id: Hash256::ZERO, auxpow: None, txs: vec![t], sig: None, extra: vec![] });
        for h in 0..5 {
            r.block(h, b.clone(), (h != 1).then(Vec::new));
        }
        let (waiting, missed) = (r.counts.waiting.load(Ordering::SeqCst), r.counts.missed.load(Ordering::SeqCst));
        assert_eq!((waiting, missed), (30 << 20, 3), "two wait; one came without its coins, two were too much");
        assert_eq!(from.try_iter().map(|j| j.0).collect::<Vec<_>>(), [0, 2]);
        r.end();
    }

    /// A whole run of the index over a chain whose rules are known but not enforced: block 103 pays out more than it spends.
    /// Without a word and with `check` the index takes it, with `live` it stops before it and names it to the core; what lies
    /// under the height at which the chain went Live is history and not looked at
    #[test]
    fn off_and_check_take_a_broken_block_and_live_does_not() {
        let mut p = arcade_chain::params::LITECOIN_REGTEST.clone();
        p.value_rules.as_mut().unwrap().enforced = false;
        p.block_rules.as_mut().unwrap().enforced = false;
        let p: &'static arcade_chain::params::ChainParams = Box::leak(Box::new(p));
        let d = std::env::temp_dir().join(format!("chaind-rules-run-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let store = Arc::new(ChainStore::open(&d).unwrap());
        let mut parent = p.genesis_header().unwrap();
        store.put_header(0, &p.genesis_hash(), &parent).unwrap();
        let mut first = None;
        for h in 1..=104u32 {
            let push = match h { 1..=16 => vec![0x50 + h as u8], _ => vec![1, h as u8] };
            let mut txs = vec![tx(&[(0, [push, vec![0]].concat())], &[5_000_000_000])];
            txs[0].inputs[0].prevout.vout = u32::MAX;
            txs[0] = Tx::parse(&txs[0].encode_legacy()).unwrap();
            first.get_or_insert(txs[0].txid);
            if h == 103 {
                let mut t = tx(&[(1, vec![])], &[5_000_000_001]);
                t.inputs[0].prevout.txid = first.unwrap();
                txs.push(Tx::parse(&t.encode_legacy()).unwrap());
            }
            let ids: Vec<Hash256> = txs.iter().map(|t| t.txid).collect();
            let head = Header { version: 0x2000_0000, prev: p.block_id(&parent), merkle_root: arcade_chain::hash::merkle_root(&ids), time: parent.time + 60, bits: 0x207f_ffff, nonce: 0 };
            store.put_header(h, &p.block_id(&head), &head).unwrap();
            store.put_block(h, &[&head.encode()[..], &[txs.len() as u8], &txs.iter().flat_map(|t| t.raw.clone()).collect::<Vec<_>>()].concat()).unwrap();
            parent = head;
        }
        for (k, (mode, live_at, takes)) in [(None, 0, true), (Some(Mode::Check), 0, true), (Some(Mode::Live), 0, false), (Some(Mode::Live), 103, true)].into_iter().enumerate() {
            let pool = Arc::new(Pool::new(1 << 30));
            let mempool = Arc::new(std::sync::Mutex::new(chaind_core::mempool::Mempool::new("t", pool.clone(), 1000)));
            let dir = d.join(k.to_string());
            let view = ChainView { chain: "t".into(), params: p, dir: dir.clone(), store: store.clone(), progress: Arc::new(Progress::default()), mem: pool, mempool, blocks_out: Default::default() };
            view.progress.htip.store(104, Ordering::SeqCst);
            view.progress.stored.store(104, Ordering::SeqCst);
            view.progress.live_at.store(live_at, Ordering::SeqCst);
            view.progress.live.store(true, Ordering::SeqCst);
            let idx = Arc::new(crate::Index::open(&dir).unwrap());
            let (v, i) = (view.clone(), idx.clone());
            let run = std::thread::spawn(move || crate::index::run_with(v, i, mode));
            let end = Instant::now() + Duration::from_secs(60);
            let mut named = None;
            while idx.indexed() < 104 && named.is_none() && Instant::now() < end {
                named = view.progress.take_unusable();
                std::thread::sleep(Duration::from_millis(5));
            }
            view.progress.stop.store(true, Ordering::SeqCst);
            view.progress.wake();
            run.join().unwrap();
            assert_eq!((idx.indexed(), named.as_ref().map(|n| n.0)), if takes { (104, None) } else { (0, Some(103)) }, "{mode:?} from {live_at}");
            assert!(named.is_none_or(|n| n.1.contains("bad-txns-in-belowout")));
        }
        let _ = std::fs::remove_dir_all(&d);
    }
}
