//! Guthaben und Senden auf allen Ketten fuer die Nutzer-Seite (/api/chainparams, /api/wallets, /api/coins,
//! /api/chainpay, /api/chainsend). User 2026-12-01: "auch die geliehenen Nodes/Coins", je Kette waehlbar, Adresstypen
//! wie die Standard-Wallets.
//!
//! Die Adressen leitet der BROWSER aus den 12 Woertern ab (wallet.js: BIP44 Legacy, BIP49 Nested SegWit, BIP84 Native
//! SegWit; SLIP-44-Coin-Type: Testnetze 1, LTC 2, DOGE 3, DGB 20, sonst 3) und nennt sie hier nur oeffentlich; die Box
//! kennt die Woerter nicht. Jede Adresse wird fuer sich gefuehrt: Guthaben je Adresse (dazu ein Total je Kette), Senden
//! nimmt nur die Muenzen der gewaehlten Adresse.
//!
//! Drei Quellen:
//!   - ARCADE Testnet (MoonBrix S5): nur noch geliehen wie jede andere geliehene Kette (arc.rs folgt den Koepfen).
//!   - Ketten mit eigenem Knoten (chaind-ng: Kotia, Litecoin, Litecoin-Testnet): getaddresscoins am Lese-Port (ohne
//!     Cookie, nur Lesen). Solange der Index des Knotens nicht durch ist (Stufe nicht "synchron"): "Index baut auf".
//!   - Geliehene Ketten (die der Betreiber zum Leihen eingeschaltet hat), wie arcade-v1 (borrow.rs): der Teiler nennt die
//!     Coins der Adressen (arcade_coinscan, alle Adressen einer Kette in EINER Frage), JEDE wird geprueft - ihr Block kommt
//!     roh und wird beim Leihen geprueft (Kennung, Merkle-Wurzel, Arbeit), die Transaktion muss darin stehen und genau
//!     diesen Betrag an genau dieses Skript zahlen. Ob sie noch unverbraucht ist (gettxout), ist das Wort des Teilers. Im
//!     Hintergrund, alle 10 Minuten neu; nur im Speicher.
//!
//! Senden wie arcade-v1 coinsend.rs: gewoehnliche Zahlung, Gebuehr und Staub je Kette, Wechselgeld an dieselbe Adresse;
//! signiert wird im Browser, hier wird geprueft, dass es die angebotene Transaktion ist, dann weitergegeben.

use super::*;
use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256};
use std::sync::OnceLock;

/// Ketten mit eigenem Knoten: (Netz, Name, Einheit, Lese-Port von chaind-ng)
/// (Nutzer 2026-12-21: Wallet wie Teilen dynamisch, keine feste Liste) die Ketten aus share::chains(): jede, die chaind
/// hier fuehrt (chains.list, rpc_share, name= ihrer chain.conf) und deren Regeln die Box kennt (params)
fn own_chains() -> Vec<crate::share::Chain> {
    crate::share::chains().into_iter().filter(|c| params(&c.net).is_some()).collect()
}

/// Die Regeln einer Kette, die chaind hier fuehrt (nicht leihbar, z. B. Bitcoin Mainnet): aus arcade-chain
pub(crate) fn own_params(net: &str) -> Option<&'static ChainParams> {
    if !crate::share::chains().iter().any(|c| c.net == net) {
        return None;
    }
    arcade_chain::params::by_net(net)
}

/// Die eigenen Knoten als (Netz, Lese-Port), die Heimat zuerst, sonst in der Reihenfolge von chains.list (explorer.rs)
pub(crate) fn own_nets() -> Vec<(&'static str, &'static str)> {
    let mut v: Vec<(&'static str, &'static str)> = own_chains().iter().map(|c| (keep(&c.net), keep(&c.rpc))).collect();
    v.sort_by_key(|(n, _)| *n != crate::home::home().net);
    v
}

/// Ports als &'static str (own_port geben Swap-Waechter, Ordinals, Omni und MoonBrix weiter); es sind nur wenige
fn keep(s: &str) -> &'static str {
    static K: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();
    let mut k = K.get_or_init(Default::default).lock().unwrap();
    if let Some(x) = k.iter().find(|x| **x == s) {
        return x;
    }
    let x: &'static str = Box::leak(s.to_string().into_boxed_str());
    k.push(x);
    x
}

/// Ein Testnetz? Eigene Ketten sagen es selbst (ihr Netz), geliehene nach TESTNETS
pub(crate) fn is_testnet(net: &str) -> bool {
    match crate::share::chains().into_iter().find(|c| c.net == net) {
        Some(c) => c.network != "main",
        None => TESTNETS.contains(&net),
    }
}
/// Einheiten der leihbaren Ketten
const UNITS: &[(&str, &str)] = &[
    ("main", "PEP"), ("doge", "DOGE"), ("btc", "BTC"), ("ltc", "LTC"), ("ltctest", "tLTC"), ("kot", "KOT"), ("test", "tPEP"), ("btctest", "tBTC"),
    ("dgb", "DGB"), ("bel", "BELLS"), ("lky", "LKY"), ("wjk", "WJK"), ("flop", "FLOP"),
    ("arctest", "tARC"), ("dgbtest", "tDGB"), ("jkc", "JKC"), ("shic", "SHIC"),
];
const TESTNETS: &[&str] = &["test", "ltctest", "dgbtest", "btctest", "arctest"];
/// Adresstypen, die eine Seite nennen darf (taproot: nur im Hintergrund, wird hier nicht gefuehrt)
const TYPES: &[&str] = &["legacy", "nested", "native"];
/// geliehen: so viele Coins je Adresse werden geprueft (die groessten zuerst), jeder einmal in seinem Block
const MAX_COINS: usize = 2000;
/// geliehen: nach so vielen neu geprueften Coins den Zwischenstand zeigen
const ROUND: usize = 40;
/// geliehen: so viele gettxout in einer Anfrage (Teiler nehmen bis 500)
const ASK_OUTS: usize = 200;
/// geliehen: hoechstens so viele Eingaenge je Transaktion (Standardgroesse 100 kB, und die Seite schickt sie in einem Stueck)
const MAX_INPUTS: usize = 400;
/// Neu lesen nach (Sekunden); der Teiler beantwortet arcade_coinscan ohnehin hoechstens einmal je Minute
const RESCAN: u64 = 600;
/// nach einem Fehlversuch so bald wieder (Sekunden)
const RETRY: u64 = 60;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
pub(crate) fn unit(net: &str) -> &'static str {
    UNITS.iter().find(|u| u.0 == net).map(|u| u.1).unwrap_or("?")
}
pub(crate) fn params(net: &str) -> Option<&'static ChainParams> {
    // Bitcoin testnet4 (2026-12-01): nur als eigener Knoten (chaind-ng btctest), nicht leihbar, daher nicht in lendable()
    if net == "btctest" {
        return Some(&arcade_chain::params::BITCOIN_TEST4);
    }
    crate::borrow::lendable().iter().find(|l| l.net == net).map(|l| l.params)
        // Ketten, die hier nur als eigener Knoten laufen (Bitcoin Mainnet, 2026-12-21): die Regeln aus arcade-chain
        .or_else(|| own_params(net))
}

// ------------------------------------------------------------------ Adressen und Skripte

const BECH: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
pub(crate) fn polymod(v: &[u8]) -> u32 {
    const G: [u32; 5] = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
    let mut chk: u32 = 1;
    for x in v {
        let b = chk >> 25;
        chk = ((chk & 0x1ffffff) << 5) ^ *x as u32;
        for (i, g) in G.iter().enumerate() {
            if (b >> i) & 1 == 1 {
                chk ^= g;
            }
        }
    }
    chk
}
/// bech32/bech32m (BIP173/BIP350): (hrp, Version, Programm)
fn segwit_decode(a: &str) -> Option<(String, u8, Vec<u8>)> {
    let a = if a.chars().any(|c| c.is_ascii_uppercase()) && a.chars().any(|c| c.is_ascii_lowercase()) { return None } else { a.to_ascii_lowercase() };
    let pos = a.rfind('1')?;
    let (hrp, data) = (&a[..pos], &a[pos + 1..]);
    if hrp.is_empty() || data.len() < 7 || a.len() > 90 {
        return None;
    }
    let d: Vec<u8> = data.bytes().map(|c| BECH.iter().position(|x| *x == c).map(|p| p as u8)).collect::<Option<_>>()?;
    let mut v: Vec<u8> = hrp.bytes().map(|c| c >> 5).collect();
    v.push(0);
    v.extend(hrp.bytes().map(|c| c & 31));
    v.extend(&d);
    let ver = d[0];
    let want = if ver == 0 { 1 } else { 0x2bc830a3 };
    if polymod(&v) != want || ver > 16 {
        return None;
    }
    let (mut acc, mut bits, mut prog) = (0u32, 0u32, Vec::new());
    for x in &d[1..d.len() - 6] {
        acc = (acc << 5) | *x as u32;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            prog.push((acc >> bits) as u8);
        }
    }
    if bits >= 5 || (acc & ((1 << bits) - 1)) != 0 || prog.len() < 2 || prog.len() > 40 || (ver == 0 && prog.len() != 20 && prog.len() != 32) {
        return None;
    }
    Some((hrp.to_string(), ver, prog))
}

/// Das Ausgabe-Skript einer Adresse auf der Kette (P2PKH, P2SH; bech32 auf SegWit-Ketten), hex
pub fn script_to(p: &ChainParams, to: &str) -> Result<String, String> {
    let to = to.trim();
    if let (Some(hrp), Some((h, ver, prog))) = (p.bech32_hrp, segwit_decode(to)) {
        if h != hrp {
            return Err(format!("That is not a {} address.", p.name));
        }
        return Ok(format!("{:02x}{:02x}{}", if ver == 0 { 0 } else { 0x50 + ver }, prog.len(), hex::encode(prog)));
    }
    let v = bs58::decode(to).into_vec().map_err(|_| "That is not an address on this chain.".to_string())?;
    if v.len() != 25 || dsha(&v[..21])[..4] != v[21..] {
        return Err("That is not an address on this chain (checksum).".into());
    }
    let h = hex::encode(&v[1..21]);
    if v[0] == p.p2pkh_version {
        Ok(format!("76a914{h}88ac"))
    } else if v[0] == p.p2sh_version {
        Ok(format!("a914{h}87"))
    } else {
        Err(format!("That is not a {} address.", p.name))
    }
}

/// Passt eine genannte Adresse zum Typ? (legacy = P2PKH, nested = P2SH, native = P2WPKH) -> ihr Skript
fn own_script(p: &ChainParams, kind: &str, address: &str) -> Option<Vec<u8>> {
    let s = hex::decode(script_to(p, address).ok()?).ok()?;
    let ok = match kind {
        "legacy" => s.len() == 25 && s[0] == 0x76,
        "nested" => s.len() == 23 && s[0] == 0xa9,
        "native" => s.len() == 22 && s[0] == 0 && s[1] == 20,
        _ => false,
    };
    ok.then_some(s)
}

// ------------------------------------------------------------------ Ketten und ihre Quellen

#[derive(Clone, Copy, PartialEq)]
enum Src {
    Own(&'static str),
    Borrowed,
}

pub(crate) fn borrow_on(net: &str) -> bool {
    crate::borrow::status()["chains"].as_array().is_some_and(|a| a.iter().any(|c| c["net"] == net && c["borrow"] == true))
}

fn chain_of(net: &str) -> Result<(&'static ChainParams, Src), String> {
    let p = params(net).ok_or("unknown chain")?;
    if let Some(port) = own_port(net) {
        return Ok((p, Src::Own(port)));
    }
    if borrow_on(net) {
        return Ok((p, Src::Borrowed));
    }
    Err("this chain is neither an own node nor borrowed here".into())
}


/// Die Ketten, die die Seite zeigt, mit allem, was sie zum Ableiten der Adressen braucht
pub fn chain_params() -> Value {
    // die Heimat (Kotia, Konto der Arcade) zuerst
    let mut nets: Vec<&str> = vec![crate::home::home().net];
    let own = own_chains();
    let own_nets: Vec<&'static str> = own.iter().map(|c| keep(&c.net)).collect();
    nets.extend(own_nets.iter().copied().filter(|n| *n != crate::home::home().net));
    let st = crate::borrow::status();
    for c in st["chains"].as_array().cloned().unwrap_or_default() {
        let net = c["net"].as_str().unwrap_or("");
        if c["borrow"] == true && params(net).is_some() && !nets.contains(&net) {
            nets.push(crate::borrow::lendable().iter().find(|l| l.net == net).map(|l| l.net).unwrap_or(""));
        }
    }
    let list: Vec<Value> = nets.iter().filter(|n| !n.is_empty()).filter_map(|net| {
        let (p, src) = chain_of(net).ok()?;
        let segwit = p.format.segwit && p.bech32_hrp.is_some();
        let account = *net == crate::home::home().net;
        let name = own.iter().find(|o| o.net == *net).map(|o| o.name.as_str()).unwrap_or(p.name);
        Some(json!({"chain": net, "name": name,
            "unit": unit(net), "pkh": p.p2pkh_version, "p2sh": p.p2sh_version, "hrp": p.bech32_hrp, "segwit": segwit,
            "testnet": is_testnet(net), "account": account, "source": match src { Src::Own(_) => "own", Src::Borrowed => "borrowed" },
            "send": true}))
    }).collect();
    let mut offered = Vec::new();
    for c in st["chains"].as_array().cloned().unwrap_or_default() {
        let net = c["net"].as_str().unwrap_or("");
        if net.is_empty() || nets.contains(&net) || !c["sharers"].as_array().is_some_and(|s| !s.is_empty()) {
            continue;
        }
        let why = if params(net).is_some() { "offered in the mesh – borrowing is off in the admin" } else { "offered in the mesh – this arcade cannot check this chain yet" };
        offered.push(json!({"chain": net, "name": c["name"], "why": why}));
    }
    json!({"chains": list, "offered": offered})
}

// ------------------------------------------------------------------ eigene Knoten (chaind-ng, Lese-Port)

pub(crate) fn share_rpc(port: &str, method: &str, params: Value) -> Result<Value, String> {
    let body = json!({"jsonrpc": "1.0", "id": "wallets", "method": method, "params": params}).to_string();
    let mut s = TcpStream::connect_timeout(&port.parse().map_err(|_| "Port")?, Duration::from_secs(3)).map_err(|_| "node off".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(20))).ok();
    write!(s, "POST / HTTP/1.1\r\nHost: {port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        .map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let at = resp.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(resp.len());
    let v: Value = serde_json::from_slice(&resp[at..]).map_err(|_| "no answer".to_string())?;
    if !v["error"].is_null() {
        return Err(v["error"]["message"].as_str().unwrap_or("error").to_string());
    }
    Ok(v["result"].clone())
}

/// Mehrere Aufrufe in einem Paket am Lese-Port: je Aufruf Ergebnis oder Fehlertext, in der Reihenfolge der Aufrufe
pub(crate) fn share_batch(port: &str, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, String> {
    post_batch(port, "/", calls)
}

/// Dasselbe unter einem Pfad (lentd: je Kette einer)
pub(crate) fn post_batch(port: &str, path: &str, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, String> {
    let body = Value::Array(calls.iter().enumerate().map(|(n, (m, p))| json!({"jsonrpc": "1.0", "id": n, "method": m, "params": p})).collect()).to_string();
    let mut s = TcpStream::connect_timeout(&port.parse().map_err(|_| "Port")?, Duration::from_secs(3)).map_err(|_| "node off".to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(20))).ok();
    write!(s, "POST {path} HTTP/1.1\r\nHost: {port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        .map_err(|e| e.to_string())?;
    let mut resp = Vec::new();
    s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
    let at = resp.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).unwrap_or(resp.len());
    let v: Value = serde_json::from_slice(&resp[at..]).map_err(|_| "no answer".to_string())?;
    let list = v.as_array().filter(|l| l.len() == calls.len()).ok_or("no answer")?;
    list.iter().enumerate().map(|(n, a)| {
        if a["id"].as_u64() != Some(n as u64) {
            return Err("answers out of order".to_string());
        }
        Ok(if a["error"].is_null() { Ok(a["result"].clone()) } else { Err(a["error"]["message"].as_str().unwrap_or("error").to_string()) })
    }).collect()
}

/// Senden auch, wenn der eigene Index hoechstens so viele Bloecke zurueckliegt (User 2026-12-02: "mit 6 Bloecken und
/// Hinweis"); eine inzwischen ausgegebene Muenze lehnt das Netz ab, verloren geht nichts.
const SEND_LAG: u64 = 6;

/// Stand eines eigenen Knotens: Ok(()) wenn synchron, sonst Err((indexed, tip))
fn own_stage(net: &str, port: &str) -> Result<Result<(), (u64, u64)>, String> {
    if net == crate::arc::NET {
        return crate::arc::node_stage();
    }
    let st = share_rpc(port, "getchainstage", json!([]))?;
    let (indexed, blocks) = (st["indexed"].as_u64().unwrap_or(0), st["blocks_on_disk"].as_u64().unwrap_or(0));
    if st["stage"] == "synchron" {
        return Ok(Ok(()));
    }
    Ok(Err((indexed, st["network_height"].as_u64().unwrap_or(blocks).max(blocks))))
}

/// Coins einer Adresse am eigenen Knoten. `pegout` (MWEB, Nutzer 2026-12-22, Plan mweb-pegout-reife-plan-2026-12-22.md):
/// ein Peg-out aus der HogEx, erst nach `pegout_maturity` Bloecken ausgebbar (Litecoin 6); die Seite zeigt
/// "Peg-out · n/6 confirmations", danach "Peg-out"
fn own_coins(net: &str, port: &str, address: &str, pegout_maturity: u32) -> Result<Vec<Value>, String> {
    if net == crate::arc::NET {
        return crate::arc::node_coins(address);
    }
    let r = share_rpc(port, "getaddresscoins", json!([address]))?;
    let mut list: Vec<Value> = r.as_array().cloned().or_else(|| r["coins"].as_array().cloned()).unwrap_or_default().into_iter()
        .map(|c| {
            let mut o = json!({"txid": c["txid"], "vout": c["vout"], "sats": c["sats"], "confirmations": c["confirmations"], "height": c["height"], "coinbase": c["coinbase"]});
            if c["pegout"] == true {
                o["pegout"] = json!(true);
                o["pegout_maturity"] = json!(pegout_maturity);
            }
            o
        })
        .collect();
    // Muenzen mit Inscription oder Runes: "held" (ordguard.rs, Nutzer 2026-12-22)
    crate::ordguard::mark(net, &mut list, &|calls| share_batch(port, calls));
    Ok(list)
}

/// Die Reife eines MWEB-Peg-outs auf der Kette (Litecoin PEGOUT_MATURITY = 6, aus den Kettenregeln); 0 ohne MWEB
fn pegout_maturity_of(p: &ChainParams) -> u32 {
    p.value_rules.map_or(0, |v| v.pegout_maturity)
}

/// Ein Peg-out-Coin, der noch reift (weniger als `pegout_maturity` Bestaetigungen): nicht verfuegbar, nicht ausgebbar
fn maturing(c: &Value, pegout_maturity: u32) -> bool {
    c["pegout"] == true && c["confirmations"].as_u64().unwrap_or(0) < u64::from(pegout_maturity)
}

/// Fuer jeden Sender: ein Coin aus coins_on, der nicht als Geld ausgegeben werden darf - mit Inscription oder Runes (oder
/// darauf nicht geprueft, ordguard.rs), oder ein Peg-out, der noch reift
pub fn blocked(c: &Value) -> bool {
    c["held"].is_string() || pegout_maturing(c)
}

/// Ein Coin aus coins_on, der als Peg-out noch reift (die Reife steht am Coin)
pub fn pegout_maturing(c: &Value) -> bool {
    c["pegout"] == true && c["confirmations"].as_u64().unwrap_or(0) < c["pegout_maturity"].as_u64().unwrap_or(6)
}

/// Kontostand aus den Coins am eigenen Knoten: verfuegbar (bestaetigt, ohne reifende Peg-outs, ohne Coins mit Inscription
/// oder Runes), unbestaetigt,
/// reifende Peg-outs (Summe) und die wenigsten Bestaetigungen unter ihnen (fuer "n/6")
fn own_sums(cs: &[Value], pegout_maturity: u32) -> (u64, u64, u64, Option<u64>) {
    let sats = |x: &Value| x["sats"].as_u64().unwrap_or(0);
    let conf = |x: &Value| x["confirmations"].as_u64().unwrap_or(0);
    let kept = |x: &Value| x["held"].as_str().is_some_and(|w| w != "unchecked");
    let ripe = cs.iter().filter(|x| conf(x) > 0 && !maturing(x, pegout_maturity) && !kept(x));
    let young: Vec<&Value> = cs.iter().filter(|x| conf(x) > 0 && maturing(x, pegout_maturity)).collect();
    (ripe.map(sats).sum(), cs.iter().filter(|x| conf(x) == 0).map(sats).sum(), young.iter().map(|x| sats(x)).sum(), young.iter().map(|x| conf(x)).min())
}

/// Zurueckgehaltene Coins fuer die Seite: "held"/"held_coins" (Inscription oder Runes, nicht in "confirmed"),
/// "held_unchecked" (noch nicht geprueft: im Kontostand, aber gerade nicht ausgebbar)
fn held_fields(item: &mut Value, cs: &[Value], net: &str) {
    let ((n, sats), (u, _)) = crate::ordguard::sums(cs);
    if n > 0 {
        item["held"] = json!(sats);
        item["held_coins"] = json!(n);
        item["held_what"] = json!(crate::ordguard::what(net));
    }
    if u > 0 {
        item["held_unchecked"] = json!(u);
    }
}

/// Die Reife-Felder fuer die Seite (nur wenn ein Peg-out reift)
fn maturing_fields(item: &mut Value, maturing: u64, least: Option<u64>, pegout_maturity: u32) {
    if maturing > 0 {
        item["maturing"] = json!(maturing);
        item["maturing_confirmations"] = json!(least.unwrap_or(0));
        item["pegout_maturity"] = json!(pegout_maturity);
    }
}

// ------------------------------------------------------------------ geliehene Ketten (Teiler im Mesh)

#[derive(Clone, Default)]
struct Entry {
    at: u64,
    busy: bool,
    /// aus unserem eigenen Index (lentd), nicht von den Teilern
    own_index: bool,
    status: String,
    ok: bool,
    confirmed: u64,
    coins: usize,
    unchecked: usize,
    /// gemint, aber noch nicht reif (coinbase_maturity): weder in `confirmed` noch in `list`
    immature: u64,
    /// die gepruften, unverbrauchten Coins: (txid, vout, sats, Hoehe)
    list: Vec<(String, u32, u64, u64)>,
}

fn cache() -> &'static Mutex<HashMap<(String, String), Entry>> {
    static C: OnceLock<Mutex<HashMap<(String, String), Entry>>> = OnceLock::new();
    C.get_or_init(Default::default)
}
/// schon gepruefte Coins (Netz, Coin mit Betrag und Hoehe) -> gemint?: ihr Block muss nicht noch einmal geholt werden
fn checked() -> &'static Mutex<HashMap<(String, Coin), bool>> {
    static C: OnceLock<Mutex<HashMap<(String, Coin), bool>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

fn answer(a: &Value) -> Result<&Value, String> {
    if let Some(e) = a.get("e").filter(|e| !e.is_null()) {
        return Err(e.as_str().map(String::from).unwrap_or_else(|| e.to_string()));
    }
    a.get("r").ok_or_else(|| "empty answer".to_string())
}

/// Teiler, die arcade_coinscan fuer eine Kette nicht koennen: (Teiler, Netz) -> bis wann nicht mehr gefragt (6 h, wie
/// arcade-v1 SCAN_NONE_AGAIN)
fn no_scan() -> &'static Mutex<HashMap<(String, String), u64>> {
    static C: OnceLock<Mutex<HashMap<(String, String), u64>>> = OnceLock::new();
    C.get_or_init(Default::default)
}
const NO_SCAN_AGAIN: u64 = 6 * 3600;
/// Teiler, die arcade_coinscan beantwortet haben: (Teiler, Netz) -> wann zuletzt. Sie werden zuerst gefragt (der
/// juengste zuerst), denn oft kann es nur einer von vielen (Pepecoin 2026-12-01: 1 von 5); nur im Speicher.
fn can_scan() -> &'static Mutex<HashMap<(String, String), u64>> {
    static C: OnceLock<Mutex<HashMap<(String, String), u64>>> = OnceLock::new();
    C.get_or_init(Default::default)
}
fn scanners(net: &str) -> Vec<String> {
    let g = can_scan().lock().unwrap();
    let mut v: Vec<(&String, u64)> = g.iter().filter(|((_, n), _)| n == net).map(|((p, _), t)| (p, *t)).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    v.into_iter().map(|(p, _)| p.clone()).collect()
}

/// arcade_coinscan bei einem Teiler, der es kann (wer ablehnt, wird fuer diese Kette 6 h uebersprungen)
pub(crate) fn coinscan(net: &str, addresses: &[String]) -> Result<Value, String> {
    coinscan_but(net, addresses, &[]).map(|(_, r)| r)
}

/// Dasselbe bei bis zu drei Teilern, alle genannten Coins zusammen: verschweigt einer welche, nennen sie die anderen
/// (jeder Coin wird danach im Block nachgesehen, erfundene fallen dort heraus). Wer noch liest ("waiting"), zaehlt nur,
/// wenn keiner fertig ist.
fn coinscan_all(net: &str, addresses: &[String]) -> Result<Value, String> {
    let reading = |r: &Value| r["waiting"].as_array().is_some_and(|w| w.iter().any(|x| x.as_str().is_some_and(|s| addresses.iter().any(|n| n == s))));
    let (mut peers, mut done, mut waits) = (Vec::new(), Vec::new(), None);
    for _ in 0..crate::borrow::MIN_SHARERS {
        match coinscan_but(net, addresses, &peers) {
            Ok((p, r)) => {
                peers.push(p);
                if reading(&r) {
                    waits.get_or_insert(r);
                } else {
                    done.push(r);
                }
            }
            Err(e) if peers.is_empty() => return Err(e),
            Err(_) => break,
        }
    }
    Ok(if done.is_empty() { waits.unwrap_or_default() } else { union(addresses, &done) })
}

/// Die Coins aller Antworten je Adresse, jeder einmal. Nennen zwei denselben mit anderem Betrag oder anderer Hoehe, bleiben
/// beide stehen: im Block besteht nur der richtige.
fn union(addresses: &[String], done: &[Value]) -> Value {
    let mut coins = serde_json::Map::new();
    for a in addresses {
        let mut seen = std::collections::HashSet::new();
        let list: Vec<Value> = done.iter().flat_map(|r| r["coins"][a.as_str()].as_array().cloned().unwrap_or_default())
            .filter(|c| seen.insert(format!("{} {} {} {}", c[0].as_str().unwrap_or("").to_ascii_lowercase(), c[1], c[2], c[3])))
            .collect();
        coins.insert(a.clone(), json!(list));
    }
    json!({"coins": coins})
}

fn coinscan_but(net: &str, addresses: &[String], asked: &[String]) -> Result<(String, Value), String> {
    let mut last = String::new();
    for _ in 0..8 {
        let now = now();
        let skip: Vec<String> = {
            let mut g = no_scan().lock().unwrap();
            g.retain(|_, t| *t > now);
            g.keys().filter(|(_, n)| n == net).map(|(p, _)| p.clone()).chain(asked.iter().cloned()).collect()
        };
        let prefer = scanners(net);
        let (peer, a) = crate::borrow::call_pick(net, &[("arcade_coinscan".into(), json!([{"addresses": addresses}]))], &skip, &prefer).map_err(|e| {
            if !skip.is_empty() && e.starts_with("no linked arcade") {
                "No sharer in the mesh can read addresses on this chain right now – the balance shows up as soon as one is there.".to_string()
            } else if last.is_empty() {
                e
            } else {
                format!("{e} (last: {last})")
            }
        })?;
        match a.first().map(answer) {
            Some(Ok(r)) => {
                can_scan().lock().unwrap().insert((peer.clone(), net.to_string()), now);
                return Ok((peer, r.clone()));
            }
            Some(Err(x)) if x.contains("too often") => return Err(format!("sharer: {x}")),
            Some(Err(x)) => {
                can_scan().lock().unwrap().remove(&(peer.clone(), net.to_string()));
                no_scan().lock().unwrap().insert((peer, net.to_string()), now + NO_SCAN_AGAIN);
                last = x;
            }
            None => return Err("no answer".into()),
        }
    }
    Err(format!("no sharer reads addresses on this chain (last: {last})"))
}

/// Ein Coin, wie der Teiler ihn nennt: (txid, vout, sats, Hoehe)
type Coin = (String, u32, u64, u64);

/// Die groessten MAX_COINS Coins, geteilt in (schon geprueft, noch zu pruefen), dazu wie viele darueber hinaus gehen
fn split_coins(mut list: Vec<Coin>, known: impl Fn(&Coin) -> bool) -> (Vec<Coin>, Vec<Coin>, usize) {
    list.sort_by(|a, b| b.2.cmp(&a.2).then(a.3.cmp(&b.3)));
    let over = list.len().saturating_sub(MAX_COINS);
    list.truncate(MAX_COINS);
    let (old, new) = list.into_iter().partition(|c| known(c));
    (old, new, over)
}

/// Neue Coins in ihren (geprueften) Bloecken nachsehen: (gefundene, Anzahl deren Block gerade nicht zu haben war)
fn check_in_blocks(net: &str, p: &ChainParams, script: &[u8], coins: &[Coin]) -> (Vec<Coin>, usize) {
    let mut by_h: BTreeMap<u64, Vec<&Coin>> = BTreeMap::new();
    for c in coins {
        by_h.entry(c.3).or_default().push(c);
    }
    let asks: Vec<(String, Value)> = by_h.keys().map(|h| ("getblockhash".to_string(), json!([h]))).collect();
    let Ok(hashes) = crate::borrow::call_agreed(net, &asks) else { return (Vec::new(), coins.len()) };
    let (mut good, mut failed) = (Vec::new(), 0usize);
    for (cs, hash) in by_h.values().zip(&hashes) {
        let raw = answer(hash).ok().and_then(Value::as_str).and_then(|hash| {
            let (_, a) = crate::borrow::call(net, &[("getblock".into(), json!([hash, 0]))]).ok()?;
            hex::decode(answer(a.first()?).ok()?.as_str()?).ok()
        });
        // ARCADE: borrow.rs hat den Block schon gegen die gefolgten Koepfe geprueft (arc::check_block), hier nur in
        // der Form der anderen Ketten gelesen
        let block = |r: Vec<u8>| if net == crate::arc::NET { crate::arc::stored(&r).ok() } else { Block::parse_with(&r, &p.format).ok() };
        let Some(b) = raw.and_then(block) else { failed += cs.len(); continue };
        for c in cs {
            let t = Hash256::from_hex(&c.0).ok().and_then(|t| b.txs.iter().find(|x| x.txid == t));
            if let Some(t) = t.filter(|t| t.outputs.get(c.1 as usize).is_some_and(|o| o.value == c.2 && o.script_pubkey == script)) {
                checked().lock().unwrap().insert((net.to_string(), (*c).clone()), t.is_coinbase());
                good.push((*c).clone());
            }
        }
    }
    (good, failed)
}

/// Gepruefte Coins zaehlen: unverbraucht sagt die Mehrheit der Teiler (gettxout); geminte erst ab der Reife. Err: nicht gefragt worden
fn count_unspent(net: &str, p: &ChainParams, good: &[Coin], e: &mut Entry) -> Result<usize, String> {
    let mut failed = 0;
    for part in good.chunks(ASK_OUTS) {
        let calls: Vec<(String, Value)> = part.iter().map(|c| ("gettxout".to_string(), json!([c.0, c.1, true]))).collect();
        let a = crate::borrow::call_agreed(net, &calls)?;
        for (c, x) in part.iter().zip(&a) {
            match answer(x) {
                Ok(r) if !r.is_null() => {
                    let mined = checked().lock().unwrap().get(&(net.to_string(), c.clone())) == Some(&true);
                    add_coin(e, c, mined, r["confirmations"].as_u64().unwrap_or(0), p.coinbase_maturity);
                }
                Ok(_) => {}
                Err(_) => failed += 1,
            }
        }
    }
    Ok(failed)
}

fn add_coin(e: &mut Entry, c: &Coin, mined: bool, confirmations: u64, maturity: u32) {
    if mined && confirmations < u64::from(maturity) {
        e.immature += c.2;
    } else {
        e.confirmed += c.2;
        e.list.push(c.clone());
    }
}

/// Ein Lauf fuer alle Adressen einer Kette: Coins vom Teiler, jeden (einmal) im geprueften Block nachsehen, unverbraucht?
/// Alle Coins, die groessten zuerst (Nutzer 2026-12-09: 573 Coins, gezaehlt wurden nur die 40 aeltesten); `progress`
/// bekommt nach jeder Runde den Zwischenstand einer Adresse.
fn scan(net: &str, addrs: &[(String, Vec<u8>)], progress: &dyn Fn(&str, Entry)) -> Vec<Entry> {
    let fail = |status: String, at: u64| addrs.iter().map(|_| Entry { at, status: status.clone(), ..Default::default() }).collect::<Vec<_>>();
    let Some(p) = params(net) else { return fail("unknown chain".into(), now()) };
    let names: Vec<String> = addrs.iter().map(|a| a.0.clone()).collect();
    let found = match coinscan_all(net, &names) {
        Ok(r) => r,
        Err(x) => return fail(x, now()),
    };
    if found["waiting"].as_array().is_some_and(|w| w.iter().any(|x| x.as_str().is_some_and(|s| names.iter().any(|n| n == s)))) {
        let next = found["next"].as_u64().unwrap_or(120).clamp(30, RESCAN);
        return fail("the sharer is reading your addresses right now".into(), now().saturating_sub(RESCAN) + next);
    }
    let mut out = Vec::new();
    for (address, script) in addrs {
        let mut e = Entry { status: "checked".into(), ..Default::default() };
        let list: Vec<Coin> = found["coins"][address.as_str()].as_array().cloned().unwrap_or_default().iter().filter_map(|c| {
            let c = c.as_array()?;
            Some((c.first()?.as_str()?.to_ascii_lowercase(), c.get(1)?.as_u64()? as u32, c.get(2)?.as_u64()?, c.get(3)?.as_u64()?))
        }).collect();
        e.coins = list.len();
        let (old, new, over) = { let g = checked().lock().unwrap(); split_coins(list, |c| g.contains_key(&(net.to_string(), c.clone()))) };
        // Muenzen, die der Teiler gerade nicht (geprueft) lieferte: der Stand gilt, aber in RETRY nochmal (User 2026-12-02)
        let mut failed = match count_unspent(net, p, &old, &mut e) {
            Ok(n) => n,
            Err(x) => {
                out.push(Entry { at: now(), status: format!("unspent? {x}"), ..Default::default() });
                continue;
            }
        };
        e.ok = true;
        let (mut bad, mut left) = (0usize, new.len());
        for round in new.chunks(ROUND) {
            e.unchecked = over + bad + failed + left;
            progress(address, e.clone());
            let (good, missing) = check_in_blocks(net, p, script, round);
            bad += round.len() - good.len() - missing;
            left -= round.len();
            match count_unspent(net, p, &good, &mut e) {
                Ok(n) => failed += n + missing,
                Err(_) => failed += good.len() + missing,
            }
            if missing == round.len() {
                break; // niemand liefert gerade Bloecke: nicht alle Runden in die Zeitgrenze laufen lassen
            }
        }
        e.unchecked = over + bad + failed + left;
        e.at = if failed + left > 0 { now().saturating_sub(RESCAN) + RETRY } else { now() };
        out.push(e);
    }
    out
}

/// Der Stand aus unserem eigenen Index dieser geliehenen Kette (lent.rs), sofort und ohne einen Teiler nach einer Adresse zu
/// fragen; None: er ist nicht ganz da. Was schon in einer wartenden Transaktion ausgegeben ist, zaehlt nicht mehr.
fn lent_state(net: &str, addrs: &[(String, Vec<u8>)]) -> Option<Vec<Entry>> {
    let p = params(net)?;
    let names: Vec<String> = addrs.iter().map(|a| a.0.clone()).collect();
    Some(crate::lent::coins(net, &names)?.into_iter().map(|cs| {
        let mut e = Entry { at: now(), ok: true, own_index: true, status: "own index".into(), ..Default::default() };
        for c in cs.into_iter().filter(|c| !crate::lent::leaving(net, &c.txid, c.vout)) {
            e.coins += 1;
            add_coin(&mut e, &(c.txid, c.vout, c.sats, c.height), c.coinbase, c.confirmations, p.coinbase_maturity);
        }
        e.list.sort_by(|a, b| b.2.cmp(&a.2).then(a.3.cmp(&b.3)));
        e
    }).collect())
}

/// Der letzte Stand der Adressen einer geliehenen Kette: aus dem eigenen Index, sonst von den Teilern; startet einen Lauf,
/// wenn einer faellig ist
fn borrowed_state(net: &str, addrs: &[(String, Vec<u8>)]) -> Vec<Entry> {
    if let Some(v) = lent_state(net, addrs) {
        return v;
    }
    let mut start = false;
    let states: Vec<Entry> = {
        let mut g = cache().lock().unwrap();
        let due = addrs.iter().any(|(a, _)| g.get(&(net.to_string(), a.clone())).is_none_or(|e| !e.busy && now().saturating_sub(e.at) >= RESCAN));
        let busy = addrs.iter().any(|(a, _)| g.get(&(net.to_string(), a.clone())).is_some_and(|e| e.busy));
        if due && !busy {
            start = true;
        }
        addrs.iter().map(|(a, _)| {
            let e = g.entry((net.to_string(), a.clone())).or_insert_with(|| Entry { status: "being read …".into(), ..Default::default() });
            if start {
                e.busy = true;
            }
            e.clone()
        }).collect()
    };
    if start {
        let (n, list) = (net.to_string(), addrs.to_vec());
        std::thread::spawn(move || {
            let res = scan(&n, &list, &|a, e| {
                cache().lock().unwrap().insert((n.clone(), a.to_string()), Entry { busy: true, ..e });
            });
            let mut g = cache().lock().unwrap();
            for ((a, _), r) in list.iter().zip(res) {
                let keep = g.get(&(n.clone(), a.clone())).cloned().unwrap_or_default();
                let mut v = if r.ok || !keep.ok { r.clone() } else { Entry { status: r.status.clone(), at: r.at, ..keep } };
                if !r.ok {
                    v.at = v.at.min(now().saturating_sub(RESCAN) + RETRY);
                }
                v.busy = false;
                g.insert((n.clone(), a.clone()), v);
            }
        });
    }
    states
}

// ------------------------------------------------------------------ Guthaben aller Ketten

/// Die Adressen, die die Seite fuer eine Kette nennt, geprueft: [(Typ, Adresse, Skript)]
fn named(p: &ChainParams, given: &Value) -> Vec<(String, String, Vec<u8>)> {
    TYPES.iter().filter_map(|t| {
        let a = given.get(*t)?.as_str()?.to_string();
        own_script(p, t, &a).map(|s| (t.to_string(), a, s))
    }).collect()
}

/// Je Kette: die genannten Adressen mit Guthaben (je Adresse) und das Total. `addrs`: {chain: {legacy, nested, native}}
/// (vom Browser). ARCADE: die Konto-Adresse, auch ohne Nennung.
pub fn list(_app: &App, _account: &str, addrs: &Value) -> Value {
    let cp = chain_params();
    let mut out = Vec::new();
    for c in cp["chains"].as_array().cloned().unwrap_or_default() {
        let net = c["chain"].as_str().unwrap_or("").to_string();
        let Ok((p, src)) = chain_of(&net) else { continue };
        // Adressen nur aus dem Browser (aus den 12 Woertern abgeleitet, nach dem Unlock) - auch fuer ARCADE (Nutzer 2026-12-08)
        let given = addrs.get(&net).cloned().unwrap_or(Value::Null);
        let ns = named(p, &given);
        let mut row = c.clone();
        if ns.is_empty() {
            row["needs_unlock"] = json!(true);
            row["ready"] = json!(false);
            row["addresses"] = json!([]);
            out.push(row);
            continue;
        }
        let mut items = Vec::new();
        match src {
            Src::Own(port) => match own_stage(&net, port) {
                Err(e) => items.extend(ns.iter().map(|(t, a, _)| json!({"type": t, "address": a, "ready": false, "error": e}))),
                // Index zieht nach (User 2026-12-02): den Kontostand bis zur indizierten Hoehe trotzdem zeigen; "ready"
                // bleibt false (Senden erst, wenn synchron). Liefert der Knoten keine Muenzen: nur der Fortschritt.
                Ok(Err((h, tip))) => {
                    for (t, a, _) in &ns {
                        match own_coins(&net, port, a, pegout_maturity_of(p)) {
                            Ok(mut cs) => {
                                crate::ordlent::mark(&net, &mut cs, false);
                                let (confirmed, unconfirmed, young, least) = own_sums(&cs, pegout_maturity_of(p));
                                let mut item = json!({"type": t, "address": a, "ready": false, "height": h, "tip": tip, "confirmed": confirmed, "unconfirmed": unconfirmed, "coins": cs.len(),
                                    "sendable": tip.saturating_sub(h) <= SEND_LAG});
                                maturing_fields(&mut item, young, least, pegout_maturity_of(p));
                                held_fields(&mut item, &cs, &net);
                                items.push(item);
                            }
                            Err(_) => items.push(json!({"type": t, "address": a, "ready": false, "height": h, "tip": tip})),
                        }
                    }
                }
                Ok(Ok(())) => {
                    for (t, a, _) in &ns {
                        match own_coins(&net, port, a, pegout_maturity_of(p)) {
                            Ok(mut cs) => {
                                crate::ordlent::mark(&net, &mut cs, false);
                                let (confirmed, unconfirmed, young, least) = own_sums(&cs, pegout_maturity_of(p));
                                let mut item = json!({"type": t, "address": a, "ready": true, "confirmed": confirmed, "unconfirmed": unconfirmed, "coins": cs.len()});
                                maturing_fields(&mut item, young, least, pegout_maturity_of(p));
                                held_fields(&mut item, &cs, &net);
                                items.push(item);
                            }
                            Err(e) => items.push(json!({"type": t, "address": a, "ready": false, "error": e})),
                        }
                    }
                }
            },
            Src::Borrowed => {
                let list: Vec<(String, Vec<u8>)> = ns.iter().map(|(_, a, s)| (a.clone(), s.clone())).collect();
                for ((t, a, _), e) in ns.iter().zip(borrowed_state(&net, &list)) {
                    let mut cs = lent_coins(&e);
                    crate::ordlent::mark(&net, &mut cs, false);
                    let held = crate::ordguard::sums(&cs).0.1;
                    let mut item = json!({"type": t, "address": a, "ready": e.ok, "confirmed": if e.ok { json!(e.confirmed.saturating_sub(held)) } else { Value::Null },
                        "unconfirmed": if e.ok { json!(0) } else { Value::Null }, "immature": e.immature, "coins": e.coins, "unchecked": e.unchecked, "status": e.status, "busy": e.busy, "own_index": e.own_index});
                    held_fields(&mut item, &cs, &net);
                    items.push(item);
                }
            }
        }
        let ready = items.iter().all(|i| i["ready"] == true);
        let total: u64 = items.iter().filter_map(|i| i["confirmed"].as_u64()).sum();
        let total_u: u64 = items.iter().filter_map(|i| i["unconfirmed"].as_u64()).sum();
        row["addresses"] = json!(items);
        row["ready"] = json!(ready);
        row["total"] = json!(total);
        row["total_unconfirmed"] = json!(total_u);
        out.push(row);
    }
    json!({"wallets": out, "offered": cp["offered"]})
}

// ------------------------------------------------------------------ Muenzen einer Adresse und Senden

/// (Mindestgebuehr je 1000 vByte, Staub) je Kette. Standard beim Senden ist die MINDESTgebuehr (User 2026-12-01: "standard
/// 1 sat/vByte und ein Feld zum Einstellen"); die Seite kann sie anheben. Mindest-Relay der Knoten: Litecoin/Bells 1 sat/vByte,
/// DigiByte 100 (0.001 DGB/kB, v1 floor), Dogecoin-Familie 100 (Dogecoin Core 1.14.6: 0.001 DOGE/kB).
pub(crate) fn fee_policy(net: &str) -> (u64, u64) {
    match net {
        "ltc" | "ltctest" | "bel" => (1_000, 1_000),
        // Bitcoin: Core 29.1+ leitet ab 0.1 sat/vByte weiter (minrelaytxfee 100 sat/kvB; Nutzer 2026-12-12), Staub wie bisher
        "btctest" | "btc" => (100, 1_000),
        "dgb" | "dgbtest" => (100_000, 5_460),
        "test" | "main" | "doge" | "flop" | "wjk" | "shic" | "lky" => (100_000, 1_000_000),
        // Kotia: 10 sat/vByte reichen (Nutzer 2026-12-01; chaind kotia chain.conf min_fee_per_kb=10000)
        "kot" => (10_000, 1_000_000),
        "jkc" => (10_000, 5_460),
        // ARCADE: Mindest 0.001 ARC/kB, die v1-Wallet nimmt 0.002; Staub 0.001 ARC (arcade-arc params, coinsend.rs)
        "arctest" => (200_000, 100_000),
        _ => (1_000, 1_000),
    }
}

/// Die echte Staubgrenze eines Ausgangs `script` auf `net` (Nutzer 2026-12-20: "Such die echten Dust Grenzen aus dem
/// Code heraus"). Ein Ausgang darunter leiten die Knoten nicht weiter; genau auf der Grenze ist er gueltig.
/// * Litecoin (Litecoin Core 24, policy/policy.cpp GetDustThreshold + policy.h DUST_RELAY_TX_FEE 30.000 sat/kvB):
///   (Groesse des Ausgangs + Eingabe 148, SegWit 32+4+1+107/4+4 = 67) x 30 sat, aufgerundet (feerate.cpp, ceil)
///   -> P2PKH 5.460, P2SH 5.400, P2WPKH 2.940, P2WSH/P2TR 3.300
/// * Bitcoin (Bitcoin Core v32.1 = neueste, gleich wie v29.1; dieselbe GetDustThreshold, policy.h:68 DUST_RELAY_TX_FEE 3.000 sat/kvB; Nutzer
///   2026-12-20) -> P2PKH 546, P2SH 540, P2WPKH 294, P2WSH/P2TR 330
/// * Kotia (github eleonoraandrea/qKotia 590534f, primitives/transaction.h GetDustThreshold, main.h
///   DEFAULT_MIN_RELAY_TX_FEE 10.000 sat/kB): 3 x (10 sat x (Groesse + Eingabe 148), abgerundet, mindestens 1)
///   -> P2PKH 5.460, P2SH 5.400. Q-Adressen (ML-DSA-44) NICHT: erst nach ausgiebigen Tests (Nutzer 2026-12-20).
/// * OP_RETURN: 0. Jede andere Kette: der bisherige feste Wert aus fee_policy (nicht aus Quellcode geprueft).
pub(crate) fn dust_of(net: &str, script: &[u8]) -> u64 {
    if script.first() == Some(&0x6a) {
        return 0;
    }
    let len = script.len();
    let varint = if len < 0xfd { 1 } else if len <= 0xffff { 3 } else { 5 };
    let out = (8 + varint + len) as u64;
    // Witness-Programm (BIP141): OP_0 oder OP_1..OP_16, dann genau ein Push von 2..40 Byte
    let witness = (4..=42).contains(&len) && (script[0] == 0 || (0x51..=0x60).contains(&script[0])) && script[1] as usize + 2 == len;
    let bitcoin = |per_kvb: u64| (out + if witness { 67 } else { 148 }) * per_kvb / 1000 + u64::from(((out + if witness { 67 } else { 148 }) * per_kvb) % 1000 != 0);
    match net {
        "ltc" | "ltctest" => bitcoin(30_000),
        "btc" | "btctest" => bitcoin(3_000),
        "kot" => 3 * (10_000 * (out + 148) / 1000).max(1),
        _ => fee_policy(net).1,
    }
}

/// dust_of fuer eine Adresse auf `net`
pub fn dust_for(net: &str, address: &str) -> Result<u64, String> {
    let (p, _) = chain_of(net)?;
    let s = script_to(p, address.trim()).map_err(|_| format!("{} is no address of this chain", address.trim()))?;
    Ok(dust_hex(net, &s))
}

/// dust_of fuer ein Skript als Hex
pub(crate) fn dust_hex(net: &str, script_hex: &str) -> u64 {
    dust_of(net, &hex::decode(script_hex).unwrap_or_default())
}

/// Mindestgebuehr in sat/vByte (fuer die Seite)
pub fn min_rate(net: &str) -> f64 {
    fee_policy(net).0 as f64 / 1000.0
}


/// Platz eines Blocks in vByte (1 MB bzw. 4 M Gewichtseinheiten), abzueglich Coinbase/Kopf
const BLOCK_VBYTES: f64 = 996_000.0;

/// Der naechste Block aus dem Mempool nachgebaut (Nutzer 2026-12-12): Saetze absteigend, Groessen aufsummiert, bis der
/// Block voll ist. Passt alles hinein -> (None, belegt); sonst (Some(Satz an der Blockgrenze), belegt = Platz).
/// `entries` = (sat/vByte, vByte). Eltern/Kinder (CPFP) werden nicht zusammengefasst.
fn next_block(mut entries: Vec<(f64, f64)>, cap: f64) -> (Option<f64>, f64) {
    entries.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut used = 0.0;
    for (rate, vs) in entries {
        if used + vs > cap {
            return (Some(rate), used);
        }
        used += vs;
    }
    (None, used)
}

/// Vorschlag eines eigenen Knotens: ist im naechsten Block noch Platz, reicht die Mindestgebuehr; sonst der Satz an
/// der Blockgrenze + 0.1 sat/vByte
fn own_hint(port: &str, min: f64, round: impl Fn(f64) -> f64) -> Value {
    match share_rpc(port, "getrawmempool", json!([true])) {
        Ok(m) => {
            let entries: Vec<(f64, f64)> = m.as_object().map(|o| o.values().filter_map(|e| {
                let fee = e["fees"]["base"].as_f64().or_else(|| e["fee"].as_f64())?;
                let vs = e["vsize"].as_f64().or_else(|| e["size"].as_f64())?;
                (vs > 0.0).then_some((fee * 1e8 / vs, vs))
            }).collect()).unwrap_or_default();
            if entries.is_empty() {
                return json!({"min": min, "suggest": min, "note": "Mempool empty – the minimum fee is enough."});
            }
            let n = entries.len();
            match next_block(entries, BLOCK_VBYTES) {
                (None, used) => json!({"min": min, "suggest": min, "note": format!(
                    "Mempool: {n} transactions, next block {:.0} % full – the minimum fee is enough (this arcade).", 100.0 * used / BLOCK_VBYTES)}),
                (Some(edge), _) => json!({"min": min, "suggest": round((edge + 0.1).max(min)), "note": format!(
                    "Mempool: {n} transactions, more than one block – the next block ends at {edge:.1} sat/vByte (this arcade).")}),
            }
        }
        Err(e) => json!({"min": min, "note": e}),
    }
}

/// Ein Vorschlag aus dem Mempool (sat/vByte): eigener Knoten - der naechste Block nachgebaut (Platz: Mindest);
/// geliehen - estimatesmartfee des Teilers fuer 2 Bloecke (sein Wort). Nie unter der Mindestgebuehr.
pub fn fee_hint(net: &str) -> Value {
    let min = min_rate(net);
    let Ok((_, src)) = chain_of(net) else { return json!({"min": min}) };
    let round = |x: f64| (x * 10.0).ceil() / 10.0;
    match src {
        // ARCADE: feste Saetze der Kette (arcnode estimatesmartfee), der Mempool sagt nichts dazu
        Src::Own(port) if net == crate::arc::NET => match share_rpc(port, "estimatesmartfee", json!([2])) {
            Ok(r) => json!({"min": min, "suggest": round((r["feerate"].as_f64().unwrap_or(0.0) * 1e8 / 1000.0).max(min)), "note": "ARCADE's usual fee (this arcade)."}),
            Err(e) => json!({"min": min, "note": e}),
        },
        Src::Own(port) => {
            // nur ein Mempool, der mithoert, sagt etwas: Relay-Verbindungen da und der Index fertig (sonst nimmt der Knoten
            // keine fremden Transaktionen an). Sonst kein Wert, sondern der Hinweis (User 2026-12-01).
            let info = share_rpc(port, "getmempoolinfo", json!([])).unwrap_or(Value::Null);
            let synced = own_stage(net, port).map(|r| r.is_ok()).unwrap_or(false);
            if info["relay_peers"].as_u64().unwrap_or(0) == 0 || !synced {
                let why = if !synced { "the node's index is still building" } else { "it has no relay connection right now" };
                return json!({"min": min, "incomplete": true, "note": format!("Our mempool is incomplete ({why}) – no reliable suggestion.")});
            }
            own_hint(port, min, round)
        }
        Src::Borrowed => match crate::borrow::call(net, &[("estimatesmartfee".into(), json!([2]))]) {
            Ok((_, a)) => match a.first().map(answer) {
                Some(Ok(r)) if r["feerate"].as_f64().is_some_and(|f| f > 0.0) => {
                    let s = r["feerate"].as_f64().unwrap() * 1e8 / 1000.0;
                    json!({"min": min, "suggest": round(s.max(min)), "note": format!("The sharer's estimate for the next 2 blocks: {:.1} sat/vByte.", s)})
                }
                _ => json!({"min": min, "suggest": min, "note": "The sharer has no estimate – the minimum fee is preset."}),
            },
            Err(e) => json!({"min": min, "note": e}),
        },
    }
}

/// Der Typ einer Adresse an ihrem Skript
fn kind_of(s: &[u8]) -> Option<&'static str> {
    if s.len() == 25 && s[0] == 0x76 {
        Some("legacy")
    } else if s.len() == 23 && s[0] == 0xa9 {
        Some("nested")
    } else if s.len() == 22 && s[0] == 0 && s[1] == 20 {
        Some("native")
    } else {
        None
    }
}

fn lent_coins(e: &Entry) -> Vec<Value> {
    e.list.iter().map(|c| json!({"txid": c.0, "vout": c.1, "sats": c.2, "height": c.3, "confirmations": Value::Null, "coinbase": false})).collect()
}

/// Die unverbrauchten Coins EINER Adresse auf einer Kette
/// mit "held" an denen, auf denen etwas liegt (ordguard.rs mit eigenem Ord-Index, sonst ordlent.rs)
pub fn coins_on(_app: &App, net: &str, address: &str) -> Result<Vec<Value>, String> {
    let mut coins = coins_unmarked(net, address)?;
    crate::ordlent::mark(net, &mut coins, true);
    Ok(coins)
}

fn coins_unmarked(net: &str, address: &str) -> Result<Vec<Value>, String> {
    let (p, src) = chain_of(net)?;
    let script = hex::decode(script_to(p, address)?).unwrap_or_default();
    kind_of(&script).ok_or("This address type is not kept here.")?;
    match src {
        Src::Own(port) => match own_stage(net, port)? {
            Ok(()) => own_coins(net, port, address, pegout_maturity_of(p)),
            Err((h, tip)) if tip.saturating_sub(h) <= SEND_LAG => own_coins(net, port, address, pegout_maturity_of(p)),
            Err(_) => Err("The index of this chain is still building.".into()),
        },
        Src::Borrowed => {
            let e = lent_state(net, &[(address.to_string(), script)]).and_then(|mut v| v.pop())
                .unwrap_or_else(|| cache().lock().unwrap().get(&(net.to_string(), address.to_string())).cloned().unwrap_or_default());
            if !e.ok {
                return Err(if e.status.is_empty() { "being read …".into() } else { e.status });
            }
            Ok(lent_coins(&e))
        }
    }
}

/// Eine fremde Adresse auf einer geliehenen Kette lesen lassen (Swaps: die Deckung des Makers); der Stand kommt danach
/// aus coins_on
pub fn read_borrowed(net: &str, address: &str) {
    if let Ok((p, Src::Borrowed)) = chain_of(net) {
        if let Some(s) = script_to(p, address).ok().and_then(|s| hex::decode(s).ok()) {
            borrowed_state(net, &[(address.to_string(), s)]);
        }
    }
}

/// Der Lese-Port von chaind-ng fuer eine Kette mit eigenem Knoten (omni.rs: ltctest)
pub(crate) fn own_port(net: &str) -> Option<&'static str> {
    own_chains().into_iter().find(|c| c.net == net).map(|c| keep(&c.rpc))
}

/// Wohin eine Zahlung auf `net` an `to` geht (MoonBrix, Plan S4): eine Adresse bleibt; ein Name `name.tld` (eine IP
/// in MoonBrix auf Kotia) wird nie geraten aufgeloest: auf Kotia die Adresse des IP-Besitzers, auf jeder anderen Coin die
/// Adresse, die der Besitzer dort bewiesen hat (Befehl 23, mb_wallets). Ohne Beweis: die Worte, warum nicht.
pub fn pay_to(_app: &App, net: &str, to: &str) -> Result<String, String> {
    let t = to.trim();
    let Some((ip, tld)) = name_parts(t) else { return Ok(t.to_string()) };
    let v = crate::mbx::call("mb_ip", json!([tld, ip]))?;
    let owner = v["owner"].as_str().ok_or_else(|| format!("{t} is not claimed"))?.to_string();
    if net == crate::mbx::NET {
        return Ok(owner);
    }
    let (p, _) = chain_of(net)?;
    let w = crate::mbx::call("mb_wallets", json!([owner]))?;
    w["proofs"].as_array().into_iter().flatten().find(|x| x[0] == net).and_then(|x| x[1].as_str().map(String::from))
        .ok_or_else(|| format!("{t} hasn't proven a {} address (wallet proofs): paste their address, or ask them to publish one", p.name))
}

/// `name.tld` (auch `1.2.3.4.tld`): (Name oder IP, TLD); eine Adresse hat keinen Punkt
pub fn name_parts(t: &str) -> Option<(String, String)> {
    let (ip, tld) = t.rsplit_once('.')?;
    (!ip.is_empty() && !tld.is_empty()).then(|| (ip.to_lowercase(), tld.to_lowercase()))
}

/// Ein Angebot merken wie pay_offer (omni.rs): /api/chainsend nimmt dann nur genau diese Transaktion
pub(crate) fn store_offer(app: &App, net: &str, tx: &Value, account: &str) -> String {
    let mut id = [0u8; 8];
    getrandom::getrandom(&mut id).ok();
    let id = hex::encode(id);
    let mut offers = app.offers.lock().unwrap();
    if offers.len() > 200 {
        offers.clear();
    }
    offers.insert(id.clone(), (format!("#{net}"), tx.clone(), account.to_string()));
    id
}

/// Angebot: `amount` (kleinste Einheit) von der Adresse `from` an `to` auf `net`, nur mit den Coins von `from`, mit genau
/// `fee` als Gebuehr (sat). Geschaetzt wird hier nichts (User 2026-12-01): der Browser baut zuerst mit fee 0, signiert,
/// liest die Groesse in vByte ab und fragt dann mit (vByte + 1) x Satz noch einmal - erst das sieht der Nutzer.
/// `all`: alles senden - alle Coins der Adresse, die Gebuehr geht ab, kein Wechselgeld (die Adresse ist danach leer).
/// `pegin` (MWEB, Nutzer 2026-12-21): an eine MWEB-Adresse der Kette (tmweb1 / ltcmweb1) - der Browser hat den MWEB-Teil schon gebaut und gibt dessen
/// Kernel-ID; der Ausgang ist dann OP_9 <Kernel-ID> ueber `amount` (der Peg-in), der MWEB-Teil kommt beim Senden dazu.
#[allow(clippy::too_many_arguments)]
pub fn pay_offer(app: &App, account: &str, net: &str, from: &str, to: &str, amount: u64, all: bool, fee: u64, pegin: Option<&str>) -> Result<Value, String> {
    let (p, src) = chain_of(net)?;
    let to_tag = name_parts(to.trim()).map(|_| to.trim().to_lowercase());
    let mweb_to = crate::mweb::is_address(net, to);
    if mweb_to && (pegin.is_none() || all) {
        return Err("To an MWEB address: the peg-in is built in the page (kernel id missing).".into());
    }
    let to = &if mweb_to { to.trim().to_string() } else { pay_to(app, net, to)? };
    let mine_s = hex::decode(script_to(p, from)?).unwrap_or_default();
    let kind = kind_of(&mine_s).ok_or("Sending from this address type is not possible here.")?;
    let mine = hex::encode(&mine_s);
    let to_script = match (mweb_to, pegin) {
        (true, Some(k)) => crate::mweb::pegin_script(k)?,
        _ => script_to(p, to)?,
    };
    // Staub je Ausgang (dust_of): die Zahlung an `to`, das Wechselgeld an `from`
    let to_dust = dust_hex(net, &to_script);
    let dust = dust_of(net, &mine_s);
    if !all && amount < to_dust {
        return Err(format!("Too little: at least {} {} (dust limit for this address).", fmt_pep(to_dust), unit(net)));
    }
    let mut coins = coins_on(app, net, from)?;
    coins.retain(|c| c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0)
        && !(c["coinbase"] == true && c["confirmations"].as_u64().unwrap_or(0) < 100)
        && !maturing(c, pegout_maturity_of(p)));
    // nie ausgegeben: Muenzen mit Inscription oder Runes (Nutzer 2026-12-22), auch nicht bei "All" oder einem Peg-in
    let held_note = crate::ordguard::note(&coins, net, unit(net));
    let ((held_n, held_sats), (unchecked_n, _)) = crate::ordguard::sums(&coins);
    coins.retain(|c| !blocked(c));
    coins.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    let left = if src == Src::Borrowed { coins.len().saturating_sub(MAX_INPUTS) } else { 0 };
    coins.truncate(coins.len() - left);
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    let amount = if all {
        for c in &coins {
            inputs.push(json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]}));
            total += c["sats"].as_u64().unwrap_or(0);
        }
        if inputs.is_empty() || total < fee + to_dust {
            return Err(format!("{from} holds too little to send anything after the fee ({} {}).{held_note}", fmt_pep(fee), unit(net)));
        }
        total - fee
    } else {
        for c in &coins {
            inputs.push(json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]}));
            total += c["sats"].as_u64().unwrap_or(0);
            if total >= amount + fee + dust || total == amount + fee {
                break;
            }
        }
        if inputs.is_empty() || total < amount + fee {
            return Err(format!("Not enough {} on {from}: {} needed (with fee {}). \"All\" sends everything that is left.{held_note}", unit(net), fmt_pep(amount + fee), fmt_pep(fee)));
        }
        amount
    };
    let change = total - amount - fee;
    let mut outputs = vec![json!({"value": amount, "script": to_script})];
    // Wechselgeld unter der Staubgrenze waere ein Ausgang, den keiner nimmt: es geht in die Gebuehr
    if change >= dust {
        outputs.push(json!({"value": change, "script": mine}));
    }
    let fee = total - outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let mut tx = json!({"version": if kind == "legacy" { 1 } else { 2 }, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": net, "kind": kind});
    if mweb_to {
        tx["pegin"] = json!(to_script[4..]);
    }
    if p.format.tx_time {
        tx["time"] = json!(now());
    }
    let mut id = [0u8; 8];
    getrandom::getrandom(&mut id).ok();
    let id = hex::encode(id);
    let mut offers = app.offers.lock().unwrap();
    if offers.len() > 200 {
        offers.clear();
    }
    offers.insert(id.clone(), (format!("#{net}"), tx.clone(), account.to_string()));
    Ok(json!({"offer": id, "tx": tx, "from": from, "to": to, "to_tag": to_tag, "kind": kind, "unit": unit(net), "testnet": is_testnet(net), "all": all, "left": left, "min_rate": min_rate(net),
        "held": held_sats, "held_coins": held_n, "held_what": crate::ordguard::what(net), "held_unchecked": unchecked_n}))
}

/// Die Coins, die eine Bitte einer App ausgeben darf: bestaetigt, reif, ohne Inscription oder Runes; groesste zuerst
pub fn spendable(app: &App, net: &str, from: &str) -> Result<Vec<Value>, String> {
    let (p, _) = chain_of(net)?;
    read_borrowed(net, from);
    let mut coins = coins_on(app, net, from)?;
    coins.retain(|c| c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0)
        && !(c["coinbase"] == true && c["confirmations"].as_u64().unwrap_or(0) < 100)
        && !maturing(c, pegout_maturity_of(p)) && !blocked(c));
    coins.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    Ok(coins)
}

/// Eine fertige Transaktion beim eigenen Knoten dieser Kette einreichen (nur eigene Knoten: tPEP, Kotia)
pub fn broadcast_own(net: &str, hexs: &str) -> Result<(), String> {
    let (p, src) = chain_of(net)?;
    let Src::Own(port) = src else { return Err(format!("{} does not run here", p.name)) };
    share_rpc(port, "sendrawtransaction", json!([hexs]))?;
    for (k, e) in cache().lock().unwrap().iter_mut() {
        if k.0 == net && !e.busy {
            e.at = 0;
        }
    }
    Ok(())
}

/// Eine unsignierte Transaktion auf `net` mit diesen Ausgaben (in dieser Reihenfolge), Coins nur von der P2PKH-Adresse
/// `from` (die auch der Eigentuemer des Angebots ist), genau `fee` Gebuehr, Wechselgeld zuletzt zurueck. Fuer Bitten der
/// Apps auf tPEP (sendreq.rs); dieselben Coins wie pay_offer: bestaetigt, reif, ohne Inscription oder Runes
pub fn fund_on(app: &App, from: &str, net: &str, mut outputs: Vec<Value>, fee: u64) -> Result<Value, String> {
    let (p, _) = chain_of(net)?;
    let mine = script_to(p, from)?;
    let dust = dust_hex(net, &mine);
    let need = outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>() + fee;
    let coins = spendable(app, net, from)?;
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    for c in &coins {
        inputs.push(json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]}));
        total += c["sats"].as_u64().unwrap_or(0);
        if total >= need + dust || total == need {
            break;
        }
    }
    if inputs.is_empty() {
        // ohne Coins ist auch die Gebuehr noch nicht bekannt
        return Err(format!("There are no {} to spend on {from} yet: even the fee needs some.", unit(net)));
    }
    if total < need {
        return Err(format!("Not enough {} on {from}: {} needed (with fee).", unit(net), fmt_pep(need)));
    }
    let change = total - need;
    if change >= dust {
        outputs.push(json!({"value": change, "script": mine}));
    }
    let fee = total - outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let mut tx = json!({"version": 1, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": net, "kind": "legacy"});
    if p.format.tx_time {
        tx["time"] = json!(now());
    }
    let id = store_offer(app, net, &tx, from);
    Ok(json!({"offer": id, "tx": tx, "from": from, "unit": unit(net), "min_rate": min_rate(net)}))
}

/// Die signierte Transaktion zum Angebot: pruefen (dieselben Eingaenge und Ausgaenge) und weitergeben
pub fn pay_send(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    let (Some(id), Some(hexs)) = (b["offer"].as_str(), b["hex"].as_str()) else { return Err("offer and hex missing".into()) };
    let (_, tx, owner) = app.offers.lock().unwrap().get(id).cloned().ok_or("offer unknown (build it again)")?;
    if owner != account {
        return Err("This offer belongs to another account.".into());
    }
    let net = tx["chain"].as_str().unwrap_or("").to_string();
    let (p, src) = chain_of(&net)?;
    let raw = hex::decode(hexs).map_err(|_| "not a transaction")?;
    // MWEB: ein Peg-in traegt seinen MWEB-Teil; verglichen wird der normale Teil (so steht er im Block, seine txid)
    let parts = if crate::mweb::NETS.contains(&net.as_str()) { crate::mweb::split(&raw)? } else { None };
    if parts.is_some() != tx["pegin"].is_string() || parts.as_ref().is_some_and(|x| x.2) {
        return Err("That is not the offered transaction (MWEB part) – nothing sent.".into());
    }
    let canonical = parts.map_or(raw, |x| x.0);
    let t = arcade_chain::Tx::parse_with(&canonical, &p.format).map_err(|_| "transaction unreadable")?;
    let want_in = tx["inputs"].as_array().cloned().unwrap_or_default();
    let want_out = tx["outputs"].as_array().cloned().unwrap_or_default();
    let same_in = t.inputs.len() == want_in.len() && t.inputs.iter().zip(&want_in).all(|(i, w)| {
        Some(i.prevout.txid.to_hex()) == w["txid"].as_str().map(|s| s.to_ascii_lowercase()) && w["vout"].as_u64() == Some(i.prevout.vout as u64)
    });
    let same_out = t.outputs.len() == want_out.len() && t.outputs.iter().zip(&want_out).all(|(o, w)| {
        w["value"].as_u64() == Some(o.value) && w["script"].as_str() == Some(hex::encode(&o.script_pubkey).as_str())
    });
    if !same_in || !same_out {
        return Err("That is not the offered transaction – nothing sent.".into());
    }
    match src {
        Src::Own(port) => {
            share_rpc(port, "sendrawtransaction", json!([hexs]))?;
        }
        Src::Borrowed => {
            // die Antwort des Teilers prueft borrow::check (txid = die der gesendeten Bytes)
            let (_, a) = crate::borrow::call(&net, &[("sendrawtransaction".into(), json!([hexs]))])?;
            answer(a.first().ok_or("no answer")?)?;
            crate::lent::sent(&net, &t);
        }
    }
    // die txid kommt immer aus den signierten Bytes, nie aus einer Antwort (Sicherheits-Review B-05)
    let txid = t.txid.to_hex();
    app.offers.lock().unwrap().remove(id);
    for (k, e) in cache().lock().unwrap().iter_mut() {
        if k.0 == net && !e.busy {
            e.at = 0;
        }
    }
    crate::log(&format!("{} gesendet: {txid}", p.name));
    Ok(json!({"txid": txid, "chain": net}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Aus dem eigenen Index: Gemintes erst ab der Reife, wartend Ausgegebenes gar nicht
    #[test]
    fn the_own_index_of_a_borrowed_chain_gives_balance_and_coins() {
        let id = |n: u64| format!("{n:064x}");
        crate::lent::tests::fake(move |path, _, _| {
            assert_eq!(path, "/main");
            let c = |n: u64, sats: u64, conf: u64, cb: bool| json!({"address": "A", "txid": id(n), "vout": 1, "sats": sats, "height": 100, "confirmations": conf, "coinbase": cb});
            Ok(json!({"height": 500, "coins": [c(1, 10, 5, false), c(2, 20, 5, true), c(3, 40, 100_000, true), c(4, 80, 5, false)]}))
        });
        // Coin 4 ging gerade von hier hinaus
        let mut raw = vec![1, 0, 0, 0, 1];
        raw.extend(Hash256::from_hex(&id(4)).unwrap().0);
        raw.extend([1, 0, 0, 0, 0, 255, 255, 255, 255, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0x51, 0, 0, 0, 0]);
        crate::lent::sent("main", &arcade_chain::Tx::parse(&raw).unwrap());
        let v = lent_state("main", &[("A".into(), vec![]), ("B".into(), vec![])]).unwrap();
        assert_eq!((v[0].confirmed, v[0].immature, v[0].coins, v[0].ok, v[0].unchecked), (50, 20, 3, true, 0));
        assert_eq!(v[0].list.iter().map(|c| c.2).collect::<Vec<_>>(), [40, 10], "the biggest first");
        assert_eq!((v[1].confirmed, v[1].coins, v[1].ok), (0, 0, true));
    }

    #[test]
    fn coins_of_several_sharers_are_joined_once() {
        let who = ["A".to_string(), "B".to_string()];
        let r = union(&who, &[
            json!({"coins": {"A": [["AA", 0, 5, 10]]}}),
            json!({"coins": {"A": [["aa", 0, 5, 10], ["bb", 1, 7, 11]], "X": [["cc", 0, 1, 1]]}}),
            json!({"coins": {"A": [["aa", 0, 900, 10]]}}),
        ]);
        assert_eq!(r, json!({"coins": {"A": [["AA", 0, 5, 10], ["bb", 1, 7, 11], ["aa", 0, 900, 10]], "B": []}}));
    }

    #[test]
    fn sharers_that_scanned_are_asked_first_newest_first() {
        {
            let mut g = can_scan().lock().unwrap();
            g.insert(("alt".into(), "xnet".into()), 100);
            g.insert(("neu".into(), "xnet".into()), 200);
            g.insert(("andere".into(), "ynet".into()), 300);
        }
        assert_eq!(scanners("xnet"), vec!["neu".to_string(), "alt".to_string()]);
        assert_eq!(scanners("ynet"), vec!["andere".to_string()]);
        assert!(scanners("znet").is_empty());
    }

    /// Coins mit Inscription oder Runes (ordguard.rs, Nutzer 2026-12-22): kein Sender nimmt sie, sie stehen nicht im
    /// verfuegbaren Kontostand; ungepruefte stehen darin, sind aber auch nicht ausgebbar
    #[test]
    fn coins_with_inscriptions_or_runes_are_no_money() {
        let c = |sats: u64, held: &str| {
            let mut v = json!({"txid": format!("{sats:064x}"), "vout": 0, "sats": sats, "confirmations": 9, "coinbase": false});
            if !held.is_empty() { v["held"] = json!(held); }
            v
        };
        let cs = vec![c(100, ""), c(200, "inscription"), c(400, "runes"), c(800, "unchecked")];
        assert_eq!(cs.iter().map(blocked).collect::<Vec<_>>(), [false, true, true, true]);
        assert_eq!(own_sums(&cs, 6), (100 + 800, 0, 0, None));
        let mut item = json!({});
        held_fields(&mut item, &cs, "ltc");
        assert_eq!(item, json!({"held": 600, "held_coins": 2, "held_what": "an inscription or runes", "held_unchecked": 1}));
        let mut none = json!({});
        held_fields(&mut none, &cs[..1], "ltc");
        assert_eq!(none, json!({}));
    }

    #[test]
    fn a_young_pegout_is_neither_available_nor_spendable() {
        let c = |sats: u64, conf: u64, pegout: bool| {
            let mut v = json!({"txid": format!("{sats:064x}"), "vout": 1, "sats": sats, "confirmations": conf, "coinbase": false});
            if pegout { v["pegout"] = json!(true); v["pegout_maturity"] = json!(6); }
            v
        };
        let cs = vec![c(100, 3, false), c(200, 2, true), c(400, 5, true), c(800, 6, true), c(1600, 0, false)];
        assert_eq!(own_sums(&cs, 6), (100 + 800, 1600, 200 + 400, Some(2)));
        assert!(maturing(&cs[1], 6) && maturing(&cs[2], 6) && !maturing(&cs[3], 6) && !maturing(&cs[0], 6));
        assert!(pegout_maturing(&cs[2]) && !pegout_maturing(&cs[3]));
        assert_eq!((pegout_maturity_of(&arcade_chain::params::LITECOIN_TEST), pegout_maturity_of(&arcade_chain::params::LITECOIN_MAIN)), (6, 6));
        let mut item = json!({});
        maturing_fields(&mut item, 600, Some(2), 6);
        assert_eq!((item["maturing"].clone(), item["maturing_confirmations"].clone(), item["pegout_maturity"].clone()), (json!(600), json!(2), json!(6)));
        let mut none = json!({});
        maturing_fields(&mut none, 0, None, 6);
        assert!(none.get("maturing").is_none());
    }

    #[test]
    fn borrowed_coins_biggest_first_and_mined_ones_wait() {
        let c = |n: u64, v: u64| (format!("{n:064x}"), 0u32, v, n);
        let list: Vec<Coin> = (0..MAX_COINS as u64 + 5).map(|n| c(n, n + 1)).collect();
        let (old, new, over) = split_coins(list, |c| c.3 == 2000);
        assert_eq!((old.len(), new.len(), over), (1, MAX_COINS - 1, 5));
        assert_eq!(new[0].2, MAX_COINS as u64 + 5);
        assert!(new.iter().all(|c| c.2 > 5), "the smallest are left out");
        let mut e = Entry::default();
        add_coin(&mut e, &c(1, 10), true, 239, 240);
        add_coin(&mut e, &c(2, 20), true, 240, 240);
        add_coin(&mut e, &c(3, 40), false, 1, 240);
        assert_eq!((e.immature, e.confirmed, e.list.len()), (10, 60, 2));
    }

    #[test]
    fn suggestion_is_the_next_block() {
        // Platz im Block: Mindestgebuehr, auch wenn der Median hoch ist
        let (edge, used) = next_block(vec![(50.0, 200.0), (20.0, 300.0), (1.0, 500.0)], 10_000.0);
        assert_eq!((edge, used), (None, 1_000.0));
        // voll: der Satz der ersten Transaktion, die nicht mehr hineinpasst
        let (edge, used) = next_block(vec![(1.0, 400.0), (30.0, 400.0), (5.0, 400.0), (12.0, 400.0)], 1_000.0);
        assert_eq!((edge, used), (Some(5.0), 800.0));
        assert_eq!(next_block(vec![], 1_000.0), (None, 0.0));
    }

    /// Die echten Staubgrenzen (Quellcode Litecoin Core 24 / qKotia 590534f, Nutzer 2026-12-20)
    #[test]
    fn dust_from_node_source() {
        let pkh = [&[0x76u8, 0xa9, 20][..], &[1; 20], &[0x88, 0xac]].concat();
        let sh = [&[0xa9u8, 20][..], &[1; 20], &[0x87]].concat();
        let wpkh = [&[0u8, 20][..], &[1; 20]].concat();
        let tr = [&[0x51u8, 32][..], &[1; 32]].concat();
        let wsh = [&[0u8, 32][..], &[1; 32]].concat();
        let ret = [0x6au8, 1, 0];
        for (net, want) in [("ltc", [5_460, 5_400, 2_940, 3_300, 3_300]), ("ltctest", [5_460, 5_400, 2_940, 3_300, 3_300]), ("btc", [546, 540, 294, 330, 330]), ("btctest", [546, 540, 294, 330, 330])] {
            assert_eq!([dust_of(net, &pkh), dust_of(net, &sh), dust_of(net, &wpkh), dust_of(net, &tr), dust_of(net, &wsh)], want, "{net}");
        }
        assert_eq!(dust_of("kot", &pkh), 5_460);
        assert_eq!(dust_of("kot", &sh), 5_400);
        assert_eq!(dust_of("ltc", &ret), 0);
        assert_eq!(dust_of("kot", &ret), 0);
        assert_eq!(dust_of("doge", &pkh), fee_policy("doge").1);
    }

    #[test]
    fn fees_addresses_and_bech32() {
        let get = |net: &str| params(net).unwrap();
        assert_eq!(fee_policy("doge"), (100_000, 1_000_000));
        assert_eq!(fee_policy("dgb"), (100_000, 5_460));
        assert_eq!(fee_policy("ltc"), (1_000, 1_000));
        assert_eq!(min_rate("ltc"), 1.0);
        assert_eq!(min_rate("doge"), 100.0);
        assert_eq!(min_rate("btctest"), 0.1);
        assert_eq!(min_rate("btc"), 0.1);
        assert_eq!(fee_policy("btctest").1, 1_000);
        let doge = get("doge");
        assert!(script_to(doge, "DBus3bamQjgJULBJtYXpEzDWQRwF5iwxgC").unwrap().starts_with("76a914"));
        assert!(script_to(doge, "nZVmfmUtKPmskB9Ds4P9GUJy9eYFqPKHqH").is_err());
        assert!(script_to(doge, "DBus3bamQjgJULBJtYXpEzDWQRwF5iwxgD").is_err());
        // bech32 (BIP173) und bech32m (BIP350), Pruefsumme und hrp
        assert_eq!(segwit_decode("bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu").map(|x| (x.0, x.1, hex::encode(x.2))),
            Some(("bc".into(), 0, "c0cebcd6c3d3ca8c75dc5ec62ebe55330ef910e2".into())));
        assert_eq!(segwit_decode("bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr").map(|x| (x.1, x.2.len())), Some((1, 32)));
        assert!(segwit_decode("bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyv").is_none());
        assert!(segwit_decode("bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcs").is_none());
        let ltc = get("ltc");
        assert!(script_to(ltc, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu").is_err()); // falscher hrp
        assert!(script_to(doge, "bc1qcr8te4kr609gcawutmrza0j4xv80jy8z306fyu").is_err()); // Dogecoin hat kein SegWit
        assert_eq!(kind_of(&hex::decode("0014c0cebcd6c3d3ca8c75dc5ec62ebe55330ef910e2").unwrap()), Some("native"));
    }
}
