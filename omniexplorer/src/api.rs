//! Die Fragen der Seite, alle GET, alle nur lesend. <kette> = ltc | tltc | tbtc
//!
//!   /api/status                                  die Ketten und wie weit die Liste ist
//!   /api/<kette>/home                            Zahlen, neueste Transaktionen und Token, was noch wartet
//!   /api/<kette>/txs?kind=&page=                 alle Transaktionen, neueste zuerst
//!   /api/<kette>/tokens?kind=&q=&sort=&page=     Token
//!   /api/<kette>/token/<nr>                      ein Token, dazu Angebote, Kaeufe, Crowdsale
//!   /api/<kette>/token/<nr>/txs?page=            seine Transaktionen
//!   /api/<kette>/token/<nr>/holders?page=        wer ihn haelt
//!   /api/<kette>/token/<nr>/nft/<n>              genau EINE NFT (Nutzer 2026-12-22)
//!   /api/<kette>/address/<adresse>?page=         Guthaben, NFTs, Angebote, Verlauf
//!   /api/<kette>/tx/<txid>, /block/<hoehe>, /dex?page=, /search?q=
//!   /api/<kette>/content/<inschrift>             Inhalt einer Inschrift (Bild eines Tokens)
//!
//! Antworten gelten bis zum naechsten Block (State::gen); was auch Unbestaetigtes zeigt, hoechstens 15 s.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::list::{List, Row, State, BUY};
use crate::node::NodeErr;

const PAGE: usize = 50;
const TEST_FIRST: u32 = 0x8000_0000;
const MAX_KEPT: usize = 400;
const FRESH: Duration = Duration::from_secs(15);
/// groessere Inschriften zeigt die Seite nicht (wie im Ordinals-Reiter der Arcade)
const MAX_CONTENT: usize = 400_000;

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

/// Betraege des Knotens ("12.00000000", "5") als kleinste Einheit, nur zum Sortieren und Zusammenzaehlen
fn units(s: &str) -> i128 {
    let (a, b) = s.split_once('.').unwrap_or((s, ""));
    format!("{a}{b:0<8}").parse().unwrap_or(0)
}

fn coins(n: i128) -> String {
    format!("{}.{:08}", n / 100_000_000, n % 100_000_000)
}

/// Die Gruppen der Transaktionen im Filter
fn of_kind(kind: &str, r: &Row) -> bool {
    match kind {
        "sends" => matches!(r.ty, 0 | 3 | 4 | 5),
        "mints" => matches!(r.ty, 55 | 56),
        "creates" => matches!(r.ty, 50 | 51 | 54),
        "dex" => matches!(r.ty, 20 | 22 | BUY),
        "nftdata" => r.ty == 201,
        "other" => !matches!(r.ty, 0 | 3 | 4 | 5 | 55 | 56 | 50 | 51 | 54 | 20 | 22 | BUY | 201),
        _ => true,
    }
}

fn row_json(r: &Row) -> Value {
    let mut v = json!({"txid": r.txid, "block": r.h, "time": r.time, "type": r.label, "ty": r.ty, "valid": r.valid, "from": r.from, "to": r.to, "amount": r.amount});
    if r.prop != 0 {
        v["prop"] = json!(r.prop);
    }
    if r.range.0 != 0 {
        v["range"] = json!([r.range.0, r.range.1]);
    }
    if r.ty == BUY {
        v["buys"] = r.trades.iter().map(|t| json!({"seller": t.seller, "prop": t.prop, "amount": t.amount, "paid": t.paid})).collect();
    }
    v
}

/// Zeilen, dazu die Namen der Token, die darin vorkommen
fn rows_json<'a>(rows: impl IntoIterator<Item = &'a Row>) -> (Vec<Value>, BTreeSet<u32>) {
    let mut ids = BTreeSet::new();
    let out = rows.into_iter().map(|r| {
        ids.insert(r.prop);
        ids.extend(r.trades.iter().map(|t| t.prop));
        row_json(r)
    }).collect();
    (out, ids)
}

/// {nr: {name, divisible, nft}}
fn names(st: &State, ids: impl IntoIterator<Item = u32>) -> Value {
    Value::Object(ids.into_iter().filter_map(|id| st.props.get(&id).map(|p| (id.to_string(), json!({"name": p.name, "divisible": p.divisible, "nft": p.nft})))).collect())
}

fn token_json(st: &State, id: u32) -> Value {
    let Some(p) = st.props.get(&id) else { return Value::Null };
    json!({"id": id, "name": p.name, "category": p.category, "subcategory": p.subcategory, "divisible": p.divisible, "nft": p.nft,
        "issuer": p.issuer, "test": id >= TEST_FIRST, "txs": st.by_prop.get(&id).map_or(0, Vec::len)})
}

/// Die Token-Nummern in Antworten des Knotens
fn props_in<'a>(list: impl IntoIterator<Item = &'a Value>) -> Vec<u32> {
    list.into_iter().flat_map(|o| ["propertyid", "propertyiddesired", "purchasedpropertyid"].map(|k| o[k].as_u64())).flatten().filter_map(|n| u32::try_from(n).ok()).collect()
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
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
        let seg: Vec<&str> = path.trim_matches('/').split('/').collect();
        let (net, rest) = match seg[..] {
            ["api", "status"] => return done(Ok(self.status())),
            ["api", net, ref rest @ ..] if !rest.is_empty() => (net, rest),
            _ => return done(Err(missing("no such page"))),
        };
        let Some(l) = self.lists.iter().find(|l| l.id == net) else { return done(Err(missing("no such chain"))) };
        let gen = l.read().gen;
        // Inschriften aendern sich nie, waeren aber zu gross zum Merken
        let keep = rest[0] != "content" && url.len() <= 300;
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
        self.lists.iter().map(|l| {
            let st = l.read();
            json!({"id": l.id, "name": l.name, "unit": l.unit, "tip": st.tip, "done": st.done, "txs": st.rows.len(), "problem": st.problem})
        }).collect()
    }

    fn ask(&self, l: &List, seg: &[&str], q: &Query) -> Res {
        let mut v = match *seg {
            ["home"] => self.home(l),
            ["txs"] => self.txs(l, q),
            ["tokens"] => self.tokens(l, q),
            ["token", id] => self.token(l, prop(id)?),
            ["token", id, "txs"] => self.token_txs(l, prop(id)?, q),
            ["token", id, "holders"] => self.holders(l, prop(id)?, q),
            ["token", id, "nft", n] => self.nft(l, prop(id)?, n),
            ["address", a] => self.address(l, a, q),
            ["tx", t] => self.tx(l, t),
            ["block", h] => self.block(l, h),
            ["dex"] => self.dex(l, q),
            ["search"] => self.search(l, q.get("q").trim()),
            ["content", id] => return self.content(l, id),
            _ => Err(missing("no such page")),
        }?;
        let st = l.read();
        v["tip"] = json!(st.tip.max(st.done));
        // solange die Liste noch nicht vollstaendig ist, sagt es die Seite dazu
        if st.done + 1 < st.tip || st.done == 0 {
            v["filling"] = json!({"done": st.done, "tip": st.tip});
        }
        Ok(v)
    }

    fn home(&self, l: &List) -> Res {
        let waiting = l.node.one("omni_listpendingtransactions", json!([])).unwrap_or(json!([]));
        let st = l.read();
        let (rows, mut ids) = rows_json(st.rows.iter().rev().take(15));
        ids.extend(props_in(arr(&waiting)));
        // die neuesten Token nach dem Anlegen, nicht nach der Nummer (main und Test zaehlen getrennt)
        let fresh: Vec<Value> = st.rows.iter().rev().filter(|r| of_kind("creates", r) && r.valid && r.prop != 0).take(10)
            .map(|r| { let mut t = token_json(&st, r.prop); t["time"] = json!(r.time); t["block"] = json!(r.h); t }).collect();
        let count = |f: &dyn Fn(u32, bool) -> bool| st.props.iter().filter(|(id, p)| f(**id, p.nft)).count();
        let buys = || st.rows.iter().flat_map(|r| &r.trades);
        Ok(json!({
            "txs": rows, "tokens": fresh, "waiting": waiting, "names": names(&st, ids),
            "counts": {"txs": st.rows.len(), "tokens": count(&|id, nft| id > 2 && id < TEST_FIRST && !nft), "nfts": count(&|id, nft| id < TEST_FIRST && nft),
                "test": count(&|id, _| id >= TEST_FIRST), "buys": buys().count(), "paid": coins(buys().map(|t| units(&t.paid)).sum())},
        }))
    }

    fn txs(&self, l: &List, q: &Query) -> Res {
        let st = l.read();
        let kind = q.get("kind");
        let (total, rows) = page_of(st.rows.iter().rev().filter(|r| of_kind(kind, r)), q.page());
        let (rows, ids) = rows_json(rows);
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "txs": rows, "names": names(&st, ids)}))
    }

    fn tokens(&self, l: &List, q: &Query) -> Res {
        let (total, mut list) = {
            let st = l.read();
            let (kind, find) = (q.get("kind"), q.get("q").trim().to_lowercase());
            let number: Option<u32> = find.trim_start_matches('#').parse().ok();
            let mut ids: Vec<u32> = st.props.iter().filter(|(id, p)| match kind {
                "tokens" => **id < TEST_FIRST && !p.nft,
                "nfts" => **id < TEST_FIRST && p.nft,
                "test" => **id >= TEST_FIRST,
                _ => true,
            } && (find.is_empty() || number == Some(**id) || p.find.contains(&find))).map(|(id, _)| *id).collect();
            let uses = |id: &u32| st.by_prop.get(id).map_or(0, Vec::len);
            // die Transaktion, die ihn angelegt hat, ist seine erste
            let born = |id: &u32| st.by_prop.get(id).and_then(|v| v.first()).copied();
            match q.get("sort") {
                "old" => ids.sort_by_key(|id| (born(id), *id)),
                "uses" => ids.sort_by_key(|id| (std::cmp::Reverse(uses(id)), *id)),
                _ => ids.sort_by_key(|id| std::cmp::Reverse((born(id), *id))),
            }
            let (total, ids) = page_of(ids.into_iter(), q.page());
            let time = |id: &u32| born(id).map(|n| st.rows[n as usize].time);
            (total, ids.iter().map(|id| { let mut t = token_json(&st, *id); t["time"] = json!(time(id)); t }).collect::<Vec<_>>())
        };
        let calls: Vec<_> = list.iter().map(|t| ("omni_getproperty", json!([t["id"]]))).collect();
        for (t, r) in list.iter_mut().zip(l.node.many(&calls).map_err(node_err)?) {
            t["supply"] = r.map_or(Value::Null, |mut v| v["totaltokens"].take());
        }
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "tokens": list}))
    }

    fn token(&self, l: &List, id: u32) -> Res {
        let mut a = l.node.many(&[("omni_getproperty", json!([id])), ("omni_getactivedexsells", json!([])), ("omni_getcrowdsale", json!([id]))]).map_err(node_err)?.into_iter();
        let info = a.next().unwrap().map_err(node_err)?;
        let offers: Vec<Value> = a.next().unwrap().ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().into_iter().filter(|o| o["propertyid"].as_u64() == Some(id.into())).collect();
        // kein Crowdsale: ein Fehler des Knotens, kein Problem
        let sale = a.next().unwrap().unwrap_or(Value::Null);
        let st = l.read();
        let uses = st.by_prop.get(&id).map_or(&[][..], Vec::as_slice);
        let buys: Vec<Value> = uses.iter().rev().map(|n| &st.rows[*n as usize]).flat_map(|r| r.trades.iter().filter(|t| t.prop == id)
            .map(move |t| json!({"txid": r.txid, "block": r.h, "time": r.time, "buyer": r.from, "seller": t.seller, "amount": t.amount, "paid": t.paid}))).take(PAGE).collect();
        let born = uses.first().map(|n| &st.rows[*n as usize]);
        Ok(json!({"id": id, "token": info, "test": id >= TEST_FIRST, "txs": uses.len(), "time": born.map(|r| r.time), "block": born.map(|r| r.h),
            "names": names(&st, [id].into_iter().chain(props_in([&sale]))), "crowdsale": sale, "offers": offers, "buys": buys}))
    }

    fn token_txs(&self, l: &List, id: u32, q: &Query) -> Res {
        let st = l.read();
        if !st.props.contains_key(&id) {
            return Err(missing("There is no token with this number."));
        }
        let uses = st.by_prop.get(&id).map_or(&[][..], Vec::as_slice);
        let (total, rows) = page_of(uses.iter().rev().map(|n| &st.rows[*n as usize]), q.page());
        let (rows, ids) = rows_json(rows);
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "txs": rows, "names": names(&st, ids)}))
    }

    fn holders(&self, l: &List, id: u32, q: &Query) -> Res {
        let v = l.node.one("omni_getallbalancesforid", json!([id])).map_err(node_err)?;
        // im Verkauf Reserviertes gehoert weiter dem Verkaeufer
        let mut all: Vec<(i128, &Value)> = arr(&v).iter().map(|h| (units(h["balance"].as_str().unwrap_or("")) + units(h["reserved"].as_str().unwrap_or("")), h)).collect();
        all.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1["address"].as_str().cmp(&b.1["address"].as_str())));
        let sum: i128 = all.iter().map(|x| x.0).sum();
        let (total, rows) = page_of(all.into_iter(), q.page());
        let rows: Vec<Value> = rows.into_iter().map(|(n, h)| {
            let mut h = h.clone();
            h["share"] = json!(if sum > 0 { (n as f64 / sum as f64 * 10_000.0).round() / 100.0 } else { 0.0 });
            h
        }).collect();
        Ok(json!({"total": total, "page": q.page(), "size": PAGE, "holders": rows}))
    }

    fn nft(&self, l: &List, id: u32, n: &str) -> Res {
        let n: u32 = n.parse().ok().filter(|n| *n >= 1 && *n <= i32::MAX as u32).ok_or_else(|| missing("There is no NFT with this number."))?;
        let v = l.node.one("omni_getnonfungibletokendata", json!([id, n])).map_err(node_err)?;
        let one = v[0].clone();
        // der Knoten nimmt fuer zu grosse Nummern die letzte: hier gibt es sie dann einfach nicht
        if one["index"].as_u64() != Some(n.into()) {
            return Err(missing("There is no NFT with this number."));
        }
        Ok(json!({"id": id, "nft": one}))
    }

    fn address(&self, l: &List, a: &str, q: &Query) -> Res {
        if !like_address(a) {
            return Err(missing("This is not an address."));
        }
        let mut r = l.node.many(&[("omni_getallbalancesforaddress", json!([a])), ("omni_getnonfungibletokens", json!([a])), ("omni_getactivedexsells", json!([a]))]).map_err(node_err)?.into_iter();
        let balances = match r.next().unwrap() {
            Ok(v) => v,
            // OmniLite nennt eine Adresse ohne Omni-Guthaben "Address not found"
            Err((-5, m)) if m.contains("not found") => json!([]),
            Err((-5, _)) => return Err(missing("This is not an address of this chain.")),
            Err(e) => return Err(node_err(e)),
        };
        let nfts = r.next().unwrap().unwrap_or(json!([]));
        let offers = r.next().unwrap().unwrap_or(json!([]));
        let st = l.read();
        let uses = st.by_addr.get(a).map_or(&[][..], Vec::as_slice);
        let (total, rows) = page_of(uses.iter().rev().map(|n| &st.rows[*n as usize]), q.page());
        let (rows, mut ids) = rows_json(rows);
        for v in [&balances, &nfts, &offers] {
            ids.extend(props_in(arr(v)));
        }
        let made: Vec<Value> = st.props.iter().filter(|(id, p)| p.issuer == a && **id != TEST_FIRST).map(|(id, _)| token_json(&st, *id)).collect();
        let issued = made.len();
        Ok(json!({"address": a, "balances": balances, "nfts": nfts, "offers": offers, "issued": made.into_iter().rev().take(100).collect::<Vec<_>>(), "issued_total": issued,
            "total": total, "page": q.page(), "size": PAGE, "txs": rows, "names": names(&st, ids)}))
    }

    fn tx(&self, l: &List, t: &str) -> Res {
        let t = t.to_ascii_lowercase();
        if !is_txid(&t) {
            return Err(missing("This is not a transaction ID."));
        }
        let info = l.node.one("omni_gettransaction", json!([t]));
        let known = {
            let st = l.read();
            st.by_txid.get(&t).map(|n| row_json(&st.rows[*n as usize]))
        };
        let info = match (info, &known) {
            (Ok(v), _) => v,
            // im Block gefuehrt, aber nicht darstellbar
            (Err((-5, _) | (-3335..=-3331, _)), Some(_)) => Value::Null,
            (Err((-5, _)), None) => return Err(missing("This is not an Omni transaction on this chain.")),
            (Err(e), _) => return Err(node_err(e)),
        };
        let paid = if info["type_int"] == 3 { l.node.one("omni_getsto", json!([t, "*"])).ok().map(|mut v| v["recipients"].take()) } else { None };
        let st = l.read();
        let ids = props_in([&info]).into_iter().chain(props_in(arr(&info["purchases"]))).chain(props_in(arr(&info["subsends"])));
        let names = names(&st, ids);
        Ok(json!({"txid": t, "tx": info, "row": known, "recipients": paid, "names": names}))
    }

    fn block(&self, l: &List, h: &str) -> Res {
        let h: u32 = h.parse().map_err(|_| missing("This is not a block number."))?;
        let st = l.read();
        if h > st.done {
            return Err(missing("This block does not exist yet."));
        }
        let rows = st.block_rows(h);
        let (list, ids) = rows_json(rows);
        // weiterblaettern: der naechste Block mit Omni-Transaktionen
        let a = st.rows.partition_point(|r| r.h < h);
        Ok(json!({"block": h, "time": rows.first().map(|r| r.time), "txs": list, "names": names(&st, ids),
            "before": a.checked_sub(1).map(|n| st.rows[n].h), "after": st.rows.get(a + rows.len()).map(|r| r.h)}))
    }

    fn dex(&self, l: &List, q: &Query) -> Res {
        let mut a = l.node.many(&[("omni_getactivedexsells", json!([])), ("omni_getactivecrowdsales", json!([]))]).map_err(node_err)?.into_iter();
        let offers = a.next().unwrap().map_err(node_err)?;
        let sales = a.next().unwrap().map_err(node_err)?;
        let st = l.read();
        let (total, rows) = page_of(st.rows.iter().rev().filter(|r| r.ty == BUY), q.page());
        let (rows, mut ids) = rows_json(rows);
        ids.extend(props_in(arr(&offers)));
        ids.extend(props_in(arr(&sales)));
        Ok(json!({"offers": offers, "crowdsales": sales, "total": total, "page": q.page(), "size": PAGE, "txs": rows, "names": names(&st, ids)}))
    }

    /// Was zu einer Eingabe passt: hits = [{kind, ...}]
    fn search(&self, l: &List, s: &str) -> Res {
        let mut hits = Vec::new();
        if s.is_empty() || s.len() > 200 {
            return Ok(json!({"hits": hits}));
        }
        if is_txid(s) {
            let t = s.to_ascii_lowercase();
            let known = l.read().by_txid.contains_key(&t);
            if known || l.node.one("omni_gettransaction", json!([t])).is_ok() {
                hits.push(json!({"kind": "tx", "txid": t}));
            }
            return Ok(json!({"hits": hits}));
        }
        if like_address(s) {
            let r = l.node.one("omni_getallbalancesforaddress", json!([s]));
            if r.is_ok() || matches!(&r, Err((-5, m)) if m.contains("not found")) {
                hits.push(json!({"kind": "address", "address": s}));
                return Ok(json!({"hits": hits}));
            }
        }
        let st = l.read();
        if let Ok(n) = s.trim_start_matches('#').parse::<u32>() {
            if st.props.contains_key(&n) {
                hits.push(json!({"kind": "token", "token": token_json(&st, n)}));
            }
            // ein Block ohne Omni-Transaktionen nur, wenn die Zahl sonst nichts trifft
            if n > 0 && n <= st.done && !s.starts_with('#') && (hits.is_empty() || !st.block_rows(n).is_empty()) {
                hits.push(json!({"kind": "block", "block": n, "txs": st.block_rows(n).len()}));
            }
        }
        let find = s.to_lowercase();
        // erst die Namen, die genau so heissen, dann die so anfangen, dann der Rest, zuletzt die Kategorien
        let mut by_name: Vec<(u8, u32)> = st.props.iter().filter_map(|(id, p)| {
            let name = p.name.to_lowercase();
            let rank = if name == find { 0 } else if name.starts_with(&find) { 1 } else if name.contains(&find) { 2 } else if p.find.contains(&find) { 3 } else { return None };
            Some((rank, *id))
        }).collect();
        by_name.sort_unstable();
        let more = by_name.len().saturating_sub(PAGE);
        hits.extend(by_name.into_iter().take(PAGE).map(|(_, id)| json!({"kind": "token", "token": token_json(&st, id)})));
        Ok(json!({"hits": hits, "more": more}))
    }

    fn content(&self, l: &List, id: &str) -> Res {
        if id.len() > 80 || !id.bytes().all(|c| c.is_ascii_hexdigit() || c == b'i') {
            return Err(missing("no such inscription"));
        }
        let c = l.node.one("ord_content", json!([id])).map_err(node_err)?;
        if c.is_null() {
            return Err(missing("no such inscription"));
        }
        let hex = c["body"].as_str().unwrap_or("");
        let (kind, coding, size) = (&c["content_type"], &c["content_encoding"], hex.len() / 2);
        if size > MAX_CONTENT {
            return Ok(json!({"content_type": kind, "size": size, "too_large": true}));
        }
        let body = unhex(hex).ok_or_else(|| (500, "content unreadable".to_string()))?;
        let is_text = coding.is_null() && kind.as_str().is_some_and(|t| t.starts_with("text/") || t.starts_with("application/json"));
        Ok(match std::str::from_utf8(&body) {
            Ok(t) if is_text => json!({"content_type": kind, "size": size, "text": t}),
            _ => json!({"content_type": kind, "content_encoding": coding, "size": size, "base64": b64(&body)}),
        })
    }
}

fn prop(s: &str) -> Result<u32, (u16, String)> {
    s.parse::<u32>().ok().filter(|n| *n > 0).ok_or_else(|| missing("There is no token with this number."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::list::tests::{dir, node, tx, Fake};

    fn api(name: &str) -> Api {
        let h = |n: u32, t: Vec<Value>| (format!("h{n}"), t);
        let f = Fake {
            blocks: vec![
                h(0, vec![]),
                h(1, vec![tx(1, 1, json!({"type_int": 50, "propertyid": 3})), tx(2, 1, json!({"type_int": 54, "propertyid": 2147483651u32}))]),
                h(2, vec![tx(3, 2, json!({}))]),
                h(3, vec![json!({"txid": format!("{:064x}", 4), "block": 3, "blocktime": 9, "type": "DEx Purchase", "sendingaddress": "K",
                    "purchases": [{"referenceaddress": "V", "propertyid": 3, "amountbought": "4", "amountpaid": "0.10000000"}]})]),
            ],
            extra: HashMap::from([
                ("omni_listproperties".to_string(), json!([
                    {"propertyid": 1, "name": "Reserved"}, {"propertyid": 3, "name": "Blue Berry", "issuer": "A", "divisible": false},
                    {"propertyid": 2147483651u32, "name": "Berry", "non-fungibletoken": true}])),
                ("omni_listpendingtransactions".to_string(), json!([])),
                ("omni_getproperty".to_string(), json!({"name": "Blue Berry", "totaltokens": "10"})),
                ("omni_getactivedexsells".to_string(), json!([{"propertyid": 3, "seller": "V"}, {"propertyid": 4, "seller": "V"}])),
                ("omni_getallbalancesforid".to_string(), json!([{"address": "B", "balance": "1", "reserved": "0"}, {"address": "A", "balance": "2", "reserved": "1"}])),
                ("omni_getnonfungibletokendata".to_string(), json!([{"index": 2, "owner": "A", "grantdata": "x"}])),
                ("omni_getallbalancesforaddress".to_string(), json!([])),
                ("omni_getnonfungibletokens".to_string(), json!([])),
                ("ord_content".to_string(), json!({"content_type": "text/plain", "content_encoding": null, "body": "4869"})),
            ]),
            behind: false,
        };
        let l = List::open(&dir(name), "ltc", "Litecoin", "LTC", node(Arc::new(Mutex::new(f)))).unwrap();
        l.step().unwrap();
        Api::new(vec![Arc::new(l)])
    }

    fn get(a: &Api, url: &str) -> (u16, Value) {
        let (c, b) = a.answer(url);
        (c, serde_json::from_str(&b).unwrap())
    }

    #[test]
    fn the_pages_answer() {
        let a = api("pages");
        let h = get(&a, "/api/ltc/home").1;
        assert_eq!((h["counts"]["txs"].as_u64(), h["counts"]["tokens"].as_u64(), h["counts"]["test"].as_u64()), (Some(4), Some(1), Some(1)));
        assert_eq!((h["counts"]["paid"].as_str(), h["txs"][0]["ty"].as_i64(), h["tip"].as_u64()), (Some("0.10000000"), Some(BUY), Some(3)));
        assert_eq!((h["tokens"][0]["id"].as_u64(), h.get("filling")), (Some(2147483651), None));
        assert_eq!(get(&a, "/api/ltc/txs?kind=dex").1["total"], 1);
        assert_eq!(get(&a, "/api/ltc/txs?page=2").1["txs"], json!([]));
        let t = get(&a, "/api/ltc/token/3").1;
        assert_eq!((t["offers"].as_array().unwrap().len(), t["buys"][0]["buyer"].as_str(), t["txs"].as_u64()), (1, Some("K"), Some(3)));
        let h = get(&a, "/api/ltc/token/3/holders").1;
        assert_eq!((h["holders"][0]["address"].as_str(), h["holders"][0]["share"].as_f64()), (Some("A"), Some(75.0)));
        assert_eq!(get(&a, "/api/ltc/block/1").1["after"], 2);
        assert_eq!(get(&a, "/api/ltc/content/ab").1["text"], "Hi");
    }

    #[test]
    fn one_nft_and_only_if_it_exists() {
        let a = api("nft");
        assert_eq!(get(&a, "/api/ltc/token/3/nft/2").1["nft"]["owner"], "A");
        for bad in ["3", "0", "-1", "x", "1-9", "99999999999"] {
            assert_eq!(get(&a, &format!("/api/ltc/token/3/nft/{bad}")).0, 404, "{bad}");
        }
    }

    #[test]
    fn tokens_are_found_by_name_and_number() {
        let a = api("find");
        let ids = |u: &str| -> Vec<u64> { get(&a, u).1["tokens"].as_array().unwrap().iter().map(|t| t["id"].as_u64().unwrap()).collect() };
        assert_eq!(ids("/api/ltc/tokens?q=berry&sort=old"), [3, 2147483651]);
        assert_eq!(ids("/api/ltc/tokens?q=blue+BER"), [3]);
        assert_eq!(ids("/api/ltc/tokens?kind=test"), [2147483651]);
        assert_eq!(ids("/api/ltc/tokens?q=%233"), [3]);
        let hits = |q: &str| -> Vec<String> { get(&a, &format!("/api/ltc/search?q={q}")).1["hits"].as_array().unwrap().iter().map(|h| h["kind"].as_str().unwrap().to_string()).collect() };
        assert_eq!(hits("3"), ["token", "block"]);
        assert_eq!(get(&a, "/api/ltc/search?q=berry").1["hits"][0]["token"]["id"], 2147483651u32);
        assert_eq!(hits(&format!("{:064X}", 3)), ["tx"]);
        assert_eq!(hits(&"f".repeat(64)), Vec::<String>::new());
        assert_eq!(hits("MU78ANEyiaAAjM4Z7HT8zTB3HWCzrXvM6i"), ["address"]);
    }

    #[test]
    fn what_is_not_there_says_so() {
        let a = api("missing");
        for bad in ["/", "/api/doge/home", "/api/ltc", "/api/ltc/token/0", "/api/ltc/token/x", "/api/ltc/block/9", "/api/ltc/tx/zz", "/api/ltc/address/x", "/api/ltc/content/..", "/api/ltc/nope"] {
            let (c, v) = get(&a, bad);
            assert!(c == 404 && v["error"].is_string(), "{bad}: {c}");
        }
        assert_eq!(get(&a, &format!("/api/ltc/tx/{}", "f".repeat(64))).0, 404);
    }

    #[test]
    fn small_things() {
        assert_eq!((units("1.5"), units("7"), units("")), (150_000_000, 700_000_000, 0));
        assert_eq!(coins(units("12.00000001")), "12.00000001");
        assert_eq!((decode("a%20b+c%zz%C3%A4"), b64(b"Hi!!"), unhex("4869")), ("a b c%zz\u{e4}".to_string(), "SGkhIQ==".to_string(), Some(b"Hi".to_vec())));
        assert_eq!(page_of(0..120, 3), (120, (100..120).collect()));
    }
}
