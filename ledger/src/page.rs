//! Was eine Seite ueber ihre Kette fragt (GET /r/...), aus dem Ledger beantwortet: Inschriften, Sammlungen, Tokens,
//! Guthaben, @namen, Profile, Spielstaende (arcade-v1 arcaded walletsvc.rs route, dieselben Antworten).
//!
//! Das eingeschriebene JSON einer Inschrift steht als "rawjson" dabei, "json" ist nur ein Platzhalter: der Admin setzt es
//! Wort fuer Wort ein (r.rs text) und sagt auch, ob er den Inhalt hat ("held").

use std::collections::BTreeMap;

use arcade_chain::Hash256;
use arcade_ledger::engine as led;
use arcade_ledger::{amount, cards, collections, index, messages};
use arcade_store::KeyBuf;
use serde_json::{json, Map, Value};

use crate::market::prop;
use crate::names::{norm, Ask};
use crate::q::Q;
use crate::sync::Led;

/// Steht fuer das eingeschriebene JSON, wenn "rawjson" welches ist
const HERE: &str = "\u{1}";

pub type Answer = (u16, Value);

fn missing(e: &str) -> Answer {
    (404, json!({"error": e}))
}

fn is_json(raw: &str) -> bool {
    serde_json::from_str::<serde::de::IgnoredAny>(raw).is_ok()
}

fn words(raw: &str) -> Value {
    if is_json(raw) { json!(HERE) } else { Value::Null }
}

// ------------------------------------------------------------------ Inschriften

/// Eine Inschrift, wie eine Seite sie sieht; nie die Bytes
fn describe(ask: &Ask, v: &Value) -> Value {
    let l = ask.l;
    let raw = v["json"].as_str().unwrap_or("");
    let key = KeyBuf::new().u16(l.c()).bytes(v["txid"].as_str().unwrap_or("").as_bytes()).done();
    let joined: Value = l.db.store(0).read(|r| r.get(led::COLLECTION, &key)).ok().flatten().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or(Value::Null);
    let tag = |k: &str| v[k].as_str().and_then(|a| ask.tag_of(a));
    json!({"id": v["txid"], "number": v["number"], "creator": v["creator"], "owner": v["owner"], "creatortag": tag("creator"), "ownertag": tag("owner"),
        "block": v["block_height"], "contenttype": v["content_type"], "length": v["content_len"], "sha256": v["sha256"],
        "transactions": v["chunks"], "held": v["chunks"].as_u64().unwrap_or(0) > 0,
        "json": words(raw), "rawjson": raw, "collection": joined["collection"], "edition": joined["edition"]})
}

/// Filter owner= und creator=
fn wanted<'q>(q: &'q Q, owner: Option<&'q str>) -> impl Fn(&Value) -> bool + 'q {
    let (owner, creator) = (owner.or(q.given("owner")), q.given("creator"));
    move |v| owner.is_none_or(|o| v["owner"] == o) && creator.is_none_or(|c| v["creator"] == c)
}

fn part<'v, T: 'v>(it: impl Iterator<Item = &'v T> + 'v, q: &Q) -> impl Iterator<Item = &'v T> + 'v {
    it.skip(q.num("offset", 0) as usize).take(q.num("limit", 100).clamp(1, 500) as usize)
}

fn list(ask: &Ask, q: &Q, owner: Option<&str>) -> Value {
    let (ours, after) = (wanted(q, owner), q.num("after", 0));
    let all = ask.l.inscriptions();
    part(all.iter().filter(|v| ours(v) && (after == 0 || v["number"].as_u64().unwrap_or(0) > after)), q).map(|v| describe(ask, v)).collect()
}

// ------------------------------------------------------------------ Sammlungen

/// Die Stuecke einer Sammlung: (Nummer darin, Inschrift), nach dieser Nummer, die ohne am Ende
type Pieces = Vec<(Option<i64>, Value)>;

fn gather(l: &Led, wanted: impl Fn(&str, &str) -> bool) -> BTreeMap<(String, String), Pieces> {
    let mut out: BTreeMap<(String, String), Pieces> = BTreeMap::new();
    for i in l.collection_items().iter() {
        let (Some(creator), Some(name), Some(txid)) = (i["creator"].as_str(), i["collection"].as_str(), i["txid"].as_str()) else { continue };
        if wanted(creator, name) {
            if let Some(v) = l.inscription(txid) {
                out.entry((creator.into(), name.into())).or_default().push((i["edition"].as_i64(), v));
            }
        }
    }
    for p in out.values_mut() {
        p.sort_by_key(|(e, v)| (e.is_none(), e.unwrap_or(0), v["number"].as_u64().unwrap_or(0)));
    }
    out
}

fn about(creator: &str, name: &str, rows: &Pieces) -> Value {
    let numbers = || rows.iter().filter_map(|(_, v)| v["number"].as_u64());
    let editions = || rows.iter().filter_map(|(e, _)| *e);
    let cover = rows.first().map(|(_, v)| v);
    let supply = cover.map(|v| collections::declared_supply(v["json"].as_str().unwrap_or(""))).filter(|n| *n > 0);
    json!({"creator": creator, "name": name, "count": rows.len(), "firstnumber": numbers().min(), "lastnumber": numbers().max(),
        "firstedition": editions().min(), "lastedition": editions().max(),
        "cover": cover.map(|v| v["txid"].clone()), "covertype": cover.map(|v| v["content_type"].clone()), "supply": supply})
}

/// Alle Sammlungen, neueste zuerst (nach ihrer ersten Inschrift)
fn collection_list(l: &Led, creator: Option<&str>) -> Vec<Value> {
    let mut out: Vec<Value> = gather(l, |c, _| creator.is_none_or(|w| w == c)).iter().map(|((c, n), rows)| about(c, n, rows)).collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["firstnumber"].as_u64()));
    out
}

/// Wie oft jeder Wert der Merkmale (`attributes`: [{trait_type, value}]) vorkommt
fn traits(rows: &Pieces) -> Value {
    let text = |v: &Value| -> String {
        let s = match v {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            o => o.to_string(),
        };
        s.chars().take(100).collect()
    };
    let mut counts: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    for (_, v) in rows {
        let Ok(j) = serde_json::from_str::<Value>(v["json"].as_str().unwrap_or("")) else { continue };
        for t in j["attributes"].as_array().into_iter().flatten().filter(|t| t.is_object()) {
            let kind = text(&t["trait_type"]);
            if !kind.is_empty() {
                *counts.entry(kind).or_default().entry(text(&t["value"])).or_default() += 1;
            }
        }
    }
    json!(counts)
}

fn collection(ask: &Ask, creator: &str, name: &str, q: &Q) -> Answer {
    let found = gather(ask.l, |c, n| c == creator && n == name);
    let Some(rows) = found.values().next() else { return missing("no such collection") };
    let mut out = about(creator, name, rows);
    if q.num("traits", 0) != 0 {
        out["traits"] = traits(rows);
    }
    out["items"] = part(rows.iter(), q).map(|(_, v)| describe(ask, v)).collect();
    (200, out)
}

// ------------------------------------------------------------------ Tokens

fn balances(l: &Led, a: &str, pending: bool) -> Value {
    let row = |pid: u32, units: u64| {
        let p = prop(l, pid)?;
        let d = led::divisible(&p);
        Some(json!({"propertyid": pid, "name": p["name"], "balance": amount::token_grouped(d, units), "units": units, "divisible": d}))
    };
    let mut rows: Vec<Value> = led::holdings(&l.db, l.c(), a).into_iter().filter_map(|(pid, u)| row(pid, u)).collect();
    // pending=1: was je Token kommt und geht, auch fuer einen, der erst kommt; `units` bleibt, was die Bloecke sagen
    if pending {
        let (inc, out) = moves(l, a);
        for (key, side) in [("arriving", &inc), ("leaving", &out)] {
            for m in side.iter().filter(|m| m["kind"] == "token") {
                let pid = m["property_id"].as_u64().unwrap_or(0) as u32;
                let i = rows.iter().position(|r| r["propertyid"] == pid).or_else(|| {
                    rows.push(row(pid, 0)?);
                    Some(rows.len() - 1)
                });
                if let Some(i) = i {
                    rows[i][key] = json!(rows[i][key].as_u64().unwrap_or(0) + m["units"].as_u64().unwrap_or(0));
                }
            }
        }
    }
    json!(rows)
}

fn token(l: &Led, pid: u32) -> Option<Value> {
    let p = prop(l, pid)?;
    let data = p["data"].as_str().unwrap_or("");
    let details = serde_json::from_str::<Value>(data).ok().filter(|d| d.is_object()).unwrap_or(Value::Null);
    let d = led::divisible(&p);
    Some(json!({"propertyid": pid, "name": p["name"], "category": p["category"], "subcategory": p["subcategory"], "url": p["url"],
        "data": data, "details": details, "issuer": p["issuer"], "divisible": d, "managed": p["managed"] == 1,
        "supply": if d { json!(amount::token_grouped(true, p["total"].as_u64().unwrap_or(0))) } else { p["total"].clone() }}))
}

/// "INSC", Version 1, Art 2: eine Inschrift geht an den genannten Empfaenger
fn insc_transfer(payload: &[u8]) -> Option<String> {
    (payload.len() >= 38 && payload.starts_with(b"INSC\x01\x02")).then(|| hex::encode(&payload[6..38]))
}

/// Was im Mempool zu einer Adresse kommt und von ihr geht: Tokens und Inschriften
pub fn moves(l: &Led, address: &str) -> (Vec<Value>, Vec<Value>) {
    use arcade_ledger::payload::{decode, Msg};
    let (mut inc, mut out) = (Vec::new(), Vec::new());
    for (txid, atx) in l.waiting() {
        let (m, to, leaves) = if let Some(i) = insc_transfer(&atx.payload) {
            (json!({"kind": "inscription", "txid": i, "move_txid": txid.to_hex(), "from": atx.sender, "to": atx.reference}), atx.reference.clone(), true)
        } else {
            let (prop, units, to, leaves) = match decode(&atx.payload).map(|d| d.msg) {
                Ok(Msg::SimpleSend { prop, amount }) => (prop, amount, atx.reference.clone(), true),
                // eine Ausgabe neuer Token geht niemandem ab
                Ok(Msg::Grant { prop, amount }) => (prop, amount, atx.reference.clone().or_else(|| Some(atx.sender.clone())), false),
                _ => continue,
            };
            (json!({"kind": "token", "property_id": prop, "units": units, "txid": txid.to_hex(), "from": atx.sender, "to": to}), to, leaves)
        };
        if to.as_deref() == Some(address) {
            inc.push(m.clone());
        }
        if leaves && atx.sender == address {
            out.push(m);
        }
    }
    (inc, out)
}

/// Was der Ledger zu einer Transaktion vermerkt hat; 404 mit state "pending", "none" oder "unknown"
fn ledger_tx(l: &Led, txid: &str) -> Answer {
    let txid = txid.to_lowercase();
    let no = |state: &str, e: &str| (404, json!({"error": e, "state": state}));
    let Ok(id) = Hash256::from_hex(&txid) else { return no("unknown", "a txid is 64 hex characters") };
    let height = match l.place(&id) {
        Ok(Some(h)) => h,
        Ok(None) if l.is_waiting(&id) => return no("pending", "in the mempool: not in a block yet"),
        Ok(None) => return no("unknown", "this node has never heard of that transaction"),
        // der Knoten antwortet nicht: das ist kein "nie gehoert"
        Err(e) => return (503, json!({"error": e, "state": "unknown"})),
    };
    if l.db.height().ok().flatten().is_none_or(|h| h < height) {
        return no("pending", "the arcade ledger has not reached its block yet");
    }
    let head = format!("arcade_tx|{txid}|");
    let recs = led::block_records(&l.db, l.c(), height).unwrap_or_default();
    let Some(line) = recs.iter().find(|r| r.starts_with(&head)) else { return no("none", "no arcade ledger record for that transaction") };
    let f: Vec<&str> = line.trim_end_matches('\n').split('|').collect();
    if f.len() < 10 {
        return (500, json!({"error": "a ledger record this arcade cannot read", "state": "unknown"}));
    }
    let n = |s: &str| s.parse::<u64>().ok();
    (200, json!({"txid": txid, "block": height, "position": n(f[2]), "class": f[3], "type": n(f[4]), "version": n(f[5]),
        "sender": f[6], "reference": if f[7].is_empty() { Value::Null } else { json!(f[7]) }, "payload_hex": f[8], "valid": f[9] == "1"}))
}

// ------------------------------------------------------------------ Spielstaende (arcade.state)

/// Spiele, die Staende fuehren ({"state": {publisher, judge, show}} neben ihrer Karte): Familie -> (wer sie zuerst
/// erklaert hat, seine neueste Erklaerung, Name)
pub fn state_games(l: &Led) -> BTreeMap<String, (String, Value, String)> {
    let mut out: BTreeMap<String, (String, Value, String)> = BTreeMap::new();
    for v in l.inscriptions().iter().rev() {
        let raw = v["json"].as_str().unwrap_or("");
        if !raw.contains("\"state\"") || !v["content_type"].as_str().unwrap_or("").to_ascii_lowercase().starts_with("text/html") {
            continue;
        }
        let (Some(card), Ok(j)) = (cards::parse(raw), serde_json::from_str::<Value>(raw)) else { continue };
        let creator = v["creator"].as_str().unwrap_or("");
        if card.family.is_empty() || !j["state"].is_object() || out.get(&card.family).is_some_and(|(owner, ..)| owner != creator) {
            continue;
        }
        out.insert(card.family.clone(), (creator.to_string(), j["state"].clone(), card.name.clone()));
    }
    out
}

/// Der neueste Stand jedes Spiels auf einem Stueck; mit `family` nur dieses Spiels (oder null)
pub fn state(l: &Led, piece: &str, family: Option<&str>) -> Value {
    let games = state_games(l);
    let mut best: BTreeMap<String, (u64, Value)> = BTreeMap::new();
    for r in messages::rows(&l.db, messages::MACHINE, l.c()).unwrap_or_default() {
        let gs = &r["gamestate"];
        let fam = gs["f"].as_str().unwrap_or("");
        // nur der, den das Spiel nennt, schreibt seinen Stand
        if family.is_some_and(|f| f != fam) || games.get(fam).is_none_or(|(_, decl, _)| r["from"] != decl["publisher"]) {
            continue;
        }
        for u in gs["u"].as_array().into_iter().flatten().filter(|u| u[0] == piece) {
            let seq = u[1].as_u64().unwrap_or(0);
            if best.get(fam).is_none_or(|b| seq > b.0) {
                best.insert(fam.to_string(), (seq, u[2].clone()));
            }
        }
    }
    let mut list = best.into_iter().map(|(fam, (seq, st))| {
        let (_, decl, name) = &games[&fam];
        json!({"family": fam, "game": name, "name": name, "state": st, "seq": seq, "height": Value::Null, "show": decl["show"]})
    });
    if family.is_some() { list.next().unwrap_or(Value::Null) } else { list.collect() }
}

// ------------------------------------------------------------------ Namen

fn profile(ask: &Ask, tag: &str) -> Answer {
    let Some((address, _, on)) = ask.holder(tag) else { return missing("nobody holds that name") };
    // steht der Name auf ARCADE, dann auch sein Profil; sonst das, was dieselbe Adresse hier veroeffentlicht hat
    let there = crate::names::moved(&address, ask.l.chain.params, on.chain.params);
    let prof = there.and_then(|a| index::profile(&on.db, on.c(), &a).ok().flatten())
        .or_else(|| index::profile(&ask.l.db, ask.l.c(), &address).ok().flatten()).unwrap_or(Value::Null);
    let s = |k: &str| prof[k].as_str().unwrap_or("");
    let main = prof["linked"].as_array().and_then(|l| l.iter().find(|x| x["chain"] == "main")).and_then(|x| x["address"].as_str()).unwrap_or("");
    let picture = s("pfp");
    (200, json!({"tag": norm(tag), "address": address, "pending": false, "mainnet": main, "bio": s("bio"), "url": s("url"), "picture": picture,
        "content": if picture.is_empty() { String::new() } else { format!("/content/{picture}") }}))
}

// ------------------------------------------------------------------

/// `seg`: die Teile des Pfads hinter /r/, entschluesselt; None: nicht aus dem Ledger zu beantworten
pub fn route(ask: &Ask, seg: &[&str], q: &Q) -> Option<Answer> {
    let l = ask.l;
    let row = |id: &str| l.inscription(id);
    Some(match seg {
        ["inscription", id] => row(id).map_or_else(|| missing("no such inscription"), |v| (200, describe(ask, &v))),
        ["inscription", id, "routes"] => row(id).map_or_else(|| missing("no such inscription"), |v| {
            let routes = serde_json::from_str::<Value>(v["json"].as_str().unwrap_or("")).ok().map(|j| j["api"].clone()).filter(Value::is_object).unwrap_or(json!({}));
            (200, json!({"id": v["txid"], "routes": routes}))
        }),
        ["inscription", id, "history"] => row(id).map_or_else(|| missing("no such inscription"), |v| {
            (200, json!({"id": v["txid"], "creator": v["creator"], "owner": v["owner"], "inscribed": v["block_height"], "left_creator": Value::Null, "moves": []}))
        }),
        ["metadata", id] => row(id).map_or_else(|| missing("no such inscription"), |v| {
            let raw = v["json"].as_str().unwrap_or("");
            (200, json!({"json": words(raw), "raw": raw}))
        }),
        ["inscriptions"] => (200, list(ask, q, None)),
        ["inscriptions", "count"] => {
            let ours = wanted(q, None);
            (200, json!(l.inscriptions().iter().filter(|v| ours(v)).count()))
        }
        ["inscriptions", a] => (200, list(ask, q, Some(a))),
        ["balances", a] => (200, balances(l, a, q.given("pending").is_some_and(|v| v != "0"))),
        ["tag", name] => (200, json!({"tag": norm(name), "address": ask.holder(name).map(|h| h.0)})),
        ["address", a] => (200, json!({"address": a, "tag": ask.tag_of(a)})),
        ["profile", tag] => profile(ask, tag),
        ["token", id] => id.parse().ok().and_then(|pid| token(l, pid)).map_or_else(|| missing("no such token"), |t| (200, t)),
        ["tokens"] => (200, q.get("ids").unwrap_or("").split(',').filter_map(|x| x.trim().parse().ok()).take(100).filter_map(|pid| token(l, pid)).collect()),
        ["holders"] => match q.get("token").or(q.get("ids")).and_then(|t| t.parse().ok()) {
            Some(pid) => (200, json!({"holders": led::holders(&l.db, l.c(), pid).unwrap_or_default().into_iter().map(|x| x.1).collect::<Vec<_>>()})),
            None => missing("name a token: ?token=<id>"),
        },
        ["ledgertx", txid] => ledger_tx(l, txid),
        ["doginals", a] => (200, json!({"address": a, "unknown": 0, "items": []})),
        ["collection-item", _, _] => missing("no collection this arcade knows names it"),
        ["collections"] => (200, part(collection_list(l, q.given("creator")).iter(), q).cloned().collect()),
        ["collections", "count"] => (200, json!({"count": collection_list(l, q.given("creator")).len()})),
        ["collection", creator, name] => collection(ask, creator, name, q),
        ["prizepool", key] | ["claimpools", key] | ["claimpool", key] => crate::prize::route(l, seg[0], key).unwrap_or_else(|e| (503, json!({"error": e}))),
        ["verified", judge] => crate::prize::verified(ask, judge, q),
        ["state", piece] => (200, state(l, piece, None)),
        ["state", fam, piece] => (200, state(l, piece, Some(fam))),
        ["pending", a] => {
            let (inc, out) = moves(l, a);
            (200, json!({"address": a, "incoming": inc, "outgoing": out}))
        }
        // der Markt steht auf der Heimat-Kette des Ledgers, egal welche Kette fragt (arcade-v1: node.params)
        ["book", id] => {
            let home = ask.home();
            let address = q.given("address").map(|a| crate::names::moved(a, l.chain.params, home.chain.params).unwrap_or_else(|| a.to_string()));
            id.parse().ok().and_then(|pid| crate::market::book(home, pid, address.as_deref())).map_or_else(|| missing("no such token"), |v| (200, v))
        }
        ["market", name] => match crate::market::read(ask.home(), name, q) {
            Ok(v) => (200, json!({"ok": true, "result": v})),
            Err(e) => (400, json!({"ok": false, "error": e})),
        },
        _ => return None,
    })
}

/// Fuer explore.rs: eine Zeile als Objekt weiterschreiben
pub fn with(mut v: Value, more: Value) -> Value {
    if let (Some(o), Value::Object(m)) = (v.as_object_mut(), more) {
        o.extend::<Map<String, Value>>(m);
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn traits_are_counted_and_inscribed_json_is_only_marked() {
        let row = |j: &str| (Some(1), json!({"json": j}));
        let t = traits(&vec![row(r#"{"attributes":[{"trait_type":"Hat","value":"red"},{"trait_type":"Age","value":7},{"trait_type":"","value":1}]}"#), row(r#"{"attributes":[{"trait_type":"Hat","value":"red"}]}"#), row("no json")]);
        assert_eq!(t, json!({"Hat": {"red": 2}, "Age": {"7": 1}}));
        assert_eq!((words("{\"b\":1,\"a\":2}"), words(""), words("{kaputt")), (json!(HERE), Value::Null, Value::Null));
    }

    #[test]
    fn a_transfer_of_an_inscription_names_it() {
        let p = [b"INSC\x01\x02".as_slice(), &[0xab; 32]].concat();
        assert_eq!(insc_transfer(&p), Some("ab".repeat(32)));
        assert!(insc_transfer(&p[..37]).is_none() && insc_transfer(&[b"INSC\x01\x01".as_slice(), &[0; 32]].concat()).is_none());
    }
}
