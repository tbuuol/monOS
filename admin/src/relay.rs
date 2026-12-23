//! Relays fremder Arcades fuer Kamera, Mikrofon und Bildschirm (v1: realtime.ice, turnsvc.rs).
//!
//! Bilder und Ton gehen von Browser zu Browser. Wo das nicht geht (beide hinter strengem NAT), leiht diese Arcade
//! ihrem Spieler einen Zugang zum Relay (TURN) einer verbundenen Arcade: Frage "tu" an sie, ihre Antwort ist ein
//! Name mit Ablaufzeit und ein Passwort dafuer. Das Relay sieht nur verschluesselte Pakete.
//!
//! Regeln (Nutzer 2026-12-22): nie ueber unsere eigene Leitung - diese Box ist kein Relay und bietet keins an.
//! Die Adresse kommt immer aus dem, was meshd von der Arcade kennt (st "have"), nie aus der Antwort.
//! Zugaenge nur fuer angemeldete Spieler (wie v1); alles liegt nur im RAM.

use std::collections::HashMap;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// so viele Relays bekommt ein Spieler, so viele STUN-Adressen, so viele Arcades werden gefragt
const RELAYS: usize = 2;
const STUNS: usize = 2;
const ASKED: usize = 5;
const WAIT: Duration = Duration::from_millis(1500);
/// Ein Zugang gilt dort 6 Stunden; wir fragen nach einer frueher neu. Ohne Relay bald wieder.
const KEEP: Duration = Duration::from_secs(3600);
const KEEP_NONE: Duration = Duration::from_secs(60);
const MAX_KEPT: usize = 2000;
/// unsere Fragen (sh q): ein eigener Bereich, die Antwort nennt die Nummer
const FIRST_ID: u64 = 7_000_000;
const PUBLIC_STUN: &str = "stun:stun.cloudflare.com:3478";

type Waiting = HashMap<u64, (String, mpsc::Sender<(String, Value)>)>;

#[derive(Default)]
struct St {
    next: u64,
    waiting: Waiting,
    kept: HashMap<String, (Instant, Duration, Value)>,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Eine Antwort auf eine unserer Fragen: nur von der gefragten Arcade.
pub fn heard(peer: &str, h: &Value) {
    if h["t"] != "sh" || h["op"] != "a" {
        return;
    }
    let Some(id) = h["id"].as_u64() else { return };
    let mut g = st().lock().unwrap();
    if g.waiting.get(&id).is_some_and(|w| w.0 == peer) {
        if let Some((_, tx)) = g.waiting.remove(&id) {
            let _ = tx.send((peer.to_string(), h["result"].clone()));
        }
    }
}

fn url(kind: &str, host: &str, port: u64) -> String {
    if host.contains(':') { format!("{kind}:[{host}]:{port}") } else { format!("{kind}:{host}:{port}") }
}

fn urls(relay: &Value, kind: &str, tail: &str) -> Vec<String> {
    relay["a"].as_array().into_iter().flatten()
        .filter_map(|a| Some(url(kind, a[0].as_str()?, a[1].as_u64()?) + tail)).collect()
}

/// Was RTCPeerConnection nimmt: STUN der Partner (sonst ein oeffentliches), dann ihre Relays in der Reihenfolge der Antworten.
fn servers(relays: &[Value], logins: &[(String, Value)]) -> Value {
    let mut stun: Vec<String> = relays.iter().filter_map(|r| urls(r, "stun", "").into_iter().find(|u| !u.contains('['))).take(STUNS).collect();
    if stun.is_empty() {
        stun.push(PUBLIC_STUN.into());
    }
    let mut out: Vec<Value> = stun.into_iter().map(|u| json!({"urls": u})).collect();
    let good = |v: &Value| v.as_str().filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|b| (0x21..0x7f).contains(&b))).map(String::from);
    let mut n = 0;
    for (peer, l) in logins {
        let (Some(u), Some(p)) = (good(&l["u"]), good(&l["p"])) else { continue };
        let Some(r) = relays.iter().find(|r| r["peer"] == peer.as_str()) else { continue };
        out.push(json!({"urls": urls(r, "turn", "?transport=udp"), "username": u, "credential": p}));
        n += 1;
        if n == RELAYS {
            break;
        }
    }
    json!({"ok": true, "iceServers": out, "relay": n > 0})
}

fn borrow(relays: &[Value], member: &str) -> Vec<(String, Value)> {
    // der Name steht beim anderen nur als Zaehler; er bekommt keine Adresse zu sehen
    let node = crate::rt::node();
    let tag = format!("{}:{}", &node[..16.min(node.len())], &hex::encode(crate::hash160(member.as_bytes()))[..12]);
    let (tx, rx) = mpsc::channel();
    let mut asked = Vec::new();
    for peer in relays.iter().filter_map(|r| r["peer"].as_str()).take(ASKED) {
        let id = {
            let mut g = st().lock().unwrap();
            g.next += 1;
            let id = FIRST_ID + g.next;
            g.waiting.insert(id, (peer.to_string(), tx.clone()));
            id
        };
        asked.push(id);
        crate::rt::send_frame(peer, json!({"t": "sh", "op": "q", "id": id, "net": "arctest", "what": "tu", "arg": tag}));
    }
    drop(tx);
    let until = Instant::now() + WAIT;
    let mut got = Vec::new();
    while got.len() < RELAYS {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(x) if x.1["u"].is_string() => got.push(x),
            Ok(_) => {}
            Err(_) => break,
        }
    }
    let mut g = st().lock().unwrap();
    for id in asked {
        g.waiting.remove(&id);
    }
    got
}

pub fn ice(member: &str, guest: bool) -> Value {
    {
        let mut g = st().lock().unwrap();
        g.kept.retain(|_, (t, keep, _)| t.elapsed() < *keep);
        if let Some((_, _, v)) = g.kept.get(member) {
            return v.clone();
        }
    }
    let relays = crate::rt::ask(json!({"do": "relays"}), b"")["relays"].as_array().cloned().unwrap_or_default();
    let logins = if guest { Vec::new() } else { borrow(&relays, member) };
    let v = servers(&relays, &logins);
    let mut g = st().lock().unwrap();
    if !guest && g.kept.len() < MAX_KEPT {
        let keep = if v["relay"] == true { KEEP } else { KEEP_NONE };
        g.kept.insert(member.to_string(), (Instant::now(), keep, v.clone()));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servers_for_the_browser() {
        let r = [json!({"peer": "a", "a": [["2605:a140::1", 3478], ["80.190.74.49", 3478]]}), json!({"peer": "b", "a": [["13.140.40.209", 3478]]}), json!({"peer": "c", "a": [["147.124.204.26", 3478]]})];
        let l = |p: &str, u: &str| (p.to_string(), json!({"u": u, "p": "geheim=="}));
        let v = servers(&r, &[l("b", "1:x"), l("fremd", "1:y"), l("a", "mit leerzeichen"), l("c", "1:z"), l("a", "1:w")]);
        assert_eq!(v["relay"], true);
        assert_eq!(v["iceServers"], json!([
            {"urls": "stun:80.190.74.49:3478"}, {"urls": "stun:13.140.40.209:3478"},
            {"urls": ["turn:13.140.40.209:3478?transport=udp"], "username": "1:x", "credential": "geheim=="},
            {"urls": ["turn:147.124.204.26:3478?transport=udp"], "username": "1:z", "credential": "geheim=="}]),
            "eine Arcade, die wir nicht gefragt haben, und ein kaputter Name zaehlen nicht");
        assert_eq!(servers(&[], &[]), json!({"ok": true, "iceServers": [{"urls": PUBLIC_STUN}], "relay": false}));
    }

    #[test]
    fn only_the_asked_arcade_may_answer() {
        let (tx, rx) = mpsc::channel();
        st().lock().unwrap().waiting.insert(FIRST_ID + 900, ("gefragt".into(), tx));
        let a = json!({"t": "sh", "op": "a", "id": FIRST_ID + 900, "result": {"u": "1:x", "p": "y"}});
        heard("fremd", &a);
        assert!(rx.try_recv().is_err());
        heard("gefragt", &a);
        assert_eq!(rx.try_recv().unwrap().1["u"], "1:x");
        heard("gefragt", &a);
        assert!(rx.try_recv().is_err(), "nur einmal");
    }
}
