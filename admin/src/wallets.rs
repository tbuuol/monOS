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
//!   - Geliehene Ketten (die der Betreiber zum Leihen eingeschaltet hat): Coins nur aus unserem eigenen Index (lent.rs,
//!     lentd liest ihn aus den Bloecken). Index-Daten anderer Arcades nehmen wir nicht an (Nutzer 2026-12-24); solange
//!     unserer nicht an der Spitze ist, gibt es keinen Kontostand. Senden geht ueber die Teiler.
//!
//! Senden wie arcade-v1 coinsend.rs: gewoehnliche Zahlung, Gebuehr und Staub je Kette, Wechselgeld an dieselbe Adresse;
//! signiert wird im Browser, hier wird geprueft, dass es die angebotene Transaktion ist, dann weitergegeben.

use super::*;
use arcade_chain::params::ChainParams;
use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::Instant;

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
const TYPES: &[&str] = &["legacy", "nested", "native", "pq"];
/// "Quantum Q" (pq; Nutzer 2026-12-29): die Adressen von Kotia, deren Schluessel fuer ML-DSA-44 gemacht sind (qKotia 28.4.0, doc/p2mr.md und
/// doc/kotia-rules.md). Hier steht ihr erstes Byte, das Skript ist <20 Bytes> OP_NOP4. In den Parametern der Kette fehlen sie: dort nennt sie
/// nur, wer ihre Unterschriften prueft (chaind)
pub(crate) fn pq_version(p: &ChainParams) -> Option<u8> {
    (p.key == arcade_chain::params::KOTIA_MAIN.key).then_some(58)
}
/// So gross ist eine Eingabe von Quantum Q: Schluessel und Unterschrift stehen ganz in der Transaktion
pub(crate) const PQ_IN: u64 = 3_799;
/// So viele davon passen in eine Transaktion (die Knoten nehmen 100.000 Bytes)
const PQ_MOST: usize = 26;
/// geliehen: hoechstens so viele Eingaenge je Transaktion (Standardgroesse 100 kB, und die Seite schickt sie in einem Stueck)
const MAX_INPUTS: usize = 400;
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

/// Das Ausgabe-Skript einer Adresse auf der Kette (P2PKH, P2SH; bech32 auf SegWit-Ketten; Quantum Q auf Kotia), hex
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
    } else if Some(v[0]) == pq_version(p) {
        Ok(format!("14{h}b3"))
    } else {
        Err(format!("That is not a {} address.", p.name))
    }
}

/// Passt eine genannte Adresse zum Typ? (legacy = P2PKH, nested = P2SH, native = P2WPKH, pq = Quantum Q) -> ihr Skript
fn own_script(p: &ChainParams, kind: &str, address: &str) -> Option<Vec<u8>> {
    let s = hex::decode(script_to(p, address).ok()?).ok()?;
    let ok = match kind {
        "legacy" => s.len() == 25 && s[0] == 0x76,
        "nested" => s.len() == 23 && s[0] == 0xa9,
        "native" => s.len() == 22 && s[0] == 0 && s[1] == 20,
        "pq" => kind_of(&s) == Some("pq"),
        _ => false,
    };
    ok.then_some(s)
}

// ------------------------------------------------------------------ Ketten und ihre Quellen

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Src {
    Own(&'static str),
    Borrowed,
}

pub(crate) fn borrow_on(net: &str) -> bool {
    crate::borrow::status()["chains"].as_array().is_some_and(|a| a.iter().any(|c| c["net"] == net && c["borrow"] == true))
}

pub(crate) fn chain_of(net: &str) -> Result<(&'static ChainParams, Src), String> {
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
            "unit": unit(net), "pkh": p.p2pkh_version, "p2sh": p.p2sh_version, "hrp": p.bech32_hrp, "segwit": segwit, "pq": pq_version(p),
            "testnet": is_testnet(net), "account": account, "source": match src { Src::Own(_) => "own", Src::Borrowed => "borrowed" },
            "send": true, "pace": crate::pace::of(net)}))
    }).collect();
    let mut offered = Vec::new();
    for c in st["chains"].as_array().cloned().unwrap_or_default() {
        let net = c["net"].as_str().unwrap_or("");
        if net.is_empty() || nets.contains(&net) || !c["sharers"].as_array().is_some_and(|s| !s.is_empty()) {
            continue;
        }
        let why = if params(net).is_some() { "offered in the mesh – not usable on this arcade yet" } else { "offered in the mesh – this arcade cannot check this chain yet" };
        offered.push(json!({"chain": net, "name": c["name"], "why": why}));
    }
    json!({"chains": list, "offered": offered})
}

// ------------------------------------------------------------------ eigene Knoten (chaind-ng, Lese-Port)

/// Der eine Text fuer jeden Verbindungsfehler zu einem Dienst dieser Box (aus, haengt, bricht ab). Der genaue Grund steht im
/// Log; die Seite bekommt ihn mit dem Namen der Kette (`plain`)
pub const SILENT: &str = "This arcade's node is not answering right now.";

/// Ob eine Transaktion hinausging, wenn der Knoten so antwortete: bei Schweigen weiss es niemand
pub fn unsure(e: &str) -> bool {
    e == SILENT || e.ends_with(UNHEARD)
}
/// Die Absage einer Sendung als Satz: "{who} refused it: ..."; schwieg der Knoten, bleibt der Satz stehen, an dem `unsure` haengt
pub fn refused(who: &str, e: String) -> String {
    if unsure(&e) { e } else { format!("{who} refused it: {e}") }
}
/// Womit eine Sendung ueber andere Arcades endet, auf die keine geantwortet hat
pub const UNHEARD: &str = "It is not sure whether this payment went out.";

/// Senden ueber den eigenen Knoten. Warten genau diese Bytes dort schon auf ihren Block, ist sie gesendet
pub(crate) fn send_own(port: &str, hexs: &str) -> Result<(), String> {
    match share_rpc(port, "sendrawtransaction", json!([hexs])) {
        Err(e) if e != "txn-already-in-mempool" => Err(e),
        _ => Ok(()),
    }
}

/// Einen Verbindungsfehler mit dem Namen der Kette sagen; alles andere bleibt, wie es ist
pub fn plain(net: &str, e: &str) -> String {
    if e != SILENT {
        return e.to_string();
    }
    let name = params(net).map_or("This chain", |p| p.name);
    format!("{name} is not answering on this arcade right now. Your coins are safe, please try again in a minute.")
}

/// So lange wartet eine Antwort hoechstens; `QUICK` fuer kurze Fragen (Stand der Kette, ein Name): haengt ein Knoten, sollen
/// nicht wenige offene Seiten alle Plaetze dieses Dienstes belegen (Website-Plan 2026-12-26, PK4)
const LONG: Duration = Duration::from_secs(20);
const QUICK: Duration = Duration::from_secs(4);

/// Ein Knoten, der auf eine kurze Frage schwieg, wird so lange nicht noch einmal kurz gefragt
const QUIET: Duration = Duration::from_secs(5);

/// POST an einen Dienst dieser Box -> der Rumpf seiner Antwort
fn post(port: &str, path: &str, body: &str, wait: Duration) -> Result<Vec<u8>, String> {
    http(port, "POST", path, body, wait)
}

/// GET an einen Dienst dieser Box, kurz (lentd /status)
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn fetch(port: &str, path: &str) -> Result<Value, String> {
    serde_json::from_slice(&http(port, "GET", path, "", QUICK)?).map_err(|_| silent(port, "no JSON"))
}

fn http(port: &str, verb: &str, path: &str, body: &str, wait: Duration) -> Result<Vec<u8>, String> {
    let go = || -> Result<Vec<u8>, String> {
        let mut s = TcpStream::connect_timeout(&port.parse().map_err(|_| "Port")?, Duration::from_secs(3)).map_err(|e| e.to_string())?;
        s.set_read_timeout(Some(wait)).ok();
        s.set_write_timeout(Some(wait)).ok();
        write!(s, "{verb} {path} HTTP/1.1\r\nHost: {port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
            .map_err(|e| e.to_string())?;
        let mut resp = Vec::new();
        s.read_to_end(&mut resp).map_err(|e| e.to_string())?;
        let at = resp.windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + 4).ok_or("no answer")?;
        Ok(resp.split_off(at))
    };
    go().map_err(|e| silent(port, &e))
}

/// Den Grund ins Log (je Dienst hoechstens einmal in der Minute), zurueck kommt der feste Text
pub(crate) fn silent(port: &str, why: &str) -> String {
    static SAID: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());
    let mut said = SAID.lock().unwrap();
    if said.get(port).is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
        said.insert(port.to_string(), Instant::now());
        crate::log(&format!("{port} antwortet nicht: {why}"));
    }
    SILENT.to_string()
}

fn rpc(port: &str, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
    let body = json!({"jsonrpc": "1.0", "id": "wallets", "method": method, "params": params}).to_string();
    let v: Value = serde_json::from_slice(&post(port, "/", &body, wait)?).map_err(|_| silent(port, "no JSON"))?;
    if !v["error"].is_null() {
        return Err(v["error"]["message"].as_str().unwrap_or("error").to_string());
    }
    Ok(v["result"].clone())
}

pub(crate) fn share_rpc(port: &str, method: &str, params: Value) -> Result<Value, String> {
    rpc(port, method, params, LONG)
}

/// Eine Frage, die hoechstens `wait` dauern darf (explorer.rs)
pub(crate) fn share_within(port: &str, method: &str, params: Value, wait: Duration) -> Result<Value, String> {
    rpc(port, method, params, wait)
}

/// Eine kurze Frage: wartet hoechstens `QUICK`, und einen Knoten, der eben schwieg, gar nicht erst
pub(crate) fn share_quick(port: &str, method: &str, params: Value) -> Result<Value, String> {
    static QUIET_SINCE: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());
    if QUIET_SINCE.lock().unwrap().get(port).is_some_and(|t| t.elapsed() < QUIET) {
        return Err(SILENT.to_string());
    }
    let r = rpc(port, method, params, QUICK);
    if r.as_ref().is_err_and(|e| e == SILENT) {
        QUIET_SINCE.lock().unwrap().insert(port.to_string(), Instant::now());
    }
    r
}

/// Mehrere Aufrufe in einem Paket am Lese-Port: je Aufruf Ergebnis oder Fehlertext, in der Reihenfolge der Aufrufe
pub(crate) fn share_batch(port: &str, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, String> {
    post_batch(port, "/", calls)
}

/// Dasselbe unter einem Pfad (lentd: je Kette einer)
pub(crate) fn post_batch(port: &str, path: &str, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, String>>, String> {
    let body = Value::Array(calls.iter().enumerate().map(|(n, (m, p))| json!({"jsonrpc": "1.0", "id": n, "method": m, "params": p})).collect()).to_string();
    let v: Value = serde_json::from_slice(&post(port, path, &body, LONG)?).map_err(|_| silent(port, "no JSON"))?;
    let list = v.as_array().filter(|l| l.len() == calls.len()).ok_or_else(|| silent(port, "wrong number of answers"))?;
    list.iter().enumerate().map(|(n, a)| {
        if a["id"].as_u64() != Some(n as u64) {
            return Err(silent(port, "answers out of order"));
        }
        Ok(if a["error"].is_null() { Ok(a["result"].clone()) } else { Err(a["error"]["message"].as_str().unwrap_or("error").to_string()) })
    }).collect()
}

/// Senden auch, wenn der eigene Index hoechstens so viele Bloecke zurueckliegt (User 2026-12-02: "mit 6 Bloecken und
/// Hinweis"); eine inzwischen ausgegebene Muenze lehnt das Netz ab, verloren geht nichts.
const SEND_LAG: u64 = 6;
/// Fehlen dem Index nur die neuesten Bloecke? (indexed, tip) aus own_stage
fn near((h, tip): (u64, u64)) -> bool {
    tip.saturating_sub(h) <= SEND_LAG
}

/// Stand eines eigenen Knotens: Ok(()) wenn synchron, sonst Err((indexed, tip))
fn own_stage(net: &str, port: &str) -> Result<Result<(), (u64, u64)>, String> {
    if net == crate::arc::NET {
        return crate::arc::node_stage();
    }
    let st = share_quick(port, "getchainstage", json!([]))?;
    let (indexed, blocks) = (st["indexed"].as_u64().unwrap_or(0), st["blocks_on_disk"].as_u64().unwrap_or(0));
    if st["stage"] == "synchron" {
        return Ok(Ok(()));
    }
    Ok(Err((indexed, st["network_height"].as_u64().unwrap_or(blocks).max(blocks))))
}

/// Coins einer Adresse am eigenen Knoten. `pegout` (MWEB, Nutzer 2026-12-22, Plan mweb-pegout-reife-plan-2026-12-22.md):
/// ein Peg-out aus der HogEx, erst nach `pegout_maturity` Bloecken ausgebbar (Litecoin 6); die Seite zeigt
/// "Peg-out · n/6 confirmations", danach "Peg-out"
/// Ein gemintetes Coin traegt die Reife seiner Kette (`maturity`, Nutzer 2026-12-26): die Seite zeigt "Mined · n/240"
fn own_coins(net: &str, port: &str, address: &str, p: &ChainParams) -> Result<Vec<Value>, String> {
    if net == crate::arc::NET {
        let mut list = crate::arc::node_coins(address)?;
        list.iter_mut().for_each(|c| with_maturity(c, p));
        mark_held(net, port, &mut list);
        return Ok(list);
    }
    let r = share_rpc(port, "getaddresscoins", json!([address]))?;
    let mut list: Vec<Value> = r.as_array().cloned().or_else(|| r["coins"].as_array().cloned()).unwrap_or_default().into_iter()
        .map(|c| {
            let mut o = json!({"txid": c["txid"], "vout": c["vout"], "sats": c["sats"], "confirmations": c["confirmations"], "height": c["height"], "coinbase": c["coinbase"]});
            if c["pegout"] == true {
                o["pegout"] = json!(true);
                o["pegout_maturity"] = json!(pegout_maturity_of(p));
            }
            with_maturity(&mut o, p);
            o
        })
        .collect();
    mark_held(net, port, &mut list);
    Ok(list)
}

/// Muenzen mit Inscription oder Runes: "held" (ordguard.rs, Nutzer 2026-12-22)
/// tPEP und ARCADE: der Knoten fuehrt dort keinen Ord-Index, unser Ledger aber schon (arcledger)
fn mark_held(net: &str, port: &str, list: &mut [Value]) {
    if crate::ledger::coin_run(net).is_some() {
        crate::ordguard::mark(net, list, &|calls| crate::ledger::ord_ask(net, calls));
    } else {
        crate::ordguard::mark(net, list, &|calls| share_batch(port, calls));
    }
}

/// Das eigene Wechselgeld auf `from`, das noch auf seinen Block wartet und schon wieder ausgegeben werden darf (waiting.rs):
/// eine zweite Aktion vor dem naechsten Block geht (Website-Plan 2026-12-26, D4). Nur am eigenen Knoten. `more`: weitere eigene
/// Adressen, von denen die wartende Zahlung auch genommen haben kann (waiting.rs). `size`: so gross wird die neue Zahlung ohne dieses
/// Wechselgeld (vByte); `pile`: was unbestaetigt schon an ihr haengt. Es kommt nur so viel, wie alle Knoten zusammen annehmen (D7);
/// auf ARCADE zaehlt der eigene Knoten selbst
pub fn waiting_change(net: &str, from: &str, more: &[&str], size: u64, pile: &mut crate::waiting::Pile) -> Result<Vec<Value>, String> {
    let (p, Src::Own(port)) = chain_of(net)? else { return Ok(Vec::new()) };
    let ask = |m: &str, q: Value| if net == crate::arc::NET { crate::arc::ask(m, q) } else { share_rpc(port, m, q) };
    let room = (net != crate::arc::NET).then_some(crate::waiting::Room { n: 1, size, pile });
    crate::waiting::change(&ask, p, from, more, &|l| mark_held(net, port, l), room).map_err(|e| plain(net, &e))
}

/// So viele vByte kostet ein Eingang dieser Art hoechstens
fn in_size(kind: &str) -> u64 {
    if kind == "pq" { PQ_IN } else { crate::waiting::IN_SIZE }
}

/// Wie gross eine Zahlung mit so vielen Eingaengen dieser Art hoechstens wird (vByte), fuer `waiting_change`
fn size_with(coins: usize, kind: &str) -> u64 {
    400 + in_size(kind) * coins as u64
}

/// Reicht das bestaetigte Geld in `coins` nicht fuer `need`, zaehlt danach auch dieses Wechselgeld
fn add_change(coins: &mut Vec<Value>, need: u64, change: impl FnOnce() -> Result<Vec<Value>, String>) -> Result<(), String> {
    let sats = |c: &Value| c["sats"].as_u64().unwrap_or(0);
    if coins.iter().map(sats).sum::<u64>() < need {
        let mut more = change()?;
        more.sort_by_key(|c| std::cmp::Reverse(sats(c)));
        coins.extend(more);
    }
    Ok(())
}

/// Die Reife eines MWEB-Peg-outs auf der Kette (Litecoin PEGOUT_MATURITY = 6, aus den Kettenregeln); 0 ohne MWEB
fn pegout_maturity_of(p: &ChainParams) -> u32 {
    p.value_rules.map_or(0, |v| v.pegout_maturity)
}

/// Ein Peg-out-Coin, der noch reift (weniger als `pegout_maturity` Bestaetigungen): nicht verfuegbar, nicht ausgebbar
fn maturing(c: &Value, pegout_maturity: u32) -> bool {
    c["pegout"] == true && c["confirmations"].as_u64().unwrap_or(0) < u64::from(pegout_maturity)
}

/// Einem gemineten (auf Kotia auch gestakten) Coin die Reife seiner Kette anheften: Litecoin 100, Pepecoin 240, Kotia 20
fn with_maturity(c: &mut Value, p: &ChainParams) {
    if c["coinbase"] == true {
        c["maturity"] = json!(p.coinbase_maturity);
    }
}

/// Gemint und noch nicht reif: kein Knoten nimmt eine Transaktion, die ihn ausgibt
pub fn unripe(c: &Value) -> bool {
    c["coinbase"] == true && c["confirmations"].as_u64().unwrap_or(0) < c["maturity"].as_u64().unwrap_or(100)
}

/// Fuer jeden Sender: ein Coin aus coins_on, der nicht als Geld ausgegeben werden darf - mit Inscription oder Runes (oder
/// darauf nicht geprueft, ordguard.rs), gemint und noch nicht reif, oder ein Peg-out, der noch reift
pub fn blocked(c: &Value) -> bool {
    c["held"].is_string() || unripe(c) || pegout_maturing(c)
}

/// Ein Coin aus coins_on, der als Peg-out noch reift (die Reife steht am Coin)
pub fn pegout_maturing(c: &Value) -> bool {
    c["pegout"] == true && c["confirmations"].as_u64().unwrap_or(0) < c["pegout_maturity"].as_u64().unwrap_or(6)
}

/// Kontostand aus den Coins am eigenen Knoten: verfuegbar (bestaetigt, ohne unreife geminte, ohne reifende Peg-outs, ohne Coins mit Inscription
/// oder Runes), unbestaetigt,
/// reifende Peg-outs (Summe) und die wenigsten Bestaetigungen unter ihnen (fuer "n/6")
fn own_sums(cs: &[Value], pegout_maturity: u32) -> (u64, u64, u64, Option<u64>) {
    let sats = |x: &Value| x["sats"].as_u64().unwrap_or(0);
    let conf = |x: &Value| x["confirmations"].as_u64().unwrap_or(0);
    let kept = |x: &Value| x["held"].as_str().is_some_and(|w| w != "unchecked");
    let ripe = cs.iter().filter(|x| conf(x) > 0 && !unripe(x) && !maturing(x, pegout_maturity) && !kept(x));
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
/// Gemint und noch nicht reif (Summe): fuer "mined, not mature yet"
fn unripe_sats(cs: &[Value]) -> u64 {
    cs.iter().filter(|c| unripe(c)).map(|c| c["sats"].as_u64().unwrap_or(0)).sum()
}

fn maturing_fields(item: &mut Value, maturing: u64, least: Option<u64>, pegout_maturity: u32) {
    if maturing > 0 {
        item["maturing"] = json!(maturing);
        item["maturing_confirmations"] = json!(least.unwrap_or(0));
        item["pegout_maturity"] = json!(pegout_maturity);
    }
}

// ------------------------------------------------------------------ geliehene Ketten (eigener Index, lentd)

/// Der Stand einer Adresse auf einer geliehenen Kette
#[derive(Clone, Default)]
struct Entry {
    ok: bool,
    status: String,
    confirmed: u64,
    coins: usize,
    /// gemint, aber noch nicht reif (coinbase_maturity): weder in `confirmed` noch in `list`
    immature: u64,
    /// die unverbrauchten Coins: (txid, vout, sats, Hoehe)
    list: Vec<Coin>,
    /// eigenes Geld, das mit einer von hier gesendeten Transaktion zurueckkommt und noch auf ihren Block wartet
    waiting: Vec<(String, u32, u64)>,
    /// was mindestens zwei Teiler als unterwegs hierher melden (borrow.rs pool_pays): nur zum Ansehen, nie Guthaben
    announced: Vec<(String, u32, u64)>,
}
/// (txid, vout, sats, Hoehe)
type Coin = (String, u32, u64, u64);

fn answer(a: &Value) -> Result<&Value, String> {
    if let Some(e) = a.get("e").filter(|e| !e.is_null()) {
        return Err(e.as_str().map(String::from).unwrap_or_else(|| e.to_string()));
    }
    a.get("r").ok_or_else(|| "empty answer".to_string())
}

fn add_coin(e: &mut Entry, c: &Coin, mined: bool, confirmations: u64, maturity: u32) {
    if mined && confirmations < u64::from(maturity) {
        e.immature += c.2;
    } else {
        e.confirmed += c.2;
        e.list.push(c.clone());
    }
}

/// Der Stand aus unserem eigenen Index dieser geliehenen Kette (lent.rs), sofort und ohne einen Teiler nach einer Adresse zu
/// fragen; None: er ist nicht ganz da. Was schon in einer wartenden Transaktion ausgegeben ist, zaehlt nicht mehr.
fn lent_state(net: &str, addrs: &[(String, Vec<u8>)]) -> Option<Vec<Entry>> {
    let p = params(net)?;
    let names: Vec<String> = addrs.iter().map(|a| a.0.clone()).collect();
    let coins = crate::lent::coins(net, &names)?;
    let scripts: Vec<&[u8]> = addrs.iter().map(|a| a.1.as_slice()).collect();
    let (mut waiting, mut announced) = (crate::lent::coming(net, &scripts), crate::borrow::pool_pays(net, &scripts, 2));
    Some(coins.into_iter().enumerate().map(|(n, cs)| {
        let mut e = Entry { ok: true, status: "own index".into(), waiting: waiting.get_mut(n).map(std::mem::take).unwrap_or_default(),
            announced: announced.get_mut(n).map(std::mem::take).unwrap_or_default(), ..Default::default() };
        // schon im Block und damit im Index: nicht doppelt
        e.waiting.retain(|w| !cs.iter().any(|c| c.txid == w.0 && c.vout == w.1));
        e.announced.retain(|w| !cs.iter().any(|c| c.txid == w.0 && c.vout == w.1) && !e.waiting.iter().any(|x| x.0 == w.0 && x.1 == w.1));
        for c in cs.into_iter().filter(|c| !crate::lent::leaving(net, &c.txid, c.vout)) {
            e.coins += 1;
            add_coin(&mut e, &(c.txid, c.vout, c.sats, c.height), c.coinbase, c.confirmations, p.coinbase_maturity);
        }
        e.list.sort_by(|a, b| b.2.cmp(&a.2).then(a.3.cmp(&b.3)));
        e
    }).collect())
}

/// Der Stand der Adressen einer geliehenen Kette: nur aus dem eigenen Index
fn borrowed_state(net: &str, addrs: &[(String, Vec<u8>)]) -> Vec<Entry> {
    lent_state(net, addrs).unwrap_or_else(|| {
        let why = reading(net);
        addrs.iter().map(|_| Entry { status: why.clone(), ..Default::default() }).collect()
    })
}

/// Unser Index dieser geliehenen Kette ist noch nicht (oder gerade nicht) an der Spitze: warum (lent.rs)
fn reading(net: &str) -> String {
    crate::lent::why(net).map(|w| w.0).unwrap_or_else(|| "This arcade is still reading this chain. The balance shows up as soon as it is complete.".into())
}

// ------------------------------------------------------------------ Guthaben aller Ketten

/// Die Adressen, die die Seite fuer eine Kette nennt, geprueft: [(Typ, Adresse, Skript)]
fn named(p: &ChainParams, given: &Value) -> Vec<(String, String, Vec<u8>)> {
    TYPES.iter().filter_map(|t| {
        let a = given.get(*t)?.as_str()?.to_string();
        own_script(p, t, &a).map(|s| (t.to_string(), a, s))
    }).collect()
}

/// Je Kette: die genannten Adressen mit Guthaben (je Adresse) und das Total. `addrs`: {chain: {legacy, nested, native, pq}}
/// (vom Browser). ARCADE: die Konto-Adresse, auch ohne Nennung.
pub fn list(_app: &App, _account: &str, addrs: &Value) -> Value {
    let cp = chain_params();
    let chains = cp["chains"].as_array().cloned().unwrap_or_default();
    // die Ketten nebeneinander: eine, die haengt, haelt die anderen nicht auf (Website-Plan 2026-12-26, K5)
    let out: Vec<Value> = std::thread::scope(|s| {
        let all: Vec<_> = chains.iter().map(|c| s.spawn(move || wallet_row(c, addrs))).collect();
        all.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
    });
    json!({"wallets": out, "offered": cp["offered"]})
}

/// Eine Kette fuer `list`. "total" ist null, solange der Stand auch nur einer Adresse unbekannt ist: 0 hiesse "kein Geld"
fn wallet_row(c: &Value, addrs: &Value) -> Option<Value> {
        let net = c["chain"].as_str().unwrap_or("").to_string();
        let (p, src) = chain_of(&net).ok()?;
        // Adressen nur aus dem Browser (aus den 12 Woertern abgeleitet, nach dem Unlock) - auch fuer ARCADE (Nutzer 2026-12-08)
        let given = addrs.get(&net).cloned().unwrap_or(Value::Null);
        let ns = named(p, &given);
        let mut row = c.clone();
        if ns.is_empty() {
            row["needs_unlock"] = json!(true);
            row["ready"] = json!(false);
            row["addresses"] = json!([]);
            return Some(row);
        }
        let mut items = Vec::new();
        match src {
            Src::Own(port) => match own_stage(&net, port) {
                Err(e) => items.extend(ns.iter().map(|(t, a, _)| json!({"type": t, "address": a, "ready": false, "error": plain(&net, &e)}))),
                // Index zieht nach (User 2026-12-02): den Kontostand bis zur indizierten Hoehe trotzdem zeigen. Fehlen ihm nur die
                // neuesten Bloecke (SEND_LAG), ist die Kette "ready" wie sonst auch, die Seite sagt mit height/tip klein, dass
                // sie gerade gelesen werden (Website-Plan 2026-12-26, I2). Sonst nicht (Senden erst danach); nennt der Knoten dann
                // keine Muenzen: nur der Fortschritt.
                Ok(stage) => {
                    let behind = stage.err();
                    let ready = behind.is_none_or(near);
                    for (t, a, _) in &ns {
                        let mut item = match own_coins(&net, port, a, p) {
                            Ok(cs) => {
                                let (confirmed, unconfirmed, young, least) = own_sums(&cs, pegout_maturity_of(p));
                                let mut item = json!({"type": t, "address": a, "ready": ready, "confirmed": confirmed, "unconfirmed": unconfirmed, "immature": unripe_sats(&cs), "coins": cs.len()});
                                maturing_fields(&mut item, young, least, pegout_maturity_of(p));
                                held_fields(&mut item, &cs, &net);
                                if unconfirmed > 0 {
                                    // davon das eigene Wechselgeld, das schon wieder ausgegeben werden darf; der Rest ist von anderen unterwegs
                                    let more: Vec<&str> = ns.iter().map(|n| n.1.as_str()).filter(|x| *x != a.as_str()).collect();
                                    item["change"] = json!(waiting_change(&net, a, &more, size_with(1, t), &mut Default::default()).map_or(0, |l| sum(&l)));
                                }
                                item
                            }
                            Err(_) if behind.is_some() => json!({"type": t, "address": a, "ready": false}),
                            Err(e) => json!({"type": t, "address": a, "ready": false, "error": plain(&net, &e)}),
                        };
                        if let Some((h, tip)) = behind {
                            (item["height"], item["tip"]) = (json!(h), json!(tip));
                        }
                        items.push(item);
                    }
                }
            },
            Src::Borrowed => {
                let list: Vec<(String, Vec<u8>)> = ns.iter().map(|(_, a, s)| (a.clone(), s.clone())).collect();
                // steht er, sagen, bis wohin der Kontostand reicht und warum (Website-Plan 2026-12-26, K4)
                if let Some((why, h)) = crate::lent::why(&net) {
                    (row["note"], row["as_of"]) = (json!(why), json!(h));
                }
                for ((t, a, _), e) in ns.iter().zip(borrowed_state(&net, &list)) {
                    items.push(json!({"type": t, "address": a, "ready": e.ok, "confirmed": if e.ok { json!(e.confirmed) } else { Value::Null },
                        "unconfirmed": if e.ok { json!(e.waiting.iter().map(|w| w.2).sum::<u64>()) } else { Value::Null }, "immature": e.immature,
                        "coins": e.coins + e.waiting.len(), "status": e.status, "announced": e.announced.iter().map(|w| w.2).sum::<u64>()}));
                }
            }
        }
        let ready = items.iter().all(|i| i["ready"] == true);
        let total = |k: &str| items.iter().map(|i| i[k].as_u64()).sum::<Option<u64>>().map_or(Value::Null, |t| json!(t));
        (row["total"], row["total_unconfirmed"]) = (total("confirmed"), total("unconfirmed"));
        row["addresses"] = json!(items);
        row["ready"] = json!(ready);
        Some(row)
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
        // Kotia: 10 sat/vByte reichen (Nutzer 2026-12-01; dasselbe sagt das Kettenmodul in chaind)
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
///   -> P2PKH 5.460, P2SH 5.400. Quantum Q (28.4.0, policy/policy.cpp): dieselbe Rechnung mit seiner groesseren Eingabe -> 114.900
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
        "kot" => 3 * (10_000 * (out + if kind_of(script) == Some("pq") { PQ_IN } else { 148 }) / 1000).max(1),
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

/// Mindestgebuehr in sat/vByte (fuer die Seite). ARCADE: ueblich ist das Doppelte (fee_policy), die Knoten nehmen aber schon
/// den einfachen Satz (arcade-arc pool.rs); wer weniger zahlen will, darf (Nutzer 2026-12-26)
pub fn min_rate(net: &str) -> f64 {
    let per_kb = if net == crate::arc::NET { arcade_arc::params::MIN_FEE_PER_KB } else { fee_policy(net).0 };
    per_kb as f64 / 1000.0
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

/// Der letzte Gebuehren-Vorschlag einer Kette, fuer alle derselbe
#[derive(Default)]
struct Hint {
    at: Option<Instant>,
    v: Value,
    asking: Option<Instant>,
    /// der letzte mit einem Wert
    good: Option<(Instant, Value)>,
}
impl Hint {
    /// Eine neue Antwort. Eine kurze Luecke (ein Reorg, eine Verbindung weniger, ein Neustart des Knotens) nimmt den Vorschlag
    /// nicht gleich weg: 2 Minuten lang gilt der letzte
    fn took(&mut self, v: Value, now: Instant) {
        let last = self.good.take().filter(|g| v["incomplete"] == true && now.duration_since(g.0).as_secs() < 120);
        self.good = last.or_else(|| (!v["suggest"].is_null()).then(|| (now, v.clone())));
        self.v = self.good.as_ref().map_or(v, |g| g.1.clone());
        (self.at, self.asking) = (Some(now), None);
    }
    /// Gilt er noch? Die Seite fragt alle 15 s (Nutzer 2026-12-26). Eigener Mempool: 10 s. Geliehene Kette: 60 s, denn dort zaehlt
    /// jede Frage an einen Teiler gegen unsere 10 Pakete je Minute (share.rs); ohne Antwort nach 15 s noch einmal.
    fn holds(&self, src: Src) -> bool {
        let keep = match src {
            Src::Own(_) => 10,
            Src::Borrowed if self.v["suggest"].is_null() => 15,
            Src::Borrowed => 60,
        };
        self.at.is_some_and(|t| t.elapsed().as_secs() < keep)
    }
}

/// Der Vorschlag und die Sekunden je Block ("next block, about 2 min")
pub fn fee_hint(net: &str) -> Value {
    let mut v = hint(net);
    v["pace"] = json!(crate::pace::of(net));
    v
}

/// Ein Vorschlag aus dem Mempool (sat/vByte), kurz gemerkt (Hint). Einen Teiler fragt immer nur einer: haengt er, warten die
/// anderen nicht mit, sie bekommen den letzten Stand.
fn hint(net: &str) -> Value {
    static H: Mutex<BTreeMap<String, Hint>> = Mutex::new(BTreeMap::new());
    let min = min_rate(net);
    let Ok((_, src)) = chain_of(net) else { return json!({"min": min}) };
    {
        let mut m = H.lock().unwrap();
        let h = m.entry(net.to_string()).or_default();
        if h.holds(src) {
            return h.v.clone();
        }
        if src == Src::Borrowed && h.asking.is_some_and(|t| t.elapsed().as_secs() < 30) {
            return if h.v.is_null() { json!({"min": min, "note": "Asking the arcades that share this chain …"}) } else { h.v.clone() };
        }
        h.asking = Some(Instant::now());
    }
    let v = hint_now(net, src, min);
    let mut m = H.lock().unwrap();
    let h = m.entry(net.to_string()).or_default();
    h.took(v, Instant::now());
    h.v.clone()
}

/// Der Vorschlag einer anderen Arcade ist nur ihr Wort: ab dem 50fachen der Mindestgebuehr gilt er als Irrtum (B-08). Er steht
/// im Feld nur vor, der Nutzer kann ihn immer aendern
const SHARER_MOST: f64 = 50.0;
fn lent_hint(s: f64, min: f64) -> Value {
    if s > SHARER_MOST * min {
        return json!({"min": min, "suggest": min, "note": format!("The arcade sharing this chain names {s:.0} sat/vByte, which looks wrong – the minimum fee is preset.")});
    }
    json!({"min": min, "suggest": ((s.max(min)) * 10.0).ceil() / 10.0, "note": format!("The sharer's estimate for the next 2 blocks: {s:.1} sat/vByte.")})
}

/// Warum unser Mempool gerade nichts darueber sagt, was der naechste Block nimmt; None: er hoert mit. Es fehlen nur die neuesten
/// Bloecke: er sagt noch dasselbe wie eben (I2). Nach einem Neustart kommt erst zurueck, was vorher wartete (I5).
fn deaf(info: Option<&Value>, stage: Option<Result<(), (u64, u64)>>) -> Option<&'static str> {
    let (Some(info), Some(stage)) = (info, stage) else { return Some("the node does not answer right now") };
    if stage.is_err_and(|at| !near(at)) {
        Some("the node's index is still building")
    } else if info["relay_peers"].as_u64().unwrap_or(0) == 0 {
        Some("it has no relay connection right now")
    } else if info["loaded"] == false {
        Some("it fills up again after a restart")
    } else {
        None
    }
}

/// Eigener Knoten - der naechste Block nachgebaut (Platz: Mindest); geliehen - estimatesmartfee des Teilers fuer 2 Bloecke
/// (sein Wort). Nie unter der Mindestgebuehr.
fn hint_now(net: &str, src: Src, min: f64) -> Value {
    let round = |x: f64| (x * 10.0).ceil() / 10.0;
    match src {
        // ARCADE: feste Saetze der Kette (arcnode estimatesmartfee), der Mempool sagt nichts dazu
        Src::Own(port) if net == crate::arc::NET => match share_rpc(port, "estimatesmartfee", json!([2])) {
            Ok(r) => json!({"min": min, "suggest": round((r["feerate"].as_f64().unwrap_or(0.0) * 1e8 / 1000.0).max(min)), "note": "ARCADE's usual fee (this arcade)."}),
            Err(e) => json!({"min": min, "note": plain(net, &e)}),
        },
        Src::Own(port) => {
            // nur ein Mempool, der mithoert, sagt etwas. Sonst kein Wert, sondern der Hinweis (User 2026-12-01).
            let info = share_rpc(port, "getmempoolinfo", json!([]));
            if let Some(why) = deaf(info.as_ref().ok(), own_stage(net, port).ok()) {
                return json!({"min": min, "incomplete": true, "note": format!("Our mempool is incomplete ({why}) – no reliable suggestion.")});
            }
            own_hint(port, min, round)
        }
        Src::Borrowed => match crate::borrow::call(net, &[("estimatesmartfee".into(), json!([2]))]) {
            Ok((_, a)) => match a.first().map(answer) {
                Some(Ok(r)) if r["feerate"].as_f64().is_some_and(|f| f > 0.0) => lent_hint(r["feerate"].as_f64().unwrap() * 1e8 / 1000.0, min),
                _ => json!({"min": min, "suggest": min, "note": "The sharer has no estimate – the minimum fee is preset."}),
            },
            Err(e) => json!({"min": min, "note": e}),
        },
    }
}

/// Der Typ einer Adresse an ihrem Skript
pub(crate) fn kind_of(s: &[u8]) -> Option<&'static str> {
    if s.len() == 25 && s[0] == 0x76 {
        Some("legacy")
    } else if s.len() == 23 && s[0] == 0xa9 {
        Some("nested")
    } else if s.len() == 22 && s[0] == 0 && s[1] == 20 {
        Some("native")
    } else if s.len() == 22 && s[0] == 20 && s[21] == 0xb3 {
        Some("pq")
    } else {
        None
    }
}

fn lent_coins(e: &Entry) -> Vec<Value> {
    e.waiting.iter().map(|c| json!({"txid": c.0, "vout": c.1, "sats": c.2, "height": Value::Null, "confirmations": 0, "coinbase": false}))
        .chain(e.list.iter().map(|c| json!({"txid": c.0, "vout": c.1, "sats": c.2, "height": c.3, "confirmations": Value::Null, "coinbase": false}))).collect()
}

/// Die unverbrauchten Coins EINER Adresse auf einer Kette
/// mit "held" an denen, auf denen etwas liegt (ordguard.rs, nur aus eigenem Index; geliehene Ketten: keine Sperre)
pub fn coins_on(_app: &App, net: &str, address: &str) -> Result<Vec<Value>, String> {
    let (p, src) = chain_of(net)?;
    let script = hex::decode(script_to(p, address)?).unwrap_or_default();
    kind_of(&script).ok_or("This address type is not kept here.")?;
    match src {
        Src::Own(port) => match own_stage(net, port).map_err(|e| plain(net, &e))? {
            Ok(()) => own_coins(net, port, address, p),
            Err(at) if near(at) => own_coins(net, port, address, p),
            Err(_) => Err("The index of this chain is still building.".into()),
        }
        .map_err(|e| plain(net, &e)),
        Src::Borrowed => {
            let e = borrowed_state(net, &[(address.to_string(), script)]).pop().unwrap_or_default();
            if !e.ok {
                return Err(e.status);
            }
            Ok(lent_coins(&e))
        }
    }
}

/// Dieselben Coins nur zum Ansehen (Nutzer 2026-12-26: "Coins bleiben sichtbar, waehrend der Index nachzieht"): liegt unser
/// Index zurueck, der Stand bis Block `height` von `tip`, egal wie weit. Ausgegeben wird damit nichts: jeder Sender fragt
/// weiter coins_on, und das gibt nach mehr als SEND_LAG Bloecken Rueckstand keine her.
pub fn coins_shown(app: &App, net: &str, address: &str) -> Result<Value, String> {
    let (p, src) = chain_of(net)?;
    let script = hex::decode(script_to(p, address)?).unwrap_or_default();
    kind_of(&script).ok_or("This address type is not kept here.")?;
    let Src::Own(port) = src else {
        let e = borrowed_state(net, &[(address.to_string(), script)]).pop().filter(|e| e.ok);
        let Some(e) = e else { return coins_on(app, net, address).map(|c| json!({"coins": c})) };
        // unterwegs hierher, erst gemeldet: nur in dieser Ansicht
        let mut list: Vec<Value> = e.announced.iter().map(|c| json!({"txid": c.0, "vout": c.1, "sats": c.2, "height": Value::Null, "confirmations": 0, "coinbase": false, "announced": true})).collect();
        list.extend(lent_coins(&e));
        return Ok(json!({"coins": list}));
    };
    let say = |e: String| plain(net, &e);
    let behind = own_stage(net, port).map_err(say)?.err();
    let mut v = json!({"coins": own_coins(net, port, address, p).map_err(say)?});
    if let Some((h, tip)) = behind {
        v["height"] = json!(h);
        v["tip"] = json!(tip);
    }
    Ok(v)
}

/// Die Coins mehrerer Adressen in einer Frage, je mit "address" (alte Arcade-Adressen, oldaddr.rs; auch Taproot, das hier
/// sonst nicht gefuehrt wird). "held" wie coins_on; "immature": noch nicht ausgebbar (gemint)
pub(crate) fn coins_at(net: &str, addresses: &[String]) -> Result<Vec<Value>, String> {
    let (p, src) = chain_of(net)?;
    match src {
        Src::Own(_) if net == crate::arc::NET => Err("not kept for this chain".into()),
        Src::Own(port) => {
            match own_stage(net, port)? {
                Err(at) if !near(at) => return Err("The index of this chain is still building.".into()),
                _ => {}
            }
            let r = share_rpc(port, "getaddresscoins", json!([addresses]))?;
            let mut list = r["coins"].as_array().cloned().ok_or("the index did not answer")?;
            for c in &mut list {
                with_maturity(c, p);
                if unripe(c) {
                    c["immature"] = json!(true);
                }
                if c["pegout"] == true {
                    c["pegout_maturity"] = json!(pegout_maturity_of(p));
                }
            }
            crate::ordguard::mark(net, &mut list, &|calls| share_batch(port, calls));
            Ok(list)
        }
        Src::Borrowed => {
            let per = crate::lent::coins(net, addresses).ok_or_else(|| reading(net))?;
            Ok(addresses.iter().zip(per).flat_map(|(a, cs)| cs.into_iter().map(move |c| (a, c)))
                .filter(|(_, c)| !crate::lent::leaving(net, &c.txid, c.vout))
                .map(|(a, c)| json!({"address": a, "txid": c.txid, "vout": c.vout, "sats": c.sats, "height": c.height, "confirmations": c.confirmations,
                    "coinbase": c.coinbase, "immature": c.coinbase && c.confirmations < u64::from(p.coinbase_maturity)}))
                .collect())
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
    let owner = v["owner"].as_str().ok_or_else(|| format!("Nobody has the name {t} on Kotia."))?.to_string();
    if net == crate::mbx::NET {
        return Ok(owner);
    }
    let (p, _) = chain_of(net)?;
    let w = crate::mbx::call("mb_wallets", json!([owner]))?;
    w["proofs"].as_array().into_iter().flatten().find(|x| x[0] == net).and_then(|x| x[1].as_str().map(String::from))
        .ok_or_else(|| format!("{t} has not linked a {} address yet.", p.name))
}

/// `name.tld` (auch `1.2.3.4.tld`): (Name oder IP, TLD); eine Adresse hat keinen Punkt
pub fn name_parts(t: &str) -> Option<(String, String)> {
    let (ip, tld) = t.rsplit_once('.')?;
    (!ip.is_empty() && !tld.is_empty()).then(|| (ip.to_lowercase(), tld.to_lowercase()))
}

/// So viele Angebote liegen hoechstens bereit, und so viele davon fuer ein Konto
const OFFERS: usize = 200;
const OFFERS_EACH: usize = 60;

/// Ein Angebot merken: gesendet wird dann nur genau diese Transaktion. Ist kein Platz mehr, geht das aelteste, zuerst eins
/// desselben Kontos - nie alle auf einmal (Website-Plan 2026-12-26, B25). Die Kennung beginnt mit der Zeit: die kleinste ist
/// die aelteste
pub(crate) fn keep_offer(app: &App, label: &str, tx: &Value, account: &str) -> String {
    let mut r = [0u8; 8];
    getrandom::getrandom(&mut r).ok();
    let at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0);
    let id = format!("{at:014x}{}", hex::encode(r));
    let mut offers = app.offers.lock().unwrap();
    make_room(&mut offers, account);
    offers.insert(id.clone(), (label.to_string(), tx.clone(), account.to_string()));
    id
}

fn make_room(offers: &mut HashMap<String, (String, Value, String)>, account: &str) {
    for (most, only_mine) in [(OFFERS_EACH, true), (OFFERS, false)] {
        loop {
            let there: Vec<&String> = offers.iter().filter(|(_, o)| !only_mine || o.2 == account).map(|(k, _)| k).collect();
            if there.len() < most {
                break;
            }
            let Some(old) = there.into_iter().min().cloned() else { break };
            offers.remove(&old);
        }
    }
}

/// Ein Angebot auf einer Kette merken (omni.rs, ord.rs, mbx.rs): /api/chainsend nimmt dann nur genau diese Transaktion
pub(crate) fn store_offer(app: &App, net: &str, tx: &Value, account: &str) -> String {
    keep_offer(app, &format!("#{net}"), tx, account)
}

/// Liegt dieses Angebot auf einer geliehenen Kette? Das Senden dort wartet auf fremde Arcades (public.rs: haelt keinen auf)
pub(crate) fn offer_is_lent(app: &App, id: &str) -> bool {
    let net = app.offers.lock().unwrap().get(id).and_then(|o| o.1["chain"].as_str().map(String::from));
    net.is_some_and(|n| own_port(&n).is_none())
}

/// Angebot: `amount` (kleinste Einheit) von der Adresse `from` an `to` auf `net`, nur mit den Coins von `from`, mit genau
/// `fee` als Gebuehr (sat). Geschaetzt wird hier nichts (User 2026-12-01): der Browser baut zuerst mit fee 0, signiert,
/// liest die Groesse in vByte ab und fragt dann mit (vByte + 1) x Satz noch einmal - erst das sieht der Nutzer.
/// `all`: alles senden - alle Coins der Adresse, die Gebuehr geht ab, kein Wechselgeld (die Adresse ist danach leer).
/// `pegin` (MWEB, Nutzer 2026-12-21): an eine MWEB-Adresse der Kette (tmweb1 / ltcmweb1) - der Browser hat den MWEB-Teil schon gebaut und gibt dessen
/// Kernel-ID; der Ausgang ist dann OP_9 <Kernel-ID> ueber `amount` (der Peg-in), der MWEB-Teil kommt beim Senden dazu.
/// `also` (Website-Plan 2026-12-26, B5; OK 2026-12-28): weitere Adressen desselben Accounts. Reicht `from` nicht, kommt der Rest
/// der Reihe nach von ihnen, das Wechselgeld geht an `from`. "used" sagt, was von wo kommt: die Karte nennt es vorher. Quantum Q hilft
/// anderen Adressen nie aus (`may_help`).
#[allow(clippy::too_many_arguments)]
pub fn pay_offer(app: &App, account: &str, net: &str, from: &str, also: &[&str], to: &str, amount: u64, all: bool, fee: u64, pegin: Option<&str>) -> Result<Value, String> {
    let (p, src) = chain_of(net)?;
    let to_tag = name_parts(to.trim()).map(|_| to.trim().to_lowercase());
    let mweb_to = crate::mweb::is_address(net, to);
    if mweb_to && (pegin.is_none() || all) {
        return Err("To an MWEB address: the peg-in is built in the page (kernel id missing).".into());
    }
    let to = &if mweb_to { to.trim().to_string() } else { pay_to(app, net, to)? };
    let mine_s = hex::decode(script_to(p, from)?).unwrap_or_default();
    let kind = kind_of(&mine_s).ok_or("Sending from this address type is not possible here.")?;
    let also = &may_help(p, kind, also)[..];
    let mine = hex::encode(&mine_s);
    let to_script = match (mweb_to, pegin) {
        (true, Some(k)) => crate::mweb::pegin_script(k)?,
        _ => script_to(p, to)?,
    };
    // Staub je Ausgang (dust_of): die Zahlung an `to`, das Wechselgeld an `from`
    let to_dust = dust_hex(net, &to_script);
    let dust = dust_of(net, &mine_s);
    if !all && amount < to_dust {
        return Err(format!("Too little: at least {} {} (dust limit for this address).", nice(to_dust), unit(net)));
    }
    let mut coins = coins_on(app, net, from)?;
    let all_there = coins.clone();
    coins.retain(|c| c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0) && !unripe(c) && !pegout_maturing(c));
    // nie ausgegeben: Muenzen mit Inscription oder Runes (Nutzer 2026-12-22), auch nicht bei "All" oder einem Peg-in
    let held_note = crate::ordguard::note(&coins, net, unit(net));
    let ((held_n, held_sats), (unchecked_n, _)) = crate::ordguard::sums(&coins);
    coins.retain(|c| !blocked(c));
    coins.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    // mehr Eingaenge passen nicht in eine Transaktion (Standardgroesse): die groessten zuerst
    let most = merge_most(kind, src);
    let left = coins.len().saturating_sub(most);
    coins.truncate(most);
    let pile = std::cell::RefCell::new(crate::waiting::Pile::new());
    if !all {
        let n = coins.len();
        add_change(&mut coins, amount + fee, || waiting_change(net, from, also, size_with(n, kind), &mut pile.borrow_mut()))?;
        if kind == "pq" {
            coins.truncate(most);
        }
    }
    let waits = || crate::waiting::note(&all_there, &coins, unit(net));
    let owned = |c: &Value| json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"], "address": from, "kind": kind});
    let (mut more, mut back) = (Vec::new(), Vec::new());
    let tokens = |a: &str| crate::omni::holds_tokens(net, a);
    let own: Vec<&str> = std::iter::once(from).chain(also.iter().copied()).collect();
    if !all && !also.is_empty() && sum(&coins) < amount + fee {
        // liegen auf `from` Token, soll auch dort genug Wechselgeld fuer ihre Gebuehr ankommen
        let rest = if kind != "native" && tokens(from) { TOKEN_KEEP.max(dust) } else { dust };
        let space = if kind == "pq" { beside_pq(coins.len()) } else { most.saturating_sub(coins.len()) };
        let others = |change: bool| from_others(p, from, also, (amount + fee + rest).saturating_sub(sum(&coins)), space, &|a| {
            let mut l = coins_on(app, net, a)?;
            l.retain(|c| mined(c) && !blocked(c));
            if change {
                l.extend(waiting_change(net, a, &own, size_with(coins.len(), kind) + crate::waiting::IN_SIZE * l.len() as u64, &mut pile.borrow_mut())?);
            }
            Ok(l)
        }, &tokens);
        (more, back) = others(false)?;
        // reicht ihr bestaetigtes Geld nicht, zaehlt wie bei `from` auch ihr eigenes Wechselgeld, das noch auf seinen Block wartet (D4)
        if sum(&coins) + net_of(&more, &back) < amount + fee {
            (more, back) = others(true)?;
        }
    }
    let (mut inputs, mut total) = (Vec::new(), 0u64);
    let amount = if all {
        for c in &coins {
            inputs.push(owned(c));
            total += c["sats"].as_u64().unwrap_or(0);
        }
        if inputs.is_empty() || total < fee + to_dust {
            return Err(format!("{from} holds too little to send anything after the fee ({} {}).{held_note}{}", nice(fee), unit(net), waits()));
        }
        total - fee
    } else {
        for c in &coins {
            inputs.push(owned(c));
            total += c["sats"].as_u64().unwrap_or(0);
            if total >= amount + fee + dust || total == amount + fee {
                break;
            }
        }
        // nur wenn `from` allein nicht reicht: dann sind seine Coins hier schon alle dabei
        total += net_of(&more, &back);
        inputs.append(&mut more);
        if inputs.is_empty() || total < amount + fee {
            // die Gebuehr kennt erst die zweite Runde: davor steht sie nicht da
            let with = if fee > 0 { format!(" (with fee {})", nice(fee)) } else { " and the fee".into() };
            let (at, here) = if also.is_empty() { (from.to_string(), "") } else { ("your addresses on this chain".into(), " on the address you chose") };
            let rest = if kind == "pq" && left > 0 {
                format!(" Only {most} coins of Quantum Q fit into one transaction, and {left} more lie there: merge them first, or send less.")
            } else if coins.is_empty() { String::new() } else { format!(" \"All\" sends everything that is left{here}.") };
            let mut there = Vec::new();
            for a in also.iter().filter(|a| **a != from) {
                let kind = kind_of(&hex::decode(script_to(p, a)?).unwrap_or_default()).unwrap_or("");
                let (l, change) = (coins_on(app, net, a)?, sum(&waiting_change(net, a, &own, size_with(1, kind), &mut Default::default())?));
                let free = l.iter().filter(|c| mined(c) && !blocked(c)).map(|c| c["sats"].as_u64().unwrap_or(0)).sum::<u64>() + change;
                let waiting = l.iter().filter(|c| !mined(c)).map(|c| c["sats"].as_u64().unwrap_or(0)).sum::<u64>();
                there.push((kind, if kind != "native" && free > 0 && tokens(a) { free.min(TOKEN_KEEP) } else { 0 }, waiting.saturating_sub(change)));
            }
            return Err(format!("Not enough {} on {at}: {} needed{with}.{rest}{held_note}{}{}", unit(net), nice(amount + fee), waits(), others_note(net, &there)));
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
    outputs.extend(back.iter().map(|(_, s, sats)| json!({"value": sats, "script": s})));
    let mut tx = json!({"version": tx_version(kind), "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": net, "kind": kind});
    if mweb_to {
        tx["pegin"] = json!(to_script[4..]);
    }
    if p.format.tx_time {
        tx["time"] = json!(now());
    }
    let id = store_offer(app, net, &tx, account);
    Ok(json!({"offer": id, "tx": tx, "used": used(&tx["inputs"]), "keeps": back.iter().map(|b| json!({"address": b.0, "sats": b.2})).collect::<Vec<_>>(), "from": from, "to": to, "to_tag": to_tag, "kind": kind, "unit": unit(net), "testnet": is_testnet(net), "all": all, "left": left, "min_rate": min_rate(net),
        "held": held_sats, "held_coins": held_n, "held_what": crate::ordguard::what(net), "held_unchecked": unchecked_n}))
}

/// Legacy und Quantum Q wie immer schon mit 1, SegWit mit 2
fn tx_version(kind: &str) -> u32 {
    if matches!(kind, "legacy" | "pq") { 1 } else { 2 }
}

/// Welche der anderen eigenen Adressen aushelfen duerfen, wenn von einer Adresse dieser Art bezahlt wird: Quantum Q zahlt nie fuer eine andere,
/// sein Geld bleibt auf Q (Nutzer 2026-12-29); Classic hilft Q
fn may_help<'a>(p: &ChainParams, kind: &str, also: &[&'a str]) -> Vec<&'a str> {
    let is_pq = |a: &str| script_to(p, a).is_ok_and(|s| hex::decode(s).is_ok_and(|s| kind_of(&s) == Some("pq")));
    also.iter().copied().filter(|a| kind == "pq" || !is_pq(a)).collect()
}

/// So viele Coins anderer Adressen (Classic, je 148 Bytes) passen neben `n` von Quantum Q noch in eine Transaktion
fn beside_pq(n: usize) -> usize {
    (99_500usize.saturating_sub(n * PQ_IN as usize)) / 148
}

fn sum(coins: &[Value]) -> u64 {
    coins.iter().map(|c| c["sats"].as_u64().unwrap_or(0)).sum()
}

/// Steht der Coin schon in einem Block?
fn mined(c: &Value) -> bool {
    c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0)
}

/// Was die Eingaenge der anderen Adressen bringen, ohne das, was dorthin zurueckgeht
fn net_of(more: &[Value], back: &[(String, String, u64)]) -> u64 {
    more.iter().map(|i| i["amount"].as_u64().unwrap_or(0)).sum::<u64>() - back.iter().map(|b| b.2).sum::<u64>()
}

/// Was auf den anderen eigenen Adressen liegt und trotzdem nicht mitkommt, fuer eine Absage aus Geldmangel: (Art, das Geld fuer
/// die Gebuehren ihrer Token, was noch auf seinen Block wartet und kein eigenes Wechselgeld ist)
fn others_note(net: &str, there: &[(&str, u64, u64)]) -> String {
    let (mut s, unit) = (String::new(), unit(net));
    for (kind, kept, waiting) in there {
        let at = match *kind {
            "legacy" if net == "kot" => "Classic",
            "legacy" => "Legacy",
            "nested" => "Nested SegWit",
            "pq" => "Quantum Q",
            _ => "Native SegWit",
        };
        if *kept > 0 {
            s += &format!(" {} {unit} stay on your {at} address for the fees of its tokens; choose that address to use them.", nice(*kept));
        }
        if *waiting > 0 {
            s += &format!(" {} {unit} on your {at} address wait for the next block; you can use them after it.", nice(*waiting));
        }
    }
    s
}

/// So viel bleibt auf einer Adresse mit Omnilayer-Token liegen, wenn sie nur aushilft: ihre Token brauchen Geld fuer die Gebuehr
/// (0,001 LTC, tLTC oder tBTC)
const TOKEN_KEEP: u64 = 100_000;

/// Eingaenge fuer mindestens `need` sat von den Adressen `also`, eine nach der anderen, die groessten Coins zuerst; so viele, wie
/// da sind, hoechstens `most`. Dazu, was auf eine Adresse mit Token zurueckgeht, wenn dort sonst weniger als TOKEN_KEEP laege:
/// (Adresse, Skript, sat). `coins`: was dort frei ist; `tokens`: ob dort Token liegen
type Others = (Vec<Value>, Vec<(String, String, u64)>);
fn from_others(p: &ChainParams, from: &str, also: &[&str], need: u64, most: usize, coins: &dyn Fn(&str) -> Result<Vec<Value>, String>, tokens: &dyn Fn(&str) -> bool) -> Result<Others, String> {
    let (mut out, mut back, mut got) = (Vec::new(), Vec::new(), 0u64);
    for a in also.iter().filter(|a| **a != from) {
        if got >= need || out.len() >= most {
            break;
        }
        let s = hex::decode(script_to(p, a)?).unwrap_or_default();
        let kind = kind_of(&s).ok_or("Sending from this address type is not possible here.")?;
        let script = hex::encode(&s);
        let mut list = coins(a)?;
        // wartendes Wechselgeld zuletzt
        list.sort_by_key(|c| (!mined(c), std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0))));
        // Token gibt es nur auf Legacy und Nested
        let keep = if kind != "native" && !list.is_empty() && tokens(a) { TOKEN_KEEP } else { 0 };
        let there = sum(&list);
        if there <= keep {
            continue;
        }
        let (mut taken, mut returns) = (0u64, 0u64);
        for c in list {
            if got + taken - returns >= need || out.len() >= most {
                break;
            }
            let sats = c["sats"].as_u64().unwrap_or(0);
            // der letzte Coin, der den Rest dort unter TOKEN_KEEP bringt, muss mehr wert sein als das, was zurueckgeht
            let after = if there - taken - sats < keep { keep } else { 0 };
            if taken + sats <= after {
                break;
            }
            taken += sats;
            returns = after;
            out.push(json!({"txid": c["txid"], "vout": c["vout"], "script": script, "amount": sats, "address": a, "kind": kind}));
        }
        if returns > 0 {
            back.push((a.to_string(), script, returns));
        }
        got += taken - returns;
    }
    Ok((out, back))
}

/// Von welcher Adresse wie viel kommt: [{address, kind, sats, coins}], in der Reihenfolge der Eingaenge
fn used(inputs: &Value) -> Value {
    let mut out: Vec<Value> = Vec::new();
    for i in inputs.as_array().into_iter().flatten() {
        let sats = i["amount"].as_u64().unwrap_or(0);
        match out.iter_mut().find(|o| o["address"] == i["address"]) {
            Some(o) => (o["sats"], o["coins"]) = (json!(o["sats"].as_u64().unwrap_or(0) + sats), json!(o["coins"].as_u64().unwrap_or(0) + 1)),
            None => out.push(json!({"address": i["address"], "kind": i["kind"], "sats": sats, "coins": 1})),
        }
    }
    json!(out)
}

/// Die Coins, die eine Bitte einer App ausgeben darf: bestaetigt, reif, ohne Inscription oder Runes; groesste zuerst
pub fn spendable(app: &App, net: &str, from: &str) -> Result<Vec<Value>, String> {
    let mut coins = coins_on(app, net, from)?;
    coins.retain(|c| c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0) && !blocked(c));
    coins.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    Ok(coins)
}

// ------------------------------------------------------------------ Coins zusammenlegen (Nutzer 2026-12-26)

/// So viele Coins kommen hoechstens in eine Transaktion: die Knoten nehmen 100 kvB, ein Eingang hat 148 (Legacy), 91 (Nested)
/// oder 68 vByte (Native), einer von Quantum Q 3.799; geliehene Ketten wie beim Senden
fn merge_most(kind: &str, src: Src) -> usize {
    match kind {
        "pq" => PQ_MOST,
        _ if src == Src::Borrowed => MAX_INPUTS,
        "legacy" => 600,
        _ => 1000,
    }
}

/// So viele Transaktionen auf einmal (bei noch mehr Coins danach noch einmal)
const MERGE_TXS: usize = 20;

/// Die Coins in Pakete teilen, je Paket eine Transaktion; ein einzelner Rest bleibt liegen
fn merge_packs(mut coins: Vec<Value>, most: usize) -> Vec<Vec<Value>> {
    coins.sort_by(|a, b| b["sats"].as_u64().cmp(&a["sats"].as_u64()).then_with(|| a["txid"].as_str().cmp(&b["txid"].as_str())).then(a["vout"].as_u64().cmp(&b["vout"].as_u64())));
    coins.chunks(most).filter(|c| c.len() > 1).map(<[Value]>::to_vec).collect()
}

/// Ein Paket mit genau `fee` Gebuehr: alle seine Coins auf EINEN Ausgang an dieselbe Adresse
fn merge_tx(net: &str, p: &ChainParams, pack: &[Value], mine: &str, kind: &str, fee: u64) -> Result<Value, String> {
    let total: u64 = pack.iter().map(|c| c["sats"].as_u64().unwrap_or(0)).sum();
    if total < fee + dust_hex(net, mine) {
        return Err(format!("These coins are worth less than the fee for merging them ({} {}).", nice(fee), unit(net)));
    }
    let inputs: Vec<Value> = pack.iter().map(|c| json!({"txid": c["txid"], "vout": c["vout"], "script": mine, "amount": c["sats"]})).collect();
    let mut tx = json!({"version": tx_version(kind), "locktime": 0, "inputs": inputs, "outputs": [{"value": total - fee, "script": mine}], "fee": fee, "chain": net, "kind": kind});
    if p.format.tx_time {
        tx["time"] = json!(now());
    }
    Ok(tx)
}

/// Angebote, die alle freien Coins von `from` zusammenlegen (dieselben, die ein Senden ausgibt), je Paket eines. Wie bei
/// pay_offer schaetzt die Box nichts: die Seite signiert, misst und nennt dann `fees`, eine je Paket; passt ihre Zahl nicht
/// (es kamen Coins dazu), kommt alles mit Gebuehr 0 zurueck und die Seite misst neu.
pub fn merge_offers(app: &App, account: &str, net: &str, from: &str, fees: &[u64]) -> Result<Value, String> {
    let (p, src) = chain_of(net)?;
    let mine_s = hex::decode(script_to(p, from)?).unwrap_or_default();
    let kind = kind_of(&mine_s).ok_or("Sending from this address type is not possible here.")?;
    let mine = hex::encode(&mine_s);
    let all = coins_on(app, net, from)?;
    let ((held_n, _), (unchecked_n, _)) = crate::ordguard::sums(&all);
    let young = all.iter().filter(|c| unripe(c) || pegout_maturing(c)).count();
    let coins: Vec<Value> = all.into_iter().filter(|c| c["confirmations"].as_u64().map_or(c["height"].is_u64(), |n| n > 0) && !blocked(c)).collect();
    let mut packs = merge_packs(coins, merge_most(kind, src));
    let left: usize = packs.iter().skip(MERGE_TXS).map(Vec::len).sum();
    packs.truncate(MERGE_TXS);
    if packs.is_empty() {
        return Err("There is nothing to merge: fewer than two free coins on this address.".into());
    }
    let fits = fees.len() == packs.len();
    let mut out = Vec::new();
    for (i, pack) in packs.iter().enumerate() {
        let tx = merge_tx(net, p, pack, &mine, kind, if fits { fees[i] } else { 0 })?;
        // ein Angebot erst mit der Gebuehr, die erste Runde ist nur zum Messen
        out.push(json!({"offer": fits.then(|| store_offer(app, net, &tx, account)), "tx": tx}));
    }
    Ok(json!({"left": left, "packs": out, "from": from, "kind": kind, "unit": unit(net), "testnet": is_testnet(net), "min_rate": min_rate(net), "young": young,
        "held_coins": held_n, "held_what": crate::ordguard::what(net), "held_unchecked": unchecked_n,
        // ohne eigenen Ord-Index sagt niemand, ob auf einem Coin eine Inscription liegt (geliehene Ketten, Bitcoin)
        "blind": src == Src::Borrowed || net == "btc"}))
}

/// Eine fertige Transaktion beim eigenen Knoten dieser Kette einreichen (nur eigene Knoten: tPEP, Kotia)
pub fn broadcast_own(net: &str, hexs: &str) -> Result<(), String> {
    let (p, src) = chain_of(net)?;
    let Src::Own(port) = src else { return Err(format!("{} does not run here", p.name)) };
    send_own(port, hexs)
}

/// Eine unsignierte Transaktion auf `net` mit diesen Ausgaben (in dieser Reihenfolge), Coins nur von der P2PKH-Adresse
/// `from` (die auch der Eigentuemer des Angebots ist), genau `fee` Gebuehr, Wechselgeld zuletzt zurueck. Fuer Bitten der
/// Apps auf tPEP (sendreq.rs); dieselben Coins wie pay_offer: bestaetigt, reif, ohne Inscription oder Runes, danach das
/// eigene Wechselgeld
pub fn fund_on(app: &App, from: &str, net: &str, mut outputs: Vec<Value>, fee: u64) -> Result<Value, String> {
    let (p, _) = chain_of(net)?;
    let mine = script_to(p, from)?;
    let dust = dust_hex(net, &mine);
    let need = outputs.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>() + fee;
    let mut coins = spendable(app, net, from)?;
    let size = size_with(coins.len(), "legacy") + outputs.iter().map(|o| 9 + o["script"].as_str().map_or(0, str::len) as u64 / 2).sum::<u64>();
    add_change(&mut coins, need, || waiting_change(net, from, &[], size, &mut Default::default()))?;
    let waits = || crate::waiting::note(&coins_on(app, net, from).unwrap_or_default(), &coins, unit(net));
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
        return Err(format!("There are no {} to spend on {from} yet: even the fee needs some.{}", unit(net), waits()));
    }
    if total < need {
        return Err(format!("Not enough {} on {from}: {} needed (with fee).{}", unit(net), nice(need), waits()));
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

/// Ist `t` genau das Angebot `tx` (Eingaenge und Ausgaenge, in dieser Reihenfolge)?
pub(crate) fn is_offered(tx: &Value, t: &arcade_chain::Tx) -> bool {
    let want_in = tx["inputs"].as_array().cloned().unwrap_or_default();
    let want_out = tx["outputs"].as_array().cloned().unwrap_or_default();
    let same_in = t.inputs.len() == want_in.len() && t.inputs.iter().zip(&want_in).all(|(i, w)| {
        Some(i.prevout.txid.to_hex()) == w["txid"].as_str().map(|s| s.to_ascii_lowercase()) && w["vout"].as_u64() == Some(i.prevout.vout as u64)
    });
    let same_out = t.outputs.len() == want_out.len() && t.outputs.iter().zip(&want_out).all(|(o, w)| {
        w["value"].as_u64() == Some(o.value) && w["script"].as_str() == Some(hex::encode(&o.script_pubkey).as_str())
    });
    same_in && same_out
}

/// Die signierte Transaktion zum Angebot: pruefen (dieselben Eingaenge und Ausgaenge) und weitergeben
pub fn pay_send(app: &App, account: &str, b: &Value) -> Result<Value, String> {
    let (Some(id), Some(hexs)) = (b["offer"].as_str(), b["hex"].as_str()) else { return Err("offer and hex missing".into()) };
    let (label, tx, owner) = app.offers.lock().unwrap().get(id).cloned().ok_or("offer unknown (build it again)")?;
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
    if !is_offered(&tx, &t) {
        return Err("That is not the offered transaction – nothing sent.".into());
    }
    // erst herausnehmen, dann senden: ein zweiter Klick findet nichts mehr, auch wenn beide zugleich ankommen
    app.offers.lock().unwrap().remove(id).ok_or("offer unknown (build it again)")?;
    let done = match src {
        Src::Own(port) => send_own(port, hexs),
        // an alle Teiler zugleich, fertig mit der ersten Zusage (Website-Plan 2026-12-26, G4)
        Src::Borrowed => crate::borrow::send_all(&net, hexs).map(|_| ()),
    };
    if let Err(e) = done {
        // klar abgelehnt: das Angebot gilt weiter. Ohne Antwort ist offen, ob die Transaktion hinausging: dann nicht
        if !unsure(&e) {
            app.offers.lock().unwrap().insert(id.to_string(), (label, tx, owner));
        }
        return Err(e);
    }
    // die txid kommt immer aus den signierten Bytes, nie aus einer Antwort (Sicherheits-Review B-05)
    let txid = t.txid.to_hex();
    crate::log(&format!("{} gesendet: {txid}", p.name));
    Ok(json!({"txid": txid, "chain": net}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quantum Q auf Kotia (Nutzer 2026-12-29): Adresse, Skript und Art; dieselbe Adresse meint auf Litecoin testnet etwas anderes, und sonst gibt es sie nicht
    #[test]
    fn quantum_q_is_an_address_of_kotia() {
        let (kot, a) = (params("kot").unwrap(), "QRJVdHw5wrm4u4c3Ydo9pNVs7TKjhaNcCT");   // qKotia doc/mnemonic.md, m/204'/10'/0'/0'/0' der zwoelf Woerter "abandon ... about"
        let s = script_to(kot, a).unwrap();
        assert!(s.len() == 44 && s.starts_with("14") && s.ends_with("b3"), "{s}");
        let raw = hex::decode(&s).unwrap();
        assert_eq!((kind_of(&raw), crate::explorer::address_of(kot, &raw).as_deref()), (Some("pq"), Some(a)));
        assert_eq!(own_script(kot, "pq", a), Some(raw.clone()));
        assert!(own_script(kot, "legacy", a).is_none() && own_script(kot, "nested", a).is_none());
        let k = "KfL5ovW2RTWdrEbquFdzVPCEDyrHgZ8ivB";
        assert!(own_script(kot, "pq", k).is_none() && own_script(kot, "legacy", k).is_some());
        assert_eq!(named(kot, &json!({"legacy": k, "pq": a, "native": a})).iter().map(|n| n.0.as_str()).collect::<Vec<_>>(), ["legacy", "pq"]);
        assert_eq!(script_to(params("ltctest").unwrap(), a).unwrap(), format!("a914{}87", &s[2..42]));
        for (net, _) in UNITS.iter().filter(|u| !["kot", "ltctest"].contains(&u.0)) {
            let Some(p) = params(net) else { continue };
            assert!(pq_version(p).is_none() && script_to(p, a).is_err(), "{net}");
        }
        assert!(script_to(kot, "QRJVdHw5wrm4u4c3Ydo9pNVs7TKjhaNcCU").is_err(), "checksum");
        // 3 x (10 sat x (31 + 3.799)) und wie bisher 3 x (10 sat x (34 + 148))
        assert_eq!((dust_for_script("kot", &raw), dust_of("kot", &hex::decode(script_to(kot, k).unwrap()).unwrap())), (114_900, 5_460));
    }

    fn dust_for_script(net: &str, s: &[u8]) -> u64 {
        dust_hex(net, &hex::encode(s))
    }

    /// Q zahlt nie fuer Classic, Classic hilft Q; mit 26 Coins von Q und dem, was daneben passt, bleibt die Transaktion unter 100.000 Bytes
    #[test]
    fn quantum_q_never_pays_for_classic() {
        let (kot, q, k) = (params("kot").unwrap(), "QRJVdHw5wrm4u4c3Ydo9pNVs7TKjhaNcCT", "KfL5ovW2RTWdrEbquFdzVPCEDyrHgZ8ivB");
        assert_eq!(may_help(kot, "legacy", &[q, k]), [k]);
        assert_eq!(may_help(kot, "pq", &[k]), [k]);
        // auf Litecoin testnet ist dieselbe Adresse Nested und hilft wie bisher
        assert_eq!(may_help(params("ltctest").unwrap(), "native", &[q]), [q]);
        assert_eq!((merge_most("pq", Src::Own("")), merge_most("pq", Src::Borrowed)), (PQ_MOST, PQ_MOST));
        for n in 1..=PQ_MOST {
            let size = 4 + 4 + 3 + n as u64 * PQ_IN + beside_pq(n) as u64 * 148 + 1 + 34 + 31 + 4;
            assert!(size < 100_000, "{n}: {size}");
        }
        assert!(beside_pq(PQ_MOST) >= 4 && beside_pq(PQ_MOST + 1) == 0);
        assert_eq!((tx_version("legacy"), tx_version("pq"), tx_version("nested"), tx_version("native")), (1, 1, 2, 2));
        assert_eq!((size_with(26, "pq"), size_with(2, "native")), (400 + 26 * 3_799, 700));
        assert_eq!(others_note("kot", &[("legacy", 0, 5_000)]), " 0.00005 KOT on your Classic address wait for the next block; you can use them after it.");
    }

    /// Das eigene Wechselgeld wird nur geholt, wenn das bestaetigte Geld nicht reicht, und kommt dann zuletzt (D4)
    #[test]
    fn waiting_change_helps_only_when_needed() {
        let c = |t: &str, sats: u64| json!({"txid": t, "vout": 0, "sats": sats});
        let mut l = vec![c("a", 900)];
        add_change(&mut l, 900, || panic!("enough without it")).unwrap();
        add_change(&mut l, 901, || Ok(vec![c("x", 5), c("y", 50)])).unwrap();
        assert_eq!(l.iter().map(|c| c["txid"].as_str().unwrap()).collect::<Vec<_>>(), ["a", "y", "x"]);
        assert_eq!(add_change(&mut l, 5_000, || Err("silent".into())), Err("silent".to_string()));
        assert_eq!(l.len(), 3);
    }

    /// B5: der Rest kommt von den anderen eigenen Adressen, die groessten Coins zuerst; wo Token liegen, bleibt Geld fuer ihre
    /// Gebuehren, und nie wird mehr zurueckgelegt als genommen
    #[test]
    fn the_rest_comes_from_the_other_own_addresses() {
        let p = params("ltctest").unwrap();
        let wpkh = |n: u8| { let mut s = vec![0u8, 20]; s.extend([n; 20]); s };
        let legacy = crate::b58check(p.p2pkh_version, &[1; 20]);
        let nested = crate::b58check(p.p2sh_version, &[2; 20]);
        let _ = wpkh;
        let c = |n: u64, sats: u64| json!({"txid": format!("{n:064x}"), "vout": 0, "sats": sats});
        let there = |a: &str| Ok(if a == legacy { vec![c(1, 50_000), c(2, 900_000)] } else { vec![c(3, 300_000), c(4, 40_000)] });
        let sats = |l: &Vec<Value>| l.iter().map(|i| i["amount"].as_u64().unwrap()).collect::<Vec<_>>();
        let ask = |need: u64, most: usize, tokens: bool| from_others(p, "from", &["from", &nested, &legacy], need, most, &there, &|a| tokens && a == nested).unwrap();
        let (l, back) = ask(200_000, 10, false);
        assert_eq!((sats(&l), back.len(), l[0]["kind"].clone(), l[0]["address"].clone()), (vec![300_000], 0, json!("nested"), json!(nested)));
        assert_eq!(sats(&ask(320_000, 10, false).0), [300_000, 40_000]);
        assert_eq!(sats(&ask(400_000, 10, false).0), [300_000, 40_000, 900_000], "then the next address");
        // Token auf der Nested-Adresse: 300.000 genommen, dort laegen nur 40.000 -> 100.000 gehen zurueck
        let (l, back) = ask(200_000, 10, true);
        assert_eq!((sats(&l), back), (vec![300_000], vec![(nested.clone(), script_to(p, &nested).unwrap(), 100_000)]));
        let (l, back) = ask(250_000, 10, true);
        assert_eq!((sats(&l), back.len(), back[0].2), (vec![300_000, 40_000, 900_000], 1, 100_000));
        assert_eq!(sats(&ask(5_000_000, 2, false).0).len(), 2, "never more than fit into one transaction");
        let few = |_: &str| Ok(vec![c(5, 90_000)]);
        assert_eq!(from_others(p, "x", &[&nested], 10, 9, &few, &|_| true).unwrap(), (vec![], vec![]), "all of it is for the tokens");
        // eigenes Wechselgeld dort, das noch auf seinen Block wartet, kommt erst nach dem bestaetigten Geld
        let young = |_: &str| Ok(vec![json!({"txid": "aa", "vout": 0, "sats": 900, "confirmations": 0}), json!({"txid": "bb", "vout": 0, "sats": 50, "confirmations": 3})]);
        assert_eq!(sats(&from_others(p, "x", &[&nested], 40, 9, &young, &|_| false).unwrap().0), [50]);
        let (l, back) = from_others(p, "x", &[&nested], 60, 9, &young, &|_| false).unwrap();
        assert_eq!((sats(&l), net_of(&l, &back)), (vec![50, 900], 950));
        assert_eq!(others_note("btctest", &[("nested", 0, 0), ("legacy", 49_311, 0), ("native", 0, 5_000)]),
            " 0.00049311 tBTC stay on your Legacy address for the fees of its tokens; choose that address to use them. 0.00005 tBTC on your Native SegWit address wait for the next block; you can use them after it.");
        let u = used(&json!([{"address": "a", "kind": "nested", "amount": 5}, {"address": "b", "kind": "legacy", "amount": 7}, {"address": "a", "kind": "nested", "amount": 1}]));
        assert_eq!(u, json!([{"address": "a", "kind": "nested", "sats": 6, "coins": 2}, {"address": "b", "kind": "legacy", "sats": 7, "coins": 1}]));
    }

    /// Bis zu 6 Bloecke zurueck ist alles wie sonst; sonst nennt der Hinweis den wahren Grund (I2, I5)
    #[test]
    fn a_mempool_that_hears_suggests_a_fee_and_the_newest_blocks_may_be_missing() {
        let info = |peers: u64, loaded: Value| json!({"relay_peers": peers, "loaded": loaded});
        let all = info(3, json!(true));
        for (stage, want) in [(Ok(()), None), (Err((94, 100)), None), (Err((93, 100)), Some("the node's index is still building"))] {
            assert_eq!(deaf(Some(&all), Some(stage)), want);
        }
        assert_eq!(deaf(Some(&info(3, json!(false))), Some(Ok(()))), Some("it fills up again after a restart"));
        assert_eq!(deaf(Some(&info(3, Value::Null)), Some(Ok(()))), None, "a node that does not say it");
        assert_eq!(deaf(Some(&info(0, json!(true))), Some(Ok(()))), Some("it has no relay connection right now"));
        for silent in [deaf(None, Some(Ok(()))), deaf(Some(&all), None)] {
            assert_eq!(silent, Some("the node does not answer right now"));
        }
    }

    /// Eine Luecke von weniger als 2 Minuten sieht niemand; wer etwas Neues weiss, gilt sofort
    #[test]
    fn a_short_gap_keeps_the_last_suggestion() {
        let (t0, s) = (Instant::now(), std::time::Duration::from_secs);
        let gap = json!({"min": 1.0, "incomplete": true, "note": "…"});
        let mut h = Hint::default();
        h.took(gap.clone(), t0);
        assert_eq!(h.v, gap, "nothing to keep");
        h.took(json!({"min": 1.0, "suggest": 4.0}), t0);
        for at in [10, 119] {
            h.took(gap.clone(), t0 + s(at));
            assert_eq!((h.v["suggest"].as_f64(), h.at), (Some(4.0), Some(t0 + s(at))));
        }
        h.took(gap.clone(), t0 + s(120));
        assert_eq!(h.v, gap);
        h.took(json!({"min": 1.0, "suggest": 2.0}), t0 + s(130));
        h.took(json!({"min": 1.0, "suggest": 9.0}), t0 + s(140));
        assert_eq!(h.v["suggest"], 9.0);
        h.took(json!({"min": 1.0, "note": "the sharer is silent"}), t0 + s(150));
        assert!(h.v["suggest"].is_null() && h.good.is_none());
    }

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
        raw.extend(arcade_chain::Hash256::from_hex(&id(4)).unwrap().0);
        raw.extend([1, 0, 0, 0, 0, 255, 255, 255, 255, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0x51, 0, 0, 0, 0]);
        crate::lent::sent("main", &arcade_chain::Tx::parse(&raw).unwrap());
        let v = lent_state("main", &[("A".into(), vec![]), ("B".into(), vec![])]).unwrap();
        assert_eq!((v[0].confirmed, v[0].immature, v[0].coins, v[0].ok), (50, 20, 3, true));
        assert_eq!(v[0].list.iter().map(|c| c.2).collect::<Vec<_>>(), [40, 10], "the biggest first");
        assert_eq!((v[1].confirmed, v[1].coins, v[1].ok), (0, 0, true));
    }

    /// Ohne eigenen Index an der Spitze: kein Kontostand, und kein Teiler wird danach gefragt (Nutzer 2026-12-24)
    #[test]
    fn a_borrowed_chain_without_its_own_index_has_no_balance() {
        crate::lent::tests::fake(|_, _, _| Err((-28, "still reading the chain")));
        crate::lent::tests::TOLD.with(|t| *t.borrow_mut() = Some(json!({"height": 90, "top": 90, "state": "waiting", "sharers": 1, "need": 3})));
        let v = borrowed_state("dgb", &[("A".into(), vec![])]);
        assert_eq!((v[0].ok, v[0].status.as_str(), v[0].list.len()), (false, "Only 1 arcade shares DigiByte right now, 3 are needed. New blocks come as soon as there are enough again.", 0));
    }

    /// G3: Angebote anderer bleiben liegen, wenn einer viele baut; ist alles voll, geht das aelteste
    #[test]
    fn one_accounts_offers_do_not_push_out_the_others() {
        let mut o: HashMap<String, (String, Value, String)> = HashMap::new();
        let mut put = |who: &str, n: usize| {
            make_room(&mut o, who);
            o.insert(format!("{n:014x}"), ("#ltc".into(), json!({}), who.into()));
            (o.values().filter(|x| x.2 == who).count(), o.len(), o.contains_key(&format!("{:014x}", 0)))
        };
        assert_eq!(put("ann", 0), (1, 1, true));
        let mut last = (0, 0, false);
        for n in 1..=OFFERS_EACH + 20 {
            last = put("bob", n);
        }
        assert_eq!(last, (OFFERS_EACH, OFFERS_EACH + 1, true), "ann's offer is still there");
        for n in 0..OFFERS {
            last = put(&format!("guest{n}"), 1000 + n);
        }
        assert_eq!((last.1, last.2), (OFFERS, false), "full: the oldest one went");
    }

    /// PB2/G9: wann niemand weiss, ob sie hinausging - und der eine Satz, wenn ein Knoten schweigt
    #[test]
    fn silence_is_unsure_a_refusal_is_not() {
        assert!(unsure(SILENT) && unsure(&format!("No arcade sharing Dogecoin answered. {UNHEARD}")));
        assert!(!unsure("txn-mempool-conflict") && !unsure("min relay fee not met"));
        assert!(unsure(&refused("the node", SILENT.into())), "Schweigen ist keine Absage");
        assert_eq!(refused("the node", "dust".into()), "the node refused it: dust");
        assert_eq!(plain("ltc", "txn-mempool-conflict"), "txn-mempool-conflict");
        assert_eq!(plain("kot", SILENT), "Kotia is not answering on this arcade right now. Your coins are safe, please try again in a minute.");
        // niemand hoert an diesem Port: derselbe Satz statt "Connection refused (os error 111)"
        assert_eq!(share_quick("127.0.0.1:9", "getblockcount", json!([])).unwrap_err(), SILENT);
    }

    /// K8: der Satz einer anderen Arcade ist nur ihr Wort, ab dem 50fachen der Mindestgebuehr gilt er als Irrtum
    #[test]
    fn a_sharers_fee_has_a_ceiling() {
        assert_eq!(lent_hint(500.0, 100.0)["suggest"], 500.0);
        assert_eq!(lent_hint(3.0, 100.0)["suggest"], 100.0);
        assert_eq!(lent_hint(5_000.0, 100.0)["suggest"], 5_000.0);
        assert_eq!(lent_hint(5_001.0, 100.0)["suggest"], 100.0);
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
    fn mined_coins_wait_until_they_are_mature() {
        let c = |n: u64, v: u64| (format!("{n:064x}"), 0u32, v, n);
        let mut e = Entry::default();
        add_coin(&mut e, &c(1, 10), true, 239, 240);
        add_coin(&mut e, &c(2, 20), true, 240, 240);
        add_coin(&mut e, &c(3, 40), false, 1, 240);
        assert_eq!((e.immature, e.confirmed, e.list.len()), (10, 60, 2));
    }

    /// Nutzer 2026-12-26: am eigenen Knoten zaehlt ein unreifer Coin nicht als verfuegbar, und die Reife ist die der Kette
    #[test]
    fn own_mined_coins_mature_as_their_chain_says() {
        use arcade_chain::params::{LITECOIN_TEST, PEPECOIN_TEST};
        let kotia = params("kot").unwrap();
        let c = |conf: u64, coinbase: bool, p: &ChainParams| {
            let mut v = json!({"txid": format!("{conf:064x}"), "vout": 0, "sats": conf, "confirmations": conf, "coinbase": coinbase});
            with_maturity(&mut v, p);
            v
        };
        for (p, n) in [(&PEPECOIN_TEST, 240), (&LITECOIN_TEST, 100), (kotia, 20)] {
            assert_eq!(c(n - 1, true, p)["maturity"], json!(n));
            assert!(unripe(&c(n - 1, true, p)) && blocked(&c(n - 1, true, p)) && !unripe(&c(n, true, p)) && !blocked(&c(n, true, p)));
            assert!(!unripe(&c(1, false, p)) && c(1, false, p).get("maturity").is_none());
        }
        let cs = [c(150, true, &PEPECOIN_TEST), c(240, true, &PEPECOIN_TEST), c(7, false, &PEPECOIN_TEST)];
        assert_eq!((own_sums(&cs, 0), unripe_sats(&cs)), ((247, 0, 0, None), 150));
    }

    #[test]
    fn merging_splits_into_transactions_and_loses_nothing() {
        let c = |n: u64| json!({"txid": format!("{n:064x}"), "vout": 0, "sats": 100_000 + n, "confirmations": 9, "coinbase": false});
        let packs = |n: u64, most: usize| merge_packs((0..n).map(c).collect(), most);
        assert_eq!(packs(1301, 600).iter().map(Vec::len).collect::<Vec<_>>(), [600, 600, 101]);
        // ein einzelner Rest bleibt liegen, unter zwei Coins gibt es nichts zu tun
        assert_eq!(packs(1201, 600).iter().map(Vec::len).collect::<Vec<_>>(), [600, 600]);
        assert!(packs(1, 600).is_empty() && packs(0, 600).is_empty());
        let ids: std::collections::HashSet<String> = packs(1301, 600).iter().flatten().map(|c| c["txid"].to_string()).collect();
        assert_eq!(ids.len(), 1301);
        let mine = "0014".to_string() + &"11".repeat(20);
        let tx = merge_tx("ltctest", &arcade_chain::params::LITECOIN_TEST, &packs(3, 600)[0], &mine, "native", 200).unwrap();
        assert_eq!((tx["inputs"].as_array().unwrap().len(), tx["outputs"].clone(), tx["fee"].clone(), tx["version"].clone()),
            (3, json!([{"value": 300_003 - 200, "script": mine}]), json!(200), json!(2)));
        assert!(merge_tx("ltctest", &arcade_chain::params::LITECOIN_TEST, &packs(3, 600)[0], &mine, "native", 300_000).is_err());
        assert_eq!((merge_most("legacy", Src::Borrowed), merge_most("legacy", Src::Own("")), merge_most("nested", Src::Own(""))), (400, 600, 1000));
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
        // ARCADE: ueblich 200, moeglich ab 100
        assert_eq!((fee_policy(crate::arc::NET).0, min_rate(crate::arc::NET)), (200_000, 100.0));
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
