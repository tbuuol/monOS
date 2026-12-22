//! Wallet-Zugriff fuer eingeschriebene Apps (Stufe E1 der App-Laufzeit): wer schaut eine Seite an, und darf die
//! Seite das wissen?
//!
//! * ZUSTIMMUNG je Konto und App (Karte): das App-Fenster fragt den angemeldeten Nutzer ("App X moechte deine Wallet
//!   sehen"), die Antwort fuehrt der Browser (Plan 2026-12-16) und gibt sie beim Anmelden; die Box haelt sie nur im RAM. Laesst sich
//!   zuruecknehmen. Gaeste haben keine Wallet.
//! * BETRACHTER-TICKET wie bei den Arcades (dogecoin-arcade app.py _viewer_of): die Seite laeuft in einer Sandbox
//!   ohne Ursprung und schickt kein Cookie mit; das Fenster holt (mit Cookie) ein Ticket, gebunden an Konto und Seite,
//!   und rahmt /content/<Seite>?v=<Ticket>. content.rs setzt das Ticket als Seiten-Pass in die Seite (shims/page.js),
//!   ihre Aufrufe an /r/ tragen es als Kopfzeile X-Arcade-Page (wie arcade-v1, nie mehr ueber den Referer).
//!   connect-src erlaubt nur diese Arcade, das Ticket geht nirgends sonst hin. Eine Seite darf v= auch selbst anhaengen. Ein Ticket gilt 12 Stunden und verlaengert sich beim Gebrauch;
//!   gehalten wird nur sha256(Ticket), nur im RAM (ein Neustart der Box trennt offene Seiten).
//!
//! Das Ticket allein oeffnet nichts: /r/wallet (r.rs) prueft bei JEDER Frage die Zustimmung und ob die App noch
//! freigeschaltet ist. Deshalb bekommt jedes angemeldete Fenster sein Ticket schon beim Oeffnen - eine Zustimmung
//! mitten im Spiel wirkt sofort, ohne die Seite neu zu laden, und Zuruecknehmen ebenso.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::{now, sha256, App};

pub const TICKET_SECS: u64 = 12 * 3600;
const MAX_TICKETS: usize = 20_000;
const MAX_GRANTS: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    pub account: String, // Ed25519-Anmeldeschluessel (hex)
    pub address: String, // Adresse des Kontos auf der Kette der App (appchain.rs)
    pub net: &'static str, // die Kette der App
    pub card: String,    // Karte der App (txid)
    pub page: String,    // die gerahmte Seite (txid)
    pub exp: u64,
}

struct Store {
    tickets: HashMap<String, Ticket>, // sha256(Ticket) hex -> Ticket
}

// Nur im RAM (Plan 2026-12-16: keine Nutzerdaten auf der Box): ein Neustart der Box trennt offene App-Seiten
static STORE: Mutex<Option<Store>> = Mutex::new(None);
// Zustimmungen je Konto {Karte: Zeitpunkt}: gefuehrt im Browser, beim Anmelden hierher gegeben, nur im RAM
static CONSENT: Mutex<Option<HashMap<String, HashMap<String, u64>>>> = Mutex::new(None);

fn with_store<R>(_app: &App, f: impl FnOnce(&mut Store) -> R) -> R {
    let mut g = STORE.lock().unwrap();
    let s = g.get_or_insert_with(|| Store { tickets: HashMap::new() });
    f(s)
}

fn hashed(tok: &str) -> String {
    hex::encode(sha256(tok.as_bytes()))
}

/// Ein neues Ticket fuer dieses Konto und diese Seite (Text fuer ?v=)
pub fn mint(app: &App, account: &str, address: &str, net: &'static str, card: &str, page: &str) -> (String, u64) {
    let mut b = [0u8; 18];
    getrandom::getrandom(&mut b).ok();
    let tok = base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, b);
    let exp = now() + TICKET_SECS;
    with_store(app, |s| {
        let t = now();
        s.tickets.retain(|_, x| x.exp > t);
        if s.tickets.len() >= MAX_TICKETS {
            // die aeltesten zuerst weg
            let mut v: Vec<(String, u64)> = s.tickets.iter().map(|(k, x)| (k.clone(), x.exp)).collect();
            v.sort_by_key(|x| x.1);
            for (k, _) in v.into_iter().take(MAX_TICKETS / 10) {
                s.tickets.remove(&k);
            }
        }
        s.tickets.insert(hashed(&tok), Ticket { account: account.into(), address: address.into(), net, card: card.into(), page: page.into(), exp });
    });
    (tok, exp)
}

/// Kann das ein Ticket sein (wie mint sie macht: base64url)? Nur solche kommen in eine Seite (with_pass).
fn ticket_like(tok: &str) -> bool {
    !tok.is_empty() && tok.len() <= 64 && tok.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Das Ticket einer Anfrage: aus der Kopfzeile X-Arcade-Page (der Seiten-Pass, shims/page.js) - die zaehlt nur mit
/// einer Origin-Kopfzeile, wie sie die Aufrufe einer App-Seite tragen ("null" aus der Sandbox) -, sonst aus ?v=,
/// das eine Seite selbst anhaengen darf. Wie arcade-v1 (http.rs page_of) NIE aus dem Referer: den kuerzen Browser
/// (Firefox, Brave) bei Aufrufen aus der Sandbox, und jede Website kann ihn erfinden. Die Seite nennt das Ticket selbst.
pub fn from_request(query: &str, pass: &str, origin: Option<&str>) -> String {
    if !pass.is_empty() && origin.is_some() {
        return pass.trim().to_string();
    }
    query.split('&').find_map(|kv| kv.strip_prefix("v=")).unwrap_or("").to_string()
}

/// Die reine Pruefung: gibt es das Ticket, und ist es nicht abgelaufen? (Fuer eine Seite gilt es durch t.page.)
pub fn check(tickets: &HashMap<String, Ticket>, ticket: &str, t: u64) -> Option<Ticket> {
    if !ticket_like(ticket) {
        return None;
    }
    let held = tickets.get(&hashed(ticket))?;
    if held.exp <= t {
        return None;
    }
    Some(held.clone())
}

/// Wer schaut diese Seite an? Verlaengert das Ticket, wenn es zur Haelfte verbraucht ist.
pub fn viewer_of(app: &App, query: &str, pass: &str, origin: Option<&str>) -> Option<Ticket> {
    let tok = from_request(query, pass, origin);
    with_store(app, |s| {
        let t = now();
        let held = check(&s.tickets, &tok, t)?;
        if held.exp - t < TICKET_SECS / 2 {
            if let Some(x) = s.tickets.get_mut(&hashed(&tok)) {
                x.exp = t + TICKET_SECS;
            }
        }
        Some(held)
    })
}

/// Gilt dieses Ticket fuer diese Seite (txid)? Nur dann bekommt die Seite es als Pass (content.rs).
pub fn ticket_for_page(app: &App, ticket: &str, page: &str) -> bool {
    // ein Gast: die Seite nennt sich selbst (appchain.rs), das ist kein Geheimnis
    ticket == page || with_store(app, |s| check(&s.tickets, ticket, now()).is_some_and(|t| t.page == page))
}

/// Eine HTML-Seite mit ihrem Pass: das Skript shims/page.js gleich nach dem <!doctype ...> (sonst ganz vorn), damit
/// es vor jedem Skript der Seite laeuft (wie arcade-v1 http.rs with_pass)
pub fn with_pass(html: &[u8], pass: &str) -> Vec<u8> {
    if !ticket_like(pass) {
        return html.to_vec();
    }
    let script = format!("<script>{}</script>", include_str!("../web/shims/page.js").replace("__PASS__", pass));
    let head = &html[..html.len().min(512)];
    let lower: Vec<u8> = head.to_ascii_lowercase();
    let skip = lower.iter().position(|c| !c.is_ascii_whitespace() && *c != 0xef && *c != 0xbb && *c != 0xbf).unwrap_or(0);
    let at = if lower[skip..].starts_with(b"<!doctype") {
        lower[skip..].iter().position(|&c| c == b'>').map(|i| skip + i + 1).unwrap_or(0)
    } else {
        0
    };
    let mut out = Vec::with_capacity(html.len() + script.len());
    out.extend_from_slice(&html[..at]);
    out.extend_from_slice(script.as_bytes());
    out.extend_from_slice(&html[at..]);
    out
}

// ------------------------------------------------------------------ Zustimmungen (nur RAM, die Liste fuehrt der Browser)

fn with_consent<R>(f: impl FnOnce(&mut HashMap<String, HashMap<String, u64>>) -> R) -> R {
    let mut g = CONSENT.lock().unwrap();
    f(g.get_or_insert_with(HashMap::new))
}

/// Darf diese App (Karte) die Wallet dieses Kontos sehen?
pub fn wallet_allowed(_app: &App, account: &str, card: &str) -> bool {
    with_consent(|m| m.get(account).is_some_and(|c| c.contains_key(card)))
}

/// Zustimmung geben (on) oder zuruecknehmen
pub fn set_wallet(_app: &App, account: &str, card: &str, on: bool) -> Result<(), String> {
    with_consent(|m| {
        let mine = m.entry(account.to_string()).or_default();
        if on {
            if mine.len() >= MAX_GRANTS && !mine.contains_key(card) {
                return Err("too many apps with wallet access".to_string());
            }
            mine.insert(card.to_string(), now());
        } else {
            mine.remove(card);
        }
        if mine.is_empty() {
            m.remove(account);
        }
        Ok(())
    })
}

/// Beim Anmelden: die Zustimmungen, die der Browser fuer dieses Konto fuehrt ({Karte: Zeitpunkt}); ersetzt die alten
pub fn set_all(account: &str, given: &Value) {
    let list: HashMap<String, u64> = given
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| k.len() == 64 && k.bytes().all(|c| c.is_ascii_hexdigit()))
                .take(MAX_GRANTS)
                .map(|(k, t)| (k.to_ascii_lowercase(), t.as_u64().unwrap_or_else(now)))
                .collect()
        })
        .unwrap_or_default();
    with_consent(|m| {
        if list.is_empty() {
            m.remove(account);
        } else {
            m.insert(account.to_string(), list);
        }
    });
}

/// Alle Apps, denen dieses Konto die Wallet zeigt: {Karte: Zeitpunkt}
pub fn wallet_list(_app: &App, account: &str) -> Value {
    with_consent(|m| {
        let o: serde_json::Map<String, Value> = m.get(account).map(|c| c.iter().map(|(k, t)| (k.clone(), json!(t))).collect()).unwrap_or_default();
        Value::Object(o)
    })
}

/// Die freigeschaltete App zu einer Karte, wie die Nutzer sie sehen (apps.rs public_list): (Name, Seite)
pub fn enabled_app(app: &App, card: &str) -> Option<(String, String)> {
    let list = crate::apps::public_list(app);
    let a = list["apps"].as_array()?.iter().find(|a| a["card"] == card)?.clone();
    Some((a["name"].as_str().unwrap_or("").to_string(), a["page"].as_str()?.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = "aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11";

    fn store(tok: &str, exp: u64) -> HashMap<String, Ticket> {
        let mut m = HashMap::new();
        m.insert(hashed(tok), Ticket { account: "pk".into(), address: "nAddr".into(), net: "test", card: "card".into(), page: PAGE.into(), exp });
        m
    }

    #[test]
    fn ticket_from_pass_header_or_query() {
        assert_eq!(from_request("v=abc&x=1", "", None), "abc");
        // der Pass zaehlt nur mit Origin (Aufruf einer App-Seite, aus der Sandbox "null")
        assert_eq!(from_request("", "pp", Some("null")), "pp");
        assert_eq!(from_request("v=q", "pp", Some("null")), "pp");
        assert_eq!(from_request("", "pp", None), "");
        assert_eq!(from_request("v=q", "pp", None), "q");
        assert_eq!(from_request("", "", Some("null")), "");
    }

    #[test]
    fn ticket_check() {
        let m = store("good", 1000);
        assert_eq!(check(&m, "good", 999).map(|t| t.address), Some("nAddr".into()));
        assert!(check(&m, "good", 1000).is_none()); // abgelaufen
        assert!(check(&m, "bad", 1).is_none()); // unbekannt
        assert!(check(&m, "", 1).is_none());
        assert!(check(&m, &"g".repeat(65), 1).is_none());
        assert!(check(&m, "go'od", 1).is_none());
    }

    #[test]
    fn the_pass_goes_first_after_the_doctype() {
        let s = String::from_utf8(with_pass(b"<!DOCTYPE html>\n<html><script>x()</script>", "Ab-_9")).unwrap();
        assert!(s.starts_with("<!DOCTYPE html><script>"));
        assert!(s.contains("var pass = 'Ab-_9'"));
        assert!(s.find("X-Arcade-Page").unwrap() < s.find("x()").unwrap());
        let s = String::from_utf8(with_pass(b"<html>hi", "t")).unwrap();
        assert!(s.starts_with("<script>") && s.ends_with("<html>hi"));
        let s = String::from_utf8(with_pass(b"\xef\xbb\xbf  <!doctype html><p>", "t")).unwrap();
        assert!(s.starts_with("\u{feff}  <!doctype html><script>"));
        // nichts, was kein Ticket sein kann, kommt in die Seite
        assert_eq!(with_pass(b"<p>", "a'b"), b"<p>".to_vec());
        assert_eq!(with_pass(b"<p>", ""), b"<p>".to_vec());
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;

    #[test]
    fn consents_come_from_the_browser_and_stay_in_ram() {
        let (acct, card) = ("ab".repeat(32), "cd".repeat(32));
        set_all(&acct, &json!({ card.clone(): 5, "not-a-card": 1 }));
        assert!(with_consent(|m| m[&acct].contains_key(&card) && m[&acct].len() == 1));
        set_all(&acct, &json!({}));
        assert!(with_consent(|m| !m.contains_key(&acct)));
    }
}
