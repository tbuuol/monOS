//! Oeffentlicher Teil: Konten fuer Nutzer der Arcade (arcade.<domain>), auf einem eigenen Port, den Caddy aus dem
//! Internet erreicht (127.0.0.1:8091). Wie in den Arcades (dogecoin-arcade accounts.py, wallet_js.js, signin.js):
//!   * Ein Konto ist ein oeffentlicher Ed25519-Anmeldeschluessel (aus den 12 Woertern, 24946'/1'/0'). Anmelden heisst:
//!     eine Zufallszahl der Box damit signieren UND mit dem Schluessel der ARCADE-Adresse (signmessage). Kein Passwort
//!     auf der Box.
//!   * Keine Nutzerdatenbank (Plan 2026-12-16): die 12 Woerter bleiben im Browser (versiegelt mit einem lokalen
//!     Passwort im Tab); die Box haelt Sitzung, Adresse, wartenden Namens-Claim, Verlauf dieser Sitzung und die
//!     App-Zustimmungen nur im RAM. Der @name kommt aus der ARCADE-Chain, ohne Namen heisst man @guest<Nummer>
//!     (aus der Adresse abgeleitet). Die alte accounts.json (9 Konten mit ihren Vaults) liest dieser Dienst seit dem
//!     2026-12-29 gar nicht mehr; sie liegt nur noch als Sicherung bei root. Kein /signin/<name>, kein Faucet.
//!   * @name beanspruchen: Box baut unsigniert, Browser signiert, Box sendet nur genau diese Transaktion.

use std::collections::HashMap;
use std::io::Read;
use std::sync::{Arc, Mutex};

use ed25519_dalek::{Signature as EdSig, Verifier, VerifyingKey as EdKey};
use serde_json::{json, Value};

use super::*;

const SESSION_DAYS: u64 = 30;
// Obergrenzen im RAM (Sicherheits-Fix 2026-12-21, A-05): Konten sind gratis, also darf keine Tabelle unbegrenzt wachsen
const MAX_ACCOUNTS: usize = 20_000;
const MAX_SESSIONS: usize = 50_000;
const MAX_HIT_KEYS: usize = 50_000;
/// neue Anmeldungen je Minute fuer alle zusammen (A-05: die Limits je Netz allein halten ein grosses Netz nicht auf)
const LOGINS_PER_MINUTE: usize = 120;

/// Schluessel fuer die Limits je Herkunft (A-05): IPv4 je Adresse, IPv6 je /64 (ein Anschluss hat 2^64 Adressen)
pub fn net_key(ip: &str) -> String {
    match ip.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(a)) => match a.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => {
                let s = a.segments();
                format!("{:x}:{:x}:{:x}:{:x}::/64", s[0], s[1], s[2], s[3])
            }
        },
        Ok(std::net::IpAddr::V4(a)) => a.to_string(),
        Err(_) => ip.to_string(),
    }
}

pub struct Pub {
    accounts: Mutex<Value>, // nur RAM: { pubkey: {address, coinpub, tag (wartender Claim), pending} }
    sessions: Mutex<HashMap<String, (String, u64)>>, // nur RAM: sha256(token) -> (pubkey, Ablauf)
    hits: Mutex<HashMap<String, Vec<u64>>>,
    /// Spiel-Tickets (A-08): sha256(ticket) -> (pubkey, Ablauf); gelten TICKET_SECS und nur fuer GET /api/me
    tickets: Mutex<HashMap<String, (String, u64)>>,
    host: String,
}

/// Das Anmelde-Cookie. Mit diesem Vornamen nimmt der Browser es nur ueber HTTPS, nur fuer genau diesen Namen und fuer die ganze Seite
/// an: eine andere Adresse unter derselben Domain kann es nicht setzen (Website-Plan 2026-12-26, K11). Das Spiel-Ticket unten
/// heisst weiter "arcade": so liest es das LWQ-Haus
const COOKIE: &str = "__Host-arcade";

/// Der Wert eines Cookies aus der Kopfzeile, "" wenn es fehlt
fn cookie_of<'a>(header: &'a str, name: &str) -> &'a str {
    header.split(';').find_map(|c| c.trim().strip_prefix(name)?.strip_prefix('=')).unwrap_or("")
}

/// Spiel-Ticket (Sicherheits-Fix 2026-12-21, A-08): Caddy holt es beim Verbinden mit dem LWQ-Haus (forward_auth auf
/// /lwq/ws) und gibt dem Haus statt des 30-Tage-Cookies nur das. Es gilt 60 s und nur fuer GET /api/me.
const TICKET_SECS: u64 = 60;
const MAX_TICKETS: usize = 10_000;
pub const TICKET_HEADER: &str = "X-Arcade-Ticket";

fn conf(app: &App, key: &str, default: &str) -> String {
    let s = std::fs::read_to_string(app.cfg.state.join("config")).unwrap_or_default();
    s.lines().find_map(|l| l.strip_prefix(&format!("{key}="))).map(|v| v.trim().to_string()).unwrap_or_else(|| default.to_string())
}

impl Pub {
    pub fn new(app: &App) -> Pub {
        Pub {
            accounts: Mutex::new(json!({})),
            sessions: Default::default(),
            hits: Default::default(),
            tickets: Default::default(),
            host: conf(app, "PUBLIC_HOST", "arcade.liteworlds.quest"),
        }
    }
    /// Hoechstens `n` Anfragen je `secs` Sekunden fuer diesen Schluessel. Bei einem Nein steht in WAIT, wann wieder etwas geht
    fn limit(&self, key: &str, n: usize, secs: u64) -> bool {
        let mut h = self.hits.lock().unwrap();
        let t = now();
        let v = h.entry(key.to_string()).or_default();
        v.retain(|x| t - *x < secs);
        if v.len() >= n {
            // nicht nur fuer eine Anfrage: bis ein Zwanzigstel der Grenze wieder frei ist
            WAIT.set(v.get((n / 20).min(v.len().saturating_sub(1))).map_or(secs, |x| (x + secs).saturating_sub(t)));
            return false;
        }
        v.push(t);
        if h.len() > 20000 {
            h.retain(|_, v| v.last().map(|x| t - *x < 3600).unwrap_or(false));
        }
        if h.len() > MAX_HIT_KEYS {
            // immer noch zu viele (A-05): nur, wer in den letzten 5 Minuten kam, bleibt gezaehlt
            h.retain(|_, v| v.last().map(|x| t - *x < 300).unwrap_or(false));
        }
        true
    }
    fn session(&self, cookie: &str) -> Option<String> {
        let h = hex::encode(sha256(cookie_of(cookie, COOKIE).as_bytes()));
        let s = self.sessions.lock().unwrap();
        s.get(&h).filter(|(_, exp)| *exp > now()).map(|(pk, _)| pk.clone())
    }
    /// A-08: ein Spiel-Ticket fuer dieses Konto (Cookie-Form "arcade=t<hex>", gilt TICKET_SECS)
    fn new_ticket(&self, pubkey: &str) -> String {
        let mut b = [0u8; 32];
        getrandom::getrandom(&mut b).ok();
        let tok = format!("t{}", hex::encode(b));
        let mut t = self.tickets.lock().unwrap();
        t.retain(|_, (_, exp)| *exp > now());
        while t.len() >= MAX_TICKETS {
            let Some(k) = t.iter().min_by_key(|(_, (_, exp))| *exp).map(|(k, _)| k.clone()) else { break };
            t.remove(&k);
        }
        t.insert(hex::encode(sha256(tok.as_bytes())), (pubkey.to_string(), now() + TICKET_SECS));
        format!("arcade={tok}")
    }
    /// A-08: das Konto zu einem Spiel-Ticket (nur fuer GET /api/me)
    fn ticket(&self, cookie: &str) -> Option<String> {
        let h = hex::encode(sha256(cookie_of(cookie, "arcade").as_bytes()));
        self.tickets.lock().unwrap().get(&h).filter(|(_, exp)| *exp > now()).map(|(pk, _)| pk.clone())
    }
    fn new_session(&self, pubkey: &str) -> String {
        let mut b = [0u8; 32];
        getrandom::getrandom(&mut b).ok();
        let tok = hex::encode(b);
        let mut s = self.sessions.lock().unwrap();
        s.retain(|_, (_, exp)| *exp > now());
        // A-05: voll -> die aelteste Sitzung (kleinster Ablauf) geht
        while s.len() >= MAX_SESSIONS {
            let Some(k) = s.iter().min_by_key(|(_, (_, exp))| *exp).map(|(k, _)| k.clone()) else { break };
            s.remove(&k);
        }
        s.insert(hex::encode(sha256(tok.as_bytes())), (pubkey.to_string(), now() + SESSION_DAYS * 86400));
        tok
    }
    fn end_session(&self, cookie: &str) {
        let mut s = self.sessions.lock().unwrap();
        let Some((pk, _)) = s.remove(&hex::encode(sha256(cookie_of(cookie, COOKIE).as_bytes()))) else { return };
        // A-05: ohne weitere Sitzung und ohne wartenden Claim braucht das Konto keinen Platz im RAM mehr
        let other = s.values().any(|(p, exp)| *p == pk && *exp > now());
        drop(s);
        if !other {
            let mut a = self.accounts.lock().unwrap();
            if a[pk.as_str()]["pending"].is_null() && a[pk.as_str()]["tag"].is_null() {
                if let Some(m) = a.as_object_mut() {
                    m.remove(&pk);
                }
            }
        }
    }
    /// Platz fuer ein neues Konto (A-05): Konten ohne gueltige Sitzung und ohne wartenden Claim gehen zuerst
    fn room_for_account(&self) -> bool {
        let n = self.accounts.lock().unwrap().as_object().map(|m| m.len()).unwrap_or(0);
        if n < MAX_ACCOUNTS {
            return true;
        }
        let live: std::collections::HashSet<String> =
            self.sessions.lock().unwrap().values().filter(|(_, exp)| *exp > now()).map(|(p, _)| p.clone()).collect();
        let mut a = self.accounts.lock().unwrap();
        if let Some(m) = a.as_object_mut() {
            m.retain(|pk, v| live.contains(pk) || !v["pending"].is_null() || !v["tag"].is_null());
            return m.len() < MAX_ACCOUNTS;
        }
        false
    }
}

struct Req<'a> {
    method: &'a str,
    path: &'a str,
    query: &'a str,
    body: &'a Value,
    ip: String,
    cookie: String,
    /// Kopf X-Wallet: der Anfang des Anmelde-Schluessels, fuer den die Seite fragt; leer bei allem, was ihn nicht nennt
    wallet: String,
}

type Out = (u16, Value, Option<String>); // Status, Antwort, Set-Cookie

thread_local! {
    /// Sekunden bis wieder etwas geht, nach dem letzten Nein von `limit` in diesem Faden
    static WAIT: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}
/// "in a minute" oder "in 4 minutes", nach einem Nein von `limit` (G13)
fn in_time() -> String {
    match WAIT.get().div_ceil(60) {
        0 | 1 => "in a minute".into(),
        m => format!("in {m} minutes"),
    }
}
/// Der Satz nach einem Nein von `limit`
pub fn too_many() -> String {
    format!("Too many requests. Please try again {}.", in_time())
}
/// Mehr als `limit` Bytes: der Satz mit der Grenze, die hier wirklich gilt
fn too_large(limit: u64) -> String {
    format!("This is too large: at most {}.", if limit >= 1 << 20 { format!("{} MB", limit >> 20) } else { format!("{} KB", limit >> 10) })
}

/// Eine Absage. "unsure": der Knoten schwieg - beim Senden weiss dann niemand, ob die Zahlung hinausging, und die Seite sieht
/// nach (/api/txstate), statt "try again" zu sagen (Website-Plan 2026-12-26, G9)
fn bad(code: u16, msg: impl Into<String>) -> Out {
    let msg = msg.into();
    let mut v = json!({"error": msg});
    if crate::wallets::unsure(&msg) {
        v["unsure"] = json!(true);
    }
    (code, v, None)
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
    format!("monos-login\n{}\n{nonce}", p.host)
}

fn take_nonce(app: &App, nonce: &str) -> bool {
    app.nonces.lock().unwrap().remove(nonce).is_some()
}

/// Anmelden: Ed25519-Signatur (Konto) und signmessage der ARCADE-Adresse ueber dieselbe frische Zufallszahl. Die Box
/// speichert nichts: Sitzung, Adresse und die mitgegebenen App-Zustimmungen liegen nur im RAM.
fn login(app: &App, p: &Pub, r: &Req) -> Out {
    if !p.limit(&format!("login:{}", r.ip), 30, 300) {
        return bad(429, format!("Too many sign-ins from here. Please try again {}.", in_time()));
    }
    if !p.limit("login:all", LOGINS_PER_MINUTE, 60) {
        return bad(429, "Many people are signing in right now. Please try again in a minute.");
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
    // der Schluessel der Test-Ketten (m/44'/1'/0'/0/0: derselbe fuer tPEP und tARC), fuer die Apps dieser Ketten
    // (Nutzer 2026-12-22: jede App sieht das Wallet ihrer Kette): mit derselben Zufallszahl bewiesen
    let test_key = match (b["testpub"].as_str(), b["testsig"].as_str()) {
        (Some(k), Some(s)) => match test_key_of(k, s, &m) {
            Some(h) => Some(h),
            None => return bad(400, "sign-in signature does not match (reload the page)"),
        },
        _ => None,
    };
    let known_pk = p.accounts.lock().unwrap().get(pk).is_some();
    if !known_pk && !p.room_for_account() {
        return bad(503, "this arcade is full right now, please try again later");
    }
    {
        let mut a = p.accounts.lock().unwrap();
        let known = a.get(pk).filter(|x| x["address"] == addr.as_str()).cloned();
        a[pk] = match known {
            // schon in einem anderen Tab angemeldet: der Claim dieser Sitzung bleibt
            Some(x) => x,
            None => json!({"address": addr, "coinpub": coinpub, "tag": null, "pending": null}),
        };
        if let Some(h) = &test_key {
            a[pk]["test_key"] = json!(h);
            a[pk]["test_pub"] = b["testpub"].clone();
        }
    }
    crate::viewer::set_all(pk, &b["grants"]);
    let tok = p.new_session(pk);
    (200, json!({"ok": true}), Some(tok))
}

/// hash160 (hex) eines oeffentlichen Schluessels, wenn er `message` unterschrieben hat
fn test_key_of(pubkey: &str, sig: &str, message: &str) -> Option<String> {
    let k = hex::decode(pubkey).ok().filter(|k| k.len() == 33)?;
    let h = hash160(&k);
    verify_message(sig, message, &crate::appchain::address("test", &h)).then(|| hex::encode(h))
}

/// Die Adresse eines Kontos auf der Kette einer App (appchain.rs): tPEP und tARC aus dem Schluessel der Test-Ketten,
/// sonst die Kotia-Adresse. None: der Browser hat den Schluessel nicht bewiesen (Seite von vor dem 2026-12-22)
fn address_on(account: &Value, net: &str) -> Option<String> {
    if !crate::appchain::is_app_net(net) {
        return account["address"].as_str().filter(|a| !a.is_empty()).map(String::from);
    }
    let h: [u8; 20] = hex::decode(account["test_key"].as_str()?).ok()?.try_into().ok()?;
    Some(crate::appchain::address(net, &h))
}

/// Anzeige-Name ohne eingeschriebenen @name: guest + 6 Ziffern aus der Adresse (immer gleich, nichts gespeichert)
fn guest_name(addr: &str) -> String {
    let h = sha256(addr.as_bytes());
    format!("guest{:06}", u32::from_be_bytes([h[0], h[1], h[2], h[3]]) % 1_000_000)
}

fn me(app: &App, p: &Pub, pk: &str) -> Out {
    // gerade in einem anderen Tab abgemeldet: kein leeres Konto zeigen
    let Some(a) = p.accounts.lock().unwrap().get(pk).cloned() else { return bad(401, "please sign in") };
    // das Konto in Kotia-Form (derselbe Schluessel, home.rs)
    let addr = crate::home::norm(a["address"].as_str().unwrap_or(""));
    // der Name: die IP, die das Konto am laengsten haelt (MoonBrix, names.rs). Ohne Antwort der letzte bekannte, und
    // "name_unknown" sagt, dass es vielleicht einen gibt
    let (held, unknown) = match crate::names::look(&addr) {
        Ok(n) => (n, false),
        Err(n) => (n, true),
    };
    // Antwortet der Knoten nicht, ist das Guthaben unbekannt (null) und nicht 0 (Website-Plan 2026-12-26, K2)
    let (conf, unconf, silent) = match crate::wallets::coins_on(app, crate::mbx::NET, &addr) {
        Ok(u) => (
            json!(u.iter().filter(|x| x["confirmations"].as_u64().unwrap_or(0) > 0).map(|x| x["sats"].as_u64().unwrap_or(0)).sum::<u64>()),
            json!(u.iter().filter(|x| x["confirmations"].as_u64().unwrap_or(0) == 0).map(|x| x["sats"].as_u64().unwrap_or(0)).sum::<u64>()),
            Value::Null,
        ),
        Err(e) => (Value::Null, Value::Null, json!(e)),
    };
    let guest = if held.is_none() && !unknown { json!(guest_name(&addr)) } else { Value::Null };
    ok(json!({"pubkey": pk, "tag": held, "held": held, "guest": guest, "name_unknown": unknown, "address": addr, "confirmed": conf, "unconfirmed": unconf, "silent": silent,
        "names_ready": crate::names::ready(app), "home": crate::home::describe(),
        "apps": {"test": address_on(&a, "test"), "arctest": address_on(&a, crate::arc::NET)}}))
}



// ------------------------------------------------------------------ Wallet-Seite


// ------------------------------------------------------------------ Messenger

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


fn coinpub_of(p: &Pub, pk: &str, b: &Value, addr: &str) -> Option<Vec<u8>> {
    let stored = p.accounts.lock().unwrap()[pk]["coinpub"].as_str().map(String::from);
    let cp = hex::decode(stored.or_else(|| b["coinpub"].as_str().map(String::from))?).ok()?;
    (cp.len() == 33 && crate::home::key_hash(addr) == Some(hash160(&cp))).then_some(cp)
}



/// Alle Tabs eines Browsers teilen sich eine Sitzung. Oeffnet einer davon ein anderes Wallet, gilt das sofort auch fuer die anderen;
/// damit dort nichts im falschen landet, nennt die Seite bei jeder Anfrage ihr Wallet (Website-Plan Paket 4)
fn other_wallet(named: &str, pk: &str) -> bool {
    !named.is_empty() && !pk.starts_with(named)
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
                return bad(429, too_many());
            }
            let (c, v) = challenge(app);
            if c != 200 {
                return (c, v, None);
            }
            let nonce = v["nonce"].as_str().unwrap_or("").to_string();
            ok(json!({"nonce": nonce, "message": login_message(p, &nonce)}))
        }
        // die Apps, die der Betreiber eingeschaltet hat (oeffentlich, ohne Anmeldung)
        // find=: eine App zu ihrer Kennung oder zu einer Karte, auch der einer aelteren Version (alte Links, D10)
        ("GET", "/api/apps") => match r.query.split('&').find_map(|kv| kv.strip_prefix("find=")) {
            Some(t) => {
                let mut a = crate::apps::find(app, &crate::explorer::pct_decode(t)).unwrap_or(Value::Null);
                if let Some(l) = a["id"].as_str().and_then(|id| crate::apps::listed(app)["apps"].as_array()?.iter().find(|x| x["id"] == id).cloned()) {
                    a = l;
                }
                ok(json!({"app": a}))
            }
            None => ok(crate::apps::listed(app)),
        },
        // der oeffentliche Feed (social.rs): jeder darf lesen; angemeldet steht dabei, was von einem selbst ist
        ("GET", x) if x.starts_with("/api/social/") => {
            if !p.limit(&format!("feed:{}", r.ip), 1200, 3600) {
                return bad(429, too_many());
            }
            let me = me_pk.as_deref().and_then(|pk| address_on(&p.accounts.lock().unwrap()[pk], crate::arc::NET));
            let args = r.query.split('&').find_map(|kv| kv.strip_prefix("args=")).map_or(Ok(json!({})), |a| serde_json::from_str(&crate::explorer::pct_decode(a)));
            let Ok(args) = args else { return bad(400, "args must be a JSON object") };
            match crate::social::read(app, me.as_deref(), &x[12..], args) {
                Ok(v) => ok(json!({"result": v})),
                Err((c, e)) => bad(c, e),
            }
        }
        // die Heimat-Chain (crypto.js setHome: Adressform, Signatur-Praefix), oeffentlich
        ("GET", "/api/home") => ok(crate::home::describe()),
        ("POST", "/api/login") => login(app, p, r),
        // A-08: Spiel-Ticket fuer das LWQ-Haus. Caddy fragt hier beim Verbinden (forward_auth) und reicht dem Haus nur das
        // Ticket weiter (Kopf X-Arcade-Ticket -> Cookie). Ohne Sitzung ein leeres Ticket: das Haus sieht dann "nicht
        // angemeldet", nie das Cookie des Browsers.
        ("GET", "/api/lwq-ticket") => {
            if !p.limit(&format!("ticket:{}", r.ip), 120, 60) {
                return bad(429, too_many());
            }
            let t = me_pk.as_deref().map(|pk| p.new_ticket(pk)).unwrap_or_else(|| "arcade=none".into());
            ok(json!({"ticket": t}))
        }
        // das Haus fragt mit dem Ticket, wer das ist (nur diese eine Frage)
        ("GET", "/api/me") if me_pk.is_none() && p.ticket(&r.cookie).is_some() => {
            let pk = p.ticket(&r.cookie).unwrap_or_default();
            if p.accounts.lock().unwrap().get(&pk).is_none() {
                return bad(401, "please sign in");
            }
            me(app, p, &pk)
        }
        // Web Push (swaps.rs): der Service Worker quittiert eine Zustellung (ohne Anmeldung; nur die zufaellige id zaehlt)
        ("POST", "/api/push/ack") => {
            if !p.limit(&format!("pushack:{}", r.ip), 600, 3600) {
                return bad(429, too_many());
            }
            ok(crate::swaps::ack(r.body))
        }
        ("POST", "/api/logout") => {
            p.end_session(&r.cookie);
            (200, json!({"ok": true}), Some(String::new()))
        }
        (_, path) if path.starts_with("/api/") => {
            let Some(pk) = me_pk else { return bad(401, "please sign in") };
            if other_wallet(&r.wallet, &pk) {
                return (409, json!({"error": "another wallet is signed in", "wallet": pk}), None);
            }
            // Lebenszeichen fuer die Erreichbarkeit im Swap-Markt (swaps.rs, 3 h); die Konten bleiben dabei nicht gesperrt
            let from = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().map(String::from);
            if let Some(a) = from {
                crate::swaps::seen(&a);
            }
            // Atomic Swaps (Testnet, swaps.rs): Markt, Angebot, Annehmen, Sperren, vorsignierte Ausgaben, Push-Abo
            if path == "/api/swaps" || path.starts_with("/api/swaps/") {
                if !p.limit(&format!("swaps:{pk}"), 1200, 3600) {
                    return bad(429, too_many());
                }
                let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                if addr.is_empty() {
                    return bad(409, "this account has no address");
                }
                // dieselbe Person im Orderbuch auf ARCADE (bewiesen beim Anmelden, wie in der Arcade-Ebene)
                let arc = address_on(&p.accounts.lock().unwrap()[pk.as_str()], crate::arc::NET);
                let op = path.strip_prefix("/api/swaps").unwrap_or("").trim_start_matches('/');
                return match crate::swaps::api(app, &addr, arc, &p.host, r.method, op, r.query, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Speicher eingeschriebener Seiten (pagestore.rs), vom App-Fenster fuer die Seite gefragt
            if let Some(t) = path.strip_prefix("/api/storage/") {
                let t = crate::explorer::pct_decode(t);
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
                let mut v = crate::sendreq::waiting(app, &pk, &card);
                if let Some(l) = v["requests"].as_array_mut() {
                    l.extend(crate::repoask::waiting(&pk, &card));
                }
                return ok(v);
            }
            if let Some(rest) = path.strip_prefix("/api/sendreqs/") {
                if r.method != "POST" {
                    return bad(405, "POST");
                }
                let key = p.accounts.lock().unwrap()[pk.as_str()]["test_pub"].as_str().and_then(|k| hex::decode(k).ok());
                let res = match rest.split_once('/') {
                    // Arbeit an einem Repo (repoask.rs): dieselbe Karte, bis zu zwei Transaktionen
                    // `rate`: der Satz des Nutzers auf ARCADE, wo die Gebuehr beim Bau feststeht (arcpay.rs)
                    Some((id, "build")) => crate::arcpay::at_rate(crate::arc::NET, &r.body["rate"], || {
                        if crate::repoask::has(id) { crate::repoask::build(app, &pk, id) } else { crate::sendreq::build(app, &pk, id, key.as_deref(), r.body) }
                    }),
                    Some((id, "send")) if crate::repoask::has(id) => crate::repoask::send(app, &pk, id, r.body),
                    Some((id, "deny")) if crate::repoask::has(id) => crate::repoask::deny(app, &pk, id),
                    Some((id, "send")) => crate::sendreq::send(app, &pk, id, r.body),
                    Some((id, "deny")) => crate::sendreq::deny(app, &pk, id),
                    _ => Err((404, "unknown".to_string())),
                };
                return match res {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Spielstand je Gegenstand (arcade.state): die Seite fragt ihr Fenster, das Fenster stellt die Bitte (sendreq.rs)
            if path == "/api/state" && r.method == "POST" {
                if !p.limit(&format!("state:{pk}"), 60, 3600) {
                    return bad(429, too_many());
                }
                let card = r.body["card"].as_str().unwrap_or("").to_ascii_lowercase();
                let Some((_, page)) = crate::viewer::enabled_app(app, &card) else { return bad(404, "this app is not enabled here") };
                if !crate::viewer::wallet_allowed(app, &pk, &card) {
                    return bad(403, "give this app wallet access first (arcade.access.wallet())");
                }
                let net = crate::appchain::of_page(&page);
                let Some(address) = address_on(&p.accounts.lock().unwrap()[pk.as_str()], net) else {
                    return bad(409, "sign in again: this app needs your wallet of its own chain");
                };
                let args = json!({"page": page, "items": r.body["items"]});
                let t = crate::viewer::Ticket { account: pk.clone(), address, net, card, page, exp: 0 };
                let (code, v) = crate::sendreq::file_plan(app, &t, "state", "state", args);
                return (code, v, None);
            }
            // Gewinne abholen (claim.rs): planen (Karte), nach dem Ja mit den im Browser signierten eigenen Coins senden,
            // und die Startwerte des Schiedsrichters
            if let Some(op) = path.strip_prefix("/api/claims/") {
                if r.method != "POST" {
                    return bad(405, "POST");
                }
                if !p.limit(&format!("claim:{pk}"), 120, 3600) {
                    return bad(429, too_many());
                }
                let card = r.body["card"].as_str().unwrap_or("").to_ascii_lowercase();
                let Some((_, page)) = crate::viewer::enabled_app(app, &card) else { return bad(404, "this app is not enabled here") };
                if !crate::viewer::wallet_allowed(app, &pk, &card) {
                    return bad(403, "give this app wallet access first (arcade.access.wallet())");
                }
                let net = crate::appchain::of_page(&page);
                let Some(me) = address_on(&p.accounts.lock().unwrap()[pk.as_str()], net) else {
                    return bad(409, "sign in again: this app needs your wallet of its own chain");
                };
                let w = crate::claim::Who { account: &pk, address: &me, net, page: &page };
                return match crate::arcpay::at_rate(net, &r.body["rate"], || crate::claim::api(app, &w, op, r.body)) {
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
                    return bad(429, too_many());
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
                    return bad(429, too_many());
                }
                let card = r.body["card"].as_str().unwrap_or("").to_ascii_lowercase();
                let Some((_, page)) = crate::viewer::enabled_app(app, &card) else { return bad(404, "this app is not enabled here") };
                let net = crate::appchain::of_page(&page);
                let Some(addr) = address_on(&p.accounts.lock().unwrap()[pk.as_str()], net) else {
                    return bad(409, "reload the Arcade tab and sign in again: this app needs your wallet of its own chain");
                };
                let (ticket, exp) = crate::viewer::mint(app, &pk, &addr, net, &card, &page);
                return ok(json!({"ok": true, "ticket": ticket, "page": page, "expires": exp, "net": net, "address": addr}));
            }
            // Beitraege, Likes, Antworten, Trinkgeld, Folgen einer App (arcade.feed, arcade.social; social.rs): immer auf
            // ARCADE, gleich auf welcher Kette die App steht
            // /api/svcpay: Guthaben bei einem Dienst kaufen (arcade.llm, arcade.svc): eine Zahlung auf ARCADE mit dem Vermerk,
            // den der Dienst nennt; gesendet wird erst nach der Karte (sendreq.rs)
            if let Some(op) = path.strip_prefix("/api/social/").or((path == "/api/svcpay").then_some("")).filter(|_| r.method == "POST") {
                if !p.limit(&format!("social:{pk}"), 120, 3600) {
                    return bad(429, too_many());
                }
                let card = r.body["card"].as_str().unwrap_or("").to_ascii_lowercase();
                let Some((_, page)) = crate::viewer::enabled_app(app, &card) else { return bad(404, "this app is not enabled here") };
                if !crate::viewer::wallet_allowed(app, &pk, &card) {
                    return bad(403, "give this app wallet access first (arcade.access.wallet())");
                }
                let Some(address) = address_on(&p.accounts.lock().unwrap()[pk.as_str()], crate::arc::NET) else {
                    return bad(409, "reload the Arcade tab and sign in again: this needs your tARC address");
                };
                let t = crate::viewer::Ticket { account: pk.clone(), address, net: crate::arc::NET, card, page, exp: 0 };
                let (code, v) = if op.is_empty() { crate::sendreq::file_credit(app, &t, &r.body) } else { crate::social::write(app, &t, op, r.body["args"].clone()) };
                return (code, v, None);
            }
            // Die Arcade-Ebene (arclayer.rs, Nutzer 2026-12-23): @name und Messenger von arcade-v1 auf tARC
            if let Some(op) = path.strip_prefix("/api/arc/") {
                if !p.limit(&format!("arc:{pk}"), 2400, 3600) {
                    return bad(429, too_many());
                }
                let Some(addr) = address_on(&p.accounts.lock().unwrap()[pk.as_str()], crate::arc::NET) else {
                    return bad(409, "reload the page and sign in again: the Arcade layer needs your tARC address");
                };
                return match crate::arclayer::api(app, &addr, r.method, op, r.query, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Ordinals on tLTC and tBTC (ord.rs, user 2026-12-11): what the tab shows, previews; offers follow
            if let Some(op) = path.strip_prefix("/api/ord/") {
                if !p.limit(&format!("ord:{pk}"), 1200, 3600) {
                    return bad(429, too_many());
                }
                let pk = pk.to_string();
                return match crate::ord::api(app, &pk, r.method, op, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Karten-Packs (packs.rs, Nutzer 2026-12-31)
            if let Some(op) = path.strip_prefix("/api/packs/") {
                if !p.limit(&format!("packs:{pk}"), 1200, 3600) {
                    return bad(429, too_many());
                }
                let addr = crate::home::norm(p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or(""));
                return match crate::packs::api(app, &pk, &addr, r.method, op, r.query, r.body) {
                    Ok(v) => ok(v),
                    Err((c, e)) => bad(c, e),
                };
            }
            // Coins von den alten Arcade-Adressen umziehen (oldaddr.rs, Nutzer 2026-12-25); gesendet wird ueber /api/chainsend
            if let ("POST", Some(op)) = (r.method, path.strip_prefix("/api/old/")) {
                if !p.limit(&format!("old:{pk}"), 600, 3600) {
                    return bad(429, too_many());
                }
                let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                return match match op {
                    "find" => crate::oldaddr::find(r.body),
                    "offer" => crate::oldaddr::offer(app, &addr, r.body),
                    _ => return bad(404, "unknown"),
                } {
                    Ok(v) => ok(v),
                    Err(e) => bad(400, e),
                };
            }
            // OmniLite auf Litecoin-Testnet (omni.rs): Lesen, Token der Wallet, Angebote fuer alle Sende-Funktionen;
            // gesendet wird ueber /api/chainsend (dieselbe Pruefung: genau das Angebot)
            if let Some(op) = path.strip_prefix("/api/omni/") {
                if !p.limit(&format!("omni:{pk}"), 1200, 3600) {
                    return bad(429, too_many());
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
                    // show=1: nur zum Ansehen, auch solange der Index nachzieht (dann mit height und tip)
                    if q("show=") == "1" {
                        return match crate::wallets::coins_shown(app, &q("chain="), &q("addr=")) {
                            Ok(v) => ok(v),
                            Err(e) => bad(409, e),
                        };
                    }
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
                    // weitere Adressen desselben Accounts, wenn "from" nicht reicht (Legacy, Nested, Native: hoechstens zwei andere)
                    let also: Vec<&str> = b["also"].as_array().into_iter().flatten().filter_map(Value::as_str).take(3).collect();
                    match crate::wallets::pay_offer(app, &addr, b["chain"].as_str().unwrap_or(""), b["from"].as_str().unwrap_or(""), &also, b["to"].as_str().unwrap_or(""), amount, all, b["fee"].as_u64().unwrap_or(0), b["pegin"].as_str()) {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
                // Coins einer Adresse zusammenlegen (wallets.rs merge_offers, Nutzer 2026-12-26); gesendet wird ueber /api/chainsend
                ("POST", "/api/chainmerge") => {
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    let b = r.body;
                    let fees: Vec<u64> = b["fees"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                    match crate::wallets::merge_offers(app, &addr, b["chain"].as_str().unwrap_or(""), b["from"].as_str().unwrap_or(""), &fees) {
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
                // MWEB -> MWEB und Peg-out (mweb.rs, Nutzer 2026-12-21): im Browser gebaut und signiert, nur weitergegeben
                ("POST", "/api/mwebsend") => {
                    if !p.limit(&format!("mwebsend:{pk}"), 60, 3600) {
                        return bad(429, too_many());
                    }
                    match crate::mweb::send(r.body["chain"].as_str().unwrap_or(""), r.body["hex"].as_str().unwrap_or("")) {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
                // Faucet (faucet.rs, Nutzer 2026-12-22 und 2026-12-30): Stand bzw. Auszahlung; KOT immer an die Adresse dieser
                // Anmeldung, Test-Coins an die, die die Seite nennt
                ("GET", "/api/faucet") | ("POST", "/api/faucet") => {
                    let claim = r.method == "POST";
                    let (key, n) = if claim { (format!("faucet-claim:{pk}"), 20) } else { (format!("faucet:{pk}"), 2400) };
                    if !p.limit(&key, n, 3600) {
                        return bad(429, too_many());
                    }
                    let addr = crate::home::norm(p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or(""));
                    if addr.is_empty() || r.ip == "lokal" {
                        return bad(409, "The faucet needs your Kotia address and your network.");
                    }
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or_default();
                    let b = |k: &str| r.body[k].as_str().unwrap_or("");
                    let (chain, to) = if claim { (b("chain"), b("to")) } else { (q("chain="), q("to=")) };
                    let chain = if chain.is_empty() { "kot" } else { chain };
                    match crate::faucet::ask(app, chain, if claim { "claim" } else { "status" }, &addr, to, &r.ip) {
                        Ok(v) => ok(v),
                        Err(e) => bad(503, e),
                    }
                }
                // name.tld auf jeder Coin (wallets.rs pay_to: Kotia = IP-Besitzer, sonst sein Wallet-Beweis)
                // die echte Staubgrenze fuer eine Adresse (wallets::dust_of), fuer die Preis-Pruefung der Seite (Nutzer 2026-12-20)
                // MWEB (mweb.rs, Nutzer 2026-12-21): der ganze Index fuer jeden gleich, die Seite scannt selbst
                ("GET", "/api/mweb") => {
                    if !p.limit(&format!("mweb:{pk}"), 6000, 3600) {
                        return bad(429, too_many());
                    }
                    match crate::mweb::api(&r.query) {
                        Ok(v) => ok(v),
                        Err(e) => bad(409, e),
                    }
                }
                ("GET", "/api/dust") => {
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or_default().to_string();
                    match crate::wallets::dust_for(&q("chain="), &q("address=")) {
                        Ok(d) => ok(json!({"dust": d})),
                        Err(e) => ok(json!({"error": e})),
                    }
                }
                ("GET", "/api/payto") => {
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or_default().to_string();
                    match crate::wallets::pay_to(app, &q("chain="), &q("to=")) {
                        Ok(a) => ok(json!({"address": a})),
                        Err(e) => ok(json!({"error": e})),
                    }
                }
                // MoonBrix auf Kotia (mbx.rs, Plan S4): lesen ...
                ("POST", "/api/mb") => {
                    let m = r.body["method"].as_str().unwrap_or("");
                    match crate::mbx::read(r.body["net"].as_str(), m, r.body["params"].clone()) {
                        Ok(v) => ok(json!({"result": v})),
                        Err(e) => bad(400, e),
                    }
                }
                // ging diese Transaktion hinaus? (waiting.rs, PB2)
                ("GET", "/api/txstate") => {
                    let q = |k: &str| r.query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or("");
                    if !p.limit(&format!("txstate:{pk}"), 1200, 3600) {
                        return bad(429, too_many());
                    }
                    match crate::waiting::state(q("chain="), q("txid=")) {
                        Ok(v) => ok(v),
                        Err(e) => bad(503, e),
                    }
                }
                // dasselbe fuer viele auf einmal (Activity der Seite): {"list": [[Kette, txid], ...]}, hoechstens 50
                ("POST", "/api/txstate") => {
                    if !p.limit(&format!("txstate:{pk}"), 1200, 3600) {
                        return bad(429, too_many());
                    }
                    ok(crate::waiting::states(&r.body["list"]))
                }
                // wartet diese Zahlung schon auf ihren Block? (waiting.rs, LW1)
                ("POST", "/api/paying") => {
                    if !p.limit(&format!("paying:{pk}"), 1200, 3600) {
                        return bad(429, too_many());
                    }
                    match crate::waiting::api(r.body) {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
                // ... ein vom Browser kodierter Befehl als Angebot (gesendet ueber /api/chainsend) und die Coins fuer die
                // Teile einer grossen Datei (mbx::split)
                ("POST", "/api/mbtx" | "/api/mbsplit") => {
                    if !p.limit(&format!("mbtx:{pk}"), 600, 3600) {
                        return bad(429, too_many());
                    }
                    let addr = p.accounts.lock().unwrap()[pk.as_str()]["address"].as_str().unwrap_or("").to_string();
                    match if path == "/api/mbtx" { crate::mbx::offer(app, &addr, r.body) } else { crate::mbx::split(app, &addr, r.body) } {
                        Ok(v) => ok(v),
                        Err(e) => bad(400, e),
                    }
                }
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
    // Sicherheits-Fix 2026-12-20 (A-02/A-03): mehrere Worker lesen Anfragen (ein langsamer Body haelt nicht mehr alle
    // auf); die Routen selbst laufen weiter eine nach der anderen (ROUTE), wie vorher, damit sich nichts ueberholt
    // (Konten, Claims, Startguthaben) - ausser reinen Abfragen (only_reads, Nutzer 2026-12-26). Endet der Accept-Faden von tiny_http (z.B. keine fds mehr), endet der Prozess:
    // admin-supervise startet ihn neu, statt dass 8091 still tot bleibt.
    let server = Arc::new(server);
    let route_lock = Arc::new(Mutex::new(()));
    let workers: Vec<_> = (0..PUBLIC_WORKERS)
        .map(|_| {
            let (server, app, p, route_lock) = (server.clone(), app.clone(), p.clone(), route_lock.clone());
            std::thread::spawn(move || loop {
                match server.recv() {
                    Ok(req) => one(&app, &p, &route_lock, req),
                    Err(e) => {
                        log(&format!("oeffentlich: Annahme beendet ({e}) - Prozess endet, admin-supervise startet neu"));
                        std::process::exit(1);
                    }
                }
            })
        })
        .collect();
    for w in workers {
        let _ = w.join();
    }
}

/// Wie viele Anfragen 8091 zugleich lesen darf (Sicherheits-Fix 2026-12-20, A-02); seit reine Abfragen nebeneinander laufen
/// (2026-12-26), belegt jede einen Worker bis zu ihrer Antwort: 16 statt 8
const PUBLIC_WORKERS: usize = 16;

/// Reine Abfragen (Nutzer 2026-12-26, Ladezeiten: "Reine Abfragen warten nicht mehr aufeinander, alles andere laeuft weiter
/// nacheinander"): sie aendern weder Konten noch Angebote noch sonst etwas auf der Box. Was hier NICHT steht, wartet auf
/// die Anfrage davor - neue Wege gehoeren nur hierher, wenn sie wirklich nur lesen.
fn only_reads(method: &str, path: &str) -> bool {
    match method {
        "GET" => {
            matches!(path, "/api/home" | "/api/apps" | "/api/me" | "/api/chainparams" | "/api/feehint" | "/api/txstate" | "/api/wallets" | "/api/coins" | "/api/mweb"
                | "/api/dust" | "/api/payto" | "/api/faucet" | "/api/swaps" | "/api/omni/status" | "/api/packs/state" | "/api/packs/cards")
                || path.strip_prefix("/api/arc/").is_some_and(|op| {
                    matches!(op, "me" | "msgs" | "waiting" | "name" | "payto" | "profile" | "follows" | "search" | "contacts" | "history")
                })
                || path.starts_with("/api/social/")
        }
        "POST" => matches!(path, "/api/wallets" | "/api/mb" | "/api/paying" | "/api/txstate" | "/api/old/find" | "/api/omni/wallet" | "/api/omni/q" | "/api/ord/view"
            | "/api/ord/content" | "/api/ord/check" | "/api/ord/mapblock"),
        _ => false,
    }
}

/// Senden auf eine geliehene Kette wartet auf fremde Arcades, bis zu einer Minute: das haelt keinen anderen auf (Website-Plan
/// 2026-12-26, G3 - nur das, alles andere bleibt nacheinander). Doppelt senden kann es nicht: das Angebot nimmt pay_send
/// heraus, bevor es sendet.
fn waits_for_others(app: &App, r: &Req) -> bool {
    r.method == "POST" && match r.path {
        "/api/chainsend" => r.body["offer"].as_str().is_some_and(|id| crate::wallets::offer_is_lent(app, id)),
        "/api/swaps/locksend" | "/api/swaps/sign" => crate::swaps::sends_lent(app, r.path, r.body),
        _ => false,
    }
}

fn one(app: &Arc<App>, p: &Arc<Pub>, route_lock: &Mutex<()>, mut req: tiny_http::Request) {
    {
        let mut body = String::new();
        // Ord: a file up to ~397,000 bytes (base64) and its reveal (hex) fit in 1 MiB (ord.rs); a MoonBrix command on Kotia
        // up to 90,000 bytes (hex) and its transaction too (2026-12-25: files over 80,000 bytes failed); everything else 160 KiB
        let big = ["/api/ord/", "/api/mbtx", "/api/chainsend"].iter().any(|p| req.url().starts_with(p));
        let limit = if big { 1024 * 1024 } else { 160 * 1024 };
        let _ = req.as_reader().take(limit + 1).read_to_string(&mut body);
        let large = body.len() as u64 > limit;
        let body: Value = if large { Value::Null } else { serde_json::from_str(&body).unwrap_or(Value::Null) };
        let hdr = |name: &'static str| {
            req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string()).unwrap_or_default()
        };
        // Caddy setzt X-Forwarded-For (fremde Angaben des Clients verwirft es); direkt kommt hier niemand hin
        let ip = net_key(hdr("X-Forwarded-For").split(',').next().unwrap_or("").trim());
        let cookie = hdr("Cookie");
        let url = req.url().to_string();
        let (path, query) = url.split_once('?').unwrap_or((url.as_str(), ""));
        let r = Req { method: req.method().as_str(), path, query, body: &body, ip: if ip.is_empty() { "lokal".into() } else { ip }, cookie, wallet: hdr("X-Wallet") };
        let (code, v, set) = if large {
            bad(413, too_large(limit))
        } else {
            let _one_at_a_time = (!only_reads(r.method, r.path) && !waits_for_others(app, &r)).then(|| route_lock.lock().unwrap_or_else(|e| e.into_inner()));
            route(app, p, &r)
        };
        let mut resp = tiny_http::Response::from_string(v.to_string())
            .with_status_code(code)
            .with_header("Content-Type: application/json; charset=utf-8".parse::<tiny_http::Header>().unwrap())
            .with_header("Cache-Control: no-store".parse::<tiny_http::Header>().unwrap());
        // A-08: das Spiel-Ticket als Kopf, den Caddy (forward_auth copy_headers) dem Haus als Cookie weitergibt
        if r.path == "/api/lwq-ticket" {
            if let Some(t) = v["ticket"].as_str().filter(|t| t.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'=')) {
                if let Ok(h) = format!("{TICKET_HEADER}: {t}").parse::<tiny_http::Header>() {
                    resp = resp.with_header(h);
                }
            }
        }
        if let Some(tok) = set {
            let c = if tok.is_empty() {
                format!("Set-Cookie: {COOKIE}=; Path=/; HttpOnly; Secure; SameSite=Strict; Max-Age=0")
            } else {
                format!("Set-Cookie: {COOKIE}={tok}; Path=/; HttpOnly; Secure; SameSite=Strict")
            };
            resp = resp.with_header(c.parse::<tiny_http::Header>().unwrap());
        }
        let _ = req.respond(resp);
    }
}

/// Die Konten, fuer andere Teile dieses Dienstes (rt.rs: wer tritt einem Raum bei)
static PUB: std::sync::OnceLock<Arc<Pub>> = std::sync::OnceLock::new();

/// Das angemeldete Konto zu diesem Cookie-Kopf: (Anmeldeschluessel, Pepecoin-Testnet-Adresse)
/// Das angemeldete Konto: (Schluessel, Adresse auf der Kette `net`)
/// Bremse fuer Wege ausserhalb dieses Servers (rt.rs): hoechstens `n` in `secs` Sekunden
pub fn allow(key: &str, n: usize, secs: u64) -> bool {
    PUB.get().is_some_and(|p| p.limit(key, n, secs))
}

pub fn account_of(cookie: &str, net: &str) -> Option<(String, String)> {
    let p = PUB.get()?;
    let pk = p.session(cookie)?;
    let addr = address_on(p.accounts.lock().unwrap().get(&pk)?, net)?;
    Some((pk, addr))
}

#[cfg(test)]
mod login_tests {
    use super::*;

    #[test]
    fn an_app_sees_the_address_of_its_own_chain() {
        let h = [9u8; 20];
        let a = json!({"address": crate::home::address(&[1; 20]), "test_key": hex::encode(h)});
        assert_eq!(address_on(&a, "test"), Some(crate::b58check(113, &h)));
        assert_eq!(address_on(&a, crate::arc::NET), Some(crate::b58check(crate::arc::params().p2pkh_version, &h)));
        assert_eq!(address_on(&a, "kot"), Some(crate::home::address(&[1; 20])));
        // ohne bewiesenen Schluessel: keine Adresse, nie die von Kotia
        let old = json!({"address": crate::home::address(&[1; 20])});
        assert_eq!(address_on(&old, "test"), None);
        assert_eq!(address_on(&old, "kot"), Some(crate::home::address(&[1; 20])));
        assert_eq!(test_key_of(&"02".repeat(33), "AAAA", "m"), None);
    }

    /// Wer sein Wallet nennt, bekommt nur Antworten dafuer; wer keines nennt (LWQ, aeltere offene Seiten), wie bisher
    #[test]
    fn a_page_only_acts_for_its_own_wallet() {
        let pk = "02a1b2c3d4e5f60718293a4b5c6d7e8f";
        assert!(!other_wallet("", pk) && !other_wallet(&pk[..16], pk) && !other_wallet(pk, pk));
        assert!(other_wallet("02a1b2c3d4e5f606", pk) && other_wallet("03a1b2c3d4e5f607", pk) && other_wallet(&format!("{pk}00"), pk));
    }

    #[test]
    fn guest_number_comes_from_the_address() {
        let a = guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sQ");
        assert!(a.starts_with("guest") && a.len() == 11 && a[5..].bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(a, guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sQ"));
        assert_ne!(a, guest_name("AXk2WqfVp1xR8u3n5vHcLm7tYbZr9dE4sR"));
    }

    /// A-05: IPv6 zaehlt je /64, IPv4 je Adresse; IPv4 in IPv6 wie IPv4
    #[test]
    fn limits_count_ipv6_per_64() {
        assert_eq!(net_key("2003:d0:af2b:c900:1:2:3:4"), net_key("2003:d0:af2b:c900:ffff:ffff:ffff:ffff"));
        assert_ne!(net_key("2003:d0:af2b:c900::1"), net_key("2003:d0:af2b:c901::1"));
        assert_eq!(net_key("84.174.251.125"), "84.174.251.125");
        assert_eq!(net_key("::ffff:84.174.251.125"), "84.174.251.125");
        assert_eq!(net_key(""), "");
    }

    fn pub_for_test() -> Pub {
        Pub {
            accounts: Mutex::new(json!({})),
            sessions: Default::default(),
            hits: Default::default(),
            tickets: Default::default(),
            host: "test".into(),
        }
    }

    /// Was etwas aendert (Anmeldung, Angebote, Senden, Zustimmungen, Abos, Faucet-Claim), laeuft weiter eine Anfrage nach der
    /// anderen; ein Weg, den es nicht gibt, auch
    #[test]
    fn only_questions_run_side_by_side() {
        for (m, p) in [("GET", "/api/me"), ("GET", "/api/coins"), ("POST", "/api/wallets"), ("POST", "/api/mb"), ("POST", "/api/paying"), ("GET", "/api/feehint"), ("GET", "/api/txstate"),
            ("GET", "/api/arc/msgs"), ("GET", "/api/arc/history"), ("POST", "/api/txstate"), ("GET", "/api/social/feed_posts"), ("POST", "/api/ord/view"), ("POST", "/api/omni/q")] {
            assert!(only_reads(m, p), "{m} {p} liest nur");
        }
        for (m, p) in [("GET", "/api/challenge"), ("POST", "/api/login"), ("POST", "/api/logout"), ("POST", "/api/me"), ("GET", "/api/lwq-ticket"),
            ("POST", "/api/chainpay"), ("POST", "/api/chainmerge"), ("POST", "/api/chainsend"), ("POST", "/api/mwebsend"), ("POST", "/api/mbtx"),
            ("POST", "/api/mbsplit"), ("POST", "/api/faucet"), ("POST", "/api/swaps"), ("POST", "/api/swaps/offer"), ("GET", "/api/swaps/probe"),
            ("POST", "/api/push/ack"), ("POST", "/api/old/offer"), ("POST", "/api/omni/offer"), ("POST", "/api/omni/send"), ("POST", "/api/omni/reclaim"),
            ("POST", "/api/ord/send"), ("POST", "/api/ord/etchings"), ("POST", "/api/ord/taproot"), ("POST", "/api/ord/inscribe"), ("POST", "/api/ord/mb"),
            ("POST", "/api/arc/me"), ("POST", "/api/arc/profile"), ("POST", "/api/arc/contact"), ("POST", "/api/arc/claim"), ("POST", "/api/arc/send"),
            ("POST", "/api/social/post"), ("POST", "/api/svcpay"), ("POST", "/api/viewer"), ("GET", "/api/sendreqs"), ("POST", "/api/state"),
            ("POST", "/api/storage/x"), ("GET", "/api/access"), ("DELETE", "/api/me"), ("GET", "/api/coins/"), ("GET", "/")] {
            assert!(!only_reads(m, p), "{m} {p} wartet");
        }
    }

    /// Wer zu oft fragt, liest, wann es weitergeht; nach dieser Zeit geht es dann auch wirklich (G13)
    #[test]
    fn a_limit_says_when_it_ends() {
        let p = pub_for_test();
        assert!((0..40).all(|_| p.limit("a", 40, 3600)));
        assert!(!p.limit("a", 40, 3600));
        assert_eq!(too_many(), "Too many requests. Please try again in 60 minutes.");
        // die ersten drei sind fast eine Stunde alt: gleich geht wieder mehr als eine
        for x in &mut p.hits.lock().unwrap().get_mut("a").unwrap()[..3] {
            *x -= 3410;
        }
        assert!(!p.limit("a", 40, 3600));
        assert_eq!(too_many(), "Too many requests. Please try again in 4 minutes.");
        for x in &mut p.hits.lock().unwrap().get_mut("a").unwrap()[..3] {
            *x -= 150;
        }
        assert!(!p.limit("a", 40, 3600));
        assert_eq!(too_many(), "Too many requests. Please try again in a minute.");
        for x in &mut p.hits.lock().unwrap().get_mut("a").unwrap()[..3] {
            *x -= 60;
        }
        assert!(p.limit("a", 40, 3600) && p.limit("a", 40, 3600));
        assert_eq!((too_large(160 << 10).as_str(), too_large(1 << 20).as_str()), ("This is too large: at most 160 KB.", "This is too large: at most 1 MB."));
    }

    /// A-08: ein Spiel-Ticket ist keine Sitzung, ein Sitzungs-Token kein Ticket; abgelaufen gilt es nicht
    #[test]
    fn a_game_ticket_is_not_a_session() {
        let p = pub_for_test();
        let sess = p.new_session("pkA");
        let t = p.new_ticket("pkA");
        assert!(t.starts_with("arcade=t"));
        assert_eq!(p.ticket(&t).as_deref(), Some("pkA"));
        assert_eq!(p.session(&t), None, "ein Ticket oeffnet keine Sitzung");
        assert_eq!(p.session(&t.replace("arcade=", &format!("{COOKIE}="))), None, "auch nicht unter dem anderen Namen");
        assert_eq!(p.ticket(&format!("arcade={sess}")), None, "eine Sitzung ist kein Ticket");
        // die Sitzung gilt nur unter ihrem Namen, auch neben anderen Cookies; das alte Cookie ("arcade") ist keine mehr (K11)
        assert_eq!(p.session(&format!("a=1; {COOKIE}={sess}; arcade=x")).as_deref(), Some("pkA"));
        assert!(p.session(&format!("arcade={sess}")).is_none() && p.session(&format!("x{COOKIE}={sess}")).is_none() && p.session("").is_none());
        assert_eq!(p.ticket(&format!("{COOKIE}={sess}; {t}")).as_deref(), Some("pkA"));
        assert_eq!(p.ticket("arcade=none"), None);
        // abgelaufen
        for v in p.tickets.lock().unwrap().values_mut() {
            v.1 = now() - 1;
        }
        assert_eq!(p.ticket(&t), None);
    }

    /// A-05: Abmelden raeumt das Konto aus dem RAM, wenn keine andere Sitzung und kein Claim wartet
    #[test]
    fn logout_frees_the_account() {
        let p = pub_for_test();
        p.accounts.lock().unwrap()["pkA"] = json!({"address": "x", "tag": null, "pending": null});
        let s1 = p.new_session("pkA");
        let s2 = p.new_session("pkA");
        p.end_session(&format!("{COOKIE}={s1}"));
        assert!(p.accounts.lock().unwrap().get("pkA").is_some(), "zweite Sitzung noch offen");
        p.end_session(&format!("{COOKIE}={s2}"));
        assert!(p.accounts.lock().unwrap().get("pkA").is_none());
    }
}
