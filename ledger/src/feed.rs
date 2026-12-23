//! Der oeffentliche Feed, Profile und Folgen (Plan v1-apps-ledger Schritt 6; arcade-v1 arcaded feedsvc.rs, follows.rs,
//! arcledger.rs a_*, asocial.rs). Gelesen werden tPEP und tARC zusammen wie bei arcade-v1, geschrieben wird auf ARCADE.
//!
//! - Loeschen und Aendern zaehlen nur vom Autor selbst (das juengste gilt), Meinungen je Person: die juengste.
//! - Ein Trinkgeld zaehlt mit dem, was seine Transaktion dem Autor gezahlt hat, nie vom Autor selbst.
//! - Punkte = Likes - Dislikes + Geteilt + Trinkgeld; beliebt = (1 + Punkte) / (Alter in Stunden + 2)^1.5.
//! Eine Person ist ihr Schluessel: Adressen stehen in der Form der ARCADE-Chain. Stummschalten und Kontakte sind Sache
//! des Betrachters (sein Browser), hier gibt es fuer alle dasselbe.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use arcade_ledger::address::{base58check, decode_base58check};
use arcade_ledger::aproto::{self, Target};
use arcade_ledger::{engine as led, index, messages as m};
use arcade_msg::content::File;
use arcade_msg::public::{Act, FeedAct, Post};
use arcade_store::KeyBuf;
use serde_json::{json, Value};

use crate::market::unit;
use crate::names::{moved, norm, Ask};
use crate::sync::Led;

type R = Result<Value, String>;

const NO_ARC: &str = "the ARCADE chain isn't running here";
/// So tief werden Antworten auf Antworten gezeigt (v1)
const DEEP: usize = 6;
const MOST_TARGETS_TEXT: usize = 2000;

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn arc<'a>(ask: &Ask<'a>) -> Result<Ask<'a>, String> {
    let l = ask.all.iter().find(|l| l.chain.params.key == "arctest").ok_or(NO_ARC)?;
    Ok(Ask { l, all: ask.all })
}

/// Der Schluessel-Hash einer Adresse (P2PKH), hex
fn key(a: &str) -> Option<String> {
    decode_base58check(a).filter(|(_, h)| h.len() == 20).map(|(_, h)| hex::encode(h))
}

// ------------------------------------------------------------------ Beitraege und Regungen beider Ketten

/// Alles Oeffentliche beider Ketten, einmal je Stand gelesen
struct All {
    posts: Vec<Value>,
    acts: Vec<Value>,
    on: HashMap<String, Vec<usize>>, // Ziel -> Stellen in acts
}

impl All {
    fn new(mut posts: Vec<Value>, mut acts: Vec<Value>) -> All {
        posts.sort_by_key(order);
        acts.sort_by_key(order);
        let mut on: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, a) in acts.iter().enumerate() {
            on.entry(a["target"].as_str().unwrap_or("").to_string()).or_default().push(i);
        }
        All { posts, acts, on }
    }
    fn on<'a>(&'a self, target: &str) -> impl Iterator<Item = &'a Value> + 'a {
        self.on.get(target).into_iter().flatten().map(|i| &self.acts[*i])
    }
    /// Wer den Beitrag oder die Antwort geschrieben hat
    fn author(&self, txid: &str) -> Option<&str> {
        self.posts.iter().chain(&self.acts).find(|p| p["txid"] == txid)?["from"].as_str()
    }
}

/// Reihenfolge ueber die Ketten: Blockzeit, dann Hoehe, dann Platz im Block
fn order(v: &Value) -> (u64, u64, u64) {
    let n = |k: &str| v[k].as_u64().unwrap_or(0);
    (n("t"), n("h"), n("p"))
}

type Stand = Vec<(u16, String)>;

fn all(ask: &Ask) -> Result<Arc<All>, String> {
    static A: Mutex<Option<(Stand, Arc<All>)>> = Mutex::new(None);
    let to = arc(ask)?.l.chain.params;
    let mut at: Stand = Vec::new();
    for l in ask.all {
        at.push((l.c(), l.tip_id()?.to_hex()));
    }
    let mut g = A.lock().unwrap();
    if let Some((s, a)) = g.as_ref() {
        if *s == at {
            return Ok(a.clone());
        }
    }
    let (mut posts, mut acts) = (Vec::new(), Vec::new());
    for l in ask.all {
        let p = l.chain.params;
        let home = |a: &Value| a.as_str().map(|a| moved(a, p, to).unwrap_or_else(|| a.to_string()));
        let mut found: Vec<(bool, u32, Value)> = Vec::new();
        for (table, post) in [(m::POST, true), (m::ACT, false)] {
            for (k, v) in l.db.store(0).read(|r| r.scan_prefix(table, &l.c().to_be_bytes())).map_err(e)? {
                let (Some((h, pos)), Ok(mut v)) = (at_of(&k), serde_json::from_slice::<Value>(&v)) else { continue };
                v["from"] = json!(home(&v["from"]));
                if let Some(o) = v["outs"].as_array() {
                    v["outs"] = o.iter().map(|o| json!([home(&o[0]), o[1]])).collect();
                }
                v["h"] = json!(h);
                v["p"] = json!(pos);
                v["chain"] = json!(p.key);
                found.push((post, h, v));
            }
        }
        // alle Blockzeiten in einem Paket: einzeln gefragt dauerte das erste Lesen fast zwei Minuten
        let times = l.times(&found.iter().map(|f| f.1).collect::<Vec<_>>());
        for ((post, _, mut v), t) in found.into_iter().zip(times) {
            v["t"] = json!(t.unwrap_or(0));
            if post { posts.push(v) } else { acts.push(v) }
        }
    }
    let a = Arc::new(All::new(posts, acts));
    *g = Some((at, a.clone()));
    Ok(a)
}

/// Kette (2) | Hoehe (4) | Platz (4)
fn at_of(k: &[u8]) -> Option<(u32, u32)> {
    let n = |i: usize| Some(u32::from_be_bytes(k.get(i..i + 4)?.try_into().ok()?));
    Some((n(2)?, n(6)?))
}

#[derive(Debug, Default, PartialEq)]
struct Sum {
    hidden: bool,
    text: Option<String>,
    likes: usize,
    dislikes: usize,
    shares: usize,
    tips: u64,
    tip_count: usize,
    mine: Option<&'static str>,
}

/// Was aus einem Beitrag geworden ist (v1 feedsvc.rs resolve). `acts` steht in Kettenreihenfolge.
fn sum(a: &All, txid: &str, author: &str, me: &str) -> Sum {
    let kind = |x: &Value| x["kind"].as_u64().unwrap_or(0) as u8;
    let mut s = Sum::default();
    let mut opinion: BTreeMap<&str, u8> = BTreeMap::new();
    for x in a.on(txid) {
        let from = x["from"].as_str().unwrap_or("");
        match Act::from_u8(kind(x)) {
            Some(Act::Delete) if from == author => s.hidden = true,
            Some(Act::Edit) if from == author => s.text = x["text"].as_str().map(String::from),
            Some(Act::Like | Act::Unlike | Act::Dislike | Act::Undislike) => {
                opinion.insert(from, kind(x));
            }
            // geteilt zaehlt, solange es der Teilende nicht selbst geloescht hat
            Some(Act::Share) => {
                let gone = a.on(x["txid"].as_str().unwrap_or("-")).any(|d| kind(d) == Act::Delete as u8 && d["from"] == x["from"]);
                s.shares += usize::from(!gone);
            }
            Some(Act::Tip) if from != author => {
                let paid: u64 = x["outs"].as_array().into_iter().flatten().filter(|o| o[0] == author).filter_map(|o| o[1].as_u64()).sum();
                if paid > 0 {
                    s.tips += paid;
                    s.tip_count += 1;
                }
            }
            _ => {}
        }
    }
    s.likes = opinion.values().filter(|k| **k == Act::Like as u8).count();
    s.dislikes = opinion.values().filter(|k| **k == Act::Dislike as u8).count();
    s.mine = opinion.get(me).map(|k| match *k {
        1 => "like",
        8 => "dislike",
        _ => "none",
    });
    s
}

fn score(s: &Sum) -> f64 {
    let tips = if s.tip_count > 0 { s.tip_count as f64 * 2.0 + (1.0 + s.tips as f64 / 1e8).log10() } else { 0.0 };
    s.likes as f64 - s.dislikes as f64 + s.shares as f64 + tips
}

struct Show<'a> {
    ask: Ask<'a>, // auf ARCADE gestellt
    all: &'a All,
    me: &'a str,
    who: HashMap<(String, String), Value>,
}

impl Show<'_> {
    /// Wer schreibt: der @name auf der Kette des Beitrags, sonst der auf ARCADE; der Name aus seinem Profil
    fn author(&mut self, a: &str, chain: &str) -> Value {
        let k = (a.to_string(), chain.to_string());
        if let Some(v) = self.who.get(&k) {
            return v.clone();
        }
        let to = self.ask.l.chain.params;
        let on = self.ask.all.iter().find(|l| l.chain.params.key == chain);
        let tag = on.and_then(|l| Ask { l, all: self.ask.all }.tag_of(&moved(a, to, l.chain.params)?)).or_else(|| self.ask.tag_of(a));
        let prof = stated(&self.ask, a).map(|x| x.1).unwrap_or(Value::Null);
        let v = json!({"address": a, "tag": tag, "name": prof["name"], "pfp": prof["pfp"], "key": prof["pubkey"]});
        self.who.insert(k, v.clone());
        v
    }

    fn row(&mut self, p: &Value, deep: usize) -> Option<(Value, f64)> {
        let (txid, from) = (p["txid"].as_str()?, p["from"].as_str()?);
        let s = sum(self.all, txid, from, self.me);
        if s.hidden {
            return None;
        }
        let all = self.all;
        let replies: Vec<Value> = if deep < DEEP {
            all.on(txid).filter(|a| a["kind"] == Act::Reply as u8).filter_map(|a| self.row(a, deep + 1)).map(|r| r.0).collect()
        } else {
            vec![]
        };
        let age = now().saturating_sub(p["t"].as_u64().unwrap_or(0)) as f64 / 3600.0;
        let n = score(&s);
        Some((json!({"txid": txid, "author": self.author(from, p["chain"].as_str().unwrap_or("")), "channel": p["channel"], "nick": p["nick"],
            "text": s.text.as_deref().or(p["text"].as_str()).unwrap_or(""), "edited": s.text.is_some(), "muted": false, "file": p["file"], "height": p["h"],
            "chain": p["chain"], "likes": s.likes, "dislikes": s.dislikes, "shares": s.shares, "tips": s.tips, "tip_count": s.tip_count,
            "mine": from == self.me, "my_opinion": s.mine, "score": n, "replies": replies, "age_hours": age}), (1.0 + n) / (age + 2.0).powf(1.5)))
    }
}

/// {order: popular | new | following, channel?, author? | tag?, txid?, limit, offset, me?}
fn feed(ask: &Ask, a: &Value) -> R {
    let ask = arc(ask)?;
    let all = all(&ask)?;
    let s = |k: &str| a[k].as_str().map(str::trim).filter(|v| !v.is_empty());
    let me = s("me").unwrap_or("");
    let author = match (s("author"), s("tag")) {
        (Some(x), _) => Some(address_of(&ask, x)?),
        (None, Some(t)) => Some(address_of(&ask, &format!("@{}", norm(t)))?),
        _ => None,
    };
    let order_by = s("order").unwrap_or("popular");
    let following = if order_by == "following" { follow_list(&all, me, true) } else { vec![] };
    let (limit, offset) = (a["limit"].as_u64().unwrap_or(30).clamp(1, 100) as usize, a["offset"].as_u64().unwrap_or(0) as usize);
    let mut show = Show { ask, all: &all, me, who: HashMap::new() };
    let mut out: Vec<(f64, (u64, u64, u64), Value)> = Vec::new();
    for p in &all.posts {
        let from = p["from"].as_str().unwrap_or("");
        if s("channel").is_some_and(|c| p["channel"] != c) || author.as_deref().is_some_and(|x| x != from) || s("txid").is_some_and(|t| p["txid"] != t)
            || (order_by == "following" && from != me && !following.iter().any(|f| f == from))
        {
            continue;
        }
        if let Some((v, hot)) = show.row(p, 0) {
            out.push((hot, order(p), v));
        }
    }
    if order_by == "popular" {
        out.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)));
    } else {
        out.sort_by(|a, b| b.1.cmp(&a.1));
    }
    let total = out.len();
    let posts: Vec<Value> = out.into_iter().skip(offset).take(limit).map(|x| x.2).collect();
    Ok(json!({"posts": posts, "total": total, "offset": offset, "order": order_by}))
}

fn channels(ask: &Ask) -> R {
    let mut n: BTreeMap<String, usize> = BTreeMap::new();
    for p in &all(ask)?.posts {
        *n.entry(p["channel"].as_str().unwrap_or("main").to_string()).or_default() += 1;
    }
    Ok(n.into_iter().map(|(k, v)| json!({"channel": k, "posts": v})).collect())
}

fn file(ask: &Ask, txid: &str) -> R {
    for l in ask.all {
        if let (Some(p), Some(b)) = (m::post(&l.db, l.c(), txid), m::file(&l.db, l.c(), txid)) {
            return Ok(json!({"name": p["file"]["name"], "type": p["file"]["type"], "hex": hex::encode(b)}));
        }
    }
    Err("this post has no file".into())
}

// ------------------------------------------------------------------ Folgen im Feed (Regungen 11 und 12)

fn follow_target(address: &str) -> Option<String> {
    key(address).map(|k| k + &"00".repeat(12))
}

/// Wem `a` folgt (`out`) oder wer `a` folgt: zwischen zwei Konten gilt das juengste
fn follow_list(all: &All, a: &str, out: bool) -> Vec<String> {
    let Some(target) = follow_target(a) else { return vec![] };
    let version = decode_base58check(a).map_or(0, |x| x.0);
    let mut last: BTreeMap<String, bool> = BTreeMap::new();
    for x in &all.acts {
        let on = match Act::from_u8(x["kind"].as_u64().unwrap_or(0) as u8) {
            Some(Act::Follow) => true,
            Some(Act::Unfollow) => false,
            _ => continue,
        };
        let (from, to) = (x["from"].as_str().unwrap_or(""), x["target"].as_str().unwrap_or(""));
        if out && from == a {
            let h = hex::decode(to).unwrap_or_default();
            if h.len() == 32 && h[20..].iter().all(|b| *b == 0) {
                last.insert(base58check(version, &h[..20]), on);
            }
        } else if !out && to == target {
            last.insert(from.to_string(), on);
        }
    }
    last.into_iter().filter(|(w, on)| *on && w != a).map(|x| x.0).collect()
}

/// @name oder Adresse (tARC, tPEP) -> Adresse auf ARCADE
fn address_of(ask: &Ask, who: &str) -> Result<String, String> {
    let (who, to) = (who.trim(), ask.l.chain.params);
    if let Some(t) = who.strip_prefix('@') {
        if let Some(h) = ask.holder(t) {
            return Ok(h.0);
        }
        // ein Name, den es nur auf tPEP gibt
        return ask.all.iter().find_map(|l| moved(&Ask { l, all: ask.all }.holder(t)?.0, l.chain.params, to)).ok_or_else(|| format!("nobody holds @{}", norm(t)));
    }
    ask.all.iter().find_map(|l| moved(who, l.chain.params, to)).ok_or_else(|| "give an @name or an address".into())
}

fn follows(ask: &Ask, a: &Value) -> R {
    let ask = arc(ask)?;
    let who = address_of(&ask, a["who"].as_str().unwrap_or(""))?;
    let all = all(&ask)?;
    let row = |a: &String| json!({"address": a, "tag": ask.tag_of(a)});
    let (ers, ing) = (follow_list(&all, &who, false), follow_list(&all, &who, true));
    Ok(json!({"address": who, "tag": ask.tag_of(&who), "followers": ers.len(), "following": ing.len(),
        "followers_list": ers.iter().map(row).collect::<Vec<_>>(), "following_list": ing.iter().map(row).collect::<Vec<_>>()}))
}

// ------------------------------------------------------------------ Profile und Folgen auf ARCADE (A://)

fn scan(l: &Led, t: &str, pre: &[u8]) -> Vec<(Vec<u8>, Value)> {
    l.db.store(0).read(|r| r.scan_prefix(t, pre)).unwrap_or_default().into_iter().filter_map(|(k, v)| Some((k, serde_json::from_slice(&v).ok()?))).collect()
}

/// Das Profil aus der Schluessel-Ankuendigung (v1 msgsvc.rs profile_of): zuerst ARCADE, dann tPEP; mit der Kette
fn stated(ask: &Ask, a: &str) -> Option<(&'static str, Value)> {
    let to = ask.l.chain.params;
    let at = |l: &Led| Some((l.chain.params.name, index::profile(&l.db, l.c(), &moved(a, to, l.chain.params)?).ok()??));
    at(ask.l).or_else(|| ask.all.iter().filter(|l| l.c() != ask.l.c()).find_map(|l| at(l)))
}

fn follower_keys(ask: &Ask, a: &str, tag: Option<&str>) -> Vec<(String, u64)> {
    let l = ask.l;
    let mut out: BTreeMap<String, u64> = BTreeMap::new();
    for t in tag.map(String::from).into_iter().chain(key(a).map(|k| format!("#{k}"))) {
        let pre = KeyBuf::new().u16(l.c()).bytes(t.as_bytes()).u8(0).done();
        for (k, v) in scan(l, led::A_FOLLOWER, &pre) {
            out.entry(String::from_utf8_lossy(&k[pre.len()..]).into()).or_insert(v["h"].as_u64().unwrap_or(0));
        }
    }
    out.into_iter().collect()
}

fn following_keys(l: &Led, a: &str) -> Vec<(String, u64)> {
    let pre = KeyBuf::new().u16(l.c()).bytes(a.as_bytes()).u8(0).done();
    scan(l, led::A_FOLLOW, &pre).into_iter().map(|(k, v)| (String::from_utf8_lossy(&k[pre.len()..]).into(), v["h"].as_u64().unwrap_or(0))).collect()
}

/// Die Karte einer Person (v1 arcledger.rs card, a_profile_as)
fn card(ask: &Ask, a: &str) -> Value {
    let (l, tag) = (ask.l, ask.tag_of(a));
    let p = l.db.store(0).read(|r| r.get(led::A_PROFILE, &KeyBuf::new().u16(l.c()).bytes(a.as_bytes()).done())).ok().flatten()
        .and_then(|v| serde_json::from_slice::<Value>(&v).ok());
    let mut v = json!({"address": a, "tag": tag, "key": key(a), "followers": follower_keys(ask, a, tag.as_deref()).len(), "following": following_keys(l, a).len()});
    match p {
        Some(p) => {
            v["profile"] = p["v"].clone();
            v["height"] = p["h"].clone();
            v["versions"] = p["n"].clone();
        }
        // noch keins auf A://: der Name, den die Person mit ihrem Messenger-Schluessel veroeffentlicht hat
        None => if let Some((chain, old)) = stated(ask, a) {
            let pick: serde_json::Map<String, Value> = [("name", "n"), ("bio", "b"), ("url", "u")].into_iter()
                .filter_map(|(from, to)| Some((to.to_string(), json!(old[from].as_str().filter(|x| !x.is_empty())?)))).collect();
            v["profile"] = Value::Object(pick);
            v["from"] = json!(chain);
        },
    }
    v
}

fn profile(ask: &Ask, a: &Value) -> R {
    let ask = arc(ask)?;
    let who = address_of(&ask, a["who"].as_str().unwrap_or(""))?;
    let mut v = card(&ask, &who);
    if let Some(me) = a["me"].as_str().filter(|m| *m != who) {
        v["you_follow"] = json!(i_follow(&ask, me, &v));
    }
    Ok(v)
}

/// Womit `me` dieser Karte folgt: ihr @name oder "#<Schluessel>"
fn i_follow(ask: &Ask, me: &str, card: &Value) -> Option<String> {
    let k = card["key"].as_str().map(|k| format!("#{k}"));
    following_keys(ask.l, me).into_iter().map(|x| x.0).find(|t| card["tag"] == t.as_str() || Some(t) == k.as_ref())
}

fn a_follows(ask: &Ask, a: &Value) -> R {
    let ask = arc(ask)?;
    let who = address_of(&ask, a["who"].as_str().unwrap_or(""))?;
    let with = |mut c: Value, k: &str, v: Value| { c[k] = v; c };
    let ing: Vec<Value> = following_keys(ask.l, &who).into_iter().map(|(t, h)| {
        let at = match t.strip_prefix('#') {
            Some(k) => hex::decode(k).ok().map(|h| base58check(ask.l.chain.params.p2pkh_version, &h)),
            None => index::tag_row(&ask.l.db, ask.l.c(), &t).ok().flatten().map(|r| r.address),
        };
        let c = at.map_or_else(|| json!({"tag": t, "address": null}), |x| card(&ask, &x));
        with(with(c, "since", json!(h)), "follow_key", json!(t))
    }).collect();
    let tag = ask.tag_of(&who);
    let ers: Vec<Value> = follower_keys(&ask, &who, tag.as_deref()).into_iter().map(|(x, h)| {
        let c = card(&ask, &x);
        let back = i_follow(&ask, &who, &c).is_some();
        with(with(c, "since", json!(h)), "you_follow", json!(back))
    }).collect();
    Ok(json!({"following": ing, "followers": ers}))
}

/// Alle, deren Name oder @name `q` enthaelt (v1 a_search), eine Karte je Person
fn search(ask: &Ask, q: &str) -> R {
    let ask = arc(ask)?;
    let to = ask.l.chain.params;
    let q = norm(q);
    if q.chars().count() < 2 {
        return Err("at least two characters".into());
    }
    let mut hits: BTreeMap<String, ()> = BTreeMap::new();
    let mut add = |text: &str, at: Option<String>| if text.to_lowercase().contains(&q) { hits.extend(at.map(|a| (a, ()))) };
    for l in ask.all {
        let (c, p) = (l.c().to_be_bytes(), l.chain.params);
        for (t, r) in index::read_tags(&l.db, l.c()).map_err(e)? {
            add(&t, moved(&r.address, p, to));
        }
        for (_, v) in scan(l, "msg.v1.profile", &c) {
            add(v["name"].as_str().unwrap_or(""), v["address"].as_str().filter(|_| v["stated"] == true).and_then(|a| moved(a, p, to)));
        }
        for (k, v) in scan(l, led::A_PROFILE, &c) {
            add(v["v"]["n"].as_str().unwrap_or(""), moved(&String::from_utf8_lossy(&k[2..]), p, to));
        }
    }
    let mut out: Vec<Value> = hits.keys().map(|a| card(&ask, a)).filter(|c| !c["profile"].is_null() || !c["tag"].is_null()).collect();
    out.sort_by_key(|c| (c["tag"] != q.as_str(), std::cmp::Reverse(c["followers"].as_u64()), c["tag"].as_str().unwrap_or("~").to_string()));
    out.truncate(30);
    Ok(json!({"results": out}))
}

/// Das Adressbuch eines Kontos, wie es auf ARCADE steht (v1 contact_rows): versiegelt, nur sein Schluessel oeffnet es
fn contact_rows(ask: &Ask, address: &str) -> R {
    let l = arc(ask)?.l;
    if address.is_empty() {
        return Err("address required".into());
    }
    let pre = KeyBuf::new().u16(l.c()).bytes(address.as_bytes()).u8(0).done();
    let rows: Vec<Value> = scan(l, led::A_CONTACT, &pre).into_iter().map(|(k, v)| json!({"id": hex::encode(&k[pre.len()..]), "c": v["c"], "h": v["h"]})).collect();
    Ok(json!({"rows": rows}))
}

/// Die Zeiten von Bloecken der gefragten Kette, in der Reihenfolge der Frage
fn block_times(ask: &Ask, a: &Value) -> R {
    let hs: Vec<u32> = a["heights"].as_array().into_iter().flatten().take(1_000).filter_map(|h| h.as_u64()?.try_into().ok()).collect();
    Ok(json!({"times": ask.l.times(&hs)}))
}

/// Ein Name aus /explorer/<name>
pub fn read(ask: &Ask, name: &str, a: &Value) -> Option<R> {
    let s = |k: &str| a[k].as_str().unwrap_or("");
    Some(match name {
        "feed" => feed(ask, a),
        "feed_channels" => channels(ask),
        "feed_file" => file(ask, s("txid")),
        "feed_follows" => follows(ask, a),
        "feed_author" => all(ask).and_then(|x| x.author(s("txid")).map(|w| json!({"address": w})).ok_or_else(|| "that post isn't in a block yet; try it once it is".into())),
        "a_profile" => profile(ask, a),
        "a_follows" => a_follows(ask, a),
        "a_search" => search(ask, s("q")),
        "a_contact_rows" => contact_rows(ask, s("address")),
        "block_times" => block_times(ask, a),
        _ => return None,
    })
}

// ------------------------------------------------------------------ Schreiben

fn arcm(p: Vec<u8>) -> Vec<u8> {
    [&[0, 0, 0, 200][..], &p].concat()
}

/// Ein Text fuer die Karte
fn short(t: &str) -> String {
    let one: String = t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    if one.chars().count() > 160 { format!("“{}…”", one.chars().take(160).collect::<String>()) } else { format!("“{one}”") }
}

/// {text, channel, file: {name, type, hex}}
fn post_of(a: &Value) -> Result<Post, String> {
    let (text, ch) = (a["text"].as_str().unwrap_or(""), a["channel"].as_str().unwrap_or("").trim().to_lowercase());
    let file = match &a["file"] {
        Value::Null => None,
        f => Some(File { name: f["name"].as_str().unwrap_or("file").into(), mime: f["type"].as_str().unwrap_or("application/octet-stream").into(),
            bytes: f["hex"].as_str().and_then(|h| hex::decode(h).ok()).filter(|b| !b.is_empty()).ok_or("the file is empty or unreadable")? }),
    };
    if text.trim().is_empty() && file.is_none() {
        return Err("write something".into());
    }
    if ch.len() > 24 {
        return Err("a channel name is at most 24 characters".into());
    }
    let p = Post { channel: if ch.is_empty() { "main".into() } else { ch }, nick: String::new(), text: text.into(), file };
    let n = p.encode().len();
    if n > arcade_msg::envelope::MAX_PAYLOAD {
        return Err(format!("too big for one transaction: {n} bytes with its text, at most {}", arcade_msg::envelope::MAX_PAYLOAD));
    }
    Ok(p)
}

fn target(a: &Value) -> Result<Target, String> {
    let (c, t) = (a["chain"].as_str().unwrap_or(""), a["txid"].as_str().unwrap_or(""));
    Target::new(c, t).ok_or_else(|| "a target is a chain key and a txid (64 hex)".into())
}

/// Was `who` (seine Adresse) oeffentlich schreiben will; immer auf ARCADE. None: keine Bitte von hier
pub fn plan(ask: &Ask, op: &str, who: &str, a: &Value) -> Option<R> {
    matches!(op, "post" | "act" | "follow" | "a_react" | "a_reply" | "a_tip" | "a_follow" | "a_profile" | "a_contact" | "a_contact_del").then(|| write(ask, op, who, a))
}

fn write(asked: &Ask, op: &str, who: &str, a: &Value) -> R {
    let ask = arc(asked)?;
    let (l, p) = (ask.l, ask.l.chain.params);
    let me = moved(who, asked.l.chain.params, p).filter(|m| decode_base58check(m).is_some_and(|x| x.0 == p.p2pkh_version)).ok_or("not an address of this chain")?;
    let done = |what: String, payload: Vec<u8>, outs: Value, to: Value| Ok(json!({"what": what, "net": l.chain.net, "payload": hex::encode(payload), "outs": outs, "to": to}));
    let named = |x: &str| ask.tag_of(x).map_or_else(|| x.to_string(), |t| format!("@{t}"));
    let coins = |n: u64| format!("{} {}", arcade_ledger::amount::token_plain(true, n), unit(p));
    let amount = || a["amount"].as_u64().filter(|n| *n > 0).ok_or("a tip needs an amount");
    match op {
        "post" => {
            let tag = index::tag_of(&l.db, l.c(), &me).map_err(e)?.ok_or("claim an @name first: public posts show it")?;
            let x = post_of(a)?;
            let with = x.file.as_ref().map(|f| format!(" with the file {} ({} bytes)", f.name, f.bytes.len())).unwrap_or_default();
            done(format!("post publicly as @{tag} in #{}{with}: {}", x.channel, short(&x.text)), arcm(x.encode()), json!([]), Value::Null)
        }
        "act" => {
            let kind = a["kind"].as_str().unwrap_or("");
            let act = match kind {
                "like" => Act::Like,
                "unlike" => Act::Unlike,
                "dislike" => Act::Dislike,
                "undislike" => Act::Undislike,
                "reply" => Act::Reply,
                "share" => Act::Share,
                "edit" => Act::Edit,
                "delete" => Act::Delete,
                "tip" => Act::Tip,
                _ => return Err("kind: like, unlike, dislike, undislike, reply, share, edit, delete or tip".into()),
            };
            let (to, text) = (a["target"].as_str().unwrap_or(""), a["text"].as_str().unwrap_or("").trim());
            if hex::decode(to).map(|b| b.len()) != Ok(32) {
                return Err("target is a post's txid".into());
            }
            if text.len() > MOST_TARGETS_TEXT {
                return Err(format!("the text is {} bytes, at most {MOST_TARGETS_TEXT}", text.len()));
            }
            if text.is_empty() && matches!(act, Act::Reply | Act::Edit) {
                return Err("write something".into());
            }
            let all = all(&ask)?;
            let author = all.author(to);
            let by = author.map_or_else(|| format!("{}…", &to[..12]), |x| format!("the post of {}", named(x)));
            let payload = arcm(FeedAct { act, target: to.to_lowercase(), text: text.into() }.encode());
            let (mut outs, mut paid) = (json!([]), Value::Null);
            let what = match act {
                Act::Tip => {
                    let (n, x) = (amount()?, author.ok_or("that post isn't in a block yet; tip it once it is")?);
                    if x == me {
                        return Err("a tip goes to someone else".into());
                    }
                    outs = json!([{"address": x, "value": n}]);
                    paid = json!(x);
                    format!("tip {} to {} for a post", coins(n), named(x))
                }
                Act::Edit | Act::Delete if author.is_some_and(|x| x != me) => return Err("that is not your post".into()),
                Act::Edit => format!("change your post to {}", short(text)),
                Act::Delete => "delete your post (the feed no longer shows it; the chain keeps it)".into(),
                Act::Reply => format!("answer {by}: {}", short(text)),
                _ => format!("{kind} {by}"),
            };
            done(what, payload, outs, paid)
        }
        "follow" => {
            let x = address_of(&ask, a["who"].as_str().unwrap_or(""))?;
            if x == me {
                return Err("that is your own account".into());
            }
            let on = a["on"] != false;
            let act = if on { Act::Follow } else { Act::Unfollow };
            let t = follow_target(&x).ok_or("bad address")?;
            done(format!("{} {}", if on { "follow" } else { "stop following" }, named(&x)), arcm(FeedAct { act, target: t, text: String::new() }.encode()), json!([]), Value::Null)
        }
        "a_follow" => {
            let on = a["on"] != false;
            let t = norm(a["tag"].as_str().unwrap_or(""));
            let hash = t.trim_start_matches('#');
            let t = if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) { format!("#{hash}") } else { t };
            let x = match t.strip_prefix('#') {
                Some(k) => base58check(p.p2pkh_version, &hex::decode(k).map_err(e)?),
                None => index::tag_row(&l.db, l.c(), &t).map_err(e)?.ok_or_else(|| format!("@{t} isn't claimed on the ARCADE chain"))?.address,
            };
            if x == me {
                return Err("that is your own account".into());
            }
            if following_keys(l, &me).iter().any(|f| f.0 == t) == on {
                return Err(format!("you {} {}", if on { "already follow" } else { "don't follow" }, named(&x)));
            }
            let op = if on { aproto::OP_FOLLOW } else { aproto::OP_UNFOLLOW };
            done(format!("{} {}", if on { "follow" } else { "stop following" }, named(&x)), aproto::payload(op, t.as_bytes()), json!([]), Value::Null)
        }
        // ein Eintrag im Adressbuch: hier kommt er schon versiegelt an, was darin steht, weiss nur der Browser
        "a_contact" | "a_contact_del" => {
            let get = |k: &str| hex::decode(a[k].as_str().unwrap_or("")).unwrap_or_default();
            let mut body = get("id");
            if body.len() != 8 {
                return Err("id is 16 hex".into());
            }
            if op == "a_contact_del" {
                return done("remove an entry of your address book".into(), aproto::payload(aproto::OP_CONTACT_DEL, &body), json!([]), Value::Null);
            }
            let sealed = get("sealed");
            if sealed.is_empty() || body.len() + sealed.len() > aproto::MAX_CONTACT {
                return Err(format!("a sealed entry has 1 to {} bytes", aproto::MAX_CONTACT - 8));
            }
            body.extend(sealed);
            done("save an entry of your address book".into(), aproto::payload(aproto::OP_CONTACT, &body), json!([]), Value::Null)
        }
        "a_profile" => {
            let v: serde_json::Map<String, Value> = [("name", "n"), ("bio", "b"), ("url", "u"), ("picture", "p")].into_iter()
                .filter_map(|(from, to)| Some((to.to_string(), json!(a[from].as_str().map(str::trim).filter(|x| !x.is_empty())?)))).collect();
            let v = Value::Object(v);
            if let Some(why) = aproto::profile_problem(&v) {
                return Err(why.into());
            }
            let body = v.to_string();
            if body.len() > aproto::MAX_PROFILE {
                return Err(format!("the profile is {} bytes, at most {}", body.len(), aproto::MAX_PROFILE));
            }
            done("publish your profile".into(), aproto::payload(aproto::OP_PROFILE, body.as_bytes()), json!([]), Value::Null)
        }
        _ => {
            if !aproto::social_known(l.c(), l.db.height().map_err(e)?.unwrap_or(0) as u64 + 1) {
                return Err("reactions are not known on ARCADE yet".into());
            }
            let t = target(a)?;
            let on = format!("{}… on {}", &t.txid_hex()[..12], t.chain);
            match op {
                "a_react" => {
                    let kind = a["kind"].as_str().unwrap_or("");
                    let k = match kind {
                        "like" => aproto::LIKE,
                        "unlike" => aproto::UNLIKE,
                        "dislike" => aproto::DISLIKE,
                        "undislike" => aproto::UNDISLIKE,
                        _ => return Err("kind: like, unlike, dislike or undislike".into()),
                    };
                    done(format!("{kind} {on}"), aproto::payload(aproto::OP_REACT, &aproto::react_body(&t, k)), json!([]), Value::Null)
                }
                "a_reply" => {
                    let text = a["text"].as_str().unwrap_or("").trim();
                    if text.is_empty() || text.len() > aproto::MAX_REPLY {
                        return Err(format!("a reply is 1 to {} bytes", aproto::MAX_REPLY));
                    }
                    done(format!("answer {on}: {}", short(text)), aproto::payload(aproto::OP_REPLY, &aproto::text_body(&t, text)), json!([]), Value::Null)
                }
                _ => {
                    let (n, memo) = (amount()?, a["memo"].as_str().unwrap_or("").trim());
                    if memo.len() > aproto::MAX_TIP_MEMO {
                        return Err(format!("a tip's memo is at most {} bytes", aproto::MAX_TIP_MEMO));
                    }
                    let to = a["to"].as_str().filter(|x| !x.is_empty()).ok_or("no author found for that transaction: say who the tip is for (to: an ARCADE address)")?;
                    let x = decode_base58check(to).filter(|(v, h)| *v == p.p2pkh_version && h.len() == 20).map(|_| to).ok_or("to is not an ARCADE address")?;
                    if x == me {
                        return Err("a tip goes to someone else".into());
                    }
                    let note = if memo.is_empty() { String::new() } else { format!(": {}", short(memo)) };
                    done(format!("tip {} to {} for {on}{note}", coins(n), named(x)), aproto::payload(aproto::OP_TIP, &aproto::text_body(&t, memo)), json!([{"address": x, "value": n}]), json!(x))
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn act(txid: &str, from: &str, kind: Act, target: &str, t: u64) -> Value {
        json!({"txid": txid, "from": from, "kind": kind as u8, "target": target, "text": format!("t{t}"), "outs": [], "t": t, "h": t, "p": 0})
    }

    #[test]
    fn counts_follow_the_rules_of_v1() {
        let mut tip = act("7", "bob", Act::Tip, "P", 7);
        tip["outs"] = json!([["ann", 300], ["zed", 900]]);
        let mut own = act("8", "ann", Act::Tip, "P", 8);
        own["outs"] = json!([["ann", 300]]);
        let a = All::new(vec![], vec![
            // absichtlich durcheinander: gezaehlt wird in Kettenreihenfolge
            act("3", "bob", Act::Unlike, "P", 3), act("1", "bob", Act::Like, "P", 1), act("2", "cat", Act::Like, "P", 2),
            act("4", "cat", Act::Edit, "P", 4), act("5", "ann", Act::Edit, "P", 5), act("6", "cat", Act::Delete, "P", 6), tip, own,
            act("s1", "bob", Act::Share, "P", 9), act("s2", "cat", Act::Share, "P", 9), act("d", "cat", Act::Delete, "s2", 10), act("x", "dan", Act::Dislike, "P", 11),
        ]);
        let s = sum(&a, "P", "ann", "bob");
        assert_eq!(s, Sum { hidden: false, text: Some("t5".into()), likes: 1, dislikes: 1, shares: 1, tips: 300, tip_count: 1, mine: Some("none") });
        assert!((score(&s) - (1.0 + 2.0 + (1.0f64 + 300.0 / 1e8).log10())).abs() < 1e-9);
        let a = All::new(vec![], vec![act("6", "ann", Act::Delete, "P", 6)]);
        assert!(sum(&a, "P", "ann", "").hidden && !sum(&a, "P", "bob", "").hidden);
    }

    #[test]
    fn the_newest_follow_between_two_accounts_counts() {
        let v = 23;
        let adr = |n: u8| base58check(v, &[n; 20]);
        let (x, y, z) = (adr(1), adr(2), adr(3));
        let t = |a: &str| follow_target(a).unwrap();
        assert_eq!(t(&x).len(), 64);
        let a = All::new(vec![], vec![act("1", &x, Act::Follow, &t(&y), 1), act("2", &x, Act::Follow, &t(&z), 2), act("3", &x, Act::Unfollow, &t(&y), 3),
            act("4", &z, Act::Follow, &t(&y), 4), act("5", &y, Act::Like, &t(&y), 5), act("6", &x, Act::Follow, &t(&x), 6)]);
        assert_eq!(follow_list(&a, &x, true), vec![z.clone()]);
        assert_eq!(follow_list(&a, &y, false), vec![z]);
    }

    #[test]
    fn a_post_is_one_record_v1_reads() {
        let p = post_of(&json!({"text": "hi", "channel": " TxTok ", "file": {"name": "a.png", "type": "image/png", "hex": "0102"}})).unwrap();
        assert_eq!(Post::parse(&p.encode()), Some(p));
        assert!(post_of(&json!({"text": "  "})).is_err() && post_of(&json!({"text": "x", "channel": "c".repeat(25)})).is_err());
        assert!(post_of(&json!({"text": "x".repeat(8000)})).unwrap_err().contains("at most"));
    }
}
