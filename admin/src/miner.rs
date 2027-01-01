//! Der Miner der Box (Reiter "Miner"). Der Admin schaltet nicht selbst (er laeuft nicht als root): er schreibt nur
//! - `miner.on`, den Schalter, mit der boot_id dieses Systemstarts: nach einem Reboot passt sie nicht mehr, der Miner ist aus;
//! - `miner.json`, die Auswahl (Nutzer 2026-12-31): Hauptziel, Merge-Mining an/aus, welche Coins mitfahren. Sie bleibt.
//! Ein Waechter als root (miner/switch.sh) startet und stoppt den Miner danach, nimmt nur Werte aus denselben festen Listen und
//! schreibt den Stand nach /state/web/monitor/miner.json, den auch die Monitor-Seite zeigt. Zur Wahl steht nur, was die Box an
//! Ketten hat oder leiht. Die Auszahlungsadressen liegen beim Miner (root), hier werden sie nur gezeigt.

use serde_json::{json, Value};
use std::path::Path;

const STATUS: &str = "/state/web/monitor/miner.json";
/// die Auszahlungsadressen, vom Waechter abgelegt: je Zeile "kette adresse"
const PAY: &str = "/run/monos/miner-pay";
/// Hauptziele: (Name beim Miner, Kette im Admin, Anzeige)
const MAINS: [(&str, &str, &str); 3] = [("kot", "kot", "Kotia"), ("ltctest", "ltctest", "Litecoin Testnet"), ("ltcmain", "ltc", "Litecoin")];
/// Mitfahrer, in der Reihenfolge, in der sie gespeichert und unterschrieben werden
const COINS: [(&str, &str, &str); 3] = [("tpep", "test", "Pepecoin Testnet"), ("pep", "main", "Pepecoin"), ("doge", "doge", "Dogecoin")];
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";
/// so alt darf der Stand des Waechters hoechstens sein (Sekunden), sonst laeuft er nicht
const FRESH: u64 = 30;

fn boot_id() -> String {
    std::fs::read_to_string(BOOT_ID).unwrap_or_default().trim().to_string()
}

/// Der signierte Text: wie die Apps, mit "miner on" oder "miner off"
pub fn message(node: &str, nonce: &str, on: bool) -> String {
    format!("monos-miner\n{node}\n{nonce}\nminer {}", if on { "on" } else { "off" })
}

/// Die Auswahl des Betreibers
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    main: &'static str,
    merge: bool,
    coins: Vec<&'static str>,
}

impl Default for Choice {
    /// ohne Datei: wie bis Ende 2026
    fn default() -> Choice {
        Choice { main: "ltctest", merge: true, coins: COINS.iter().map(|c| c.0).collect() }
    }
}

impl Choice {
    /// {main, merge, coins: [..]}; None: etwas fehlt, steht nicht in den Listen oder doppelt da
    pub fn read(v: &Value) -> Option<Choice> {
        let main = MAINS.iter().find(|m| v["main"] == m.0)?.0;
        let asked: Vec<&str> = v["coins"].as_array()?.iter().map(Value::as_str).collect::<Option<_>>()?;
        let coins: Vec<&'static str> = COINS.iter().map(|c| c.0).filter(|c| asked.contains(c)).collect();
        (coins.len() == asked.len()).then_some(Choice { main, merge: v["merge"].as_bool()?, coins })
    }

    /// Die Zeile, die der Waechter liest (miner/wahl.sh): genau diese Form
    fn line(&self) -> String {
        let coins: Vec<String> = self.coins.iter().map(|c| format!("\"{c}\"")).collect();
        format!("{{\"main\":\"{}\",\"merge\":{},\"coins\":[{}]}}", self.main, self.merge, coins.join(","))
    }

    /// Der signierte Text
    pub fn message(&self, node: &str, nonce: &str) -> String {
        let coins = if self.coins.is_empty() { "-".to_string() } else { self.coins.join(",") };
        format!("monos-miner\n{node}\n{nonce}\nmain {}\nmerge {}\ncoins {coins}", self.main, if self.merge { "on" } else { "off" })
    }

    fn load(file: &Path) -> Choice {
        std::fs::read_to_string(file).ok().and_then(|s| serde_json::from_str(&s).ok()).and_then(|v| Choice::read(&v)).unwrap_or_default()
    }

    /// Warum diese Auswahl nicht geht: eine Kette fehlt hier, oder das Hauptziel hat keine Auszahlungsadresse
    fn refused(&self, have: &dyn Fn(&str) -> bool, pay: &[(String, String)]) -> Option<String> {
        let m = MAINS.iter().find(|m| m.0 == self.main)?;
        if !have(m.1) {
            return Some("Diese Kette läuft hier nicht".into());
        }
        if address(pay, self.main).is_none() {
            return Some("Für dieses Hauptziel ist keine Auszahlungsadresse hinterlegt".into());
        }
        let gone = COINS.iter().any(|c| self.coins.contains(&c.0) && !have(c.1));
        gone.then(|| "Ein gewählter Coin wird hier weder betrieben noch geliehen".into())
    }
}

/// Hat die Box diese Kette, selbst oder geliehen?
fn have(net: &str) -> bool {
    crate::share::own_nets().iter().any(|n| n == net) || crate::borrow::is_on(net)
}

fn pays(text: &str) -> Vec<(String, String)> {
    text.lines().filter_map(|l| l.split_once(' ')).filter(|(_, a)| a.len() <= 90 && a.bytes().all(|b| b.is_ascii_alphanumeric())).map(|(k, a)| (k.into(), a.into())).collect()
}

fn address<'a>(pay: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pay.iter().find(|p| p.0 == key).map(|p| &p.1[..])
}

fn replace(file: &Path, text: &str) -> Result<(), String> {
    let tmp = file.with_extension("new");
    std::fs::write(&tmp, text).and_then(|_| std::fs::rename(&tmp, file)).map_err(|e| e.to_string())
}

fn switch_on(file: &Path, boot: &str) -> bool {
    !boot.is_empty() && std::fs::read_to_string(file).is_ok_and(|s| s.trim() == boot)
}

fn write_switch(file: &Path, on: bool, boot: &str) -> Result<(), String> {
    if on {
        if boot.is_empty() {
            return Err("boot_id nicht lesbar".into());
        }
        replace(file, &format!("{boot}\n"))
    } else {
        match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
            _ => Ok(()),
        }
    }
}

fn view(file: &Path, status: &Path, boot: &str, now: u64) -> Value {
    let st: Value = std::fs::read_to_string(status).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null);
    let fresh = st["t"].as_u64().is_some_and(|t| t + FRESH >= now);
    json!({
        "switch": switch_on(file, boot),
        "watcher": fresh,
        "running": fresh && st["running"] == true,
        "miner": if fresh { st["miner"].clone() } else { Value::Null },
    })
}

pub fn status(state: &Path) -> Value {
    let mut v = view(&state.join("miner.on"), Path::new(STATUS), &boot_id(), crate::now());
    let (c, pay) = (Choice::load(&state.join("miner.json")), pays(&std::fs::read_to_string(PAY).unwrap_or_default()));
    let list = |l: &[(&str, &str, &str)]| -> Vec<Value> { l.iter().map(|(k, net, name)| json!({"key": k, "name": name, "have": have(net), "pay": address(&pay, k)})).collect() };
    v["choice"] = json!({"main": c.main, "merge": c.merge, "coins": c.coins});
    v["mains"] = json!(list(&MAINS));
    v["coins"] = json!(list(&COINS));
    v
}

/// Die Auswahl speichern; einen laufenden Miner startet der Waechter damit neu
pub fn choose(state: &Path, c: &Choice) -> Result<Value, String> {
    let pay = pays(&std::fs::read_to_string(PAY).unwrap_or_default());
    if let Some(why) = c.refused(&have, &pay) {
        return Err(why);
    }
    replace(&state.join("miner.json"), &format!("{}\n", c.line()))?;
    Ok(status(state))
}

pub fn set(state: &Path, on: bool) -> Result<Value, String> {
    write_switch(&state.join("miner.on"), on, &boot_id())?;
    Ok(status(state))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_holds_only_for_this_boot() {
        let d = std::env::temp_dir().join(format!("miner-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (f, s) = (d.join("miner.on"), d.join("miner.json"));
        assert!(!switch_on(&f, "b1"));
        write_switch(&f, true, "b1").unwrap();
        assert!(switch_on(&f, "b1"));
        assert!(!switch_on(&f, "b2"), "after a reboot the switch is off");
        assert!(write_switch(&f, true, "").is_err());
        write_switch(&f, false, "b1").unwrap();
        write_switch(&f, false, "b1").unwrap();
        assert!(!switch_on(&f, "b1"));
        // Stand des Waechters: nur frisch gilt er
        std::fs::write(&s, r#"{"on":true,"running":true,"t":1000,"miner":{"rate":21000}}"#).unwrap();
        let v = view(&f, &s, "b1", 1010);
        assert_eq!((v["watcher"].clone(), v["running"].clone(), v["miner"]["rate"].clone()), (json!(true), json!(true), json!(21000)));
        let v = view(&f, &s, "b1", 1031);
        assert_eq!((v["watcher"].clone(), v["running"].clone(), v["miner"].clone()), (json!(false), json!(false), Value::Null));
        assert_eq!(message("n", "x", true), "monos-miner\nn\nx\nminer on");
        std::fs::remove_dir_all(&d).ok();
    }

    #[test]
    fn the_choice_takes_only_what_is_in_the_lists() {
        let read = |v: Value| Choice::read(&v);
        let c = read(json!({"main": "ltcmain", "merge": true, "coins": ["doge", "tpep"]})).unwrap();
        assert_eq!(c.line(), r#"{"main":"ltcmain","merge":true,"coins":["tpep","doge"]}"#);
        assert_eq!(c.message("n", "x"), "monos-miner\nn\nx\nmain ltcmain\nmerge on\ncoins tpep,doge");
        let none = read(json!({"main": "kot", "merge": false, "coins": []})).unwrap();
        assert_eq!(none.line(), r#"{"main":"kot","merge":false,"coins":[]}"#);
        assert_eq!(none.message("n", "x"), "monos-miner\nn\nx\nmain kot\nmerge off\ncoins -");
        for bad in [
            json!({"main": "btc", "merge": true, "coins": []}),
            json!({"main": "kot", "merge": "on", "coins": []}),
            json!({"main": "kot", "merge": true}),
            json!({"main": "ltctest", "merge": true, "coins": ["flop"]}),
            json!({"main": "ltctest", "merge": true, "coins": ["pep", "pep"]}),
            json!({"main": "ltctest", "merge": true, "coins": [1]}),
            json!({}),
        ] {
            assert!(read(bad.clone()).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_choice_stays_and_needs_its_chains_and_an_address() {
        let f = std::env::temp_dir().join(format!("miner-choice-{}.json", std::process::id()));
        std::fs::remove_file(&f).ok();
        assert_eq!(Choice::load(&f), Choice::default());
        let c = Choice { main: "kot", merge: false, coins: vec!["pep"] };
        replace(&f, &c.line()).unwrap();
        assert_eq!(Choice::load(&f), c);
        std::fs::remove_file(&f).ok();
        let pay = pays("kot Kaddr\nltctest Qaddr\npep P$(x)\n\nkaputt");
        assert_eq!(pay, [("kot".to_string(), "Kaddr".to_string()), ("ltctest".into(), "Qaddr".into())]);
        assert_eq!(c.refused(&|_| true, &pay), None);
        assert!(c.refused(&|n| n != "main", &pay).unwrap().contains("Coin"));
        assert!(c.refused(&|n| n != "kot", &pay).unwrap().contains("Kette"));
        assert!(Choice { main: "ltcmain", ..c }.refused(&|_| true, &pay).unwrap().contains("Auszahlungsadresse"));
    }
}
