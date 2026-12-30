//! Teilen: die Chain-Knoten dieser Arcade fuer andere Arcades, ueber das Mesh (Rahmenart `cr`, das Format der
//! Arcades, dogecoin-arcade arcade/mesh/coreshare.py; der Code ist eigener).
//!
//! Standard: NICHTS wird geteilt. Der Betreiber schaltet je Chain frei (Admin-Oberflaeche, signiert mit seinem
//! Konto; gespeichert in <state>/chains.json). Angeboten wird eine Chain nur, wenn sie freigeschaltet ist UND ihr
//! Knoten laeuft und synchron ist.
//!
//! Was andere fragen duerfen, beantwortet allein der Share-Port des Knotens (chaind CHAIND_RPC_SHARE, nur
//! 127.0.0.1, ohne Cookie, nur Lesen der Chain + Weitergeben bereits signierter Transaktionen), und davon nur SERVED:
//! Knotendaten, nichts aus unseren Index-DBs. Dieser Dienst kennt keine Cookies anderer Knoten und keine Schluessel.
//!
//! Grenzen: hoechstens PER_MINUTE Anfragen je Arcade und Minute (Swap-Einloesungen und -Rueckzahlungen ausgenommen), AT_ONCE_PER_PEER einer Arcade zugleich, CORE_AT_ONCE fuer alle
//! zusammen (der Knoten arbeitet fuer uns selbst weiter), MAX_CALLS Aufrufe je Anfrage, MAX_ASKED Bytes je
//! Anfrage, RATE Bytes/s hinaus fuer ALLE Arcades zusammen (Antworten + Mempool-Strom), Antwort hoechstens
//! MAX_ANSWER. Warten schon Antworten fuer mehr als eine Minute (QUEUE), gibt es gleich ein "busy". Antworten
//! unkomprimiert (ohne `z`: so liest sie jede Arcade).
//!
//! Auf dem Mesh (ueber meshd, /run/meshd/ext.sock):
//!   offer {nets: {net: {h, b, l}}}         beim Verbindungsaufbau und wenn sich das Angebot aendert
//!   q {id, net, seq, end} + Aufrufe        -> a {id, seq, end[, err]} + Antworten (Stuecke zu CHUNK)
//!   sub / tx / gone (Mempool-Strom)        noch nicht: wird ignoriert

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

use crate::{log, now, App};
/// Eine Chain, die hier laeuft und geteilt werden kann
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    /// der Name der Kette in chaind-ng (chains.list)
    pub node: String,
    /// das Modul in chaind-ng (chains.list: `name = modul`)
    pub module: String,
    /// der Name im Mesh (wie die Arcades): das Modul, bei einem Testnetz mit dessen Namen dahinter (ltc, ltctest, btc, ...)
    pub net: String,
    /// Anzeige: `name=` der chain.conf, sonst der Name der Kette in chaind
    pub name: String,
    /// der Share-Port des Knotens (rpc_share der chain.conf)
    pub rpc: String,
    /// das Netz, wie der Knoten es nennt (getblockchaininfo "chain": main, test, ...)
    pub network: String,
}

/// Teilen ist dynamisch (Nutzer 2026-12-21: "ich will das dynamisch", keine feste Liste): admin-supervise (root) legt je
/// Kette aus chains.list rpc_share und name aus ihrer chain.conf lesbar ab (diese Datei, eine Zeile
/// "kette<TAB>modul<TAB>127.0.0.1:port<TAB>name"); die chain.conf selbst darf dieser Dienst nicht lesen, sie gehoert chaind.
fn share_list_path() -> String {
    std::env::var("ADMIN_CHAIND_SHARE").unwrap_or_else(|_| "/run/monos/chaind-share".into())
}

fn plain(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Die Zeilen der Datei (kette, modul, port, name); was nicht passt, faellt weg
fn parse_share_list(text: &str) -> Vec<(String, String, String, String)> {
    let mut out: Vec<(String, String, String, String)> = Vec::new();
    for l in text.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 3 {
            continue;
        }
        let (node, module, rpc) = (f[0].trim(), f[1].trim(), f[2].trim());
        let port_ok = rpc.strip_prefix("127.0.0.1:").and_then(|p| p.parse::<u16>().ok()).is_some_and(|p| p > 0);
        if !plain(node) || !plain(module) || !port_ok || out.iter().any(|o| o.0 == node) {
            continue;
        }
        let name: String = f.get(3).map(|n| n.trim()).unwrap_or("").chars().filter(|c| c.is_ascii_alphanumeric() || " ._()-".contains(*c)).take(48).collect();
        let name = if name.trim().is_empty() { node.to_string() } else { name.trim().to_string() };
        out.push((node.into(), module.into(), rpc.into(), name));
    }
    out
}

fn share_list() -> Vec<(String, String, String, String)> {
    let mut v = parse_share_list(&std::fs::read_to_string(share_list_path()).unwrap_or_default());
    if arcnode_on(std::path::Path::new("/state/arcnode")) {
        v.push((ARCNODE.into(), "arc".into(), crate::arc::NODE_SHARE.into(), "ARCADE Testnet".into()));
    }
    v
}

/// Der eigene ARCADE-Knoten (arcnode, kein chaind; Nutzer 2026-12-22: tARC wieder selbst): er steht nicht in chains.list,
/// darum hier dazu, wenn er eingerichtet (Startskript) und nicht abgeschaltet ist, wie S62arcnode es entscheidet
const ARCNODE: &str = "arcnode";
fn arcnode_on(dir: &std::path::Path) -> bool {
    dir.join("start").exists() && !dir.join("disabled").exists()
}

/// Welches Netz der Knoten ist ("chain" aus getblockchaininfo: main, test, ...), gemerkt je (kette, port). Auch in
/// <state>/chaind-nets.json (Wallet 2026-12-21: own_port nutzen Swap-Waechter, Ordinals, Omni, MoonBrix; nach einem
/// Neustart des Dienstes kennen sie die eigenen Knoten so sofort, nicht erst nach deren erster Antwort)
fn learned() -> &'static Mutex<HashMap<(String, String), String>> {
    static L: OnceLock<Mutex<HashMap<(String, String), String>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

fn nets_path() -> &'static OnceLock<std::path::PathBuf> {
    static P: OnceLock<std::path::PathBuf> = OnceLock::new();
    &P
}

/// Die gespeicherten Netze laden (beim Start, vor allem anderen)
fn load_learned(app: &App) {
    let path = app.cfg.state.join("chaind-nets.json");
    let _ = nets_path().set(path.clone());
    let v: Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!([]));
    let mut k = learned().lock().unwrap();
    for e in v.as_array().into_iter().flatten() {
        if let (Some(n), Some(r), Some(w)) = (e[0].as_str(), e[1].as_str(), e[2].as_str()) {
            k.entry((n.to_string(), r.to_string())).or_insert_with(|| w.to_string());
        }
    }
}

/// Einmal alle Knoten gefragt (oder gespeicherte Netze geladen): wer beim Start einmal festlegt, ob eine Kette ein
/// eigener Knoten ist (chainwatch::run), wartet darauf
static PROBED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn probed() -> bool {
    PROBED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Ein Netz merken; neu oder anders: die Datei schreiben
fn learn(node: &str, rpc: &str, network: String) {
    let mut k = learned().lock().unwrap();
    if k.get(&(node.to_string(), rpc.to_string())) == Some(&network) {
        return;
    }
    k.insert((node.to_string(), rpc.to_string()), network);
    let mut list: Vec<Value> = k.iter().map(|((n, r), w)| json!([n, r, w])).collect();
    list.sort_by_key(|v| v.to_string());
    drop(k);
    if let Some(path) = nets_path().get() {
        let tmp = path.with_extension("new");
        if std::fs::write(&tmp, Value::Array(list).to_string()).is_ok() {
            let _ = std::fs::rename(&tmp, path);
        }
    }
}

/// Der Mesh-Name: das Modul, bei einem anderen Netz als main dessen Name dahinter. Pepecoin (Modul pep) heisst im Mesh seit
/// arcade-v1 anders: main und test (arcade-chain params.rs `net`); arcnode (Modul arc) nennt sein Netz schon so (arctest)
pub fn mesh_net(module: &str, network: &str) -> Option<String> {
    if network.is_empty() || network.len() > 16 || !network.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        return None;
    }
    if module == "pep" || module == "arc" {
        return Some(network.to_string());
    }
    Some(if network == "main" { module.to_string() } else { format!("{module}{network}") })
}

/// Die Chains, die hier WIRKLICH laufen (Nutzer 2026-12-01: "nur die Chains, die wir auch laufen haben, dynamisch"): jede
/// Kette aus der Datei, deren Knoten schon einmal gesagt hat, welches Netz er ist, in der Reihenfolge von chains.list
/// (die signierte Nachricht haengt daran). Zwei Ketten mit demselben Mesh-Namen: die erste.
pub fn chains() -> Vec<Chain> {
    let known = learned().lock().unwrap().clone();
    let mut out: Vec<Chain> = Vec::new();
    for (node, module, rpc, name) in share_list() {
        let Some(network) = known.get(&(node.clone(), rpc.clone())).cloned() else { continue };
        let Some(net) = mesh_net(&module, &network) else { continue };
        if out.iter().any(|c| c.net == net) {
            continue;
        }
        out.push(Chain { node, module, net, name, rpc, network });
    }
    out
}

/// Ketten aus der Datei, deren Knoten noch nicht geantwortet hat (Anzeige ohne Schalter): (kette, name)
pub fn waiting() -> Vec<(String, String)> {
    let known = learned().lock().unwrap().clone();
    share_list().into_iter().filter(|(n, _, r, _)| !known.contains_key(&(n.clone(), r.clone()))).map(|(n, _, _, name)| (n, name)).collect()
}

/// Die Mesh-Namen der Chains, die hier laufen (Leihen zeigt sie nicht: wir haben sie selbst)
pub fn own_nets() -> Vec<String> {
    chains().into_iter().map(|c| c.net).collect()
}

/// Was beantwortet wird: nur, was der Knoten selbst ist - Bloecke, Koepfe, Stand, Mempool und das Weitergeben fertig
/// signierter Transaktionen. Nichts aus unseren Index-DBs (Nutzer 2026-12-24: "Wir teilen keine Index daten mehr"): keine
/// Coins und Adressen, keine Suche nach Transaktionen, kein Omni, Ordinals/Runes, MoonBrix, MWEB, LTC-20/BRC-20, Namen.
/// Der Share-Port des Knotens beantwortet mehr (der Admin selbst liest dort), darum steht die Liste hier.
const SERVED: &[&str] = &[
    "getblockchaininfo", "getblockcount", "getbestblockhash", "getblockhash", "getblockheader", "getblock", "getdifficulty", "getnetworkinfo",
    "getconnectioncount", "getrawmempool", "getmempoolinfo", "getmempoolentry", "sendrawtransaction",
    // ARCADE: Koepfe
    "arcade_headers",
];

fn served(m: &str) -> bool {
    SERVED.contains(&m)
}

const CHUNK: usize = 48 * 1024;
/// Was das Teilen ins Mesh hochlaedt, alle Arcades zusammen: 0,1 MB/s (Nutzer 2026-12-22; vorher 512 KiB/s je Arcade)
const RATE: f64 = 100_000.0;
/// Davon hoechstens so viel fuer den Mempool-Strom. Er wartet nur auf sich selbst, nicht hinter grossen Antworten
/// (ein Faden fuer alle Chains), wird den Antworten aber angerechnet: ihnen bleibt mindestens der Rest.
const POOL_RATE: f64 = RATE / 2.0;
/// Anfragen (Pakete mit bis zu MAX_CALLS Aufrufen) je Arcade in 60 Sekunden (Nutzer 2026-12-22)
const PER_MINUTE: usize = 10;
const AT_ONCE_PER_PEER: usize = 4;
const CORE_AT_ONCE: usize = 2;
/// So viel darf schon auf die Drossel warten, wenn noch eine Anfrage angenommen wird: was in einer Minute hinausgeht. Vorher stauten
/// sich bis zu 39 gleiche Antworten zu 13 MB im Speicher, und jede kam erst an, als der Frager laengst aufgegeben hatte
/// (gesehen 2026-12-27, Website-Plan Paket 8)
const QUEUE: usize = RATE as usize * 60;
const MAX_CALLS: usize = 500;
const MAX_ASKED: usize = 8 * 1024 * 1024;
const MAX_ANSWER: usize = 64 * 1024 * 1024;
const OFFER_EVERY: Duration = Duration::from_secs(20);

#[derive(Default)]
struct Peer {
    rtt_ms: Option<f64>,
    busy: usize,
    served: u64,
}

/// Ratenbegrenzung fuer alle Arcades zusammen: ab wann wieder gesendet werden darf
#[derive(Default)]
struct Rate {
    all: Option<Instant>,
    pool: Option<Instant>,
}

impl Rate {
    /// `len` Bytes einer Antwort: so lange warten, dann senden
    fn answer(&mut self, len: usize, now: Instant) -> Duration {
        Self::take(&mut self.all, len, RATE, now)
    }

    /// `len` Bytes Mempool-Strom
    fn pool(&mut self, len: usize, now: Instant) -> Duration {
        Self::take(&mut self.all, len, RATE, now);
        Self::take(&mut self.pool, len, POOL_RATE, now)
    }

    fn take(free: &mut Option<Instant>, len: usize, rate: f64, now: Instant) -> Duration {
        let start = free.filter(|t| *t > now).unwrap_or(now);
        *free = Some(start + Duration::from_secs_f64(len as f64 / rate));
        start - now
    }
}

/// Angenommene Anfragen der letzten 60 Sekunden je Arcade. Eigene Liste, nicht in St::peers: eine getrennte und neu
/// verbundene Arcade faengt nicht wieder bei null an.
#[derive(Default)]
struct Asks(HashMap<String, VecDeque<Instant>>);

impl Asks {
    /// Die letzte Anfrage dieser Arcade zaehlt doch nicht: sie bekam nur "busy"
    fn back(&mut self, peer: &str) {
        if let Some(q) = self.0.get_mut(peer) {
            q.pop_back();
        }
    }

    /// Darf diese Arcade noch eine Anfrage stellen? Wenn ja, zaehlt sie.
    fn take(&mut self, peer: &str, now: Instant) -> bool {
        self.0.retain(|_, q| {
            while q.front().is_some_and(|t| now.saturating_duration_since(*t) >= Duration::from_secs(60)) {
                q.pop_front();
            }
            !q.is_empty()
        });
        let q = self.0.entry(peer.to_string()).or_default();
        if q.len() >= PER_MINUTE {
            return false;
        }
        q.push_back(now);
        true
    }
}

fn asks() -> &'static Mutex<Asks> {
    static A: OnceLock<Mutex<Asks>> = OnceLock::new();
    A.get_or_init(Default::default)
}

fn rate() -> &'static Mutex<Rate> {
    static R: OnceLock<Mutex<Rate>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// Die fertigen Antworten, die noch hinaus muessen: ihre Bytes, alle Arcades zusammen
#[derive(Default)]
struct Queue(std::sync::atomic::AtomicUsize);

/// Eine davon; was von ihr noch fehlt, steht in der Reihe, bis es hinaus oder die Antwort weggeworfen ist
struct Queued<'a> {
    queue: &'a Queue,
    left: usize,
}

impl Queue {
    fn full(&self) -> bool {
        self.0.load(std::sync::atomic::Ordering::Relaxed) >= QUEUE
    }
    fn put(&self, len: usize) -> Queued<'_> {
        self.0.fetch_add(len, std::sync::atomic::Ordering::Relaxed);
        Queued { queue: self, left: len }
    }
}

impl Queued<'_> {
    fn sent(&mut self, len: usize) {
        let n = len.min(self.left);
        self.left -= n;
        self.queue.0.fetch_sub(n, std::sync::atomic::Ordering::Relaxed);
    }
}

impl Drop for Queued<'_> {
    fn drop(&mut self) {
        self.sent(self.left);
    }
}

static QUEUED: Queue = Queue(std::sync::atomic::AtomicUsize::new(0));

/// Ein Platz am Knoten (CORE_AT_ONCE fuer alle fremden Arcades zusammen); frei, sobald er faellt
struct Slot;

impl Slot {
    fn take() -> Slot {
        let (m, c) = core_slots();
        let mut n = m.lock().unwrap();
        while *n >= CORE_AT_ONCE {
            n = c.wait(n).unwrap();
        }
        *n += 1;
        Slot
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        let (m, c) = core_slots();
        *m.lock().unwrap() -= 1;
        c.notify_one();
    }
}

#[derive(Default)]
struct St {
    /// freigeschaltet vom Betreiber: net -> an
    share: BTreeMap<String, bool>,
    peers: HashMap<String, Peer>,
    asked: HashMap<(String, i64), Vec<u8>>,
    /// was zuletzt angeboten wurde (net -> {h, b, l})
    offered: Map<String, Value>,
    /// je Chain: Stand des Knotens beim letzten Blick (fuer die Admin-Oberflaeche)
    node: BTreeMap<String, Value>,
    linked: bool,
    served_total: u64,
    /// dieselben Antworten je Chain (net), seit dem Start des Dienstes (Nutzer 2026-12-22)
    served_net: BTreeMap<String, u64>,
    refused_total: u64,
    /// wer den Mempool-Strom einer geteilten Chain bestellt hat (sub): net -> Arcades
    subs: HashMap<String, std::collections::HashSet<String>>,
    pushed_total: u64,
    /// wohin diese Arcade ihren Anteil als Teiler gezahlt bekommt (chains.json "payto", geprueft): net -> Adresse
    payto: BTreeMap<String, String>,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn core_slots() -> &'static (Mutex<usize>, Condvar) {
    static C: OnceLock<(Mutex<usize>, Condvar)> = OnceLock::new();
    C.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

type W = Arc<Mutex<Option<UnixStream>>>;

fn writer() -> &'static W {
    static W_: OnceLock<W> = OnceLock::new();
    W_.get_or_init(Default::default)
}

// ------------------------------------------------------------------ Einstellungen

fn settings_path(app: &App) -> std::path::PathBuf {
    app.cfg.state.join("chains.json")
}

/// chains.json: {"share": {net: bool}, "borrow": {...}} - fehlt sie, ist alles aus
pub fn load(app: &App) {
    load_learned(app);
    let v: Value = std::fs::read_to_string(settings_path(app)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    let mut s = st().lock().unwrap();
    // alle gespeicherten Schalter, nicht nur die der Chains, die gerade antworten: beim Start kennt der Dienst die Netze
    // erst nach dem ersten Blick auf die Knoten, und ein Knoten, der kurz weg ist, behaelt seine Freigabe
    s.share = v["share"].as_object().into_iter().flatten().map(|(n, b)| (n.clone(), b.as_bool() == Some(true))).collect();
    s.payto = v["payto"].as_object().into_iter().flatten()
        .filter_map(|(n, a)| a.as_str().filter(|a| crate::fees::valid_address(n, a)).map(|a| (n.clone(), a.to_string()))).collect();
    drop(s);
    let borrow = crate::borrow::settings_from(&v);
    tell_lentd(app, &borrow);
    crate::borrow::set_settings(borrow);
}

/// borrow.json {net: an} fuer lentd (eigener Index der geliehenen Chains): dieselben Schalter, lesbar fuer die Gruppe
/// dieses Dienstes; chains.json selbst bleibt 0600
fn tell_lentd(app: &App, borrow: &BTreeMap<String, bool>) {
    use std::os::unix::fs::PermissionsExt;
    let p = app.cfg.state.join("borrow.json");
    let tmp = p.with_extension("new");
    let ok = std::fs::write(&tmp, json!(borrow).to_string())
        .and_then(|_| std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o640)))
        .and_then(|_| std::fs::rename(&tmp, &p));
    if let Err(e) = ok {
        log(&format!("borrow.json: {e}"));
    }
}

pub fn shared_settings() -> BTreeMap<String, bool> {
    st().lock().unwrap().share.clone()
}

/// Wer chains.json aendert (Formular der Admin-Seite, Desktop), aendert sie allein
static WRITING: Mutex<()> = Mutex::new(());

fn read_settings(path: &std::path::Path) -> Value {
    std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).filter(Value::is_object).unwrap_or(json!({}))
}

fn save_settings(path: &std::path::Path, v: &Value) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let tmp = path.with_extension("new");
    std::fs::write(&tmp, serde_json::to_string_pretty(v).unwrap()).map_err(|e| e.to_string())?;
    let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// So alt darf eine Bitte des Desktops hoechstens sein: eine liegen gebliebene dreht nie spaeter etwas zurueck
const DESK_FRESH: u64 = 60;

/// Der Desktop am Bildschirm der Box (monos-desk) schaltet das Leihen ohne Signatur (Nutzer 2026-12-30: "Ketten so bauen"):
/// sein Helfer legt als root {"doge": true} ab, wartet, bis borrow.json es zeigt, und raeumt die Datei weg. Es gilt nur
/// eine frische, gewoehnliche Datei von `owner`, die sonst niemand schreiben darf, und nur fuer die Netze in WANTED.
fn desk_wish(path: &std::path::Path, owner: u32, now: u64) -> Option<Vec<(&'static str, bool)>> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::symlink_metadata(path).ok()?;
    if !m.is_file() || m.uid() != owner || m.mode() & 0o022 != 0 || m.len() > 1024 || (m.mtime() as u64).abs_diff(now) > DESK_FRESH {
        return None;
    }
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    let w: Vec<_> = crate::borrow::WANTED.iter().filter_map(|n| v[*n].as_bool().map(|b| (*n, b))).collect();
    (!w.is_empty()).then_some(w)
}

/// true: etwas hat sich geaendert und ist gespeichert
fn desk_apply(path: &std::path::Path, wish: &[(&str, bool)]) -> Result<bool, String> {
    let _w = WRITING.lock().unwrap();
    let mut v = read_settings(path);
    let mut b = v["borrow"].as_object().cloned().unwrap_or_default();
    let mut changed = false;
    for (n, on) in wish {
        if b.get(*n).and_then(Value::as_bool).unwrap_or(false) != *on {
            b.insert((*n).into(), json!(on));
            changed = true;
        }
    }
    if changed {
        v["borrow"] = Value::Object(b);
        save_settings(path, &v)?;
    }
    Ok(changed)
}

fn desk_loop(app: Arc<App>) {
    let file = std::path::PathBuf::from(crate::env("ADMIN_DESK_BORROW", "/run/monos/desk-borrow"));
    loop {
        std::thread::sleep(Duration::from_secs(1));
        let Some(w) = desk_wish(&file, 0, now()) else { continue };
        match desk_apply(&settings_path(&app), &w) {
            Ok(false) => {}
            Ok(true) => {
                load(&app);
                wake();
                log(&format!("leihen: am Bildschirm der Box geschaltet: {w:?}"));
            }
            Err(e) => log(&format!("leihen: Desktop: {e}")),
        }
    }
}

/// Neue Freigaben (nur bekannte Chains), gespeichert; das Angebot folgt beim naechsten Blick (hoechstens OFFER_EVERY)
pub fn set_settings(app: &App, share: &Map<String, Value>, borrow: &Map<String, Value>, payto: &Map<String, Value>) -> Result<(), String> {
    let path = settings_path(app);
    let writing = WRITING.lock().unwrap();
    let mut v = read_settings(&path);
    // die Chains, die gerade laufen, wie geschickt (signiert); gespeicherte anderer Chains (Knoten gerade weg) bleiben
    let cur = chains();
    let mut new: Map<String, Value> = v["share"].as_object().cloned().unwrap_or_default();
    for c in &cur {
        new.insert(c.net.clone(), json!(share.get(&c.net).and_then(Value::as_bool).unwrap_or(false)));
    }
    v["share"] = Value::Object(new);
    let mut b = Map::new();
    for l in crate::borrow::lendable() {
        b.insert(l.net.into(), json!(borrow.get(l.net).and_then(Value::as_bool).unwrap_or(false)));
    }
    v["borrow"] = Value::Object(b);
    // Zahladressen nur gueltige der jeweiligen Chain; "" oder fehlend = keine
    let mut pt: Map<String, Value> = v["payto"].as_object().cloned().unwrap_or_default();
    for c in &cur {
        match payto.get(&c.net).and_then(Value::as_str).filter(|a| !a.is_empty()) {
            Some(a) if crate::fees::valid_address(&c.net, a) => {
                pt.insert(c.net.clone(), json!(a));
            }
            Some(a) => return Err(format!("{a} ist keine {}-Adresse", c.name)),
            None => {
                pt.remove(&c.net);
            }
        }
    }
    v["payto"] = Value::Object(pt);
    save_settings(&path, &v)?;
    drop(writing);
    load(app);
    wake();
    Ok(())
}

fn wake() {
    let (m, c) = offer_wake();
    *m.lock().unwrap() = true;
    c.notify_all();
}

fn offer_wake() -> &'static (Mutex<bool>, Condvar) {
    static C: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();
    C.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

/// Fuer die Admin-Oberflaeche: je Chain freigeschaltet, Stand des Knotens, angeboten, beantwortet
pub fn status() -> Value {
    let s = st().lock().unwrap();
    let chains: Vec<Value> = chains()
        .into_iter()
        .map(|c| {
            json!({"net": c.net, "name": c.name, "share": s.share.get(&c.net).copied().unwrap_or(false),
                   "node": s.node.get(&c.net).cloned().unwrap_or(json!({"running": false})),
                   "offered": s.offered.contains_key(&c.net), "payto": s.payto.get(&c.net),
                   "answers": s.served_net.get(&c.net).copied().unwrap_or(0)})
        })
        .collect();
    let borrowers: Vec<Value> = s.peers.iter().filter(|(_, p)| p.served > 0)
        .map(|(id, p)| json!({"peer": &id[..16.min(id.len())], "answers": p.served})).collect();
    let linked = s.linked;
    let (answers, refused, pushed) = (s.served_total, s.refused_total, s.pushed_total);
    let subscribers: BTreeMap<String, usize> = s.subs.iter().map(|(n, p)| (n.clone(), p.len())).collect();
    drop(s);
    // Ketten aus chains.list, deren Knoten noch nicht geantwortet hat: nur zur Ansicht, ohne Schalter (nicht in der
    // signierten Nachricht)
    let waiting: Vec<Value> = waiting().into_iter().map(|(n, name)| json!({"node": n, "name": name})).collect();
    json!({"chains": chains, "waiting": waiting, "mesh": linked, "answers": answers, "refused": refused, "borrowers": borrowers,
           "mempool_pushed": pushed, "mempool_subscribers": subscribers,
           "borrow": crate::borrow::status()})
}

// ------------------------------------------------------------------ meshd-Schnittstelle

/// Groesster Rahmen, den meshd von uns liest (meshd/src/ext.rs MAX_LOCAL)
const MAX_LOCAL: usize = 72 * 1024;

/// None: passt nicht in einen Rahmen (die Kopflaenge ist ein u16). Uebergelaufen gesendet haelt meshd den Kopf fuer
/// kaputt und trennt - dann ist 10 s lang keine geliehene Chain erreichbar.
fn encode(h: &Value, blob: &[u8]) -> Option<Vec<u8>> {
    let head = serde_json::to_vec(h).unwrap();
    if head.len() > u16::MAX as usize || 2 + head.len() + blob.len() > MAX_LOCAL {
        return None;
    }
    let mut v = Vec::with_capacity(6 + head.len() + blob.len());
    v.extend_from_slice(&((2 + head.len() + blob.len()) as u32).to_be_bytes());
    v.extend_from_slice(&(head.len() as u16).to_be_bytes());
    v.extend_from_slice(&head);
    v.extend_from_slice(blob);
    Some(v)
}

fn read_local(r: &mut UnixStream) -> std::io::Result<(Value, Vec<u8>)> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if !(2..=80 * 1024).contains(&n) {
        return Err(bad("Rahmengroesse"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    let hl = u16::from_be_bytes([b[0], b[1]]) as usize;
    if 2 + hl > n {
        return Err(bad("Kopflaenge"));
    }
    let h: Value = serde_json::from_slice(&b[2..2 + hl]).map_err(|_| bad("Kopf"))?;
    Ok((h, b[2 + hl..].to_vec()))
}

/// Einen cr-Rahmen an eine Arcade
pub fn send(peer: &str, h: Value, blob: &[u8]) -> bool {
    let w = writer().lock().unwrap();
    let Some(s) = w.as_ref() else { return false };
    let mut s: &UnixStream = s;
    let Some(b) = encode(&json!({"op": "send", "peer": peer, "h": h}), blob) else {
        log(&format!("teilen: Rahmen zu gross, nicht gesendet ({})", h["op"].as_str().unwrap_or("")));
        return false;
    };
    s.write_all(&b).is_ok()
}

// ------------------------------------------------------------------ Knoten fragen (nur der Share-Port)

fn post(addr: &str, body: &[u8], wait: Duration) -> Result<Vec<u8>, String> {
    let sa = addr.parse().map_err(|_| "Adresse".to_string())?;
    let mut s = TcpStream::connect_timeout(&sa, Duration::from_secs(3)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(wait)).ok();
    s.set_write_timeout(Some(Duration::from_secs(30))).ok();
    write!(s, "POST / HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n", body.len()).map_err(|e| e.to_string())?;
    s.write_all(body).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    s.take(MAX_ANSWER as u64 + 4096).read_to_end(&mut out).map_err(|e| e.to_string())?;
    let at = out.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no HTTP answer")? + 4;
    Ok(out[at..].to_vec())
}

/// Aufrufe [(method, params)] am Share-Port: je Aufruf {"r": ...} oder {"e": [code, message]}
pub(crate) fn ask_node(rpc: &str, calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    let batch: Vec<Value> = calls.iter().enumerate().map(|(i, (m, p))| json!({"jsonrpc": "1.0", "id": i, "method": m, "params": p})).collect();
    let raw = post(rpc, Value::Array(batch).to_string().as_bytes(), Duration::from_secs(60))?;
    let got: Value = serde_json::from_slice(&raw).map_err(|_| "the node's answer is not JSON".to_string())?;
    let arr = got.as_array().ok_or("the node's answer is not a list")?;
    let mut by_id: HashMap<u64, &Value> = HashMap::new();
    for a in arr {
        if let Some(i) = a["id"].as_u64() {
            by_id.insert(i, a);
        }
    }
    Ok((0..calls.len() as u64)
        .map(|i| match by_id.get(&i) {
            Some(a) if a["error"].is_null() => json!({"r": a["result"]}),
            Some(a) => json!({"e": [a["error"]["code"], a["error"]["message"]]}),
            None => json!({"e": [-32603, "no answer"]}),
        })
        .collect())
}

/// Stand des Knotens: Some({h, b}) wenn er laeuft und synchron ist; dazu sein Netz ("chain": main, test, ...)
fn node_tip(rpc: &str) -> (Value, Option<Value>, Option<String>) {
    match ask_node(rpc, &[("getblockchaininfo".into(), json!([]))]) {
        Ok(a) => {
            let i = &a[0]["r"];
            let (blocks, headers) = (i["blocks"].as_u64().unwrap_or(0), i["headers"].as_u64().unwrap_or(0));
            let synced = i["initialblockdownload"] == false && blocks + 2 >= headers && blocks > 0;
            let info = json!({"running": true, "blocks": blocks, "headers": headers, "synced": synced});
            let tip = json!({"h": blocks, "b": i["bestblockhash"], "l": 1});
            (info, synced.then_some(tip), i["chain"].as_str().map(str::to_string))
        }
        Err(e) => (json!({"running": false, "error": e}), None, None),
    }
}

// ------------------------------------------------------------------ Ablauf

pub fn run(app: Arc<App>) {
    load(&app);
    std::thread::spawn(offer_loop);
    std::thread::spawn(pool_loop);
    std::thread::spawn(crate::borrow::tips_loop);
    {
        let app = app.clone();
        std::thread::spawn(move || desk_loop(app));
    }
    loop {
        let path = std::env::var("ADMIN_MESHD_EXT").unwrap_or_else(|_| "/run/meshd/ext.sock".into());
        match UnixStream::connect(&path) {
            Ok(mut s) => {
                let _ = s.write_all(&encode(&json!({"op": "hello", "kinds": ["cr", "ac"]}), b"").unwrap_or_default());
                *writer().lock().unwrap() = s.try_clone().ok();
                st().lock().unwrap().linked = true;
                log("teilen: mit meshd verbunden");
                let r = session(&mut s);
                *writer().lock().unwrap() = None;
                {
                    let mut g = st().lock().unwrap();
                    g.linked = false;
                    g.peers.clear();
                    g.asked.clear();
                }
                // auch die Teiler vergessen: wer nach dem Neustart von meshd noch da ist, meldet sich neu
                crate::borrow::all_down();
                log(&format!("teilen: meshd getrennt ({})", r.err().map(|e| e.to_string()).unwrap_or_default()));
            }
            Err(_) => {}
        }
        std::thread::sleep(Duration::from_secs(10));
    }
}

fn session(s: &mut UnixStream) -> std::io::Result<()> {
    loop {
        let (h, blob) = read_local(s)?;
        match h["op"].as_str() {
            Some("up") => {
                let Some(peer) = h["peer"].as_str() else { continue };
                let offer = {
                    let mut g = st().lock().unwrap();
                    g.peers.entry(peer.to_string()).or_default();
                    g.offered.clone()
                };
                // nur wenn etwas geteilt wird: ohne Freigabe sagt diese Arcade nichts
                if !offer.is_empty() {
                    send(peer, json!({"t": "cr", "op": "offer", "nets": offer}), b"");
                }
            }
            Some("down") => {
                if let Some(peer) = h["peer"].as_str() {
                    let mut g = st().lock().unwrap();
                    g.peers.remove(peer);
                    g.asked.retain(|k, _| k.0 != peer);
                    for s in g.subs.values_mut() {
                        s.remove(peer);
                    }
                    drop(g);
                    crate::borrow::on_down(peer);
                    crate::arcblob::on_down(peer);
                }
            }
            Some("links") => {
                let mut g = st().lock().unwrap();
                for l in h["links"].as_array().into_iter().flatten() {
                    if let Some(p) = l["peer"].as_str() {
                        g.peers.entry(p.to_string()).or_default().rtt_ms = l["rtt_ms"].as_f64();
                        crate::borrow::on_rtt(p, l["rtt_ms"].as_f64());
                    }
                }
            }
            Some("frame") => {
                let (Some(peer), f) = (h["peer"].as_str(), &h["h"]) else { continue };
                // ARCADE-Rahmen ("ac"): nur Antworten auf eigene Blob-Fragen (arcblob.rs); geliehen wird ueber "cr"
                if f["t"] == "ac" {
                    crate::arcblob::on_frame(peer, f, blob);
                    continue;
                }
                match f["op"].as_str() {
                    Some("q") => on_request(peer, f, blob),
                    // Leihen (borrow.rs): Angebote merken, Antworten auf eigene Fragen zuordnen
                    Some("sub") => on_sub(peer, &f["nets"]),
                    Some("tx") => crate::borrow::on_pushed(peer, f, &blob),
                    Some("gone") => crate::borrow::on_gone(peer, f),
                    Some("offer") => crate::borrow::on_offer(peer, &f["nets"]),
                    Some("a") => crate::borrow::on_answer(peer, f, &blob),
                    // a: Antworten auf eigene Fragen (oben); der Rest wird ignoriert
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn answer_err(peer: &str, id: i64, msg: &str) {
    st().lock().unwrap().refused_total += 1;
    send(peer, json!({"t": "cr", "op": "a", "id": id, "seq": 0, "end": true, "err": msg}), b"");
}

/// Ist `s` das Skript eines Swaps (HTLC), Byte fuer Byte in der Form dieser Box (swaps.rs htlc_script) oder der
/// Arcades (htlc.py / arcade-wallet htlc.rs)?
///   IF [SIZE 32 EQUALVERIFY] SHA256 <32> EQUALVERIFY <33> [CHECKSIG] ELSE <Zeit> CLTV DROP <33> (ENDIF CHECKSIG | CHECKSIG ENDIF)
fn swap_script(s: &[u8]) -> bool {
    fn rest(s: &[u8]) -> Option<bool> {
        let s = s.strip_prefix(&[0x63])?;
        let s = s.strip_prefix(&[0x82, 0x01, 0x20, 0x88]).unwrap_or(s);
        let s = s.strip_prefix(&[0xa8, 32])?.get(32..)?.strip_prefix(&[0x88, 33])?.get(33..)?;
        let (s, end): (&[u8], [u8; 2]) = match s.strip_prefix(&[0xac]) {
            Some(s) => (s, [0xac, 0x68]),
            None => (s, [0x68, 0xac]),
        };
        let s = s.strip_prefix(&[0x67])?;
        let s = match *s.first()? {
            0x51..=0x60 => &s[1..],
            n @ 1..=5 => s.get(1 + n as usize..)?,
            _ => return None,
        };
        Some(s.strip_prefix(&[0xb1, 0x75, 33])?.get(33..)? == end)
    }
    rest(s) == Some(true)
}

/// Loest diese Transaktion einen Swap ein oder zahlt ihn zurueck? Das Skript steht dann offen im Eingang: als letztes
/// Stueck des scriptSig (P2SH) oder des Witness (P2WSH). Die Einzahlung in einen Swap ist von aussen nicht zu erkennen.
fn swap_spend(tx: &arcade_chain::Tx) -> bool {
    // laengstes Skript: 1+4+2+32+2+33+2+6+3+33+2 = 120 Bytes; ab 76 steht OP_PUSHDATA1 davor
    let last_push = |sig: &[u8]| {
        (80..=120usize.min(sig.len().saturating_sub(2))).any(|n| {
            let at = sig.len() - n;
            sig[at - 2] == 0x4c && sig[at - 1] as usize == n && swap_script(&sig[at..])
        })
    };
    tx.inputs.iter().any(|i| last_push(&i.script_sig) || i.witness.last().is_some_and(|w| swap_script(w)))
}

/// Eine Anfrage, die nur Swaps einloest oder zurueckzahlt, zaehlt nicht fuer PER_MINUTE (Nutzer 2026-12-22): diese
/// Transaktionen haben eine Frist.
fn only_swap_spends(net: &str, calls: &[(String, Value)]) -> bool {
    if calls.is_empty() || calls.iter().any(|(m, _)| m != "sendrawtransaction") {
        return false;
    }
    let Some(p) = crate::wallets::params(net) else { return false };
    calls.iter().all(|(_, a)| {
        a[0].as_str().and_then(|h| hex::decode(h).ok()).and_then(|b| arcade_chain::Tx::parse_with(&b, &p.format).ok()).is_some_and(|t| swap_spend(&t))
    })
}

fn on_request(peer: &str, f: &Value, blob: Vec<u8>) {
    let Some(id) = f["id"].as_i64() else { return };
    let net = f["net"].as_str().unwrap_or("").to_string();
    let mut g = st().lock().unwrap();
    if !g.offered.contains_key(&net) {
        drop(g);
        return answer_err(peer, id, "this arcade does not share that chain");
    }
    let key = (peer.to_string(), id);
    let parts = g.asked.entry(key.clone()).or_default();
    parts.extend_from_slice(&blob);
    if parts.len() > MAX_ASKED {
        g.asked.remove(&key);
        drop(g);
        return answer_err(peer, id, "too large");
    }
    if f["end"] == false {
        return;
    }
    let body = g.asked.remove(&key).unwrap_or_default();
    let p = g.peers.entry(peer.to_string()).or_default();
    if p.busy >= AT_ONCE_PER_PEER {
        drop(g);
        return answer_err(peer, id, "busy");
    }
    let calls: Option<Vec<(String, Value)>> = serde_json::from_slice::<Value>(&body).ok().and_then(|v| {
        let a = v.as_array()?;
        if a.len() > MAX_CALLS {
            return None;
        }
        a.iter().map(|c| Some((c.get(0)?.as_str()?.to_string(), c.get(1).cloned().filter(Value::is_array).unwrap_or(json!([]))))).collect()
    });
    let Some(calls) = calls else {
        drop(g);
        return answer_err(peer, id, "not a batch");
    };
    let swap = only_swap_spends(&net, &calls);
    // die Reihe ist voll: gleich absagen, bevor es fuer PER_MINUTE zaehlt; wer fragt, holt es sich bei einer anderen Arcade
    if !swap && QUEUED.full() {
        drop(g);
        return answer_err(peer, id, "busy");
    }
    if !swap && !asks().lock().unwrap().take(peer, Instant::now()) {
        drop(g);
        return answer_err(peer, id, "busy: too many requests this minute");
    }
    p.busy += 1;
    drop(g);
    let peer = peer.to_string();
    std::thread::spawn(move || {
        answer(&peer, id, &net, calls, swap);
        let mut g = st().lock().unwrap();
        if let Some(p) = g.peers.get_mut(&peer) {
            p.busy = p.busy.saturating_sub(1);
        }
    });
}

fn answer(peer: &str, id: i64, net: &str, calls: Vec<(String, Value)>, swap: bool) {
    let Some(chain) = chains().into_iter().find(|c| c.net == net) else { return answer_err(peer, id, "unknown chain") };
    // nur served(); der Rest bekommt eine Absage an seiner Stelle
    let asked: Vec<(String, Value)> = calls.iter().filter(|(m, _)| served(m)).cloned().collect();
    // hoechstens CORE_AT_ONCE Anfragen fremder Arcades zugleich am Knoten; der Platz bleibt belegt, bis die Antwort in der Reihe steht
    let slot = Slot::take();
    // waehrend diese hier auf ihren Platz wartete, koennen andere die Reihe gefuellt haben
    if !swap && QUEUED.full() {
        asks().lock().unwrap().back(peer);
        return answer_err(peer, id, "busy");
    }
    let got = if asked.is_empty() { Ok(Vec::new()) } else { ask_node(&chain.rpc, &asked) };
    let got = match got {
        Ok(g) => g,
        Err(e) => return answer_err(peer, id, &format!("node: {}", e.chars().take(150).collect::<String>())),
    };
    let mut it = got.into_iter();
    let answers: Vec<Value> = calls
        .iter()
        .map(|(m, _)| if served(m) { it.next().unwrap_or(json!({"e": [-32603, "no answer"]})) } else { json!({"e": [-32601, format!("this arcade shares blocks, not its index: {m} is not answered")]}) })
        .collect();
    let data = Value::Array(answers).to_string().into_bytes();
    if data.len() > MAX_ANSWER {
        return answer_err(peer, id, "answer too large");
    }
    let mut queued = QUEUED.put(data.len());
    drop(slot);
    let parts: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(CHUNK).collect() };
    let n = parts.len();
    for (seq, part) in parts.into_iter().enumerate() {
        let wait = rate().lock().unwrap().answer(part.len(), Instant::now());
        std::thread::sleep(wait);
        if !send(peer, json!({"t": "cr", "op": "a", "id": id, "seq": seq, "end": seq + 1 == n}), part) {
            return;
        }
        queued.sent(part.len());
    }
    let mut g = st().lock().unwrap();
    g.served_total += 1;
    *g.served_net.entry(net.to_string()).or_default() += 1;
    if let Some(p) = g.peers.get_mut(peer) {
        p.served += 1;
    }
}

/// Alle OFFER_EVERY (oder sofort nach einer Aenderung der Freigaben): die freigeschalteten Knoten ansehen, das
/// Angebot bilden und, wenn es sich geaendert hat, allen verbundenen Arcades sagen. Wird nichts (mehr) geteilt,
/// geht einmal ein leeres Angebot hinaus - und danach nie wieder etwas.
fn offer_loop() {
    let mut said_hour = now();
    loop {
        let share = shared_settings();
        let payto = st().lock().unwrap().payto.clone();
        let mut offer = Map::new();
        let mut info = BTreeMap::new();
        // jede Kette aus chains.list (ueber admin-supervise) ansehen; wer antwortet, sagt sein Netz -> daraus der Mesh-Name
        let mut seen: HashMap<(String, String), (Value, Option<Value>)> = HashMap::new();
        for (node, _, rpc, _) in share_list() {
            let (i, tip, network) = node_tip(&rpc);
            if let Some(n) = network {
                learn(&node, &rpc, n);
            }
            seen.insert((node, rpc), (i, tip));
        }
        PROBED.store(true, std::sync::atomic::Ordering::Relaxed);
        for c in chains() {
            let Some((i, tip)) = seen.remove(&(c.node.clone(), c.rpc.clone())) else { continue };
            info.insert(c.net.clone(), i);
            if share.get(&c.net) == Some(&true) {
                if let Some(t) = tip {
                    let mut t = t;
                    // ARCADE nennt im Angebot seinen Block 0 (wie die Arcades)
                    if c.net == crate::arc::NET {
                        t["g"] = json!(crate::arc::block0_hex());
                    }
                    // wohin uns ein Leiher seinen Anteil zahlt (wie die Arcades: "p")
                    if let Some(a) = payto.get(&c.net) {
                        t["p"] = json!(a);
                    }
                    offer.insert(c.net.clone(), t);
                }
            }
        }
        let (changed, peers) = {
            let mut g = st().lock().unwrap();
            g.node = info;
            let changed = g.offered != offer;
            if changed {
                g.offered = offer.clone();
                // wer eine Chain nicht mehr angeboten bekommt, bekommt auch ihren Mempool nicht mehr
                g.subs.retain(|net, _| offer.contains_key(net));
            }
            (changed, g.peers.keys().cloned().collect::<Vec<_>>())
        };
        if changed {
            let nets: Vec<&String> = offer.keys().collect();
            log(&format!("teilen: Angebot jetzt {:?} an {} Arcades", nets, peers.len()));
            for p in &peers {
                send(p, json!({"t": "cr", "op": "offer", "nets": offer}), b"");
            }
        }
        if now() > said_hour + 3600 {
            said_hour = now();
            let g = st().lock().unwrap();
            if !g.offered.is_empty() {
                log(&format!("teilen: {} Antworten bisher, {} abgelehnt", g.served_total, g.refused_total));
            }
        }
        let (m, c) = offer_wake();
        let woke = m.lock().unwrap();
        let (mut woke, _) = c.wait_timeout(woke, OFFER_EVERY).unwrap();
        *woke = false;
    }
}

/// Eine Arcade bestellt den Mempool-Strom von Chains, die wir anbieten (nur diese)
fn on_sub(peer: &str, nets: &Value) {
    let mut g = st().lock().unwrap();
    for n in nets.as_array().into_iter().flatten().filter_map(Value::as_str) {
        if g.offered.contains_key(n) {
            g.subs.entry(n.to_string()).or_default().insert(peer.to_string());
        }
    }
}

const POOL_EVERY: Duration = Duration::from_secs(2);
/// Kennungen je gone-Rahmen: sie stehen im Kopf (67 Bytes je Kennung, Kopf hoechstens 65.535 Bytes)
const GONE_IDS: usize = 500;

/// Alle POOL_EVERY: der Mempool jeder geteilten Chain mit Bestellern; was neu ist, geht roh an jeden Besteller
/// (tx), was verschwunden ist, als gone. Wie die Arcades: Transaktionen ueber CHUNK nicht (die holt ein Leiher bei
/// Bedarf), hoechstens GONE_IDS Kennungen je gone-Rahmen.
fn pool_loop() {
    let mut seen: HashMap<String, std::collections::HashSet<String>> = HashMap::new();
    loop {
        std::thread::sleep(POOL_EVERY);
        let subs: Vec<(String, Vec<String>)> = {
            let g = st().lock().unwrap();
            g.subs.iter().filter(|(_, s)| !s.is_empty()).map(|(n, s)| (n.clone(), s.iter().cloned().collect())).collect()
        };
        seen.retain(|n, _| subs.iter().any(|(m, _)| m == n));
        for (net, peers) in subs {
            let Some(chain) = chains().into_iter().find(|c| c.net == net) else { continue };
            let Ok(a) = core_ask(&chain, &[("getrawmempool".into(), json!([]))]) else { continue };
            let pool: std::collections::HashSet<String> = a[0]["r"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(String::from)).collect();
            let (fresh, left): (Vec<String>, Vec<String>) = match seen.get(&net) {
                Some(k) => (pool.difference(k).cloned().collect(), k.difference(&pool).cloned().collect()),
                None => (pool.iter().cloned().collect(), Vec::new()),
            };
            seen.insert(net.clone(), pool);
            for ids in left.chunks(GONE_IDS) {
                for p in &peers {
                    pool_wait(ids.len() * 67);
                    send(p, json!({"t": "cr", "op": "gone", "net": net, "ids": ids}), b"");
                }
            }
            for batch in fresh.chunks(100) {
                let calls: Vec<(String, Value)> = batch.iter().map(|t| ("getrawtransaction".to_string(), json!([t, 0]))).collect();
                let Ok(raws) = core_ask(&chain, &calls) else { break };
                for r in raws {
                    let Some(data) = r["r"].as_str().and_then(|s| hex::decode(s).ok()) else { continue };
                    if data.is_empty() || data.len() > CHUNK {
                        continue;
                    }
                    for p in &peers {
                        pool_wait(data.len());
                        send(p, json!({"t": "cr", "op": "tx", "net": net}), &data);
                    }
                    st().lock().unwrap().pushed_total += 1;
                }
            }
        }
    }
}

/// Der Knoten, mit hoechstens CORE_AT_ONCE fremden Anfragen zugleich
fn core_ask(chain: &Chain, calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    let _slot = Slot::take();
    ask_node(&chain.rpc, calls)
}

/// Warten, bis `len` Bytes Mempool-Strom hinaus duerfen
fn pool_wait(len: usize) {
    let wait = rate().lock().unwrap().pool(len, Instant::now());
    std::thread::sleep(wait);
}

/// Die Arcades, mit denen meshd gerade verbunden ist (fuer arcblob.rs)
pub fn peers() -> Vec<String> {
    st().lock().unwrap().peers.keys().cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Die Bitte des Desktops: nur frisch, nur vom Richtigen, nur ohne fremde Schreibrechte, nur Netze zum Leihen
    #[test]
    fn the_desktop_switches_borrowing_and_nothing_else() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let d = std::env::temp_dir().join(format!("desk-borrow-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (f, c) = (d.join("wish"), d.join("chains.json"));
        let put = |t: &str, mode: u32| {
            std::fs::write(&f, t).unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        assert_eq!(desk_wish(&f, 0, now()), None);
        put(r#"{"doge": false, "arctest": true, "kot": true, "share": {"kot": true}, "main": "x"}"#, 0o644);
        let me = std::fs::metadata(&f).unwrap().uid();
        let w = desk_wish(&f, me, now()).unwrap();
        assert_eq!(w, vec![("doge", false), ("arctest", true)]);
        assert_eq!(desk_wish(&f, me + 1, now()), None, "von jemand anderem");
        assert_eq!(desk_wish(&f, me, now() + DESK_FRESH + 5), None, "liegen geblieben");
        put(r#"{"doge": false}"#, 0o666);
        assert_eq!(desk_wish(&f, me, now()), None, "jeder kann sie schreiben");
        for t in ["", "[]", "{}", r#"{"kot": true}"#] {
            put(t, 0o644);
            assert_eq!(desk_wish(&f, me, now()), None, "{t}");
        }
        put(r#"{"doge": false}"#, 0o644);
        let l = d.join("link");
        std::os::unix::fs::symlink(&f, &l).unwrap();
        assert_eq!(desk_wish(&l, me, now()), None, "Verweis");
        // alles andere in chains.json bleibt
        std::fs::write(&c, r#"{"share": {"kot": true}, "borrow": {"doge": true, "main": true}, "payto": {"kot": "K"}}"#).unwrap();
        assert_eq!(desk_apply(&c, &w), Ok(true));
        assert_eq!(read_settings(&c), json!({"share": {"kot": true}, "borrow": {"doge": false, "main": true, "arctest": true}, "payto": {"kot": "K"}}));
        assert_eq!(std::fs::metadata(&c).unwrap().mode() & 0o777, 0o600);
        assert_eq!(desk_apply(&c, &w), Ok(false));
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn swap_claims_and_refunds_are_not_counted() {
        let ours = crate::swaps::htlc_script(&[1; 32], &[2; 33], &[3; 33], 3_000_000);
        let theirs = |sized: bool| {
            let mut s = vec![0x63];
            if sized {
                s.extend([0x82, 0x01, 0x20, 0x88]);
            }
            s.extend([0xa8, 32]);
            s.extend([1; 32]);
            s.extend([0x88, 33]);
            s.extend([2; 33]);
            s.extend([0xac, 0x67, 4, 0, 0, 0, 0x65, 0xb1, 0x75, 33]);
            s.extend([3; 33]);
            s.extend([0xac, 0x68]);
            s
        };
        for s in [ours.clone(), theirs(true), theirs(false)] {
            assert!(swap_script(&s));
            assert!(!swap_script(&s[..s.len() - 1]) && !swap_script(&[&s[..], &[0]].concat()));
        }
        assert!(!swap_script(&[]) && !swap_script(&[0x63, 0xa8, 32]) && !swap_script(&[2; 33]));

        // Bitcoin transactions, one input, one output: the script last in the scriptSig, or in the witness
        let tx = |sig: &[u8], wit: Option<&[u8]>| {
            let mut t = vec![2, 0, 0, 0];
            if wit.is_some() {
                t.extend([0, 1]);
            }
            t.push(1);
            t.extend([7; 36]);
            t.push(sig.len() as u8);
            t.extend(sig);
            t.extend([0xfe, 0xff, 0xff, 0xff, 1]);
            t.extend(1000u64.to_le_bytes());
            t.extend([1, 0x51]);
            if let Some(w) = wit {
                t.extend([2, 1, 9, w.len() as u8]);
                t.extend(w);
            }
            t.extend([0; 4]);
            json!([hex::encode(t)])
        };
        let sig = |s: &[u8]| [&[2, 9, 9, 0x00, 0x4c, s.len() as u8][..], s].concat();
        let send = |a: Value| ("sendrawtransaction".to_string(), a);
        let free = |calls: &[(String, Value)]| only_swap_spends("btctest", calls);
        assert!(free(&[send(tx(&sig(&ours), None))]) && free(&[send(tx(&sig(&theirs(true)), None)), send(tx(&sig(&theirs(false)), None))]));
        assert!(free(&[send(tx(&[], Some(&ours)))]));
        // a plain payment, a mixed request, reads, rubbish: counted
        let plain = send(tx(&[2, 9, 9], None));
        assert!(!free(&[plain.clone()]) && !free(&[send(tx(&sig(&ours), None)), plain]));
        assert!(!free(&[send(tx(&sig(&ours), None)), ("getblockcount".into(), json!([]))]));
        assert!(!free(&[send(json!(["zz"]))]) && !free(&[send(json!([]))]) && !free(&[]));
    }

    #[test]
    fn an_arcade_gets_ten_requests_a_minute() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut a = Asks::default();
        for i in 0..10 {
            assert!(a.take("a", at(i / 2)), "{i}");
        }
        assert!(!a.take("a", at(31)) && !a.take("a", at(59)), "the 11th waits");
        assert!(a.take("b", at(31)), "another arcade has its own ten");
        // the two of second 0 are a minute old: exactly two more
        assert!(a.take("a", at(60)) && a.take("a", at(60)) && !a.take("a", at(60)));
        assert!(a.take("a", at(200)));
        assert_eq!(a.0.len(), 1, "idle arcades are forgotten");
    }

    /// Website-Plan 2026-12-26, Paket 8: es warten nie mehr Antworten, als in einer Minute hinausgehen, plus die eine, die noch dazukam
    #[test]
    fn a_full_queue_says_busy_and_empties_again() {
        assert_eq!(QUEUE, 6_000_000, "one minute at 0.1 MB/s");
        let q = Queue::default();
        assert!(!q.full());
        // one big answer (a Bitcoin block or some) is taken even alone above the minute, the next one is not
        let mut big = q.put(13_000_000);
        assert!(q.full());
        for _ in 0..145 {
            big.sent(48 * 1024);
        }
        assert!(!q.full(), "less than a minute is left: the next is taken");
        // small ones add up
        let more: Vec<Queued> = (0..60).map(|_| q.put(100_000)).collect();
        assert!(q.full());
        // a borrower that went away: what was left of its answer leaves the queue with it
        drop(more);
        assert!(!q.full());
        drop(big);
        assert_eq!(q.0.load(std::sync::atomic::Ordering::Relaxed), 0);
        // never below zero, whatever is reported
        let mut s = q.put(10);
        s.sent(50);
        drop(s);
        assert_eq!(q.0.load(std::sync::atomic::Ordering::Relaxed), 0);
    }

    #[test]
    fn a_request_that_only_got_busy_is_not_counted() {
        let t = Instant::now();
        let mut a = Asks::default();
        for _ in 0..PER_MINUTE {
            assert!(a.take("a", t));
        }
        assert!(!a.take("a", t));
        a.back("a");
        assert!(a.take("a", t) && !a.take("a", t));
        a.back("nobody");
    }

    #[test]
    fn all_arcades_together_stay_under_the_rate() {
        let t0 = Instant::now();
        let near = |d: Duration, s: f64| (d.as_secs_f64() - s).abs() < 0.001;
        // answers only: 1 MB, whoever asks -> the next byte after 10 s
        let mut r = Rate::default();
        for _ in 0..20 {
            r.answer(50_000, t0);
        }
        assert!(near(r.answer(1, t0), 10.0));
        // the mempool stream does not queue behind them, keeps to half, and is charged to the answers
        assert!(near(r.pool(100_000, t0), 0.0));
        assert!(near(r.pool(1, t0), 2.0));
        assert!(near(r.answer(1, t0), 11.0));
        // after a pause nothing is saved up
        let later = t0 + Duration::from_secs(60);
        assert!(near(r.answer(100_000, later), 0.0));
        assert!(near(r.answer(1, later), 1.0));
    }

    #[test]
    fn a_full_gone_frame_fits_and_an_oversized_head_is_never_sent() {
        let gone = |n: usize| {
            let ids = vec!["f".repeat(64); n];
            json!({"op": "send", "peer": "f".repeat(64), "h": {"t": "cr", "op": "gone", "net": "btctest", "ids": ids}})
        };
        let b = encode(&gone(GONE_IDS), b"").expect("fits");
        let hl = u16::from_be_bytes([b[4], b[5]]) as usize;
        assert_eq!(serde_json::from_slice::<Value>(&b[6..6 + hl]).unwrap(), gone(GONE_IDS));
        // 1000 Kennungen (Bitcoin-Block, 2026-12-22): Kopf ueber 65.535 Bytes
        assert!(encode(&gone(1000), b"").is_none());
        // ein voller Datenrahmen passt weiter
        assert!(encode(&json!({"op": "send", "peer": "f".repeat(64), "h": {"t": "cr", "op": "a", "id": 1, "seq": 0, "end": true}}), &vec![0; CHUNK]).is_some());
    }

    #[test]
    fn only_node_data_is_served_nothing_of_an_index() {
        for m in ["getblock", "getblockhash", "getblockheader", "getrawmempool", "sendrawtransaction"] {
            assert!(served(m), "{m}");
        }
        for m in ["getrawtransaction", "getaddresscoins", "gettxout", "getspender", "omni_getbalance", "ord_inscription", "ord_held", "mb_owner", "mweb_data",
            "watchaddress", "unwatchaddress", "", "getBlock", "x/../y"] {
            assert!(!served(m), "{m}");
        }
    }

    /// arcnode antwortet mit tiny_http: grosse Antworten (Bloecke) muessen ganz ankommen (2026-12-22: Block 21444 fehlte)
    #[test]
    fn big_answers_of_a_tiny_http_node_arrive_whole() {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let addr = server.server_addr().to_string();
        let big = "ab".repeat(100_000);
        let body = json!([{"id": 0, "result": big, "error": null}, {"id": 1, "result": null, "error": {"code": -5, "message": "Block not found"}}]).to_string();
        let t = std::thread::spawn(move || server.recv().unwrap().respond(tiny_http::Response::from_string(body)).unwrap());
        let a = ask_node(&addr, &[("getblock".into(), json!([])), ("getblock".into(), json!([]))]).unwrap();
        t.join().unwrap();
        assert_eq!(a[0]["r"].as_str().map(str::len), Some(200_000));
        assert_eq!(a[1]["e"], json!([-5, "Block not found"]));
    }

    #[test]
    fn chains_come_from_the_share_list_and_the_nodes_network() {
        // so schreibt sie admin-supervise; kaputte Zeilen fallen weg (Port nicht 127.0.0.1, Gross-/Sonderzeichen, doppelt)
        let text = "kotia\tkot\t127.0.0.1:44884\tKotia\nltctest\tltc\t127.0.0.1:19334\tLitecoin Testnet\n\
                    btcmain\tbtc\t127.0.0.1:8334\t\nbad\tbtc\t0.0.0.0:1\tX\nBad\tbtc\t127.0.0.1:2\tX\n\
                    kotia\tkot\t127.0.0.1:3\tZwei\nneu\tdoge\t127.0.0.1:5\tDoge <b>\n";
        let l = parse_share_list(text);
        let nodes: Vec<&str> = l.iter().map(|e| e.0.as_str()).collect();
        assert_eq!(nodes, vec!["kotia", "ltctest", "btcmain", "neu"]);
        assert_eq!(l[2].3, "btcmain", "no name= in the chain.conf: the chain's name in chaind");
        assert_eq!(l[3].3, "Doge b", "only harmless characters");
        assert_eq!(mesh_net("ltc", "main").as_deref(), Some("ltc"));
        assert_eq!(mesh_net("ltc", "test").as_deref(), Some("ltctest"));
        assert_eq!(mesh_net("btc", "main").as_deref(), Some("btc"));
        assert_eq!(mesh_net("btc", "Test x"), None);
        assert_eq!(mesh_net("pep", "test").as_deref(), Some("test"), "Pepecoin's names in the mesh");
        assert_eq!(mesh_net("pep", "main").as_deref(), Some("main"));
        assert_eq!(mesh_net("arc", "arctest").as_deref(), Some(crate::arc::NET));
        let d = std::env::temp_dir().join(format!("arcnode-on-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert!(!arcnode_on(&d), "not set up");
        std::fs::write(d.join("start"), "").unwrap();
        assert!(arcnode_on(&d));
        std::fs::write(d.join("disabled"), "").unwrap();
        assert!(!arcnode_on(&d), "switched off");
        let _ = std::fs::remove_dir_all(&d);

        let path = std::env::temp_dir().join(format!("chaind-share-{}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        std::env::set_var("ADMIN_CHAIND_SHARE", &path);
        assert!(chains().is_empty(), "no node has said its network yet");
        assert_eq!(waiting().len(), 4);
        {
            let mut k = learned().lock().unwrap();
            k.insert(("kotia".into(), "127.0.0.1:44884".into()), "main".into());
            k.insert(("ltctest".into(), "127.0.0.1:19334".into()), "test".into());
            k.insert(("btcmain".into(), "127.0.0.1:8334".into()), "main".into());
        }
        let c = chains();
        let nets: Vec<&str> = c.iter().map(|c| c.net.as_str()).collect();
        assert_eq!(nets, vec!["kot", "ltctest", "btc"], "order of chains.list");
        assert_eq!(c[1].name, "Litecoin Testnet");
        assert_eq!(c[2].rpc, "127.0.0.1:8334");
        assert_eq!(waiting(), vec![("neu".to_string(), "Doge b".to_string())]);

        // das Wallet nimmt seine eigenen Knoten von hier (2026-12-21): Bitcoin Mainnet ohne festen Eintrag
        assert_eq!(crate::wallets::own_port("btc"), Some("127.0.0.1:8334"));
        assert_eq!(crate::wallets::own_port("ltc"), None, "not in this share list");
        assert!(std::ptr::eq(crate::wallets::params("btc").unwrap(), &arcade_chain::params::BITCOIN_MAIN));
        assert!(!crate::wallets::is_testnet("btc") && crate::wallets::is_testnet("ltctest") && !crate::wallets::is_testnet("kot"));
        assert_eq!(crate::wallets::unit("btc"), "BTC");
        // App-Liste (appnets::name_of): der Name aus chaind, sonst der der leihbaren Kette
        assert_eq!(crate::appnets::name_of("ltctest"), "Litecoin Testnet");
        assert_eq!(crate::appnets::name_of("btc"), "btcmain", "no name= in this chain.conf");
        assert_eq!(crate::appnets::name_of("nope"), "?");
        // Explorer: dieselben eigenen Knoten, die Heimat zuerst
        assert_eq!(crate::wallets::own_nets(), vec![("kot", "127.0.0.1:44884"), ("ltctest", "127.0.0.1:19334"), ("btc", "127.0.0.1:8334")]);
        let cp = crate::wallets::chain_params();
        let got: Vec<(String, String, bool)> = cp["chains"].as_array().unwrap().iter()
            .map(|c| (c["chain"].as_str().unwrap().to_string(), c["source"].as_str().unwrap().to_string(), c["testnet"].as_bool().unwrap())).collect();
        assert_eq!(got, vec![("kot".into(), "own".into(), false), ("ltctest".into(), "own".into(), true), ("btc".into(), "own".into(), false)]);
        assert_eq!(cp["chains"][2]["pkh"], 0);
        assert_eq!(cp["chains"][2]["hrp"], "bc");
        std::env::remove_var("ADMIN_CHAIND_SHARE");
        let _ = std::fs::remove_file(&path);
    }
}

