//! Explorer fuer Apps: GET /r/explorer/<name>?args=<JSON-Objekt> (die Page-API von Arcade V1.0, arcade-v1 arcaded
//! explorer.rs page_read, docs/API.md "The explorer for apps"). Die eingeschriebene App "Arcade Explorer" liest damit
//! die Ketten der Arcade, auf der sie laeuft; ohne diese Route blieb sie bei "Waiting for arcaded…" stehen.
//!
//! Antwort wie dort: {"ok": true, "result": ...} oder {"ok": false, "error": ...}; Name /r/explorer/chains = chains.list.
//! Nur oeffentliche Daten der Chains, nur Lesen, ohne Anmeldung (CORS * wie das uebrige /r/).
//!
//! Eigener Code. Quellen:
//!   - die Ketten, die chaind-ng hier fuehrt (share::chains, seit 2026-12-21 keine feste Liste mehr): am Lese-Port
//!     (nur Lesen, ohne Cookie).
//!   - ARCADE Testnet: der eigene Knoten (arcnode); er kennt jede Transaktion und wer sie ausgab.
//!   - jede andere Kette, bei der Leihen an ist (Nutzer 2026-12-09): ueber die Teiler im Mesh (borrow.rs). Bloecke und
//!     Transaktionen werden dort geprueft; unverbraucht und das Guthaben einer Adresse sagt der Teiler. Damit Besucher
//!     die Teiler nicht ueberlasten: Antworten werden kurz gemerkt, wenige Abfragen zugleich, Adressen je Minute begrenzt.
//!
//! Gebaut sind summary, blocks, block, tx, address, mempool, search (und chains); auf tPEP und tARC dazu die Seiten des
//! Arcade-Ledgers (ledger.rs, seit 2026-12-22): Tokens, Inschriften, @namen, Reaktionen, App-Eintraege. Ord-Inschriften,
//! BRC-Tokens, Namen und Maps nicht: dafuer wird kein Index gemeldet, die App blendet diese Seiten dann selbst aus.
//! Eine Transaktion gibt der eigene Knoten selbst her, auch eine wartende (seit 2026-12-28, eigene Transaktionsseite /tx/:
//! kein ganzer Block mehr je Eingang). Grenze (offen gesagt): solange sein TX-Index noch aufbaut, nur in hier schon gelesenen
//! und den letzten Bloecken. Adressen: Guthaben aus den unverbrauchten Coins, kein Verlauf.

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256, Tx};
use serde_json::{json, Value};

use crate::App;

type R = Result<Value, String>;

/// Was die App lesen darf (wie PAGE_READS der Referenz, soweit hier gebaut); alles andere: 404
const READS: &[&str] = &["chains", "summary", "blocks", "block", "tx", "address", "mempool", "search"];
/// Dazu, was der eigene Ledger weiss (tPEP, tARC)
const LEDGER_READS: &[&str] = &["ledger", "ledger_tokens", "ledger_token", "ledger_inscriptions", "ledger_inscription", "tag", "a_reactions", "a_replies", "a_records"];

/// Und der Speicher der ARCADE-Chain, aus dem eigenen Knoten (arcnode stats.rs), fuer ARCADE Storage: nur lesen
const STORAGE_READS: &[&str] = &["arc_storage_summary", "arc_segments", "arc_holders", "arc_payouts"];

/// So viele der letzten Bloecke werden nach einer unbekannten Transaktion durchsucht
const SCAN_BACK: u32 = 12;
/// Transaktionen einer Blockseite (wie die Referenz)
const BLOCK_TXS: usize = 500;
/// gemerkte txid -> Hoehe (je Kette, aus hier gelesenen Bloecken)
const KNOWN_MOST: usize = 400_000;

/// Geliehen: so lange gilt eine Antwort (s); eine Adresse laenger
const KEEP: u64 = 20;
const KEEP_ADDRESS: u64 = 120;
/// Geliehen: so viele Abfragen zugleich; ebenso viele schwere auf eigenen Ketten (Bloecke von der Festplatte)
const AT_ONCE: usize = 4;
/// So lange wartet eine schwere Abfrage einer eigenen Kette auf einen freien Platz
const PATIENCE: Duration = Duration::from_secs(3);
/// So viele Vor-Transaktionen werden fuer Werte und Gebuehr geholt, und so lange (alte Bloecke von Bitcoin liegen auf der
/// Festplatte: bis zu einer halben Sekunde je Stueck)
const PREVS: usize = 50;
const PREVS_TIME: Duration = Duration::from_secs(3);
/// Von so vielen Ausgaben sagt die Antwort, ob sie schon ausgegeben sind
const SPENT_OF: usize = 50;
/// geliehen kostet jede einen ganzen Block von einem Teiler
const PREVS_LENT: usize = 5;

#[derive(Clone, Copy, PartialEq)]
enum Src {
    Own(&'static str),
    Arc,
    Borrowed,
}

struct Ctx {
    /// wie die App die Kette nennt (bei geliehenen der Schluessel von arcade-v1: pep, peptest, doge …)
    key: &'static str,
    net: &'static str,
    unit: &'static str,
    src: Src,
    p: &'static ChainParams,
}

impl Ctx {
    fn call(&self, method: &str, params: Value) -> R {
        match self.src {
            Src::Own(port) => crate::wallets::share_rpc(port, method, params),
            Src::Arc => crate::arc::one(method, params),
            Src::Borrowed => self.many(vec![(method.to_string(), params)])?.pop().ok_or("no answer")?,
        }
    }

    /// Mehrere Aufrufe in einer Anfrage, je Aufruf sein Ergebnis (ARCADE und geliehene Ketten)
    fn many(&self, calls: Vec<(String, Value)>) -> Result<Vec<R>, String> {
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let a = match self.src {
            Src::Own(port) => return crate::wallets::share_batch(port, &calls.iter().map(|(m, p)| (m.as_str(), p.clone())).collect::<Vec<_>>()),
            Src::Arc => crate::arc::call(&calls)?,
            Src::Borrowed => crate::borrow::call(self.net, &calls)?.1,
        };
        Ok(a.into_iter().map(|x| match x.get("r") {
            Some(r) => Ok(r.clone()),
            None => Err(x["e"].as_str().or(x["e"][1].as_str()).or(x["e"]["message"].as_str()).unwrap_or("not found").to_string()),
        }).collect())
    }
}

/// Alle Ketten des Explorers: eigene Knoten, ARCADE, dann jede andere, bei der Leihen an ist
fn all() -> Vec<Ctx> {
    // eigene Knoten (Nutzer 2026-12-21: "auch raus", keine feste Liste): wie das Wallet aus share::chains(); Schluessel =
    // Netz (kot, ltc, ltctest, btc, btctest wie bisher), Regeln wie wallets.rs params
    let mut v: Vec<Ctx> = crate::wallets::own_nets().into_iter().filter_map(|(net, port)| {
        let p = crate::wallets::params(net)?;
        // ARCADE: arcnode antwortet anders als chaind, dafuer ist arc.rs da
        let src = if net == crate::arc::NET { Src::Arc } else { Src::Own(port) };
        Some(Ctx { key: net, net, unit: crate::wallets::unit(net), src, p })
    }).collect();
    // ARCADE geliehen, wenn arcnode hier nicht laeuft: Kennungen aus den Koepfen, denen arc.rs folgt
    if v.iter().all(|x| x.net != crate::arc::NET) && crate::wallets::borrow_on(crate::arc::NET) {
        v.push(Ctx { key: crate::arc::NET, net: crate::arc::NET, unit: crate::wallets::unit(crate::arc::NET), src: Src::Arc, p: crate::arc::params() });
    }
    for l in crate::borrow::lendable() {
        if v.iter().all(|x| x.net != l.net) && crate::wallets::borrow_on(l.net) {
            v.push(Ctx { key: l.params.key, net: l.net, unit: crate::wallets::unit(l.net), src: Src::Borrowed, p: l.params });
        }
    }
    v
}

fn ctx(key: &str) -> Result<Ctx, String> {
    // zuletzt der Schluessel aus den Regeln: alte Links auf eine frueher geliehene Kette (peptest) bleiben gueltig
    let v = all();
    let at = v.iter().position(|x| x.key == key || x.net == key).or_else(|| v.iter().position(|x| x.p.key == key));
    at.and_then(|i| v.into_iter().nth(i)).ok_or_else(|| format!("{key} is not a chain on this arcade"))
}

/// Ein Platz fuer eine laufende Abfrage (an Teiler, oder eine schwere am eigenen Knoten); beim Verlassen wieder frei
struct Slot(&'static AtomicUsize);
static BUSY: AtomicUsize = AtomicUsize::new(0);
static BUSY_OWN: AtomicUsize = AtomicUsize::new(0);
impl Slot {
    fn take(busy: &'static AtomicUsize) -> Option<Slot> {
        busy.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| (n < AT_ONCE).then_some(n + 1)).ok().map(|_| Slot(busy))
    }
    fn wait(busy: &'static AtomicUsize, most: Duration) -> Option<Slot> {
        let until = Instant::now() + most;
        loop {
            if let Some(s) = Slot::take(busy) {
                return Some(s);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Eine Antwort einer geliehenen Kette: gemerkt oder (bei freiem Platz) gefragt
fn kept(key: String, keep: u64, ask: impl FnOnce() -> R) -> R {
    static K: OnceLock<Mutex<HashMap<String, (u64, R)>>> = OnceLock::new();
    let k = K.get_or_init(Default::default);
    if let Some((at, r)) = k.lock().unwrap().get(&key) {
        if crate::now().saturating_sub(*at) < keep {
            return r.clone();
        }
    }
    let _slot = Slot::take(&BUSY).ok_or("many are reading borrowed chains right now – try again in a moment")?;
    let r = ask();
    let mut g = k.lock().unwrap();
    if g.len() >= 500 {
        g.clear();
    }
    g.insert(key, (crate::now(), r.clone()));
    r
}

/// GET /r/explorer/<name>?args=<json>; None fuer jeden anderen Pfad
pub fn page_read(app: &App, path: &str, query: &str) -> Option<(u16, Value)> {
    let name = path.strip_prefix("/r/explorer/")?;
    if !READS.contains(&name) && !LEDGER_READS.contains(&name) && !STORAGE_READS.contains(&name) {
        return Some((404, json!({"ok": false, "error": format!("the explorer has no read called {name} on this arcade")})));
    }
    let args = match query.split('&').find_map(|kv| kv.strip_prefix("args=")) {
        None => json!({}),
        Some(a) => match serde_json::from_str::<Value>(&pct_decode(a)) {
            Ok(v @ Value::Object(_)) => v,
            _ => return Some((400, json!({"ok": false, "error": "args must be a JSON object"}))),
        },
    };
    Some(match answer(app, name, &args) {
        Ok(v) => (200, json!({"ok": true, "result": v})),
        Err(e) => (400, json!({"ok": false, "error": e})),
    })
}

pub(crate) fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'%' if i + 2 < b.len() => match std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok()).ok_or(()) {
                Ok(x) => {
                    out.push(x);
                    i += 3;
                    continue;
                }
                Err(_) => out.push(b'%'),
            },
            b'+' => out.push(b' '),
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Der Schluessel, der den ersten Eingang einer Transaktion unterschrieben hat (social.rs: wer sie geschrieben hat). Nur auf
/// Ketten mit eigenem Knoten und ohne Suche in Bloecken: eine Seite darf nach beliebigen Kennungen fragen
pub fn first_key(chain: &str, txid: &str) -> Option<[u8; 20]> {
    let x = ctx(chain).ok()?;
    if !(matches!(x.src, Src::Own(_)) || own_node(&x)) {
        return None;
    }
    let (t, _) = find_tx(&x, &Hash256::from_hex(txid).ok()?, false).ok()??;
    let a = input_address(x.p, t.inputs.first()?)?;
    let h = crate::home::key_hash(&a)?;
    // ein Skript-Hash sieht aehnlich aus, ist aber kein Schluessel: Trinkgeld dorthin waere verloren
    (crate::b58check(x.p.p2pkh_version, &h) == a).then_some(h)
}

fn answer(app: &App, name: &str, a: &Value) -> R {
    if name == "chains" {
        return Ok(chains());
    }
    // von der ARCADE-Chain, gleich welche Kette die Frage nennt (wie v1)
    if STORAGE_READS.contains(&name) {
        return kept(format!("{name} {a}"), KEEP, || {
            let mut v = crate::arc::one("arcade_storage", json!([name, a]))?;
            crate::svc::name_nodes(&mut v);
            Ok(v)
        });
    }
    let key = a["chain"].as_str().unwrap_or(crate::home::home().net);
    let x = ctx(key)?;
    if x.src == Src::Borrowed {
        let keep = if name == "address" { KEEP_ADDRESS } else { KEEP };
        return kept(format!("{} {name} {a}", x.net), keep, || read(app, &x, name, a));
    }
    // was Bloecke von der Festplatte liest, laeuft auch am eigenen Knoten nicht beliebig oft zugleich
    let _slot = match name {
        "tx" | "block" | "address" => Some(Slot::wait(&BUSY_OWN, PATIENCE).ok_or("many are reading this chain right now – try again in a moment")?),
        _ => None,
    };
    read(app, &x, name, a)
}

fn read(app: &App, x: &Ctx, name: &str, a: &Value) -> R {
    let s = |k: &str| a[k].as_str().map(str::to_string).or_else(|| a[k].as_u64().map(|n| n.to_string()));
    match name {
        "summary" => summary(x),
        "blocks" => {
            let tip = tip(x)?;
            let before = a["before"].as_u64().map(|b| b.min(tip as u64 + 1) as u32).unwrap_or(tip + 1);
            let n = a["n"].as_u64().or(a["limit"].as_u64()).unwrap_or(20).clamp(1, 100) as u32;
            Ok(json!(blocks(x, before, n)))
        }
        "block" => block(x, &s("id").ok_or("give a height or block hash")?),
        "tx" => tx(x, &s("txid").ok_or("give a txid")?),
        "address" => address(x, &s("address").ok_or("give an address")?),
        "mempool" => mempool(x),
        "search" => search(app, x, &s("q").ok_or("type something to search for")?),
        n if LEDGER_READS.contains(&n) => ledger(x, n, a),
        _ => Err("unknown read".into()),
    }
}

/// Die Indexe, die die App als vorhanden sieht
fn indexes(x: &Ctx) -> &'static [&'static str] {
    if crate::ledger::on(x.net) { &["ledger"] } else { &[] }
}

/// Eine Ledger-Seite; die Guthaben hinter einem @namen kennt nur der Knoten
fn ledger(x: &Ctx, name: &str, a: &Value) -> R {
    if !crate::appchain::is_app_net(x.net) {
        return Err(format!("{} has no arcade ledger", x.p.name));
    }
    let mut v = crate::ledger::explore(x.net, name, a)?;
    // Vorschauen aus den Dateien, die hier schon geprueft liegen
    match name {
        "ledger" => previews(&mut v["latest"], 96 << 10),
        "ledger_inscriptions" => previews(&mut v["items"], 96 << 10),
        "ledger_inscription" => v["content"] = preview(v["txid"].as_str().unwrap_or(""), 4 << 20),
        _ => {}
    }
    if name == "tag" {
        for r in v["addresses"].as_array_mut().into_iter().flatten().take(10) {
            r["balance"] = r["address"].as_str().and_then(|a| balance(x, a).ok()).map(|b| b.0).into();
        }
    }
    Ok(v)
}

fn previews(rows: &mut Value, cap: usize) {
    for r in rows.as_array_mut().into_iter().flatten() {
        r["content"] = preview(r["txid"].as_str().unwrap_or(""), cap);
    }
}

/// Text bis 64 KiB, Bilder bis `cap` ganz, sonst nur Art und Groesse (arcade-v1 explorer.rs ledger_content)
fn preview(txid: &str, cap: usize) -> Value {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let Some((i, b)) = crate::appnets::content(txid) else { return json!({"kind": "missing", "error": "its content is not on this arcade"}) };
    let base = i.ctype.split(';').next().unwrap_or("").trim().to_lowercase();
    if base.starts_with("text/") || base == "application/json" {
        json!({"type": i.ctype, "kind": if base == "text/html" { "html" } else { "text" }, "text": String::from_utf8_lossy(&b[..b.len().min(64 << 10)]), "size": b.len()})
    } else if base.starts_with("image/") && b.len() <= cap {
        json!({"type": i.ctype, "kind": "image", "data": format!("data:{base};base64,{}", STANDARD.encode(&b)), "size": b.len()})
    } else {
        json!({"type": i.ctype, "kind": "other", "size": b.len()})
    }
}

fn sum(coins: &[Value]) -> u64 {
    coins.iter().map(|c| c["sats"].as_u64().or(c["value"].as_u64()).unwrap_or(0)).sum()
}

// ------------------------------------------------------------------ Ketten

fn chains() -> Value {
    Value::Array(all().iter().map(|x| {
        let borrowed = !own_node(x);
        // geliehen: die Hoehe aus den Angeboten, ohne Anfrage (ARCADE: die gefolgten Koepfe)
        let t = if x.src == Src::Borrowed { crate::borrow::offered_height(x.net) } else { tip(x).ok().map(u64::from) };
        json!({"key": x.key, "name": x.p.name, "installed": !borrowed && t.is_some(), "home": false, "borrowed": borrowed && t.is_some(),
            "indexes": indexes(x), "tip": t, "mode": if borrowed { "borrowed" } else { "own node" }})
    }).collect())
}

/// Laeuft die Kette hier selbst (chaind oder, ARCADE, arcnode)?
fn own_node(x: &Ctx) -> bool {
    matches!(x.src, Src::Own(_)) || (x.src == Src::Arc && crate::arc::own())
}

fn tip(x: &Ctx) -> Result<u32, String> {
    if x.src == Src::Arc {
        return crate::arc::status()["headers"].as_u64().map(|h| h as u32).ok_or_else(|| "ARCADE: no headers yet".into());
    }
    x.call("getblockcount", json!([]))?.as_u64().map(|t| t as u32).ok_or_else(|| "no height".into())
}

fn hash_at(x: &Ctx, h: u32) -> Result<String, String> {
    if x.src == Src::Arc {
        return crate::arc::id_at(h as u64).map(|i| i.to_hex()).ok_or_else(|| format!("no block {h}"));
    }
    x.call("getblockhash", json!([h]))?.as_str().map(String::from).ok_or_else(|| format!("no block {h}"))
}

/// Kopf eines Blocks als (Hoehe, Zeit) aus getblockheader
fn header(x: &Ctx, hash: &str) -> Result<(u32, u64), String> {
    if x.src == Src::Arc {
        // ARCADE: der Block selbst (borrow.rs prueft ihn gegen die gefolgten Koepfe), seine Hoehe und Zeit
        let raw = hex::decode(x.call("getblock", json!([hash, 0]))?.as_str().ok_or("block not available")?).map_err(|_| "block unreadable".to_string())?;
        return crate::arc::height_time(&raw);
    }
    let v = x.call("getblockheader", json!([hash, true]))?;
    Ok((v["height"].as_u64().ok_or("unknown block")? as u32, v["time"].as_u64().unwrap_or(0)))
}

fn block_row(x: &Ctx, h: u32) -> Option<Value> {
    let hash = hash_at(x, h).ok()?;
    let (_, time) = header(x, &hash).ok()?;
    Some(json!({"height": h, "hash": hash, "time": time, "inscriptions": null}))
}

fn blocks(x: &Ctx, before: u32, n: u32) -> Vec<Value> {
    if x.src == Src::Borrowed {
        return borrowed_rows(x, before, n).unwrap_or_default();
    }
    (before.saturating_sub(n)..before).rev().filter_map(|h| block_row(x, h)).collect()
}

/// Geliehen: alle Hashes in einer Anfrage, dann alle Koepfe (aufsteigend: jeder wird gegen den darunter geprueft)
fn borrowed_rows(x: &Ctx, before: u32, n: u32) -> Result<Vec<Value>, String> {
    let heights: Vec<u32> = (before.saturating_sub(n)..before).collect();
    let hashes = x.many(heights.iter().map(|h| ("getblockhash".to_string(), json!([h]))).collect())?;
    let have: Vec<(u32, String)> = heights.into_iter().zip(hashes).filter_map(|(h, r)| Some((h, r.ok()?.as_str()?.to_string()))).collect();
    let heads = x.many(have.iter().map(|(_, id)| ("getblockheader".to_string(), json!([id, false]))).collect())?;
    let mut rows: Vec<Value> = have.into_iter().zip(heads).filter_map(|((h, id), r)| {
        Some(json!({"height": h, "hash": id, "time": raw_time(r.ok()?.as_str()?)?, "inscriptions": null}))
    }).collect();
    rows.reverse();
    Ok(rows)
}

/// Die Zeit aus einem rohen Kopf
fn raw_time(hexs: &str) -> Option<u32> {
    let raw = hex::decode(hexs.get(..160)?).ok()?;
    Some(arcade_chain::Header::parse(raw.as_slice().try_into().ok()?).time)
}

/// Die Hoehe eines geliehenen Blocks: genannt, oder aus seiner Coinbase (BIP34)
fn borrowed_height(x: &Ctx, hash: &str) -> Result<u32, String> {
    let raw = x.call("getblock", json!([hash, 0]))?;
    let b = hex::decode(raw.as_str().unwrap_or("")).ok().and_then(|r| Block::parse_with(&r, &x.p.format).ok()).ok_or("block unreadable")?;
    crate::borrow::coinbase_height(x.p, &b).ok_or_else(|| "this block does not say its height – look it up by height".to_string())
}

/// Ein Block, roh gelesen und zerlegt; seine Transaktionen werden gemerkt (txid -> Hoehe)
fn raw_block(x: &Ctx, hash: &str, height: u32) -> Result<Block, String> {
    let hexs = x.call("getblock", json!([hash, 0]))?;
    let raw = hex::decode(hexs.as_str().ok_or("block not available")?).map_err(|_| "block unreadable".to_string())?;
    let b = if x.src == Src::Arc { crate::arc::stored(&raw)? } else { Block::parse_with(&raw, &x.p.format).map_err(|e| format!("block unreadable: {e}"))? };
    remember(x.key, height, &b);
    Ok(b)
}

fn known() -> &'static Mutex<HashMap<(&'static str, [u8; 32]), u32>> {
    static K: OnceLock<Mutex<HashMap<(&'static str, [u8; 32]), u32>>> = OnceLock::new();
    K.get_or_init(Default::default)
}

fn remember(key: &'static str, height: u32, b: &Block) {
    let mut k = known().lock().unwrap();
    if k.len() + b.txs.len() > KNOWN_MOST {
        k.clear();
    }
    for t in &b.txs {
        k.insert((key, t.txid.0), height);
    }
}

fn summary(x: &Ctx) -> R {
    let t = tip(x)?;
    if x.src == Src::Borrowed {
        let rows = borrowed_rows(x, t + 1, 8)?;
        let pool = crate::borrow::pool(x.net);
        let bytes: usize = pool.iter().filter_map(|i| crate::borrow::pool_tx(x.net, &Hash256::from_hex(i).ok()?)).map(|r| r.len()).sum();
        return Ok(json!({"chain": x.key, "name": x.p.name, "unit": x.unit, "indexes": indexes(x), "borrowed": true, "tip": t, "tip_time": rows.first().map(|r| r["time"].clone()),
            "mempool": {"count": pool.len(), "bytes": bytes}, "blocks": rows, "links": 0}));
    }
    let tip_time = hash_at(x, t).ok().and_then(|h| header(x, &h).ok()).map(|h| h.1);
    let m = x.call("getmempoolinfo", json!([]))?;
    let (count, bytes) = (m["size"].as_u64().unwrap_or(0) as usize, m["bytes"].clone());
    Ok(json!({"chain": x.key, "name": x.p.name, "unit": x.unit, "indexes": indexes(x), "tip": t, "tip_time": tip_time,
        "mempool": {"count": count, "bytes": bytes}, "blocks": blocks(x, t + 1, 8), "links": 0}))
}

fn block(x: &Ctx, id: &str) -> R {
    let id = id.trim();
    let mut asked = None;
    let hash = if id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()) {
        id.to_ascii_lowercase()
    } else {
        let h: u32 = id.replace(',', "").parse().map_err(|_| format!("{id} is not a height or block hash"))?;
        asked = Some(h);
        hash_at(x, h).map_err(|_| format!("no block {h} on {} yet", x.p.name))?
    };
    let height = match (x.src, asked) {
        (Src::Borrowed, Some(h)) => h,
        (Src::Borrowed, None) => borrowed_height(x, &hash)?,
        _ => header(x, &hash)?.0,
    };
    let t = tip(x)?;
    let b = raw_block(x, &hash, height)?;
    let best = hash_at(x, height).ok().as_deref() == Some(hash.as_str());
    let next = if best && height < t { hash_at(x, height + 1).ok() } else { None };
    let txs: Vec<Value> = b
        .txs
        .iter()
        .take(BLOCK_TXS)
        .map(|tx| {
            json!({"txid": tx.txid.to_hex(), "coinbase": tx.is_coinbase(), "inputs": tx.inputs.len(), "outputs": tx.outputs.len(),
                "out": tx.outputs.iter().map(|o| o.value).sum::<u64>(), "size": tx.raw.len(), "inscription": false})
        })
        .collect();
    let hd = &b.header;
    let v = json!({"height": height, "hash": hash, "prev": hd.prev.to_hex(), "next": next, "time": hd.time,
        "bits": format!("{:08x}", hd.bits), "nonce": hd.nonce, "version": hd.version, "merkle_root": hd.merkle_root.to_hex(),
        "best": best, "confirmations": if best { t.saturating_sub(height) + 1 } else { 0 },
        "tx_count": b.txs.len(), "size": b.encode().len(), "txs": txs, "inscriptions": null, "unit": x.unit});
    Ok(v)
}

// ------------------------------------------------------------------ Transaktionen

/// Eine Transaktion und ihre Hoehe (None: wartet). Der eigene Knoten gibt sie selbst her; baut sein TX-Index noch auf, hier
/// gelesene Bloecke und (mit `scan`) die letzten SCAN_BACK. Geliehen: was Teiler melden, dann unser Index (lentd)
fn find_tx(x: &Ctx, txid: &Hash256, scan: bool) -> Result<Option<(Tx, Option<u32>)>, String> {
    if x.src == Src::Arc && own_node(x) {
        // arcnode kennt jede Transaktion, auch die wartenden
        let Ok(v) = x.call("getrawtransaction", json!([txid.to_hex(), true])) else { return Ok(None) };
        return Ok(tx_from(x, v["hex"].as_str()).map(|t| (t, tx_height(&v))));
    }
    if matches!(x.src, Src::Own(_)) {
        match x.call("getrawtransaction", json!([txid.to_hex()])) {
            Ok(v) => match told(x, &v) {
                Some(Told::Plain(t)) if t.txid == *txid => return Ok(Some((*t, tx_height(&v)))),
                Some(Told::Private) => return Err(PRIVATE.into()),
                _ => {}
            },
            Err(e) if e == crate::wallets::SILENT => return Err(crate::wallets::plain(x.net, &e)),
            Err(_) => {}
        }
    } else if let Some(t) = crate::borrow::pool_tx(x.net, txid).and_then(|r| Tx::parse_with(&r, &x.p.format).ok()) {
        return Ok(Some((t, None)));
    } else if let Some((h, raw)) = crate::lent::tx(x.net, &txid.to_hex()) {
        // unser Index nennt den Block, lentd holt ihn und sieht nach
        return Ok(Tx::parse_with(&raw, &x.p.format).ok().filter(|t| t.txid == *txid).map(|t| (t, Some(h))));
    }
    let at = known().lock().unwrap().get(&(x.key, txid.0)).copied();
    let in_block = |h: u32| -> Result<Option<(Tx, Option<u32>)>, String> {
        let b = raw_block(x, &hash_at(x, h)?, h)?;
        Ok(b.txs.into_iter().find(|t| t.txid == *txid).map(|t| (t, Some(h))))
    };
    if let Some(h) = at {
        if let Some(f) = in_block(h)? {
            return Ok(Some(f));
        }
    }
    if !scan {
        return Ok(None);
    }
    let t = tip(x)?;
    for h in (t.saturating_sub(SCAN_BACK - 1)..=t).rev() {
        if Some(h) == at {
            continue;
        }
        if let Some(f) = in_block(h)? {
            return Ok(Some(f));
        }
    }
    Ok(None)
}

/// Was der eigene Knoten als Transaktion hergibt: eine gewoehnliche (ein MWEB-Teil ist abgetrennt, so steht sie im Block), oder
/// eine reine MWEB-Transaktion, in der es nichts zu zeigen gibt
enum Told {
    Plain(Box<Tx>),
    Private,
}

fn told(x: &Ctx, v: &Value) -> Option<Told> {
    let raw = hex::decode(v["hex"].as_str()?).ok()?;
    let part = if x.p.format.mweb { crate::mweb::split(&raw).ok()? } else { None };
    match part {
        Some((_, _, true)) => Some(Told::Private),
        Some((plain, _, false)) => Tx::parse_with(&plain, &x.p.format).ok().map(|t| Told::Plain(Box::new(t))),
        None => Tx::parse_with(&raw, &x.p.format).ok().map(|t| Told::Plain(Box::new(t))),
    }
}

/// Von MWEB zu MWEB: Betrag, Absender und Empfaenger stehen nirgends lesbar, und im Block bleibt keine Transaktion zurueck
const PRIVATE: &str = "a private MWEB transaction";

/// Die Hoehe aus chainds getrawtransaction (None: sie wartet noch oder ist nicht bekannt)
fn tx_height(v: &Value) -> Option<u32> {
    v["height"].as_u64().and_then(|h| u32::try_from(h).ok())
}

fn tx_from(x: &Ctx, hexs: Option<&str>) -> Option<Tx> {
    Tx::parse_with(&hex::decode(hexs?).ok()?, &x.p.format).ok()
}

/// Die Vor-Transaktionen der Eingaenge: hoechstens PREVS, am eigenen Knoten einzeln und hoechstens PREVS_TIME lang, bei ARCADE
/// in einer Anfrage; geliehen hoechstens PREVS_LENT, zugleich (unser Index nennt den Block, der dafuer noch einmal geholt wird)
fn prevs(x: &Ctx, t: &Tx) -> HashMap<[u8; 32], Tx> {
    if t.is_coinbase() {
        return HashMap::new();
    }
    let mut ids: Vec<Hash256> = Vec::new();
    let most = if x.src == Src::Borrowed { PREVS_LENT } else { PREVS };
    for i in &t.inputs {
        if ids.len() < most && !ids.contains(&i.prevout.txid) {
            ids.push(i.prevout.txid);
        }
    }
    if x.src == Src::Borrowed {
        let got: Vec<Option<Tx>> = std::thread::scope(|s| {
            let all: Vec<_> = ids.iter().map(|i| s.spawn(move || Tx::parse_with(&crate::lent::raw_tx(x.net, &i.to_hex())?, &x.p.format).ok().filter(|t| t.txid == *i))).collect();
            all.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        return got.into_iter().flatten().map(|t| (t.txid.0, t)).collect();
    }
    if let Src::Own(port) = x.src {
        return own_prevs(x, port, &ids);
    }
    x.many(ids.iter().map(|i| ("getrawtransaction".to_string(), json!([i.to_hex()]))).collect()).unwrap_or_default().into_iter()
        .filter_map(|r| tx_from(x, r.ok()?.as_str())).map(|t| (t.txid.0, t)).collect()
}

/// Dasselbe am eigenen Knoten: vier zugleich, jede fuer sich, und nach PREVS_TIME ist Schluss (was fehlt, steht ohne Wert da)
fn own_prevs(x: &Ctx, port: &str, ids: &[Hash256]) -> HashMap<[u8; 32], Tx> {
    let (until, next, got) = (Instant::now() + PREVS_TIME, AtomicUsize::new(0), Mutex::new(HashMap::new()));
    std::thread::scope(|s| {
        for _ in 0..ids.len().min(4) {
            s.spawn(|| loop {
                let left = until.saturating_duration_since(Instant::now());
                let Some(id) = ids.get(next.fetch_add(1, Ordering::SeqCst)).filter(|_| left > Duration::from_millis(5)) else { return };
                let v = crate::wallets::share_within(port, "getrawtransaction", json!([id.to_hex()]), left);
                if let Some(Told::Plain(t)) = v.ok().and_then(|v| told(x, &v)).filter(|t| matches!(t, Told::Plain(t) if t.txid == *id)) {
                    got.lock().unwrap().insert(id.0, *t);
                }
            });
        }
    });
    got.into_inner().unwrap()
}

/// Wer die ersten Ausgaben ausgab: arcnode sagt es genau; der eigene Knoten (gettxout) und bei geliehenen Ketten unser Index
/// wissen nur, dass es geschah
fn spends(x: &Ctx, t: &Tx) -> Vec<Value> {
    let id = t.txid.to_hex();
    let n = t.outputs.len().min(SPENT_OF);
    let ask = |m: &str, f: &dyn Fn(usize) -> Value| x.many((0..n).map(|k| (m.to_string(), f(k))).collect()).unwrap_or_default();
    match x.src {
        Src::Own(_) => ask("gettxout", &|k| json!([id, k])).into_iter().enumerate()
            .map(|(k, r)| if matches!(r, Ok(Value::Null)) && t.outputs[k].script_pubkey.first() != Some(&0x6a) { json!({"txid": null, "vin": null}) } else { Value::Null }).collect(),
        Src::Arc if own_node(x) => ask("getspender", &|k| json!([id, k])).into_iter().map(|r| r.unwrap_or(Value::Null)).collect(),
        Src::Arc => Vec::new(),
        Src::Borrowed => crate::lent::spent(x.net, &id, n).unwrap_or_default().into_iter().enumerate()
            .map(|(k, gone)| if gone && t.outputs[k].script_pubkey.first() != Some(&0x6a) { json!({"txid": null, "vin": null}) } else { Value::Null }).collect(),
    }
}

/// Adresse eines Ausgabe-Skripts (P2PKH, P2SH; SegWit auf Ketten mit bech32; Quantum Q auf Kotia)
pub(crate) fn address_of(p: &ChainParams, s: &[u8]) -> Option<String> {
    if s.len() == 25 && s[0] == 0x76 && s[1] == 0xa9 && s[2] == 20 && s[23] == 0x88 && s[24] == 0xac {
        return Some(crate::b58check(p.p2pkh_version, &s[3..23]));
    }
    if s.len() == 23 && s[0] == 0xa9 && s[1] == 20 && s[22] == 0x87 {
        return Some(crate::b58check(p.p2sh_version, &s[2..22]));
    }
    if let (Some("pq"), Some(v)) = (crate::wallets::kind_of(s), crate::wallets::pq_version(p)) {
        return Some(crate::b58check(v, &s[1..21]));
    }
    let hrp = p.bech32_hrp?;
    if s.len() >= 4 && s.len() <= 42 && (s[0] == 0 || (0x51..=0x60).contains(&s[0])) && s[1] as usize == s.len() - 2 {
        let ver = if s[0] == 0 { 0 } else { s[0] - 0x50 };
        return Some(segwit_encode(hrp, ver, &s[2..]));
    }
    None
}

/// Zum Anzeigen: auch ein Ausgang an den blossen Schluessel (P2PK, so zahlt Kotia den Stake aus) bekommt die Adresse dieses Schluessels.
/// Fuer Guthaben zaehlt allein `address_of`
fn shown_address(p: &ChainParams, s: &[u8]) -> Option<String> {
    let key = match s {
        [33, key @ .., 0xac] if key.len() == 33 => key,
        [65, key @ .., 0xac] if key.len() == 65 => key,
        _ => return address_of(p, s),
    };
    Some(crate::b58check(p.p2pkh_version, &crate::hash160(key)))
}

fn segwit_encode(hrp: &str, ver: u8, prog: &[u8]) -> String {
    const BECH: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
    let mut d = vec![ver];
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in prog {
        acc = (acc << 8) | *b as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            d.push(((acc >> bits) & 31) as u8);
        }
    }
    if bits > 0 {
        d.push(((acc << (5 - bits)) & 31) as u8);
    }
    let mut v: Vec<u8> = hrp.bytes().map(|c| c >> 5).collect();
    v.push(0);
    v.extend(hrp.bytes().map(|c| c & 31));
    v.extend(&d);
    v.extend([0u8; 6]);
    let m = crate::wallets::polymod(&v) ^ if ver == 0 { 1 } else { 0x2bc830a3 };
    for i in 0..6 {
        d.push(((m >> (5 * (5 - i))) & 31) as u8);
    }
    format!("{hrp}1{}", d.iter().map(|x| BECH[*x as usize] as char).collect::<String>())
}

/// Letzter Push eines Skripts (der Pubkey bei P2PKH, das Redeem-Skript bei P2SH)
fn last_push(s: &[u8]) -> Option<&[u8]> {
    let (mut i, mut last) = (0usize, None);
    while i < s.len() {
        let op = s[i] as usize;
        let (len, skip) = match op {
            1..=75 => (op, 1),
            76 => (*s.get(i + 1)? as usize, 2),
            77 => (u16::from_le_bytes([*s.get(i + 1)?, *s.get(i + 2)?]) as usize, 3),
            _ => return None,
        };
        last = Some(s.get(i + skip..i + skip + len)?);
        i += skip + len;
    }
    last
}

/// Eine Eingabe von Kotias Quantum Q: acht Stuecke, vorn der Schluessel in dreien, dahinter die Unterschrift in fuenfen -> der Schluessel
fn pq_key(s: &[u8]) -> Option<Vec<u8>> {
    let (mut key, mut at) = (Vec::with_capacity(1312), 0);
    for (n, len) in [520usize, 520, 272, 520, 520, 520, 520, 340].into_iter().enumerate() {
        if s.get(at..at + 3)? != [77, (len & 255) as u8, (len >> 8) as u8] {
            return None;
        }
        let part = s.get(at + 3..at + 3 + len)?;
        if n < 3 {
            key.extend_from_slice(part);
        }
        at += 3 + len;
    }
    (at == s.len()).then_some(key)
}

/// Wer eine Eingabe ausgibt, aus ihr selbst (ohne die Vor-Transaktion): P2PKH, P2WPKH, P2SH (auch P2SH-P2WPKH), Quantum Q
pub(crate) fn input_address(p: &ChainParams, i: &arcade_chain::tx::TxIn) -> Option<String> {
    if let Some((v, key)) = crate::wallets::pq_version(p).zip(pq_key(&i.script_sig)) {
        return Some(crate::b58check(v, &crate::hash160(&key)));
    }
    if i.script_sig.is_empty() && i.witness.len() == 2 && i.witness[1].len() == 33 {
        return p.bech32_hrp.map(|hrp| segwit_encode(hrp, 0, &crate::hash160(&i.witness[1])));
    }
    let push = last_push(&i.script_sig)?;
    if push.first() == Some(&0x30) && (67..=73).contains(&push.len()) && i.script_sig.len() == push.len() + 1 {
        return None; // nur eine Unterschrift: der Coin lag auf einem blossen Schluessel, und der steht hier nicht
    }
    if (push.len() == 33 && (push[0] == 2 || push[0] == 3)) || (push.len() == 65 && push[0] == 4) {
        // P2PKH nur, wenn davor eine Signatur steht (sonst koennte es ein Redeem-Skript sein)
        if i.script_sig.len() > push.len() + 1 + 8 {
            return Some(crate::b58check(p.p2pkh_version, &crate::hash160(push)));
        }
    }
    Some(crate::b58check(p.p2sh_version, &crate::hash160(push)))
}

/// Die Zeit des Blocks auf dieser Hoehe
fn block_time(x: &Ctx, h: u32) -> Option<u64> {
    if x.src == Src::Borrowed {
        return borrowed_rows(x, h + 1, 1).ok()?.first()?["time"].as_u64();
    }
    let id = hash_at(x, h).ok()?;
    if x.src == Src::Arc && own_node(x) {
        return x.call("getblockheader", json!([id])).ok()?["time"].as_u64();
    }
    header(x, &id).ok().map(|v| v.1)
}

/// Ein Ausgang ohne Adresse, der mit MWEB zu tun hat: "in" = dorthin eingezahlt (OP_9 <Kernel>), "pool" = der gemeinsame Topf
/// (HogAddr, OP_8 <Kennung>)
fn mweb_out(x: &Ctx, s: &[u8]) -> Value {
    match s {
        [0x59, 0x20, ..] if x.p.format.mweb && s.len() == 34 => json!("in"),
        [0x58, 0x20, ..] if x.p.format.mweb && s.len() == 34 => json!("pool"),
        _ => Value::Null,
    }
}

/// Welcher Omnilayer-Befehl in diesem Ausgang steht ("omni", 2 Bytes Version, 2 Bytes Art): die Seite sagt damit, was hier ankommt
/// (Paket 6: eine Reservierung sind keine Token)
fn omni_type(spk: &[u8]) -> Option<u16> {
    let d = crate::op_return_data(spk)?;
    (d.len() >= 8 && d.starts_with(b"omni")).then(|| u16::from_be_bytes([d[6], d[7]]))
}

fn tx(x: &Ctx, id: &str) -> R {
    let txid = Hash256::from_hex(id.trim()).map_err(|_| format!("{id} is not a txid"))?;
    let tid = txid.to_hex();
    let found = match find_tx(x, &txid, true) {
        // MWEB zu MWEB: dass sie wartet, ist alles, was jemand wissen kann
        Err(e) if e == PRIVATE => return Ok(json!({"txid": tid, "height": null, "confirmations": 0, "private": true, "coinbase": false, "fee": null, "in": null,
            "out": null, "inputs": [], "outputs": [], "size": null, "rbf": false, "genesis": null, "unit": x.unit, "name": x.p.name, "seen": waits_since(x, &tid).0})),
        r => r?,
    };
    let Some((t, height)) = found else {
        // "gibt es nicht" sagt nur ein Index, der bis zum neuesten Block reicht
        let sure = if x.src == Src::Borrowed { crate::lent::height(x.net).is_some() } else { crate::waiting::state(x.net, &tid).is_ok_and(|v| v["sure"] == true) };
        return Err(if sure { format!("no transaction {tid} found on {}", x.p.name) } else {
            format!("{tid} is not known here yet: this arcade is still reading the newest blocks of {}. Please try again in a few minutes.", x.p.name)
        });
    };
    let mut total_in = 0u64;
    let mut all_known = true;
    let (before, spent_by) = (prevs(x, &t), spends(x, &t));
    let inputs: Vec<Value> = t
        .inputs
        .iter()
        .map(|i| {
            if t.is_coinbase() {
                return json!({"coinbase": true});
            }
            // Wert und Adresse aus der Vor-Transaktion, wenn sie hier ohne Suche greifbar ist
            let o = before.get(&i.prevout.txid.0).and_then(|p| p.outputs.get(i.prevout.vout as usize));
            match o {
                Some(o) => total_in += o.value,
                None => all_known = false,
            }
            let a = match o {
                Some(o) => shown_address(x.p, &o.script_pubkey),
                None => input_address(x.p, i),
            };
            json!({"txid": i.prevout.txid.to_hex(), "vout": i.prevout.vout, "value": o.map(|o| o.value), "address": a, "mweb": o.map_or(Value::Null, |o| mweb_out(x, &o.script_pubkey)),
                "tag": null})
        })
        .collect();
    let outputs: Vec<Value> = t
        .outputs
        .iter()
        .enumerate()
        .map(|(k, o)| {
            json!({"vout": k, "value": o.value, "address": shown_address(x.p, &o.script_pubkey), "tag": null, "op_return": o.script_pubkey.first() == Some(&0x6a), "omni": omni_type(&o.script_pubkey),
                "mweb": mweb_out(x, &o.script_pubkey), "spent_by": spent_by.get(k).cloned().unwrap_or(Value::Null), "inscriptions": []})
        })
        .collect();
    let out: u64 = t.outputs.iter().map(|o| o.value).sum();
    let tipn = tip(x)?;
    // gestakt (Kotia): es kommt mehr heraus als hinein, das ist die Belohnung und keine Gebuehr
    let staked = x.p.format.block_sig && t.is_coinstake();
    let (seen, pool_fee) = if height.is_none() { waits_since(x, &tid) } else { (None, None) };
    let fee = if t.is_coinbase() || staked { None } else if all_known { Some(total_in.saturating_sub(out)) } else { pool_fee };
    Ok(json!({"txid": tid, "height": height, "confirmations": height.map(|h| tipn.saturating_sub(h) + 1).unwrap_or(0),
        "time": height.and_then(|h| block_time(x, h)), "seen": seen,
        "coinbase": t.is_coinbase(), "staked": staked, "reward": if staked && all_known { json!(out.saturating_sub(total_in)) } else { Value::Null },
        "size": t.raw.len(), "rbf": t.inputs.iter().any(|i| i.sequence < 0xffff_fffe), "fee": fee,
        "in": if all_known { json!(total_in) } else { Value::Null }, "out": out, "inputs": inputs, "outputs": outputs,
        "genesis": null, "unit": x.unit, "name": x.p.name}))
}

/// Seit wann eine Transaktion wartet und was sie zahlt (sat), vom Mempool des eigenen Knotens
fn waits_since(x: &Ctx, txid: &str) -> (Option<u64>, Option<u64>) {
    let Ok(e) = (if matches!(x.src, Src::Own(_)) { x.call("getmempoolentry", json!([txid])) } else { Err(String::new()) }) else { return (None, None) };
    (e["time"].as_u64(), e["fee"].as_f64().map(|f| (f * 1e8).round() as u64))
}

// ------------------------------------------------------------------ Adressen, Mempool, Suche

/// Unverbrauchte Coins einer Adresse: getaddresscoins am Lese-Port
fn coins(x: &Ctx, a: &str) -> Result<Vec<Value>, String> {
    if x.src == Src::Borrowed {
        let v = crate::lent::coins(x.net, &[a.to_string()]).and_then(|mut v| v.pop()).ok_or(NOT_READ)?;
        return Ok(v.into_iter().map(|c| json!({"txid": c.txid, "vout": c.vout, "sats": c.sats, "height": c.height})).collect());
    }
    if x.src == Src::Arc {
        return if own_node(x) { crate::arc::node_coins(a) } else { Err("ARCADE coins are read by the wallet only".into()) };
    }
    let r = x.call("getaddresscoins", json!([a]))?;
    Ok(r.as_array().cloned().or_else(|| r["coins"].as_array().cloned()).unwrap_or_default())
}

/// Der eigene Index einer geliehenen Kette ist nicht an der Spitze
const NOT_READ: &str = "this arcade's own index of this chain is still being read";

/// Wert und Zahl der Coins einer Adresse
fn balance(x: &Ctx, a: &str) -> Result<(u64, u64), String> {
    if x.src == Src::Borrowed {
        // unser eigener Index zaehlt selbst: eine Adresse kann hunderttausende Coins haben
        return crate::lent::balance(x.net, a).ok_or_else(|| NOT_READ.to_string());
    }
    let list = coins(x, a)?;
    Ok((sum(&list), list.len() as u64))
}

fn address(x: &Ctx, a: &str) -> R {
    let a = a.trim();
    crate::wallets::script_to(x.p, a).map_err(|_| format!("{a} is not a {} address", x.p.name))?;
    let mut v = json!({"address": a, "tag": null, "unit": x.unit});
    match balance(x, a) {
        Ok((sats, n)) => {
            v["balance"] = json!(sats);
            v["note"] = json!(format!("Balance from the address's {} unspent coin{}. This arcade keeps no history per address.",
                n, if n == 1 { "" } else { "s" }));
        }
        Err(e) => v["note"] = json!(format!("The balance can't be read on {} right now: {e}", x.p.name)),
    }
    // Name, Tokens und Inschriften aus dem Ledger
    if crate::ledger::on(x.net) {
        if let (Ok(mut l), Some(o)) = (crate::ledger::explore(x.net, "address", &json!({"address": a})), v.as_object_mut()) {
            previews(&mut l["ledger_inscriptions"], 64 << 10);
            o.extend(l.as_object().cloned().unwrap_or_default());
        }
    }
    Ok(v)
}

fn mempool(x: &Ctx) -> R {
    if !matches!(x.src, Src::Own(_)) {
        // ARCADE: der eigene Knoten; geliehen: was die Teiler bisher gemeldet haben (neueste zuletzt)
        let mut ids: Vec<String> = if x.src == Src::Borrowed { crate::borrow::pool(x.net) } else { x.call("getrawmempool", json!([]))?.as_array().into_iter().flatten().filter_map(|i| i.as_str().map(String::from)).collect() };
        ids.reverse();
        let count = ids.len();
        ids.truncate(500);
        let raws: Vec<Option<Tx>> = if x.src == Src::Borrowed {
            ids.iter().map(|i| Tx::parse_with(&crate::borrow::pool_tx(x.net, &Hash256::from_hex(i).ok()?)?, &x.p.format).ok()).collect()
        } else {
            x.many(ids.iter().map(|i| ("getrawtransaction".to_string(), json!([i]))).collect())?.into_iter().map(|r| tx_from(x, r.ok()?.as_str())).collect()
        };
        let txs: Vec<Value> = raws.iter().flatten().map(|t| json!({"txid": t.txid.to_hex(), "seen": null, "size": t.raw.len(),
            "out": t.outputs.iter().map(|o| o.value).sum::<u64>(), "kind": "payment", "rbf": false})).collect();
        return Ok(json!({"count": count, "txs": txs, "pending_tags": [], "unit": x.unit}));
    }
    let txs: Vec<Value> = {
        let m = x.call("getrawmempool", json!([true]))?;
        let mut rows: Vec<(u64, Value)> = m
            .as_object()
            .map(|o| {
                o.iter()
                    .map(|(id, e)| {
                        let fee = (e["fee"].as_f64().unwrap_or(0.0) * 1e8).round() as u64;
                        (e["time"].as_u64().unwrap_or(0), json!({"txid": id, "seen": e["time"], "size": e["size"], "fee": fee, "kind": "payment", "rbf": false}))
                    })
                    .collect()
            })
            .unwrap_or_default();
        rows.sort_by(|p, q| q.0.cmp(&p.0));
        rows.into_iter().take(500).map(|r| r.1).collect()
    };
    let v = json!({"count": txs.len(), "txs": txs, "pending_tags": [], "unit": x.unit});
    Ok(v)
}

fn search(app: &App, x: &Ctx, q: &str) -> R {
    let q = q.trim();
    let hit = |kind: &str, id: String| Ok(json!({"kind": kind, "id": id}));
    let ledger = crate::ledger::on(x.net);
    if let Some(t) = q.strip_prefix('@').filter(|_| ledger) {
        return crate::ledger::explore(x.net, "tag", &json!({"tag": t})).map(|v| hit("tag", v["tag"].as_str().unwrap_or(t).to_string()))?;
    }
    if let Some(n) = q.strip_prefix('#').filter(|_| ledger) {
        return hit("linsc", n.to_string());
    }
    if q.len() == 64 && q.bytes().all(|b| b.is_ascii_hexdigit()) {
        let h = q.to_ascii_lowercase();
        let is_block = if x.src == Src::Borrowed { x.call("getblockheader", json!([h, false])).is_ok() } else { header(x, &h).is_ok() };
        if is_block {
            return hit("block", h);
        }
        return hit("tx", h);
    }
    let digits = q.replace(',', "");
    if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
        return hit("block", digits);
    }
    if crate::wallets::script_to(x.p, q).is_ok() {
        return hit("address", q.to_string());
    }
    // name.tld (MoonBrix auf Kotia): auf Kotia die Adresse des Besitzers, auf anderen Ketten seine bewiesene Adresse
    if crate::wallets::name_parts(q).is_some() {
        return crate::wallets::pay_to(app, x.net, q).map(|a| hit("address", a))?;
    }
    if ledger && !q.is_empty() {
        let found = crate::ledger::explore(x.net, "search", &json!({"q": q}))?;
        if found.as_array().is_some_and(|f| !f.is_empty()) {
            return Ok(json!({"kind": "results", "id": q, "items": found}));
        }
    }
    Err(format!("nothing matches \"{q}\" (looked in blocks, transactions{} and addresses)", if ledger { ", arcade tokens, @tags" } else { "" }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_come_apart_as_the_app_sends_them() {
        assert_eq!(pct_decode("%7B%22chain%22%3A%22peptest%22%2C%22id%22%3A%221567902%22%7D"), r#"{"chain":"peptest","id":"1567902"}"#);
        assert_eq!(pct_decode("a%2"), "a%2");
        assert_eq!(pct_decode("%"), "%");
    }

    /// Quantum Q auf Kotia: die Adresse steht im Ausgang und laesst sich aus der Eingabe lesen (Schluessel in drei Stuecken, Unterschrift in fuenf)
    #[test]
    fn quantum_q_is_read_from_both_sides() {
        let p = crate::wallets::params("kot").unwrap();
        let key: Vec<u8> = (0..1312u32).map(|n| (n * 7 % 251) as u8).collect();
        let a = crate::b58check(58, &crate::hash160(&key));
        assert!(a.starts_with('Q'), "{a}");
        let out = hex::decode(crate::wallets::script_to(p, &a).unwrap()).unwrap();
        assert_eq!((address_of(p, &out), shown_address(p, &out)), (Some(a.clone()), Some(a.clone())));
        let push = |d: &[u8]| [&[77, (d.len() & 255) as u8, (d.len() >> 8) as u8][..], d].concat();
        let script: Vec<u8> = key.chunks(520).chain(vec![9u8; 2420].chunks(520)).flat_map(push).collect();
        assert_eq!(script.len() as u64 + 32 + 4 + 3 + 4, crate::wallets::PQ_IN);
        let txin = |s: &[u8]| arcade_chain::tx::TxIn { script_sig: s.to_vec(), ..blank_in() };
        assert_eq!(input_address(p, &txin(&script)), Some(a.clone()));
        // ein Byte weniger, eins mehr oder ein anderes erstes Stueck: keine solche Eingabe
        for s in [&script[..script.len() - 1], &[&script[..], &[0]].concat(), &script[523..]] {
            assert_ne!(input_address(p, &txin(s)), Some(a.clone()));
        }
        // auf anderen Ketten bedeutet beides nichts
        let ltc = crate::wallets::params("ltctest").unwrap();
        assert_eq!(address_of(ltc, &out), None);
        assert_ne!(input_address(ltc, &txin(&script)), Some(a));
    }

    fn blank_in() -> arcade_chain::tx::TxIn {
        let raw = hex::decode(format!("0100000001{}00000000000000000001{}00000000", "11".repeat(32), "000000000000000000")).unwrap();
        arcade_chain::Tx::parse_with(&raw, &crate::wallets::params("ltctest").unwrap().format).unwrap().inputs.remove(0)
    }

    #[test]
    fn segwit_addresses_round_trip() {
        // BIP173-Beispiel: P2WPKH 751e76e8199196d454941c45d1b3a323f1433bd6
        let prog = hex::decode("751e76e8199196d454941c45d1b3a323f1433bd6").unwrap();
        let mut s = vec![0u8, 20];
        s.extend(&prog);
        let a = address_of(&arcade_chain::params::BITCOIN_MAIN, &s).unwrap();
        assert_eq!(crate::wallets::script_to(&arcade_chain::params::BITCOIN_MAIN, &a).unwrap(), hex::encode(&s));
    }

    #[test]
    fn a_bare_key_is_shown_with_its_address_and_never_counted() {
        // derselbe Schluessel wie oben, als P2PK-Ausgang (so zahlt Kotia den Stake aus)
        let p = &arcade_chain::params::BITCOIN_MAIN;
        let s = hex::decode("210279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798ac").unwrap();
        assert_eq!(shown_address(p, &s).as_deref(), Some("1BgGZ9tcN4rm9KBzDn7KprQz87SZ26SAMH"));
        assert_eq!(address_of(p, &s), None);
        assert_eq!(shown_address(p, &[]), None);
        // wer so einen Coin ausgibt, zeigt nur die Unterschrift: daraus wird keine Adresse geraten
        let sig = [vec![71u8, 0x30], vec![1u8; 70]].concat();
        let raw = [hex::decode("0100000001").unwrap(), vec![7u8; 32], vec![0, 0, 0, 0, sig.len() as u8], sig, hex::decode("ffffffff010100000000000000015100000000").unwrap()].concat();
        let t = arcade_chain::Tx::parse_with(&raw, &p.format).unwrap();
        assert_eq!(input_address(p, &t.inputs[0]), None);
    }

    #[test]
    fn borrowed_reads_are_kept_and_limited() {
        let n = std::cell::Cell::new(0);
        let ask = || { n.set(n.get() + 1); Ok(json!(n.get())) };
        assert_eq!(kept("t a".into(), 60, ask), Ok(json!(1)));
        assert_eq!(kept("t a".into(), 60, ask), Ok(json!(1)), "kept");
        assert_eq!(kept("t a".into(), 0, ask), Ok(json!(2)), "too old");
        let slots: Vec<_> = (0..AT_ONCE).map(|_| Slot::take(&BUSY).unwrap()).collect();
        assert!(kept("t b".into(), 60, ask).is_err(), "all places taken");
        assert!(Slot::wait(&BUSY, Duration::from_millis(30)).is_none() && Slot::wait(&BUSY_OWN, Duration::ZERO).is_some(), "own chains have their own places");
        drop(slots);
        assert!(kept("t b".into(), 60, ask).is_ok(), "that refusal is not kept");
    }

    #[test]
    fn arcade_is_only_listed_when_borrowed_and_header_time_is_read() {
        assert_eq!(all().iter().filter(|x| x.src == Src::Arc).count(), 0, "MoonBrix S5: ARCADE only borrowed");
        // eigene Knoten (kot ...) kommen seit 2026-12-21 aus chaind (share-Test), nicht mehr aus einer festen Liste
        assert!(ctx("arctest").is_err() && ctx("doge").is_err(), "borrowing is off by default");
        let raw = include_str!("testdata/peptest-1570000.hex").trim();
        let b = Block::parse_with(&hex::decode(raw).unwrap(), &arcade_chain::params::PEPECOIN_TEST.format).unwrap();
        assert_eq!(raw_time(raw), Some(b.header.time));
        assert_eq!(crate::borrow::coinbase_height(&arcade_chain::params::PEPECOIN_TEST, &b), Some(1_570_000));
    }

    #[test]
    fn the_own_nodes_index_names_the_block_of_a_transaction() {
        assert_eq!(tx_height(&json!({"height": 1565428, "hex": "01"})), Some(1_565_428));
        assert_eq!(tx_height(&json!({"height": null, "hex": "01"})), None, "waiting");
        assert_eq!(tx_height(&json!("01")), None, "a sharer's answer: only the hex");
    }

    /// Was der Knoten hergibt, wird so gezeigt, wie es im Block steht: der MWEB-Teil ist ab, eine reine MWEB-Zahlung hat nichts
    #[test]
    fn mweb_parts_are_cut_off_and_private_ones_say_so() {
        let x = Ctx { key: "ltctest", net: "ltctest", unit: "tLTC", src: Src::Own(""), p: &arcade_chain::params::LITECOIN_TEST };
        let private = [&[2u8, 0, 0, 0, 0, 8, 0, 0, 1][..], &[0x11; 50], &[0; 4]].concat();
        assert!(matches!(told(&x, &json!({"hex": hex::encode(&private)})), Some(Told::Private)));
        let mut c = vec![2u8, 0, 0, 0, 0, 9, 1];
        c.extend([0xaa; 36]);
        c.extend([0, 0xff, 0xff, 0xff, 0xff, 1]);
        c.extend(5u64.to_le_bytes());
        c.extend([34, 0x59, 0x20]);
        c.extend([0x33; 32]);
        c.extend([2, 1, 0xaa, 1, 0xbb, 1]);
        c.extend([0x11; 50]);
        c.extend([0; 4]);
        let Some(Told::Plain(t)) = told(&x, &json!({"hex": hex::encode(&c)})) else { panic!("a peg-in has a plain part") };
        assert_eq!((t.outputs[0].value, mweb_out(&x, &t.outputs[0].script_pubkey)), (5, json!("in")));
        assert_eq!(mweb_out(&x, &[&[0x58, 0x20][..], &[1; 32]].concat()), json!("pool"));
        let btc = Ctx { p: &arcade_chain::params::BITCOIN_MAIN, ..x };
        assert_eq!(mweb_out(&btc, &t.outputs[0].script_pubkey), Value::Null, "only where the chain has MWEB");
    }

    #[test]
    fn only_the_explorer_reads_are_answered() {
        assert!(READS.contains(&"chains") && !READS.contains(&"page") && !READS.contains(&"ledger_bytes"));
    }
}
