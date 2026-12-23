//! Anklingeln (arcade.realtime.ring / ringed), Wort fuer Wort wie arcade-v1 ringsvc.rs.
//!
//! Eine App bittet, eine Adresse anzuklingeln. Es kommt nur an, wenn beim Angerufenen alles stimmt: er hat das Klingeln
//! bei dieser App eingeschaltet, der Anrufer steht in seinem Adressbuch, der Anrufer beweist seine Adresse (derselbe
//! Nachweis wie im Raum), und es ist nicht zu oft (je Paar alle RING_GAP Sekunden, RING_HOUR je Stunde).
//!
//! Im Mesh: solange der Arcade-Tab eines Kontos offen ist und es bei einer App das Klingeln eingeschaltet hat, haelt die
//! Box den Raum "arcade!ring/<Adresse>". Die Arcade des Anrufers betritt ihn als Gast, sagt den Anruf und bleibt SPEAK_FOR.
//! "!" gehoert in keinen App-Raum ("<Seite>/<Raum>"), so kommt keine App hinein.
//!
//! Adressbuch und Schalter kennt nur der Browser: die Box prueft Nachweis und Takt und reicht weiter, der Browser
//! entscheidet. Anrufe stehen nur im RAM, KEEP Sekunden.
//!
//!   GET  /rt/rings?after=<n>&wait=25              -> {rings: [{id, n, from, tag, page, line, at}]}; haelt den Raum
//!   GET  /rt/ring?id=&page=                       -> {ring: {from, tag, link, line, at} | null} (arcade.realtime.ringed)
//!   POST /rt/ring {page, to, line, link, address, sig, expires} -> {rung, why}

use std::collections::{HashMap, VecDeque};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::{rt, App};

pub const ROOM: &str = "arcade!ring/";
const SPEAK_FOR: Duration = Duration::from_secs(60);
const RING_GAP: u64 = 15;
const RING_HOUR: usize = 30;
const SEND_MINUTE: usize = 20;
const RING_LINE: usize = 80;
const RING_LINK: usize = 200;
/// Der Tab zaehlt so lange als offen, nachdem er zuletzt gefragt hat
const SEEN_FOR: Duration = Duration::from_secs(40);
/// So lange klingelt es, so lange weiss die geoeffnete App noch davon
const SHOW_FOR: u64 = 45;
const KEEP: u64 = 600;
const MAX_SAID: usize = 512;
const MAX_HELD: usize = 2000;
const MAX_HEARD: usize = 1000;

#[derive(Clone)]
struct Ring {
    id: String,
    n: u64,
    from: String,
    to: String,
    page: String,
    at: u64,
    line: String,
    link: String,
}

#[derive(Default)]
struct St {
    /// Raum -> (Gastname, zuletzt gefragt): Raeume, in denen Konten dieser Box erreichbar sind
    held: HashMap<String, (String, Instant)>,
    /// Raum -> (Gastname, letzter Anruf): Raeume, in denen diese Box gerade anklingelt
    speaking: HashMap<String, (String, Instant)>,
    pairs: HashMap<(String, String), Vec<u64>>,
    sent: HashMap<String, Vec<u64>>,
    heard: VecDeque<Ring>,
    n: u64,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn bell() -> &'static Condvar {
    static C: OnceLock<Condvar> = OnceLock::new();
    C.get_or_init(Condvar::new)
}

fn random(n: usize) -> String {
    let mut b = vec![0u8; n];
    getrandom::getrandom(&mut b).ok();
    hex::encode(b)
}

/// Leerraum wird ein Leerzeichen, Steuerzeichen fallen weg
fn clean_line(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ").chars().take(RING_LINE).collect()
}

fn clean_link(text: &str) -> String {
    text.chars().filter(|c| !c.is_control()).take(RING_LINK).collect()
}

fn is_address(s: &str) -> bool {
    (25..=64).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn is_page(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn may(times: &mut Vec<u64>, now: u64, within: u64, most: usize, gap: u64) -> bool {
    times.retain(|t| now.saturating_sub(*t) < within);
    if times.len() >= most || times.last().is_some_and(|t| now.saturating_sub(*t) < gap) {
        return false;
    }
    times.push(now);
    true
}

/// Was ein Anruf sein muss, bevor irgendetwas nachgesehen wird (v1 well_said)
fn well_said(said: &Value, to: &str, origin: &str) -> bool {
    let (caller, page) = (said["f"].as_str().unwrap_or(""), said["app"].as_str().unwrap_or(""));
    said["t"] == "ring" && is_page(page) && is_address(caller) && caller != to && said["to"].as_str() == Some(to) && said["n"].as_str() == Some(origin)
}

/// Ein Wort in einem Klingel-Raum (von rt.rs deliver)
pub fn heard(room: &str, origin: &str, blob: &[u8]) {
    let Some(to) = room.strip_prefix(ROOM) else { return };
    let Ok(said) = serde_json::from_slice::<Value>(blob) else { return };
    if !st().lock().unwrap().held.contains_key(room) || !well_said(&said, to, origin) {
        return;
    }
    let caller = said["f"].as_str().unwrap_or("");
    if !rt::vouch(origin, caller, Some(&json!({"a": caller, "x": said["x"], "s": said["s"]}))) {
        return;
    }
    keep(&mut st().lock().unwrap(), to, &said, crate::now());
    bell().notify_all();
}

fn keep(s: &mut St, to: &str, said: &Value, now: u64) -> bool {
    let caller = said["f"].as_str().unwrap_or("").to_string();
    if !may(s.pairs.entry((caller.clone(), to.to_string())).or_default(), now, 3600, RING_HOUR, RING_GAP) {
        return false;
    }
    s.n += 1;
    let r = Ring { id: random(8), n: s.n, from: caller, to: to.into(), page: said["app"].as_str().unwrap_or("").into(), at: now,
        line: clean_line(said["line"].as_str().unwrap_or("")), link: clean_link(said["link"].as_str().unwrap_or("")) };
    s.heard.push_back(r);
    while s.heard.len() > MAX_HEARD || s.heard.front().is_some_and(|r| now.saturating_sub(r.at) > KEEP) {
        s.heard.pop_front();
    }
    true
}

/// Die Schreibweisen der eigenen Adresse, unter denen eine App jemanden kennt (ARCADE und tPEP)
fn forms(address: &str) -> Vec<String> {
    let mut v: Vec<String> = [crate::arc::NET, "test"].iter().map(|n| crate::appchain::form(n, address)).collect();
    v.dedup();
    v
}

fn enter(room: &str) -> Option<String> {
    let m = format!("guest-{}", random(4));
    (rt::ask(json!({"do": "join", "room": room, "member": m}), b"")["ok"] == true).then_some(m)
}

fn arg<'a>(query: &'a str, k: &str) -> &'a str {
    query.split('&').find_map(|kv| kv.split_once('=').filter(|(n, _)| *n == k)).map(|(_, v)| v).unwrap_or("")
}

fn mine(cookie: &str) -> Option<String> {
    crate::public::account_of(cookie, crate::arc::NET).map(|x| x.1)
}

const SIGN_IN: &str = "sign in first: a ring says who you are";

pub fn waiting(app: &App, query: &str, cookie: &str) -> (u16, Value) {
    let Some(me) = mine(cookie) else { return (401, json!({"ok": false, "error": SIGN_IN})) };
    let after: u64 = arg(query, "after").parse().unwrap_or(0);
    let until = Instant::now() + Duration::from_secs(arg(query, "wait").parse().unwrap_or(25u64).min(30));
    for a in forms(&me) {
        let room = format!("{ROOM}{a}");
        let here = {
            let mut s = st().lock().unwrap();
            let full = s.held.len() >= MAX_HELD;
            match s.held.get_mut(&room) {
                Some(h) => { h.1 = Instant::now(); true }
                None => full,
            }
        };
        if !here {
            if let Some(m) = enter(&room) {
                let old = st().lock().unwrap().held.insert(room.clone(), (m, Instant::now()));
                if let Some((m, _)) = old {   // zwei Tabs zugleich
                    let _ = rt::ask(json!({"do": "leave", "room": room, "member": m}), b"");
                }
            }
        }
    }
    let mut s = st().lock().unwrap();
    let rings = loop {
        let now = crate::now();
        let r: Vec<Ring> = s.heard.iter().filter(|r| r.n > after && now.saturating_sub(r.at) < SHOW_FOR && crate::home::same_key(&r.to, &me)).cloned().collect();
        let left = until.saturating_duration_since(Instant::now());
        if !r.is_empty() || left.is_zero() {
            break r;
        }
        s = bell().wait_timeout(s, left).unwrap().0;
    };
    drop(s);
    let out: Vec<Value> = rings.iter().map(|r| {
        json!({"id": r.id, "n": r.n, "from": crate::appchain::form(crate::arc::NET, &r.from), "tag": crate::appchain::tag(app, crate::arc::NET, &r.from), "page": r.page, "line": r.line, "at": r.at})
    }).collect();
    (200, json!({"ok": true, "rings": out}))
}

/// Der Anruf, aus dem ein App-Fenster geoeffnet wurde: nur fuer den Angerufenen und nur fuer diese App
pub fn get(app: &App, query: &str, cookie: &str) -> (u16, Value) {
    let (id, page) = (arg(query, "id"), arg(query, "page"));
    let Some(me) = mine(cookie) else { return (200, json!({"ok": true, "ring": null})) };
    let r = st().lock().unwrap().heard.iter().find(|r| r.id == id && r.page == page && crate::now().saturating_sub(r.at) <= KEEP && crate::home::same_key(&r.to, &me)).cloned();
    let net = crate::appchain::of_page(page);
    (200, json!({"ok": true, "ring": r.map(|r| json!({"from": crate::appchain::form(net, &r.from), "tag": crate::appchain::tag(app, net, &r.from), "link": r.link, "line": r.line, "at": r.at}))}))
}

pub fn send(app: &App, b: &Value, cookie: &str) -> (u16, Value) {
    let bad = |c: u16, e: &str| (c, json!({"ok": false, "error": e}));
    let Some(me) = mine(cookie) else { return bad(401, SIGN_IN) };
    let page = b["page"].as_str().unwrap_or("").to_string();
    let to = b["to"].as_str().unwrap_or("").trim();
    if !is_page(&page) || !is_address(to) || crate::home::same_key(to, &me) {
        return bad(400, "ring whom, from which app?");
    }
    if !rt::page_allowed(app, &page) {
        return bad(403, "this app is not enabled on this arcade");
    }
    let node = rt::node();
    let cred = json!({"a": me, "x": b["expires"], "s": b["sig"]});
    if node.is_empty() {
        return (200, json!({"ok": true, "rung": false, "why": "this arcade is not on the mesh"}));
    }
    if b["address"].as_str() != Some(me.as_str()) || !rt::vouch(&node, &me, Some(&cred)) {
        return bad(400, "that signature does not prove this account's address");
    }
    let to = crate::appchain::form(crate::arc::NET, to);
    let said = json!({"t": "ring", "f": me, "x": cred["x"], "s": cred["s"], "n": node, "to": to, "app": page,
        "line": clean_line(b["line"].as_str().unwrap_or("")), "link": clean_link(b["link"].as_str().unwrap_or(""))}).to_string();
    if said.len() > MAX_SAID {
        return bad(400, &format!("too long: the ring's line and link are {} bytes more than a ring carries", said.len() - MAX_SAID));
    }
    if !may(st().lock().unwrap().sent.entry(me).or_default(), crate::now(), 60, SEND_MINUTE, 0) {
        return bad(429, "too many rings: wait a minute");
    }
    let room = format!("{ROOM}{to}");
    if rt::ask(json!({"do": "live", "room": room}), b"")["live"] != true {
        return (200, json!({"ok": true, "rung": false, "why": "they cannot be rung for this app right now, or their arcade is away"}));
    }
    let known = st().lock().unwrap().speaking.get_mut(&room).map(|s| { s.1 = Instant::now(); s.0.clone() });
    let member = match known {
        Some(m) => m,
        None => {
            let Some(m) = enter(&room) else { return bad(503, "the mesh did not answer, try again") };
            st().lock().unwrap().speaking.insert(room.clone(), (m.clone(), Instant::now()));
            // die anderen im Raum hoeren zuerst vom Neuen
            std::thread::sleep(Duration::from_millis(300));
            m
        }
    };
    let r = rt::ask(json!({"do": "send", "room": room, "member": member}), said.as_bytes());
    if r["ok"] != true {
        return bad(503, r["error"].as_str().unwrap_or("not sent"));
    }
    (200, json!({"ok": true, "rung": true}))
}

/// Alle 8 s (rt.rs keeper): offene Raeume halten - auch nach einem Neustart von meshd -, die anderen verlassen
pub fn keeper() {
    let (rooms, gone) = {
        let mut s = st().lock().unwrap();
        let mut gone: Vec<(String, String)> = vec![];
        s.held.retain(|r, (m, at)| at.elapsed() <= SEEN_FOR || { gone.push((r.clone(), m.clone())); false });
        s.speaking.retain(|r, (m, at)| at.elapsed() <= SPEAK_FOR || { gone.push((r.clone(), m.clone())); false });
        let now = crate::now();
        s.pairs.retain(|_, t| t.last().is_some_and(|t| now.saturating_sub(*t) < 3600));
        s.sent.retain(|_, t| t.last().is_some_and(|t| now.saturating_sub(*t) < 60));
        while s.heard.front().is_some_and(|r| now.saturating_sub(r.at) > KEEP) {
            s.heard.pop_front();
        }
        (s.held.iter().chain(s.speaking.iter()).map(|(r, (m, _))| (r.clone(), m.clone())).collect::<Vec<_>>(), gone)
    };
    for (room, member) in gone {
        let _ = rt::ask(json!({"do": "leave", "room": room, "member": member}), b"");
    }
    for (room, member) in rooms {
        if rt::ask(json!({"do": "touch", "room": room, "member": member}), b"")["error"] == "not in that room" {
            let _ = rt::ask(json!({"do": "join", "room": room, "member": member}), b"");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ring_is_checked_and_rationed() {
        let (me, you) = ("nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA", "nBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB");
        let page = "ab".repeat(32);
        let said = json!({"t": "ring", "f": you, "to": me, "n": "node", "app": page, "x": 1, "s": "s", "line": " Come\n\tto  play ", "link": "room=1\u{7}"});
        assert!(well_said(&said, me, "node"));
        for (k, v) in [("f", json!(me)), ("to", json!(you)), ("n", json!("other")), ("app", json!("x")), ("t", json!("hi"))] {
            let mut s = said.clone();
            s[k] = v;
            assert!(!well_said(&s, me, "node"), "{k}");
        }
        let mut s = St::default();
        assert!(keep(&mut s, me, &said, 1000));
        assert_eq!((s.heard[0].line.as_str(), s.heard[0].link.as_str(), s.heard[0].n), ("Come to play", "room=1", 1));
        assert!(!keep(&mut s, me, &said, 1014), "15 s apart");
        assert!(keep(&mut s, me, &said, 1015));
        let n = (1..100).filter(|i| keep(&mut s, me, &said, 1015 + i * 20)).count();
        assert_eq!(n + 2, RING_HOUR);
        assert!(s.heard.iter().all(|r| 1015 + 99 * 20 - r.at <= KEEP + 1400), "old ones go");
    }

    #[test]
    fn a_person_is_reached_by_the_address_an_app_knows() {
        let a = crate::appchain::address(crate::arc::NET, &[7; 20]);
        let f = forms(&a);
        assert_eq!(f[0], a);
        assert!(f.contains(&crate::appchain::address("test", &[7; 20])));
        assert_eq!(forms(f.last().unwrap()), f);
        assert_eq!((arg("a=1&id=x&idx=2", "id"), arg("", "id")), ("x", ""));
    }
}
