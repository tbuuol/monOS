//! Getting a pack: which blocks belong to these heights (the word of at least MIN_AGREE arcades), and the blocks
//! themselves, in parts from all arcades that share the chain at once, every block checked. A pack lives in memory only.

use crate::check;
use crate::mesh::{Arcades, Call, Sharer};
use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Blocks in a pack
pub const PACK: u32 = 1000;
/// So many arcades must name the same block at every height
pub const MIN_AGREE: usize = 3;
/// Calls in one question (the arcades take 500)
const CALLS: u32 = 500;
/// A part of a pack is about this much, raw (an arcade answers with at most 32 MB, and hex is twice as long)
const PART_BYTES: usize = 2 << 20;
/// and never more blocks: a fast arcade then takes many parts, a slow one holds up only a few blocks
const PART_MOST: usize = 50;
/// Parts one arcade works on at once: while one travels it reads the next
const AT_ONCE: usize = 2;
/// Packs of small blocks are fetched so many at once: there the time goes into waiting for answers, not into bytes
const AHEAD: usize = 2;
/// and as many as fit into this much, raw (what is not written yet is in memory only)
const AHEAD_BYTES: u64 = 40 << 20;
/// When enough arcades agree, the others still have this long to contradict
const GRACE: Duration = Duration::from_millis(1500);
/// A part that takes longer is asked of another arcade too, once nothing else is left to ask
const SLOW: Duration = Duration::from_millis(1500);
/// Below the newest blocks arcades may differ for a moment without being wrong
const FRESH: u32 = 6;
/// An arcade that says it is busy is well, only full for the moment: asked again after this, so many times
const BUSY: Duration = Duration::from_secs(2);
const BUSY_TRIES: usize = 6;
const FAILS: u32 = 3;
const REST: Duration = Duration::from_secs(60);
const REST_LIED: Duration = Duration::from_secs(600);

/// A borrowed chain and what we know about the arcades that share it
pub struct Lender {
    pub net: &'static str,
    pub params: &'static ChainParams,
    pub arcades: Arc<dyn Arcades>,
    pub stop: Arc<AtomicBool>,
    peers: Mutex<Peers>,
    /// raw bytes of an average block of the last pack
    avg: AtomicU64,
    /// raw bytes fetched since the start
    pub bytes: AtomicU64,
    grace: Duration,
    slow: Duration,
    busy: Duration,
}

#[derive(Default)]
struct Peers {
    /// against the majority: not asked for this chain until they agree with it again
    out: HashSet<String>,
    fails: HashMap<String, u32>,
    rest: HashMap<String, Instant>,
}

pub struct Agreed {
    pub ids: Vec<Hash256>,
    /// the fewest arcades that named the same block at a height, and how many answered
    pub agree: usize,
    pub of: usize,
}

pub struct Pack {
    pub from: u32,
    /// the agreed block under the pack
    pub below: Hash256,
    pub blocks: Vec<(Block, usize)>,
    pub agree: usize,
    pub of: usize,
}

impl Lender {
    pub fn new(net: &'static str, params: &'static ChainParams, arcades: Arc<dyn Arcades>, stop: Arc<AtomicBool>) -> Arc<Lender> {
        Arc::new(Lender { net, params, arcades, stop, peers: Default::default(), avg: AtomicU64::new(20_000), bytes: 0.into(), grace: GRACE, slow: SLOW, busy: BUSY })
    }

    #[cfg(test)]
    pub fn quick(net: &'static str, params: &'static ChainParams, arcades: Arc<dyn Arcades>) -> Arc<Lender> {
        let l = Lender::new(net, params, arcades, Default::default());
        let mut l = Arc::into_inner(l).unwrap();
        (l.grace, l.slow, l.busy) = (Duration::from_millis(150), Duration::from_millis(100), Duration::from_millis(20));
        Arc::new(l)
    }

    fn say(&self, s: &str) {
        chaind_core::log::log(self.net, s);
    }

    /// Who may be asked now
    pub fn sharers(&self) -> Vec<Sharer> {
        let g = self.peers.lock().unwrap();
        self.arcades.sharers(self.net).into_iter().filter(|s| !g.out.contains(&s.peer) && g.rest.get(&s.peer).is_none_or(|t| *t <= Instant::now())).collect()
    }

    /// The height at least MIN_AGREE arcades have reached; None: fewer than that share the chain
    pub fn top(&self) -> Option<u32> {
        let mut v: Vec<u32> = self.sharers().iter().map(|s| s.height).collect();
        v.sort_unstable_by(|a, b| b.cmp(a));
        v.get(MIN_AGREE - 1).copied()
    }

    fn good(&self, peer: &str) {
        self.peers.lock().unwrap().fails.remove(peer);
    }

    fn failed(&self, peer: &str, why: &str) {
        let mut g = self.peers.lock().unwrap();
        let n = g.fails.entry(peer.into()).or_default();
        *n += 1;
        if *n >= FAILS {
            g.fails.remove(peer);
            g.rest.insert(peer.into(), Instant::now() + REST);
            drop(g);
            self.say(&format!("{} does not answer well ({why}): not asked for {} s", short(peer), REST.as_secs()));
        }
    }

    fn lied(&self, peer: &str, why: &str) {
        self.peers.lock().unwrap().rest.insert(peer.into(), Instant::now() + REST_LIED);
        self.say(&format!("wrong answer from {}: {why}; not asked for {} min", short(peer), REST_LIED.as_secs() / 60));
    }

    /// So many packs may be on their way at once
    pub fn ahead(&self) -> usize {
        ((AHEAD_BYTES / (self.avg.load(Ordering::Relaxed).max(1) * PACK as u64)) as usize).clamp(1, AHEAD)
    }

    /// One question; an arcade that is busy is given a moment
    fn ask(&self, peer: &str, calls: &[Call]) -> Result<Vec<Value>, String> {
        let mut tries = 1;
        loop {
            match self.arcades.ask(peer, self.net, calls) {
                Err(e) if e == "busy" && tries < BUSY_TRIES && !self.stop.load(Ordering::Relaxed) => {
                    tries += 1;
                    std::thread::sleep(self.busy);
                }
                r => return r,
            }
        }
    }

    /// `calls` in questions of at most CALLS, one after the other
    fn ask_all(&self, peer: &str, calls: &[Call]) -> Result<Vec<Value>, String> {
        let mut v = Vec::with_capacity(calls.len());
        for c in calls.chunks(CALLS as usize) {
            v.extend(self.ask(peer, c)?);
        }
        Ok(v)
    }

    /// The blocks at the heights lo..=hi by majority: at least MIN_AGREE arcades name the same one, and more than half of
    /// those that name any. Ends before the first height that has no such block; an error if already `lo` has none.
    pub fn agree(self: &Arc<Self>, lo: u32, hi: u32) -> Result<Agreed, String> {
        let mut v = self.votes(lo, hi)?;
        v.enough(self)?;
        v.wait(self, self.grace)?;
        self.judge(&v)
    }

    /// Ask every arcade that shares the chain for its ids at lo..=hi, all at once
    fn votes(self: &Arc<Self>, lo: u32, hi: u32) -> Result<Votes, String> {
        let peers = self.sharers();
        if peers.len() < MIN_AGREE {
            return Err(format!("only {} of the {MIN_AGREE} arcades needed share this chain", peers.len()));
        }
        let (tx, rx) = mpsc::channel();
        for s in &peers {
            let (me, tx, peer) = (self.clone(), tx.clone(), s.peer.clone());
            std::thread::spawn(move || {
                let calls: Vec<Call> = (lo..=hi).map(|h| ("getblockhash", json!([h]))).collect();
                let r = me.ask_all(&peer, &calls).map(|v| v.iter().map(|a| Hash256::from_hex(a["r"].as_str()?).ok()).collect::<Vec<_>>());
                let _ = tx.send((peer, r));
            });
        }
        Ok(Votes { lo, n: (hi - lo + 1) as usize, rx, got: BTreeMap::new(), open: peers.len() })
    }

    /// The majority of what has come
    fn judge(&self, v: &Votes) -> Result<Agreed, String> {
        let (lo, got) = (v.lo, &v.got);
        let top = self.top().unwrap_or(lo + v.n as u32);
        let (ids, agree) = majority(got, v.n);
        // who names another block where the chain is settled is not asked for it any more
        for (p, v) in got {
            if let Some(i) = (0..ids.len()).find(|i| lo + *i as u32 + FRESH <= top && v[*i].is_some_and(|x| x != ids[*i])) {
                self.peers.lock().unwrap().out.insert(p.clone());
                self.say(&format!("{} names another block at {} than {agree} others: not asked for this chain any more", short(p), lo + i as u32));
            }
        }
        if ids.is_empty() {
            return Err(format!("no block at {lo} that {MIN_AGREE} arcades agree on ({} answered)", got.len()));
        }
        Ok(Agreed { ids, agree, of: got.len() })
    }

    /// Those against the majority are asked again at a block we hold: who names it is back
    pub fn try_out_again(&self, height: u32, id: &Hash256) {
        let linked: HashSet<String> = self.arcades.sharers(self.net).into_iter().map(|s| s.peer).collect();
        let out: Vec<String> = self.peers.lock().unwrap().out.iter().filter(|p| linked.contains(*p)).cloned().collect();
        for p in out {
            let a = self.arcades.ask(&p, self.net, &[("getblockhash", json!([height]))]);
            if a.is_ok_and(|a| a[0]["r"].as_str().and_then(|s| Hash256::from_hex(s).ok()) == Some(*id)) {
                self.peers.lock().unwrap().out.remove(&p);
                self.say(&format!("{} agrees again at {height}", short(&p)));
            }
        }
    }

    /// The blocks at the heights from..=to, and what they stand on. They are fetched as soon as enough arcades agree;
    /// what the slower ones say meanwhile still counts, for the whole pack is compared once more when it is here.
    pub fn pack(self: &Arc<Self>, from: u32, to: u32) -> Result<Pack, String> {
        let mut v = self.votes(from - 1, to)?;
        v.enough(self)?;
        let first = self.judge(&v)?.ids;
        let t = Instant::now();
        let blocks = if first.len() > 1 { self.blocks(&first[1..])? } else { Vec::new() };
        v.wait(self, self.grace.saturating_sub(t.elapsed()))?;
        let a = self.judge(&v)?;
        if !a.ids.starts_with(&first) {
            return Err(format!("the pack from {from} is not what most arcades name: thrown away"));
        }
        Ok(Pack { from, below: first[0], blocks, agree: a.agree, of: a.of })
    }

    fn blocks(self: &Arc<Self>, ids: &[Hash256]) -> Result<Vec<(Block, usize)>, String> {
        let part = (PART_BYTES / self.avg.load(Ordering::Relaxed).max(1) as usize).clamp(1, PART_MOST);
        let job = Arc::new(Job {
            ids: ids.to_vec(),
            q: Mutex::new(Q { todo: (0..ids.len()).step_by(part).map(|a| (a, (a + part).min(ids.len()))).collect(), got: ids.iter().map(|_| None).collect(), missing: ids.len(), ..Default::default() }),
            cv: Condvar::new(),
        });
        let peers = self.sharers();
        job.q.lock().unwrap().workers = peers.len() * AT_ONCE;
        for s in &peers {
            for _ in 0..AT_ONCE {
                let (me, job, peer) = (self.clone(), job.clone(), s.peer.clone());
                std::thread::spawn(move || me.work(&job, &peer));
            }
        }
        let mut q = job.q.lock().unwrap();
        while q.missing > 0 && q.workers > 0 && !self.stop.load(Ordering::Relaxed) {
            q = job.cv.wait_timeout(q, Duration::from_millis(500)).unwrap().0;
        }
        q.over = true;
        job.cv.notify_all();
        if q.missing > 0 {
            return Err(format!("{} of {} blocks did not come ({})", q.missing, ids.len(), q.why));
        }
        let blocks: Vec<(Block, usize)> = std::mem::take(&mut q.got).into_iter().flatten().collect();
        let raw: usize = blocks.iter().map(|b| b.1).sum();
        self.bytes.fetch_add(raw as u64, Ordering::Relaxed);
        self.avg.store((raw / blocks.len().max(1)) as u64, Ordering::Relaxed);
        Ok(blocks)
    }

    /// One of the hands of an arcade: takes parts until the pack is whole
    fn work(&self, job: &Job, peer: &str) {
        while let Some((n, a, b)) = job.take(peer, self.slow) {
            let calls: Vec<Call> = job.ids[a..b].iter().map(|id| ("getblock", json!([id.to_hex(), 0]))).collect();
            let r = self.ask(peer, &calls);
            let mut wrong = None;
            let mut made = Vec::new();
            let why = match r {
                Ok(v) => v.iter().zip(&job.ids[a..b]).enumerate().find_map(|(i, (x, id))| {
                    let Some(raw) = x["r"].as_str().and_then(|s| hex::decode(s).ok()) else {
                        return Some(format!("no block {}: {}", id.to_hex(), x["e"]));
                    };
                    match check::block(self.params, &raw, id) {
                        Ok(k) => {
                            made.push((a + i, (k, raw.len())));
                            None
                        }
                        Err(e) => {
                            wrong = Some(format!("block {}: {e}", id.to_hex()));
                            wrong.clone()
                        }
                    }
                }),
                Err(e) => Some(e),
            };
            job.put(n, made, why.as_deref());
            match (wrong, why) {
                (Some(w), _) => {
                    self.lied(peer, &w);
                    break;
                }
                // our question was too big, not the arcade at fault: it comes again in halves
                (_, Some(e)) if e.contains("too large") && b - a > 1 => {}
                (_, Some(e)) => {
                    self.failed(peer, &e);
                    if !self.sharers().iter().any(|s| s.peer == peer) {
                        break;
                    }
                    std::thread::sleep(self.slow / 5);
                }
                _ => self.good(peer),
            }
        }
        let mut q = job.q.lock().unwrap();
        q.workers -= 1;
        job.cv.notify_all();
    }

    /// The raw block at a height far or near, for a transaction somebody wants to see: fetched again and checked
    pub fn block_at(self: &Arc<Self>, height: u32) -> Result<Vec<u8>, String> {
        let id = self.agree(height, height)?.ids[0];
        let mut why = "nobody was asked".to_string();
        for s in self.sharers() {
            match self.ask(&s.peer, &[("getblock", json!([id.to_hex(), 0]))]) {
                Ok(v) => match v[0]["r"].as_str().and_then(|x| hex::decode(x).ok()) {
                    Some(raw) => match check::block(self.params, &raw, &id) {
                        Ok(_) => return Ok(raw),
                        Err(e) => {
                            self.lied(&s.peer, &e);
                            why = e;
                        }
                    },
                    None => why = v[0]["e"].to_string(),
                },
                Err(e) => why = e,
            }
        }
        Err(format!("block {height} did not come ({why})"))
    }
}

/// What the arcades say about the ids at some heights, as it comes in
struct Votes {
    lo: u32,
    n: usize,
    rx: mpsc::Receiver<(String, Result<Vec<Option<Hash256>>, String>)>,
    got: BTreeMap<String, Vec<Option<Hash256>>>,
    /// asked and not answered yet
    open: usize,
}

impl Votes {
    /// One more answer; false: none came for now
    fn next(&mut self, l: &Lender, wait: Duration) -> bool {
        let Ok((p, r)) = self.rx.recv_timeout(wait) else { return false };
        self.open -= 1;
        match r {
            Ok(v) => {
                l.good(&p);
                self.got.insert(p, v);
            }
            Err(e) => l.failed(&p, &e),
        }
        true
    }

    /// Until enough arcades agree on all heights, or all have answered
    fn enough(&mut self, l: &Lender) -> Result<(), String> {
        while self.open > 0 {
            if l.stop.load(Ordering::Relaxed) {
                return Err("stopping".into());
            }
            if self.next(l, Duration::from_millis(100)) && self.got.len() >= MIN_AGREE && majority(&self.got, self.n).0.len() == self.n {
                break;
            }
        }
        Ok(())
    }

    /// What is there already, and what comes within `d`
    fn wait(&mut self, l: &Lender, d: Duration) -> Result<(), String> {
        let t = Instant::now();
        while self.open > 0 {
            if l.stop.load(Ordering::Relaxed) {
                return Err("stopping".into());
            }
            if !self.next(l, d.saturating_sub(t.elapsed()).min(Duration::from_millis(100))) && t.elapsed() >= d {
                break;
            }
        }
        Ok(())
    }
}

pub fn short(peer: &str) -> &str {
    peer.get(..12).unwrap_or(peer)
}

/// The agreed ids from the first height on, and the fewest votes among them
fn majority(got: &BTreeMap<String, Vec<Option<Hash256>>>, n: usize) -> (Vec<Hash256>, usize) {
    let (mut ids, mut least) = (Vec::with_capacity(n), usize::MAX);
    for i in 0..n {
        let votes: Vec<Hash256> = got.values().filter_map(|v| v[i]).collect();
        let best = votes.iter().map(|x| (votes.iter().filter(|y| *y == x).count(), *x)).max_by_key(|x| x.0);
        match best {
            Some((c, id)) if c >= MIN_AGREE && 2 * c > votes.len() => {
                ids.push(id);
                least = least.min(c);
            }
            _ => break,
        }
    }
    let least = if ids.is_empty() { 0 } else { least };
    (ids, least)
}

/// A pack being fetched
struct Job {
    ids: Vec<Hash256>,
    q: Mutex<Q>,
    cv: Condvar,
}

#[derive(Default)]
struct Q {
    todo: VecDeque<(usize, usize)>,
    doing: Vec<Doing>,
    next: u64,
    got: Vec<Option<(Block, usize)>>,
    missing: usize,
    workers: usize,
    over: bool,
    why: String,
}

struct Doing {
    n: u64,
    part: (usize, usize),
    since: Instant,
    peer: String,
    twice: bool,
}

impl Job {
    /// The next part for `peer`; once all are given out, one that another arcade takes long for. None: nothing more to do
    fn take(&self, peer: &str, slow: Duration) -> Option<(u64, usize, usize)> {
        let mut q = self.q.lock().unwrap();
        loop {
            if q.over || q.missing == 0 {
                return None;
            }
            let part = q.todo.pop_front().map(|p| (p, false)).or_else(|| {
                let d = q.doing.iter_mut().find(|d| !d.twice && d.peer != peer && d.since.elapsed() > slow)?;
                d.twice = true;
                Some((d.part, true))
            });
            if let Some((part, twice)) = part {
                q.next += 1;
                let n = q.next;
                q.doing.push(Doing { n, part, since: Instant::now(), peer: peer.into(), twice });
                return Some((n, part.0, part.1));
            }
            q = self.cv.wait_timeout(q, slow / 5).unwrap().0;
        }
    }

    /// What came of part `n`; what is still missing of it is given out again, unless another arcade is at it
    fn put(&self, n: u64, made: Vec<(usize, (Block, usize))>, why: Option<&str>) {
        let mut q = self.q.lock().unwrap();
        if q.over {
            return;
        }
        for (i, b) in made {
            if q.got[i].is_none() {
                q.got[i] = Some(b);
                q.missing -= 1;
            }
        }
        if let Some(at) = q.doing.iter().position(|d| d.n == n) {
            let (a, b) = q.doing.swap_remove(at).part;
            if let Some(w) = why {
                q.why = w.into();
                let first = (a..b).find(|i| q.got[*i].is_none());
                if let Some(a) = first.filter(|_| !q.doing.iter().any(|d| d.part.0 <= a && b <= d.part.1)) {
                    let mid = if w.contains("too large") && b - a > 1 { a + (b - a) / 2 } else { b };
                    q.todo.push_front((a, mid));
                    if mid < b {
                        q.todo.push_front((mid, b));
                    }
                }
            }
        }
        self.cv.notify_all();
    }
}
