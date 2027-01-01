//! monos-admin – Einrichtung der Arcade auf monOS.
//!
//! Der Betreiber hat ein Konto, dessen Schluessel nur in seinem Browser liegen (12 Woerter, wie in den
//! Arcade-Wallets). Diese Box kennt davon nur den oeffentlichen Schluessel und die Adresse. Die Heimat ist Kotia
//! (home.rs, MoonBrix; ARCADE seit S5 nur noch geliehen, ohne eigenen Knoten und Ledger). Die Box
//!   * nimmt den Betreiber einmal an (Beweis: Signatur ueber eine Zufallszahl der Box),
//!   * kennt seine Coins und seinen @name aus dem eigenen ARCADE-Ledger,
//!   * baut die unsignierte Claim-Transaktion und sendet nur genau diese, wenn sie signiert zurueckkommt (arcpay.rs),
//!   * nimmt den signierten Besitz-Nachweis (owner.py) an und legt fuer meshd about.json ab.
//!
//! HTTP nur auf 127.0.0.1 (Caddy reicht /admin/api/ nur aus dem LAN weiter). Keine privaten Schluessel, kein
//! Signieren auf der Box.

use std::collections::{HashMap};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;

mod public;
mod appchain;
mod txread;
mod msgs;
mod share;
mod borrow;
mod fees;
mod apps;
mod insc;
mod ledger;
mod explorer;
mod content;
mod r;
mod pagestore;
mod rings;
mod rt;
mod relay;
mod viewer;
mod sendreq;
mod writes;
mod repoask;
mod claim;
mod trade;
mod lent;
mod wallets;
mod omni;
mod ord;
mod oldaddr;
mod ordguard;
mod waiting;
mod pace;
mod arc;
mod appnets;
mod arcpay;
mod arclayer;
mod social;
mod svc;
mod arcblob;
mod arcgit;
mod home;
mod names;
mod chainwatch;
mod swaps;
mod webpush;
mod miner;
mod mbx;
mod mweb;
mod faucet;
mod packs;
mod sites;
use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
use ripemd::Ripemd160;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

// ------------------------------------------------------------------ Heimat und Arcade-Regeln
/// ARCADE-Werte fuer die ARCADE-Bausteine (Ledger, Class B/C, Tausch): home.rs arcade
fn pkh() -> u8 {
    home::arcade().pkh
}
const MARKER: &[u8] = b"arcd"; // config.py MARKER (Class C: OP_RETURN marker || payload)
const ANYDATA: u16 = 200; // payload.py AnyData (Omni-Kopf: version u16 BE, type u16 BE)
const INSC: &[u8] = b"INSC"; // inscriptions.py MAGIC, VERSION 1
const KIND_CLAIM: u8 = 3;
const KIND_TRANSFER: u8 = 4;
/// hoechstens so viele offene Anmelde-Zufallszahlen (je 600 s gueltig; Sicherheits-Fix A-05)
const MAX_NONCES: usize = 20_000;
/// Freigabe fuer das Einrichten eines Betreibers (A-06): Datei im Zustandsordner, root-eigen
const SETUP_OPEN: &str = "setup-open";

/// Host-Kopf der LAN-Seite (A-06, DNS-Rebinding): nur IP-Adressen, localhost und der Name dieses Geraets
/// (auch .fritz.box / .local / .lan), nie ein fremder Domainname
fn lan_host_ok(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    // Port ab: [v6]:port, v4:port, name:port
    let h = if let Some(rest) = h.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(ip, _)| ip.parse::<std::net::Ipv6Addr>().is_ok());
    } else {
        h.rsplit_once(':').filter(|(_, p)| p.bytes().all(|c| c.is_ascii_digit())).map(|(n, _)| n.to_string()).unwrap_or(h)
    };
    if h.parse::<std::net::IpAddr>().is_ok() || h == "localhost" {
        return true;
    }
    let me = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_ascii_lowercase();
    !me.is_empty() && [String::new(), ".fritz.box".into(), ".local".into(), ".lan".into()].iter().any(|s| h == format!("{me}{s}"))
}
const COIN: u64 = 100_000_000;
fn min_fee_per_kb() -> u64 {
    home::arcade().fee_per_kb
}
fn dust() -> u64 {
    home::arcade().dust
}
fn sig_magic() -> &'static str {
    home::home().sig_magic
}
const OWNER_MOST_DAYS: u64 = 400; // owner.py MOST_DAYS
const RESERVED: &[&str] = &[
    "admin", "administrator", "arcade", "dogecoinarcade", "support", "help", "official", "system", "root",
    "moderator", "mod", "staff", "team", "pepecoin", "dogecoin", "null", "none", "anonymous", "me", "you",
];

struct Cfg {
    listen: String,
    state: PathBuf,
    meshd_status: PathBuf,
    release: PathBuf,
}

fn env(k: &str, d: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| d.to_string())
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn log(msg: &str) {
    eprintln!("monos-admin: {msg}");
}

// ------------------------------------------------------------------ Hashes, Adressen, Signaturen
fn sha256(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}
fn dsha(b: &[u8]) -> [u8; 32] {
    sha256(&sha256(b))
}
fn hash160(b: &[u8]) -> [u8; 20] {
    Ripemd160::digest(sha256(b)).into()
}
fn b58check(version: u8, payload: &[u8]) -> String {
    let mut v = vec![version];
    v.extend_from_slice(payload);
    let c = dsha(&v);
    v.extend_from_slice(&c[..4]);
    bs58::encode(v).into_string()
}
fn p2pkh_script(h: &[u8; 20]) -> String {
    format!("76a914{}88ac", hex::encode(h))
}
fn varint(n: usize) -> Vec<u8> {
    if n < 0xfd {
        vec![n as u8]
    } else {
        let mut v = vec![0xfd];
        v.extend_from_slice(&(n as u16).to_le_bytes());
        v
    }
}
/// Core "verifymessage": stimmt die base64-Signatur ueber `message` zur Adresse?
fn verify_message(sig_b64: &str, message: &str, address: &str) -> bool {
    // dieselbe Schluessel-Kennung, gleich in welcher Chain-Schreibweise die Adresse kommt (ein Schluessel, eine Person)
    signer(sig_b64, message).is_some_and(|h| home::key_hash(address) == Some(h))
}

/// Die Kennung (hash160) des Schluessels, der `message` unterschrieben hat
fn signer(sig_b64: &str, message: &str) -> Option<[u8; 20]> {
    let raw = base64::engine::general_purpose::STANDARD.decode(sig_b64.trim()).ok()?;
    if raw.len() != 65 || raw[0] < 27 || raw[0] > 34 {
        return None;
    }
    let head = raw[0] - 27;
    let compressed = head >= 4;
    let mut recid = RecoveryId::from_byte(head & 3)?;
    let mut sig = Signature::from_slice(&raw[1..65]).ok()?;
    if let Some(n) = sig.normalize_s() {
        sig = n;
        recid = RecoveryId::new(!recid.is_y_odd(), recid.is_x_reduced());
    }
    let mut m = varint(sig_magic().len());
    m.extend_from_slice(sig_magic().as_bytes());
    m.extend(varint(message.len()));
    m.extend_from_slice(message.as_bytes());
    let key = VerifyingKey::recover_from_prehash(&dsha(&m), &sig, recid).ok()?;
    Some(hash160(key.to_encoded_point(compressed).as_bytes()))
}

// ------------------------------------------------------------------ @name-Regeln (tags.py)
fn validate_tag(input: &str) -> Result<String, String> {
    let t = input.trim().trim_start_matches('@').to_lowercase();
    if t.len() < 2 {
        return Err("An @name needs at least 2 characters.".into());
    }
    if t.len() > 24 {
        return Err("An @name has at most 24 characters.".into());
    }
    if !t.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
        return Err("Only lowercase letters, digits and _ (no hyphen, no dot).".into());
    }
    if RESERVED.contains(&t.as_str()) {
        return Err(format!("@{t} is reserved (looks official)."));
    }
    Ok(t)
}
/// OP_RETURN-Daten eines Claims: marker || Omni(version 0, type 200) || INSC 1 kind len tag
fn tag_data(tag: &str, kind: u8) -> Vec<u8> {
    let mut d = MARKER.to_vec();
    d.extend_from_slice(&0u16.to_be_bytes());
    d.extend_from_slice(&ANYDATA.to_be_bytes());
    d.extend_from_slice(INSC);
    d.extend_from_slice(&[1, kind, tag.len() as u8]);
    d.extend_from_slice(tag.as_bytes());
    d
}
/// (kind, tag) aus den OP_RETURN-Daten, wenn es ein gueltiger Tag-Eintrag ist
fn parse_tag_data(d: &[u8]) -> Option<(u8, String)> {
    let p = d.strip_prefix(MARKER)?;
    if p.len() < 4 + 7 || u16::from_be_bytes([p[2], p[3]]) != ANYDATA {
        return None;
    }
    let a = &p[4..];
    if &a[..4] != INSC || a[4] != 1 || !(a[5] == KIND_CLAIM || a[5] == KIND_TRANSFER) {
        return None;
    }
    let len = a[6] as usize;
    let raw = a.get(7..7 + len)?;
    let tag = std::str::from_utf8(raw).ok()?;
    match validate_tag(tag) {
        Ok(t) if t == tag => Some((a[5], t)),
        _ => None,
    }
}
/// Daten des ersten Pushes nach OP_RETURN
fn op_return_data(spk: &[u8]) -> Option<Vec<u8>> {
    if spk.first() != Some(&0x6a) || spk.len() < 2 {
        return None;
    }
    let (n, at) = match spk[1] {
        n @ 1..=75 => (n as usize, 2),
        0x4c => (*spk.get(2)? as usize, 3),
        // OP_PUSHDATA2: Kotia leitet OP_RETURN bis 15.000 Byte weiter (App-Index ueber alle Chains, 2026-12-07)
        0x4d => (u16::from_le_bytes(spk.get(2..4)?.try_into().ok()?) as usize, 4),
        _ => return None,
    };
    spk.get(at..at + n).map(|s| s.to_vec())
}

/// Gegenstueck: OP_RETURN mit einem Datenpush. Bis 75 Bytes direkte Laenge, darueber OP_PUSHDATA1 (0x4c) -
/// sonst waere z. B. 0x50 kein Push, sondern OP_RESERVED, und keine Arcade koennte die Daten lesen.
fn op_return_script(d: &[u8]) -> String {
    let mut s = vec![0x6a];
    arcade_arc::script::push(&mut s, d);
    hex::encode(s)
}

// ------------------------------------------------------------------ Zustand
struct App {
    cfg: Cfg,
    admin: Mutex<Value>, // admin.json: operator, name, pending
    nonces: Mutex<HashMap<String, u64>>,
    offers: Mutex<HashMap<String, (String, Value, String)>>, // offer id -> (tag, unsigned tx, Adresse)

}

impl App {
    fn admin_path(&self) -> PathBuf {
        self.cfg.state.join("admin.json")
    }
    fn save_admin(&self, v: &Value) {
        let p = self.admin_path();
        let tmp = p.with_extension("new");
        if std::fs::write(&tmp, serde_json::to_string_pretty(v).unwrap()).is_ok() {
            let _ = std::fs::rename(&tmp, &p);
        }
    }
    fn node_id(&self) -> Option<String> {
        let s = std::fs::read_to_string(&self.cfg.meshd_status).ok()?;
        let v: Value = serde_json::from_str(&s).ok()?;
        v["node_id"].as_str().filter(|x| x.len() == 64).map(String::from)
    }
    fn version(&self) -> String {
        let r = std::fs::read_to_string(&self.cfg.release).unwrap_or_default();
        let v = r.lines().find_map(|l| l.strip_prefix("VERSION=")).unwrap_or("?");
        format!("monOS {v}")
    }
    /// Die Fassung fuer andere Arcades: nur Jahr und Monat (Website-Plan 2026-12-26, K17). Welcher Stand hier genau laeuft, sagt nur der Admin
    fn version_told(&self) -> String {
        month_of(&self.version())
    }
    /// Der Betreiber auf ARCADE (Nutzer 2026-12-19: "Der Admin account soll auf ARCADE bleiben", sonst erkennen andere
    /// Arcades uns nicht als @atlantis): derselbe Schluessel in ARCADE-Form
    fn operator_arc(&self) -> Option<String> {
        let a = self.admin.lock().unwrap()["operator"]["address"].as_str().map(str::to_string)?;
        Some(b58check(home::arcade().pkh, &home::key_hash(&a)?))
    }
    #[allow(dead_code)]
    fn operator_addr(&self) -> Option<String> {
        // in der Form der Heimat (derselbe Schluessel, home.rs): admin.json kann noch die Pepecoin-Testnet-Form haben
        self.admin.lock().unwrap()["operator"]["address"].as_str().map(home::norm)
    }
    /// about.json fuer meshd (op/me-Rahmen): @name nur, wenn er dem Betreiber laut Chain gehoert
    fn write_about(&self) {
        let admin = self.admin.lock().unwrap().clone();
        if admin["operator"]["address"].as_str().is_none() {
            return;
        }
        let p = self.cfg.state.join("about.json");
        // antwortet der Ledger gerade nicht, bleibt der Name, der dort steht
        let tag = match self.operator_arc().map(|a| arcgit::tag_of_address(&a)) {
            Some(Ok(t)) => t.unwrap_or_default(),
            Some(Err(_)) => std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()?["tag"].as_str().map(str::to_string)).unwrap_or_default(),
            None => String::new(),
        };
        let mut about = json!({"tag": tag, "name": admin["name"], "version": self.version_told()});
        if !admin["owner"].is_null() {
            about["owner"] = admin["owner"].clone();
        }
        if let Some(p) = proof_frame(&admin["proof"], self.node_id().as_deref(), about["tag"].as_str().unwrap_or("")) {
            about["proof"] = p;
        }
        let tmp = p.with_extension("new");
        if std::fs::write(&tmp, about.to_string()).is_ok() {
            // meshd (group of this service) reads about.json for op/me; everything else stays 0600 (umask 077)
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o640));
            let _ = std::fs::rename(&tmp, &p);
        }
    }
}


// ------------------------------------------------------------------ HTTP
type Resp = (u16, Value);

fn err(code: u16, msg: impl Into<String>) -> Resp {
    (code, json!({"error": msg.into()}))
}

fn status(app: &App) -> Resp {
    let admin = app.admin.lock().unwrap().clone();
    // der Betreiber und sein @name auf ARCADE (arcgit.rs); die Seite rechnet Adressen in dieser Form ("home")
    let tag = app.operator_arc().and_then(|a| arcgit::tag_of_address(&a).ok().flatten());
    let mut operator = admin["operator"].clone();
    if let Some(a) = app.operator_arc() {
        operator["address"] = json!(a);
    }
    (200, json!({
        "node_id": app.node_id(),
        "version": app.version(),
        "home": home::describe_arcade(),
        "names_height": arcgit::height().unwrap_or(0),
        "names_ready": arcgit::caught_up(),
        "names": names::status(app),
        "operator": operator,
        "name": admin["name"],
        "tag": tag,
        "pending": admin["pending"],
        "owner": admin["owner"],
        "proof": proof_frame(&admin["proof"], app.node_id().as_deref(), tag.as_deref().unwrap_or("")).is_some(),
        "arcade": arc::status(),
    }))
}

fn challenge(app: &App) -> Resp {
    let Some(node) = app.node_id() else { return err(503, "meshd is not running (no node id)") };
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).ok();
    let nonce = hex::encode(b);
    let mut n = app.nonces.lock().unwrap();
    n.retain(|_, t| now() < *t);
    // Sicherheits-Fix 2026-12-21 (A-05): offene Zufallszahlen begrenzt (die Anmeldung kostet nichts)
    if n.len() >= MAX_NONCES {
        return err(503, "too many open sign-ins right now, please try again in a minute");
    }
    n.insert(nonce.clone(), now() + 600);
    (200, json!({"nonce": nonce, "message": format!("monos-admin\n{node}\n{nonce}")}))
}

fn setup(app: &App, b: &Value) -> Resp {
    if !app.admin.lock().unwrap()["operator"].is_null() {
        return err(409, "Diese Arcade hat schon einen Betreiber.");
    }
    // Sicherheits-Fix 2026-12-21 (A-06, Nutzer: Freigabe-Datei): einrichten nur, wenn root per SSH die Datei
    // angelegt hat - eine fremde Webseite im Browser eines LAN-Geraets (DNS-Rebinding) kann das nicht
    let open = app.cfg.state.join(SETUP_OPEN);
    if !std::fs::metadata(&open).is_ok_and(|m| std::os::unix::fs::MetadataExt::uid(&m) == 0) {
        return err(403, &format!("Einrichten ist gesperrt. Zum Freigeben per SSH als root: touch {}", open.display()));
    }
    let (Some(pubkey), Some(address), Some(nonce), Some(sig)) =
        (b["pubkey"].as_str(), b["address"].as_str(), b["nonce"].as_str(), b["sig"].as_str())
    else {
        return err(400, "pubkey, address, nonce, sig fehlen");
    };
    let Ok(pk) = hex::decode(pubkey) else { return err(400, "pubkey ist kein hex") };
    if pk.len() != 33 || home::key_hash(address) != Some(hash160(&pk)) {
        return err(400, "Adresse passt nicht zum Schluessel");
    }
    // der Betreiber in der Form der Heimat (derselbe Schluessel)
    let address = &home::address(&hash160(&pk));
    if app.nonces.lock().unwrap().remove(nonce).is_none() {
        return err(400, "Zufallszahl unbekannt oder abgelaufen, bitte neu laden");
    }
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    if !verify_message(sig, &format!("monos-admin\n{node}\n{nonce}"), address) {
        return err(400, "Signatur passt nicht");
    }
    let mut admin = app.admin.lock().unwrap();
    admin["operator"] = json!({"pubkey": pubkey, "address": address, "since": now()});
    let name = b["name"].as_str().map(clean_name).unwrap_or_default();
    admin["name"] = json!(name);
    app.save_admin(&admin);
    drop(admin);
    app.write_about();
    // die Freigabe gilt genau einmal
    let _ = std::fs::remove_file(&open);
    log(&format!("Betreiber eingerichtet: {address}"));
    (200, json!({"ok": true}))
}

fn clean_name(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(60).collect::<String>().trim().to_string()
}

/// Die Coins eines Kontos auf ARCADE (wallets.rs coins_on: vom eigenen Knoten): {txid, vout, sats, confirmations (1 = im Block), scriptPubKey}
pub(crate) fn utxos(app: &App, addr: &str) -> Result<Vec<Value>, String> {
    let h = home::key_hash(addr).ok_or("P2PKH addresses only")?;
    let arc = b58check(home::arcade().pkh, &h);
    let script = p2pkh_script(&h);
    // nur Coins im Block: was noch wartet, zeigt das Wallet an, ausgegeben wird es nicht (eigenes Wechselgeld: arcpay.rs);
    // und keiner, der gesperrt ist
    Ok(wallets::coins_on(app, arc::NET, &arc)?.into_iter().filter(|c| c["confirmations"].as_u64() != Some(0) && !wallets::blocked(c))
        .map(|c| json!({"txid": c["txid"], "vout": c["vout"], "sats": c["sats"], "confirmations": 1, "scriptPubKey": script}))
        .collect())
}

/// Ist die signierte Transaktion genau das Angebot (dieselben Eingaben, Ausgaben und, wo es eines gibt, Zeitfeld)?
pub(crate) fn is_offered(tx: &Value, got: &(Vec<(String, u32)>, Vec<(u64, String)>, Option<u32>)) -> bool {
    let (ins, outs, time) = got;
    let want_in = tx["inputs"].as_array().cloned().unwrap_or_default();
    let want_out = tx["outputs"].as_array().cloned().unwrap_or_default();
    ins.len() == want_in.len()
        && ins.iter().zip(&want_in).all(|((t, v), w)| w["txid"].as_str() == Some(t.as_str()) && w["vout"].as_u64() == Some(*v as u64))
        && outs.len() == want_out.len()
        && outs.iter().zip(&want_out).all(|((v, s), w)| w["value"].as_u64() == Some(*v) && w["script"].as_str() == Some(s.as_str()))
        && tx["time"].as_u64().map(|t| t as u32) == *time
}

fn balance(app: &App) -> Resp {
    let Some(addr) = app.operator_arc() else { return err(409, "noch kein Betreiber") };
    // das Guthaben des Betreibers auf ARCADE (tARC, geliehen; utxos)
    match utxos(app, &addr) {
        Ok(u) => {
            let conf: u64 = u.iter().map(|x| x["sats"].as_u64().unwrap_or(0)).sum();
            (200, json!({"address": addr, "confirmed": conf, "unconfirmed": 0, "coins": u.len(), "unit": home::arcade().unit}))
        }
        Err(e) => err(502, e),
    }
}

fn name_check(app: &App, q: &str) -> Resp {
    let me = app.operator_arc();
    (200, name_check_for(q, me.as_deref()))
}

/// Ist der @name auf ARCADE frei? `me`: die Adresse, fuer die gefragt wird ("gehoert schon dir")
fn name_check_for(q: &str, me: Option<&str>) -> Value {
    let tag = match validate_tag(q) {
        Ok(t) => t,
        Err(e) => return json!({"ok": false, "reason": e}),
    };
    let wait = || json!({"ok": false, "tag": tag, "free": true, "reason": "name index not ready yet"});
    let Ok(held) = arcgit::tag_holder(&tag) else { return wait() };
    if let Some((by, height)) = held {
        let mine = me.is_some_and(|m| home::key_hash(m).is_some() && home::key_hash(m) == home::key_hash(&by));
        return json!({"ok": mine, "tag": tag, "taken": !mine, "mine": mine, "by": by, "height": height,
            "reason": if mine { "already yours" } else { "taken" }});
    }
    let pending = arcpay::pending_claims(&tag);
    if !pending.is_empty() {
        return json!({"ok": false, "tag": tag, "pending": pending, "reason": "being claimed right now (unconfirmed)"});
    }
    let ready = arcgit::caught_up();
    json!({"ok": ready, "tag": tag, "free": true, "reason": if ready { "available" } else { "name index not ready yet" }})
}

fn claim(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_arc() else { return err(409, "noch kein Betreiber") };
    match build_claim(app, &addr, b["tag"].as_str().unwrap_or("")) {
        Ok(v) => (200, v),
        Err((c, e)) => err(c, e),
    }
}

/// Unsignierte Claim-Transaktion fuer `addr` auf ARCADE: Inputs nur von dieser Adresse (Absender = erster Input)
fn build_claim(app: &App, addr: &str, want: &str) -> Result<Value, (u16, String)> {
    let tag = validate_tag(want).map_err(|e| (400, e))?;
    match arcgit::tag_holder(&tag).map_err(|_| (503, "name index not ready yet".to_string()))? {
        Some((a, _)) if home::key_hash(&a) == home::key_hash(addr) => return Err((409, "already yours".into())),
        Some(_) => return Err((409, "taken".into())),
        None => {}
    }
    if !arcpay::pending_claims(&tag).is_empty() {
        return Err((409, "being claimed right now (unconfirmed)".into()));
    }
    if !arcgit::caught_up() {
        return Err((503, "name index not ready yet".into()));
    }
    // Claim als ARCADE-Transaktion im v1-Format (arcade-ledger tags.rs claim_payload); arcpay setzt "arcd" selbst davor
    let data = tag_data(&tag, KIND_CLAIM);
    let mut v = arcpay::fund_claim(app, addr, &data[MARKER.len()..], &tag)?;
    v["tag"] = json!(tag);
    Ok(v)
}

fn send(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_arc() else { return err(409, "noch kein Betreiber") };
    match send_offer(app, &addr, b) {
        Ok((txid, tag)) => {
            let mut admin = app.admin.lock().unwrap();
            admin["pending"] = json!({"tag": tag, "txid": txid, "at": now()});
            app.save_admin(&admin);
            (200, json!({"txid": txid, "tag": tag}))
        }
        Err((c, e)) => err(c, e),
    }
}

fn fmt_pep(s: u64) -> String {
    format!("{}.{:08}", s / COIN, s % COIN)
}

/// Derselbe Betrag in einem Satz fuer Menschen: ohne Nullen am Ende ("0.004", "5")
fn nice(s: u64) -> String {
    fmt_pep(s).trim_end_matches('0').trim_end_matches('.').to_string()
}


/// Sendet nur genau die fuer `addr` angebotene Transaktion (gleiche Inputs, gleiche Outputs): Kotia (die Heimat)
/// ueber wallets.rs pay_send, ARCADE (bis S5: Inschriften, Swap-Sperren) ueber arcpay.rs
fn send_offer(app: &App, addr: &str, b: &Value) -> Result<(String, String), (u16, String)> {
    let (Some(id), Some(hexs)) = (b["offer"].as_str(), b["hex"].as_str()) else { return Err((400, "offer and hex missing".into())) };
    let Some((tag, tx, owner)) = app.offers.lock().unwrap().get(id).cloned() else { return Err((404, "offer unknown (build it again)".into())) };
    if owner != addr {
        return Err((403, "This offer belongs to another account.".into()));
    }
    if tx["chain"].as_str() == Some(crate::arc::NET) {
        let txid = arcpay::send(&tx, hexs)?;
        app.offers.lock().unwrap().remove(id);
        log(&format!("{tag} auf ARCADE gesendet: {txid}"));
        return Ok((txid, tag));
    }
    let v = wallets::pay_send(app, addr, b).map_err(|e| (400, e))?;
    Ok((v["txid"].as_str().unwrap_or("").to_string(), tag))
}

/// Der Beweis fuer andere Arcades (arcade-v1 handlegate.rs, dort seit 2026-11-13): der Schluessel, dem der @name gehoert,
/// unterschreibt, dass er diesen Knoten betreibt. Ohne ihn geben sie keine Index-Daten heraus. Netz und Adressform wie bei
/// v1 (PEPtest); wer den Namen haelt, prueft der Empfaenger ueber den Schluessel, auf ARCADE wie auf PEPtest
const PROOF_NET: &str = "peptest";
const PROOF_PKH: u8 = 113;

fn proof_words(node: &str, tag: &str) -> String {
    format!("arcade operator\nnode {node}\nhandle @{tag}\nchain {PROOF_NET}")
}

/// "monOS 20261226.0031-f69ce0b+mbfee" -> "monOS 2026.12"; steht dort keine solche Fassung, nur "monOS"
fn month_of(version: &str) -> String {
    let v = version.strip_prefix("monOS ").unwrap_or(version);
    match v.get(..8).filter(|d| d.bytes().all(|b| b.is_ascii_digit())) {
        Some(d) => format!("monOS {}.{}", &d[..4], &d[4..6]),
        None => "monOS".into(),
    }
}

/// Den Beweis fuer meshd, wenn er fuer genau diesen Knoten und diesen @namen unterschrieben ist
fn proof_frame(proof: &Value, node: Option<&str>, tag: &str) -> Option<Value> {
    (!tag.is_empty() && proof["tag"] == tag && node.is_some_and(|n| proof["node"] == n)).then(|| json!({"net": PROOF_NET, "addr": proof["addr"], "sig": proof["sig"]}))
}

fn owner(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_arc() else { return err(409, "noch kein Betreiber") };
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    let (Some(expires), Some(sig)) = (b["expires"].as_u64(), b["sig"].as_str()) else { return err(400, "expires und sig fehlen") };
    if expires <= now() || expires > now() + OWNER_MOST_DAYS * 86400 {
        return err(400, format!("Ablauf muss in der Zukunft liegen, hoechstens {OWNER_MOST_DAYS} Tage"));
    }
    // Netz-Wort der Heimat ("arctest"), signiert mit V1_SIGN_MAGIC (home.rs) wie bei arcade-v1
    let words = format!("arcade-owner\n{}\n{node}\n{addr}\n{expires}", home::arcade().net);
    if !verify_message(sig, &words, &addr) {
        return err(400, "Signatur passt nicht zum Betreiber");
    }
    let proof = match (b["proof_tag"].as_str(), b["proof_sig"].as_str()) {
        (Some(t), Some(s)) => {
            let tag = match validate_tag(t) {
                Ok(t) => t,
                Err(e) => return err(400, e),
            };
            let Some(h) = home::key_hash(&addr) else { return err(409, "noch kein Betreiber") };
            let a = b58check(PROOF_PKH, &h);
            if !verify_message(s, &proof_words(&node, &tag), &a) {
                return err(400, "Unterschrift fuer den Knoten passt nicht zum Betreiber");
            }
            Some(json!({"tag": tag, "node": node, "addr": a, "sig": s}))
        }
        _ => None,
    };
    let mut admin = app.admin.lock().unwrap();
    admin["owner"] = json!({"a": addr, "x": expires, "s": sig});
    if let Some(p) = proof {
        admin["proof"] = p;
    }
    if let Some(n) = b["name"].as_str() {
        admin["name"] = json!(clean_name(n));
    }
    app.save_admin(&admin);
    drop(admin);
    app.write_about();
    log("Besitz-Nachweis gespeichert");
    (200, json!({"ok": true}))
}

/// Was der Betreiber fuer eine Aenderung der Freigaben signiert:
/// "monos-chains\n<Knoten>\n<Zufallszahl>\nshare <net>=1|0 ...\nborrow <net> <net> ...|-\npayto <net>=<Adresse>|- ..."
/// (share/payto in der Reihenfolge von share::chains(), also nur die Chains, die hier laufen, fehlende = 0; borrow: NUR die eingeschalteten Chains, deren Regeln wir haben,
/// nach Namen sortiert, "-" wenn keine. So haengt die Nachricht nicht davon ab, welche Chains die Seite gerade zeigt: die
/// Leihen-Liste entsteht aus den Angeboten und aendert sich, Wunsch Nutzer 2026-11-30).
fn chains_message(node: &str, nonce: &str, share: &serde_json::Map<String, Value>, borrow: &serde_json::Map<String, Value>, payto: &serde_json::Map<String, Value>) -> String {
    let on = |m: &serde_json::Map<String, Value>, k: &str| if m.get(k).and_then(Value::as_bool) == Some(true) { 1 } else { 0 };
    let s: Vec<String> = share::chains().into_iter().map(|c| format!("{}={}", c.net, on(share, &c.net))).collect();
    let mut b: Vec<&str> = borrow::lendable().iter().filter(|l| on(borrow, l.net) == 1).map(|l| l.net).collect();
    b.sort_unstable();
    let b = if b.is_empty() { vec!["-"] } else { b };
    let p: Vec<String> = share::chains().into_iter().map(|c| format!("{}={}", c.net, payto.get(&c.net).and_then(Value::as_str).filter(|a| !a.is_empty()).unwrap_or("-"))).collect();
    format!("monos-chains\n{node}\n{nonce}\nshare {}\nborrow {}\npayto {}", s.join(" "), b.join(" "), p.join(" "))
}

/// Lokaler Zugang zu geliehenen Chains (nur 127.0.0.1, fuer Dienste dieser Box und Tests): POST /<net> mit einem
/// JSON-RPC-Aufruf oder einer Liste davon. Nur fuer freigeschaltete Chains, nur pruefbare Formen (borrow.rs).
fn serve_borrow(listen: String) {
    if !listen.starts_with("127.0.0.1:") {
        log("leihen: Zugang nur auf 127.0.0.1");
        return;
    }
    let Ok(server) = tiny_http::Server::http(&listen) else { return log(&format!("leihen: kann nicht auf {listen} lauschen")) };
    for mut req in server.incoming_requests() {
        let net = req.url().trim_start_matches('/').to_string();
        let mut body = String::new();
        let _ = req.as_reader().take(16 * 1024 * 1024).read_to_string(&mut body);
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let single = !v.is_array();
        let list: Vec<Value> = if single { vec![v] } else { v.as_array().cloned().unwrap_or_default() };
        let calls: Vec<(String, Value)> = list.iter().map(|c| (c["method"].as_str().unwrap_or("").to_string(), c["params"].clone().as_array().cloned().map(Value::Array).unwrap_or(json!([])))).collect();
        let out = match borrow::call(&net, &calls) {
            Ok((peer, answers)) => {
                let rows: Vec<Value> = list.iter().zip(answers).map(|(c, a)| match a.get("r") {
                    Some(r) => json!({"result": r, "error": null, "id": c["id"], "from": &peer[..16]}),
                    None => json!({"result": null, "error": {"code": a["e"][0], "message": a["e"][1]}, "id": c["id"]}),
                }).collect();
                if single { rows[0].clone() } else { Value::Array(rows) }
            }
            Err(e) => json!({"result": null, "error": {"code": -1, "message": e}, "id": list.first().map(|c| c["id"].clone())}),
        };
        let _ = req.respond(tiny_http::Response::from_string(out.to_string()).with_header("Content-Type: application/json".parse::<tiny_http::Header>().unwrap()));
    }
    // Sicherheits-Fix 2026-12-20 (A-03): die Annahme endete: neu starten statt still tot
    log("leihen: Annahme beendet - Prozess endet, admin-supervise startet neu");
    std::process::exit(1);
}

/// Freigaben aendern: nur mit der Signatur des Betreiber-Kontos (aus seinem Browser) ueber eine frische Zufallszahl
fn set_chains(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_addr() else { return err(409, "noch kein Betreiber") };
    let (Some(share), Some(nonce), Some(sig)) = (b["share"].as_object(), b["nonce"].as_str(), b["sig"].as_str()) else {
        return err(400, "share, nonce, sig fehlen");
    };
    if app.nonces.lock().unwrap().remove(nonce).is_none() {
        return err(400, "Zufallszahl unbekannt oder abgelaufen, bitte neu laden");
    }
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    let empty = serde_json::Map::new();
    let borrow = b["borrow"].as_object().unwrap_or(&empty);
    let payto = b["payto"].as_object().unwrap_or(&empty);
    if !verify_message(sig, &chains_message(&node, nonce, share, borrow, payto), &addr) {
        return err(403, "Signatur passt nicht zum Betreiber-Konto");
    }
    if let Err(e) = share::set_settings(app, share, borrow, payto) {
        return err(500, &e);
    }
    log(&format!("Freigaben geaendert: {}", chains_message("-", "-", share, borrow, payto).lines().skip(3).collect::<Vec<_>>().join(" / ")));
    (200, share::status())
}

/// Apps umschalten: wie die Freigaben nur mit der Signatur des Betreiber-Kontos ueber eine frische Zufallszahl
fn set_apps(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_addr() else { return err(409, "noch kein Betreiber") };
    let (Some(list), Some(nonce), Some(sig)) = (b["apps"].as_object(), b["nonce"].as_str(), b["sig"].as_str()) else {
        return err(400, "apps, nonce, sig fehlen");
    };
    if app.nonces.lock().unwrap().remove(nonce).is_none() {
        return err(400, "Zufallszahl unbekannt oder abgelaufen, bitte neu laden");
    }
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    if !verify_message(sig, &apps::message(&node, nonce, list), &addr) {
        return err(403, "Signatur passt nicht zum Betreiber-Konto");
    }
    if let Err(e) = apps::save(app, list) {
        return err(500, &e);
    }
    log(&format!("Apps geaendert: {}", apps::message("-", "-", list).lines().last().unwrap_or("")));
    (200, apps::status(app))
}

/// Miner (miner.rs): an/aus ({on}) oder die Auswahl ({main, merge, coins}), signiert vom Betreiber wie die Apps
fn set_miner(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_addr() else { return err(409, "noch kein Betreiber") };
    let (Some(nonce), Some(sig)) = (b["nonce"].as_str(), b["sig"].as_str()) else {
        return err(400, "on, nonce, sig fehlen");
    };
    let (on, choice) = (b["on"].as_bool(), miner::Choice::read(b));
    if on.is_some() == choice.is_some() {
        return err(400, "entweder on oder main, merge, coins");
    }
    if app.nonces.lock().unwrap().remove(nonce).is_none() {
        return err(400, "Zufallszahl unbekannt oder abgelaufen, bitte neu laden");
    }
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    let text = choice.as_ref().map_or_else(|| miner::message(&node, nonce, on == Some(true)), |c| c.message(&node, nonce));
    if !verify_message(sig, &text, &addr) {
        return err(403, "Signatur passt nicht zum Betreiber-Konto");
    }
    if let Some(c) = choice {
        return match miner::choose(&app.cfg.state, &c) {
            Ok(v) => {
                log(&format!("Miner: {}", c.message("-", "-").lines().skip(3).collect::<Vec<_>>().join(" / ")));
                (200, v)
            }
            Err(e) => err(409, &e),
        };
    }
    let on = on == Some(true);
    match miner::set(&app.cfg.state, on) {
        Ok(v) => {
            log(&format!("Miner {}", if on { "an" } else { "aus" }));
            (200, v)
        }
        Err(e) => err(500, &e),
    }
}

/// Karten-Packs (packs.rs): Preis, Verkauf, Konten oder "noch einmal senden", signiert vom Betreiber wie die Apps
fn set_packs(app: &App, b: &Value) -> Resp {
    let Some(addr) = app.operator_addr() else { return err(409, "noch kein Betreiber") };
    let (Some(line), Some(nonce), Some(sig)) = (packs::line(b), b["nonce"].as_str(), b["sig"].as_str()) else {
        return err(400, "chain, price, who, nonce, sig fehlen");
    };
    if app.nonces.lock().unwrap().remove(nonce).is_none() {
        return err(400, "Zufallszahl unbekannt oder abgelaufen, bitte neu laden");
    }
    let Some(node) = app.node_id() else { return err(503, "meshd laeuft nicht") };
    if !verify_message(sig, &format!("monos-packs\n{node}\n{nonce}\n{line}"), &addr) {
        return err(403, "Signatur passt nicht zum Betreiber-Konto");
    }
    match packs::set(app, b) {
        Ok(v) => (200, v),
        Err(e) => err(400, &e),
    }
}

fn route(app: &App, method: &str, url: &str, body: &Value) -> Resp {
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let path = path.trim_start_matches("/admin/api");
    match (method, path) {
        ("GET", "/status") => status(app),
        ("GET", "/challenge") => challenge(app),
        ("POST", "/setup") => setup(app, body),
        ("GET", "/balance") => balance(app),
        ("GET", "/name") => {
            let q = query.split('&').find_map(|kv| kv.strip_prefix("tag=")).unwrap_or("");
            name_check(app, &q.replace("%40", "@"))
        }
        ("POST", "/claim") => claim(app, body),
        ("POST", "/send") => send(app, body),
        ("POST", "/owner") => owner(app, body),
        ("GET", "/chains") => (200, share::status()),
        ("POST", "/chains") => set_chains(app, body),
        ("GET", "/apps") => (200, apps::status(app)),
        ("POST", "/apps") => set_apps(app, body),
        ("GET", "/miner") => (200, miner::status(&app.cfg.state)),
        ("POST", "/miner") => set_miner(app, body),
        ("GET", "/faucet") => (200, faucet::overview(app)),
        ("GET", "/packs") => (200, packs::overview(app)),
        ("POST", "/packs") => set_packs(app, body),
        _ => err(404, "unbekannt"),
    }
}

fn main() {
    let cfg = Cfg {
        listen: env("ADMIN_LISTEN", "127.0.0.1:8090"),
        state: env("ADMIN_STATE", "/state/arcade").into(),
        meshd_status: env("ADMIN_MESHD", "/run/meshd.json").into(),
        release: env("ADMIN_RELEASE", "/etc/monos-release").into(),
    };
    if std::env::args().nth(1).as_deref() == Some("--selftest") {
        return selftest();
    }
    std::fs::create_dir_all(&cfg.state).ok();
    let admin = std::fs::read_to_string(cfg.state.join("admin.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| json!({"operator": null, "name": "", "pending": null, "owner": null}));
    let app = Arc::new(App { cfg, admin: Mutex::new(admin), nonces: Default::default(), offers: Default::default() });
    // ADMIN_ONLY=share: nur das Teilen (Tests mit eigener meshd-Instanz; keine Indizes)
    appnets::set_state_dir(&app.cfg.state);
    if env("ADMIN_ONLY", "") != "share" {
        app.write_about();
        // App-Index aus den Chains (appnets.rs; welche Apps Nutzer sehen, schaltet der Betreiber: apps.rs)
        let a = app.clone();
        std::thread::spawn(move || appnets::run(a));
        // about.json (meshd op/me) bekommt den @name, sobald der Ledger ihn kennt, und jede Aenderung danach
        let a = app.clone();
        std::thread::spawn(move || {
            let mut last: Option<String> = None;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(30));
                if !arcgit::caught_up() {
                    continue;
                }
                let Ok(tag) = a.operator_arc().map(|x| arcgit::tag_of_address(&x)).transpose() else { continue };
                let tag = tag.flatten().unwrap_or_default();
                if last.as_deref() != Some(tag.as_str()) {
                    a.write_about();
                    log(&format!("about.json: @name {}", if tag.is_empty() { "-".to_string() } else { format!("@{tag}") }));
                    last = Some(tag);
                }
            }
        });
        // Inschriften ausliefern (Sandbox; Caddy: /content/* der Arcade-Seite)
        let a = app.clone();
        let cl = env("ADMIN_CONTENT_LISTEN", "127.0.0.1:8098");
        std::thread::spawn(move || content::serve(a, cl));
    }
    // Teilen der Chain-Knoten mit anderen Arcades (standardmaessig nichts; share.rs)
    let a = app.clone();
    std::thread::spawn(move || share::run(a));
    // ARCADE: den eigenen Knoten (arcnode) beobachten, ob er erreichbar ist und was er warnt (arc.rs)
    std::thread::spawn(arc::run);
    // Atomic Swaps (Testnet): Wachposten fuer Sperren, Secret, Abholen und Refunds (swaps.rs)
    std::thread::spawn(swaps::run);
    std::thread::spawn(pace::run);
    // Swaps auf Pepecoin (geliehen) und Kotia: der Waechter liest die Bloecke selbst (chainwatch.rs)
    for net in chainwatch::NETS {
        std::thread::spawn(move || chainwatch::run(net));
    }
    // Raeume fuer App-Fenster (rt.rs; Caddy: /rt/* der Arcade-Seite)
    let a = app.clone();
    let rl = env("ADMIN_RT_LISTEN", "127.0.0.1:8099");
    if rl != "off" {
        std::thread::spawn(move || rt::serve(a, rl));
    }
    // geliehene Chains fuer Dienste dieser Box (standardmaessig aus; borrow.rs)
    let bl = env("ADMIN_BORROW_LISTEN", "127.0.0.1:8095");
    if bl != "off" {
        std::thread::spawn(move || serve_borrow(bl));
    }
    // Oeffentlicher Teil (Konten der Nutzer), eigener Port; Caddy reicht ihn ins Internet
    let a = app.clone();
    let public_listen = env("ADMIN_PUBLIC_LISTEN", "127.0.0.1:8091");
    if public_listen != "off" {
        std::thread::spawn(move || public::serve(a, public_listen));
    }
    let server = match tiny_http::Server::http(&app.cfg.listen) {
        Ok(s) => s,
        Err(e) => {
            log(&format!("kann nicht auf {} lauschen: {e}", app.cfg.listen));
            std::process::exit(1);
        }
    };
    log(&format!("lauscht auf {}", app.cfg.listen));
    for mut req in server.incoming_requests() {
        let mut body = String::new();
        let _ = req.as_reader().take(64 * 1024).read_to_string(&mut body);
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let host = req.headers().iter().find(|h| h.field.equiv("Host")).map(|h| h.value.as_str().to_string()).unwrap_or_default();
        let (code, v) = if lan_host_ok(&host) {
            route(&app, req.method().as_str(), &req.url().to_string(), &body)
        } else {
            (404, json!({"error": "not here"}))
        };
        let resp = tiny_http::Response::from_string(v.to_string())
            .with_status_code(code)
            .with_header("Content-Type: application/json; charset=utf-8".parse::<tiny_http::Header>().unwrap())
            .with_header("Cache-Control: no-store".parse::<tiny_http::Header>().unwrap());
        let _ = req.respond(resp);
    }
    // Sicherheits-Fix 2026-12-20 (A-03): die Annahme endete (z.B. keine fds mehr): mit Fehler enden, admin-supervise startet neu
    log("Annahme beendet - Prozess endet, admin-supervise startet neu");
    std::process::exit(1);
}

/// Selbsttest gegen die Werte, die Browser-Code und pepecoind bestaetigt haben
fn selftest() {
    let pk = hex::decode("02a7451395735369f2ecdfc829c0f774e88ef1303dfe5b2f04dbaab30a535dfdd6").unwrap();
    // ein alter Besitz-Nachweis (Pepecoin-Testnet-Adresse, derselbe Schluessel; V1_SIGN_MAGIC wie heute)
    let addr = b58check(113, &hash160(&pk));
    assert_eq!(addr, "nZVmfmUtKPmskB9Ds4P9GUJy9eYFqPKHqH");
    let msg = format!("arcade-owner\ntest\n44872a94f3b2ed417c01089d156e31ad4c15888624c56f6c294954b94e8c6cdc\n{addr}\n1800000000");
    let sig = "IJZ1UWHPqyQapX3kfh13ywN0LnwUUKaZaYcAA+wgJvVIbwe/DkqJ92wBCKNAqGydfUebdHF8BWEWOqWigtPN5UA=";
    assert!(verify_message(sig, &msg, &addr));
    assert!(!verify_message(sig, &(msg.clone() + "x"), &addr));
    assert_eq!(hex::encode(tag_data("arcados_box", KIND_CLAIM)), "61726364000000c8494e534301030b61726361646f735f626f78");
    assert_eq!(parse_tag_data(&tag_data("arcados_box", KIND_CLAIM)), Some((KIND_CLAIM, "arcados_box".into())));
    assert!(validate_tag("Admin").is_err() && validate_tag("a-b").is_err() && validate_tag("x").is_err());
    assert_eq!(validate_tag("@LiteWorlds").unwrap(), "liteworlds");
    println!("selftest ok");
}

/// Eine eingeschriebene Inschrift auf der Heimat ARCADE (appnets.rs "arctest")
pub(crate) fn home_inscription(txid: &str) -> Option<insc::Insc> {
    appnets::inscription(txid).filter(|(net, _)| *net == arc::NET).map(|(_, i)| i)
}

#[cfg(test)]
mod proof_tests {
    use super::*;

    /// Text wie arcade-v1 handlegate.rs words(); er geht nur fuer den Knoten und den Namen hinaus, fuer die er gilt
    #[test]
    fn the_operator_proof_is_for_this_node_and_name_only() {
        assert_eq!(proof_words("ab12", "atlantis"), "arcade operator\nnode ab12\nhandle @atlantis\nchain peptest");
        let p = json!({"tag": "atlantis", "node": "ab12", "addr": "nX", "sig": "s"});
        assert_eq!(proof_frame(&p, Some("ab12"), "atlantis"), Some(json!({"net": "peptest", "addr": "nX", "sig": "s"})));
        assert!(proof_frame(&p, Some("cd34"), "atlantis").is_none());
        assert!(proof_frame(&p, None, "atlantis").is_none());
        assert!(proof_frame(&p, Some("ab12"), "other").is_none());
        assert!(proof_frame(&Value::Null, Some("ab12"), "").is_none());
    }

    #[test]
    fn other_arcades_learn_only_the_month_of_the_version() {
        assert_eq!(month_of("monOS 20261226.0031-f69ce0b+mbfee"), "monOS 2026.12");
        assert_eq!(month_of("monOS 20270103.1200-abc"), "monOS 2027.01");
        for v in ["monOS ?", "monOS dev-build", "monOS 2026", "", "monOS "] {
            assert_eq!(month_of(v), "monOS", "{v}");
        }
    }
}

#[cfg(test)]
mod offer_tests {
    use super::*;

    /// Eine Kotia-Transaktion (mit Zeitfeld) ist nur dann das Angebot, wenn Eingaben, Ausgaben UND Zeit stimmen
    #[test]
    fn a_signed_kotia_tx_must_be_exactly_the_offer() {
        let p = &arcade_chain::params::KOTIA_MAIN;
        // version 1, time, 1 Eingabe (leere Signatur), 1 Ausgabe, locktime
        let mut raw = Vec::new();
        raw.extend(1u32.to_le_bytes());
        raw.extend(1_765_000_000u32.to_le_bytes());
        raw.push(1);
        raw.extend([0x11u8; 32]);
        raw.extend(2u32.to_le_bytes());
        raw.push(0);
        raw.extend(0xffff_ffffu32.to_le_bytes());
        raw.push(1);
        raw.extend(5_000_000u64.to_le_bytes());
        raw.push(3);
        raw.extend([0x6a, 0x01, 0x00]);
        raw.extend(0u32.to_le_bytes());
        let t = arcade_chain::Tx::parse_with(&raw, &p.format).unwrap();
        assert_eq!(t.time, Some(1_765_000_000));
        let got = (t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect::<Vec<_>>(),
            t.outputs.iter().map(|o| (o.value, hex::encode(&o.script_pubkey))).collect::<Vec<_>>(), t.time);
        let offer = json!({"inputs": [{"txid": "11".repeat(32), "vout": 2}], "outputs": [{"value": 5_000_000u64, "script": "6a0100"}], "time": 1_765_000_000u64});
        assert!(is_offered(&offer, &got));
        let mut later = offer.clone();
        later["time"] = json!(1_765_000_001u64);
        assert!(!is_offered(&later, &got));
        let mut more = offer.clone();
        more["outputs"][0]["value"] = json!(5_000_001u64);
        assert!(!is_offered(&more, &got));
        let mut no_time = offer;
        no_time.as_object_mut().unwrap().remove("time");
        assert!(!is_offered(&no_time, &got));
    }
}

/// Bis wohin der Inschriften-Index der Heimat gelesen hat
pub(crate) fn home_index_height() -> u32 {
    appnets::height(arc::NET)
}

#[cfg(test)]
mod lan_host_tests {
    use super::*;

    /// A-06: die LAN-Seite nimmt nur IP-Adressen, localhost und den eigenen Geraetenamen an (gegen DNS-Rebinding)
    #[test]
    fn lan_admin_takes_only_ips_and_its_own_name() {
        assert!(lan_host_ok("192.168.178.24"));
        assert!(lan_host_ok("192.168.178.24:80"));
        assert!(lan_host_ok("[fe80::1]:80"));
        assert!(lan_host_ok("[2003:d0:af2b:c900::24]"));
        assert!(lan_host_ok("127.0.0.1:8090"));
        assert!(lan_host_ok("localhost"));
        let me = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_string();
        if !me.is_empty() {
            assert!(lan_host_ok(&me));
            assert!(lan_host_ok(&format!("{me}.fritz.box:80")));
            assert!(!lan_host_ok(&format!("{me}.evil.example")));
        }
        assert!(!lan_host_ok("rebind.attacker.example"));
        assert!(!lan_host_ok("192.168.178.24.attacker.example"));
        assert!(!lan_host_ok(""));
        assert!(!lan_host_ok("[not-an-ip]"));
    }
}
