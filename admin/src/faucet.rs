//! Faucet (Nutzer 2026-12-22, Test-Coins 2026-12-30): die Seite fragt hier, gezahlt wird im eigenen Programm kotfaucet
//! (chaind chains/kot/src/faucet.rs: je Coin ein Topf mit eigenem Schluessel: 1 KOT, 0,1 tLTC, 100 tPEP, danach 24 h Sperre
//! fuer Konto, Adresse UND Netz; KOT fuellt sich taeglich auf). Hier entsteht nur die Anfrage: Konto = die bei der Anmeldung
//! bewiesene Kotia-Adresse der Sitzung (nie eine Angabe der Seite; KOT geht genau dorthin), Netz = net_key der Verbindung,
//! dazu Uhrzeit, Einmal-Salz und HMAC-SHA256 mit dem gemeinsamen Schluessel. Bei tLTC und tPEP nennt die Seite die Adresse.
//!
//! tARC zahlt nicht diese Box: das Arcade-Netzwerk fuellt die Adresse eines angemeldeten Nutzers auf 0,05 tARC auf (v1
//! arcfaucet.rs). Diese Arcade bittet darum (meshd unterschreibt und verteilt den Satz), eine andere zahlt, wenn sie etwas
//! uebrig hat. Gebeten wird einmal in 24 h je Konto, Adresse und Netz; gemerkt werden davon nur HMACs.
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const SOCK: &str = "/run/kotfaucet/sock";
/// Die Kette der Arcade-Ebene: ihr Faucet ist das Netzwerk
const ARC: &str = "arctest";
/// Bis dahin fuellen die anderen Arcades auf (v1 arcfaucet.rs TARGET)
const TARGET: u64 = 5_000_000;
const DAY: u64 = 86_400;
/// So viele Bitten am Tag: eine zahlende Arcade nimmt von einer fragenden hoechstens 200 an (v1 PER_ASKER)
const ASKS: usize = 200;

/// HMAC-SHA256 (RFC 2104)
fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut a: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    a.extend_from_slice(msg);
    let mut b: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    b.extend_from_slice(&sha256(&a));
    sha256(&b).to_vec()
}

/// Derselbe Text wie in kotfaucet (signed_text)
fn signed_text(chain: &str, op: &str, who: &str, to: &str, net: &str, time: u64, salt: &str) -> String {
    format!("kotfaucet 2\n{chain}\n{op}\n{who}\n{to}\n{net}\n{time}\n{salt}")
}

fn off(e: String) -> String {
    log(&format!("Faucet: {e}"));
    "The faucet is not reachable right now.".to_string()
}

fn web_key(app: &App) -> Result<Vec<u8>, String> {
    let key = std::fs::read_to_string(app.cfg.state.join("faucet.key")).map_err(|e| off(format!("faucet.key: {e}")))?;
    hex::decode(key.trim()).ok().filter(|k| k.len() >= 32).ok_or_else(|| off("faucet.key: kein Schluessel".into()))
}

/// `op`: "status" oder "claim"; `who`: die bewiesene Kotia-Adresse, `to`: wohin (bei KOT immer `who`). Err: das Faucet
/// ist nicht erreichbar oder nicht eingerichtet.
pub fn ask(app: &App, chain: &str, op: &str, who: &str, to: &str, net: &str) -> Result<Value, String> {
    let to = if chain == "kot" { who } else { to };
    if chain == ARC {
        return network(app, op == "claim", who, to, net);
    }
    let key = web_key(app)?;
    let mut salt = [0u8; 32];
    getrandom::getrandom(&mut salt).map_err(|e| off(e.to_string()))?;
    let (salt, time) = (hex::encode(salt), now());
    let mac = hex::encode(hmac(&key, signed_text(chain, op, who, to, net, time, &salt).as_bytes()));
    let req = json!({"chain": chain, "op": op, "who": who, "to": to, "net": net, "time": time, "salt": salt, "mac": mac});
    let s = UnixStream::connect(SOCK).map_err(|e| off(e.to_string()))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    (&s).write_all(format!("{req}\n").as_bytes()).map_err(|e| off(e.to_string()))?;
    let mut line = String::new();
    BufReader::new((&s).take(64 * 1024)).read_line(&mut line).map_err(|e| off(e.to_string()))?;
    serde_json::from_str(&line).map_err(|e| off(e.to_string()))
}

/// Fuer den Reiter "Faucet" der Admin-Seite (Nutzer 2026-12-30): Adressen und Kontostaende der drei Toepfe, dazu wie oft
/// heute das Arcade-Netzwerk um tARC gebeten wurde
pub fn overview(app: &App) -> Value {
    let pots: Vec<Value> = [("kot", "KOT", "Kotia"), ("ltctest", "tLTC", "Litecoin Testnet"), ("test", "tPEP", "Pepecoin Testnet")].iter().map(|(chain, unit, name)| {
        let mut v = match ask(app, chain, "info", "", "", "") {
            // ein Topf ohne Schluessel, oder das Programm kennt ihn noch nicht
            Ok(v) if v["address"].is_string() => v,
            Ok(v) => json!({"off": true, "error": v["error"]}),
            Err(_) => json!({"error": "Das Faucet-Programm antwortet nicht."}),
        };
        (v["chain"], v["unit"], v["name"]) = (json!(chain), json!(unit), json!(name));
        v
    }).collect();
    let mut a = std::fs::read(app.cfg.state.join("arcfaucet.json")).ok().and_then(|b| Asked::read(&b)).unwrap_or_default();
    a.tidy(now());
    json!({"pots": pots, "network": {"unit": "tARC", "target": TARGET, "asks": a.asks.len(), "most": ASKS}})
}

// ------------------------------------------------------------------ tARC: das Arcade-Netzwerk

/// Worum heute schon gebeten wurde: HMAC von Konto, Adresse, Netz -> wann; und die Zeiten aller Bitten
#[derive(Default)]
struct Asked {
    locks: std::collections::HashMap<String, u64>,
    asks: Vec<u64>,
}

impl Asked {
    /// Eine Datei, die sich nicht lesen laesst, oeffnet das Faucet nicht
    fn read(b: &[u8]) -> Option<Asked> {
        let v: Value = serde_json::from_slice(b).ok()?;
        Some(Asked {
            locks: v["locks"].as_object()?.iter().map(|(k, at)| Some((k.clone(), at.as_u64()?))).collect::<Option<_>>()?,
            asks: v["asks"].as_array()?.iter().map(Value::as_u64).collect::<Option<_>>()?,
        })
    }
    fn text(&self) -> String {
        json!({"locks": self.locks, "asks": self.asks}).to_string()
    }
    fn tidy(&mut self, t: u64) {
        self.locks.retain(|_, at| t < *at + DAY);
        self.asks.retain(|at| t < *at + DAY);
    }
    /// Wann um eine davon zuletzt gebeten wurde
    fn at(&self, ids: &[String]) -> Option<u64> {
        ids.iter().filter_map(|i| self.locks.get(i)).max().copied()
    }
}

/// Der Stand fuer die Seite; bei `claim` geht die Bitte hinaus
fn network(app: &App, claim: bool, who: &str, to: &str, net: &str) -> Result<Value, String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let fail = |code: &str, m: &str| Ok(json!({"chain": ARC, "code": code, "error": m}));
    if !crate::wallets::params(ARC).is_some_and(|p| crate::home::decode(to).is_some_and(|d| d.0 == p.p2pkh_version)) {
        return fail("address", "not an ARCADE address");
    }
    let key = web_key(app)?;
    let ids: Vec<String> = [("who", who), ("address", to), ("net", net)].iter().map(|(k, v)| hex::encode(&hmac(&key, format!("arcfaucet\n{k}\n{v}").as_bytes())[..16])).collect();
    let have: u64 = crate::arc::node_coins(to).map_err(off)?.iter().filter_map(|c| c["sats"].as_u64()).sum();
    let _g = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (file, t) = (app.cfg.state.join("arcfaucet.json"), now());
    let mut a: Asked = match std::fs::read(&file) {
        Ok(b) => Asked::read(&b).ok_or_else(|| off("arcfaucet.json ist beschaedigt".into()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Asked::default(),
        Err(e) => return Err(off(format!("arcfaucet.json: {e}"))),
    };
    a.tidy(t);
    let asked = a.at(&ids);
    let full = have + arcade_arc::params::DUST > TARGET;
    if !claim {
        return Ok(json!({"chain": ARC, "unit": "tARC", "network": true, "claim": TARGET, "have": have, "full": full,
            "asked": asked, "wait_until": asked.map(|x| x + DAY), "now": t}));
    }
    if full {
        return fail("full", "you have enough tARC");
    }
    if let Some(x) = asked {
        return Ok(json!({"chain": ARC, "code": "cooldown", "error": "asked less than 24 hours ago", "wait_until": x + DAY}));
    }
    if a.asks.len() >= ASKS {
        return fail("empty", "this arcade has asked for many people today: try again tomorrow");
    }
    match mesh_ask(to) {
        Ok(n) if n > 0 => {
            ids.into_iter().for_each(|i| { a.locks.insert(i, t); });
            a.asks.push(t);
            crate::arc::write_atomic(&file, a.text().as_bytes()).map_err(off)?;
            log(&format!("Faucet: tARC-Bitte an {n} Arcades"));
            Ok(json!({"chain": ARC, "asked": t, "amount": TARGET - have, "arcades": n, "wait_until": t + DAY}))
        }
        Ok(_) => fail("chain", "This arcade is not connected to another one right now."),
        Err(e) => Err(off(format!("meshd: {e}"))),
    }
}

/// meshd bitten, den Satz zu unterschreiben und zu verteilen; an wie viele Arcades er ging
fn mesh_ask(addr: &str) -> Result<u64, String> {
    let path = std::env::var("ADMIN_MESHD_EXT").unwrap_or_else(|_| "/run/meshd/ext.sock".into());
    let mut s = UnixStream::connect(&path).map_err(|e| e.to_string())?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    s.write_all(&crate::rt::encode(&json!({"op": "hello", "kinds": ["af"]}), b"")).map_err(|e| e.to_string())?;
    loop {
        let (h, _) = crate::rt::read_local(&mut s).map_err(|e| e.to_string())?;
        match h["op"].as_str() {
            Some("hello") if h["kinds"] != json!(["af"]) => return Err("kennt das Faucet des Netzwerks nicht".into()),
            Some("hello") => s.write_all(&crate::rt::encode(&json!({"op": "faucet", "id": 1, "addr": addr}), b"")).map_err(|e| e.to_string())?,
            Some("faucet-reply") => return h["links"].as_u64().ok_or_else(|| "die Adresse wurde abgelehnt".into()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ask_waits_a_day_for_account_address_and_network() {
        let mut a = Asked::default();
        let id = |s: &str| s.to_string();
        for i in ["who1", "addr1", "net1"] {
            a.locks.insert(id(i), 1_000);
        }
        a.asks.push(1_000);
        let mut a = Asked::read(a.text().as_bytes()).unwrap();
        assert!(Asked::read(b"{}").is_none());
        a.tidy(1_000 + DAY - 1);
        for ids in [["who1", "addr2", "net2"], ["who2", "addr1", "net2"], ["who2", "addr2", "net1"]] {
            assert_eq!(a.at(&ids.map(id)), Some(1_000));
        }
        assert_eq!(a.at(&["who2", "addr2", "net2"].map(id)), None);
        a.tidy(1_000 + DAY);
        assert!(a.locks.is_empty() && a.asks.is_empty());
    }

    #[test]
    fn hmac_is_rfc_4231() {
        assert_eq!(hex::encode(hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }
}
