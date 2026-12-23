//! Der schnelle Weg zwischen Arcades ("fx", wie arcade-v1 fastlane.rs) und die Upload-Grenze der Raeume.
//!
//! Ein Raum mit {fast: true} will viele kleine Nachrichten je Sekunde zwischen seinen Spielern. Kommen zwei Browser nicht
//! direkt zusammen (WebRTC), tragen die Arcades sie selbst: ein "fx"-Rahmen, signiert von der Arcade, die ihn schickt, an
//! genau eine Arcade ("to"), ueber die Verbindung zu ihr oder den Weg, auf dem ihr Raumverkehr kommt.
//!   hi / ho   der Weg steht; wer LANE_LIFE nichts sagte, hat keinen
//!   d         Daten fuer einige Spieler (x) von einem Spieler (m); b: Bytes; rel: zuverlaessig
//! Unzuverlaessiges, das auf Platz wartet, wird durch das Neueste ersetzt (Positionen: nur die letzte zaehlt).
//! meshd bleibt Blatt: Rahmen fuer andere Arcades gibt es nicht weiter.
//!
//! Upload (Plan v1-apps-ledger Schritt 7): alles, was die Raeume verschicken - ins Mesh und an die Browser der eigenen
//! Spieler -, zusammen hoechstens UP_RATE. Die
//! 0,1 MB/s fuers Teilen der Knoten (admin share.rs) gelten daneben und unveraendert.

use super::*;

pub const FX_MAX: usize = 16 * 1024;
const FX_TO_MAX: usize = 64;
const FX_RATE: f64 = 240.0;
const FX_BURST: f64 = 480.0;
/// Rahmen je Sekunde, die von einer Verbindung geprueft werden (die Signatur kostet Rechenzeit)
const LINK_RATE: f64 = 1000.0;
const LINK_BURST: f64 = 2000.0;
const LANE_LIFE: Duration = Duration::from_secs(10);
const HI_DOWN: Duration = Duration::from_secs(2);
const HI_UP: Duration = Duration::from_secs(4);
const FX_SKEW: f64 = 10.0;
const MAX_LANES: usize = 1000;
/// 0,5 MB/s fuer alle Raeume zusammen
const UP_RATE: f64 = 500_000.0;
const UP_BURST: f64 = 1_000_000.0;
/// Verschluesselung und Laengen je Rahmen
const FRAME_EXTRA: usize = 40;
/// Umschlag eines Ereignisses an einen Browser
const EVENT_EXTRA: usize = 200;

#[derive(Default)]
struct Lane {
    heard: Option<Instant>,
    asked: Option<Instant>,
}

pub(super) struct Upload {
    tokens: f64,
    at: Instant,
    pub sent: u64,
    /// Verbindungen zuletzt: eine SUB geht an alle
    pub links: usize,
}

impl Default for Upload {
    fn default() -> Self {
        Upload { tokens: UP_BURST, at: Instant::now(), sent: 0, links: 0 }
    }
}

impl Upload {
    fn free_at(&mut self, now: Instant) -> bool {
        self.tokens = (self.tokens + now.saturating_duration_since(self.at).as_secs_f64() * UP_RATE).min(UP_BURST);
        self.at = now;
        self.tokens > 0.0
    }
    pub fn free(&mut self) -> bool {
        self.free_at(Instant::now())
    }
    /// Verbucht, was hinausgeht (auch ins Minus: Kommen, Gehen und Anwesenheit gehen immer)
    pub fn spend(&mut self, out: &Out) {
        for (to, h, blob) in out {
            let n = (h.to_string().len() + blob.len() + FRAME_EXTRA) * if to.is_some() { 1 } else { self.links.max(1) };
            self.tokens -= n as f64;
            self.sent += n as u64;
        }
    }
}

#[derive(Default)]
pub(super) struct Fast {
    lanes: HashMap<String, Lane>,
    seen: HashMap<String, Instant>,
    links: HashMap<String, Bucket>,
    /// Neueste unzuverlaessige Daten, die auf Platz warten: Schluessel -> (Arcade, Raum, Kopf ohne q und Signatur, Nutzlast)
    wait: BTreeMap<String, (String, String, Value, Vec<u8>)>,
}

impl Rooms {
    /// Verbucht, was die eigenen Spieler zu hoeren bekommen: ihr Browser holt es ueber dieselbe Leitung
    pub fn spend_events(&mut self, ev: &[Event]) {
        for e in ev {
            let n = if e.to.is_empty() { self.locals_in(&e.room).len() } else { e.to.len() } * (e.data.len() + EVENT_EXTRA);
            self.up.tokens -= n as f64;
            self.up.sent += n as u64;
        }
    }

    fn lane_up(&self, origin: &str) -> bool {
        self.fast.lanes.get(origin).and_then(|l| l.heard).is_some_and(|t| t.elapsed() <= LANE_LIFE)
    }

    /// Ueber welche Verbindung zur Arcade `to`: die eigene zu ihr, sonst der Weg ihres Raumverkehrs
    fn hop_to(&self, to: &str, room: &str, links: &HashSet<String>) -> Option<String> {
        if links.contains(to) {
            return Some(to.to_string());
        }
        let (via, until) = self.routes.get(&room_id(room))?.get(to)?;
        (*until > Instant::now() && links.contains(via)).then(|| via.clone())
    }

    fn fx(&mut self, key: &SigningKey, me: &str, kind: &str, to: &str, more: Value, blob: &[u8]) -> Value {
        let mut h = json!({"t": "fx", "k": kind, "o": me, "to": to, "q": self.next_seq(), "hops": 0});
        if let Value::Object(m) = more {
            for (k, v) in m {
                h[k] = v;
            }
        }
        let mut msg = canon(&signed_part(&h)).into_bytes();
        msg.extend_from_slice(blob);
        h["sig"] = json!(hex::encode(key.sign(&msg).to_bytes()));
        h
    }

    /// Ein Spieler dieser Box will (oder will nicht mehr) den schnellen Weg
    pub fn set_fast(&mut self, room: &str, member: &str, on: bool) {
        if let Some(l) = self.local.get_mut(&(room.to_string(), member.to_string())) {
            l.fast = on.then(|| Bucket { tokens: FX_BURST, at: Instant::now() });
        }
    }

    /// Schnelle Daten eines eigenen Spielers an einige andere im Raum -> (Ereignisse hier, hinaus, wie viele erreicht)
    #[allow(clippy::too_many_arguments)]
    pub fn fast_send(&mut self, key: &SigningKey, me: &str, room: &str, member: &str, to: &[String], rel: bool, bin: bool, data: &[u8], links: &HashSet<String>) -> Result<(Vec<Event>, Out, usize), String> {
        if data.len() > FX_MAX {
            return Err(format!("a fast message is at most {FX_MAX} bytes"));
        }
        if to.is_empty() || to.len() > FX_TO_MAX {
            return Err(format!("to: 1 to {FX_TO_MAX} players"));
        }
        let free = self.up.free();
        let Some(l) = self.local.get_mut(&(room.to_string(), member.to_string())) else { return Err("join the room first".into()) };
        let Some(b) = l.fast.as_mut() else { return Err("this seat did not ask for the fast lane".into()) };
        if !b.take_at(FX_RATE, FX_BURST) {
            return Err("too fast".into());
        }
        let cred = l.cred.clone();
        let want: HashSet<&str> = to.iter().map(String::as_str).collect();
        let mut far: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (origin, r) in self.remote.get(room).into_iter().flatten() {
            for m in r.members.keys().filter(|m| want.contains(m.as_str())) {
                far.entry(origin.clone()).or_default().push(m.clone());
            }
        }
        far.retain(|o, _| self.lane_up(o));
        // zuverlaessig heisst: ganz oder gar nicht, der Absender versucht es gleich noch einmal
        let mut here: Vec<String> = self.local.iter().filter(|((r, m), l)| r == room && m != member && l.fast.is_some() && want.contains(m.as_str())).map(|((_, m), _)| m.clone()).collect();
        if !free {
            if rel && !(far.is_empty() && here.is_empty()) {
                return Err("too fast".into());
            }
            here.clear();
        }
        let mut n = here.len();
        let ev = if here.is_empty() { vec![] } else {
            vec![Event { kind: if bin { "fastb" } else { "fast" }, room: room.into(), member: member.into(), node: me.into(), cred, data: data.to_vec(), to: here }]
        };
        let mut out = vec![];
        for (o, x) in far {
            let Some(hop) = self.hop_to(&o, room, links) else { continue };
            n += x.len();
            let more = json!({"r": room, "m": member, "x": x, "rel": rel, "b": bin});
            if rel || free {
                self.fast.wait.remove(&wait_key(&o, &more));
                let h = self.fx(key, me, "d", &o, more, data);
                out.push((Some(hop), h, data.to_vec()));
            } else {
                self.fast.wait.insert(wait_key(&o, &more), (o, room.to_string(), more, data.to_vec()));
            }
        }
        self.up.spend(&out);
        *self.stats.entry("fx_sent").or_default() += out.len() as u64;
        Ok((ev, out, n))
    }

    /// Alle 50 ms: was auf Platz wartete, solange welcher da ist
    pub fn flush(&mut self, key: &SigningKey, me: &str, links: &HashSet<String>) -> Out {
        let mut out = vec![];
        while !self.fast.wait.is_empty() && self.up.free() {
            let Some((_, (o, room, more, data))) = self.fast.wait.pop_first() else { break };
            let Some(hop) = self.hop_to(&o, &room, links) else { continue };
            let h = self.fx(key, me, "d", &o, more, &data);
            let one = vec![(Some(hop), h, data)];
            self.up.spend(&one);
            *self.stats.entry("fx_sent").or_default() += 1;
            out.extend(one);
        }
        out
    }

    pub fn waiting(&self) -> bool {
        !self.fast.wait.is_empty()
    }

    /// Ein fx-Rahmen von der Verbindung `via`
    pub fn on_fx(&mut self, key: &SigningKey, via: &str, h: &Value, blob: &[u8], me: &str) -> (Vec<Event>, Out) {
        let none = (vec![], vec![]);
        let (Some(to), Some(origin), Some(kind), Some(q)) = (h["to"].as_str(), h["o"].as_str(), h["k"].as_str(), h["q"].as_u64()) else { return none };
        if to != me || origin == me || h["hops"].as_i64().is_none_or(|n| !(0..MAX_HOPS).contains(&n)) || blob.len() > FX_MAX || !["hi", "ho", "d"].contains(&kind) {
            return none;
        }
        let now = Instant::now();
        if !self.fast.links.entry(via.to_string()).or_insert(Bucket { tokens: LINK_BURST, at: now }).take_at(LINK_RATE, LINK_BURST) {
            return none;
        }
        let id = format!("{origin}:{q}");
        if (q as f64 / 1_000_000.0 - now_s()).abs() > FX_SKEW || self.fast.seen.contains_key(&id) || !verify(h, blob) {
            return none;
        }
        self.fast.seen.insert(id, now);
        if self.fast.lanes.len() >= MAX_LANES && !self.fast.lanes.contains_key(origin) {
            return none;
        }
        self.fast.lanes.entry(origin.to_string()).or_default().heard = Some(now);
        *self.stats.entry("fx_taken").or_default() += 1;
        match kind {
            "hi" => {
                let f = self.fx(key, me, "ho", origin, json!({}), b"");
                let out = vec![(Some(via.to_string()), f, vec![])];
                self.up.spend(&out);
                (vec![], out)
            }
            "d" => {
                let (Some(room), Some(member), Some(x)) = (h["r"].as_str(), h["m"].as_str(), h["x"].as_array()) else { return none };
                // nur von einem Spieler, den der Raum schon kennt, und nur an eigene Plaetze mit schnellem Weg
                let Some(cred) = self.remote.get(room).and_then(|r| r.get(origin)).and_then(|r| r.members.get(member)).cloned() else { return none };
                let to: Vec<String> = x.iter().take(FX_TO_MAX).filter_map(Value::as_str)
                    .filter(|m| self.local.get(&(room.to_string(), m.to_string())).is_some_and(|l| l.fast.is_some())).map(String::from).collect();
                if to.is_empty() || h["rel"] != true && !self.up.free() {
                    return none;
                }
                (vec![Event { kind: if h["b"] == true { "fastb" } else { "fast" }, room: room.into(), member: member.into(), node: origin.into(), cred, data: blob.to_vec(), to }], vec![])
            }
            _ => none,
        }
    }

    /// Alle 250 ms: geaenderte Raeume melden, Neuen im Raum gleich sagen, wer da ist, und die schnellen Wege pflegen
    pub fn quick(&mut self, key: &SigningKey, me: &str, links: &HashSet<String>) -> Out {
        self.up.links = links.len();
        let mut out = self.own_sub(key, me, false);
        for room in std::mem::take(&mut self.due) {
            if self.up.free() && !self.locals_in(&room).is_empty() {
                out.extend(self.here(key, me, Some(&room), true));
            }
        }
        let mut hello = vec![];
        let now = Instant::now();
        let mut want: BTreeMap<String, String> = BTreeMap::new();
        for ((room, _), l) in &self.local {
            if l.fast.is_some() {
                for (o, r) in self.remote.get(room).into_iter().flatten() {
                    if !r.members.is_empty() {
                        want.entry(o.clone()).or_insert_with(|| room.clone());
                    }
                }
            }
        }
        for (o, room) in want {
            let every = if self.lane_up(&o) { HI_UP } else { HI_DOWN };
            let Some(hop) = self.hop_to(&o, &room, links) else { continue };
            if self.fast.lanes.len() >= MAX_LANES && !self.fast.lanes.contains_key(&o) {
                continue;
            }
            let l = self.fast.lanes.entry(o.clone()).or_default();
            if l.asked.is_some_and(|t| now.duration_since(t) < every) {
                continue;
            }
            l.asked = Some(now);
            let f = self.fx(key, me, "hi", &o, json!({}), b"");
            hello.push((Some(hop), f, vec![]));
        }
        self.fast.lanes.retain(|_, l| [l.heard, l.asked].iter().flatten().any(|t| t.elapsed() < Duration::from_secs(60)));
        self.fast.seen.retain(|_, t| t.elapsed().as_secs_f64() < 2.0 * FX_SKEW + 5.0);
        self.fast.links.retain(|_, b| b.at.elapsed() < Duration::from_secs(60));
        self.up.spend(&hello);
        out.extend(hello);
        out
    }

    /// Wen der schnelle Weg in diesem Raum gerade erreicht: Spieler -> "direct" (eigene Verbindung) oder "relay"
    pub fn lanes(&self, room: &str, member: &str, links: &HashSet<String>) -> Value {
        let mut m = serde_json::Map::new();
        for ((r, id), l) in &self.local {
            if r == room && id != member && l.fast.is_some() {
                m.insert(id.clone(), json!("direct"));
            }
        }
        for (o, r) in self.remote.get(room).into_iter().flatten().filter(|(o, _)| self.lane_up(o)) {
            for id in r.members.keys() {
                m.insert(id.clone(), json!(if links.contains(o) { "direct" } else { "relay" }));
            }
        }
        Value::Object(m)
    }

    /// Hoert in diesem Raum jemand zu (hier oder auf einer anderen Arcade)?
    pub fn live(&self, room: &str) -> bool {
        let now = Instant::now();
        !self.locals_in(room).is_empty() || self.routes.get(&room_id(room)).is_some_and(|m| m.values().any(|(_, until)| *until > now))
    }
}

/// Dieselben Empfaenger, derselbe Absender, derselbe Raum: das Neueste ersetzt das Aeltere
fn wait_key(to: &str, more: &Value) -> String {
    json!([to, more["r"], more["m"], more["x"]]).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(k: &SigningKey) -> String {
        hex::encode(k.verifying_key().to_bytes())
    }

    /// Zwei Arcades, direkt verbunden: was die eine hinausschickt, kommt bei der anderen an
    fn carry(out: Out, from: &str, to: (&mut Rooms, &SigningKey)) -> (Vec<Event>, Out) {
        let me = id(to.1);
        let (mut ev, mut back) = (vec![], vec![]);
        for (hop, h, blob) in out {
            if hop.is_some_and(|p| p != me) {
                continue;
            }
            match h["t"].as_str() {
                Some("sub") => { to.0.on_sub(from, &h, &me); }
                Some("pub") => ev.extend(to.0.on_pub(&h, &blob, &me)),
                Some("fx") => { let (e, o) = to.0.on_fx(to.1, from, &h, &blob, &me); ev.extend(e); back.extend(o); }
                _ => {}
            }
        }
        (ev, back)
    }

    #[test]
    fn the_fast_lane_comes_up_carries_and_refuses() {
        let (ka, kb) = (SigningKey::from_bytes(&[3; 32]), SigningKey::from_bytes(&[4; 32]));
        let (ia, ib) = (id(&ka), id(&kb));
        let (la, lb): (HashSet<String>, HashSet<String>) = ([ib.clone()].into(), [ia.clone()].into());
        let (mut a, mut b) = (Rooms::default(), Rooms::default());
        let (m, n) = ("guest-0000000a", "guest-0000000b");
        let (_, out, _) = a.join(&ka, &ia, "g/x", m, None).unwrap();
        carry(out, &ia, (&mut b, &kb));
        let (_, out, _) = b.join(&kb, &ib, "g/x", n, None).unwrap();
        let (ev, _) = carry(out, &ib, (&mut a, &ka));
        assert!(ev.iter().any(|e| e.kind == "join" && e.member == n));
        // b steht neu im Raum: a sagt sofort, wer da ist, nicht erst mit dem naechsten Schlag
        assert!(a.due.contains("g/x"));
        a.set_fast("g/x", m, true);
        b.set_fast("g/x", n, true);
        let to = [n.to_string()];
        // noch kein Weg: niemand erreicht
        assert_eq!(a.fast_send(&ka, &ia, "g/x", m, &to, false, false, b"1", &la).unwrap().2, 0);
        let hello = a.quick(&ka, &ia, &la);
        let hello_frame = hello.iter().find(|x| x.1["k"] == "hi").unwrap().1.clone();
        assert!(hello.iter().any(|(_, h, _)| h["k"] == "here") && hello.iter().any(|(_, h, _)| h["k"] == "hi"));
        let (ev, ho) = carry(hello, &ia, (&mut b, &kb));
        assert!(ev.iter().any(|e| e.kind == "join" && e.member == m), "b kennt a's Spieler sofort");
        assert_eq!(a.lanes("g/x", m, &la), json!({}));
        carry(ho, &ib, (&mut a, &ka));
        assert_eq!(a.lanes("g/x", m, &la), json!({n: "direct"}));
        assert!(a.quick(&ka, &ia, &la).is_empty(), "der naechste Gruss hat Zeit");
        let (_, out, sent) = a.fast_send(&ka, &ia, "g/x", m, &to, true, true, &[0, 255], &la).unwrap();
        assert_eq!(sent, 1);
        let copy = out.clone();
        // MESHD_FX_OUT: der Rahmen fuer die Gegenprobe mit dem Code von arcade-v1
        if let Ok(f) = std::env::var("MESHD_FX_OUT") {
            std::fs::write(f, json!([copy[0].1, hex::encode(&copy[0].2), hello_frame]).to_string()).unwrap();
        }
        let (ev, _) = carry(out, &ia, (&mut b, &kb));
        assert_eq!((ev[0].kind, ev[0].member.as_str(), ev[0].data.as_slice(), ev[0].to.as_slice()), ("fastb", m, &[0u8, 255][..], &to[..]));
        assert!(carry(copy.clone(), &ia, (&mut b, &kb)).0.is_empty(), "jeder Rahmen nur einmal");
        // veraendert, an andere, von einem unbekannten Spieler: nichts
        let (_, h, d) = copy[0].clone();
        for (k, v) in [("m", json!("guest-0000000c")), ("to", json!(ia)), ("q", json!(h["q"].as_u64().unwrap() + 1))] {
            let mut x = h.clone();
            x[k] = v;
            assert!(b.on_fx(&kb, &ia, &x, &d, &ib).0.is_empty(), "{k}");
        }
        // ohne schnellen Platz geht nichts hinaus und nichts herein
        b.set_fast("g/x", n, false);
        let (_, out, _) = a.fast_send(&ka, &ia, "g/x", m, &to, true, false, b"x", &la).unwrap();
        assert!(carry(out, &ia, (&mut b, &kb)).0.is_empty());
        assert!(b.fast_send(&kb, &ib, "g/x", n, &[m.to_string()], true, false, b"x", &lb).is_err());
        assert!(a.live("g/x") && !a.live("g/y"));
    }

    #[test]
    fn the_upload_limit_holds_and_keeps_the_newest() {
        let mut u = Upload::default();
        let t = u.at;
        u.tokens = -1.0;
        assert!(!u.free_at(t) && u.free_at(t + Duration::from_millis(1)));
        assert!(u.free_at(t + Duration::from_secs(100)) && u.tokens == UP_BURST);
        let (ka, kb) = (SigningKey::from_bytes(&[3; 32]), SigningKey::from_bytes(&[4; 32]));
        let (ia, ib) = (id(&ka), id(&kb));
        let links: HashSet<String> = [ib.clone()].into();
        let mut a = Rooms::default();
        a.join(&ka, &ia, "g/x", "guest-0000000a", None).unwrap();
        a.set_fast("g/x", "guest-0000000a", true);
        a.remote.entry("g/x".into()).or_default().insert(ib.clone(), Remote { members: [("guest-0000000b".to_string(), None)].into(), until: None });
        a.fast.lanes.insert(ib, Lane { heard: Some(Instant::now()), asked: None });
        a.up = Upload { tokens: -1e9, ..Upload::default() };
        let to = ["guest-0000000b".to_string()];
        assert_eq!(a.fast_send(&ka, &ia, "g/x", "guest-0000000a", &to, true, false, b"r", &links).err().as_deref(), Some("too fast"));
        for d in [b"1", b"2", b"3"] {
            assert!(a.fast_send(&ka, &ia, "g/x", "guest-0000000a", &to, false, false, d, &links).unwrap().1.is_empty());
        }
        assert_eq!(a.send(&ka, &ia, "g/x", "guest-0000000a", b"x").err().as_deref(), Some("too fast: this arcade's rooms are busy, try again in a moment"));
        assert!(a.flush(&ka, &ia, &links).is_empty() && a.waiting());
        a.up = Upload::default();
        let out = a.flush(&ka, &ia, &links);
        assert_eq!((out.len(), out[0].2.as_slice()), (1, &b"3"[..]));
        assert!(!a.waiting());
    }

    /// Wer viel umherlaeuft, wechselt oft den Raum: die Meldung darueber geht hoechstens alle 250 ms hinaus
    #[test]
    fn walking_does_not_flood_the_mesh() {
        let k = SigningKey::from_bytes(&[3; 32]);
        let me = id(&k);
        let mut a = Rooms::default();
        let subs = |o: &Out| o.iter().filter(|x| x.1["t"] == "sub").count();
        let mut n = 0;
        for i in 0..20 {
            n += subs(&a.join(&k, &me, &format!("g/w@{i},0"), "guest-0000000a", None).unwrap().1);
        }
        assert_eq!(n, 1);
        std::thread::sleep(SUB_GAP);
        let out = a.quick(&k, &me, &HashSet::new());
        assert_eq!(out.iter().find(|x| x.1["t"] == "sub").unwrap().1["rooms"].as_array().unwrap().len(), 20);
    }
}
