//! Lese-Schnittstellen fuer Apps (Stufe B der App-Laufzeit): was eingeschriebene Seiten unter /r/... fragen, in
//! der Form der Arcades (dogecoin-arcade web/app.py r_*, content.py describe). Nur Lesen, nur oeffentliche Daten der
//! Chain: Inschriften, @names, Blockhoehe. Ohne Anmeldung; jede Seite darf fragen (CORS *).
//!
//! Jede Frage wird auf der Kette der fragenden App beantwortet (appchain.rs, Nutzer 2026-12-22).
//!
//! tPEP und tARC beantwortet der eigene Ledger (ledger.rs: auch Tokens, Guthaben, Markt, Sammlungen, Profile, Toepfe,
//! Spielstaende). Die Wege hier darunter gelten fuer MoonBrix-Seiten (Kotia, tLTC, tBTC) und fuer Inschriften, solange der
//! Ledger nicht antwortet: aus dem App-Index (appnets.rs), ohne Sammlungen und Kaeufe.

use serde_json::{json, Value};

use crate::insc::Insc;
use crate::{appchain, App};

fn q<'a>(query: &'a str, k: &str) -> Option<&'a str> {
    query.split('&').find_map(|kv| kv.strip_prefix(k).and_then(|r| r.strip_prefix('=')))
}

fn num(query: &str, k: &str, d: i64) -> i64 {
    q(query, k).and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// Eine Inschrift, wie eine Seite sie sieht (arcade-v1 walletsvc.rs describe); nie die Bytes
fn describe(app: &App, net: &str, txid: &str, i: &Insc) -> Value {
    let parsed: Value = serde_json::from_str(&i.json).unwrap_or(Value::Null);
    json!({
        "id": txid, "number": i.number, "creator": i.creator, "owner": i.owner,
        "creatortag": appchain::tag(app, net, &i.creator), "ownertag": appchain::tag(app, net, &i.owner),
        "block": i.h, "contenttype": i.ctype, "length": i.total, "sha256": hex::encode(i.sha),
        "transactions": i.pieces.len(), "held": crate::appnets::held(net, txid),
        "json": if i.json.is_empty() { Value::Null } else { parsed }, "rawjson": i.json,
        "collection": null, "edition": null,
    })
}

/// Die Antwort als Text: das eingeschriebene JSON Wort fuer Wort, wie arcade-v1 (walletsvc.rs text). Neu geschrieben
/// waeren seine Schluessel alphabetisch, und Apps verlassen sich auf ihre Reihenfolge: ASHVALE laedt seine Module so, wie
/// sie im Verzeichnis stehen (2026-12-22, das Modul zum Entpacken kam sonst nach den gepackten).
pub fn text(v: &Value) -> String {
    match v {
        // die Stuecke einer Sammlung: jedes mit seinem JSON
        Value::Object(o) if o.get("items").is_some_and(Value::is_array) => {
            format!("{{{}}}", o.iter().map(|(k, v)| format!("{}:{}", json!(k), if k == "items" { text(v) } else { v.to_string() })).collect::<Vec<_>>().join(","))
        }
        Value::Array(rows) => format!("[{}]", rows.iter().map(text).collect::<Vec<_>>().join(",")),
        Value::Object(o) if o.get("json").is_some_and(|j| !j.is_null()) => {
            let Some(raw) = o.get("rawjson").or(o.get("raw")).and_then(|r| r.as_str()) else { return v.to_string() };
            let mut o = o.clone();
            o.insert("json".into(), json!("\u{1}"));
            // in einem Text stuende das Anfuehrungszeichen mit \ davor: getroffen wird nur das Feld selbst
            Value::Object(o).to_string().replacen("\"json\":\"\\u0001\"", &format!("\"json\":{raw}"), 1)
        }
        _ => v.to_string(),
    }
}

/// Eine Inschrift der Kette `net` nach txid oder laufender Nummer
pub(crate) fn find(net: &str, key: &str) -> Option<(String, Insc)> {
    let k = key.trim().to_ascii_lowercase();
    let k = k.strip_prefix("/content/").unwrap_or(&k).to_string();
    // Nummer und Besitzer sagt der Ledger: der App-Index kennt keine Kaeufe und zaehlt auf tARC anders
    if let Some(v) = crate::ledger::read(net, &["inscription", &k], "") {
        let txid = v["id"].as_str()?.to_string();
        let mut i = crate::appnets::on(net, &txid)?;
        i.owner = v["owner"].as_str()?.to_string();
        i.number = v["number"].as_u64()?;
        return Some((txid, i));
    }
    if !k.is_empty() && k.len() < 20 && k.bytes().all(|c| c.is_ascii_digit()) {
        return crate::appnets::by_number(net, k.parse().ok()?);
    }
    crate::appnets::on(net, &k).map(|i| (k, i))
}

/// Die Filter creator= und owner= in der Schreibweise der Kette (so stehen die Adressen im Index)
fn who(net: &str, query: &str, owner: Option<&str>) -> (Option<String>, Option<String>) {
    let given = |k: &str| q(query, k).filter(|s| !s.is_empty());
    (given("creator").map(|a| appchain::form(net, a)), owner.or(given("owner")).map(|a| appchain::form(net, a)))
}

fn matches(i: &Insc, creator: &Option<String>, owner: &Option<String>) -> bool {
    creator.as_ref().is_none_or(|c| i.creator == *c) && owner.as_ref().is_none_or(|o| i.owner == *o)
}

fn list(app: &App, net: &str, query: &str, owner: Option<&str>) -> Value {
    // hoechstens 500 Zeilen je Anfrage wie arcade-v1 (die Apps fragen 300 und 500); die @names liegen im RAM
    let limit = num(query, "limit", 100).clamp(1, 500) as usize;
    let offset = num(query, "offset", 0).max(0) as usize;
    let after = num(query, "after", 0);
    let (creator, owner) = who(net, query, owner);
    let rows = crate::appnets::select(net, |i| matches(i, &creator, &owner) && (after <= 0 || i.number as i64 > after), offset, limit);
    Value::Array(rows.iter().map(|(t, i)| describe(app, net, t, i)).collect())
}

/// GET /r/wallet: die Wallet, die diese Seite anschaut (Stufe E1, viewer.rs), im Format der Arcades (app.py
/// _wallet_answer). Der Betrachter ist allein das Konto, das das Ticket der Seite nennt, und nur solange es dieser
/// App zugestimmt hat und die App freigeschaltet ist. Sonst "off", nie die Wallet des Betreibers.
/// Der Betrachter dieser Anfrage, wenn er der App die Wallet zeigt und die App freigeschaltet ist; sonst 403 "off"
fn allowed_viewer(app: &App, query: &str, pass: &str, origin: Option<&str>) -> Result<crate::viewer::Ticket, (u16, Value)> {
    let Some(t) = crate::viewer::viewer_of(app, query, pass, origin) else {
        return Err((403, json!({"wallet": "off", "error": "nobody signed in is looking at this page"})));
    };
    if crate::viewer::enabled_app(app, &t.card).is_none_or(|(_, page)| page != t.page) {
        return Err((403, json!({"wallet": "off", "error": "this app is not enabled on this arcade"})));
    }
    if !crate::viewer::wallet_allowed(app, &t.account, &t.card) {
        return Err((403, json!({"wallet": "off", "error": "the player has not given this app wallet access (ask arcade.access.wallet() first)"})));
    }
    Ok(t)
}

/// Wer an einem Repo arbeiten darf (vor dem Lesen eines grossen Koerpers gefragt, content.rs)
pub fn may_push(app: &App, query: &str, pass: &str, origin: Option<&str>) -> bool {
    allowed_viewer(app, query, pass, origin).is_ok()
}

/// POST /r/send, /r/market/<op>, /r/repo/<op>: eine Bitte, nie eine Aktion (sendreq.rs, repoask.rs)
pub fn post(app: &App, path: &str, query: &str, pass: &str, origin: Option<&str>, body: &Value) -> Option<(u16, Value)> {
    let p = path.strip_prefix("/r/")?;
    let (what, op) = p.split_once('/').unwrap_or((p, ""));
    if (what, op) != ("send", "") && !(matches!(what, "market" | "repo") && !op.is_empty()) {
        return None;
    }
    let t = match allowed_viewer(app, query, pass, origin) {
        Ok(t) => t,
        Err(e) => return Some(e),
    };
    Some(match (what, op) {
        ("send", _) => crate::sendreq::file(app, &t, body),
        ("market", "place" | "cancel" | "take") => crate::sendreq::file_plan(app, &t, "market", op, body.clone()),
        // Tausch zwischen Ketten: bei arcade-v1 haelt der Knoten dafuer die Schluessel, diese Box haelt keine
        ("market", o) if o.starts_with("swap") => (400, json!({"ok": false, "error": "this arcade does not trade across chains inside apps: its node holds no keys (use “Atomic swap” in the wallet)"})),
        ("market", _) => (400, json!({"ok": false, "error": format!("{op} is not a market write")})),
        _ => crate::repoask::file(app, &t, op, body),
    })
}

fn wallet(app: &App, query: &str, pass: &str, origin: Option<&str>) -> (u16, Value) {
    let t = match allowed_viewer(app, query, pass, origin) {
        Ok(t) => t,
        Err(e) => return e,
    };
    // Wallet, Coins und Inschriften auf der Kette der App; spendable null, solange die Quelle die Coins nicht kennt
    let net = t.net;
    crate::wallets::read_borrowed(net, &t.address);
    let spendable = crate::wallets::coins_on(app, net, &t.address)
        .ok()
        .map(|c| c.iter().filter(|x| !crate::wallets::blocked(x)).map(|x| x["sats"].as_u64().unwrap_or(0)).sum::<u64>() as f64 / crate::COIN as f64);
    let owned = crate::ledger::read(net, &["inscriptions", "count"], &format!("owner={}", t.address)).unwrap_or_else(|| json!(crate::appnets::count(net, |i| i.owner == t.address)));
    let tokens = crate::ledger::read(net, &["balances", &t.address], "").unwrap_or(json!([]));
    let tag = appchain::tag(app, net, &t.address);
    (200, json!({
        "network": net, "mainnet": !crate::wallets::is_testnet(net), "addresses": [t.address], "tag": tag,
        "coin": {"spendable": spendable, "ticker": crate::wallets::unit(net)}, "spendable": spendable,
        "tokens": tokens, "inscriptions": owned, "wallet": "account",
    }))
}

/// (HTTP-Status, Antwort) fuer GET /r/...; None: keine dieser Schnittstellen
pub fn handle(app: &App, path: &str, query: &str, pass: &str, origin: Option<&str>) -> Option<(u16, Value)> {
    // Explorer fuer Apps (explorer.rs: /r/explorer/<name>?args=<json>)
    if let Some(r) = crate::explorer::page_read(app, path, query) {
        return Some(r);
    }
    let p = path.strip_prefix("/r/")?;
    let parts: Vec<&str> = p.split('/').collect();
    // eigene Bitten an Repos (repoask.rs): nur fuer die Seite und das Konto, die sie gestellt haben
    if let ["repo", rest @ ..] = parts.as_slice() {
        return Some(match (allowed_viewer(app, query, pass, origin), rest) {
            (Err(e), _) => e,
            (Ok(t), ["me"]) => crate::repoask::me(&t),
            (Ok(t), ["req", id]) => crate::repoask::status(&t, id),
            _ => (404, json!({"error": "no such repository read"})),
        });
    }
    let net = appchain::of_request(app, query, pass, origin);
    match crate::ledger::page(net, &parts, query) {
        Some(Ok(r)) => return Some(r),
        // Inschriften kennt auch der App-Index; alles andere waere ohne Ledger eine falsche Antwort
        Some(Err(e)) if !matches!(parts[0], "inscription" | "inscriptions" | "metadata") => return Some((503, json!({"error": e}))),
        _ => {}
    }
    Some(match parts.as_slice() {
        ["inscriptions"] => (200, list(app, net, query, None)),
        ["inscriptions", "count"] => {
            let (creator, owner) = who(net, query, None);
            (200, json!(crate::appnets::count(net, |i| matches(i, &creator, &owner))))
        }
        ["inscriptions", address] => (200, list(app, net, query, Some(address))),
        ["inscription", key] => match find(net, key) {
            Some((t, i)) => (200, describe(app, net, &t, &i)),
            None => (404, json!({"error": "no such inscription"})),
        },
        ["metadata", key] => match find(net, key) {
            Some((_, i)) => (200, json!({"json": serde_json::from_str::<Value>(&i.json).unwrap_or(Value::Null), "raw": i.json})),
            None => (404, json!({"error": "no such inscription"})),
        },
        ["tag", name] => {
            let t = name.trim().trim_start_matches('@').to_ascii_lowercase();
            let addr = appchain::holder(app, net, &t);
            (200, json!({"tag": t, "address": addr}))
        }
        ["address", address] => (200, json!({"address": address, "tag": appchain::tag(app, net, address)})),
        ["profile", tag] => {
            let t = tag.trim().trim_start_matches('@').to_ascii_lowercase();
            match appchain::holder(app, net, &t) {
                Some(addr) => (200, json!({"tag": t, "address": addr, "pending": false, "mainnet": "", "bio": "", "url": "", "picture": null, "content": ""})),
                None => (404, json!({"error": "nobody holds that tag on this chain"})),
            }
        }
        ["apps"] => (200, crate::apps::page_list(app, query)),
        ["wallet"] => wallet(app, query, pass, origin),
        ["send", id] => crate::sendreq::status(app, id),
        // Ist eine Transaktion im Block? Vom eigenen Knoten der Kette, sonst das Wort der Teiler
        ["tx", txid] if txid.len() == 64 && txid.bytes().all(|c| c.is_ascii_hexdigit()) => {
            let t = txid.to_ascii_lowercase();
            match appchain::confirmations(net, &t) {
                Some(c) => (200, json!({"txid": t, "known": true, "confirmed": c > 0, "confirmations": c, "conflicted": false})),
                None => (200, json!({"txid": t, "known": false, "confirmed": false, "confirmations": 0, "conflicted": false})),
            }
        }
        ["blockheight"] => (200, json!(crate::appnets::height(net))),
        ["blocktime"] => (200, json!(crate::appnets::block_time(net))),
        _ => (404, json!({"error": "not answered by this arcade yet"})),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inscribed_json_keeps_its_words_and_its_order() {
        let raw = r#"{"z":1,"modules":{"netretry":{"id":"b"},"data":{"a":2}},"a":"\"json\":\"\u0001\""}"#;
        let row = json!({"id": "x", "contenttype": "\"json\":\"\u{1}\"", "json": serde_json::from_str::<Value>(raw).unwrap(), "rawjson": raw, "number": 7});
        let t = text(&json!([row, {"id": "y", "json": null, "rawjson": "kein json"}]));
        assert!(t.contains(&format!("\"json\":{raw},")), "{t}");
        assert_eq!(serde_json::from_str::<Value>(&t).unwrap(), json!([row, {"id": "y", "json": null, "rawjson": "kein json"}]));
        let m = text(&json!({"json": {"a": 1, "b": 2}, "raw": r#"{"b":2,"a":1}"#}));
        assert!(m.starts_with(r#"{"json":{"b":2,"a":1},"#), "{m}");
        let c = text(&json!({"name": "A", "items": [row], "zz": 1}));
        assert!(c.contains(&format!("\"json\":{raw},")) && c.ends_with(",\"zz\":1}"), "{c}");
        assert_eq!(text(&json!({"error": "no such inscription"})), r#"{"error":"no such inscription"}"#);
    }
}
