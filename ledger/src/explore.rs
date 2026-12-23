//! Die Ledger-Seiten des Explorers (arcade-v1 arcaded explorer.rs ledger*, tag; asocial.rs, arecord.rs a_*): Tokens,
//! Inschriften, @namen, Reaktionen, Antworten und App-Eintraege einer Kette. Der Admin traegt nach, was er selbst hat:
//! Guthaben hinter einem Namen und die Vorschau einer Inschrift ("content"). Er haelt die Inhalte geprueft als Dateien;
//! hier kaeme jedes Stueck einzeln vom Knoten (100 Vorschauen: ueber eine Minute).

use std::collections::HashMap;

use arcade_ledger::{address, amount, aproto, engine as led, index};
use arcade_store::KeyBuf;
use serde_json::{json, Value};

use crate::market::{prop, unit};
use crate::names::{moved, norm, Ask};
use crate::page::with;
use crate::sync::Led;

type R = Result<Value, String>;

fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

fn count(l: &Led, t: &str) -> usize {
    l.db.store(0).read(|r| r.scan_prefix(t, &l.c().to_be_bytes())).map(|v| v.len()).unwrap_or(0)
}

/// `n` Inschriften unter der Nummer `before`, neueste zuerst
fn latest(l: &Led, before: u64, n: u64) -> Vec<Value> {
    let all = l.inscriptions();
    all.iter().filter(|i| i["number"].as_u64().is_some_and(|x| x < before)).take(n as usize)
        .cloned().collect()
}

/// Eine Zeile eines Tokens mit lesbarer Menge und dem Namen seines Herausgebers
fn token_row(ask: &Ask, v: Value) -> Value {
    let shown = amount::token_plain(led::divisible(&v), v["total"].as_u64().unwrap_or(0));
    let tag = v["issuer"].as_str().and_then(|i| ask.tag_of(i));
    with(v, json!({"total_shown": shown, "issuer_tag": tag}))
}

/// Tokens, neueste zuerst. Aus der Token-Tabelle selbst: der Startbestand von ARCADEtest (Block 0) hat keine Zeilen in
/// PROPERTY_BY_BLOCK, v1 zeigt seine Tokens darum nicht in der Liste
fn tokens(ask: &Ask, off: usize, n: usize) -> Vec<Value> {
    let l = ask.l;
    let rows = l.db.store(0).read(|r| r.scan_prefix(led::PROPERTY, &l.c().to_be_bytes())).unwrap_or_default();
    let mut all: Vec<Value> = rows.iter().filter_map(|(_, v)| serde_json::from_slice(v).ok()).collect();
    all.sort_by_key(|v| std::cmp::Reverse((v["creation_block"].as_u64(), v["id"].as_u64())));
    all.into_iter().skip(off).take(n).map(|v| token_row(ask, v)).collect()
}

fn token(ask: &Ask, pid: u32) -> R {
    let l = ask.l;
    let v = prop(l, pid).ok_or_else(|| format!("no arcade token {pid}"))?;
    let d = led::divisible(&v);
    let hs = led::holders(&l.db, l.c(), pid).map_err(e)?;
    let time = v["creation_block"].as_u64().and_then(|h| l.time_at(h as u32));
    let top: Vec<Value> = hs.iter().take(25).map(|(b, a)| json!({"address": a, "tag": ask.tag_of(a), "balance": amount::token_plain(d, *b)})).collect();
    Ok(with(token_row(ask, v), json!({"holders": hs.len(), "creation_time": time, "top": top})))
}

fn inscription(ask: &Ask, id: &str) -> R {
    let l = ask.l;
    let v = l.inscription(id).ok_or_else(|| format!("no arcade inscription {id}"))?;
    let tag = |k: &str| v[k].as_str().and_then(|a| ask.tag_of(a));
    let more = json!({"owner_tag": tag("owner"), "creator_tag": tag("creator"),
        "time": v["block_height"].as_u64().and_then(|h| l.time_at(h as u32))});
    Ok(with(v, more))
}

fn summary(ask: &Ask) -> R {
    let l = ask.l;
    let all = l.inscriptions().len();
    Ok(json!({"tokens": count(l, led::PROPERTY), "inscriptions": all, "collections": count(l, led::COLLECTION), "tags": count(l, index::TAG),
        "orders": count(l, led::BOOK), "trades": count(l, led::TAKE), "indexed_to": l.db.height().map_err(e)?,
        "latest": latest(l, u64::MAX, 12), "token_rows": tokens(ask, 0, 8)}))
}

/// Was eine Adresse im Ledger hat: Tokens und bis zu 60 Inschriften
fn holds(ask: &Ask, a: &str) -> R {
    let l = ask.l;
    let toks: Vec<Value> = led::holdings(&l.db, l.c(), a).into_iter().map(|(pid, units)| {
        let p = prop(l, pid).unwrap_or(Value::Null);
        let d = led::divisible(&p);
        json!({"propertyid": pid, "name": p["name"], "units": units, "divisible": d, "balance": amount::token_plain(d, units)})
    }).collect();
    let all = l.inscriptions();
    let owned: Vec<&Value> = all.iter().filter(|i| i["owner"] == a).collect();
    let newest: Vec<Value> = owned.iter().take(60).map(|i| json!({"txid": i["txid"], "number": i["number"], "content_type": i["content_type"]})).collect();
    Ok(json!({"tag": ask.tag_of(a), "ledger_tokens": toks, "ledger_inscription_count": owned.len(), "ledger_inscriptions": newest}))
}

/// Tokens, deren Name `q` enthaelt
fn find(l: &Led, q: &str) -> R {
    let w = q.trim().to_lowercase();
    let rows = arcade_ledger::market::properties(&l.db, l.c());
    Ok(rows.into_iter().filter(|(_, p)| p["name"].as_str().is_some_and(|n| n.to_lowercase().contains(&w))).take(60)
        .map(|(id, p)| json!({"kind": "ltoken", "id": id.to_string(), "label": p["name"], "what": "arcade token"})).collect())
}

// ------------------------------------------------------------------ Namen

/// Die Adressen, die `owner` (eine ARCADE-Adresse) auf der Kette `coin` als seine bewiesen hat (A:// op 7)
fn proven(arc: &Led, owner: &str, coin: &str) -> Vec<String> {
    let pre = KeyBuf::new().u16(arc.c()).bytes(owner.as_bytes()).u8(0).bytes(coin.as_bytes()).u8(0).done();
    arc.db.store(0).read(|r| r.scan_prefix(led::A_WALLET, &pre)).unwrap_or_default().into_iter().map(|(k, _)| String::from_utf8_lossy(&k[pre.len()..]).into_owned()).collect()
}

/// `@alice`, oder `@alice.peptest` / `@alice.arctest`: der Name dieser Kette
fn tag_page(ask: &Ask, want: &str) -> R {
    let l = ask.l;
    let t = norm(want);
    let named = t.rsplit_once('.').and_then(|(t, k)| Some((t.to_string(), ask.all.iter().find(|x| x.chain.params.key == k || x.chain.net == k)?.as_ref())));
    let (t, found) = match named {
        Some((t, on)) => {
            let r = index::tag_row(&on.db, on.c(), &t).map_err(e)?;
            (t, r.map(|r| (r.address, r.block_height, on)))
        }
        None => {
            let h = ask.holder(&t).map(|(a, h, on)| (moved(&a, l.chain.params, on.chain.params).unwrap_or(a), h, on));
            (t, h)
        }
    };
    // `home`: seine Adresse auf der Kette, auf der der Name steht
    let (home, claimed, on) = found.ok_or_else(|| format!("@{t} is not claimed on {}", l.chain.params.name))?;
    let (p, key) = (l.chain.params, on.chain.params.key);
    let here = moved(&home, on.chain.params, p).unwrap_or_else(|| home.clone());
    let prof = index::profile(&on.db, on.c(), &home).map_err(e)?;
    let proofs = match ask.all.iter().find(|x| x.chain.net == "arctest") {
        Some(arc) if arc.c() != l.c() => moved(&home, on.chain.params, arc.chain.params).map(|o| proven(arc, &o, p.key)).unwrap_or_default(),
        _ => vec![],
    };
    let why = if on.c() == l.c() {
        "the @tag's address"
    } else if proofs.contains(&here) {
        "the @tag's proven address on this chain, where payments to the @tag go"
    } else {
        "the @tag's key on this chain"
    };
    let mut list: Vec<(String, &str)> = vec![(here, why)];
    let linked = prof.iter().flat_map(|v| v["linked"].as_array().into_iter().flatten()).filter(|x| x["chain"] == p.net).filter_map(|x| {
        // als blosser Schluessel-Hash abgelegt: in der Form dieser Kette
        let a = x["address"].as_str()?;
        match a.strip_prefix("h160:") {
            Some(h) => Some(address::base58check(p.p2pkh_version, &<[u8; 20]>::try_from(hex::decode(h).ok()?).ok()?)),
            None => Some(a.to_string()).filter(|a| !a.is_empty()),
        }
    });
    for (a, why) in proofs.into_iter().map(|a| (a, "a proven address")).chain(linked.map(|a| (a, "listed in their profile"))) {
        if !list.iter().any(|(b, _)| *b == a) {
            list.push((a, why));
        }
    }
    Ok(json!({"tag": t, "chain": key, "full": format!("{t}.{key}"), "label": format!("@{t} · {}", unit(on.chain.params)), "home_address": home, "claimed_at": claimed,
        "addresses": list.iter().map(|(a, w)| json!({"address": a, "why": w, "balance": Value::Null})).collect::<Vec<_>>(),
        "profile": prof.map(|v| json!({"name": v["name"], "bio": v["bio"], "url": v["url"]})), "unit": unit(p)}))
}

// ------------------------------------------------------------------ A:// (nur auf ARCADE gefuellt)

fn target(chain: &Value, txid: &Value) -> Result<aproto::Target, String> {
    let (c, t) = (chain.as_str().unwrap_or(""), txid.as_str().unwrap_or(""));
    aproto::Target::new(c, t).ok_or_else(|| format!("a target is a chain key (1 to 12 lowercase letters and digits) and a txid (64 hex): got {c:?} {t:?}"))
}

const MAX_TARGETS: usize = 100;

fn reactions(l: &Led, a: &Value) -> R {
    let targets = a["targets"].as_array().ok_or("targets: [{chain, txid}, ...]")?;
    if targets.is_empty() || targets.len() > MAX_TARGETS {
        return Err(format!("targets: 1 to {MAX_TARGETS}"));
    }
    let me = a["me"].as_str().filter(|m| !m.is_empty());
    let get = |t: &str, k: &[u8]| -> Value { l.db.store(0).read(|r| r.get(t, k)).ok().flatten().and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or(Value::Null) };
    let scan = |t: &str, k: &[u8]| l.db.store(0).read(|r| r.scan_prefix(t, k)).unwrap_or_default();
    let mut out = Vec::new();
    for t in targets {
        let t = target(&t["chain"], &t["txid"])?;
        let key = KeyBuf::new().u16(l.c()).bytes(&t.key()).done();
        let n = get(led::A_COUNT, &key);
        let pre = [&key[..], &[0]].concat();
        let (mut to, mut total, mut tips) = (Vec::new(), 0u64, 0u64);
        for (k, v) in scan(led::A_TIP, &pre) {
            let Ok(v) = serde_json::from_slice::<Value>(&v) else { continue };
            let s = v["s"].as_u64().unwrap_or(0);
            total += s;
            to.push(json!({"address": String::from_utf8_lossy(&k[pre.len()..]), "sats": s, "count": v["n"]}));
        }
        // ein Trinkgeld an zwei Empfaenger zaehlt einmal: die Zeilen der Geber sagen, wie viele es waren
        for (_, v) in scan(led::A_TIPPER, &pre) {
            tips += serde_json::from_slice::<Value>(&v).ok().and_then(|v| v["n"].as_u64()).unwrap_or(0);
        }
        let mine = me.map(|m| {
            let k = [&pre[..], m.as_bytes()].concat();
            let react = get(led::A_REACT, &k)["k"].as_u64().map(|k| if k == aproto::LIKE as u64 { "like" } else { "dislike" });
            json!({"react": react, "tipped": get(led::A_TIPPER, &k)["s"].as_u64().unwrap_or(0)})
        });
        let c = |k: &str| n[k].as_u64().unwrap_or(0);
        out.push(json!({"chain": t.chain, "txid": t.txid_hex(), "likes": c("l"), "dislikes": c("d"), "replies": c("r"), "tips": {"total": total, "count": tips, "to": to}, "mine": mine}));
    }
    Ok(json!({"targets": out}))
}

/// Hoehe (4 Bytes) und Platz im Block (4 Bytes) hinter `at`
fn place(k: &[u8], at: usize) -> Option<(u32, u32)> {
    let n = |i: usize| Some(u32::from_be_bytes(k.get(i..i + 4)?.try_into().ok()?));
    Some((n(at)?, n(at + 4)?))
}

fn replies(ask: &Ask, a: &Value) -> R {
    let l = ask.l;
    let t = target(&a["target"]["chain"], &a["target"]["txid"])?;
    let pre = KeyBuf::new().u16(l.c()).bytes(&t.key()).u8(0).done();
    let rows = l.db.store(0).read(|r| r.scan_prefix(led::A_REPLY, &pre)).unwrap_or_default();
    let (total, offset) = (rows.len(), a["offset"].as_u64().unwrap_or(0) as usize);
    let list: Vec<Value> = rows.into_iter().skip(offset).take(a["limit"].as_u64().unwrap_or(50).clamp(1, 200) as usize).filter_map(|(k, v)| {
        let v: Value = serde_json::from_slice(&v).ok()?;
        let by = v["a"].as_str().unwrap_or("");
        Some(json!({"txid": v["txid"], "author": {"address": by, "tag": ask.tag_of(by)}, "text": v["t"], "height": place(&k, pre.len()).map_or(0, |p| p.0)}))
    }).collect();
    Ok(json!({"chain": t.chain, "txid": t.txid_hex(), "replies": list, "total": total, "offset": offset}))
}

/// Eintraege einer App, aelteste zuerst; `next`: 16 hex, die Stelle der letzten Zeile
fn records(ask: &Ask, a: &Value) -> R {
    let l = ask.l;
    let (app, kind) = (a["app"].as_str().unwrap_or("").trim(), a["kind"].as_str().unwrap_or("").trim());
    if !aproto::app_name_ok(app) || !aproto::app_name_ok(kind) {
        return Err(format!("app and kind are 1 to {} bytes of a-z, 0-9, _ and - (got {app:?} {kind:?})", aproto::MAX_APP_NAME));
    }
    let author = a["author"].as_str().map(str::trim).filter(|a| !a.is_empty());
    if author.is_some_and(|a| !a.bytes().all(|b| b.is_ascii_alphanumeric())) {
        return Err("author: an ARCADE address".into());
    }
    let limit = a["limit"].as_u64().unwrap_or(100).clamp(1, 500) as usize;
    let key = KeyBuf::new().u16(l.c()).bytes(&aproto::app_key(app, kind));
    let (table, pre) = match author {
        Some(by) => (led::A_APP_BY, key.bytes(by.as_bytes()).u8(0).done()),
        None => (led::A_APP, key.done()),
    };
    // hinter der letzten Zeile, sonst ab `since` (kuerzer als jeder Schluessel: Zeilen auf dieser Hoehe zaehlen mit)
    let after = match a["next"].as_str().filter(|s| !s.is_empty()) {
        Some(n) => {
            let n = hex::decode(n).ok().filter(|b| b.len() == 8).ok_or("next: the next from the page before (16 hex)")?;
            [&pre[..], &n].concat()
        }
        None => [&pre[..], &(a["since"].as_u64().unwrap_or(0).min(u32::MAX as u64) as u32).to_be_bytes()].concat(),
    };
    let mut rows = l.db.store(0).read(|r| r.scan_after(table, &pre, Some(&after), limit + 1)).map_err(e)?;
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = rows.last().filter(|_| more).map(|(k, _)| hex::encode(&k[pre.len()..]));
    let mut tags: HashMap<String, Option<String>> = HashMap::new();
    let list: Vec<Value> = rows.iter().filter_map(|(k, v)| {
        let ((h, pos), v) = (place(k, pre.len())?, serde_json::from_slice::<Value>(v).ok()?);
        let by = v["a"].as_str().unwrap_or("").to_string();
        let tag = tags.entry(by.clone()).or_insert_with(|| ask.tag_of(&by)).clone();
        Some(json!({"height": h, "pos": pos, "txid": v["txid"], "author": {"address": by, "tag": tag}, "data_hex": v["d"]}))
    }).collect();
    Ok(json!({"app": app, "kind": kind, "records": list, "next": next, "indexed": l.db.height().map_err(e)?}))
}

// ------------------------------------------------------------------

/// Ein Name aus /explorer/<name> mit seinen Angaben
pub fn read(ask: &Ask, name: &str, a: &Value) -> R {
    let l = ask.l;
    let s = |k: &str| a[k].as_str().map(String::from).or_else(|| a[k].as_u64().map(|n| n.to_string()));
    let n = |d: u64, most: u64| a["n"].as_u64().or(a["limit"].as_u64()).unwrap_or(d).clamp(1, most);
    match name {
        "ledger" => summary(ask),
        "ledger_tokens" => {
            let off = a["offset"].as_u64().unwrap_or(0) as usize;
            Ok(json!({"total": count(l, led::PROPERTY), "offset": off, "items": tokens(ask, off, n(50, 200) as usize)}))
        }
        "ledger_token" => token(ask, s("id").and_then(|v| v.parse().ok()).ok_or("give a token id")?),
        "ledger_inscriptions" => {
            let total = l.inscriptions().len() as u64;
            Ok(json!({"total": total, "items": latest(l, a["before"].as_u64().unwrap_or(total).min(total), n(24, 100))}))
        }
        "ledger_inscription" => inscription(ask, &s("id").ok_or("give an inscription txid or number")?),
        "tag" => tag_page(ask, &s("tag").ok_or("give an @tag")?),
        "address" => holds(ask, &s("address").ok_or("give an address")?),
        "search" => find(l, &s("q").ok_or("type something to search for")?),
        "a_reactions" => reactions(l, a),
        "a_replies" => replies(ask, a),
        "a_records" => records(ask, a),
        // Arcade Git (git.rs)
        "git_repos" => crate::git::list(l, s("owner").as_deref()),
        "git_repo" => crate::git::one(l, &s("name").ok_or("name required (@owner/name)")?),
        "git_items" => crate::git::items(l, &s("repo").ok_or("repo required (@owner/name)")?, s("number").and_then(|n| n.parse().ok())),
        // Feed, Profile, Folgen (feed.rs)
        _ => crate::feed::read(ask, name, a).unwrap_or_else(|| Err(format!("the ledger has no read called {name}"))),
    }
}
