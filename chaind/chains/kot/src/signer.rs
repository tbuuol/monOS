//! kotsign: the Kotia stake wallet's secret keys in a process of their own (security review 2026-12-20 B-04, user
//! 2026-12-21: "eigener Signer-Prozess", with a faucet top-up). chaind talks to the internet and parses everything the
//! peers send; it keeps only the public keys (`wallet=` file of `pubkey=` lines, written by `kotsign --export-pub`) and
//! asks kotsign over a Unix socket (`signer=`) for exactly these, each one built and checked HERE, never on chaind's word:
//!
//! - `stake`: the staked block for a coin of the wallet. kotsign gets the coin's whole transaction (the txid is
//!   computed here, so value and script are the chain's, not a claim) and builds coinbase, coinstake (coin + 20 KOT +
//!   fees back to the coin's own key, split as Kotia Core) and block signature itself (`stake::build`). It never signs a
//!   hash it is handed. At most STAKE_PER_MINUTE a minute.
//! - `faucet`: a payment to the ONE address of the faucet file (root's, only read here) of at most `per_day` KOT per
//!   UTC day, the change back to the wallet, the fee from the size. The coins come as whole transactions, as for
//!   `stake`. Without the file (user 2026-12-21: no faucet yet, so no address): refused.
//!
//! Anything else is refused. One request per connection, one line of JSON each way, at most MAX_LINE bytes.

use crate::stake;
use crate::wallet::Wallet;
use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, OutPoint, Tx, TxIn, TxOut};
use serde_json::{json, Value};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// one request or answer: a staked block carries up to 500 kB of transactions (hex: twice that)
const MAX_LINE: u64 = 8 << 20;
const TIMEOUT: Duration = Duration::from_secs(20);
/// staked blocks signed per minute at most (a hit is rare: one coin, one 16-second slot)
pub const STAKE_PER_MINUTE: usize = 30;
/// a faucet payment: the default fee per started kB and the most a fee may be
const FEE_PER_KB: u64 = 1_000_000;
const MAX_FEE: u64 = 10_000_000;
/// change below this goes to the fee (Kotia Core's CENT)
const MIN_CHANGE: u64 = 1_000_000;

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
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// chaind's side: asks kotsign
pub struct Client {
    pub path: String,
}

impl Client {
    fn ask(&self, req: &Value) -> Result<Value, String> {
        let mut s = UnixStream::connect(&self.path).map_err(|e| format!("signer {}: {e}", self.path))?;
        s.set_read_timeout(Some(TIMEOUT)).map_err(|e| e.to_string())?;
        s.set_write_timeout(Some(TIMEOUT)).map_err(|e| e.to_string())?;
        let mut line = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        line.push(b'\n');
        s.write_all(&line).map_err(|e| format!("signer: {e}"))?;
        let mut answer = String::new();
        BufReader::new(s.take(MAX_LINE)).read_line(&mut answer).map_err(|e| format!("signer: {e}"))?;
        let v: Value = serde_json::from_str(&answer).map_err(|e| format!("signer answered no JSON: {e}"))?;
        match v.get("error").and_then(Value::as_str) {
            Some(e) => Err(format!("signer: {e}")),
            None => Ok(v),
        }
    }

    /// The signed staked block (raw) for the coin `vout` of `coin_tx` (its whole transaction).
    #[allow(clippy::too_many_arguments)]
    pub fn stake(&self, version: i32, prev: Hash256, height: u32, time: u32, bits: u32, coin_tx: &[u8], vout: u32, txs: &[Tx], fees: u64) -> Result<Vec<u8>, String> {
        let req = json!({"op": "stake", "version": version, "prev": prev.to_hex(), "height": height, "time": time, "bits": bits,
                         "coin_tx": hexs(coin_tx), "vout": vout, "txs": txs.iter().map(|t| hexs(&t.raw)).collect::<Vec<_>>(), "fees": fees});
        let v = self.ask(&req)?;
        v["block"].as_str().and_then(unhex).ok_or_else(|| "signer: no block in the answer".into())
    }

    /// A signed faucet payment of `amount` (satoshis) from these coins (whole transaction, output).
    pub fn faucet(&self, coins: &[(Vec<u8>, u32)], amount: u64) -> Result<Vec<u8>, String> {
        let req = json!({"op": "faucet", "amount": amount,
                         "coins": coins.iter().map(|(t, n)| json!({"tx": hexs(t), "vout": n})).collect::<Vec<_>>()});
        let v = self.ask(&req)?;
        v["tx"].as_str().and_then(unhex).ok_or_else(|| "signer: no transaction in the answer".into())
    }
}

/// The faucet file (key=value): address=<Kotia address>, per_day=<KOT>, fee_per_kb=<KOT, default 0.01>
pub struct Faucet {
    pub script: Vec<u8>,
    pub per_day: u64,
    pub fee_per_kb: u64,
}

fn kot(s: &str) -> Option<u64> {
    let x: f64 = s.trim().parse().ok()?;
    (x >= 0.0 && x < 1e10).then(|| (x * 1e8).round() as u64)
}

impl Faucet {
    pub fn parse(p: &ChainParams, text: &str) -> Result<Faucet, String> {
        let get = |k: &str| text.lines().map(str::trim).filter(|l| !l.starts_with('#')).find_map(|l| l.strip_prefix(k).and_then(|r| r.trim_start().strip_prefix('='))).map(str::trim);
        let address = get("address").filter(|a| !a.is_empty()).ok_or("no address= (no faucet yet)")?;
        let script = chaind_core::addr::script_of(p, address).ok_or_else(|| format!("address={address} is not a Kotia address"))?;
        let per_day = get("per_day").and_then(kot).filter(|v| *v > 0).ok_or("no per_day= (KOT a day)")?;
        let fee_per_kb = match get("fee_per_kb") {
            Some(v) => kot(v).filter(|f| *f <= MAX_FEE).ok_or("fee_per_kb= is not an amount up to 0.1 KOT")?,
            None => FEE_PER_KB,
        };
        Ok(Faucet { script, per_day, fee_per_kb })
    }
}

/// kotsign's side
pub struct Server {
    pub p: &'static ChainParams,
    pub w: Wallet,
    pub faucet_file: PathBuf,
    pub state_dir: PathBuf,
    recent: Mutex<VecDeque<Instant>>,
}

impl Server {
    pub fn new(p: &'static ChainParams, w: Wallet, faucet_file: PathBuf, state_dir: PathBuf) -> Server {
        Server { p, w, faucet_file, state_dir, recent: Mutex::new(VecDeque::new()) }
    }

    /// Listen on `sock` (mode 0666: who may come in is the folder's business) and answer forever.
    pub fn serve(&self, sock: &str) -> Result<(), String> {
        let _ = std::fs::remove_file(sock);
        let l = UnixListener::bind(sock).map_err(|e| format!("{sock}: {e}"))?;
        std::fs::set_permissions(sock, std::fs::Permissions::from_mode(0o666)).map_err(|e| e.to_string())?;
        for c in l.incoming() {
            match c {
                Ok(s) => self.one(s),
                Err(e) => eprintln!("kotsign: accept: {e}"),
            }
        }
        Ok(())
    }

    fn one(&self, s: UnixStream) {
        let _ = s.set_read_timeout(Some(TIMEOUT));
        let _ = s.set_write_timeout(Some(TIMEOUT));
        let mut line = String::new();
        let answer = match BufReader::new((&s).take(MAX_LINE)).read_line(&mut line) {
            Ok(_) => match serde_json::from_str::<Value>(&line) {
                Ok(req) => self.answer(&req),
                Err(e) => json!({"error": format!("no JSON: {e}")}),
            },
            Err(e) => json!({"error": e.to_string()}),
        };
        // the log: the op and the outcome, nothing of the request's contents
        let op = serde_json::from_str::<Value>(&line).ok().and_then(|v| v.get("op").and_then(Value::as_str).map(|o| o.chars().take(16).collect::<String>()));
        let what = answer.get("error").and_then(Value::as_str).map(|e| format!("refused: {e}")).unwrap_or_else(|| "signed".into());
        eprintln!("kotsign: {} {what}", op.unwrap_or_else(|| "?".into()));
        let mut out = answer.to_string().into_bytes();
        out.push(b'\n');
        let _ = (&s).write_all(&out);
    }

    pub fn answer(&self, req: &Value) -> Value {
        let r = match req.get("op").and_then(Value::as_str) {
            Some("stake") => self.stake(req).map(|b| json!({"block": hexs(&b)})),
            Some("faucet") => self.faucet(req).map(|t| json!({"tx": hexs(&t)})),
            _ => Err("unknown op (only stake and faucet)".to_string()),
        };
        r.unwrap_or_else(|e| json!({"error": e}))
    }

    /// The coin `vout` of the transaction `hex`: (txid, value, script, tx time), if its script is the wallet's.
    fn coin(&self, hex: Option<&str>, vout: Option<u64>) -> Result<(Hash256, u64, Vec<u8>, u32), String> {
        let raw = hex.and_then(unhex).ok_or("the coin's transaction is not hex")?;
        let t = Tx::parse_with(&raw, &self.p.format).map_err(|e| format!("the coin's transaction does not parse: {e}"))?;
        let vout = vout.filter(|v| *v <= u32::MAX as u64).ok_or("no vout")? as u32;
        let o = t.outputs.get(vout as usize).ok_or("the transaction has no such output")?;
        if self.w.key_for_script(&o.script_pubkey).is_none() {
            return Err("that coin is not the wallet's".into());
        }
        Ok((t.txid, o.value, o.script_pubkey.clone(), t.time.unwrap_or(0)))
    }

    fn stake(&self, req: &Value) -> Result<Vec<u8>, String> {
        {
            let mut r = self.recent.lock().unwrap();
            while r.front().is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
                r.pop_front();
            }
            if r.len() >= STAKE_PER_MINUTE {
                return Err(format!("more than {STAKE_PER_MINUTE} staked blocks in a minute"));
            }
            r.push_back(Instant::now());
        }
        let num = |k: &str| req.get(k).and_then(Value::as_u64).ok_or(format!("no {k}"));
        let version = req.get("version").and_then(Value::as_i64).filter(|v| *v >= i32::MIN as i64 && *v <= i32::MAX as i64).ok_or("no version")? as i32;
        let prev = req.get("prev").and_then(Value::as_str).and_then(|s| Hash256::from_hex(s).ok()).ok_or("no prev")?;
        let (height, time, bits, fees) = (num("height")? as u32, num("time")? as u32, num("bits")? as u32, num("fees")?);
        let (txid, value, script, coin_time) = self.coin(req.get("coin_tx").and_then(Value::as_str), req.get("vout").and_then(Value::as_u64))?;
        if coin_time > time {
            return Err("the coin is younger than the block".into());
        }
        let vout = req["vout"].as_u64().unwrap() as u32;
        let mut txs = Vec::new();
        for t in req.get("txs").and_then(Value::as_array).ok_or("no txs")? {
            let raw = t.as_str().and_then(unhex).ok_or("a transaction is not hex")?;
            let tx = Tx::parse_with(&raw, &self.p.format).map_err(|e| format!("a transaction does not parse: {e}"))?;
            if tx.is_coinbase() || tx.is_coinstake() {
                return Err("a carried transaction is a coinbase or coinstake".into());
            }
            txs.push(tx);
        }
        let key = self.w.key_for_script(&script).ok_or("no key for the coin")?;
        let b = stake::build(self.p, version, prev, height, time, bits, &txid, vout, value, &script, Some(key), &txs, fees)?;
        Ok(b.raw)
    }

    fn faucet(&self, req: &Value) -> Result<Vec<u8>, String> {
        let meta = std::fs::metadata(&self.faucet_file).map_err(|_| format!("faucet off: {} does not exist (no faucet address yet)", self.faucet_file.display()))?;
        if meta.uid() != 0 || meta.mode() & 0o022 != 0 {
            return Err(format!("faucet off: {} must be root's and writable only by root", self.faucet_file.display()));
        }
        let f = Faucet::parse(self.p, &std::fs::read_to_string(&self.faucet_file).map_err(|e| e.to_string())?).map_err(|e| format!("faucet off: {e}"))?;
        let amount = req.get("amount").and_then(Value::as_u64).filter(|a| *a > 0).ok_or("no amount")?;
        let day = now() / 86_400;
        let used = self.used(day);
        if used.saturating_add(amount) > f.per_day {
            return Err(format!("over the day's limit: {} of {} KOT used, {} asked", used as f64 / 1e8, f.per_day as f64 / 1e8, amount as f64 / 1e8));
        }
        let mut inputs = Vec::new();
        let mut scripts = Vec::new();
        let mut values = Vec::new();
        let mut seen = HashSet::new();
        let mut total = 0u64;
        for c in req.get("coins").and_then(Value::as_array).filter(|a| !a.is_empty() && a.len() <= 200).ok_or("no coins (1 to 200)")? {
            let (txid, value, script, _) = self.coin(c.get("tx").and_then(Value::as_str), c.get("vout").and_then(Value::as_u64))?;
            let vout = c["vout"].as_u64().unwrap() as u32;
            if !seen.insert((txid, vout)) {
                return Err("a coin twice".into());
            }
            total = total.checked_add(value).ok_or("too much")?;
            inputs.push(TxIn { prevout: OutPoint { txid, vout }, script_sig: Vec::new(), sequence: u32::MAX, witness: Vec::new() });
            scripts.push(script);
            values.push(value);
        }
        // the size signed: about 150 bytes an input, 34 an output, 14 around
        let size = 14 + 150 * inputs.len() as u64 + 2 * 34;
        let fee = ((1 + size / 1000) * f.fee_per_kb).min(MAX_FEE);
        let change = total.checked_sub(amount).and_then(|r| r.checked_sub(fee)).ok_or("the coins do not cover amount and fee")?;
        let mut outputs = vec![TxOut { value: amount, script_pubkey: f.script.clone() }];
        if change >= MIN_CHANGE {
            outputs.push(TxOut { value: change, script_pubkey: self.w.change_script() });
        }
        let mut tx = Tx { version: 1, time: Some(now() as u32), inputs, outputs, lock_time: 0, txid: Hash256::ZERO, raw: Vec::new(), hogex: false };
        self.w.sign_legacy(&mut tx, &scripts)?;
        let raw = tx.encode_legacy();
        // checked as the next block would check it before it leaves
        let t = Tx::parse_with(&raw, &self.p.format).map_err(|e| e.to_string())?;
        let sp: Vec<chaind_core::consensus::Spent> = scripts
            .iter()
            .zip(&values)
            .map(|(s, v)| chaind_core::consensus::Spent { value: *v, script: s, height: 1, coinbase: false, pegout: false })
            .collect();
        chaind_core::consensus::tx_scripts(self.p, &t, &sp, 1, crate::kotia::script_flags(t.time.unwrap_or(0), 1)).map_err(|e| format!("own check: {}", e.why))?;
        self.set_used(day, used + amount)?;
        Ok(raw)
    }

    fn used_file(&self) -> PathBuf {
        self.state_dir.join("faucet-used")
    }

    /// what the faucet got on `day` (days since 1970, UTC)
    fn used(&self, day: u64) -> u64 {
        let t = std::fs::read_to_string(self.used_file()).unwrap_or_default();
        let mut w = t.split_whitespace();
        match (w.next().and_then(|d| d.parse::<u64>().ok()), w.next().and_then(|v| v.parse::<u64>().ok())) {
            (Some(d), Some(v)) if d == day => v,
            _ => 0,
        }
    }

    fn set_used(&self, day: u64, v: u64) -> Result<(), String> {
        let f = self.used_file();
        let tmp = f.with_extension("new");
        std::fs::write(&tmp, format!("{day} {v}\n")).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &f).map_err(|e| format!("{}: {e}", f.display()))
    }
}

/// `kotsign --export-pub`: the public wallet file for chaind (`pubkey=<hex> label=<label>` a line)
pub fn export_public(w: &Wallet) -> String {
    w.export_public()
}

/// The kotsign program (Kotia main):
///   kotsign --keys <key file> --export-pub
///   kotsign --keys <key file> --sock <socket> [--faucet <file>] [--state <dir>]
pub fn main_cli(args: &[String]) -> i32 {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let p = &arcade_chain::params::KOTIA_MAIN;
    let Some(keys) = get("--keys") else {
        eprintln!("Aufruf: kotsign --keys <datei> --export-pub | kotsign --keys <datei> --sock <socket> [--faucet <datei>] [--state <ordner>]");
        return 2;
    };
    let w = match Wallet::load(p, &keys) {
        Ok((w, _, _)) if w.has_secrets() => w,
        Ok(_) => {
            eprintln!("kotsign: {keys} has no secret keys");
            return 1;
        }
        Err(e) => {
            eprintln!("kotsign: {e}");
            return 1;
        }
    };
    if args.iter().any(|a| a == "--export-pub") {
        print!("{}", export_public(&w));
        return 0;
    }
    let Some(sock) = get("--sock") else {
        eprintln!("kotsign: --sock fehlt");
        return 2;
    };
    let faucet = PathBuf::from(get("--faucet").unwrap_or_else(|| "/state/kotsign/faucet.conf".into()));
    let state = PathBuf::from(get("--state").unwrap_or_else(|| "/state/kotsign/state".into()));
    eprintln!("kotsign: {} keys, socket {sock}, faucet file {}", w.scripts().count() / 2, faucet.display());
    match Server::new(p, w, faucet, state).serve(&sock) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("kotsign: {e}");
            1
        }
    }
}

#[cfg(test)]
fn exists(p: &str) -> bool {
    std::path::Path::new(p).exists()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::KOTIA_MAIN;

    fn wallet() -> (Wallet, String) {
        // throwaway test keys (never real ones)
        let mut a = vec![0x11u8; 32];
        a.push(1);
        let mut b = vec![0x22u8; 32];
        b.push(1);
        let text = format!(
            "{} 2026-01-01T00:00:00Z label=one\n{} 2026-01-01T00:00:00Z label=t%20wo\n",
            chaind_core::addr::base58check_encode(KOTIA_MAIN.wif_version, &a),
            chaind_core::addr::base58check_encode(KOTIA_MAIN.wif_version, &b)
        );
        (Wallet::from_text(&KOTIA_MAIN, &text).unwrap(), text)
    }

    /// a transaction (time `t`) paying `value` to `script`
    fn pay(t: u32, value: u64, script: &[u8]) -> Tx {
        let tx = Tx {
            version: 1,
            time: Some(t),
            inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([7; 32]), vout: 1 }, script_sig: vec![0x51], sequence: u32::MAX, witness: vec![] }],
            outputs: vec![TxOut { value: 5, script_pubkey: vec![0x6a] }, TxOut { value, script_pubkey: script.to_vec() }],
            lock_time: 0,
            txid: Hash256::ZERO,
            raw: vec![],
            hogex: false,
        };
        Tx::parse_with(&tx.encode_legacy(), &KOTIA_MAIN.format).unwrap()
    }

    fn server(name: &str, w: Wallet) -> (Server, PathBuf) {
        let d = std::env::temp_dir().join(format!("kotsign-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        (Server::new(&KOTIA_MAIN, w, d.join("faucet.conf"), d.clone()), d)
    }

    #[test]
    fn the_public_file_has_no_secret_and_reads_back_without_keys() {
        let (w, text) = wallet();
        let pubtext = export_public(&w);
        // no WIF of the key file is in it
        for line in text.lines() {
            assert!(!pubtext.contains(line.split_whitespace().next().unwrap()));
        }
        let pw = Wallet::from_text(&KOTIA_MAIN, &pubtext).unwrap();
        assert!(!pw.has_secrets() && w.has_secrets());
        let mine: Vec<_> = w.scripts().collect();
        assert_eq!(pw.scripts().count(), mine.len());
        for s in &mine {
            assert!(pw.key_for_script(s).is_none(), "no key in the public wallet");
            assert_eq!(pw.pubkey_for_script(s), w.pubkey_for_script(s));
        }
        assert_eq!(pw.export_public(), pubtext, "labels with spaces survive");
    }

    #[test]
    fn stake_builds_only_for_the_wallets_own_coin_and_pays_it_back() {
        let (w, _) = wallet();
        let script = crate::wallet::p2pkh(w.pubkey_for_script(&w.change_script()).unwrap());
        let coin = pay(1_700_000_000, 600 * 100_000_000, &script);
        let (s, d) = server("stake", w);
        let req = |coin_tx: &Tx, vout: u32| json!({"op": "stake", "version": 7, "prev": Hash256([3; 32]).to_hex(), "height": 2_000_000,
                        "time": 1_700_100_000u32 & !15, "bits": 0x1d00ffff, "coin_tx": hexs(&coin_tx.raw), "vout": vout, "txs": [], "fees": 0});
        let a = s.answer(&req(&coin, 1));
        let raw = unhex(a["block"].as_str().unwrap_or_else(|| panic!("{a}"))).unwrap();
        let b = arcade_chain::Block::parse_with(&raw, &KOTIA_MAIN.format).unwrap();
        let cs = &b.txs[1];
        assert_eq!(cs.inputs[0].prevout, OutPoint { txid: coin.txid, vout: 1 });
        let back: u64 = cs.outputs.iter().map(|o| o.value).sum();
        assert_eq!(back, 600 * 100_000_000 + arcade_chain::kotia_pos::STAKE_SUBSIDY);
        // the block is signed with the coin's key
        use k256::ecdsa::signature::hazmat::PrehashVerifier;
        let key = arcade_chain::kotia_pos::block_signing_key(&cs.outputs[1].script_pubkey).unwrap();
        let vk = k256::ecdsa::VerifyingKey::from_sec1_bytes(key).unwrap();
        vk.verify_prehash(&b.id.0, &k256::ecdsa::Signature::from_der(b.sig.as_deref().unwrap()).unwrap()).unwrap();
        // another's coin, a wrong output, a younger coin: refused
        assert!(s.answer(&req(&pay(1_700_000_000, 600, &crate::wallet::p2pkh(&[2u8; 33])), 1))["error"].is_string());
        assert!(s.answer(&req(&coin, 0))["error"].is_string());
        assert!(s.answer(&req(&pay(1_800_000_000, 600, &script), 1))["error"].is_string());
        // nothing else is signed
        assert!(s.answer(&json!({"op": "signrawtransaction", "hex": "00"}))["error"].is_string());
        assert!(s.answer(&json!({"op": "sign", "hash": "00".repeat(32)}))["error"].is_string());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn stake_is_limited_per_minute() {
        let (w, _) = wallet();
        let (s, d) = server("rate", w);
        let bad = json!({"op": "stake"});
        for _ in 0..STAKE_PER_MINUTE {
            assert!(!s.answer(&bad)["error"].as_str().unwrap().contains("in a minute"));
        }
        assert!(s.answer(&bad)["error"].as_str().unwrap().contains("in a minute"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn the_faucet_pays_only_its_address_within_the_day() {
        let (w, _) = wallet();
        let mine = w.change_script();
        let coin = pay(1_700_000_000, 50 * 100_000_000, &mine);
        let other = crate::wallet::p2pkh(&[2u8; 33]);
        let faucet_addr = chaind_core::addr::address_of(&KOTIA_MAIN, &other).unwrap().1;
        let (s, d) = server("faucet", w);
        let req = |amount: u64| json!({"op": "faucet", "amount": amount, "coins": [{"tx": hexs(&coin.raw), "vout": 1}]});
        // no file: off (there is no faucet yet)
        assert!(s.answer(&req(100_000_000))["error"].as_str().unwrap().contains("faucet off"));
        // a file without address: off
        std::fs::write(d.join("faucet.conf"), "per_day=10\n").unwrap();
        let root = unsafe_is_root();
        if root {
            assert!(s.answer(&req(100_000_000))["error"].as_str().unwrap().contains("no address"));
            std::fs::write(d.join("faucet.conf"), format!("address={faucet_addr}\nper_day=10\n")).unwrap();
            let a = s.answer(&req(4 * 100_000_000));
            let t = Tx::parse_with(&unhex(a["tx"].as_str().unwrap_or_else(|| panic!("{a}"))).unwrap(), &KOTIA_MAIN.format).unwrap();
            assert_eq!(t.outputs[0].value, 4 * 100_000_000);
            assert_eq!(t.outputs[0].script_pubkey, other);
            assert_eq!(t.outputs[1].script_pubkey, mine, "change back to the wallet");
            assert_eq!(t.outputs.len(), 2);
            assert!(50 * 100_000_000 - t.outputs.iter().map(|o| o.value).sum::<u64>() <= MAX_FEE);
            // 4 + 7 > 10 KOT a day: refused; 4 + 6 = 10: fine
            assert!(s.answer(&req(7 * 100_000_000))["error"].as_str().unwrap().contains("limit"));
            assert!(s.answer(&req(6 * 100_000_000))["tx"].is_string());
            assert!(s.answer(&req(1))["error"].as_str().unwrap().contains("limit"));
            // a coin that is not the wallet's
            let theirs = pay(1_700_000_000, 50 * 100_000_000, &other);
            std::fs::write(d.join("faucet-used"), "0 0\n").unwrap();
            assert!(s.answer(&json!({"op": "faucet", "amount": 1, "coins": [{"tx": hexs(&theirs.raw), "vout": 1}]}))["error"].as_str().unwrap().contains("not the wallet"));
        } else {
            // the file is not root's: off
            assert!(s.answer(&req(100_000_000))["error"].as_str().unwrap().contains("root"));
        }
        let _ = std::fs::remove_dir_all(d);
    }

    fn unsafe_is_root() -> bool {
        std::fs::metadata("/proc/self").map(|m| m.uid() == 0).unwrap_or(false)
    }

    #[test]
    fn a_client_and_a_server_talk_over_the_socket() {
        let (w, _) = wallet();
        let script = w.change_script();
        let coin = pay(1_700_000_000, 600 * 100_000_000, &script);
        let (s, d) = server("sock", w);
        let sock = d.join("sock").display().to_string();
        let s2 = sock.clone();
        std::thread::spawn(move || s.serve(&s2).unwrap());
        for _ in 0..100 {
            if exists(&sock) {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let c = Client { path: sock };
        let raw = c.stake(7, Hash256([3; 32]), 2_000_000, 1_700_100_000 & !15, 0x1d00ffff, &coin.raw, 1, &[], 0).unwrap();
        assert!(arcade_chain::Block::parse_with(&raw, &KOTIA_MAIN.format).unwrap().is_proof_of_stake());
        assert!(c.stake(7, Hash256([3; 32]), 2_000_000, 1_700_100_000 & !15, 0x1d00ffff, &coin.raw, 0, &[], 0).is_err());
        assert!(c.faucet(&[(coin.raw.clone(), 1)], 1).unwrap_err().contains("faucet off"));
        let _ = std::fs::remove_dir_all(d);
    }
}
