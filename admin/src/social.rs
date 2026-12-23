//! Der oeffentliche Feed und die Regungen fuer App-Fenster (arcade.feed, arcade.social; Plan v1-apps-ledger Schritt 6,
//! arcade-v1 appwindow.js feed/social, feedsvc.rs, asocial.rs). Gelesen wird aus dem eigenen Ledger (arcledger feed.rs),
//! beide Ketten zusammen; geschrieben wird auf ARCADE.
//!
//! Lesen darf jede eingeschaltete App, auch ohne Anmeldung. Schreiben ist eine Bitte wie jede andere (sendreq.rs): die
//! Box baut, das Fenster zeigt die Karte, der Browser signiert. Stummgeschaltete stehen im Browser, nicht hier.

use std::collections::HashMap;
use std::sync::Mutex;

use base64::Engine;
use serde_json::{json, Value};

use crate::viewer::Ticket;
use crate::{appchain, arc::NET, ledger, App};

type Out = Result<Value, (u16, String)>;

const READS: &[&str] = &["feed", "feed_channels", "feed_file", "feed_follows", "a_reactions", "a_replies"];
const WRITES: &[&str] = &["post", "act", "follow", "a_react", "a_reply", "a_tip", "a_follow"];
/// So viele gefundene Autoren bleiben gemerkt (die Eingaenge einer Transaktion aendern sich nie)
const KNOWN: usize = 5_000;
/// So viele unbekannte Autoren sucht eine Frage hoechstens
const LOOKUPS: usize = 10;

/// `me`: die ARCADE-Adresse dieser Anmeldung, wenn es eine gibt
pub fn read(app: &App, me: Option<&str>, name: &str, mut a: Value) -> Out {
    if name == "me" {
        // Adresse, @name und Guthaben auf ARCADE; ein Gast hat keine
        return match me {
            Some(a) => crate::arclayer::me(app, a).map(|v| json!({"address": a, "tag": v["tag"].as_str().unwrap_or(""), "balance": v["error"].is_null().then(|| v["confirmed"].as_u64().unwrap_or(0) + v["unconfirmed"].as_u64().unwrap_or(0))})),
            None => Ok(json!({"address": "", "tag": "", "balance": null})),
        };
    }
    if !READS.contains(&name) {
        return Err((404, "the feed has no such read".into()));
    }
    if !a.is_object() {
        return Err((400, "args must be a JSON object".into()));
    }
    a["me"] = json!(me);
    if name == "feed_follows" && a["who"].as_str().unwrap_or("").is_empty() {
        a["who"] = json!(me.ok_or((401, "sign in first".to_string()))?);
    }
    let mut v = ledger::explore(NET, name, &a).map_err(|e| (400, e))?;
    match name {
        "feed_file" => {
            let b = v["hex"].as_str().and_then(|h| hex::decode(h).ok()).unwrap_or_default();
            v = json!({"name": v["name"], "type": v["type"], "data": base64::engine::general_purpose::STANDARD.encode(b)});
        }
        "a_reactions" => {
            let mut left = LOOKUPS;
            for t in v["targets"].as_array_mut().into_iter().flatten() {
                let who = author_of(t["chain"].as_str().unwrap_or(""), t["txid"].as_str().unwrap_or(""), &mut left);
                let mut sum = 0;
                for r in t["tips"]["to"].as_array_mut().into_iter().flatten() {
                    let is = who.is_some() && r["address"].as_str() == who.as_deref();
                    sum += if is { r["sats"].as_u64().unwrap_or(0) } else { 0 };
                    r["author"] = json!(is);
                }
                t["tips"]["to_author"] = json!(sum);
                t["author"] = who.map_or(Value::Null, |a| json!({"address": a}));
            }
        }
        _ => {}
    }
    Ok(v)
}

/// Wer eine Transaktion geschrieben hat: der Schluessel ihres ersten Eingangs, als ARCADE-Adresse (v1 asocial.rs author_of)
fn author_of(chain: &str, txid: &str, left: &mut usize) -> Option<String> {
    static A: Mutex<Option<HashMap<(String, String), (Option<String>, u64)>>> = Mutex::new(None);
    let k = (chain.to_string(), txid.to_string());
    // gefunden gilt fuer immer, nicht gefunden zehn Minuten
    if let Some((a, _)) = A.lock().unwrap().get_or_insert_with(HashMap::new).get(&k).filter(|x| x.0.is_some() || x.1 + 600 > crate::now()) {
        return a.clone();
    }
    *left = left.checked_sub(1)?;
    let a = crate::explorer::first_key(chain, txid).map(|k| appchain::address(NET, &k));
    let mut g = A.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() >= KNOWN {
        m.clear();
    }
    m.insert(k, (a.clone(), crate::now()));
    a
}

/// Eine Bitte der App zu schreiben. `t`: Konto, App und die ARCADE-Adresse des Kontos
pub fn write(app: &App, t: &Ticket, op: &str, mut a: Value) -> (u16, Value) {
    if !WRITES.contains(&op) || !a.is_object() {
        return (404, json!({"error": "the feed has no such write"}));
    }
    if op == "post" && !a["file"].is_null() {
        // die Seite schickt base64 wie bei arcade-v1, der Ledger liest hex
        let Ok(b) = base64::engine::general_purpose::STANDARD.decode(a["file"]["data"].as_str().unwrap_or("")) else {
            return (400, json!({"error": "the file is unreadable: not base64"}));
        };
        a["file"] = json!({"name": a["file"]["name"], "type": a["file"]["type"], "hex": hex::encode(b)});
    }
    if op == "a_tip" && a["to"].as_str().unwrap_or("").is_empty() {
        a["to"] = json!(author_of(a["chain"].as_str().unwrap_or(""), a["txid"].as_str().unwrap_or(""), &mut 1));
    }
    crate::sendreq::file_plan(app, t, "social", op, a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_reaches_only_the_feed() {
        assert!(READS.iter().all(|r| !WRITES.contains(r)));
        // Profil und Name schreibt nur die Seite selbst, nie eine App
        assert!(["a_profile", "name", "announce", "token", "repo", "claim"].iter().all(|w| !WRITES.contains(w)));
    }
}
