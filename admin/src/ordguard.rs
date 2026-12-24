//! Schutz fuer Ordinals (Nutzer 2026-12-22: "global fuer alles und alle Ketten"): eine Muenze, auf der eine Inscription
//! oder Runes liegen, wird nie als gewoehnliches Geld ausgegeben - nicht beim Senden, nicht bei "All", nicht beim Peg-in
//! nach MWEB, nicht bei Omni, nicht in einer Swap-Sperre. Bewegt wird sie nur im Reiter Ordinals (ord.rs clean_coins).
//!
//! Ein Ort fuer alle: wallets.rs own_coins laesst hier jede Muenze eines eigenen Knotens markieren ("held"), jeder Sender
//! laesst markierte weg (wallets::blocked). Gilt fuer jede Kette, deren chaind einen Ord-Index fuehrt; bekommt eine
//! weitere Kette einen, ist sie ohne Liste hier dabei. Auf tPEP und tARC antwortet unser Ledger (ledger.rs ord_ask). Nur
//! eigene Index-DBs zaehlen: auf geliehenen Ketten gibt es keine Sperre (Nutzer 2026-12-24).
//! Laesst sich eine Muenze nicht pruefen (Index noch nicht so weit, keine Antwort), gilt sie als nicht ausgebbar ("unchecked"), geraten wird nicht.

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Muenzen je Paket an chaind, und wie lange eine Markierung insgesamt fragen darf (der Rest: "unchecked", beim naechsten
/// Mal geht es weiter, geprueft bleibt geprueft)
const BATCH: usize = 500;
const TIME: Duration = Duration::from_secs(10);
/// Ab so vielen Bestaetigungen wird das Ergebnis gemerkt (was auf einem unverbrauchten Ausgang liegt, aendert sich nicht
/// mehr; juengere koennte ein Reorg anders ordnen)
const DEEP: u64 = 6;
const KEEP: usize = 200_000;

/// Knoten: ein Paket Aufrufe -> je Aufruf Ergebnis oder Fehlertext
pub type Ask<'a> = &'a dyn Fn(&[(&str, Value)]) -> Result<Vec<Result<Value, String>>, String>;

#[derive(Debug, PartialEq)]
enum Index {
    /// diese Kette hat keinen Ord-Index
    None,
    /// Inscriptions und Runes gelesen bis zu dieser Hoehe
    At(u64),
    /// es gibt einen, er antwortet gerade nicht (oder ohne Runes)
    Down,
}

fn index(known: bool, ask: Ask) -> Index {
    let r = match ask(&[("ord_status", json!([]))]) {
        Ok(mut v) if v.len() == 1 => v.remove(0),
        _ => return Index::Down,
    };
    match r {
        Ok(s) if s["inscription_index"] == true && s["rune_index"] == true => {
            let part = |k: &str| s["parts"][k].as_u64().unwrap_or(u64::MAX);
            s["height"].as_u64().map_or(Index::Down, |h| Index::At(h.min(part("inscriptions")).min(part("runes"))))
        }
        // chaind ohne Ord kennt die Methode nicht; auf einer Kette mit Ord-Werkzeugen (ord.rs NETS) ist das ein Ausfall
        Err(e) if !known && e.contains("does not answer") => Index::None,
        _ => Index::Down,
    }
}

/// Was auf einem Ausgang liegt (chaind ord_held: nur ja oder nein, auch bei tausenden Inscriptions sofort): "" nichts,
/// sonst der Grund
fn held(o: &Value) -> &'static str {
    match (o["indexed"] == true, o["inscriptions"].as_bool(), o["runes"].as_bool()) {
        (true, Some(false), Some(false)) => "",
        (true, Some(true), Some(false)) => "inscription",
        (true, Some(false), Some(true)) => "runes",
        (true, Some(true), Some(true)) => "inscription and runes",
        _ => "unchecked",
    }
}

/// Eine Kette, deren Ord-Index antworten muss (tut er es nicht, ist das ein Ausfall)
fn known(net: &str) -> bool {
    crate::ord::net(net).is_some() || crate::ledger::coin_run(net).is_some()
}

/// Was auf den gesperrten Coins einer Kette liegen kann, in Worten fuer die Seite
pub fn what(net: &str) -> &'static str {
    match net {
        crate::arc::NET => "a .arcade name",
        _ if crate::ord::net(net).is_some() => "an inscription or runes",
        _ => "an inscription",
    }
}

fn known_coins() -> &'static Mutex<HashMap<String, &'static str>> {
    static K: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    K.get_or_init(Default::default)
}

/// Bestaetigte Muenzen markieren: "held" = "inscription", "runes", "inscription and runes" oder "unchecked"; ohne "held"
/// ist die Muenze frei. Unbestaetigte gibt ohnehin kein Sender aus.
pub fn mark(net: &str, coins: &mut [Value], ask: Ask) {
    mark_with(net, known(net), coins, ask, known_coins());
}

fn mark_with(net: &str, known: bool, coins: &mut [Value], ask: Ask, seen: &Mutex<HashMap<String, &'static str>>) {
    let conf = |c: &Value| c["confirmations"].as_u64().unwrap_or(0);
    if !coins.iter().any(|c| conf(c) > 0) {
        return;
    }
    let top = match index(known, ask) {
        Index::None => return,
        Index::At(h) => Some(h),
        Index::Down => None,
    };
    let key = |c: &Value| format!("{net} {}:{} {}", c["txid"].as_str().unwrap_or(""), c["vout"], c["height"]);
    let mut todo = Vec::new();
    {
        let g = seen.lock().unwrap();
        for (n, c) in coins.iter_mut().enumerate().filter(|(_, c)| conf(c) > 0) {
            match g.get(&key(c)) {
                Some(&"") => {}
                Some(why) => c["held"] = json!(why),
                None => {
                    c["held"] = json!("unchecked");
                    // ein Block, den Ord noch nicht gelesen hat, sagt nichts ueber seine Muenzen
                    if top.is_some_and(|t| c["height"].as_u64().is_some_and(|h| h <= t)) {
                        todo.push(n);
                    }
                }
            }
        }
    }
    let until = Instant::now() + TIME;
    for part in todo.chunks(BATCH) {
        if Instant::now() >= until {
            break;
        }
        let ops: Vec<String> = part.iter().map(|&n| format!("{}:{}", coins[n]["txid"].as_str().unwrap_or(""), coins[n]["vout"])).collect();
        let Ok(mut got) = ask(&[("ord_held", json!([ops]))]) else { break };
        let Some(Ok(Value::Array(got))) = got.pop() else { break };
        if got.len() != part.len() {
            break;
        }
        let mut g = seen.lock().unwrap();
        if g.len() > KEEP {
            g.clear();
        }
        for (&n, r) in part.iter().zip(got) {
            let why = held(&r);
            let c = &mut coins[n];
            if why.is_empty() {
                c.as_object_mut().map(|m| m.remove("held"));
            } else {
                c["held"] = json!(why);
            }
            if why != "unchecked" && conf(c) >= DEEP {
                g.insert(key(c), why);
            }
        }
    }
}

/// Zurueckgehaltene bestaetigte Muenzen: (Anzahl, Summe) mit Inscription oder Runes, (Anzahl, Summe) nicht geprueft
pub fn sums(coins: &[Value]) -> ((usize, u64), (usize, u64)) {
    let (mut h, mut u) = ((0, 0), (0, 0));
    for c in coins {
        if let Some(why) = c["held"].as_str() {
            let x = if why == "unchecked" { &mut u } else { &mut h };
            x.0 += 1;
            x.1 += c["sats"].as_u64().unwrap_or(0);
        }
    }
    (h, u)
}

/// Der Satz fuer eine Fehlermeldung, wenn Muenzen zurueckgehalten werden (sonst leer)
pub fn note(coins: &[Value], net: &str, unit: &str) -> String {
    let ((h, hs), (u, us)) = sums(coins);
    let n = |n: usize| if n == 1 { "1 coin".to_string() } else { format!("{n} coins") };
    let mut s = String::new();
    if h > 0 {
        let tab = if crate::ord::net(net).is_some() { " – move those in the Ordinals tab" } else { "" };
        s += &format!(" Held back: {} ({} {unit}) with {}{tab}.", n(h), crate::fmt_pep(hs), what(net));
    }
    if u > 0 {
        s += &format!(" Not usable right now: {} ({} {unit}) not checked for inscriptions yet – try again in a moment.", n(u), crate::fmt_pep(us));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn coin(n: u8, sats: u64, conf: u64) -> Value {
        json!({"txid": format!("{n:02x}").repeat(32), "vout": 0, "sats": sats, "confirmations": conf, "height": 101 - conf.min(100)})
    }
    fn status(h: u64) -> Value {
        json!({"height": h, "inscription_index": true, "rune_index": true, "parts": {"inscriptions": h, "runes": h, "sats": "off"}})
    }
    fn out(i: bool, r: Value) -> Value {
        json!({"indexed": true, "inscriptions": i, "runes": r})
    }
    fn why(c: &[Value]) -> Vec<Option<&str>> {
        c.iter().map(|c| c["held"].as_str()).collect()
    }

    #[test]
    fn inscriptions_and_runes_are_held_and_deep_answers_kept() {
        let asked = Mutex::new(Vec::new());
        let ask = |calls: &[(&str, Value)]| -> Result<Vec<Result<Value, String>>, String> {
            let (m, p) = &calls[0];
            if *m == "ord_status" {
                return Ok(vec![Ok(status(100))]);
            }
            assert_eq!((*m, calls.len()), ("ord_held", 1));
            Ok(vec![Ok(p[0].as_array().unwrap().iter().map(|o| {
                let o = &o.as_str().unwrap()[..2];
                asked.lock().unwrap().push(o.to_string());
                match o {
                    "01" => out(false, json!(false)),
                    "02" => out(true, json!(false)),
                    "03" => out(false, json!(true)),
                    "04" => out(true, json!(true)),
                    "05" => json!({"indexed": false, "inscriptions": false, "runes": false}),
                    _ => out(false, Value::Null),
                }
            }).collect())])
        };
        let seen = Mutex::new(HashMap::new());
        // 1-6 tief, 7 (Kennung 01) jung, 8 unbestaetigt
        let mut c: Vec<Value> = (1..=6).map(|n| coin(n, 1000, 50)).collect();
        c.push(json!({"txid": "01".repeat(32), "vout": 1, "sats": 5, "confirmations": 2, "height": 99}));
        c.push(coin(8, 7, 0));
        let mut again = c.clone();
        mark_with("x", false, &mut c, &ask, &seen);
        let want = [None, Some("inscription"), Some("runes"), Some("inscription and runes"), Some("unchecked"), Some("unchecked"), None, None];
        assert_eq!(why(&c), want);
        assert_eq!(sums(&c), ((3, 3000), (2, 2000)));
        assert!(note(&c, "ltc", "LTC").contains("LTC) with an inscription or runes – move") && note(&c, "ltc", "LTC").contains("3 coins") && note(&c, "ltc", "LTC").contains("2 coins") && note(&c[..1], "ltc", "LTC").is_empty());
        assert!(note(&c[1..2], "test", "tPEP").ends_with("with an inscription."), "ohne Reiter Ordinals kein Verweis darauf");
        // noch einmal: gefragt wird nur, was jung oder ungeprueft ist
        asked.lock().unwrap().clear();
        mark_with("x", false, &mut again, &ask, &seen);
        assert_eq!(why(&again), want);
        assert_eq!(*asked.lock().unwrap(), ["05", "06", "01"]);
    }

    #[test]
    fn what_cannot_be_checked_is_not_spendable() {
        let mark = |known: bool, st: Result<Value, String>, c: &mut [Value]| {
            let ask = |calls: &[(&str, Value)]| -> Result<Vec<Result<Value, String>>, String> {
                if calls[0].0 == "ord_status" { Ok(vec![st.clone()]) } else { Ok(vec![Ok(json!(vec![out(false, json!(false)); calls[0].1[0].as_array().unwrap().len()]))]) }
            };
            mark_with("x", known, c, &ask, &Mutex::new(HashMap::new()));
        };
        let none = || Err("a shared node does not answer ord_status".to_string());
        // eine Kette ohne Ord-Index: nichts markiert; eine, die einen haben muss: nichts ausgebbar
        let mut c = [coin(1, 10, 3)];
        mark(false, none(), &mut c);
        assert_eq!(why(&c), [None]);
        mark(true, none(), &mut c);
        assert_eq!(why(&c), [Some("unchecked")]);
        // der Knoten antwortet nicht / Ord ohne Runes
        for st in [Err("node off".to_string()), Ok(json!({"height": 100, "inscription_index": true, "rune_index": false}))] {
            let mut c = [coin(1, 10, 3)];
            mark(false, st, &mut c);
            assert_eq!(why(&c), [Some("unchecked")]);
        }
        // Ord steht erst bei Block 97: die Muenze aus Block 98 wartet, die aus 91 ist frei
        let mut c = [coin(1, 10, 3), coin(2, 10, 10)];
        mark(true, Ok(status(97)), &mut c);
        assert_eq!(why(&c), [Some("unchecked"), None]);
        // Runes weiter zurueck als Inscriptions: der kleinere Stand gilt
        let mut st = status(100);
        st["parts"]["runes"] = json!(90);
        let mut c = [coin(2, 10, 10)];
        mark(true, Ok(st), &mut c);
        assert_eq!(why(&c), [Some("unchecked")]);
    }
}
