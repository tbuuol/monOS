//! Kotia-Faucet (Nutzer 2026-12-22): die Seite fragt hier, gezahlt wird im eigenen Programm kotfaucet (chaind
//! chains/kot/src/faucet.rs: eigener Schluessel, 0,1 KOT je Claim, 24 h Sperre fuer Adresse UND Netz, taegliches Auffuellen).
//! Hier entsteht nur die Anfrage: Zieladresse = die bei der Anmeldung bewiesene Kotia-Adresse der Sitzung (nie eine
//! Angabe der Seite), Netz = net_key der Verbindung, dazu Uhrzeit, Einmal-Salz und HMAC-SHA256 mit dem gemeinsamen Schluessel.
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const SOCK: &str = "/run/kotfaucet/sock";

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
fn signed_text(op: &str, to: &str, net: &str, time: u64, salt: &str) -> String {
    format!("kotfaucet 1\n{op}\n{to}\n{net}\n{time}\n{salt}")
}

/// `op`: "status" oder "claim". Err: das Faucet ist nicht erreichbar oder nicht eingerichtet.
pub fn ask(app: &App, op: &str, to: &str, net: &str) -> Result<Value, String> {
    let off = |e: String| {
        log(&format!("Faucet: {e}"));
        "The faucet is not reachable right now.".to_string()
    };
    let key = std::fs::read_to_string(app.cfg.state.join("faucet.key")).map_err(|e| off(format!("faucet.key: {e}")))?;
    let key = hex::decode(key.trim()).ok().filter(|k| k.len() >= 32).ok_or_else(|| off("faucet.key: kein Schluessel".into()))?;
    let mut salt = [0u8; 32];
    getrandom::getrandom(&mut salt).map_err(|e| off(e.to_string()))?;
    let (salt, time) = (hex::encode(salt), now());
    let mac = hex::encode(hmac(&key, signed_text(op, to, net, time, &salt).as_bytes()));
    let req = json!({"op": op, "to": to, "net": net, "time": time, "salt": salt, "mac": mac});
    let s = UnixStream::connect(SOCK).map_err(|e| off(e.to_string()))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    (&s).write_all(format!("{req}\n").as_bytes()).map_err(|e| off(e.to_string()))?;
    let mut line = String::new();
    BufReader::new((&s).take(64 * 1024)).read_line(&mut line).map_err(|e| off(e.to_string()))?;
    serde_json::from_str(&line).map_err(|e| off(e.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hmac_is_rfc_4231() {
        assert_eq!(hex::encode(hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
    }
}
