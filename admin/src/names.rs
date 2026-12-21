//! Namen kommen aus MoonBrix auf Kotia, der Heimat (Plan S4, Nutzer 2026-12-19): ein Name ist eine IP `name.tld`
//! (ohne IP-Namen `1.2.3.4.tld`). Die @names auf ARCADE sind weg.
//!
//! * Der Name einer Adresse ist der ihrer IP, die sie am laengsten haelt (ab Besitz, nicht ab Claim): chaind kotia
//!   `mb_owner` -> "shown". Ein Schluessel = eine Person: gefragt wird mit der Kotia-Form der Adresse (home.rs norm).
//! * Wer einen Namen haelt: `mb_ip`.
//! Antworten werden 60 s gemerkt (Listen fragen viele Adressen).

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

use crate::App;

const KEEP: u64 = 60;

fn cache() -> &'static Mutex<HashMap<String, (u64, Option<String>)>> {
    static C: OnceLock<Mutex<HashMap<String, (u64, Option<String>)>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Antwortet MoonBrix auf Kotia?
pub fn ready(_app: &App) -> bool {
    crate::mbx::call("mb_status", json!([])).is_ok()
}

/// Bis zu welchem Block MoonBrix gelesen hat
pub fn height(_app: &App) -> u64 {
    crate::mbx::call("mb_status", json!([])).ok().and_then(|v| v["height"].as_u64()).unwrap_or(0)
}

/// Der Name (`name.tld`) des Schluessels hinter `addr` (Adresse irgendeiner bekannten Chain)
pub fn tag_of(_app: &App, addr: &str) -> Option<String> {
    name_of(addr)
}

/// Wie `tag_of`, ohne App (swaps.rs)
pub fn name_of(addr: &str) -> Option<String> {
    let a = crate::home::home_address(addr)?;
    let now = crate::now();
    if let Some((at, v)) = cache().lock().unwrap().get(&a) {
        if now < at + KEEP {
            return v.clone();
        }
    }
    // Sicherheits-Fix 2026-12-21 (A-05): auch ein Fehler wird KEEP Sekunden gemerkt (sonst je Anfrage ein neuer RPC)
    let v = crate::mbx::call("mb_owner", json!([a.clone()])).ok().and_then(|r| r["shown"].as_str().map(String::from));
    let mut c = cache().lock().unwrap();
    if c.len() > 5000 {
        c.clear();
    }
    c.insert(a, (now, v.clone()));
    v
}

/// Wo ein Name gehalten wird
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    /// die Kotia-Adresse des Besitzers
    pub address: String,
    /// seit welchem Block er sie haelt
    pub height: u64,
}

/// Wer `name.tld` haelt
pub fn holder(_app: &App, name: &str) -> Option<Holder> {
    let (ip, tld) = crate::wallets::name_parts(name.trim())?;
    let v = crate::mbx::call("mb_ip", json!([tld, ip])).ok()?;
    Some(Holder { address: v["owner"].as_str()?.to_string(), height: v["since"][0].as_u64().unwrap_or(0) })
}

/// Namen vieler Adressen (Listen): fragt je Adresse einmal (gemerkt)
pub struct Names<'a>(&'a App);

impl Names<'_> {
    pub fn get(&self, addr: &str) -> Option<String> {
        tag_of(self.0, addr)
    }
}

pub fn all_by_addr(app: &App) -> Names<'_> {
    Names(app)
}

/// Stand fuer die Seiten (Admin-Status)
pub fn status(_app: &App) -> Value {
    match crate::mbx::call("mb_status", json!([])) {
        Ok(v) => json!({"chain": crate::mbx::NET, "height": v["height"], "activation": v["activation"], "ready": true}),
        Err(e) => json!({"chain": crate::mbx::NET, "ready": false, "error": e}),
    }
}
