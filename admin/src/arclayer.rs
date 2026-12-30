//! Die Arcade-Ebene der Nutzer-Seite (Plan v1-apps-ledger Schritt 6, Nutzer 2026-12-23: beim Login "Kotia | Arcade"):
//! der @name und der Messenger von arcade-v1 auf der ARCADE-Chain (tARC).
//!
//! Die Box haelt nichts fest: Nachrichten und Schluessel liest sie aus dem eigenen Ledger (arcledger) und gibt sie jedem
//! gleich, der Browser probiert selbst, welche fuer ihn sind. So erfaehrt sie nie, wer mit wem schreibt. Ver- und
//! entschluesselt wird nur im Browser (web/arcade/arcmsg.js), unterschrieben auch.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

use crate::ledger::{self, look};
use crate::{arc::NET, arcpay, App};

type Out = Result<Value, (u16, String)>;

/// Nutzlast einer privaten Nachricht: SINGLE, CHUNK und API (Seiten untereinander, arcade.node; arcade-msg envelope.rs)
const PRIVATE: [u8; 3] = [1, 2, 6];
/// Was in einen OP_RETURN passt: 1028 Bytes ohne "arcd" und den AnyData-Kopf (v1 private_room)
const ROOM: usize = 1020;
/// Mehr Stuecke schickt der Messenger nicht auf einmal: eine lange Nachricht samt eigener Kopie, oder die Einladungen einer Gruppe
const PIECES: usize = 24;
/// So viele unbestaetigte Transaktionen hintereinander nimmt der Pool der ARCADE-Chain (arcade-arc pool.rs MAX_ROW)
const ROW: usize = 25;
/// So viele Nachrichten je Antwort
const PAGE: usize = 500;
/// So viele Bloecke zurueck fragt der Browser beim naechsten Mal noch einmal (Umordnungen der Kette)
const AGAIN: u32 = 12;

/// Ein Profilbild hoechstens (der Browser verkleinert es vorher; 0,01 tARC je kB)
const PICTURE: usize = 60_000;

const CAND: &str = "msg.v1.cand";
const PROFILE: &str = "msg.v1.profile";
const TAGS: &str = "ledger.v1.tag_by_address";
/// Der letzte eigene Eintrag eines @name ({h, t}), und wann er frei wird (Schluessel: Zeitpunkt, dann der Name)
const SEEN: &str = "ledger.v1.tag_seen";
const DUE: &str = "ledger.v1.tag_due";
/// So lange gehoert ein @name nach dem letzten eigenen Eintrag: 365 Tage und 30 Tage Frist (arcledger chains.rs, Expiry)
const TAG_KEEPS: u64 = (365 + 30) * 86_400;
/// So viele Zeilen hat eine Seite des Verlaufs
const LINES: usize = 50;

fn down(e: String) -> (u16, String) {
    (503, e)
}

/// Der @name, den eine ARCADE-Adresse jetzt haelt (swaps.rs); None auch, wenn der Ledger gerade schweigt
pub(crate) fn tag_at(addr: &str) -> Option<String> {
    names(look::height(NET)?).ok()?.get(addr).cloned()
}

/// (Hoehe, Kennung der Liste, Liste)
type Keys = (u32, String, Value);

/// Alle veroeffentlichten Messenger-Schluessel: {pubkey, address, tag, name, height}. Der @name ist der, den die Adresse
/// jetzt haelt, nicht der, den ihr Eintrag behauptet; nur Eintraege, die ihre eigene Adresse nennen (v1 "stated").
fn keys() -> Result<Keys, String> {
    static K: Mutex<Option<Keys>> = Mutex::new(None);
    let h = look::height(NET).ok_or("this arcade's ledger is not answering right now, try again in a moment")?;
    if let Some(k) = K.lock().unwrap().as_ref().filter(|k| k.0 == h) {
        return Ok(k.clone());
    }
    let list = key_list(look::rows(NET, PROFILE)?.into_iter().map(|x| x.1), &*names(h)?);
    let rev = hex::encode(&crate::sha256(list.to_string().as_bytes())[..8]);
    let k = (h, rev, list);
    *K.lock().unwrap() = Some(k.clone());
    Ok(k)
}

/// Adresse -> @name, der ganze Stand nach Block `h`
fn names(h: u32) -> Result<Arc<HashMap<String, String>>, String> {
    static N: Mutex<Option<(u32, Arc<HashMap<String, String>>)>> = Mutex::new(None);
    if let Some(n) = N.lock().unwrap().as_ref().filter(|n| n.0 == h) {
        return Ok(n.1.clone());
    }
    let m: Arc<HashMap<String, String>> = Arc::new(look::rows(NET, TAGS)?.into_iter()
        .filter_map(|(k, v)| Some((String::from_utf8(hex::decode(k).ok()?).ok()?, v.as_str()?.to_string()))).collect());
    *N.lock().unwrap() = Some((h, m.clone()));
    Ok(m)
}

fn key_list(rows: impl Iterator<Item = Value>, tags: &HashMap<String, String>) -> Value {
    rows.filter(|p| p["stated"] == true)
        .filter_map(|p| Some(json!({"pubkey": p["pubkey"], "address": p["address"], "tag": tags.get(p["address"].as_str()?), "name": p["name"], "height": p["height"]})))
        .collect()
}

fn own_key(addr: &str) -> Result<Value, String> {
    let k = keys()?;
    Ok(k.2.as_array().into_iter().flatten().find(|x| x["address"] == addr).map_or(Value::Null, |x| json!({"pubkey": x["pubkey"], "height": x["height"]})))
}

/// Bis wann ein @name gehoert. Nur, wenn der Ledger genau diesen Zeitpunkt auch als Ende vorgemerkt hat: sonst weiss es hier
/// niemand, und die Seite nennt kein Datum
fn tag_until(tag: &str) -> Option<u64> {
    let key = hex::encode(tag);
    let end = look::row(NET, SEEN, &key).ok()??["t"].as_u64()? + TAG_KEEPS;
    look::row(NET, DUE, &format!("{end:016x}{key}")).ok()?.map(|_| end)
}

/// Der Verlauf dieser Adresse aus dem eigenen Knoten, das Neueste zuerst, LINES je Seite; `before`: die letzte txid der Seite davor
fn history(addr: &str, before: &str) -> Out {
    if !crate::arc::own() {
        return Err((503, "only an arcade with its own ARCADE node knows the history of an address".into()));
    }
    let all = crate::arc::one("getaddresshistory", json!([addr])).map_err(down)?;
    let mut list: Vec<&Value> = all["txs"].as_array().into_iter().flatten().rev().collect();
    if !before.is_empty() {
        let at = list.iter().position(|x| x["txid"] == before).ok_or((409, "the newest blocks have changed, please open the list again".to_string()))?;
        list.drain(..=at);
    }
    let more = list.len() > LINES;
    list.truncate(LINES);
    let ask = |m: &str, f: &dyn Fn(&&Value) -> Value| crate::arc::call(&list.iter().map(|x| (m.to_string(), f(x))).collect::<Vec<_>>()).map_err(down);
    let raws = if list.is_empty() { Vec::new() } else { ask("getrawtransaction", &|x| json!([x["txid"], true]))? };
    let ids: Vec<Value> = if list.is_empty() { Vec::new() } else { ask("getblockhash", &|x| json!([x["height"]]))? };
    let times = if ids.is_empty() { Vec::new() } else { crate::arc::call(&ids.iter().map(|h| ("getblockheader".to_string(), json!([h["r"]]))).collect::<Vec<_>>()).map_err(down)? };
    let mut items: Vec<Value> = list.iter().zip(raws).map(|(x, r)| line(addr, x, r["r"]["hex"].as_str().unwrap_or(""))).collect();
    items.iter_mut().zip(times).for_each(|(i, t)| i["time"] = t["r"]["time"].clone());
    if let Some(n) = look::height(NET).and_then(|h| names(h).ok()) {
        for w in items.iter_mut().flat_map(|i| i["with"].as_array_mut().into_iter().flatten()) {
            w["tag"] = json!(w["address"].as_str().and_then(|a| n.get(a)));
        }
    }
    Ok(json!({"items": items, "more": more, "height": all["height"]}))
}

/// Eine Zeile des Verlaufs: {txid, height, in, out, fee, mined, record, with}. "with": bei Geld hierher, von wem; bei Geld von
/// hier, an wen (und wie viel). "record": ein Eintrag (Nachricht, Beitrag, Name ...), der hoechstens den kleinsten Betrag bewegt
fn line(addr: &str, x: &Value, raw: &str) -> Value {
    let (got, gave) = (x["received"].as_u64().unwrap_or(0), x["spent"].as_u64().unwrap_or(0));
    let mut v = json!({"txid": x["txid"], "height": x["height"], "in": got, "out": gave, "fee": null, "mined": false, "record": null, "with": []});
    let p = crate::arc::params();
    let Some(t) = hex::decode(raw).ok().and_then(|r| arcade_chain::Tx::parse_with(&r, &p.format).ok()) else { return v };
    if t.is_coinbase() {
        v["mined"] = json!(true);
        return v;
    }
    let mut with: Vec<(String, u64)> = Vec::new();
    let mut add = |a: Option<String>, sats: u64| if let Some(a) = a.filter(|a| a != addr) {
        match with.iter_mut().find(|w| w.0 == a) {
            Some(w) => w.1 += sats,
            None => with.push((a, sats)),
        }
    };
    let from: Vec<Option<String>> = t.inputs.iter().map(|i| crate::explorer::input_address(p, i)).collect();
    if gave > got {
        t.outputs.iter().filter(|o| o.value > 0).for_each(|o| add(crate::explorer::address_of(p, &o.script_pubkey), o.value));
        // alles kam von hier: die Gebuehr ist, was fehlt
        if from.iter().all(|a| a.as_deref() == Some(addr)) {
            v["fee"] = json!(gave.saturating_sub(t.outputs.iter().map(|o| o.value).sum()));
        }
    } else {
        from.into_iter().for_each(|a| add(a, 0));
    }
    let moved = if gave > got { with.iter().map(|w| w.1).max().unwrap_or(0) } else { got - gave };
    if moved <= arcade_arc::params::DUST {
        v["record"] = json!(t.outputs.iter().find_map(|o| record(&o.script_pubkey)));
    }
    v["with"] = with.into_iter().map(|(a, sats)| json!({"address": a, "sats": sats, "tag": null})).collect();
    v
}

/// Was ein OP_RETURN dieser Kette traegt: "message", "name", "file" oder "entry" (alles andere von arcade-v1)
fn record(s: &[u8]) -> Option<&'static str> {
    let data = match s {
        [0x6a, 0x4c, _, d @ ..] | [0x6a, 0x4d, _, _, d @ ..] => d,
        [0x6a, 1..=0x4b, d @ ..] => d,
        _ => return None,
    };
    if data.starts_with(b"abl") {
        return Some("file");
    }
    let p = data.strip_prefix(crate::MARKER)?;
    Some(match p.strip_prefix(&[0, 0, 0, 0xc8]) {
        Some([b'a', b'r', b'c', b'm', _, k, ..]) if PRIVATE.contains(k) => "message",
        Some([b'I', b'N', b'S', b'C', ..]) => "name",
        _ => "entry",
    })
}

/// Der @name des Betreibers, wie ihn auch das Mesh nennt (main.rs write_about); None, wenn er keinen hat
fn operator(about: &std::path::Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&std::fs::read(about).ok()?).ok()?;
    v["tag"].as_str().filter(|t| !t.is_empty()).map(str::to_string)
}

pub(crate) fn me(app: &App, addr: &str) -> Out {
    let (mut conf, mut wait, mut error) = (0, 0, Value::Null);
    match crate::wallets::coins_on(app, NET, addr) {
        Ok(coins) => coins.iter().filter(|c| !crate::wallets::blocked(c)).for_each(|c| {
            let part = if c["confirmations"].as_u64() == Some(0) { &mut wait } else { &mut conf };
            *part += c["sats"].as_u64().unwrap_or(0);
        }),
        Err(e) => error = json!(e),
    }
    let tag = look::holder(NET, "address", addr).map_err(down)?.map(|h| h.0);
    let claiming = if tag.is_none() { arcpay::claim_of(addr) } else { None };
    let until = tag.as_deref().and_then(tag_until);
    Ok(json!({"address": addr, "tag": tag, "tag_until": until, "operator": operator(&app.cfg.state.join("about.json")), "claiming": claiming, "confirmed": conf, "unconfirmed": wait, "error": error,
        "unit": crate::home::arcade().unit, "msgkey": own_key(addr).map_err(down)?, "height": look::height(NET), "late": look::late(NET)}))
}

/// Ein Zeiger in die Nachrichten: Hoehe und Stelle im Block, 16 Hex-Zeichen
fn at(cursor: &str) -> Option<u32> {
    (cursor.len() == 16).then(|| hex::decode(cursor).ok())?.map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

/// Wo der Browser weiterfragt: hinter dem letzten Stueck, wenn noch mehr da ist; sonst ein paar Bloecke zurueck
fn next(last: Option<&str>, full: bool, height: u32) -> String {
    match last {
        Some(l) if full => l.to_string(),
        _ => format!("{:08x}{:08x}", height.saturating_sub(AGAIN), 0),
    }
}

fn msgs(after: &str, rev: &str) -> Out {
    if !after.is_empty() && at(after).is_none() {
        return Err((400, "after: unreadable".into()));
    }
    let k = keys().map_err(down)?;
    let rows = look::rows_after(NET, CAND, after, PAGE).map_err(down)?;
    let mut items: Vec<Value> = rows.iter().filter(|(_, v)| v["kind"].as_u64().is_some_and(|n| PRIVATE.contains(&(n as u8))))
        .map(|(c, v)| json!({"h": at(c), "txid": v["txid"], "from": v["from"], "p": v["payload"]})).collect();
    if !items.is_empty() {
        // die Blockzeit dazu: Apps lesen Gruppen nach Zeit (arcade.groups read). Startet der Knoten noch, kennt sie niemand (null)
        let hs: Vec<Value> = items.iter().map(|i| i["h"].clone()).collect();
        let t = look::explore(NET, "block_times", &json!({"heights": hs})).map_err(down)?;
        items.iter_mut().zip(t["times"].as_array().into_iter().flatten()).for_each(|(i, t)| i["t"] = t.clone());
    }
    let full = rows.len() == PAGE;
    let mut out = json!({"items": items, "next": next(rows.last().map(|r| r.0.as_str()), full, k.0), "more": full, "rev": k.1, "late": look::late(NET).is_some()});
    if rev != k.1 {
        out["keys"] = k.2;
    }
    Ok(out)
}

/// Was im Mempool wartet (Nutzer 2026-12-24): jedes Mal alles, fuer jeden gleich; der Browser probiert wie bei `msgs`
fn waiting() -> Out {
    let items: Vec<Value> = ledger::waiting(NET).map_err(down)?.iter().map(|v| json!({"txid": v["txid"], "from": v["from"], "p": v["payload"]})).collect();
    Ok(json!({"items": items}))
}

/// Eine private Nachricht als Ausgabe: nur das, was der Messenger baut, und nur, was in einen Eintrag passt
fn message_out(payload: &str) -> Result<(u64, String), (u16, String)> {
    let p = hex::decode(payload).map_err(|_| (400, "message unreadable: not hex".to_string()))?;
    if p.len() < 8 || !p.starts_with(b"arcm\x01") || !PRIVATE.contains(&p[5]) {
        return Err((400, "not a private message".into()));
    }
    if p.len() > ROOM {
        return Err((400, format!("too long for one record ({} bytes, at most {ROOM})", p.len())));
    }
    Ok((0, crate::op_return_script(&[crate::MARKER, &[0, 0, 0, 0xc8], &p].concat())))
}

/// Was alle Stuecke zusammen kosten, bevor das erste hinausgeht (v1: eine halb gesendete Nachricht ist schlimmer als keine)
fn quote(app: &App, addr: &str, payloads: &Value) -> Out {
    let list: Vec<&str> = payloads.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if list.is_empty() || list.len() > PIECES {
        return Err((400, format!("1 to {PIECES} records at once")));
    }
    let wait = arcpay::waiting_of(addr, ledger::height(NET));
    if wait + list.len() > ROW {
        return Err((409, format!("{wait} of your transactions still wait for the next block: please send this after it. Nothing was sent.")));
    }
    let mut fee = 0;
    for p in &list {
        fee += arcpay::record_fee(&[message_out(p)?]);
    }
    let coins = arcpay::spendable(app, addr).map_err(|e| (503, format!("tARC coins of {addr}: {e}")))?;
    let have: u64 = coins.iter().map(|c| c.2).sum();
    if have < fee {
        let t = crate::nice;
        return Err((400, format!("Not enough tARC on {addr}: about {} tARC needed for {} transactions, {} there. Nothing was sent.{}", t(fee), list.len(), t(have), arcpay::waits(app, addr, &coins))));
    }
    Ok(json!({"fee": fee, "transactions": list.len(), "have": have}))
}

/// @name -> Adresse auf `chain`: tARC und tPEP (ein Schluessel, eine Person). Andere Ketten: hier nicht.
fn pay_to(app: &App, chain: &str, to: &str) -> Out {
    if !crate::appchain::is_app_net(chain) {
        return Err((400, "An @name can be paid on tARC and tPEP only. For this chain, paste an address.".into()));
    }
    let name = to.trim().trim_start_matches('@').to_lowercase();
    let a = crate::appchain::holder(app, chain, &name).ok_or((404, format!("nobody holds @{name}")))?;
    Ok(json!({"address": a, "tag": name}))
}

/// Ein Profilbild auf die Kette bringen (v1 arc.blob_publish): ohne `hex` bauen, mit `hex` senden. Die Bytes kommen beide
/// Male vom Browser, die Box merkt sich nichts; gesendet wird nur, wenn das Angebot genau dieses Bild traegt.
fn picture(app: &App, addr: &str, b: &Value) -> Out {
    use arcade_arc::blob::{fee_at, Class, Encoding, Record};
    let bytes = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, b["b64"].as_str().unwrap_or("")).map_err(|_| (400, "the picture is unreadable".to_string()))?;
    let kind = picture_type(&bytes).ok_or((400, "a picture is PNG, JPEG or WebP".to_string()))?;
    if bytes.len() > PICTURE {
        return Err((400, format!("the picture is {} bytes, at most {PICTURE}", bytes.len())));
    }
    let r = Record::of(&bytes, Class::Permanent, Encoding::Plain, kind);
    let (id, script) = (hex::encode(r.id(&crate::arc::net())), hex::encode(r.script()));
    if b["hex"].is_null() {
        if crate::arc::blob_height(&id).is_some() {
            return Ok(json!({"blob": id, "there": true}));
        }
        let tip = crate::arc::node_height().map_err(down)?;
        let fee = fee_at(&crate::arc::net(), tip + 1, &[(Class::Permanent, bytes.len() as u64)]);
        let mut v = arcpay::fund_blobs(app, addr, vec![script], fee, 0)?;
        v["blob"] = json!(id);
        return Ok(v);
    }
    let offer = app.offers.lock().unwrap().get(b["offer"].as_str().unwrap_or("")).map(|o| o.1.clone()).ok_or((404, "offer unknown (build it again)".to_string()))?;
    if !offer["outputs"].as_array().into_iter().flatten().any(|o| o["script"] == script.as_str()) {
        return Err((400, "this is not the picture the transaction was built for - nothing sent".into()));
    }
    crate::arc::put_blob(&bytes).map_err(down)?;
    crate::send_offer(app, addr, b).map(|(txid, _)| json!({"txid": txid, "blob": id}))
}

fn picture_type(b: &[u8]) -> Option<&'static str> {
    match b {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xff, 0xd8, 0xff, ..] => Some("image/jpeg"),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some("image/webp"),
        _ => None,
    }
}

/// `addr`: die ARCADE-Adresse dieser Anmeldung (bewiesen, public.rs test_key_of)
pub fn api(app: &App, addr: &str, method: &str, op: &str, query: &str, b: &Value) -> Out {
    // `rate`: der Satz des Nutzers fuer Eintraege, die hier gebaut werden (Nutzer 2026-12-26: jede Gebuehr ist einstellbar)
    arcpay::at_rate(crate::arc::NET, &b["rate"], || route(app, addr, method, op, query, b))
}

fn route(app: &App, addr: &str, method: &str, op: &str, query: &str, b: &Value) -> Out {
    let q = |k: &str| query.split('&').find_map(|x| x.split_once('=').filter(|x| x.0 == k)).map(|x| crate::explorer::pct_decode(x.1)).unwrap_or_default();
    // auf dem letzten Stand von vor einem Start wird nichts gebaut: ein @name oder ein Schluessel kann inzwischen ein anderer sein
    if method == "POST" && op != "send" && look::late(NET).is_some() {
        return Err((503, "The ARCADE node of this arcade is still starting, please try again in a few minutes.".into()));
    }
    match (method, op) {
        ("GET", "me") => me(app, addr),
        ("GET", "msgs") => msgs(&q("after"), &q("rev")),
        ("GET", "waiting") => waiting(),
        ("GET", "history") => history(addr, &q("before")),
        ("GET", "name") => {
            let mut v = crate::name_check_for(&q("q"), Some(addr));
            if v["ok"] == true && v["free"] == true {
                // gerade freigegebene Namen sagt erst der Ledger ab
                if let Err(e) = ledger::plan(NET, "name", addr, &json!({"tag": v["tag"]})) {
                    v["ok"] = json!(false);
                    v["reason"] = json!(e);
                }
            }
            Ok(v)
        }
        ("GET", "payto") => pay_to(app, &q("chain"), &q("to")),
        // Profil und Folgen (arcledger feed.rs): Karten, wie sie jeder sieht
        ("GET", "profile" | "follows" | "search") => {
            let who = Some(q("who")).filter(|w| !w.is_empty()).unwrap_or_else(|| addr.to_string());
            look::explore(NET, &format!("a_{op}"), &json!({"who": who, "q": q("q"), "me": addr})).map_err(|e| (400, e))
        }
        ("POST", "profile" | "follow") => {
            let plan = ledger::plan(NET, &format!("a_{op}"), addr, b).map_err(|e| (400, e))?;
            let what = if op == "profile" { "Profile" } else { "Follow" };
            arcpay::fund_outputs(app, addr, crate::writes::outputs(NET, addr, None, &plan).map_err(|e| (400, e))?, what)
        }
        // das eigene Adressbuch, versiegelt (arcledger feed.rs contact_rows); geoeffnet wird es nur im Browser
        ("GET", "contacts") => look::explore(NET, "a_contact_rows", &json!({"address": addr})).map_err(down),
        ("POST", "contact") => {
            let op = if b["remove"] == true { "a_contact_del" } else { "a_contact" };
            let plan = ledger::plan(NET, op, addr, b).map_err(|e| (400, e))?;
            arcpay::fund_outputs(app, addr, crate::writes::outputs(NET, addr, None, &plan).map_err(|e| (400, e))?, "Contact")
        }
        ("POST", "picture") => picture(app, addr, b),
        ("POST", "claim") => {
            let tag = crate::validate_tag(b["tag"].as_str().unwrap_or("")).map_err(|e| (400, e))?;
            ledger::plan(NET, "name", addr, &json!({"tag": tag})).map_err(|e| (409, e))?;
            crate::build_claim(app, addr, &tag)
        }
        ("POST", "announce") => {
            let plan = ledger::plan(NET, "announce", addr, &json!({"key": b["pubkey"]})).map_err(|e| (400, e))?;
            arcpay::fund_outputs(app, addr, crate::writes::outputs(NET, addr, None, &plan).map_err(|e| (400, e))?, "Messenger key")
        }
        ("POST", "quote") => quote(app, addr, &b["payloads"]),
        ("POST", "message") => arcpay::fund_outputs(app, addr, vec![message_out(b["payload"].as_str().unwrap_or(""))?], "Message"),
        ("POST", "send") => crate::send_offer(app, addr, b).map(|(txid, _)| json!({"txid": txid})),
        _ => Err((404, "unknown".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_private_messages_that_fit_one_record() {
        let mk = |kind: u8, n: usize| hex::encode([b"arcm\x01".as_slice(), &[kind], &vec![7; n - 6]].concat());
        let (v, s) = message_out(&mk(1, ROOM)).unwrap();
        // OP_RETURN, 1028 Bytes: "arcd", AnyData-Kopf, Nachricht
        assert_eq!((v, s.len() / 2, &s[..2]), (0, 1028 + 4, "6a"));
        assert!(s.contains(&hex::encode([crate::MARKER, &[0, 0, 0, 200], b"arcm\x01\x01"].concat())));
        assert!(message_out(&mk(2, 40)).is_ok());
        assert!(message_out(&mk(1, ROOM + 1)).is_err());
        for bad in [mk(3, 40), mk(4, 40), "zz".into(), String::new(), hex::encode(b"arcm\x02\x01aaaaaa")] {
            assert!(message_out(&bad).is_err(), "{bad}");
        }
    }

    /// Der Verlauf nennt das Gegenueber, die Gebuehr und was nur ein Eintrag war
    #[test]
    fn a_line_of_the_history_names_the_other_side() {
        let p = crate::arc::params();
        let pay = |h: u8, v: u64| {
            let mut s = vec![0x76, 0xa9, 20];
            s.extend([h; 20]);
            s.extend([0x88, 0xac]);
            (v, s)
        };
        let key = [2u8; 33];
        let me = crate::b58check(p.p2pkh_version, &crate::hash160(&key));
        let you = crate::b58check(p.p2pkh_version, &[9; 20]);
        let mine = { let mut s = vec![0x76, 0xa9, 20]; s.extend(crate::hash160(&key)); s.extend([0x88, 0xac]); s };
        let tx = |outs: &[(u64, Vec<u8>)]| {
            let mut r = vec![1u8, 0, 0, 0, 1];
            r.extend([7; 32]);
            r.extend([0, 0, 0, 0, 1 + 71 + 1 + 33, 71]);
            r.extend([0x30; 71]);
            r.push(33);
            r.extend(key);
            r.extend([0xff; 4]);
            r.push(outs.len() as u8);
            for (v, s) in outs {
                r.extend(v.to_le_bytes());
                r.push(s.len() as u8);
                r.extend(s);
            }
            r.extend([0; 4]);
            hex::encode(r)
        };
        let x = |got: u64, gave: u64| json!({"txid": "t", "height": 5, "received": got, "spent": gave});
        let v = line(&me, &x(600_000, 1_000_000), &tx(&[pay(9, 380_000), (600_000, mine.clone())]));
        assert_eq!((v["fee"].clone(), v["with"].clone(), v["record"].clone()), (json!(20_000), json!([{"address": you, "sats": 380_000, "tag": null}]), Value::Null));
        // derselbe Vorgang aus der Sicht des Empfaengers
        let v = line(&you, &x(380_000, 0), &tx(&[pay(9, 380_000), (600_000, mine.clone())]));
        assert_eq!((v["fee"].clone(), v["with"][0]["address"].clone()), (Value::Null, json!(me)));
        let data = |b: &[u8]| { let mut s = vec![0x6a, b.len() as u8]; s.extend(b); (0u64, s) };
        for (b, want) in [(&b"arcd\x00\x00\x00\xc8arcm\x01\x01xx"[..], "message"), (b"arcd\x00\x00\x00\xc8arcm\x01\x03xx", "entry"), (b"arcd\x00\x00\x00\xc8INSC\x01\x03\x01a", "name"), (b"ablbzz", "file"), (b"arcd\x00\x00\x00\x00", "entry")] {
            assert_eq!(line(&me, &x(900_000, 1_000_000), &tx(&[data(b), pay(9, 1_000), (900_000, mine.clone())]))["record"], want);
        }
        // zahlt der Eintrag wirklich jemanden, ist es eine Zahlung
        assert!(line(&me, &x(100_000, 1_000_000), &tx(&[data(b"arcdxx"), pay(9, 800_000), (100_000, mine.clone())]))["record"].is_null());
        assert_eq!(line(&me, &x(5, 0), "zz")["with"], json!([]), "unreadable: only what the node counted");
        assert_eq!(record(&[0x51]), None);
        assert!(tag_until("alice").is_none(), "no ledger, no date");
    }

    #[test]
    fn the_name_is_the_one_held_now_and_foreign_claims_are_left_out() {
        let tags = HashMap::from([("aX".to_string(), "alice".to_string())]);
        let rows = vec![
            json!({"stated": true, "pubkey": "01", "address": "aX", "tag": "bob", "name": "Al", "height": 5}),
            json!({"stated": true, "pubkey": "02", "address": "aY", "tag": "alice", "name": "alice", "height": 6}),
            json!({"stated": false, "pubkey": "03", "address": "aZ", "tag": "zed", "name": "", "height": 7}),
        ];
        let l = key_list(rows.into_iter(), &tags);
        assert_eq!(l.as_array().unwrap().len(), 2);
        assert_eq!((&l[0]["tag"], &l[1]["tag"]), (&json!("alice"), &Value::Null));
    }

    /// Der Browser rechnet denselben Eintrag selbst (arc.js pictureRecord): ebene2.py vergleicht mit diesem Wert
    #[test]
    fn the_entry_of_a_picture_as_the_browser_makes_it() {
        use arcade_arc::blob::{Class, Encoding, Record};
        let bytes: Vec<u8> = (0..1000u32).map(|i| (i * 7 % 251) as u8).collect();
        let s = hex::encode(Record::of(&bytes, Class::Permanent, Encoding::Plain, "image/webp").script());
        assert_eq!(s, "6a3861626c62853a94c356dca613c37ceaf7e8787a61cd61cca39e48a79940dd9906ab2cd157e8030000000000000000696d6167652f77656270");
    }

    #[test]
    fn a_picture_is_a_picture() {
        assert_eq!(picture_type(b"\x89PNG\r\n"), Some("image/png"));
        assert_eq!(picture_type(b"RIFF1234WEBPVP8 "), Some("image/webp"));
        assert!(picture_type(b"<svg onload=1>").is_none() && picture_type(b"").is_none() && picture_type(b"RIFF1234WAVE").is_none());
    }

    #[test]
    fn the_cursor_goes_on_or_a_few_blocks_back() {
        assert_eq!(at("0000006400000002"), Some(100));
        assert_eq!((at("64"), at("zz00006400000002")), (None, None));
        assert_eq!(next(Some("0000006400000002"), true, 500), "0000006400000002");
        assert_eq!(next(Some("0000006400000002"), false, 500), format!("{:08x}00000000", 488));
        assert_eq!(next(None, false, 3), "0000000000000000");
    }
}
