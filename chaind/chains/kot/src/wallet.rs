//! Kotia's wallet, taken over from chaind-old's kotia_wallet.rs (plan stage C, 2026-11-30): what the box's services
//! ask of Kotia's wallet (validateaddress, listunspent, createrawtransaction, signrawtransaction - first for the Freigabe-Fach,
//! removed 2026-12-01; the monitor: listtransactions), answered from this module's index.
//!
//! Only when the chain's conf names a key file (`wallet=<file>`, dumpwallet format: the WIF is the first word of a line,
//! `label=` gives the account; # lines skipped). The file stays as it is and nothing of it is logged or answered: no
//! keys, only addresses, labels and counts.
//!
//! Each key owns two scripts, as in Kotia Core: P2PKH (its address) and P2PK (what stakes pay back to). The coins are
//! the chain's: every unspent output of a wallet script, read per owner from the index (no scan of the whole set).
//!
//! RPCs (Kotia Core's names and answer shapes, the subset the box uses): getbalance, getwalletinfo, listunspent,
//! listtransactions, validateaddress, createrawtransaction. sendrawtransaction and decoderawtransaction are the core's.
//! signrawtransaction is refused since 2026-12-21 (security review B-04): chaind's wallet file holds only public keys
//! (`pubkey=<hex> label=...` lines, from `kotsign --export-pub`); the secret keys live in kotsign (signer.rs), which
//! signs only staked blocks and faucet payments it builds itself.

use crate::index::{outpoint, Index, OutPoint};
use crate::owner::{owner_of, Owner};
use arcade_chain::hash::{hash160, sha256d};
use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256, OutPoint as TxOutPoint, Tx, TxIn, TxOut};
use chaind_core::mempool::Coin;
use chaind_core::ChainView;
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use serde_json::{json, Value};
use std::collections::HashMap;

type R = Result<Value, (i64, String)>;

/// how far back listtransactions looks at most (blocks): the index keeps what blocks spent this far back
pub const HISTORY_BLOCKS: u32 = 100_000;

struct Key {
    /// None in chaind's public wallet (only kotsign holds the secret keys)
    sk: Option<SigningKey>,
    pubkey: Vec<u8>,
    label: String,
    address: String,
}

pub struct Wallet {
    keys: Vec<Key>,
    /// wallet script -> key
    by_script: HashMap<Vec<u8>, usize>,
    /// the owners of the wallet's scripts, with the script
    owners: Vec<(Owner, Vec<u8>)>,
}

pub fn p2pk(pubkey: &[u8]) -> Vec<u8> {
    let mut s = vec![pubkey.len() as u8];
    s.extend_from_slice(pubkey);
    s.push(0xac);
    s
}

pub fn p2pkh(pubkey: &[u8]) -> Vec<u8> {
    let mut s = vec![0x76, 0xa9, 0x14];
    s.extend_from_slice(&hash160(pubkey));
    s.extend_from_slice(&[0x88, 0xac]);
    s
}

fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

/// `label=` of a dumpwallet line, %-escapes undone.
fn label_of(line: &str) -> String {
    let Some(v) = line.split_whitespace().find_map(|w| w.strip_prefix("label=")) else { return String::new() };
    let b = v.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Ok(x) = u8::from_str_radix(&v[i + 1..i + 3], 16) {
                out.push(x);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl Wallet {
    /// Read the keys from `text`: dumpwallet format (the WIF first on a line), or public keys only
    /// (`pubkey=<hex> label=...`, what `kotsign --export-pub` writes for chaind).
    pub fn from_text(p: &'static ChainParams, text: &str) -> Result<Wallet, String> {
        let mut w = Wallet { keys: Vec::new(), by_script: HashMap::new(), owners: Vec::new() };
        for line in text.lines() {
            let word = line.split_whitespace().next().unwrap_or("");
            if word.is_empty() || word.starts_with('#') {
                continue;
            }
            let (sk, pubkey) = if let Some(h) = word.strip_prefix("pubkey=") {
                let Some(pk) = unhex(h).filter(|k| k256::ecdsa::VerifyingKey::from_sec1_bytes(k).is_ok()) else { continue };
                (None, pk)
            } else {
                let Some((ver, d)) = chaind_core::addr::base58check_decode(word) else { continue };
                if ver != p.wif_version || !(d.len() == 32 || d.len() == 33 && d[32] == 1) {
                    continue;
                }
                let Ok(sk) = SigningKey::from_slice(&d[..32]) else { continue };
                let pubkey = sk.verifying_key().to_encoded_point(d.len() == 33).as_bytes().to_vec();
                (Some(sk), pubkey)
            };
            if w.by_script.contains_key(&p2pkh(&pubkey)) {
                continue;
            }
            let address = chaind_core::addr::address_of(p, &p2pkh(&pubkey)).map(|x| x.1).unwrap_or_default();
            let i = w.keys.len();
            for s in [p2pkh(&pubkey), p2pk(&pubkey)] {
                if let Some(o) = owner_of(&s) {
                    w.owners.push((o, s.clone()));
                }
                w.by_script.insert(s, i);
            }
            w.keys.push(Key { sk, pubkey, label: label_of(line), address });
        }
        if w.keys.is_empty() {
            return Err("no Kotia keys in it".into());
        }
        Ok(w)
    }

    /// Read the key file. Returns the wallet and (keys, labelled keys) for the log.
    pub fn load(p: &'static ChainParams, path: &str) -> Result<(Wallet, usize, usize), String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("wallet {path}: {e}"))?;
        let w = Wallet::from_text(p, &text).map_err(|e| format!("wallet {path}: {e}"))?;
        let (n, l) = (w.keys.len(), w.keys.iter().filter(|k| !k.label.is_empty()).count());
        Ok((w, n, l))
    }

    /// The wallet's scripts (P2PKH and P2PK of every key): what the staker stakes.
    pub fn scripts(&self) -> impl Iterator<Item = Vec<u8>> + '_ {
        self.by_script.keys().cloned()
    }

    /// The key of a wallet script, with its public key as the script has it (for the staker's signatures). None in
    /// chaind's public wallet.
    pub fn key_for_script(&self, script: &[u8]) -> Option<(&SigningKey, &[u8])> {
        self.key(script).and_then(|k| k.sk.as_ref().map(|sk| (sk, k.pubkey.as_slice())))
    }

    /// The public key of a wallet script (as the script has it).
    pub fn pubkey_for_script(&self, script: &[u8]) -> Option<&[u8]> {
        self.key(script).map(|k| k.pubkey.as_slice())
    }

    /// Holds secret keys (kotsign's wallet), not only public ones (chaind's).
    pub fn has_secrets(&self) -> bool {
        self.keys.iter().any(|k| k.sk.is_some())
    }

    /// Where change goes: the first key's address (P2PKH).
    pub fn change_script(&self) -> Vec<u8> {
        p2pkh(&self.keys[0].pubkey)
    }

    /// The public wallet file for chaind: `pubkey=<hex> label=<label, %-escaped>` a line, no secret.
    pub fn export_public(&self) -> String {
        let mut s = String::from("# Kotia stake wallet, public keys only (kotsign --export-pub); the secret keys are kotsign's\n");
        for k in &self.keys {
            let label: String = k.label.bytes().map(|b| if b.is_ascii_graphic() && b != b'%' { (b as char).to_string() } else { format!("%{b:02x}") }).collect();
            s.push_str(&format!("pubkey={} label={label}\n", hexs(&k.pubkey)));
        }
        s
    }

    /// Sign every input of `tx` (legacy SIGHASH_ALL; Kotia's tx time is part of what is signed): `scripts[i]` is the
    /// script of the coin input i spends, a script of this wallet. kotsign only (chaind's wallet has no keys).
    pub(crate) fn sign_legacy(&self, tx: &mut Tx, scripts: &[Vec<u8>]) -> Result<(), String> {
        if scripts.len() != tx.inputs.len() {
            return Err("a script for every input".into());
        }
        let mut sigs = Vec::new();
        for (n, script) in scripts.iter().enumerate() {
            let key = self.key(script).ok_or("an input's coin is not the wallet's")?;
            let sk = key.sk.as_ref().ok_or("no secret key here")?;
            let mut pre = tx.clone();
            for (j, x) in pre.inputs.iter_mut().enumerate() {
                x.script_sig = if j == n { script.clone() } else { Vec::new() };
            }
            let mut b = pre.encode_legacy();
            b.extend(1u32.to_le_bytes()); // SIGHASH_ALL
            let d = sha256d(&b);
            let sig: Signature = sk.sign_prehash(&d.0).map_err(|e| e.to_string())?;
            let sig = sig.normalize_s().unwrap_or(sig);
            let mut der = sig.to_der().as_bytes().to_vec();
            der.push(1);
            let mut ss = Vec::new();
            push_data(&mut ss, &der);
            if *script != p2pk(&key.pubkey) {
                push_data(&mut ss, &key.pubkey);
            }
            sigs.push(ss);
        }
        for (i, s) in tx.inputs.iter_mut().zip(sigs) {
            i.script_sig = s;
        }
        Ok(())
    }

    fn key(&self, script: &[u8]) -> Option<&Key> {
        self.by_script.get(script).map(|&i| &self.keys[i])
    }

    /// The wallet's coins on the chain now: (outpoint, coin), and the height of the index.
    fn coins(&self, idx: &Index) -> (u32, Vec<(OutPoint, Coin)>) {
        let tip = idx.indexed();
        let mut v = Vec::new();
        for (owner, script) in &self.owners {
            for (op, value, height, coinbase) in idx.utxos_of(owner) {
                v.push((op, Coin { value, height, coinbase, pegout: false, script: script.clone() }));
            }
        }
        v.sort_by(|a, b| a.0.cmp(&b.0));
        (tip, v)
    }
}

fn amount(v: u64) -> Value {
    json!(v as f64 / 1e8)
}

fn parse_amount(v: &Value) -> Option<u64> {
    let x = v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok()))?;
    (x >= 0.0 && x < 1e11).then(|| (x * 1e8).round() as u64)
}

fn now() -> u32 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0)
}

/// Kotia Core's wallet: a stake or coinbase is spendable once it is deeper than the maturity (depth > maturity).
fn mature(p: &ChainParams, tip: u32, c: &Coin) -> bool {
    let m = p.value_rules.map_or(0, |v| (v.maturity)(c.height));
    !c.coinbase || tip + 1 > c.height + m
}

fn op_parts(k: &OutPoint) -> (Hash256, u32) {
    (Hash256(k[..32].try_into().unwrap()), u32::from_be_bytes(k[32..].try_into().unwrap()))
}

/// The RPCs of Kotia's wallet; None when the method is not one of them.
pub fn call(view: &ChainView, idx: &Index, w: &Wallet, m: &str, p: &[Value]) -> Option<R> {
    let not_yet = || Err((-28, "the chain is still in its first sync (stage init): no index yet, the wallet cannot answer".to_string()));
    let needs_index = matches!(m, "getbalance" | "getwalletinfo" | "listunspent" | "listtransactions");
    if needs_index && !view.is_live() {
        return Some(not_yet());
    }
    Some(match m {
        "getbalance" => Ok(amount(balances(view, idx, w).0)),
        "getwalletinfo" => {
            let (ok, staked, n) = balances(view, idx, w);
            Ok(json!({"walletname": "chaind", "walletversion": 130000, "total_balance": amount(ok + staked), "balance": amount(ok),
                      "staked_balance": amount(staked), "unconfirmed_balance": 0.0, "immature_balance": 0.0,
                      "txcount": n, "keypoolsize": w.keys.len()}))
        }
        "listunspent" => listunspent(view, idx, w, p),
        "listtransactions" => listtransactions(view, idx, w, p),
        "validateaddress" => Ok(validateaddress(view.params, w, p)),
        "createrawtransaction" => createrawtransaction(view.params, view.stored() + 1, p),
        // the keys are kotsign's (security review B-04): chaind signs nothing
        "signrawtransaction" => Err((-4, "chaind signs nothing: the Kotia keys live in kotsign, which signs only staked blocks and faucet payments".to_string())),
        _ => return None,
    })
}

/// (spendable, staked = not yet mature, number of coins)
fn balances(view: &ChainView, idx: &Index, w: &Wallet) -> (u64, u64, usize) {
    let (tip, coins) = w.coins(idx);
    let (mut ok, mut staked) = (0, 0);
    for (_, c) in &coins {
        if mature(view.params, tip, c) {
            ok += c.value;
        } else {
            staked += c.value;
        }
    }
    (ok, staked, coins.len())
}

fn listunspent(view: &ChainView, idx: &Index, w: &Wallet, p: &[Value]) -> R {
    let minconf = p.first().and_then(|v| v.as_u64()).unwrap_or(1);
    let maxconf = p.get(1).and_then(|v| v.as_u64()).unwrap_or(9_999_999);
    let only: Option<Vec<String>> = match p.get(2) {
        Some(Value::Array(a)) => {
            let mut v = Vec::new();
            for x in a {
                let s = x.as_str().ok_or((-5, "Invalid Kotia address".to_string()))?;
                chaind_core::addr::script_of(view.params, s).ok_or((-5, format!("Invalid Kotia address: {s}")))?;
                v.push(s.to_string());
            }
            Some(v)
        }
        Some(Value::Null) | None => None,
        Some(_) => return Err((-8, "addresses must be an array".into())),
    };
    let (tip, coins) = w.coins(idx);
    let mp = view.mempool.lock().unwrap();
    let mut out = Vec::new();
    for (k, c) in &coins {
        let conf = (tip.saturating_sub(c.height) + 1) as u64;
        if conf < minconf || conf > maxconf || !mature(view.params, tip, c) || mp.spends(k).is_some() {
            continue;
        }
        let key = w.key(&c.script).unwrap();
        if only.as_ref().is_some_and(|a| !a.contains(&key.address)) {
            continue;
        }
        let (txid, vout) = op_parts(k);
        out.push(json!({"txid": txid.to_hex(), "vout": vout, "address": key.address, "account": key.label,
                        "scriptPubKey": hexs(&c.script), "amount": amount(c.value), "confirmations": conf,
                        "spendable": true, "solvable": true}));
    }
    Ok(Value::Array(out))
}

fn validateaddress(p: &ChainParams, w: &Wallet, a: &[Value]) -> Value {
    let a = a.first().and_then(|v| v.as_str()).unwrap_or("");
    let Some(script) = chaind_core::addr::script_of(p, a) else { return json!({"isvalid": false}) };
    let mut v = json!({"isvalid": true, "address": a, "scriptPubKey": hexs(&script), "ismine": false,
                       "iswatchonly": false, "isscript": script.first() == Some(&0xa9)});
    if let Some(k) = w.key(&script) {
        v["ismine"] = json!(true);
        v["pubkey"] = json!(hexs(&k.pubkey));
        v["iscompressed"] = json!(k.pubkey.len() == 33);
        v["account"] = json!(k.label);
    }
    v
}

fn push_data(s: &mut Vec<u8>, d: &[u8]) {
    match d.len() {
        n if n < 0x4c => s.push(n as u8),
        n if n <= 0xff => s.extend([0x4c, n as u8]),
        n => {
            s.push(0x4d);
            s.extend((n as u16).to_le_bytes());
        }
    }
    s.extend_from_slice(d);
}

/// As Kotia Core: version 1, the time now, the inputs unsigned (sequence max, or max-1 with a lock time), the
/// outputs in the order given (an address with its amount; "data" as an OP_RETURN of the hex).
/// `height`: the block it could go into.
fn createrawtransaction(params: &ChainParams, height: u32, p: &[Value]) -> R {
    let ins = p.first().and_then(|v| v.as_array()).ok_or((-8, "Invalid parameter, inputs must be an array".to_string()))?;
    let outs = p.get(1).and_then(|v| v.as_object()).ok_or((-8, "Invalid parameter, outputs must be an object".to_string()))?;
    let lock_time = p.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as u32;
    let seq = if lock_time > 0 { u32::MAX - 1 } else { u32::MAX };
    let mut inputs = Vec::new();
    for i in ins {
        let txid = i["txid"].as_str().and_then(|s| Hash256::from_hex(s).ok()).ok_or((-8, "Invalid parameter, expected txid".to_string()))?;
        let vout = i["vout"].as_u64().filter(|v| *v <= u32::MAX as u64).ok_or((-8, "Invalid parameter, missing vout key".to_string()))? as u32;
        let sequence = i["sequence"].as_u64().map(|s| s as u32).unwrap_or(seq);
        inputs.push(TxIn { prevout: TxOutPoint { txid, vout }, script_sig: Vec::new(), sequence, witness: Vec::new() });
    }
    let mut outputs = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (k, v) in outs {
        if k == "data" {
            let d = v.as_str().and_then(unhex).ok_or((-8, "Data must be hexadecimal string".to_string()))?;
            let mut s = vec![0x6a];
            push_data(&mut s, &d);
            outputs.push(TxOut { value: 0, script_pubkey: s });
            continue;
        }
        let script = chaind_core::addr::script_of(params, k).ok_or((-5, format!("Invalid Kotia address: {k}")))?;
        if crate::pool::unguarded(&script, height) {
            return Err((-5, format!("SegWit is not in use yet: anyone could take coins sent to {k}")));
        }
        if !seen.insert(k.clone()) {
            return Err((-8, format!("Invalid parameter, duplicated address: {k}")));
        }
        let value = parse_amount(v).ok_or((-3, "Invalid amount".to_string()))?;
        outputs.push(TxOut { value, script_pubkey: script });
    }
    let t = Tx { version: 1, time: Some(now()), inputs, outputs, lock_time, txid: Hash256::ZERO, raw: Vec::new(), hogex: false };
    Ok(json!(hexs(&t.encode_legacy())))
}

/// Kotia Core's listtransactions ("*" or an account, count, skip): the wallet's entries of the blocks, oldest first,
/// the newest `count` after skipping the newest `skip`. A stake shows as Kotia Core shows it: a receive of what came
/// back and a send of what was staked, both "generated", the send's fee = the stake reward. Only confirmed
/// transactions; at most HISTORY_BLOCKS blocks back (what the blocks spent comes from the index's undo records).
fn listtransactions(view: &ChainView, idx: &Index, w: &Wallet, p: &[Value]) -> R {
    let account = p.first().and_then(|v| v.as_str()).unwrap_or("*").to_string();
    let count = p.get(1).and_then(|v| v.as_u64()).unwrap_or(10) as usize;
    let skip = p.get(2).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let params = view.params;
    let tip = idx.indexed();
    let want = count + skip;
    let mut rev: Vec<Value> = Vec::new(); // newest first
    let mut h = tip;
    while rev.len() < want && h > 0 && tip - h < HISTORY_BLOCKS {
        let Some(raw) = view.block(h) else { break };
        let b = Block::parse_with(&raw, &params.format).map_err(|e| (-1, e.to_string()))?;
        let Some(spent) = idx.spent_in(h) else { break };
        let spent: HashMap<OutPoint, (u64, Vec<u8>)> = spent.into_iter().collect();
        let mut made: HashMap<OutPoint, (u64, Vec<u8>)> = HashMap::new(); // outputs of this block, for spends inside it
        let mut entries = Vec::new();
        let (id, hd) = (view.id_at(h).ok_or((-1, "header".to_string()))?, view.header(h).ok_or((-1, "header".to_string()))?);
        for (bi, t) in b.txs.iter().enumerate() {
            let mut in_all = 0u64;
            let mut in_mine = 0u64;
            let mut all_mine = !t.is_coinbase();
            if !t.is_coinbase() {
                for i in &t.inputs {
                    let k = outpoint(&i.prevout.txid.0, i.prevout.vout);
                    let (v, s) = match (spent.get(&k), made.get(&k)) {
                        (Some(c), _) => c.clone(),
                        (None, Some(c)) => c.clone(),
                        _ => (0, Vec::new()),
                    };
                    in_all += v;
                    if w.by_script.contains_key(&s) {
                        in_mine += v;
                    } else {
                        all_mine = false;
                    }
                }
            }
            for (n, o) in t.outputs.iter().enumerate() {
                made.insert(outpoint(&t.txid.0, n as u32), (o.value, o.script_pubkey.clone()));
            }
            let out_all: u64 = t.outputs.iter().map(|o| o.value).sum();
            let mine: Vec<(usize, &TxOut, &Key)> = t.outputs.iter().enumerate().filter_map(|(n, o)| w.key(&o.script_pubkey).map(|k| (n, o, k))).collect();
            if in_mine == 0 && mine.is_empty() {
                continue;
            }
            let conf = tip - h + 1;
            let time = t.time.unwrap_or(hd.time);
            let base = |e: Value| -> Value {
                let mut e = e;
                e["confirmations"] = json!(conf);
                e["blockhash"] = json!(id.to_hex());
                e["blockindex"] = json!(bi);
                e["blocktime"] = json!(hd.time);
                e["txid"] = json!(t.txid.to_hex());
                e["walletconflicts"] = json!([]);
                e["time"] = json!(time);
                e["timereceived"] = json!(time);
                e
            };
            if t.is_coinstake() && in_mine > 0 {
                let reward = out_all.saturating_sub(in_all);
                // as Kotia Core: per output back (a split stake has two) a receive and a send (fee = the reward),
                // then a send of the empty first output
                for (n, o, k) in &mine {
                    entries.push(base(json!({"account": k.label, "address": k.address, "category": "receive", "amount": amount(o.value),
                                             "label": k.label, "vout": n, "generated": true})));
                }
                for (n, o, k) in &mine {
                    entries.push(base(json!({"account": "", "address": k.address, "category": "send", "amount": -(o.value as f64) / 1e8,
                                             "label": k.label, "vout": n, "fee": amount(reward), "generated": true, "abandoned": false})));
                }
                entries.push(base(json!({"account": "", "category": "send", "amount": 0.0, "vout": 0, "fee": amount(reward),
                                         "generated": true, "abandoned": false})));
            } else if t.is_coinbase() {
                for (n, o, k) in &mine {
                    let cat = if conf > params.value_rules.map_or(0, |v| (v.maturity)(h)) { "generate" } else { "immature" };
                    entries.push(base(json!({"account": k.label, "address": k.address, "category": cat, "amount": amount(o.value),
                                             "label": k.label, "vout": n, "generated": true})));
                }
            } else if in_mine > 0 {
                let fee = if all_mine { in_all.saturating_sub(out_all) } else { 0 };
                for (n, o) in t.outputs.iter().enumerate() {
                    if w.by_script.contains_key(&o.script_pubkey) {
                        continue; // change
                    }
                    let mut e = json!({"account": "", "category": "send", "amount": -(o.value as f64) / 1e8, "vout": n,
                                       "fee": -(fee as f64) / 1e8, "abandoned": false});
                    if let Some((_, a)) = chaind_core::addr::address_of(params, &o.script_pubkey) {
                        e["address"] = json!(a);
                    }
                    entries.push(base(e));
                }
            } else {
                for (n, o, k) in &mine {
                    entries.push(base(json!({"account": k.label, "address": k.address, "category": "receive", "amount": amount(o.value),
                                             "label": k.label, "vout": n})));
                }
            }
        }
        if account != "*" {
            entries.retain(|e| e["account"] == account.as_str());
        }
        rev.extend(entries.into_iter().rev());
        h -= 1;
    }
    let mut out: Vec<Value> = rev.into_iter().skip(skip).take(count).collect();
    out.reverse();
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::KOTIA_MAIN;
    use chaind_core::module::Progress;
    use chaind_core::ram::Pool;
    use chaind_core::store::ChainStore;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;

    /// A Kotia coinbase-shaped transaction paying `outputs` (PPCoin layout), parsed back.
    fn coinbase(time: u32, outputs: &[(u64, Vec<u8>)]) -> Tx {
        let mut v = 1i32.to_le_bytes().to_vec();
        v.extend(time.to_le_bytes());
        v.push(1);
        v.extend([0u8; 32]);
        v.extend(0xffff_ffffu32.to_le_bytes());
        v.push(0);
        v.extend(0xffff_ffffu32.to_le_bytes());
        v.push(outputs.len() as u8);
        for (val, s) in outputs {
            v.extend(val.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend(0u32.to_le_bytes());
        Tx::parse_with(&v, &KOTIA_MAIN.format).unwrap()
    }

    #[test]
    fn the_wallet_lists_builds_and_signs_as_kotia_core() {
        let d = std::env::temp_dir().join(format!("chaind-kot-wallet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = &KOTIA_MAIN;
        // a throwaway test key (never a real one): 32 bytes of 0x11, compressed
        let mut payload = vec![0x11u8; 32];
        payload.push(1);
        let wif = chaind_core::addr::base58check_encode(p.wif_version, &payload);
        let w = Wallet::from_text(p, &format!("# test\n{wif} 2026-01-01T00:00:00Z label=te%73t # addr=x\n")).unwrap();
        assert_eq!(w.keys.len(), 1);
        assert_eq!(w.keys[0].label, "test");
        let me = w.keys[0].address.clone();
        let mine = p2pkh(&w.keys[0].pubkey);

        let progress = Arc::new(Progress::default());
        let pool = Arc::new(Pool::new(1 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(chaind_core::mempool::Mempool::new("kotia", pool.clone(), 1000)));
        let view = ChainView { chain: "kotia".into(), params: p, dir: d.clone(), store: Arc::new(ChainStore::open(&d).unwrap()), progress: progress.clone(), mem: pool, mempool, blocks_out: Default::default() };
        let idx = Index::open(&d).unwrap();
        let cb = coinbase(1_700_000_000, &[(5_000_000_000, mine.clone()), (7, p2pk(&w.keys[0].pubkey))]);
        let mut u = crate::index::Undo::default();
        let mut wt = idx.env.write_txn().unwrap();
        idx.apply_tx(&mut wt, &cb, 10, &mut u).unwrap();
        idx.set_indexed(&mut wt, 10_000).unwrap(); // deep enough to be mature
        wt.commit().unwrap();

        // stage Init: the coin calls refuse, validateaddress answers
        assert_eq!(call(&view, &idx, &w, "getbalance", &[]).unwrap().unwrap_err().0, -28);
        let v = call(&view, &idx, &w, "validateaddress", &[json!(me)]).unwrap().unwrap();
        assert_eq!((v["isvalid"].clone(), v["ismine"].clone(), v["account"].clone()), (json!(true), json!(true), json!("test")));
        progress.live.store(true, Ordering::SeqCst);

        // both scripts of the key count (P2PKH and P2PK)
        assert_eq!(call(&view, &idx, &w, "getbalance", &[]).unwrap().unwrap(), json!(50.00000007));
        let un = call(&view, &idx, &w, "listunspent", &[json!(1), json!(9_999_999), json!([me])]).unwrap().unwrap();
        assert_eq!(un.as_array().unwrap().len(), 2);
        assert!(call(&view, &idx, &w, "listunspent", &[json!(1), json!(9_999_999), json!(["nonsense"])]).unwrap().is_err());

        // build and sign a payment of the P2PKH coin: complete, and it passes the script check inside
        let other = chaind_core::addr::address_of(p, &p2pkh(&[2u8; 33])).unwrap().1;
        let raw = call(&view, &idx, &w, "createrawtransaction", &[json!([{"txid": cb.txid.to_hex(), "vout": 0}]), json!({other.clone(): 49.99, "data": "abcd"})])
            .unwrap()
            .unwrap();
        // chaind signs nothing (security review B-04): the RPC is refused, with secret keys too
        assert_eq!(call(&view, &idx, &w, "signrawtransaction", &[raw.clone()]).unwrap().unwrap_err().0, -4);
        // kotsign's signing (sign_legacy) of it: complete, and it passes the script check
        let mut t = Tx::parse_with(&unhex(raw.as_str().unwrap()).unwrap(), &p.format).unwrap();
        w.sign_legacy(&mut t, std::slice::from_ref(&mine)).unwrap();
        let t = Tx::parse_with(&t.encode_legacy(), &p.format).unwrap();
        assert_eq!(t.outputs[0].value, 4_999_000_000);
        assert_eq!(t.outputs[1].script_pubkey, vec![0x6a, 2, 0xab, 0xcd]);
        let sp = [chaind_core::consensus::Spent { value: 5_000_000_000, script: &mine, height: 10, coinbase: true, pegout: false }];
        chaind_core::consensus::tx_scripts(p, &t, &sp, 10_000, crate::kotia::script_flags(t.time.unwrap(), 10_000)).unwrap();
        // a coin that is not the wallet's is not signed; the public wallet signs nothing
        let mut t2 = t.clone();
        assert!(w.sign_legacy(&mut t2, &[p2pkh(&[2u8; 33])]).is_err());
        let pw = Wallet::from_text(p, &w.export_public()).unwrap();
        assert!(pw.sign_legacy(&mut t2, std::slice::from_ref(&mine)).unwrap_err().contains("no secret"));
        assert_eq!(call(&view, &idx, &pw, "getbalance", &[]).unwrap().unwrap(), json!(50.00000007), "the public wallet still knows its coins");
        // another module's method is not the wallet's
        assert!(call(&view, &idx, &w, "getblockcount", &[]).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}
