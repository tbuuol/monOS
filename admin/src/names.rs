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
/// So lange gilt "keine Antwort" (Sicherheits-Fix 2026-12-21, A-05: auch ein Fehler wird gemerkt, sonst je Anfrage ein neuer
/// RPC); kurz, damit ein Name nach einem Aussetzer gleich wieder da ist
const RETRY: u64 = 10;

struct Known {
    at: u64,
    /// der Name; ohne Antwort (`sure` = false) der letzte bekannte
    name: Option<String>,
    sure: bool,
}

fn cache() -> &'static Mutex<HashMap<String, Known>> {
    static C: OnceLock<Mutex<HashMap<String, Known>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// Antwortet MoonBrix auf Kotia?
pub fn ready(_app: &App) -> bool {
    crate::mbx::quick("mb_status", json!([])).is_ok()
}

/// Der Name (`name.tld`) des Schluessels hinter `addr` (Adresse irgendeiner bekannten Chain)
pub fn tag_of(_app: &App, addr: &str) -> Option<String> {
    name_of(addr)
}

/// Wie `tag_of`, ohne App (swaps.rs)
pub fn name_of(addr: &str) -> Option<String> {
    match look(addr) {
        Ok(n) | Err(n) => n,
    }
}

/// Der Name eines Schluessels: Ok(None) heisst "hat keinen"; Err heisst "MoonBrix antwortet gerade nicht", darin der letzte
/// bekannte Name (Website-Plan 2026-12-26, K2: ein Aussetzer macht aus niemandem ein neues Konto)
pub fn look(addr: &str) -> Result<Option<String>, Option<String>> {
    let Some(a) = crate::home::home_address(addr) else { return Ok(None) };
    look_with(cache(), a, crate::now(), &|a| crate::mbx::quick("mb_owner", json!([a])).map(|r| r["shown"].as_str().map(String::from)))
}

fn look_with(cache: &Mutex<HashMap<String, Known>>, a: String, now: u64, ask: &dyn Fn(&str) -> Result<Option<String>, String>) -> Result<Option<String>, Option<String>> {
    let said = |k: &Known| if k.sure { Ok(k.name.clone()) } else { Err(k.name.clone()) };
    if let Some(k) = cache.lock().unwrap().get(&a).filter(|k| now < k.at + if k.sure { KEEP } else { RETRY }) {
        return said(k);
    }
    let got = ask(&a);
    let mut c = cache.lock().unwrap();
    if c.len() > 5000 {
        c.clear();
    }
    let k = match got {
        Ok(name) => Known { at: now, name, sure: true },
        Err(_) => Known { at: now, name: c.get(&a).and_then(|k| k.name.clone()), sure: false },
    };
    let r = said(&k);
    c.insert(a, k);
    r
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Schweigt der Knoten, bleibt der letzte Name stehen, und gefragt wird erst nach einer kleinen Pause wieder
    #[test]
    fn silence_is_not_the_same_as_no_name() {
        let c = Mutex::new(HashMap::new());
        let asked = std::cell::Cell::new(0);
        let at = |now: u64, a: Result<Option<&str>, &str>| {
            let a = a.map(|x| x.map(String::from)).map_err(String::from);
            look_with(&c, "K".into(), now, &|_| { asked.set(asked.get() + 1); a.clone() })
        };
        let mono = Some("mono.lwq".to_string());
        assert_eq!(at(1_000, Err("off")), Err(None));
        assert_eq!((at(1_009, Ok(Some("mono.lwq"))), asked.get()), (Err(None), 1), "remembered for a moment");
        assert_eq!((at(1_010, Ok(Some("mono.lwq"))), asked.get()), (Ok(mono.clone()), 2));
        assert_eq!((at(1_069, Err("off")), asked.get()), (Ok(mono.clone()), 2));
        assert_eq!(at(1_070, Err("off")), Err(mono));
        assert_eq!(at(1_080, Ok(None)), Ok(None), "given away in the meantime");
    }
}
