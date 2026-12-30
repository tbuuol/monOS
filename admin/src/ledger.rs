//! Fragen an den eigenen Ledger (arcledger, /state/arcledger; Plan v1-apps-ledger Schritt 3, Nutzer 2026-12-22): Tokens,
//! Guthaben, Markt, Sammlungen, Inschriften, @namen, Profile und Repos von tPEP und tARC. Er liest sie aus unseren
//! Knoten nach den Regeln von arcade-v1; hier wird nur weitergereicht.
//!
//! Zwei Dinge weiss nur der Admin: ob er den Inhalt einer Inschrift hat ("held") und in welcher Schreibweise die Adressen
//! der Kette stehen (appchain.rs form).

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Mutex;
#[cfg(not(test))]
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::appchain;
use crate::explorer::pct_decode;

type R = Result<Value, String>;

const DOWN: &str = "this arcade's ledger is not answering right now, try again in a moment";
/// So lange gilt der gelesene Stand
const FRESH: Duration = Duration::from_secs(3);
/// So weit darf der Ledger hinter dem Knoten sein und noch antworten; weiter zurueck liest er gerade neu ein
const NEAR: u64 = 20;

/// Was unter /r/ aus dem Ledger beantwortet wird (erster Teil des Pfads)
const PAGES: &[&str] = &[
    "inscription", "inscriptions", "metadata", "balances", "tag", "address", "profile", "token", "tokens", "holders", "ledgertx", "doginals",
    "collection-item", "collections", "collection", "prizepool", "claimpools", "claimpool", "verified", "state", "pending", "book", "market",
];
/// Angaben, die dorthin mitgehen: nie das Ticket des Betrachters (?v=)
const GIVEN: &[&str] = &[
    "owner", "creator", "address", "after", "offset", "limit", "ids", "token", "pending", "traits", "referee", "base", "quote", "depth", "pool",
    "before", "span", "count", "q", "give", "get",
];

/// Webseiten auf Namen (arcledger sites.rs): ueber alle Ketten, deren Namen er liest, gleich welche App fragt
const SITES: &[&str] = &["sites", "site", "mesh"];
const SITES_GIVEN: &[&str] = &["chain", "have", "page", "per"];

#[cfg(not(test))]
fn addr() -> String {
    static A: OnceLock<String> = OnceLock::new();
    A.get_or_init(|| crate::env("ADMIN_LEDGER", "127.0.0.1:47720")).clone()
}

/// Tests fragen nie den laufenden Ledger: jeder Faden nennt seinen eigenen, sonst antwortet keiner
#[cfg(test)]
fn addr() -> String {
    tests::AT.with(|a| a.borrow().clone())
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn get(path: &str, q: &[(&str, &str)]) -> Result<(u16, Value), String> {
    ask_http("GET", path, q, "")
}

/// HTTP/1.0: die Antwort kommt am Stueck
fn ask_http(method: &str, path: &str, q: &[(&str, &str)], body: &str) -> Result<(u16, Value), String> {
    let down = |_| DOWN.to_string();
    let q: Vec<String> = q.iter().map(|(k, v)| format!("{k}={}", encode(v))).collect();
    let mut s = TcpStream::connect_timeout(&addr().parse().map_err(|_| "ADMIN_LEDGER: no address")?, Duration::from_secs(2)).map_err(down)?;
    s.set_read_timeout(Some(Duration::from_secs(30))).ok();
    write!(s, "{method} {path}?{} HTTP/1.0\r\nHost: {}\r\nContent-Length: {}\r\n\r\n{body}", q.join("&"), addr(), body.len()).map_err(down)?;
    let mut r = Vec::new();
    s.read_to_end(&mut r).map_err(down)?;
    let at = r.windows(4).position(|w| w == b"\r\n\r\n").ok_or(DOWN)?;
    let code = std::str::from_utf8(&r[..at]).ok().and_then(|h| h.split(' ').nth(1)?.parse().ok()).ok_or(DOWN)?;
    Ok((code, serde_json::from_slice(&r[at + 4..]).map_err(|_| DOWN)?))
}

/// Das Orderbuch der Atomic Swaps auf der ARCADE-Chain (arcledger swaps.rs read): {by, takes} -> {rows, takes, height}
pub fn swaps(q: &Value) -> R {
    good(ask_http("POST", "/swaps", &[], &q.to_string())?)
}

/// Der Lauf des Ledgers, der weiss, auf welchen Coins einer Kette etwas liegt (chaind und arcnode wissen es dort nicht):
/// tPEP die Ordinals, tARC die Stuecke der Kette. None: fuer diese Kette sagt es chaind (LTC, tLTC, tBTC)
pub fn coin_run(net: &str) -> Option<&'static str> {
    match net {
        "test" => Some("test-ord"),
        crate::arc::NET => Some("arctest-coins"),
        _ => None,
    }
}

/// Die Fragen von ordguard.rs, aus unserem Ledger beantwortet statt von chaind (Runes gibt es auf diesen Ketten keine)
pub fn ord_ask(net: &str, calls: &[(&str, Value)]) -> Result<Vec<R>, String> {
    let run = coin_run(net).ok_or("the ledger does not read the coins of this chain")?;
    calls.iter().map(|(m, p)| {
        let (code, v) = match *m {
            "ord_status" => get("/status", &[])?,
            _ => ask_http("POST", "/held", &[("net", net)], &p[0].to_string())?,
        };
        if code != 200 {
            return Err(v["error"].as_str().unwrap_or(DOWN).to_string());
        }
        Ok(Ok(as_chaind(m, run, &v)))
    }).collect()
}

/// Die Antwort des Ledgers in der Form, in der chaind sie gibt (ord_status, ord_held)
fn as_chaind(m: &str, run: &str, v: &Value) -> Value {
    if m == "ord_status" {
        let h = &v[run]["height"];
        return json!({"inscription_index": h.is_u64(), "rune_index": h.is_u64(), "height": h, "parts": {"inscriptions": h, "runes": h}});
    }
    v["held"].as_array().into_iter().flatten().map(|x| json!({"indexed": x.is_boolean(), "inscriptions": x, "runes": false})).collect()
}

/// Was der Ledger ueber diese Kette sagt (/status), hoechstens FRESH alt
fn told(net: &str) -> Value {
    static S: Mutex<Option<(Instant, Value)>> = Mutex::new(None);
    let mut g = S.lock().unwrap();
    if cfg!(test) || g.as_ref().is_none_or(|(at, _)| at.elapsed() > FRESH) {
        *g = Some((Instant::now(), get("/status", &[]).map(|r| r.1).unwrap_or(Value::Null)));
    }
    g.as_ref().map_or(Value::Null, |s| s.1[net].clone())
}

/// (Hoehe, auf dem obersten Block des Knotens?), wenn der Ledger dieser Kette laeuft und nicht gerade neu einliest
fn standing(net: &str) -> Option<(u32, bool)> {
    let l = told(net);
    let (h, tip) = (l["height"].as_u64()?, l["tip"].as_u64()?);
    (h + NEAR >= tip).then_some((h as u32, l["synced"] == true))
}

/// Antwortet hier ein Ledger fuer diese Kette?
pub fn on(net: &str) -> bool {
    appchain::is_app_net(net) && standing(net).is_some()
}

pub fn height(net: &str) -> Option<u32> {
    standing(net).map(|s| s.0)
}

/// Steht er auf dem obersten Block? (vor "der Name ist frei")
pub fn caught_up(net: &str) -> bool {
    standing(net).is_some_and(|s| s.1)
}

fn ask(net: &str, path: &str, q: &[(&str, &str)]) -> Result<(u16, Value), String> {
    if !on(net) {
        return Err(DOWN.into());
    }
    get(path, &[&[("net", net)][..], q].concat())
}

/// "held": ob dieser Admin den Inhalt hat (appnets.rs), in Listen und in den Stuecken einer Sammlung
fn say_held(v: &mut Value, have: &impl Fn(&str) -> bool) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| say_held(x, have)),
        Value::Object(o) => {
            if o.contains_key("held") {
                let h = o["id"].as_str().is_some_and(have);
                o.insert("held".into(), json!(h));
            }
            if let Some(i) = o.get_mut("items") {
                say_held(i, have);
            }
        }
        _ => {}
    }
}

/// Der Pfad hinter /r/ und die Angaben, Adressen in der Schreibweise der Kette
fn question(net: &str, parts: &[&str], query: &str) -> (String, Vec<(&'static str, String)>) {
    // ein "+" im Pfad ist ein Plus
    let mut seg: Vec<String> = parts.iter().map(|p| pct_decode(&p.replace('+', "%2B"))).collect();
    if matches!(parts, ["inscriptions" | "balances" | "address" | "pending", _] | ["collection", _, _]) && seg[1] != "count" {
        seg[1] = appchain::form(net, &seg[1]);
    }
    let q = GIVEN.iter().filter_map(|k| {
        let v = pct_decode(query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('='))?);
        Some((*k, if matches!(*k, "owner" | "creator" | "address") && !v.is_empty() { appchain::form(net, &v) } else { v }))
    }).collect();
    (seg.iter().map(|s| encode(s)).collect::<Vec<_>>().join("/"), q)
}

/// GET /r/<parts>?<query> auf `net`; None: nicht aus dem Ledger zu beantworten (andere Kette, anderer Name).
/// Err: er antwortet gerade nicht
pub fn page(net: &str, parts: &[&str], query: &str) -> Option<Result<(u16, Value), String>> {
    if parts.first().is_some_and(|p| SITES.contains(p)) {
        let (path, q) = asked(parts, query, SITES_GIVEN);
        let q: Vec<(&str, &str)> = [("net", "test")].into_iter().chain(q.iter().map(|(k, v)| (*k, v.as_str()))).collect();
        return Some(get(&format!("/r/{path}"), &q));
    }
    if !appchain::is_app_net(net) || !parts.first().is_some_and(|p| PAGES.contains(p)) {
        return None;
    }
    let (path, q) = question(net, parts, query);
    let q: Vec<(&str, &str)> = q.iter().map(|(k, v)| (*k, v.as_str())).collect();
    Some(ask(net, &format!("/r/{path}"), &q).map(|(code, mut v)| {
        say_held(&mut v, &|id| crate::appnets::held(net, id));
        // die Adresse so nennen, wie gefragt wurde
        if let (["address" | "pending" | "doginals", a], Some(o)) = (parts, v.as_object_mut()) {
            o.insert("address".into(), json!(pct_decode(a)));
        }
        (code, v)
    }))
}

/// Pfad und erlaubte Angaben, wie sie kamen (ein "+" im Pfad ist ein Plus)
fn asked(parts: &[&str], query: &str, given: &'static [&'static str]) -> (String, Vec<(&'static str, String)>) {
    let path = parts.iter().map(|p| encode(&pct_decode(&p.replace('+', "%2B")))).collect::<Vec<_>>().join("/");
    let q = given.iter().filter_map(|k| Some((*k, pct_decode(query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('='))?)))).collect();
    (path, q)
}

/// Eine Webseite auf einem Namen, /site/... oder /lib/...: Text, Verweis oder welche Datei (arcledger sites.rs serve)
pub fn site(path: &str) -> R {
    let parts: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    get(&format!("/{}", asked(&parts, "", &[]).0), &[]).map(|r| r.1)
}

/// Eine Ordinals-Inschrift von Pepecoin testnet (<txid>i<n>): (Inhaltstyp, Bytes)
pub fn ordinal(id: &str) -> Option<(String, Vec<u8>)> {
    let (_, v) = get(&format!("/ordinal/{}", encode(id)), &[]).ok()?;
    Some((v["type"].as_str()?.to_string(), hex::decode(v["hex"].as_str()?).ok()?))
}

/// Eine Antwort unter /r/, wenn es sie gibt (Status 200)
pub fn read(net: &str, parts: &[&str], query: &str) -> Option<Value> {
    page(net, parts, query)?.ok().filter(|r| r.0 == 200).map(|r| r.1)
}

fn good((code, v): (u16, Value)) -> R {
    if code == 200 { Ok(v) } else { Err(v["error"].as_str().unwrap_or(DOWN).to_string()) }
}

/// Ein Name des Explorers oder der Repos (arcledger explore.rs)
pub fn explore(net: &str, name: &str, args: &Value) -> R {
    good(ask(net, &format!("/explorer/{name}"), &[("args", &args.to_string())])?)
}

/// Was die Bitte `op` von `who` auf die Kette schreiben wuerde, geprueft am jetzigen Stand (arcledger write.rs)
pub fn plan(net: &str, op: &str, who: &str, args: &Value) -> R {
    good(ask(net, &format!("/write/{op}"), &[("who", who), ("args", &args.to_string())])?)
}

/// Private Nachrichten im Mempool, noch in keinem Block: {txid, from, payload} (arcledger live.rs)
pub fn waiting(net: &str) -> Result<Vec<Value>, String> {
    let (code, mut v) = ask(net, "/waiting", &[])?;
    match v["items"].take() {
        Value::Array(a) if code == 200 => Ok(a),
        _ => Err(v["error"].as_str().unwrap_or(DOWN).to_string()),
    }
}

/// Der @name auf genau dieser Kette: (Name, Adresse, Hoehe des Claims); gefragt wird mit `tag` oder `address`
pub fn holder(net: &str, by: &str, v: &str) -> Result<Option<(String, String, u32)>, String> {
    held_by(ask(net, "/holder", &[(by, v)])?)
}

fn held_by(a: (u16, Value)) -> Result<Option<(String, String, u32)>, String> {
    let r = good(a)?;
    Ok((|| Some((r["tag"].as_str()?.to_string(), r["address"].as_str()?.to_string(), r["height"].as_u64()? as u32)))())
}

/// Dieselben Fragen, nur zum Ansehen (K6): startet der Knoten noch oder holt der Ledger gerade auf, gilt hier der letzte ganze
/// Stand, und late() sagt, bis zu welchem Block er reicht. Nie fuer etwas, das geschrieben, gesendet oder erlaubt wird: ein @name
/// kann inzwischen jemand anderem gehoeren.
pub mod look {
    use super::*;

    /// (Hoehe, der letzte Stand statt des jetzigen?)
    fn stand(net: &str) -> Option<(u32, bool)> {
        let l = told(net);
        let (h, tip) = (l["height"].as_u64()?, l["tip"].as_u64());
        if tip.is_some_and(|t| h + NEAR >= t) {
            return Some((h as u32, false));
        }
        (l["whole"] == true).then_some((h as u32, true))
    }

    pub fn height(net: &str) -> Option<u32> {
        stand(net).map(|s| s.0)
    }

    /// Der Block, bis zu dem das Gezeigte reicht, solange er noch aufholt
    pub fn late(net: &str) -> Option<u32> {
        stand(net).filter(|s| s.1).map(|s| s.0)
    }

    fn ask(net: &str, path: &str, q: &[(&str, &str)]) -> Result<(u16, Value), String> {
        if !appchain::is_app_net(net) || stand(net).is_none() {
            return Err(DOWN.into());
        }
        get(path, &[&[("net", net)][..], q].concat())
    }

    pub fn explore(net: &str, name: &str, args: &Value) -> R {
        good(ask(net, &format!("/explorer/{name}"), &[("args", &args.to_string())])?)
    }

    pub fn holder(net: &str, by: &str, v: &str) -> Result<Option<(String, String, u32)>, String> {
        held_by(ask(net, "/holder", &[(by, v)])?)
    }

    /// Zeilen einer Tabelle des Ledgers (Schluessel hex, Wert), hoechstens `limit`, nach dem Schluessel `after`
    pub fn rows_after(net: &str, table: &str, after: &str, limit: usize) -> Result<Vec<(String, Value)>, String> {
        let n = limit.to_string();
        let mut q = vec![("table", table), ("limit", n.as_str())];
        if !after.is_empty() {
            q.push(("after", after));
        }
        let list = match good(ask(net, "/rows", &q)?)?["rows"].take() { Value::Array(a) => a, _ => return Err(DOWN.into()) };
        Ok(list.into_iter().filter_map(|mut r| Some((r[0].as_str()?.to_string(), r[1].take()))).collect())
    }

    /// Eine ganze Tabelle (kleine Tabellen: Namen, Profile)
    pub fn rows(net: &str, table: &str) -> Result<Vec<(String, Value)>, String> {
        const STEP: usize = 5_000;
        let mut out: Vec<(String, Value)> = Vec::new();
        loop {
            let part = rows_after(net, table, out.last().map_or("", |r| r.0.as_str()), STEP)?;
            let full = part.len() == STEP;
            out.extend(part);
            if !full {
                return Ok(out);
            }
        }
    }

    /// Die Zeile mit genau diesem Schluessel (hex)
    pub fn row(net: &str, table: &str, key: &str) -> Result<Option<Value>, String> {
        let mut r = good(ask(net, "/rows", &[("table", table), ("limit", "1"), ("prefix", key)])?)?["rows"][0].take();
        Ok((r[0].as_str() == Some(key)).then(|| r[1].take()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        pub static AT: std::cell::RefCell<String> = std::cell::RefCell::new("127.0.0.1:1".into());
    }

    /// Ein Ledger, der auf /status `status` antwortet und auf alles andere {"tag": "a", ...}; ab jetzt fragt ihn dieser Faden
    fn stub(status: Value) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        AT.with(|a| *a.borrow_mut() = l.local_addr().unwrap().to_string());
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let (mut b, mut part) = (Vec::new(), [0; 1024]);
                while !b.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut part) {
                        Ok(n) if n > 0 => b.extend(&part[..n]),
                        _ => break,
                    }
                }
                let v = if b.starts_with(b"GET /status?") { status.clone() } else { json!({"tag": "a", "address": "n1", "height": 5, "rows": [["6161", "b"]]}) };
                let _ = write!(s, "HTTP/1.0 200 OK\r\n\r\n{v}");
            }
        });
    }

    /// K6, Einwand der tARC-Session 2026-12-29: der letzte Stand von vor einem Start ist zum Ansehen da, nie zum Schreiben
    #[test]
    fn the_last_state_may_be_shown_but_nothing_is_written_on_it() {
        let n = "arctest";
        let shown = || look::explore(n, "a_profile", &json!({})).is_ok() && look::holder(n, "address", "n1").unwrap().is_some_and(|h| h.0 == "a")
            && look::rows(n, "t").unwrap().len() == 1 && look::row(n, "t", "6161").unwrap() == Some(json!("b"));
        // alles, woran Geld oder Rechte haengen
        let strict = || on(n) || height(n).is_some() || caught_up(n) || plan(n, "name", "n1", &json!({})).is_ok() || holder(n, "tag", "a").is_ok()
            || explore(n, "git_repo", &json!({})).is_ok() || read(n, &["tag", "a"], "").is_some() || waiting(n).is_ok();
        // der Knoten startet noch, der Ledger war schon einmal ganz
        stub(json!({n: {"height": 90, "tip": null, "synced": false, "whole": true}}));
        assert!(shown() && !strict());
        assert_eq!((look::height(n), look::late(n)), (Some(90), Some(90)));
        // er holt auf
        stub(json!({n: {"height": 90, "tip": 500, "synced": false, "whole": true}}));
        assert!(shown() && !strict() && look::late(n) == Some(90));
        // nie ganz gewesen (erstes Einlesen, andere Regeln), oder ein aelteres arcledger: nichts zu zeigen
        for l in [json!({"height": 90, "tip": null, "whole": false}), json!({"height": 90, "tip": 500}), json!({"height": null, "tip": null, "whole": true})] {
            stub(json!({n: l}));
            assert!(look::explore(n, "a_profile", &json!({})).is_err() && look::height(n).is_none() && look::late(n).is_none() && !strict());
        }
        // nah am Knoten: alles wie immer, auch ohne "whole"
        stub(json!({n: {"height": 90, "tip": 91, "synced": false}}));
        assert!(shown() && on(n) && plan(n, "name", "n1", &json!({})).is_ok() && look::late(n).is_none() && !caught_up(n));
        stub(json!({n: {"height": 91, "tip": 91, "synced": true, "whole": true}}));
        assert!(caught_up(n) && look::late(n).is_none());
        // Ketten ohne Ledger bekommen auch hier keine Antwort
        assert!(look::explore("kot", "a_profile", &json!({})).is_err());
    }

    #[test]
    fn questions_go_out_with_the_chains_addresses_and_without_the_ticket() {
        let h = [7u8; 20];
        let (kot, tpep) = (appchain::address("kot", &h), appchain::address("test", &h));
        let (p, q) = question("test", &["inscriptions", &kot], &format!("v={}&limit=5&owner={kot}&creator=&x=1", "ab".repeat(32)));
        assert_eq!(p, format!("inscriptions/{tpep}"));
        assert_eq!(q, vec![("owner", tpep.clone()), ("creator", String::new()), ("limit", "5".to_string())]);
        assert_eq!(question("test", &["inscriptions", "count"], "").0, "inscriptions/count");
        assert_eq!(question("test", &["collection", &kot, "A%20%26+B"], "traits=1").0, format!("collection/{tpep}/A%20%26%2BB"));
        assert_eq!(question("test", &["state", "..%2Fx", "y"], "").0, "state/..%2Fx/y");
    }

    #[test]
    fn a_site_is_asked_for_as_it_was_written_and_without_the_ticket() {
        let (p, q) = asked(&["site", "a%2Fb.arcade", "x+y", "", "%2e%2e"], &format!("v={}&chain=arctest&have=ab&x=1", "ab".repeat(32)), SITES_GIVEN);
        assert_eq!(p, "site/a%2Fb.arcade/x%2By//..");
        assert_eq!(q, vec![("chain", "arctest".to_string()), ("have", "ab".to_string())]);
        // jede App darf fragen, auch eine auf Kotia
        assert!(page("kot", &["sites"], "").unwrap().is_err() && site("/site/arctest/a.arcade/").is_err() && ordinal("x").is_none());
    }

    #[test]
    fn held_is_said_in_lists_and_collections() {
        let have = |t: &str| t == "a";
        let mut v = json!({"name": "c", "items": [{"id": "a", "held": false}, {"id": "b", "held": true}]});
        say_held(&mut v, &have);
        assert_eq!(v["items"], json!([{"id": "a", "held": true}, {"id": "b", "held": false}]));
        let mut v = json!({"id": "a", "held": false});
        say_held(&mut v, &have);
        assert_eq!(v["held"], true);
        let mut v = json!({"id": "a", "routes": {}});
        say_held(&mut v, &have);
        assert_eq!(v, json!({"id": "a", "routes": {}}));
    }

    #[test]
    fn without_a_ledger_there_is_no_answer_but_no_wrong_one() {
        assert!(!on("test") && height("arctest").is_none() && !caught_up("arctest"));
        assert!(holder("arctest", "tag", "alice").is_err());
        assert!(page("test", &["balances", "x"], "").unwrap().is_err());
        assert!(page("kot", &["balances", "x"], "").is_none() && page("test", &["wallet"], "").is_none());
    }

    #[test]
    fn the_ledger_answers_ordguard_like_chaind() {
        let v = json!({"test-ord": {"height": 7}, "test": {"height": 9}, "arctest-coins": {"height": null}});
        let st = as_chaind("ord_status", "test-ord", &v);
        assert_eq!((st["height"].clone(), st["parts"]["inscriptions"].clone(), st["inscription_index"].clone()), (json!(7), json!(7), json!(true)));
        // noch nichts gelesen
        assert_eq!(as_chaind("ord_status", "arctest-coins", &v)["inscription_index"], json!(false));
        assert_eq!(as_chaind("ord_held", "", &json!({"held": [true, false]})),
            json!([{"indexed": true, "inscriptions": true, "runes": false}, {"indexed": true, "inscriptions": false, "runes": false}]));
        // kein Ledger: ein Ausfall, die Coins gelten als nicht geprueft; fuer andere Ketten ist er nicht zustaendig
        assert!(ord_ask("test", &[("ord_status", json!([]))]).is_err());
        assert_eq!((coin_run("test"), coin_run("arctest"), coin_run("ltc"), coin_run("main")), (Some("test-ord"), Some("arctest-coins"), None, None));
    }
}
