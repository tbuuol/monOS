//! kotfaucet: the Kotia faucet (user 2026-12-22), a process of its own with its own uid, key and address.
//!
//! The web service (monos-admin) only asks: "pay to this address, asked from this network". Amount and locks are
//! decided HERE: 0.1 KOT a claim, then the address AND the network it came from wait 24 hours. Every request carries
//! the time, a salt used once and an HMAC-SHA256 over all of it (key: a file only the two services can read); an old,
//! repeated or changed request is refused. Whoever takes over the web service has that key too, so nothing in a request
//! can raise the amount; what can be lost is what lies in the faucet (at most about 120 KOT).
//!
//! Filling: once per UTC day, at 0:00, when less than 100 KOT are in it, 20 KOT from the stake wallet. kotsign signs
//! that (signer.rs `faucet`: only to the address in its root-owned file, only so much a day); this process never sees
//! the stake wallet's keys. The very first filling comes at the first start.
//!
//! Stored: the locks as HMACs with a secret of this process (no address, no IP), each for 24 hours; the last day filled.
//!
//! The chain is read and transactions are handed over on chaind's share port (127.0.0.1, no cookie).

use crate::wallet::{p2pk, p2pkh, Wallet};
use arcade_chain::hash::sha256;
use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256, OutPoint, Tx, TxIn, TxOut};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const COIN: u64 = 100_000_000;
/// one claim
pub const CLAIM: u64 = COIN / 10;
/// the address and the network wait this long after a claim (seconds)
pub const COOLDOWN: u64 = 86_400;
/// filled when less than this is in it, with this much, once per UTC day
pub const LOW: u64 = 100 * COIN;
pub const FILL: u64 = 20 * COIN;
/// a request older (or newer) than this is refused (seconds)
const FRESH: u64 = 60;
/// 10 satoshis a byte (what Kotia's nodes relay), at least 0.0001 KOT
const FEE_PER_BYTE: u64 = 10;
const MIN_FEE: u64 = 10_000;
/// change below this goes to the fee
const MIN_CHANGE: u64 = 100_000;
/// a staking or mining reward is spent only this deep (user 2026-12-22: "nur coins mit 22 bestaetigungen"; Kotia's rule
/// is 20 blocks on top)
const REWARD_DEPTH: u64 = 22;
/// inputs of one payment at most
const MAX_INPUTS: usize = 50;
const MAX_LINE: u64 = 4096;
/// how far back a stake wallet coin for the filling is looked for (blocks past the maturity)
const COIN_SEARCH: u32 = 3000;

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// HMAC-SHA256 (RFC 2104)
pub fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        k[..32].copy_from_slice(&sha256(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut a: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    a.extend_from_slice(msg);
    let mut b: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    b.extend_from_slice(&sha256(&a));
    sha256(&b)
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// What the HMAC of a request covers; the web service builds the same text (admin faucet.rs)
pub fn signed_text(op: &str, to: &str, net: &str, time: u64, salt: &str) -> String {
    format!("kotfaucet 1\n{op}\n{to}\n{net}\n{time}\n{salt}")
}

/// Why a transaction was not taken: refused by the node (it is nowhere), or no answer (it may be out)
#[derive(Debug)]
pub enum SendErr {
    Refused(String),
    Unknown(String),
}

/// What the faucet needs of the chain and of kotsign (the tests put their own here)
pub trait Net: Send + Sync {
    /// the coins of an address: (txid, vout, confirmations, a reward); spent in the mempool = not listed, unconfirmed = 0
    fn coins(&self, address: &str) -> Result<Vec<(Hash256, u32, u64, bool)>, String>;
    /// a transaction by its txid
    fn tx(&self, id: &Hash256) -> Result<Vec<u8>, String>;
    fn send(&self, raw: &[u8]) -> Result<(), SendErr>;
    /// a payment of `amount` from the stake wallet to the faucet, signed by kotsign
    fn fill(&self, amount: u64) -> Result<Vec<u8>, String>;
}

/// The files of the state folder, written whole and renamed
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let e = |x: std::io::Error| format!("{}: {x}", path.display());
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(e)?;
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(e)?;
    std::fs::rename(&tmp, path).map_err(e)
}

fn random32() -> Result<[u8; 32], String> {
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("/dev/urandom: {e}"))?;
    Ok(b)
}

struct State {
    /// HMAC of an address or a network -> when it claimed
    locks: HashMap<String, u64>,
    /// salts of the last minutes -> their time
    salts: HashMap<String, u64>,
    /// our own transactions of this run (their change may be spent before the next block)
    own: HashMap<Hash256, Vec<u8>>,
    /// the UTC day (days since 1970) the filling was last looked at
    day: u64,
    /// a signed filling the node has not taken yet (no answer)
    pending: Option<Vec<u8>>,
    /// the balance shown, and when it was read
    seen: Option<(u64, u64)>,
}

pub struct Faucet {
    p: &'static ChainParams,
    w: Wallet,
    pub address: String,
    script: Vec<u8>,
    web_key: Vec<u8>,
    /// for the locks
    secret: [u8; 32],
    dir: PathBuf,
    net: Box<dyn Net>,
    st: Mutex<State>,
}

impl Faucet {
    pub fn new(p: &'static ChainParams, w: Wallet, web_key: Vec<u8>, dir: PathBuf, net: Box<dyn Net>) -> Result<Faucet, String> {
        if web_key.len() < 32 {
            return Err("the web key is shorter than 32 bytes".into());
        }
        let script = w.change_script();
        let address = chaind_core::addr::address_of(p, &script).ok_or("no address")?.1;
        let sf = dir.join("lock-secret");
        let secret = match std::fs::read_to_string(&sf) {
            Ok(s) => unhex(s.trim()).and_then(|v| v.try_into().ok()).ok_or("lock-secret is damaged")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let s = random32()?;
                write_file(&sf, &hexs(&s))?;
                s
            }
            Err(e) => return Err(format!("{}: {e}", sf.display())),
        };
        // a damaged lock file must not open the faucet: then it does not start
        let locks = match std::fs::read_to_string(dir.join("locks.json")) {
            Ok(s) => serde_json::from_str(&s).map_err(|e| format!("locks.json: {e}"))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(format!("locks.json: {e}")),
        };
        let day = match std::fs::read_to_string(dir.join("filled")) {
            Ok(s) => s.trim().parse().map_err(|_| "filled is damaged")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(format!("filled: {e}")),
        };
        let pending = std::fs::read_to_string(dir.join("fill-pending")).ok().and_then(|s| unhex(s.trim()));
        let st = State { locks, salts: HashMap::new(), own: HashMap::new(), day, pending, seen: None };
        Ok(Faucet { p, w, address, script, web_key, secret, dir, net, st: Mutex::new(st) })
    }

    fn lock_id(&self, kind: &str, v: &str) -> String {
        hexs(&hmac(&self.secret, format!("{kind}\n{v}").as_bytes())[..16])
    }

    fn save_locks(&self, st: &State) -> Result<(), String> {
        write_file(&self.dir.join("locks.json"), &serde_json::to_string(&st.locks).map_err(|e| e.to_string())?)
    }

    /// Locks older than 24 hours are deleted (called every half minute)
    pub fn tidy(&self, t: u64) {
        let mut st = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let n = st.locks.len();
        st.locks.retain(|_, at| t < *at + COOLDOWN);
        if st.locks.len() != n {
            if let Err(e) = self.save_locks(&st) {
                eprintln!("kotfaucet: {e}");
            }
        }
        st.salts.retain(|_, at| t <= *at + 2 * FRESH);
    }

    /// The coins it can pay with now, whole transactions checked against their txid: (outpoint, value). Unconfirmed ones
    /// only from its own transactions; staking and mining rewards only once they are REWARD_DEPTH deep.
    fn coins(&self, st: &State) -> Result<Vec<(OutPoint, u64)>, String> {
        let mut l = self.net.coins(&self.address)?;
        l.retain(|c| if c.3 { c.2 >= REWARD_DEPTH } else { c.2 > 0 || st.own.contains_key(&c.0) });
        // confirmed first, the deepest first
        l.sort_by(|a, b| b.2.cmp(&a.2).then(a.0 .0.cmp(&b.0 .0)).then(a.1.cmp(&b.1)));
        let mut out = Vec::new();
        for (txid, vout, _, _) in l {
            let raw = match st.own.get(&txid) {
                Some(r) => r.clone(),
                None => self.net.tx(&txid)?,
            };
            let t = Tx::parse_with(&raw, &self.p.format).map_err(|e| e.to_string())?;
            let o = t.outputs.get(vout as usize).ok_or("no such output")?;
            if t.txid != txid || o.script_pubkey != self.script {
                return Err("the node's coin does not match its transaction".into());
            }
            out.push((OutPoint { txid, vout }, o.value));
        }
        Ok(out)
    }

    fn balance(&self, st: &mut State, t: u64) -> Result<u64, String> {
        if let Some((b, at)) = st.seen {
            if t >= at && t < at + 10 {
                return Ok(b);
            }
        }
        let b = self.coins(st)?.iter().map(|c| c.1).sum();
        st.seen = Some((b, t));
        Ok(b)
    }

    /// The signed payment of one claim to `script`
    fn payment(&self, st: &State, script: &[u8], t: u64) -> Result<Vec<u8>, String> {
        let mut inputs = Vec::new();
        let mut total = 0;
        let mut fee = 0;
        for (op, v) in self.coins(st)?.into_iter().take(MAX_INPUTS) {
            inputs.push(TxIn { prevout: op, script_sig: Vec::new(), sequence: u32::MAX, witness: Vec::new() });
            total += v;
            fee = ((14 + 150 * inputs.len() as u64 + 2 * 34) * FEE_PER_BYTE).max(MIN_FEE);
            if total >= CLAIM + fee {
                break;
            }
        }
        if inputs.is_empty() || total < CLAIM + fee {
            return Err("empty".into());
        }
        let change = total - CLAIM - fee;
        let mut outputs = vec![TxOut { value: CLAIM, script_pubkey: script.to_vec() }];
        if change >= MIN_CHANGE {
            outputs.push(TxOut { value: change, script_pubkey: self.script.clone() });
        }
        let scripts = vec![self.script.clone(); inputs.len()];
        let mut tx = Tx { version: 1, time: Some(t as u32), inputs, outputs, lock_time: 0, txid: Hash256::ZERO, raw: Vec::new(), hogex: false };
        self.w.sign_legacy(&mut tx, &scripts)?;
        Ok(tx.encode_legacy())
    }

    fn check(&self, st: &mut State, req: &Value, t: u64) -> Result<(String, String, String), String> {
        let s = |k: &str| req.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let (op, to, net, salt) = (s("op"), s("to"), s("net"), s("salt"));
        let time = req.get("time").and_then(Value::as_u64).unwrap_or(0);
        let mac = unhex(&s("mac")).unwrap_or_default();
        if !same(&mac, &hmac(&self.web_key, signed_text(&op, &to, &net, time, &salt).as_bytes())) {
            return Err("wrong signature".into());
        }
        if time.abs_diff(t) > FRESH {
            return Err("request too old".into());
        }
        if salt.len() < 32 || st.salts.insert(salt, time).is_some() {
            return Err("salt missing or used before".into());
        }
        Ok((op, to, net))
    }

    /// One request -> the answer. Errors: `code` for the web page ("cooldown", "empty", "address", "chain", "refused").
    pub fn answer(&self, req: &Value, t: u64) -> Value {
        let fail = |code: &str, m: String| json!({"code": code, "error": m});
        let mut guard = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        let (op, to, net) = match self.check(st, req, t) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("kotfaucet: request refused: {e}");
                return fail("refused", e);
            }
        };
        // one spelling per owner: the lock is on the P2PKH script, not on the text
        let script = chaind_core::addr::script_of(self.p, &to).filter(|s| s.len() == 25 && s[0] == 0x76 && *s != self.script);
        let Some(script) = script else { return fail("address", "not a Kotia address the faucet pays to".into()) };
        if net.is_empty() {
            return fail("refused", "no network".into());
        }
        let ids = [self.lock_id("address", &hexs(&script)), self.lock_id("net", &net)];
        let until = ids.iter().filter_map(|i| st.locks.get(i)).map(|at| at + COOLDOWN).filter(|u| *u > t).max();
        match op.as_str() {
            "status" => {
                let balance = self.balance(st, t);
                json!({"address": self.address, "balance": balance.as_ref().ok(), "claim": CLAIM, "low": LOW, "fill": FILL,
                    "next_fill": (t / COOLDOWN + 1) * COOLDOWN, "wait_until": until, "now": t})
            }
            "claim" => {
                if let Some(u) = until {
                    let mut v = fail("cooldown", "claimed less than 24 hours ago".into());
                    v["wait_until"] = json!(u);
                    return v;
                }
                let raw = match self.payment(st, &script, t) {
                    Ok(r) => r,
                    Err(e) if e == "empty" => return fail("empty", "the faucet is empty".into()),
                    Err(e) => {
                        eprintln!("kotfaucet: no payment: {e}");
                        return fail("chain", "the Kotia node does not answer right now".into());
                    }
                };
                let txid = match Tx::parse_with(&raw, &self.p.format) {
                    Ok(x) => x.txid,
                    Err(e) => return fail("chain", e.to_string()),
                };
                // the lock is on disk before the money leaves
                for i in &ids {
                    st.locks.insert(i.clone(), t);
                }
                let undo = |st: &mut State| {
                    for i in &ids {
                        st.locks.remove(i);
                    }
                    if let Err(e) = self.save_locks(st) {
                        eprintln!("kotfaucet: {e}");
                    }
                };
                if let Err(e) = self.save_locks(st) {
                    undo(st);
                    eprintln!("kotfaucet: {e}");
                    return fail("chain", "the faucet cannot write its state".into());
                }
                match self.net.send(&raw) {
                    Ok(()) => {
                        st.own.insert(txid, raw);
                        st.seen = None;
                        eprintln!("kotfaucet: paid {} KOT, {}", CLAIM as f64 / COIN as f64, txid.to_hex());
                        json!({"txid": txid.to_hex(), "amount": CLAIM, "wait_until": t + COOLDOWN})
                    }
                    Err(SendErr::Refused(e)) => {
                        undo(st);
                        eprintln!("kotfaucet: the node refused a payment: {e}");
                        fail("chain", "the Kotia node did not take the payment, nothing was paid".into())
                    }
                    Err(SendErr::Unknown(e)) => {
                        // it may be out: the lock stays, so it is never paid twice
                        eprintln!("kotfaucet: no answer to a payment ({}): {e}", txid.to_hex());
                        let mut v = fail("chain", "no answer from the Kotia node; the payment may be on its way".into());
                        v["wait_until"] = json!(t + COOLDOWN);
                        v
                    }
                }
            }
            _ => fail("refused", "unknown op (only status and claim)".into()),
        }
    }

    /// Called every half minute: the day's filling, when it is due. A day is done once the balance was enough, or the
    /// filling was signed; without node or kotsign it is tried again.
    pub fn fill(&self, t: u64) {
        let day = t / COOLDOWN;
        let mut guard = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        let pf = self.dir.join("fill-pending");
        if st.pending.is_none() {
            if st.day >= day {
                return;
            }
            st.seen = None;
            let b = match self.balance(st, t) {
                Ok(b) => b,
                Err(e) => return eprintln!("kotfaucet: filling waits: {e}"),
            };
            if b < LOW {
                let raw = match self.net.fill(FILL) {
                    Ok(r) => r,
                    Err(e) => return eprintln!("kotfaucet: filling waits: {e}"),
                };
                // kept before it goes out: kotsign signs only one a day
                if let Err(e) = write_file(&pf, &hexs(&raw)) {
                    eprintln!("kotfaucet: {e}");
                }
                st.pending = Some(raw);
            }
            if let Err(e) = write_file(&self.dir.join("filled"), &day.to_string()) {
                eprintln!("kotfaucet: {e}");
            }
            st.day = day;
            if st.pending.is_none() {
                return eprintln!("kotfaucet: {} KOT in it, no filling today", b as f64 / COIN as f64);
            }
        }
        let raw = st.pending.clone().unwrap_or_default();
        match self.net.send(&raw) {
            Err(SendErr::Unknown(e)) => return eprintln!("kotfaucet: filling not handed over yet: {e}"),
            Err(SendErr::Refused(e)) => eprintln!("kotfaucet: the node refused the filling: {e}"),
            Ok(()) => {
                if let Ok(x) = Tx::parse_with(&raw, &self.p.format) {
                    eprintln!("kotfaucet: filled with {} KOT, {}", FILL as f64 / COIN as f64, x.txid.to_hex());
                    // our own stake wallet's payment: may be spent at once
                    st.own.insert(x.txid, raw);
                }
            }
        }
        st.pending = None;
        st.seen = None;
        let _ = std::fs::remove_file(&pf);
    }

    fn one(&self, s: UnixStream) {
        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
        let mut line = String::new();
        if BufReader::new((&s).take(MAX_LINE)).read_line(&mut line).is_err() {
            return;
        }
        let a = match serde_json::from_str(&line) {
            Ok(v) => self.answer(&v, now()),
            Err(_) => json!({"code": "refused", "error": "not JSON"}),
        };
        let _ = (&s).write_all(format!("{a}\n").as_bytes());
    }
}

/// chaind's share port and kotsign's socket
pub struct Live {
    p: &'static ChainParams,
    rpc: String,
    signer: crate::signer::Client,
    /// public keys of the stake wallet whose staked coins may fill the faucet
    stake_keys: Vec<Vec<u8>>,
}

enum RpcErr {
    /// the node said no
    Said(String),
    /// no connection, so nothing was asked
    Down(String),
    /// asked, but no answer
    Silent(String),
}

impl RpcErr {
    fn text(self) -> String {
        match self {
            RpcErr::Said(e) | RpcErr::Down(e) | RpcErr::Silent(e) => e,
        }
    }
}

impl Live {
    fn call(&self, m: &str, params: Value) -> Result<Value, RpcErr> {
        let addr: std::net::SocketAddr = self.rpc.parse().map_err(|_| RpcErr::Down(format!("{}: no address", self.rpc)))?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| RpcErr::Down(format!("chaind: {e}")))?;
        let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
        let _ = s.set_write_timeout(Some(Duration::from_secs(10)));
        let body = json!({"id": 1, "method": m, "params": params}).to_string();
        let silent = |e: String| RpcErr::Silent(format!("chaind {m}: {e}"));
        write!(s, "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(|e| silent(e.to_string()))?;
        let mut a = Vec::new();
        s.take(64 << 20).read_to_end(&mut a).map_err(|e| silent(e.to_string()))?;
        let at = a.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| silent("no HTTP answer".into()))?;
        let v: Value = serde_json::from_slice(&a[at + 4..]).map_err(|e| silent(e.to_string()))?;
        if !v["error"].is_null() {
            return Err(RpcErr::Said(v["error"]["message"].as_str().unwrap_or("error").to_string()));
        }
        Ok(v["result"].clone())
    }

    /// A coin of the stake wallet for the filling: the newest mature one of a staked block (it loses the least coin age),
    /// still unspent, with room for amount and fee. Returns its whole transaction and the output.
    fn stake_coin(&self, need: u64) -> Result<(Vec<u8>, u32), String> {
        let ours: Vec<Vec<u8>> = self.stake_keys.iter().flat_map(|k| [p2pk(k), p2pkh(k)]).collect();
        let tip = self.call("getblockcount", json!([])).map_err(RpcErr::text)?.as_u64().ok_or("no block count")? as u32;
        let maturity = self.p.value_rules.map_or(0, |v| (v.maturity)(tip)).max(self.p.coinbase_maturity).max(REWARD_DEPTH as u32) + 10;
        let from = tip.saturating_sub(maturity);
        for h in (from.saturating_sub(COIN_SEARCH)..=from).rev() {
            let id = self.call("getblockhash", json!([h])).map_err(RpcErr::text)?;
            let raw = self.call("getblock", json!([id, 0])).map_err(RpcErr::text)?;
            let raw = raw.as_str().and_then(unhex).ok_or("block is not hex")?;
            let b = Block::parse_with(&raw, &self.p.format).map_err(|e| e.to_string())?;
            for t in b.txs.iter().skip(1).take(1) {
                for (n, o) in t.outputs.iter().enumerate() {
                    if o.value < need || !ours.contains(&o.script_pubkey) {
                        continue;
                    }
                    // unspent, the mempool included
                    if !self.call("gettxout", json!([t.txid.to_hex(), n, true])).map_err(RpcErr::text)?.is_null() {
                        return Ok((t.raw.clone(), n as u32));
                    }
                }
            }
        }
        Err("no coin of the stake wallet for the filling".into())
    }
}

impl Net for Live {
    fn coins(&self, address: &str) -> Result<Vec<(Hash256, u32, u64, bool)>, String> {
        let v = self.call("getaddresscoins", json!([address])).map_err(RpcErr::text)?;
        v["coins"].as_array().ok_or("no coin list")?.iter()
            .map(|c| Some((Hash256::from_hex(c["txid"].as_str()?).ok()?, c["vout"].as_u64()? as u32, c["confirmations"].as_u64()?, c["coinbase"].as_bool()?)))
            .collect::<Option<Vec<_>>>().ok_or_else(|| "the coin list is not readable".into())
    }
    fn tx(&self, id: &Hash256) -> Result<Vec<u8>, String> {
        let v = self.call("getrawtransaction", json!([id.to_hex()])).map_err(RpcErr::text)?;
        v["hex"].as_str().and_then(unhex).ok_or_else(|| "the transaction is not hex".into())
    }
    fn send(&self, raw: &[u8]) -> Result<(), SendErr> {
        self.call("sendrawtransaction", json!([hexs(raw)])).map(|_| ()).map_err(|e| match e {
            RpcErr::Said(e) | RpcErr::Down(e) => SendErr::Refused(e),
            RpcErr::Silent(e) => SendErr::Unknown(e),
        })
    }
    fn fill(&self, amount: u64) -> Result<Vec<u8>, String> {
        // room for kotsign's fee
        let coin = self.stake_coin(amount + COIN)?;
        self.signer.faucet(&[coin], amount)
    }
}

/// The kotfaucet program (Kotia main):
///   kotfaucet --new-key <file>      a new key (never over an existing file); prints the address
///   kotfaucet --keys <file> --web-key <file> --state <dir> --sock <socket> --stake-keys <file> [--rpc 127.0.0.1:44884] [--signer <socket>]
pub fn main_cli(args: &[String]) -> i32 {
    match run(args) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("kotfaucet: {e}");
            1
        }
    }
}

fn new_key(p: &'static ChainParams, file: &str) -> Result<String, String> {
    let mut b = random32()?.to_vec();
    b.push(1);
    let line = format!("{} label=faucet\n", chaind_core::addr::base58check_encode(p.wif_version, &b));
    let w = Wallet::from_text(p, &line)?;
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file).map_err(|e| format!("{file}: {e}"))?;
    f.write_all(line.as_bytes()).and_then(|_| f.sync_all()).map_err(|e| format!("{file}: {e}"))?;
    Ok(chaind_core::addr::address_of(p, &w.change_script()).ok_or("no address")?.1)
}

fn run(args: &[String]) -> Result<(), String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let need = |k: &str| get(k).ok_or(format!("{k} fehlt"));
    let p = &arcade_chain::params::KOTIA_MAIN;
    if let Some(f) = get("--new-key") {
        println!("{}", new_key(p, &f)?);
        return Ok(());
    }
    let (w, n, _) = Wallet::load(p, &need("--keys")?)?;
    if n != 1 || !w.has_secrets() {
        return Err("the key file must hold exactly one secret key".into());
    }
    let wk = need("--web-key")?;
    let web_key = std::fs::read_to_string(&wk).ok().and_then(|s| unhex(s.trim())).ok_or(format!("{wk}: not readable as hex"))?;
    let sk = need("--stake-keys")?;
    let stake_keys: Vec<Vec<u8>> = std::fs::read_to_string(&sk).map_err(|e| format!("{sk}: {e}"))?.lines().map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| unhex(l).filter(|k| k.len() == 33).ok_or(format!("{sk}: not a public key"))).collect::<Result<_, _>>()?;
    let live = Live {
        p,
        rpc: get("--rpc").unwrap_or_else(|| "127.0.0.1:44884".into()),
        signer: crate::signer::Client { path: get("--signer").unwrap_or_else(|| "/run/kotsign/sock".into()) },
        stake_keys,
    };
    let sock = need("--sock")?;
    let f = Arc::new(Faucet::new(p, w, web_key, PathBuf::from(need("--state")?), Box::new(live))?);
    let _ = std::fs::remove_file(&sock);
    let l = UnixListener::bind(&sock).map_err(|e| format!("{sock}: {e}"))?;
    // who may come in is the folder's business
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o666)).map_err(|e| e.to_string())?;
    eprintln!("kotfaucet: address {}, socket {sock}", f.address);
    let g = f.clone();
    std::thread::spawn(move || loop {
        g.tidy(now());
        g.fill(now());
        // on the half minute, so the filling comes at 0:00 UTC
        std::thread::sleep(Duration::from_secs(30 - now() % 30));
    });
    for c in l.incoming() {
        match c {
            Ok(s) => f.one(s),
            Err(e) => eprintln!("kotfaucet: accept: {e}"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::KOTIA_MAIN;

    const T: u64 = 1_797_900_000;

    #[derive(Default)]
    struct Fake {
        /// (transaction, confirmations)
        txs: Mutex<Vec<(Tx, u64)>>,
        fills: Mutex<Vec<Vec<u8>>>,
        /// what the next sends answer
        next: Mutex<Vec<SendErr>>,
        /// transactions that are staking rewards
        rewards: Mutex<Vec<Hash256>>,
        sent: Mutex<Vec<Tx>>,
    }
    struct Shared(Arc<Fake>);
    impl Net for Shared {
        fn coins(&self, a: &str) -> Result<Vec<(Hash256, u32, u64, bool)>, String> {
            let rewards = self.0.rewards.lock().unwrap().clone();
            let s = chaind_core::addr::script_of(&KOTIA_MAIN, a).unwrap();
            let txs = self.0.txs.lock().unwrap();
            let spent: Vec<OutPoint> = txs.iter().flat_map(|t| t.0.inputs.iter().map(|i| i.prevout.clone())).collect();
            Ok(txs.iter().flat_map(|(t, c)| t.outputs.iter().enumerate().map(move |(n, o)| (t.txid, n as u32, *c, o.script_pubkey.clone())))
                .filter(|x| x.3 == s && !spent.contains(&OutPoint { txid: x.0, vout: x.1 })).map(|x| (x.0, x.1, x.2, rewards.contains(&x.0))).collect())
        }
        fn tx(&self, id: &Hash256) -> Result<Vec<u8>, String> {
            self.0.txs.lock().unwrap().iter().find(|t| t.0.txid == *id).map(|t| t.0.raw.clone()).ok_or("none".into())
        }
        fn send(&self, raw: &[u8]) -> Result<(), SendErr> {
            if let Some(e) = self.0.next.lock().unwrap().pop() {
                return Err(e);
            }
            let t = Tx::parse_with(raw, &KOTIA_MAIN.format).unwrap();
            self.0.sent.lock().unwrap().push(t.clone());
            self.0.txs.lock().unwrap().push((t, 0));
            Ok(())
        }
        fn fill(&self, amount: u64) -> Result<Vec<u8>, String> {
            assert_eq!(amount, 20 * COIN);
            self.0.fills.lock().unwrap().pop().ok_or("kotsign is away".into())
        }
    }

    fn addr(n: u8) -> String {
        chaind_core::addr::address_of(&KOTIA_MAIN, &p2pkh(&[n; 33])).unwrap().1
    }

    fn pay(n: u8, value: u64, script: &[u8]) -> Tx {
        let tx = Tx {
            version: 1,
            time: Some(1_700_000_000),
            inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([n; 32]), vout: 1 }, script_sig: vec![0x51], sequence: u32::MAX, witness: vec![] }],
            outputs: vec![TxOut { value, script_pubkey: script.to_vec() }],
            lock_time: 0,
            txid: Hash256::ZERO,
            raw: vec![],
            hogex: false,
        };
        Tx::parse_with(&tx.encode_legacy(), &KOTIA_MAIN.format).unwrap()
    }

    fn wallet() -> Wallet {
        let mut k = vec![0x33u8; 32];
        k.push(1);
        Wallet::from_text(&KOTIA_MAIN, &chaind_core::addr::base58check_encode(KOTIA_MAIN.wif_version, &k)).unwrap()
    }

    fn open(d: &Path, n: &Arc<Fake>) -> Faucet {
        Faucet::new(&KOTIA_MAIN, wallet(), vec![9; 32], d.to_path_buf(), Box::new(Shared(n.clone()))).unwrap()
    }

    fn setup(name: &str) -> (Faucet, Arc<Fake>, PathBuf) {
        let d = std::env::temp_dir().join(format!("kotfaucet-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let n = Arc::new(Fake::default());
        (open(&d, &n), n, d)
    }

    fn req(op: &str, to: &str, net: &str, t: u64) -> Value {
        let salt = hexs(&random32().unwrap());
        let mac = hexs(&hmac(&[9; 32], signed_text(op, to, net, t, &salt).as_bytes()));
        json!({"op": op, "to": to, "net": net, "time": t, "salt": salt, "mac": mac})
    }

    #[test]
    fn hmac_is_rfc_4231() {
        assert_eq!(hexs(&hmac(b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert_eq!(hexs(&hmac(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First")), "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn a_claim_pays_exactly_a_tenth_and_is_valid() {
        let (f, n, d) = setup("claim");
        n.txs.lock().unwrap().push((pay(1, 20 * COIN, &f.script), 3));
        let a = f.answer(&req("claim", &addr(2), "1.2.3.4", T), T);
        assert!(a["txid"].is_string(), "{a}");
        let t = n.sent.lock().unwrap()[0].clone();
        assert_eq!((t.outputs[0].value, &t.outputs[0].script_pubkey), (COIN / 10, &p2pkh(&[2; 33])));
        assert_eq!(t.outputs[1].script_pubkey, f.script);
        let fee = 20 * COIN - t.outputs[0].value - t.outputs[1].value;
        assert!(fee >= 10 * t.raw.len() as u64 && fee <= 20_000, "fee {fee} for {} bytes", t.raw.len());
        // the scripts pass chaind's own check
        let sp = [chaind_core::consensus::Spent { value: 20 * COIN, script: &f.script, height: 1, coinbase: false, pegout: false }];
        chaind_core::consensus::tx_scripts(&KOTIA_MAIN, &t, &sp, 1, crate::kotia::script_flags(T as u32, 1)).map_err(|e| e.why).unwrap();
        // the next one spends the change before a block comes
        assert!(f.answer(&req("claim", &addr(3), "1.2.3.5", T), T)["txid"].is_string());
        assert_eq!(n.sent.lock().unwrap()[1].inputs[0].prevout, OutPoint { txid: t.txid, vout: 1 });
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn address_and_network_wait_24_hours_also_after_a_restart() {
        let (f, n, d) = setup("lock");
        n.txs.lock().unwrap().push((pay(1, 20 * COIN, &f.script), 3));
        assert!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["txid"].is_string());
        for f in [f, open(&d, &n)] {
            // same address elsewhere, another address from the same network
            for (a, i) in [(2, "9.9.9.9"), (3, "1.2.3.4")] {
                let r = f.answer(&req("claim", &addr(a), i, T + COOLDOWN - 1), T + COOLDOWN - 1);
                assert_eq!((r["code"].as_str(), r["wait_until"].as_u64()), (Some("cooldown"), Some(T + COOLDOWN)), "{r}");
            }
        }
        // nothing readable is stored
        let text = std::fs::read_to_string(d.join("locks.json")).unwrap();
        assert!(!text.contains("1.2.3.4") && !text.contains(&addr(2)) && !text.contains(&hexs(&p2pkh(&[2; 33]))));
        let f = open(&d, &n);
        // the change of the first payment is in a block by now
        n.txs.lock().unwrap().iter_mut().for_each(|t| t.1 = 9);
        f.tidy(T + COOLDOWN);
        assert_eq!(std::fs::read_to_string(d.join("locks.json")).unwrap(), "{}");
        assert!(f.answer(&req("claim", &addr(2), "1.2.3.4", T + COOLDOWN), T + COOLDOWN)["txid"].is_string());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn changed_old_and_repeated_requests_are_refused() {
        let (f, n, d) = setup("mac");
        n.txs.lock().unwrap().push((pay(1, 20 * COIN, &f.script), 3));
        let code = |v: Value| v["code"].as_str().unwrap_or("").to_string();
        let good = req("claim", &addr(2), "1.2.3.4", T);
        for (k, v) in [("to", json!(addr(3))), ("net", json!("5.5.5.5")), ("time", json!(T + 1)), ("salt", json!("ab".repeat(32))), ("mac", json!("00".repeat(32))), ("mac", json!("")), ("op", json!("status"))] {
            let mut r = good.clone();
            r[k] = v;
            assert_eq!(code(f.answer(&r, T)), "refused", "{k}");
        }
        assert_eq!(code(f.answer(&good, T + FRESH + 1)), "refused");
        assert!(n.sent.lock().unwrap().is_empty());
        assert!(f.answer(&good, T)["txid"].is_string());
        assert_eq!(f.answer(&good, T)["error"], "salt missing or used before");
        // not to itself, not to nonsense, not without a network
        assert_eq!(code(f.answer(&req("claim", &f.address, "2.2.2.2", T), T)), "address");
        assert_eq!(code(f.answer(&req("claim", "nonsense", "2.2.2.2", T), T)), "address");
        assert_eq!(code(f.answer(&req("claim", &addr(5), "", T), T)), "refused");
        assert_eq!(n.sent.lock().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_refused_payment_does_not_lock_an_unanswered_one_does() {
        let (f, n, d) = setup("send");
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "empty");
        n.txs.lock().unwrap().push((pay(1, 20 * COIN, &f.script), 3));
        n.next.lock().unwrap().push(SendErr::Refused("no".into()));
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "chain");
        n.next.lock().unwrap().push(SendErr::Unknown("silence".into()));
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "chain");
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "cooldown");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_strangers_unconfirmed_coin_is_not_spent() {
        let (f, n, d) = setup("stranger");
        n.txs.lock().unwrap().push((pay(1, 20 * COIN, &f.script), 0));
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "empty");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_reward_is_spent_only_22_blocks_deep() {
        let (f, n, d) = setup("reward");
        let r = pay(1, 20 * COIN, &f.script);
        n.rewards.lock().unwrap().push(r.txid);
        n.txs.lock().unwrap().push((r, 21));
        assert_eq!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["code"], "empty");
        n.txs.lock().unwrap()[0].1 = 22;
        assert!(f.answer(&req("claim", &addr(2), "1.2.3.4", T), T)["txid"].is_string());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn filled_once_a_day_below_100() {
        let (f, n, d) = setup("fill");
        let day = T / COOLDOWN * COOLDOWN;
        let sent = || n.sent.lock().unwrap().len();
        // kotsign away: tried again; then the first filling at once
        f.fill(T);
        assert_eq!(sent(), 0);
        for i in 1..=9 {
            n.fills.lock().unwrap().push(pay(10 + i, 20 * COIN, &f.script).raw);
        }
        // the node does not answer: the same transaction goes out next time, also after a restart
        n.next.lock().unwrap().push(SendErr::Unknown("silence".into()));
        f.fill(T);
        assert_eq!((sent(), n.fills.lock().unwrap().len()), (0, 8));
        let f = open(&d, &n);
        f.fill(T);
        assert_eq!((sent(), n.fills.lock().unwrap().len()), (1, 8));
        // the same day: no more; from 0:00 UTC: the next, up to five (100 KOT), then none
        f.fill(day + COOLDOWN - 1);
        assert_eq!(sent(), 1);
        for i in 1..=4 {
            f.fill(day + i * COOLDOWN);
            f.fill(day + i * COOLDOWN + 60);
            assert_eq!(sent(), 1 + i as usize);
        }
        f.fill(day + 5 * COOLDOWN);
        assert_eq!(sent(), 5);
        // one claim that day brings it below 100: the next day 20 more
        let t = day + 5 * COOLDOWN + 100;
        assert!(f.answer(&req("claim", &addr(2), "1.2.3.4", t), t)["txid"].is_string());
        f.fill(t + 60);
        assert_eq!(sent(), 6);
        f.fill(day + 6 * COOLDOWN);
        assert_eq!(sent(), 7);
        let s = f.answer(&req("status", &addr(3), "7.7.7.7", day + 6 * COOLDOWN), day + 6 * COOLDOWN);
        assert_eq!(s["next_fill"], json!(day + 7 * COOLDOWN));
        assert!(s["balance"].as_u64().unwrap() > 119 * COIN && s["wait_until"].is_null(), "{s}");
        let _ = std::fs::remove_dir_all(d);
    }
}
