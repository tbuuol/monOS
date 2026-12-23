//! Dienste anderer Arcades (arcade.svc, arcade-v1 svcmesh.rs; Apps-Plan Schritt 8): Angebote sammeln und im Namen eines
//! Spielers fragen. Die Box traegt nur Rahmen hin und her: was ein Dienst tut, weiss sie nicht, und sie haelt nichts fest
//! (alles im RAM). Hier laeuft kein eigener Dienst; wer uns fragt, bekommt eine hoefliche Absage.
//!
//! meshd (Art "sv"): eigene Verbindung zum ext-Socket. Angebote kommen von selbst ueber die neun Verbindungen; fuer eine
//! Frage haelt meshd auf "reach" eine kurze Nebenverbindung bereit (side.rs), auch ueber eine Arcade, die vermittelt,
//! und legt nach "done" wieder auf.
//!
//! HTTP (rt.rs, /rt/svc/*):
//!   GET  /rt/svc/offers?service=x        -> {offers: [{service, arcade, here, tag, name, pay_to, at, linked, out_of_reach, via, offer}]}
//!   POST /rt/svc/ask {page, to, service, body, grant, timeout} -> {ask}
//!   GET  /rt/svc/answers?ask=&wait=25    -> {from, answers: [{ev, blob?}], over, last | error}
//!   POST /rt/svc/stop {ask}
//! "grant": der Browser des Spielers unterschreibt mit seinem ARCADE-Schluessel, dass er es ist (grant_words); wer nichts
//! mitschickt, fragt ohne Namen.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};

use crate::App;

/// So lange gilt ein Angebot (v1 OFFER_KEEP); ihr Dienst wiederholt es alle 10 Minuten
const KEEP: u64 = 1800;
const MAX_OFFER: usize = 16 * 1024;
const MAX_OFFERS: usize = 2000;
const OFFER_BYTES: usize = 16 << 20;
/// Eine Frage: so gross darf ihr Text hier ankommen (TxTOK laedt in Stuecken zu 4 MB, als base64) ...
pub const MAX_ASK: u64 = 8 << 20;
/// ... in solchen Stuecken geht sie hinaus, alle Fragen zusammen mit hoechstens 0,5 MB/s
const PIECE: usize = 48 * 1024;
const PACE: u64 = 500_000;
/// Offene Fragen: je Spieler und insgesamt
const OPEN_EACH: usize = 8;
const OPEN_ALL: usize = 64;
/// Grenzen wie bei v1: laengste Frage, laengste Pause zwischen zwei Antworten, wie weit Antworten vorauslaufen duerfen
const ASK_TIME: u64 = 1200;
const GAP: Duration = Duration::from_secs(180);
const AHEAD: usize = 256;
const ANSWERS: usize = 64 << 20;
/// Was der Browser noch nicht abgeholt hat: je Frage und insgesamt
const HELD: usize = 24 << 20;
const HELD_ALL: usize = 96 << 20;
const GRANT_DAY: u64 = 86400;

struct Ask {
    who: String,
    peer: String,
    id: u64,
    until: Instant,
    heard: Instant,
    polled: Instant,
    want: u64,
    ahead: BTreeMap<u64, (Value, Vec<u8>)>,
    out: VecDeque<Value>,
    held: usize,
    /// schon abgeholte Antworten: der Browser merkt so, wenn unterwegs eine Abholung verloren ging
    given: usize,
    total: usize,
    over: Option<Result<Value, String>>,
    bell: Arc<Condvar>,
}

#[derive(Default)]
struct St {
    node: String,
    links: HashMap<String, bool>,
    /// (Dienst, Arcade) -> Rahmen
    offers: HashMap<(String, String), Value>,
    offer_bytes: usize,
    asks: HashMap<String, Ask>,
    replies: HashMap<u64, mpsc::Sender<Value>>,
    next: u64,
    refused: Option<Instant>,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn writer() -> &'static Mutex<Option<UnixStream>> {
    static W: OnceLock<Mutex<Option<UnixStream>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

fn write(h: &Value, blob: &[u8]) -> bool {
    writer().lock().unwrap().as_mut().is_some_and(|w| w.write_all(&crate::rt::encode(h, blob)).is_ok())
}

pub fn name_ok(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

fn is_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

// ------------------------------------------------------------------ Unterschriften

/// JSON in der einen Schreibweise, die im Mesh unterschrieben wird (Python: sort_keys, ensure_ascii, ohne Leerzeichen)
fn canon(v: &Value) -> String {
    fn s(out: &mut String, x: &str) {
        out.push('"');
        for c in x.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\u{8}' => out.push_str("\\b"),
                '\u{c}' => out.push_str("\\f"),
                c if (c as u32) < 0x20 || (c as u32) > 0x7e => c.encode_utf16(&mut [0u16; 2]).iter().for_each(|u| out.push_str(&format!("\\u{u:04x}"))),
                c => out.push(c),
            }
        }
        out.push('"');
    }
    fn w(out: &mut String, v: &Value) {
        match v {
            Value::Object(m) => {
                out.push('{');
                let mut keys: Vec<&String> = m.keys().collect();
                keys.sort();
                for (i, k) in keys.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    s(out, k);
                    out.push(':');
                    w(out, &m[k.as_str()]);
                }
                out.push('}');
            }
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    w(out, x);
                }
                out.push(']');
            }
            Value::String(x) => s(out, x),
            x => out.push_str(&x.to_string()),
        }
    }
    let mut o = String::new();
    w(&mut o, v);
    o
}

/// Hat die Arcade "o" diesen Rahmen unterschrieben?
fn signed(h: &Value) -> bool {
    let bytes = |k: &str| h[k].as_str().and_then(|x| hex::decode(x).ok());
    let (Some(k), Some(sig)) = (bytes("o").and_then(|b| <[u8; 32]>::try_from(b).ok()), bytes("sig").and_then(|b| <[u8; 64]>::try_from(b).ok())) else { return false };
    let mut m = h.as_object().cloned().unwrap_or_default();
    m.remove("sig");
    ed25519_dalek::VerifyingKey::from_bytes(&k)
        .is_ok_and(|vk| ed25519_dalek::Verifier::verify(&vk, canon(&Value::Object(m)).as_bytes(), &ed25519_dalek::Signature::from_bytes(&sig)).is_ok())
}

/// Was der Spieler unterschreibt (v1 grant_words): dieser Dienst, bei dieser Arcade, als diese Adresse, bis dann
pub fn grant_words(service: &str, arcade: &str, address: &str, expires: u64) -> String {
    format!("arcade-svc grant {service} {arcade} {address} {expires}")
}

/// Ein Nachweis des Browsers: nur die Adresse des angemeldeten Kontos, hoechstens einen Tag, und die Unterschrift stimmt
fn grant_of(g: &Value, mine: Option<&str>, service: &str, to: &str, now: u64) -> Result<Value, String> {
    if g.is_null() {
        return Ok(Value::Null);
    }
    let mine = mine.ok_or("sign in to ask in your name")?;
    let (Some(a), Some(x), Some(s)) = (g["address"].as_str(), g["expires"].as_u64(), g["sig"].as_str()) else { return Err("a grant is {address, expires, sig}".into()) };
    if a != mine {
        return Err("that is not the ARCADE address of the account signed in here".into());
    }
    if x <= now || x > now + GRANT_DAY + 3600 {
        return Err("a grant is good for a day at most".into());
    }
    if !crate::verify_message(s, &grant_words(service, to, a, x), a) {
        return Err("that grant's signature does not check".into());
    }
    Ok(json!({"address": a, "expires": x, "sig": s}))
}

// ------------------------------------------------------------------ Angebote

/// Ein Angebot aus dem Mesh; `from` = die Arcade, von der es kam. Weitergereicht wird es von uns nicht.
fn on_offer(s: &mut St, h: &Value, now: u64) {
    let (Some(sv), Some(o)) = (h["s"].as_str().filter(|s| name_ok(s)), h["o"].as_str().filter(|o| is_id(o))) else { return };
    let at = h["at"].as_u64().unwrap_or(0);
    let k = (sv.to_string(), o.to_string());
    if o == s.node || at > now + 600 || at + KEEP < now || s.offers.get(&k).is_some_and(|had| had["at"].as_u64().unwrap_or(0) >= at) {
        return;
    }
    let size = h.to_string().len();
    if h["body"].to_string().len() > MAX_OFFER || size > 2 * MAX_OFFER || !signed(h) {
        return;
    }
    let had = s.offers.get(&k).map_or(0, |x| x.to_string().len());
    if (had == 0 && s.offers.len() >= MAX_OFFERS) || s.offer_bytes - had + size > OFFER_BYTES {
        return;
    }
    s.offer_bytes = s.offer_bytes - had + size;
    s.offers.insert(k, h.clone());
}

/// Wo die Arcade `to` zu erreichen ist: Adressen (ihr eigener Name; und wo andere sie als Vermittlerin nennen) und die
/// Arcades, die laut ihrem neuesten Angebot zu ihr vermitteln
fn ways(s: &St, to: &str) -> (Vec<String>, Vec<Value>) {
    let mut at = std::collections::BTreeSet::new();
    let mut via: (u64, Vec<Value>) = (0, vec![]);
    for ((_, o), x) in &s.offers {
        if o == to {
            at.extend(x["name"].as_str().filter(|n| !n.is_empty()).map(String::from));
            let t = x["at"].as_u64().unwrap_or(0);
            if t > via.0 && x["via"].is_array() {
                via = (t, x["via"].as_array().into_iter().flatten().take(3).cloned().collect());
            }
        } else {
            at.extend(x["via"].as_array().into_iter().flatten().take(3).filter(|v| v["id"] == to).filter_map(|v| v["at"].as_str()).map(String::from));
        }
    }
    (at.into_iter().take(4).collect(), via.1)
}

/// In einer Antwort zu jedem {"owner", "node", "tag"} den @namen einsetzen, den diese Arcade in ihren Angeboten nennt
pub fn name_nodes(v: &mut Value) {
    let tags: HashMap<String, String> = st().lock().unwrap().offers.iter().filter_map(|((_, o), x)| Some((o.clone(), x["tag"].as_str()?.to_string()))).collect();
    fill_tags(v, &tags);
}

fn fill_tags(v: &mut Value, tags: &HashMap<String, String>) {
    match v {
        Value::Array(a) => a.iter_mut().for_each(|x| fill_tags(x, tags)),
        Value::Object(o) => {
            if o.contains_key("node") && o.contains_key("tag") {
                if let Some(t) = o["owner"].as_str().and_then(|k| tags.get(k)) {
                    o.insert("tag".into(), json!(t));
                }
            }
            o.values_mut().for_each(|x| fill_tags(x, tags));
        }
        _ => {}
    }
}

fn listed(s: &St, service: &str, now: u64) -> Vec<Value> {
    let text = |v: &Value, n: usize| v.as_str().map(|t| t.chars().filter(|c| !c.is_control()).take(n).collect::<String>());
    let mut v: Vec<Value> = s.offers.iter()
        .filter(|((sv, _), x)| sv == service && !x["body"].is_null() && x["at"].as_u64().unwrap_or(0) + KEEP >= now)
        .map(|((_, o), x)| {
            let linked = s.links.contains_key(o);
            json!({"service": service, "arcade": o, "here": false, "tag": text(&x["tag"], 32), "name": text(&x["name"], 255), "pay_to": text(&x["pay_to"], 64), "at": x["at"],
                "linked": linked, "out_of_reach": !linked && { let w = ways(s, o); w.0.is_empty() && w.1.is_empty() }, "via": x["via"].as_array().map_or(0, |v| v.len()), "offer": x["body"]})
        }).collect();
    v.sort_by_key(|o| (o["out_of_reach"] == true, o["tag"].as_str().unwrap_or("~").to_string(), o["arcade"].as_str().unwrap_or("").to_string()));
    v
}

// ------------------------------------------------------------------ Antworten

impl Ask {
    fn end(&mut self, r: Result<Value, String>) {
        if self.over.is_none() {
            self.over = Some(r);
            self.ahead.clear();
        }
        self.bell.notify_all();
    }

    fn give(&mut self, ev: Value, blob: &[u8]) {
        let mut v = json!({"ev": ev});
        if !blob.is_empty() {
            v["blob"] = json!(base64::engine::general_purpose::STANDARD.encode(blob));
        }
        self.held += v.to_string().len();
        self.total += blob.len();
        self.out.push_back(v);
        if self.total > ANSWERS {
            self.end(Err("more than 64 MiB of answers".into()));
        } else if self.held > HELD {
            self.end(Err("the answers were not picked up in time".into()));
        }
        self.bell.notify_all();
    }

    /// Ein Antwort-Rahmen, in beliebiger Reihenfolge (v1 answers()). Ein Fehler beendet die Frage, wo immer er steht.
    fn take(&mut self, h: Value, blob: Vec<u8>) {
        if self.over.is_some() {
            return;
        }
        self.heard = Instant::now();
        if let Some(e) = h["err"].as_str() {
            return self.end(Err(e.chars().take(500).collect()));
        }
        let Some(seq) = h["seq"].as_u64() else { return self.end(Err("an answer without its place in the order".into())) };
        if seq < self.want {
            return;
        }
        if seq > self.want && self.ahead.len() >= AHEAD {
            return self.end(Err("the answers came out of order".into()));
        }
        self.ahead.insert(seq, (h, blob));
        while let Some((mut h, blob)) = self.ahead.remove(&self.want) {
            self.want += 1;
            let ev = h["ev"].take();
            if h["end"] == true {
                if !blob.is_empty() {
                    self.give(Value::Null, &blob);
                }
                return self.end(Ok(ev));
            }
            self.give(ev, &blob);
            if self.over.is_some() {
                return;
            }
        }
    }
}

/// Keine Frage an diese Arcade mehr offen: meshd darf auflegen
fn maybe_done(peer: &str) {
    if !st().lock().unwrap().asks.values().any(|a| a.peer == peer && a.over.is_none()) {
        write(&json!({"op": "done", "peer": peer}), b"");
    }
}

fn on_frame(peer: &str, h: Value, blob: Vec<u8>) {
    match h["op"].as_str() {
        Some("offer") => on_offer(&mut st().lock().unwrap(), &h, crate::now()),
        Some("a") => {
            let over = {
                let mut s = st().lock().unwrap();
                let Some(a) = s.asks.values_mut().find(|a| h["id"].as_u64() == Some(a.id) && a.peer == peer && a.over.is_none()) else { return };
                a.take(h, blob);
                a.over.is_some()
            };
            if over {
                maybe_done(peer);
            }
        }
        // eine Frage an uns: hier laeuft kein Dienst. Hoechstens zweimal je Sekunde wird das gesagt
        Some("q") if h["seq"].as_u64() == Some(0) => {
            let mut s = st().lock().unwrap();
            if s.refused.is_some_and(|t| t.elapsed() < Duration::from_millis(500)) {
                return;
            }
            s.refused = Some(Instant::now());
            drop(s);
            write(&json!({"op": "send", "peer": peer, "h": {"t": "sv", "op": "a", "id": h["id"], "seq": 0, "end": true, "err": "no such service on that arcade now"}}), b"");
        }
        _ => {}
    }
}

/// Die eigene Verbindung zu meshd
fn mesh_loop() {
    loop {
        let path = std::env::var("ADMIN_MESHD_EXT").unwrap_or_else(|_| "/run/meshd/ext.sock".into());
        if let Ok(mut c) = UnixStream::connect(&path) {
            let _ = c.write_all(&crate::rt::encode(&json!({"op": "hello", "kinds": ["sv"]}), b""));
            *writer().lock().unwrap() = c.try_clone().ok();
            while let Ok((mut h, blob)) = crate::rt::read_local(&mut c) {
                let peer = h["peer"].as_str().unwrap_or("").to_string();
                match h["op"].as_str() {
                    Some("hello") => st().lock().unwrap().node = h["node"].as_str().unwrap_or("").to_string(),
                    Some("up") => { st().lock().unwrap().links.insert(peer, true); }
                    Some("down") => {
                        let mut s = st().lock().unwrap();
                        s.links.remove(&peer);
                        s.asks.values_mut().filter(|a| a.peer == peer).for_each(|a| a.end(Err("the link to that arcade ended: try again".into())));
                    }
                    Some("reached") => {
                        let tx = st().lock().unwrap().replies.remove(&h["id"].as_u64().unwrap_or(0));
                        if let Some(tx) = tx {
                            let _ = tx.send(h);
                        }
                    }
                    Some("frame") => on_frame(&peer, h["h"].take(), blob),
                    _ => {}
                }
            }
            *writer().lock().unwrap() = None;
            let mut s = st().lock().unwrap();
            s.links.clear();
            s.replies.clear();
            s.asks.values_mut().for_each(|a| a.end(Err("this arcade lost its place in the mesh: try again in a minute".into())));
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Fragen, die zu lange dauern oder die niemand mehr abholt; alte Angebote
fn keeper() {
    loop {
        std::thread::sleep(Duration::from_secs(5));
        let mut peers = Vec::new();
        {
            let mut s = st().lock().unwrap();
            let t = Instant::now();
            for a in s.asks.values_mut().filter(|a| a.over.is_none() && (t > a.until || a.heard.elapsed() > GAP || a.polled.elapsed() > Duration::from_secs(60))) {
                a.end(Err("no answer from the service in time".into()));
                peers.push(a.peer.clone());
            }
            s.asks.retain(|_, a| a.polled.elapsed() < Duration::from_secs(90));
            let now = crate::now();
            s.offers.retain(|_, x| x["at"].as_u64().unwrap_or(0) + KEEP >= now);
            s.offer_bytes = s.offers.values().map(|x| x.to_string().len()).sum();
        }
        peers.iter().for_each(|p| maybe_done(p));
    }
}

pub fn start() {
    std::thread::spawn(mesh_loop);
    std::thread::spawn(keeper);
}

// ------------------------------------------------------------------ Fragen

fn random() -> [u8; 16] {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).ok();
    b
}

/// meshd um eine Verbindung bitten (sofort, wenn sie schon steht)
fn reach(peer: &str, at: &[String], via: &[Value]) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    let id = {
        let mut s = st().lock().unwrap();
        s.next += 1;
        let n = s.next;
        s.replies.insert(n, tx);
        n
    };
    let sent = write(&json!({"op": "reach", "id": id, "peer": peer, "at": at, "via": via}), b"");
    let r = if sent { rx.recv_timeout(Duration::from_secs(70)).ok() } else { None };
    st().lock().unwrap().replies.remove(&id);
    match r {
        Some(r) if r["ok"] == true => Ok(()),
        Some(r) => Err(r["error"].as_str().unwrap_or("can't reach that arcade: try again in a minute").to_string()),
        None => Err("the mesh is not reachable from this arcade right now".into()),
    }
}

/// zlib-JSON wie v1, in Stuecken; alle Fragen teilen sich den Upload
fn send_ask(token: &str, peer: &str, (at, via): (Vec<String>, Vec<Value>), id: u64, req: Value) {
    let fail = |e: String| {
        if let Some(a) = st().lock().unwrap().asks.get_mut(token) {
            a.end(Err(e));
        }
        maybe_done(peer);
    };
    if let Err(e) = reach(peer, &at, &via) {
        return fail(e);
    }
    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
    let _ = z.write_all(req.to_string().as_bytes());
    let packed = z.finish().unwrap_or_default();
    let n = packed.len().div_ceil(PIECE);
    static LINE: Mutex<()> = Mutex::new(());
    for (i, p) in packed.chunks(PIECE).enumerate() {
        {
            let mut s = st().lock().unwrap();
            let Some(a) = s.asks.get_mut(token).filter(|a| a.over.is_none()) else { return };
            a.heard = Instant::now();
        }
        let _g = LINE.lock().unwrap();
        if !write(&json!({"op": "send", "peer": peer, "h": {"t": "sv", "op": "q", "id": id, "seq": i, "end": i + 1 == n}}), p) {
            return fail("this arcade lost its place in the mesh: try again in a minute".into());
        }
        if n > 1 {
            std::thread::sleep(Duration::from_micros(p.len() as u64 * 1_000_000 / PACE));
        }
    }
}

fn ask(app: &App, b: &mut Value, cookie: &str, ip: &str) -> (u16, Value) {
    let no = |c: u16, e: &str| (c, json!({"error": e}));
    if !crate::rt::page_allowed(app, &b["page"].as_str().unwrap_or("").to_ascii_lowercase()) {
        return no(403, "this app is not enabled on this arcade");
    }
    let (service, to) = (b["service"].as_str().unwrap_or("").to_string(), b["to"].as_str().unwrap_or("").to_string());
    if !name_ok(&service) {
        return no(400, "service: 1-32 of a-z, 0-9 and -");
    }
    if !is_id(&to) {
        return no(400, "to: an arcade's node id (64 hex)");
    }
    let me = crate::public::account_of(cookie, crate::arc::NET);
    let grant = match grant_of(&b["grant"], me.as_ref().map(|m| m.1.as_str()), &service, &to, crate::now()) {
        Ok(g) => g,
        Err(e) => return no(400, &e),
    };
    let who = me.map_or_else(|| format!("ip:{ip}"), |m| m.0);
    if !crate::public::allow(&format!("svc:{who}"), 1200, 3600) {
        return no(429, "too many requests, try again later");
    }
    let secs = b["timeout"].as_u64().unwrap_or(600).clamp(1, ASK_TIME);
    let req = json!({"service": service, "body": b["body"].take(), "grant": grant});
    let r = random();
    let token = hex::encode(r);
    // so, dass jede Seite die Nummer genau lesen kann (unter 2^53)
    let id = u64::from_be_bytes(random()[..8].try_into().unwrap()) >> 12;
    let at = {
        let mut s = st().lock().unwrap();
        if s.node.is_empty() {
            return no(503, "the mesh is not reachable from this arcade right now");
        }
        if s.node == to {
            return no(404, &format!("no {service} helper on this arcade"));
        }
        let open = s.asks.values().filter(|a| a.over.is_none());
        if open.clone().filter(|a| a.who == who).count() >= OPEN_EACH {
            return no(429, "too many questions are open at once: wait for an answer first");
        }
        if open.count() >= OPEN_ALL || s.asks.values().map(|a| a.held).sum::<usize>() > HELD_ALL {
            return no(503, "this arcade is busy, try again in a minute");
        }
        let t = Instant::now();
        s.asks.insert(token.clone(), Ask { who, peer: to.clone(), id, until: t + Duration::from_secs(secs), heard: t, polled: t, want: 0,
            ahead: BTreeMap::new(), out: VecDeque::new(), held: 0, given: 0, total: 0, over: None, bell: Default::default() });
        ways(&s, &to)
    };
    let (tok, peer) = (token.clone(), to);
    std::thread::spawn(move || send_ask(&tok, &peer, at, id, req));
    (200, json!({"ask": token}))
}

/// Was seit dem letzten Mal ankam; wartet bis zu `wait` Sekunden darauf. Ist alles abgeholt, ist die Frage vergessen.
fn answers(token: &str, wait: u64) -> (u16, Value) {
    let until = Instant::now() + Duration::from_secs(wait.min(30));
    let mut s = st().lock().unwrap();
    loop {
        let Some(a) = s.asks.get_mut(token) else { return (404, json!({"error": "no such question"})) };
        a.polled = Instant::now();
        let left = until.saturating_duration_since(a.polled);
        if !a.out.is_empty() || a.over.is_some() || left.is_zero() {
            // hoechstens etwa 4 MB je Abholung
            let (mut out, mut n) = (Vec::new(), 0);
            while n < 4 << 20 {
                let Some(v) = a.out.pop_front() else { break };
                n += v["blob"].as_str().map_or(0, str::len) + 64;
                out.push(v);
            }
            if a.out.is_empty() {
                a.held = 0;
            } else {
                a.held = a.held.saturating_sub(n);
            }
            let mut r = json!({"from": a.given, "over": false});
            a.given += out.len();
            r["answers"] = Value::Array(out);
            if a.out.is_empty() && a.over.is_some() {
                r["over"] = json!(true);
                match a.over.take() {
                    Some(Ok(last)) => r["last"] = last,
                    Some(Err(e)) => r["error"] = json!(e),
                    None => {}
                }
                s.asks.remove(token);
            }
            return (200, r);
        }
        let bell = a.bell.clone();
        s = bell.wait_timeout(s, left).unwrap().0;
    }
}

/// So viele grosse Fragen liest die Box zugleich ein
static READING: AtomicUsize = AtomicUsize::new(0);
pub struct Reading;
impl Reading {
    pub fn start() -> Option<Reading> {
        (READING.fetch_add(1, Ordering::SeqCst) < 12).then_some(Reading).or_else(|| { READING.fetch_sub(1, Ordering::SeqCst); None })
    }
}
impl Drop for Reading {
    fn drop(&mut self) {
        READING.fetch_sub(1, Ordering::SeqCst);
    }
}

pub fn handle(app: &App, method: &str, op: &str, query: &str, b: &mut Value, cookie: &str, ip: &str) -> (u16, Value) {
    let q = |k: &str| query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k).map(|(_, v)| v)).unwrap_or("");
    match (method, op) {
        ("GET", "offers") => {
            if !name_ok(q("service")) {
                return (400, json!({"error": "service: 1-32 of a-z, 0-9 and -"}));
            }
            if !crate::public::allow(&format!("svcoffers:{ip}"), 300, 300) {
                return (429, json!({"error": "too many requests"}));
            }
            (200, json!({"offers": listed(&st().lock().unwrap(), q("service"), crate::now())}))
        }
        ("POST", "ask") => ask(app, b, cookie, ip),
        ("GET", "answers") => answers(q("ask"), q("wait").parse().unwrap_or(25)),
        ("POST", "stop") => {
            let peer = st().lock().unwrap().asks.remove(b["ask"].as_str().unwrap_or("")).map(|a| a.peer);
            peer.iter().for_each(|p| maybe_done(p));
            (200, json!({"ok": true}))
        }
        _ => (404, json!({"error": "unknown"})),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::Signer;

    #[test]
    fn nodes_get_their_tag() {
        let tags = HashMap::from([("aa".to_string(), "omen".to_string())]);
        let mut v = json!({"holders": [{"owner": "aa", "node": "a", "tag": null}, {"owner": "bb", "node": "b", "tag": null, "keys": [{"owner": "aa", "node": "a", "tag": null}]}], "owner": "aa"});
        fill_tags(&mut v, &tags);
        assert_eq!(v, json!({"holders": [{"owner": "aa", "node": "a", "tag": "omen"}, {"owner": "bb", "node": "b", "tag": null, "keys": [{"owner": "aa", "node": "a", "tag": "omen"}]}], "owner": "aa"}));
    }

    /// Wie erreichbar: eigener Name, von anderen als Vermittlerin genannt, sonst ueber die eigenen Vermittler
    #[test]
    fn ways_to_an_arcade() {
        let mut s = St::default();
        let (a, r) = ("aa".repeat(32), "bb".repeat(32));
        s.offers.insert(("x".into(), a.clone()), json!({"name": null, "at": 5, "via": [{"id": r, "at": "1.2.3.4:8421"}]}));
        s.offers.insert(("y".into(), a.clone()), json!({"name": null, "at": 9, "via": [{"id": r, "at": "5.6.7.8:8421"}]}));
        s.offers.insert(("x".into(), r.clone()), json!({"name": "", "at": 5}));
        assert_eq!(ways(&s, &a), (vec![], vec![json!({"id": r, "at": "5.6.7.8:8421"})]));
        assert_eq!(ways(&s, &r).0, vec!["1.2.3.4:8421".to_string(), "5.6.7.8:8421".to_string()]);
    }

    fn offer(key: u8, service: &str, at: u64, body: Value) -> Value {
        let k = ed25519_dalek::SigningKey::from_bytes(&[key; 32]);
        let mut h = json!({"t": "sv", "op": "offer", "s": service, "o": hex::encode(k.verifying_key().to_bytes()), "at": at, "tag": "shöp", "name": "wss://a.example/mesh", "pay_to": "nX", "body": body});
        h["sig"] = json!(hex::encode(k.sign(canon(&h).as_bytes()).to_bytes()));
        h
    }

    #[test]
    fn offers_are_signed_fresh_and_the_newest_wins() {
        let (mut s, now) = (St::default(), 10_000);
        on_offer(&mut s, &offer(1, "models", now, json!({"n": 1})), now);
        on_offer(&mut s, &offer(1, "models", now - 5, json!({"n": 0})), now);
        let mut forged = offer(2, "models", now, json!({"n": 1}));
        forged["pay_to"] = json!("nThief");
        on_offer(&mut s, &forged, now);
        on_offer(&mut s, &offer(3, "models", now - KEEP - 1, json!({})), now);
        on_offer(&mut s, &offer(3, "models", now + 700, json!({})), now);
        on_offer(&mut s, &offer(3, "Models!", now, json!({})), now);
        on_offer(&mut s, &offer(4, "models", now, json!({"x": "a".repeat(MAX_OFFER)})), now);
        let l = listed(&s, "models", now);
        assert_eq!((l.len(), &l[0]["offer"], &l[0]["tag"], &l[0]["linked"]), (1, &json!({"n": 1}), &json!("shöp"), &json!(false)));
        assert!(listed(&s, "voice", now).is_empty() && listed(&s, "models", now + KEEP + 1).is_empty());
        // zurueckgezogen: ohne Inhalt
        on_offer(&mut s, &offer(1, "models", now + 1, Value::Null), now);
        assert!(listed(&s, "models", now).is_empty());
        assert_eq!(s.offer_bytes, s.offers.values().map(|x| x.to_string().len()).sum::<usize>());
    }

    fn fresh() -> Ask {
        let t = Instant::now();
        Ask { who: "w".into(), peer: "p".into(), id: 1, until: t, heard: t, polled: t, want: 0, ahead: BTreeMap::new(), out: VecDeque::new(), held: 0, given: 0, total: 0, over: None, bell: Default::default() }
    }

    #[test]
    fn answers_come_in_order_whatever_the_mesh_does() {
        let f = |seq: u64, end: bool, n: u64| json!({"op": "a", "seq": seq, "end": end, "ev": {"n": n}});
        let mut a = fresh();
        a.take(f(1, false, 1), b"xy".to_vec());
        assert!(a.out.is_empty());
        a.take(f(0, false, 0), vec![]);
        a.take(f(0, false, 9), vec![]);   // noch einmal
        a.take(f(3, true, 3), vec![]);
        assert!(a.over.is_none());
        a.take(f(2, false, 2), vec![]);
        assert_eq!(a.out.iter().map(|v| v["ev"]["n"].as_u64().unwrap()).collect::<Vec<_>>(), [0, 1, 2]);
        assert_eq!(a.out[1]["blob"], "eHk=");
        assert_eq!(a.over, Some(Ok(json!({"n": 3}))));
        // ein Fehler zaehlt, wo immer er steht
        let mut a = fresh();
        a.take(json!({"op": "a", "seq": 7, "end": true, "err": "nope"}), vec![]);
        assert_eq!(a.over, Some(Err("nope".into())));
        let mut a = fresh();
        a.take(json!({"op": "a", "end": true}), vec![]);
        assert!(matches!(a.over, Some(Err(_))));
        let mut a = fresh();
        (1..=AHEAD as u64 + 1).for_each(|i| a.take(f(i, false, i), vec![]));
        assert!(matches!(a.over, Some(Err(_))));
    }

    #[test]
    fn a_grant_is_the_players_own_and_short() {
        let (now, to) = (1_800_000_000, "ab".repeat(32));
        assert_eq!(grant_of(&Value::Null, None, "models", &to, now), Ok(Value::Null));
        let g = json!({"address": "nA", "expires": now + 100, "sig": "x"});
        assert!(grant_of(&g, None, "models", &to, now).is_err());
        assert!(grant_of(&g, Some("nB"), "models", &to, now).unwrap_err().contains("not the ARCADE address"));
        assert!(grant_of(&g, Some("nA"), "models", &to, now).unwrap_err().contains("signature"));
        assert!(grant_of(&json!({"address": "nA", "expires": now + 3 * GRANT_DAY, "sig": "x"}), Some("nA"), "models", &to, now).unwrap_err().contains("a day"));
        assert_eq!(grant_words("models", "ab", "nA", 7), "arcade-svc grant models ab nA 7");
    }
}
