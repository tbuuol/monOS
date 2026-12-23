//! Kurze Nebenverbindungen fuer Dienste (Art "sv", arcade-v1 svcmesh.rs): eine App fragt den Dienst einer Arcade, mit
//! der wir gerade nicht verbunden sind. meshd waehlt sie dafuer an, traegt nur die Rahmen dieser einen Art und legt
//! wieder auf. Diese Verbindungen zaehlen nicht zu den neun, tragen keine Raeume, keine Chain-Fragen und keine Adressen,
//! und keine Arcade bekommt je zwei davon. Aufgebaut werden sie nur auf eine Frage hin (ext.rs "reach").
//!
//! Viele Arcades stehen hinter einem Router und sind nur ueber eine andere zu erreichen, die ihr Angebot nennt ("via",
//! arcade-v1 relaysvc.rs). Dann bitten wir diese um eine Leitung ("rl" open) und machen den gewoehnlichen Handschlag
//! durch sie hindurch: sie traegt nur versiegelte Bytes. Wir selbst vermitteln nichts und lassen uns nicht vermitteln
//! (kein "hi"), wir fragen nur.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::dlog::ev;
use crate::link::{self, handshake, Body};
use crate::node::{acceptable, dial_string, is_ws, public_ip, Node, OutTx, DEAD_AFTER, PING_EVERY, WRITE_TIMEOUT};

/// So viele auf einmal (laufende Wahlversuche mitgezaehlt)
const MOST: usize = 12;
/// So viele Adressen einer Arcade werden versucht, gleichzeitig
const TRIES: usize = 6;
const DIAL: Duration = Duration::from_secs(12);
/// Aufgelegt wird, wenn so lange nichts mehr kam oder ging: mit offener Frage (eine Antwort darf 3 Minuten warten) ...
const IDLE_OPEN: Duration = Duration::from_secs(200);
/// ... und wenn der Dienst sagt, dass keine mehr offen ist (die naechste Frage kommt oft gleich)
const IDLE_DONE: Duration = Duration::from_secs(30);

/// Wohin die Rahmen einer vermittelten Leitung gehen; der Schluessel ist (Vermittler, "n"+Bitte oder "c"+Kanal)
pub type PipeTx = mpsc::Sender<(Value, Vec<u8>)>;
/// Stueck einer vermittelten Leitung, wie v1
const PIECE: usize = 16 * 1024;
/// Eine Arcade, die vermittelt, antwortet in ein bis zwei Sekunden; schweigt sie, fragen wir die naechste und
/// diese eine Weile zuletzt
const OPEN_WAIT: Duration = Duration::from_secs(6);
const MUTE_FOR: Duration = Duration::from_secs(600);
const PIPE_SHAKE: Duration = Duration::from_secs(15);

pub struct Side {
    pub tx: OutTx,
    pub used: Instant,
    pub done: bool,
}

impl Side {
    fn idle(&self, now: Instant) -> bool {
        now.duration_since(self.used) > if self.done { IDLE_DONE } else { IDLE_OPEN }
    }
}

/// Eine Adresse aus einem Angebot: "wss://host/mesh", "host:port" (Name oder oeffentliche IP). Ein Name wird aufgeloest
/// und gilt nur mit einer oeffentlichen Adresse - sonst koennte ein Angebot uns ins Heimnetz schicken.
async fn resolve(at: &str) -> Option<(String, u16)> {
    if at.len() > 255 {
        return None;
    }
    if is_ws(at) {
        return acceptable(at, 443).then(|| (at.to_string(), 443)); // ws.rs prueft die aufgeloeste Adresse
    }
    let l: Vec<SocketAddr> = timeout(Duration::from_secs(5), tokio::net::lookup_host(at)).await.ok()?.ok()?.collect();
    l.into_iter().find(|a| public_ip(a.ip())).map(|a| (a.ip().to_string(), a.port()))
}

impl Node {
    fn reachable(&self, peer: &str) -> bool {
        self.st.lock().unwrap().links.get(peer).is_some_and(|l| l.leaving.is_none())
            || self.side.lock().unwrap().get(peer).is_some_and(|s| !s.tx.is_full())
    }

    /// Fuer eine Frage an `peer` eine Verbindung bereithalten; `at` = Adressen aus seinem Angebot, dazu die uns bekannten;
    /// `via` = (id, Adresse) der Arcades, die zu ihm vermitteln
    pub async fn reach_out(self: Arc<Self>, peer: String, at: Vec<String>, via: Vec<(String, String)>) -> Result<(), String> {
        if self.reachable(&peer) {
            if let Some(s) = self.side.lock().unwrap().get_mut(&peer) {
                (s.used, s.done) = (Instant::now(), false);
            }
            return Ok(());
        }
        // zwei Fragen zugleich: die zweite wartet auf dieselbe Verbindung
        let first = {
            let mut r = self.reaching.lock().unwrap();
            if !r.contains(&peer) && r.len() + self.side.lock().unwrap().len() >= MOST {
                return Err("this arcade is asking too many others at once: try again in a minute".into());
            }
            r.insert(peer.clone())
        };
        if !first {
            let end = Instant::now() + Duration::from_secs(55);
            while Instant::now() < end && self.reaching.lock().unwrap().contains(&peer) {
                sleep(Duration::from_millis(100)).await;
            }
            return if self.reachable(&peer) { Ok(()) } else { Err("can't reach that arcade: try again in a minute".into()) };
        }
        // wer Vermittler nennt, hat keine eigene Adresse, die jeder waehlen kann: dann zuerst ueber sie
        let r = if via.is_empty() || !at.is_empty() {
            match self.clone().call(&peer, at).await {
                Err(_) if !via.is_empty() => self.clone().call_via(&peer, via).await,
                r => r,
            }
        } else {
            match self.clone().call_via(&peer, via).await {
                Err(e) => self.clone().call(&peer, at).await.map_err(|_| e),
                r => r,
            }
        };
        self.reaching.lock().unwrap().remove(&peer);
        r
    }

    /// Einen Vermittler anwaehlen (eigene Funktion, weil reach_out sich sonst selbst enthielte)
    fn reach_relay(self: Arc<Self>, relay: String, at: String) -> crate::ext::Reached {
        Box::pin(self.reach_out(relay, vec![at], vec![]))
    }

    /// Nacheinander ueber die Arcades, die zu `peer` vermitteln; zuerst eine, mit der wir ohnehin verbunden sind
    async fn call_via(self: Arc<Self>, peer: &str, mut via: Vec<(String, String)>) -> Result<(), String> {
        via.retain(|(id, _)| id != peer && *id != self.id);
        {
            let mut m = self.mute.lock().unwrap();
            m.retain(|_, t| t.elapsed() < MUTE_FOR);
            via.sort_by_key(|(id, _)| (m.contains_key(id), !self.reachable(id)));
        }
        let mut why = "none of the arcades that link to it answered".to_string();
        let end = Instant::now() + Duration::from_secs(40);
        for (relay, at) in via {
            if Instant::now() > end || self.side.lock().unwrap().len() >= MOST {
                break;
            }
            if !self.reachable(&relay) {
                if self.clone().reach_relay(relay.clone(), at).await.is_err() {
                    continue;
                }
                // nur zum Durchreichen: keine Frage an sie selbst offen
                self.side_done(&relay);
            }
            match self.clone().open(peer, &relay).await {
                Ok(l) if l.peer_id() == peer => {
                    ev("debug", "side_up", json!({"peer": peer, "via": relay}));
                    self.hold(peer, l);
                    return Ok(());
                }
                Ok(_) => why = "another arcade answered".into(),
                Err(e) => why = e,
            }
        }
        Err(format!("can't reach that arcade: {why}"))
    }

    /// Eine Leitung durch `relay` zu `peer`, mit dem gewoehnlichen Handschlag darauf
    async fn open(self: Arc<Self>, peer: &str, relay: &str) -> Result<link::Link, String> {
        let n = hex::encode(rand::random::<[u8; 8]>());
        let (tx, mut rx) = mpsc::channel(256);
        let key = (relay.to_string(), format!("n{n}"));
        self.pipes.lock().unwrap().insert(key.clone(), tx);
        let sent = self.rl_send(relay, json!({"t": "rl", "op": "open", "n": n, "to": peer}), Vec::new());
        let said = if sent { timeout(OPEN_WAIT, rx.recv()).await.ok().flatten() } else { None };
        let ch = said.as_ref().filter(|(h, _)| h["op"] == "ok").and_then(|(h, _)| h["ch"].as_u64());
        let Some(ch) = ch else {
            self.pipes.lock().unwrap().remove(&key);
            if said.is_none() {
                self.mute.lock().unwrap().insert(relay.to_string(), Instant::now());
            }
            return Err(said.and_then(|(h, _)| h["why"].as_str().map(|w| w.chars().take(120).collect())).unwrap_or_else(|| "the arcade that links to it did not answer".into()));
        };
        let (ours, theirs) = tokio::io::duplex(64 * 1024);
        let (me, r) = (self.clone(), relay.to_string());
        let ended = Arc::new(Mutex::new(String::new()));
        let said = ended.clone();
        tokio::spawn(async move {
            let (mut pr, mut pw) = tokio::io::split(theirs);
            let up = async {
                let mut b = vec![0u8; PIECE];
                while let Ok(n @ 1..) = pr.read(&mut b).await {
                    if !me.rl_send(&r, json!({"t": "rl", "op": "d", "ch": ch}), b[..n].to_vec()) {
                        break;
                    }
                }
            };
            let down = async {
                while let Some((h, b)) = rx.recv().await {
                    if h["op"] == "end" {
                        *said.lock().unwrap() = h["why"].as_str().unwrap_or("").chars().take(120).collect();
                    }
                    if h["op"] != "rd" || pw.write_all(&b).await.is_err() {
                        break;
                    }
                }
            };
            tokio::select! { _ = up => {}, _ = down => {} }
            me.pipes.lock().unwrap().remove(&(r.clone(), format!("c{ch}")));
            me.rl_send(&r, json!({"t": "rl", "op": "close", "ch": ch}), Vec::new());
        });
        let (r, w) = tokio::io::split(ours);
        timeout(PIPE_SHAKE, handshake((link::Rd::Pipe(r), link::Wr::Pipe(w)), &self.key, &self.cfg.net, true, None)).await
            .map_err(|_| "it did not answer through the arcade that links to it".to_string())?
            .map_err(|e| {
                let why = ended.lock().unwrap().clone();
                format!("the link through another arcade failed: {}", if why.is_empty() { e.to_string() } else { why })
            })
    }

    /// An einen Vermittler, ueber die gewoehnliche Verbindung oder die Nebenverbindung zu ihm
    fn rl_send(&self, relay: &str, h: Value, blob: Vec<u8>) -> bool {
        if let Some(l) = self.st.lock().unwrap().links.get(relay) {
            return l.tx.send((h, blob)).is_ok();
        }
        self.side.lock().unwrap().get(relay).is_some_and(|s| s.tx.send((h, blob)).is_ok())
    }

    /// Ein "rl"-Rahmen von einem Vermittler; was zu keiner unserer Bitten gehoert, faellt weg
    pub fn rl_in(&self, relay: &str, h: &Value, blob: Vec<u8>) {
        let (n, ch) = (|| Some(format!("n{}", h["n"].as_str()?)), || Some(format!("c{}", h["ch"].as_u64()?)));
        let mut p = self.pipes.lock().unwrap();
        let key = match h["op"].as_str() {
            // gleich umhaengen: die ersten Bytes koennen der Antwort dicht folgen
            Some("ok") => {
                let (Some(n), Some(ch)) = (n(), ch()) else { return };
                let Some(tx) = p.remove(&(relay.to_string(), n)) else {
                    // zu spaet: wir fragen laengst eine andere, also gleich wieder zu
                    drop(p);
                    ev("debug", "relay_late", json!({"relay": relay, "op": "ok"}));
                    self.rl_send(relay, json!({"t": "rl", "op": "close", "ch": h["ch"]}), Vec::new());
                    return;
                };
                p.insert((relay.to_string(), ch.clone()), tx);
                Some(ch)
            }
            Some("fail") => {
                ev("debug", "relay_fail", json!({"relay": relay, "why": h["why"].as_str().unwrap_or("").chars().take(120).collect::<String>()}));
                n().or_else(ch)
            }
            Some("rd" | "end") => ch(),
            _ => None,
        };
        let Some(key) = key.map(|k| (relay.to_string(), k)) else { return };
        // wer nicht mitkommt oder nicht mehr zuhoert, verliert die Leitung
        if p.get(&key).is_some_and(|tx| tx.try_send((h.clone(), blob)).is_err()) {
            p.remove(&key);
        }
    }

    /// Haengt an dieser Nebenverbindung gerade eine Leitung zu einer anderen Arcade?
    fn carries(&self, relay: &str) -> bool {
        self.pipes.lock().unwrap().keys().any(|(r, _)| r == relay)
    }

    fn hold(self: &Arc<Self>, peer: &str, l: link::Link) {
        let (tx, rx) = OutTx::new();
        self.side.lock().unwrap().insert(peer.to_string(), Side { tx: tx.clone(), used: Instant::now(), done: false });
        let (n, p) = (self.clone(), peer.to_string());
        tokio::spawn(async move { n.run_side(l, p, tx, rx).await });
    }

    async fn call(self: Arc<Self>, peer: &str, at: Vec<String>) -> Result<(), String> {
        let mut all: Vec<(String, u16)> = Vec::new();
        for a in at.iter().take(TRIES) {
            all.extend(resolve(a).await);
        }
        {
            let st = self.st.lock().unwrap();
            let mut known: Vec<_> = st.addrs.iter().filter(|(k, e)| e.id.as_deref() == Some(peer) && acceptable(&k.0, k.1 as i64)).collect();
            known.sort_by(|a, b| b.1.ok.total_cmp(&a.1.ok));
            all.extend(known.into_iter().map(|(k, _)| k.clone()));
        }
        let mut seen = HashSet::new();
        all.retain(|a| seen.insert(a.clone()));
        all.truncate(TRIES);
        if all.is_empty() {
            return Err("can't reach that arcade: it has no address we could dial, and no link to us now".into());
        }
        let mut tries = tokio::task::JoinSet::new();
        for a in all {
            let n = self.clone();
            tries.spawn(async move {
                let io = timeout(DIAL, link::connect(&dial_string(&a.0, a.1))).await.ok()?.ok()?;
                let l = timeout(DIAL, handshake(io, &n.key, &n.cfg.net, true, None)).await.ok()?.ok()?;
                Some((a, l))
            });
        }
        while let Some(r) = tries.join_next().await {
            let Ok(Some((a, l))) = r else { continue };
            if l.peer_id() != peer {
                continue;
            }
            ev("debug", "side_up", json!({"peer": peer, "addr": dial_string(&a.0, a.1)}));
            self.hold(peer, l);
            return Ok(());
        }
        Err("can't reach that arcade: it did not answer at any address we know".into())
    }

    async fn run_side(self: Arc<Self>, lk: link::Link, peer: String, out: OutTx, mut out_rx: tokio::sync::mpsc::UnboundedReceiver<(Value, Vec<u8>)>) {
        let link::Link { mut tx, mut rx, .. } = lk;
        let o2 = out.clone();
        let writer = tokio::spawn(async move {
            while let Some(v) = out_rx.recv().await {
                o2.sent();
                if !matches!(timeout(WRITE_TIMEOUT, tx.send(&v.0, &v.1)).await, Ok(Ok(_))) {
                    o2.fill();
                    break;
                }
            }
        });
        let o3 = out.clone();
        let pinger = tokio::spawn(async move {
            while o3.send((json!({"t": "ping", "n": "side"}), Vec::new())).is_ok() {
                sleep(PING_EVERY).await;
            }
        });
        loop {
            let Ok(Ok(body)) = timeout(DEAD_AFTER, rx.recv()).await else { break };
            if out.is_full() || self.side.lock().unwrap().get(&peer).is_none_or(|s| s.idle(Instant::now())) && !self.carries(&peer) {
                break;
            }
            let Body::Json(h, blob) = body else { continue };
            match h["t"].as_str() {
                Some("ping") => {
                    let n: String = h["n"].as_str().unwrap_or("").chars().take(16).collect();
                    let _ = out.send((json!({"t": "pong", "n": n}), Vec::new()));
                }
                Some("rl") => self.rl_in(&peer, &h, blob),
                Some("sv") => {
                    if h["op"] == "a" {
                        if let Some(s) = self.side.lock().unwrap().get_mut(&peer) {
                            s.used = Instant::now();
                        }
                    }
                    if let Some(x) = &self.ext {
                        x.frame(&peer, "sv", &h, &blob);
                    }
                }
                _ => {}
            }
        }
        pinger.abort();
        writer.abort();
        self.side.lock().unwrap().remove(&peer);
        ev("debug", "side_down", json!({"peer": peer}));
        if let (Some(x), false) = (&self.ext, self.reachable(&peer)) {
            x.side_down(&peer);
        }
    }

    /// Ueber die Nebenverbindung senden, wenn es keine andere gibt
    pub fn side_send(&self, peer: &str, h: Value, blob: Vec<u8>) -> bool {
        let mut g = self.side.lock().unwrap();
        let Some(s) = g.get_mut(peer).filter(|_| h["t"] == "sv") else { return false };
        (s.used, s.done) = (Instant::now(), false);
        s.tx.send((h, blob)).is_ok()
    }

    pub fn side_done(&self, peer: &str) {
        if let Some(s) = self.side.lock().unwrap().get_mut(peer) {
            (s.used, s.done) = (Instant::now(), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_offer_never_sends_us_home() {
        for a in ["127.0.0.1:8421", "192.168.178.1:80", "localhost:8421", "[::1]:8421", "[::ffff:10.0.0.1]:80", "ws://x", "nonsense", ""] {
            assert_eq!(resolve(a).await.filter(|x| !is_ws(&x.0)), None, "{a}");
        }
        assert_eq!(resolve("8.8.8.8:8421").await, Some(("8.8.8.8".into(), 8421)));
        assert_eq!(resolve("wss://example.com/mesh").await, Some(("wss://example.com/mesh".into(), 443)));
    }

    /// Vermittler und Gegenstelle nachgestellt: der Handschlag geht durch die Leitung, danach Frage und Antwort
    #[tokio::test]
    async fn an_arcade_behind_another_is_reached_through_it() {
        let (me, dir) = crate::node::tests::test_node("via", 4);
        let far = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
        let (peer, relay) = (hex::encode(far.verifying_key().to_bytes()), "ab".repeat(32));
        let (tx, mut rx) = OutTx::new();
        me.side.lock().unwrap().insert(relay.clone(), Side { tx, used: Instant::now(), done: true });
        let (m, r, net, p) = (me.clone(), relay.clone(), me.cfg.net.clone(), peer.clone());
        tokio::spawn(async move {
            // eine Absage zuerst, dann eine Leitung
            let (h, _) = rx.recv().await.unwrap();
            assert_eq!((h["op"].as_str(), h["to"].as_str()), (Some("open"), Some(p.as_str())));
            m.rl_in(&r, &json!({"op": "fail", "n": h["n"], "why": "this relay is full"}), vec![]);
            let (h, _) = rx.recv().await.unwrap();
            m.rl_in(&r, &json!({"op": "ok", "n": h["n"], "ch": 7}), vec![]);
            let (ours, theirs) = tokio::io::duplex(4096);
            tokio::spawn(async move {
                let (a, b) = tokio::io::split(ours);
                let mut l = handshake((link::Rd::Pipe(a), link::Wr::Pipe(b)), &far, &net, false, None).await.unwrap();
                while let Ok(Body::Json(h, b)) = l.rx.recv().await {
                    if h["t"] == "sv" {
                        l.tx.send(&json!({"t": "sv", "op": "a", "id": h["id"], "seq": 0, "end": true, "n": b.len()}), b"").await.unwrap();
                    }
                }
            });
            let (mut a, mut b) = tokio::io::split(theirs);
            let (m2, r2) = (m.clone(), r.clone());
            tokio::spawn(async move {
                let mut v = vec![0u8; 1000];
                while let Ok(n @ 1..) = a.read(&mut v).await {
                    m2.rl_in(&r2, &json!({"op": "rd", "ch": 7}), v[..n].to_vec());
                }
            });
            while let Some((h, blob)) = rx.recv().await {
                if h["op"] == "d" && h["ch"] == 7 {
                    assert!(blob.len() <= PIECE);
                    b.write_all(&blob).await.unwrap();
                }
            }
        });
        let via = vec![(relay.clone(), "x".to_string())];
        assert!(me.clone().reach_out(peer.clone(), vec![], via.clone()).await.unwrap_err().contains("this relay is full"));
        assert!(!me.carries(&relay) && me.mute.lock().unwrap().is_empty());
        me.clone().reach_out(peer.clone(), vec![], via).await.unwrap();
        assert!(me.reachable(&peer) && me.carries(&relay));
        assert!(me.side_send(&peer, json!({"t": "sv", "op": "q", "id": 1}), vec![1; 48 * 1024]));
        // die Antwort zaehlt als Lebenszeichen der Verbindung
        let t = Instant::now();
        while me.side.lock().unwrap().get(&peer).is_some_and(|s| s.used < t) && t.elapsed() < Duration::from_secs(5) {
            sleep(Duration::from_millis(20)).await;
        }
        assert!(me.side.lock().unwrap()[&peer].used >= t);
        // Fremdes und Unbekanntes faellt weg; "end" beendet die Leitung und die Verbindung darauf
        me.rl_in(&"cd".repeat(32), &json!({"op": "end", "ch": 7}), vec![]);
        assert!(me.carries(&relay));
        me.rl_in(&relay, &json!({"op": "end", "ch": 7, "why": "x"}), vec![]);
        let t = Instant::now();
        while me.reachable(&peer) && t.elapsed() < Duration::from_secs(5) {
            sleep(Duration::from_millis(20)).await;
        }
        assert!(!me.reachable(&peer) && !me.carries(&relay));
        std::fs::remove_dir_all(dir).ok();
    }

    /// Der erste Vermittler schweigt: der zweite wird gefragt, der erste kommt danach zuletzt; ein spaetes Ja wird aufgelegt
    #[tokio::test]
    async fn a_silent_relay_is_passed_over() {
        let (me, dir) = crate::node::tests::test_node("mute", 4);
        let (a, b, peer) = ("aa".repeat(32), "bb".repeat(32), "cc".repeat(32));
        let ((ta, mut ra), (tb, mut rb)) = (OutTx::new(), OutTx::new());
        for (r, tx) in [(&a, ta), (&b, tb)] {
            me.side.lock().unwrap().insert(r.clone(), Side { tx, used: Instant::now(), done: true });
        }
        let (m, b2) = (me.clone(), b.clone());
        let second = tokio::spawn(async move {
            for _ in 0..2 {
                let (h, _) = rb.recv().await.unwrap();
                m.rl_in(&b2, &json!({"op": "fail", "n": h["n"], "why": "not linked here"}), vec![]);
            }
        });
        let via = vec![(a.clone(), "x".to_string()), (b.clone(), "y".to_string())];
        assert!(me.clone().call_via(&peer, via.clone()).await.unwrap_err().contains("not linked here"));
        assert!(me.mute.lock().unwrap().contains_key(&a) && !me.mute.lock().unwrap().contains_key(&b));
        let n = ra.recv().await.unwrap().0["n"].clone();
        me.rl_in(&a, &json!({"op": "ok", "n": n, "ch": 3}), vec![]);
        let (h, _) = ra.recv().await.unwrap();
        assert_eq!((h["op"].as_str(), h["ch"].as_u64()), (Some("close"), Some(3)));
        // beim naechsten Mal zuerst der, der antwortet
        assert!(me.clone().call_via(&peer, via).await.unwrap_err().contains("did not answer"));
        second.await.unwrap();
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn hangs_up_after_the_last_answer() {
        let t = Instant::now();
        let mut s = Side { tx: OutTx::new().0, used: t, done: false };
        assert!(!s.idle(t + Duration::from_secs(190)) && s.idle(t + Duration::from_secs(201)));
        s.done = true;
        assert!(!s.idle(t + Duration::from_secs(20)) && s.idle(t + Duration::from_secs(31)));
    }
}
