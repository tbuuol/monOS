//! Leihen: eine Chain, deren Knoten hier nicht laeuft, bei einer Arcade fragen, die sie teilt (Rahmenart `cr`,
//! Format der Arcades; eigener Code). Standard: AUS. Der Betreiber schaltet je Chain frei (chains.json "borrow").
//!
//! Wer gefragt wird: unter den verbundenen Arcades, die die Chain anbieten, die mit der kuerzesten Antwortzeit;
//! wer zuletzt FAILING-mal versagt hat, kommt hinter alle, die antworten; bei einer falschen Antwort zaehlt es
//! zehnfach. Jede gute Antwort zieht einen Fehler ab.
//!
//! Was geprueft wird (die Antwort kommt von fremden Knoten):
//!   - Bloecke nur roh (getblock h 0): Kennung = angefragter Hash, Merkle-Wurzel und Form (check_block_body),
//!     Arbeit: scrypt/sha256d des Kopfes oder bei Merge-Mining der Elternblock (AuxPoW). Ohne pruefbare Arbeit
//!     (Proof of Stake, DigiBytes Algorithmen) zaehlen Hash, Merkle-Wurzel und Form.
//!   - Koepfe roh (getblockheader h false): Hash = angefragt (und die Arbeit, wo der Kopf sie allein traegt).
//!   - Alles andere (Hoehe, Block an einer Hoehe, Mempool, unverbrauchte Coins, Gebuehren) ist das Wort des
//!     Teilers. Ausfuehrliche Formen (getblock h 1/2, getrawtransaction t 1) werden nicht gefragt: sie liessen sich
//!     nicht pruefen.
//! Teiler vergleichen (Nutzer 2026-12-22): jedes Netz soll MIN_SHARERS Teiler haben (meshd sucht sie, node.rs WANTED).
//! tips_loop vergleicht einen Block-Hash: wer von der Mehrheit abweicht, wird fuer dieses Netz nicht mehr gefragt; ohne
//! Mehrheit ruht das Netz (Senden geht weiter: send_all, sonst haenge eine Swap-Rueckzahlung). Guthaben und Swaps
//! fragen mehrere Teiler dasselbe (call_agreed), es gilt die Antwort der Mehrheit.
//! Senden (sendrawtransaction) geht nur mit einer bereits signierten Transaktion; Schluessel kennt dieser Dienst
//! nicht.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::mpsc;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use arcade_chain::params::ChainParams;
use arcade_chain::pow::{meets_target, pow_hash, try_pow_hash, PowAlgo};
use arcade_chain::{Block, Hash256, Header, Tx};
use serde_json::{json, Value};

/// Chains, die geliehen werden koennen: Name im Mesh, Anzeige, Regeln (fuer die Pruefung)
pub struct Lendable {
    pub net: &'static str,
    pub name: &'static str,
    pub params: &'static ChainParams,
}

pub fn lendable() -> &'static [Lendable] {
    use arcade_chain::params::*;
    static L: OnceLock<Vec<Lendable>> = OnceLock::new();
    L.get_or_init(|| {
        vec![
            Lendable { net: "main", name: "Pepecoin", params: &PEPECOIN_MAIN },
            Lendable { net: "doge", name: "Dogecoin", params: &DOGECOIN_MAIN },
            Lendable { net: "ltc", name: "Litecoin", params: &LITECOIN_MAIN },
            Lendable { net: "ltctest", name: "Litecoin Testnet", params: &LITECOIN_TEST },
            Lendable { net: "kot", name: "Kotia", params: &KOTIA_MAIN },
            Lendable { net: "test", name: "Pepecoin Testnet", params: &PEPECOIN_TEST },
            Lendable { net: "dgb", name: "DigiByte", params: &DIGIBYTE_MAIN },
            Lendable { net: "bel", name: "Bellscoin", params: &BELLSCOIN_MAIN },
            Lendable { net: "lky", name: "Luckycoin", params: &LUCKYCOIN_MAIN },
            Lendable { net: "wjk", name: "Wojakcoin", params: &WOJAKCOIN_MAIN },
            Lendable { net: "flop", name: "Flopcoin", params: &FLOPCOIN_MAIN },
            // im Mesh angeboten, Regeln in arcade-chain (Nutzer 2026-12-01: "Mach Leihen fuer DigiByte Testnet, Junkcoin und Shibacoin")
            Lendable { net: "dgbtest", name: "DigiByte Testnet", params: &DIGIBYTE_TEST },
            Lendable { net: "jkc", name: "Junkcoin", params: &JUNKCOIN_MAIN },
            Lendable { net: "shic", name: "Shibacoin", params: &SHIBACOIN_MAIN },
            // ohne Arbeit: Koepfe ab Block 0 nach den Regeln der Kette (arc.rs; MoonBrix S5: arcnode aus, nur noch geliehen)
            Lendable { net: crate::arc::NET, name: "ARCADE Testnet", params: crate::arc::params() },
        ]
    })
}

/// Nur diese Netze koennen geliehen werden, die wichtigsten zuerst (Nutzer 2026-12-22; dieselbe Liste wie meshd node.rs
/// WANTED). tPEP nicht mehr: das laeuft hier selbst
pub const WANTED: [&str; 4] = ["doge", "main", "dgb", "arctest"];
/// So viele Teiler soll jedes Netz haben: ab drei entscheidet die Mehrheit
pub const MIN_SHARERS: usize = 3;

/// Ob der Betreiber das Leihen dieser Chain freigeschaltet hat
pub fn is_on(net: &str) -> bool {
    st().lock().unwrap().borrow.get(net) == Some(&true)
}

const FAILING: u32 = 3;
const LIED: u32 = 10;
const TIMEOUT: Duration = Duration::from_secs(60);
const CHUNK: usize = 48 * 1024;
const MAX_ANSWER: usize = 64 * 1024 * 1024;

#[derive(Default)]
struct St {
    /// freigeschaltet: net -> an
    borrow: BTreeMap<String, bool>,
    /// Angebote: peer -> net -> {h, b, ...}
    offers: HashMap<String, serde_json::Map<String, Value>>,
    failures: HashMap<String, u32>,
    rtt: HashMap<String, f64>,
    /// offene Anfragen: id -> (peer, gesammelte Antwort, wohin)
    waiting: HashMap<i64, (String, Vec<u8>, mpsc::Sender<Result<Vec<u8>, String>>)>,
    next_id: i64,
    asked: u64,
    refused: u64,
    /// Mempool, wie die Teiler ihn schicken (tx/gone): net -> Pool
    pool: HashMap<String, Pool>,
    pushed_bad: u64,
    /// gepruefte Koepfe: Hash -> bits (fuer die Schwierigkeits-Regel beim naechsten Block)
    headers: HashMap<Hash256, u32>,
    /// gepruefte Koepfe mit Hoehe je Chain (fuer die genaue Schwierigkeit, retarget): net -> Hash -> (Hoehe, Kopf)
    chain_hdrs: HashMap<String, HashMap<Hash256, (u32, Header)>>,
    /// Vergleich der Teiler je Chain (tips_loop)
    tips: BTreeMap<String, Value>,
    /// Teiler, die dabei von der Mehrheit abwichen: net -> Kennungen; nicht gefragt, bis sie wieder uebereinstimmen
    out: HashMap<String, HashSet<String>>,
    /// Chains ohne Mehrheit: sie ruhen
    paused: BTreeSet<String>,
}

/// Transaktionen, die Teiler gepusht haben: geprueft (sie parsen; die Kennung ist ihr Hash), je Teiler gemerkt,
/// hoechstens POOL_KEEP je Chain (die aeltesten gehen zuerst)
#[derive(Default)]
struct Pool {
    order: std::collections::VecDeque<Hash256>,
    txs: HashMap<Hash256, (Vec<u8>, std::collections::HashSet<String>)>,
    /// ausgegebener Coin -> die wartende Transaktion, die ihn ausgibt (die letzte gemeldete)
    spends: HashMap<(Hash256, u32), Hash256>,
    /// Skript einer Ausgabe (nur seine Pruefzahl) -> die wartenden Transaktionen, die dorthin zahlen
    pays: HashMap<u64, Vec<Hash256>>,
    seed: std::hash::RandomState,
}

impl Pool {
    fn put(&mut self, t: &Tx, raw: &[u8], peer: &str) {
        if let Some(e) = self.txs.get_mut(&t.txid) {
            e.1.insert(peer.to_string());
            return;
        }
        self.txs.insert(t.txid, (raw.to_vec(), [peer.to_string()].into()));
        self.order.push_back(t.txid);
        for i in t.inputs.iter().filter(|_| !t.is_coinbase()) {
            self.spends.insert((i.prevout.txid, i.prevout.vout), t.txid);
        }
        for o in t.outputs.iter().filter(|o| o.value > 0) {
            let l = self.pays.entry(self.seed.hash_one(&o.script_pubkey)).or_default();
            if l.last() != Some(&t.txid) {
                l.push(t.txid);
            }
        }
        while self.order.len() > POOL_KEEP {
            if let Some(old) = self.order.pop_front() {
                self.txs.remove(&old);
            }
        }
        if self.spends.len() > 4 * POOL_KEEP {
            let txs = &self.txs;
            self.spends.retain(|_, by| txs.contains_key(by));
        }
        if self.pays.len() > 8 * POOL_KEEP {
            let txs = &self.txs;
            self.pays.retain(|_, l| {
                l.retain(|t| txs.contains_key(t));
                !l.is_empty()
            });
        }
    }
}

const POOL_KEEP: usize = 20_000;
const HEADERS_KEEP: usize = 20_000;
/// so viele gepruefte Koepfe je Chain fuer die genaue Schwierigkeit (mehr: neu anfangen)
const CHAIN_HDRS_KEEP: usize = 60_000;
/// so viele Koepfe holt eine Anfrage beim Teiler auf einmal (die Teiler nehmen bis 500 Aufrufe je Anfrage)
const BACK_BATCH: u32 = 200;
const TIPS_EVERY: Duration = Duration::from_secs(120);

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(St { next_id: 1, ..Default::default() }))
}

pub fn set_settings(borrow: BTreeMap<String, bool>) {
    let peers: Vec<String> = {
        let mut g = st().lock().unwrap();
        g.borrow = borrow;
        // was nicht (mehr) geliehen wird, braucht keinen Mempool und keinen Vergleich
        let on: Vec<String> = g.borrow.iter().filter(|(_, v)| **v).map(|(k, _)| k.clone()).collect();
        g.pool.retain(|n, _| on.contains(n));
        g.tips.retain(|n, _| on.contains(n));
        g.paused.retain(|n| on.contains(n));
        g.offers.keys().cloned().collect()
    };
    for p in peers {
        subscribe(&p);
    }
}

/// Bei einem Teiler den Mempool-Strom der Chains bestellen, die wir leihen und die er anbietet
fn subscribe(peer: &str) {
    let nets: Vec<String> = {
        let g = st().lock().unwrap();
        let Some(o) = g.offers.get(peer) else { return };
        g.borrow.iter().filter(|(n, on)| **on && o.contains_key(*n)).map(|(n, _)| n.clone()).collect()
    };
    if !nets.is_empty() {
        crate::share::send(peer, json!({"t": "cr", "op": "sub", "nets": nets}), b"");
    }
}

/// Ein Teiler hat eine neue Mempool-Transaktion geschickt: nur fuer geliehene Chains, nur wenn sie parst
pub fn on_pushed(peer: &str, f: &Value, blob: &[u8]) {
    let net = f["net"].as_str().unwrap_or("");
    let Some(l) = lendable().iter().find(|l| l.net == net) else { return };
    let mut g = st().lock().unwrap();
    if g.borrow.get(net) != Some(&true) {
        return;
    }
    let Ok(t) = Tx::parse_with(blob, &l.params.format) else {
        g.pushed_bad += 1;
        return;
    };
    let pool = g.pool.entry(net.to_string()).or_default();
    pool.put(&t, blob, peer);
}

/// Ein Teiler sagt, dass Transaktionen seinen Mempool verlassen haben (in einem Block oder verworfen)
pub fn on_gone(peer: &str, f: &Value) {
    let net = f["net"].as_str().unwrap_or("");
    let mut g = st().lock().unwrap();
    let Some(pool) = g.pool.get_mut(net) else { return };
    for id in f["ids"].as_array().into_iter().flatten().take(5000).filter_map(Value::as_str) {
        let Ok(h) = Hash256::from_hex(id) else { continue };
        let empty = pool.txs.get_mut(&h).map(|e| {
            e.1.remove(peer);
            e.1.is_empty()
        });
        if empty == Some(true) {
            pool.txs.remove(&h);
            pool.order.retain(|x| *x != h);
        }
    }
}

/// Der gepushte Mempool einer geliehenen Chain: Kennungen (neueste zuletzt)
pub fn pool(net: &str) -> Vec<String> {
    let g = st().lock().unwrap();
    g.pool.get(net).map(|p| p.order.iter().map(|h| h.to_hex()).collect()).unwrap_or_default()
}

/// Die Hoehe, die die Teiler einer Chain nennen (die mittlere; ohne Anfrage, aus ihren Angeboten). None: niemand teilt sie
pub fn offered_height(net: &str) -> Option<u64> {
    let g = st().lock().unwrap();
    let mut v: Vec<u64> = g.offers.values().filter_map(|o| o.get(net)?["h"].as_u64()).collect();
    v.sort_unstable();
    v.get(v.len() / 2).copied()
}

/// Eine gepushte Transaktion, roh (schon geprueft)
pub fn pool_tx(net: &str, txid: &Hash256) -> Option<Vec<u8>> {
    st().lock().unwrap().pool.get(net)?.txs.get(txid).map(|e| e.0.clone())
}

/// Wie viele der gerade verbundenen Teiler eine wartende Transaktion melden, die diesen Coin ausgibt
pub fn pool_spends(net: &str, txid: &Hash256, vout: u32) -> usize {
    let g = st().lock().unwrap();
    let Some((_, who)) = g.pool.get(net).and_then(|p| p.txs.get(p.spends.get(&(*txid, vout))?)) else { return 0 };
    linked(&g, net, who)
}

/// So viele von ihnen sind gerade verbunden und teilen die Kette
fn linked(g: &St, net: &str, who: &std::collections::HashSet<String>) -> usize {
    who.iter().filter(|p| g.offers.get(*p).is_some_and(|o| o.contains_key(net))).count()
}

/// Was wartende Transaktionen an diese Skripte zahlen, je Skript (txid, Nummer, sat): nur, was mindestens `least` der gerade
/// verbundenen Teiler melden (geprueft ist daran nichts als die Form; darum zaehlt es bis zum Block nicht als Guthaben)
pub fn pool_pays(net: &str, scripts: &[&[u8]], least: usize) -> Vec<Vec<(String, u32, u64)>> {
    let mut out = vec![Vec::new(); scripts.len()];
    let Some(l) = lendable().iter().find(|l| l.net == net) else { return out };
    let g = st().lock().unwrap();
    let Some(p) = g.pool.get(net) else { return out };
    for (s, out) in scripts.iter().zip(&mut out) {
        for id in p.pays.get(&p.seed.hash_one(*s)).into_iter().flatten().take(50) {
            let Some(t) = p.txs.get(id).filter(|x| linked(&g, net, &x.1) >= least).and_then(|x| Tx::parse_with(&x.0, &l.params.format).ok()) else { continue };
            out.extend(t.outputs.iter().enumerate().filter(|(n, o)| o.script_pubkey == *s && !p.spends.get(&(*id, *n as u32)).is_some_and(|by| p.txs.contains_key(by)))
                .map(|(n, o)| (id.to_hex(), n as u32, o.value)));
        }
    }
    out
}

pub fn settings_from(v: &Value) -> BTreeMap<String, bool> {
    WANTED.iter().map(|n| (n.to_string(), v["borrow"][*n].as_bool() == Some(true))).collect()
}

// ------------------------------------------------------------------ was meshd meldet (aus share.rs)

pub fn on_offer(peer: &str, nets: &Value) {
    {
        let mut g = st().lock().unwrap();
        match nets.as_object() {
            Some(m) if !m.is_empty() => {
                g.offers.insert(peer.to_string(), m.iter().filter(|(_, v)| v.is_object()).map(|(k, v)| (k.clone(), v.clone())).collect());
            }
            _ => {
                g.offers.remove(peer);
                return;
            }
        }
    }
    // wie die Arcades: bei jedem Angebot (wieder) bestellen, was wir leihen (nichts, solange Leihen aus ist)
    subscribe(peer);
}

pub fn on_answer(peer: &str, f: &Value, blob: &[u8]) {
    let Some(id) = f["id"].as_i64() else { return };
    let mut g = st().lock().unwrap();
    let Some((who, parts, _)) = g.waiting.get_mut(&id) else { return };
    if who != peer {
        return; // nur der Gefragte darf antworten
    }
    if let Some(e) = f["err"].as_str() {
        let (_, _, tx) = g.waiting.remove(&id).unwrap();
        let _ = tx.send(Err(e.chars().take(200).collect()));
        return;
    }
    if f.get("z").and_then(Value::as_i64) == Some(1) {
        let (_, _, tx) = g.waiting.remove(&id).unwrap();
        let _ = tx.send(Err("compressed answer (not asked for)".into()));
        return;
    }
    parts.extend_from_slice(blob);
    if parts.len() > MAX_ANSWER {
        let (_, _, tx) = g.waiting.remove(&id).unwrap();
        let _ = tx.send(Err("answer too large".into()));
        return;
    }
    if f["end"] == true {
        let (_, body, tx) = g.waiting.remove(&id).unwrap();
        let _ = tx.send(Ok(body));
    }
}

pub fn on_down(peer: &str) {
    let mut g = st().lock().unwrap();
    g.offers.remove(peer);
    let gone: Vec<i64> = g.waiting.iter().filter(|(_, w)| w.0 == peer).map(|(k, _)| *k).collect();
    for id in gone {
        if let Some((_, _, tx)) = g.waiting.remove(&id) {
            let _ = tx.send(Err("the sharing arcade went away".into()));
        }
    }
}

/// meshd ist weg: niemand ist mehr verbunden
pub fn all_down() {
    let peers: Vec<String> = st().lock().unwrap().offers.keys().cloned().collect();
    peers.iter().for_each(|p| on_down(p));
}

pub fn on_rtt(peer: &str, rtt_ms: Option<f64>) {
    if let Some(r) = rtt_ms {
        st().lock().unwrap().rtt.insert(peer.to_string(), r);
    }
}

/// Die Teiler einer Chain in der Reihenfolge, in der sie gefragt werden (ohne die, die der Mehrheit widersprachen)
pub(crate) fn sharers(net: &str) -> Vec<String> {
    let mut v = sharers_all(net);
    if let Some(out) = st().lock().unwrap().out.get(net) {
        v.retain(|p| !out.contains(p));
    }
    v
}

fn sharers_all(net: &str) -> Vec<String> {
    let g = st().lock().unwrap();
    // ARCADE: nur Teiler mit unserem Block 0 (eine lokale Test-Chain nennt im Angebot einen anderen, "g")
    let zero = (net == crate::arc::NET).then(crate::arc::block0_hex);
    let mut v: Vec<String> = g
        .offers
        .iter()
        .filter(|(_, n)| n.contains_key(net))
        .filter(|(_, n)| zero.as_ref().is_none_or(|z| n[net]["g"].as_str().is_none_or(|g| g == z)))
        .map(|(p, _)| p.clone())
        .collect();
    v.sort_by(|a, b| {
        let key = |p: &String| {
            let f = g.failures.get(p).copied().unwrap_or(0);
            let failing = f >= FAILING;
            (failing, if failing { f } else { 0 }, (g.rtt.get(p).copied().unwrap_or(9e9) * 1000.0) as u64, f)
        };
        key(a).cmp(&key(b))
    });
    v
}

fn fail(peer: &str, n: u32) {
    *st().lock().unwrap().failures.entry(peer.to_string()).or_default() += n;
}

// ------------------------------------------------------------------ fragen

fn ask_once(peer: &str, net: &str, calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    let (tx, rx) = mpsc::channel();
    let id = {
        let mut g = st().lock().unwrap();
        let id = g.next_id;
        g.next_id += 1;
        g.waiting.insert(id, (peer.to_string(), Vec::new(), tx));
        g.asked += 1;
        id
    };
    let data = Value::Array(calls.iter().map(|(m, p)| json!([m, p])).collect()).to_string().into_bytes();
    let parts: Vec<&[u8]> = if data.is_empty() { vec![&[][..]] } else { data.chunks(CHUNK).collect() };
    let n = parts.len();
    for (seq, part) in parts.into_iter().enumerate() {
        if !crate::share::send(peer, json!({"t": "cr", "op": "q", "id": id, "net": net, "seq": seq, "end": seq + 1 == n}), part) {
            st().lock().unwrap().waiting.remove(&id);
            return Err("meshd not reachable".into());
        }
    }
    let got = rx.recv_timeout(TIMEOUT);
    st().lock().unwrap().waiting.remove(&id);
    let body = got.map_err(|_| "no answer".to_string())??;
    let v: Value = serde_json::from_slice(&body).map_err(|_| "answer is not JSON".to_string())?;
    let a = v.as_array().ok_or("answer is not a list")?;
    if a.len() != calls.len() {
        return Err("an answer of the wrong length".into());
    }
    Ok(a.clone())
}

/// Was ein Aufruf sein darf: Bloecke und Koepfe in pruefbarer (roher) Form, Stand und Mempool des Knotens, Senden. Nichts
/// aus einem Index des Teilers (Nutzer 2026-12-24: "wir nehmen auch keine Index Daten an"): keine Coins von Adressen
/// (arcade_coinscan), kein gettxout, kein getrawtransaction - das sagt unser eigener Index (lent.rs)
fn allowed(m: &str, p: &Value) -> Result<(), String> {
    let raw = |i: usize| matches!(p.get(i), None | Some(Value::Bool(false))) || p.get(i).and_then(Value::as_u64) == Some(0);
    match m {
        "getblock" if raw(1) => Ok(()),
        "getblockheader" if p.get(1) == Some(&Value::Bool(false)) => Ok(()),
        "getblock" | "getblockheader" => Err(format!("{m}: only the raw form is borrowed (it can be checked)")),
        "getblockchaininfo" | "getblockcount" | "getbestblockhash" | "getblockhash" | "getrawmempool" | "getmempoolentry"
        | "getmempoolinfo" | "getdifficulty" | "estimatefee" | "estimatesmartfee" | "getnetworkinfo" | "sendrawtransaction" => Ok(()),
        // ARCADE: die Koepfe ab einer Hoehe (arcade-v1 rpc.rs; arc.rs prueft jeden selbst)
        "arcade_headers" if p.get(0).and_then(Value::as_u64).is_some() && p.get(1).and_then(Value::as_u64).is_some_and(|n| (1..=crate::arc::LENT_HEADERS).contains(&n)) => Ok(()),
        _ => Err(format!("{m} is not borrowed")),
    }
}

fn work_ok(p: &ChainParams, h: &Header, b: Option<&Block>) -> Result<(), String> {
    if let Some(a) = b.and_then(|b| b.auxpow.as_ref()) {
        let chain_id = p.auxpow_chain_id.unwrap_or(h.chain_id());
        a.check(p.block_id(h), chain_id, p.auxpow_strict_chain_id).map_err(|x| x.to_string())?;
        if !meets_target(&pow_hash(PowAlgo::Scrypt, &a.parent.encode()), h.bits) {
            return Err("AuxPoW parent misses its target".into());
        }
        return Ok(());
    }
    if p.format.has_auxpow(h) {
        return Ok(()); // ein Kopf allein traegt seine AuxPoW nicht: Hash zaehlt
    }
    match p.pow.algo(h.version, u32::MAX) {
        Some(Some(algo)) => match try_pow_hash(algo, &h.encode()) {
            Some(ph) if meets_target(&ph, h.bits) => Ok(()),
            Some(_) if matches!(p.pow, arcade_chain::pow::PowRule::PowThenStake { .. }) => Ok(()),
            Some(_) => Err("proof of work misses its target".into()),
            None => Ok(()), // Algorithmus nicht gebaut (DigiByte): Hash und Merkle zaehlen
        },
        _ => Ok(()),
    }
}

/// sendrawtransaction: der Teiler muss genau die txid der gesendeten Bytes nennen. Eine erfundene txid
/// (Sicherheits-Review B-05) liesse eine Swap-Sperre auf einen Ausgang zeigen, den es nicht gibt.
fn sent_txid_ok(p: &ChainParams, params: &Value, r: &Value) -> Result<(), String> {
    let raw = params.get(0).and_then(Value::as_str).and_then(|s| hex::decode(s).ok()).ok_or("tx")?;
    let t = Tx::parse_with(&raw, &p.format).map_err(|_| "tx does not parse".to_string())?;
    let got = r.as_str().ok_or("txid is not text")?;
    (got.eq_ignore_ascii_case(&t.txid.to_hex())).then_some(()).ok_or_else(|| format!("txid {got} is not the one sent"))
}

/// Eine Antwort pruefen, soweit sie sich aus den Bytes pruefen laesst
fn check(p: &ChainParams, m: &str, params: &Value, a: &Value) -> Result<(), String> {
    let Some(r) = a.get("r") else { return Ok(()) }; // ein Fehler des Knotens: nichts zu pruefen
    // ARCADE: keine 80-Byte-Koepfe, keine Arbeit; ein Block zaehlt nur auf dem gefolgten Zweig (arc.rs)
    if p.chain_no == crate::arc::params().chain_no {
        return match m {
            "getblock" => {
                let want = params.get(0).and_then(Value::as_str).and_then(|s| Hash256::from_hex(s).ok()).ok_or("hash")?;
                let raw = r.as_str().and_then(|s| hex::decode(s).ok()).ok_or("block is not hex")?;
                crate::arc::check_block(&raw, &want).map(|_| ())
            }
            "getblockheader" => Err("ARCADE headers come only as arcade_headers".into()),
            "sendrawtransaction" => sent_txid_ok(p, params, r),
            _ => Ok(()),
        };
    }
    match m {
        "getblock" => {
            let want = params.get(0).and_then(Value::as_str).and_then(|s| Hash256::from_hex(s).ok()).ok_or("hash")?;
            let raw = r.as_str().and_then(|s| hex::decode(s).ok()).ok_or("block is not hex")?;
            let b = Block::parse_with(&raw, &p.format).map_err(|e| format!("block does not parse: {e}"))?;
            if b.id != want {
                return Err("block is not the one asked for".into());
            }
            arcade_chain::params::check_block_body(p, &b).map_err(|e| format!("block body: {e}"))?;
            // gestakter Block (Kotia): die Block-Signatur mit dem Schluessel aus der Coinstake-Ausgabe
            if p.format.block_sig && b.is_proof_of_stake() {
                use k256::ecdsa::signature::hazmat::PrehashVerifier;
                let out = b.txs[1].outputs.get(1).ok_or("coinstake without output 1")?;
                let key = arcade_chain::kotia_pos::block_signing_key(&out.script_pubkey).ok_or("no signing key in the coinstake")?;
                let vk = k256::ecdsa::VerifyingKey::from_sec1_bytes(key).map_err(|_| "signing key unreadable")?;
                let s = k256::ecdsa::Signature::from_der(b.sig.as_deref().unwrap_or(&[])).map_err(|_| "block signature unreadable")?;
                let s = s.normalize_s().unwrap_or(s);
                vk.verify_prehash(&b.id.0, &s).map_err(|_| "block signature does not verify")?;
            }
            work_ok(p, &b.header, Some(&b))
        }
        "sendrawtransaction" => sent_txid_ok(p, params, r),
        "getblockheader" => {
            let want = params.get(0).and_then(Value::as_str).and_then(|s| Hash256::from_hex(s).ok()).ok_or("hash")?;
            let raw = r.as_str().and_then(|s| hex::decode(s).ok()).ok_or("header is not hex")?;
            let h80: [u8; 80] = raw.get(..80).and_then(|x| x.try_into().ok()).ok_or("header too short")?;
            let h = Header::parse(&h80);
            if p.block_id(&h) != want {
                return Err("header is not the one asked for".into());
            }
            work_ok(p, &h, None)
        }
        _ => Ok(()),
    }
}

/// Aufrufe [(method, params)] auf einer geliehenen Chain: (wer geantwortet hat, je Aufruf {"r"} oder {"e"}).
/// Nur wenn der Betreiber das Leihen dieser Chain freigeschaltet hat.
pub fn call(net: &str, calls: &[(String, Value)]) -> Result<(String, Vec<Value>), String> {
    let l = lendable().iter().find(|l| l.net == net).ok_or("unknown chain")?;
    if st().lock().unwrap().borrow.get(net) != Some(&true) {
        return Err(format!("borrowing {} is off (Admin: Chains)", l.name));
    }
    not_paused(net, l.name)?;
    // der gepushte Mempool (nur hier, von den Teilern gesammelt): arcade_pool
    if calls.len() == 1 && calls[0].0 == "arcade_pool" {
        return Ok(("local".repeat(4), vec![json!({"r": pool(net)})]));
    }
    for (m, p) in calls {
        allowed(m, p)?;
    }
    let mut tried = Vec::new();
    for peer in sharers(net) {
        match ask_once(&peer, net, calls) {
            Ok(answers) => {
                let mut bad = calls.iter().zip(&answers).find_map(|((m, p), a)| check(l.params, m, p, a).err().map(|e| format!("{m}: {e}")));
                // Bloecke und Koepfe: die Schwierigkeit darf zum Block darunter nicht mehr als 4x fallen
                if bad.is_none() {
                    bad = calls.iter().zip(&answers).find_map(|((m, _), a)| {
                        let raw = a["r"].as_str().filter(|_| (m == "getblock" || m == "getblockheader") && net != crate::arc::NET)?;
                        link_ok(&peer, net, l.params, raw).err().map(|e| format!("{m}: {e}"))
                    });
                }
                if let Some(e) = bad {
                    fail(&peer, LIED);
                    st().lock().unwrap().refused += 1;
                    crate::log(&format!("leihen: falsche Antwort von {} auf {net}: {e}", &peer[..16]));
                    tried.push(format!("{}: {e}", &peer[..12]));
                    continue;
                }
                let mut g = st().lock().unwrap();
                let f = g.failures.entry(peer.clone()).or_default();
                *f = f.saturating_sub(1);
                return Ok((peer, answers));
            }
            Err(e) => {
                fail(&peer, 1);
                tried.push(format!("{}: {e}", &peer[..12.min(peer.len())]));
            }
        }
    }
    Err(if tried.is_empty() { format!("no linked arcade shares {}", l.name) } else { format!("no arcade sharing {} answered ({})", l.name, tried.join("; ")) })
}

fn not_paused(net: &str, name: &str) -> Result<(), String> {
    if st().lock().unwrap().paused.contains(net) {
        return Err(format!("{name} rests: the arcades sharing it name different blocks and none has the majority"));
    }
    Ok(())
}

/// Dieselben Aufrufe an mehrere Teiler zugleich (drei; antwortet einer nicht, der naechste, hoechstens sechs), bis
/// `done` die Antworten genuegen oder niemand mehr gefragt werden kann
fn ask_some(net: &str, calls: &[(String, Value)], done: impl Fn(&[Vec<Value>]) -> bool) -> Result<Vec<Vec<Value>>, String> {
    let l = lendable().iter().find(|l| l.net == net).ok_or("unknown chain")?;
    if !is_on(net) {
        return Err(format!("borrowing {} is off (Admin: Chains)", l.name));
    }
    not_paused(net, l.name)?;
    for (m, p) in calls {
        allowed(m, p)?;
    }
    let mut next = sharers(net).into_iter().take(2 * MIN_SHARERS);
    let (tx, rx) = mpsc::channel();
    let ask = |peer: String| {
        let (net, calls, tx) = (net.to_string(), calls.to_vec(), tx.clone());
        std::thread::spawn(move || {
            let a = ask_once(&peer, &net, &calls);
            let _ = tx.send((peer, a));
        });
    };
    let mut open = 0;
    for peer in next.by_ref().take(MIN_SHARERS) {
        ask(peer);
        open += 1;
    }
    if open == 0 {
        return Err(format!("no linked arcade shares {}", l.name));
    }
    let (mut got, mut why) = (Vec::new(), String::new());
    while open > 0 {
        let Ok((peer, a)) = rx.recv() else { break };
        open -= 1;
        match a {
            Ok(a) => {
                got.push(a);
                if done(&got) {
                    break;
                }
            }
            Err(e) => {
                fail(&peer, 1);
                why = e;
                if let Some(p) = next.next() {
                    ask(p);
                    open += 1;
                }
            }
        }
    }
    if got.is_empty() { Err(format!("no arcade sharing {} answered ({why})", l.name)) } else { Ok(got) }
}

/// Woran zwei Antworten verglichen werden. None: ein Fehler, keine Stimme
fn vote(m: &str, a: &Value) -> Option<String> {
    let r = a.get("r")?;
    Some(match m {
        "getblockhash" => r.as_str()?.to_ascii_lowercase(),
        _ => r.to_string(),
    })
}

/// Je Aufruf die Antwort, die mehr als die Haelfte der Teiler gab, die etwas sagten; haben mehrere geantwortet,
/// braucht sie zwei Stimmen. None: keine Mehrheit.
fn majority(calls: &[(String, Value)], got: &[Vec<Value>]) -> Vec<Option<Value>> {
    let need = got.len().min(2);
    calls.iter().enumerate().map(|(i, (m, _))| {
        let votes: Vec<(String, &Value)> = got.iter().filter_map(|a| Some((vote(m, &a[i])?, &a[i]))).collect();
        votes.iter().find(|(k, _)| {
            let n = votes.iter().filter(|(x, _)| x == k).count();
            n >= need && 2 * n > votes.len()
        }).map(|(_, a)| (*a).clone())
    }).collect()
}

/// Fuer Swaps, wo nur das Wort der Teiler zaehlt (getblockhash): mehrere fragen, je Aufruf gilt die
/// Mehrheit; ohne sie {"e"}. Teilt nur einer, gilt seine Antwort (die Admin-Seite warnt).
pub fn call_agreed(net: &str, calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    let got = ask_some(net, calls, |got| got.len() >= MIN_SHARERS || got.len() >= 2 && majority(calls, got).iter().all(Option::is_some))?;
    Ok(majority(calls, &got).into_iter().enumerate().map(|(i, a)| {
        a.unwrap_or_else(|| {
            let same = got.iter().all(|g| g[i].get("r").is_none());
            if same { got[0][i].clone() } else { json!({"e": "the arcades sharing this chain do not agree"}) }
        })
    }).collect())
}

/// Die Hoehe, die mindestens zwei Teiler haben (die mittlere von dreien, die kleinere von zweien)
pub fn agreed_height(net: &str) -> Result<u64, String> {
    let calls = [("getblockcount".to_string(), json!([]))];
    let got = ask_some(net, &calls, |got| got.iter().filter(|a| a[0]["r"].is_u64()).count() >= 2)?;
    middle(got.iter().filter_map(|a| a[0]["r"].as_u64()).collect()).ok_or_else(|| "no height".to_string())
}

fn middle(mut v: Vec<u64>) -> Option<u64> {
    v.sort_unstable();
    v.get(v.len().saturating_sub(1) / 2).copied()
}

/// Die Schwierigkeits-Regel der Arcades (MAX_EASIER, arcade-chain too_easy: mit den Ausnahmen fuer Testnetze und
/// Chains, deren Arbeit nicht geprueft wird): ein Block (oder Kopf) gegen den Kopf darunter. Den Kopf darunter
/// fragt sie beim selben Teiler (roh, geprueft), wenn er nicht schon bekannt ist.
fn link_ok(peer: &str, net: &str, p: &'static ChainParams, raw_hex: &str) -> Result<(), String> {
    let raw = hex::decode(raw_hex).map_err(|_| "not hex")?;
    let h80: [u8; 80] = raw.get(..80).and_then(|x| x.try_into().ok()).ok_or("too short")?;
    let h = Header::parse(&h80);
    // Bitcoin- und Litecoin-Ketten: die GENAUE Schwierigkeit wie Core (arcade_chain::retarget), Nutzer 2026-12-02
    if arcade_chain::retarget::rule(p).is_some() {
        exact_difficulty(peer, net, p, &raw, &h)?;
    }
    let id = p.block_id(&h);
    let remember = |id: Hash256, bits: u32| {
        let mut g = st().lock().unwrap();
        if g.headers.len() >= HEADERS_KEEP {
            g.headers.clear();
        }
        g.headers.insert(id, bits);
    };
    if !p.max_easier || h.prev == Hash256::ZERO {
        remember(id, h.bits);
        return Ok(());
    }
    let known = st().lock().unwrap().headers.get(&h.prev).copied();
    let parent_bits = match known {
        Some(b) => b,
        None => {
            let ask = json!([h.prev.to_hex(), false]);
            let a = ask_once(peer, net, &[("getblockheader".into(), ask.clone())])?;
            check(p, "getblockheader", &ask, &a[0])?;
            let r = a[0]["r"].as_str().ok_or("no header below")?;
            let pr = hex::decode(r).map_err(|_| "not hex")?;
            let ph: [u8; 80] = pr.get(..80).and_then(|x| x.try_into().ok()).ok_or("too short")?;
            let b = Header::parse(&ph).bits;
            remember(h.prev, b);
            b
        }
    };
    if arcade_chain::params::too_easy(p, h.bits, parent_bits) {
        return Err("its difficulty fell more than 4x in one block".into());
    }
    remember(id, h.bits);
    Ok(())
}

/// Die Hoehe eines Blocks aus seiner Coinbase (BIP34: der erste Push ihrer scriptSig), nur ab der BIP34-Hoehe der
/// Chain und bei Version >= 2 (davor steht dort, was der Miner wollte)
pub(crate) fn coinbase_height(p: &ChainParams, b: &Block) -> Option<u32> {
    let s = &b.txs.first()?.inputs.first()?.script_sig;
    let n = *s.first()? as usize;
    if !(1..=4).contains(&n) || s.len() < 1 + n {
        return None;
    }
    let mut v = [0u8; 4];
    v[..n].copy_from_slice(&s[1..1 + n]);
    let height = u32::from_le_bytes(v);
    let bip34 = p.block_rules.map(|r| r.bip34_height).unwrap_or(u32::MAX);
    (b.header.version >= 2 && height >= bip34).then_some(height)
}

/// Gepruefte Koepfe mit Hoehe merken (je Chain hoechstens CHAIN_HDRS_KEEP, sonst neu)
fn remember_hdrs(net: &str, list: &[(Hash256, u32, Header)]) {
    let mut g = st().lock().unwrap();
    let m = g.chain_hdrs.entry(net.to_string()).or_default();
    if m.len() + list.len() > CHAIN_HDRS_KEEP {
        m.clear();
    }
    for (id, height, h) in list {
        m.insert(*id, (*height, *h));
    }
}

/// (bits, time) der Koepfe von `top` (Hoehe top_h) abwaerts bis zur Hoehe `down`, Kopf fuer Kopf ueber `prev` verkettet.
/// Was nicht gemerkt ist, kommt beim selben Teiler: getblockhash fuer die Hoehen (sein Wort), dann die Koepfe roh
/// (Hash = gefragt, Arbeit geprueft) und an `top` angekettet - so zaehlt sein Wort fuer die Hoehe nicht.
fn chain_back(peer: &str, net: &str, p: &'static ChainParams, top: Hash256, top_h: u32, down: u32) -> Result<HashMap<u32, (u32, u32)>, String> {
    let mut out = HashMap::new();
    let (mut cur, mut height) = (top, top_h);
    loop {
        let known = st().lock().unwrap().chain_hdrs.get(net).and_then(|m| m.get(&cur).copied());
        if let Some((kh, h)) = known {
            if kh != height {
                return Err(format!("block {} stands at {kh}, not at {height}", cur.to_hex()));
            }
            out.insert(height, (h.bits, h.time));
            if height <= down || height == 0 {
                return Ok(out);
            }
            cur = h.prev;
            height -= 1;
            continue;
        }
        let lo = height.saturating_sub(BACK_BATCH - 1).max(down);
        let a = ask_once(peer, net, &(lo..=height).map(|x| ("getblockhash".to_string(), json!([x]))).collect::<Vec<_>>())?;
        let ids: Vec<Hash256> = a.iter().map(|x| x["r"].as_str().and_then(|s| Hash256::from_hex(s).ok()).ok_or("bad block hash")).collect::<Result<_, _>>()?;
        if ids.last() != Some(&cur) {
            return Err(format!("the sharer's block at {height} is not the one below the block asked for"));
        }
        let calls: Vec<(String, Value)> = ids.iter().map(|id| ("getblockheader".to_string(), json!([id.to_hex(), false]))).collect();
        let a = ask_once(peer, net, &calls)?;
        let mut got = Vec::with_capacity(ids.len());
        for (i, ((m, params), ans)) in calls.iter().zip(&a).enumerate() {
            check(p, m, params, ans).map_err(|e| format!("header {}: {e}", lo + i as u32))?;
            let raw = ans["r"].as_str().and_then(|s| hex::decode(s).ok()).ok_or("header is not hex")?;
            let h = Header::parse(raw.get(..80).and_then(|x| x.try_into().ok()).ok_or("header too short")?);
            if i > 0 && h.prev != ids[i - 1] {
                return Err(format!("header {} does not build on {}", lo + i as u32, lo + i as u32 - 1));
            }
            got.push((ids[i], lo + i as u32, h));
        }
        remember_hdrs(net, &got);
    }
}

/// Die genaue Schwierigkeit eines geliehenen Blocks oder Kopfes (arcade_chain::retarget: Neuberechnung alle 2016 Bloecke,
/// Testnetz-Regel mit der Suche nach dem letzten normalen Block, BIP94). Die Hoehe kommt aus der Coinbase (BIP34) oder
/// aus dem gemerkten Kopf darunter; ohne Hoehe (vor BIP34, ein Kopf ueber einem unbekannten) bleibt die 4x-Regel.
fn exact_difficulty(peer: &str, net: &str, p: &'static ChainParams, raw: &[u8], h: &Header) -> Result<(), String> {
    let Some(r) = arcade_chain::retarget::rule(p) else { return Ok(()) };
    let height = if raw.len() > 80 {
        Block::parse_with(raw, &p.format).ok().and_then(|b| coinbase_height(p, &b))
    } else {
        st().lock().unwrap().chain_hdrs.get(net).and_then(|m| m.get(&h.prev)).map(|(ph, _)| ph + 1)
    };
    let Some(height) = height.filter(|x| *x > 0) else { return Ok(()) };
    let parent = height - 1;
    // was die Regel braucht: an einer Periodengrenze den ersten Block der Periode davor (Litecoin: einen mehr), im
    // Testnetz bis zum Anfang der Periode (die Suche nach dem letzten normalen Block), sonst nur den Kopf darunter
    let down = if height % r.interval == 0 {
        height.saturating_sub(r.interval + 1)
    } else if r.min_difficulty {
        parent - parent % r.interval
    } else {
        parent
    };
    let have = chain_back(peer, net, p, h.prev, parent, down)?;
    arcade_chain::retarget::check(p, height, h.bits, h.time, &|x| have.get(&x).copied())?;
    remember_hdrs(net, &[(p.block_id(h), height, *h)]);
    Ok(())
}

/// Alle Teiler einer Chain gleichzeitig dasselbe fragen (hoechstens 8): die Antworten, die kamen
fn ask_all(net: &str, m: &str, params: Value) -> Vec<Value> {
    if st().lock().unwrap().borrow.get(net) != Some(&true) {
        return Vec::new();
    }
    ask_each(net, sharers(net), m, params).into_iter().map(|(_, a)| a).collect()
}

fn ask_each(net: &str, peers: Vec<String>, m: &str, params: Value) -> Vec<(String, Value)> {
    let calls = vec![(m.to_string(), params)];
    let threads: Vec<_> = peers.into_iter().take(8).map(|peer| {
        let (net, calls) = (net.to_string(), calls.clone());
        std::thread::spawn(move || ask_once(&peer, &net, &calls).ok().and_then(|a| a.into_iter().next()).map(|a| (peer, a)))
    }).collect();
    threads.into_iter().filter_map(|t| t.join().ok().flatten()).collect()
}

/// Welchen Block die Teiler an einer Hoehe nennen (chainwatch.rs: womit der Swap-Waechter anfaengt)
pub fn hashes_at(net: &str, height: u32) -> Vec<String> {
    ask_all(net, "getblockhash", json!([height])).iter().filter_map(|a| a["r"].as_str().map(|s| s.to_ascii_lowercase())).collect()
}

/// Eine signierte Transaktion an ALLE Teiler zugleich geben (ein einzelner koennte sie annehmen und liegen lassen). Gut,
/// sobald einer genau diese Transaktion nennt oder sie schon hat - die anderen bekommen sie im Hintergrund weiter, gewartet
/// wird auf sie nicht (Website-Plan 2026-12-26, PFG2). Auch wenn das Netz ruht: sonst haenge eine Swap-Rueckzahlung.
pub fn send_all(net: &str, hexs: &str) -> Result<String, String> {
    let l = lendable().iter().find(|l| l.net == net).ok_or("unknown chain")?;
    let raw = hex::decode(hexs).map_err(|_| "not a transaction")?;
    let t = Tx::parse_with(&raw, &l.params.format).map_err(|_| "transaction unreadable")?;
    let want = t.txid.to_hex();
    if !is_on(net) {
        return Err(format!("borrowing {} is off (Admin: Chains)", l.name));
    }
    let peers: Vec<String> = sharers(net).into_iter().take(8).collect();
    if peers.is_empty() {
        return Err(format!("no linked arcade shares {} right now. Nothing was sent.", l.name));
    }
    let calls = vec![("sendrawtransaction".to_string(), json!([hexs]))];
    let (tx, rx) = mpsc::channel();
    for peer in peers {
        let (net, calls, tx) = (net.to_string(), calls.clone(), tx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(ask_once(&peer, &net, &calls).map(|a| a.into_iter().next().unwrap_or(Value::Null)));
        });
    }
    drop(tx);
    first_yes(&rx, &want).map_err(|e| if e.is_empty() { format!("No arcade sharing {} answered. {}", l.name, crate::wallets::UNHEARD) } else { e })?;
    crate::lent::sent(net, &t);
    Ok(want)
}

/// Die erste Zusage zaehlt; abgelehnt ist erst, wenn alle geantwortet haben (jeder haelt seine eigene Frist). Err("") heisst:
/// niemand hat geantwortet, oder nicht alle und keiner klar - dann weiss niemand, ob sie hinausging
fn first_yes(rx: &mpsc::Receiver<Result<Value, String>>, want: &str) -> Result<(), String> {
    let (mut said, mut silent) = (Vec::new(), false);
    while let Ok(a) = rx.recv() {
        match a {
            Ok(a) if a.is_object() => said.push(a),
            _ => silent = true,
        }
        if sent(&said, want).is_ok() {
            return Ok(());
        }
    }
    match sent(&said, want) {
        Err(why) if !silent && !why.is_empty() => Err(why),
        Err(why) if !why.is_empty() => Err(format!("{why} – and not every arcade answered. {}", crate::wallets::UNHEARD)),
        _ => Err(String::new()),
    }
}

/// Hat eine der Antworten genau diese Transaktion genommen? Sonst der Grund: der, den die meisten nennen
fn sent(answers: &[Value], want: &str) -> Result<String, String> {
    let mut why: Vec<(usize, String)> = Vec::new();
    for a in answers {
        if a["r"].as_str().is_some_and(|r| r.eq_ignore_ascii_case(want)) {
            return Ok(want.to_string());
        }
        if !a["e"].is_null() {
            let e = a["e"]["message"].as_str().or(a["e"].as_str()).map(String::from).unwrap_or_else(|| a["e"].to_string());
            if e.contains("already in") || e.contains("already-in-mempool") || e.contains("already known") {
                return Ok(want.to_string());
            }
            match why.iter_mut().find(|w| w.1 == e) {
                Some(w) => w.0 += 1,
                None => why.push((1, e)),
            }
        }
    }
    let most = why.iter().map(|w| w.0).max().unwrap_or(0);
    Err(why.into_iter().find(|w| w.0 == most).map(|w| w.1).unwrap_or_default())
}

/// Ein Fork von ein paar Bloecken ist kein Widerspruch: so weit unter der Spitze wird verglichen, und nach so langer Zeit
/// noch einmal, bevor eine Abweichung zaehlt
const TIPS_BELOW: u64 = 6;
const TIPS_AGAIN: Duration = Duration::from_secs(20);

/// Alle TIPS_EVERY, nur fuer geliehene Chains mit mindestens zwei Teilern: alle nach dem Block an derselben Hoehe
/// fragen und vergleichen. Wer der Mehrheit widerspricht, ist fuer diese Chain draussen; ohne Mehrheit ruht sie.
pub fn tips_loop() {
    loop {
        std::thread::sleep(TIPS_EVERY);
        for net in WANTED.iter().filter(|n| is_on(n)) {
            let mut seen = tips_of(net);
            if seen.as_ref().is_some_and(|(_, by)| by.values().collect::<BTreeSet<_>>().len() > 1) {
                std::thread::sleep(TIPS_AGAIN);
                seen = tips_of(net);
            }
            // weniger als zwei Antworten: nichts zu vergleichen, was vorher galt, gilt weiter
            match seen {
                Some((height, by)) => judge(net, height, &by),
                None => {
                    st().lock().unwrap().tips.remove(*net);
                }
            }
        }
    }
}

/// (Hoehe, Teiler -> sein Block dort), wenn mindestens zwei antworten. Die mittlere Hoehe: ein Teiler, der eine viel zu
/// kleine nennt, zieht den Vergleich nicht dorthin, wo alle gleich sind.
fn tips_of(net: &str) -> Option<(u64, BTreeMap<String, String>)> {
    let peers = sharers_all(net);
    let heights = {
        let g = st().lock().unwrap();
        peers.iter().filter_map(|p| g.offers.get(p)?.get(net)?["h"].as_u64()).collect()
    };
    let height = middle(heights).filter(|h| peers.len() >= 2 && *h > TIPS_BELOW)? - TIPS_BELOW;
    let by: BTreeMap<String, String> = ask_each(net, peers, "getblockhash", json!([height])).into_iter()
        .filter_map(|(p, a)| Some((p, vote("getblockhash", &a)?))).collect();
    (by.len() >= 2).then_some((height, by))
}

/// Der Block der Mehrheit. Wer schon draussen ist, stimmt nicht mit, solange andere antworten; sonst zaehlen zwei gleiche.
fn winner(by: &BTreeMap<String, String>, out: &HashSet<String>) -> Option<String> {
    let mut votes: Vec<&String> = by.iter().filter(|(p, _)| !out.contains(*p)).map(|(_, h)| h).collect();
    let need = if votes.is_empty() { 2 } else { 1 };
    if votes.is_empty() {
        votes = by.values().collect();
    }
    votes.iter().find(|h| {
        let n = votes.iter().filter(|x| x == h).count();
        n >= need && 2 * n > votes.len()
    }).map(|h| h.to_string())
}

fn judge(net: &str, height: u64, by: &BTreeMap<String, String>) {
    let mut g = st().lock().unwrap();
    let out = g.out.entry(net.to_string()).or_default();
    let win = winner(by, out);
    let before = out.clone();
    if let Some(w) = &win {
        for (p, h) in by {
            if h == w {
                out.remove(p);
            } else {
                out.insert(p.clone());
            }
        }
    }
    let changed = *out != before;
    let now_out: Vec<String> = out.iter().map(|p| p[..16.min(p.len())].to_string()).collect();
    let rested = if win.is_some() { g.paused.remove(net) } else { !g.paused.insert(net.to_string()) };
    let short: BTreeMap<&str, &String> = by.iter().map(|(p, h)| (&p[..16.min(p.len())], h)).collect();
    if win.is_none() && !rested {
        crate::log(&format!("leihen: Teiler von {net} sind sich bei Hoehe {height} nicht einig, keine Mehrheit, das Netz ruht: {short:?}"));
    } else if win.is_some() && rested {
        crate::log(&format!("leihen: Teiler von {net} haben wieder eine Mehrheit bei Hoehe {height}"));
    }
    if changed {
        crate::log(&format!("leihen: {net} Hoehe {height}: gegen die Mehrheit {now_out:?} ({short:?})"));
    }
    let agree = by.values().collect::<BTreeSet<_>>().len() == 1;
    g.tips.insert(net.to_string(), json!({"height": height, "agree": agree, "majority": win.is_some(), "hashes": short, "at": crate::now()}));
}

/// Fuer die Admin-Oberflaeche: immer die Netze in WANTED, in dieser Reihenfolge (Nutzer 2026-12-22: "Der Rest kann komplett
/// ignoriert werden"), ausser denen, die hier selbst laufen.
pub fn status() -> Value {
    let known: Vec<(&Lendable, Vec<String>, Option<(String, String)>)> = WANTED
        .iter()
        .filter_map(|n| lendable().iter().find(|l| l.net == *n))
        .map(|l| (l, sharers(l.net), payee(l.net)))
        .collect();
    // vor der Sperre: arc.rs fragt beim Folgen selbst ueber diese Datei
    let arc = crate::arc::status();
    let own = crate::share::own_nets();
    let g = st().lock().unwrap();
    let list = |net: &str, peers: &[String]| -> Vec<Value> {
        peers.iter().take(8).map(|p| json!({"peer": &p[..16.min(p.len())], "height": g.offers.get(p).and_then(|o| o.get(net)).map(|o| o["h"].clone()),
            "rtt_ms": g.rtt.get(p), "failures": g.failures.get(p).copied().unwrap_or(0)})).collect()
    };
    // Chains, die hier selbst laufen, nicht (Nutzer 2026-12-01: "alle Chains, die das Arcade-Netzwerk anbietet, ausser die,
    // die wir eh selber laufen haben, dynamisch")
    let chains: Vec<Value> = known
        .iter()
        .filter(|(l, _, _)| !own.iter().any(|o| o == l.net))
        .map(|(l, peers, pay)| {
            json!({"net": l.net, "name": l.name, "checkable": true, "borrow": g.borrow.get(l.net).copied().unwrap_or(false),
                   "sharers": list(l.net, peers), "mempool": g.pool.get(l.net).map_or(0, |p| p.txs.len()), "sharers_agree": g.tips.get(l.net),
                   "want_sharers": MIN_SHARERS, "paused": g.paused.contains(l.net), "excluded": g.out.get(l.net).map_or(0, |o| o.iter().filter(|p| g.offers.contains_key(*p)).count()),
                   "sharer_paid_at": pay.as_ref().map(|(p, a)| json!({"peer": &p[..16.min(p.len())], "address": a})),
                   "arc": if l.net == crate::arc::NET { arc.clone() } else { Value::Null }})
        })
        .collect();
    json!({"chains": chains, "asked": g.asked, "wrong_answers": g.refused, "pushed_unreadable": g.pushed_bad})
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Zwei Tests stellen Teiler von DigiByte: sie laufen nacheinander
    static DGB: Mutex<()> = Mutex::new(());

    fn fixture(name: &str) -> String {
        std::fs::read_to_string(format!("{}/src/testdata/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap().trim().to_string()
    }
    fn p(net: &str) -> &'static ChainParams {
        lendable().iter().find(|l| l.net == net).unwrap().params
    }
    fn flip(hex_s: &str, at: usize) -> String {
        let mut b = hex::decode(hex_s).unwrap();
        b[at] ^= 1;
        hex::encode(b)
    }

    /// Wer einen Coin wartend ausgibt, zaehlt nur ueber Teiler, die gerade verbunden sind und die Kette teilen
    #[test]
    fn a_waiting_spend_counts_the_linked_sharers_that_report_it() {
        let mut raw = vec![1u8, 0, 0, 0, 1];
        raw.extend([7u8; 32]);
        raw.extend([3, 0, 0, 0, 0, 255, 255, 255, 255, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0x51, 0, 0, 0, 0]);
        let t = Tx::parse(&raw).unwrap();
        let from = Hash256([7; 32]);
        {
            let mut g = st().lock().unwrap();
            let pool = g.pool.entry("xpool".into()).or_default();
            for p in ["pa", "pb", "pc"] {
                pool.put(&t, &raw, p);
            }
            for (p, n) in [("pa", "xpool"), ("pb", "xpool"), ("pd", "xpool"), ("pc", "other")] {
                g.offers.insert(p.into(), json!({n: {"h": 1}}).as_object().unwrap().clone());
            }
        }
        assert_eq!((pool_spends("xpool", &from, 3), pool_spends("xpool", &from, 2), pool_spends("ypool", &from, 3)), (2, 0, 0));
        on_gone("pa", &json!({"net": "xpool", "ids": [t.txid.to_hex()]}));
        assert_eq!(pool_spends("xpool", &from, 3), 1);
        for p in ["pb", "pc"] {
            on_gone(p, &json!({"net": "xpool", "ids": [t.txid.to_hex()]}));
        }
        assert_eq!(pool_spends("xpool", &from, 3), 0);
        let mut g = st().lock().unwrap();
        for p in ["pa", "pb", "pc", "pd"] {
            g.offers.remove(p);
        }
        g.pool.remove("xpool");
    }

    /// B2: Geld auf dem Weg wird genannt, sobald zwei verbundene Teiler es melden, und nur, solange es niemand weiter ausgibt
    #[test]
    fn money_on_its_way_is_named_by_two_linked_sharers() {
        let mk = |from: u8, script: &[u8]| {
            let mut raw = vec![1u8, 0, 0, 0, 1];
            raw.extend([from; 32]);
            raw.extend([0, 0, 0, 0, 0, 255, 255, 255, 255, 2, 9, 0, 0, 0, 0, 0, 0, 0, script.len() as u8]);
            raw.extend(script);
            raw.extend([5, 0, 0, 0, 0, 0, 0, 0, 1, 0x52, 0, 0, 0, 0]);
            (Tx::parse(&raw).unwrap(), raw)
        };
        let ((a, raw_a), (b, raw_b)) = (mk(1, &[0x51]), mk(2, &[0x51]));
        let _alone = DGB.lock().unwrap_or_else(|e| e.into_inner());
        let mut g = st().lock().unwrap();
        let pool = g.pool.entry("dgb".into()).or_default();
        for p in ["qa", "qb"] {
            pool.put(&a, &raw_a, p);
        }
        pool.put(&b, &raw_b, "qa");
        for p in ["qa", "qb"] {
            g.offers.insert(p.into(), json!({"dgb": {"h": 1}}).as_object().unwrap().clone());
        }
        drop(g);
        let at = |n: u32, v: u64| vec![(a.txid.to_hex(), n, v)];
        assert_eq!(pool_pays("dgb", &[&[0x51], &[0x53], &[0x52]], 2), vec![at(0, 9), vec![], at(1, 5)], "only one sharer names the other one");
        assert_eq!(pool_pays("dgb", &[&[0x51]], 1)[0].len(), 2);
        // gibt eine andere wartende Transaktion den Coin schon weiter, ist er nicht mehr unterwegs
        let mut raw = vec![1u8, 0, 0, 0, 1];
        raw.extend(a.txid.0);
        raw.extend([0, 0, 0, 0, 0, 255, 255, 255, 255, 1, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0x54, 0, 0, 0, 0]);
        let c = Tx::parse(&raw).unwrap();
        st().lock().unwrap().pool.get_mut("dgb").unwrap().put(&c, &raw, "qa");
        assert_eq!(pool_pays("dgb", &[&[0x51], &[0x52]], 2), vec![vec![], at(1, 5)]);
        for p in ["qa", "qb"] {
            on_gone(p, &json!({"net": "dgb", "ids": [a.txid.to_hex(), b.txid.to_hex(), c.txid.to_hex()]}));
        }
        assert_eq!(pool_pays("dgb", &[&[0x51], &[0x52]], 1), vec![vec![], vec![]]);
        let mut g = st().lock().unwrap();
        g.pool.remove("dgb");
        for p in ["qa", "qb"] {
            g.offers.remove(p);
        }
    }

    /// G4 + PFG2: eine Zusage reicht, abgelehnt ist erst, wenn alle geantwortet haben, und Schweigen ist keine Absage
    #[test]
    fn one_yes_is_enough_and_silence_is_no_refusal() {
        let ask = |answers: Vec<Result<Value, String>>| {
            let (tx, rx) = mpsc::channel();
            answers.into_iter().for_each(|a| tx.send(a).unwrap());
            drop(tx);
            first_yes(&rx, "AB")
        };
        let e = |m: &str| -> Result<Value, String> { Ok(json!({"e": {"code": -26, "message": m}})) };
        let yes = || -> Result<Value, String> { Ok(json!({"r": "ab"})) };
        assert_eq!(ask(vec![e("dust"), Err("timeout".into()), yes()]), Ok(()));
        assert_eq!(ask(vec![e("txn-already-in-mempool")]), Ok(()));
        assert_eq!(ask(vec![e("odd"), e("dust"), e("dust")]), Err("dust".into()), "what most of them say");
        assert_eq!(ask(vec![Err("timeout".into()), Err("timeout".into())]), Err(String::new()));
        assert_eq!(ask(vec![]), Err(String::new()));
        let half = ask(vec![e("dust"), Err("timeout".into())]).unwrap_err();
        assert!(half.starts_with("dust") && crate::wallets::unsure(&half), "{half}");
        // eine andere Transaktion ist keine Zusage
        assert!(ask(vec![Ok(json!({"r": "cd"}))]).is_err());
    }

    #[test]
    fn the_majority_of_the_sharers_counts() {
        let calls: Vec<(String, Value)> = [4, 5].iter().map(|h| ("getblockhash".to_string(), json!([h]))).collect();
        let (h1, h2, err) = (json!({"r": "ab"}), json!({"r": "cd"}), json!({"e": [-8, "Block height out of range"]}));
        let got = |v: Vec<Vec<&Value>>| majority(&calls, &v.into_iter().map(|a| a.into_iter().cloned().collect()).collect::<Vec<_>>());
        // zwei gegen einen
        assert_eq!(got(vec![vec![&h1, &h1], vec![&h2, &h2], vec![&h1, &h1]]), vec![Some(h1.clone()), Some(h1.clone())]);
        // eins gegen eins, und einer mit Fehler: keine Mehrheit
        assert_eq!(got(vec![vec![&h1, &h1], vec![&h2, &h2]]), vec![None, None]);
        assert_eq!(got(vec![vec![&h1, &h1], vec![&h1, &err]]), vec![Some(h1.clone()), None]);
    }

    #[test]
    fn a_sharer_against_the_majority_is_left_out_and_a_tie_rests() {
        let _alone = DGB.lock().unwrap_or_else(|e| e.into_inner());
        let by = |v: &[(&str, &str)]| -> BTreeMap<String, String> { v.iter().map(|(p, h)| (p.repeat(64), h.to_string())).collect() };
        let offers = |v: &[&str]| v.iter().for_each(|p| on_offer(&p.repeat(64), &json!({"dgb": {"h": 100}})));
        let who = || { let mut v: Vec<String> = sharers("dgb").iter().map(|p| p[..1].to_string()).collect(); v.sort(); v.concat() };
        offers(&["1", "2", "3"]);
        judge("dgb", 90, &by(&[("1", "x"), ("2", "x"), ("3", "y")]));
        assert_eq!(who(), "12");
        assert!(not_paused("dgb", "DigiByte").is_ok());
        // die beiden Guten gehen: der Ausgeschlossene wird davon nicht glaubwuerdig, auch nicht gegen einen neuen
        on_down(&"1".repeat(64));
        on_down(&"2".repeat(64));
        assert_eq!(who(), "");
        offers(&["4"]);
        judge("dgb", 91, &by(&[("3", "y"), ("4", "x")]));
        assert_eq!(who(), "4");
        // stimmt er wieder ueberein, ist er wieder dabei
        judge("dgb", 92, &by(&[("3", "x"), ("4", "x")]));
        assert_eq!(who(), "34");
        // eins gegen eins: das Netz ruht, bis es eine Mehrheit gibt
        judge("dgb", 93, &by(&[("3", "y"), ("4", "x")]));
        assert!(not_paused("dgb", "DigiByte").is_err());
        assert_eq!(status()["chains"].as_array().unwrap().iter().find(|c| c["net"] == "dgb").unwrap()["paused"], true);
        offers(&["5"]);
        judge("dgb", 94, &by(&[("3", "y"), ("4", "x"), ("5", "x")]));
        assert!(not_paused("dgb", "DigiByte").is_ok());
        assert_eq!(who(), "45");
        ["3", "4", "5"].iter().for_each(|p| on_down(&p.repeat(64)));
    }

    #[test]
    fn sent_only_counts_this_transaction() {
        let t = "ab".repeat(32);
        assert!(sent(&[], &t).is_err());
        assert!(sent(&[json!({"r": "cd".repeat(32)})], &t).is_err());
        assert_eq!(sent(&[json!({"e": "bad-txns"})], &t), Err("bad-txns".into()));
        assert_eq!(sent(&[json!({"e": "x"}), json!({"r": t})], &t), Ok(t.clone()));
        assert_eq!(sent(&[json!({"e": {"message": "txn-already-in-mempool"}})], &t), Ok(t.clone()));
    }

    #[test]
    fn real_blocks_pass_forged_fail() {
        for (net, f) in [("test", "peptest-1570000"), ("kot", "kotia-1543000")] {
            let (hash, raw) = (fixture(&format!("{f}.hash")), fixture(&format!("{f}.hex")));
            let ask = json!([hash, 0]);
            assert_eq!(check(p(net), "getblock", &ask, &json!({"r": raw})), Ok(()), "{net}: real block");
            // a changed transaction byte: merkle root no longer matches
            let n = raw.len() / 2;
            assert!(check(p(net), "getblock", &ask, &json!({"r": flip(&raw, n - 10)})).is_err(), "{net}: changed tx");
            // a changed header byte (nonce/time): not the block asked for
            assert!(check(p(net), "getblock", &ask, &json!({"r": flip(&raw, 70)})).is_err(), "{net}: changed header");
            // another block's bytes for this hash
            let other = if net == "test" { fixture("kotia-1543000.hex") } else { fixture("peptest-1570000.hex") };
            assert!(check(p(net), "getblock", &ask, &json!({"r": other})).is_err(), "{net}: other block");
        }
    }

    #[test]
    fn a_lender_must_name_the_txid_of_the_bytes_sent() {
        let (txid, raw) = (fixture("peptest-1570000.tx0"), fixture("peptest-1570000.tx0hex"));
        let send = json!([raw]);
        assert_eq!(check(p("test"), "sendrawtransaction", &send, &json!({"r": txid})), Ok(()));
        assert_eq!(check(p("test"), "sendrawtransaction", &send, &json!({"r": txid.to_uppercase()})), Ok(()));
        assert!(check(p("test"), "sendrawtransaction", &send, &json!({"r": "ab".repeat(32)})).is_err(), "made-up txid");
        assert!(check(p("test"), "sendrawtransaction", &send, &json!({"r": 5})).is_err(), "not text");
        // an error of the lender's node stays an error answer (nothing to check)
        assert_eq!(check(p("test"), "sendrawtransaction", &send, &json!({"e": "bad-txns"})), Ok(()));
    }

    #[test]
    fn only_checkable_forms_are_asked() {
        assert!(allowed("getblock", &json!(["00", 0])).is_ok());
        assert!(allowed("getblock", &json!(["00"])).is_ok());
        assert!(allowed("getblock", &json!(["00", 2])).is_err());
        assert!(allowed("getblockheader", &json!(["00", false])).is_ok());
        assert!(allowed("getblockheader", &json!(["00"])).is_err());
        // nichts aus einem Index des Teilers (Nutzer 2026-12-24)
        for (m, p) in [("arcade_coinscan", json!([{"addresses": ["a"]}])), ("getaddresscoins", json!(["a"])), ("gettxout", json!(["00", 0])),
            ("getrawtransaction", json!(["00", 0])), ("omni_getbalance", json!(["a", 1])), ("ord_held", json!([[]]))] {
            assert!(allowed(m, &p).is_err(), "{m}");
        }
        for wallet in ["getbalance", "sendtoaddress", "dumpprivkey", "signrawtransaction", "listunspent", "stop"] {
            assert!(allowed(wallet, &json!([])).is_err(), "{wallet}");
        }
    }
}

#[cfg(test)]
mod kotia_sweep {
    use super::*;
    /// 20 real staked Kotia blocks from 1,000,001 to now (ours among them): every one passes, signature included
    #[test]
    fn real_kotia_blocks_pass() {
        let p = lendable().iter().find(|l| l.net == "kot").unwrap().params;
        let s = std::fs::read_to_string(format!("{}/src/testdata/kotia-many.txt", env!("CARGO_MANIFEST_DIR"))).unwrap();
        for line in s.lines() {
            let (h, raw) = line.split_once(' ').unwrap();
            assert_eq!(check(p, "getblock", &json!([h, 0]), &json!({"r": raw})), Ok(()), "{h}");
        }
    }
}

#[cfg(test)]
mod difficulty {
    use super::*;

    #[test]
    fn four_fold_drop_is_refused() {
        let main = lendable().iter().find(|l| l.net == "main").unwrap().params;
        let test = lendable().iter().find(|l| l.net == "test").unwrap().params;
        let kot = lendable().iter().find(|l| l.net == "kot").unwrap().params;
        // 256x easier than the block under it: refused on Pepecoin mainnet
        assert!(arcade_chain::params::too_easy(main, 0x1c0404cb, 0x1b0404cb));
        // 2x easier: fine
        assert!(!arcade_chain::params::too_easy(main, 0x1b0808cb, 0x1b0404cb));
        // a test network may drop to its easiest difficulty after a gap
        assert!(!arcade_chain::params::too_easy(test, test.pow_limit_bits, 0x1b0404cb));
        // Kotia (staked, its work is not checked): the rule is off for it
        assert!(!kot.max_easier);
    }

    #[test]
    fn exact_difficulty_holds_for_real_testnet4_headers_and_refuses_a_cheap_one() {
        // tBTC (testnet4) headers 161279..=163356 as chaind keeps them: a period boundary at 163296 (BIP94), then
        // blocks with the minimum-difficulty exception and without
        let p: &'static ChainParams = &arcade_chain::params::BITCOIN_TEST4;
        let from = 161_279u32;
        let text = std::fs::read_to_string(format!("{}/src/testdata/btctest-{from}.hex", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let hs: Vec<Header> = text.lines().map(|l| Header::parse(&hex::decode(l).unwrap()[..].try_into().unwrap())).collect();
        let net = "btctest-unit";
        let all: Vec<(Hash256, u32, Header)> = hs.iter().enumerate().map(|(i, h)| (p.block_id(h), from + i as u32, *h)).collect();
        remember_hdrs(net, &all);
        let (mut min, mut normal) = (0, 0);
        for (i, h) in hs.iter().enumerate().skip(2017) {
            let height = from + i as u32;
            let raw = h.encode();
            exact_difficulty("x", net, p, &raw, h).unwrap_or_else(|e| panic!("{height}: {e}"));
            if h.bits == p.pow_limit_bits { min += 1 } else { normal += 1 }
        }
        assert!(min > 0 && normal > 0, "both kinds checked ({min} minimum, {normal} normal)");
        // a cheap header: minimum difficulty although it comes less than 20 minutes after its parent
        let i = (2018..hs.len()).find(|&i| hs[i].time <= hs[i - 1].time + 1200).unwrap();
        let mut fake = hs[i];
        fake.bits = p.pow_limit_bits;
        let e = exact_difficulty("x", net, p, &fake.encode(), &fake).unwrap_err();
        assert!(e.contains("bad-diffbits"), "{e}");
        st().lock().unwrap().chain_hdrs.remove(net);
    }

    #[test]
    fn link_check_uses_the_header_below() {
        // on Pepecoin mainnet (on test networks the arcades' rule lets every block down to the easiest difficulty pass)
        let p = lendable().iter().find(|l| l.net == "main").unwrap().params;
        let raw = std::fs::read_to_string(format!("{}/src/testdata/peptest-1570000.hex", env!("CARGO_MANIFEST_DIR"))).unwrap();
        let raw = raw.trim();
        let h = Header::parse(&hex::decode(raw).unwrap()[..80].try_into().unwrap());
        // the block under it as hard as Pepecoin mainnet: this block would be far more than 4x easier
        st().lock().unwrap().headers.insert(h.prev, 0x1b0404cb);
        let r = link_ok("x".repeat(64).as_str(), "main", p, raw);
        assert!(r.is_err(), "more than 4x easier: refused");
        st().lock().unwrap().headers.insert(h.prev, h.bits);
        assert!(link_ok("x".repeat(64).as_str(), "main", p, raw).is_ok());
    }
}

/// Wohin der Anteil fuer den Teiler einer geliehenen Chain geht (fees::split_with_sharer): der Teiler, der zuerst
/// gefragt wird und eine fuer diese Chain gueltige Adresse nennt (oder der naechste). None: keiner nennt eine.
pub fn payee(net: &str) -> Option<(String, String)> {
    let order = sharers(net);
    let g = st().lock().unwrap();
    order.into_iter().find_map(|p| {
        let a = g.offers.get(&p)?.get(net)?["p"].as_str()?.to_string();
        crate::fees::valid_address(net, &a).then_some((p, a))
    })
}
