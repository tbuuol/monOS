//! Oeffentlicher Teil: Konten fuer Nutzer der Arcade (arcade.<domain>), auf einem eigenen Port, den Caddy aus dem
//! Internet erreicht (127.0.0.1:8091). Wie in den Arcades (dogecoin-arcade accounts.py, wallet_js.js, signin.js):
//!   * Ein Konto ist ein oeffentlicher Ed25519-Anmeldeschluessel (aus den 12 Woertern, 24946'/1'/0'). Anmelden heisst:
//!     eine Zufallszahl der Box damit signieren UND mit dem Schluessel der ARCADE-Adresse (signmessage). Kein Passwort
//!     auf der Box.
//!   * Keine Nutzerdatenbank (Plan 2026-12-16): die 12 Woerter bleiben im Browser (versiegelt mit einem lokalen
//!     Passwort im Tab); die Box haelt Sitzung, Adresse, wartenden Namens-Claim, Verlauf dieser Sitzung und die
//!     App-Zustimmungen nur im RAM. Der @name kommt aus der ARCADE-Chain, ohne Namen heisst man @guest<Nummer>
//!     (aus der Adresse abgeleitet). accounts.json (die 9 alten Konten mit ihren Vaults) bleibt als Sicherung liegen
//!     und wird nur noch gelesen (alte Sende-Notizen fuer den Verlauf). Kein /signin/<name>, kein Faucet.
//!   * @name beanspruchen: Box baut unsigniert, Browser signiert, Box sendet nur genau diese Transaktion.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};

use ed25519_dalek::{Signature as EdSig, Verifier, VerifyingKey as EdKey};
use serde_json::{json, Value};

use super::*;

const SESSION_DAYS: u64 = 30;

pub struct Pub {
    accounts: Mutex<Value>, // nur RAM: { pubkey: {address, coinpub, tag (wartender Claim), pending, history} }
    old: Value,             // accounts.json, nur gelesen (die 9 alten Konten)
    sessions: Mutex<HashMap<String, (String, u64)>>, // nur RAM: sha256(token) -> (pubkey, Ablauf)
    hits: Mutex<HashMap<String, Vec<u64>>>,
    notes: Mutex<HashMap<String, Value>>, // Angebot -> Angaben fuer den Verlauf (an @name, Inschrift)
    host: String,
}

fn conf(app: &App, key: &str, default: &str) -> String {
    let s = std::fs::read_to_string(app.cfg.state.join("config")).unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).map(|v| v.trim().to_string()).unwrap_or_else(|| default.to_string())
}

impl Pub {
    pub fn new(app: &App) -> Pub {
        let old = std::fs::read_to_string(app.cfg.state.join("accounts.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_else(|| json!({}));
        Pub {
            accounts: Mutex::new(json!({})),
            old,
            sessions: Default::default(),
            hits: Default::default(),
            notes: Default::default(),
            host: conf(app, "PUBLIC_HOST", "arcade.liteworlds.quest"),
        }
    }
    /// Hoechstens `n` Anfragen je `secs` Sekunden fuer diesen Schluessel
    fn limit(&self, key: &str, n: usize, secs: u64) -> bool {
        let mut h = self.hits.lock().unwrap();
        let t = now();
        let v = h.entry(key.to_string()).or_default();
        v.retain(|x| t - *x < secs);
        if v.len() >= n {
            return false;
        }
        v.push(t);
        if h.len() > 20000 {
            h.retain(|_, v| v.last().map(|x| t - *x < 3600).unwrap_or(false));
        }
        true
    }
    fn session(&self, cookie: &str) -> Option<String> {
        let tok = cookie.split(';').find_map(|c| c.trim().strip_prefix("arcade="))?;
        let h = hex::encode(sha256(tok.as_bytes()));
        let s = self.sessions.lock().unwrap();
        s.get(&h).filter(|(_, exp)| *exp > now()).map(|(pk, _)| pk.clone())
    }
    fn new_session(&self, pubkey: &str) -> String {
        let mut b = [0u8; 32];
        getrandom::getrandom(&mut b).ok();
        let tok = hex::encode(b);
        let mut s = self.sessions.lock().unwrap();
        s.retain(|_, (_, exp)| *exp > now());
        s.insert(hex::encode(sha256(tok.as_bytes())), (pubkey.to_string(), now() + SESSION_DAYS * 86400));
        tok
    }
    fn end_session(&self, cookie: &str) {
        let Some(tok) = cookie.split(';').find_map(|c| c.trim().strip_prefix("arcade=")) else { return };
        let mut s = self.sessions.lock().unwrap();
        s.remove(&hex::encode(sha256(tok.as_bytes())));
    }
}

struct Req<'a> {
    method: &'a str,
    path: &'a str,
    query: &'a str,
    body: &'a Value,
    ip: String,
    cookie: String,
}

type Out = (u16, Value, Option<String>); // Status, Antwort, Set-Cookie

fn bad(code: u16, msg: impl Into<String>) -> Out {
    (code, json!({"error": msg.into()}), None)
}
fn ok(v: Value) -> Out {
    (200, v, None)
}

fn ed_verify(pubkey_hex: &str, message: &str, sig_hex: &str) -> bool {
    let (Ok(pk), Ok(sig)) = (hex::decode(pubkey_hex), hex::decode(sig_hex)) else { return false };
    let (Ok(pk), Ok(sig)): (Result<[u8; 32], _>, Result<[u8; 64], _>) = (pk.try_into(), sig.try_into()) else { return false };
    let Ok(key) = EdKey::from_bytes(&pk) else { return false };
    key.verify(message.as_bytes(), &EdSig::from_bytes(&sig)).is_ok()
}

fn is_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|c| c.is_ascii_hexdigit())
}

fn login_message(p: &Pub, nonce: &str) -> String {
    format!("arcadeos-login\n{}\n{nonce}", p.host)
}

fn take_nonce(app: &App, nonce: &str) -> bool {
    app.nonces.lock().unwrap().remove(nonce).is_some()
}

/// Anmelden: Ed25519-Signatur (Konto) und signmessage der ARCADE-Adresse ueber dieselbe frische Zufallszahl. Die Box
/// speichert nichts: Sitzung, Adresse und die mitgegebenen App-Zustimmungen liegen nur im RAM.
fn login(app: &App, p: &Pub, r: &Req) -> Out {
    if !p.limit(&format!("login:{}", r.ip), 30, 300) {
        return bad(429, "too many sign-ins from here, please wait a moment");
    }
    let b = r.body;
    let (Some(pk), Some(addr), Some(coinpub), Some(nonce), Some(sig), Some(coinsig)) = (
        b["pubkey"].as_str(), b["address"].as_str(), b["coinpub"].as_str(), b["nonce"].as_str(), b["sig"].as_str(), b["coinsig"].as_str(),
    ) else {
        return bad(400, "details missing");
    };
    if !is_hex(pk, 64) {
        return bad(400, "account key not in the expected format");
    }
    let Ok(cp) = hex::decode(coinpub) else { return bad(400, "coinpub") };
    if cp.len() != 33 || crate::home::key_hash(addr) != Some(hash160(&cp)) {
        return bad(400, "address does not match the key");
    }
    // das Konto fuehrt die Adresse der Heimat-Chain (derselbe Schluessel, home.rs)
    let addr = crate::home::address(&hash160(&cp));
    let m = login_message(p, nonce);
    if !take_nonce(app, nonce) || !ed_verify(pk, &m, sig) || !verify_message(coinsig, &m, &addr) {
        return bad(400, "sign-in signature does not match (reload the page)");
    }
    {
        let mut a = p.accounts.lock().unwrap();
        let known = a.get(pk).filter(|x| x["address"] == addr.as_str()).cloned();
        a[pk] = match known {
            // schon in einem anderen Tab angemeldet: Claim und Verlauf dieser Sitzung bleiben
            Some(x) => x,
            None => {
                // alte Sende-Notizen eines der 9 alten Konten (accounts.json, nur gelesen)
                let hist = p.old.get(pk).filter(|o| o["address"].as_str().is_some_and(|x| crate::home::same_key(x, &addr)))
                    .and_then(|o| o["history"].as_array().cloned()).unwrap_or_default();
                json!({"address": addr, "coinpub": coinpub, "tag": null, "pending": null, "history": hist})
            }
        };
    }
    crate::viewer::set_all(pk, &b["grants"]);
    let tok = p.new_session(pk);
    (200, json!({"ok": true}), Some(tok))
}

/// Anzeige-Name ohne eingeschriebenen @name: guest + 6 Ziffern aus der Adresse (immer gleich, nichts gespeichert)
fn guest_name(addr: &str) -> String {
    let h = sha256(addr.as_bytes());
    format!("guest{:06}", u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000)
}

fn me(app: &App, p: &Pub, pk: &str) -> Out {
    let a = p.accounts.lock().unwrap().get(pk).cloned().unwrap_or(Value::Null);
    let addr = a["address"].as_str().unwrap_or("").to_string();
    let held = crate::names::tag_of(app, &addr);
    let (conf, unconf) = match utxos(app, &addr) {
        Ok(u) => (
            u.iter().filter(|x| x["confirmations"].as_u64().unwrap_or(0) > 0).map(|x| x["sats"].as_u64().unwrap_or(0)).sum::<u64>(),
            u.iter().filter(|x| x["confirmations"].as_u64().unwrap_or(0) == 0).map(|x| x["sats"].as_u64().unwrap_or(0)).sum::<u64>(),
        ),
        Err(_) => (0, 0),
    };
    let pending = if held.is_some() { Value::Null } else { a["pending"].clone() };
    let tag = held.clone().map(Value::from).unwrap_or_else(|| a["tag"].clone());
    let guest = if held.is_none() && tag.is_null() { json!(guest_name(&addr)) } else { Value::Null };
    ok(json!({"pubkey": pk, "tag": tag, "held": held, "guest": guest, "address": addr, "confirmed": conf, "unconfirmed": unconf,
        "pending": pending,
        "msgkey": app.msgs.lock().unwrap().keys.get(&addr).map(|k| json!({"pubkey": k.0, "height": k.1})), "names_ready": crate::names::ready(app), "home": crate::home::describe()}))
}

fn claim_public(app: &App, p: &Pub, pk: &str, tag: &str) -> Out {
    let addr = p.accounts.lock().unwrap()[pk]["address"].as_str().unwrap_or("").to_string();
    match build_claim(app, &addr, tag) {
        Ok(v) => ok(v),
        Err((c, e)) => bad(c, e),
    }
}

fn send_public(app: &App, p: &Pub, pk: &str, b: &Value) -> Out {
    let addr = p.accounts.lock().unwrap()[pk]["address"].as_str().unwrap_or("").to_string();
    // fuer den Verlauf: was die angebotene Transaktion an andere zahlt (alles, was nicht zurueck an uns geht)
    let offered = b["offer"].as_str().and_then(|id| app.offers.lock().unwrap().get(id).cloned());
    let res = send_offer(app, &addr, b);
    if let (Ok((txid, label)), Some((_, tx, _))) = (&res, &offered) {
        let own = crate::key_script(&addr).unwrap_or_default();
        let outs = tx["outputs"].as_array().cloned().unwrap_or_default();
        let paid: u64 = outs.iter().filter(|o| o["script"] != own.as_str()).map(|o| o["value"].as_u64().unwrap_or(0)).sum();
        // kein Empfaenger: Daten (OP_RETURN), der Class-B-Marker und die Multisig-Ausgaben einer Class-B-Nutzlast (eine
        // Nachricht ist versiegelt - an wen, weiss die Box nicht)
        let marker = hex::encode(crate::msgs::marker());
        let to = outs.iter().find(|o| { let sc = o["script"].as_str().unwrap_or(""); sc != own && !sc.starts_with("6a") && sc != marker && !sc.ends_with("ae") })
            .and_then(|o| hex::decode(o["script"].as_str().unwrap_or("")).ok()).and_then(|s| script_address(&s));
        let kind = if label.starts_with('#') { label.trim_start_matches('#').to_string() } else { format!("@{label} claimed") };
        let entry = json!({"txid": txid, "at": now(), "kind": kind, "paid": paid, "fee": tx["fee"], "to": to,
            "note": p.notes.lock().unwrap().remove(b["offer"].as_str().unwrap_or(""))});
        let mut a = p.accounts.lock().unwrap();
        let mut list = a[pk]["history"].as_array().cloned().unwrap_or_default();
        list.push(entry);
        let n = list.len();
        a[pk]["history"] = json!(list.into_iter().skip(n.saturating_sub(300)).collect::<Vec<_>>());
    }
    match res {
        Ok((txid, tag)) if tag.starts_with('#') => {
            ok(json!({"txid": txid, "kind": tag}))
        }
        Ok((txid, tag)) => {
            p.accounts.lock().unwrap()[pk]["pending"] = json!({"tag": tag, "txid": txid, "at": now()});
            p.accounts.lock().unwrap()[pk]["tag"] = json!(tag);
            ok(json!({"txid": txid, "tag": tag}))
        }
        Err((c, e)) => bad(c, e),
    }
}

// ------------------------------------------------------------------ Wallet-Seite
/// Coins oder eine eigene Inschrift an einen @name / eine Pepecoin-Testnet-Adresse: unsigniert bauen (wie claim),
/// der Browser signiert, /api/send sendet genau das. Mainnet-Adressen sind hier unlesbar und werden abgelehnt.
fn pay(app: &App, p: &Pub, pk: &str, b: &Value) -> Out {
    let addr = p.accounts.lock().unwrap()[pk]["address"].as_str().unwrap_or("").to_string();
    let to = match crate::sendreq::resolve_to(app, b["to"].as_str().unwrap_or("")) {
        Ok(a) => a,
        Err(_) => return bad(400, format!("Unknown recipient: enter an @name or a {} address.", crate::home::home().name)),
    };
    if to == addr {
        return bad(400, "That is your own address.");
    }
    let insc = b["inscription"].as_str().unwrap_or("").to_ascii_lowercase();
    let (kind, sats, label) = if insc.is_empty() {
        match crate::sendreq::parse_amount(&b["amount"]) {
            Some(s) if s >= dust() => ("coins", s, "#Sent"),
            _ => return bad(400, format!("Amount missing or smaller than {} {}.", fmt_pep(dust()), crate::home::home().unit)),
        }
    } else {
        if crate::home_inscription(&insc).is_none_or(|i| !crate::home::same_key(&i.owner, &addr)) {
            return bad(409, "This inscription is not yours (any more).");
        }
        ("inscription", 0, "#Inscription sent")
    };
    let outs = match crate::sendreq::outputs(kind, &to, sats, &insc) {
        Ok(o) => o,
        Err(e) => return bad(400, e),
    };
    match fund(app, &addr, outs, label) {
        Ok(mut v) => {
            let tag = crate::names::tag_of(app, &to);
            if let Some(id) = v["offer"].as_str() {
                let mut n = p.notes.lock().unwrap();
                if n.len() > 500 {
                    n.clear();
                }
                n.insert(id.to_string(), json!({"to_tag": tag, "inscription": if insc.is_empty() { Value::Null } else { json!(insc) }}));
            }
            v["to"] = json!(to);
            v["to_tag"] = json!(tag);
            v["sats"] = json!(sats);
            ok(v)
        }
        Err((c, e)) => bad(c, e),
    }
}

/// Verlauf: was ueber diese Arcade gesendet wurde (Konto-Log) und die eingegangenen Coins, die noch da sind (UTXO-Index;
/// der Index kennt nur Unverbrauchtes). Bestaetigungen der gesendeten aus dem Knoten (nur die letzten 30).
fn history(app: &App, p: &Pub, pk: &str) -> Out {
    let (addr, sent) = {
        let a = p.accounts.lock().unwrap();
        (a[pk]["address"].as_str().unwrap_or("").to_string(), a[pk]["history"].as_array().cloned().unwrap_or_default())
    };
    let coins = match utxos(app, &addr) {
        Ok(c) => c,
        Err(e) => return bad(503, e),
    };
    let own: std::collections::HashSet<String> = sent.iter().filter_map(|x| x["txid"].as_str().map(String::from)).collect();
    // eingegangen: Coins je Transaktion (Wechselgeld eigener Sendungen zaehlt nicht als Eingang)
    let mut inc: Vec<(String, u64, u64)> = Vec::new();
    for c in &coins {
        let t = c["txid"].as_str().unwrap_or("").to_string();
        if own.contains(&t) {
            continue;
        }
        let (s, conf) = (c["sats"].as_u64().unwrap_or(0), c["confirmations"].as_u64().unwrap_or(0));
        match inc.iter_mut().find(|x| x.0 == t) {
            Some(x) => x.1 += s,
            None => inc.push((t, s, conf)),
        }
    }
    // Hoehen und Bestaetigungen vom eigenen ARCADE-Knoten (gettxheight), Spitze = Ledger-Hoehe; nur die letzten 30 Sendungen
    let tip = crate::arcgit::height().unwrap_or(0) as u64;
    let n = sent.len();
    let mut ask: Vec<String> = inc.iter().map(|x| x.0.clone()).collect();
    ask.extend(sent.iter().skip(n.saturating_sub(30)).filter_map(|x| x["txid"].as_str().map(String::from)));
    let heights = crate::arcpay::tx_heights(&ask);
    let at = |t: &str| heights.get(t).copied().flatten();
    let conf_of = |h: Option<u64>| h.map(|h| (tip + 1).saturating_sub(h));
    let marker_addr = script_address(&crate::msgs::marker());
    let mut rows: Vec<Value> = inc.into_iter().map(|(t, s, conf)| {
        let h = at(&t);
        json!({"dir": "in", "txid": t, "sats": s, "confirmations": conf_of(h).unwrap_or(conf.min(1)), "height": h, "kind": "Received"})
    }).collect();
    for x in sent {
        let h = at(x["txid"].as_str().unwrap_or(""));
        // fruehere Eintraege nannten bei Class B den Marker als Empfaenger: der ist keiner
        let to = x["to"].as_str().filter(|a| Some(*a) != marker_addr.as_deref());
        let tag = to.and_then(|a| crate::names::tag_of(app, a));
        rows.push(json!({"dir": "out", "txid": x["txid"], "sats": x["paid"], "fee": x["fee"], "at": x["at"], "kind": x["kind"],
            "to": to, "to_tag": tag, "inscription": x["note"]["inscription"], "confirmations": conf_of(h), "height": h}));
    }
    let pending: u64 = coins.iter().filter(|c| c["confirmations"].as_u64() == Some(0)).map(|c| c["sats"].as_u64().unwrap_or(0)).sum();
    ok(json!({"address": addr, "tip": tip, "rows": rows, "unconfirmed_in": pending,
        "note": "Incoming coins show while they are unspent; sent coins only if they went out through this arcade."}))
}

// ------------------------------------------------------------------ Messenger
/// Alle versiegelten Nachrichten (Typ 1) ab `from` + Schluessel-Verzeichnis; der Browser probiert selbst, was ihm gehoert
fn messages(app: &App, r: &Req) -> Out {
    let from: usize = r.query.split('&').find_map(|q| q.strip_prefix("from=")).and_then(|v| v.parse().ok()).unwrap_or(0);
    let m = app.msgs.lock().unwrap();
    let tags = crate::names::all_by_addr(app);
    let items: Vec<Value> = m.items.iter().enumerate().skip(from).filter(|(_, i)| i.p.get(5) == Some(&1)).take(5000)
        .map(|(n, i)| json!({"i": n, "h": i.h, "txid": i.txid, "p": hex::encode(&i.p)})).collect();
    let next = items.last().and_then(|x| x["i"].as_u64()).map(|n| n as usize + 1).unwrap_or(m.items.len().max(from));
    let keys: Vec<Value> = m.keys.iter().map(|(a, k)| json!({"address": a, "tag": tags.get(a), "pubkey": k.0, "name": k.3})).collect();
    ok(json!({"next": next, "items": items, "keys": keys}))
}

/// Schluessel eines @name oder einer Adresse
/// "0.5" / "12,25" -> kleinste Einheit (8 Nachkommastellen); None bei Unlesbarem oder 0
fn parse_amount(s: &str) -> Option<u64> {
    let s = s.trim().replace(',', ".");
    let (i, f) = s.split_once('.').unwrap_or((&s, ""));
    if (i.is_empty() && f.is_empty()) || f.len() > 8 || !i.bytes().all(|c| c.is_ascii_digit()) || !f.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let whole: u64 = if i.is_empty() { 0 } else { i.parse().ok()? };
    let frac: u64 = format!("{f:0<8}").parse().ok()?;
    whole.checked_mul(100_000_000)?.checked_add(frac).filter(|v| *v > 0)
}

#[cfg(test)]
mod amount_tests {
    #[test]
    fn amounts() {
        assert_eq!(super::parse_amount("0.5"), Some(50_000_000));
        assert_eq!(super::parse_amount("12,25"), Some(1_225_000_000));
        assert_eq!(super::parse_amount("1"), Some(100_000_000));
        assert_eq!(super::parse_amount(".00000001"), Some(1));
        assert_eq!(super::parse_amount("0"), None);
        assert_eq!(super::parse_amount("1.123456789"), None);
        assert_eq!(super::parse_amount("abc"), None);
    }
}

fn key_of(app: &App, to: &str) -> Value {
    let to = to.trim().trim_start_matches('@');
    let (addr, tag) = if crate::home::key_hash(to).is_some() {
        (crate::home::norm(to), crate::names::tag_of(app, to))
    } else {
        let t = to.to_lowercase();
        match crate::names::holder(app, &t) {
            Some(e) => (e.address, Some(t)),
            None => return json!({"error": format!("@{t} does not exist")}),
        }
    };
    match app.msgs.lock().unwrap().keys.get(&addr) {
        Some(k) => json!({"address": addr, "tag": tag, "pubkey": k.0, "height": k.1, "name": k.3, "own": k.4}),
        None => json!({"address": addr, "tag": tag, "pubkey": null}),
    }
}

fn coinpub_of(p: &Pub, pk: &str, b: &Value, addr: &str) -> Option<Vec<u8>> {
    let stored = p.accounts.lock().unwrap()[pk]["coinpub"].as_str().map(String::from);
    let cp = hex::decode(stored.or_else(|| b["coinpub"].as_str().map(String::from))?).ok()?;
    (cp.len() == 33 && crate::home::key_hash(addr) == Some(hash160(&cp))).then_some(cp)
}

fn announce(app: &App, p: &Pub, pk: &str, b: &Value) -> Out {
    let (addr, tag) = {
        let a = p.accounts.lock().unwrap();
        (a[pk]["address"].as_str().unwrap_or("").to_string(), a[pk]["tag"].as_str().unwrap_or("").to_string())
    };
    let Some(key) = b["pubkey"].as_str().and_then(|h| hex::decode(h).ok()).and_then(|v| <[u8; 32]>::try_from(v).ok()) else {
        return bad(400, "key missing");
    };
    let h160 = crate::home::key_hash(&addr).unwrap_or([0; 20]);
    let held = crate::names::tag_of(app, &addr);
    let name = held.as_deref().or(Some(tag.as_str())).filter(|t| !t.is_empty());
    // Nachrichten und Schluessel stehen auf ARCADE (arcpay.rs)
    match crate::arcpay::fund(app, &addr, &msgs::announce_data(&key, &h160, name, 1024), "#Messenger key") {
        Ok(v) => ok(v),
        Err((c, e)) => bad(c, e),
    }
}

fn message(app: &App, p: &Pub, pk: &str, b: &Value) -> Out {
    let addr = p.accounts.lock().unwrap()[pk]["address"].as_str().unwrap_or("").to_string();
    let Some(payload) = b["payload"].as_str().and_then(|h| hex::decode(h).ok()) else { return bad(400, "message missing") };
    if !payload.starts_with(b"arcm\x01\x01") || payload.len() < 8 + 120 {
        return bad(400, "not a sealed message");
    }
    let Some(cp) = coinpub_of(p, pk, b, &addr) else { return bad(400, "the account's public key is missing") };
    if p.accounts.lock().unwrap()[pk]["coinpub"].is_null() {
        p.accounts.lock().unwrap()[pk]["coinpub"] = json!(hex::encode(&cp));
    }
    match crate::arcpay::fund_with(app, &addr, &msgs::anydata_bytes(&payload), Some(&cp), "#Message") {
        Ok(v) => ok(v),
        Err((c, e)) => bad(c, e),
    }
}

fn route(app: &App, p: &Pub, r: &Req) -> Out {
    // kein Wallet mehr unter dem @name (Plan 2026-12-16): anmelden nur mit den 12 Woertern
    if r.path.starts_with("/signin/") {
        return bad(404, "Sign in with your 12 words - this arcade keeps no wallets.");
    }
    let me_pk = p.session(&r.cookie).filter(|pk| p.accounts.lock().unwrap().get(pk).is_some());
    match (r.method, r.path) {
        ("GET", "/api/challenge") => {
            if !p.limit(&format!("challenge:{}", r.ip), 60, 300) {
                return bad(429, "too many requests");
            }
            let (c, v) = challenge(app);
            if c != 200 {
                return (c, v, None);
            }
            let nonce = v["nonce"].as_str().unwrap_or("").to_string();
            ok(json!({"nonce": nonce, "message": login_message(p, &nonce)}))
        }
        // die Apps, die der Betreiber eingeschaltet hat (oeffentlich, ohne Anmeldung)
        ("GET", "/api/apps") => ok(crate::apps::public_list(app)),
        // die Heimat-Chain (crypto.js setHome: Adressform, Signatur-Praefix), oeffentlich
        ("GET", "/api/home") => ok(crate::home::describe()),
        ("GET", "/api/name") => {
            let q = r.query.split('&').find_map(|kv| kv.strip_prefix("tag=")).unwrap_or("");
            // "gehoert dir" nur fuer das angemeldete Konto, nie fuer den Betreiber der Box
            let mine = me_pk.as_ref().and_then(|pk| p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().map(String::from));
            ok(name_check_for(app, &q.replace("%40", "@"), mine.as_deref()))
        }
        ("POST", "/api/login") => login(app, p, r),
        // Web Push (swaps.rs): der Service Worker quittiert eine Zustellung (ohne Anmeldung; nur die zufaellige id zaehlt)
        ("POST", "/api/push/ack") => {
            if !p.limit(&format!("pushack:{}", r.ip), 600, 3600) {
                return bad(429, "too many requests");
            }
            ok(crate::swaps::ack(r.body))
        }
        ("POST", "/api/logout") => {
            p.end_session(&r.cookie);
            (200, json!({"ok": true}), Some(String::new()))
        }
        (_, path) if path.starts_with("/api/") => {
            let Some(pk) = me_pk else { return bad(401, "please sign in") };
            // Lebenszeichen fuer die Erreichbarkeit im Swap-Markt (swaps.rs, 3 h)
            if let Some(a) = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str() {
                crate::swaps::seen(a);
            }
            // Atomic Swaps (Testnet, swaps.rs): Markt, Angebot, Annehmen, Sperren, vorsignierte Ausgaben, Push-Abo
            if path == "/api/swaps" || path.starts_with("/api/swaps/") {
                if !p.limit(&format!("swaps:{pk}"), 1200, 3600) {
                    return bad(429, "too many requests");
                }
                let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                if addr.is_empty() {
                    return bad(409, "this account has no address");
                }
                let op = path.strip_prefix("/api/swaps").unwrap_or("").trim_start_matches('/');
                return match crate::swaps::api(app, &addr, r.method, op, r.query, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Speicher eingeschriebener Seiten (pagestore.rs), vom App-Fenster fuer die Seite gefragt
            if let Some(t) = path.strip_prefix("/api/storage/") {
                let t = t.to_ascii_lowercase();
                return match r.method {
                    "GET" => match crate::pagestore::items(app, &pk, &t) { Ok(i) => ok(json!({"ok": true, "items": i})), Err(e) => bad(400, e) },
                    "POST" => match crate::pagestore::op(app, &pk, &t, r.body) {
                        Ok(mut v) => { v["ok"] = json!(true); ok(v) }
                        Err(e) => bad(400, e),
                    },
                    _ => bad(405, "GET or POST"),
                };
            }
            // Wallet-Zugriff eingeschriebener Apps (viewer.rs): Zustimmung je Konto und App, Betrachter-Ticket
            if path == "/api/access" && r.method == "GET" {
                return ok(json!({"wallet": crate::viewer::wallet_list(app, &pk)}));
            }
            if let Some(card) = path.strip_prefix("/api/access/") {
                let card = card.to_ascii_lowercase();
                if card.len() != 64 || !card.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return bad(400, "no card");
                }
                return match r.method {
                    "GET" => ok(json!({"wallet": crate::viewer::wallet_allowed(app, &pk, &card)})),
                    "POST" => {
                        let on = r.body["wallet"].as_bool() == Some(true);
                        // zustimmen nur fuer eine freigeschaltete App; zuruecknehmen immer
                        if on && crate::viewer::enabled_app(app, &card).is_none() {
                            return bad(404, "this app is not enabled here");
                        }
                        match crate::viewer::set_wallet(app, &pk, &card, on) {
                            Ok(()) => {
                                log(&format!("Wallet-Zugriff {} fuer App {}", if on { "erlaubt" } else { "zurueckgenommen" }, &card[..12]));
                                ok(json!({"ok": true, "wallet": on}))
                            }
                            Err(e) => bad(500, e),
                        }
                    }
                    _ => bad(405, "GET or POST"),
                };
            }
            // Bitten der Apps zu senden (sendreq.rs): das Fenster sieht sie, laesst bauen, sendet nach dem Ja das im
            // Browser Signierte, oder sagt nein
            if path == "/api/sendreqs" && r.method == "GET" {
                let card = r.query.split('&').find_map(|kv| kv.strip_prefix("card=")).unwrap_or("").to_ascii_lowercase();
                return ok(crate::sendreq::waiting(app, &pk, &card));
            }
            if let Some(rest) = path.strip_prefix("/api/sendreqs/") {
                if r.method != "POST" {
                    return bad(405, "POST");
                }
                let res = match rest.split_once('/') {
                    Some((id, "build")) => crate::sendreq::build(app, &pk, id),
                    Some((id, "send")) => crate::sendreq::send(app, &pk, id, r.body),
                    Some((id, "deny")) => crate::sendreq::deny(app, &pk, id),
                    _ => Err((404, "unknown".to_string())),
                };
                return match res {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Arcade Git schreiben (arcwrite.rs): das Fenster sieht die Bitten, laesst Schritt fuer Schritt bauen, schickt
            // jeden im Browser signierten Schritt zurueck, oder sagt nein
            if path == "/api/repoasks" && r.method == "GET" {
                let card = r.query.split('&').find_map(|kv| kv.strip_prefix("card=")).unwrap_or("").to_ascii_lowercase();
                return ok(crate::arcwrite::waiting(app, &pk, &card));
            }
            if let Some(rest) = path.strip_prefix("/api/repoasks/") {
                if r.method != "POST" {
                    return bad(405, "POST");
                }
                let res = match rest.split_once('/') {
                    Some((id, "build")) => crate::arcwrite::build(app, &pk, id),
                    Some((id, "next")) => crate::arcwrite::next(app, &pk, id, r.body),
                    Some((id, "deny")) => crate::arcwrite::deny(app, &pk, id),
                    _ => Err((404, "unknown".to_string())),
                };
                return match res {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Tausch zwischen Spielern (trade.rs): bauen, pruefen, die beiden im Browser signierten Haelften senden
            if let Some(op) = path.strip_prefix("/api/trades/") {
                if r.method != "POST" {
                    return bad(405, "POST");
                }
                if !p.limit(&format!("trade:{pk}"), 120, 3600) {
                    return bad(429, "too many requests");
                }
                let (addr, tag) = {
                    let a = p.accounts.lock().unwrap();
                    (a[pk.as_str()]["address"].as_str().unwrap_or("").to_string(), a[pk.as_str()]["tag"].as_str().map(String::from))
                };
                if addr.is_empty() {
                    return bad(409, "this account has no address");
                }
                let cp = if op == "build" { coinpub_of(p, &pk, r.body, &addr) } else { None };
                return match crate::trade::api(app, &addr, tag.as_deref(), cp, op, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            if path == "/api/viewer" && r.method == "POST" {
                if !p.limit(&format!("viewer:{pk}"), 120, 3600) {
                    return bad(429, "too many requests");
                }
                let card = r.body["card"].as_str().unwrap_or("").to_ascii_lowercase();
                let Some((_, page)) = crate::viewer::enabled_app(app, &card) else { return bad(404, "this app is not enabled here") };
                let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                if addr.is_empty() {
                    return bad(409, "this account has no address");
                }
                let (ticket, exp) = crate::viewer::mint(app, &pk, &addr, &card, &page);
                return ok(json!({"ok": true, "ticket": ticket, "page": page, "expires": exp}));
            }
            // Ordinals on tLTC and tBTC (ord.rs, user 2026-12-11): what the tab shows, previews; offers follow
            if let Some(op) = path.strip_prefix("/api/ord/") {
                if !p.limit(&format!("ord:{pk}"), 1200, 3600) {
                    return bad(429, "too many requests");
                }
                let pk = pk.to_string();
                return match crate::ord::api(app, &pk, r.method, op, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // OmniLite auf Litecoin-Testnet (omni.rs): Lesen, Token der Wallet, Angebote fuer alle Sende-Funktionen;
            // gesendet wird ueber /api/chainsend (dieselbe Pruefung: genau das Angebot)
            if let Some(op) = path.strip_prefix("/api/omni/") {
                if !p.limit(&format!("omni:{pk}"), 1200, 3600) {
                    return bad(429, "too many requests");
                }
                let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                return match crate::omni::api(app, &addr, r.method, op, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            match (r.method, path) {
                ("GET", "/api/me") => me(app, p, &pk),
                // alle Ketten: Parameter zum Ableiten (Browser), Guthaben je Adresse, Muenzen, Senden (User 2026-12-01)
                ("GET", "/api/chainparams") => ok(crate::wallets::chain_params()),
                ("GET", "/api/feehint") => {
                    let net = r.query.split('&').find_map(|x| x.strip_prefix("chain=")).unwrap_or("").to_string();
                    ok(crate::wallets::fee_hint(&net))
                }
                ("GET", "/api/wallets") | ("POST", "/api/wallets") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    let given = if r.method == "POST" { r.body["addrs"].clone() } else { Value::Null };
                    ok(crate::wallets::list(app, &addr, &given))
                }
                ("GET", "/api/coins") => {
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or("").to_string();
                    match crate::wallets::coins_on(app, &q("chain="), &q("addr=")) {
                        Ok(c) => ok(json!({"coins": c})),
                        Err(e) => bad(409, e),
                    }
                }
                ("POST", "/api/chainpay") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    let b = r.body;
                    // "alles senden": kein Betrag, die Box nimmt alles minus Gebuehr
                    let all = b["all"] == true;
                    let amount = if all { Some(0) } else { b["amount"].as_str().and_then(parse_amount) };
                    let Some(amount) = amount else { return bad(400, "amount unreadable (at most 8 decimal places)") };
                    match crate::wallets::pay_offer(app, &addr, b["chain"].as_str().unwrap_or(""), b["from"].as_str().unwrap_or(""), b["to"].as_str().unwrap_or(""), amount, all, b["fee"].as_u64().unwrap_or(0)) {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
                ("POST", "/api/chainsend") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    match crate::wallets::pay_send(app, &addr, r.body) {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
                ("POST", "/api/claim") => claim_public(app, p, &pk, r.body["tag"].as_str().unwrap_or("")),
                ("POST", "/api/send") => send_public(app, p, &pk, r.body),
                ("POST", "/api/pay") => pay(app, p, &pk, r.body),
                ("GET", "/api/history") => history(app, p, &pk),
                ("GET", "/api/msgs") => messages(app, r),
                ("GET", "/api/key") => {
                    let to = r.query.split('&').find_map(|q| q.strip_prefix("to=")).map(|v| v.replace("%40", "@")).unwrap_or_default();
                    ok(key_of(app, &to))
                }
                // @name auf jeder Coin (wallets.rs pay_to, wie arcade-v1 pay_address)
                ("GET", "/api/payto") => {
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).map(|v| v.replace("%40", "@")).unwrap_or_default();
                    match crate::wallets::pay_to(app, &q("chain="), &q("to=")) {
                        Ok(a) => ok(json!({"address": a})),
                        Err(e) => ok(json!({"error": e})),
                    }
                }
                // Wallet-Beweise des Kontos (walletproofs.rs): Stand, und ein Datensatz als Angebot
                ("GET", "/api/walletproofs") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    ok(crate::walletproofs::info(&addr))
                }
                ("POST", "/api/walletproofs") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    match crate::walletproofs::offer(app, &addr, r.body["body"].as_str().unwrap_or("")) {
                        Ok(v) => ok(v),
                        Err((c, e)) => bad(c, e),
                    }
                }
                ("POST", "/api/announce") => announce(app, p, &pk, r.body),
                ("POST", "/api/message") => message(app, p, &pk, r.body),
                _ => bad(404, "unknown"),
            }
        }
        _ => bad(404, "unknown"),
    }
}

pub fn serve(app: Arc<App>, listen: String) {
    let p = Arc::new(Pub::new(&app));
    let _ = PUB.set(p.clone());
    let server = match tiny_http::Server::http(&listen) {
        Ok(s) => s,
        Err(e) => {
            log(&format!("oeffentlich: kann nicht auf {listen} lauschen: {e}"));
            return;
        }
    };
    log(&format!("oeffentlich auf {listen} (Host {}, keine Nutzerdatenbank)", p.host));
    for mut req in server.incoming_requests() {
        let mut body = String::new();
        // Ord: a file up to ~397,000 bytes (base64) and its reveal (hex) fit in 1 MiB (ord.rs); everything else 160 KiB
        let limit = if req.url().starts_with("/api/ord/") { 1024 * 1024 } else { 160 * 1024 };
        let _ = req.as_reader().take(limit).read_to_string(&mut body);
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let hdr = |name: &'static str| {
            req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string()).unwrap_or_default()
        };
        // Caddy setzt X-Forwarded-For (fremde Angaben des Clients verwirft es); direkt kommt hier niemand hin
        let ip = hdr("X-Forwarded-For").split(',').next().unwrap_or("").trim().to_string();
        let cookie = hdr("Cookie");
        let url = req.url().to_string();
        let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
        let r = Req { method: req.method().as_str(), path, query, body: &body, ip: if ip.is_empty() { "lokal".into() } else { ip }, cookie };
        let (code, v, set) = route(&app, &p, &r);
        let mut resp = tiny_http::Response::from_string(v.to_string())
            .with_status_code(code)
            .with_header("Content-Type: application/json; charset=utf-8".parse::<tiny_http::Header>().unwrap())
            .with_header("Cache-Control: no-store".parse::<tiny_http::Header>().unwrap());
        if let Some(tok) = set {
            let c = if tok.is_empty() {
                "Set-Cookie: arcade=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0".to_string()
            } else {
                format!("Set-Cookie: arcade={tok}; Path=/; HttpOnly; Secure; SameSite=Strict")
            };
            resp = resp.with_header(c.parse::<tiny_http::Header>().unwrap());
        }
        let _ = req.respond(resp);
    }
}

/// Die Konten, fuer andere Teile dieses Dienstes (rt.rs: wer tritt einem Raum bei)
static PUB: std::sync::OnceLock<Arc<Pub>> = std::sync::OnceLock::new();

/// Das angemeldete Konto zu diesem Cookie-Kopf: (Anmeldeschluessel, Pepecoin-Testnet-Adresse)
pub fn account_of(cookie: &str) -> Option<(String, String)> {
    let p = PUB.get()?;
    let pk = p.session(cookie)?;
    let addr = p.accounts.lock().unwrap().get(&pk)?["address"].as_str()?.to_string();
    Some((pk, addr))
}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn guest_number_comes_from_the_address() {
        let a = guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sQ");
        assert!(a.starts_with("guest") && a.len() == 11 && a[5..].bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(a, guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sQ"));
        assert_ne!(a, guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sR"));
    }
}
