//! Die Liste aller MoonBrix-Befehle einer Kette: je Befehl eine kurze Zeile, im Speicher und als Datei (<kette>.rows, eine
//! JSON-Zeile je Befehl; <kette>.tip: bis zu welchem Block, mit den letzten Block-Hashes).
//!
//! Reihenfolge, Vollstaendigkeit und ob ein Befehl gilt, kommen aus mb_events (das Ereignis-Log des Knotens je Block), der
//! Inhalt aus der Transaktion selbst (show.rs). Gelesen wird nur bis dahin, wo der MoonBrix-Index des Knotens steht. Nach einer
//! Reorg kann er einen Augenblick noch die alten Bloecke haben: darum werden die letzten bei jeder Runde noch einmal
//! verglichen. Tiefer zeigt sich eine Reorg am Hash: zurueck bis zum letzten gemeinsamen Block, von dort neu. Neue Regeln
//! im Knoten (mb_status `rules`): alles neu.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard};
use std::time::Duration;

use arcade_chain::params::ChainParams;
use arcade_chain::Tx;
use serde_json::{json, Value};

use crate::node::{Node, NodeErr};
use crate::show;

/// so viele Block-Hashes bleiben gemerkt (tiefer nimmt auch chaind nichts zurueck)
const KEEP: u32 = 300;
/// so viele letzte Bloecke werden bei jeder Runde noch einmal verglichen
const AGAIN: u32 = 20;
/// Bloecke je Schritt beim Aufholen; nach jedem Schritt steht der Stand in der Datei
const WINDOW: u32 = 20_000;
/// Transaktionen je Paket (eine kann 100 KB gross sein)
const PART: usize = 50;
const PAUSE: Duration = Duration::from_secs(5);

pub const NFT: u64 = 4;

/// Eine Kette
pub struct Net {
    pub id: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub params: &'static ChainParams,
    /// ihre Aktivierung verweist auf die erste ("Mono was here", Kotia)
    pub mono_ref: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub h: u32,
    pub i: u32,
    pub time: u64,
    pub txid: String,
    /// None: der Befehl liess sich nicht lesen
    pub op: Option<u64>,
    pub ok: bool,
    /// warum er nicht gilt
    pub why: String,
    pub from: String,
    /// was drinsteht (show.rs), dazu `got`: was daraus wurde (die Notiz des Knotens)
    pub d: Value,
}

impl Row {
    fn line(&self) -> String {
        json!([self.h, self.i, self.time, self.txid, self.op, self.ok, self.why, self.from, self.d]).to_string()
    }

    fn parse(line: &str) -> Option<Row> {
        let mut v: Value = serde_json::from_str(line).ok()?;
        let s = |i: usize| v[i].as_str().map(String::from);
        let n = |x: &Value| x.as_u64().and_then(|n| u32::try_from(n).ok());
        let mut r = Row { h: n(&v[0])?, i: n(&v[1])?, time: v[2].as_u64()?, txid: s(3)?, op: v[4].as_u64(), ok: v[5].as_bool()?, why: s(6)?, from: s(7)?, d: Value::Null };
        v.as_array().filter(|a| a.len() == 9)?;
        r.d = v[8].take();
        Some(r)
    }

    pub fn is(&self, op: u64) -> bool {
        self.op == Some(op)
    }
    pub fn s(&self, k: &str) -> &str {
        self.d[k].as_str().unwrap_or("")
    }
    pub fn got(&self, k: &str) -> &Value {
        &self.d["got"][k]
    }
    /// Eine Inschrift: ganz in einer Transaktion, oder der Kopf einer grossen Datei
    pub fn is_inscription(&self) -> bool {
        self.ok && (self.is(13) || (self.is(15) && self.d["mime"].is_string()))
    }
    /// Die Transaktionen, um die es in dem Befehl geht
    fn refs(&self) -> Vec<&str> {
        let one = ["replaces", "offer", "accept", "id", "play", "cover", "icon", "next"].iter().filter_map(|k| self.d[k].as_str());
        let mut v: Vec<&str> = one.chain(self.d["parts"].as_array().into_iter().flatten().filter_map(Value::as_str)).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

/// Ein Token oder eine NFT-Sammlung, aus dem Befehl, der sie angelegt hat
#[derive(Clone, Debug, PartialEq)]
pub struct Prop {
    pub name: String,
    pub kind: u64,
    pub row: u32,
}

impl Prop {
    pub fn decimals(&self) -> u8 {
        if matches!(self.kind, 2 | 3) { 8 } else { 0 }
    }
}

pub type Place = (String, String);

#[derive(Default)]
pub struct State {
    pub rows: Vec<Row>,
    pub by_tick: HashMap<String, Vec<u32>>,
    pub by_addr: HashMap<String, Vec<u32>>,
    pub by_tld: HashMap<String, Vec<u32>>,
    pub by_ip: HashMap<Place, Vec<u32>>,
    pub by_txid: HashMap<String, u32>,
    /// Befehle, die eine Transaktion nennen (Angebot, Annahme, Datei …)
    pub by_ref: HashMap<String, Vec<u32>>,
    pub props: BTreeMap<String, Prop>,
    /// die Namen der IPs, wie sie jetzt gelten
    pub names: BTreeMap<Place, String>,
    /// bezahlte Annahmen
    pub paid: HashSet<String>,
    /// Zeilen je Gruppe, in der Reihenfolge der Kette
    pub tlds: Vec<u32>,
    pub ips: usize,
    pub inscriptions: Vec<u32>,
    pub sales: Vec<u32>,
    /// die Aktivierung (mb_status); None: MoonBrix laeuft auf der Kette noch nicht
    pub active: Option<Value>,
    rules: u64,
    /// bis zu diesem Block steht alles in der Liste (0 = noch nichts)
    pub done: u32,
    hashes: BTreeMap<u32, String>,
    pub tip: u32,
    /// zaehlt bei jeder Aenderung hoch: gemerkte Antworten gelten je Stand
    pub gen: u64,
    /// der letzte Fehler, bis wieder eine Runde gelingt
    pub problem: Option<String>,
}

impl State {
    fn push(&mut self, r: Row) {
        let n = self.rows.len() as u32;
        let mut ticks: Vec<String> = vec![r.s("ticker").into()];
        let mut addrs: Vec<String> = vec![r.from.clone(), r.s("to").into(), r.got("seller").as_str().unwrap_or("").into()];
        // Zuruecknehmen, Annehmen und Bezahlen nennen nur das Angebot: Token und Verkaeufer stehen dort
        if let Some(o) = self.offer_of(&r) {
            ticks.push(o.s("ticker").into());
            addrs.push(o.from.clone());
        }
        ticks.sort_unstable();
        ticks.dedup();
        addrs.sort_unstable();
        addrs.dedup();
        for t in ticks.into_iter().filter(|t| !t.is_empty()) {
            self.by_tick.entry(t).or_default().push(n);
        }
        for a in addrs.into_iter().filter(|a| !a.is_empty()) {
            self.by_addr.entry(a).or_default().push(n);
        }
        for t in r.refs() {
            self.by_ref.entry(t.into()).or_default().push(n);
        }
        let place: Place = (r.s("tld").into(), r.s("ip").into());
        if !place.0.is_empty() {
            self.by_tld.entry(place.0.clone()).or_default().push(n);
            if !place.1.is_empty() {
                self.by_ip.entry(place.clone()).or_default().push(n);
            }
        }
        if r.ok {
            match r.op {
                Some(2) => self.tlds.push(n),
                Some(9) => self.ips += 1,
                Some(11) => {
                    if r.s("name").is_empty() {
                        self.names.remove(&place);
                    } else {
                        self.names.insert(place, r.s("name").into());
                    }
                }
                Some(19) => {
                    self.props.insert(r.s("ticker").into(), Prop { name: r.s("name").into(), kind: r.d["kind"].as_u64().unwrap_or(0), row: n });
                }
                Some(34) => {
                    self.paid.insert(r.s("accept").into());
                    self.sales.push(n);
                }
                _ if r.is_inscription() => self.inscriptions.push(n),
                _ => {}
            }
        }
        self.by_txid.insert(r.txid.clone(), n);
        self.rows.push(r);
    }

    pub fn row(&self, txid: &str) -> Option<&Row> {
        self.by_txid.get(txid).map(|n| &self.rows[*n as usize])
    }

    /// Das Angebot, um das es bei Zuruecknehmen (32), Annehmen (33) und Bezahlen (34) geht
    pub fn offer_of(&self, r: &Row) -> Option<&Row> {
        match r.op? {
            32 | 33 => self.row(r.s("offer")),
            34 => self.row(self.row(r.s("accept"))?.s("offer")),
            _ => None,
        }.filter(|o| o.is(31))
    }

    /// Eine Annahme (33): "paid", "running" oder "expired"
    pub fn accept_state(&self, r: &Row) -> &'static str {
        if self.paid.contains(&r.txid) {
            "paid"
        } else if r.got("until").as_u64().is_some_and(|u| u > u64::from(self.done)) {
            "running"
        } else {
            "expired"
        }
    }

    /// Nur noch Bloecke bis `h`
    fn cut(&mut self, h: u32) {
        let keep: Vec<Row> = std::mem::take(&mut self.rows).into_iter().take_while(|r| r.h <= h).collect();
        let old = std::mem::take(self);
        *self = State { active: old.active, rules: old.rules, done: old.done.min(h), tip: old.tip, gen: old.gen + 1, problem: old.problem, ..State::default() };
        self.hashes = old.hashes.into_iter().filter(|(k, _)| *k <= h).collect();
        for r in keep {
            self.push(r);
        }
    }

    pub fn block_rows(&self, h: u32) -> &[Row] {
        let a = self.rows.partition_point(|r| r.h < h);
        let b = self.rows.partition_point(|r| r.h <= h);
        &self.rows[a..b]
    }
}

pub struct List {
    pub net: Net,
    pub node: Node,
    rows: PathBuf,
    tip: PathBuf,
    st: RwLock<State>,
}

fn told(e: NodeErr) -> String {
    e.1
}

fn replace(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let e = |x: std::io::Error| format!("{}: {x}", path.display());
    let mut f = std::fs::File::create(&tmp).map_err(e)?;
    f.write_all(bytes).map_err(e)?;
    f.sync_all().map_err(e)?;
    std::fs::rename(&tmp, path).map_err(e)
}

/// Dasselbe Ereignis? (txid und ob es gilt)
fn same(r: &Row, e: &Value) -> bool {
    e["txid"].as_str() == Some(&r.txid) && e["ok"].as_bool() == Some(r.ok)
}

impl List {
    pub fn open(dir: &Path, net: Net, node: Node) -> Result<List, String> {
        let l = List { rows: dir.join(format!("{}.rows", net.id)), tip: dir.join(format!("{}.tip", net.id)), net, node, st: RwLock::default() };
        let tip: Value = std::fs::read(&l.tip).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
        let done = tip["done"].as_u64().unwrap_or(0) as u32;
        {
            let mut st = l.st.write().unwrap();
            let have = std::fs::read_to_string(&l.rows).unwrap_or_default();
            let lines = have.lines().count();
            // Zeilen ueber `done`: der letzte Schritt wurde nicht fertig; eine kaputte Zeile: ab da neu
            for r in have.lines().map_while(Row::parse).take_while(|r| r.h <= done) {
                st.push(r);
            }
            st.done = done;
            st.rules = tip["rules"].as_u64().unwrap_or(0);
            st.active = Some(tip["active"].clone()).filter(|a| !a.is_null());
            st.hashes = tip["hashes"].as_array().into_iter().flatten().filter_map(|x| Some((x[0].as_u64()? as u32, x[1].as_str()?.to_string()))).collect();
            if tip["rows"].as_u64() != Some(st.rows.len() as u64) {
                st.cut(0);
            }
            if st.rows.len() != lines {
                l.rewrite(&st)?;
            }
        }
        Ok(l)
    }

    pub fn read(&self) -> RwLockReadGuard<'_, State> {
        self.st.read().unwrap()
    }

    pub fn done(&self) -> u32 {
        self.read().done
    }

    fn rewrite(&self, st: &State) -> Result<(), String> {
        let mut b = String::new();
        for r in &st.rows {
            b.push_str(&r.line());
            b.push('\n');
        }
        replace(&self.rows, b.as_bytes())?;
        self.save_tip(st)
    }

    fn save_tip(&self, st: &State) -> Result<(), String> {
        let hashes: Vec<Value> = st.hashes.iter().map(|(h, x)| json!([h, x])).collect();
        replace(&self.tip, json!({"done": st.done, "rows": st.rows.len(), "rules": st.rules, "active": st.active, "hashes": hashes}).to_string().as_bytes())
    }

    pub fn run(&self) {
        let mut last = String::new();
        loop {
            match self.step() {
                Ok(more) => {
                    last.clear();
                    if more {
                        continue;
                    }
                }
                Err(e) => {
                    if e != last {
                        eprintln!("{}: {e}", self.net.id);
                    }
                    self.st.write().unwrap().problem = Some(e.clone());
                    last = e;
                }
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn hashes(&self, heights: &[u32]) -> Result<Vec<Option<String>>, String> {
        let calls: Vec<_> = heights.iter().map(|h| ("getblockhash", json!([h]))).collect();
        Ok(self.node.many(&calls).map_err(told)?.into_iter().map(|r| r.ok().and_then(|v| v.as_str().map(String::from))).collect())
    }

    fn events(&self, heights: &[u32]) -> Result<Vec<Vec<Value>>, String> {
        let calls: Vec<_> = heights.iter().map(|h| ("mb_events", json!([h]))).collect();
        self.node.many(&calls).map_err(told)?.into_iter().map(|r| match r.map_err(told)? {
            Value::Array(a) => Ok(a),
            _ => Err("mb_events: no list".into()),
        }).collect()
    }

    /// Eine Runde: vergleichen, ein Stueck weiter lesen. true = es kommt gleich noch mehr
    pub fn step(&self) -> Result<bool, String> {
        let s = self.node.one("mb_status", json!([])).map_err(told)?;
        let tip = s["height"].as_u64().ok_or("mb_status")? as u32;
        let rules = s["rules"].as_u64().ok_or("mb_status: no rules")?;
        let Some(first) = s["activation"]["h"].as_u64().map(|h| h as u32) else {
            // nicht (mehr) aktiviert, oder der Knoten liest nach neuen Regeln gerade alles neu und ist noch nicht dort
            let mut st = self.st.write().unwrap();
            st.problem = None;
            st.tip = tip;
            if st.active.is_some() && tip >= st.done {
                eprintln!("{}: no activation any more", self.net.id);
                st.cut(0);
                st.active = None;
                self.rewrite(&st)?;
            }
            return Ok(false);
        };
        {
            let mut st = self.st.write().unwrap();
            if st.rules != rules && st.done > 0 {
                eprintln!("{}: rules {} -> {rules}, reading again", self.net.id, st.rules);
                st.cut(0);
                st.rules = rules;
                self.rewrite(&st)?;
            }
            st.rules = rules;
            if st.active.as_ref() != Some(&s["activation"]) {
                st.active = Some(s["activation"].clone());
                st.gen += 1;
            }
        }
        self.check(tip)?;
        let from = (self.done() + 1).max(first);
        if from > tip {
            let mut st = self.st.write().unwrap();
            st.problem = None;
            st.tip = tip;
            return Ok(false);
        }
        let to = tip.min(from.saturating_add(WINDOW - 1));
        let marks: Vec<u32> = (to.saturating_sub(KEEP - 1).max(from)..=to).collect();
        let before = self.hashes(&marks)?;
        let rows = self.fetch(from, to)?;
        // waehrend des Lesens darf sich die Kette nicht gedreht haben
        if before.iter().any(Option::is_none) || self.hashes(&marks)? != before {
            return Err("the chain changed while reading, once more".into());
        }
        if !rows.is_empty() {
            let mut b = String::new();
            for r in &rows {
                b.push_str(&r.line());
                b.push('\n');
            }
            let e = |x: std::io::Error| format!("{}: {x}", self.rows.display());
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.rows).map_err(e)?;
            f.write_all(b.as_bytes()).map_err(e)?;
            f.sync_all().map_err(e)?;
        }
        let mut st = self.st.write().unwrap();
        for r in rows {
            st.push(r);
        }
        st.done = to;
        st.tip = tip;
        st.hashes.extend(marks.into_iter().zip(before.into_iter().flatten()));
        st.hashes.retain(|h, _| h + KEEP > to);
        st.gen += 1;
        st.problem = None;
        self.save_tip(&st)?;
        if to < tip {
            eprintln!("{}: block {to} of {tip}, {} commands", self.net.id, st.rows.len());
        }
        Ok(to < tip)
    }

    /// Steht die Liste noch auf der Kette des Knotens? Sonst zurueck bis zum letzten gemeinsamen Block
    fn check(&self, tip: u32) -> Result<(), String> {
        let (done, known) = {
            let st = self.read();
            (st.done, st.hashes.iter().rev().map(|(h, x)| (*h, x.clone())).collect::<Vec<_>>())
        };
        if done == 0 {
            return Ok(());
        }
        let good = |at: &[(u32, String)]| -> Result<Option<u32>, String> {
            let h: Vec<u32> = at.iter().map(|x| x.0).collect();
            Ok(self.hashes(&h)?.into_iter().zip(at).find(|(is, (_, x))| is.as_deref() == Some(x)).map(|(_, (h, _))| *h))
        };
        let mut to = done;
        if good(&known[..known.len().min(1)])? != Some(done) {
            to = good(&known)?.unwrap_or(0);
            eprintln!("{}: reorg, back from {done} to {to}", self.net.id);
        }
        // die letzten Bloecke noch einmal, soweit der Index des Knotens sie (wieder) hat
        let end = to.min(tip);
        let again: Vec<u32> = (end.saturating_sub(AGAIN - 1).max(1)..=end).collect();
        let lists = self.events(&again)?;
        {
            let st = self.read();
            let differs = |h: u32, l: &[Value]| { let r = st.block_rows(h); r.len() != l.len() || r.iter().zip(l).any(|(r, e)| !same(r, e)) };
            if let Some((h, _)) = again.iter().zip(&lists).find(|(h, l)| differs(**h, l)) {
                to = h - 1;
            }
        }
        if to < done {
            let mut st = self.st.write().unwrap();
            st.cut(to);
            self.rewrite(&st)?;
        }
        Ok(())
    }

    /// Alle Zeilen der Bloecke from..=to
    fn fetch(&self, from: u32, to: u32) -> Result<Vec<Row>, String> {
        let heights: Vec<u32> = (from..=to).collect();
        let all: Vec<(u32, u32, Value)> = heights.iter().zip(self.events(&heights)?).flat_map(|(h, l)| l.into_iter().enumerate().map(move |(i, e)| (*h, i as u32, e))).collect();
        let mut blocks: Vec<u32> = all.iter().map(|x| x.0).collect();
        blocks.dedup();
        let mut times = HashMap::new();
        let hashes = self.hashes(&blocks)?;
        let calls: Vec<_> = hashes.iter().map(|x| ("getblockheader", json!([x]))).collect();
        for (h, r) in blocks.iter().zip(self.node.many(&calls).map_err(told)?) {
            times.insert(*h, r.map_err(told)?["time"].as_u64().ok_or("getblockheader: no time")?);
        }
        let mut rows = Vec::with_capacity(all.len());
        for part in all.chunks(PART) {
            let calls: Vec<_> = part.iter().map(|(h, _, e)| ("getrawtransaction", json!([e["txid"], h]))).collect();
            for ((h, i, e), r) in part.iter().zip(self.node.many(&calls).map_err(told)?) {
                rows.push(self.row(*h, *i, times[h], e, &r.map_err(told)?)?);
            }
        }
        Ok(rows)
    }

    fn row(&self, h: u32, i: u32, time: u64, e: &Value, raw: &Value) -> Result<Row, String> {
        let txid = e["txid"].as_str().ok_or("mb_events: no txid")?;
        let bytes = raw["hex"].as_str().and_then(unhex).ok_or("getrawtransaction: no hex")?;
        let tx = Tx::parse_with(&bytes, &self.net.params.format).map_err(|x| format!("{txid}: {x}"))?;
        if tx.txid.to_string() != txid || raw["height"].as_u64() != Some(h.into()) {
            return Err(format!("{txid} is not in block {h} any more"));
        }
        let op = e["op"].as_u64();
        let mut d = Value::Null;
        if op.is_some() {
            let (n, v) = show::command(self.net.params, self.net.mono_ref, &tx).map_err(|x| format!("{txid}: {x}"))?;
            if Some(n) != op {
                return Err(format!("{txid}: command {n}, the node says {op:?}"));
            }
            d = v;
            if e["note"].is_object() {
                d["got"] = e["note"].clone();
            }
        }
        let text = |k: &str| e[k].as_str().unwrap_or("").to_string();
        Ok(Row { h, i, time, txid: txid.into(), op, ok: e["ok"].as_bool() == Some(true), why: text("why"), from: text("sender"), d })
    }
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}
