//! Raeume fuer App-Fenster (Stufe D der App-Laufzeit): das App-Fenster einer freigeschalteten App tritt fuer seine
//! Seite einem Raum bei; meshd (rooms.rs) bringt ihn ins Mesh. Der Raum im Mesh heisst "<Seite>/<Raum>": jede App
//! bleibt in ihren eigenen Raeumen, wie bei den Arcades (web/realtime.py room_key).
//!
//! Spieler sind Gaeste (guest-<8 hex>) oder angemeldete Konten mit Nachweis (siehe "wer ist wer"). Ein Platz
//! (Sitz) gehoert zu einer Marke (token), die nur das App-Fenster kennt; die Seite in der Sandbox sieht sie nie.
//!
//! HTTP nur auf 127.0.0.1 (ADMIN_RT_LISTEN, Standard :8099; Caddy reicht /rt/* der Arcade-Seite hierher), ein Faden
//! je Anfrage (Long-Polling haelt Verbindungen offen):
//!   GET  /rt/hello                   -> {online, cert, who, sign: {message, expires}} (was zu signieren ist)
//!   POST /rt/join  {page, room[, game, address, sig, expires]} -> {ok, token, me, members, online}
//!   POST /rt/send  {token, data}     (hoechstens 512 Bytes)
//!   POST /rt/fast  {token, msgs: [{to, data|b64, reliable}]} -> {done}: schnelle Daten an einzelne Spieler (meshd fast.rs)
//!   GET  /rt/lanes?token=            -> {lanes: {Spieler: direct|relay}}: wen dieser Weg gerade erreicht
//!   POST /rt/leave {token}
//!   GET  /rt/poll?token=&wait=25     -> {ok, events: [{type, member, data}]}; haelt den Platz am Leben
//! Ein Platz ohne Abfrage seit 40 s wird geraeumt. Anklingeln (/rt/ring, /rt/rings): rings.rs. Dienste
//! anderer Arcades (/rt/svc/*): svc.rs.

use std::collections::{HashMap, VecDeque};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use serde_json::{json, Value};

use crate::{log, App};

const IDLE: Duration = Duration::from_secs(40);
const TOUCH_EVERY: Duration = Duration::from_secs(8);
const MAX_SEATS: usize = 2000;
const ROOM_MAX: usize = 60;
const QUEUE: usize = 500;
/// So viele schnelle Nachrichten je Anfrage, so gross darf sie sein
const FAST_BATCH: usize = 32;
const FAST_BODY: u64 = 256 * 1024;

struct Seat {
    /// Gast mit Wegwerf-Adresse (GUEST_PASS)
    pass: bool,
    /// die Kette der App (appchain.rs)
    net: &'static str,
    mesh_room: String,
    room: String,
    member: String,
    cred: Option<Value>,
    fast: bool,
    events: VecDeque<Value>,
    polled: Instant,
    /// weckt die Abfrage dieses Platzes (mit st())
    bell: Arc<Condvar>,
}

impl Seat {
    /// Ein Ereignis fuer diesen Platz; ist die Schlange voll, weicht zuerst Schnelles
    fn tell(&mut self, e: Value) {
        if self.events.len() >= QUEUE {
            let i = self.events.iter().position(|e| e["type"] == "fast").unwrap_or(0);
            self.events.remove(i);
        }
        self.events.push_back(e);
        self.bell.notify_all();
    }
}

#[derive(Default)]
struct St {
    seats: HashMap<String, Seat>,
    replies: HashMap<u64, mpsc::Sender<Value>>,
    next: u64,
    node: String,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn writer() -> &'static Mutex<Option<UnixStream>> {
    static W: OnceLock<Mutex<Option<UnixStream>>> = OnceLock::new();
    W.get_or_init(Default::default)
}

pub(crate) fn encode(h: &Value, blob: &[u8]) -> Vec<u8> {
    let head = serde_json::to_vec(h).unwrap();
    let mut v = ((2 + head.len() + blob.len()) as u32).to_be_bytes().to_vec();
    v.extend_from_slice(&(head.len() as u16).to_be_bytes());
    v.extend_from_slice(&head);
    v.extend_from_slice(blob);
    v
}

pub(crate) fn read_local(r: &mut UnixStream) -> std::io::Result<(Value, Vec<u8>)> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if !(2..=80 * 1024).contains(&n) {
        return Err(std::io::Error::other("size"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    let hl = u16::from_be_bytes([b[0], b[1]]) as usize;
    let h: Value = serde_json::from_slice(b.get(2..2 + hl).ok_or_else(|| std::io::Error::other("head"))?).map_err(std::io::Error::other)?;
    Ok((h, b[2 + hl..].to_vec()))
}

/// Ein Raum-Befehl an meshd, mit Antwort (oder Fehler nach 10 s)
/// Ein Rahmen einer bestellten Art an eine verbundene Arcade; ob er ankam, sagt nur ihre Antwort
pub fn send_frame(peer: &str, h: Value) -> bool {
    writer().lock().unwrap().as_mut().is_some_and(|w| w.write_all(&encode(&json!({"op": "send", "peer": peer, "h": h}), b"")).is_ok())
}

pub fn ask(mut h: Value, blob: &[u8]) -> Value {
    let (tx, rx) = mpsc::channel();
    let id = {
        let mut g = st().lock().unwrap();
        g.next += 1;
        let n = g.next;
        g.replies.insert(n, tx);
        g.next
    };
    h["op"] = json!("room");
    h["id"] = json!(id);
    let sent = writer().lock().unwrap().as_mut().is_some_and(|w| w.write_all(&encode(&h, blob)).is_ok());
    let r = if sent { rx.recv_timeout(Duration::from_secs(10)).unwrap_or(json!({"ok": false, "error": "meshd did not answer"})) } else { json!({"ok": false, "error": "the mesh is not reachable from this arcade right now"}) };
    st().lock().unwrap().replies.remove(&id);
    r
}

// ------------------------------------------------------------------ wer ist wer (mesh/service.py _vouch)
//
// Ein Spieler ist ein Gast (guest-<8 hex>, ohne Nachweis) oder seine Adresse (ARCADE-Form) mit einem Nachweis
// cred = {"a": Adresse, "x": Ablauf, "s": Signatur}: sein Browser hat mit dem Schluessel der Adresse (wie
// signmessage) die Worte cert_message(Netz, Knoten, Adresse, Ablauf) signiert - Knoten ist die Arcade, ueber die er
// spielt. Ein Nachweis gilt hoechstens einen Tag (und eine Stunde Spiel). Fremde Mitglieder ohne gueltigen
// Nachweis (und ohne Gastnamen) erreichen die App nie.

/// Netz der Raeume, wie arcade-v1 realtime.rs cert_words (meshsvc::NET). Die Worte muessen auf den Buchstaben gleich sein:
/// mit einem anderen Namen gelten unsere Spieler auf anderen Arcades als unbewiesen, und deren Spieler hier
pub const NETWORK: &str = "arcade-main";
const CERT_DAYS: u64 = 1;

pub fn cert_message(node: &str, address: &str, expires: u64) -> String {
    format!("arcade-realtime\n{NETWORK}\n{node}\n{address}\n{expires}")
}

/// Wann ein jetzt gemachter Nachweis ablaeuft: ein Tag, auf die Stunde (zweimal fragen = dieselben Worte)
pub fn expiry(now: u64) -> u64 {
    (now / 3600 + 1) * 3600 + (CERT_DAYS * 86400 - 3600)
}

pub fn is_guest(m: &str) -> bool {
    m.len() == 14 && m.starts_with("guest-") && m[6..].bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Belegt `cred` den Spieler `member`, der ueber den Knoten `origin` spielt? (ohne Zwischenspeicher)
pub fn vouch_at(origin: &str, member: &str, cred: Option<&Value>, now: u64, verify: impl Fn(&str, &str, &str) -> bool) -> bool {
    let Some(c) = cred.filter(|c| !c.is_null()) else { return is_guest(member) };
    let (Some(a), Some(x), Some(s)) = (c["a"].as_str(), c["x"].as_u64(), c["s"].as_str()) else { return false };
    if a != member || !(now < x && x <= now + CERT_DAYS * 86400 + 3600) {
        return false;
    }
    verify(a, s, &cert_message(origin, a, x))
}

fn vetted() -> &'static Mutex<HashMap<String, (bool, Instant)>> {
    static V: OnceLock<Mutex<HashMap<String, (bool, Instant)>>> = OnceLock::new();
    V.get_or_init(Default::default)
}

/// Mit Zwischenspeicher (gute 10 min, schlechte 1 min; wie node.py _vet)
pub fn vouch(origin: &str, member: &str, cred: Option<&Value>) -> bool {
    let key = format!("{origin}|{member}|{}", cred.map(|c| c.to_string()).unwrap_or_default());
    if let Some((ok, until)) = vetted().lock().unwrap().get(&key) {
        if *until > Instant::now() {
            return *ok;
        }
    }
    let ok = vouch_at(origin, member, cred, crate::now(), |a, s, m| crate::verify_message(s, m, a));
    let mut v = vetted().lock().unwrap();
    if v.len() > 20_000 {
        v.clear();
    }
    v.insert(key, (ok, Instant::now() + Duration::from_secs(if ok { 600 } else { 60 })));
    ok
}

fn the_app() -> &'static OnceLock<Arc<App>> {
    static A: OnceLock<Arc<App>> = OnceLock::new();
    &A
}

/// Ein Spielname wie in v1 (realtime.rs game_ok). Kein "!" und kein "/": so kommt keine App in die Raeume von rings.rs
fn game_ok(g: &str) -> bool {
    !g.is_empty() && g.len() <= 64 && g.bytes().all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
}

/// Der Raum im Mesh: "<Spiel>/<Raum>", ohne Spielname gilt die Seite. Nur so trifft man die Spieler anderer Arcades und
/// anderer Fassungen desselben Spiels. Ein Gast mit Wegwerf-Adresse kommt nur in die Raeume der App, die ihn einlaesst.
fn mesh_name(page: &str, game: &str, room: &str, pass: bool) -> Option<String> {
    if pass && !game.is_empty() && !GUEST_PASS.contains(&(page, game)) {
        return None;
    }
    let game = if game.is_empty() { page } else { game };
    game_ok(game).then(|| format!("{game}/{room}"))
}

/// Ein Mitglied, wie die App es sieht (web/realtime.py who): {id, node, address, tag, guest}
fn member_of(m: &str, node: &str, cred: Option<&Value>, net: &str) -> Value {
    let address = cred.and_then(|c| c["a"].as_str()).map(String::from);
    let tag = address.as_ref().and_then(|a| the_app().get().and_then(|app| crate::appchain::tag(app, net, a)));
    json!({"id": m, "node": &node[..16.min(node.len())], "address": address, "tag": tag, "guest": address.is_none()})
}

/// Ereignis von meshd an alle Plaetze in diesem Raum (ausser dem, der es selbst ausgeloest hat). Ein Mitglied ohne
/// gueltigen Nachweis kommt nicht an (ein Verlassen schon: es nimmt niemandem etwas).
fn deliver(h: &Value, blob: &[u8]) {
    let room = h["room"].as_str().unwrap_or("");
    let member = h["member"].as_str().unwrap_or("");
    let node = h["node"].as_str().unwrap_or("");
    let cred = h.get("cred").filter(|c| c.is_object());
    if room.starts_with(crate::rings::ROOM) {
        if h["type"] == "message" {
            crate::rings::heard(room, node, blob);
        }
        return;
    }
    if h["type"] != "leave" && !vouch(node, member, cred) {
        return;
    }
    // der @Name gilt auf der Kette der App, die zuhoert; im selben Raum koennen es verschiedene sein. Nachgeschlagen wird
    // ohne die Sperre: das fragt das Ledger, und solange stuenden alle Raeume
    let nets: std::collections::HashSet<&'static str> = st().lock().unwrap().seats.values().filter(|s| s.mesh_room == room).map(|s| s.net).collect();
    let who: HashMap<&'static str, Value> = nets.into_iter().map(|n| (n, member_of(member, node, cred, n))).collect();
    let mut g = st().lock().unwrap();
    let me = g.node.clone();
    let fast = h["type"] == "fast" || h["type"] == "fastb";
    for s in g.seats.values_mut().filter(|s| s.mesh_room == room && !(s.member == member && node == me)
        && (!fast || s.fast && h["to"].as_array().is_some_and(|t| t.iter().any(|x| x == s.member.as_str())))) {
        let Some(who) = who.get(s.net) else { continue };   // eben erst gekommen: hat die Liste schon beim Beitritt
        let mut e = json!({"room": s.room, "type": h["type"], "member": who});
        if h["type"] == "message" {
            e["data"] = json!(String::from_utf8_lossy(blob));
        } else if h["type"] == "fast" {
            e["data"] = json!(String::from_utf8_lossy(blob));
        } else if fast {
            e["type"] = json!("fast");
            e["b64"] = json!(base64::engine::general_purpose::STANDARD.encode(blob));
        }
        s.tell(e);
    }
}

/// Die Verbindung zu meshd (Art "rooms"); nach einem Abbruch werden alle Plaetze wieder angemeldet
fn mesh_loop() {
    loop {
        let path = std::env::var("ADMIN_MESHD_EXT").unwrap_or_else(|_| "/run/meshd/ext.sock".into());
        if let Ok(mut s) = UnixStream::connect(&path) {
            let _ = s.write_all(&encode(&json!({"op": "hello", "kinds": ["rooms", "sh"]}), b""));
            *writer().lock().unwrap() = s.try_clone().ok();
            // Plaetze von vorher wieder hinein (meshd wurde neu gestartet)
            let again: Vec<(String, String, String, Option<Value>, bool)> =
                st().lock().unwrap().seats.iter().map(|(t, s)| (t.clone(), s.mesh_room.clone(), s.member.clone(), s.cred.clone(), s.fast)).collect();
            if !again.is_empty() {
                std::thread::spawn(move || {
                    for (t, room, member, cred, fast) in again {
                        let mut q = json!({"do": "join", "room": room, "member": member, "fast": fast});
                        if let Some(c) = cred {
                            q["cred"] = c;
                        }
                        let r = ask(q, b"");
                        if let Some(s) = st().lock().unwrap().seats.get_mut(&t) {
                            s.tell(json!({"room": s.room, "type": if r["ok"] == true { "rejoined" } else { "closed" }, "member": {"id": s.member}}));
                        }
                    }
                });
            }
            loop {
                let Ok((h, blob)) = read_local(&mut s) else { break };
                match h["op"].as_str() {
                    Some("hello") => st().lock().unwrap().node = h["node"].as_str().unwrap_or("").to_string(),
                    Some("room-reply") => {
                        let id = h["id"].as_u64().unwrap_or(0);
                        if let Some(tx) = st().lock().unwrap().replies.remove(&id) {
                            let _ = tx.send(h);
                        }
                    }
                    Some("room-event") => deliver(&h, &blob),
                    Some("frame") => {
                        let peer = h["peer"].as_str().unwrap_or("");
                        crate::relay::heard(peer, &h["h"]);
                        crate::ordlent::heard(peer, &h["h"], &blob);
                    }
                    _ => {}
                }
            }
            *writer().lock().unwrap() = None;
            for s in st().lock().unwrap().seats.values_mut() {
                s.tell(json!({"room": s.room, "type": "reconnecting", "member": {"id": s.member}}));
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// Alle TOUCH_EVERY: Plaetze, die abgefragt werden, bei meshd am Leben halten; verlassene raeumen
fn keeper() {
    loop {
        std::thread::sleep(TOUCH_EVERY);
        crate::rings::keeper();
        let (live, gone): (Vec<(String, String)>, Vec<(String, String, String)>) = {
            let mut g = st().lock().unwrap();
            let gone: Vec<String> = g.seats.iter().filter(|(_, s)| s.polled.elapsed() > IDLE).map(|(t, _)| t.clone()).collect();
            let gone: Vec<(String, String, String)> = gone.into_iter().filter_map(|t| g.seats.remove(&t).map(|s| (t, s.mesh_room, s.member))).collect();
            (g.seats.values().map(|s| (s.mesh_room.clone(), s.member.clone())).collect(), gone)
        };
        for (room, member) in live {
            let _ = ask(json!({"do": "touch", "room": room, "member": member}), b"");
        }
        for (_, room, member) in gone {
            let _ = ask(json!({"do": "leave", "room": room, "member": member}), b"");
        }
    }
}

fn token() -> String {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).ok();
    hex::encode(b)
}

/// GET /rt/hello: ist das Mesh da, wer waere ich, was waere zu signieren (web/realtime.py realtime_hello)
/// ?page=<txid>: man spielt als die Adresse auf der Kette dieser App (Nutzer 2026-12-22); ?net=arctest: die
/// ARCADE-Adresse, mit der man anklingelt
/// Apps, deren Raeume nur Spieler mit bewiesener Adresse zulassen und in die auch Gaeste duerfen (Nutzer 2026-12-23,
/// "lass die doch rein"). Der Browser des Gastes macht sich dafuer einen Wegwerf-Schluessel, nur fuer dieses Fenster,
/// und beweist dessen Adresse wie ein Konto. Nur solche Apps, in denen niemand einem Mitspieler Geld schickt: was an
/// eine Wegwerf-Adresse geht, ist verloren.
/// Je App ihre Seite und der Spielname, den sie ihren Raeumen gibt
const GUEST_PASS: &[(&str, &str)] = &[("a7ba0bc5073826262860225694c993293c2066f6e166be01c879fc1153cbb662", "videocall")]; // Video Call

fn guests_welcome(page: &str) -> bool {
    GUEST_PASS.iter().any(|(p, _)| *p == page)
}

/// Die Adresse eines Gast-Ausweises: genau in der Schreibweise der Kette der App, sonst keine
fn pass_address(page: &str, address: &str) -> Option<String> {
    let net = crate::appchain::of_page(page);
    let a = crate::appchain::address(net, &crate::home::key_hash(address)?);
    (guests_welcome(page) && a == address).then_some(a)
}

fn hello(query: &str, cookie: &str) -> (u16, Value) {
    let net = match query {
        "net=arctest" => crate::arc::NET,
        q => crate::appchain::of_page(q.split('&').find_map(|kv| kv.strip_prefix("page=")).unwrap_or("")),
    };
    let node = st().lock().unwrap().node.clone();
    if node.is_empty() {
        return (200, json!({"ok": true, "online": false, "why": "the mesh is not reachable from this arcade right now"}));
    }
    let x = expiry(crate::now());
    let mut out = json!({"ok": true, "online": true, "cert": {"network": NETWORK, "node": node, "expires": x}});
    match crate::public::account_of(cookie, net) {
        Some((_, address)) => {
            let tag = the_app().get().and_then(|app| crate::appchain::tag(app, net, &address));
            out["who"] = json!({"kind": "account", "address": address, "tag": tag});
            out["sign"] = json!({"message": cert_message(&node, &address, x), "expires": x});
        }
        None => out["who"] = json!({"kind": "guest", "address": null, "tag": null}),
    }
    if query.split('&').find_map(|kv| kv.strip_prefix("page=")).is_some_and(guests_welcome) {
        out["pass"] = json!({"pkh": crate::appchain::pkh(net)});
    }
    (200, out)
}

/// Der Knoten, ueber den hier gespielt wird (leer: meshd ist nicht da)
pub fn node() -> String {
    st().lock().unwrap().node.clone()
}

/// Ist das die Seite einer freigeschalteten App?
pub fn page_allowed(app: &App, page: &str) -> bool {
    std::env::var("ADMIN_RT_ANY_PAGE").as_deref() == Ok("1") && std::env::var("ADMIN_ONLY").as_deref() == Ok("share")
        || crate::apps::public_list(app)["apps"].as_array().is_some_and(|a| a.iter().any(|x| x["page"] == page))
}

fn join(app: &App, b: &Value, cookie: &str) -> (u16, Value) {
    let page = b["page"].as_str().unwrap_or("").to_ascii_lowercase();
    let room = b["room"].as_str().unwrap_or("");
    if room.is_empty() || room.chars().count() > ROOM_MAX || room.chars().any(|c| (c as u32) < 32) {
        return (400, json!({"ok": false, "error": format!("a room is a name of 1 to {ROOM_MAX} characters")}));
    }
    // nur fuer Seiten freigeschalteter Apps
    if !page_allowed(app, &page) {
        return (403, json!({"ok": false, "error": "this app is not enabled on this arcade"}));
    }
    if st().lock().unwrap().seats.len() >= MAX_SEATS {
        return (503, json!({"ok": false, "error": "this arcade has no room for more players right now"}));
    }
    // mit Nachweis: nur das angemeldete Konto, nur seine Adresse, und die Signatur muss stimmen
    let pass = b["pass"] == true;
    let mut cred: Option<Value> = None;
    if b["sig"].as_str().is_some_and(|s| !s.is_empty()) {
        let mine = if pass {
            let Some(a) = pass_address(&page, b["address"].as_str().unwrap_or("")) else { return (403, json!({"ok": false, "error": "guests have no address in this app"})) };
            a
        } else {
            let Some((_, a)) = crate::public::account_of(cookie, crate::appchain::of_page(&page)) else { return (401, json!({"ok": false, "error": "sign in to play as yourself"})) };
            a
        };
        let address = mine.clone();
        if b["address"].as_str().is_some_and(|a| !crate::home::same_key(a, &mine)) {
            return (403, json!({"ok": false, "error": "that is not the address of the account signed in here"}));
        }
        let node = st().lock().unwrap().node.clone();
        let c = json!({"a": address, "x": b["expires"].as_u64().unwrap_or(0), "s": b["sig"]});
        if node.is_empty() || !vouch(&node, &address, Some(&c)) {
            return (400, json!({"ok": false, "error": "that signature does not prove this account's address"}));
        }
        cred = Some(c);
    }
    let member = match &cred {
        Some(c) => c["a"].as_str().unwrap_or("").to_string(),
        None => {
            let mut r = [0u8; 4];
            getrandom::getrandom(&mut r).ok();
            format!("guest-{}", hex::encode(r))
        }
    };
    let Some(mesh_room) = mesh_name(&page, b["game"].as_str().unwrap_or(""), room, pass) else {
        return (400, json!({"ok": false, "error": "a game is a name of 1 to 64 letters, digits or . _ : -"}));
    };
    let net = crate::appchain::of_page(&page);
    let fast = b["fast"] == true;
    let mut q = json!({"do": "join", "room": mesh_room, "member": member, "fast": fast});
    if let Some(c) = &cred {
        q["cred"] = c.clone();
    }
    let said = ask(q, b"");
    if said["ok"] != true {
        return (200, json!({"ok": true, "online": false, "why": said["error"]}));
    }
    let node = said["node"].as_str().unwrap_or("").to_string();
    let members: Vec<Value> = said["members"].as_array().into_iter().flatten()
        .filter_map(|m| {
            let (id, n, c) = (m["member"].as_str().unwrap_or(""), m["node"].as_str().unwrap_or(&node), m.get("cred").filter(|c| c.is_object()));
            vouch(n, id, c).then(|| member_of(id, n, c, net))
        })
        .collect();
    let me = member_of(&member, &node, cred.as_ref(), net);
    let t = token();
    st().lock().unwrap().seats.insert(t.clone(), Seat { net, mesh_room, room: room.to_string(), member: member.clone(), cred: cred.clone(), pass, fast, events: VecDeque::new(), polled: Instant::now(), bell: Default::default() });
    (200, json!({"ok": true, "online": true, "token": t, "me": me, "members": members}))
}

fn seat_of(b: &Value) -> Option<(String, String)> {
    let g = st().lock().unwrap();
    g.seats.get(b["token"].as_str()?).map(|s| (s.mesh_room.clone(), s.member.clone()))
}

fn handle(app: &App, method: &str, path: &str, query: &str, b: &Value, cookie: &str) -> (u16, Value) {
    match (method, path) {
        ("GET", "/rt/hello") => hello(query, cookie),
        ("POST", "/rt/join") => join(app, b, cookie),
        ("POST", "/rt/send") => {
            let Some((room, member)) = seat_of(b) else { return (404, json!({"ok": false, "error": "no such seat"})) };
            let data = b["data"].as_str().unwrap_or("");
            if data.len() > 512 {
                return (400, json!({"ok": false, "error": "a message is at most 512 bytes"}));
            }
            let r = ask(json!({"do": "send", "room": room, "member": member}), data.as_bytes());
            (200, r)
        }
        ("POST", "/rt/fast") => {
            let Some((room, member)) = seat_of(b) else { return (404, json!({"ok": false, "error": "no such seat"})) };
            let mut done = 0;
            for m in b["msgs"].as_array().into_iter().flatten().take(FAST_BATCH) {
                let bin = m["b64"].is_string();
                let data = if bin { base64::engine::general_purpose::STANDARD.decode(m["b64"].as_str().unwrap_or("")).unwrap_or_default() } else { m["data"].as_str().unwrap_or("").as_bytes().to_vec() };
                let r = ask(json!({"do": "fast", "room": room, "member": member, "to": m["to"], "rel": m["reliable"] == true, "bin": bin}), &data);
                // zu schnell: der Browser versucht es ab hier gleich noch einmal
                if r["error"] == "too fast" {
                    return (200, json!({"ok": true, "done": done, "wait": true}));
                }
                done += 1;
            }
            (200, json!({"ok": true, "done": done}))
        }
        ("GET", "/rt/lanes") => {
            let t = query.strip_prefix("token=").unwrap_or("");
            let Some((room, member)) = seat_of(&json!({"token": t})) else { return (404, json!({"ok": false, "error": "no such seat"})) };
            (200, ask(json!({"do": "lanes", "room": room, "member": member}), b""))
        }
        // STUN und Relay fuer die Verbindungen der Browser untereinander (relay.rs)
        ("GET", "/rt/ice") => {
            let t = query.strip_prefix("token=").unwrap_or("");
            let Some((_, member)) = seat_of(&json!({"token": t})) else { return (404, json!({"ok": false, "error": "no such seat"})) };
            // ein Gast bleibt hier Gast, auch mit Ausweis: Relay-Zugaenge nur fuer Angemeldete
            let pass = st().lock().unwrap().seats.get(t).is_some_and(|s| s.pass);
            (200, crate::relay::ice(&member, pass || is_guest(&member)))
        }
        ("GET", "/rt/rings") => crate::rings::waiting(app, query, cookie),
        ("GET", "/rt/ring") => crate::rings::get(app, query, cookie),
        ("POST", "/rt/ring") => crate::rings::send(app, b, cookie),
        ("POST", "/rt/leave") => {
            let t = b["token"].as_str().unwrap_or("").to_string();
            let seat = st().lock().unwrap().seats.remove(&t);
            if let Some(s) = seat {
                s.bell.notify_all();
                let _ = ask(json!({"do": "leave", "room": s.mesh_room, "member": s.member}), b"");
            }
            (200, json!({"ok": true}))
        }
        ("GET", "/rt/poll") => {
            let t = query.split('&').find_map(|kv| kv.strip_prefix("token=")).unwrap_or("").to_string();
            let wait = query.split('&').find_map(|kv| kv.strip_prefix("wait=")).and_then(|w| w.parse().ok()).unwrap_or(25u64).min(30);
            let until = Instant::now() + Duration::from_secs(wait);
            let mut g = st().lock().unwrap();
            loop {
                let Some(s) = g.seats.get_mut(&t) else { return (404, json!({"ok": false, "error": "no such seat"})) };
                s.polled = Instant::now();
                let left = until.saturating_duration_since(s.polled);
                if !s.events.is_empty() || left.is_zero() {
                    let ev: Vec<Value> = s.events.drain(..).collect();
                    return (200, json!({"ok": true, "events": ev}));
                }
                let bell = s.bell.clone();
                g = bell.wait_timeout(g, left).unwrap().0;
            }
        }
        _ => (404, json!({"ok": false, "error": "unknown"})),
    }
}

pub fn serve(app: Arc<App>, listen: String) {
    if !listen.starts_with("127.0.0.1:") {
        return log("rt: nur auf 127.0.0.1");
    }
    let server = match tiny_http::Server::http(&listen) {
        Ok(s) => s,
        Err(e) => return log(&format!("rt: kann nicht auf {listen} lauschen: {e}")),
    };
    let _ = the_app().set(app.clone());
    std::thread::spawn(mesh_loop);
    crate::svc::start();
    std::thread::spawn(keeper);
    log(&format!("Raeume fuer App-Fenster auf {listen}"));
    for mut req in server.incoming_requests() {
        let app = app.clone();
        std::thread::spawn(move || {
            let mut body = String::new();
            // eine Frage an einen Dienst (svc.rs) darf gross sein, aber nur wenige zugleich
            let reading = if req.url() == "/rt/svc/ask" { crate::svc::Reading::start() } else { None };
            let most = if req.url() == "/rt/fast" { FAST_BODY } else if reading.is_some() { crate::svc::MAX_ASK } else { 8 * 1024 };
            let _ = req.as_reader().take(most).read_to_string(&mut body);
            let mut b: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            drop(body);
            let url = req.url().to_string();
            let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
            let cookie = req.headers().iter().find(|x| x.field.equiv("Cookie")).map(|x| x.value.as_str().to_string()).unwrap_or_default();
            let (code, v) = match path.strip_prefix("/rt/svc/") {
                Some("ask") if b.is_null() => (413, json!({"error": format!("unreadable, or too large: a question is at most {} MB", crate::svc::MAX_ASK >> 20)})),
                Some(op) => {
                    // Caddy setzt X-Forwarded-For (fremde Angaben des Clients verwirft es)
                    let ip = req.headers().iter().find(|x| x.field.equiv("X-Forwarded-For")).map(|x| x.value.as_str().split(',').next().unwrap_or("").trim().to_string()).unwrap_or_default();
                    crate::svc::handle(&app, req.method().as_str(), op, query, &mut b, &cookie, &crate::public::net_key(&ip))
                }
                None => handle(&app, req.method().as_str(), path, query, &b, &cookie),
            };
            drop(reading);
            let h = |s: &str| s.parse::<tiny_http::Header>().unwrap();
            let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code)
                .with_header(h("Content-Type: application/json; charset=utf-8")).with_header(h("Cache-Control: no-store")));
        });
    }
    // Sicherheits-Fix 2026-12-20 (A-03): die Annahme endete (z.B. keine fds mehr): neu starten statt still tot
    log("rt: Annahme beendet - Prozess endet, admin-supervise startet neu");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guest_pass_only_where_allowed_and_in_the_chains_own_form() {
        let page = GUEST_PASS[0].0;
        let a = crate::appchain::address(crate::appchain::of_page(page), &[7; 20]);
        assert_eq!(pass_address(page, &a), Some(a.clone()));
        assert_eq!(pass_address(&"ab".repeat(32), &a), None, "andere App");
        assert_eq!(pass_address(page, "guest-0a1b2c3d"), None);
        assert_eq!(pass_address(page, &format!("{a} ")), None);
        assert_eq!(crate::b58check(crate::appchain::pkh(crate::appchain::of_page(page)), &[7; 20]), a);
    }

    #[test]
    fn a_room_belongs_to_the_game_it_names() {
        let page = "ab".repeat(32);
        assert_eq!(mesh_name(&page, "", "bank", false), Some(format!("{page}/bank")));
        assert_eq!(mesh_name(&page, "ashvale", "bank", false).as_deref(), Some("ashvale/bank"));
        assert_eq!(mesh_name(&page, "ashvale", "bank", true), None, "ein Gast-Ausweis gilt nur in seiner App");
        // Gast und Angemeldete der App treffen sich im selben Raum
        let (call, game) = GUEST_PASS[0];
        assert_eq!(mesh_name(call, game, "r1", true), mesh_name(call, game, "r1", false));
        assert_eq!(mesh_name(call, "ashvale", "bank", true), None);
        for bad in ["arcade!ring", "a/b", "ein spiel", &"x".repeat(65)] {
            assert_eq!(mesh_name(&page, bad, "bank", false), None, "{bad}");
        }
        assert!(!format!("{}", mesh_name(&page, "arcade", "x", false).unwrap()).starts_with(crate::rings::ROOM));
    }

    /// signmessage wie crypto.js signMessage: Pepecoin-Magie, doppeltes sha256, wiederherstellbar, komprimiert
    fn sign(secret: &[u8; 32], msg: &str) -> (String, String) {
        let sk = k256::ecdsa::SigningKey::from_slice(secret).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        let addr = crate::b58check(crate::pkh(), &crate::hash160(&pk));
        let mut d = crate::varint(crate::sig_magic().len());
        d.extend_from_slice(crate::sig_magic().as_bytes());
        d.extend(crate::varint(msg.len()));
        d.extend_from_slice(msg.as_bytes());
        let (sig, rec) = sk.sign_prehash_recoverable(&crate::dsha(&d)).unwrap();
        let mut raw = vec![27 + rec.to_byte() + 4];
        raw.extend_from_slice(&sig.to_bytes());
        (addr, base64::engine::general_purpose::STANDARD.encode(raw))
    }

    const NODE: &str = "473c473c473c473c473c473c473c473c473c473c473c473c473c473c473c473c";
    const OTHER: &str = "3cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc73cc7";
    fn real(a: &str, s: &str, m: &str) -> bool {
        crate::verify_message(s, m, a)
    }

    #[test]
    fn guests_need_no_proof_and_a_proper_name() {
        assert!(vouch_at(NODE, "guest-0a1b2c3d", None, 1000, real));
        assert!(!vouch_at(NODE, "guest-0A1B2C3D", None, 1000, real));
        assert!(!vouch_at(NODE, "guest-123", None, 1000, real));
        assert!(!vouch_at(NODE, "nSomeAddressWithoutProof", None, 1000, real));
    }

    #[test]
    fn a_certificate_proves_its_address_on_its_node() {
        let now = 1_800_000_000;
        let x = expiry(now);
        assert!(x > now && x <= now + 86400 + 3600);
        let (addr, _) = sign(&[5; 32], "");
        let (_, s) = sign(&[5; 32], &cert_message(NODE, &addr, x));
        let c = json!({"a": addr, "x": x, "s": s});
        assert!(vouch_at(NODE, &addr, Some(&c), now, real));
        // auf einem anderen Knoten nicht
        assert!(!vouch_at(OTHER, &addr, Some(&c), now, real));
        // fuer einen anderen Spieler nicht
        let (addr2, _) = sign(&[6; 32], "");
        assert!(!vouch_at(NODE, &addr2, Some(&c), now, real));
        // abgelaufen oder zu lange gueltig
        assert!(!vouch_at(NODE, &addr, Some(&c), x, real));
        let far = now + 3 * 86400;
        let (_, s2) = sign(&[5; 32], &cert_message(NODE, &addr, far));
        assert!(!vouch_at(NODE, &addr, Some(&json!({"a": addr, "x": far, "s": s2})), now, real));
        // ein anderer Schluessel signiert fuer diese Adresse
        let (_, forged) = sign(&[6; 32], &cert_message(NODE, &addr, x));
        assert!(!vouch_at(NODE, &addr, Some(&json!({"a": addr, "x": x, "s": forged})), now, real));
        // unvollstaendig
        assert!(!vouch_at(NODE, &addr, Some(&json!({"a": addr, "x": x})), now, real));
        assert_eq!(cert_message(NODE, "nA", 7), format!("arcade-realtime\narcade-main\n{NODE}\nnA\n7"));
    }
}
