//! One borrowed chain from its first block to the tip: a pack of 1000 blocks comes, is checked and agreed on by at least
//! three arcades, is written, and is forgotten; the next one is fetched while it is written. At the tip a pack is as small
//! as what is new.

use crate::check;
use crate::fetch::{Lender, Pack, MIN_AGREE, PACK};
use crate::store::{Note, Store, KEEP};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

/// Blocks the index may be behind and still answer (as chaind)
const MAX_LAG: u32 = 6;
const LOOK: Duration = Duration::from_secs(2);
const AGAIN: Duration = Duration::from_secs(10);
const OUT_AGAIN: Duration = Duration::from_secs(120);

pub struct Chain {
    pub name: &'static str,
    pub lender: Arc<Lender>,
    pub store: Store,
    now: Mutex<Now>,
}

struct Now {
    state: &'static str,
    why: String,
    top: u32,
    agree: usize,
    of: usize,
    /// (when, height) after each of the last packs: the speed
    done: VecDeque<(Instant, u32)>,
}

/// Packs on their way, the next one first; each starts PACK blocks above the one before
pub type Coming = VecDeque<mpsc::Receiver<Result<Pack, String>>>;

impl Chain {
    pub fn new(name: &'static str, lender: Arc<Lender>, store: Store) -> Arc<Chain> {
        Arc::new(Chain { name, lender, store, now: Mutex::new(Now { state: "waiting", why: String::new(), top: 0, agree: 0, of: 0, done: VecDeque::new() }) })
    }

    fn say(&self, s: &str) {
        chaind_core::log::log(self.lender.net, s);
    }

    fn set(&self, state: &'static str, why: &str) {
        let mut g = self.now.lock().unwrap();
        if !why.is_empty() && g.why != why {
            self.say(&format!("{state}: {why}"));
        }
        g.state = state;
        g.why = why.into();
    }

    fn stopping(&self) -> bool {
        self.lender.stop.load(Ordering::Relaxed)
    }

    fn rest(&self, d: Duration) {
        let t = Instant::now();
        while t.elapsed() < d && !self.stopping() {
            std::thread::sleep(Duration::from_millis(100).min(d));
        }
    }

    /// `on`: the operator's switch for this chain
    pub fn run(self: Arc<Self>, on: &dyn Fn(&str) -> bool) {
        self.say(&format!("starts after block {}", self.store.idx.indexed()));
        let mut next = Coming::default();
        let mut out_at = Instant::now();
        while !self.stopping() {
            if !on(self.lender.net) {
                next.clear();
                self.set("off", "borrowing this chain is off");
                self.rest(LOOK);
                continue;
            }
            match self.step(&mut next) {
                Ok(true) => {}
                Ok(false) => self.rest(LOOK),
                Err(_) if self.stopping() => break,
                Err(e) => {
                    next.clear();
                    self.set("waiting", &e);
                    self.rest(AGAIN);
                }
            }
            if out_at.elapsed() > OUT_AGAIN {
                out_at = Instant::now();
                // a block deep enough that everybody must have it
                let h = self.store.idx.indexed();
                if let Some(n) = self.store.at(h.saturating_sub(MAX_LAG)).filter(|n| n.height > 0) {
                    self.lender.try_out_again(n.height, &n.id);
                }
            }
        }
        self.say(&format!("stopped after block {}", self.store.idx.indexed()));
    }

    /// One pack, if there is anything to do. `next`: the packs that are already on their way.
    pub fn step(self: &Arc<Self>, next: &mut Coming) -> Result<bool, String> {
        let note = self.store.note()?;
        let Some(top) = self.lender.top() else {
            next.clear();
            self.set("waiting", &format!("fewer than {MIN_AGREE} arcades share this chain"));
            return Ok(false);
        };
        self.now.lock().unwrap().top = top;
        if top <= note.height {
            next.clear();
            self.set("done", "");
            return Ok(false);
        }
        let pack = match next.pop_front() {
            Some(rx) => {
                self.set("fetching", "");
                self.wait(&rx)?
            }
            None => {
                self.set("fetching", "");
                // the speed counts from here
                self.now.lock().unwrap().done = VecDeque::from([(Instant::now(), note.height)]);
                let rx = self.fetch(note.height + 1, top);
                self.wait(&rx)?
            }
        };
        if pack.from != note.height + 1 {
            next.clear();
            return Ok(true);
        }
        if pack.below != note.id {
            next.clear();
            self.reorg(note)?;
            return Ok(true);
        }
        {
            let mut g = self.now.lock().unwrap();
            (g.agree, g.of) = (pack.agree, pack.of);
        }
        if pack.blocks.is_empty() {
            next.clear();
            self.set("waiting", &format!("the arcades do not agree on block {} yet", pack.from));
            return Ok(false);
        }
        self.set("comparing", "");
        check::links(self.lender.params, &note.id, note.bits, &pack.blocks)?;
        let end = note.height + pack.blocks.len() as u32;
        if pack.blocks.len() < PACK as usize {
            next.clear();
        }
        while next.len() < self.lender.ahead() && top > end + next.len() as u32 * PACK {
            next.push_back(self.fetch(end + 1 + next.len() as u32 * PACK, top));
        }
        self.set("writing", "");
        self.store.write(&pack.blocks, end + KEEP < top)?;
        let mut g = self.now.lock().unwrap();
        g.done.push_back((Instant::now(), end));
        while g.done.len() > 12 {
            g.done.pop_front();
        }
        Ok(true)
    }

    fn fetch(&self, from: u32, top: u32) -> mpsc::Receiver<Result<Pack, String>> {
        let (tx, rx) = mpsc::channel();
        let l = self.lender.clone();
        std::thread::spawn(move || {
            let _ = tx.send(l.pack(from, top.min(from + PACK - 1)));
        });
        rx
    }

    fn wait(&self, rx: &mpsc::Receiver<Result<Pack, String>>) -> Result<Pack, String> {
        rx.recv().unwrap_or_else(|_| Err("fetching the pack stopped".into()))
    }

    /// The arcades agree on another block than ours at the note: back to the last one that is the same
    fn reorg(&self, note: Note) -> Result<(), String> {
        let lo = note.height.saturating_sub(KEEP);
        let a = self.lender.agree(lo, note.height)?;
        let fork = (lo..=note.height).rev().filter(|h| ((h - lo) as usize) < a.ids.len()).find(|h| self.store.at(*h).is_some_and(|n| n.id == a.ids[(h - lo) as usize]));
        let Some(fork) = fork else {
            return Err(format!("the other arcades follow a chain that left ours more than {KEEP} blocks ago"));
        };
        if fork < note.height {
            self.say(&format!("reorg: taking back blocks {}..{}", fork + 1, note.height));
            self.store.back_to(fork)?;
        }
        Ok(())
    }

    /// For the monitor's tile and for whoever asks how far we are
    pub fn status(&self) -> Value {
        let h = self.store.idx.indexed();
        let (coins, tx) = self.store.bytes();
        let sharers = self.lender.sharers().len();
        let g = self.now.lock().unwrap();
        let speed = match (g.done.front(), g.done.back()) {
            (Some(a), Some(b)) if b.1 > a.1 && b.0 > a.0 => (b.1 - a.1) as f64 / (b.0 - a.0).as_secs_f64(),
            _ => 0.0,
        };
        let catching = g.top > h + PACK;
        json!({
            "name": self.name, "height": h, "top": g.top, "state": g.state, "why": g.why,
            "pct": if g.top > 0 { (1000.0 * h.min(g.top) as f64 / g.top as f64).floor() / 10.0 } else { 0.0 },
            "blocks_s": if catching { (speed * 10.0).round() / 10.0 } else { 0.0 },
            "left_s": if catching && speed > 0.0 { json!(((g.top - h) as f64 / speed).round()) } else { Value::Null },
            "agree": g.agree, "asked": g.of, "sharers": sharers, "need": MIN_AGREE,
            "coins": self.store.idx.utxo_count(), "coins_bytes": coins, "tx_bytes": tx,
            "fetched_bytes": self.lender.bytes.load(Ordering::Relaxed),
        })
    }

    /// Nothing is answered from an index that is not at the tip: no coins there would read as no money
    pub fn ready(&self) -> Result<u32, (i64, String)> {
        let (h, top) = (self.store.idx.indexed(), self.now.lock().unwrap().top);
        if h == 0 || top == 0 || h + MAX_LAG < top {
            return Err((-28, format!("still reading the chain: block {h} of {top}")));
        }
        Ok(h)
    }
}
