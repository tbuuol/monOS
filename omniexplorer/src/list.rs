//! Die Liste aller Omni-Transaktionen einer Kette: je Transaktion eine kurze Zeile, im Speicher und als Datei
//! (<kette>.rows, eine JSON-Zeile je Transaktion; <kette>.tip: bis zu welchem Block, mit den letzten Block-Hashes).
//!
//! Reihenfolge und Vollstaendigkeit kommen aus omni_listblocktransactions (die Transaktionen eines Blocks, wie der Index
//! sie anwendet), der Inhalt aus omni_gettransaction. Der Omni-Index darf einen Block hinter der Kette stehen und schon
//! antworten (chaind OMNI_SLACK): darum werden die letzten Bloecke bei jeder Runde noch einmal verglichen. Eine Reorg
//! zeigt sich am Hash: zurueck bis zum letzten gemeinsamen Block, von dort neu.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard};
use std::time::Duration;

use serde_json::{json, Value};

use crate::node::{Node, NodeErr};

/// so viele Block-Hashes bleiben gemerkt (tiefer nimmt auch chaind nichts zurueck)
const KEEP: u32 = 300;
/// so viele letzte Bloecke werden bei jeder Runde noch einmal verglichen
const AGAIN: u32 = 3;
/// Bloecke je Schritt beim Aufholen; nach jedem Schritt steht der Stand in der Datei
const WINDOW: u32 = 50_000;
/// Transaktionen je Paket, Pakete zugleich (jede liest in chaind einen Block)
const PART: usize = 100;
const HANDS: usize = 3;
const PAUSE: Duration = Duration::from_secs(5);

/// Typ einer DEx-Zahlung (sie hat keine Omni-Nutzlast, also keine Nummer)
pub const BUY: i64 = -1;
/// chaind fuehrt sie im Block, kann sie aber nicht als Omni-Transaktion darstellen
pub const UNREADABLE: i64 = -2;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Trade {
    pub seller: String,
    pub prop: u32,
    pub amount: String,
    pub paid: String,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Row {
    pub h: u32,
    pub i: u32,
    pub time: u64,
    pub txid: String,
    pub ty: i64,
    pub label: String,
    pub valid: bool,
    pub prop: u32,
    pub from: String,
    pub to: String,
    pub amount: String,
    /// NFT-Nummern von-bis, 0 = keine
    pub range: (u64, u64),
    pub trades: Vec<Trade>,
    /// weitere Token (Send All, Teilnahme an einem Crowdsale)
    pub props: Vec<u32>,
    /// weitere Adressen (Empfaenger eines Send To Owners)
    pub addrs: Vec<String>,
}

/// Text oder Zahl als Text
fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        v => v.to_string(),
    }
}

fn number(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}

fn prop_of(v: &Value) -> u32 {
    u32::try_from(number(v)).unwrap_or(0)
}

impl Row {
    /// Aus omni_gettransaction; None = der Knoten kann sie nicht darstellen
    fn new(h: u32, i: u32, txid: &str, v: Option<&Value>) -> Row {
        let Some(v) = v else {
            return Row { h, i, txid: txid.into(), ty: UNREADABLE, label: "Unreadable".into(), ..Default::default() };
        };
        let buys = v["purchases"].as_array();
        let trades: Vec<Trade> = buys.into_iter().flatten().map(|p| Trade {
            seller: text(&p["referenceaddress"]), prop: prop_of(&p["propertyid"]), amount: text(&p["amountbought"]), paid: text(&p["amountpaid"]),
        }).collect();
        let first = trades.first().cloned().unwrap_or_default();
        let dex = buys.is_some();
        let mut props: Vec<u32> = v["subsends"].as_array().into_iter().flatten().map(|s| prop_of(&s["propertyid"])).collect();
        props.push(prop_of(&v["purchasedpropertyid"]));
        props.retain(|p| *p != 0);
        Row {
            h, i, txid: txid.into(),
            time: number(&v["blocktime"]),
            ty: if dex { BUY } else { v["type_int"].as_i64().unwrap_or(UNREADABLE) },
            label: text(&v["type"]),
            valid: dex || v["valid"].as_bool() == Some(true),
            prop: if dex { first.prop } else { prop_of(&v["propertyid"]) },
            from: text(&v["sendingaddress"]),
            to: if dex { first.seller } else { text(&v["referenceaddress"]) },
            amount: if dex { first.amount } else { text(&v["amount"]) },
            range: (number(&v["tokenstart"]), number(&v["tokenend"])),
            trades, props, addrs: vec![],
        }
    }

    fn line(&self) -> String {
        let t: Vec<Value> = self.trades.iter().map(|t| json!([t.seller, t.prop, t.amount, t.paid])).collect();
        json!([self.h, self.i, self.time, self.txid, self.ty, self.label, self.valid, self.prop, self.from, self.to, self.amount,
            [self.range.0, self.range.1], t, self.props, self.addrs]).to_string()
    }

    fn parse(line: &str) -> Option<Row> {
        let v: Value = serde_json::from_str(line).ok()?;
        let s = |i: usize| v[i].as_str().map(String::from);
        let n = |x: &Value| x.as_u64().and_then(|n| u32::try_from(n).ok());
        Some(Row {
            h: n(&v[0])?, i: n(&v[1])?, time: v[2].as_u64()?, txid: s(3)?, ty: v[4].as_i64()?, label: s(5)?, valid: v[6].as_bool()?,
            prop: n(&v[7])?, from: s(8)?, to: s(9)?, amount: s(10)?, range: (v[11][0].as_u64()?, v[11][1].as_u64()?),
            trades: v[12].as_array()?.iter().map(|t| Some(Trade {
                seller: t[0].as_str()?.into(), prop: n(&t[1])?, amount: t[2].as_str()?.into(), paid: t[3].as_str()?.into(),
            })).collect::<Option<_>>()?,
            props: v[13].as_array()?.iter().map(n).collect::<Option<_>>()?,
            addrs: v[14].as_array()?.iter().map(|a| a.as_str().map(String::from)).collect::<Option<_>>()?,
        })
    }

    /// Alle Token, um die es geht, jeder einmal
    fn all_props(&self) -> Vec<u32> {
        let mut p: Vec<u32> = [self.prop].into_iter().chain(self.trades.iter().map(|t| t.prop)).chain(self.props.iter().copied()).filter(|p| *p != 0).collect();
        p.sort_unstable();
        p.dedup();
        p
    }

    fn all_addrs(&self) -> Vec<&str> {
        let mut a: Vec<&str> = [self.from.as_str(), &self.to].into_iter().chain(self.trades.iter().map(|t| t.seller.as_str())).chain(self.addrs.iter().map(String::as_str)).filter(|a| !a.is_empty()).collect();
        a.sort_unstable();
        a.dedup();
        a
    }
}

/// Was die Token-Liste ueber einen Token weiss (omni_listproperties)
#[derive(Clone, Debug, Default)]
pub struct Prop {
    pub name: String,
    pub category: String,
    pub subcategory: String,
    pub issuer: String,
    pub divisible: bool,
    pub nft: bool,
    /// klein geschrieben, fuer die Suche
    pub find: String,
}

#[derive(Default)]
pub struct State {
    pub rows: Vec<Row>,
    pub by_prop: HashMap<u32, Vec<u32>>,
    pub by_addr: HashMap<String, Vec<u32>>,
    pub by_txid: HashMap<String, u32>,
    pub props: BTreeMap<u32, Prop>,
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
        for p in r.all_props() {
            self.by_prop.entry(p).or_default().push(n);
        }
        for a in r.all_addrs() {
            self.by_addr.entry(a.to_string()).or_default().push(n);
        }
        self.by_txid.insert(r.txid.clone(), n);
        self.rows.push(r);
    }

    /// Nur noch Bloecke bis `h`
    fn cut(&mut self, h: u32) {
        let keep: Vec<Row> = std::mem::take(&mut self.rows).into_iter().take_while(|r| r.h <= h).collect();
        self.by_prop.clear();
        self.by_addr.clear();
        self.by_txid.clear();
        for r in keep {
            self.push(r);
        }
        self.done = self.done.min(h);
        self.hashes.retain(|k, _| *k <= h);
        self.gen += 1;
    }

    /// Die txids eines Blocks, wie sie in der Liste stehen
    fn block(&self, h: u32) -> Vec<&str> {
        self.block_rows(h).iter().map(|r| r.txid.as_str()).collect()
    }

    pub fn block_rows(&self, h: u32) -> &[Row] {
        let a = self.rows.partition_point(|r| r.h < h);
        let b = self.rows.partition_point(|r| r.h <= h);
        &self.rows[a..b]
    }
}

pub struct List {
    pub id: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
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

impl List {
    pub fn open(dir: &Path, id: &'static str, name: &'static str, unit: &'static str, node: Node) -> Result<List, String> {
        let l = List { id, name, unit, node, rows: dir.join(format!("{id}.rows")), tip: dir.join(format!("{id}.tip")), st: RwLock::default() };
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
        replace(&self.tip, json!({"done": st.done, "rows": st.rows.len(), "hashes": hashes}).to_string().as_bytes())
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
                        eprintln!("{}: {e}", self.id);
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

    /// Eine Runde: vergleichen, ein Stueck weiter lesen. true = es kommt gleich noch mehr
    pub fn step(&self) -> Result<bool, String> {
        let tip = self.node.one("getblockcount", json!([])).map_err(told)?.as_u64().ok_or("getblockcount")? as u32;
        self.check(tip)?;
        if self.read().props.is_empty() {
            self.load_props()?;
        }
        let from = self.done() + 1;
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
            self.load_props()?;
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
            eprintln!("{}: block {to} of {tip}, {} transactions", self.id, st.rows.len());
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
            Ok(self.hashes(&h)?.into_iter().zip(at).find(|(is, (h, x))| *h <= tip && is.as_deref() == Some(x)).map(|(_, (h, _))| *h))
        };
        let mut to = done;
        if good(&known[..known.len().min(1)])? != Some(done) {
            to = good(&known)?.unwrap_or(0);
            eprintln!("{}: reorg, back from {done} to {to}", self.id);
        }
        // die letzten Bloecke noch einmal: der Omni-Index war vielleicht noch nicht so weit
        let again: Vec<u32> = (to.saturating_sub(AGAIN - 1).max(1)..=to).collect();
        let lists = self.block_lists(&again)?;
        {
            let st = self.read();
            if let Some((h, _)) = again.iter().zip(&lists).find(|(h, l)| st.block(**h) != l.iter().map(String::as_str).collect::<Vec<_>>()) {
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

    fn block_lists(&self, heights: &[u32]) -> Result<Vec<Vec<String>>, String> {
        let calls: Vec<_> = heights.iter().map(|h| ("omni_listblocktransactions", json!([h]))).collect();
        self.node.many(&calls).map_err(told)?.into_iter().map(|r| {
            let v = r.map_err(told)?;
            Ok(v.as_array().ok_or("omni_listblocktransactions: no list")?.iter().filter_map(|t| t.as_str().map(String::from)).collect())
        }).collect()
    }

    /// Alle Zeilen der Bloecke from..=to
    fn fetch(&self, from: u32, to: u32) -> Result<Vec<Row>, String> {
        // grosse Stuecke ohne eine einzige Omni-Transaktion (Testnetze) mit einer Frage ueberspringen
        if to - from > 1_000 && self.node.one("omni_listblockstransactions", json!([from, to])).map_err(told)?.as_array().is_some_and(Vec::is_empty) {
            return Ok(vec![]);
        }
        let heights: Vec<u32> = (from..=to).collect();
        let ids: Vec<(u32, u32, String)> = heights.iter().zip(self.block_lists(&heights)?).flat_map(|(h, l)| l.into_iter().enumerate().map(move |(i, t)| (*h, i as u32, t))).collect();
        let parts: Vec<&[(u32, u32, String)]> = ids.chunks(PART).collect();
        let next = std::sync::atomic::AtomicUsize::new(0);
        let work = || -> Result<Vec<(usize, Vec<Row>)>, String> {
            let mut out = Vec::new();
            loop {
                let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(part) = parts.get(n) else { return Ok(out) };
                out.push((n, self.details(part)?));
            }
        };
        let mut all: Vec<(usize, Vec<Row>)> = std::thread::scope(|s| {
            let hands: Vec<_> = (0..HANDS.min(parts.len())).map(|_| s.spawn(work)).collect();
            hands.into_iter().map(|h| h.join().unwrap_or_else(|_| Err("reading failed".into()))).collect::<Result<Vec<_>, _>>()
        })?.into_iter().flatten().collect();
        all.sort_unstable_by_key(|x| x.0);
        Ok(all.into_iter().flat_map(|x| x.1).collect())
    }

    fn details(&self, ids: &[(u32, u32, String)]) -> Result<Vec<Row>, String> {
        let calls: Vec<_> = ids.iter().map(|(_, _, t)| ("omni_gettransaction", json!([t]))).collect();
        let mut rows = Vec::with_capacity(ids.len());
        for ((h, i, txid), r) in ids.iter().zip(self.node.many(&calls).map_err(told)?) {
            rows.push(match r {
                Ok(v) if v["block"].as_u64() == Some(u64::from(*h)) => Row::new(*h, *i, txid, Some(&v)),
                Ok(_) => return Err(format!("{txid} is not in block {h} any more")),
                // der Index holt gerade auf: spaeter noch einmal, statt etwas Falsches aufzuschreiben
                Err((-28 | 0, e)) => return Err(e),
                Err(_) => Row::new(*h, *i, txid, None),
            });
        }
        // Send To Owners: die Empfaenger gehoeren zum Verlauf ihrer Adressen
        for r in rows.iter_mut().filter(|r| r.ty == 3 && r.valid) {
            let v = self.node.one("omni_getsto", json!([r.txid, "*"])).map_err(told)?;
            r.addrs = v["recipients"].as_array().into_iter().flatten().map(|x| text(&x["address"])).collect();
        }
        Ok(rows)
    }

    fn load_props(&self) -> Result<(), String> {
        let v = self.node.one("omni_listproperties", json!([])).map_err(told)?;
        let props: BTreeMap<u32, Prop> = v.as_array().ok_or("omni_listproperties: no list")?.iter().map(|p| {
            let (name, category, subcategory) = (text(&p["name"]), text(&p["category"]), text(&p["subcategory"]));
            let find = format!("{name}\n{category}\n{subcategory}").to_lowercase();
            (prop_of(&p["propertyid"]), Prop { name, category, subcategory, find, issuer: text(&p["issuer"]),
                divisible: p["divisible"].as_bool() == Some(true), nft: p["non-fungibletoken"].as_bool() == Some(true) })
        }).collect();
        self.st.write().unwrap().props = props;
        Ok(())
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::sync::{Arc, Mutex};

    /// Ein Knoten im Test: Bloecke mit Hash und Transaktionen, spricht dasselbe JSON-RPC
    #[derive(Default)]
    pub struct Fake {
        pub blocks: Vec<(String, Vec<Value>)>,
        pub extra: HashMap<String, Value>,
        pub behind: bool,
    }

    impl Fake {
        fn call(&self, m: &str, p: &Value) -> Result<Value, (i64, &'static str)> {
            let ids = |h: usize| -> Vec<Value> { self.blocks.get(h).into_iter().flat_map(|b| &b.1).map(|t| t["txid"].clone()).collect() };
            let tip = self.blocks.len() - 1;
            match m {
                "getblockcount" => Ok(json!(tip)),
                "getblockhash" => self.blocks.get(p[0].as_u64().unwrap() as usize).map(|b| json!(b.0)).ok_or((-8, "out of range")),
                "omni_listblocktransactions" => {
                    let h = p[0].as_u64().unwrap() as usize;
                    Ok(json!(if self.behind && h == tip { vec![] } else { ids(h) }))
                }
                "omni_listblockstransactions" => Ok(json!((p[0].as_u64().unwrap() as usize..=p[1].as_u64().unwrap() as usize).flat_map(ids).collect::<Vec<_>>())),
                "omni_gettransaction" => {
                    let t = self.blocks.iter().flat_map(|b| &b.1).find(|t| t["txid"] == p[0]).ok_or((-5, "not found"))?;
                    if t["broken"] == true { Err((-5, "Not a Master Protocol transaction")) } else { Ok(t.clone()) }
                }
                m => self.extra.get(m).cloned().ok_or((-32601, "no such method")),
            }
        }
    }

    pub fn node(f: Arc<Mutex<Fake>>) -> Node {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut len = 0;
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if let Some(n) = h.strip_prefix("Content-Length: ") { len = n.trim().parse().unwrap(); }
                    if h.trim().is_empty() { break; }
                }
                let mut b = vec![0; len];
                r.read_exact(&mut b).unwrap();
                let q: Value = serde_json::from_slice(&b).unwrap();
                let f = f.lock().unwrap();
                let a: Vec<Value> = q.as_array().unwrap().iter().map(|c| match f.call(c["method"].as_str().unwrap(), &c["params"]) {
                    Ok(v) => json!({"id": c["id"], "result": v, "error": null}),
                    Err((n, m)) => json!({"id": c["id"], "result": null, "error": {"code": n, "message": m}}),
                }).collect();
                let _ = write!(s, "HTTP/1.1 200 OK\r\n\r\n{}", Value::Array(a));
            }
        });
        Node { addr }
    }

    pub fn tx(n: u32, h: u32, more: Value) -> Value {
        let mut v = json!({"txid": format!("{n:064x}"), "block": h, "blocktime": 1000 + h, "valid": true, "type_int": 0, "type": "Simple Send",
            "sendingaddress": "A", "referenceaddress": "B", "propertyid": 3, "amount": "5"});
        v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        v
    }

    pub fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("omniexp-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake() -> Fake {
        let b = |h: u32, t: Vec<Value>| (format!("h{h}"), t);
        Fake {
            blocks: vec![b(0, vec![]), b(1, vec![tx(1, 1, json!({"type_int": 50}))]), b(2, vec![]),
                b(3, vec![tx(3, 3, json!({"to": 1})), tx(2, 3, json!({"valid": false, "sendingaddress": "C"}))])],
            extra: HashMap::from([("omni_listproperties".to_string(), json!([{"propertyid": 3, "name": "Three"}]))]),
            behind: false,
        }
    }

    fn list(d: &Path, f: &Arc<Mutex<Fake>>) -> List {
        List::open(d, "ltc", "Litecoin", "LTC", node(f.clone())).unwrap()
    }

    fn ids(l: &List) -> Vec<(u32, u32, u32)> {
        l.read().rows.iter().map(|r| (r.h, r.i, u32::from_str_radix(&r.txid, 16).unwrap())).collect()
    }

    #[test]
    fn rows_survive_their_file() {
        let r = Row { h: 7, i: 1, time: 9, txid: "ab".into(), ty: BUY, label: "DEx \"Purchase\"\n".into(), valid: true, prop: 3, from: "A".into(), to: "B".into(),
            amount: "0.5".into(), range: (1, 252_000_000_000), trades: vec![Trade { seller: "B".into(), prop: 3, amount: "1".into(), paid: "2".into() }],
            props: vec![4, 2_147_483_651], addrs: vec!["C".into()] };
        assert!(!r.line().contains('\n'));
        assert_eq!(Row::parse(&r.line()), Some(r.clone()));
        assert_eq!((r.all_props(), r.all_addrs()), (vec![3, 4, 2_147_483_651], vec!["A", "B", "C"]));
        assert_eq!(Row::parse(&r.line()[..40]), None);
    }

    #[test]
    fn the_order_of_the_block_is_kept_and_the_file_read_again() {
        let (d, f) = (dir("order"), Arc::new(Mutex::new(fake())));
        let l = list(&d, &f);
        assert!(!l.step().unwrap());
        let want = vec![(1, 0, 1), (3, 0, 3), (3, 1, 2)];
        assert_eq!((ids(&l), l.done()), (want.clone(), 3));
        assert_eq!(l.read().by_addr["C"], vec![2]);
        assert_eq!(l.read().by_prop[&3].len(), 3);
        drop(l);
        // ohne Knoten steht alles da
        let l = List::open(&d, "ltc", "Litecoin", "LTC", Node { addr: "127.0.0.1:1".into() }).unwrap();
        assert_eq!((ids(&l), l.done()), (want, 3));
        assert!(l.step().is_err());
    }

    #[test]
    fn a_half_written_step_is_forgotten() {
        let (d, f) = (dir("half"), Arc::new(Mutex::new(fake())));
        list(&d, &f).step().unwrap();
        let p = d.join("ltc.rows");
        let good = std::fs::read_to_string(&p).unwrap();
        std::fs::write(&p, format!("{good}{}\n[4,0,10", Row { h: 4, ..Default::default() }.line())).unwrap();
        let l = list(&d, &f);
        assert_eq!((l.read().rows.len(), l.done()), (3, 3));
        assert_eq!(std::fs::read_to_string(&p).unwrap(), good);
        // fehlt eine Zeile, faengt die Liste von vorn an
        std::fs::write(&p, good.lines().next().unwrap()).unwrap();
        let l = list(&d, &f);
        assert_eq!((l.read().rows.len(), l.done()), (0, 0));
        l.step().unwrap();
        assert_eq!(l.read().rows.len(), 3);
    }

    #[test]
    fn a_reorg_goes_back_to_the_common_block() {
        let (d, f) = (dir("reorg"), Arc::new(Mutex::new(fake())));
        let l = list(&d, &f);
        l.step().unwrap();
        {
            let mut f = f.lock().unwrap();
            f.blocks[2] = ("x2".into(), vec![tx(9, 2, json!({}))]);
            f.blocks[3] = ("x3".into(), vec![tx(2, 3, json!({}))]);
            f.blocks.push(("x4".into(), vec![]));
        }
        l.step().unwrap();
        assert_eq!((ids(&l), l.done()), (vec![(1, 0, 1), (2, 0, 9), (3, 0, 2)], 4));
        assert_eq!(l.read().by_addr.get("C"), None);
        // kuerzer als vorher
        f.lock().unwrap().blocks.truncate(3);
        l.step().unwrap();
        assert_eq!((ids(&l), l.done()), (vec![(1, 0, 1), (2, 0, 9)], 2));
    }

    #[test]
    fn a_block_the_index_had_not_read_yet_comes_later() {
        let (d, f) = (dir("late"), Arc::new(Mutex::new(Fake { behind: true, ..fake() })));
        let l = list(&d, &f);
        l.step().unwrap();
        assert_eq!((l.read().rows.len(), l.done()), (1, 3));
        f.lock().unwrap().behind = false;
        l.step().unwrap();
        assert_eq!((l.read().rows.len(), l.done()), (3, 3));
    }

    #[test]
    fn trades_payouts_and_unreadable_ones() {
        let (d, f) = (dir("kinds"), Arc::new(Mutex::new(fake())));
        {
            let mut f = f.lock().unwrap();
            f.extra.insert("omni_getsto".into(), json!({"recipients": [{"address": "R1", "amount": "1"}, {"address": "R2", "amount": "1"}]}));
            let buy = json!({"txid": format!("{:064x}", 20), "block": 4, "type": "DEx Purchase", "sendingaddress": "K",
                "purchases": [{"referenceaddress": "V", "propertyid": 8, "amountbought": "4", "amountpaid": "0.10000000"}, {"referenceaddress": "W", "propertyid": 9, "amountbought": "1", "amountpaid": "0.2"}]});
            f.blocks.push(("h4".into(), vec![buy, tx(21, 4, json!({"type_int": 3})), tx(22, 4, json!({"broken": true})),
                tx(23, 4, json!({"type_int": 5, "amount": 2, "tokenstart": 7, "tokenend": 8})), tx(24, 4, json!({"type_int": 4, "propertyid": null, "subsends": [{"propertyid": 11}]}))]));
        }
        let l = list(&d, &f);
        l.step().unwrap();
        let st = l.read();
        let b = st.block_rows(4);
        assert_eq!((b[0].ty, b[0].valid, b[0].prop, b[0].to.as_str(), b[0].trades.len()), (BUY, true, 8, "V", 2));
        assert_eq!((st.by_prop[&9].len(), st.by_addr["W"].len(), st.by_addr["R2"].len(), st.by_prop[&11].len()), (1, 1, 1, 1));
        assert_eq!((b[2].ty, b[2].valid), (UNREADABLE, false));
        assert_eq!((b[3].amount.as_str(), b[3].range), ("2", (7, 8)));
    }
}
