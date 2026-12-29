//! Einen Gewinn abholen (Plan v1-apps-ledger Schritt 5, arcade-v1 arcaded prizesvc.rs und arcade-wallet legs.rs).
//!
//! Ein Topf traegt fuer jedes Los zwei Unterschriften seines Schluessels, verschlossen mit dem Losungswort der Seite: sie
//! geben das Stueck und eine Muenze her, wenn der Topf seine Zahlung bekommt. Wer abholt, legt den Preis und die Gebuehr
//! dazu (oder der Topf zahlt selbst). Hat der Topf einen Schiedsrichter, unterschreibt auch der: er spielt den Lauf der
//! Seite nach und zeichnet nur, wenn er stimmt.
//!
//! plan: Los suchen, Unterschriften pruefen, Transaktion bauen -> das Fenster zeigt eine Karte. send: der Browser hat
//! nur die Coins des Nutzers signiert; hier kommen die Unterschriften von Topf und Schiedsrichter dazu, dann geht genau
//! diese Transaktion hinaus. Die Box hat keine Schluessel; Losungswort und Lauf bleiben im RAM, bis abgeholt ist.
//!
//! Der Schiedsrichter ist eine andere Arcade: die, die der Topf nennt, sonst die aus <state>/referee.json
//! {"url", "pubkey"}, wenn ihr Schluessel der des Topfs ist. Gefragt wird nur per https an oeffentliche Adressen.

use std::collections::HashMap;
use std::io::Write;
use std::net::{IpAddr, ToSocketAddrs};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use aes_gcm::aead::{Aead, KeyInit};
use serde_json::{json, Value};

use crate::{ledger, now, App, MARKER};

type Out = Result<Value, (u16, String)>;

/// v1 claims.rs: 0.01 je 1000 Bytes, und die kleinste Ausgabe; beides steckt in den Unterschriften des Topfs
const FEE_PER_KB: u64 = 1_000_000;
const DUST: u64 = 1_000_000;
/// Zahlt der Topf, dann so viel (Gebuehr und die kleinste Ausgabe an den Gewinner)
const POOL_PAYS: u64 = 2 * DUST;
const ALL: u32 = 1;
const SINGLE_ANYONECANPAY: u32 = 0x83;
const KEEP_FOR: u64 = 1800;
const MAX_OPEN: usize = 500;
/// Der Lauf, den der Schiedsrichter nachspielt
const MAX_REPLAY: usize = 512 * 1024;
const MAX_ANSWER: usize = 64 * 1024;

pub struct Who<'a> {
    pub account: &'a str,
    /// auf der Kette der App
    pub address: &'a str,
    pub net: &'static str,
    pub page: &'a str,
}

// ------------------------------------------------------------------ die Transaktion

#[derive(Clone, Default)]
struct Tx {
    /// (txid wie angezeigt, Ausgabe)
    ins: Vec<(String, u32)>,
    /// (Betrag, Skript)
    outs: Vec<(u64, Vec<u8>)>,
}

impl Tx {
    fn bytes(&self, sigs: &[Vec<u8>]) -> Vec<u8> {
        let ins: Vec<_> = self.ins.iter().enumerate().map(|(n, i)| (i, sigs.get(n).map_or(&[][..], |s| s))).collect();
        write_tx(&ins, &self.outs.iter().collect::<Vec<_>>())
    }

    /// Was Eingabe `n` unterschreibt, wenn ihr Coin auf `code` steht
    fn sighash(&self, n: usize, code: &[u8], kind: u32) -> [u8; 32] {
        let nothing = (u64::MAX, Vec::new());
        let raw = if kind == ALL {
            let ins: Vec<_> = self.ins.iter().enumerate().map(|(i, x)| (x, if i == n { code } else { &[][..] })).collect();
            write_tx(&ins, &self.outs.iter().collect::<Vec<_>>())
        } else {
            let outs: Vec<_> = (0..n).map(|_| &nothing).chain(self.outs.get(n)).collect();
            write_tx(&[(&self.ins[n], code)], &outs)
        };
        crate::dsha(&[raw, kind.to_le_bytes().to_vec()].concat())
    }
}

fn write_tx(ins: &[(&(String, u32), &[u8])], outs: &[&(u64, Vec<u8>)]) -> Vec<u8> {
    let mut r = 1u32.to_le_bytes().to_vec();
    r.extend(crate::varint(ins.len()));
    for ((txid, vout), sig) in ins {
        r.extend(hex::decode(txid).unwrap_or_default().iter().rev());
        r.extend(vout.to_le_bytes());
        r.extend(crate::varint(sig.len()));
        r.extend_from_slice(sig);
        r.extend(u32::MAX.to_le_bytes());
    }
    r.extend(crate::varint(outs.len()));
    for (value, script) in outs {
        r.extend(value.to_le_bytes());
        r.extend(crate::varint(script.len()));
        r.extend_from_slice(script);
    }
    r.extend(0u32.to_le_bytes());
    r
}

/// `sig` (DER, dann die Art) von `key` ueber `digest`?
fn signed(key: &[u8], sig: &[u8], digest: &[u8; 32], kind: u32) -> bool {
    use k256::ecdsa::{signature::hazmat::PrehashVerifier, Signature, VerifyingKey};
    let Some((&k, der)) = sig.split_last() else { return false };
    let (Ok(s), Ok(vk)) = (Signature::from_der(der), VerifyingKey::from_sec1_bytes(key)) else { return false };
    k as u32 == kind && vk.verify_prehash(digest, &s.normalize_s().unwrap_or(s)).is_ok()
}

fn pushes(parts: &[&[u8]]) -> Vec<u8> {
    let mut s = Vec::new();
    for p in parts {
        arcade_arc::script::push(&mut s, p);
    }
    s
}

/// v1 legs.rs price: 10 + 148 je Eingabe + Ausgaben, hoechstens 20 Bytes je Unterschriftspruefung; dazu die kleinste
/// Ausgabe fuer jede, die darunter liegt. `per_kb`: der Satz; den eigenen Anteil waehlt der Nutzer (Nutzer 2026-12-26)
fn price(inputs: usize, outs: &[(u64, Vec<u8>)], change: bool, per_kb: u64) -> u64 {
    let (mut raw, mut checks) = (10 + 148 * inputs, 0);
    for (_, s) in outs {
        raw += 8 + crate::varint(s.len()).len() + s.len();
        checks += usize::from(s.len() == 25 && s.starts_with(&[0x76, 0xa9]));
    }
    if change {
        raw += 34;
        checks += 1;
    }
    let small = outs.iter().filter(|(v, s)| s.first() != Some(&0x6a) && *v > 0 && *v < DUST).count() as u64;
    (raw.max(checks * 20) as u64 * per_kb).div_ceil(1000) + small * DUST
}

/// Was der Verkaeufer fuer die fertige Transaktion zuruecklegt (v1 swap_fee): drei Eingaben, zwei P2PKH, die Daten
fn swap_fee(data: &[u8]) -> u64 {
    let p2pkh = [&[0x76, 0xa9, 20][..], &[0; 20], &[0x88, 0xac]].concat();
    price(3, &[(0, p2pkh.clone()), (0, p2pkh), (0, data.to_vec())], false, FEE_PER_KB)
}

/// Ein Los, wie der Schluessel des Topfs es unterschrieben hat
struct Lot {
    tx: Tx,
    /// worueber er unterschreibt: das Skript des Topfs, mit Schiedsrichter dessen Einloese-Skript
    code: Vec<u8>,
    pool: Vec<u8>,
    /// aus der Zahlung an den Topf zurueckgelegt; der Abholer gibt es ihm zurueck
    reserve: u64,
    pool_pays: bool,
}

fn lot(p: &Value, n: u64, pool: Vec<u8>) -> Result<Lot, String> {
    let int = |k: &str| p[k].as_u64();
    let (fund, first, each) = (p["fund"].as_str().filter(|f| f.len() == 64).ok_or("bad pool")?, int("first").ok_or("bad pool")?, int("each").ok_or("bad pool")?);
    let price = int("price").unwrap_or(0);
    let pool_pays = p["fee"] == "pool";
    let out = |k: u64| first.checked_add(2 * n + k).and_then(|v| u32::try_from(v).ok()).ok_or("no such lot in that pool");
    let data = if p["kind"] == "nft" {
        let piece = hex::decode(p["pieces"][n as usize].as_str().unwrap_or("")).ok().filter(|b| b.len() == 32).ok_or("bad piece")?;
        let head = [MARKER, &[0, 0, 0, 200], b"INSC"].concat();
        if pool_pays { [&head[..], &[1, 2], &piece].concat() } else { [&head[..], &[1, 5, 1], &piece, &[3], &price.to_be_bytes()].concat() }
    } else {
        let (pid, units) = (int("property_id").and_then(|v| u32::try_from(v).ok()).ok_or("bad pool")?, int("lot").ok_or("bad pool")?);
        [MARKER, &[0, 0, 0, 0], &pid.to_be_bytes(), &units.to_be_bytes()].concat()
    };
    let mut opret = vec![0x6a];
    arcade_arc::script::push(&mut opret, &data);
    let reserve = if pool_pays { 0 } else { swap_fee(&opret) };
    let back = each.checked_mul(2).and_then(|v| v.checked_add(price)).and_then(|v| v.checked_sub(if pool_pays { POOL_PAYS } else { reserve })).ok_or("the lot does not cover its fee")?;
    let code = match p["redeem"].as_str().filter(|r| !r.is_empty()) {
        Some(r) => hex::decode(r).map_err(|_| "bad redeem script")?,
        None => pool.clone(),
    };
    Ok(Lot { tx: Tx { ins: vec![(fund.into(), out(0)?), (fund.into(), out(1)?)], outs: vec![(0, opret), (back, pool.clone())] }, code, pool, reserve, pool_pays })
}

/// Die Unterschriften aller Lose, mit dem Losungswort geoeffnet: AES-256-GCM, erst 12 Bytes Zaehler; darin jede
/// Unterschrift hinter ihrem Laengen-Byte
fn open_lots(content: &[u8], phrase: &str) -> Result<Vec<Vec<u8>>, String> {
    if content.len() < 12 + 16 {
        return Err("that pool carries no lots".into());
    }
    let key = crate::sha256(format!("arcade prize pool v1\n{}", phrase.trim()).as_bytes());
    let plain = aes_gcm::Aes256Gcm::new_from_slice(&key).map_err(|e| e.to_string())?
        .decrypt(&aes_gcm::Nonce::from(<[u8; 12]>::try_from(&content[..12]).map_err(|_| "bad pool")?), &content[12..]).map_err(|_| "that is not this prize's phrase")?;
    let (mut out, mut i) = (Vec::new(), 0);
    while i < plain.len() {
        let l = plain[i] as usize;
        out.push(plain.get(i + 1..i + 1 + l).ok_or("the lots are cut short")?.to_vec());
        i += 1 + l;
    }
    Ok(out)
}

/// Das Los mit dem, was der Abholer dazulegt: (Transaktion, seine Coins ab Eingabe 2, Gebuehr, welche Ausgabe das
/// Wechselgeld ist)
fn complete(l: &Lot, kind_token: bool, price_: u64, me: &[u8], coins: &[(String, u32, u64)]) -> Result<(Tx, Vec<u64>, u64, Option<usize>), String> {
    let mut tx = l.tx.clone();
    if l.pool_pays {
        tx.outs.push((DUST, me.to_vec()));
        return Ok((tx, vec![], POOL_PAYS - DUST, None));
    }
    tx.outs.push((l.reserve, l.pool.clone()));
    if kind_token {
        tx.outs.push((DUST, me.to_vec()));
    }
    let need = price_ + if kind_token { DUST } else { 0 };
    let fee = |ins: usize, outs: &[(u64, Vec<u8>)], change: bool| price(ins, outs, change, crate::arcpay::per_kb(FEE_PER_KB));
    let mut coins: Vec<_> = coins.iter().collect();
    coins.sort_by_key(|c| c.2);
    let (mut mine, mut have) = (Vec::new(), 0u64);
    for c in coins {
        tx.ins.push((c.0.clone(), c.1));
        mine.push(c.2);
        have += c.2;
        if have >= need + fee(tx.ins.len(), &tx.outs, true) {
            break;
        }
    }
    let (with, without) = (fee(tx.ins.len(), &tx.outs, true), fee(tx.ins.len(), &tx.outs, false));
    if have < need + without || mine.is_empty() {
        return Err(format!("not enough coins to claim it: it needs about {}", crate::nice(need + fee(tx.ins.len().max(3), &tx.outs, false))));
    }
    let left = have.saturating_sub(need + with);
    if left >= DUST {
        tx.outs.push((left, me.to_vec()));
        let n = tx.outs.len() - 1;
        return Ok((tx, mine, with, Some(n)));
    }
    Ok((tx, mine, have - need, None))
}

// ------------------------------------------------------------------ Schiedsrichter

/// Nur Adressen im Internet: nie diese Box, das Heimnetz oder ein anderes privates Netz
fn public_ip(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            !(v.is_private() || v.is_loopback() || v.is_link_local() || v.is_broadcast() || v.is_documentation() || v.is_unspecified() || v.is_multicast()
                || o[0] == 0 || o[0] >= 240 || (o[0] == 100 && (64..128).contains(&o[1])) || (o[0] == 198 && (18..20).contains(&o[1])) || (o[0] == 192 && o[1] == 0 && o[2] == 0))
        }
        // nur weltweit gueltige Adressen, ohne die mit einer IPv4-Adresse darin (6to4, Teredo, NAT64 liegen ausserhalb oder darunter)
        IpAddr::V6(v) => (v.segments()[0] & 0xe000) == 0x2000 && v.segments()[0] != 0x2002 && !(v.segments()[0] == 0x2001 && v.segments()[1] < 0x0200) && !(v.segments()[0] == 0x2001 && v.segments()[1] == 0x0db8),
    }
}

/// "https://host[:port][/weg]" -> (Host, Port, Adresse ohne Schraegstrich am Ende)
fn parse_url(url: &str) -> Result<(String, u16, String), String> {
    let bad = || "a referee's address is https://<name>".to_string();
    let url = url.trim().trim_end_matches('/');
    let rest = url.strip_prefix("https://").ok_or_else(bad)?;
    let (at, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (host, port) = match at.split_once(':') { Some((h, p)) => (h, p.parse().map_err(|_| bad())?), None => (at, 443) };
    let plain = |s: &str, more: &[u8]| s.bytes().all(|b| b.is_ascii_alphanumeric() || more.contains(&b));
    if host.is_empty() || !host.contains('.') || !plain(host, b".-") || !plain(path, b"-_./") || url.len() > 200 {
        return Err(bad());
    }
    Ok((host.to_ascii_lowercase(), port, url.to_string()))
}

/// Eine Frage an eine andere Arcade: ohne Weiterleitung, an genau die eben geprueften Adressen
fn ask(url: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
    let (host, port, url) = parse_url(url)?;
    let gone = |e: String| format!("the referee did not answer; try again later ({e})");
    let ips: Vec<IpAddr> = (host.as_str(), port).to_socket_addrs().map_err(|e| gone(e.to_string()))?.map(|a| a.ip()).collect();
    if ips.is_empty() || !ips.iter().all(public_ip) {
        return Err("that referee's address is not on the internet".into());
    }
    let list = ips.iter().map(|i| if i.is_ipv6() { format!("[{i}]") } else { i.to_string() }).collect::<Vec<_>>().join(",");
    let mut c = Command::new("curl");
    c.args(["-sS", "--proto", "=https", "--noproxy", "*", "--max-time", "30", "--connect-timeout", "10", "--max-filesize", &MAX_ANSWER.to_string(), "-w", "\n%{http_code}"])
        .arg("--resolve").arg(format!("{host}:{port}:{list}"));
    if body.is_some() {
        c.args(["-X", "POST", "-H", "Content-Type: application/json", "--data-binary", "@-"]);
    }
    let mut child = c.arg("--url").arg(format!("{url}{path}")).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| gone(e.to_string()))?;
    if let Some(mut i) = child.stdin.take() {
        if let Some(b) = body {
            i.write_all(b.to_string().as_bytes()).map_err(|e| gone(e.to_string()))?;
        }
    }
    let out = child.wait_with_output().map_err(|e| gone(e.to_string()))?;
    let text = String::from_utf8_lossy(&out.stdout);
    let (text, code) = text.rsplit_once('\n').ok_or_else(|| gone("no answer".into()))?;
    if !out.status.success() || code == "000" {
        return Err(gone(format!("curl {}", out.status.code().unwrap_or(-1))));
    }
    let v: Value = serde_json::from_str(text).map_err(|_| "the referee's answer is not readable")?;
    if code == "200" {
        return Ok(v);
    }
    let why = v["detail"].as_str().or(v["error"].as_str()).unwrap_or("the referee refused");
    Err(why.chars().filter(|c| !c.is_control()).take(300).collect())
}

/// Der Schluessel, mit dem eine Arcade als Schiedsrichter antwortet (10 Minuten gemerkt)
fn key_at(url: &str) -> Result<String, String> {
    static KEYS: Mutex<Vec<(String, String, Instant)>> = Mutex::new(Vec::new());
    KEYS.lock().unwrap().retain(|k| k.2.elapsed() < Duration::from_secs(600));
    if let Some(k) = KEYS.lock().unwrap().iter().find(|k| k.0 == url) {
        return Ok(k.1.clone());
    }
    let k = ask(url, "/r/referee", None)?["pubkey"].as_str().ok_or("that is no referee")?.to_lowercase();
    KEYS.lock().unwrap().push((url.into(), k.clone(), Instant::now()));
    Ok(k)
}

/// Der Schiedsrichter, den der Betreiber dieser Arcade eingetragen hat: (Adresse, Schluessel)
fn setting(app: &App) -> Option<(String, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(app.cfg.state.join("referee.json")).ok()?).ok()?;
    Some((v["url"].as_str()?.trim_end_matches('/').to_string(), v["pubkey"].as_str()?.to_lowercase()))
}

/// Wo der Schiedsrichter eines Topfs zu erreichen ist (v1 referee_url)
fn referee_of(app: &App, p: &Value) -> Result<String, String> {
    let want = p["referee_pubkey"].as_str().unwrap_or("-");
    let named = p["referee"]["node"].as_str().unwrap_or("").trim_end_matches('/');
    if !named.is_empty() {
        return if key_at(named)? == want { Ok(named.into()) } else { Err("the arcade this prize names as its referee answers with another key".into()) };
    }
    setting(app).filter(|s| s.1 == want).map(|s| s.0)
        .ok_or("this prize's referee is the arcade it was made on, and this arcade has no address for it: its operator can name it".into())
}

/// Der Startwert fuer einen Lauf, von dem Schiedsrichter, der ihn spaeter nachspielt: {seed, expires[, pools]}
fn seed(app: &App, w: &Who, m: &Value) -> Out {
    let e = |e: String| (400, e);
    let given = |k: &str| m[k].as_str().filter(|s| !s.is_empty());
    let (url, mut body) = if let Some(judge) = given("judge") {
        let url = given("referee").map(String::from).or_else(|| setting(app).map(|s| s.0))
            .ok_or((400, "name the referee to score this run: this arcade is no referee, and its operator has named none".to_string()))?;
        (url, json!({"judge": judge}))
    } else {
        let game = m["game"] == true || m["pool"] == "*";
        let mut q = json!({"page": w.page, "game": game});
        if let Some(p) = given("pool").filter(|_| !game) {
            q["pool"] = json!(p);
        }
        let p = ledger::plan(w.net, "claim", w.address, &q).map_err(e)?;
        if p["referee"].is_null() {
            return Err((400, "this pool has no referee".into()));
        }
        let mut b = json!({"pool": p["txid"]});
        if game {
            b["game"] = json!(w.page);
            if m["session"] == true {
                b["session"] = json!(true);
            }
        }
        (referee_of(app, &p).map_err(e)?, b)
    };
    body["chain"] = json!(chain_word(w.net));
    body["address"] = json!(w.address);
    let got = ask(&url, "/r/referee/seed", Some(&body)).map_err(e)?;
    let s = got["seed"].as_str().filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())).ok_or((502, "the referee gave no seed".to_string()))?;
    let mut out = json!({"seed": s, "expires": got["expires"]});
    if !got["pools"].is_null() {
        out["pools"] = got["pools"].clone();
    }
    Ok(out)
}

/// Wie arcade-v1 die Kette nennt
fn chain_word(net: &str) -> &str {
    if net == "test" { "peptest" } else { net }
}

// ------------------------------------------------------------------ abholen

/// Ein geplanter Gewinn, bis das Fenster antwortet
#[derive(Clone)]
struct Open {
    account: String,
    address: String,
    net: &'static str,
    page: String,
    pool: String,
    lot: u64,
    code: Vec<u8>,
    key: Vec<u8>,
    sigs: [Vec<u8>; 2],
    tx: Tx,
    offer: Value,
    replay: Value,
    what: String,
    at: u64,
}

fn with<R>(f: impl FnOnce(&mut HashMap<String, Open>) -> R) -> R {
    static O: Mutex<Option<HashMap<String, Open>>> = Mutex::new(None);
    let mut g = O.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    let t = now();
    m.retain(|_, o| t.saturating_sub(o.at) <= KEEP_FOR);
    f(m)
}

pub fn api(app: &App, w: &Who, op: &str, b: &Value) -> Out {
    match op {
        "seed" => seed(app, w, b),
        "plan" => plan(app, w, b),
        "send" => send(app, w, b),
        _ => Err((404, "unknown".into())),
    }
}

fn plan(app: &App, w: &Who, b: &Value) -> Out {
    let e = |e: String| (400, e);
    let no = |e: &str| (400, e.to_string());
    let mut q = json!({"page": w.page});
    if b["pool"].is_string() {
        q["pool"] = b["pool"].clone();
    }
    let p = ledger::plan(w.net, "claim", w.address, &q).map_err(e)?;
    if let Some(why) = p["why"].as_str().filter(|x| !x.is_empty()) {
        return Err(no(why));
    }
    let secret = b["secret"].as_str().unwrap_or("").trim();
    if p["claim_hash"].as_str() != Some(hex::encode(crate::sha256(secret.as_bytes())).as_str()) {
        return Err(no(if secret.is_empty() { "this prize opens only with its phrase" } else { "that is not this prize's phrase" }));
    }
    let free: Vec<u64> = p["free"].as_array().into_iter().flatten().filter_map(|n| n.as_u64()).collect();
    if free.is_empty() {
        return Err(no("this page has nothing left to pay out"));
    }
    let n = match b["lot"].as_u64() {
        Some(n) if free.contains(&n) => n,
        Some(_) => return Err(no("that lot is taken")),
        None => {
            let mut r = [0u8; 8];
            getrandom::getrandom(&mut r).ok();
            free[(u64::from_le_bytes(r) % free.len() as u64) as usize]
        }
    };
    let mut replay = Value::Null;
    if !p["referee"].is_null() {
        if !b["replay"].is_object() {
            return Err(no("this prize pays only for a run its referee checks: send the run with the claim"));
        }
        replay = json!({"seed": b["replay"]["seed"].as_str().unwrap_or(""), "inputs": b["replay"]["inputs"]});
        if replay.to_string().len() > MAX_REPLAY {
            return Err(no("that run is too long to be checked"));
        }
        // ist er nicht zu erreichen, braucht niemand die Karte
        referee_of(app, &p).map_err(e)?;
    }
    let pool = p["txid"].as_str().unwrap_or("").to_string();
    let sigs = open_lots(&crate::content::get(app, &pool)?.1, secret).map_err(e)?;
    let at = |k: u64| sigs.get((2 * n + k) as usize).cloned().ok_or(no("that lot was never signed"));
    let sigs = [at(0)?, at(1)?];
    let params = crate::wallets::params(w.net).ok_or(no("this chain is not here"))?;
    let script = |a: &str| crate::wallets::script_to(params, a).and_then(|s| hex::decode(s).map_err(|e| e.to_string())).map_err(e);
    let l = lot(&p, n, script(p["pool"].as_str().unwrap_or(""))?).map_err(e)?;
    let key = hex::decode(p["pubkey"].as_str().unwrap_or("")).unwrap_or_default();
    if !(0..2).all(|i| signed(&key, &sigs[i], &l.tx.sighash(i, &l.code, SINGLE_ANYONECANPAY), SINGLE_ANYONECANPAY)) {
        return Err(no("the lot's signatures do not hold (a wrong phrase, or a pool not made this way)"));
    }
    let me = script(w.address)?;
    let coins = if l.pool_pays { vec![] } else { coins(app, w)? };
    let price = p["price"].as_u64().unwrap_or(0);
    let (tx, mine, fee, change) = complete(&l, p["kind"] != "nft", price, &me, &coins).map_err(e)?;
    let mine_hex = hex::encode(&me);
    let offer = json!({"version": 1, "locktime": 0, "chain": w.net, "fee": fee, "claim": null, "change": change,
        "inputs": tx.ins.iter().enumerate().map(|(i, c)| json!({"txid": c.0, "vout": c.1, "script": if i < 2 { hex::encode(&l.pool) } else { mine_hex.clone() },
            "amount": if i < 2 { p["each"].as_u64().unwrap_or(0) } else { mine[i - 2] }})).collect::<Vec<_>>(),
        "outputs": tx.outs.iter().map(|o| json!({"value": o.0, "script": hex::encode(&o.1)})).collect::<Vec<_>>()});
    let what = p["what"].as_str().unwrap_or("a prize").to_string();
    // was danach weniger da ist: die eigenen Coins ohne das, was an die eigene Adresse zurueckgeht
    let back: u64 = tx.outs.iter().filter(|o| o.1 == me).map(|o| o.0).sum();
    let total = mine.iter().sum::<u64>().saturating_sub(back);
    let id = crate::sendreq::new_id();
    let out = json!({"id": id, "pool": pool, "number": p["number"], "lot": n, "what": what, "price": price, "fee": fee, "total": total,
        "pool_pays": l.pool_pays, "refereed": !p["referee"].is_null(), "creator": p["creator"], "creator_tag": p["creator_tag"], "name": p["name"],
        "sign": !mine.is_empty(), "tx": offer, "unit": crate::wallets::unit(w.net), "chain_name": crate::appnets::name_of(w.net), "testnet": crate::wallets::is_testnet(w.net)});
    let o = Open { account: w.account.into(), address: w.address.into(), net: w.net, page: w.page.into(), pool, lot: n, code: l.code, key, sigs, tx, offer, replay, what, at: now() };
    with(|m| {
        if m.len() >= MAX_OPEN {
            return Err((503, "This arcade is very busy right now. Please try again in a few minutes.".into()));
        }
        m.insert(id, o);
        Ok(out)
    })
}

fn coins(app: &App, w: &Who) -> Result<Vec<(String, u32, u64)>, (u16, String)> {
    if w.net == crate::arc::NET {
        return crate::arcpay::spendable(app, w.address).map_err(|e| (503, e));
    }
    let mut list = crate::wallets::spendable(app, w.net, w.address).map_err(|e| (503, e))?;
    if list.is_empty() {
        // die Gebuehr darf auch aus eigenem Wechselgeld kommen, das noch auf seinen Block wartet
        list = crate::wallets::waiting_change(w.net, w.address, &[], 2_000, &mut Default::default()).map_err(|e| (503, e))?;
    }
    Ok(list.iter()
        .filter_map(|c| Some((c["txid"].as_str()?.to_string(), c["vout"].as_u64()? as u32, c["sats"].as_u64()?))).collect())
}

/// {id, hex?}: `hex` ist die Transaktion, in der der Browser nur die eigenen Coins signiert hat
fn send(app: &App, w: &Who, b: &Value) -> Out {
    let no = |c: u16, e: &str| (c, e.to_string());
    let id = b["id"].as_str().unwrap_or("");
    let o = with(|m| m.get(id).filter(|o| o.account == w.account && o.address == w.address && o.page == w.page && o.net == w.net).cloned()).ok_or(no(404, "ask for that prize again"))?;
    let mut sigs = vec![Vec::new(); o.tx.ins.len()];
    if o.tx.ins.len() > 2 {
        let me = crate::home::key_hash(&o.address).ok_or(no(400, "P2PKH addresses only"))?;
        let script = hex::decode(crate::p2pkh_script(&me)).unwrap_or_default();
        let raw = b["hex"].as_str().and_then(|h| hex::decode(h.trim()).ok()).ok_or(no(400, "that prize has to be signed for"))?;
        let t = arcade_chain::Tx::parse_with(&raw, &crate::wallets::params(o.net).ok_or(no(400, "this chain is not here"))?.format).map_err(|_| no(400, "transaction unreadable"))?;
        let got: (Vec<_>, Vec<_>, _) = (t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect(), t.outputs.iter().map(|x| (x.value, hex::encode(&x.script_pubkey))).collect(), t.time);
        if t.raw.len() != raw.len() || !crate::is_offered(&o.offer, &got) {
            return Err(no(400, "That is not the offered transaction - nothing sent."));
        }
        for (i, x) in t.inputs.iter().enumerate().skip(2) {
            // <Unterschrift> <Schluessel>, und zwar des Kontos
            let (s, k) = split_sig(&x.script_sig).ok_or(no(400, "a coin is not signed"))?;
            if crate::hash160(k) != me || !signed(k, s, &o.tx.sighash(i, &script, ALL), ALL) {
                return Err(no(400, "a coin is not signed by this wallet - nothing sent"));
            }
            sigs[i] = x.script_sig.clone();
        }
    }
    // steht das Los noch da?
    let p = ledger::plan(o.net, "claim", &o.address, &json!({"page": o.page, "pool": o.pool})).map_err(|e| (400, e))?;
    if let Some(why) = p["why"].as_str().filter(|x| !x.is_empty()) {
        return Err(no(400, why));
    }
    if !p["free"].as_array().is_some_and(|f| f.iter().any(|n| n.as_u64() == Some(o.lot))) {
        with(|m| m.remove(id));
        return Err(no(409, "the claim was refused: that lot was just taken"));
    }
    if p["referee"].is_null() {
        for i in 0..2 {
            sigs[i] = pushes(&[&o.sigs[i], &o.key]);
        }
    } else {
        // v1: er zeichnet die ganze Transaktion, nachdem er den Lauf nachgespielt hat
        let url = referee_of(app, &p).map_err(|e| (502, e))?;
        let got = ask(&url, "/r/referee/sign", Some(&json!({"chain": chain_word(o.net), "pool": o.pool, "lot": o.lot, "raw": hex::encode(o.tx.bytes(&[])), "replay": o.replay}))).map_err(|e| (400, e))?;
        let refs: Vec<Vec<u8>> = got["signatures"].as_array().into_iter().flatten().filter_map(|s| hex::decode(s.as_str()?).ok()).collect();
        let key = hex::decode(p["referee_pubkey"].as_str().unwrap_or("")).unwrap_or_default();
        if refs.len() != 2 {
            return Err(no(502, "the referee did not sign"));
        }
        for i in 0..2 {
            if !signed(&key, &refs[i], &o.tx.sighash(i, &o.code, ALL), ALL) {
                return Err(no(502, "the referee's signature does not hold over this claim"));
            }
            sigs[i] = pushes(&[&refs[i], &o.sigs[i], &[1], &o.code]);
        }
    }
    let raw = o.tx.bytes(&sigs);
    let hexs = hex::encode(&raw);
    let txid = hex::encode(crate::dsha(&raw).iter().rev().copied().collect::<Vec<_>>());
    let sent = if o.net == crate::arc::NET { crate::arc::broadcast(&hexs).map(|_| crate::arcpay::note(&o.offer, &txid, false)) } else { crate::wallets::broadcast_own(o.net, &hexs) };
    if let Err(e) = sent {
        // schwieg der Knoten, sieht das Fenster mit dieser Nummer nach, was daraus wurde; die Bitte bleibt so lange stehen
        if crate::wallets::unsure(&e) {
            return Ok(json!({"ok": true, "txid": txid, "piece": o.what, "lot": o.lot, "unsure": true}));
        }
        return Err((502, if e.contains("spent") || e.contains("conflict") { "the claim was refused: that lot was just taken".to_string() } else { format!("the network refused it: {e}") }));
    }
    with(|m| m.remove(id));
    crate::log(&format!("Gewinn abgeholt: {} ({txid})", o.what));
    Ok(json!({"ok": true, "txid": txid, "piece": o.what, "lot": o.lot}))
}

/// Ein scriptSig aus genau zwei kurzen Teilen
fn split_sig(s: &[u8]) -> Option<(&[u8], &[u8])> {
    let n = *s.first().filter(|n| **n < 0x4c)? as usize;
    let (a, rest) = (s.get(1..1 + n)?, s.get(1 + n..)?);
    let m = *rest.first().filter(|n| **n < 0x4c)? as usize;
    (rest.len() == 1 + m).then_some((a, &rest[1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vectors() -> Value {
        serde_json::from_str(include_str!("testdata/leg_vectors.json")).unwrap()
    }

    /// Werte der urspruenglichen Arcade (arcade-v1 arcade-wallet/tests/data/leg_vectors.json)
    #[test]
    fn a_leg_is_the_one_the_original_signs() {
        let v = vectors();
        let me = hex::decode(v["script"].as_str().unwrap()).unwrap();
        assert!(v["legs"].as_array().unwrap().len() > 2);
        for l in v["legs"].as_array().unwrap() {
            let opret = hex::decode(l["opret"].as_str().unwrap()).unwrap();
            assert_eq!(swap_fee(&opret), l["swap_fee"].as_u64().unwrap());
            let at = |k: &str| (l[k]["txid"].as_str().unwrap().to_string(), l[k]["vout"].as_u64().unwrap() as u32);
            let t = Tx { ins: vec![at("piece"), at("coin")], outs: vec![(0, opret), (l["paid"].as_u64().unwrap(), me.clone())] };
            assert_eq!(hex::encode(t.bytes(&[])), l["raw"].as_str().unwrap());
            for i in 0..2 {
                assert_eq!(hex::encode(t.sighash(i, &me, SINGLE_ANYONECANPAY)), l["sighashes"][i].as_str().unwrap());
            }
        }
    }

    fn pool(kind: &str, fee: &str) -> Value {
        json!({"fund": "ab".repeat(32), "first": 1, "each": 1_000_000, "price": 5_000_000, "fee": fee, "kind": kind, "property_id": 7, "lot": 25, "pieces": ["cd".repeat(32), "ef".repeat(32)]})
    }

    #[test]
    fn a_claim_adds_up_and_pays_the_pool_first() {
        let (ps, me) = (hex::decode(crate::p2pkh_script(&[1; 20])).unwrap(), hex::decode(crate::p2pkh_script(&[2; 20])).unwrap());
        for (kind, token) in [("token", true), ("nft", false)] {
            let l = lot(&pool(kind, ""), 1, ps.clone()).unwrap();
            assert_eq!(l.tx.ins, vec![("ab".repeat(32), 3), ("ab".repeat(32), 4)]);
            let coins = [("11".repeat(32), 0, 2_000_000u64), ("22".repeat(32), 1, 90_000_000)];
            let (tx, mine, fee, change) = complete(&l, token, 5_000_000, &me, &coins).unwrap();
            let paid: u64 = tx.outs.iter().map(|o| o.0).sum();
            assert_eq!(2_000_000 + mine.iter().sum::<u64>(), paid + fee);
            // der Topf bekommt seine zwei Muenzen und den Preis, auf den Satoshi
            assert_eq!(tx.outs.iter().filter(|o| o.1 == ps).map(|o| o.0).sum::<u64>(), 2_000_000 + 5_000_000);
            assert_eq!((fee, change), (price(tx.ins.len(), &tx.outs[..tx.outs.len() - 1], true, FEE_PER_KB), Some(tx.outs.len() - 1)));
            // der Satz des Nutzers gilt nur fuer das, was er dazulegt
            let low = crate::arcpay::at_rate(crate::arc::NET, &json!(200), || complete(&l, token, 5_000_000, &me, &coins).map_err(|e| (400, e))).unwrap();
            assert_eq!(low.2, price(low.0.ins.len(), &low.0.outs[..low.0.outs.len() - 1], true, 200_000));
            assert!(complete(&l, token, 5_000_000, &me, &coins[..1]).is_err());
            assert!(complete(&l, token, 5_000_000, &me, &[]).is_err());
        }
        // der Topf zahlt: nichts zu unterschreiben
        let l = lot(&pool("token", "pool"), 0, ps.clone()).unwrap();
        let (tx, mine, fee, _) = complete(&l, true, 0, &me, &[]).unwrap();
        assert!(mine.is_empty() && tx.ins.len() == 2 && fee == 1_000_000);
    }

    #[test]
    fn lots_open_only_with_their_phrase() {
        let key = crate::sha256(b"arcade prize pool v1\nopen sesame");
        let iv = [7u8; 12];
        let sealed = [&iv[..], &aes_gcm::Aes256Gcm::new_from_slice(&key).unwrap().encrypt(&aes_gcm::Nonce::from(iv), &[3u8, 1, 2, 3, 2, 9, 9][..]).unwrap()].concat();
        assert_eq!(open_lots(&sealed, "  open sesame ").unwrap(), vec![vec![1, 2, 3], vec![9, 9]]);
        assert!(open_lots(&sealed, "open sesame!").is_err() && open_lots(&[0; 9], "x").is_err());
    }

    #[test]
    fn a_referee_is_only_asked_on_the_internet() {
        for bad in ["127.0.0.1", "10.1.2.3", "192.168.178.20", "172.16.0.1", "169.254.1.1", "100.64.0.1", "0.0.0.0", "224.0.0.1", "255.255.255.255", "::1", "fe80::1", "fd00::1", "::ffff:192.168.1.1", "2002:c0a8:0101::1", "64:ff9b::a00:1"] {
            assert!(!public_ip(&bad.parse().unwrap()), "{bad}");
        }
        for good in ["8.8.8.8", "93.184.216.34", "2606:4700::1111", "2a01:4f8::1"] {
            assert!(public_ip(&good.parse().unwrap()), "{good}");
        }
        for bad in ["http://a.b", "https://", "https://localhost", "https://a.b@c.d", "https://a.b?x", "https://a.b/ x", "file:///etc", "https://[::1]", "https://a.b:99999"] {
            assert!(parse_url(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_url("https://Ref.example.org:8443/arcade/").unwrap(), ("ref.example.org".into(), 8443, "https://Ref.example.org:8443/arcade".into()));
    }

    #[test]
    fn a_signature_script_is_two_parts() {
        assert_eq!(split_sig(&[2, 9, 9, 1, 7]), Some((&[9u8, 9][..], &[7u8][..])));
        assert!(split_sig(&[]).is_none() && split_sig(&[2, 9]).is_none() && split_sig(&[1, 9, 1, 7, 0]).is_none());
    }

    /// Ein echter Topf: jedes Los, wie wir es bauen, ist das, was sein Schluessel unterschrieben hat. Dateien wie von
    /// arcledger /write/claim und /content/<Topf>, das Losungswort steht in der Seite.
    #[test]
    #[ignore = "needs a pool from the chain: POOL_PLAN, POOL_CONTENT, POOL_PHRASE"]
    fn every_lot_of_a_real_pool_is_the_one_it_signed() {
        let env = |k: &str| std::env::var(k).unwrap();
        let p: Value = serde_json::from_str(&std::fs::read_to_string(env("POOL_PLAN")).unwrap()).unwrap();
        assert_eq!(p["claim_hash"], hex::encode(crate::sha256(env("POOL_PHRASE").as_bytes())));
        let sigs = open_lots(&std::fs::read(env("POOL_CONTENT")).unwrap(), &env("POOL_PHRASE")).unwrap();
        let count = p["count"].as_u64().unwrap();
        assert_eq!(sigs.len() as u64, 2 * count);
        let script = hex::decode(crate::wallets::script_to(crate::wallets::params(p["net"].as_str().unwrap()).unwrap(), p["pool"].as_str().unwrap()).unwrap()).unwrap();
        let key = hex::decode(p["pubkey"].as_str().unwrap()).unwrap();
        for n in 0..count {
            let l = lot(&p, n, script.clone()).unwrap();
            for i in 0..2 {
                assert!(signed(&key, &sigs[2 * n as usize + i], &l.tx.sighash(i, &l.code, SINGLE_ANYONECANPAY), SINGLE_ANYONECANPAY), "lot {n} input {i}");
            }
        }
        println!("{count} lots hold");
    }
}
