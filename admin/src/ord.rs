//! Ordinals in the Arcade wallet (plan /state/log/ord-tool-plan-2026-12-11.md, user 2026-12-11 "Ja, so bauen"):
//! the tab "Ordinals" on tLTC and tBTC. This file: what the page shows (own inscriptions, tokens, runes, names) and
//! the content of one inscription for its preview. Everything is read from chaind's share port of the chain
//! (ord_*, ltc20_/brc20_, ltcnames_/sns_, litemaps_/bitmap_).
//!
//! Ord works on the native SegWit address only (user 2026-12-11); the page sends that one. The content is never served
//! as a page of its own: the browser gets text or base64 inside JSON and shows images only as <img> (no scripts run there).

use serde_json::{json, Value};

use crate::waiting::{Choice, Need, Picked, Row};

/// One chain with Ordinals (its protocols' RPC prefixes on chaind)
pub struct Net {
    pub net: &'static str,
    pub unit: &'static str,
    pub tokens: &'static str,
    pub names: &'static str,
    pub maps: &'static str,
    pub token_name: &'static str,
    pub map_suffix: &'static str,
}

pub const NETS: &[Net] = &[
    Net { net: "ltctest", unit: "tLTC", tokens: "ltc20_", names: "ltcnames_", maps: "litemaps_", token_name: "LTC-20", map_suffix: ".litemap" },
    Net { net: "btctest", unit: "tBTC", tokens: "brc20_", names: "sns_", maps: "bitmap_", token_name: "BRC-20", map_suffix: ".bitmap" },
    // Litecoin main (Nutzer 2026-12-20: Ordinals-Werkzeuge auch auf LTC main, fuer alle; chaind ltcmain hat Ord + Protokolle)
    LTC_MB,
];

/// Largest content the preview loads (a standard reveal holds at most about 397,000 bytes)
pub const MAX_PREVIEW: usize = 400_000;
/// Inscriptions shown per address
const MAX_LIST: usize = 200;

/// The chain node (in tests a stand-in)
pub trait Node {
    fn call(&self, method: &str, params: Value) -> Result<Value, String>;
}

struct Live {
    port: &'static str,
    /// Bitcoin: no Ordinals index there (user 2026-12-22), its coins come from the chain's own coin index
    plain: Option<&'static str>,
}

/// The coins of an address in the form of ord_outputs_address, for a chain without an Ordinals index
fn plain_outputs(coins: &Value, script: &str) -> Value {
    let list: Vec<Value> = coins["coins"].as_array().cloned().unwrap_or_default().into_iter()
        .filter(|c| !(c["coinbase"] == true && c["confirmations"].as_u64().unwrap_or(0) < 100))
        .map(|c| json!({"outpoint": format!("{}:{}", c["txid"].as_str().unwrap_or(""), c["vout"]), "value": c["sats"], "script_pubkey": script,
            "confirmations": c["confirmations"], "spent": false, "indexed": true, "inscriptions": [], "runes": {}}))
        .collect();
    json!({"outputs": list, "more": false})
}

impl Node for Live {
    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        if let (Some(net), "ord_outputs_address") = (self.plain, method) {
            let a = params[0].as_str().unwrap_or("");
            let script = crate::wallets::script_to(crate::wallets::params(net).ok_or("unknown chain")?, a)?;
            return Ok(plain_outputs(&crate::wallets::share_rpc(self.port, "getaddresscoins", json!([[a]]))?, &script));
        }
        crate::wallets::share_rpc(self.port, method, params)
    }
}

pub fn net(name: &str) -> Option<&'static Net> {
    NETS.iter().find(|n| n.net == name)
}

/// Litecoin main: erst nur fuer MoonBrix (/api/ord/mb), seit 2026-12-20 auch das Ord-Werkzeug (Nutzer)
pub const LTC_MB: Net = Net { net: "ltc", unit: "LTC", tokens: "ltc20_", names: "ltcnames_", maps: "litemaps_", token_name: "LTC-20", map_suffix: ".litemap" };

/// Bitcoin: only MoonBrix, none of the Ordinals tools (user 2026-12-25)
const BTC_MB: Net = Net { net: "btc", unit: "BTC", tokens: "", names: "", maps: "", token_name: "", map_suffix: "" };

pub(crate) fn live(n: &Net) -> Result<impl Node, String> {
    let plain = (n.net == BTC_MB.net).then_some(BTC_MB.net);
    Ok(Live { port: crate::wallets::own_port(n.net).ok_or("this chain is not an own node here")?, plain })
}

/// Own money of the address that waits for its block, for a refusal ("Not enough free ..."): empty when nothing waits
fn waits(node: &dyn Node, n: &Net, address: &str) -> String {
    waits_but(node, n, address, &[])
}

/// The same without the change that was counted already
fn waits_but(node: &dyn Node, n: &Net, address: &str, counted: &[Value]) -> String {
    let coins = node.call("getaddresscoins", json!([address])).ok().and_then(|r| r["coins"].as_array().cloned()).unwrap_or_default();
    crate::waiting::note(&coins, counted, n.unit)
}

/// The change of own transactions that still wait for their block, as inputs (waiting.rs change: never money from others,
/// never from a coin with an inscription or runes, and no more than may wait in a row)
fn waiting_change(node: &dyn Node, n: &Net, address: &str, mine: &str, room: crate::waiting::Room) -> Result<Vec<Value>, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let ask = |m: &str, q: Value| node.call(m, q);
    let mark = |l: &mut Vec<Value>| crate::ordguard::mark(n.net, l, &|calls| Ok(calls.iter().map(|(m, q)| node.call(m, q.clone())).collect()));
    let l = crate::waiting::change(&ask, p, address, &[], &mark, Some(room))?;
    Ok(l.iter().map(|c| json!({"txid": c["txid"], "vout": c["vout"], "amount": c["sats"], "script": mine, "sequence": SEQ})).collect())
}

/// A native SegWit address (witness v0, 20 bytes) of this chain
fn segwit_address(n: &Net, a: &str) -> Result<String, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let script = crate::wallets::script_to(p, a.trim()).map_err(|_| "Invalid address".to_string())?;
    if script.len() != 44 || !script.starts_with("0014") {
        return Err("Ordinals use the Native SegWit address only".into());
    }
    Ok(a.trim().to_ascii_lowercase())
}

/// Where an inscription or runes may go (user 2026-12-22): a native SegWit address only, never Legacy, P2SH or Taproot -
/// there this wallet and many others would not see them. -> the output script
fn ord_recipient(n: &Net, to: &str) -> Result<String, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let script = crate::wallets::script_to(p, to).map_err(|_| "Invalid recipient address".to_string())?;
    if script.len() != 44 || !script.starts_with("0014") {
        return Err(format!("Inscriptions and runes go to Native SegWit addresses only ({}1q…).", p.bech32_hrp.unwrap_or("")));
    }
    Ok(script)
}

/// How long each inscription of an address lies there (confirmations of its coin). The index names them in no order of time
/// (chaind ord_address: by the id of the coin). Only the first 1,000 coins are read; an address with more keeps that order
fn since(node: &dyn Node, address: &str, count: usize) -> std::collections::HashMap<String, u64> {
    let mut at = std::collections::HashMap::new();
    if !(2..=1000).contains(&count) {
        return at;
    }
    let r = node.call("ord_outputs_address", json!([address, "inscribed", Value::Null])).unwrap_or_default();
    for o in r["outputs"].as_array().into_iter().flatten() {
        for id in o["inscriptions"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            at.insert(id.to_string(), o["confirmations"].as_u64().unwrap_or(0));
        }
    }
    at
}

/// Everything the tab shows for one address, the newest inscription first
pub fn view(node: &dyn Node, n: &Net, address: &str) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let status = node.call("ord_status", json!([]))?;
    let a = node.call("ord_address", json!([address]))?;
    let mut ids: Vec<String> = a["inscriptions"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let total = ids.len();
    let at = since(node, &address, total);
    let age = |id: &str| at.get(id).copied().unwrap_or(u64::MAX);
    ids.sort_by_key(|id| age(id));
    // names of this chain's name system, in one call
    let mut names = std::collections::HashMap::new();
    for chunk in ids.chunks(500) {
        if let Ok(r) = node.call(&format!("{}by_inscriptions", n.names), json!([{"inscription_ids": chunk}])) {
            for x in r["names"].as_array().cloned().unwrap_or_default() {
                if let (Some(id), false) = (x["inscription_id"].as_str(), x["name"].is_null()) {
                    names.insert(id.to_string(), x["name"].clone());
                }
            }
        }
    }
    let mut list = Vec::new();
    let mut maps = Vec::new();
    for id in ids.iter().take(MAX_LIST) {
        let i = node.call("ord_inscription", json!([id]))?;
        if i.is_null() {
            continue;
        }
        let text = i["content_type"].as_str().is_some_and(|c| c.starts_with("text/plain"));
        // a block claim (.litemap / .bitmap): only text inscriptions can be one
        let map = if text { node.call(&format!("{}by_inscription", n.maps), json!([{"inscription_id": id}])).ok().filter(|m| !m.is_null()) } else { None };
        if let Some(m) = &map {
            maps.push(json!({"inscription_id": id, "claim": m}));
        }
        // a delegate (e.g. a rune's picture) has no content type of its own: the one of the inscription it points to
        let delegate = i["content_type"].is_null() && !i["effective_content_type"].is_null();
        let ct = if delegate { i["effective_content_type"].clone() } else { i["content_type"].clone() };
        list.push(json!({"id": id, "number": i["number"], "height": i["height"], "content_type": ct, "delegate": delegate, "rune": i["rune"],
            "content_length": i["content_length"], "satpoint": i["satpoint"], "value": i["value"], "charms": i["charms"],
            "name": names.get(id), "map": map.is_some()}));
    }
    if !at.is_empty() {
        // several from one block: the higher number is the younger one
        list.sort_by_key(|i| (age(i["id"].as_str().unwrap_or("")), std::cmp::Reverse(i["number"].as_i64().unwrap_or(i64::MIN))));
    }
    let tokens = node.call(&format!("{}address_balances", n.tokens), json!([{"address": address}])).map(|r| r["balances"].clone()).unwrap_or(json!([]));
    // transfer inscriptions that are still good for one sending (Website-Plan 2026-12-26, C9); a used one stays in the wallet
    // as a picture without value. None: the index said nothing, then the page says nothing either
    let transfers = match node.call(&format!("{}get_valid_tx_notes_of_wallet", n.tokens), json!([{"address": address}])) {
        Ok(r) => r["unused_txes"].clone(),
        Err(e) if e.contains("no unused tx") => json!([]),
        Err(_) => Value::Null,
    };
    // a rune's picture (2026-12-20): the inscription of its etching, ord's "parent" (with a picture, a delegate to it)
    let mut rune_pictures = serde_json::Map::new();
    for r in a["runes_balances"].as_array().map(|l| &l[..]).unwrap_or(&[]).iter().take(MAX_LIST) {
        let Some(name) = r[0].as_str() else { continue };
        if let Some(p) = node.call("ord_rune", json!([name])).ok().and_then(|e| e["parent"].as_str().map(String::from)) {
            rune_pictures.insert(name.to_string(), json!(p));
        }
    }
    Ok(json!({"chain": n.net, "address": address, "tip": status["height"], "inscriptions": list, "total": total,
        "more": total > MAX_LIST, "tokens": tokens, "transfers": transfers, "token_name": n.token_name, "runes": a["runes_balances"], "rune_pictures": rune_pictures,
        "names": names.iter().map(|(id, v)| json!({"inscription_id": id, "name": v})).collect::<Vec<_>>(), "maps": maps,
        "map_suffix": n.map_suffix, "unit": n.unit}))
}

/// The content of one inscription for the preview: text as text, anything else base64 (shown only as an image or offered
/// as a download)
pub fn content(node: &dyn Node, id: &str) -> Result<Value, String> {
    if id.len() > 80 || !id.chars().all(|c| c.is_ascii_hexdigit() || c == 'i') {
        return Err("invalid inscription id".into());
    }
    let c = node.call("ord_content", json!([id]))?;
    if c.is_null() {
        return Err("no such inscription".into());
    }
    let body = hex::decode(c["body"].as_str().unwrap_or("")).map_err(|_| "content unreadable".to_string())?;
    if body.len() > MAX_PREVIEW {
        return Ok(json!({"content_type": c["content_type"], "size": body.len(), "too_large": true}));
    }
    let ct = c["content_type"].as_str().unwrap_or("");
    let encoded = !c["content_encoding"].is_null();
    let text = if !encoded && (ct.starts_with("text/") || ct.starts_with("application/json")) { String::from_utf8(body.clone()).ok() } else { None };
    Ok(match text {
        Some(t) => json!({"content_type": ct, "size": body.len(), "text": t}),
        None => json!({"content_type": ct, "content_encoding": c["content_encoding"], "size": body.len(), "base64": b64(&body)}),
    })
}

fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

// ------------------------------------------------------------------ Inscribe (commit + reveal)
//
// The box builds both transactions, the browser recomputes the commit address from its own key and the content (ordtx.js
// commitFor), checks that it is the one offered, and signs. Taproot stays in the background: the commit output is the
// only Taproot output, the reveal spends it at once to the SegWit address.

use k256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use k256::elliptic_curve::PrimeField;
use sha2::{Digest, Sha256};

/// ord's TARGET_POSTAGE: the inscribed output holds 10,000 sat (as ord and ord-litecoin)
pub const POSTAGE: u64 = 10_000;
/// Bitcoin Core / Litecoin Core MAX_STANDARD_TX_WEIGHT: larger transactions are not relayed
pub const MAX_STANDARD_TX_WEIGHT: u64 = 400_000;
/// Sequence of every input here (RBF signalled, as ord)
const SEQ: u64 = 0xffff_fffd;

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().into()
}

fn tagged(tag: &str, parts: &[&[u8]]) -> [u8; 32] {
    let t = sha(&[tag.as_bytes()]);
    let mut all: Vec<&[u8]> = vec![&t, &t];
    all.extend_from_slice(parts);
    sha(&all)
}

pub fn varint(n: u64) -> Vec<u8> {
    match n {
        0..=0xfc => vec![n as u8],
        0xfd..=0xffff => [&[0xfd][..], &(n as u16).to_le_bytes()].concat(),
        0x1_0000..=0xffff_ffff => [&[0xfe][..], &(n as u32).to_le_bytes()].concat(),
        _ => [&[0xff][..], &n.to_le_bytes()].concat(),
    }
}

/// Minimal script push
fn push(d: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(d.len() + 5);
    match d.len() {
        0 => o.push(0),
        1..=75 => o.push(d.len() as u8),
        76..=0xff => o.extend_from_slice(&[0x4c, d.len() as u8]),
        0x100..=0xffff => {
            o.push(0x4d);
            o.extend_from_slice(&(d.len() as u16).to_le_bytes());
        }
        _ => {
            o.push(0x4e);
            o.extend_from_slice(&(d.len() as u32).to_le_bytes());
        }
    }
    o.extend_from_slice(d);
    o
}

/// The reveal script (as ordtx.js envelope): <x> OP_CHECKSIG OP_FALSE OP_IF "ord" 01 <type> 00 <body in 520 pieces> OP_ENDIF
pub fn envelope(x: &[u8; 32], content_type: &str, body: &[u8]) -> Vec<u8> {
    envelope_tags(x, content_type, body, &[])
}

/// The same with more tags after the content type (as ordtx.js envelope; e.g. 13 = rune commitment)
pub fn envelope_tags(x: &[u8; 32], content_type: &str, body: &[u8], tags: &[(u8, &[u8])]) -> Vec<u8> {
    let mut s = push(x);
    s.push(0xac);
    s.extend_from_slice(&[0x00, 0x63]);
    s.extend(push(b"ord"));
    if !content_type.is_empty() {
        s.extend(push(&[1]));
        s.extend(push(content_type.as_bytes()));
    }
    for (t, v) in tags {
        for c in v.chunks(520) {
            s.extend(push(&[*t]));
            s.extend(push(c));
        }
    }
    if !body.is_empty() {
        s.push(0);
        for c in body.chunks(520) {
            s.extend(push(c));
        }
    }
    s.push(0x68);
    s
}

pub fn tap_leaf(script: &[u8]) -> [u8; 32] {
    tagged("TapLeaf", &[&[0xc0], &varint(script.len() as u64), script])
}

/// Q = lift_x(x) + hashTapTweak(x || root)·G -> (x(Q), parity of Q)
pub fn tweak(x: &[u8; 32], root: Option<&[u8; 32]>) -> Result<([u8; 32], u8), String> {
    let mut enc = [0u8; 33];
    enc[0] = 2;
    enc[1..].copy_from_slice(x);
    let ep = k256::EncodedPoint::from_bytes(enc).map_err(|_| "not a key")?;
    let p: Option<k256::AffinePoint> = k256::AffinePoint::from_encoded_point(&ep).into();
    let p = p.ok_or("not a key on the curve")?;
    let t = match root {
        Some(r) => tagged("TapTweak", &[x, r]),
        None => tagged("TapTweak", &[x]),
    };
    let t: Option<k256::Scalar> = k256::Scalar::from_repr(t.into()).into();
    let t = t.ok_or("tweak out of range")?;
    let q = (k256::ProjectivePoint::from(p) + k256::ProjectivePoint::GENERATOR * t).to_affine().to_encoded_point(true);
    let b = q.as_bytes();
    let mut out = [0u8; 32];
    out.copy_from_slice(&b[1..33]);
    Ok((out, b[0] & 1))
}

/// Commit output of an envelope: (scriptPubKey, control block)
pub fn commit_of(x: &[u8; 32], script: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let (q, parity) = tweak(x, Some(&tap_leaf(script)))?;
    let spk = [&[0x51, 0x20][..], &q].concat();
    let control = [&[0xc0 | parity][..], x].concat();
    Ok((spk, control))
}

/// Weight of the reveal: one input (witness = 64-byte signature, script, control block), one P2WPKH output
pub fn reveal_weight(script: &[u8], control: &[u8]) -> u64 {
    // base: version 4, 1 input (36 + 1 + 4), 1 output (8 + 1 + 22), locktime 4
    let base = 4 + 1 + 41 + 1 + 31 + 4;
    let wit = 1 + 1 + 64 + varint(script.len() as u64).len() + script.len() + 1 + control.len();
    (base * 4 + 2 + wit) as u64
}

/// Txid of a transaction in offer form (without witness: the commit's txid is known before signing)
pub fn txid_of(tx: &Value) -> Result<String, String> {
    let mut b = Vec::new();
    b.extend_from_slice(&(tx["version"].as_u64().unwrap_or(2) as u32).to_le_bytes());
    let ins = tx["inputs"].as_array().ok_or("inputs")?;
    b.extend(varint(ins.len() as u64));
    for i in ins {
        let mut t = hex::decode(i["txid"].as_str().unwrap_or("")).map_err(|_| "txid")?;
        if t.len() != 32 {
            return Err("txid".into());
        }
        t.reverse();
        b.extend(t);
        b.extend_from_slice(&(i["vout"].as_u64().ok_or("vout")? as u32).to_le_bytes());
        b.push(0);
        b.extend_from_slice(&(i["sequence"].as_u64().unwrap_or(0xffff_ffff) as u32).to_le_bytes());
    }
    let outs = tx["outputs"].as_array().ok_or("outputs")?;
    b.extend(varint(outs.len() as u64));
    for o in outs {
        b.extend_from_slice(&o["value"].as_u64().ok_or("value")?.to_le_bytes());
        let s = hex::decode(o["script"].as_str().unwrap_or("")).map_err(|_| "script")?;
        b.extend(varint(s.len() as u64));
        b.extend(s);
    }
    b.extend_from_slice(&(tx["locktime"].as_u64().unwrap_or(0) as u32).to_le_bytes());
    let mut h = sha(&[&sha(&[&b])]);
    h.reverse();
    Ok(hex::encode(h))
}

/// Coins of the address that carry neither inscriptions nor runes, confirmed and indexed by Ord: only these pay fees
pub fn clean_coins(node: &dyn Node, address: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut after = Value::Null;
    for _ in 0..50 {
        let r = node.call("ord_outputs_address", json!([address, "cardinal", after]))?;
        for o in r["outputs"].as_array().cloned().unwrap_or_default() {
            let clean = o["indexed"] == true && o["spent"] == false && o["confirmations"].as_u64().unwrap_or(0) > 0
                && o["inscriptions"].as_array().is_none_or(|a| a.is_empty()) && o["runes"].as_object().is_none_or(|m| m.is_empty());
            if !clean {
                continue;
            }
            let (txid, vout) = o["outpoint"].as_str().and_then(|s| s.split_once(':')).ok_or("outpoint")?;
            out.push(json!({"txid": txid, "vout": vout.parse::<u64>().map_err(|_| "vout")?, "amount": o["value"], "script": o["script_pubkey"], "sequence": SEQ}));
        }
        if r["more"] != true {
            break;
        }
        after = r["next"].clone();
    }
    Ok(out)
}

fn vsize(weight: u64) -> u64 {
    weight.div_ceil(4)
}
/// Fee for `vbytes` at `rate` sat/vByte, as the page computes for coins (vByte x rate, rounded up, + 1)
fn fee_at(vbytes: u64, rate: f64) -> u64 {
    (vbytes as f64 * rate).ceil() as u64 + 1
}

/// Offer to inscribe: commit (clean SegWit coins -> Taproot commit + change) and reveal (commit -> SegWit address).
/// x: the account's BIP86 x-only key (hex, from the browser). Returns both transactions; the reveal's input is the
/// commit's txid (SegWit: known before signing).
/// `parent`: id of an inscription on the same SegWit address that becomes the parent (tag 3; LTC-20 self-mint, user
/// 2026-12-20): the reveal also spends its coin and gives it back unchanged (see `parent_coin`).
/// `dest`: the reveal goes to this address instead (one of the account's old arcade addresses, see `old_transfer`).
/// `row`: what stands before it in the same undertaking (waiting.rs).
#[allow(clippy::too_many_arguments)]
pub fn inscribe_offer(node: &dyn Node, n: &Net, address: &str, x: &str, content_type: &str, body: &[u8], parent: Option<&str>, dest: Option<&str>, rate: f64, row: &Row) -> Result<Value, String> {
    let xb: [u8; 32] = hex::decode(x).ok().and_then(|v| v.try_into().ok()).ok_or("x-only key: 32 bytes hex")?;
    if content_type.is_empty() || content_type.len() > 255 || content_type.chars().any(|c| c.is_control()) {
        return Err("Content type missing or invalid".into());
    }
    if body.is_empty() {
        return Err("Nothing to inscribe".into());
    }
    let parent = parent.map(str::trim).filter(|p| !p.is_empty());
    let (script, coin) = match parent {
        None => (envelope(&xb, content_type, body), None),
        Some(id) => {
            let (tag, coin) = parent_coin(node, n, address, id)?;
            (envelope_tags(&xb, content_type, body, &[(3, &tag)]), Some(coin))
        }
    };
    let mut note = json!({"kind": "inscription", "content_type": content_type, "size": body.len()});
    if let Some(id) = parent {
        note["parent"] = json!(id);
    }
    let mut v = envelope_offer(node, n, address, &xb, &script, note, coin.as_ref(), dest, Keep::Postage, rate, row)?;
    v["inscription_id"] = json!(format!("{}i0", v["reveal_txid"].as_str().unwrap_or("")));
    if let Some(id) = parent {
        v["parent"] = json!(id);
    }
    Ok(v)
}

/// Weight a parent adds to the reveal: one P2WPKH input (41 bytes + witness of 108: 72-byte signature, 33-byte key)
/// and one P2WPKH output (31 bytes) that gives the parent back
const PARENT_WU: u64 = 41 * 4 + 108 + 31 * 4;

/// The parent of a new inscription (LTC-20 self-mint): its tag-3 value and its coin, to be spent in the reveal.
/// Only `<txid>i0`: for index 0 the value is the bare txid (internal byte order), which ord and the LTC-20 reference
/// read alike (for other indexes they differ: little- vs big-endian). The coin must be on the SegWit address,
/// confirmed, and carry only this inscription and no runes; the reveal gives it back with its full value.
fn parent_coin(node: &dyn Node, n: &Net, address: &str, id: &str) -> Result<(Vec<u8>, Value), String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    let txid = id.strip_suffix("i0").filter(|t| t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit()))
        .ok_or("The parent must be an inscription id ending in i0.")?;
    let mut tag = hex::decode(txid).map_err(|_| "parent id")?;
    tag.reverse();
    let i = node.call("ord_inscription", json!([id]))?;
    if i.is_null() {
        return Err("The parent inscription is not in the index (yet).".into());
    }
    let sp = i["satpoint"].as_str().unwrap_or("");
    let mut parts = sp.split(':');
    let (ptx, pvout, offset) = (parts.next().unwrap_or(""), parts.next().and_then(|v| v.parse::<u64>().ok()).ok_or("satpoint")?,
        parts.next().and_then(|v| v.parse::<u64>().ok()).ok_or("satpoint")?);
    let o = node.call("ord_output", json!([format!("{ptx}:{pvout}")]))?;
    if o["script_pubkey"].as_str() != Some(mine.as_str()) || o["spent"] != false {
        return Err("The parent inscription is not on your SegWit address (or is being sent).".into());
    }
    if o["indexed"] != true || o["confirmations"].as_u64().unwrap_or(0) == 0 {
        return Err("The parent inscription waits for its block – try again after the next block.".into());
    }
    if o["runes"].as_object().is_some_and(|m| !m.is_empty()) {
        return Err("The coin of the parent inscription also holds runes – not used.".into());
    }
    if o["inscriptions"].as_array().is_none_or(|a| a.len() != 1 || a[0].as_str() != Some(id)) {
        return Err("The coin of the parent inscription holds other inscriptions too – not used.".into());
    }
    let value = o["value"].as_u64().ok_or("value")?;
    Ok((tag, json!({"txid": ptx, "vout": pvout, "amount": value, "script": mine, "sequence": SEQ, "offset": offset})))
}

/// The reveal with a parent: commit first (the new inscription must sit on input 0, else ord calls it vindicated and
/// LTC-20 ignores it), the parent's coin second; output 0 the new inscription, output 1 the parent back, full value.
/// The reveal fee (from the commit) is taken at the end of the sat flow, so the parent's sat moves by `fee` inside
/// output 1: refused when it would fall out of it.
fn with_parent(reveal: &mut Value, coin: &Value, mine: &str) -> Result<(), String> {
    let fee = reveal["fee"].as_u64().unwrap_or(0);
    let value = coin["amount"].as_u64().unwrap_or(0);
    if coin["offset"].as_u64().unwrap_or(u64::MAX).saturating_add(fee) >= value {
        return Err("The reveal fee is too high for the coin of the parent inscription (its sat would go to the fee) – choose a lower fee.".into());
    }
    let mut c = coin.clone();
    c.as_object_mut().map(|m| m.remove("offset"));
    reveal["inputs"].as_array_mut().ok_or("inputs")?.push(c);
    reveal["outputs"].as_array_mut().ok_or("outputs")?.push(json!({"value": value, "script": mine}));
    Ok(())
}

/// What the reveal's output holds. An inscription lies on it, so it gets ord's POSTAGE. A MoonBrix command lies on no
/// coin: the least the chain relays is enough, and all above the fee comes back (user 2026-12-25)
#[derive(Clone, Copy, PartialEq)]
pub enum Keep {
    Postage,
    Least,
}

/// Commit and reveal for any tapscript `script` whose leaf `<x> OP_CHECKSIG ...` the account's BIP86 key `xb` signs
/// (an ord envelope, or a MoonBrix envelope: mbx.rs). Clean SegWit coins of `address` -> Taproot commit + change; the
/// reveal spends the commit to `address` with what `keep` says. `note`: what the commit carries (Recover), "script" and "leaf"
/// are added. A commit for exactly this script that waits already is finished (phase "reveal"), no new commit.
/// `parent`: the coin of a parent inscription (`parent_coin`), spent as the reveal's second input and given back.
/// `dest`: where the reveal's output goes, else `address`. `row`: what stands before it in the same undertaking.
#[allow(clippy::too_many_arguments)]
pub fn envelope_offer(node: &dyn Node, n: &Net, address: &str, xb: &[u8; 32], script: &[u8], note: Value, parent: Option<&Value>, dest: Option<&str>, keep: Keep, rate: f64, row: &Row) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    check_rate(n, rate)?;
    let (spk, control) = commit_of(xb, script)?;
    let lands = dest.map_or(Ok(mine.clone()), |d| crate::wallets::script_to(p, d))?;
    let rw = reveal_weight(script, &control) + if parent.is_some() { PARENT_WU } else { 0 } + (lands.len() / 2).saturating_sub(22) as u64 * 4;
    if rw > MAX_STANDARD_TX_WEIGHT {
        return Err(format!("Too large: the reveal would weigh {rw} WU, the limit is {MAX_STANDARD_TX_WEIGHT} WU (about {} bytes too many).", rw - MAX_STANDARD_TX_WEIGHT));
    }
    let least = match keep {
        Keep::Postage => POSTAGE,
        Keep::Least => crate::wallets::dust_hex(n.net, &lands),
    };
    let reveal_fee = fee_at(vsize(rw), rate);
    // a commit for exactly this content waits already (sent earlier, the reveal did not follow): finish it, no new commit
    let spk_hex = hex::encode(&spk);
    let commit_address = crate::swaps::bech32_encode(p.bech32_hrp.ok_or("no SegWit on this chain")?, 1, &spk[2..]);
    let ask = |m: &str, q: Value| node.call(m, q);
    // on these outputs of the reveal lies an inscription: no money for what follows in the same undertaking
    let held: &[u64] = match (keep, parent) {
        (Keep::Least, _) => &[],
        (_, None) => &[0],
        _ => &[0, 1],
    };
    if let Some(c) = taproot_outputs(node, &commit_address, &spk_hex)?.into_iter().next() {
        let ctxid = c["txid"].as_str().unwrap_or("").to_string();
        if !row.before(&ask, p, &ctxid) {
            // its place in the block would not be certain
            return Err(format!("{}The first transaction for this content was sent before.", crate::waiting::LATER));
        }
        let value = sat(&c);
        let most = value
            .checked_sub(least)
            .filter(|f| *f >= fee_at(vsize(rw), crate::wallets::min_rate(n.net)))
            .ok_or("A commit for this content is there, but it holds too little for the reveal – bring its coins back to SegWit (Recover).")?;
        // never more than the fee asked for: a commit from before (10,000 sat) gives the rest back
        let fee = if keep == Keep::Least { most.min(reveal_fee) } else { most };
        let back = value - fee;
        let mut reveal = json!({"version": 2, "locktime": 0, "inputs": [c], "outputs": [{"value": back, "script": lands}], "fee": fee, "chain": n.net, "kind": "taproot-script"});
        if let Some(pc) = parent {
            with_parent(&mut reveal, pc, &mine)?;
        }
        sent_commits().lock().unwrap().remove(&spk_hex);
        reveal["held"] = json!(held);
        crate::waiting::note_size(&mut reveal, vsize(rw), &crate::waiting::pile_of(&ask, p, &ctxid));
        return Ok(json!({"phase": "reveal", "reveal": reveal, "commit_txid": reveal["inputs"][0]["txid"], "reveal_weight": rw, "reveal_vsize": vsize(rw),
            "postage": back, "address": address, "unit": n.unit, "max_weight": MAX_STANDARD_TX_WEIGHT, "reveal_txid": txid_of(&reveal)?}));
    }
    if let Some(t) = sent_commits().lock().unwrap().get(&spk_hex).cloned() {
        if node.call("getrawmempool", json!([]))?.as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(t.as_str()))) {
            return Err("A commit for this content waits for its block – press Inscribe again after the next block to send the reveal.".into());
        }
    }
    // the commit's own Taproot output must not be dust either
    let commit_value = (least + reveal_fee).max(crate::wallets::dust_hex(n.net, &spk_hex));
    let back = commit_value - reveal_fee;
    // commit: P2WPKH inputs (272 WU each with a 72-byte signature), outputs P2TR (43 bytes) + change P2WPKH (31 bytes)
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + out_wu(34) + if ch { out_wu(22) } else { 0 };
    let (got, mut pile) = match choose(node, n, &address, &mine, row, &Next { spend: commit_value, rate, weight: &weight, with: None, then: Some(vsize(rw)) })? {
        Choice::Go(got, pile) => (got, pile),
        Choice::Short(coins) => {
            let have: u64 = coins.iter().map(sat).sum();
            return Err(format!("Not enough free {} on {address}: about {} needed, {} free (coins with inscriptions or runes are never spent for fees).{}", n.unit,
                crate::nice(commit_value + fee_at(vsize(weight(1, true)), rate)), crate::nice(have), waits_but(node, n, &address, &coins)));
        }
    };
    let mut note = note;
    note["script"] = json!(hex::encode(&spk));
    note["leaf"] = json!(hex::encode(tap_leaf(script)));
    let mut outputs = vec![json!({"value": commit_value, "script": hex::encode(&spk)})];
    if got.change > 0 {
        outputs.push(json!({"value": got.change, "script": mine}));
    }
    let size = vsize(weight(got.inputs.len(), got.change > 0));
    let mut commit = json!({"version": 2, "locktime": 0, "inputs": got.inputs, "outputs": outputs, "fee": got.fee, "chain": n.net, "kind": "native",
        "note": note});
    crate::waiting::note_size(&mut commit, size, &pile);
    let ctxid = txid_of(&commit)?;
    let mut reveal = json!({"version": 2, "locktime": 0,
        "inputs": [{"txid": ctxid, "vout": 0, "amount": commit_value, "script": hex::encode(&spk), "sequence": SEQ}],
        "outputs": [{"value": back, "script": lands}], "fee": reveal_fee, "chain": n.net, "kind": "taproot-script"});
    if let Some(pc) = parent {
        with_parent(&mut reveal, pc, &mine)?;
    }
    pile.insert(ctxid.clone(), size);
    reveal["held"] = json!(held);
    crate::waiting::note_size(&mut reveal, vsize(rw), &pile);
    Ok(json!({"phase": "commit", "commit": commit, "reveal": reveal, "commit_txid": ctxid, "reveal_weight": rw, "reveal_vsize": vsize(rw),
        "postage": back, "address": address, "unit": n.unit, "max_weight": MAX_STANDARD_TX_WEIGHT,
        "reveal_txid": txid_of(&reveal)?}))
}

/// The payment for a card pack (packs.rs, user 2026-12-31): clean SegWit coins of `address` -> `value` to the Taproot script
/// `pay_to` + change. The pack itself is made by the signing service. `leaf`: for Recover. `room` (user 2027-01-01): may the
/// pack go out at once (None: a service that always waits for the block of the payment)? For that no node may replace the
/// payment, and it says "together" if its coins have their blocks too.
#[allow(clippy::too_many_arguments)]
pub fn pack_payment(node: &dyn Node, n: &Net, address: &str, pay_to: &str, leaf: &str, value: u64, rate: f64, room: Option<bool>) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let mine = crate::wallets::script_to(crate::wallets::params(n.net).ok_or("unknown chain")?, &address)?;
    check_rate(n, rate)?;
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + out_wu(34) + if ch { out_wu(22) } else { 0 };
    let (mut got, pile) = match choose(node, n, &address, &mine, &Row::default(), &Next { spend: value, rate, weight: &weight, with: None, then: None })? {
        Choice::Go(got, pile) => (got, pile),
        Choice::Short(coins) => return Err(format!("Not enough free {} on {address}: about {} needed, {} free (coins with inscriptions or runes are never spent).{}", n.unit,
            crate::nice(value + fee_at(vsize(weight(1, true)), rate)), crate::nice(coins.iter().map(sat).sum()), waits_but(node, n, &address, &coins))),
    };
    if room.is_some() {
        got.inputs.iter_mut().for_each(|i| i["sequence"] = json!(u32::MAX));
    }
    let mut outputs = vec![json!({"value": value, "script": pay_to})];
    if got.change > 0 {
        outputs.push(json!({"value": got.change, "script": mine}));
    }
    let size = vsize(weight(got.inputs.len(), got.change > 0));
    let mut tx = json!({"version": 2, "locktime": 0, "inputs": got.inputs, "outputs": outputs, "fee": got.fee, "chain": n.net, "kind": "native",
        "together": room == Some(true) && pile.is_empty(), "note": {"kind": "pack", "script": pay_to, "leaf": leaf}});
    crate::waiting::note_size(&mut tx, size, &pile);
    Ok(tx)
}

/// Room for the payment of a pack in the list of unfinished ones (Recover)
pub fn pack_room(node: &dyn Node, n: &Net, account: &str) -> Result<(), String> {
    open_commits(node, n, account)?;
    note_room(account)
}

// ------------------------------------------------------------------ MoonBrix on tLTC / tBTC (user 2026-12-19, S4 H1)
//
// The browser encodes the command (moonbrix.js) and sends the payload ("MB" ...). chaind's mb_outputs says where it
// goes on this chain: OP_RETURN outputs (it fits the chain.conf limits) or a Taproot envelope `<x> OP_CHECKSIG OP_FALSE
// OP_IF "MB" ... OP_ENDIF` that the account's BIP86 key signs (commit + reveal as for an inscription). The sender is
// the SegWit address that pays (for Taproot: the commit's input), as chaind reads it.

/// Offer for one MoonBrix command from the SegWit address: {"via": "opreturn", "tx"} or {"via": "taproot", commit/reveal}
/// `pay`: Zahlungen [(Adresse, sat)] in derselben Transaktion (TLD-Claim an die Gebuehren-Adresse; Nutzer 2026-12-20:
/// MoonBrix-Werkzeuge auf tLTC/LTC), jede mindestens die Staubgrenze ihrer Adresse; nur ueber OP_RETURN.
/// `row`: was in demselben Vorhaben davor steht (waiting.rs): dieser Befehl gibt einen Ausgang davon aus und steht im Block zwingend
/// danach (Name-Claim: IP claimen + benennen im selben Block, wie auf Kotia; Nutzer 2026-12-20).
#[allow(clippy::too_many_arguments)]
pub fn mb_offer(node: &dyn Node, n: &Net, address: &str, x: &str, payload: &[u8], pay: &[(String, u64)], row: &Row, rate: f64) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    check_rate(n, rate)?;
    if payload.get(..2) != Some(b"MB".as_slice()) {
        return Err("not a MoonBrix command".into());
    }
    let xb: [u8; 32] = hex::decode(x).ok().and_then(|v| v.try_into().ok()).ok_or("x-only key: 32 bytes hex")?;
    let placed = node.call("mb_outputs", json!([hex::encode(payload), x]))?;
    // the same payment is on its way already (another device, a reloaded page): not again
    if let Some((to, _)) = pay.first() {
        if let Some(t) = crate::waiting::same_command(&|m, q| node.call(m, q), p, &address, to.trim(), payload)? {
            return Err(crate::waiting::already(&t.txid.to_hex()));
        }
    }
    let mut pays = Vec::new();
    for (to, v) in pay {
        let s = crate::wallets::script_to(p, to.trim()).map_err(|_| format!("{to} is no {} address", n.unit))?;
        let dust = crate::wallets::dust_hex(n.net, &s);
        if *v < dust {
            return Err(format!("A payment below the dust limit for {to} ({dust} sat) cannot be sent."));
        }
        pays.push((s, *v));
    }
    if placed["via"] == "taproot" {
        if !pays.is_empty() {
            return Err("This command is too large for an OP_RETURN here and a Taproot envelope has no payment: shorten it (e.g. the message).".into());
        }
        let leaf = hex::decode(placed["leaf"].as_str().unwrap_or("")).map_err(|_| "leaf")?;
        // the leaf must be the one the account's key signs: <x> OP_CHECKSIG ...
        if leaf.len() < 34 || leaf[0] != 0x20 || leaf[1..33] != xb || leaf[33] != 0xac {
            return Err("chaind built a leaf without this account's key".into());
        }
        let mut v = envelope_offer(node, n, &address, &xb, &leaf, json!({"kind": "moonbrix", "size": payload.len()}), None, None, Keep::Least, rate, row)?;
        v["via"] = json!("taproot");
        return Ok(v);
    }
    let scripts: Vec<String> = placed["scripts"].as_array().ok_or("mb_outputs: no scripts")?.iter().filter_map(|s| s.as_str().map(str::to_string)).collect();
    let mut outputs: Vec<Value> = scripts.iter().map(|s| json!({"value": 0, "script": s})).collect();
    let mut wu: u64 = scripts.iter().map(|s| out_wu(s.len() / 2)).sum();
    let mut spend = 0;
    for (s, v) in &pays {
        wu += out_wu(s.len() / 2);
        spend += v;
        outputs.push(json!({"value": v, "script": s}));
    }
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + wu + if ch { out_wu(22) } else { 0 };
    let (got, pile) = match choose(node, n, &address, &mine, row, &Next { spend, rate, weight: &weight, with: None, then: None })? {
        Choice::Go(got, pile) => (got, pile),
        Choice::Short(coins) => return Err(format!("Not enough free {} on {address} for this and its fee.{}", n.unit, waits_but(node, n, &address, &coins))),
    };
    if got.change > 0 {
        outputs.push(json!({"value": got.change, "script": mine}));
    }
    let size = vsize(weight(got.inputs.len(), got.change > 0));
    let mut tx = json!({"version": 2, "locktime": 0, "inputs": got.inputs, "outputs": outputs, "fee": got.fee, "chain": n.net, "kind": "native"});
    crate::waiting::note_size(&mut tx, size, &pile);
    Ok(json!({"via": "opreturn", "tx": tx, "address": address, "unit": n.unit}))
}

/// Coins for the parts of a big file, as mbx::split on Kotia: {"ready"} | {"wait"} | {"tx"}: n coins of `value` to the
/// own SegWit address
pub fn mb_split(node: &dyn Node, n: &Net, address: &str, b: &Value) -> Result<Value, String> {
    if b["sent"].is_array() {
        return crate::mbx::gone(&b["sent"], &|m, p| node.call(m, p));
    }
    let (count, value) = crate::mbx::split_of(b)?;
    let rate = b["rate"].as_f64().unwrap_or(0.0);
    check_rate(n, rate)?;
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    let coins = sorted_clean(node, &address)?;
    if coins.iter().filter(|c| c["amount"].as_u64().unwrap_or(0) >= value).count() as u64 >= count {
        return Ok(json!({"ready": true}));
    }
    if crate::mbx::waiting(b["old"].as_str(), &|m, p| node.call(m, p)) {
        return Ok(json!({"wait": true}));
    }
    let weight = |k: usize, ch: bool| 42 + 8 + IN_WU * k as u64 + out_wu(22) * (count + u64::from(ch));
    let (inputs, fee, change) = fund(&coins, 0, 0, value * count, rate, crate::wallets::dust_hex(n.net, &mine), &weight)
        .ok_or_else(|| format!("Not enough free {} on {address}: about {} needed.{}", n.unit, crate::nice(value * count + fee_at(vsize(weight(1, true)), rate)), waits(node, n, &address)))?;
    let mut outputs = vec![json!({"value": value, "script": mine}); count as usize];
    if change > 0 {
        outputs.push(json!({"value": change, "script": mine}));
    }
    Ok(json!({"tx": {"version": 2, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": n.net, "kind": "native"}, "address": address, "unit": n.unit}))
}

// ------------------------------------------------------------------ Send an inscription
//
// Spends only the output that carries the inscription (input 0) plus clean coins for the fee. Output 0 goes to the
// recipient with exactly the value of that output, so every sat keeps its offset and the inscription goes along
// (ord: first in, first out). The rest of the clean coins comes back to the SegWit address. Only addresses, no @name
// (user 2026-12-11). An output that also holds runes is not sent here (the runes would go along without a runestone).

/// Weight of a P2WPKH spend (72-byte signature) and of an output with this script
const IN_WU: u64 = 272;
fn out_wu(script_len: usize) -> u64 {
    (8 + varint(script_len as u64).len() + script_len) as u64 * 4
}

/// `row`: the inscription may come from the transaction before it in the same undertaking (LTC-20: inscribe a transfer and send
/// it, in one block): then the index does not know it yet, and the row says where it lies.
pub fn send_offer(node: &dyn Node, n: &Net, address: &str, id: &str, to: &str, rate: f64, row: &Row) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    let to = to.trim();
    if to.starts_with('@') {
        return Err("Inscriptions go to addresses only (no @name).".into());
    }
    let to_script = ord_recipient(n, to)?;
    let min = crate::wallets::min_rate(n.net);
    if !(rate.is_finite() && rate >= min && rate <= 10_000.0) {
        return Err(format!("The fee must be at least {min} sat/vByte."));
    }
    let made = id.strip_suffix("i0").map(str::to_ascii_lowercase).and_then(|t| row.inscribed(&t, 0, &mine).map(|v| (t, v)));
    let (coin, along) = match made {
        Some((txid, value)) => (json!({"txid": txid, "vout": 0, "amount": value, "script": mine, "sequence": SEQ}), vec![json!(id)]),
        None => coin_of(node, id, &mine)?,
    };
    let value = sat(&coin);
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + out_wu(to_script.len() / 2) + if ch { out_wu(22) } else { 0 };
    let (got, pile) = match choose(node, n, &address, &mine, row, &Next { spend: value, rate, weight: &weight, with: Some(coin), then: None })? {
        Choice::Go(got, pile) => (got, pile),
        Choice::Short(coins) => return Err(format!("Not enough free {} on {address} for the fee (coins with inscriptions or runes are never spent for fees).{}", n.unit, waits_but(node, n, &address, &coins))),
    };
    let mut outputs = vec![json!({"value": value, "script": to_script})];
    if got.change > 0 {
        outputs.push(json!({"value": got.change, "script": mine}));
    }
    let size = vsize(weight(got.inputs.len(), got.change > 0));
    let mut tx = json!({"version": 2, "locktime": 0, "inputs": got.inputs, "outputs": outputs, "fee": got.fee, "chain": n.net, "kind": "native", "held": [0]});
    crate::waiting::note_size(&mut tx, size, &pile);
    Ok(json!({"tx": tx, "to": to, "to_script": to_script, "inscriptions": along, "value": value, "address": address, "unit": n.unit}))
}

/// The coin an inscription lies on, as an input, and all inscriptions on it: on the own address `mine`, in a block, without runes
fn coin_of(node: &dyn Node, id: &str, mine: &str) -> Result<(Value, Vec<Value>), String> {
    let i = node.call("ord_inscription", json!([id]))?;
    if i.is_null() {
        return Err("No such inscription".into());
    }
    let sp = i["satpoint"].as_str().unwrap_or("");
    let mut parts = sp.split(':');
    let (txid, vout) = (parts.next().unwrap_or(""), parts.next().and_then(|v| v.parse::<u64>().ok()).ok_or("satpoint")?);
    let o = node.call("ord_output", json!([format!("{txid}:{vout}")]))?;
    if o["script_pubkey"].as_str() != Some(mine) || o["spent"] != false {
        return Err("This inscription is not on your SegWit address (or is being sent already).".into());
    }
    if o["indexed"] != true || o["confirmations"].as_u64().unwrap_or(0) == 0 {
        return Err("This inscription waits for its block – send it after the next block.".into());
    }
    if o["runes"].as_object().is_some_and(|m| !m.is_empty()) {
        return Err("This output also holds runes – they would go along. Not sent.".into());
    }
    let value = o["value"].as_u64().ok_or("value")?;
    Ok((json!({"txid": txid, "vout": vout, "amount": value, "script": mine, "sequence": SEQ}), o["inscriptions"].as_array().cloned().unwrap_or_default()))
}

// ------------------------------------------------------------------ Checks before an inscription (tokens, names, blocks)
//
// Tokens, names and block claims are text inscriptions; the page builds the text and inscribes it with the offer above.
// Before that it asks here what the index says: is the ticker there (and how much is left to mint), is the name or the
// block still free. The index decides only when the inscription is in a block (first one wins).

pub fn check(node: &dyn Node, n: &Net, kind: &str, key: &str) -> Result<Value, String> {
    let key = key.trim();
    if key.is_empty() || key.len() > 2048 {
        return Err("Please fill in.".into());
    }
    let free = |method: String, q: Value, invalid: &str| -> Result<Value, String> {
        match node.call(&method, json!([q])) {
            Ok(r) => Ok(json!({"free": false, "record": r["data"]})),
            Err(e) if e.contains("record not found") => Ok(json!({"free": true})),
            Err(e) if e.contains("invalid") => Err(invalid.to_string()),
            Err(e) => Err(e),
        }
    };
    match kind {
        "ticker" => match node.call(&format!("{}ticker", n.tokens), json!([{"ticker": key}])) {
            Ok(t) => Ok(json!({"exists": true, "ticker": t})),
            Err(e) if e.contains("not found") => Ok(json!({"exists": false})),
            Err(e) => Err(e),
        },
        "name" => free(format!("{}claim", n.names), json!({"key": key}), "Not a valid name here."),
        "map" => {
            let h: u32 = key.parse().map_err(|_| "A block height (digits only).".to_string())?;
            let tip = node.call("ord_status", json!([]))?["height"].as_u64().unwrap_or(0);
            if u64::from(h) > tip {
                return Err(format!("Block {h} does not exist yet (the chain is at {tip})."));
            }
            free(format!("{}claim", n.maps), json!({"key": h.to_string()}), "Not a valid block height.")
        }
        "rune" => {
            let r = node.call("ord_rune", json!([key]))?;
            if r.is_null() {
                return Err(format!("There is no rune {key}."));
            }
            Ok(json!({"id": r["id"], "mintable": r["mintable"], "entry": r["entry"]}))
        }
        _ => Err("unknown check".into()),
    }
}

/// The picture of a block (.litemap / .bitmap, 2026-12-20, as the Bitmap standard and chikun.market draw it): what every
/// transaction of the block pays out (the sum of its outputs, in the chain's smallest unit), in block order: the coinbase
/// first, on Litecoin the HogEx last as in Core's getblock. The page sizes, packs and draws them (blockmap.js). chaind's
/// getblock gives no amounts, so the block is read here from its raw bytes.
pub fn map_block(node: &dyn Node, n: &Net, height: &str) -> Result<Value, String> {
    let h: u32 = height.trim().parse().map_err(|_| "A block height (digits only).".to_string())?;
    let tip = node.call("getblockcount", json!([]))?.as_u64().unwrap_or(0);
    if u64::from(h) > tip {
        return Err(format!("Block {h} does not exist yet (the chain is at {tip})."));
    }
    let id = node.call("getblockhash", json!([h]))?;
    let want = id.as_str().and_then(|s| arcade_chain::Hash256::from_hex(s).ok()).ok_or("block id unreadable")?;
    let raw = node.call("getblock", json!([id, 0]))?;
    let raw = raw.as_str().and_then(|s| hex::decode(s).ok()).ok_or("block is not hex")?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let b = arcade_chain::Block::parse_with(&raw, &p.format).map_err(|e| format!("block {h}: {e}"))?;
    if b.id != want {
        return Err(format!("block {h} is not the one asked for"));
    }
    let values: Vec<u64> = b.txs.iter().map(|t| t.outputs.iter().map(|o| o.value).sum()).collect();
    Ok(json!({"height": h, "values": values}))
}

// ------------------------------------------------------------------ Runes: mint and transfer (one transaction each)
//
// The runestone (ord runes: OP_RETURN OP_13, LEB128 integers) is built here and again in the page (ordtx.js runestone);
// the page signs only if both agree. Rune outputs hold POSTAGE sat each, so the coins of the address stay apart from the
// runes (clean coins pay fees, rune outputs are never spent for fees).

const TAG_BODY: u128 = 0;
const TAG_MINT: u128 = 20;
const TAG_POINTER: u128 = 22;

fn leb128(mut n: u128, out: &mut Vec<u8>) {
    loop {
        let b = (n & 0x7f) as u8;
        n >>= 7;
        if n == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

/// A rune id "block:tx"
pub fn rune_id(s: &str) -> Result<(u64, u32), String> {
    let (b, t) = s.split_once(':').ok_or("rune id: block:tx")?;
    Ok((b.parse().map_err(|_| "rune id")?, t.parse().map_err(|_| "rune id")?))
}

/// Runestone script: mint, pointer, edicts [(id, amount, output)]
pub fn runestone(mint: Option<(u64, u32)>, pointer: Option<u32>, edicts: &[((u64, u32), u128, u32)]) -> Vec<u8> {
    let mut p = Vec::new();
    if let Some((b, t)) = mint {
        for v in [b as u128, t as u128] {
            leb128(TAG_MINT, &mut p);
            leb128(v, &mut p);
        }
    }
    if let Some(ptr) = pointer {
        leb128(TAG_POINTER, &mut p);
        leb128(ptr as u128, &mut p);
    }
    if !edicts.is_empty() {
        leb128(TAG_BODY, &mut p);
        let mut ed = edicts.to_vec();
        ed.sort_by_key(|e| e.0);
        let (mut pb, mut pt) = (0u64, 0u32);
        for ((b, t), amount, output) in ed {
            leb128((b - pb) as u128, &mut p);
            leb128(if b == pb { (t - pt) as u128 } else { t as u128 }, &mut p);
            leb128(amount, &mut p);
            leb128(output as u128, &mut p);
            (pb, pt) = (b, t);
        }
    }
    let mut s = vec![0x6a, 0x5d];
    for c in p.chunks(520) {
        s.extend(push(c));
    }
    s
}

/// "12.5" with `div` places -> the integer amount, or an error
pub fn rune_amount(s: &str, div: u32) -> Result<u128, String> {
    let s = s.trim();
    let (i, f) = s.split_once('.').unwrap_or((s, ""));
    if i.is_empty() || !i.bytes().all(|b| b.is_ascii_digit()) || !f.bytes().all(|b| b.is_ascii_digit()) || (s.contains('.') && f.is_empty()) {
        return Err("Amounts are digits with an optional decimal point.".into());
    }
    if f.len() > div as usize {
        return Err(format!("This rune has {div} decimal places."));
    }
    let digits = format!("{i}{f:0<width$}", width = div as usize);
    digits.parse::<u128>().map_err(|_| "Amount too large".into())
}

fn check_rate(n: &Net, rate: f64) -> Result<(), String> {
    let min = crate::wallets::min_rate(n.net);
    if rate.is_finite() && rate >= min && rate <= 10_000.0 {
        Ok(())
    } else {
        Err(format!("The fee must be at least {min} sat/vByte."))
    }
}

/// Clean coins of the address, biggest first
fn sorted_clean(node: &dyn Node, address: &str) -> Result<Vec<Value>, String> {
    let mut c = clean_coins(node, address)?;
    c.sort_by_key(|c| std::cmp::Reverse(c["amount"].as_u64().unwrap_or(0)));
    Ok(c)
}

/// Add clean coins until the inputs (`fixed` of them already, worth `have`) pay `spend` sat of outputs plus the fee.
/// weight(inputs, with_change). -> (added coins, fee, change). A rest under the dust limit cannot come back and goes to the fee,
/// unless one coin more, with change, costs less (in a row the first coin is given and can be very small).
fn fund(coins: &[Value], fixed: usize, have: u64, spend: u64, rate: f64, dust: u64, weight: &dyn Fn(usize, bool) -> u64) -> Option<(Vec<Value>, u64, u64)> {
    let mut used = Vec::new();
    let mut total = have;
    let mut plain = None;
    let mut i = coins.iter().take(200);
    loop {
        let n = fixed + used.len();
        if n > 0 && total >= spend {
            let f1 = fee_at(vsize(weight(n, true)), rate);
            if total >= spend + f1 + dust {
                return plain.filter(|p: &(_, u64, _)| p.1 <= f1).or(Some((used, f1, total - spend - f1)));
            }
            let f0 = fee_at(vsize(weight(n, false)), rate);
            if plain.is_none() && total >= spend + f0 {
                plain = Some((used.clone(), total - spend, 0));
            }
        }
        let Some(c) = i.next() else { return plain };
        total += c["amount"].as_u64().unwrap_or(0);
        used.push(c.clone());
    }
}

fn sat(c: &Value) -> u64 {
    c["amount"].as_u64().unwrap_or(0)
}

/// The next transaction of an undertaking, before its coins are chosen
struct Next<'a> {
    /// what it pays out, without its change
    spend: u64,
    rate: f64,
    /// its weight with so many inputs, with or without change
    weight: &'a dyn Fn(usize, bool) -> u64,
    /// its first input: the coin with the inscription it sends
    with: Option<Value>,
    /// the size in vByte of the one that spends it at once: a commit's reveal
    then: Option<u64>,
}

/// Its coins: what the row before it gives back, the clean coins of `address` (biggest first), and only when that is not enough
/// the own change that still waits for its block (a second action before the next block, D4)
fn choose(node: &dyn Node, n: &Net, address: &str, mine: &str, row: &Row, next: &Next) -> Result<Choice, String> {
    let dust = crate::wallets::dust_hex(n.net, mine);
    let pick = |fixed: usize, l: &[Value]| {
        let have = l[..fixed].iter().map(sat).sum();
        let (more, fee, change) = fund(&l[fixed..], fixed, have, next.spend, next.rate, dust, next.weight)?;
        Some(Picked { inputs: [&l[..fixed], &more[..]].concat(), fee, change })
    };
    let choice = row.choose(mine, sorted_clean(node, address)?, &Need {
        fixed: next.with.clone().into_iter().collect(),
        n: 1 + usize::from(next.then.is_some()),
        size: &|k| vsize((next.weight)(k.min(200), true)) + next.then.unwrap_or(0),
        pick: &pick,
        change: &|room| waiting_change(node, n, address, mine, room),
    })?;
    Ok(match choice {
        Choice::Go(mut got, pile) => {
            got.inputs.iter_mut().for_each(|i| i["sequence"] = json!(SEQ));
            Choice::Go(got, pile)
        }
        short => short,
    })
}

/// Mint once from an open rune: output 0 (own, POSTAGE) gets the minted runes, change back, runestone last
pub fn mint_offer(node: &dyn Node, n: &Net, address: &str, rune: &str, rate: f64) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    check_rate(n, rate)?;
    let r = node.call("ord_rune", json!([rune.trim()]))?;
    if r.is_null() {
        return Err("No such rune".into());
    }
    if r["mintable"] != true {
        return Err("This rune cannot be minted now (no open terms, cap reached or outside its blocks).".into());
    }
    let id_s = r["id"].as_str().ok_or("rune id")?.to_string();
    let stone = runestone(Some(rune_id(&id_s)?), None, &[]);
    let dust = crate::wallets::dust_hex(n.net, &mine);
    let coins = sorted_clean(node, &address)?;
    let weight = |ins: usize, ch: bool| 42 + IN_WU * ins as u64 + out_wu(22) + out_wu(stone.len()) + if ch { out_wu(22) } else { 0 };
    let (inputs, fee, change) = fund(&coins, 0, 0, POSTAGE, rate, dust, &weight)
        .ok_or_else(|| format!("Not enough free {} on {address} (a mint needs {POSTAGE} sat for the rune output plus the fee).{}", n.unit, waits(node, n, &address)))?;
    let mut outputs = vec![json!({"value": POSTAGE, "script": mine})];
    if change > 0 {
        outputs.push(json!({"value": change, "script": mine}));
    }
    outputs.push(json!({"value": 0, "script": hex::encode(&stone)}));
    let tx = json!({"version": 2, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": n.net, "kind": "native"});
    Ok(json!({"tx": tx, "rune": r["entry"]["spaced_rune"], "id": id_s, "amount": r["entry"]["terms"]["amount"], "divisibility": r["entry"]["divisibility"],
        "symbol": r["entry"]["symbol"], "address": address, "unit": n.unit, "postage": POSTAGE}))
}

/// Send `amount` (text, in the rune's units) of a rune to an address. Inputs: every output of the address that holds this
/// rune, those that also carry an inscription first, then clean coins for the fee. Outputs: first each of those with
/// exactly its value back to the own address (first in, first out: every inscription stays on its sat; `kept` of them),
/// then the recipient (POSTAGE), own (POSTAGE, the rest of the runes: pointer), change, runestone (edict id amount ->
/// recipient). So a premine that sits on one coin with its inscription can be sent (Website-Plan 2026-12-26, C2).
pub fn rune_send_offer(node: &dyn Node, n: &Net, address: &str, rune: &str, amount: &str, to: &str, rate: f64) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    check_rate(n, rate)?;
    let to = to.trim();
    if to.starts_with('@') {
        return Err("Runes go to addresses only (no @name).".into());
    }
    let to_script = ord_recipient(n, to)?;
    if to_script == mine {
        return Err("That is your own address.".into());
    }
    let r = node.call("ord_rune", json!([rune.trim()]))?;
    if r.is_null() {
        return Err("No such rune".into());
    }
    let name = r["entry"]["spaced_rune"].as_str().ok_or("rune")?.to_string();
    let div = r["entry"]["divisibility"].as_u64().unwrap_or(0) as u32;
    let id_s = r["id"].as_str().ok_or("rune id")?.to_string();
    let want = rune_amount(amount, div)?;
    if want == 0 {
        return Err("The amount must be above 0.".into());
    }
    // exact balance (decimal text) of the address
    let a = node.call("ord_address", json!([address]))?;
    let bal = a["runes_balances"].as_array().and_then(|l| l.iter().find(|x| x[0].as_str() == Some(name.as_str())).and_then(|x| x[1].as_str().map(String::from)));
    let have = bal.as_deref().map(|b| rune_amount(b, div)).transpose()?.unwrap_or(0);
    if want > have {
        return Err(format!("You have {} {name}.", bal.unwrap_or_else(|| "0".into())));
    }
    // all outputs that hold it
    let (mut kept, mut ins) = (Vec::new(), Vec::new());
    let mut others = false;
    let mut after = Value::Null;
    for _ in 0..50 {
        let o = node.call("ord_outputs_address", json!([address, "runic", after]))?;
        for x in o["outputs"].as_array().cloned().unwrap_or_default() {
            let runes = x["runes"].as_object().cloned().unwrap_or_default();
            if !runes.contains_key(&name) || x["spent"] != false {
                continue;
            }
            if x["indexed"] != true || x["confirmations"].as_u64().unwrap_or(0) == 0 {
                return Err(format!("Some of your {name} waits for its block – send after the next block."));
            }
            others |= runes.len() > 1;
            let (txid, vout) = x["outpoint"].as_str().and_then(|s| s.split_once(':')).ok_or("outpoint")?;
            let coin = json!({"txid": txid, "vout": vout.parse::<u64>().map_err(|_| "vout")?, "amount": x["value"].as_u64().ok_or("value")?, "script": mine, "sequence": SEQ});
            // an index without a word about inscriptions is no index to spend by
            match x["inscriptions"].as_array() {
                Some(l) if l.is_empty() => ins.push(coin),
                Some(_) => kept.push(coin),
                None => return Err("The inscription index does not answer for this coin – nothing sent.".into()),
            }
        }
        if o["more"] != true {
            break;
        }
        after = o["next"].clone();
    }
    if kept.is_empty() && ins.is_empty() {
        return Err(format!("No output of yours holds {name}."));
    }
    let rest = want < have || others;
    let at = kept.len() as u32;
    let stone = runestone(None, rest.then_some(at + 1), &[(rune_id(&id_s)?, want, at)]);
    let back: Vec<Value> = kept.iter().map(|c| json!({"value": c["amount"], "script": mine})).collect();
    let ins = [kept, ins].concat();
    let mut ins: Vec<Value> = ins;
    let have_sat: u64 = ins.iter().map(|c| c["amount"].as_u64().unwrap_or(0)).sum();
    let spend = POSTAGE + if rest { POSTAGE } else { 0 } + back.iter().map(|o| o["value"].as_u64().unwrap_or(0)).sum::<u64>();
    let dust = crate::wallets::dust_hex(n.net, &mine);
    let coins = sorted_clean(node, &address)?;
    let own_outs = back.len() as u64 + u64::from(rest);
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + out_wu(to_script.len() / 2) + out_wu(22) * (own_outs + u64::from(ch)) + out_wu(stone.len());
    let (more, fee, change) = fund(&coins, ins.len(), have_sat, spend, rate, dust, &weight)
        .ok_or_else(|| format!("Not enough free {} on {address} for the fee.{}", n.unit, waits(node, n, &address)))?;
    let n_rune_inputs = ins.len();
    ins.extend(more);
    let n_kept = back.len();
    let mut outputs = back;
    outputs.push(json!({"value": POSTAGE, "script": to_script}));
    if rest {
        outputs.push(json!({"value": POSTAGE, "script": mine}));
    }
    if change > 0 {
        outputs.push(json!({"value": change, "script": mine}));
    }
    outputs.push(json!({"value": 0, "script": hex::encode(&stone)}));
    let tx = json!({"version": 2, "locktime": 0, "inputs": ins, "outputs": outputs, "fee": fee, "chain": n.net, "kind": "native"});
    Ok(json!({"tx": tx, "rune": name, "id": id_s, "divisibility": div, "amount": want.to_string(), "balance": have.to_string(), "rest": rest,
        "rune_inputs": n_rune_inputs, "kept": n_kept, "to": to, "address": address, "unit": n.unit, "postage": POSTAGE}))
}

// ------------------------------------------------------------------ Runes: etch (commit, 6 blocks, reveal)
//
// ord's rule (chaind rune_updater.rs tx_commits_to_rune): the reveal spends a Taproot output by its script path, the
// tapscript pushes the rune's commitment, and reveal height - commit height + 1 >= 6. The commit address follows from
// the account's BIP86 key and the name only (envelope: text/plain with the name, tag 13 = commitment), so the same form
// with the same name finds its commit again (nothing stored): no commit -> offer one, younger than 6 blocks -> wait,
// else -> offer the reveal. The reveal pays POSTAGE to the SegWit address (premine and the inscription go there).

/// ord Rune::RESERVED: names from "AAAAAAAAAAAAAAAAAAAAAAAAAAA" on are given out by the protocol, not etched
pub const RUNE_RESERVED: u128 = 6402364363415443603228541259936211926;
pub const RUNE_COMMIT_CONFIRMATIONS: u64 = 6;
/// the etching reveal's nSequence: a relative lock of 5 blocks (ord: Sequence::from_height(COMMIT_CONFIRMATIONS - 1))
pub const REVEAL_SEQ: u64 = RUNE_COMMIT_CONFIRMATIONS - 1;
const TAG_FLAGS: u128 = 2;
const TAG_RUNE: u128 = 4;
const TAG_DIVISIBILITY: u128 = 1;
const TAG_SPACERS: u128 = 3;
const TAG_SYMBOL: u128 = 5;
const TAG_PREMINE: u128 = 6;
const TAG_AMOUNT: u128 = 10;
const TAG_CAP: u128 = 8;

/// Letters A–Z -> rune number (A = 0, Z = 25, AA = 26), as ord's Rune::from_str
pub fn rune_number(name: &str) -> Result<u128, String> {
    let mut n: u128 = 0;
    for (i, c) in name.chars().enumerate() {
        if !c.is_ascii_uppercase() {
            return Err("Rune names are letters A–Z (spacers • or . between them).".into());
        }
        if i > 0 {
            n = n.checked_add(1).ok_or("name too long")?;
        }
        n = n.checked_mul(26).and_then(|v| v.checked_add((c as u8 - b'A') as u128)).ok_or("name too long")?;
    }
    if name.is_empty() {
        return Err("Please give a name.".into());
    }
    Ok(n)
}

/// "A•B" or "A.B" -> (letters, rune number, spacers)
pub fn spaced_rune(text: &str) -> Result<(String, u128, u32), String> {
    let mut name = String::new();
    let mut spacers = 0u32;
    for c in text.trim().to_uppercase().chars() {
        if c == '•' || c == '.' {
            if name.is_empty() || name.len() > 31 || spacers & (1 << (name.len() - 1)) != 0 {
                return Err("A spacer goes only between two letters, one at a time.".into());
            }
            spacers |= 1 << (name.len() - 1);
        } else {
            name.push(c);
        }
    }
    if !name.is_empty() && spacers >= 1 << (name.len() - 1) {
        return Err("A spacer cannot come last.".into());
    }
    let n = rune_number(&name)?;
    Ok((name, n, spacers))
}

pub fn rune_commitment(n: u128) -> Vec<u8> {
    let mut b = n.to_le_bytes().to_vec();
    while b.last() == Some(&0) {
        b.pop();
    }
    b
}

pub struct Etching {
    pub rune: u128,
    pub spacers: u32,
    pub divisibility: u8,
    pub symbol: Option<char>,
    pub premine: u128,
    /// (amount per mint, cap = number of mints)
    pub terms: Option<(u128, u128)>,
}

pub fn etching_runestone(e: &Etching) -> Vec<u8> {
    let mut p = Vec::new();
    let mut put = |t: u128, v: u128| {
        leb128(t, &mut p);
        leb128(v, &mut p);
    };
    put(TAG_FLAGS, 1 | if e.terms.is_some() { 2 } else { 0 });
    put(TAG_RUNE, e.rune);
    if e.divisibility > 0 {
        put(TAG_DIVISIBILITY, e.divisibility as u128);
    }
    if e.spacers > 0 {
        put(TAG_SPACERS, e.spacers as u128);
    }
    if let Some(c) = e.symbol {
        put(TAG_SYMBOL, c as u128);
    }
    if e.premine > 0 {
        put(TAG_PREMINE, e.premine);
    }
    if let Some((amount, cap)) = e.terms {
        put(TAG_AMOUNT, amount);
        put(TAG_CAP, cap);
    }
    let mut s = vec![0x6a, 0x5d];
    for c in p.chunks(520) {
        s.extend(push(c));
    }
    s
}

/// Commit transactions the box passed on (Taproot output script -> txid), until their block: a reload must not offer
/// a second commit while the first one waits in the mempool
fn sent_commits() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static S: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

/// ord's InscriptionId::value: the txid in its own byte order (the reverse of the hex), then the index little endian
/// without trailing zero bytes
pub fn delegate_value(id: &str) -> Result<Vec<u8>, String> {
    let bad = || format!("{id} is not an inscription id (64 hex characters, i, a number).");
    let (t, i) = id.split_once('i').ok_or_else(bad)?;
    let mut txid = hex::decode(t).ok().filter(|v| v.len() == 32).ok_or_else(bad)?;
    let index: u32 = i.parse().map_err(|_| bad())?;
    txid.reverse();
    let le = index.to_le_bytes();
    let n = le.iter().rposition(|b| *b != 0).map_or(0, |p| p + 1);
    txid.extend_from_slice(&le[..n]);
    Ok(txid)
}

/// The form of the page: name, divisibility, symbol, premine, amount per mint, cap (texts as typed), picture (tLTC:
/// the id of an inscription the rune's i0 delegates to)
pub fn etch_offer(node: &dyn Node, n: &Net, address: &str, x: &str, f: &Value, rate: f64) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    let xb: [u8; 32] = hex::decode(x).ok().and_then(|v| v.try_into().ok()).ok_or("x-only key: 32 bytes hex")?;
    check_rate(n, rate)?;
    let (name, rune, spacers) = spaced_rune(f["rune"].as_str().unwrap_or(""))?;
    if rune >= RUNE_RESERVED {
        return Err("Names this long are reserved by the protocol.".into());
    }
    let div = f["divisibility"].as_str().filter(|s| !s.trim().is_empty()).map(|s| s.trim().parse::<u8>()).transpose().map_err(|_| "Decimals: 0 to 38")?.unwrap_or(0);
    if div > 38 {
        return Err("Decimals: 0 to 38".into());
    }
    let sym = f["symbol"].as_str().unwrap_or("").trim();
    let symbol = match sym.chars().count() {
        0 => None,
        1 => sym.chars().next(),
        _ => return Err("The symbol is one character.".into()),
    };
    let num = |k: &str| -> Result<u128, String> {
        match f[k].as_str().map(str::trim).filter(|s| !s.is_empty()) {
            Some(s) => rune_amount(s, if k == "cap" { 0 } else { div as u32 }),
            None => Ok(0),
        }
    };
    let (premine, amount, cap) = (num("premine")?, num("amount")?, num("cap")?);
    let terms = match (amount, cap) {
        (0, 0) => None,
        (a, c) if a > 0 && c > 0 => Some((a, c)),
        _ => return Err("Open minting needs both: an amount per mint and a number of mints (cap).".into()),
    };
    if premine == 0 && terms.is_none() {
        return Err("Without premine and without open minting there would be nothing of this rune.".into());
    }
    if terms.map_or(Some(premine), |(a, c)| a.checked_mul(c).and_then(|s| s.checked_add(premine))).is_none() {
        return Err("Premine plus amount x cap is too large.".into());
    }
    let etching = Etching { rune, spacers, divisibility: div, symbol, premine, terms };
    let stone = etching_runestone(&etching);
    let spaced: String = {
        let mut s = String::new();
        for (i, c) in name.chars().enumerate() {
            s.push(c);
            if spacers & (1 << i) != 0 {
                s.push('•');
            }
        }
        s
    };
    let commitment = rune_commitment(rune);
    // a picture (tLTC): i0 carries no content of its own, only a delegate to an inscription there is (as ord does)
    let picture = f["picture"].as_str().unwrap_or("").trim().to_string();
    let script = if picture.is_empty() {
        envelope_tags(&xb, "text/plain;charset=utf-8", spaced.as_bytes(), &[(13, &commitment)])
    } else {
        if n.net != "ltctest" {
            return Err("A picture for an etching is only on tLTC for now.".into());
        }
        let delegate = delegate_value(&picture)?;
        if node.call("ord_inscription", json!([picture]))?.is_null() {
            return Err(format!("There is no inscription {picture} on this chain."));
        }
        envelope_tags(&xb, "", &[], &[(11, &delegate), (13, &commitment)])
    };
    let (spk, control) = commit_of(&xb, &script)?;
    let spk_hex = hex::encode(&spk);
    let hrp = p.bech32_hrp.ok_or("no SegWit on this chain")?;
    let commit_address = crate::swaps::bech32_encode(hrp, 1, &spk[2..]);
    // reveal: 1 input (script path), outputs P2WPKH + OP_RETURN
    let rw = {
        let base = 4 + 1 + 41 + 1 + 31 + (8 + varint(stone.len() as u64).len() + stone.len()) + 4;
        let wit = 1 + 1 + 64 + varint(script.len() as u64).len() + script.len() + 1 + control.len();
        (base * 4 + 2 + wit) as u64
    };
    let status = node.call("ord_status", json!([]))?;
    let tip = status["height"].as_u64().unwrap_or(0);
    let common = json!({"rune": spaced, "rune_number": rune.to_string(), "commit_address": commit_address, "commit_script": spk_hex,
        "runestone": hex::encode(&stone), "address": address, "unit": n.unit, "postage": POSTAGE, "tip": tip});
    // the commit, if there is one
    let mut found = None;
    let o = node.call("ord_outputs_address", json!([commit_address, "any", null]))?;
    for x in o["outputs"].as_array().cloned().unwrap_or_default() {
        if x["spent"] == false && x["script_pubkey"].as_str() == Some(spk_hex.as_str()) {
            found = Some(x);
            break;
        }
    }
    let mut v = common;
    if let Some(c) = found {
        sent_commits().lock().unwrap().remove(&spk_hex);
        let conf = c["confirmations"].as_u64().unwrap_or(0);
        let (txid, vout) = c["outpoint"].as_str().and_then(|s| s.split_once(':')).ok_or("outpoint")?;
        let value = c["value"].as_u64().ok_or("value")?;
        if conf < RUNE_COMMIT_CONFIRMATIONS {
            v["phase"] = json!("wait");
            v["confirmations"] = json!(conf);
            v["blocks_left"] = json!(RUNE_COMMIT_CONFIRMATIONS - conf);
            v["commit_txid"] = json!(txid);
            return Ok(v);
        }
        // the name may have been taken meanwhile: then the etching would create nothing
        let taken = node.call("ord_rune", json!([name]))?;
        if !taken.is_null() {
            return Err(format!("{spaced} was etched by someone else in the meantime. The commit coins can be brought back to SegWit."));
        }
        let fee = value.checked_sub(POSTAGE).filter(|f| *f >= fee_at(vsize(rw), crate::wallets::min_rate(n.net))).ok_or("The commit holds too little for the reveal fee.")?;
        // relative lock (BIP68) as ord: never in a block before the commit has its 6 confirmations - the same reveal the page
        // may have signed in advance (it compares the txid)
        let tx = json!({"version": 2, "locktime": 0, "inputs": [{"txid": txid, "vout": vout.parse::<u64>().map_err(|_| "vout")?, "amount": value, "script": spk_hex, "sequence": REVEAL_SEQ}],
            "outputs": [{"value": POSTAGE, "script": mine}, {"value": 0, "script": hex::encode(&stone)}], "fee": fee, "chain": n.net, "kind": "taproot-script"});
        v["phase"] = json!("reveal");
        v["confirmations"] = json!(conf);
        v["inscription_id"] = json!(format!("{}i0", txid_of(&tx)?));
        v["tx"] = tx;
        v["reveal_weight"] = json!(rw);
        return Ok(v);
    }
    if let Some(t) = sent_commits().lock().unwrap().get(&spk_hex).cloned() {
        let pool = node.call("getrawmempool", json!([]))?;
        if pool.as_array().is_some_and(|l| l.iter().any(|x| x.as_str() == Some(t.as_str()))) {
            v["phase"] = json!("wait");
            v["confirmations"] = json!(0);
            v["blocks_left"] = json!(RUNE_COMMIT_CONFIRMATIONS);
            v["commit_txid"] = json!(t);
            return Ok(v);
        }
    }
    // a new commit: the name must be free and long enough for the next block (it unlocks over time)
    if !node.call("ord_rune", json!([name]))?.is_null() {
        return Err(format!("{spaced} exists already."));
    }
    let min_name = status["minimum_rune_for_next_block"].as_str().unwrap_or("");
    if !min_name.is_empty() && rune < rune_number(min_name)? {
        return Err(format!("{spaced} is not open yet: names must be at least as long as {min_name} now (shorter ones unlock over time)."));
    }
    let reveal_fee = fee_at(vsize(rw), rate);
    let commit_value = POSTAGE + reveal_fee;
    let dust = crate::wallets::dust_hex(n.net, &mine);
    let coins = sorted_clean(node, &address)?;
    let weight = |k: usize, ch: bool| 42 + IN_WU * k as u64 + 172 + if ch { out_wu(22) } else { 0 };
    let (inputs, fee, change) = fund(&coins, 0, 0, commit_value, rate, dust, &weight)
        .ok_or_else(|| format!("Not enough free {} on {address} (about {} sat for commit and reveal).{}", n.unit, commit_value + fee_at(vsize(weight(1, true)), rate), waits(node, n, &address)))?;
    let mut outputs = vec![json!({"value": commit_value, "script": spk_hex})];
    if change > 0 {
        outputs.push(json!({"value": change, "script": mine}));
    }
    v["phase"] = json!("commit");
    let txt = |k: &str| f[k].as_str().unwrap_or("").trim().to_string();
    let mut form = json!({"rune": spaced.clone(), "divisibility": div.to_string(), "symbol": sym, "premine": txt("premine"), "amount": txt("amount"), "cap": txt("cap")});
    if !picture.is_empty() {
        form["picture"] = json!(picture);
    }
    v["tx"] = json!({"version": 2, "locktime": 0, "inputs": inputs, "outputs": outputs, "fee": fee, "chain": n.net, "kind": "native",
        "note": {"kind": "etch", "script": spk_hex, "leaf": hex::encode(tap_leaf(&script)), "form": form}});
    v["reveal_fee"] = json!(reveal_fee);
    v["reveal_weight"] = json!(rw);
    Ok(v)
}

/// After /api/ord/send passed a transaction on: remember its Taproot outputs (commits) until their block
pub fn remember_commits(tx: &Value, txid: &str) {
    for o in tx["outputs"].as_array().cloned().unwrap_or_default() {
        if let Some(s) = o["script"].as_str().filter(|s| s.len() == 68 && s.starts_with("5120")) {
            let mut m = sent_commits().lock().unwrap();
            if m.len() > 500 {
                m.clear();
            }
            m.insert(s.to_string(), txid.to_string());
        }
    }
}

// ------------------------------------------------------------------ Recover: coins on Taproot back to SegWit
//
// User 2026-12-11: no coins may stay on Taproot. Three places, each computed from the BIP86 key (and the content or the
// rune name) - nothing stored:
//   key        the background Taproot address itself (BIP86, no script tree)
//   inscribe   a commit for this content whose reveal never came (take the coins instead of inscribing)
//   etch       a commit for this rune name (e.g. the name was etched by someone else)
// Spent by the key path (BIP341, the key tweaked with the script tree's root), everything to the SegWit address in one
// output; whatever the outputs carry (inscriptions, runes) goes along to the SegWit address too.

/// Unspent outputs at a Taproot address with this script, as inputs ({txid, vout, amount, script, sequence})
pub fn taproot_outputs(node: &dyn Node, address: &str, spk_hex: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    let mut after = Value::Null;
    for _ in 0..50 {
        let o = node.call("ord_outputs_address", json!([address, "any", after]))?;
        for x in o["outputs"].as_array().cloned().unwrap_or_default() {
            if x["spent"] != false || x["script_pubkey"].as_str() != Some(spk_hex) {
                continue;
            }
            let (txid, vout) = x["outpoint"].as_str().and_then(|s| s.split_once(':')).ok_or("outpoint")?;
            out.push(json!({"txid": txid, "vout": vout.parse::<u64>().map_err(|_| "vout")?, "amount": x["value"], "script": spk_hex, "sequence": SEQ,
                "inscriptions": x["inscriptions"], "runes": x["runes"]}));
        }
        if o["more"] != true {
            break;
        }
        after = o["next"].clone();
    }
    Ok(out)
}

/// The spaced form of a rune name ("ARCADE•TEST")
fn spaced_text(name: &str, spacers: u32) -> String {
    let mut s = String::new();
    for (i, c) in name.chars().enumerate() {
        s.push(c);
        if spacers & (1 << i) != 0 {
            s.push('•');
        }
    }
    s
}

/// For the view's hint: what sits on the background Taproot address (the page names it only while unlocked)
pub fn taproot_status(node: &dyn Node, n: &Net, taproot: &str) -> Result<Value, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let taproot = taproot.trim().to_ascii_lowercase();
    let spk = crate::wallets::script_to(p, &taproot).map_err(|_| "Invalid Taproot address".to_string())?;
    if spk.len() != 68 || !spk.starts_with("5120") {
        return Err("Invalid Taproot address".into());
    }
    let outs = taproot_outputs(node, &taproot, &spk)?;
    let carried = outs.iter().filter(|c| c["inscriptions"].as_array().is_some_and(|l| !l.is_empty()) || c["runes"].as_object().is_some_and(|m| !m.is_empty())).count();
    let total: u64 = outs.iter().map(|c| c["amount"].as_u64().unwrap_or(0)).sum();
    Ok(json!({"address": taproot, "outputs": outs.len(), "total": total, "carried": carried}))
}

// ------------------------------------------------------------------ Commit notes (user 2026-12-12, way C)
//
// So that "Check Taproot" needs no input, the box notes each commit it built - but only once the commit was really sent
// (it cost fees), at most NOTES_PER_ACCOUNT open per account and NOTES_MAX in all, and never the content: kind, the
// commit script, the leaf hash (enough to bring the coins back by the key path; it says nothing about the content), for
// an inscription its content type and size, for an etching the form (public with the reveal anyway). A note goes when
// its commit is spent (reveal or recovery). File: <state>/ord-notes.json {account: [note]}.

pub const NOTES_PER_ACCOUNT: usize = 3;
const NOTES_MAX: usize = 5000;
/// A note whose commit nobody knows (neither in a block nor waiting) is dropped only after this: after a restart of the
/// node its mempool is empty for a while, and the commit can still arrive (Website-Plan 2026-12-26, I6)
const NOTE_GRACE_SECS: u64 = 14 * 24 * 3600;

fn notes() -> &'static std::sync::Mutex<Option<serde_json::Map<String, Value>>> {
    static N: std::sync::OnceLock<std::sync::Mutex<Option<serde_json::Map<String, Value>>>> = std::sync::OnceLock::new();
    N.get_or_init(Default::default)
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Works on the notes (loaded on first use, written back after a change; in tests nothing touches the disk)
fn with_notes<R>(change: bool, f: impl FnOnce(&mut serde_json::Map<String, Value>) -> R) -> R {
    let disk = crate::appnets::state_ready();
    let path = crate::appnets::state_path("ord-notes.json");
    let mut g = notes().lock().unwrap();
    if g.is_none() {
        let m = if disk { std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()).and_then(|v| v.as_object().cloned()) } else { None };
        *g = Some(m.unwrap_or_default());
    }
    let m = g.as_mut().unwrap();
    let r = f(m);
    if change && disk {
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, Value::Object(m.clone()).to_string()).is_ok() {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    r
}

/// The notes of an account on one chain
fn notes_of(account: &str, chain: &str) -> Vec<Value> {
    with_notes(false, |m| m.get(account).and_then(|l| l.as_array()).map(|l| l.iter().filter(|x| x["chain"] == chain).cloned().collect()).unwrap_or_default())
}

pub fn note_remove(account: &str, ids: &[String]) {
    with_notes(true, |m| {
        if let Some(l) = m.get_mut(account).and_then(|l| l.as_array_mut()) {
            l.retain(|x| !ids.iter().any(|i| x["id"].as_str() == Some(i.as_str())));
        }
        m.retain(|_, l| l.as_array().is_some_and(|l| !l.is_empty()));
    });
}

/// Room for one more commit of this account?
fn note_room(account: &str) -> Result<(), String> {
    with_notes(false, |m| {
        if m.get(account).and_then(|l| l.as_array()).map_or(0, |l| l.len()) >= NOTES_PER_ACCOUNT {
            return Err(format!("You have {NOTES_PER_ACCOUNT} unfinished commits – finish them or bring them back first (“Recover” at the bottom of the Ordinals tab)."));
        }
        if m.values().filter_map(|l| l.as_array()).map(|l| l.len()).sum::<usize>() >= NOTES_MAX {
            return Err("The box holds too many unfinished commits right now – please try again later.".into());
        }
        Ok(())
    })
}

/// After /api/ord/send: note a sent commit (the offer carried its note), forget notes whose commit this transaction spends
pub fn notes_after_send(account: &str, tx: &Value, txid: &str) {
    let spent: Vec<String> = tx["inputs"].as_array().map(|l| l.iter().map(|i| format!("{}:{}", i["txid"].as_str().unwrap_or(""), i["vout"])).collect()).unwrap_or_default();
    note_remove(account, &spent);
    if let Some(note) = tx["note"].as_object() {
        let mut note = note.clone();
        note.insert("id".into(), json!(format!("{txid}:0")));
        note.insert("chain".into(), tx["chain"].clone());
        note.insert("created".into(), json!(now_secs()));
        with_notes(true, |m| {
            let l = m.entry(account.to_string()).or_insert(json!([]));
            if let Some(l) = l.as_array_mut() {
                if l.len() < NOTES_PER_ACCOUNT {
                    l.push(Value::Object(note));
                }
            }
        });
    }
}

/// The notes of an account with their state on the chain: "mempool" (not in a block yet), "unseen" (the node does not know
/// it right now) or "ready" (unspent, with value and confirmations; an etching also with blocks_left and name_taken).
/// Dropped only when it is certain that the commit is spent: it stands in a block the index has read, and is not unspent.
fn open_commits(node: &dyn Node, n: &Net, account: &str) -> Result<Vec<Value>, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let hrp = p.bech32_hrp.ok_or("no SegWit on this chain")?;
    let mempool: Vec<String> = node.call("getrawmempool", json!([]))?.as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
    let (mut out, mut gone) = (Vec::new(), Vec::new());
    for mut note in notes_of(account, n.net) {
        let id = note["id"].as_str().unwrap_or("").to_string();
        let spk = note["script"].as_str().unwrap_or("").to_string();
        let q = hex::decode(spk.get(4..).unwrap_or("")).map_err(|_| "note")?;
        let addr = crate::swaps::bech32_encode(hrp, 1, &q);
        let o = node.call("ord_outputs_address", json!([addr, "any", Value::Null]))?;
        let found = o["outputs"].as_array().and_then(|l| l.iter().find(|x| x["outpoint"].as_str() == Some(id.as_str()) && x["spent"] == false).cloned());
        if let Some(x) = found {
            let conf = x["confirmations"].as_u64().unwrap_or(0);
            note["state"] = json!("ready");
            note["value"] = x["value"].clone();
            note["confirmations"] = json!(conf);
            note["carried"] = json!(x["inscriptions"].as_array().is_some_and(|l| !l.is_empty()) || x["runes"].as_object().is_some_and(|m| !m.is_empty()));
            if note["kind"] == "etch" {
                note["blocks_left"] = json!(RUNE_COMMIT_CONFIRMATIONS.saturating_sub(conf));
                let taken = !node.call("ord_rune", json!([note["form"]["rune"]]))?.is_null();
                note["name_taken"] = json!(taken);
            }
            out.push(note);
            continue;
        }
        let txid = id.split(':').next().unwrap_or("");
        let waits = mempool.iter().any(|t| t == txid);
        let block = if waits { None } else { node.call("getrawtransaction", json!([txid])).ok().and_then(|r| r["height"].as_u64()) };
        let read = || node.call("ord_status", json!([])).ok().and_then(|s| s["height"].as_u64()).unwrap_or(0);
        if block.is_some_and(|h| h <= read()) || (!waits && block.is_none() && now_secs().saturating_sub(note["created"].as_u64().unwrap_or(0)) >= NOTE_GRACE_SECS) {
            gone.push(id);
            continue;
        }
        note["state"] = json!(if waits || block.is_some() { "mempool" } else { "unseen" });
        out.push(note);
    }
    if !gone.is_empty() {
        note_remove(account, &gone);
    }
    Ok(out)
}

/// The Etch tab: the account's unfinished etchings, from the notes the box keeps anyway (no key needed: only state,
/// confirmations, blocks left, name taken and the form; finishing still signs in the page). A sign-in has several accounts with
/// their own keys (website plan, package 4): script and leaf let the page tell which of them a commit belongs to
pub fn open_etchings(node: &dyn Node, n: &Net, account: &str) -> Result<Value, String> {
    let list: Vec<Value> = open_commits(node, n, account)?
        .into_iter()
        .filter(|c| c["kind"] == "etch")
        .map(|c| json!({"id": c["id"], "script": c["script"], "leaf": c["leaf"], "state": c["state"], "confirmations": c["confirmations"], "blocks_left": c["blocks_left"], "name_taken": c["name_taken"], "form": c["form"]}))
        .collect();
    Ok(json!({"etchings": list, "needed": RUNE_COMMIT_CONFIRMATIONS}))
}

/// "Check Taproot": the background address (BIP86 key of `x`) and the account's open commits
pub fn taproot_check(node: &dyn Node, n: &Net, account: &str, x: &str) -> Result<Value, String> {
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let xb: [u8; 32] = hex::decode(x).ok().and_then(|v| v.try_into().ok()).ok_or("x-only key: 32 bytes hex")?;
    let q = tweak(&xb, None)?.0;
    let key_address = crate::swaps::bech32_encode(p.bech32_hrp.ok_or("no SegWit on this chain")?, 1, &q);
    let mut key = taproot_status(node, n, &key_address)?;
    key["script"] = json!(format!("5120{}", hex::encode(q)));
    Ok(json!({"key": key, "commits": open_commits(node, n, account)?, "unit": n.unit}))
}

/// Bring back to SegWit: `items` = "key" (the background address) and/or ids of the account's ready commits; one
/// transaction, every input by the key path (inputs carry their leaf hash, none for the background address), one output
pub fn recover_offer(node: &dyn Node, n: &Net, account: &str, address: &str, x: &str, items: &[String], rate: f64) -> Result<Value, String> {
    let address = segwit_address(n, address)?;
    let p = crate::wallets::params(n.net).ok_or("unknown chain")?;
    let mine = crate::wallets::script_to(p, &address)?;
    let xb: [u8; 32] = hex::decode(x).ok().and_then(|v| v.try_into().ok()).ok_or("x-only key: 32 bytes hex")?;
    check_rate(n, rate)?;
    if items.is_empty() {
        return Err("Nothing chosen.".into());
    }
    let check = taproot_check(node, n, account, x)?;
    let mut ins = Vec::new();
    let mut carried = 0;
    if items.iter().any(|i| i == "key") {
        let spk = check["key"]["script"].as_str().unwrap_or("").to_string();
        let addr = check["key"]["address"].as_str().unwrap_or("").to_string();
        for mut i in taproot_outputs(node, &addr, &spk)? {
            carried += usize::from(i["inscriptions"].as_array().is_some_and(|l| !l.is_empty()) || i["runes"].as_object().is_some_and(|m| !m.is_empty()));
            i["leaf"] = Value::Null;
            ins.push(i);
        }
    }
    for c in check["commits"].as_array().cloned().unwrap_or_default() {
        let id = c["id"].as_str().unwrap_or("");
        if !items.iter().any(|i| i == id) || c["state"] != "ready" {
            continue;
        }
        // the leaf must belong to this key and this script (else the page could not sign anyway)
        let leaf: [u8; 32] = hex::decode(c["leaf"].as_str().unwrap_or("")).ok().and_then(|v| v.try_into().ok()).ok_or("note")?;
        if format!("5120{}", hex::encode(tweak(&xb, Some(&leaf))?.0)) != c["script"] {
            return Err("This commit belongs to another key.".into());
        }
        let (txid, vout) = id.split_once(':').ok_or("note")?;
        carried += usize::from(c["carried"] == true);
        ins.push(json!({"txid": txid, "vout": vout.parse::<u64>().map_err(|_| "note")?, "amount": c["value"], "script": c["script"], "sequence": SEQ, "leaf": c["leaf"]}));
    }
    ins.truncate(200);
    if ins.is_empty() {
        return Err("Nothing there to bring back (a commit still waiting for its block can be brought back after it).".into());
    }
    let total: u64 = ins.iter().map(|c| c["amount"].as_u64().unwrap_or(0)).sum();
    // key path input: 41 bytes + witness (count 1, 64-byte signature) = 164 + 66 WU
    let fee = fee_at(vsize(42 + 230 * ins.len() as u64 + out_wu(22)), rate);
    let dust = crate::wallets::dust_hex(n.net, &mine);
    if total < fee + dust {
        return Err(format!("Only {total} sat there – too little to pay the fee for bringing it back."));
    }
    for i in &mut ins {
        if let Some(o) = i.as_object_mut() {
            o.remove("inscriptions");
            o.remove("runes");
        }
    }
    Ok(json!({"tx": {"version": 2, "locktime": 0, "inputs": ins, "outputs": [{"value": total - fee, "script": mine}], "fee": fee, "chain": n.net, "kind": "taproot-key"},
        "total": total, "carried": carried, "address": address, "unit": n.unit}))
}

/// The one inscription that may land elsewhere than on the SegWit address: a token transfer on one of the account's old
/// arcade addresses (oldaddr.rs, user 2026-12-25). Its free balance hangs on that address and only an inscription there can
/// move it; the move then brings the inscription to the new address. Refused while something there waits for its block
/// (an earlier transfer would not be counted yet and the balance be inscribed twice).
fn old_transfer(n: &Net, dest: &str, content_type: &str, body: &[u8]) -> Result<(), String> {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let protocol = n.token_name.to_ascii_lowercase();
    if !content_type.starts_with("text/plain") || v["op"] != "transfer" || v["p"].as_str() != Some(protocol.as_str()) {
        return Err("Only a token transfer may be inscribed on an old address.".into());
    }
    if crate::wallets::coins_at(n.net, &[dest.to_string()])?.iter().any(|c| c["confirmations"].as_u64().unwrap_or(0) == 0) {
        return Err("Something on the old address waits for its block – go on after the next block.".into());
    }
    Ok(())
}

/// /api/ord/<op> (signed in, account `pk`). Body "chain": ltctest, btctest or ltc.
pub fn api(app: &crate::App, pk: &str, method: &str, op: &str, body: &Value) -> Result<Value, (u16, String)> {
    run(app, pk, method, op, body).map_err(|(code, e)| (code, whole(e)))
}

/// A single word as a reason ("satpoint", "rune id") only names the field that was missing in an answer of the index or in the
/// form: said as a sentence (Website-Plan 2026-12-26, G19)
fn whole(e: String) -> String {
    if e.split_whitespace().count() > 2 || e == "unknown" { e } else { format!("Something in this form or in the answer of this arcade's index is missing or wrong ({e}). Nothing was sent. Please try again in a moment.") }
}

fn run(app: &crate::App, pk: &str, method: &str, op: &str, body: &Value) -> Result<Value, (u16, String)> {
    if (method, op) == ("POST", "send") {
        // commit or reveal of an offer (same check as /api/chainsend: exactly the offered transaction)
        let tx = body["offer"].as_str().and_then(|id| app.offers.lock().unwrap().get(id).map(|o| o.1.clone()));
        let r = crate::wallets::pay_send(app, pk, body).map_err(|e| (400, e))?;
        if let (Some(tx), Some(txid)) = (tx, r["txid"].as_str()) {
            crate::waiting::sent(&tx, txid);
            remember_commits(&tx, txid);
            notes_after_send(pk, &tx, txid);
        }
        return Ok(r);
    }
    let chain = body["chain"].as_str().unwrap_or("");
    let n = match op {
        "mb" | "mbsplit" if chain == BTC_MB.net => &BTC_MB,
        _ => net(chain).ok_or((400, "no Ordinals on this chain".to_string()))?,
    };
    let node = live(n).map_err(|e| (409, e))?;
    match (method, op) {
        ("POST", "mbsplit") => {
            let mut v = mb_split(&node, n, body["address"].as_str().unwrap_or(""), body).map_err(|e| (400, e))?;
            if v["tx"].is_object() {
                v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            }
            Ok(v)
        }
        ("POST", "view") => {
            let mut v = view(&node, n, body["address"].as_str().unwrap_or("")).map_err(|e| (400, e))?;
            if let Some(t) = body["taproot"].as_str().filter(|t| !t.is_empty()) {
                v["taproot"] = taproot_status(&node, n, t).map_err(|e| (400, e))?;
            }
            Ok(v)
        }
        ("POST", "content") => content(&node, body["id"].as_str().unwrap_or("")).map_err(|e| (400, e)),
        ("POST", "check") => check(&node, n, body["kind"].as_str().unwrap_or(""), body["key"].as_str().unwrap_or("")).map_err(|e| (400, e)),
        ("POST", "mapblock") => map_block(&node, n, body["height"].as_str().unwrap_or("")).map_err(|e| (400, e)),
        ("POST", "rune_mint") => {
            let mut v = mint_offer(&node, n, body["address"].as_str().unwrap_or(""), body["rune"].as_str().unwrap_or(""), body["rate"].as_f64().unwrap_or(0.0)).map_err(|e| (400, e))?;
            v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            Ok(v)
        }
        ("POST", "rune_send") => {
            let mut v = rune_send_offer(&node, n, body["address"].as_str().unwrap_or(""), body["rune"].as_str().unwrap_or(""), body["amount"].as_str().unwrap_or(""), body["to"].as_str().unwrap_or(""), body["rate"].as_f64().unwrap_or(0.0)).map_err(|e| (400, e))?;
            v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            Ok(v)
        }
        ("POST", "etch") => {
            let mut v = etch_offer(&node, n, body["address"].as_str().unwrap_or(""), body["x"].as_str().unwrap_or(""), body, body["rate"].as_f64().unwrap_or(0.0)).map_err(|e| (400, e))?;
            if v["phase"] == "commit" {
                open_commits(&node, n, pk).map_err(|e| (400, e))?;
                note_room(pk).map_err(|e| (400, e))?;
            }
            if v["tx"].is_object() {
                v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            }
            Ok(v)
        }
        ("POST", "etchings") => open_etchings(&node, n, pk).map_err(|e| (400, e)),
        ("POST", "taproot") => taproot_check(&node, n, pk, body["x"].as_str().unwrap_or("")).map_err(|e| (400, e)),
        ("POST", "recover") => {
            let items: Vec<String> = body["items"].as_array().map(|l| l.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let mut v = recover_offer(&node, n, pk, body["address"].as_str().unwrap_or(""), body["x"].as_str().unwrap_or(""), &items, body["rate"].as_f64().unwrap_or(0.0)).map_err(|e| (400, e))?;
            v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            Ok(v)
        }
        ("POST", "send_offer") => {
            let row = Row::of(app, pk, n.net, body).map_err(|e| (400, e))?;
            let r = send_offer(&node, n, body["address"].as_str().unwrap_or(""), body["id"].as_str().unwrap_or(""), body["to"].as_str().unwrap_or(""), body["rate"].as_f64().unwrap_or(0.0), &row);
            let mut v = crate::waiting::later(body, r).map_err(|e| (400, e))?;
            if v["tx"].is_object() {
                v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
            }
            Ok(v)
        }
        ("POST", "mb") => {
            let payload = hex::decode(body["payload"].as_str().unwrap_or("").trim()).map_err(|_| (400, "payload: hex".to_string()))?;
            let pay: Vec<(String, u64)> = body["pay"].as_array().map(|l| l.iter().filter_map(|p| Some((p["to"].as_str()?.to_string(), p["value"].as_u64()?))).collect()).unwrap_or_default();
            let address = body["address"].as_str().unwrap_or("");
            let mut row = Row::of(app, pk, n.net, body).map_err(|e| (400, e))?;
            if let (true, Some(t), Some(p)) = (row.is_empty(), body["parent"].as_str(), crate::wallets::params(n.net)) {
                row.waits_on(&|m, q| node.call(m, q), p, address, t.trim()).map_err(|e| (400, e))?;
            }
            let r = mb_offer(&node, n, address, body["x"].as_str().unwrap_or(""), &payload, &pay, &row, body["rate"].as_f64().unwrap_or(0.0));
            let mut v = crate::waiting::later(body, r).map_err(|e| (400, e))?;
            if v["later"].is_string() {
                return Ok(v);
            }
            if v["via"] == "opreturn" {
                v["offer"] = json!(crate::wallets::store_offer(app, n.net, &v["tx"], pk));
                return Ok(v);
            }
            if v["phase"] == "commit" {
                open_commits(&node, n, pk).map_err(|e| (400, e))?;
                note_room(pk).map_err(|e| (400, e))?;
                v["commit_offer"] = json!(crate::wallets::store_offer(app, n.net, &v["commit"], pk));
            }
            v["reveal_offer"] = json!(crate::wallets::store_offer(app, n.net, &v["reveal"], pk));
            Ok(v)
        }
        ("POST", "inscribe") => {
            use base64::Engine;
            let data = base64::engine::general_purpose::STANDARD.decode(body["body"].as_str().unwrap_or("")).map_err(|_| (400, "content: base64 expected".to_string()))?;
            let rate = body["rate"].as_f64().unwrap_or(0.0);
            let dest = body["dest"].as_str();
            if let Some(d) = dest {
                old_transfer(n, d, body["content_type"].as_str().unwrap_or(""), &data).map_err(|e| (400, e))?;
            }
            let row = Row::of(app, pk, n.net, body).map_err(|e| (400, e))?;
            let r = inscribe_offer(&node, n, body["address"].as_str().unwrap_or(""), body["x"].as_str().unwrap_or(""), body["content_type"].as_str().unwrap_or(""), &data, body["parent"].as_str(), dest, rate, &row);
            let mut v = crate::waiting::later(body, r).map_err(|e| (400, e))?;
            if v["later"].is_string() {
                return Ok(v);
            }
            if v["phase"] == "commit" {
                open_commits(&node, n, pk).map_err(|e| (400, e))?;
                note_room(pk).map_err(|e| (400, e))?;
                v["commit_offer"] = json!(crate::wallets::store_offer(app, n.net, &v["commit"], pk));
            }
            v["reveal_offer"] = json!(crate::wallets::store_offer(app, n.net, &v["reveal"], pk));
            Ok(v)
        }
        _ => Err((404, "unknown".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake(HashMap<String, Value>);
    impl Node for Fake {
        fn call(&self, method: &str, params: Value) -> Result<Value, String> {
            let key = format!("{method} {params}");
            self.0.get(&key).or_else(|| self.0.get(method)).cloned().ok_or(format!("no answer for {key}"))
        }
    }

    #[test]
    fn a_reason_is_a_whole_sentence() {
        assert!(whole("satpoint".into()).contains("(satpoint)") && whole("rune id".into()).ends_with("in a moment."));
        assert_eq!(whole("No such rune".into()), "No such rune");
        assert_eq!(whole(crate::wallets::SILENT.into()), crate::wallets::SILENT);
    }

    #[test]
    fn base64_as_rfc4648() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn view_of_a_segwit_address() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let id = format!("{}i0", "ab".repeat(32));
        let mut m = HashMap::new();
        m.insert("ord_status".into(), json!({"height": 100}));
        m.insert(format!("ord_address [\"{a}\"]"), json!({"inscriptions": [id], "runes_balances": [["RUNE", 5, "$"]], "outputs": []}));
        m.insert("sns_by_inscriptions".into(), json!({"names": [{"inscription_id": id, "name": "x.btc"}]}));
        m.insert("ord_inscription".into(), json!({"number": 7, "height": 90, "content_type": "text/plain", "content_length": 5}));
        m.insert("bitmap_by_inscription".into(), Value::Null);
        m.insert("brc20_address_balances".into(), json!({"balances": [{"tick": "ordi"}]}));
        let v = view(&Fake(m.clone()), n, &a.to_ascii_uppercase()).unwrap();
        assert_eq!(v["address"], a);
        assert_eq!(v["inscriptions"][0]["number"], 7);
        assert_eq!(v["inscriptions"][0]["name"], "x.btc");
        assert_eq!(v["tokens"][0]["tick"], "ordi");
        assert_eq!(v["runes"][0][0], "RUNE");
        // a rune without an answer from ord_rune has no picture; with one, its etching inscription ("parent")
        assert_eq!(v["rune_pictures"], json!({}));
        m.insert("ord_rune [\"RUNE\"]".into(), json!({"id": "5:1", "parent": id}));
        // C9: the transfer inscriptions that still count
        m.insert("brc20_get_valid_tx_notes_of_wallet".into(), json!({"unused_txes": [{"tick": "ordi", "inscription_id": id, "amount": "5", "genesis_height": 90}], "block_height": 100}));
        assert_eq!(view(&Fake(m.clone()), n, a).unwrap()["transfers"][0]["inscription_id"], json!(id));
        assert_eq!(view(&Fake(m), n, a).unwrap()["rune_pictures"], json!({"RUNE": id}));
        assert_eq!(v["token_name"], "BRC-20");
        assert_eq!(v["transfers"], Value::Null, "the index said nothing");
        // Ord works on native SegWit only
        let legacy = "mipcBbFg9gMiCh81Kj8tqqdgoZub1ZJRfn";
        assert_eq!(view(&Fake(HashMap::new()), n, legacy).unwrap_err(), "Ordinals use the Native SegWit address only");
    }

    #[test]
    fn taproot_as_bip341_vectors() {
        let x: [u8; 32] = hex::decode("d6889cb081036e0faefa3a35157ad71086b123b2b144b649798b494c300a961d").unwrap().try_into().unwrap();
        assert_eq!(hex::encode(tweak(&x, None).unwrap().0), "53a1f6e454df1aa2776a2814a721372d6258050de330b3c6d10ee8f4e0dda343");
        let x: [u8; 32] = hex::decode("187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27").unwrap().try_into().unwrap();
        let s = hex::decode("20d85a959b0290bf19bb89ed43c916be835475d013da4b362117393e25a48229b8ac").unwrap();
        let (spk, control) = commit_of(&x, &s).unwrap();
        assert_eq!(hex::encode(&spk[2..]), "147c9c57132f6e7ecddba9800bb0c4449251c92a1e60371ee77557b6620f3ea3");
        assert_eq!(hex::encode(control), "c1187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27");
        let x: [u8; 32] = hex::decode("93478e9488f956df2396be2ce6c5cced75f900dfa18e7dabd2428aae78451820").unwrap().try_into().unwrap();
        let s = hex::decode("20b617298552a72ade070667e86ca63b8f5789a9fe8731ef91202a91c9f3459007ac").unwrap();
        let (spk, control) = commit_of(&x, &s).unwrap();
        assert_eq!(hex::encode(&spk[2..]), "e4d810fd50586274face62b8a807eb9719cef49c04177cc6b76a9a4251d5450e");
        assert_eq!(control[0], 0xc0);
    }

    /// The box and the browser (ordtx.js, fixture from node) build the same envelope, commit and reveal weight
    #[test]
    fn same_envelope_as_the_browser() {
        let x: [u8; 32] = hex::decode("187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27").unwrap().try_into().unwrap();
        let s = envelope(&x, "text/plain;charset=utf-8", "a".repeat(1100).as_bytes());
        assert_eq!(s.len(), 1176);
        assert_eq!(hex::encode(sha(&[&s])), "2be82f7a52cd273bf89bb80e14f2e2c22f172ef9fd04077a91b2473fb0edf35b");
        let (spk, control) = commit_of(&x, &s).unwrap();
        assert_eq!(hex::encode(&spk[2..]), "c7f0530e614a331baae6a253c9e322cb8eb6663d119993c93b24f1aef049d9a3");
        assert_eq!(reveal_weight(&s, &control), 1609);
    }

    #[test]
    fn inscribe_spends_only_clean_coins() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let t = |c: char| c.to_string().repeat(64);
        let mut m = HashMap::new();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", t('a')), "value": 50_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {}, "script_pubkey": mine},
            {"outpoint": format!("{}:1", t('b')), "value": 900_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [format!("{}i0", t('c'))], "runes": {}, "script_pubkey": mine},
            {"outpoint": format!("{}:2", t('d')), "value": 800_000, "indexed": false, "spent": false, "confirmations": 0, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let v = inscribe_offer(&Fake(m.clone()), n, a, x, "text/plain;charset=utf-8", b"hello", None, None, 2.0, &Row::default()).unwrap();
        let c = &v["commit"];
        assert_eq!(c["inputs"].as_array().unwrap().len(), 1);
        assert_eq!(c["inputs"][0]["txid"], t('a'));
        let reveal_fee = v["reveal"]["fee"].as_u64().unwrap();
        assert_eq!(c["outputs"][0]["value"].as_u64().unwrap(), POSTAGE + reveal_fee);
        assert_eq!(v["reveal"]["outputs"][0]["script"], mine);
        assert_eq!(v["reveal"]["inputs"][0]["txid"], v["commit_txid"]);
        let outs: u64 = c["outputs"].as_array().unwrap().iter().map(|o| o["value"].as_u64().unwrap()).sum();
        assert_eq!(50_000 - outs, c["fee"].as_u64().unwrap());
        // a token transfer for an old address (oldaddr.rs): only the reveal's output changes, its fee pays for the longer script
        let old = "2N3oefVeg6stiTb5Kh3ozCSkaqmx91FDbsm";
        let w = inscribe_offer(&Fake(m.clone()), n, a, x, "text/plain;charset=utf-8", b"hello", None, Some(old), 2.0, &Row::default()).unwrap();
        assert_eq!(w["reveal"]["outputs"][0]["script"].as_str(), Some(crate::wallets::script_to(crate::wallets::params("btctest").unwrap(), old).unwrap().as_str()));
        assert_eq!((w["commit"]["outputs"][1]["script"].as_str(), w["reveal_weight"].as_u64().unwrap()), (Some(mine), v["reveal_weight"].as_u64().unwrap() + 4));
        assert!(old_transfer(n, old, "text/plain", b"{\"p\":\"brc-20\",\"op\":\"mint\"}").is_err() && old_transfer(n, old, "image/png", b"x").is_err());
        // a reveal above 400,000 WU is refused
        let big = vec![0u8; 400_000];
        assert!(inscribe_offer(&Fake(m.clone()), n, a, x, "image/png", &big, None, None, 2.0, &Row::default()).unwrap_err().contains("Too large"));
        // too little clean money (the inscribed 900,000 do not count, and nothing of the own waits)
        m.insert("getaddresscoins".into(), json!({"height": 9, "coins": []}));
        assert!(inscribe_offer(&Fake(m), n, a, x, "text/plain", &[1; 150_000], None, None, 2.0, &Row::default()).unwrap_err().contains("Not enough free"));
    }

    /// LTC-20 self-mint (user 2026-12-20): the mint carries the deploy as parent (tag 3 = its txid, internal order);
    /// the reveal spends the commit first and the parent's coin second, and gives the parent back with its full value
    #[test]
    fn a_mint_with_a_parent_spends_the_parent_and_gives_it_back() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let pt = "0123456789abcdef".repeat(4);
        let id = format!("{pt}i0");
        let body = br#"{"p":"ltc-20","op":"mint","tick":"fives","amt":"1"}"#;
        let base = |inscriptions: Value| {
            let mut m = HashMap::new();
            m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
                {"outpoint": format!("{}:0", "a".repeat(64)), "value": 1_000_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
            m.insert(format!("ord_inscription [\"{id}\"]"), json!({"satpoint": format!("{pt}:1:0")}));
            m.insert(format!("ord_output [\"{pt}:1\"]"), json!({"value": 10_000, "indexed": true, "spent": false, "confirmations": 2,
                "inscriptions": inscriptions, "runes": {}, "script_pubkey": mine}));
            m
        };
        let m = base(json!([id]));
        let v = inscribe_offer(&Fake(m.clone()), n, a, x, "text/plain;charset=utf-8", body, Some(&id), None, 2.0, &Row::default()).unwrap();
        let r = &v["reveal"];
        assert_eq!(r["inputs"].as_array().unwrap().len(), 2);
        assert_eq!((r["inputs"][0]["txid"].as_str(), r["inputs"][0]["vout"].as_u64()), (v["commit_txid"].as_str(), Some(0)));
        assert_eq!((r["inputs"][1]["txid"].as_str(), r["inputs"][1]["vout"].as_u64(), r["inputs"][1]["amount"].as_u64()), (Some(pt.as_str()), Some(1), Some(10_000)));
        assert_eq!((r["inputs"][1]["script"].as_str(), r["inputs"][1].get("offset")), (Some(mine), None));
        assert_eq!(r["outputs"], json!([{"value": POSTAGE, "script": mine}, {"value": 10_000, "script": mine}]));
        // the commit is for the envelope with tag 3 = the parent's txid in internal byte order, and the fee counts the parent
        let xb: [u8; 32] = hex::decode(x).unwrap().try_into().unwrap();
        let mut tag = hex::decode(&pt).unwrap();
        tag.reverse();
        let script = envelope_tags(&xb, "text/plain;charset=utf-8", body, &[(3, &tag)]);
        let (spk, control) = commit_of(&xb, &script).unwrap();
        assert_eq!(v["commit"]["outputs"][0]["script"], hex::encode(&spk));
        assert_eq!(v["reveal_weight"].as_u64(), Some(reveal_weight(&script, &control) + PARENT_WU));
        assert_eq!(r["fee"].as_u64(), Some(fee_at(vsize(reveal_weight(&script, &control) + PARENT_WU), 2.0)));
        assert_eq!(v["commit"]["note"]["parent"], id);
        assert_eq!(v["reveal_txid"].as_str().map(String::from), txid_of(r).ok());
        // refused: another index than i0, a coin with more inscriptions, a fee that would eat the parent's sat
        assert!(inscribe_offer(&Fake(m.clone()), n, a, x, "text/plain", body, Some(&format!("{pt}i1")), None, 2.0, &Row::default()).unwrap_err().contains("ending in i0"));
        let two = base(json!([id, format!("{}i0", "e".repeat(64))]));
        assert!(inscribe_offer(&Fake(two), n, a, x, "text/plain", body, Some(&id), None, 2.0, &Row::default()).unwrap_err().contains("other inscriptions"));
        assert!(inscribe_offer(&Fake(m), n, a, x, "text/plain", body, Some(&id), None, 60.0, &Row::default()).unwrap_err().contains("fee is too high"));
    }

    /// End to end with the page (ordtx-test/sign.mjs): 1. this probe writes an offer for the test words,
    /// 2. node signs it as ord.js does, 3. ord_probe_verify checks both with Bitcoin Core's script check (taproot on).
    /// ORD_PROBE_DIR=/root/ordtx-test cargo test ord_probe -- --ignored --test-threads 1
    #[test]
    #[ignore]
    fn ord_probe_1_offer() {
        let dir = std::env::var("ORD_PROBE_DIR").unwrap();
        let n = net("btctest").unwrap();
        let a = "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl";
        let mine = "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1";
        let mut m = HashMap::new();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 30_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine},
            {"outpoint": format!("{}:0", "7a".repeat(32)), "value": 25_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let body = "Hello from the Arcade – ".repeat(1200);
        let mut v = inscribe_offer(&Fake(m), n, a, "55355ca83c973f1d97ce0e3843c85d78905af16b4dc531bc488e57212d230116", "text/plain;charset=utf-8", body.as_bytes(), None, None, 3.5, &Row::default()).unwrap();
        assert_eq!(v["commit"]["inputs"].as_array().unwrap().len(), 2);
        v["test_body"] = json!(body);
        v["test_ctype"] = json!("text/plain;charset=utf-8");
        std::fs::write(format!("{dir}/offer.json"), v.to_string()).unwrap();
        // and a send of an inscription sitting on the test address to the BIP84 address of "zoo … wrong" (any address)
        let mut m = HashMap::new();
        let id = format!("{}i0", "c4".repeat(32));
        m.insert("ord_inscription".into(), json!({"satpoint": format!("{}:0:0", "c4".repeat(32))}));
        m.insert("ord_output".into(), json!({"outpoint": format!("{}:0", "c4".repeat(32)), "value": 10_000, "indexed": true, "spent": false, "confirmations": 2,
            "inscriptions": [id.clone()], "runes": {}, "script_pubkey": mine}));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:3", "5e".repeat(32)), "value": 30_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let mut s = send_offer(&Fake(m), n, a, &id, "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx", 2.0, &Row::default()).unwrap();
        s["test_satpoint"] = json!(format!("{}:0:0", "c4".repeat(32)));
        std::fs::write(format!("{dir}/send.json"), s.to_string()).unwrap();
        // rune mint and rune send on the test address
        let mut m = HashMap::new();
        m.insert("ord_rune".into(), json!({"id": "152360:64", "mintable": true, "entry": {"spaced_rune": "LUNA•RUNE", "divisibility": 0, "terms": {"amount": 1000}}}));
        m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:2", "5e".repeat(32)), "value": 30_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        m.insert(format!("ord_outputs_address [\"{a}\",\"runic\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", "9b".repeat(32)), "value": 10_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {"LUNA•RUNE": {"amount": 2000}}, "script_pubkey": mine}]}));
        m.insert("ord_address".into(), json!({"runes_balances": [["LUNA•RUNE", "2000", null]]}));
        let mint = mint_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", 2.0).unwrap();
        let rsend = rune_send_offer(&Fake(m), n, a, "LUNA•RUNE", "1500", "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx", 2.0).unwrap();
        std::fs::write(format!("{dir}/runes.json"), json!({"mint": mint, "send": rsend}).to_string()).unwrap();
        // etch: commit offer, then (6 confirmations) reveal offer, for the test words' key
        let xk = "55355ca83c973f1d97ce0e3843c85d78905af16b4dc531bc488e57212d230116";
        let f = json!({"rune": "ARCADE•PROBE•RUNE", "divisibility": "2", "symbol": "◎", "premine": "100", "amount": "5", "cap": "1000"});
        let base = || {
            let mut m: HashMap<String, Value> = HashMap::new();
            m.insert("ord_status".into(), json!({"height": 1000, "minimum_rune_for_next_block": "NIH"}));
            m.insert("ord_rune".into(), Value::Null);
            m.insert("getrawmempool".into(), json!([]));
            m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
                {"outpoint": format!("{}:4", "5e".repeat(32)), "value": 60_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
            m
        };
        let mut m = base();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        let c = etch_offer(&Fake(m), n, a, xk, &f, 2.0).unwrap();
        assert_eq!(c["phase"], "commit");
        let mut m = base();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [{"outpoint": format!("{}:0", "e7".repeat(32)), "value": c["tx"]["outputs"][0]["value"], "spent": false, "confirmations": 6, "script_pubkey": c["commit_script"]}]}));
        let r = etch_offer(&Fake(m), n, a, xk, &f, 2.0).unwrap();
        assert_eq!(r["phase"], "reveal");
        std::fs::write(format!("{dir}/etch.json"), json!({"commit": c, "reveal": r, "form": f}).to_string()).unwrap();
        // recover: the background key address, an unfinished inscription commit, an etch commit; and inscribe finishing a commit
        let xk = "55355ca83c973f1d97ce0e3843c85d78905af16b4dc531bc488e57212d230116";
        let xb: [u8; 32] = hex::decode(xk).unwrap().try_into().unwrap();
        let mut rec = serde_json::Map::new();
        let content = "unfinished inscription".as_bytes();
        let ins_spk = commit_of(&xb, &envelope(&xb, "text/plain;charset=utf-8", content)).unwrap().0;
        let (nm, num, sp) = spaced_rune("ARCADE•PROBE•RUNE").unwrap();
        let etch_spk = commit_of(&xb, &envelope_tags(&xb, "text/plain;charset=utf-8", spaced_text(&nm, sp).as_bytes(), &[(13, &rune_commitment(num))])).unwrap().0;
        let key_spk = [&[0x51, 0x20][..], &tweak(&xb, None).unwrap().0].concat();
        // the box noted both commits when they were sent; "Check Taproot" finds them and the background coins
        let acct = "probe-account";
        let ins_script = envelope(&xb, "text/plain;charset=utf-8", content);
        let etch_script = envelope_tags(&xb, "text/plain;charset=utf-8", spaced_text(&nm, sp).as_bytes(), &[(13, &rune_commitment(num))]);
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": [], "note": {"kind": "inscription", "script": hex::encode(&ins_spk), "leaf": hex::encode(tap_leaf(&ins_script)), "content_type": "text/plain;charset=utf-8", "size": content.len()}}), &"d1".repeat(32));
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": [], "note": {"kind": "etch", "script": hex::encode(&etch_spk), "leaf": hex::encode(tap_leaf(&etch_script)), "form": {"rune": "ARCADE•PROBE•RUNE"}}}), &"d2".repeat(32));
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!([]));
        m.insert("ord_rune".into(), Value::Null);
        let hx = |s: &[u8]| crate::swaps::bech32_encode("tb", 1, &s[2..]);
        let o = |t: &str, v: u64, conf: u64, spk: &[u8]| json!({"outpoint": t, "value": v, "spent": false, "confirmations": conf, "script_pubkey": hex::encode(spk), "inscriptions": [], "runes": {}});
        m.insert(format!("ord_outputs_address [\"{}\",\"any\",null]", hx(&key_spk)), json!({"more": false, "outputs": [o(&format!("{}:0", "d0".repeat(32)), 7000, 2, &key_spk), o(&format!("{}:1", "d0".repeat(32)), 8000, 2, &key_spk)]}));
        m.insert(format!("ord_outputs_address [\"{}\",\"any\",null]", hx(&ins_spk)), json!({"more": false, "outputs": [o(&format!("{}:0", "d1".repeat(32)), 12_000, 3, &ins_spk)]}));
        m.insert(format!("ord_outputs_address [\"{}\",\"any\",null]", hx(&etch_spk)), json!({"more": false, "outputs": [o(&format!("{}:0", "d2".repeat(32)), 11_000, 4, &etch_spk)]}));
        let chk = taproot_check(&Fake(m.clone()), n, acct, xk).unwrap();
        assert_eq!((chk["key"]["outputs"].as_u64(), chk["commits"].as_array().unwrap().len()), (Some(2), 2));
        assert_eq!(chk["commits"][1]["blocks_left"], 2);
        // the Etch tab sees only the etching, with its form, and needs no key
        let et = open_etchings(&Fake(m.clone()), n, acct).unwrap();
        assert_eq!(et["etchings"].as_array().unwrap().len(), 1);
        assert_eq!((et["etchings"][0]["blocks_left"].as_u64(), et["etchings"][0]["form"]["rune"].as_str(), et["needed"].as_u64()), (Some(2), Some("ARCADE•PROBE•RUNE"), Some(6)));
        assert_eq!(et["etchings"][0]["state"], "ready");
        assert!(open_etchings(&Fake(m.clone()), n, "someone-else").unwrap()["etchings"].as_array().unwrap().is_empty());
        let all = recover_offer(&Fake(m.clone()), n, acct, a, xk, &["key".into(), format!("{}:0", "d1".repeat(32)), format!("{}:0", "d2".repeat(32))], 2.0).unwrap();
        assert_eq!(all["tx"]["inputs"].as_array().unwrap().len(), 4);
        rec.insert("all".into(), all);
        rec.insert("etch".into(), recover_offer(&Fake(m), n, acct, a, xk, &[format!("{}:0", "d2".repeat(32))], 2.0).unwrap());
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [{"outpoint": format!("{}:1", "c7".repeat(32)), "value": 12_000, "spent": false, "confirmations": 1, "script_pubkey": hex::encode(&ins_spk)}]}));
        let fin = inscribe_offer(&Fake(m), n, a, xk, "text/plain;charset=utf-8", content, None, None, 2.0, &Row::default()).unwrap();
        assert_eq!(fin["phase"], "reveal");
        rec.insert("finish".into(), fin);
        std::fs::write(format!("{dir}/recover.json"), Value::Object(rec).to_string()).unwrap();
    }

    #[test]
    #[ignore]
    fn ord_probe_2_verify() {
        let dir = std::env::var("ORD_PROBE_DIR").unwrap();
        let o: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/offer.json")).unwrap()).unwrap();
        let s: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/signed.json")).unwrap()).unwrap();
        let check = |raw: &[u8], prev: &[Value]| {
            let scripts: Vec<Vec<u8>> = prev.iter().map(|i| hex::decode(i["script"].as_str().unwrap()).unwrap()).collect();
            let utxos: Vec<bitcoinconsensus::Utxo> = prev.iter().zip(&scripts).map(|(i, sc)| bitcoinconsensus::Utxo {
                script_pubkey: sc.as_ptr(), script_pubkey_len: sc.len() as u32, value: i["amount"].as_i64().unwrap() }).collect();
            for (k, i) in prev.iter().enumerate() {
                let flags = bitcoinconsensus::VERIFY_ALL_PRE_TAPROOT | bitcoinconsensus::VERIFY_TAPROOT;
                let r = bitcoinconsensus::verify_with_flags(&scripts[k], i["amount"].as_u64().unwrap(), raw, Some(&utxos), k, flags);
                assert!(r.is_ok(), "input {k}: {r:?}");
            }
        };
        let commit = hex::decode(s["commit"].as_str().unwrap()).unwrap();
        check(&commit, o["commit"]["inputs"].as_array().unwrap());
        let reveal = hex::decode(s["reveal"].as_str().unwrap()).unwrap();
        check(&reveal, o["reveal"]["inputs"].as_array().unwrap());
        // the signed commit has the txid the box gave the reveal (SegWit: witness not in the txid)
        let t = arcade_chain::Tx::parse_with(&commit, &crate::wallets::params("btctest").unwrap().format).unwrap();
        assert_eq!(t.txid.to_hex(), o["commit_txid"].as_str().unwrap());
        let r = arcade_chain::Tx::parse_with(&reveal, &crate::wallets::params("btctest").unwrap().format).unwrap();
        assert_eq!(format!("{}i0", r.txid.to_hex()), o["inscription_id"].as_str().unwrap());
        let so: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/send.json")).unwrap()).unwrap();
        let sent = hex::decode(s["send"].as_str().unwrap()).unwrap();
        check(&sent, so["tx"]["inputs"].as_array().unwrap());
        let eo: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/etch.json")).unwrap()).unwrap();
        for k in ["commit", "reveal"] {
            let raw = hex::decode(s[format!("etch_{k}")].as_str().unwrap()).unwrap();
            check(&raw, eo[k]["tx"]["inputs"].as_array().unwrap());
        }
        let rc: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/recover.json")).unwrap()).unwrap();
        for k in ["all", "etch"] {
            let raw = hex::decode(s[format!("rec_{k}")].as_str().unwrap()).unwrap();
            check(&raw, rc[k]["tx"]["inputs"].as_array().unwrap());
        }
        let raw = hex::decode(s["finish"].as_str().unwrap()).unwrap();
        check(&raw, rc["finish"]["reveal"]["inputs"].as_array().unwrap());
        let ro: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/runes.json")).unwrap()).unwrap();
        for k in ["mint", "send"] {
            let raw = hex::decode(s[format!("rune_{k}")].as_str().unwrap()).unwrap();
            check(&raw, ro[k]["tx"]["inputs"].as_array().unwrap());
        }
        // the weight the box computed in advance is the real one
        let base = r.encode_legacy().len() as u64;
        assert_eq!(base * 3 + reveal.len() as u64, o["reveal_weight"].as_u64().unwrap());
    }

    /// LTC-20 self-mint end to end (2026-12-20): 1. offer with a parent for the test words, 2. pmint.mjs signs it as
    /// ord.js does, 3. Bitcoin Core's script check (taproot on) passes both inputs of the reveal and the commit.
    /// ORD_PROBE_DIR=/root/ordtx-test cargo test ord_probe_parent -- --ignored --test-threads 1 (node pmint.mjs between)
    #[test]
    #[ignore]
    fn ord_probe_parent_1_offer() {
        let dir = std::env::var("ORD_PROBE_DIR").unwrap();
        let n = net("btctest").unwrap();
        let a = "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl";
        let mine = "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1";
        let pt = "c5".repeat(32);
        let id = format!("{pt}i0");
        let mut m = HashMap::new();
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 30_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        m.insert("ord_inscription".into(), json!({"satpoint": format!("{pt}:0:0")}));
        m.insert("ord_output".into(), json!({"value": 10_000, "indexed": true, "spent": false, "confirmations": 2, "inscriptions": [id.clone()], "runes": {}, "script_pubkey": mine}));
        let body = r#"{"p":"ltc-20","op":"mint","tick":"fives","amt":"100"}"#;
        let mut v = inscribe_offer(&Fake(m), n, a, "55355ca83c973f1d97ce0e3843c85d78905af16b4dc531bc488e57212d230116", "text/plain;charset=utf-8", body.as_bytes(), Some(&id), None, 2.0, &Row::default()).unwrap();
        v["test_body"] = json!(body);
        v["test_ctype"] = json!("text/plain;charset=utf-8");
        std::fs::write(format!("{dir}/pmint-offer.json"), v.to_string()).unwrap();
    }

    #[test]
    #[ignore]
    fn ord_probe_parent_2_verify() {
        let dir = std::env::var("ORD_PROBE_DIR").unwrap();
        let o: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/pmint-offer.json")).unwrap()).unwrap();
        let s: Value = serde_json::from_str(&std::fs::read_to_string(format!("{dir}/pmint-signed.json")).unwrap()).unwrap();
        let check = |raw: &[u8], prev: &[Value]| {
            let scripts: Vec<Vec<u8>> = prev.iter().map(|i| hex::decode(i["script"].as_str().unwrap()).unwrap()).collect();
            let utxos: Vec<bitcoinconsensus::Utxo> = prev.iter().zip(&scripts).map(|(i, sc)| bitcoinconsensus::Utxo {
                script_pubkey: sc.as_ptr(), script_pubkey_len: sc.len() as u32, value: i["amount"].as_i64().unwrap() }).collect();
            for (k, i) in prev.iter().enumerate() {
                let flags = bitcoinconsensus::VERIFY_ALL_PRE_TAPROOT | bitcoinconsensus::VERIFY_TAPROOT;
                let r = bitcoinconsensus::verify_with_flags(&scripts[k], i["amount"].as_u64().unwrap(), raw, Some(&utxos), k, flags);
                assert!(r.is_ok(), "input {k}: {r:?}");
            }
        };
        let commit = hex::decode(s["commit"].as_str().unwrap()).unwrap();
        check(&commit, o["commit"]["inputs"].as_array().unwrap());
        let reveal = hex::decode(s["reveal"].as_str().unwrap()).unwrap();
        let ins = o["reveal"]["inputs"].as_array().unwrap();
        assert_eq!(ins.len(), 2);
        check(&reveal, ins);
        let p = crate::wallets::params("btctest").unwrap();
        let r = arcade_chain::Tx::parse_with(&reveal, &p.format).unwrap();
        assert_eq!(format!("{}i0", r.txid.to_hex()), o["inscription_id"].as_str().unwrap());
        assert_eq!(r.inputs[1].prevout.txid.to_hex(), "c5".repeat(32));
        assert_eq!((r.outputs[1].value, hex::encode(&r.outputs[1].script_pubkey)), (10_000, "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1".to_string()));
        // the envelope in input 0 carries tag 3 = the parent's txid (internal order), as ord reads a parent
        let w = &r.inputs[0].witness;
        let script = &w[w.len() - 2];
        let mut tag = vec![0x01, 0x03, 0x20];
        tag.extend(std::iter::repeat_n(0xc5u8, 32));
        assert!(script.windows(tag.len()).any(|x| x == tag.as_slice()), "tag 3 missing");
        // the weight the box computed (and paid for) is at least the real one (DER signatures may be a byte shorter)
        let base = r.encode_legacy().len() as u64;
        let real = base * 3 + reveal.len() as u64;
        let said = o["reveal_weight"].as_u64().unwrap();
        assert!(said >= real && said - real <= 2, "box {said} WU, real {real} WU");
    }

    #[test]
    fn send_moves_only_that_output_and_pays_from_clean_coins() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let to = "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl";
        let t = |c: char| c.to_string().repeat(64);
        let id = format!("{}i0", t('e'));
        let out = |runes: Value, script: &str| json!({"outpoint": format!("{}:0", t('e')), "value": 10_000, "indexed": true, "spent": false, "confirmations": 2,
            "inscriptions": [id.clone()], "runes": runes, "script_pubkey": script});
        let mut m = HashMap::new();
        m.insert("ord_inscription".into(), json!({"satpoint": format!("{}:0:0", t('e'))}));
        m.insert("ord_output".into(), out(json!({}), mine));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", t('a')), "value": 40_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let v = send_offer(&Fake(m.clone()), n, a, &id, to, 2.0, &Row::default()).unwrap();
        let tx = &v["tx"];
        assert_eq!(tx["inputs"][0]["txid"], t('e'));
        assert_eq!(tx["inputs"][1]["txid"], t('a'));
        assert_eq!(tx["outputs"][0]["value"], 10_000);
        assert_eq!(tx["outputs"][0]["script"], "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1");
        assert_eq!(tx["outputs"][1]["script"], mine);
        let outs: u64 = tx["outputs"].as_array().unwrap().iter().map(|o| o["value"].as_u64().unwrap()).sum();
        assert_eq!(50_000 - outs, tx["fee"].as_u64().unwrap());
        assert!(send_offer(&Fake(m.clone()), n, a, &id, "@tbuuol", 2.0, &Row::default()).unwrap_err().contains("addresses only"));
        // nur Native SegWit, auf allen Ketten mit Ord: nie Legacy, P2SH, Taproot oder P2WSH (Nutzer 2026-12-22)
        for net in ["ltc", "ltctest", "btctest"] {
            let (n, p) = (super::net(net).unwrap(), crate::wallets::params(net).unwrap());
            let hrp = p.bech32_hrp.unwrap();
            let bech = |v: u8, len: usize| crate::swaps::bech32_encode(hrp, v, &vec![7u8; len]);
            assert_eq!(ord_recipient(n, &bech(0, 20)).unwrap(), format!("0014{}", "07".repeat(20)));
            for bad in [crate::b58check(p.p2pkh_version, &[7; 20]), crate::b58check(p.p2sh_version, &[7; 20]), bech(1, 32), bech(0, 32)] {
                assert!(crate::wallets::script_to(p, &bad).is_ok(), "{bad} is a valid address");
                assert!(ord_recipient(n, &bad).unwrap_err().contains("Native SegWit addresses only"), "{bad}");
            }
        }
        let taproot = crate::swaps::bech32_encode(crate::wallets::params(n.net).unwrap().bech32_hrp.unwrap(), 1, &[7; 32]);
        assert!(send_offer(&Fake(m.clone()), n, a, &id, &taproot, 2.0, &Row::default()).unwrap_err().contains("Native SegWit addresses only"));
        assert!(rune_send_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", "1", &taproot, 2.0).is_err());
        let mut r = m.clone();
        r.insert("ord_output".into(), out(json!({"RUNE": 5}), mine));
        assert!(send_offer(&Fake(r), n, a, &id, to, 2.0, &Row::default()).unwrap_err().contains("runes"));
        let mut f = m;
        f.insert("ord_output".into(), out(json!({}), "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1"));
        assert!(send_offer(&Fake(f), n, a, &id, to, 2.0, &Row::default()).unwrap_err().contains("not on your SegWit"));
    }

    /// A node that answers with errors as chaind does (message only, as share_rpc returns it)
    struct Errs(HashMap<String, Result<Value, String>>);
    impl Node for Errs {
        fn call(&self, method: &str, _: Value) -> Result<Value, String> {
            self.0.get(method).cloned().unwrap_or(Err("no answer".into()))
        }
    }

    /// tLTC block 5,158,830 (722d36f6…, 6 transactions, the last a HogEx, then the MWEB extension block): what every
    /// transaction pays out, counted by hand from the raw bytes (tmp/lmap/vals.py, 2026-12-20)
    #[test]
    fn a_block_picture_is_the_payout_of_every_transaction_in_block_order() {
        let n = net("ltctest").unwrap();
        let id = "722d36f655cb9d34ae77c42543a2a778644b11b78968616acd443276bd082fd1";
        let raw = include_str!("../testdata/ltctest-5158830.hex").trim().to_string();
        let mut m = HashMap::new();
        m.insert("getblockcount".to_string(), json!(5158835));
        m.insert("getblockhash [5158830]".to_string(), json!(id));
        m.insert(format!("getblock [\"{id}\",0]"), json!(raw));
        let v = map_block(&Fake(m.clone()), n, "5158830").unwrap();
        assert_eq!(v["height"], json!(5158830));
        assert_eq!(v["values"], json!([78125599u64, 99843472u64, 10000u64, 68070u64, 164277u64, 179295985696440u64]));
        // above the tip, not a height, a block that is not the one asked for
        assert!(map_block(&Fake(m.clone()), n, "5158836").unwrap_err().contains("does not exist yet"));
        assert!(map_block(&Fake(m.clone()), n, "12a").is_err());
        m.insert("getblockhash [5158830]".to_string(), json!("00".repeat(32)));
        m.insert(format!("getblock [\"{}\",0]", "00".repeat(32)), json!(raw));
        assert!(map_block(&Fake(m), n, "5158830").unwrap_err().contains("not the one asked for"));
    }

    #[test]
    fn checks_before_tokens_names_and_blocks() {
        let n = net("ltctest").unwrap();
        let mut m: HashMap<String, Result<Value, String>> = HashMap::new();
        m.insert("ltcnames_claim".into(), Err("record not found at the indexed tip".into()));
        m.insert("litemaps_claim".into(), Ok(json!({"data": {"name": "5.litemap"}})));
        m.insert("ord_status".into(), Ok(json!({"height": 100})));
        m.insert("ltc20_ticker".into(), Err("ticker not found".into()));
        let node = Errs(m);
        assert_eq!(check(&node, n, "name", "abc.ltc").unwrap()["free"], true);
        assert_eq!(check(&node, n, "map", "5").unwrap()["free"], false);
        assert!(check(&node, n, "map", "101").unwrap_err().contains("does not exist yet"));
        assert!(check(&node, n, "map", "x5").is_err());
        assert_eq!(check(&node, n, "ticker", "zzqq").unwrap()["exists"], false);
        let mut m: HashMap<String, Result<Value, String>> = HashMap::new();
        m.insert("ltcnames_claim".into(), Err("invalid .ltc name".into()));
        assert_eq!(check(&Errs(m), n, "name", "bad name").unwrap_err(), "Not a valid name here.");
    }

    /// The same runestones as the page (ordtx.js, fixture from node; ordtx.js matches a real testnet4 etching)
    #[test]
    fn runestones_as_the_browser() {
        assert_eq!(hex::encode(runestone(Some((152360, 64)), None, &[])), "6a5d0614a8a6091440");
        assert_eq!(hex::encode(runestone(None, Some(1), &[((152360, 64), 1500, 0)])), "6a5d0a160100a8a60940dc0b00");
        assert_eq!(hex::encode(runestone(None, None, &[((165961, 4), 123456789012345678901234567, 0)])), "6a5d1300c9900a048797fde482d5bcacf1fbfbb00600");
        assert_eq!(rune_amount("12.5", 2).unwrap(), 1250);
        assert_eq!(rune_amount("1000", 0).unwrap(), 1000);
        assert!(rune_amount("1.5", 0).is_err());
        assert!(rune_amount("1.", 2).is_err());
        assert!(rune_amount("-1", 2).is_err());
        assert_eq!(rune_amount("1000000000", 18).unwrap(), 1_000_000_000_000_000_000_000_000_000);
    }

    #[test]
    fn rune_mint_and_send() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let to = "tb1q6rz28mcfaxtmd6v789l9rrlrusdprr9pqcpvkl";
        let t = |c: char| c.to_string().repeat(64);
        let mut m = HashMap::new();
        m.insert("ord_rune".into(), json!({"id": "152360:64", "mintable": true, "entry": {"spaced_rune": "LUNA•RUNE", "divisibility": 0, "terms": {"amount": 1000}}}));
        m.insert("ord_outputs_address [\"tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx\",\"cardinal\",null]".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", t('a')), "value": 40_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        m.insert("ord_outputs_address [\"tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx\",\"runic\",null]".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", t('b')), "value": 10_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {"LUNA•RUNE": {"amount": 2000}}, "script_pubkey": mine},
            {"outpoint": format!("{}:0", t('c')), "value": 10_000, "indexed": true, "spent": false, "confirmations": 3, "inscriptions": [], "runes": {"OTHER": {"amount": 5}}, "script_pubkey": mine}]}));
        m.insert("ord_address".into(), json!({"runes_balances": [["LUNA•RUNE", "2000", null], ["OTHER", "5", null]]}));
        let v = mint_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", 2.0).unwrap();
        let tx = &v["tx"];
        assert_eq!(tx["outputs"][0], json!({"value": POSTAGE, "script": mine}));
        assert_eq!(tx["outputs"].as_array().unwrap().last().unwrap()["script"], "6a5d0614a8a6091440");
        assert_eq!(tx["inputs"][0]["txid"], t('a'));
        let sum = |k: &str| tx[k].as_array().unwrap().iter().map(|o| o[if k == "inputs" { "amount" } else { "value" }].as_u64().unwrap()).sum::<u64>();
        assert_eq!(sum("inputs") - sum("outputs"), tx["fee"].as_u64().unwrap());
        // send 1500 of 2000: only the LUNA output is spent (not OTHER's), the rest via pointer 1
        let v = rune_send_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", "1500", to, 2.0).unwrap();
        let tx = &v["tx"];
        assert_eq!(tx["inputs"][0]["txid"], t('b'));
        assert_eq!(tx["inputs"][1]["txid"], t('a'));
        assert_eq!(tx["inputs"].as_array().unwrap().len(), 2);
        assert_eq!(tx["outputs"][0]["script"], "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1");
        assert_eq!(tx["outputs"][1], json!({"value": POSTAGE, "script": mine}));
        assert_eq!(tx["outputs"].as_array().unwrap().last().unwrap()["script"], "6a5d0a160100a8a60940dc0b00");
        assert!(rune_send_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", "2001", to, 2.0).unwrap_err().contains("You have 2000"));
        assert!(rune_send_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", "1", "@x", 2.0).unwrap_err().contains("addresses only"));
        // all of it: no rest output, no pointer
        let v = rune_send_offer(&Fake(m.clone()), n, a, "LUNA•RUNE", "2000", to, 2.0).unwrap();
        assert_eq!(v["rest"], false);
        assert_ne!(v["tx"]["outputs"][1]["value"], json!(POSTAGE));
        assert_eq!(v["kept"], 0);
        // C2: a premine on one coin with its inscription. The coin goes in first and comes back with exactly its value (first
        // in, first out: the inscription stays on its sat), the runes go to the recipient, output 1; the rest to output 2
        let mut both = m.clone();
        let key = "ord_outputs_address [\"tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx\",\"runic\",null]";
        both.get_mut(key).unwrap()["outputs"].as_array_mut().unwrap().insert(1, json!({"outpoint": format!("{}:0", t('d')), "value": 546, "indexed": true, "spent": false,
            "confirmations": 3, "inscriptions": ["xi0"], "runes": {"LUNA•RUNE": {"amount": 500}}, "script_pubkey": mine}));
        both.insert("ord_address".into(), json!({"runes_balances": [["LUNA•RUNE", "2500", null]]}));
        let v = rune_send_offer(&Fake(both.clone()), n, a, "LUNA•RUNE", "2200", to, 2.0).unwrap();
        let tx = &v["tx"];
        assert_eq!((v["kept"].as_u64(), v["rest"].as_bool(), v["rune_inputs"].as_u64()), (Some(1), Some(true), Some(2)));
        assert_eq!(tx["inputs"].as_array().unwrap().iter().map(|i| i["txid"].as_str().unwrap().to_string()).collect::<Vec<_>>(), [t('d'), t('b'), t('a')]);
        assert_eq!(tx["outputs"][0], json!({"value": 546, "script": mine}));
        assert_eq!(tx["outputs"][1], json!({"value": POSTAGE, "script": "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1"}));
        assert_eq!(tx["outputs"][2], json!({"value": POSTAGE, "script": mine}));
        assert_eq!(tx["outputs"].as_array().unwrap().last().unwrap()["script"], hex::encode(runestone(None, Some(2), &[((152360, 64), 2200, 1)])));
        let sum = |k: &str| tx[k].as_array().unwrap().iter().map(|o| o[if k == "inputs" { "amount" } else { "value" }].as_u64().unwrap()).sum::<u64>();
        assert_eq!(sum("inputs") - sum("outputs"), tx["fee"].as_u64().unwrap());
        // all of it, and an index that says nothing about inscriptions is no index to spend by
        let v = rune_send_offer(&Fake(both.clone()), n, a, "LUNA•RUNE", "2500", to, 2.0).unwrap();
        assert_eq!((v["rest"].as_bool(), &v["tx"]["outputs"][1]["script"]), (Some(false), &json!("0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1")));
        both.get_mut(key).unwrap()["outputs"][1]["inscriptions"] = Value::Null;
        assert!(rune_send_offer(&Fake(both), n, a, "LUNA•RUNE", "1", to, 2.0).unwrap_err().contains("nothing sent"));
        // not mintable
        let mut nm = m;
        nm.insert("ord_rune".into(), json!({"id": "1:1", "mintable": false, "entry": {"spaced_rune": "X"}}));
        assert!(mint_offer(&Fake(nm), n, a, "X", 2.0).unwrap_err().contains("cannot be minted"));
    }

    #[test]
    fn rune_names_and_etching_as_ord_and_the_browser() {
        assert_eq!(rune_number("A").unwrap(), 0);
        assert_eq!(rune_number("Z").unwrap(), 25);
        assert_eq!(rune_number("AA").unwrap(), 26);
        assert_eq!(rune_number("AAAAAAAAAAAAAAAAAAAAAAAAAAA").unwrap(), RUNE_RESERVED);
        assert!(rune_number("Ab").is_err());
        assert!(spaced_rune("•AB").is_err());
        assert!(spaced_rune("AB•").is_err());
        assert!(spaced_rune("A••B").is_err());
        // the real testnet4 etching BLOCKRISE•ORBIT•GENESIS (166006:242), byte for byte
        let (_, rune, spacers) = spaced_rune("BLOCKRISE•ORBIT•GENESIS").unwrap();
        let e = Etching { rune, spacers, divisibility: 0, symbol: Some('◎'), premine: 21_000_000, terms: None };
        assert_eq!(hex::encode(etching_runestone(&e)), "6a5d1c020104b08cfc9ba4ef81868f85cb8bff1303804205ce4b06c0de810a");
        // the same as the page (ordtx.js, fixture etchfix.mjs): number, spacers, commitment, envelope, commit key, runestone
        let (_, rune, spacers) = spaced_rune("arcade.test.rune").unwrap();
        assert_eq!((rune, spacers), (4210049218236670228, 544));
        assert_eq!(hex::encode(rune_commitment(rune)), "1461e84b75196d3a");
        let x: [u8; 32] = hex::decode("187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27").unwrap().try_into().unwrap();
        let env = envelope_tags(&x, "text/plain;charset=utf-8", "ARCADE•TEST•RUNE".as_bytes(), &[(13, &rune_commitment(rune))]);
        assert_eq!(hex::encode(sha(&[&env])), "c556fd1c0af028388b2306d3d4439aba4bb52f12776902720e4c549cbf6cb106");
        assert_eq!(hex::encode(&commit_of(&x, &env).unwrap().0[2..]), "99627d6ead023c829ca224cdecec64a7c14560070e517800296db9b03f4e00cd");
        let e = Etching { rune, spacers, divisibility: 2, symbol: Some('A'), premine: 1000, terms: Some((100, 50)) };
        assert_eq!(hex::encode(etching_runestone(&e)), "6a5d1a02030494c2a1dfd4aec6b63a010203a004054106e8070a640832");
    }

    #[test]
    fn coins_for_the_parts_of_a_big_file() {
        let n = net("btctest").unwrap();
        let a = "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7";
        assert!(mb_split(&Fake(HashMap::new()), n, a, &json!({"n": 2, "value": 40_000, "rate": 1.0})).is_err(), "not a P2WPKH address");
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let coins = |v: &[u64]| {
            let l: Vec<Value> = v.iter().enumerate().map(|(i, v)| json!({"outpoint": format!("{}:{i}", "ab".repeat(32)), "value": v, "script_pubkey": mine, "confirmations": 3,
                "spent": false, "indexed": true, "inscriptions": [], "runes": {}})).collect();
            Fake([("ord_outputs_address".to_string(), json!({"outputs": l, "more": false})), ("getrawtransaction".to_string(), json!({"height": null}))].into())
        };
        let ask = json!({"n": 2, "value": 40_000, "rate": 1.0});
        assert_eq!(mb_split(&coins(&[50_000, 40_000]), n, a, &ask).unwrap(), json!({"ready": true}));
        let v = mb_split(&coins(&[100_000, 39_999]), n, a, &ask).unwrap();
        let (tx, sum) = (&v["tx"], |l: &Value, k: &str| l.as_array().unwrap().iter().map(|x| x[k].as_u64().unwrap()).sum::<u64>());
        assert_eq!(tx["outputs"].as_array().unwrap().iter().filter(|o| o["value"] == 40_000 && o["script"] == mine).count(), 2);
        assert!(tx["outputs"].as_array().unwrap().iter().all(|o| o["script"] == mine));
        assert_eq!(sum(&tx["inputs"], "amount"), sum(&tx["outputs"], "value") + tx["fee"].as_u64().unwrap());
        assert!(mb_split(&coins(&[60_000]), n, a, &ask).unwrap_err().contains("Not enough"));
        // the split before waits for its block: no second one
        assert_eq!(mb_split(&coins(&[100_000]), n, a, &json!({"n": 2, "value": 40_000, "rate": 1.0, "old": "cd".repeat(32)})).unwrap(), json!({"wait": true}));
    }

    #[test]
    fn coins_of_a_chain_without_an_ordinals_index() {
        let c = |v: u32, conf: u32, cb: bool| json!({"address": "x", "txid": "ab", "vout": v, "sats": 700, "confirmations": conf, "coinbase": cb});
        let o = plain_outputs(&json!({"coins": [c(0, 3, false), c(1, 50, true), c(2, 100, true)]}), "0014aa");
        assert_eq!(o["outputs"].as_array().unwrap().len(), 2);
        assert_eq!(o["outputs"][0], json!({"outpoint": "ab:0", "value": 700, "script_pubkey": "0014aa", "confirmations": 3, "spent": false, "indexed": true, "inscriptions": [], "runes": {}}));
        assert!(net("btc").is_none(), "the Ordinals tools stay off on Bitcoin");
    }

    #[test]
    fn commit_notes_only_after_send_limited_and_dropped_when_spent() {
        let n = net("btctest").unwrap();
        let acct = "notes-test-account";
        let spk = format!("5120{}", "ab".repeat(32));
        let note = |t: &str| json!({"chain": "btctest", "inputs": [{"txid": t, "vout": 7}], "note": {"kind": "inscription", "script": spk, "leaf": "00".repeat(32)}});
        // an offer alone notes nothing; a send without a note notes nothing
        assert!(notes_of(acct, "btctest").is_empty());
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": []}), &"01".repeat(32));
        assert!(notes_of(acct, "btctest").is_empty());
        for t in ["a1", "a2", "a3", "a4"] {
            assert_eq!(note_room(acct).is_ok(), notes_of(acct, "btctest").len() < NOTES_PER_ACCOUNT);
            notes_after_send(acct, &note("ff"), &t.repeat(32));
        }
        assert_eq!(notes_of(acct, "btctest").len(), NOTES_PER_ACCOUNT);
        assert!(note_room(acct).unwrap_err().contains("unfinished commits"));
        assert!(notes_of(acct, "ltctest").is_empty() && notes_of("someone-else", "btctest").is_empty());
        // a transaction spending a commit (reveal or recovery) drops its note
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": [{"txid": "a1".repeat(32), "vout": 0}]}), &"02".repeat(32));
        assert_eq!(notes_of(acct, "btctest").len(), 2);
        // fresh ones not found on the chain stay (grace), old ones go; one in the mempool stays
        with_notes(true, |m| {
            for x in m[acct].as_array_mut().unwrap() {
                x["created"] = json!(0);
            }
        });
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!(["a3".repeat(32)]));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        let open = open_commits(&Fake(m), n, acct).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!((open[0]["id"].as_str().unwrap(), open[0]["state"].as_str().unwrap()), (format!("{}:0", "a3".repeat(32)).as_str(), "mempool"));
        assert_eq!(notes_of(acct, "btctest").len(), 1);
        assert!(note_room(acct).is_ok());
    }

    /// I6: the first step of an inscription or a rune is only forgotten when it is certain that it is spent. After a restart
    /// of the node its mempool is empty for a while: then it is "unseen", not gone
    #[test]
    fn a_first_step_survives_a_restart_of_the_node() {
        let n = net("btctest").unwrap();
        let acct = "notes-restart-account";
        let t = "b1".repeat(32);
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": [], "note": {"kind": "inscription", "script": format!("5120{}", "ab".repeat(32)), "leaf": "00".repeat(32)}}), &t);
        let aged = |secs: u64| with_notes(true, |m| m[acct][0]["created"] = json!(now_secs() - secs));
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!([]));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        m.insert("ord_status".into(), json!({"height": 100}));
        let states = |m: &HashMap<String, Value>| open_commits(&Fake(m.clone()), n, acct).unwrap().iter().map(|c| c["state"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        aged(3 * 24 * 3600);
        assert_eq!(states(&m), ["unseen"], "nobody knows it, three days old: kept");
        // in a block the index has not read yet
        m.insert("getrawtransaction".into(), json!({"hex": "", "height": 101}));
        assert_eq!(states(&m), ["mempool"]);
        // read, and no longer among the unspent ones: spent, so it goes
        m.insert("ord_status".into(), json!({"height": 101}));
        assert!(states(&m).is_empty() && notes_of(acct, "btctest").is_empty());
        // two weeks unknown: goes as well
        notes_after_send(acct, &json!({"chain": "btctest", "inputs": [], "note": {"kind": "inscription", "script": format!("5120{}", "ab".repeat(32)), "leaf": "00".repeat(32)}}), &t);
        aged(15 * 24 * 3600);
        m.remove("getrawtransaction");
        assert!(states(&m).is_empty());
    }

    /// LW1 and D4 for MoonBrix on tLTC: the same payment is not offered twice, and a second command before the next block takes
    /// the own change that still waits
    #[test]
    fn a_waiting_payment_and_waiting_change() {
        let n = net("ltctest").unwrap();
        let p = crate::wallets::params("ltctest").unwrap();
        let q = |k: u8| {
            let a = crate::swaps::bech32_encode("tltc", 0, &[k; 20]);
            let s = crate::wallets::script_to(p, &a).unwrap();
            (a, s)
        };
        let ((a, mine), (to, theirs)) = (q(7), q(8));
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let payload = b"MB\x03\x04moon";
        let op = "6a094d4203046d6f6f6e";
        let c = "5e".repeat(32);
        let (id, raw) = crate::waiting::tests::tx("ltctest", &[(&c, 1)], &[(0, hex::decode(op).unwrap()), (20_000, hex::decode(&theirs).unwrap()), (400_000, hex::decode(&mine).unwrap())]);
        let coin = |t: &str, v: u32, sats: u64, conf: u64| json!({"txid": t, "vout": v, "sats": sats, "confirmations": conf, "height": if conf > 0 { json!(5) } else { Value::Null }});
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("mb_outputs".into(), json!({"via": "opreturn", "scripts": [op]}));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        m.insert("getrawmempool".into(), json!([id]));
        m.insert(format!("getrawtransaction [\"{id}\",1]"), json!({"hex": raw, "height": null}));
        // what lay there before the mempool spent it, and what lies there now
        m.insert(format!("getaddresscoins [\"{a}\",false]"), json!({"height": 9, "coins": [coin(&c, 1, 430_000, 9)]}));
        m.insert(format!("getaddresscoins [\"{a}\"]"), json!({"height": 9, "coins": [coin(&id, 2, 400_000, 0)]}));
        m.insert(format!("getaddresscoins [\"{to}\"]"), json!({"height": 9, "coins": [coin(&id, 1, 20_000, 0)]}));
        // the guard's question about that coin: no inscription, no runes
        m.insert("ord_status".into(), json!({"height": 9, "inscription_index": true, "rune_index": true, "parts": {"inscriptions": 9, "runes": 9}}));
        m.insert("ord_held".into(), json!([{"indexed": true, "inscriptions": false, "runes": false}]));
        let e = mb_offer(&Fake(m.clone()), n, &a, x, payload, &[(to.clone(), 20_000)], &Row::default(), 2.0).unwrap_err();
        assert_eq!(e, crate::waiting::already(&id));
        let v = mb_offer(&Fake(m.clone()), n, &a, x, b"MB\x03\x04sun!", &[(to, 20_000)], &Row::default(), 2.0).unwrap();
        assert_eq!(v["tx"]["inputs"], json!([{"txid": id, "vout": 2, "amount": 400_000, "script": mine, "sequence": SEQ}]));
        // money from somebody else that waits is not taken; the refusal says that something is on its way
        m.insert(format!("getaddresscoins [\"{a}\",false]"), json!({"height": 9, "coins": []}));
        let e = mb_offer(&Fake(m), n, &a, x, b"MB\x03\x04sun!", &[], &Row::default(), 2.0).unwrap_err();
        assert!(e.starts_with("Not enough free tLTC") && e.ends_with("0.004 tLTC on this address wait for the next block; you can use them after it."), "{e}");
    }

    /// The newest inscription first: the index names them by the id of their coin, not by time
    #[test]
    fn the_newest_inscription_comes_first() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let id = |c: &str| format!("{}i0", c.repeat(32));
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("ord_status".into(), json!({"height": 100}));
        m.insert("ord_address".into(), json!({"inscriptions": [id("a1"), id("b2"), id("c3"), id("d4")], "runes_balances": []}));
        for (c, number) in [("a1", 5), ("b2", 9), ("c3", 7), ("d4", 8)] {
            m.insert(format!("ord_inscription [\"{}\"]", id(c)), json!({"number": number, "content_type": "image/png"}));
        }
        let order = |m: &HashMap<String, Value>| view(&Fake(m.clone()), n, a).unwrap()["inscriptions"].as_array().unwrap().iter().map(|i| i["number"].as_i64().unwrap()).collect::<Vec<_>>();
        assert_eq!(order(&m), [5, 9, 7, 8], "no answer about the coins: as the index says");
        m.insert(format!("ord_outputs_address [\"{a}\",\"inscribed\",null]"), json!({"more": false, "outputs": [
            {"inscriptions": [id("a1")], "confirmations": 3}, {"inscriptions": [id("c3"), id("d4")], "confirmations": 9}, {"inscriptions": [id("b2")], "confirmations": 40}]}));
        assert_eq!(order(&m), [5, 8, 7, 9], "by the time it lies there, in one block the higher number first");
    }

    /// Card packs: final where the signing service sends the pack at once, as before with a service that does not say so
    #[test]
    fn the_payment_of_a_pack_is_final() {
        let n = net("ltctest").unwrap();
        let a = crate::swaps::bech32_encode("tltc", 0, &[7; 20]);
        let mine = crate::wallets::script_to(crate::wallets::params("ltctest").unwrap(), &a).unwrap();
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!([]));
        m.insert("getaddresscoins".into(), json!({"height": 9, "coins": []}));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 90_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let pay = |room| pack_payment(&Fake(m.clone()), n, &a, &format!("5120{}", "11".repeat(32)), "aa", 60_000, 2.0, room).unwrap();
        for (room, sequence, together) in [(None, SEQ, false), (Some(false), 0xffff_ffff, false), (Some(true), 0xffff_ffff, true)] {
            let t = pay(room);
            assert_eq!((t["inputs"][0]["sequence"].as_u64(), t["together"].as_bool()), (Some(sequence), Some(together)), "{room:?}");
        }
    }

    /// Package 6: an inscription and its sending, a MoonBrix command and the next one, in one row and so in one block
    #[test]
    fn a_row_of_envelopes_and_commands() {
        let n = net("ltctest").unwrap();
        let p = crate::wallets::params("ltctest").unwrap();
        let q = |k: u8| {
            let a = crate::swaps::bech32_encode("tltc", 0, &[k; 20]);
            let s = crate::wallets::script_to(p, &a).unwrap();
            (a, s)
        };
        let ((a, mine), (to, theirs)) = (q(7), q(8));
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!([]));
        m.insert("getaddresscoins".into(), json!({"height": 9, "coins": []}));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        // one single coin
        m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 60_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let body = br#"{"p":"ltc-20","op":"transfer","tick":"oatt","amt":"5"}"#;
        let v = inscribe_offer(&Fake(m.clone()), n, &a, x, "text/plain;charset=utf-8", body, None, None, 2.0, &Row::default()).unwrap();
        let id = v["inscription_id"].as_str().unwrap();
        assert_eq!(send_offer(&Fake(m.clone()), n, &a, id, &to, 2.0, &Row::default()).unwrap_err(), "no answer for ord_inscription [\"".to_string() + id + "\"]", "without the row the index is asked");
        let mut row = Row::default();
        row.push(&v["commit"], None).unwrap();
        row.push(&v["reveal"], None).unwrap();
        let s = send_offer(&Fake(m.clone()), n, &a, id, &to, 2.0, &row).unwrap();
        let ins = s["tx"]["inputs"].as_array().unwrap();
        assert_eq!((ins[0]["txid"].clone(), ins[0]["amount"].as_u64(), ins.len()), (v["reveal_txid"].clone(), Some(POSTAGE), 2));
        assert_eq!((ins[1]["txid"].clone(), ins[1]["vout"].as_u64()), (v["commit_txid"].clone(), Some(1)), "the fee comes from the commit's change");
        assert_eq!(s["tx"]["outputs"][0], json!({"value": POSTAGE, "script": theirs}));
        assert_eq!(s["inscriptions"], json!([id]));
        assert_eq!(s["tx"]["pile"].as_object().unwrap().len(), 2);
        for t in [&v["commit"], &v["reveal"], &s["tx"]] {
            let (fee, size) = (t["fee"].as_u64().unwrap(), t["vsize"].as_u64().unwrap());
            assert!(fee >= 2 * size && fee <= 2 * size + 3, "{fee} sat for {size} vByte");
        }
        // sending it once more in the same row: it is gone already
        row.push(&s["tx"], None).unwrap();
        assert!(send_offer(&Fake(m.clone()), n, &a, id, &to, 2.0, &row).is_err());

        // MoonBrix: a command, a large one over Taproot, and one more; each spends an output of the one before
        m.insert("mb_outputs".into(), json!({"via": "opreturn", "scripts": ["6a094d4203046d6f6f6e"]}));
        let first = mb_offer(&Fake(m.clone()), n, &a, x, b"MB\x03\x04moon", &[], &Row::default(), 2.0).unwrap();
        let mut row = Row::default();
        row.push(&first["tx"], None).unwrap();
        let mut large = m.clone();
        large.insert("mb_outputs".into(), json!({"via": "taproot", "leaf": format!("20{x}ac0063024d42{}68", "0a".repeat(1))}));
        let second = mb_offer(&Fake(large.clone()), n, &a, x, b"MB\x03\x04moon", &[], &row, 2.0).unwrap();
        assert_eq!(second["commit"]["inputs"], json!([{"txid": txid_of(&first["tx"]).unwrap(), "vout": 1, "amount": first["tx"]["outputs"][1]["value"], "script": mine, "sequence": SEQ}]));
        row.push(&second["commit"], None).unwrap();
        row.push(&second["reveal"], None).unwrap();
        let third = mb_offer(&Fake(m.clone()), n, &a, x, b"MB\x03\x04sun!", &[], &row, 2.0).unwrap();
        let ins = third["tx"]["inputs"].as_array().unwrap();
        assert_eq!(ins.iter().map(|i| i["txid"].clone()).collect::<Vec<_>>(), [second["reveal_txid"].clone(), second["commit_txid"].clone()]);
        assert_eq!(third["tx"]["pile"].as_object().unwrap().len(), 3);
        // the commit of the large one was sent before and waits by itself: its place would not be certain
        let spk = second["commit"]["outputs"][0]["script"].as_str().unwrap();
        let ca = crate::swaps::bech32_encode("tltc", 1, &hex::decode(&spk[4..]).unwrap());
        large.insert(format!("ord_outputs_address [\"{ca}\",\"any\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", "c0".repeat(32)), "value": 10_300, "indexed": false, "spent": false, "confirmations": 0, "inscriptions": [], "runes": {}, "script_pubkey": spk}]}));
        let mut row = Row::default();
        row.push(&first["tx"], None).unwrap();
        assert!(mb_offer(&Fake(large.clone()), n, &a, x, b"MB\x03\x04moon", &[], &row, 2.0).unwrap_err().starts_with(crate::waiting::LATER));
        assert_eq!(mb_offer(&Fake(large), n, &a, x, b"MB\x03\x04moon", &[], &Row::default(), 2.0).unwrap()["phase"], "reveal");
    }

    #[test]
    fn taproot_hint_counts_only_that_address() {
        let n = net("btctest").unwrap();
        let x: [u8; 32] = hex::decode("55355ca83c973f1d97ce0e3843c85d78905af16b4dc531bc488e57212d230116").unwrap().try_into().unwrap();
        let q = tweak(&x, None).unwrap().0;
        let addr = crate::swaps::bech32_encode("tb", 1, &q);
        let spk = format!("5120{}", hex::encode(q));
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert(format!("ord_outputs_address [\"{addr}\",\"any\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", "a1".repeat(32)), "value": 5000, "spent": false, "script_pubkey": spk, "inscriptions": ["xi0"], "runes": {}},
            {"outpoint": format!("{}:1", "a1".repeat(32)), "value": 3000, "spent": false, "script_pubkey": spk, "inscriptions": [], "runes": {}},
            {"outpoint": format!("{}:2", "a1".repeat(32)), "value": 9000, "spent": true, "script_pubkey": spk}]}));
        let v = taproot_status(&Fake(m.clone()), n, &addr.to_uppercase()).unwrap();
        assert_eq!((v["outputs"].as_u64(), v["total"].as_u64(), v["carried"].as_u64()), (Some(2), Some(8000), Some(1)));
        assert!(taproot_status(&Fake(m.clone()), n, "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx").is_err());
        assert!(taproot_status(&Fake(m), n, "bc1p5cyxnuxmeuwuvkwfem96lqzszd02n6xdcjrs20cac6yqjjwudpxqkedrcr").is_err());
    }

    #[test]
    fn moonbrix_by_opreturn_or_taproot() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("getrawmempool".into(), json!([]));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 60_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let payload = b"MB\x03\x04moon";
        // fits an OP_RETURN: one transaction, OP_RETURN first, change back
        let mut o = m.clone();
        o.insert("mb_outputs".into(), json!({"via": "opreturn", "scripts": ["6a094d4203046d6f6f6e"]}));
        o.insert("getaddresscoins".into(), json!({"height": 9, "coins": []}));
        let v = mb_offer(&Fake(o.clone()), n, a, x, payload, &[], &Row::default(), 2.0).unwrap();
        assert_eq!(v["via"], "opreturn");
        assert_eq!(v["tx"]["outputs"][0], json!({"value": 0, "script": "6a094d4203046d6f6f6e"}));
        assert_eq!(v["tx"]["outputs"][1]["script"], mine);
        assert_eq!(v["tx"]["outputs"].as_array().unwrap().len(), 2, "a transaction to oneself");
        // Zahlung (TLD-Claim): eigener Ausgang mit genau dem Betrag; unter der Staubgrenze abgelehnt
        let to = "tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7".to_string();
        let pv = mb_offer(&Fake(o.clone()), n, a, x, payload, &[(to.clone(), 5_000)], &Row::default(), 2.0).unwrap();
        assert_eq!(pv["tx"]["outputs"][1]["value"].as_u64(), Some(5_000));
        assert!(mb_offer(&Fake(o.clone()), n, a, x, payload, &[(to.clone(), 329)], &Row::default(), 2.0).unwrap_err().contains("dust"));
        // parent (Name-Claim im selben Block): das unbestaetigte Wechselgeld des Claims ist Eingang 0
        let (pt, raw) = crate::waiting::tests::tx("btctest", &[(&"11".repeat(32), 0)], &[(100_000, hex::decode(mine).unwrap())]);
        let mut q = o.clone();
        q.insert(format!("getrawtransaction [\"{pt}\",1]"), json!({"height": null, "hex": raw}));
        q.insert(format!("getaddresscoins [\"{a}\"]"), json!({"height": 9, "coins": [{"txid": pt, "vout": 0, "sats": 100_000, "confirmations": 0}]}));
        let mut row = Row::default();
        let qf = Fake(q);
        row.waits_on(&|m, p| qf.call(m, p), crate::wallets::params("btctest").unwrap(), a, &pt).unwrap();
        let pv = mb_offer(&qf, n, a, x, payload, &[], &row, 2.0).unwrap();
        assert_eq!(pv["tx"]["inputs"][0]["txid"], pt);
        assert_eq!(pv["tx"]["inputs"][0]["amount"].as_u64(), Some(100_000));
        assert_eq!(pv["tx"]["inputs"].as_array().unwrap().len(), 1);
        assert!(mb_offer(&Fake(o), n, a, x, b"XX", &[], &Row::default(), 2.0).is_err());
        // too large: Taproot commit + reveal with the leaf chaind built for this key
        let leaf = format!("20{x}ac0063024d42{}68", "0a".repeat(1));
        let mut t = m.clone();
        t.insert("mb_outputs".into(), json!({"via": "taproot", "leaf": leaf}));
        let v = mb_offer(&Fake(t.clone()), n, a, x, payload, &[], &Row::default(), 2.0).unwrap();
        assert_eq!((v["via"].as_str(), v["phase"].as_str()), (Some("taproot"), Some("commit")));
        let (spk, _) = commit_of(&hex::decode(x).unwrap().try_into().unwrap(), &hex::decode(&leaf).unwrap()).unwrap();
        assert_eq!(v["commit"]["outputs"][0]["script"], hex::encode(spk));
        assert_eq!(v["commit"]["note"]["kind"], "moonbrix");
        // no ord postage (user 2026-12-25): the commit's Taproot output holds just what the chain relays, the reveal the rest
        let paid = v["reveal"]["fee"].as_u64().unwrap();
        let commit = v["commit"]["outputs"][0]["value"].as_u64().unwrap();
        let back = v["reveal"]["outputs"][0]["value"].as_u64().unwrap();
        assert_eq!((commit, back, v["postage"].as_u64()), (330.max(294 + paid), commit - paid, Some(back)));
        assert!((294..1000).contains(&back), "{back}");
        // 4,000 sat are enough for a command (the activation on Bitcoin wanted 10,036)
        let key = format!("ord_outputs_address [\"{a}\",\"cardinal\",null]");
        let mut small = t.clone();
        small.get_mut(&key).unwrap()["outputs"][0]["value"] = json!(4_000);
        for rate in [0.1, 2.0, 8.0] {
            let v = mb_offer(&Fake(small.clone()), n, a, x, payload, &[], &Row::default(), rate).unwrap();
            let (c, r) = (&v["commit"], &v["reveal"]);
            let sum = |t: &Value| t["outputs"].as_array().unwrap().iter().map(|o| o["value"].as_u64().unwrap()).sum::<u64>();
            assert_eq!(sum(c) + c["fee"].as_u64().unwrap(), 4_000);
            assert_eq!(sum(r) + r["fee"].as_u64().unwrap(), c["outputs"][0]["value"].as_u64().unwrap());
            assert!(c["outputs"][0]["value"].as_u64().unwrap() >= 330 && sum(r) >= 294, "no dust");
        }
        // a commit from before (10,000 sat) waits: the reveal pays the fee asked for, the rest comes back
        let ca = crate::swaps::bech32_encode("tb", 1, &commit_of(&hex::decode(x).unwrap().try_into().unwrap(), &hex::decode(&leaf).unwrap()).unwrap().0[2..]);
        let mut wait = t.clone();
        let cs = hex::encode(commit_of(&hex::decode(x).unwrap().try_into().unwrap(), &hex::decode(&leaf).unwrap()).unwrap().0);
        wait.insert(format!("ord_outputs_address [\"{ca}\",\"any\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:0", "c0".repeat(32)), "value": 10_300, "indexed": false, "spent": false, "confirmations": 0, "inscriptions": [], "runes": {}, "script_pubkey": cs}]}));
        let v = mb_offer(&Fake(wait), n, a, x, payload, &[], &Row::default(), 2.0).unwrap();
        assert_eq!(v["phase"], "reveal");
        assert_eq!(v["reveal"]["fee"].as_u64(), Some(paid));
        assert_eq!(v["reveal"]["outputs"][0]["value"].as_u64(), Some(10_300 - paid));
        // a leaf without this key is refused
        let mut w = m.clone();
        w.insert("mb_outputs".into(), json!({"via": "taproot", "leaf": "0063024d42010a6851"}));
        assert!(mb_offer(&Fake(w), n, a, x, payload, &[], &Row::default(), 2.0).unwrap_err().contains("key"));
        // Taproot has no payment
        assert!(mb_offer(&Fake(t.clone()), n, a, x, payload, &[("tb1qrp33g0q5c5txsp9arysrx4k6zdkfs4nce4xj0gdcccefvpysxf3q0sl5k7".to_string(), 5_000)], &Row::default(), 2.0).is_err());
    }

    #[test]
    fn etch_commit_wait_reveal() {
        let n = net("btctest").unwrap();
        let a = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let spk = "512099627d6ead023c829ca224cdecec64a7c14560070e517800296db9b03f4e00cd";
        let f = json!({"rune": "ARCADE•TEST•RUNE", "divisibility": "2", "symbol": "A", "premine": "10", "amount": "1", "cap": "50"});
        let base = || {
            let mut m: HashMap<String, Value> = HashMap::new();
            m.insert("ord_status".into(), json!({"height": 1000, "minimum_rune_for_next_block": "NIH"}));
            m.insert("ord_rune".into(), Value::Null);
            m.insert("getrawmempool".into(), json!([]));
            m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
                {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 60_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
            m
        };
        let commit_q = |m: &mut HashMap<String, Value>, outs: Value| {
            let ca = crate::swaps::bech32_encode("tb", 1, &hex::decode(&spk[4..]).unwrap());
            m.insert(format!("ord_outputs_address [\"{ca}\",\"any\",null]"), json!({"more": false, "outputs": outs}));
        };
        // 1. no commit yet -> commit offer to the right Taproot script
        let mut m = base();
        commit_q(&mut m, json!([]));
        let v = etch_offer(&Fake(m.clone()), n, a, x, &f, 2.0).unwrap();
        assert_eq!(v["phase"], "commit");
        assert_eq!(v["tx"]["outputs"][0]["script"], spk);
        assert_eq!(v["tx"]["outputs"][0]["value"].as_u64().unwrap(), POSTAGE + v["reveal_fee"].as_u64().unwrap());
        assert_eq!(v["runestone"], "6a5d1a02030494c2a1dfd4aec6b63a010203a004054106e8070a640832");
        // 2. sent, in the mempool: wait, no second commit
        remember_commits(&v["tx"], &"77".repeat(32));
        let mut w = m.clone();
        w.insert("getrawmempool".into(), json!(["77".repeat(32)]));
        assert_eq!(etch_offer(&Fake(w), n, a, x, &f, 2.0).unwrap()["phase"], "wait");
        // 3. in a block, 3 confirmations: wait 3 more
        let out = |conf: u64| json!([{"outpoint": format!("{}:0", "77".repeat(32)), "value": 12_000, "spent": false, "confirmations": conf, "script_pubkey": spk}]);
        let mut m3 = base();
        commit_q(&mut m3, out(3));
        let v = etch_offer(&Fake(m3), n, a, x, &f, 2.0).unwrap();
        assert_eq!((v["phase"].as_str().unwrap(), v["blocks_left"].as_u64().unwrap()), ("wait", 3));
        // 4. 6 confirmations: reveal (commit -> SegWit POSTAGE + runestone)
        let mut m6 = base();
        commit_q(&mut m6, out(6));
        let v = etch_offer(&Fake(m6.clone()), n, a, x, &f, 2.0).unwrap();
        assert_eq!(v["phase"], "reveal");
        assert_eq!(v["tx"]["inputs"][0]["txid"], "77".repeat(32));
        assert_eq!(v["tx"]["inputs"][0]["sequence"], 5);
        assert_eq!(v["tx"]["outputs"][0], json!({"value": POSTAGE, "script": mine}));
        assert_eq!(v["tx"]["outputs"][1]["script"], v["runestone"]);
        // someone etched the name meanwhile
        m6.insert("ord_rune".into(), json!({"id": "1:1"}));
        assert!(etch_offer(&Fake(m6), n, a, x, &f, 2.0).unwrap_err().contains("someone else"));
        // refusals
        let mut m = base();
        commit_q(&mut m, json!([]));
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        let g = |k: &str, val: &str| { let mut f2 = f.clone(); f2[k] = json!(val); f2 };
        assert!(etch_offer(&Fake(m.clone()), n, a, x, &g("rune", "AB"), 2.0).unwrap_err().contains("not open yet"));
        assert!(etch_offer(&Fake(m.clone()), n, a, x, &g("cap", ""), 2.0).unwrap_err().contains("both"));
        assert!(etch_offer(&Fake(m.clone()), n, a, x, &g("symbol", "AB"), 2.0).unwrap_err().contains("one character"));
        assert!(etch_offer(&Fake(m.clone()), n, a, x, &g("divisibility", "39"), 2.0).is_err());
        m.insert("ord_rune".into(), json!({"id": "1:1"}));
        assert!(etch_offer(&Fake(m), n, a, x, &f, 2.0).unwrap_err().contains("exists already"));
    }

    #[test]
    fn etch_with_a_picture_delegates_on_tltc() {
        // ord's InscriptionId::value: txid reversed, index LE without trailing zeros
        let id = format!("{}i0", "0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20");
        let mut want = hex::decode("0102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f20").unwrap();
        want.reverse();
        assert_eq!(delegate_value(&id).unwrap(), want);
        let mut w5 = want.clone();
        w5.extend([0x05, 0x01]);
        assert_eq!(delegate_value(&id.replace("i0", "i261")).unwrap(), w5);
        assert!(delegate_value("abci0").is_err() && delegate_value(&id.replace("i0", "")).is_err());
        let n = net("ltctest").unwrap();
        let mine = "0014751e76e8199196d454941c45d1b3a323f1433bd6";
        let a = crate::swaps::bech32_encode("tltc", 0, &hex::decode(&mine[4..]).unwrap());
        let x = "187791b6f712a8ea41c8ecdd0ee77fab3e85263b37e1ec18a3651926b3a6cf27";
        let xb: [u8; 32] = hex::decode(x).unwrap().try_into().unwrap();
        let f = json!({"rune": "ARCADE•TEST•RUNE", "divisibility": "2", "symbol": "A", "premine": "10", "amount": "1", "cap": "50", "picture": id});
        let (_, rune, _) = spaced_rune("ARCADE•TEST•RUNE").unwrap();
        let script = envelope_tags(&xb, "", &[], &[(11, &want), (13, &rune_commitment(rune))]);
        // no content type, no body: tags 11 and 13 only
        assert!(!script.windows(10).any(|w| w == b"text/plain"));
        let spk = hex::encode(commit_of(&xb, &script).unwrap().0);
        let mut m: HashMap<String, Value> = HashMap::new();
        m.insert("ord_status".into(), json!({"height": 1000, "minimum_rune_for_next_block": "NIH"}));
        m.insert("ord_rune".into(), Value::Null);
        m.insert("getrawmempool".into(), json!([]));
        m.insert(format!("ord_outputs_address [\"{a}\",\"cardinal\",null]"), json!({"more": false, "outputs": [
            {"outpoint": format!("{}:1", "5e".repeat(32)), "value": 6_000_000, "indexed": true, "spent": false, "confirmations": 9, "inscriptions": [], "runes": {}, "script_pubkey": mine}]}));
        let ca = crate::swaps::bech32_encode("tltc", 1, &hex::decode(&spk[4..]).unwrap());
        m.insert(format!("ord_outputs_address [\"{ca}\",\"any\",null]"), json!({"more": false, "outputs": []}));
        // the picture is not there
        m.insert("ord_inscription".into(), Value::Null);
        assert!(etch_offer(&Fake(m.clone()), n, &a, x, &f, 2.0).unwrap_err().contains("no inscription"));
        m.insert("ord_inscription".into(), json!({"id": id}));
        let v = etch_offer(&Fake(m.clone()), n, &a, x, &f, 2.0).unwrap();
        assert_eq!(v["phase"], "commit");
        assert_eq!(v["commit_script"], spk);
        assert_eq!(v["tx"]["outputs"][0]["script"], spk);
        assert_eq!(v["tx"]["note"]["leaf"], hex::encode(tap_leaf(&script)));
        assert_eq!(v["tx"]["note"]["form"]["picture"], id);
        // without a picture: the name text as before (another commit)
        let mut g = f.clone();
        g["picture"] = json!("");
        m.insert("ord_outputs_address".into(), json!({"more": false, "outputs": []}));
        assert_ne!(etch_offer(&Fake(m.clone()), n, &a, x, &g, 2.0).unwrap()["commit_script"], spk);
        // only on tLTC
        let b = net("btctest").unwrap();
        let ab = "tb1qw508d6qejxtdg4y5r3zarvary0c5xw7kxpjzsx";
        assert!(etch_offer(&Fake(m), b, ab, x, &f, 2.0).unwrap_err().contains("only on tLTC"));
        std::fs::write("/tmp/etchpic.json", json!({"x": x, "picture": id, "script": hex::encode(&script), "spk": spk}).to_string()).unwrap();
    }

    #[test]
    fn content_text_and_binary() {
        let mut m = HashMap::new();
        m.insert("ord_content".into(), json!({"content_type": "text/plain;charset=utf-8", "content_encoding": null, "body": hex::encode("hi <b>")}));
        let id = format!("{}i0", "ab".repeat(32));
        assert_eq!(content(&Fake(m), &id).unwrap()["text"], "hi <b>");
        let mut m = HashMap::new();
        m.insert("ord_content".into(), json!({"content_type": "image/png", "content_encoding": null, "body": "89504e47"}));
        assert_eq!(content(&Fake(m), &id).unwrap()["base64"], "iVBORw==");
        assert!(content(&Fake(HashMap::new()), "x<script>").is_err());
    }
}
