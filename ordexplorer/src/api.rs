//! Die Fragen der Seite, alle GET, alle nur lesend. <kette> = ltc | tltc | tbtc
//!
//!   /api/status                                  die Ketten und wie weit die Liste ist
//!   /api/<kette>/home                            Zahlen, neueste sichtbare Inschriften, Runen, Token
//!   /api/<kette>/inscriptions?kind=&page=        sichtbare Inschriften einer Art; kind=all: ord's Liste, alles
//!   /api/<kette>/inscription/<id | nummer>       alles ueber eine Inschrift
//!   /api/<kette>/children|parents|gallery/<id>?page=
//!   /api/<kette>/collections|galleries?page=
//!   /api/<kette>/packs                           alle Karten der eigenen Kollektion (packs.rs)
//!   /api/<kette>/runes?page=, /rune/<name | id | nummer>
//!   /api/<kette>/tokens?q=&sort=&page=, /token/<ticker>?page=      LTC-20 / BRC-20 mit Haltern
//!   /api/<kette>/names?q=&after=, /maps?q=&after=, /map/<block>    .ltc/.sats, Litemaps/Bitmaps
//!   /api/<kette>/address/<adresse>?after=&page=, /block/<hoehe | hash>?page=, /output/<txid:n>, /search?q=
//!
//! Inhalte der Inschriften: content.rs. Antworten gelten bis zum naechsten Block, hoechstens FRESH.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::content::{self, Content};
use crate::http::{Reply, Request};
use crate::list::{Kind, List, Row, State};
use crate::node::NodeErr;
use crate::packs::Packs;

const PAGE: usize = 48;
const LINES: usize = 50;
/// ord's Seiten
const ORD_PAGE: usize = 100;
const MAX_KEPT: usize = 400;
const FRESH: Duration = Duration::from_secs(60);
/// Texte bis dahin zeigt die Seite ganz, in Listen nur den Anfang
const MAX_TEXT: u64 = 200_000;
const SHORT_TEXT: u64 = 20_000;
const START: usize = 280;
/// gemerkte Inschriften (aendern sich nie)
const MAX_CARDS: usize = 30_000;
/// Adressen mit sehr vielen Ausgaengen dauern Sekunden: nie mehr als so viele zugleich
const MAX_SLOW: usize = 2;

type Res = Result<Value, (u16, String)>;

struct Kept {
    gen: u64,
    at: Instant,
    body: Arc<[u8]>,
}

pub struct Api {
    lists: Vec<Arc<List>>,
    kept: Mutex<HashMap<String, Kept>>,
    /// je Kette: (Reorgs bisher, Id -> Karte)
    cards: Mutex<HashMap<&'static str, (u64, HashMap<String, Value>)>>,
    slow: AtomicUsize,
    packs: Packs,
}

fn node_err((code, m): NodeErr) -> (u16, String) {
    match code {
        0 | -28 => (503, "The node does not answer right now. Please try again in a moment.".into()),
        _ => (404, m),
    }
}

fn missing(m: &str) -> (u16, String) {
    (404, m.into())
}

/// %XX und + im Frageteil
fn decode(s: &str, plus: bool) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(x)) => {
                out.push(x);
                i += 2;
            }
            (b'+', _) if plus => out.push(b' '),
            (c, _) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Query(HashMap<String, String>);

impl Query {
    fn of(q: &str) -> Query {
        Query(q.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (k.to_string(), decode(v, true))).collect())
    }
    fn get(&self, k: &str) -> &str {
        self.0.get(k).map_or("", |s| s.trim())
    }
    fn page(&self) -> usize {
        self.get("page").parse::<usize>().unwrap_or(1).clamp(1, 10_000_000)
    }
}

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], |a| a)
}

fn is_txid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Wie eine Adresse aussieht; ob es eine ist, sagt der Knoten
fn like_address(s: &str) -> bool {
    (25..=90).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric())
}

/// Mengen der Token kommen mit 18 festen Stellen als ganze Zahl: "1500000000000000000" -> "1.5"
fn scaled(v: &Value) -> Value {
    let s = v.as_str().map_or_else(|| v.to_string(), String::from);
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return Value::Null;
    }
    let s = format!("{s:0>19}");
    let (a, b) = s.split_at(s.len() - 18);
    let b = b.trim_end_matches('0');
    json!(if b.is_empty() { a.to_string() } else { format!("{a}.{b}") })
}

/// Zahlen, die JavaScript nicht mehr genau kennt, als Text (Runen: u128)
fn exact(v: &mut Value) {
    match v {
        Value::Number(n) => {
            let s = n.to_string();
            if s.len() > 15 && s.bytes().all(|c| c.is_ascii_digit()) {
                *v = Value::String(s);
            }
        }
        Value::Array(a) => a.iter_mut().for_each(exact),
        Value::Object(o) => o.values_mut().for_each(exact),
        _ => {}
    }
}

/// Der Anfang eines Textes, an einer Zeichengrenze
fn begin(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_string(),
    }
}

fn row_card(st: &State, r: &Row) -> Value {
    json!({"id": r.id(), "number": r.number, "height": r.h, "time": r.time, "type": st.type_of(r), "kind": st.kind_of(r)})
}

fn token_json(t: &Value) -> Value {
    json!({"ticker": if t["original_tick"].is_string() { &t["original_tick"] } else { &t["ticker"] }, "holders": t["holders"], "max": scaled(&t["max_supply"]), "minted": scaled(&t["minted_supply"]),
        "burned": scaled(&t["burned_supply"]), "limit": scaled(&t["limit_per_mint"]), "deploy": t["deploy_inscription_id"], "block": t["deploy_block_height"], "self_mint": t["is_self_mint"]})
}

struct Slow<'a>(&'a AtomicUsize);

impl Drop for Slow<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

impl Api {
    pub fn new(lists: Vec<Arc<List>>, packs: Packs) -> Api {
        Api { lists, kept: Mutex::default(), cards: Mutex::default(), slow: AtomicUsize::new(0), packs }
    }

    pub fn answer(&self, q: &Request) -> Reply {
        let done = |r: Res| match r {
            Ok(mut v) => {
                exact(&mut v);
                Reply::json(200, v.to_string().into_bytes().into())
            }
            Err((c, m)) => Reply::json(c, json!({"error": m}).to_string().into_bytes().into()),
        };
        let path: Vec<String> = q.path.trim_matches('/').split('/').map(|s| decode(s, false)).collect();
        let seg: Vec<&str> = path.iter().map(String::as_str).collect();
        let (net, rest) = match seg[..] {
            ["api", "status"] => return done(Ok(self.status())),
            ["api", net, ref rest @ ..] if !rest.is_empty() => (net, rest),
            ["on" | "any", ..] => return content::answer(&self.lists, &seg, q),
            _ => return done(Err(missing("no such page"))),
        };
        let Some(l) = self.lists.iter().find(|l| l.id == net) else { return done(Err(missing("no such chain"))) };
        let gen = u64::from(l.read().tip);
        let url = format!("{}?{}", q.path, q.query);
        let keep = url.len() <= 400;
        if keep {
            let k = self.kept.lock().unwrap();
            if let Some(x) = k.get(&url).filter(|x| x.gen == gen && x.at.elapsed() < FRESH) {
                return Reply::json(200, x.body.clone());
            }
        }
        let r = done(self.ask(l, rest, &Query::of(&q.query)));
        if keep && r.code == 200 && r.body.len() < 1 << 20 {
            let mut k = self.kept.lock().unwrap();
            if k.len() >= MAX_KEPT {
                k.retain(|_, x| x.at.elapsed() < FRESH);
                if k.len() >= MAX_KEPT {
                    k.clear();
                }
            }
            k.insert(url, Kept { gen, at: Instant::now(), body: r.body.clone() });
        }
        r
    }

    fn status(&self) -> Value {
        self.lists.iter().map(|l| {
            let ord = l.node.one("ord_status", json!([])).unwrap_or(Value::Null);
            let st = l.read();
            json!({"id": l.id, "name": l.name, "tip": st.tip, "visible": st.len(), "missing_before": st.old, "problem": st.problem, "ord": ord})
        }).collect()
    }

    fn ask(&self, l: &List, seg: &[&str], q: &Query) -> Res {
        let mut v = match *seg {
            ["home"] => self.home(l),
            ["inscriptions"] => self.inscriptions(l, q),
            ["inscription", i] => self.inscription(l, i),
            ["children", i] => self.relatives(l, "ord_children", i, q),
            ["parents", i] => self.relatives(l, "ord_parents", i, q),
            ["gallery", i] => self.gallery(l, i, q),
            ["collections"] => self.ord_list(l, "ord_collections", vec![], q),
            ["galleries"] => self.ord_list(l, "ord_galleries", vec![], q),
            ["packs"] => self.packs.all(l).map_err(node_err),
            ["runes"] => self.runes(l, q),
            ["rune", r] => self.rune(l, r),
            ["tokens"] => self.tokens(l, q),
            ["token", t] => self.token(l, t, q),
            ["names"] => self.found(l, 1, q),
            ["maps"] => self.found(l, 2, q),
            ["map", h] => self.map(l, h),
            ["address", a] => self.address(l, a, q),
            ["block", h] => self.block(l, h, q),
            ["output", o] => self.output(l, o),
            ["search"] => self.search(l, q.get("q")),
            ["status"] => Ok(json!({"chains": self.status()})),
            _ => Err(missing("no such page")),
        }?;
        v["tip"] = json!(l.read().tip);
        Ok(v)
    }

    /// Eine Protokoll-Abfrage (0 = Token, 1 = Namen, 2 = Karten); was es nicht gibt, ist None
    fn proto(&self, l: &List, which: usize, action: &str, p: Value) -> Option<Value> {
        l.node.one(&format!("{}{action}", l.protocols[which]), json!([p])).ok().filter(|v| !v.is_null())
    }

    /// Karten zu Kennungen: Nummer, Art, bei kurzem Text der Anfang. Einmal gelesen, bleibt es gemerkt
    fn cards(&self, l: &List, ids: &[&str]) -> Result<Vec<Value>, (u16, String)> {
        let cuts = l.read().cuts;
        let mut have: HashMap<String, Value> = HashMap::new();
        {
            let mut all = self.cards.lock().unwrap();
            let c = all.entry(l.id).or_default();
            if c.0 != cuts || c.1.len() > MAX_CARDS {
                *c = (cuts, HashMap::new());
            }
            have.extend(ids.iter().filter_map(|i| Some((i.to_string(), c.1.get(*i)?.clone()))));
        }
        let mut need: Vec<&str> = ids.iter().copied().filter(|i| !have.contains_key(*i)).collect();
        need.sort_unstable();
        need.dedup();
        if !need.is_empty() {
            let calls: Vec<_> = need.iter().map(|i| ("ord_inscription", json!([i]))).collect();
            let mut new = Vec::new();
            for (i, r) in need.iter().zip(l.node.many(&calls).map_err(node_err)?) {
                let Some(v) = r.ok().filter(|v| !v.is_null()) else { continue };
                let ty = v["effective_content_type"].as_str().unwrap_or("");
                new.push(json!({"id": i, "number": v["number"], "height": v["height"], "time": v["timestamp"], "type": ty, "kind": Kind::of(ty).name(), "length": v["content_length"], "title": v["properties"]["attributes"]["title"]}));
            }
            let short: Vec<usize> = (0..new.len()).filter(|i| new[*i]["kind"] == "text" && new[*i]["length"].as_u64().is_none_or(|n| n <= SHORT_TEXT)).collect();
            let calls: Vec<_> = short.iter().map(|i| ("ord_content", json!([new[*i]["id"]]))).collect();
            for (i, r) in short.into_iter().zip(l.node.many(&calls).map_err(node_err)?) {
                let text = r.ok().filter(|c| c["content_encoding"].is_null()).and_then(|c| content::unhex(c["body"].as_str()?)).map(|b| begin(&String::from_utf8_lossy(&b), START));
                new[i]["text"] = json!(text);
            }
            let mut all = self.cards.lock().unwrap();
            let c = all.entry(l.id).or_default();
            for v in new {
                let id = v["id"].as_str().unwrap_or("").to_string();
                if c.0 == cuts {
                    c.1.insert(id.clone(), v.clone());
                }
                have.insert(id, v);
            }
        }
        Ok(ids.iter().filter_map(|i| have.get(*i).cloned()).collect())
    }

    fn cards_of(&self, l: &List, ids: &Value) -> Result<Vec<Value>, (u16, String)> {
        self.cards(l, &arr(ids).iter().filter_map(Value::as_str).collect::<Vec<_>>())
    }

    /// Eine Karte zu jedem Eintrag, der eine Inschrift nennt
    fn home(&self, l: &List) -> Res {
        let tokens = self.proto(l, 0, "tickers", json!({"limit": 8}));
        let mut a = l.node.many(&[("ord_status", json!([])), ("ord_runes", json!([0])), ("ord_collections", json!([0]))]).map_err(node_err)?.into_iter();
        let s = a.next().unwrap().map_err(node_err)?;
        let runes = a.next().unwrap().unwrap_or(Value::Null);
        let collections = a.next().unwrap().unwrap_or(Value::Null);
        let some: Vec<&str> = arr(&collections["ids"]).iter().filter_map(Value::as_str).take(7).collect();
        let collections = self.cards(l, &some)?;
        let st = l.read();
        let latest: Vec<Value> = st.rows().take(14).map(|r| row_card(&st, r)).collect();
        let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
        for r in st.rows() {
            *kinds.entry(st.kind_of(r)).or_default() += 1;
        }
        Ok(json!({"counts": {"inscriptions": s["inscriptions"], "cursed": s["cursed_inscriptions"], "runes": s["runes"], "visible": st.len(), "kinds": kinds},
            "latest": latest, "collections": collections, "runes": arr(&runes["entries"]).iter().take(8).collect::<Vec<_>>(), "filling": filling(&st),
            "tokens": tokens.map(|t| arr(&t["tickers"]).iter().map(token_json).collect::<Vec<_>>())}))
    }

    fn inscriptions(&self, l: &List, q: &Query) -> Res {
        let (kind, page) = (q.get("kind"), q.page());
        if kind == "all" {
            let mut v = self.ord_list(l, "ord_inscriptions", vec![], q)?;
            v["total"] = l.node.one("ord_status", json!([])).map_err(node_err)?["inscriptions"].clone();
            v["size"] = json!(ORD_PAGE);
            return Ok(v);
        }
        let st = l.read();
        let of = |r: &&Row| kind.is_empty() || st.kind_of(r) == kind;
        let total = if kind.is_empty() { st.len() } else { st.rows().filter(of).count() };
        let items: Vec<Value> = st.rows().filter(of).skip((page - 1).saturating_mul(PAGE)).take(PAGE).map(|r| row_card(&st, r)).collect();
        Ok(json!({"items": items, "total": total, "page": page, "size": PAGE, "filling": filling(&st)}))
    }

    /// Eine von ord's Listen: {"ids", "more"}, Seiten ab 0
    fn ord_list(&self, l: &List, method: &str, mut p: Vec<Value>, q: &Query) -> Res {
        p.push(json!(q.page() - 1));
        let v = l.node.one(method, Value::Array(p)).map_err(node_err)?;
        Ok(json!({"items": self.cards_of(l, &v["ids"])?, "more": v["more"], "page": q.page()}))
    }

    fn relatives(&self, l: &List, method: &str, id: &str, q: &Query) -> Res {
        if !content::is_id(id) {
            return Err(missing("This is not an inscription ID."));
        }
        let mut v = self.ord_list(l, method, vec![json!(id)], q)?;
        v["of"] = json!(self.cards(l, &[id])?.first());
        Ok(v)
    }

    fn gallery(&self, l: &List, id: &str, q: &Query) -> Res {
        if !content::is_id(id) {
            return Err(missing("This is not an inscription ID."));
        }
        let v = l.node.one("ord_inscription", json!([id])).map_err(node_err)?;
        let all = arr(&v["properties"]["gallery"]);
        let ids: Vec<&str> = all.iter().filter_map(|x| x["id"].as_str()).skip((q.page() - 1).saturating_mul(PAGE)).take(PAGE).collect();
        Ok(json!({"items": self.cards(l, &ids)?, "total": all.len(), "page": q.page(), "size": PAGE, "of": self.cards(l, &[id])?.first()}))
    }

    fn inscription(&self, l: &List, i: &str) -> Res {
        let number = i.parse::<i32>().ok();
        if number.is_none() && !content::is_id(i) {
            return Err(missing("This is not an inscription ID or number."));
        }
        let mut v = l.node.one("ord_inscription", number.map_or(json!([i]), |n| json!([n]))).map_err(node_err)?;
        let Some(id) = v["id"].as_str().map(String::from) else { return Err(missing("There is no such inscription.")) };
        let d = l.node.one("ord_details", json!([id])).map_err(node_err)?;
        let ty = v["effective_content_type"].as_str().unwrap_or("").to_string();
        let kind = Kind::of(&ty);
        let gallery = arr(&v["properties"]["gallery"]).len();
        let first = |list: &Value| arr(list).iter().filter_map(Value::as_str).take(6).map(String::from).collect::<Vec<_>>();
        let (parents, children) = (first(&v["parents"]), first(&v["children"]));
        let items: Vec<String> = arr(&v["properties"]["gallery"]).iter().filter_map(|x| x["id"].as_str()).take(6).map(String::from).collect();
        let cards = |ids: &[String]| self.cards(l, &ids.iter().map(String::as_str).collect::<Vec<_>>());
        let mut out = json!({"parents": cards(&parents)?, "children": cards(&children)?, "gallery": cards(&items)?, "gallery_total": gallery, "kind": kind.name(), "details": d});
        let svg = ty.starts_with("image/svg");
        if (kind == Kind::Text || svg) && v["content_length"].as_u64().is_none_or(|n| n <= MAX_TEXT) {
            if let Some(b) = Content::load(l, &id).ok().and_then(Content::plain) {
                if svg {
                    // ein SVG mit Skript oder anderen Inschriften darin: als Bild waere es nicht vollstaendig
                    let has = |n: &[u8]| b.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n));
                    out["active"] = json!(has(b"<script") || has(b"/content/") || has(b"<foreignobject"));
                } else {
                    out["text"] = json!(String::from_utf8_lossy(&b[..b.len().min(MAX_TEXT as usize)]));
                }
            }
        }
        if kind == Kind::Text {
            // was ein Text bedeutet: Name, Karte, Token
            out["name"] = self.proto(l, 1, "by_inscription", json!({"inscription_id": id})).map_or(Value::Null, |x| x["name"].clone());
            out["map"] = self.proto(l, 2, "by_inscription", json!({"inscription_id": id})).map_or(Value::Null, |x| x[if l.id == "tbtc" { "bitmap_number" } else { "litemap_number" }].clone());
            out["token_events"] = self.proto(l, 0, "events_by_inscriptions", json!({"inscription_ids": [id]})).map_or(Value::Null, |x| {
                arr(&x["inscriptions"][0]["events"]).iter().take(20).map(|e| json!({"type": e["event_type"], "tick": if e["original_tick"].is_string() { &e["original_tick"] } else { &e["tick"] }, "amount": scaled(&e["amount"])})).collect()
            });
        }
        if let Some(o) = v.as_object_mut() {
            o.remove("children");
            if let Some(p) = o.get_mut("properties").and_then(Value::as_object_mut) {
                p.remove("gallery");
            }
        }
        out["inscription"] = v;
        Ok(out)
    }

    fn runes(&self, l: &List, q: &Query) -> Res {
        let v = l.node.one("ord_runes", json!([q.page() - 1])).map_err(node_err)?;
        let total = l.node.one("ord_status", json!([])).map_err(node_err)?["runes"].clone();
        Ok(json!({"runes": v["entries"], "total": total, "page": q.page(), "size": 50}))
    }

    fn rune(&self, l: &List, r: &str) -> Res {
        let v = l.node.one("ord_rune", json!([r])).map_err(node_err)?;
        if v.is_null() {
            return Err(missing("There is no such rune."));
        }
        let parent = match v["parent"].as_str() {
            Some(p) => self.cards(l, &[p])?.pop(),
            None => None,
        };
        Ok(json!({"rune": v, "parent": parent}))
    }

    fn tokens(&self, l: &List, q: &Query) -> Res {
        let sort = match q.get("sort") {
            "new" => "deploy_height",
            "progress" => "mint_progress",
            _ => "holders",
        };
        let mut p = json!({"limit": LINES, "offset": (q.page() - 1) * LINES, "sort": sort});
        if !q.get("q").is_empty() {
            p["search"] = json!(q.get("q"));
        }
        let v = l.node.one(&format!("{}tickers", l.protocols[0]), json!([p])).map_err(node_err)?;
        Ok(json!({"tokens": arr(&v["tickers"]).iter().map(token_json).collect::<Vec<_>>(), "more": v["has_more"], "page": q.page()}))
    }

    fn token(&self, l: &List, tick: &str, q: &Query) -> Res {
        let t = l.node.one(&format!("{}ticker", l.protocols[0]), json!([{"ticker": tick}])).map_err(|e| if e.0 == -5 { missing("There is no such token.") } else { node_err(e) })?;
        let h = l.node.one(&format!("{}ticker_holders", l.protocols[0]), json!([{"ticker": tick, "limit": LINES, "offset": (q.page() - 1) * LINES}])).map_err(node_err)?;
        let holders: Vec<Value> = arr(&h["holders"]).iter().map(|x| json!({"address": x["address"], "script": x["pkscript"], "balance": scaled(&x["balance"])})).collect();
        Ok(json!({"token": token_json(&t), "holders": holders, "total": t["holders"], "page": q.page(), "size": LINES}))
    }

    /// Namen und Karten nach ihrem Anfang
    fn found(&self, l: &List, which: usize, q: &Query) -> Res {
        let mut p = json!({"limit": LINES, "prefix": q.get("q").to_lowercase()});
        if !q.get("after").is_empty() {
            p["after"] = json!(q.get("after"));
        }
        if which == 2 && q.get("q").is_empty() {
            return Ok(json!({"found": [], "next": null}));
        }
        let v = l.node.one(&format!("{}search", l.protocols[which]), json!([p])).map_err(node_err)?;
        let list = v.as_object().into_iter().flatten().find_map(|(_, x)| x.as_array()).cloned().unwrap_or_default();
        let found: Vec<Value> = list.iter().map(|x| json!({"id": x["inscription_id"], "number": x["inscription_number"], "block": x["block_height"], "name": x["name"],
            "map": if x["litemap_number"].is_null() { &x["bitmap_number"] } else { &x["litemap_number"] }})).collect();
        Ok(json!({"found": found, "next": v["next_after"]}))
    }

    /// Fuer das Bild eines Blocks: was jede Transaktion auszahlt, in der Reihenfolge des Blocks (wie /api/ord/mapblock der Arcade)
    fn map(&self, l: &List, h: &str) -> Res {
        let h: u32 = h.parse().map_err(|_| missing("This is not a block number."))?;
        let b = l.node.one("ord_block", json!([h])).map_err(|e| if e.0 == -5 { missing("There is no such block yet.") } else { node_err(e) })?;
        let values: Vec<u64> = arr(&b["transactions"]).iter().map(|t| arr(&t["output"]).iter().filter_map(|o| o["value"].as_u64()).sum()).collect();
        let owner = self.proto(l, 2, "claim", json!({"key": h.to_string()})).map(|c| {
            let i = &c["data"]["inscription"];
            json!({"id": i["id"], "number": i["number"], "address": i["owner"]["address"]})
        }).filter(|o| !o["id"].is_null());
        Ok(json!({"block": h, "values": values, "claim": owner}))
    }

    fn address(&self, l: &List, a: &str, q: &Query) -> Res {
        if !like_address(a) {
            return Err(missing("This is not an address of this chain."));
        }
        if self.slow.fetch_add(1, Ordering::SeqCst) >= MAX_SLOW {
            self.slow.fetch_sub(1, Ordering::SeqCst);
            return Err((503, "Other addresses are being read right now. Please try again in a moment.".into()));
        }
        let _slow = Slow(&self.slow);
        let after = Some(q.get("after")).filter(|x| !x.is_empty());
        let bad = |e: NodeErr| if e.0 == -8 { missing("This is not an address of this chain.") } else { node_err(e) };
        let v = l.node.one("ord_outputs_address", json!([a, "inscribed", after])).map_err(bad)?;
        let ids: Vec<&str> = arr(&v["outputs"]).iter().flat_map(|o| arr(&o["inscriptions"])).filter_map(Value::as_str).collect();
        let page = q.page();
        let mut out = json!({"address": a, "total": ids.len(), "page": page, "size": PAGE, "next": v["next"], "after": after,
            "items": self.cards(l, &ids.iter().copied().skip((page - 1).saturating_mul(PAGE)).take(PAGE).collect::<Vec<_>>())?});
        if after.is_none() && page == 1 {
            // Runen auf den ersten 1000 Runen-Ausgaengen; Mengen u128
            let r = l.node.one("ord_outputs_address", json!([a, "runic"])).map_err(bad)?;
            let mut runes: BTreeMap<String, (u128, Value, Value)> = BTreeMap::new();
            for (name, p) in arr(&r["outputs"]).iter().filter_map(|o| o["runes"].as_object()).flatten() {
                let e = runes.entry(name.clone()).or_insert((0, p["divisibility"].clone(), p["symbol"].clone()));
                e.0 += p["amount"].to_string().parse::<u128>().unwrap_or(0);
            }
            out["runes"] = runes.into_iter().map(|(n, (a, d, s))| json!({"name": n, "amount": a.to_string(), "divisibility": d, "symbol": s})).collect();
            out["runes_more"] = r["more"].clone();
            let t = self.proto(l, 0, "address_balances", json!({"address": a, "limit": 200}));
            out["tokens"] = t.map_or(json!([]), |t| arr(&t["balances"]).iter().map(|b| json!({"ticker": b["tick"], "balance": scaled(&b["balance"]), "available": scaled(&b["available_balance"])})).collect());
        }
        let text: Vec<Value> = arr(&out["items"]).iter().filter(|i| i["kind"] == "text").map(|i| i["id"].clone()).collect();
        if !text.is_empty() {
            if let Some(n) = self.proto(l, 1, "by_inscriptions", json!({"inscription_ids": text})) {
                out["names"] = n;
            }
        }
        Ok(out)
    }

    fn block(&self, l: &List, h: &str, q: &Query) -> Res {
        let none = |e: NodeErr| if matches!(e.0, -5 | -8) { missing("There is no such block.") } else { node_err(e) };
        let b = l.node.one("ord_block", json!([h])).map_err(none)?;
        let (page, all) = (q.page(), arr(&b["inscriptions"]));
        let head = l.node.one("getblockheader", json!([b["hash"]])).map_err(none)?;
        let ids: Vec<&str> = all.iter().filter_map(Value::as_str).skip((page - 1).saturating_mul(PAGE)).take(PAGE).collect();
        Ok(json!({"height": b["height"], "best": b["best_height"], "hash": b["hash"], "time": head["time"], "previous": head["previousblockhash"], "difficulty": head["difficulty"], "txs": arr(&b["transactions"]).len(), "runes": b["runes"],
            "items": self.cards(l, &ids)?, "total": all.len(), "page": page, "size": PAGE}))
    }

    fn output(&self, l: &List, o: &str) -> Res {
        let v = l.node.one("ord_output", json!([o])).map_err(|e| if matches!(e.0, -5 | -8) { missing("This output is unknown. The index only knows unspent outputs and those that once held an inscription.") } else { node_err(e) })?;
        let ids: Vec<&str> = arr(&v["inscriptions"]).iter().filter_map(Value::as_str).collect();
        let mut out = json!({"items": self.cards(l, &ids[..ids.len().min(ORD_PAGE)])?, "total": ids.len()});
        out["output"] = v;
        out["output"]["inscriptions"] = Value::Null;
        Ok(out)
    }

    /// Alles, was auf die Eingabe passt: [{"kind", "path", ...}]
    fn search(&self, l: &List, s: &str) -> Res {
        let mut hits: Vec<Value> = Vec::new();
        let card = |ids: &[&str]| self.cards(l, ids).unwrap_or_default();
        let low = s.to_lowercase();
        if s.is_empty() || s.len() > 200 {
            return Ok(json!({"hits": hits}));
        }
        if content::is_id(&low) {
            hits.extend(card(&[&low]).into_iter().map(|c| json!({"kind": "inscription", "item": c})));
        } else if is_txid(&low) {
            if let Ok(b) = l.node.one("getblockheader", json!([low])) {
                hits.push(json!({"kind": "block", "block": b["height"]}));
            }
            let ids: Vec<String> = (0..10).map(|i| format!("{low}i{i}")).collect();
            hits.extend(card(&ids.iter().map(String::as_str).collect::<Vec<_>>()).into_iter().map(|c| json!({"kind": "inscription", "item": c})));
        } else if low.split_once(':').is_some_and(|(t, n)| is_txid(t) && n.parse::<u32>().is_ok()) {
            if l.node.one("ord_output", json!([low])).is_ok() {
                hits.push(json!({"kind": "output", "output": low}));
            }
        } else {
            if let Ok(n) = low.trim_start_matches('#').parse::<i32>() {
                let v = l.node.one("ord_inscription", json!([n])).unwrap_or(Value::Null);
                if let Some(id) = v["id"].as_str() {
                    hits.extend(card(&[id]).into_iter().map(|c| json!({"kind": "inscription", "item": c})));
                }
                if n >= 0 && n as u32 <= l.read().tip {
                    hits.push(json!({"kind": "block", "block": n}));
                }
            }
            if let Some(b) = self.proto(l, 0, "address_balances", json!({"address": s, "limit": 1})).filter(|_| like_address(s)) {
                hits.push(json!({"kind": "address", "address": b["address"]}));
            }
            let rune: String = s.to_uppercase().chars().map(|c| if c == '.' { '•' } else { c }).filter(|c| !c.is_whitespace()).collect();
            if rune.chars().all(|c| c.is_ascii_uppercase() || c == '•') && rune.chars().any(|c| c != '•') {
                if let Ok(r) = l.node.one("ord_rune", json!([rune])) {
                    if !r.is_null() {
                        hits.push(json!({"kind": "rune", "rune": r["entry"]["spaced_rune"], "symbol": r["entry"]["symbol"]}));
                    }
                }
            }
            if (1..=8).contains(&s.len()) {
                if let Some(t) = self.proto(l, 0, "ticker", json!({"ticker": s})) {
                    hits.push(json!({"kind": "token", "token": token_json(&t)}));
                }
            }
            if let Some(n) = low.strip_suffix(".litemap").or(low.strip_suffix(".bitmap")).and_then(|n| n.parse::<u32>().ok()) {
                hits.push(json!({"kind": "map", "map": n}));
            } else if s.len() <= 80 {
                let n = self.proto(l, 1, "search", json!({"prefix": low, "limit": 10})).unwrap_or(Value::Null);
                hits.extend(arr(&n["names"]).iter().map(|x| json!({"kind": "name", "name": x["name"], "id": x["inscription_id"], "number": x["inscription_number"]})));
            }
        }
        Ok(json!({"hits": hits}))
    }
}

/// Solange das Alte noch gelesen wird, sagt es die Seite dazu
fn filling(st: &State) -> Value {
    match st.old {
        Some(0) => Value::Null,
        Some(n) => json!({"before": n}),
        None => json!({"before": null}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_stay_exact() {
        assert_eq!(scaled(&json!("50000000000000000000000000")), json!("50000000"));
        assert_eq!((scaled(&json!("1500000000000000000")), scaled(&json!("1")), scaled(&json!("0")), scaled(&json!("x"))), (json!("1.5"), json!("0.000000000000000001"), json!("0"), Value::Null));
        let mut v: Value = serde_json::from_str(r#"{"a":[340282366920938463463374607431768211455,7,1.5]}"#).unwrap();
        exact(&mut v);
        assert_eq!(v.to_string(), r#"{"a":["340282366920938463463374607431768211455",7,1.5]}"#);
    }

    #[test]
    fn asked_words_and_beginnings() {
        assert_eq!(Query::of("q=a+b%20%E2%80%A2&page=3").get("q"), "a b •");
        assert_eq!((Query::of("page=0").page(), Query::of("").page(), decode("a+b", false)), (1, 1, "a+b".into()));
        assert_eq!((begin("äöü", 2), begin("äö", 2)), ("äö…".into(), "äö".into()));
    }
}
