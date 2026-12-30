//! Lesen auf 127.0.0.1 (nur dieses Geraet: Admin und Monitor)
//!
//!   /status                              Stand beider Ketten und der Ordinals von tPEP ("test-ord", auch bei /rows), dazu
//!                                        "arctest-coins": was auf den Coins von tARC liegt, und
//!                                        "arctest-swaps": das Orderbuch der Swaps. "tip" ist null, solange der Knoten
//!                                        nach einem Start schweigt; "whole": was hier steht, war schon einmal alles
//!   /digest?net=&at=                     Pruefsummen: d (Bloecke ab der ersten Hoehe bis `at`), s (Gesamtstand), n (@namen);
//!                                        ohne `at` der Pruefpunkt, den arcade-v1 im Mesh nennt (engine::checkpoint)
//!   /records?net=&h=                     was ein Block im Ledger geaendert hat (die Zeilen hinter seiner Pruefsumme)
//!   /r/<...>?net=...                     was eine Seite fragt (page.rs), Status und Antwort wie in arcade-v1
//!   /site/<kette>/<adresse>, /lib/...    eine Webseite auf einem Namen (sites.rs): Text, Verweis oder welche Datei
//!   /ordinal/<txid>i0                    eine Ordinals-Inschrift von tPEP: {type, hex}
//!   POST /held?net= ["txid:vout", ..]    liegt auf diesen Coins etwas? {height, held: [ja/nein, ..]} (hoechstens HELD_MOST):
//!                                        tPEP eine Ordinals-Inschrift, tARC ein Stueck der Kette (arcnames)
//!   POST /swaps {by, takes}             das Orderbuch der Atomic Swaps auf der ARCADE-Chain (swaps.rs read), dazu "height"
//!   /explorer/<name>?net=&args=<json>    die Ledger-Seiten des Explorers (explore.rs)
//!   /write/<art>?net=&who=&args=<json>    was eine Bitte auf die Kette schreiben wuerde (write.rs); gesendet wird hier nichts
//!   /holder?net=&tag= | &address=        wer einen @namen auf genau dieser Kette haelt: {tag, address, height} oder null
//!   /waiting?net=                       private Nachrichten im Mempool, die noch in keinem Block stehen (live.rs)
//!   /rows?net=&table=&prefix=&after=&limit=   Zeilen einer Tabelle: [Schluessel (hex, ohne Kettennummer), Wert]

use std::io::Read;
use std::sync::Arc;

use arcade_chain::{Hash256, OutPoint};
use arcade_ledger::{arcnames, engine, index, ord};
use serde_json::{json, Value};

use crate::names::Ask;
use crate::q::{decode, Q};
use crate::sync::Led;

const MAX_ROWS: usize = 5_000;

pub fn serve(addr: &str, leds: Vec<Arc<Led>>, ords: Vec<Arc<Led>>, coins: Arc<Led>, swaps: Arc<Led>) -> Result<(), String> {
    let s = Arc::new(tiny_http::Server::http(addr).map_err(|e| format!("http {addr}: {e}"))?);
    let all = Arc::new((leds, ords, coins, swaps));
    let hands: Vec<_> = (0..4).map(|_| {
        let (s, all) = (s.clone(), all.clone());
        std::thread::spawn(move || {
            for mut rq in s.incoming_requests() {
                let (code, v) = if *rq.method() == tiny_http::Method::Post && rq.url().starts_with("/held?") {
                    let mut b = Vec::new();
                    let _ = Read::take(rq.as_reader(), HELD_BODY).read_to_end(&mut b);
                    held(all.1.iter().chain([&all.2]), rq.url(), &b).map_or_else(|e| (400, json!({"error": e})), |v| (200, v))
                } else if *rq.method() == tiny_http::Method::Post && rq.url().split('?').next() == Some("/swaps") {
                    let mut b = Vec::new();
                    let _ = Read::take(rq.as_reader(), SWAPS_BODY).read_to_end(&mut b);
                    swaps_of(&all.3, &b).map_or_else(|e| (400, json!({"error": e})), |v| (200, v))
                } else if *rq.method() != tiny_http::Method::Get {
                    (405, json!({"error": "GET only"}))
                } else {
                    answer(&all.0, &all.1, [&all.2, &all.3], rq.url()).unwrap_or_else(|e| (400, json!({"error": e})))
                };
                let h = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json"[..]).unwrap();
                let _ = rq.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code).with_header(h));
            }
        })
    }).collect();
    for h in hands {
        let _ = h.join();
    }
    Err("http: the server stopped".into())
}

/// Coins je Frage nach /held, und wie gross sie sein darf
const HELD_MOST: usize = 500;
const HELD_BODY: u64 = 64 * 1024;

/// Wie gross eine Frage nach /swaps sein darf
const SWAPS_BODY: u64 = 1024 * 1024;

/// Ein halber Stand ist kein leeres Orderbuch: solange er noch liest, ein Fehler
fn swaps_of(l: &Led, body: &[u8]) -> Result<Value, String> {
    l.ready()?;
    let mut v = crate::swaps::read(&l.db, l.chain.params.chain_no, &serde_json::from_slice(body).map_err(|_| "a JSON question")?)?;
    v["height"] = json!(l.db.height().map_err(|e| e.to_string())?);
    Ok(v)
}

/// Je Coin: liegt etwas darauf? (ein Coin kann tausende tragen: eine Zeile genuegt)
fn held<'a>(mut runs: impl Iterator<Item = &'a Arc<Led>>, url: &str, body: &[u8]) -> Result<Value, String> {
    let net = Q::of(url.split_once('?').map_or("", |x| x.1)).get("net").unwrap_or("").to_string();
    let l = runs.find(|l| l.chain.net == net).ok_or("the coins of that chain are not read here")?;
    let ops = coins_of(body)?;
    let c = l.chain.params.chain_no;
    let e = |x: arcade_store::StoreError| x.to_string();
    let held: Vec<bool> = if l.chain.net == "arctest" {
        ops.iter().map(|op| !arcnames::on_coin(&l.db, c, &op.txid.to_hex(), op.vout).is_empty()).collect()
    } else {
        l.db.store(c).read(|r| ops.iter().map(|op| Ok(!ord::coin_rows(r, c, op, Some(1))?.is_empty())).collect()).map_err(e)?
    };
    Ok(json!({"height": l.db.height().map_err(e)?, "held": held}))
}

fn coins_of(body: &[u8]) -> Result<Vec<OutPoint>, String> {
    let ops: Vec<String> = serde_json::from_slice(body).map_err(|_| "a list of \"txid:vout\"")?;
    if ops.len() > HELD_MOST {
        return Err(format!("at most {HELD_MOST} coins"));
    }
    ops.iter().map(|o| {
        let (t, n) = o.split_once(':')?;
        Some(OutPoint { txid: Hash256::from_hex(t).ok()?, vout: n.parse().ok()? })
    }).collect::<Option<Vec<_>>>().ok_or_else(|| "txid:vout".to_string())
}

/// Ein Wert, wie ihn die Regeln ablegen: Guthaben sind vier Zahlen (frei, im Verkauf, in Annahme, im Tausch), sonst
/// JSON oder Text; alles andere als {"hex": ...}
fn value(table: &str, v: &[u8]) -> Value {
    if table == engine::BALANCE && v.len() == 32 {
        return v.chunks(8).map(|b| u64::from_be_bytes(b.try_into().unwrap())).collect();
    }
    if let Ok(j) = serde_json::from_slice(v) {
        return j;
    }
    match std::str::from_utf8(v) {
        Ok(t) if !t.chars().any(|c| c.is_control() && c != '\n') => t.into(),
        _ => json!({"hex": hex::encode(v)}),
    }
}

fn answer(leds: &[Arc<Led>], ords: &[Arc<Led>], more: [&Arc<Led>; 2], url: &str) -> Result<(u16, Value), String> {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let (page, explorer, write) = (path.strip_prefix("/r/"), path.strip_prefix("/explorer/"), path.strip_prefix("/write/"));
    // Webseiten auf Namen: ueber alle Ketten, nicht nur die der Frage
    let web = crate::sites::Web { leds, ords };
    if let Some(v) = web.serve(path) {
        return Ok((200, v));
    }
    if let Some(id) = path.strip_prefix("/ordinal/") {
        return Ok(web.ordinal(id).map_or((404, json!({"error": "no such inscription"})), |v| (200, v)));
    }
    if page.is_none() && explorer.is_none() && write.is_none() {
        return table(leds, ords, more, url).map(|v| (200, v));
    }
    let q = Q::of(query);
    let l = leds.iter().find(|l| Some(l.chain.net) == q.get("net")).ok_or("no ledger of that chain here")?;
    let ask = Ask { l, all: leds };
    if let Some(p) = page {
        // ein "+" im Pfad ist ein Plus
        let seg: Vec<String> = p.split('/').map(|s| decode(&s.replace('+', "%2B"))).collect();
        let seg: Vec<&str> = seg.iter().map(String::as_str).collect();
        return Ok(web.read(&seg, &q).or_else(|| crate::page::route(&ask, &seg, &q)).unwrap_or_else(|| (404, json!({"error": "not a read of the ledger"}))));
    }
    let args = match q.get("args") {
        Some(a) => serde_json::from_str(a).map_err(|_| "args must be JSON")?,
        None => json!({}),
    };
    if let Some(op) = write {
        return crate::write::plan(&ask, op, q.get("who").unwrap_or(""), &args).map(|v| (200, v));
    }
    crate::explore::read(&ask, explorer.unwrap_or(""), &args).map(|v| (200, v))
}

fn table(leds: &[Arc<Led>], ords: &[Arc<Led>], more: [&Arc<Led>; 2], url: &str) -> Result<Value, String> {
    let (path, q) = url.split_once('?').unwrap_or((url, ""));
    // Werte sind Zahlen, hex und Tabellennamen: nichts davon ist im Pfad kodiert
    let arg = |k: &str| q.split('&').filter_map(|p| p.split_once('=')).find(|(n, _)| *n == k).map(|(_, v)| v);
    let num = |k: &str| arg(k).map(|v| v.parse::<u32>().map_err(|_| format!("{k}: a number"))).transpose();
    let hex = |k: &str| arg(k).map(|v| hex::decode(v).map_err(|_| format!("{k}: hex"))).transpose();
    if path == "/status" {
        return Ok(Value::Object(leds.iter().chain(ords).chain(more).map(|l| (l.chain.dir.to_string(), l.status())).collect()));
    }
    let net = arg("net").ok_or("net is missing")?;
    let l = leds.iter().chain(ords).chain(more).find(|l| l.chain.dir == net).ok_or("no ledger of that chain here")?;
    let c = l.chain.params.chain_no;
    let e = |x: arcade_store::StoreError| x.to_string();
    match path {
        "/digest" => {
            let height = l.db.height().map_err(e)?.ok_or("nothing read yet")?;
            let floor = engine::gates(l.chain.params).activation;
            let at = num("at")?.or_else(|| engine::checkpoint(height, floor)).ok_or("no checkpoint yet")?;
            if at > height || at < floor {
                return Err(format!("at: {floor} to {height}"));
            }
            let block = l.db.hash_at(c, at).map_err(e)?.map(|b| b.to_hex());
            Ok(json!({
                "net": net, "floor": floor, "at": at, "block": block, "height": height,
                "d": engine::range_digest(&l.db, c, floor, at).map_err(e)?,
                "s": engine::consensus_hash(&l.db, c).map_err(e)?,
                "n": index::names_digest(&l.db, c).map_err(e)?,
            }))
        }
        "/holder" => {
            let tag = match (arg("tag"), arg("address")) {
                (Some(t), _) => Some(crate::names::norm(&decode(t))),
                (_, Some(a)) => index::tag_of(&l.db, c, a).map_err(e)?,
                _ => return Err("tag or address is missing".into()),
            };
            let row = tag.as_ref().map(|t| index::tag_row(&l.db, c, t)).transpose().map_err(e)?.flatten();
            Ok(row.map_or(Value::Null, |r| json!({"tag": tag, "address": r.address, "height": r.block_height})))
        }
        "/records" => {
            let h = num("h")?.ok_or("h is missing")?;
            Ok(json!({"h": h, "digest": engine::block_digest(&l.db, c, h).map_err(e)?, "records": engine::block_records(&l.db, c, h).map_err(e)?}))
        }
        "/waiting" => Ok(json!({"items": l.waiting_messages()})),
        "/rows" => {
            let table = arg("table").ok_or("table is missing")?;
            let key = |k: Vec<u8>| [&c.to_be_bytes()[..], &k].concat();
            let prefix = key(hex("prefix")?.unwrap_or_default());
            let after = hex("after")?.map(key);
            let limit = num("limit")?.map_or(100, |n| n as usize).clamp(1, MAX_ROWS);
            let rows = l.db.store(c).read(|r| r.scan_after(table, &prefix, after.as_deref(), limit)).map_err(e)?;
            Ok(json!({"rows": rows.into_iter().map(|(k, v)| {
                json!([hex::encode(&k[2..]), value(table, &v)])
            }).collect::<Vec<_>>()}))
        }
        _ => Err("no such page".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_told_as_what_they_are() {
        let b: Vec<u8> = [5u64, 0, 7, u64::MAX].iter().flat_map(|n| n.to_be_bytes()).collect();
        assert_eq!(value(engine::BALANCE, &b), json!([5, 0, 7, u64::MAX]));
        assert_eq!(value(index::TAG, br#"{"a":"x"}"#), json!({"a": "x"}));
        assert_eq!(value(index::TAG_BY_ADDRESS, b"alice"), json!("alice"));
        assert_eq!(value(engine::ROWS, b"a|b\nc|d\n"), json!("a|b\nc|d\n"));
        assert_eq!(value(engine::META, &[0, 0, 0, 9]), json!({"hex": "00000009"}));
        assert_eq!(value(engine::TAG_DUE, b""), json!(""));
    }

    #[test]
    fn a_list_of_coins_is_read_whole_or_refused() {
        let id = "ab".repeat(32);
        let two = coins_of(format!("[\"{id}:0\", \"{id}:7\"]").as_bytes()).unwrap();
        assert_eq!((two[0].txid.to_hex(), two[1].vout), (id.clone(), 7));
        for bad in ["", "{}", "[1]", "[\"ab:0\"]", &format!("[\"{id}\"]"), &format!("[\"{id}:x\"]")] {
            assert!(coins_of(bad.as_bytes()).is_err(), "{bad}");
        }
        let many = |n: usize| serde_json::to_vec(&vec![format!("{id}:4294967295"); n]).unwrap();
        assert!(coins_of(&many(HELD_MOST)).is_ok() && many(HELD_MOST).len() < HELD_BODY as usize, "a full question fits");
        assert!(coins_of(&many(HELD_MOST + 1)).is_err());
    }
}
