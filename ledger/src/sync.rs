//! Ein Faden je Kette: Bloecke vom eigenen Knoten holen, die Regeln anwenden, einem Reorg des Knotens folgen

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arcade_chain::{Block, Hash256, Tx};
use arcade_chaindb::{undo, ChainDb, Prevout, STATE};
use arcade_ledger::extract::{class_b_marker, detect_class};
use serde_json::{json, Value};

use crate::chains::{self, Chain, Kind};
use crate::node::Node;

/// Bloecke je Schreibung beim Aufholen. Die von tPEP sind klein; in einem der ARCADE-Chain koennen Megabytes an Blobs stehen
fn step_of(c: &Chain) -> u32 {
    if matches!(c.kind, Kind::Coin) { 1_000 } else { 500 }
}

const EVERY: Duration = Duration::from_secs(5);
/// In STATE, sobald alles gelesen ist (Led::whole); fresh() leert auch das
const WHOLE: &[u8] = b"whole";

pub struct Led {
    pub chain: Chain,
    pub node: Arc<Node>,
    pub db: ChainDb,
    pub live: crate::live::Live,
    /// (Hoehe des Knotens, letzter Fehler)
    seen: Mutex<(Option<u32>, Option<String>)>,
}

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

impl Led {
    pub fn open(dir: &Path, chain: Chain, node: Node) -> Result<Led, String> {
        let node = Arc::new(node);
        let n = node.clone();
        let db = ChainDb::open(&dir.join(chain.dir), chain.ixs, Box::new(move |id: &Hash256| Ok(n.txs(&[*id])?.remove(0)))).map_err(e)?;
        let have = db.store(0).read(|r| r.get(STATE, b"rules")).map_err(e)?;
        if have.as_deref() != Some(chain.rules.as_bytes()) {
            if have.is_some() {
                eprintln!("arcledger: {}: other rules than before, reading again from block {}", chain.dir, chain.start);
            }
            fresh(&db, &chain)?;
        }
        Ok(Led { chain, node, db, live: Default::default(), seen: Mutex::default() })
    }

    pub fn status(&self) -> Value {
        let (tip, error) = self.seen.lock().unwrap().clone();
        let height = self.db.height().ok().flatten();
        json!({
            "start": self.chain.start, "height": height, "tip": tip, "error": error,
            "synced": height.is_some() && height == tip && error.is_none(), "whole": self.whole(), "bytes": self.db.store(0).bytes(),
        })
    }

    /// Stand er seit dem letzten Neubeginn schon einmal auf dem obersten Block? Das ueberlebt einen Neustart: solange der
    /// Knoten danach noch schweigt (er liest selbst erst ein), ist das hier der letzte Stand und kein halber
    fn whole(&self) -> bool {
        self.db.store(0).read(|r| r.contains(STATE, WHOLE)).unwrap_or(false)
    }

    fn read_whole(&self) -> Result<(), String> {
        if self.whole() {
            return Ok(());
        }
        self.db.store(0).write(|w| w.put(STATE, WHOLE, b"1")).map_err(e)
    }

    /// Err, solange er weit hinter dem Knoten liegt: dann laese man einen alten Stand als den von heute. Hat der Knoten nach
    /// einem Start noch gar nichts gesagt, gilt der letzte ganze Stand
    pub fn ready(&self) -> Result<(), String> {
        let (tip, h) = (self.seen.lock().unwrap().0, self.db.height().map_err(e)?);
        match (h, tip) {
            (Some(h), Some(t)) if h + 20 >= t => Ok(()),
            (Some(_), None) if self.whole() => Ok(()),
            (h, t) => Err(format!("the names of {} are still being read (block {} of {})", self.chain.params.name, h.unwrap_or(0), t.unwrap_or(0))),
        }
    }

    /// Die Kennung des obersten gelesenen Blocks
    pub fn tip_id(&self) -> Result<Hash256, String> {
        let h = self.db.height().map_err(e)?.ok_or("nothing read yet")?;
        self.db.hash_at(0, h).map_err(e)?.ok_or_else(|| "nothing read yet".into())
    }

    pub fn run(&self) {
        let mut said = Instant::now();
        loop {
            let r = self.step();
            let more = matches!(r, Ok(true));
            let err = r.err();
            {
                let mut s = self.seen.lock().unwrap();
                if err.is_some() && err != s.1 {
                    eprintln!("arcledger: {}: {}", self.chain.dir, err.as_deref().unwrap_or(""));
                }
                s.1 = err;
            }
            if more && said.elapsed() > Duration::from_secs(30) {
                said = Instant::now();
                eprintln!("arcledger: {}: at block {:?} of {:?}", self.chain.dir, self.db.height().ok().flatten(), self.seen.lock().unwrap().0);
            }
            if !more {
                std::thread::sleep(EVERY);
            }
        }
    }

    /// Ein Stueck weiter; Ok(true) = es gibt noch mehr
    pub fn step(&self) -> Result<bool, String> {
        let tip = self.node.tip()?;
        self.seen.lock().unwrap().0 = Some(tip);
        self.follow(tip)?;
        let at = self.db.height().map_err(e)?;
        let from = at.map_or(self.chain.start, |h| h + 1);
        if from > tip {
            if at == Some(tip) {
                self.read_whole()?;
            }
            return Ok(false);
        }
        // Block 0 der ARCADE-Chain allein: der uebernommene Stand kommt genau danach
        let to = if from == 0 { 0 } else { tip.min(from + step_of(&self.chain) - 1) };
        let blocks = self.node.blocks(&self.chain, from, to)?;
        // die Bloecke eines Pakets muessen aufeinander folgen, auch auf unseren obersten
        let mut prev = if from > self.chain.start { self.db.hash_at(0, from - 1).map_err(e)? } else { None };
        for b in &blocks {
            if prev.is_some_and(|p| p != b.header.prev) {
                return Ok(true); // der Knoten hat inzwischen gewechselt: follow() im naechsten Schritt
            }
            prev = Some(b.id);
        }
        let prevouts = self.prevouts(&blocks)?;
        let rows: Vec<(u32, Block, Vec<Vec<Prevout>>)> = blocks.into_iter().zip(prevouts).enumerate().map(|(i, (b, p))| (from + i as u32, b, p)).collect();
        self.db.connect(self.chain.params, self.chain.ixs, &rows, tip.saturating_sub(undo::DEPTH)).map_err(e)?;
        if to == 0 {
            self.carry_in()?;
        }
        if to == tip {
            self.read_whole()?;
        }
        Ok(to < tip)
    }

    /// Unser oberster Block muss der des Knotens sein; sonst zurueck bis zum gemeinsamen
    fn follow(&self, tip: u32) -> Result<(), String> {
        let mut back = 0;
        while let Some(h) = self.db.height().map_err(e)? {
            if h == 0 && matches!(self.chain.kind, Kind::Arc { .. }) {
                return self.carry_in();
            }
            // Knoten hinter uns (Neustart, liest noch): vergleichen, was er hat
            let at = h.min(tip);
            if at < self.chain.start {
                return Err(format!("the node is only at block {tip}"));
            }
            if self.node.hashes(at, at)?[0] == self.db.hash_at(0, at).map_err(e)?.unwrap_or(Hash256::ZERO) {
                break;
            }
            if !self.db.disconnect().map_err(e)? {
                eprintln!("arcledger: {}: a change of blocks deeper than {} blocks, reading again", self.chain.dir, undo::DEPTH);
                return fresh(&self.db, &self.chain);
            }
            back += 1;
        }
        if back > 0 {
            eprintln!("arcledger: {}: {back} blocks taken back, now at {:?}", self.chain.dir, self.db.height().ok().flatten());
        }
        Ok(())
    }

    /// ARCADE: der Stand, den Block 0 nennt, vor Block 1 (einmal)
    fn carry_in(&self) -> Result<(), String> {
        let Kind::Arc { ledger, .. } = &self.chain.kind else { return Ok(()) };
        // die Laeufe der Coins und der Swaps (chains::tarc_coins, tarc_swaps) fuehren keinen Ledger, in den er gehoerte
        if self.chain.ixs.len() == 1 {
            return Ok(());
        }
        if self.db.store(0).read(|r| r.contains(STATE, b"snapshot")).map_err(e)? {
            return Ok(());
        }
        let n = arcade_ledger::snapshot::import(&self.db, self.chain.params, &chains::snapshot(ledger)?).map_err(e)?;
        self.db.store(0).write(|w| w.put(STATE, b"snapshot", b"1")).map_err(e)?;
        eprintln!("arcledger: {}: {} tags, {} tokens, {} balances carried in by block 0", self.chain.net, n.tags, n.tokens, n.balances);
        Ok(())
    }

    /// Die ausgegebenen Ausgaben je Transaktion, nur fuer Transaktionen der Arcade (die Regeln lesen nur diese)
    fn prevouts(&self, blocks: &[Block]) -> Result<Vec<Vec<Vec<Prevout>>>, String> {
        let p = self.chain.params;
        let marker = class_b_marker(p);
        // Ordinals fragen selbst nach den wenigen Werten, die sie brauchen (chaindb Bulk)
        let sparse = self.chain.ixs.iter().all(|i| i.bulk().is_some());
        let ours = |i: usize, t: &Tx| !sparse && i > 0 && detect_class(t, &marker, p).is_some();
        let mut need: BTreeSet<[u8; 32]> = BTreeSet::new();
        for b in blocks {
            for (i, t) in b.txs.iter().enumerate() {
                if ours(i, t) {
                    need.extend(t.inputs.iter().map(|x| x.prevout.txid.0));
                }
            }
        }
        if need.is_empty() {
            return Ok(blocks.iter().map(|b| b.txs.iter().map(|_| Vec::new()).collect()).collect());
        }
        // was im Paket selbst steht, muss nicht geholt werden
        let mut have: HashMap<[u8; 32], Vec<(u64, Vec<u8>)>> = HashMap::new();
        let outs = |t: &Tx| t.outputs.iter().map(|o| (o.value, o.script_pubkey.clone())).collect::<Vec<_>>();
        for t in blocks.iter().flat_map(|b| &b.txs) {
            if need.contains(&t.txid.0) {
                have.insert(t.txid.0, outs(t));
            }
        }
        let ask: Vec<Hash256> = need.iter().filter(|i| !have.contains_key(*i)).map(|i| Hash256(*i)).collect();
        for (id, got) in ask.iter().zip(self.node.txs(&ask)?) {
            let (raw, _) = got.ok_or_else(|| format!("the node does not have transaction {}", id.to_hex()))?;
            let t = Tx::parse_with(&raw, &p.format).map_err(|x| format!("transaction {}: {x}", id.to_hex()))?;
            if t.txid != *id {
                return Err(format!("transaction {}: another one came", id.to_hex()));
            }
            have.insert(id.0, outs(&t));
        }
        blocks.iter().map(|b| b.txs.iter().enumerate().map(|(i, t)| {
            if !ours(i, t) {
                return Ok(Vec::new());
            }
            t.inputs.iter().map(|x| {
                let o = have.get(&x.prevout.txid.0).and_then(|o| o.get(x.prevout.vout as usize)).ok_or_else(|| format!("transaction {} spends an output that is not there", t.txid.to_hex()))?;
                Ok(Prevout { value: o.0, script: o.1.clone() })
            }).collect()
        }).collect()).collect()
    }
}

fn fresh(db: &ChainDb, c: &Chain) -> Result<(), String> {
    db.wipe(c.ixs).map_err(e)?;
    db.store(0).write(|w| w.put(STATE, b"rules", c.rules.as_bytes())).map_err(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_ledger::{engine, index};

    /// Ein Knoten, der nur seinen obersten Block nennt: Hoehe `tip`, Kennung `id` (JSON-RPC in Paketen, wie node.rs fragt)
    fn knot(tip: u32, id: Hash256) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut r, mut len) = (BufReader::new(s.try_clone().unwrap()), 0);
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    len = line.strip_prefix("Content-Length: ").map_or(len, |n| n.trim().parse().unwrap());
                    if line.trim().is_empty() {
                        break;
                    }
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                let calls: Value = serde_json::from_slice(&b).unwrap();
                let out: Value = calls.as_array().unwrap().iter().map(|c| {
                    let v = if c["method"] == "getblockcount" { json!(tip) } else { json!(id.to_hex()) };
                    json!({"id": c["id"], "result": v, "error": null})
                }).collect();
                let _ = write!(s, "HTTP/1.0 200 OK\r\n\r\n{out}");
            }
        });
        at
    }

    /// K6: nach einem Start gilt der letzte Stand, solange der Knoten schweigt - aber nur, wenn er einmal ganz war
    #[test]
    fn after_a_start_the_last_whole_state_counts_until_the_node_speaks() {
        const OFF: &str = "127.0.0.1:1";
        let d = std::env::temp_dir().join(format!("arcledger-whole-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let open = |c: Chain, node: &str| Led::open(&d, c, Node { addr: node.into() }).unwrap();
        let (h, id) = (chains::tpep().start + 7, Hash256([9; 32]));
        let l = open(chains::tpep(), OFF);
        assert!(l.step().is_err() && l.ready().is_err() && l.status()["whole"] == false);
        // mitten im Lesen angehalten: ein halber Stand gilt nie
        l.db.store(0).write(|w| { w.put(arcade_chaindb::BLOCKS, &h.to_be_bytes(), &id.0)?; w.put(STATE, b"h", &h.to_be_bytes()) }).unwrap();
        assert!(l.ready().is_err());
        drop(l);
        // der Knoten hat denselben obersten Block: jetzt ist er ganz
        let l = open(chains::tpep(), &knot(h, id));
        assert_eq!(l.step(), Ok(false));
        assert!(l.ready().is_ok() && l.status()["synced"] == true && l.status()["whole"] == true);
        drop(l);
        // neu gestartet, der Knoten schweigt noch
        let l = open(chains::tpep(), OFF);
        assert!(l.step().is_err() && l.ready().is_ok());
        let s = l.status();
        assert_eq!((s["height"].as_u64(), s["tip"].is_null(), s["synced"] == true, s["whole"] == true), (Some(h as u64), true, false, true));
        // von vorn begonnen (eine Umordnung, die zu tief ist): nichts davon bleibt
        fresh(&l.db, &l.chain).unwrap();
        assert!(l.ready().is_err() && l.status()["whole"] == false && l.status()["height"].is_null());
        l.db.store(0).write(|w| { w.put(STATE, b"h", &h.to_be_bytes())?; w.put(STATE, WHOLE, b"1") }).unwrap();
        assert!(l.ready().is_ok());
        drop(l);
        // andere Regeln: ebenso
        let l = open(Chain { rules: "others", ..chains::tpep() }, OFF);
        assert!(l.ready().is_err() && l.status()["whole"] == false);
        drop(l);
        std::fs::remove_dir_all(d).unwrap();
    }

    /// Alles, was der Ledger einer Kette haelt, als eine Pruefsumme (ohne Bloecke und Stand)
    fn all(l: &Led) -> String {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        for t in l.chain.ixs.iter().flat_map(|i| i.tables()) {
            for (k, v) in l.db.store(0).read(|r| r.scan_prefix(t.name, b"")).unwrap() {
                h.update(format!("{} {} {}\n", t.name, hex::encode(k), hex::encode(v)));
            }
        }
        hex::encode(h.finalize())
    }

    /// Dazu die Pruefsummen des Ledgers, wo er einer ist
    fn state(l: &Led) -> (String, Option<(String, String)>) {
        let no = l.chain.params.chain_no;
        let led = l.chain.ixs.len() > 1;
        (all(l), led.then(|| (engine::consensus_hash(&l.db, no).unwrap(), index::names_digest(&l.db, no).unwrap())))
    }

    /// An einer KOPIE eingelesener Daten und den laufenden Knoten (ARCLEDGER_TEST_DIR): 900 Bloecke zuruecknehmen und
    /// wieder lesen ergibt genau denselben Ledger
    /// Je Datenbestand ein Test: sie laufen nebeneinander
    fn back_and_again(c: Chain, addr: &str) {
        let dir = std::path::PathBuf::from(std::env::var("ARCLEDGER_TEST_DIR").unwrap());
        let l = Led::open(&dir, c, Node { addr: addr.into() }).unwrap();
        while l.step().unwrap() {}
        let top = l.db.height().unwrap().unwrap();
        let before = state(&l);
        for _ in 0..900 {
            assert!(l.db.disconnect().unwrap());
        }
        assert_eq!(l.db.height().unwrap(), Some(top - 900));
        println!("{}: {} back from {top}, changed: {}", l.chain.dir, 900, all(&l) != before.0);
        while l.db.height().unwrap() < Some(top) {
            let from = l.db.height().unwrap().unwrap() + 1;
            let blocks = l.node.blocks(&l.chain, from, top.min(from + 99)).unwrap();
            let pre = l.prevouts(&blocks).unwrap();
            let rows: Vec<_> = blocks.into_iter().zip(pre).enumerate().map(|(i, (b, p))| (from + i as u32, b, p)).collect();
            l.db.connect(l.chain.params, l.chain.ixs, &rows, 0).unwrap();
        }
        assert_eq!(state(&l), before, "{}", l.chain.net);
    }

    #[test]
    #[ignore = "needs a copy of a ledger and our nodes"]
    fn blocks_taken_back_and_read_again_give_the_same_ledger_tpep() {
        back_and_again(chains::tpep(), "127.0.0.1:44875");
    }

    #[test]
    #[ignore = "needs a copy of a ledger and our nodes"]
    fn blocks_taken_back_and_read_again_give_the_same_ordinals() {
        back_and_again(chains::tpep_ord(), "127.0.0.1:44875");
    }

    #[test]
    #[ignore = "needs a copy of a ledger and our nodes"]
    fn blocks_taken_back_and_read_again_give_the_same_ledger_tarc() {
        back_and_again(chains::tarc().unwrap(), "127.0.0.1:47711");
    }
}
