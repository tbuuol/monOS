//! Dauerbetrieb: ein Knoten im Arcade-Mesh.
//!
//! Verhalten wie die Arcades (docs/mesh-protocol.md): Adressbuch mit Rueckzug bei Fehlschlaegen,
//! OUTBOUND_TARGET ausgehende Verbindungen (direkte Adressen vor Tunneln), eine Verbindung pro Knoten und IP,
//! ping alle 15 s, tot nach 45 s Stille, beim Verbindungsaufbau die erreichten Adressen weitergeben.
//!
//! Wenige Verbindungen (Nutzer 2026-12-22): MAX_LINKS insgesamt, je Richtung hoechstens 6 (so bleiben immer 3 Plaetze fuer
//! selbst gewaehlte: von aussen kann uns niemand ganz umstellen). Alle behalten
//! wir nur bei Arcades, die Chain-Knoten anbieten (cr offer); wer OFFER_WAIT lang nichts anbietet, fliegt raus. Gesperrt ist
//! dann nur seine Kennung, nie die IP: dahinter kann eine andere Arcade teilen, die waehlen wir an oder lassen sie herein.
//! Es zaehlen nur die Netze in WANTED; jedes soll mindestens MIN_SHARERS Teiler haben. Auch jeder weitere zaehlt, Mainnet
//! immer vor Testnet, doge zuerst (value). Ein Tunnel (ws) muss alle in WS_NETS anbieten.
//! Sichtung (Nutzer 2026-12-22): einmal nach dem Start sind kurz viel mehr
//! Verbindungen erlaubt, auch mehrere je IP. So sehen wir, wer was anbietet; dann bleiben die, die zusammen am besten passen
//! (choose). Danach gelten wieder die Grenzen; wer mehr hilft als eine bestehende Verbindung, loest sie ab
//! (admit, swap_out). Unbekannte kommen einzeln zur Probe herein, bis sie ihr Angebot gesagt haben (trim).
//! Wer sich dauernd neu verbindet, ist eine Zeit lang gesperrt (Flaps).
//!
//! Stand: Blatt-Knoten. Raumverkehr (sub/pub) wird gezaehlt, aber nicht weitergeleitet – andere
//! Knoten bauen ihre Wege nur ueber Knoten, deren Ankuendigungen sie erreicht haben, also laeuft
//! ueber ein Blatt kein fremder Verkehr. Keine Ankuendigung auf der Chain.
//!
//! Eingehend (wie die Arcades, `listen_port`): lauscht auf TCP LISTEN_PORT (IPv6 und IPv4), bis
//! MAX_INBOUND eingehende Verbindungen (zusammen mit den ausgehenden hoechstens MAX_LINKS). Den Port
//! nennt meshd im AUTH jeder Verbindung (`listen`); eine Arcade, bei der wir waehlen, merkt sich damit
//! unsere Adresse, waehlt sie selbst und gibt sie erst weiter, wenn sie uns dort erreicht hat. Nennt ein
//! eingehender Knoten seinen Port, kommt seine Adresse als Spur ins Adressbuch (weitergegeben erst,
//! wenn wir ihn dort selbst erreicht haben).

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ed25519_dalek::SigningKey;
use rand::rngs::OsRng;
use rand::seq::SliceRandom;
use rand::RngCore;
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio::time::{sleep, timeout};

use crate::dlog::ev;
use crate::link::{self, handshake, Body, Rd, Wr};

pub const OUTBOUND_TARGET: usize = 6;
/// Standardport des Arcade-Mesh (docs/mesh-protocol.md)
pub const LISTEN_PORT: u16 = 8421;
/// Eingehende Verbindungen hoechstens (wie die Arcades), laufende Handshakes mitgezaehlt
pub const MAX_INBOUND: usize = 6;
/// Verbindungen insgesamt
const MAX_LINKS: usize = 9;
/// Die Netze, die diese Box im Mesh braucht (Nutzer 2026-12-22, ohne tPEP seit dem eigenen Knoten), die wichtigsten zuerst;
/// andere Angebote zaehlen nicht. arctest: der eigene ARCADE-Knoten holt seine Bloecke ueber diese Verbindungen
const WANTED: [&str; 4] = ["doge", "main", "dgb", "arctest"];
/// Wert der ersten MIN_SHARERS Teiler je Netz (mal 4, 3, 2) und der weiteren (je Teiler 10 weniger): erst das Minimum der
/// Mainnets, dann das des Testnets, dann weitere Mainnet-Teiler, zuletzt weitere Testnet-Teiler. Jede Stufe wiegt mehr als
/// alle folgenden zusammen (bei MAX_LINKS Verbindungen)
const BASE: [u32; WANTED.len()] = [20_000, 10_000, 10_000, 1_000];
const MORE: [u32; WANTED.len()] = [170, 80, 80, 0];
/// Ab diesem Gewinn wird getauscht: mindestens ein weiterer Mainnet-Teiler, nicht fuer Testnet-Ueberschuss
const SWAP_GAIN: u32 = 25;
/// So viele Teiler soll jedes Netz haben (borrow.rs vergleicht sie: ab drei entscheidet die Mehrheit)
const MIN_SHARERS: usize = 3;
/// Eine Arcade hinter einem Tunnel (ihre IP ist nicht zu sehen) muss alle diese Netze anbieten (Nutzer 2026-12-23)
const WS_NETS: [&str; 3] = ["doge", "main", "dgb"];
/// Sichtung: hoechstens so lange (Arcades versuchen es nach Absagen spaetestens alle 10 min wieder), mindestens SURVEY_LEAST,
/// frueher zu Ende, sobald die beste Auswahl jedes Netz deckt
const SURVEY: Duration = Duration::from_secs(600);
const SURVEY_LEAST: Duration = Duration::from_secs(60);
/// ... und so viele Verbindungen dabei: eigene, eingehende, eingehende je IP
const SURVEY_OUT: usize = 40;
const SURVEY_IN: usize = 60;
const SURVEY_PER_IP: usize = 12;
/// Ist sonst kein Platz, duerfen so viele zugleich sagen, wer sie sind (admit)
const GATE: usize = 4;
/// So lange hat eine Arcade Zeit, Chain-Knoten anzubieten (gemessen: das Angebot kommt in der ersten Sekunde)
const FIRST_OFFER: Duration = Duration::from_secs(10);
/// ... und so lange, wenn ein Angebot, das reichte, wegfaellt
const OFFER_WAIT: Duration = Duration::from_secs(30);
/// Wer keine anbietet, wird erst danach wieder gewaehlt oder hereingelassen
const NO_OFFER_RETRY: Duration = Duration::from_secs(3600);
/// Sperre: mehr als FLAP_MAX Verbindungen eines Knotens in FLAP_WINDOW (die erste und 3 neue sind frei) -> 10 min, bei
/// jedem weiteren Mal doppelt so lang, hoechstens 1 h; nach 2 h Ruhe faengt er wieder von vorn an
const FLAP_MAX: usize = 4;
const FLAP_WINDOW: Duration = Duration::from_secs(600);
const FLAP_LOCK: Duration = Duration::from_secs(600);
const FLAP_LOCK_MOST: Duration = Duration::from_secs(3600);
const FLAP_FORGET: Duration = Duration::from_secs(2 * 3600);
/// Kennungen sind kostenlos: so viele merken wir uns hoechstens
const FLAPS_KEPT: usize = 4096;
/// So lange nach unserer Rueckruf-Frage darf die gefragte IP einmal anklopfen, auch wenn kein Platz ist
const PROBE_WAIT: Duration = Duration::from_secs(60);
/// op/me alle 60 s (wie die Arcades: beim Verbindungsaufbau und einmal pro Minute)
const ABOUT_EVERY: Duration = Duration::from_secs(60);
pub const PING_EVERY: Duration = Duration::from_secs(15);
pub const DEAD_AFTER: Duration = Duration::from_secs(45);
const DIAL_EVERY: Duration = Duration::from_secs(1);
const SAVE_EVERY: Duration = Duration::from_secs(300);
const STATUS_EVERY: Duration = Duration::from_secs(5);
const MAX_ADDRS: usize = 1000;
/// Sicherheits-Fix 2026-12-20 (A-M01): so viele Rahmen darf die Sendeschlange eines Links halten; liest die Gegenseite
/// nicht mehr (z.B. Empfangsfenster 0, dabei Pings ohne Ende), wird der Link getrennt statt dass meshd waechst
const MAX_QUEUED: usize = 2000;
/// Ab so vielen wartenden Rahmen faellt Unzuverlaessiges des schnellen Wegs weg (v1 MEDIA_BACKLOG)
const FX_BACKLOG: usize = 600;
/// ... und so lange darf ein einzelnes Schreiben dauern
pub const WRITE_TIMEOUT: Duration = Duration::from_secs(20);
/// (A-M01) Nachrichtenarten je Link, die einzeln gezaehlt werden (frames, status.json); weitere zaehlen als "other".
/// Eine Art ist hoechstens so lang (das Feld t ist frei waehlbar, bis ~64 KiB)
const MAX_KINDS: usize = 48;
const MAX_KIND_LEN: usize = 16;
const STATS_EVERY: Duration = Duration::from_secs(60);
/// So oft schaut meshd nach seiner oeffentlichen IPv4 (Config::ip_file)
const IP_CHECK_EVERY: Duration = Duration::from_secs(60);
/// Nach einem IP-Wechsel so lange zuerst die schon einmal erreichten Arcades waehlen (hoechstens OUTBOUND_TARGET)
pub const REDIAL_FOR: Duration = Duration::from_secs(30 * 60);

/// Bekannte Live-Arcades als Startpunkt (ohne Chain-Ankuendigungen)
pub const DEFAULT_SEEDS: &[&str] = &[
    "207.244.232.43:8421",
    "104.153.31.40:8421",
    "156.67.28.112:8421",
    "wss://app.dogecoinarcade.com/mesh",
    "wss://pepecoinarcade.com/mesh",
];

pub struct Config {
    pub net: String,
    pub key_file: PathBuf,
    pub peers_file: PathBuf,
    pub seeds_file: PathBuf,
    pub status_file: PathBuf,
    pub outbound: usize,
    /// TCP-Port fuer eingehende Verbindungen; None = nur ausgehend
    pub listen: Option<u16>,
    pub max_inbound: usize,
    /// Wer diese Arcade betreibt (op/me-Rahmen wie die Arcades, dogecoin-arcade mesh/operators.py):
    /// JSON {tag, name, version, owner}, geschrieben von monos-admin; fehlt sie, sagt meshd nichts
    pub about_file: Option<PathBuf>,
    /// lokale Schnittstelle fuer Erweiterungen der Arcade (ext.rs); None = keine
    pub ext: Option<crate::ext::ExtConfig>,
    /// JSON-Datei mit der oeffentlichen IPv4 im Feld "ip" (DynDNS-Status /run/ddns.json). Aendert sie sich,
    /// meldet meshd die neue Adresse und waehlt REDIAL_FOR lang alle erreichten Arcades neu; None = nie
    pub ip_file: Option<PathBuf>,
}

/// Oeffentliche IPv4 aus der DynDNS-Statusdatei (Feld "ip"); nur eine Adresse, die wir ansagen duerften
fn read_public_ip(text: &str) -> Option<std::net::Ipv4Addr> {
    let v: Value = serde_json::from_str(text).ok()?;
    let ip: std::net::Ipv4Addr = v["ip"].as_str()?.trim().parse().ok()?;
    acceptable(&ip.to_string(), 1).then_some(ip)
}

fn now_unix() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

pub fn is_ws(host: &str) -> bool {
    host.starts_with("ws://") || host.starts_with("wss://")
}

/// Adressen, die andere Knoten nennen: oeffentliche IP-Literale oder ws(s)-Adressen, nie Namen,
/// nie private/lokale Bereiche (wie die Arcades bei Ankuendigungen)
/// Relay-Adressen aus st "have": [[Adresse, Port], ...], hoechstens vier und nur oeffentliche - sie gehen an Browser
fn relay_addrs(v: &Value) -> Vec<(String, u16)> {
    v.as_array().into_iter().flatten().take(4)
        .filter_map(|a| Some((a[0].as_str()?.parse::<IpAddr>().ok()?, a[1].as_u64().filter(|p| (1..=65535).contains(p))? as u16)))
        .filter(|(ip, _)| public_ip(*ip))
        .map(|(ip, p)| (ip.to_string(), p))
        .collect()
}

pub fn acceptable(host: &str, port: i64) -> bool {
    if !(1..=65535).contains(&port) || host.len() > 255 {
        return false;
    }
    if is_ws(host) {
        return crate::ws::WsUrl::parse(host).is_some();
    }
    match host.parse::<IpAddr>() {
        Ok(ip) => public_ip(ip),
        Err(_) => false,
    }
}

/// Eine oeffentlich erreichbare Adresse: nie privat, lokal, Link-Local, Multicast, Doku oder reserviert.
/// Sicherheits-Fix 2026-12-21 (A-M04): IPv4 in IPv6 (::ffff:a.b.c.d, ::a.b.c.d, NAT64 64:ff9b::/96, 6to4 2002::/16)
/// wird wie die eingebettete IPv4 geprueft - sonst kam ::ffff:127.0.0.1 durch. ws.rs prueft so auch aufgeloeste Namen.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast()
                || a.is_documentation() || a.is_multicast() || o[0] == 0 || o[0] >= 240
                || o[0] == 100 && (o[1] & 0xc0) == 64
                || o[0] == 192 && o[1] == 0 && o[2] == 0
                || o[0] == 198 && (o[1] & 0xfe) == 18)
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            if let Some(v4) = a.to_ipv4_mapped() {
                return public_ip(IpAddr::V4(v4));
            }
            let embedded = |hi: u16, lo: u16| std::net::Ipv4Addr::new((hi >> 8) as u8, hi as u8, (lo >> 8) as u8, lo as u8);
            // ::a.b.c.d (alt, "kompatibel") und NAT64 64:ff9b::/96
            if s[..6] == [0, 0, 0, 0, 0, 0] || s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                return !a.is_unspecified() && !a.is_loopback() && public_ip(IpAddr::V4(embedded(s[6], s[7])));
            }
            // 6to4 2002:AABB:CCDD::/48
            if s[0] == 0x2002 {
                return public_ip(IpAddr::V4(embedded(s[1], s[2])));
            }
            !(a.is_loopback() || a.is_unspecified() || a.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8))
        }
    }
}

/// IPv4 ueber einen Dual-Stack-Socket kommt als ::ffff:a.b.c.d an: als IPv4 behandeln
fn canonical_ip(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(ip),
        v4 => v4,
    }
}

/// Was als eine IP zaehlt (je IP eine Verbindung): IPv4 die Adresse, IPv6 das /64 (dort hat einer leicht viele Adressen)
fn ip_group(ip: IpAddr) -> String {
    match canonical_ip(ip) {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => {
            let s = v6.segments();
            format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
        }
    }
}

/// Dasselbe fuer eine Adresse aus dem Adressbuch; bei einem Tunnel der Name (seine IP ist die des Tunnelbetreibers)
fn addr_group(host: &str) -> String {
    match host.parse::<IpAddr>() {
        Ok(ip) => ip_group(ip),
        Err(_) => crate::ws::WsUrl::parse(host).map(|u| u.host).unwrap_or_else(|| host.to_string()).to_ascii_lowercase(),
    }
}

/// Welche der Netze in WANTED ein Angebot nennt: Bit i = WANTED[i]
fn nets_of(nets: &Value) -> u8 {
    WANTED.iter().enumerate().filter(|(_, n)| nets[**n].is_object()).fold(0, |m, (i, _)| m | 1 << i)
}

fn net_names(mask: u8) -> Vec<&'static str> {
    WANTED.iter().enumerate().filter(|(i, _)| mask & 1 << i != 0).map(|(_, n)| *n).collect()
}

/// Teiler je Netz
fn tally(nets: impl Iterator<Item = u8>) -> [usize; WANTED.len()] {
    let mut n = [0; WANTED.len()];
    for m in nets {
        for (i, c) in n.iter_mut().enumerate() {
            *c += usize::from(m >> i & 1);
        }
    }
    n
}

/// Was eine Auswahl wert ist (BASE, MORE)
fn value(sharers: &[usize; WANTED.len()]) -> u32 {
    (0..WANTED.len()).map(|i| {
        let n = sharers[i].min(MAX_LINKS);
        let more = (0..n.saturating_sub(MIN_SHARERS) as u32).map(|k| if MORE[i] == 0 { 1 } else { MORE[i] - 10 * k }).sum::<u32>();
        BASE[i] * [0, 4, 7, 9][n.min(MIN_SHARERS)] + more
    }).sum()
}

/// Die beste Auswahl aus (IP, eingehend?, Netze): je IP eine, hoechstens `out` eigene, `inb` eingehende und MAX_LINKS
/// zusammen, bei Gleichstand die mit mehr Netzen, dann die vordere. Immer die dazu,
/// die am meisten bringt; geht keine mehr, einzelne tauschen, solange es besser wird.
fn choose(c: &[(String, bool, u8)], out: usize, inb: usize) -> Vec<usize> {
    let score = |v: &[usize]| value(&tally(v.iter().map(|i| c[*i].2)));
    let fits = |v: &[usize], x: usize| {
        v.len() < MAX_LINKS && v.iter().all(|i| *i != x && c[*i].0 != c[x].0) && v.iter().filter(|i| c[**i].1 == c[x].1).count() < if c[x].1 { inb } else { out }
    };
    let with = |v: &[usize], x: usize| [v, &[x]].concat();
    let mut v: Vec<usize> = Vec::new();
    loop {
        if let Some(x) = (0..c.len()).rev().filter(|x| fits(&v, *x)).max_by_key(|x| (score(&with(&v, *x)), c[*x].2.count_ones())) {
            v.push(x);
            continue;
        }
        let swap = (0..v.len())
            .flat_map(|k| {
                let rest: Vec<usize> = v.iter().enumerate().filter(|(i, _)| *i != k).map(|(_, x)| *x).collect();
                (0..c.len()).filter(|x| fits(&rest, *x)).map(|x| with(&rest, x)).collect::<Vec<_>>()
            })
            .max_by_key(|w| score(w))
            .filter(|w| score(w) > score(&v));
        match swap {
            Some(w) => v = w,
            None => return v,
        }
    }
}

/// Reicht das Angebot, um die Verbindung zu halten?
fn enough(host: &str, nets: u8) -> bool {
    if is_ws(host) { WS_NETS.iter().all(|n| net_names(nets).contains(n)) } else { nets != 0 }
}

/// Lauschenden Socket oeffnen: [::]:port (Linux nimmt dort auch IPv4 an), sonst nur 0.0.0.0:port
pub async fn bind_listener(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind((std::net::Ipv6Addr::UNSPECIFIED, port)).await {
        Ok(l) => Ok(l),
        Err(e6) => {
            let l = TcpListener::bind((std::net::Ipv4Addr::UNSPECIFIED, port)).await?;
            ev("warn", "listen_v4_only", json!({"port": port, "v6_error": e6.to_string()}));
            Ok(l)
        }
    }
}

/// Wie link::connect sie erwartet
pub fn dial_string(host: &str, port: u16) -> String {
    if is_ws(host) {
        host.to_string()
    } else if host.contains(':') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

#[derive(Clone)]
pub struct Entry {
    host: String,
    port: u16,
    pub id: Option<String>,
    pub ok: f64,     // Unix-Zeit des letzten Erfolgs (0 = nie)
    fail: u32,
    next: Instant,
    seed: bool,
    /// welche Netze diese Arcade zuletzt anbot (nets_of). None = noch nie gesehen
    nets: Option<u8>,
}

/// Die Sendeschlange eines Links (Sicherheits-Fix 2026-12-20, A-M01): wie vorher ein Kanal ohne await beim Senden, aber
/// gezaehlt. Ueber MAX_QUEUED oder nach einem Schreiben, das laenger als WRITE_TIMEOUT hing, gilt sie als voll: jedes
/// weitere send scheitert, und der Leser trennt den Link.
#[derive(Clone)]
pub struct OutTx {
    tx: mpsc::UnboundedSender<(Value, Vec<u8>)>,
    queued: Arc<AtomicUsize>,
    full: Arc<AtomicBool>,
}

impl OutTx {
    pub fn new() -> (OutTx, mpsc::UnboundedReceiver<(Value, Vec<u8>)>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (OutTx { tx, queued: Arc::new(AtomicUsize::new(0)), full: Arc::new(AtomicBool::new(false)) }, rx)
    }

    pub fn send(&self, v: (Value, Vec<u8>)) -> Result<(), ()> {
        if self.full.load(Ordering::Relaxed) {
            return Err(());
        }
        if self.queued.fetch_add(1, Ordering::Relaxed) >= MAX_QUEUED {
            self.queued.fetch_sub(1, Ordering::Relaxed);
            self.full.store(true, Ordering::Relaxed);
            return Err(());
        }
        self.tx.send(v).map_err(|_| {
            self.queued.fetch_sub(1, Ordering::Relaxed);
        })
    }

    fn queued(&self) -> usize {
        self.queued.load(Ordering::Relaxed)
    }

    /// geschrieben / das Schreiben haengt (fuer den Schreiber einer Nebenverbindung, side.rs)
    pub fn sent(&self) {
        self.queued.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn fill(&self) {
        self.full.store(true, Ordering::Relaxed);
    }

    pub fn is_full(&self) -> bool {
        self.full.load(Ordering::Relaxed)
    }
}

/// Die Art, unter der ein Rahmen in `frames` zaehlt (A-M01): gekuerzt, und ab MAX_KINDS Arten als "other"
fn frame_kind(frames: &BTreeMap<String, u64>, kind: &str) -> String {
    let k: String = kind.chars().take(MAX_KIND_LEN).collect();
    if frames.contains_key(&k) || frames.len() < MAX_KINDS {
        k
    } else {
        "other".to_string()
    }
}

/// Wie oft sich ein Knoten zuletzt mit uns verbunden hat, und seine Sperre
#[derive(Default)]
struct Flap {
    ups: VecDeque<Instant>,
    until: Option<Instant>,
    times: u32,
}

#[derive(Default)]
struct Flaps(HashMap<String, Flap>);

impl Flaps {
    /// Ein Knoten verbindet sich: None = darf, Some(Rest) = gesperrt. Versuche waehrend der Sperre verlaengern sie nicht.
    fn connect(&mut self, peer: &str, now: Instant) -> Option<Duration> {
        let last = |f: &Flap| f.until.into_iter().chain(f.ups.back().copied()).max();
        self.0.retain(|_, f| last(f).is_some_and(|t| now.saturating_duration_since(t) < FLAP_FORGET));
        if self.0.len() >= FLAPS_KEPT && !self.0.contains_key(peer) {
            if let Some(k) = self.0.iter().min_by_key(|(_, f)| last(f)).map(|(k, _)| k.clone()) {
                self.0.remove(&k);
            }
        }
        let f = self.0.entry(peer.to_string()).or_default();
        if let Some(t) = f.until.filter(|t| *t > now) {
            return Some(t - now);
        }
        while f.ups.front().is_some_and(|t| now.saturating_duration_since(*t) >= FLAP_WINDOW) {
            f.ups.pop_front();
        }
        if f.ups.len() < FLAP_MAX {
            f.ups.push_back(now);
            return None;
        }
        let lock = (FLAP_LOCK * 2u32.pow(f.times.min(6))).min(FLAP_LOCK_MOST);
        f.times += 1;
        f.ups.clear();
        f.until = Some(now + lock);
        Some(lock)
    }

    fn locked(&self, now: Instant) -> usize {
        self.0.values().filter(|f| f.until.is_some_and(|t| t > now)).count()
    }
}

pub struct LinkInfo {
    addr: (String, u16),
    inbound: bool, // die Gegenseite hat gewaehlt (zaehlt nicht zu den ausgehenden)
    since: Instant,
    rtt: Option<f64>,
    /// welche Netze sie gerade anbietet (nets_of des letzten cr offer)
    nets: u8,
    /// ... und wortwoertlich, fuer einen Dienst, der sich erst spaeter anmeldet (es kommt meist nur einmal)
    said: Value,
    /// ihr Relay fuer Kamera und Ton (st "have"): Adressen, an denen andere Arcades ihren STUN-Port erreicht haben
    relay: Vec<(String, u16)>,
    /// hat schon etwas angeboten / das Angebot reichte schon einmal
    heard: bool,
    served: bool,
    /// seit wann ihr Angebot nicht reicht (Verbindungsaufbau oder das Ende des letzten, das reichte)
    bare: Instant,
    /// muss weichen (Grund): der Leser trennt beim naechsten Rahmen
    pub leaving: Option<&'static str>,
    pub tx: OutTx,
    frames: BTreeMap<String, u64>,
    frames_logged: BTreeMap<String, u64>, // Stand bei der letzten Statistik (fuer Differenzen)
}

impl LinkInfo {
    fn offers(&self) -> bool {
        enough(&self.addr.0, self.nets)
    }
}

/// So lange kein neuer Handschlag nach einem doppelten Anruf / einer Absage mangels Platz
const DUPLICATE_WAIT: Duration = Duration::from_secs(600);
const REFUSED_WAIT: Duration = Duration::from_secs(60);
const MAX_AGAIN: usize = 1000;

/// Eine fertige Verbindung wieder aufgeben, ohne dass sich arcade-v1 verzaehlt: legt man ihm auf, waehrend es sich noch
/// vorstellt (meshsvc.rs serve), haelt es uns bis zu seinem Neustart fuer verbunden. Also kurz zuhoeren, dann auflegen
pub fn let_go(mut lk: link::Link) {
    const HEAR_OUT: Duration = Duration::from_secs(3);
    tokio::spawn(async move {
        let _ = timeout(HEAR_OUT, async { while lk.rx.recv().await.is_ok() {} }).await;
    });
}

/// Wie eine eingehende Verbindung zum Handshake kommt (accept_loop)
#[derive(Clone, Copy, PartialEq)]
enum Admission {
    Room,
    Gate,
    Probe,
}

pub struct State {
    pub addrs: HashMap<(String, u16), Entry>,
    pub links: HashMap<String, LinkInfo>,
    dialing: HashSet<(String, u16)>,
    accepting: usize, // eingehende Handshakes, die gerade laufen
    accepting_from: HashMap<String, usize>, // ... je IP (A-M03)
    probe_from: HashMap<String, Instant>, // IPs, die wir um einen Rueckruf gebeten haben: duerfen einmal anklopfen, bis dann
    flaps: Flaps,
    /// IPs, deren Anruf gerade nichts brachte (doppelt, kein Platz): bis dann kein neuer Handschlag. Sobald eine Verbindung
    /// endet, darf jeder wieder. arcade-v1 waehlt sonst alle 5 s neu, und legt man ihm oft gleich nach dem Handschlag auf,
    /// verliert es die Verbindung aus dem Blick, auf der es uns vermittelt (relaysvc.rs carrier)
    again: HashMap<String, Instant>,
    no_nodes: HashMap<String, Instant>, // Knoten ohne (gebrauchte) Chain-Knoten: bis dann nicht wieder herein
    known: HashMap<String, u8>, // was ein Knoten zuletzt anbot (nets_of), auch wenn er gerade nicht verbunden ist
    gating: usize,              // eingehende Handshakes ohne Platz (admit)
    survey_until: Option<Instant>, // Sichtung laeuft bis dann
    survey_from: Option<Instant>,  // sie begann
    dialback_asked: HashMap<String, String>, // Nonce -> Knoten, den wir um einen Rueckruf gebeten haben
    dialback: HashMap<String, Value>,        // letzte Antwort je Knoten: erreicht er uns von aussen?
    listening: Option<String>, // wo meshd tatsaechlich lauscht
    public_ip: Option<std::net::Ipv4Addr>, // zuletzt gelesene oeffentliche IPv4 (Config::ip_file)
    redial_until: Option<Instant>,         // nach einem IP-Wechsel: bis dahin alle erreichten Arcades waehlen
}

impl State {
    /// Von dieser IP so lange keinen weiteren Handschlag
    fn not_again(&mut self, group: String, wait: Duration) {
        let now = Instant::now();
        self.again.retain(|_, t| *t > now);
        if self.again.len() < MAX_AGAIN {
            self.again.insert(group, now + wait);
        }
    }

    /// Gibt es zu dieser IP schon eine Verbindung oder waehlen wir sie gerade?
    fn ip_taken(&self, group: &str) -> bool {
        self.links.values().any(|l| l.leaving.is_none() && addr_group(&l.addr.0) == group) || self.dialing_ip(group)
    }

    fn dialing_ip(&self, group: &str) -> bool {
        self.dialing.iter().any(|a| addr_group(&a.0) == group)
    }

    /// Dasselbe fuer eine selbst gewaehlte Arcade: eine eingehende, die keine Chain-Knoten anbietet, haelt ihr die IP
    /// nicht besetzt (arcade-v1 leiht ueber eine eigene Verbindung mit eigener Kennung, von derselben IP)
    fn ip_taken_for_ours(&self, group: &str) -> bool {
        self.links.values().any(|l| l.leaving.is_none() && addr_group(&l.addr.0) == group && !(l.inbound && !l.offers())) || self.dialing_ip(group)
    }

    /// Teiler je Netz in WANTED: Verbindungen, die bleiben (ausser in der Sichtung je IP nur eine)
    fn sharers(&self) -> [usize; WANTED.len()] {
        tally(self.links.values().filter(|l| l.leaving.is_none() && l.offers()).map(|l| l.nets))
    }

    /// Netze, denen Teiler fehlen
    #[cfg(test)]
    fn missing(&self) -> u8 {
        self.sharers().iter().enumerate().filter(|(_, n)| **n < MIN_SHARERS).fold(0, |m, (i, _)| m | 1 << i)
    }

    /// Was eine weitere Arcade mit diesen Netzen bringt
    fn gain(&self, nets: u8) -> u32 {
        let mut with = self.sharers();
        let before = value(&with);
        for (i, n) in with.iter_mut().enumerate() {
            *n += usize::from(nets >> i & 1);
        }
        value(&with) - before
    }

    /// Reihenfolge beim Waehlen (klein = zuerst): wer einem Netz unter dem Minimum oder einem Mainnet hilft (der groesste
    /// Gewinn zuerst), dann unbekannte, dann weitere Testnet-Teiler, zuletzt wer nichts Passendes anbietet
    fn rank(&self, a: &(String, u16)) -> (u8, u32) {
        match self.addrs.get(a).and_then(|e| e.nets) {
            Some(n) if !enough(&a.0, n) => (3, 0),
            Some(n) => (if self.gain(n) >= SWAP_GAIN { 0 } else { 2 }, u32::MAX - self.gain(n)),
            None => (1, 0),
        }
    }

    /// Hat eine Verbindung ihr erstes Angebot noch vor sich? Dann erst sie abwarten
    fn waiting(&self, now: Instant) -> bool {
        self.links.values().any(|l| l.leaving.is_none() && !l.heard && now.saturating_duration_since(l.since) < FIRST_OFFER)
    }

    fn count(&self, inbound: bool) -> usize {
        self.links.values().filter(|l| l.inbound == inbound && l.leaving.is_none()).count()
    }

    /// Welche von `ids` am besten weicht, wenn dafuer eine Arcade mit `nets` kommt. None: es wuerde nicht besser.
    fn worse_than<'a>(&'a self, ids: impl Iterator<Item = &'a String>, nets: u8) -> Option<String> {
        let kept = |without: &str| tally(self.links.iter().filter(|(id, l)| *id != without && l.leaving.is_none() && l.offers()).map(|(_, l)| l.nets).chain([nets]));
        ids.map(|id| (value(&kept(id)), id)).max_by_key(|(v, _)| *v).filter(|(v, _)| *v >= value(&self.sharers()) + SWAP_GAIN).map(|(_, id)| id.clone())
    }

    /// Eine eingehende Arcade ohne freien Platz: Ok(None) = es ist doch einer da, oder sie ist unbekannt und kommt zur Probe
    /// (trim entscheidet), Ok(Some(wer)) = sie hilft mehr als `wer` (auf ihrer IP oder sonst), der weichen soll
    fn admit(&self, peer: &str, group: &str, max_inbound: usize, now: Instant) -> Result<Option<String>, &'static str> {
        if self.dialing_ip(group) {
            return Err("diese IP waehlen wir gerade");
        }
        let (inbound, all) = (self.count(true), self.count(true) + self.count(false));
        let same: Vec<&String> = self.links.iter().filter(|(_, l)| l.leaving.is_none() && addr_group(&l.addr.0) == group).map(|(id, _)| id).collect();
        if same.is_empty() && inbound < max_inbound && all < MAX_LINKS {
            return Ok(None);
        }
        let Some(nets) = self.known.get(peer).copied() else {
            return if all > MAX_LINKS || inbound > max_inbound || self.waiting(now) { Err("unbekannt, kein Platz zur Probe") } else { Ok(None) };
        };
        let may_go = |id: &&String| inbound < max_inbound || self.links[*id].inbound;
        let who = if same.is_empty() {
            self.worse_than(self.links.iter().filter(|(_, l)| l.leaving.is_none()).map(|(id, _)| id).filter(may_go), nets)
        } else {
            self.worse_than(same.into_iter().filter(may_go), nets)
        };
        who.map(Some).ok_or("kein Platz, hilft nicht mehr als die anderen")
    }

    /// Ist fuer eine eigene kein Platz und eine bekannte, faellige Adresse hilft mehr als eine bestehende: die weicht
    fn swap_out(&mut self, now: Instant, outbound: usize) -> Option<String> {
        let own_full = self.count(false) >= outbound;
        if !own_full && self.count(true) + self.count(false) < MAX_LINKS || self.waiting(now) || self.links.values().any(|l| l.leaving.is_some()) {
            return None;
        }
        let id = self.addrs.iter()
            .filter(|(a, e)| e.next <= now && e.fail == 0 && e.ok > 0.0 && !e.id.as_ref().is_some_and(|id| self.links.contains_key(id)) && !self.ip_taken_for_ours(&addr_group(&a.0)))
            .filter_map(|(a, e)| e.nets.filter(|n| enough(&a.0, *n)))
            .max_by_key(|nets| self.gain(*nets))
            .and_then(|nets| self.worse_than(self.links.iter().filter(|(_, l)| !l.inbound || !own_full).map(|(id, _)| id), nets))?;
        self.links.get_mut(&id)?.leaving = Some("macht einer Arcade Platz, die mehr hilft");
        Some(id)
    }

    /// Sind es zu viele (jemand kam zur Probe) und alle haben ihr Angebot gesagt: die besten bleiben. Gibt zurueck, wer geht.
    fn trim(&mut self, now: Instant, outbound: usize, max_inbound: usize) -> Vec<String> {
        if self.waiting(now) {
            return Vec::new();
        }
        let (stay, _) = self.best(outbound, max_inbound);
        let mut gone = Vec::new();
        for (id, l) in self.links.iter_mut().filter(|(id, l)| l.leaving.is_none() && l.offers() && !stay.contains(id)) {
            l.leaving = Some("nur zur Probe, andere passen besser");
            gone.push(id.clone());
        }
        gone
    }

    /// Verbindungen, die etwas anbieten, und welche davon die beste Auswahl sind
    fn best(&self, outbound: usize, max_inbound: usize) -> (Vec<String>, [usize; WANTED.len()]) {
        // die aeltesten vorn: bei Gleichstand bleiben sie
        let mut links: Vec<_> = self.links.iter().filter(|(_, l)| l.leaving.is_none() && l.offers()).collect();
        links.sort_by_key(|(_, l)| l.since);
        let (ids, c): (Vec<&String>, Vec<_>) = links.into_iter()
            .map(|(id, l)| (id, (addr_group(&l.addr.0), l.inbound, l.nets))).unzip();
        let v = choose(&c, outbound, max_inbound);
        (v.iter().map(|i| ids[*i].clone()).collect(), tally(v.iter().map(|i| c[*i].2)))
    }

    /// Die Sichtung beginnen oder beenden, wenn es Zeit ist; was dazu ins Protokoll kommt
    fn survey(&mut self, now: Instant, outbound: usize, max_inbound: usize) -> Option<(&'static str, Value)> {
        let Some(until) = self.survey_until else {
            if self.survey_from.is_some() {
                return None; // nur einmal je Start
            }
            self.survey_from = Some(now);
            self.survey_until = Some(now + SURVEY);
            for e in self.addrs.values_mut() {
                e.next = now;
            }
            return Some(("survey_start", json!({"addrs": self.addrs.len(), "most_s": SURVEY.as_secs()})));
        };
        let ran = self.survey_from.map_or(SURVEY, |t| now.saturating_duration_since(t));
        if ran < SURVEY_LEAST {
            return None;
        }
        let (stay, sharers) = self.best(outbound, max_inbound);
        if now < until && sharers.iter().any(|n| *n < MIN_SHARERS) {
            return None;
        }
        self.survey_until = None;
        let seen: Vec<Value> = self.links.iter().filter(|(_, l)| l.offers())
            .map(|(id, l)| json!({"peer": &id[..16], "addr": dial_string(&l.addr.0, l.addr.1), "inbound": l.inbound, "nets": net_names(l.nets), "stays": stay.contains(id)})).collect();
        for (_, l) in self.links.iter_mut().filter(|(id, l)| l.leaving.is_none() && !stay.contains(id)) {
            l.leaving = Some("Sichtung vorbei, andere passen besser");
        }
        Some(("survey_done", json!({"ran_s": ran.as_secs(), "stay": stay.len(), "sharers": WANTED.iter().zip(sharers).map(|(n, c)| (n.to_string(), json!(c))).collect::<serde_json::Map<_, _>>(), "seen": seen})))
    }

    /// Erst nach NO_OFFER_RETRY wieder waehlen oder hereinlassen
    fn keep_out(&mut self, peer: &str, now: Instant) {
        self.no_nodes.retain(|_, t| *t > now);
        if self.no_nodes.len() < FLAPS_KEPT {
            self.no_nodes.insert(peer.to_string(), now + NO_OFFER_RETRY);
        }
        for e in self.addrs.values_mut().filter(|e| e.id.as_deref() == Some(peer)) {
            e.next = now + NO_OFFER_RETRY;
        }
    }
}

pub struct Node {
    pub cfg: Config,
    pub key: SigningKey,
    pub id: String,
    started: Instant,
    pub st: Mutex<State>,
    /// lokale Schnittstelle fuer Erweiterungen (ext.rs); None = keine
    pub ext: Option<Arc<crate::ext::Ext>>,
    /// kurze Nebenverbindungen fuer Dienste (side.rs), und wen wir dafuer gerade anwaehlen
    pub side: Mutex<HashMap<String, crate::side::Side>>,
    pub reaching: Mutex<HashSet<String>>,
    pub pipes: Mutex<HashMap<(String, String), crate::side::PipeTx>>,
    /// Vermittler, die zuletzt nicht geantwortet haben, und wann (side.rs)
    pub mute: Mutex<HashMap<String, Instant>>,
    /// Raeume fuer die Spieler dieser Box (rooms.rs)
    rooms: Mutex<crate::rooms::Rooms>,
}

/// Mesh-Key laden oder (beim ersten Start) erzeugen: 32-Byte-Seed als Hex, Datei 0600
pub fn load_or_create_key(path: &PathBuf) -> std::io::Result<SigningKey> {
    if let Ok(s) = std::fs::read_to_string(path) {
        let b = hex::decode(s.trim()).map_err(|_| std::io::Error::other("Mesh-Key unlesbar"))?;
        let seed: [u8; 32] = b.try_into().map_err(|_| std::io::Error::other("Mesh-Key hat falsche Laenge"))?;
        return Ok(SigningKey::from_bytes(&seed));
    }
    let mut seed = [0u8; 32];
    OsRng.fill_bytes(&mut seed);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("new");
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(hex::encode(seed).as_bytes())?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    ev("info", "key_created", json!({"path": path.display().to_string()}));
    Ok(SigningKey::from_bytes(&seed))
}

impl Node {
    pub fn new(mut cfg: Config) -> std::io::Result<Arc<Node>> {
        let ext = cfg.ext.take().map(crate::ext::Ext::new);
        let key = load_or_create_key(&cfg.key_file)?;
        let id = hex::encode(key.verifying_key().to_bytes());
        let node = Arc::new(Node {
            cfg,
            key,
            id,
            started: Instant::now(),
            ext,
            rooms: Mutex::new(Default::default()),
            side: Default::default(),
            reaching: Default::default(),
            pipes: Default::default(),
            mute: Default::default(),
            st: Mutex::new(State {
                addrs: HashMap::new(),
                links: HashMap::new(),
                dialing: HashSet::new(),
                accepting: 0,
                accepting_from: HashMap::new(),
                probe_from: HashMap::new(),
                flaps: Flaps::default(),
                again: HashMap::new(),
                no_nodes: HashMap::new(),
                known: HashMap::new(),
                gating: 0,
                survey_until: None,
                survey_from: None,
                listening: None,
                dialback_asked: HashMap::new(),
                dialback: HashMap::new(),
                public_ip: None,
                redial_until: None,
            }),
        });
        node.load_addresses();
        Ok(node)
    }

    fn add_address(&self, host: &str, port: u16, id: Option<&str>, seed: bool) {
        let mut st = self.st.lock().unwrap();
        if st.addrs.len() >= MAX_ADDRS && !st.addrs.contains_key(&(host.to_string(), port)) {
            return;
        }
        let e = st.addrs.entry((host.to_string(), port)).or_insert_with(|| Entry {
            host: host.to_string(),
            port,
            id: None,
            ok: 0.0,
            fail: 0,
            next: Instant::now(),
            seed,
            nets: None,
        });
        if e.id.is_none() {
            e.id = id.filter(|s| s.len() == 64).map(str::to_string);
        }
        e.seed |= seed;
    }

    fn load_addresses(&self) {
        let seeds: Vec<String> = match std::fs::read_to_string(&self.cfg.seeds_file) {
            Ok(s) => s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect(),
            Err(_) => DEFAULT_SEEDS.iter().map(|s| s.to_string()).collect(),
        };
        for s in seeds {
            if is_ws(&s) {
                if let Some(u) = crate::ws::WsUrl::parse(&s) {
                    self.add_address(&s, u.port, None, true);
                }
            } else if let Ok(sa) = s.parse::<std::net::SocketAddr>() {
                self.add_address(&sa.ip().to_string(), sa.port(), None, true);
            } else {
                ev("warn", "seed_invalid", json!({"seed": s}));
            }
        }
        if let Ok(s) = std::fs::read_to_string(&self.cfg.peers_file) {
            if let Ok(Value::Array(list)) = serde_json::from_str::<Value>(&s) {
                for a in list {
                    let (Some(h), Some(p)) = (a["h"].as_str(), a["p"].as_i64()) else { continue };
                    if acceptable(h, p) {
                        self.add_address(h, p as u16, a["id"].as_str(), false);
                        let mut st = self.st.lock().unwrap();
                        if let Some(e) = st.addrs.get_mut(&(h.to_string(), p as u16)) {
                            e.ok = a["ok"].as_f64().unwrap_or(0.0);
                            e.nets = a["nets"].as_array().map(|l| l.iter().filter_map(|n| WANTED.iter().position(|w| n == w)).fold(0, |m, i| m | 1 << i));
                        }
                    }
                }
            }
        }
    }

    fn save_addresses(&self) {
        let list: Vec<Value> = {
            let st = self.st.lock().unwrap();
            st.addrs.values().filter(|e| e.ok > 0.0).map(|e| json!({"h": e.host, "p": e.port, "id": e.id, "ok": e.ok, "nets": e.nets.map(net_names)})).collect()
        };
        let tmp = self.cfg.peers_file.with_extension("new");
        if let Some(dir) = self.cfg.peers_file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&tmp, serde_json::to_vec(&list).unwrap()).is_ok() {
            let _ = std::fs::rename(&tmp, &self.cfg.peers_file);
        }
    }

    fn outbound_count(&self) -> usize {
        let st = self.st.lock().unwrap();
        st.links.values().filter(|l| !l.inbound).count() + st.dialing.len()
    }

    /// Kandidaten zum Waehlen: faellig, nicht wir, nicht schon verbunden, je IP einer; in der Reihenfolge von State::rank,
    /// darunter direkte vor Tunneln
    fn pick(&self, want: usize) -> Vec<(String, u16)> {
        let mut st = self.st.lock().unwrap();
        let now = Instant::now();
        let mut choices: Vec<(String, u16)> = st
            .addrs
            .iter()
            .filter(|(a, e)| {
                e.next <= now
                    && e.id.as_deref() != Some(self.id.as_str())
                    && !e.id.as_ref().is_some_and(|id| st.links.contains_key(id))
                    && !st.dialing.contains(*a)
            })
            .map(|(a, _)| a.clone())
            .collect();
        choices.shuffle(&mut OsRng);
        let direct_ok: HashSet<String> = st
            .addrs
            .values()
            .filter(|e| !is_ws(&e.host) && e.fail < 3)
            .filter_map(|e| e.id.clone())
            .collect();
        let mut ordered: Vec<(String, u16)> = choices.iter().filter(|a| !is_ws(&a.0)).cloned().collect();
        ordered.extend(choices.into_iter().filter(|a| {
            is_ws(&a.0) && !st.addrs[a].id.as_ref().is_some_and(|id| direct_ok.contains(id))
        }));
        ordered.sort_by_key(|a| st.rank(a));
        // in der Sichtung auch mehrere je IP
        let ordered = if st.survey_until.is_some() { ordered.into_iter().take(want).collect() } else { Self::one_per_ip(&st, ordered, want) };
        for a in &ordered {
            st.dialing.insert(a.clone());
            if let Some(e) = st.addrs.get_mut(a) {
                e.next = now + Duration::from_secs(30);
            }
        }
        ordered
    }

    /// Eine Adresse, von der wir noch nichts wissen, zur Probe (trim); nur eine zugleich, jede nur, bis sie einmal fehlschlug
    fn pick_new(&self) -> Option<(String, u16)> {
        let mut st = self.st.lock().unwrap();
        let now = Instant::now();
        if !st.dialing.is_empty() || st.waiting(now) || st.count(true) + st.count(false) > MAX_LINKS || st.count(false) > self.cfg.outbound {
            return None;
        }
        let a = st.addrs.iter()
            .find(|(a, e)| e.nets.is_none() && e.fail == 0 && e.next <= now && e.id.as_deref() != Some(self.id.as_str())
                && !e.id.as_ref().is_some_and(|id| st.links.contains_key(id) || st.known.contains_key(id)) && !st.ip_taken_for_ours(&addr_group(&a.0)))
            .map(|(a, _)| a.clone())?;
        st.dialing.insert(a.clone());
        st.addrs.get_mut(&a)?.next = now + Duration::from_secs(30);
        Some(a)
    }

    /// Hoechstens `want` davon, je IP und je Knoten nur eine, und keine IP, zu der es schon eine Verbindung gibt
    fn one_per_ip(st: &State, from: Vec<(String, u16)>, want: usize) -> Vec<(String, u16)> {
        let (mut ips, mut ids, mut out) = (HashSet::new(), HashSet::new(), Vec::new());
        for a in from {
            let group = addr_group(&a.0);
            let id = st.addrs.get(&a).and_then(|e| e.id.clone());
            if out.len() >= want || ips.contains(&group) || id.as_ref().is_some_and(|i| ids.contains(i)) || st.ip_taken_for_ours(&group) {
                continue;
            }
            ips.insert(group);
            ids.extend(id);
            out.push(a);
        }
        out
    }

    /// Kandidaten nach einem IP-Wechsel: hoechstens `want` schon einmal erreichte Arcades, die nicht verbunden sind und
    /// gerade nicht gewaehlt werden (direkte Adresse vor Tunnel, dann wie State::rank)
    fn pick_reached(&self, want: usize) -> Vec<(String, u16)> {
        let mut st = self.st.lock().unwrap();
        let now = Instant::now();
        let busy: HashSet<String> = st.dialing.iter().filter_map(|a| st.addrs.get(a).and_then(|e| e.id.clone())).collect();
        let mut best: HashMap<String, (String, u16)> = HashMap::new();
        for (a, e) in &st.addrs {
            let Some(id) = e.id.as_ref() else { continue };
            if e.ok <= 0.0 || id == &self.id || st.links.contains_key(id) || busy.contains(id) || st.dialing.contains(a) {
                continue;
            }
            match best.get(id) {
                Some(old) if !is_ws(&old.0) => {}
                _ if e.next > now => {}
                _ => {
                    best.insert(id.clone(), a.clone());
                }
            }
        }
        let mut out: Vec<(String, u16)> = best.into_values().filter(|a| st.rank(a).0 < 3).collect();
        out.sort_by_key(|a| (st.rank(a), a.clone()));
        let out = Self::one_per_ip(&st, out, want);
        for a in &out {
            st.dialing.insert(a.clone());
            if let Some(e) = st.addrs.get_mut(a) {
                e.next = now + Duration::from_secs(30);
            }
        }
        out
    }

    /// Gerade gelesene oeffentliche IPv4. Beim ersten Mal nur merken; bei einem Wechsel: die neue Adresse
    /// allen Verbindungen sagen (addrs mit unserer Kennung, wenn wir lauschen), Wartezeiten im Adressbuch auf
    /// null und REDIAL_FOR lang alle erreichten Arcades waehlen. Gibt zurueck, ob es ein Wechsel war.
    fn note_public_ip(&self, ip: std::net::Ipv4Addr) -> bool {
        let port = self.announced_port();
        let mut st = self.st.lock().unwrap();
        let old = st.public_ip.replace(ip);
        let Some(old) = old.filter(|o| *o != ip) else { return false };
        let now = Instant::now();
        st.redial_until = Some(now + REDIAL_FOR);
        for e in st.addrs.values_mut() {
            e.next = now;
        }
        let mut told = 0;
        if let Some(p) = port {
            let frame = json!({"t": "addrs", "a": [{"h": ip.to_string(), "p": p, "id": self.id}]});
            for l in st.links.values() {
                if l.tx.send((frame.clone(), Vec::new())).is_ok() {
                    told += 1;
                }
            }
        }
        let reached = st.addrs.values().filter(|e| e.ok > 0.0).count();
        drop(st);
        ev("info", "ip_changed", json!({"old": old.to_string(), "new": ip.to_string(), "told_links": told,
            "redial_s": REDIAL_FOR.as_secs(), "addrs_reached": reached}));
        true
    }

    /// Ist gerade die Phase nach einem IP-Wechsel (alle erreichten Arcades waehlen)?
    fn redialing(&self) -> bool {
        let mut st = self.st.lock().unwrap();
        match st.redial_until {
            Some(t) if t > Instant::now() => true,
            Some(_) => {
                st.redial_until = None;
                drop(st);
                ev("info", "redial_done", json!({"outbound": self.outbound_count()}));
                false
            }
            None => false,
        }
    }

    pub async fn run(self: Arc<Self>) {
        {
            let st = self.st.lock().unwrap();
            ev("info", "start", json!({
                "node_id": self.id, "net": self.cfg.net, "outbound_target": self.cfg.outbound,
                "listen": self.cfg.listen, "max_inbound": self.cfg.max_inbound,
                "version": env!("CARGO_PKG_VERSION"), "addrs_loaded": st.addrs.len(),
                "seeds": st.addrs.values().filter(|e| e.seed).count(),
                "reached_before": st.addrs.values().filter(|e| e.ok > 0.0).count(),
            }));
        }
        if let Some(port) = self.cfg.listen {
            // Ein belegter Port legt den Knoten nicht still: dann eben nur ausgehend
            match bind_listener(port).await {
                Ok(l) => {
                    // vor dem ersten Waehlen setzen: schon die ersten AUTHs nennen den Port
                    self.st.lock().unwrap().listening = l.local_addr().ok().map(|a| a.to_string());
                    let n = self.clone();
                    tokio::spawn(async move { n.accept_loop(l).await });
                }
                Err(e) => ev("error", "listen_failed", json!({"port": port, "error": e.to_string()})),
            }
        }
        // Raeume: Anwesenheit und SUB im Takt (rooms.rs)
        let n2 = self.clone();
        tokio::spawn(async move { n2.rooms_loop().await });
        if let Some(x) = self.ext.clone() {
            let n: Arc<dyn crate::ext::Links> = self.clone();
            tokio::spawn(async move { x.run(n).await });
        }
        let n = self.clone();
        tokio::spawn(async move { n.status_loop().await });
        let n = self.clone();
        tokio::spawn(async move { n.stats_loop().await });
        let n = self.clone();
        tokio::spawn(async move {
            loop {
                sleep(SAVE_EVERY).await;
                n.save_addresses();
            }
        });
        if let Some(path) = self.cfg.ip_file.clone() {
            let n = self.clone();
            tokio::spawn(async move {
                loop {
                    if let Some(ip) = std::fs::read_to_string(&path).ok().as_deref().and_then(read_public_ip) {
                        n.note_public_ip(ip);
                    }
                    sleep(IP_CHECK_EVERY).await;
                }
            });
        }
        loop {
            let news = self.st.lock().unwrap().survey(Instant::now(), self.cfg.outbound, self.cfg.max_inbound);
            if let Some((what, how)) = news {
                ev("info", what, how);
            }
            let surveying = self.st.lock().unwrap().survey_until.is_some();
            if !surveying {
                let (gone, spare) = {
                    let mut st = self.st.lock().unwrap();
                    let now = Instant::now();
                    (st.trim(now, self.cfg.outbound, self.cfg.max_inbound), st.swap_out(now, self.cfg.outbound))
                };
                for peer in gone.into_iter().chain(spare) {
                    ev("info", "making_room", json!({"peer": peer}));
                }
            }
            let free = || {
                if surveying {
                    return SURVEY_OUT.saturating_sub(self.outbound_count());
                }
                let inbound = { let st = self.st.lock().unwrap(); st.count(true) + st.accepting };
                self.cfg.outbound.min(MAX_LINKS.saturating_sub(inbound)).saturating_sub(self.outbound_count())
            };
            // alles belegt: eine noch nie versuchte Adresse zur Probe waehlen
            if !surveying && free() == 0 {
                if let Some(addr) = self.pick_new() {
                    let n = self.clone();
                    tokio::spawn(async move { n.dial(addr).await });
                }
            }
            if self.redialing() {
                for addr in self.pick_reached(free()) {
                    let n = self.clone();
                    tokio::spawn(async move { n.dial(addr).await });
                }
            }
            for addr in self.pick(free()) {
                let n = self.clone();
                tokio::spawn(async move { n.dial(addr).await });
            }
            sleep(DIAL_EVERY).await;
        }
    }

    pub fn shutdown(&self) {
        ev("info", "shutdown", json!({"uptime_s": self.started.elapsed().as_secs(), "links": self.st.lock().unwrap().links.len()}));
        self.save_addresses();
        let _ = std::fs::remove_file(&self.cfg.status_file);
    }

    async fn dial(self: Arc<Self>, addr: (String, u16)) {
        let target = dial_string(&addr.0, addr.1);
        let limit = if is_ws(&addr.0) { 12 } else { 5 };
        let t0 = Instant::now();
        let mut connect_ms = 0.0;
        let res = async {
            let io = timeout(Duration::from_secs(limit), link::connect(&target)).await.map_err(|_| link::LinkError::Timeout)??;
            connect_ms = t0.elapsed().as_secs_f64() * 1000.0;
            handshake(io, &self.key, &self.cfg.net, true, self.announced_port()).await
        }
        .await;
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let lk = match res {
            Ok(l) => l,
            Err(e) => {
                let mut st = self.st.lock().unwrap();
                st.dialing.remove(&addr);
                let (mut fail, mut wait) = (0, 0);
                if let Some(en) = st.addrs.get_mut(&addr) {
                    en.fail += 1;
                    wait = (5u64 << en.fail.min(7)).min(600);
                    en.next = Instant::now() + Duration::from_secs(wait);
                    fail = en.fail;
                }
                drop(st);
                ev("debug", "dial_failed", json!({"addr": target, "error": e.to_string(), "ms": (total_ms * 10.0).round() / 10.0,
                    "fails_in_row": fail, "retry_in_s": wait}));
                return;
            }
        };
        let peer = lk.peer_id();
        let fresh;
        {
            let mut st = self.st.lock().unwrap();
            st.dialing.remove(&addr);
            let en = st.addrs.get_mut(&addr).expect("Adresse");
            fresh = en.ok == 0.0;
            en.id = Some(peer.clone());
            en.ok = now_unix();
            en.fail = 0;
            en.next = Instant::now() + Duration::from_secs(30);
            if st.links.contains_key(&peer) {
                // eine Verbindung pro Knoten (z.B. TCP und Tunnel zum selben Knoten)
                drop(st);
                ev("debug", "duplicate_link", json!({"addr": target, "peer": peer}));
                let_go(lk);
                return;
            }
        }
        ev("info", "link_up", json!({"peer": peer, "addr": target, "transport": if is_ws(&addr.0) { "websocket" } else { "tcp" },
            "connect_ms": (connect_ms * 10.0).round() / 10.0, "handshake_ms": ((total_ms - connect_ms) * 10.0).round() / 10.0,
            "first_time": fresh}));
        if fresh {
            self.tell_others(&addr, &peer);
        }
        self.run_link(lk, addr, peer, false).await;
    }

    /// op/me-Rahmen aus about.json: nur Felder in der Form, die die Arcades annehmen (said_tag: 2-24 a-z0-9_,
    /// name bis 60 Zeichen, owner {a, x, s}); ohne Datei oder ohne Inhalt nichts.
    fn about_frame(&self) -> Option<Value> {
        let path = self.cfg.about_file.as_ref()?;
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        Some(about_to_frame(&v))
    }

    /// Port, den wir im AUTH nennen: nur, wenn wir wirklich lauschen
    fn announced_port(&self) -> Option<u16> {
        let st = self.st.lock().unwrap();
        st.listening.as_ref().and(self.cfg.listen)
    }

    /// Eingehende Verbindungen annehmen, bis MAX_INBOUND (laufende Handshakes mitgezaehlt)
    pub async fn accept_loop(self: Arc<Self>, lst: TcpListener) {
        let local = lst.local_addr().map(|a| a.to_string()).unwrap_or_default();
        self.st.lock().unwrap().listening = Some(local.clone());
        ev("info", "listening", json!({"addr": local, "max_inbound": self.cfg.max_inbound}));
        loop {
            let (sock, from) = match lst.accept().await {
                Ok(x) => x,
                Err(e) => {
                    // z.B. keine Dateideskriptoren mehr: kurz warten statt im Kreis zu laufen
                    ev("warn", "accept_failed", json!({"error": e.to_string()}));
                    sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };
            // je IP (IPv6: je /64) eine Verbindung, eigene mitgezaehlt; in der Sichtung mehr. Kein Platz: der Rueckruf, um den
            // wir gerade gebeten haben (Sind wir erreichbar?), darf den Handshake machen, dann ist Schluss (Probe). Auch
            // jeder andere darf sagen, wer er ist (Gate): hilft er mehr als eine bestehende, kommt er herein (admit)
            let group = ip_group(from.ip());
            let admitted = {
                let mut st = self.st.lock().unwrap();
                let now = Instant::now();
                let busy = st.links.values().filter(|l| l.inbound).count() + st.accepting;
                let shaking = st.accepting_from.get(&group).copied().unwrap_or(0);
                let room = if st.survey_until.is_some() {
                    busy < SURVEY_IN && shaking + st.links.values().filter(|l| addr_group(&l.addr.0) == group).count() < SURVEY_PER_IP
                } else {
                    busy < self.cfg.max_inbound && busy + st.count(false) + st.dialing.len() < MAX_LINKS && shaking == 0 && !st.ip_taken(&group)
                };
                let again = st.again.get(&group).is_some_and(|t| *t > now);
                let how = if again && !st.probe_from.get(&group).is_some_and(|t| *t > now) {
                    None
                } else if room && !again {
                    st.accepting += 1;
                    Some(Admission::Room)
                } else if shaking > 0 {
                    None
                } else if st.probe_from.remove(&group).is_some_and(|t| t > now) {
                    Some(Admission::Probe)
                } else if st.gating < GATE {
                    st.gating += 1;
                    Some(Admission::Gate)
                } else {
                    None
                };
                if how.is_some() {
                    *st.accepting_from.entry(group.clone()).or_default() += 1;
                }
                how
            };
            let Some(how) = admitted else {
                ev("debug", "inbound_refused", json!({"from": from.to_string(), "reason": "voll oder schon eine Verbindung von dieser IP"}));
                drop(sock);
                continue;
            };
            let n = self.clone();
            tokio::spawn(async move { n.accept_one(sock, from, how).await });
        }
    }

    async fn accept_one(self: Arc<Self>, sock: TcpStream, from: SocketAddr, how: Admission) {
        let host = canonical_ip(from.ip()).to_string();
        let target = dial_string(&host, from.port());
        let _ = sock.set_nodelay(true);
        let (r, w) = sock.into_split();
        let t0 = Instant::now();
        // handshake() begrenzt jeden Schritt auf 10 s: ein stummer Gegenueber haelt keinen Platz
        let res = handshake((Rd::Tcp(r), Wr::Tcp(w)), &self.key, &self.cfg.net, false, self.announced_port()).await;
        {
            let mut st = self.st.lock().unwrap();
            match how {
                Admission::Room => st.accepting = st.accepting.saturating_sub(1),
                Admission::Gate => st.gating = st.gating.saturating_sub(1),
                Admission::Probe => {}
            }
            let group = ip_group(from.ip());
            if let Some(c) = st.accepting_from.get_mut(&group) {
                *c = c.saturating_sub(1);
                if *c == 0 {
                    st.accepting_from.remove(&group);
                }
            }
        }
        let lk = match res {
            Ok(l) => l,
            Err(e) => {
                ev("debug", "inbound_failed", json!({"from": target, "error": e.to_string()}));
                return;
            }
        };
        let peer = lk.peer_id();
        // Wo er sagt, dass er erreichbar ist: eine Spur, weitergegeben erst, wenn wir ihn dort erreicht haben
        if let Some(p) = lk.peer_listen {
            if acceptable(&host, p as i64) {
                self.add_address(&host, p, Some(&peer), false);
            }
        }
        if how == Admission::Probe {
            ev("debug", "inbound_probe", json!({"addr": target, "peer": peer}));
            let_go(lk);
            return;
        }
        let locked = {
            let mut st = self.st.lock().unwrap();
            if st.links.contains_key(&peer) {
                st.not_again(ip_group(from.ip()), DUPLICATE_WAIT);
                drop(st);
                ev("debug", "duplicate_link", json!({"addr": target, "peer": peer, "inbound": true}));
                let_go(lk);
                return;
            }
            if st.no_nodes.get(&peer).is_some_and(|t| *t > Instant::now()) {
                // keine Sperre fuer die IP: dahinter kann eine zweite Arcade stehen, die Knoten hat
                drop(st);
                ev("debug", "inbound_no_nodes", json!({"addr": target, "peer": peer}));
                let_go(lk);
                return;
            }
            let gives_way = match how {
                Admission::Gate => match st.admit(&peer, &ip_group(from.ip()), self.cfg.max_inbound, Instant::now()) {
                    Ok(who) => who,
                    Err(why) => {
                        st.not_again(ip_group(from.ip()), REFUSED_WAIT);
                        drop(st);
                        ev("debug", "inbound_refused", json!({"from": target, "peer": peer, "reason": why}));
                        let_go(lk);
                        return;
                    }
                },
                _ => None,
            };
            let locked = st.flaps.connect(&peer, Instant::now());
            if let (None, Some(l)) = (locked, gives_way.as_ref().and_then(|id| st.links.get_mut(id))) {
                l.leaving = Some("macht einer Arcade Platz, die mehr hilft");
            }
            locked
        };
        if let Some(left) = locked {
            ev("debug", "inbound_locked", json!({"addr": target, "peer": peer, "left_s": left.as_secs()}));
            let_go(lk);
            return;
        }
        ev("info", "link_up", json!({"peer": peer, "addr": target, "transport": "tcp", "inbound": true,
            "handshake_ms": (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0, "peer_listen": lk.peer_listen}));
        self.run_link(lk, (host, from.port()), peer, true).await;
    }

    /// Neu erreichte Adresse den bestehenden Verbindungen mitteilen
    fn tell_others(&self, addr: &(String, u16), peer: &str) {
        let st = self.st.lock().unwrap();
        for (id, l) in &st.links {
            if id != peer {
                let _ = l.tx.send((json!({"t": "addrs", "a": [{"h": addr.0, "p": addr.1, "id": peer}]}), Vec::new()));
            }
        }
    }

    async fn run_link(self: Arc<Self>, lk: link::Link, addr: (String, u16), peer: String, inbound: bool) {
        let (out_tx, mut out_rx) = OutTx::new();
        let link::Link { mut tx, mut rx, .. } = {
            let mut st = self.st.lock().unwrap();
            // beides kann waehrend des Handshakes entstanden sein (zwei eingehende einer IP: trim entscheidet)
            let group = addr_group(&addr.0);
            let survey = st.survey_until.is_some();
            if st.links.contains_key(&peer) || !survey && !inbound && st.ip_taken_for_ours(&group) {
                drop(st);
                let_go(lk);
                return;
            }
            for l in st.links.values_mut().filter(|l| !survey && !inbound && l.leaving.is_none() && addr_group(&l.addr.0) == group) {
                l.leaving = Some("macht einer selbst gewaehlten Arcade derselben IP Platz");
            }
            st.links.insert(
                peer.clone(),
                LinkInfo { addr: addr.clone(), inbound, since: Instant::now(), rtt: None, nets: 0, said: Value::Null, relay: Vec::new(), heard: false, served: false, bare: Instant::now(), leaving: None, tx: out_tx.clone(),
                    frames: BTreeMap::new(), frames_logged: BTreeMap::new() },
            );
            // unsere erreichten Adressen weitergeben (wie die Arcades beim Verbindungsaufbau)
            let good: Vec<Value> = st
                .addrs
                .values()
                .filter(|e| e.ok > 0.0 && e.id.is_some() && e.id.as_deref() != Some(peer.as_str()))
                .take(50)
                .map(|e| json!({"h": e.host, "p": e.port, "id": e.id}))
                .collect();
            if !good.is_empty() {
                let _ = out_tx.send((json!({"t": "addrs", "a": good}), Vec::new()));
            }
            // Sind wir von aussen erreichbar? Die Gegenseite waehlt die Adresse, von der unsere Verbindung
            // kommt, auf unserem Port und sagt, ob dort wir antworten (dialback). Nur ueber direkte
            // ausgehende TCP-Verbindungen: hinter einem Tunnel kennt sie keine Adresse von uns.
            if let (false, false, Some(_), Some(port)) = (inbound, is_ws(&addr.0), st.listening.as_ref(), self.cfg.listen) {
                let mut b = [0u8; 8];
                OsRng.fill_bytes(&mut b);
                let n = hex::encode(b);
                if st.dialback_asked.len() >= 64 {
                    st.dialback_asked.clear(); // unbeantwortete Fragen nicht ewig sammeln
                }
                st.dialback_asked.insert(n.clone(), peer.clone());
                let now = Instant::now();
                st.probe_from.retain(|_, t| *t > now);
                st.probe_from.insert(addr_group(&addr.0), now + PROBE_WAIT);
                let _ = out_tx.send((json!({"t": "dialback", "port": port, "n": n}), Vec::new()));
            }
            lk
        };

        if let Some(x) = &self.ext {
            x.link_up(&peer, inbound);
        }
        // sind Spieler dieser Box in Raeumen, erfaehrt die neue Verbindung das gleich
        if let Some(sub) = self.rooms.lock().unwrap().current_sub(&self.key, &self.id) {
            let _ = out_tx.send((sub, Vec::new()));
        }
        // Schreiber: alles, was in den Kanal kommt, geht verschluesselt raus
        // (A-M01) gezaehlt; haengt ein Schreiben laenger als WRITE_TIMEOUT, gilt die Schlange als voll (der Leser trennt)
        let (queued, full) = (out_tx.queued.clone(), out_tx.full.clone());
        let writer = tokio::spawn(async move {
            while let Some(v) = out_rx.recv().await {
                queued.fetch_sub(1, Ordering::Relaxed);
                if !matches!(timeout(WRITE_TIMEOUT, tx.send(&v.0, &v.1)).await, Ok(Ok(_))) {
                    full.store(true, Ordering::Relaxed);
                    break;
                }
            }
        });
        // Wer betreibt diese Arcade (op/me): gleich und dann jede Minute, aus about.json (frisch gelesen)
        let (n2, t3) = (self.clone(), out_tx.clone());
        let teller = tokio::spawn(async move {
            loop {
                if let Some(f) = n2.about_frame() {
                    if t3.send((f, Vec::new())).is_err() {
                        break;
                    }
                }
                sleep(ABOUT_EVERY).await;
            }
        });
        // Pinger: nach 1 s, dann alle 15 s
        let pings: Arc<Mutex<HashMap<String, Instant>>> = Arc::new(Mutex::new(HashMap::new()));
        let (p2, t2) = (pings.clone(), out_tx.clone());
        let pinger = tokio::spawn(async move {
            sleep(Duration::from_secs(1)).await;
            loop {
                let mut b = [0u8; 4];
                OsRng.fill_bytes(&mut b);
                let n = hex::encode(b);
                {
                    let mut p = p2.lock().unwrap();
                    p.insert(n.clone(), Instant::now());
                    if p.len() > 8 {
                        let oldest = p.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone());
                        if let Some(k) = oldest {
                            p.remove(&k);
                        }
                    }
                }
                if t2.send((json!({"t": "ping", "n": n}), Vec::new())).is_err() {
                    break;
                }
                sleep(PING_EVERY).await;
            }
        });

        let reason;
        loop {
            let body = match timeout(DEAD_AFTER, rx.recv()).await {
                Ok(Ok(b)) => b,
                Ok(Err(e)) => {
                    reason = e.to_string();
                    break;
                }
                Err(_) => {
                    reason = format!("{} s still", DEAD_AFTER.as_secs());
                    break;
                }
            };
            let (kind, header) = match body {
                Body::Json(h, b) => (h.get("t").and_then(Value::as_str).unwrap_or("?").to_string(), Some((h, b))),
                // binaerer Raum-Rahmen: als dasselbe Dict wie die JSON-Form (rooms.rs)
                Body::BinaryPub(p) => ("pub".to_string(), crate::rooms::unpack_pub(&p)),
            };
            // (A-M01) liest die Gegenseite nicht mehr, waechst nichts weiter: trennen
            if out_tx.is_full() {
                reason = format!("Sendeschlange voll ({MAX_QUEUED} Rahmen oder {} s ein Schreiben)", WRITE_TIMEOUT.as_secs());
                break;
            }
            if let Some(why) = self.st.lock().unwrap().links.get(&peer).and_then(|l| l.leaving) {
                reason = why.to_string();
                break;
            }
            let first = {
                let mut st = self.st.lock().unwrap();
                let l = st.links.get_mut(&peer).expect("Link");
                let counted = frame_kind(&l.frames, &kind);
                let c = l.frames.entry(counted).or_default();
                *c += 1;
                *c == 1
            };
            if first {
                // beim ersten Auftreten einer Nachrichtenart: Kopf (gekuerzt) mitschreiben
                let sample = match &body_preview(&header.as_ref().map(|x| x.0.clone())) {
                    Some(s) => Value::from(s.clone()),
                    None => Value::Null,
                };
                ev("debug", "first_frame", json!({"peer": peer, "kind": kind.chars().take(MAX_KIND_LEN).collect::<String>(), "sample": sample}));
            }
            if let Some((h, _)) = header.as_ref().filter(|(h, _)| kind == "cr" && h["op"] == "offer") {
                self.note_offer(&peer, nets_of(&h["nets"]));
                if let Some(l) = self.st.lock().unwrap().links.get_mut(&peer) {
                    l.said = h.clone();
                }
            }
            // eine Arcade ohne Chain-Knoten macht Platz (geprueft bei jedem Rahmen, spaetestens beim pong)
            if self.offers_nothing(&peer, Instant::now()) {
                reason = "bietet zu wenig gewuenschte Chain-Knoten an".to_string();
                break;
            }
            let Some((h, blob)) = header else { continue };
            match kind.as_str() {
                "ping" => {
                    if let Some(n) = h.get("n").and_then(Value::as_str) {
                        let _ = out_tx.send((json!({"t": "pong", "n": n.chars().take(16).collect::<String>()}), Vec::new()));
                    }
                }
                "pong" => {
                    let sent = h.get("n").and_then(Value::as_str).and_then(|n| pings.lock().unwrap().remove(n));
                    if let Some(t) = sent {
                        let rtt = t.elapsed().as_secs_f64();
                        if let Some(l) = self.st.lock().unwrap().links.get_mut(&peer) {
                            l.rtt = Some(l.rtt.map_or(rtt, |r| 0.7 * r + 0.3 * rtt));
                        }
                    }
                }
                "addrs" => {
                    if let Some(list) = h.get("a").and_then(Value::as_array) {
                        let (mut new, mut refused) = (Vec::new(), Vec::new());
                        for a in list.iter().take(50) {
                            let (Some(host), Some(port)) = (a.get("h").and_then(Value::as_str), a.get("p").and_then(Value::as_i64)) else { continue };
                            if acceptable(host, port) {
                                let known = self.st.lock().unwrap().addrs.contains_key(&(host.to_string(), port as u16));
                                self.add_address(host, port as u16, a.get("id").and_then(Value::as_str), false);
                                if !known {
                                    new.push(dial_string(host, port as u16));
                                }
                            } else {
                                refused.push(format!("{host}:{port}"));
                            }
                        }
                        if !new.is_empty() || !refused.is_empty() {
                            ev("debug", "addrs", json!({"peer": peer, "new": new, "refused": refused}));
                        }
                    }
                }
                // Raeume (rooms.rs): SUBs geben Wege, PUBs in unsere Raeume Ereignisse fuer unsere Spieler
                "sub" => {
                    self.rooms.lock().unwrap().on_sub(&peer, &h, &self.id);
                }
                "pub" => {
                    let ev = {
                        let mut r = self.rooms.lock().unwrap();
                        let ev = r.on_pub(&h, &blob, &self.id);
                        r.spend_events(&ev);
                        ev
                    };
                    self.room_events(ev);
                }
                // der schnelle Weg zwischen Arcades (fast.rs)
                "fx" => {
                    let (ev, out) = {
                        let mut r = self.rooms.lock().unwrap();
                        let (ev, out) = r.on_fx(&self.key, &peer, &h, &blob, &self.id);
                        r.spend_events(&ev);
                        (ev, out)
                    };
                    self.room_events(ev);
                    self.send_out(out);
                }
                // von einer Arcade, die uns gerade mit einer anderen verbindet (side.rs)
                "rl" => self.rl_in(&peer, &h, blob),
                // Relays: nur merken, wo sie stehen; den Zugang erfragt der Dienst (sh "tu"). Wir selbst bieten keins an.
                "st" if h["op"] == "have" => {
                    if let Some(l) = self.st.lock().unwrap().links.get_mut(&peer) {
                        l.relay = relay_addrs(&h["s"]);
                    }
                }
                "dialback-said" => {
                    let n = h.get("n").and_then(Value::as_str).unwrap_or("");
                    let mut st = self.st.lock().unwrap();
                    // nur Antworten auf eigene Fragen an genau diesen Knoten
                    if st.dialback_asked.get(n) == Some(&peer) {
                        st.dialback_asked.remove(n);
                        let ok = h.get("ok").and_then(Value::as_bool) == Some(true);
                        let host: String = h.get("host").and_then(Value::as_str).unwrap_or("").chars().take(64).collect();
                        st.dialback.insert(peer.clone(), json!({"peer": &peer[..16], "ok": ok, "seen_as": host, "at": now_unix().round()}));
                        drop(st);
                        ev("info", "dialback", json!({"peer": peer, "ok": ok, "seen_as": host}));
                    }
                }
                // Erweiterungen, die ein lokaler Dienst bestellt hat (ext.rs, z. B. cr): an ihn; sonst und
                // sub/pub: zaehlen, nicht weiterleiten (Blatt)
                _ => {
                    if let Some(x) = &self.ext {
                        x.frame(&peer, &kind, &h, &blob);
                    }
                }
            }
        }
        pinger.abort();
        teller.abort();
        writer.abort();
        let gone = {
            let mut st = self.st.lock().unwrap();
            st.again.clear();
            st.links.remove(&peer)
        };
        if let (Some(x), true) = (&self.ext, gone.is_some()) {
            x.link_down(&peer);
        }
        if let Some(l) = gone {
            ev("info", "link_down", json!({"peer": peer, "addr": dial_string(&l.addr.0, l.addr.1), "inbound": l.inbound, "reason": reason,
                "up_s": l.since.elapsed().as_secs(), "rtt_ms": l.rtt.map(|r| (r * 10000.0).round() / 10.0), "frames": l.frames}));
        }
    }

    /// Verbundene Arcades mit einem Relay, die schnellste zuerst: [{"peer", "a": [[Adresse, Port], ...]}]
    fn relays(&self) -> Vec<Value> {
        let st = self.st.lock().unwrap();
        let mut v: Vec<_> = st.links.iter().filter(|(_, l)| !l.relay.is_empty() && l.leaving.is_none()).collect();
        v.sort_by(|a, b| a.1.rtt.unwrap_or(9.0).total_cmp(&b.1.rtt.unwrap_or(9.0)));
        v.into_iter().map(|(id, l)| json!({"peer": id, "a": l.relay})).collect()
    }

    /// Eine Arcade sagt, welche Chain-Knoten sie anbietet: an der Verbindung und im Adressbuch merken
    fn note_offer(&self, peer: &str, nets: u8) {
        let mut st = self.st.lock().unwrap();
        if st.known.len() < FLAPS_KEPT || st.known.contains_key(peer) {
            st.known.insert(peer.to_string(), nets);
        }
        if let Some(l) = st.links.get_mut(peer) {
            let before = l.offers();
            l.nets = nets;
            l.heard = true;
            if l.offers() {
                l.served = true;
            } else if before {
                l.bare = Instant::now();
            }
        }
        for e in st.addrs.values_mut().filter(|e| e.id.as_deref() == Some(peer)) {
            e.nets = Some(nets);
        }
    }

    /// Reicht ihr Angebot nicht: gleich das erste, in FIRST_OFFER keins, oder seit OFFER_WAIT keins mehr, das reicht?
    /// Dann wird sie erst nach NO_OFFER_RETRY wieder gewaehlt oder hereingelassen. Ihre IP bleibt frei: andere Arcades dahinter werden gleich gewaehlt, ist dort noch keine bekannt,
    /// eine auf dem ueblichen Port.
    fn offers_nothing(&self, peer: &str, now: Instant) -> bool {
        let mut st = self.st.lock().unwrap();
        let Some(host) = st
            .links
            .get(peer)
            .filter(|l| !l.offers() && (l.heard && !l.served || now.saturating_duration_since(l.bare) >= if l.served { OFFER_WAIT } else { FIRST_OFFER }))
            .map(|l| l.addr.0.clone())
        else {
            return false;
        };
        st.keep_out(peer, now);
        let group = addr_group(&host);
        let mut others = false;
        for e in st.addrs.values_mut() {
            if e.id.as_deref() == Some(peer) {
                e.nets.get_or_insert(0);
            } else if addr_group(&e.host) == group {
                others = true;
                if e.nets.is_none_or(|n| enough(&e.host, n)) {
                    e.next = now;
                }
            }
        }
        let usual = st.addrs.contains_key(&(host.clone(), LISTEN_PORT));
        drop(st);
        if !others && !usual && !is_ws(&host) && acceptable(&host, LISTEN_PORT as i64) {
            self.add_address(&host, LISTEN_PORT, None, false);
        }
        true
    }

    /// Jede Minute: pro Verbindung Antwortzeit und Nachrichten seit der letzten Statistik
    async fn stats_loop(self: Arc<Self>) {
        loop {
            sleep(STATS_EVERY).await;
            let mut st = self.st.lock().unwrap();
            let mut links = Vec::new();
            for (id, l) in st.links.iter_mut() {
                let delta: BTreeMap<String, u64> = l
                    .frames
                    .iter()
                    .map(|(k, v)| (k.clone(), v - l.frames_logged.get(k).copied().unwrap_or(0)))
                    .filter(|(_, d)| *d > 0)
                    .collect();
                l.frames_logged = l.frames.clone();
                links.push(json!({"peer": &id[..16], "addr": dial_string(&l.addr.0, l.addr.1), "inbound": l.inbound,
                    "rtt_ms": l.rtt.map(|r| (r * 10000.0).round() / 10.0), "up_s": l.since.elapsed().as_secs(), "frames_1min": delta}));
            }
            let known = st.addrs.len();
            let reached = st.addrs.values().filter(|e| e.ok > 0.0).count();
            let backing_off = st.addrs.values().filter(|e| e.next > Instant::now() && e.fail > 0).count();
            drop(st);
            ev("debug", "stats", json!({"links": links, "addrs_known": known, "addrs_reached": reached, "backing_off": backing_off}));
        }
    }

    fn status(&self) -> Value {
        let st = self.st.lock().unwrap();
        let links: Vec<Value> = st
            .links
            .iter()
            .map(|(id, l)| {
                json!({
                    "id": id,
                    "addr": dial_string(&l.addr.0, l.addr.1),
                    "transport": if is_ws(&l.addr.0) { "websocket" } else { "tcp" },
                    "inbound": l.inbound,
                    "offers": l.offers(),
                    "nets": net_names(l.nets),
                    "rtt_ms": l.rtt.map(|r| (r * 10000.0).round() / 10.0),
                    "up_s": l.since.elapsed().as_secs(),
                    "frames": l.frames,
                })
            })
            .collect();
        json!({
            "node_id": self.id,
            "net": self.cfg.net,
            "mode": if st.listening.is_some() { "leaf" } else { "leaf-outbound" },
            "listening": st.listening,
            "uptime_s": self.started.elapsed().as_secs(),
            "links": links,
            "inbound": st.links.values().filter(|l| l.inbound).count(),
            "outbound": st.links.values().filter(|l| !l.inbound).count(),
            "sharers": WANTED.iter().zip(st.sharers()).map(|(n, c)| (n.to_string(), json!(c))).collect::<serde_json::Map<_, _>>(),
            "survey_s_left": st.survey_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs()),
            "no_nodes": st.no_nodes.values().filter(|t| **t > Instant::now()).count(),
            "locked": st.flaps.locked(Instant::now()),
            "dialing": st.dialing.len(),
            "addrs_known": st.addrs.len(),
            "addrs_reached": st.addrs.values().filter(|e| e.ok > 0.0).count(),
            // Rueckrufe der Gegenseiten: ok = dort, wo sie uns sehen, sind wir von aussen erreichbar
            "dialback": st.dialback.values().cloned().collect::<Vec<Value>>(),
            "reachable": st.dialback.values().any(|d| d["ok"] == true),
            "public_ip": st.public_ip.map(|i| i.to_string()),
            "redial_s_left": st.redial_until.map(|t| t.saturating_duration_since(Instant::now()).as_secs()),
            "rooms": self.rooms.lock().unwrap().status(),
        })
    }

    async fn status_loop(self: Arc<Self>) {
        loop {
            let tmp = self.cfg.status_file.with_extension("new");
            if std::fs::write(&tmp, format!("{}\n", self.status())).is_ok() {
                // lesbar fuer die Gruppe (monos-admin: Knoten-Kennung fuer signierte Einstellungen), nicht fuer alle
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o640));
                }
                let _ = std::fs::rename(&tmp, &self.cfg.status_file);
            }
            sleep(STATUS_EVERY).await;
        }
    }
}

impl Node {
    /// Was die Raumschicht hinausschicken will: an eine Verbindung, oder (None) an alle
    fn send_out(&self, out: crate::rooms::Out) {
        if out.is_empty() {
            return;
        }
        let st = self.st.lock().unwrap();
        for (to, h, blob) in out {
            match to {
                Some(p) => {
                    if let Some(l) = st.links.get(&p) {
                        // eine Verbindung, die nicht nachkommt: alte Positionen helfen niemandem
                        if h["t"] == "fx" && h["rel"] != true && l.tx.queued() > FX_BACKLOG {
                            continue;
                        }
                        let _ = l.tx.send((h, blob));
                    }
                }
                None => {
                    for l in st.links.values() {
                        let _ = l.tx.send((h.clone(), blob.clone()));
                    }
                }
            }
        }
    }

    fn link_ids(&self) -> std::collections::HashSet<String> {
        self.st.lock().unwrap().links.keys().cloned().collect()
    }

    fn room_events(&self, ev: Vec<crate::rooms::Event>) {
        if let (Some(x), false) = (&self.ext, ev.is_empty()) {
            x.room_events(ev);
        }
    }

    /// Der Takt der Raeume: alle HERE_EVERY Anwesenheit, alle SUB_EVERY (und bei Aenderung) die eigene SUB
    pub async fn rooms_loop(self: Arc<Self>) {
        // der schnelle Takt (fast.rs): alle 50 ms Wartendes, alle 250 ms Raumwechsel und Gruesse
        let n = self.clone();
        tokio::spawn(async move {
            for beat in 0u64.. {
                sleep(Duration::from_millis(50)).await;
                let quick = beat % 5 == 0;
                if !quick && !n.rooms.lock().unwrap().waiting() {
                    continue;
                }
                let links = n.link_ids();
                let out = {
                    let mut r = n.rooms.lock().unwrap();
                    let mut out = r.flush(&n.key, &n.id, &links);
                    if quick {
                        out.extend(r.quick(&n.key, &n.id, &links));
                    }
                    out
                };
                n.send_out(out);
            }
        });
        let mut last_sub = Instant::now();
        loop {
            sleep(crate::rooms::HERE_EVERY).await;
            let due = last_sub.elapsed() >= crate::rooms::SUB_EVERY;
            if due {
                last_sub = Instant::now();
            }
            let (ev, out) = self.rooms.lock().unwrap().tick(&self.key, &self.id, due);
            self.room_events(ev);
            self.send_out(out);
        }
    }
}

impl crate::ext::Links for Node {
    fn offers(&self) -> Vec<(String, Value)> {
        self.st.lock().unwrap().links.iter().filter(|(_, l)| !l.said.is_null()).map(|(id, l)| (id.clone(), l.said.clone())).collect()
    }

    /// Raum-Befehle des lokalen Dienstes: join, leave, send (Nutzlast im Anhang), touch, members
    fn room(&self, h: &Value, blob: Vec<u8>) -> Value {
        let room = h["room"].as_str().unwrap_or("");
        let member = h["member"].as_str().unwrap_or("");
        let links = self.link_ids();
        let mut r = self.rooms.lock().unwrap();
        let (ev, out, reply) = match h["do"].as_str() {
            Some("join") => match r.join(&self.key, &self.id, room, member, h.get("cred").filter(|c| c.is_object()).cloned()) {
                Ok((ev, out, members)) => {
                    r.set_fast(room, member, h["fast"] == true);
                    (ev, out, json!({"ok": true, "me": member, "node": self.id, "members": members}))
                }
                Err(e) => (vec![], vec![], json!({"ok": false, "error": e})),
            },
            Some("fast") => {
                let to: Vec<String> = h["to"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
                match r.fast_send(&self.key, &self.id, room, member, &to, h["rel"] == true, h["bin"] == true, &blob, &links) {
                    Ok((ev, out, n)) => (ev, out, json!({"ok": true, "sent": n})),
                    Err(e) => (vec![], vec![], json!({"ok": false, "error": e})),
                }
            }
            Some("lanes") => (vec![], vec![], json!({"ok": true, "lanes": r.lanes(room, member, &links)})),
            Some("live") => (vec![], vec![], json!({"ok": true, "live": r.live(room)})),
            Some("relays") => (vec![], vec![], json!({"ok": true, "relays": self.relays()})),
            Some("leave") => {
                let (ev, out) = r.leave(&self.key, &self.id, room, member);
                (ev, out, json!({"ok": true}))
            }
            Some("send") => match r.send(&self.key, &self.id, room, member, &blob) {
                Ok((ev, out)) => (ev, out, json!({"ok": true})),
                Err(e) => (vec![], vec![], json!({"ok": false, "error": e})),
            },
            Some("touch") => {
                let ok = r.touch(room, member);
                (vec![], vec![], json!({"ok": ok, "error": if ok { Value::Null } else { json!("not in that room") }}))
            }
            Some("members") => (vec![], vec![], json!({"ok": true, "members": r.members(room, &self.id)})),
            _ => (vec![], vec![], json!({"ok": false, "error": "room ops are join, leave, send, fast, lanes, live, relays, touch, members"})),
        };
        r.spend_events(&ev);
        drop(r);
        self.room_events(ev);
        self.send_out(out);
        reply
    }

    fn send_to(&self, peer: &str, h: Value, blob: Vec<u8>) -> bool {
        if let Some(l) = self.st.lock().unwrap().links.get(peer) {
            return l.tx.send((h, blob)).is_ok();
        }
        self.side_send(peer, h, blob)
    }
    fn reach(self: Arc<Self>, peer: String, at: Vec<String>, via: Vec<(String, String)>) -> crate::ext::Reached {
        Box::pin(self.reach_out(peer, at, via))
    }
    fn done(&self, peer: &str) {
        self.side_done(peer);
    }
    fn faucet(&self, addr: &str) -> usize {
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let f = faucet_ask(&self.key, addr, at);
        let n = self.st.lock().unwrap().links.values().filter(|l| l.tx.send((f.clone(), Vec::new())).is_ok()).count();
        ev("info", "faucet_ask", json!({"links": n}));
        n
    }
    fn links(&self) -> Vec<(String, bool, Option<f64>)> {
        self.st.lock().unwrap().links.iter().map(|(id, l)| (id.clone(), l.inbound, l.rtt)).collect()
    }
    fn node_id(&self) -> String {
        self.id.clone()
    }
}

/// Die Bitte an das Arcade-Netzwerk, `addr` mit tARC aufzufuellen (v1 arcfaucet.rs `ask`: bis 0,05, einmal am Tag je Adresse):
/// {a: unser Knoten, addr, at, k:"ask", sig}, unterschrieben wie die wl-Saetze (alles ausser sig)
fn faucet_ask(key: &SigningKey, addr: &str, at: u64) -> Value {
    let r = json!({"a": hex::encode(key.verifying_key().to_bytes()), "addr": addr, "at": at, "k": "ask"});
    json!({"t": "af", "recs": [signed(key, r)]})
}

fn signed(key: &SigningKey, mut r: Value) -> Value {
    use ed25519_dalek::Signer;
    r["sig"] = json!(hex::encode(key.sign(crate::rooms::canon(&r).as_bytes()).to_bytes()));
    r
}

/// op/me-Rahmen aus dem Inhalt von about.json
fn about_to_frame(v: &Value) -> Value {
    let mut f = json!({"t": "op", "op": "me"});
    let tag = v["tag"].as_str().unwrap_or("");
    if (2..=24).contains(&tag.len()) && tag.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
        f["tag"] = json!(tag);
    }
    let name: String = v["name"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect();
    if !name.is_empty() {
        f["name"] = json!(name);
    }
    let ver: String = v["version"].as_str().unwrap_or("").chars().take(40).collect();
    if !ver.is_empty() {
        f["version"] = json!(ver);
    }
    f["hosts"] = json!([]);
    let o = &v["owner"];
    if o["a"].is_string() && o["x"].is_u64() && o["s"].is_string() {
        f["owner"] = json!({"a": o["a"], "x": o["x"], "s": o["s"]});
    }
    // Beweis des Betreibers (arcade-v1 handlegate.rs): sein @name-Schluessel hat diese Knoten-ID unterschrieben
    let p = &v["proof"];
    if p["net"].is_string() && p["addr"].is_string() && p["sig"].is_string() {
        f["proof"] = json!({"net": p["net"], "addr": p["addr"], "sig": p["sig"]});
    }
    f
}

/// Kopf einer Nachricht fuer das Log, auf 300 Zeichen gekuerzt (Signaturen/Keys bleiben drin: oeffentlich)
fn body_preview(h: &Option<Value>) -> Option<String> {
    h.as_ref().map(|v| v.to_string().chars().take(300).collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // ---- Sicherheits-Fix 2026-12-20 (A-M01, A-M03) ----

    /// v1 welcome.rs golden_signatures: derselbe Schluessel, derselbe Satz, dieselbe Unterschrift
    #[test]
    fn a_faucet_ask_is_signed_as_v1_signs() {
        let k = SigningKey::from_bytes(&[7u8; 32]);
        let id = hex::encode(k.verifying_key().to_bytes());
        let r = signed(&k, json!({"a": id, "addr": "nYW2BPLENpu2nGa7WCExvzxD3hQYueULFa", "at": 1_793_281_039u64, "k": "ask", "tag": "bob"}));
        assert_eq!(r["sig"], "10c7cc1ce1dca45645c9b393880e5e4d9be5226f17d5352f1a760832039381d4604fe2e2cb14f452f8e005429cf91f981638f0e24b2db96bdbf3c366023f3605");
        let f = faucet_ask(&k, "abzbD4k9FBPnZm1rv3zZ9CgapRA99eZEnJ", 5);
        let keys: Vec<&str> = f["recs"][0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!((f["t"].as_str(), keys), (Some("af"), vec!["a", "addr", "at", "k", "sig"]));
    }

    #[test]
    fn a_queue_nobody_reads_turns_full_and_stays_full() {
        let (tx, mut rx) = OutTx::new();
        for _ in 0..MAX_QUEUED {
            assert!(tx.send((json!({"t": "pong"}), Vec::new())).is_ok());
        }
        assert!(!tx.is_full());
        assert!(tx.send((json!({"t": "pong"}), Vec::new())).is_err());
        assert!(tx.is_full());
        // auch wenn danach etwas abfliesst: der Link wird getrennt, nichts kommt mehr dazu
        let _ = rx.try_recv();
        tx.queued.fetch_sub(1, Ordering::Relaxed);
        assert!(tx.send((json!({"t": "pong"}), Vec::new())).is_err());
    }

    #[test]
    fn frame_kinds_are_cut_and_capped() {
        let mut f = BTreeMap::new();
        let long = "x".repeat(60_000);
        assert_eq!(frame_kind(&f, &long).len(), MAX_KIND_LEN);
        for i in 0..MAX_KINDS {
            f.insert(format!("k{i}"), 1);
        }
        assert_eq!(frame_kind(&f, "neu"), "other");
        assert_eq!(frame_kind(&f, "k3"), "k3");
    }

    #[test]
    fn ipv6_counts_per_64_and_mapped_v4_as_v4() {
        let a: IpAddr = "2001:db8:1:2:aaaa::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:bbbb::9".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert_eq!(ip_group(a), ip_group(b));
        assert_ne!(ip_group(a), ip_group(c));
        let m: IpAddr = "::ffff:192.0.2.7".parse().unwrap();
        assert_eq!(ip_group(m), "192.0.2.7");
    }

    #[test]
    fn address_filter() {
        assert!(acceptable("207.244.232.43", 8421));
        assert!(acceptable("2605:59ca:13cf:2e10:e2e4:ad5b:f18f:fe08", 8421));
        assert!(acceptable("wss://app.dogecoinarcade.com/mesh", 443));
        assert!(!acceptable("192.168.1.5", 8421));
        assert!(!acceptable("10.0.2.15", 8421));
        assert!(!acceptable("127.0.0.1", 8421));
        assert!(!acceptable("100.64.1.1", 8421));
        assert!(!acceptable("fe80::1", 8421));
        assert!(!acceptable("fd00::1", 8421));
        assert!(!acceptable("arcade.example.com", 8421));
        assert!(!acceptable("207.244.232.43", 0));
        // A-M04: IPv4 in IPv6 und andere Umwege gelten wie die eingebettete Adresse
        assert!(!acceptable("::ffff:127.0.0.1", 8421));
        assert!(!acceptable("::ffff:192.168.178.1", 8421));
        assert!(!acceptable("::127.0.0.1", 8421));
        assert!(!acceptable("64:ff9b::c0a8:b201", 8421));
        assert!(!acceptable("2002:c0a8:b201::1", 8421));
        assert!(!acceptable("2001:db8::1", 8421));
        assert!(!acceptable("ff02::1", 8421));
        assert!(!acceptable("224.0.0.1", 8421));
        assert!(!acceptable("0.1.2.3", 8421));
        assert!(!acceptable("198.18.0.1", 8421));
        assert!(acceptable("::ffff:207.244.232.43", 8421));
        assert!(acceptable("2002:cff4:e82b::1", 8421));
    }

    #[test]
    fn relays_only_at_public_addresses() {
        let v = json!([["203.0.113.9", 3478], ["80.190.74.49", 3478], ["192.168.1.2", 3478], ["kein-name.example", 3478], ["2605:a140:2234:8274::1", 3478]]);
        assert_eq!(relay_addrs(&v), vec![("80.190.74.49".to_string(), 3478)], "privat, Doku und Namen nie; die fuenfte wird nicht mehr gelesen");
        assert_eq!(relay_addrs(&json!([["80.190.74.49", 0], ["80.190.74.49", 70000], "x"])), vec![]);
        assert_eq!(relay_addrs(&json!(null)), vec![]);
    }

    #[test]
    fn dial_strings() {
        assert_eq!(dial_string("1.2.3.4", 8421), "1.2.3.4:8421");
        assert_eq!(dial_string("2605::1", 8421), "[2605::1]:8421");
        assert_eq!(dial_string("wss://x.y/mesh", 443), "wss://x.y/mesh");
    }

    #[test]
    fn about_frame_like_the_arcades() {
        let f = about_to_frame(&json!({"tag": "liteworlds", "name": "LiteWorlds Arcade", "version": "monOS x",
            "owner": {"a": "nZVm", "x": 1800000000u64, "s": "sig"},
            "proof": {"net": "peptest", "addr": "nZVm", "sig": "sig2", "mehr": 1}}));
        assert_eq!(f["t"], "op");
        assert_eq!(f["op"], "me");
        assert_eq!(f["tag"], "liteworlds");
        assert_eq!(f["name"], "LiteWorlds Arcade");
        assert_eq!(f["owner"]["x"], 1800000000u64);
        assert_eq!(f["proof"], json!({"net": "peptest", "addr": "nZVm", "sig": "sig2"}));
        // falsche Form wird weggelassen, nicht weitergegeben
        let g = about_to_frame(&json!({"tag": "Bad-Tag", "owner": {"a": 1}, "proof": {"net": "peptest"}}));
        assert!(g.get("tag").is_none() && g.get("owner").is_none() && g.get("proof").is_none() && g.get("name").is_none());
    }

    #[test]
    fn mapped_ipv4_is_plain_ipv4() {
        assert_eq!(canonical_ip("::ffff:207.244.232.43".parse().unwrap()).to_string(), "207.244.232.43");
        assert_eq!(canonical_ip("2605::1".parse().unwrap()).to_string(), "2605::1");
        assert_eq!(canonical_ip("1.2.3.4".parse().unwrap()).to_string(), "1.2.3.4");
    }

    #[test]
    fn public_ip_from_the_ddns_file() {
        let ok = r#"{"t":1796130172,"state":"ok","ip":"84.174.251.125","source":"fritzbox"}"#;
        assert_eq!(read_public_ip(ok), Some("84.174.251.125".parse().unwrap()));
        assert_eq!(read_public_ip(r#"{"ip":"192.168.178.24"}"#), None, "private Adresse nie");
        assert_eq!(read_public_ip(r#"{"ip":"100.64.1.2"}"#), None, "Provider-NAT nie");
        assert_eq!(read_public_ip(r#"{"ip":""}"#), None);
        assert_eq!(read_public_ip(r#"{"state":"error"}"#), None);
        assert_eq!(read_public_ip("kaputt"), None);
    }

    #[test]
    fn ip_change_tells_links_and_redials_every_reached_arcade() {
        let (node, dir) = test_node("ipchange", MAX_INBOUND);
        node.st.lock().unwrap().listening = Some("[::]:8421".into());
        let id = |c: char| c.to_string().repeat(64);
        // zwei erreichte Arcades (eine mit Tunnel UND direkter Adresse), eine nie erreichte, eine verbundene
        for (h, p, who, ok, fail) in [
            ("203.0.113.10", 8421u16, id('a'), 1.0, 7u32),
            ("wss://b.example/mesh", 443, id('b'), 1.0, 0),
            ("203.0.113.11", 8421, id('b'), 1.0, 0),
            ("203.0.113.12", 8421, id('c'), 0.0, 0),
            ("203.0.113.13", 8421, id('d'), 1.0, 0),
        ] {
            node.add_address(h, p, Some(&who), false);
            let mut st = node.st.lock().unwrap();
            let e = st.addrs.get_mut(&(h.to_string(), p)).unwrap();
            e.ok = ok;
            e.fail = fail;
            e.next = Instant::now() + Duration::from_secs(600); // Rueckzug wie nach Fehlversuchen
        }
        let (tx, mut rx) = OutTx::new();
        node.st.lock().unwrap().links.insert(id('d'), LinkInfo { addr: ("203.0.113.13".into(), 8421), inbound: true,
            since: Instant::now(), rtt: None, nets: 0, said: Value::Null, relay: Vec::new(), heard: false, served: false, bare: Instant::now(), leaving: None, tx, frames: BTreeMap::new(), frames_logged: BTreeMap::new() });

        assert!(!node.note_public_ip("87.147.63.179".parse().unwrap()), "erstes Lesen ist kein Wechsel");
        assert!(!node.note_public_ip("87.147.63.179".parse().unwrap()));
        assert!(rx.try_recv().is_err());
        assert!(!node.redialing());

        assert!(node.note_public_ip("84.174.251.125".parse().unwrap()), "neue IP ist ein Wechsel");
        let (frame, _) = rx.try_recv().expect("Verbindung bekommt die neue Adresse");
        assert_eq!(frame, json!({"t": "addrs", "a": [{"h": "84.174.251.125", "p": 8421, "id": node.id}]}));
        assert!(node.redialing());
        // Wartezeiten auf null, je erreichter, nicht verbundener Arcade genau eine Adresse, direkt vor Tunnel
        let picked = node.pick_reached(6);
        assert_eq!(picked, vec![("203.0.113.10".to_string(), 8421), ("203.0.113.11".to_string(), 8421)], "{picked:?}");
        assert!(node.pick_reached(6).is_empty(), "nicht doppelt waehlen, solange gewaehlt wird");
        let st = node.status();
        assert_eq!(st["public_ip"], "84.174.251.125");
        assert!(st["redial_s_left"].as_u64().unwrap() > 1700);

        // Phase vorbei: wieder normal
        node.st.lock().unwrap().redial_until = Some(Instant::now() - Duration::from_secs(1));
        assert!(!node.redialing());
        assert!(node.status()["redial_s_left"].is_null());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn without_listening_the_change_is_not_announced() {
        let (node, dir) = test_node("ipchange-nolisten", MAX_INBOUND);
        let (tx, mut rx) = OutTx::new();
        node.st.lock().unwrap().links.insert("e".repeat(64), LinkInfo { addr: ("203.0.113.14".into(), 8421), inbound: false,
            since: Instant::now(), rtt: None, nets: 0, said: Value::Null, relay: Vec::new(), heard: false, served: false, bare: Instant::now(), leaving: None, tx, frames: BTreeMap::new(), frames_logged: BTreeMap::new() });
        node.note_public_ip("87.147.63.179".parse().unwrap());
        assert!(node.note_public_ip("84.174.251.125".parse().unwrap()));
        assert!(rx.try_recv().is_err(), "ohne Lauschen keine Adresse ansagen");
        assert!(node.redialing(), "neu waehlen trotzdem");
        let _ = std::fs::remove_dir_all(dir);
    }

    pub fn test_node(tag: &str, max_inbound: usize) -> (Arc<Node>, PathBuf) {
        let dir = std::env::temp_dir().join(format!("meshd-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("seeds"), "").unwrap(); // keine Live-Arcades im Test
        let cfg = Config {
            net: "arcade-main".into(),
            key_file: dir.join("key"),
            peers_file: dir.join("peers.json"),
            seeds_file: dir.join("seeds"),
            status_file: dir.join("status.json"),
            outbound: OUTBOUND_TARGET,
            listen: Some(LISTEN_PORT),
            max_inbound,
            about_file: None,
            ext: None,
            ip_file: None,
        };
        (Node::new(cfg).unwrap(), dir)
    }

    async fn dial_in(addr: SocketAddr, listen: Option<u16>) -> Result<link::Link, link::LinkError> {
        let key = SigningKey::generate(&mut OsRng);
        let io = link::connect(&addr.to_string()).await?;
        handshake(io, &key, "arcade-main", true, listen).await
    }

    #[test]
    fn inbound_link_is_accepted_and_kept_apart_from_outbound() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("inbound", MAX_INBOUND);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let mut lk = dial_in(addr, Some(8421)).await.unwrap();
            // wir sind der Knoten, den die Gegenseite gewaehlt hat
            assert_eq!(hex::encode(lk.peer_key), node.id);
            assert_eq!(lk.peer_listen, Some(LISTEN_PORT), "lauschender Knoten nennt seinen Port");
            let mut seen = false;
            for _ in 0..50 {
                if node.status()["inbound"] == 1 {
                    seen = true;
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
            assert!(seen, "Verbindung nicht angenommen: {}", node.status());
            assert_eq!(node.outbound_count(), 0, "eingehend zaehlt nicht als ausgehend");
            assert_eq!(node.status()["links"][0]["inbound"], true);
            // die Verbindung lebt: ping wird beantwortet
            lk.tx.send(&json!({"t": "ping", "n": "beef"}), b"").await.unwrap();
            let mut pong = false;
            for _ in 0..5 {
                if let Ok(Ok(Body::Json(h, _))) = timeout(Duration::from_secs(2), lk.rx.recv()).await {
                    if h["t"] == "pong" && h["n"] == "beef" {
                        pong = true;
                        break;
                    }
                }
            }
            assert!(pong, "kein pong ueber die eingehende Verbindung");
            // 127.0.0.1 ist keine oeffentliche Adresse: kommt nicht ins Adressbuch
            assert!(!node.st.lock().unwrap().addrs.keys().any(|(h, _)| h == "127.0.0.1"));
            drop(lk);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn asks_for_dialback_and_records_the_answer() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("dialback", MAX_INBOUND);
            node.st.lock().unwrap().listening = Some("[::]:8421".into()); // tut so, als lausche er
            // eine Arcade: nimmt an, beantwortet die Rueckruf-Frage (und eine fremde Nonce, die nicht zaehlen darf)
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = lst.local_addr().unwrap().port();
            let arcade = tokio::spawn(async move {
                let (s, _) = lst.accept().await.unwrap();
                let (r, w) = s.into_split();
                let key = SigningKey::generate(&mut OsRng);
                let mut lk = handshake((Rd::Tcp(r), Wr::Tcp(w)), &key, "arcade-main", false, Some(8421)).await.unwrap();
                assert_eq!(lk.peer_listen, Some(LISTEN_PORT), "meshd nennt seinen Port beim Waehlen");
                loop {
                    let Body::Json(h, _) = lk.rx.recv().await.unwrap() else { continue };
                    if h["t"] == "dialback" {
                        assert_eq!(h["port"], 8421);
                        lk.tx.send(&json!({"t": "dialback-said", "n": "fremd", "ok": true, "host": "198.51.100.1"}), b"").await.unwrap();
                        lk.tx.send(&json!({"t": "dialback-said", "n": h["n"], "ok": true, "host": "203.0.113.7"}), b"").await.unwrap();
                        return lk; // offen halten
                    }
                }
            });
            node.add_address("127.0.0.1", port, None, false);
            tokio::spawn(node.clone().dial(("127.0.0.1".to_string(), port)));
            let _lk = timeout(Duration::from_secs(5), arcade).await.expect("keine Rueckruf-Frage").unwrap();
            let mut st = Value::Null;
            for _ in 0..50 {
                st = node.status();
                if st["reachable"] == true {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(st["reachable"], true, "{st}");
            assert_eq!(st["dialback"].as_array().unwrap().len(), 1);
            assert_eq!(st["dialback"][0]["seen_as"], "203.0.113.7", "nur die Antwort auf die eigene Nonce zaehlt");
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn inbound_limit_and_one_link_per_node() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("limit", 1);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let _first = dial_in(addr, None).await.unwrap();
            for _ in 0..50 {
                if node.status()["inbound"] == 1 {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
            // der zweite bleibt nicht: Platz ist belegt (andere IP: es liegt an der Grenze)
            assert!(turned_away("127.0.0.2", addr).await, "Grenze fuer eingehende Verbindungen nicht eingehalten");
            assert_eq!(node.status()["inbound"], 1);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    /// Wer umsonst anrief, kommt nicht gleich wieder zum Handschlag, ausser um den erbetenen Rueckruf zu geben; endet
    /// eine Verbindung, darf er sofort
    #[test]
    fn a_useless_call_is_not_repeated_at_once() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("again", 1);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let first = dial_from("127.0.0.2", addr).await.unwrap();
            let until = |n: u64, node: Arc<Node>| async move {
                for _ in 0..100 {
                    if node.status()["inbound"] == n {
                        return true;
                    }
                    sleep(Duration::from_millis(20)).await;
                }
                false
            };
            assert!(until(1, node.clone()).await);
            assert!(dial_from("127.0.0.3", addr).await.is_ok(), "das erste Mal darf er sagen, wer er ist");
            sleep(Duration::from_millis(100)).await;
            assert!(node.st.lock().unwrap().again.contains_key("127.0.0.3"));
            assert!(dial_from("127.0.0.3", addr).await.is_err(), "danach kein Handschlag mehr");
            node.st.lock().unwrap().probe_from.insert("127.0.0.3".into(), Instant::now() + Duration::from_secs(9));
            assert!(dial_from("127.0.0.3", addr).await.is_ok(), "der erbetene Rueckruf geht");
            drop(first);
            assert!(until(0, node.clone()).await);
            let _again = dial_from("127.0.0.3", addr).await.unwrap();
            assert!(until(1, node.clone()).await, "nach einem Ende darf jeder wieder");
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    async fn dial_from(ip: &str, addr: SocketAddr) -> Result<link::Link, link::LinkError> {
        let sock = tokio::net::TcpSocket::new_v4().unwrap();
        sock.bind(SocketAddr::new(ip.parse().unwrap(), 0)).unwrap();
        let (r, w) = sock.connect(addr).await.unwrap().into_split();
        handshake((Rd::Tcp(r), Wr::Tcp(w)), &SigningKey::generate(&mut OsRng), "arcade-main", true, None).await
    }

    /// Kein Handshake, oder er durfte nur sagen, wer er ist, und dann ist Schluss
    async fn turned_away(ip: &str, addr: SocketAddr) -> bool {
        match dial_from(ip, addr).await {
            Err(_) => true,
            Ok(mut lk) => timeout(Duration::from_secs(2), async { while lk.rx.recv().await.is_ok() {} }).await.is_ok(),
        }
    }

    #[test]
    fn an_inbound_link_without_nodes_goes_and_another_arcade_of_that_ip_may_come() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("bare", MAX_INBOUND);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let key = SigningKey::generate(&mut OsRng);
            let again = || async {
                let io = link::connect(&addr.to_string()).await.unwrap();
                handshake(io, &key, "arcade-main", true, None).await
            };
            let mut borrower = again().await.unwrap();
            assert!(inbound_is(&node, 1).await);
            for l in node.st.lock().unwrap().links.values_mut() {
                l.bare = Instant::now() - OFFER_WAIT;
            }
            borrower.tx.send(&json!({"t": "pong", "n": "x"}), b"").await.unwrap();
            assert!(inbound_is(&node, 0).await, "nichts angeboten: raus");
            // dieselbe Kennung kommt nicht wieder herein, eine andere von derselben IP schon, und mit Angebot bleibt sie
            let _ = again().await;
            sleep(Duration::from_millis(100)).await;
            assert_eq!(node.status()["inbound"], 0);
            let mut sharer = dial_in(addr, None).await.unwrap();
            assert!(inbound_is(&node, 1).await);
            sharer.tx.send(&json!({"t": "cr", "op": "offer", "nets": {"dgb": {"h": 1}}}), b"").await.unwrap();
            for _ in 0..50 {
                if node.status()["links"][0]["offers"] == true {
                    break;
                }
                sleep(Duration::from_millis(20)).await;
            }
            for l in node.st.lock().unwrap().links.values_mut() {
                l.bare = Instant::now() - OFFER_WAIT;
            }
            sharer.tx.send(&json!({"t": "pong", "n": "x"}), b"").await.unwrap();
            sleep(Duration::from_millis(100)).await;
            assert_eq!(node.status()["inbound"], 1, "wer teilt, bleibt");
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    /// Zwei ganze Knoten ueber eine echte Verbindung: Raum, schneller Weg (fast.rs), Daten
    #[test]
    fn two_arcades_bring_up_the_fast_lane() {
        use crate::ext::Links as _;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let ((a, da), (b, db)) = (test_node("fast-a", MAX_INBOUND), test_node("fast-b", MAX_INBOUND));
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = lst.local_addr().unwrap().port();
            tokio::spawn(a.clone().accept_loop(lst));
            b.add_address("127.0.0.1", port, None, false);
            tokio::spawn(b.clone().dial(("127.0.0.1".to_string(), port)));
            assert!(inbound_is(&a, 1).await);
            for n in [&a, &b] {
                tokio::spawn(n.clone().rooms_loop());
            }
            let ask = |n: &Arc<Node>, act: &str, m: &str, more: Value, blob: &[u8]| {
                let mut h = json!({"do": act, "room": "g/x", "member": m});
                more.as_object().into_iter().flatten().for_each(|(k, v)| h[k] = v.clone());
                n.room(&h, blob.to_vec())
            };
            let (m, n) = ("guest-0000000a", "guest-0000000b");
            assert_eq!(ask(&a, "live", "", json!({}), b"")["live"], false);
            for (node, who) in [(&a, m), (&b, n)] {
                assert_eq!(ask(node, "join", who, json!({"fast": true}), b"")["ok"], true);
            }
            let t = Instant::now();
            loop {
                let (x, y) = (ask(&a, "lanes", m, json!({}), b""), ask(&b, "lanes", n, json!({}), b""));
                if x["lanes"][n] == "direct" && y["lanes"][m] == "direct" {
                    break;
                }
                assert!(t.elapsed() < Duration::from_secs(5), "kein Weg: {x} {y}");
                sleep(Duration::from_millis(20)).await;
            }
            println!("Weg steht nach {} ms", t.elapsed().as_millis());
            let before = b.status()["rooms"]["stats"]["fx_taken"].as_u64().unwrap();
            for i in 0..100 {
                let r = ask(&a, "fast", m, json!({"to": [n], "rel": true, "bin": true}), &[i; 2000]);
                assert_eq!(r["sent"], 1, "{r}");
            }
            sleep(Duration::from_millis(300)).await;
            assert!(b.status()["rooms"]["stats"]["fx_taken"].as_u64().unwrap() >= before + 100);
            // mehr als die Grenze hergibt: Zuverlaessiges wartet beim Absender, nichts geht verloren
            let refused = (0..200).filter(|_| ask(&a, "fast", m, json!({"to": [n], "rel": true}), &[1; 16_000])["error"] == "too fast").count();
            assert!(refused > 100, "{refused}");
            assert_eq!(ask(&a, "leave", m, json!({}), b"")["ok"], true);
            for d in [da, db] {
                std::fs::remove_dir_all(d).unwrap();
            }
        });
    }

    async fn inbound_is(node: &Arc<Node>, n: u64) -> bool {
        for _ in 0..50 {
            if node.status()["inbound"] == n {
                return true;
            }
            sleep(Duration::from_millis(20)).await;
        }
        false
    }

    #[test]
    fn one_arcade_per_ip_and_the_dialback_still_gets_through() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("perip", MAX_INBOUND);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let _a = dial_from("127.0.0.1", addr).await.unwrap();
            assert!(inbound_is(&node, 1).await);
            assert!(turned_away("127.0.0.1", addr).await, "zweite Arcade von derselben IP");
            let _b = dial_from("127.0.0.2", addr).await.unwrap();
            assert!(inbound_is(&node, 2).await, "andere IP darf");
            // wir haben 127.0.0.1 um einen Rueckruf gebeten: ein Handshake geht durch, eine Verbindung wird es nicht
            node.st.lock().unwrap().probe_from.insert("127.0.0.1".into(), Instant::now() + PROBE_WAIT);
            assert_eq!(hex::encode(dial_from("127.0.0.1", addr).await.expect("Rueckruf").peer_key), node.id);
            sleep(Duration::from_millis(100)).await;
            assert_eq!(node.status()["inbound"], 2);
            assert!(turned_away("127.0.0.1", addr).await, "nur einmal");
            // und abgelaufen gar nicht
            node.st.lock().unwrap().probe_from.insert("127.0.0.1".into(), Instant::now());
            assert!(turned_away("127.0.0.1", addr).await);
            assert_eq!(node.status()["inbound"], 2);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn our_own_choice_takes_the_ip_from_an_inbound_link_without_nodes() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let (node, dir) = test_node("evict", MAX_INBOUND);
            let lst = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = lst.local_addr().unwrap();
            tokio::spawn(node.clone().accept_loop(lst));
            let mut borrower = dial_from("127.0.0.1", addr).await.unwrap();
            assert!(inbound_is(&node, 1).await);
            // die Arcade auf derselben IP, die wir waehlen
            let theirs = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = theirs.local_addr().unwrap().port();
            let arcade = tokio::spawn(async move {
                let (r, w) = theirs.accept().await.unwrap().0.into_split();
                handshake((Rd::Tcp(r), Wr::Tcp(w)), &SigningKey::generate(&mut OsRng), "arcade-main", false, None).await.unwrap()
            });
            node.add_address("127.0.0.1", port, None, false);
            let picked = node.pick(6);
            assert_eq!(picked, vec![("127.0.0.1".to_string(), port)]);
            tokio::spawn(node.clone().dial(picked[0].clone()));
            let _theirs = timeout(Duration::from_secs(5), arcade).await.unwrap().unwrap();
            // sein naechster Rahmen ist sein letzter
            borrower.tx.send(&json!({"t": "pong", "n": "x"}), b"").await.unwrap();
            assert!(inbound_is(&node, 0).await, "{}", node.status());
            assert_eq!(node.status()["outbound"], 1);
            std::fs::remove_dir_all(dir).unwrap();
        });
    }

    #[test]
    fn constant_reconnecting_locks_an_arcade_out() {
        let t0 = Instant::now();
        let at = |min: u64| t0 + Duration::from_secs(min * 60);
        let min = |d: Option<Duration>| d.map(|d| d.as_secs() / 60);
        let mut f = Flaps::default();
        for _ in 0..4 {
            assert_eq!(f.connect("a", at(0)), None, "die erste und drei neue");
        }
        assert_eq!(min(f.connect("a", at(1))), Some(10));
        assert_eq!(min(f.connect("a", at(6))), Some(5), "Versuche verlaengern die Sperre nicht");
        assert_eq!(f.connect("b", at(6)), None, "andere nicht betroffen");
        assert_eq!(f.locked(at(6)), 1);
        // danach wieder frei; macht er weiter: 20, 40, dann hoechstens 60 Minuten
        let mut t = 11;
        for lock in [20, 40, 60, 60] {
            for _ in 0..4 {
                assert_eq!(f.connect("a", at(t)), None);
            }
            assert_eq!(min(f.connect("a", at(t))), Some(lock));
            t += lock;
        }
        // nach zwei ruhigen Stunden von vorn
        t += 121;
        for _ in 0..4 {
            assert_eq!(f.connect("a", at(t)), None);
        }
        assert_eq!(min(f.connect("a", at(t))), Some(10));
        let mut g = Flaps::default();
        assert!((0..50).all(|i| g.connect("c", at(i * 5)).is_none()), "alle 5 Minuten ist in Ordnung");
        for i in 0..FLAPS_KEPT + 50 {
            g.connect(&format!("x{i}"), at(250));
        }
        assert!(g.0.len() <= FLAPS_KEPT);
    }

    #[test]
    fn arcades_with_nodes_come_first_and_those_without_are_dropped() {
        let (node, dir) = test_node("nodes", MAX_INBOUND);
        let id = |c: char| c.to_string().repeat(64);
        for (h, who, nodes) in [
            ("203.0.113.1", 'a', Some(0)),
            ("203.0.113.2", 'b', None),
            ("wss://c.example/mesh", 'c', Some(7)),
            ("203.0.113.4", 'd', Some(1)),
            ("203.0.113.5", 'e', Some(1)),
        ] {
            node.add_address(h, 8421, Some(&id(who)), false);
            node.st.lock().unwrap().addrs.get_mut(&(h.to_string(), 8421)).unwrap().nets = nodes;
        }
        // eine zweite Arcade auf derselben IP wie d, und eine auf einer IP, zu der schon eine Verbindung steht
        node.add_address("203.0.113.4", 8431, Some(&id('f')), false);
        node.add_address("203.0.113.9", 8431, Some(&id('9')), false);
        let link = |ip: &str, inbound: bool, ago: u64| LinkInfo { addr: (ip.to_string(), 8421), inbound,
            since: Instant::now(), rtt: None, nets: 0, said: Value::Null, relay: Vec::new(), heard: false, served: false, bare: Instant::now() - Duration::from_secs(ago), leaving: None, tx: OutTx::new().0,
            frames: BTreeMap::new(), frames_logged: BTreeMap::new() };
        node.st.lock().unwrap().links.insert(id('8'), link("203.0.113.9", true, 0));
        node.note_offer(&id('8'), 1);
        // eine eingehende ohne Chain-Knoten haelt unserer Wahl die IP nicht besetzt, anderen eingehenden schon
        node.st.lock().unwrap().links.insert(id('7'), link("203.0.113.5", true, 0));
        assert!(node.st.lock().unwrap().ip_taken("203.0.113.5"));

        let hosts = |v: Vec<(String, u16)>| v.into_iter().map(|a| a.0).collect::<Vec<_>>();
        let mut first = hosts(node.pick(3));
        first.sort();
        assert_eq!(first, ["203.0.113.4", "203.0.113.5", "wss://c.example/mesh"], "zuerst die mit Chain-Knoten");
        assert_eq!(hosts(node.pick(9)), ["203.0.113.2", "203.0.113.1"], "dann unbekannte, zuletzt ohne; je IP eine");
        assert!(node.pick(9).is_empty());

        // verbunden: b bietet nichts an, d schon
        {
            let mut st = node.st.lock().unwrap();
            st.dialing.clear();
            st.links.insert(id('b'), link("203.0.113.2", false, 31));
            st.links.insert(id('d'), link("203.0.113.4", false, 31));
            st.links.insert(id('e'), link("203.0.113.5", false, 5));
        }
        let now = Instant::now();
        node.note_offer(&id('d'), 1);
        assert!(node.offers_nothing(&id('b'), now) && !node.offers_nothing(&id('d'), now));
        assert!(!node.offers_nothing(&id('e'), now), "hat noch Zeit");
        {
            let st = node.st.lock().unwrap();
            let b = &st.addrs[&("203.0.113.2".to_string(), 8421)];
            assert!(b.nets == Some(0) && b.next > now + Duration::from_secs(3000), "erst in einer Stunde wieder");
        }
        // hoert d auf zu teilen, fliegt sie auch, aber nicht wegen einer kurzen Luecke
        node.note_offer(&id('d'), 0);
        assert!(!node.offers_nothing(&id('d'), now));
        assert!(node.offers_nothing(&id('d'), Instant::now() + OFFER_WAIT));
        // eingehende genauso; ihre IP bleibt frei: die andere Arcade dort (9) ist gleich dran, ohne bekannte der Port 8421
        node.note_offer(&id('8'), 0);
        let later = Instant::now() + OFFER_WAIT;
        node.st.lock().unwrap().addrs.get_mut(&("203.0.113.9".to_string(), 8431)).unwrap().next = later + NO_OFFER_RETRY;
        assert!(node.offers_nothing(&id('8'), later));
        node.st.lock().unwrap().links.insert(id('6'), link("8.8.4.4", true, 31));
        assert!(node.offers_nothing(&id('6'), Instant::now()));
        let st = node.st.lock().unwrap();
        assert_eq!(st.addrs[&("203.0.113.9".to_string(), 8431)].next, later);
        assert!(!st.addrs.contains_key(&("203.0.113.9".to_string(), 8421)));
        assert!(st.addrs.contains_key(&("8.8.4.4".to_string(), 8421)));
        assert!(st.no_nodes.contains_key(&id('8')) && st.no_nodes.contains_key(&id('6')));
        drop(st);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Eine Verbindung, die schon 3 Minuten steht und `nets` anbietet
    fn linked(node: &Node, who: &str, host: &str, inbound: bool, nets: &[&str]) {
        let at = Instant::now() - Duration::from_secs(180);
        node.st.lock().unwrap().links.insert(who.repeat(64), LinkInfo { addr: (host.to_string(), 8421), inbound, since: at, rtt: None,
            nets: 0, said: Value::Null, relay: Vec::new(), heard: false, served: false, bare: at, leaving: None, tx: OutTx::new().0, frames: BTreeMap::new(), frames_logged: BTreeMap::new() });
        node.note_offer(&who.repeat(64), nets_of(&nets.iter().map(|n| (n.to_string(), json!({"h": 1}))).collect::<serde_json::Map<_, _>>().into()));
    }

    #[test]
    fn mainnet_always_counts_more_than_testnet() {
        let v = |doge, main, dgb, arctest| value(&[doge, main, dgb, arctest]);
        // jeder weitere Teiler zaehlt
        assert!(v(4, 3, 3, 3) > v(3, 3, 3, 3) && v(9, 9, 9, 9) > v(9, 9, 9, 8));
        // ueber dem Minimum: ein Mainnet-Teiler mehr wiegt mehr als aller Testnet-Ueberschuss, doge mehr als main + dgb
        assert!(v(3, 3, 4, 3) > v(3, 3, 3, 9));
        assert!(v(3, 9, 9, 3) > v(3, 8, 9, 9));
        assert!(v(4, 3, 3, 3) > v(3, 4, 4, 3));
        // das Minimum: Mainnet vor dem Testnet, das Testnet vor weiteren Mainnet-Teilern (der eigene Knoten braucht es)
        assert!(v(3, 3, 3, 0) > v(3, 3, 2, 9) && v(3, 3, 3, 0) > v(9, 9, 2, 3));
        assert!(v(3, 3, 3, 3) > v(9, 9, 9, 2));
        assert!(v(3, 2, 3, 3) > v(2, 3, 3, 3), "doge zuerst");
    }

    #[test]
    fn better_arcades_replace_worse_ones() {
        let (node, dir) = test_node("three", MAX_INBOUND);
        let hosts = |v: Vec<(String, u16)>| v.into_iter().map(|a| a.0).collect::<Vec<_>>();
        let id = |w: &str| w.repeat(64);
        let now = Instant::now();
        // 9 voll, jedes Netz hat sein Minimum; 7 bis 9 bieten nur Testnet
        for (who, i, inbound) in [("1", 1, true), ("2", 2, true), ("3", 3, true), ("4", 4, false)] {
            linked(&node, who, &format!("203.0.113.{i}"), inbound, &["doge", "main", "dgb"]);
        }
        for (who, i) in [("5", 5), ("6", 6)] {
            linked(&node, who, &format!("203.0.113.{i}"), false, &["main", "test", "arctest"]);
        }
        for (who, i) in [("7", 7), ("8", 8), ("9", 9)] {
            linked(&node, who, &format!("203.0.113.{i}"), false, &["test", "arctest"]);
        }
        assert_eq!(node.status()["sharers"], json!({"doge": 4, "main": 6, "dgb": 4, "arctest": 5}));
        let test_only = |g: &str| ["7", "8", "9"].iter().any(|w| g == id(w));
        {
            let mut st = node.st.lock().unwrap();
            for (who, nets) in [("a", json!({"dgb": {}})), ("b", json!({"test": {}, "arctest": {}})), ("d", json!({"wjk": {}}))] {
                st.known.insert(id(who), nets_of(&nets));
            }
            let admit = |st: &State, who: &str, ip: &str| st.admit(&id(who), ip, MAX_INBOUND, now);
            // ein weiterer Mainnet-Teiler loest eine reine Testnet-Arcade ab, auch eine selbst gewaehlte; Testnet niemanden
            assert!(test_only(&admit(&st, "a", "203.0.113.50").unwrap().unwrap()));
            assert!(admit(&st, "b", "203.0.113.50").is_err() && admit(&st, "d", "203.0.113.50").is_err());
            // von einer IP, die schon da ist, nur gegen die Verbindung dort
            assert!(admit(&st, "a", "203.0.113.1").is_err());
            assert_eq!(admit(&st, "a", "203.0.113.7"), Ok(Some(id("7"))));
            // eine unbekannte kommt zur Probe, die naechste erst, wenn sie ihr Angebot gesagt hat
            assert_eq!(admit(&st, "c", "203.0.113.50"), Ok(None));
            st.links.get_mut(&id("1")).unwrap().heard = false;
            st.links.get_mut(&id("1")).unwrap().since = now;
            assert!(admit(&st, "c", "203.0.113.50").is_err());
            st.links.get_mut(&id("1")).unwrap().heard = true;
            assert!(st.trim(now, OUTBOUND_TARGET, MAX_INBOUND).is_empty(), "nicht zu viele");
            assert_eq!(st.swap_out(now, OUTBOUND_TARGET), None, "niemand zu waehlen");
        }
        // zur Probe da: mit doge bleibt sie und eine reine Testnet-Arcade geht
        linked(&node, "c", "203.0.113.50", true, &["doge"]);
        {
            let mut st = node.st.lock().unwrap();
            assert!(st.admit(&id("e"), "203.0.113.51", MAX_INBOUND, now).is_err(), "nur eine zur Probe");
            let gone = st.trim(now, OUTBOUND_TARGET, MAX_INBOUND);
            assert!(gone.len() == 1 && test_only(&gone[0]), "{gone:?}");
            st.links.remove(&gone[0]);
        }
        // zwei je IP: die bessere bleibt
        linked(&node, "f", "203.0.113.50", true, &["doge", "main"]);
        {
            let mut st = node.st.lock().unwrap();
            assert_eq!(st.trim(now, OUTBOUND_TARGET, MAX_INBOUND), [id("c")]);
            st.links.remove(&id("c"));
        }
        node.add_address("203.0.113.20", 8421, Some(&id("a")), false);
        node.add_address("203.0.113.21", 8421, Some(&id("b")), false);
        node.add_address("203.0.113.22", 8421, None, false);
        {
            let mut st = node.st.lock().unwrap();
            for (h, nets) in [("203.0.113.20", json!({"dgb": {}})), ("203.0.113.21", json!({"test": {}, "arctest": {}}))] {
                let e = st.addrs.get_mut(&(h.to_string(), 8421)).unwrap();
                (e.nets, e.ok) = (Some(nets_of(&nets)), 1.0);
            }
        }
        assert_eq!(node.pick_new(), Some(("203.0.113.22".to_string(), 8421)), "die unbekannte zur Probe");
        assert_eq!(node.pick_new(), None, "eine zugleich");
        let mut st = node.st.lock().unwrap();
        st.dialing.clear();
        let later = Instant::now() + Duration::from_secs(1);
        let gone = st.swap_out(later, OUTBOUND_TARGET).expect("eine weicht fuer dgb");
        assert!(test_only(&gone), "{gone}");
        assert_eq!(st.swap_out(later, OUTBOUND_TARGET), None, "eine nach der anderen");
        st.links.remove(&gone);
        for e in st.addrs.values_mut() {
            e.next = now;
        }
        drop(st);
        assert_eq!(hosts(node.pick(9)), ["203.0.113.20", "203.0.113.22", "203.0.113.21"], "erst dgb, dann unbekannte, dann der Rest");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_survey_keeps_the_best_nine() {
        let n = |v: &[&str]| WANTED.iter().enumerate().filter(|(_, w)| v.contains(w)).fold(0u8, |m, (i, _)| m | 1 << i);
        let c = |ip: &str, inbound: bool, v: &[&str]| (ip.to_string(), inbound, n(v));
        // zwei je IP, eingehend gibt es dgb nur zusammen mit der richtigen Wahl
        let all = [
            c("a", true, &["test", "arctest", "main"]), c("a", true, &["dgb"]),
            c("b", true, &["arctest"]), c("b", true, &["dgb", "doge"]),
            c("d", true, &["dgb", "main"]), c("e", true, &["main", "test", "arctest"]),
            c("f", false, &["doge", "main"]), c("g", false, &["doge", "main", "test", "arctest"]),
            c("h", false, &["arctest"]), c("i", false, &["arctest", "test"]), c("j", false, &["test"]), c("k", false, &["arctest"]),
            c("l", false, &["arctest"]), c("m", false, &["arctest"]),
        ];
        let mut v = choose(&all, 6, 3);
        v.sort();
        assert_eq!(v[..3], [1, 3, 4], "die drei mit dgb");
        assert_eq!(v.len(), 9);
        assert!(tally(v.iter().map(|i| all[*i].2)).iter().all(|n| *n >= 3));
        assert!(choose(&[], 6, 3).is_empty());
        // zusammen hoechstens 9, egal aus welcher Richtung
        let many: Vec<_> = (0..6).map(|i| c(&format!("o{i}"), false, if i < 3 { &["doge", "main"] } else { &["test", "arctest"] }))
            .chain((0..6).map(|i| c(&format!("i{i}"), true, &["main", "dgb", "test"]))).collect();
        let v = choose(&many, 6, 6);
        assert_eq!(v.len(), 9);
        assert_eq!(tally(v.iter().map(|i| many[*i].2))[..3], [3, 6, 3], "arctest braucht seine 3");

        // Ablauf: beginnt nach dem Start, endet fruehestens nach SURVEY_LEAST, wenn alles gedeckt ist, sonst nach SURVEY
        let (node, dir) = test_node("survey", MAX_INBOUND);
        let mut st = node.st.lock().unwrap();
        let t = Instant::now();
        assert_eq!(st.survey(t, 6, 3).unwrap().0, "survey_start");
        drop(st);
        let every = ["doge", "main", "dgb", "test", "arctest"];
        for (i, w) in ["1", "2", "3", "4", "5"].iter().enumerate() {
            linked(&node, w, &format!("203.0.113.{}", i / 2), true, &every[..if i == 2 { 3 } else { 5 }]);
        }
        let mut st = node.st.lock().unwrap();
        assert!(st.survey(t + SURVEY_LEAST / 2, 6, 3).is_none());
        let (what, how) = st.survey(t + SURVEY_LEAST, 6, 3).expect("alles gedeckt");
        assert_eq!((what, how["stay"].as_u64()), ("survey_done", Some(3)), "{how}");
        assert_eq!(st.links.values().filter(|l| l.leaving.is_some()).count(), 2, "je IP bleibt eine");
        assert_eq!(st.missing(), 0, "{:?}", st.sharers());
        // nur einmal je Start, auch wenn spaeter etwas fehlt
        st.links.clear();
        assert!(st.survey(t + SURVEY * 20, 6, 3).is_none());
        // fehlt etwas, dauert sie bis SURVEY
        (st.survey_from, st.survey_until) = (None, None);
        assert_eq!(st.survey(t, 6, 3).unwrap().0, "survey_start");
        assert!(st.survey(t + SURVEY / 2, 6, 3).is_none());
        assert_eq!(st.survey(t + SURVEY, 6, 3).unwrap().0, "survey_done");
        drop(st);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_tunnel_needs_doge_main_and_dgb_and_other_nets_do_not_count() {
        let (node, dir) = test_node("tunnel", MAX_INBOUND);
        let drops = |who: &str| node.offers_nothing(&who.repeat(64), Instant::now() - Duration::from_secs(179));
        linked(&node, "1", "wss://a.example/mesh", false, &["doge", "main"]);
        linked(&node, "2", "wss://b.example/mesh", false, &["doge", "main", "dgb"]);
        linked(&node, "3", "wss://c.example/mesh", false, &["doge", "main", "arctest", "test", "wjk"]);
        linked(&node, "4", "203.0.113.1", false, &["test", "wjk", "flop"]);
        linked(&node, "5", "203.0.113.2", false, &["dgb"]);
        assert!(drops("1") && drops("3") && drops("4"), "gleich nach dem ersten Angebot");
        assert!(!drops("2") && !drops("5"));
        assert_eq!(node.status()["sharers"], json!({"doge": 1, "main": 1, "dgb": 2, "arctest": 0}));
        // auch gewaehlt wird ein Tunnel nur mit allen dreien
        assert!(enough("wss://b.example/mesh", 0b0111) && enough("wss://b.example/mesh", 0b1111));
        assert!([0b1011, 0b1101, 0b1110, 0b0011, 0].iter().all(|n| !enough("wss://b.example/mesh", *n)));
        assert!(enough("203.0.113.2", 0b1000) && !enough("203.0.113.2", 0));
        // faellt ein Netz weg, hat sie OFFER_WAIT Zeit
        node.note_offer(&"2".repeat(64), 1);
        assert!(!node.offers_nothing(&"2".repeat(64), Instant::now()));
        assert!(node.offers_nothing(&"2".repeat(64), Instant::now() + OFFER_WAIT));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_is_created_once_and_reloaded() {
        let dir = std::env::temp_dir().join(format!("meshd-test-{}", std::process::id()));
        let p = dir.join("key");
        let k1 = load_or_create_key(&p).unwrap();
        let k2 = load_or_create_key(&p).unwrap();
        assert_eq!(k1.to_bytes(), k2.to_bytes());
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
