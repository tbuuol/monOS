//! Die Fragen der Seite, alle GET, alle nur lesend. <kette> = kot | ltc | btc | tltc | tbtc
//!
//!   /api/status                               die Ketten mit Aktivierung und wie weit die Liste ist
//!   /api/<kette>/home                         Zahlen, neueste Befehle und Token, die Aktivierung
//!   /api/<kette>/txs?kind=&page=              alle Befehle, neueste zuerst
//!   /api/<kette>/tlds?page=                   TLDs
//!   /api/<kette>/tld/<name>?page=             eine TLD, ihre Liste und ihre IPs;  /tld/<name>/txs?page= ihr Verlauf
//!   /api/<kette>/ip/<ip oder name>.<tld>      eine IP mit Dateien, Token, Apps;   /ip/<…>/txs?page= ihr Verlauf
//!   /api/<kette>/tokens?kind=&q=&page=        Token und NFT-Sammlungen
//!   /api/<kette>/token/<ticker>               ein Token, dazu Angebote und Verkaeufe
//!   /api/<kette>/token/<ticker>/txs?page=, /holders?page=
//!   /api/<kette>/token/<ticker>/nft/<n>       genau EINE NFT (Nutzer 2026-12-22)
//!   /api/<kette>/dex?page=                    offene Angebote, laufende Annahmen, Verkaeufe
//!   /api/<kette>/inscriptions?kind=&by=&page=  Inschriften; by: nur die, die diese Adresse eingeschrieben hat ("Your files" der Arcade)
//!   /api/<kette>/inscription/<id>, /apps
//!   /api/<kette>/address/<adresse>?page=, /tx/<txid>, /block/<hoehe>, /search?q=
//!
//! Der Inhalt von Inschriften kommt nicht von hier, sondern vom Weg /content/<id> der Arcade (nur kurzer Text steht dabei).
//! Antworten gelten bis zum naechsten Block (State::gen), hoechstens 15 s.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::list::{unhex, List, Row, State, NFT};
use crate::node::NodeErr;
use crate::show::right_names;

const PAGE: usize = 50;
const MAX_KEPT: usize = 400;
const FRESH: Duration = Duration::from_secs(15);
/// laengeren Text zeigt die Seite nicht gleich mit
const MAX_TEXT: u64 = 100_000;
/// so viele Dateien, Listeneintraege, Apps und Angebote zeigt eine Seite hoechstens
const MOST: usize = 500;
/// Halter: so oft wird beim Knoten weitergeblaettert (je 500), damit nach Menge sortiert werden kann
const HOLDER_PAGES: usize = 40;

type Res = Result<Value, (u16, String)>;

struct Kept {
    gen: u64,
    at: Instant,
    body: Arc<str>,
}

pub struct Api {
    lists: Vec<Arc<List>>,
    kept: Mutex<HashMap<String, Kept>>,
}

fn node_err((code, m): NodeErr) -> (u16, String) {
    match code {
        0 => (503, "The node does not answer right now. Please try again in a moment.".into()),
        -28 => (503, m),
        _ => (404, m),
    }
}

fn missing(m: &str) -> (u16, String) {
    (404, m.into())
}

/// %XX und + im Frageteil
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 2;
            }
            (b'+', _) => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Query(HashMap<String, String>);

impl Query {
    fn of(q: &str) -> Query {
        Query(q.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), decode(v))).collect())
    }
    fn get(&self, k: &str) -> &str {
        self.0.get(k).map_or("", String::as_str)
    }
    fn page(&self) -> usize {
        self.get("page").parse::<usize>().unwrap_or(1).clamp(1, 1_000_000)
    }
}

/// Eine Seite aus einer Folge: (gesamt, die Eintraege)
fn page_of<T>(all: impl Iterator<Item = T>, page: usize) -> (usize, Vec<T>) {
    let (mut total, mut out) = (0, Vec::new());
    for x in all {
        if total / PAGE == page - 1 {
            out.push(x);
        }
        total += 1;
    }
    (total, out)
}

fn is_txid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Wie eine Adresse aussieht; ob es eine ist, sagt der Knoten
fn like_address(s: &str) -> bool {
    (25..=90).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

fn number(v: &Value) -> u128 {
    v.as_str().and_then(|s| s.parse().ok()).or_else(|| v.as_u64().map(u128::from)).unwrap_or(0)
}

/// Die Gruppen der Befehle im Filter
fn of_kind(kind: &str, r: &Row) -> bool {
    let Some(op) = r.op else { return matches!(kind, "" | "invalid") };
    match kind {
        "names" => matches!(op, 2..=12),
        "files" => matches!(op, 13..=18 | 27 | 35 | 36),
        "tokens" => matches!(op, 19..=21 | 28..=30),
        "dex" => matches!(op, 31..=34),
        "other" => matches!(op, 0 | 1 | 22..=26),
        "invalid" => !r.ok,
        _ => true,
    }
}

/// Art einer Inschrift fuer den Filter
fn media(mime: &str) -> &'static str {
    let m = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match m.as_str() {
        "text/html" | "application/xhtml+xml" => "html",
        _ if m.starts_with("image/") => "image",
        _ if m.starts_with("video/") => "video",
        _ if m.starts_with("audio/") => "audio",
        _ if m.starts_with("text/") || m == "application/json" || m == "application/javascript" => "text",
        _ => "other",
    }
}

/// Eine Zeile, wie die Tabellen sie zeigen; lange Texte und Teile-Listen nur auf der Seite des Befehls
fn row_json(st: &State, r: &Row) -> Value {
    let mut d = r.d.clone();
    if let Some(o) = d.as_object_mut() {
        for k in ["parts", "genesis", "proofs", "about", "sha"] {
            o.remove(k);
        }
    }
    let mut v = json!({"txid": r.txid, "block": r.h, "time": r.time, "op": r.op, "ok": r.ok, "why": r.why, "from": r.from, "d": d});
    if let Some(n) = st.names.get(&(r.s("tld").to_string(), r.s("ip").to_string())) {
        v["place"] = json!(n);
    }
    if let Some(o) = st.offer_of(r) {
        v["of"] = json!({"ticker": o.s("ticker"), "seller": o.from, "offer": o.txid, "first": o.d["first"], "last": o.d["last"]});
    }
    if r.is(33) && r.ok {
        v["state"] = json!(st.accept_state(r));
    }
    v
}

fn rows_json<'a>(st: &State, rows: impl IntoIterator<Item = &'a Row>) -> Vec<Value> {
    rows.into_iter().map(|r| row_json(st, r)).collect()
}

/// {ticker: {name, decimals, nft}} fuer alles, was in der Antwort vorkommt
fn tokens_in(st: &State, v: &Value) -> Value {
    fn walk(st: &State, v: &Value, out: &mut Map<String, Value>) {
        match v {
            Value::Array(a) => a.iter().for_each(|x| walk(st, x, out)),
            Value::Object(o) => {
                if let Some(t) = o.get("ticker").and_then(Value::as_str) {
                    if let Some(p) = st.props.get(t).filter(|_| !out.contains_key(t)) {
                        out.insert(t.into(), json!({"name": p.name, "decimals": p.decimals(), "nft": p.kind == NFT}));
                    }
                }
                o.values().for_each(|x| walk(st, x, out));
            }
            _ => {}
        }
    }
    let mut out = Map::new();
    walk(st, v, &mut out);
    Value::Object(out)
}

fn token_json(st: &State, tic: &str) -> Value {
    let Some(p) = st.props.get(tic) else { return Value::Null };
    let r = &st.rows[p.row as usize];
    json!({"ticker": tic, "name": p.name, "kind": p.kind, "decimals": p.decimals(), "nft": p.kind == NFT, "tld": r.s("tld"), "ip": r.s("ip"),
        "place": st.names.get(&(r.s("tld").to_string(), r.s("ip").to_string())), "time": r.time, "block": r.h, "txid": r.txid, "txs": st.by_tick.get(tic).map_or(0, Vec::len)})
}

/// Ein Verkauf (34): was, wie viel, wofuer
fn sale_json(r: &Row) -> Value {
    json!({"txid": r.txid, "block": r.h, "time": r.time, "buyer": r.from, "ticker": r.got("ticker"), "seller": r.got("seller"), "amount": r.got("amount"),
        "price": r.got("price"), "first": r.got("from"), "last": r.got("to")})
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

/// Hoechstens MOST Eintraege; (die Eintraege, wie viele es sind)
fn some(v: Value) -> (Value, usize) {
    match v {
        Value::Array(mut a) => {
            let n = a.len();
            a.truncate(MOST);
            (Value::Array(a), n)
        }
        _ => (json!([]), 0),
    }
}

impl Api {
    pub fn new(lists: Vec<Arc<List>>) -> Api {
        Api { lists, kept: Mutex::default() }
    }

    pub fn answer(&self, url: &str) -> (u16, Arc<str>) {
        let done = |r: Res| match r {
            Ok(v) => (200, Arc::from(v.to_string())),
            Err((c, m)) => (c, Arc::from(json!({"error": m}).to_string())),
        };
        let (path, query) = url.split_once('?').unwrap_or((url, ""));
        let seg: Vec<String> = path.trim_matches('/').split('/').map(|s| decode(&s.replace('+', "%2B"))).collect();
        let seg: Vec<&str> = seg.iter().map(String::as_str).collect();
        let (net, rest) = match seg[..] {
            ["api", "status"] => return done(Ok(self.status())),
            ["api", net, ref rest @ ..] if !rest.is_empty() => (net, rest),
            _ => return done(Err(missing("no such page"))),
        };
        // eine Kette ohne Aktivierung gibt es hier nicht (Nutzer 2026-12-25)
        let Some(l) = self.lists.iter().find(|l| l.net.id == net && l.read().active.is_some()) else { return done(Err(missing("MoonBrix does not run on this chain."))) };
        let gen = l.read().gen;
        let keep = url.len() <= 300;
        if keep {
            let k = self.kept.lock().unwrap();
            if let Some(x) = k.get(url).filter(|x| x.gen == gen && x.at.elapsed() < FRESH) {
                return (200, x.body.clone());
            }
        }
        let (code, body) = done(self.ask(l, rest, &Query::of(query)));
        if keep && code == 200 {
            let mut k = self.kept.lock().unwrap();
            if k.len() >= MAX_KEPT {
                k.retain(|_, x| x.at.elapsed() < FRESH);
                if k.len() >= MAX_KEPT {
                    k.clear();
                }
            }
            k.insert(url.to_string(), Kept { gen, at: Instant::now(), body: body.clone() });
        }
        (code, body)
    }

    fn status(&self) -> Value {
        self.lists.iter().filter_map(|l| {
            let st = l.read();
            st.active.as_ref()?;
            Some(json!({"id": l.net.id, "name": l.net.name, "unit": l.net.unit, "tip": st.tip, "done": st.done, "txs": st.rows.len(), "problem": st.problem}))
        }).collect()
    }

    fn ask(&self, l: &List, seg: &[&str], q: &Query) -> Res {
        let mut v = match *seg {
            ["home"] => self.home(l),
            ["txs"] => self.txs(l, q),
            ["tlds"] => self.tlds(l, q),
            ["tld", t] => self.tld(l, t, q),
            ["tld", t, "txs"] => {
                let st = l.read();
                Ok(history(&st, st.by_tld.get(&t.to_ascii_lowercase()), q))
            }
            ["ip", x] => self.ip(l, x),
            ["ip", x, "txs"] => self.ip_txs(l, x, q),
            ["tokens"] => self.tokens(l, q),
            ["token", t] => self.token(l, &tick(l, t)?),
            ["token", t, "txs"] => {
                let t = tick(l, t)?;
                let st = l.read();
                Ok(history(&st, st.by_tick.get(&t), q))
            }
            ["token", t, "holders"] => self.holders(l, &tick(l, t)?, q),
            ["token", t, "nft", n] => self.nft(l, &tick(l, t)?, n),
            ["dex"] => self.dex(l, q),
            ["inscriptions"] => self.inscriptions(l, q),
            ["inscription", id] => self.inscription(l, id),
            ["apps"] => self.apps(l),
            ["address", a] => self.address(l, a, q),
            ["tx", t] => self.tx(l, t),
            ["block", h] => self.block(l, h),
            ["search"] => self.search(l, q.get("q").trim()),
            _ => Err(missing("no such page")),
        }?;
        let st = l.read();
        let names = tokens_in(&st, &v);
        v["names"] = names;
        v["tip"] = json!(st.tip.max(st.done));
        // solange die Liste noch nicht vollstaendig ist, sagt es die Seite dazu
        if st.done + 1 < st.tip || st.done == 0 {
            v["filling"] = json!({"done": st.done, "tip": st.tip});
        }
        Ok(v)
    }

    fn home(&self, l: &List) -> Res {
        let st = l.read();
        let mut fresh: Vec<(&String, u32)> = st.props.iter().map(|(t, p)| (t, p.row)).collect();
        fresh.sort_by_key(|x| std::cmp::Reverse(x.1));
        let nfts = st.props.values().filter(|p| p.kind == NFT).count();
        Ok(json!({
            "txs": rows_json(&st, st.rows.iter().rev().take(15)), "tokens": fresh.iter().take(10).map(|(t, _)| token_json(&st, t)).collect::<Vec<_>>(), "activation": activation(&st),
            "counts": {"txs": st.rows.len(), "tlds": st.tlds.len(), "ips": st.ips, "tokens": st.props.len() - nfts, "nfts": nfts, "inscriptions": st.inscriptions.len(), "sales": st.sales.len()},
        }))
    }

    fn txs(&self, l: &List, q: &Query) -> Res {
        let st = l.read();
        let (total, rows) = page_of(st.rows.iter().rev().filter(|r| of_kind(q.get("kind"), r)), q.page());
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "txs": rows_json(&st, rows)}))
    }

    fn tlds(&self, l: &List, q: &Query) -> Res {
        // Besitzer und Liste koennen sich aendern: die sagt der Knoten
        let now = l.node.one("mb_tlds", json!([])).map_err(node_err)?;
        let by: HashMap<&str, &Value> = arr(&now).iter().filter_map(|t| Some((t["tld"].as_str()?, t))).collect();
        let st = l.read();
        let (total, rows) = page_of(st.tlds.iter().rev().map(|n| &st.rows[*n as usize]), q.page());
        let list: Vec<Value> = rows.into_iter().map(|r| {
            let t = r.s("tld");
            let ips = st.by_tld.get(t).into_iter().flatten().filter(|n| { let x = &st.rows[**n as usize]; x.ok && x.is(9) }).count();
            let v = by.get(t).copied().unwrap_or(&Value::Null);
            json!({"tld": t, "owner": v["owner"], "mode": v["mode"], "limit": v["limit"], "message": r.s("message"), "ips": ips, "time": r.time, "block": r.h})
        }).collect();
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "tlds": list}))
    }

    fn tld(&self, l: &List, t: &str, q: &Query) -> Res {
        let mut v = l.node.one("mb_tld", json!([t])).map_err(|e| if e.0 == -8 { missing("There is no such TLD on this chain.") } else { node_err(e) })?;
        if v.is_null() {
            return Err(missing("There is no such TLD on this chain."));
        }
        let ips = v["ips"].take();
        let (total, page) = page_of(arr(&ips).iter(), q.page());
        let (list, listed) = some(v["list"].take());
        let st = l.read();
        let made = v["txid"].as_str().and_then(|x| st.row(x));
        let uses = st.by_tld.get(v["tld"].as_str().unwrap_or("")).map_or(0, Vec::len);
        Ok(json!({"tld": v["tld"], "owner": v["owner"], "mode": v["mode"], "limit": v["limit"], "message": v["message"], "block": v["h"], "txid": v["txid"], "time": made.map(|r| r.time),
            "list": list, "listed": listed, "ips": page, "total": total, "page": q.page(), "size": PAGE, "txs": uses}))
    }

    /// "1.0.0.1.lwq" oder "name.lwq" -> was der Knoten dazu sagt
    fn place(&self, l: &List, x: &str) -> Result<Value, (u16, String)> {
        let none = || missing("There is no such IP on this chain.");
        let (ip, tld) = x.rsplit_once('.').ok_or_else(none)?;
        let v = l.node.one("mb_ip", json!([tld, ip])).map_err(|e| if e.0 == -8 { none() } else { node_err(e) })?;
        if v.is_null() { Err(none()) } else { Ok(v) }
    }

    fn ip(&self, l: &List, x: &str) -> Res {
        let v = self.place(l, x)?;
        let at = json!([v["tld"], v["ip"]]);
        let mut r = l.node.many(&[("mb_files", at.clone()), ("mb_apps", at)]).map_err(node_err)?.into_iter();
        let (files, files_total) = some(r.next().unwrap().map_err(node_err)?);
        let apps: Vec<Value> = arr(&r.next().unwrap().map_err(node_err)?).iter().map(app_json).collect();
        let st = l.read();
        let made = v["txid"].as_str().and_then(|x| st.row(x));
        let key = (v["tld"].as_str().unwrap_or("").to_string(), v["ip"].as_str().unwrap_or("").to_string());
        // zu jeder Datei: was fuer eine Inschrift sie ist
        let files: Vec<Value> = arr(&files).iter().map(|f| {
            let mut f = f.clone();
            if let Some(r) = f["id"].as_str().and_then(|x| st.row(x)) {
                f["mime"] = r.d["mime"].clone();
            }
            f
        }).collect();
        let tokens: Vec<Value> = arr(&v["properties"]).iter().filter_map(Value::as_str).map(|t| token_json(&st, t)).collect();
        Ok(json!({"tld": v["tld"], "ip": v["ip"], "name": v["name"], "owner": v["owner"], "key": v["key"], "block": v["h"], "txid": v["txid"], "time": made.map(|r| r.time),
            "files": files, "files_total": files_total, "tokens": tokens, "apps": apps, "txs": st.by_ip.get(&key).map_or(0, Vec::len)}))
    }

    fn ip_txs(&self, l: &List, x: &str, q: &Query) -> Res {
        let v = self.place(l, x)?;
        let key = (v["tld"].as_str().unwrap_or("").to_string(), v["ip"].as_str().unwrap_or("").to_string());
        let st = l.read();
        Ok(history(&st, st.by_ip.get(&key), q))
    }

    fn tokens(&self, l: &List, q: &Query) -> Res {
        let (total, mut list) = {
            let st = l.read();
            let (kind, find) = (q.get("kind"), q.get("q").trim().to_lowercase());
            let mut all: Vec<(&String, u32)> = st.props.iter().filter(|(t, p)| match kind {
                "tokens" => p.kind != NFT,
                "nfts" => p.kind == NFT,
                _ => true,
            } && (find.is_empty() || t.to_lowercase().contains(&find) || p.name.to_lowercase().contains(&find))).map(|(t, p)| (t, p.row)).collect();
            all.sort_by_key(|x| std::cmp::Reverse(x.1));
            let (total, page) = page_of(all.into_iter(), q.page());
            (total, page.into_iter().map(|(t, _)| token_json(&st, t)).collect::<Vec<_>>())
        };
        let calls: Vec<_> = list.iter().map(|t| ("mb_property", json!([t["ticker"]]))).collect();
        for (t, r) in list.iter_mut().zip(l.node.many(&calls).map_err(node_err)?) {
            t["total"] = r.map_or(Value::Null, |mut v| v["total"].take());
        }
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "tokens": list}))
    }

    fn token(&self, l: &List, t: &str) -> Res {
        let mut r = l.node.many(&[("mb_property", json!([t])), ("mb_offers", json!([t, null, MOST]))]).map_err(node_err)?.into_iter();
        let now = r.next().unwrap().map_err(node_err)?;
        let offers = r.next().unwrap().map_err(node_err)?;
        let st = l.read();
        let mut v = token_json(&st, t);
        v["owner"] = now["owner"].clone();
        v["creator"] = now["creator"].clone();
        v["total"] = now["total"].clone();
        let sales: Vec<Value> = st.by_tick.get(t).into_iter().flatten().rev().map(|n| &st.rows[*n as usize]).filter(|r| r.is(34) && r.ok).take(PAGE).map(sale_json).collect();
        Ok(json!({"token": v, "offers": offers, "sales": sales}))
    }

    fn holders(&self, l: &List, t: &str, q: &Query) -> Res {
        let mut all: Vec<Value> = Vec::new();
        let mut more = true;
        for _ in 0..HOLDER_PAGES {
            let after = all.last().map_or(Value::Null, |x| x["address"].clone());
            let v = l.node.one("mb_holders", json!([t, after, MOST])).map_err(node_err)?;
            let n = arr(&v).len();
            all.extend(arr(&v).iter().cloned());
            if n < MOST {
                more = false;
                break;
            }
        }
        // Angebotenes und Reserviertes gehoert weiter dem Verkaeufer
        let sum = |h: &Value| number(&h["free"]) + number(&h["offered"]) + number(&h["reserved"]);
        all.retain(|h| sum(h) > 0);
        all.sort_by(|a, b| sum(b).cmp(&sum(a)).then_with(|| a["address"].as_str().cmp(&b["address"].as_str())));
        let whole: u128 = all.iter().map(sum).sum();
        let (total, rows) = page_of(all.into_iter(), q.page());
        let rows: Vec<Value> = rows.into_iter().map(|mut h| {
            let n = sum(&h);
            h["total"] = json!(n.to_string());
            h["share"] = json!(if whole > 0 { (n as f64 / whole as f64 * 10_000.0).round() / 100.0 } else { 0.0 });
            h
        }).collect();
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "holders": rows, "more": more}))
    }

    fn nft(&self, l: &List, t: &str, n: &str) -> Res {
        let none = || missing("There is no NFT with this number.");
        let n: u64 = n.parse().map_err(|_| none())?;
        let v = l.node.one("mb_nft", json!([t, n])).map_err(node_err)?;
        if v.is_null() {
            return Err(none());
        }
        // ein Feld mit der Kennung einer MoonBrix-Inschrift dieser Kette: was es fuer eine ist
        let st = l.read();
        let mut found = Map::new();
        for k in ["grant", "issuer", "holder"] {
            if let Some(r) = v["data"][k].as_str().and_then(|x| st.row(x.trim())).filter(|r| r.is_inscription()) {
                found.insert(r.txid.clone(), brief(r));
            }
        }
        Ok(json!({"nft": v, "inscriptions": found}))
    }

    fn dex(&self, l: &List, q: &Query) -> Res {
        let offers = l.node.one("mb_offers", json!([null, null, MOST])).map_err(node_err)?;
        let st = l.read();
        // eine Frist hat hoechstens 255 Bloecke
        let open: Vec<&Row> = st.rows.iter().rev().take_while(|r| r.h + 256 > st.done).filter(|r| r.is(33) && r.ok && st.accept_state(r) == "running").take(MOST).collect();
        let (total, sales) = page_of(st.sales.iter().rev().map(|n| sale_json(&st.rows[*n as usize])), q.page());
        Ok(json!({"offers": offers, "running": rows_json(&st, open), "total": total, "page": q.page(), "size": PAGE, "sales": sales}))
    }

    fn inscriptions(&self, l: &List, q: &Query) -> Res {
        let (total, mut list) = {
            let st = l.read();
            let (kind, by) = (q.get("kind"), q.get("by"));
            let from = if by.is_empty() { &st.inscriptions[..] } else { st.by_addr.get(by).map_or(&[][..], |v| v) };
            let wanted = |r: &&Row| (by.is_empty() || (r.is_inscription() && r.from == by)) && (kind.is_empty() || media(r.s("mime")) == kind);
            let (total, rows) = page_of(from.iter().rev().map(|n| &st.rows[*n as usize]).filter(wanted), q.page());
            (total, rows.into_iter().map(brief).collect::<Vec<_>>())
        };
        // die Groesse einer grossen Datei kennt nur der Knoten (sie steht in ihren Teilen)
        let calls: Vec<_> = list.iter().map(|i| ("mb_inscription", json!([i["id"], false]))).collect();
        for (i, r) in list.iter_mut().zip(l.node.many(&calls).map_err(node_err)?) {
            i["size"] = r.map_or(Value::Null, |mut v| v["size"].take());
        }
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "inscriptions": list}))
    }

    fn inscription(&self, l: &List, id: &str) -> Res {
        let id = id.to_ascii_lowercase();
        let none = || missing("There is no such inscription on this chain.");
        if !is_txid(&id) {
            return Err(none());
        }
        let mut v = l.node.one("mb_inscription", json!([id, false])).map_err(node_err)?;
        if v.is_null() {
            return Err(none());
        }
        let kind = media(v["mime"].as_str().unwrap_or(""));
        if matches!(kind, "text" | "html") && v["size"].as_u64().is_some_and(|n| n <= MAX_TEXT) {
            let c = l.node.one("mb_inscription", json!([id, true])).map_err(node_err)?;
            if let Some(t) = c["content"].as_str().and_then(unhex).and_then(|b| String::from_utf8(b).ok()) {
                v["text"] = json!(t);
            }
        }
        v["media"] = json!(kind);
        let st = l.read();
        let uses = st.by_ref.get(&id).into_iter().flatten().rev().map(|n| &st.rows[*n as usize]).filter(|r| r.ok).take(PAGE);
        Ok(json!({"inscription": v, "time": st.row(&id).map(|r| r.time), "uses": rows_json(&st, uses)}))
    }

    fn apps(&self, l: &List) -> Res {
        let (apps, total) = some(l.node.one("mb_apps", json!([])).map_err(node_err)?);
        Ok(json!({"apps": arr(&apps).iter().map(app_json).collect::<Vec<_>>(), "total": total}))
    }

    fn address(&self, l: &List, a: &str, q: &Query) -> Res {
        if !like_address(a) || crate::addr::script_of(l.net.params, a).is_none() {
            return Err(missing("This is not an address of this chain."));
        }
        let mut r = l.node.many(&[("mb_owner", json!([a])), ("mb_balances", json!([a])), ("mb_nfts", json!([a, null, null, MOST])), ("mb_trades", json!([a]))]).map_err(node_err)?.into_iter();
        let mut next = || r.next().unwrap().map_err(node_err);
        let (own, balances, nfts, trades) = (next()?, next()?, next()?, next()?);
        let st = l.read();
        let mut v = history(&st, st.by_addr.get(a), q);
        for (k, x) in [("address", json!(a)), ("shown", own["shown"].clone()), ("tlds", own["tlds"].clone()), ("ips", some(own["ips"].clone()).0), ("ips_total", json!(arr(&own["ips"]).len())),
            ("wallets", own["wallets"]["proofs"].clone()), ("balances", balances), ("nfts", nfts), ("offers", trades["offers"].clone()), ("buys", trades["buys"].clone()), ("sells", trades["sells"].clone())] {
            v[k] = x;
        }
        Ok(v)
    }

    fn tx(&self, l: &List, t: &str) -> Res {
        let t = t.to_ascii_lowercase();
        if !is_txid(&t) {
            return Err(missing("This is not a transaction ID."));
        }
        // ein Angebot: wie viel davon noch da ist
        let open = { l.read().row(&t).is_some_and(|r| r.is(31) && r.ok) };
        let offer = if open { l.node.one("mb_offer", json!([t])).map_err(node_err)? } else { Value::Null };
        let st = l.read();
        let r = st.row(&t).ok_or_else(|| missing("This is not a MoonBrix transaction on this chain."))?;
        let mut v = row_json(&st, r);
        v["d"] = r.d.clone();
        v["confirmations"] = json!((st.done + 1).saturating_sub(r.h));
        let uses = st.by_ref.get(&t).into_iter().flatten().take(PAGE).map(|n| &st.rows[*n as usize]);
        Ok(json!({"tx": v, "offer": offer, "uses": rows_json(&st, uses), "inscription": r.is_inscription()}))
    }

    fn block(&self, l: &List, h: &str) -> Res {
        let h: u32 = h.parse().map_err(|_| missing("This is not a block number."))?;
        let st = l.read();
        if h > st.done {
            return Err(missing("This block does not exist yet."));
        }
        let rows = st.block_rows(h);
        // weiterblaettern: der naechste Block mit Befehlen
        let a = st.rows.partition_point(|r| r.h < h);
        Ok(json!({"block": h, "time": rows.first().map(|r| r.time), "txs": rows_json(&st, rows),
            "before": a.checked_sub(1).map(|n| st.rows[n].h), "after": st.rows.get(a + rows.len()).map(|r| r.h)}))
    }

    /// Was zu einer Eingabe passt: hits = [{kind, …}]
    fn search(&self, l: &List, s: &str) -> Res {
        let mut hits = Vec::new();
        if s.is_empty() || s.len() > 200 {
            return Ok(json!({"hits": hits}));
        }
        let st = l.read();
        if is_txid(s) {
            let t = s.to_ascii_lowercase();
            if let Some(r) = st.row(&t) {
                hits.push(if r.is_inscription() { json!({"kind": "inscription", "inscription": t}) } else { json!({"kind": "tx", "tx": t}) });
            }
            return Ok(json!({"hits": hits}));
        }
        if like_address(s) && crate::addr::script_of(l.net.params, s).is_some() {
            return Ok(json!({"hits": [{"kind": "address", "address": s}]}));
        }
        let find = s.to_lowercase();
        let find = find.trim_start_matches(['@', '.']);
        if let Ok(n) = find.parse::<u32>() {
            if n > 0 && n <= st.done {
                hits.push(json!({"kind": "block", "block": n, "txs": st.block_rows(n).len()}));
            }
        }
        if st.tlds.iter().any(|n| st.rows[*n as usize].s("tld") == find) {
            hits.push(json!({"kind": "tld", "tld": find}));
        }
        // eine IP oder ein Name: ganz ("name.tld", "1.0.0.1.tld") zuerst, dann Teile davon
        let full = |p: &(String, String)| { let n = st.names.get(p); (format!("{}.{}", p.1, p.0), n.map(|n| format!("{n}.{}", p.0))) };
        let mut places: Vec<(u8, String, Option<String>)> = st.by_ip.iter().filter(|(_, rows)| rows.iter().any(|n| { let r = &st.rows[*n as usize]; r.ok && r.is(9) })).filter_map(|(p, _)| {
            let (ip, name) = full(p);
            let rank = if ip == find || name.as_deref() == Some(find) { 0 }
                else if p.1 == find || name.as_deref().is_some_and(|n| n.starts_with(find)) { 1 }
                else if name.as_deref().is_some_and(|n| n.contains(find)) { 2 } else { return None };
            Some((rank, ip, name))
        }).collect();
        places.sort();
        if places.first().is_some_and(|p| p.0 == 0) {
            places.retain(|p| p.0 == 0);
        }
        let mut toks: BTreeMap<(u8, &String), ()> = BTreeMap::new();
        for (t, p) in &st.props {
            let (tic, name) = (t.to_lowercase(), p.name.to_lowercase());
            let rank = if tic == find || name == find { 0 } else if tic.starts_with(find) || name.starts_with(find) { 1 } else if name.contains(find) { 2 } else { continue };
            toks.insert((rank, t), ());
        }
        let more = toks.len().saturating_sub(PAGE) + places.len().saturating_sub(PAGE);
        hits.extend(toks.into_keys().take(PAGE).map(|(_, t)| json!({"kind": "token", "token": token_json(&st, t)})));
        hits.extend(places.into_iter().take(PAGE).map(|(_, ip, name)| json!({"kind": "ip", "ip": ip, "name": name})));
        Ok(json!({"hits": hits, "more": more}))
    }
}

/// Die Aktivierung der Kette; Preise als Text
fn activation(st: &State) -> Value {
    let mut v = st.active.clone().unwrap_or(Value::Null);
    if let Some(p) = v["prices"].as_array() {
        v["prices"] = p.iter().map(|x| json!([x[0], x[1].to_string()])).collect();
    }
    v["time"] = json!(v["txid"].as_str().and_then(|t| st.row(t)).map(|r| r.time));
    v
}

/// Eine Seite aus dem Verlauf, neueste zuerst
fn history(st: &State, uses: Option<&Vec<u32>>, q: &Query) -> Value {
    let (total, rows) = page_of(uses.into_iter().flatten().rev().map(|n| &st.rows[*n as usize]), q.page());
    json!({"total": total, "page": q.page(), "size": PAGE, "txs": rows_json(st, rows)})
}

/// Eine Inschrift fuer Listen
fn brief(r: &Row) -> Value {
    json!({"id": r.txid, "name": r.s("name"), "mime": r.s("mime"), "media": media(r.s("mime")), "size": r.d["size"], "sender": r.from, "time": r.time, "block": r.h})
}

/// Eine App: ihre Rechte als Namen
fn app_json(a: &Value) -> Value {
    let mut a = a.clone();
    if let Some(n) = a["rights"].as_u64() {
        a["rights"] = json!(right_names(n));
    }
    a
}

/// Ein Ticker, den es gibt, gross geschrieben
fn tick(l: &List, t: &str) -> Result<String, (u16, String)> {
    let t = t.to_ascii_uppercase();
    if l.read().props.contains_key(&t) { Ok(t) } else { Err(missing("There is no token with this ticker on this chain.")) }
}
