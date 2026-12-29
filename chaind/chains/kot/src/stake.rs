//! Kotia staking (plan stage D, 2026-11-30), taken over from chaind-old's stake.rs and stakeblock.rs. Every 16-second
//! slot, each mature coin of ours is tried against the kernel, as Kotia Core's staker does. A hit is built the way
//! Kotia Core's wallet builds it (CreateCoinStake / SignBlock): a coinbase with one empty output, a coinstake spending
//! the kernel coin to [empty, P2PK of the coin's key with coin + 20 KOT + the fees], the block signed with that key.
//! Since 2026-12-19 (user: "natuerlich soll er Transaktionen mitnehmen") the block carries the mempool's transactions
//! as Kotia Core's CreateNewBlock/SignBlock does: in the order they came (a parent before its child), none with a time
//! after the block's (bad-tx-time), none older than a coin it spends (bad-txns-time-earlier-than-input), up to
//! MAX_TX_BYTES; their fees go to the coinstake (CreateCoinStake: nReward = nFees + subsidy). Before such a block
//! leaves, the index checks it as it checks every block (Index::try_block, never written).
//! Its version says yes to SegWit as long as the staked blocks decide on it (`switch.rs`). Once SegWit is on, a block built
//! here commits to its witnesses, and may carry transactions that have some. One that kotsign builds does neither: kotsign
//! is part of the box's system and knows nothing of witnesses before a new one comes with a system update.
//!
//! Modes (the chain's conf `stake=`, default off):
//! - off:   no staker.
//! - dry:   the wallet's scripts and those in `stake_watch=<file>` (scriptPubKeys in hex, a line each); a hit is built
//!          unsigned and only logged; when the real staker's block for that coin comes in, the two are compared.
//! - check: with the wallet's keys (`wallet=`): a hit is built, signed and checked as every node would check it, then
//!          only logged; when the real staker's block comes in, the two are compared byte for byte (both sign
//!          deterministically, RFC 6979). Nothing is sent.
//! - live:  as check, and a hit that passes every check is sent to the peers (the core's BlockOut). At most one block
//!          per height. While the file `stake_off=` (default <chain dir>/stake-off) exists nothing is sent.
//!
//! A block is only ever sent on a synced tip (stage Synchron, the index at the stored tip) that a peer has confirmed
//! lately (nothing newer, within FRESH, 42 s; else a hit is built and checked, but not sent). It pays exactly coin + 20 KOT
//! back to the coin's own key, and must pass `verify` (shape, script, kernel, signature) before it can leave. Before
//! the staker starts, `self_test` stakes a throwaway key's coins and checks the result; if it fails nothing is sent.

use crate::index::{Index, OutPoint};
use crate::switch;
use crate::wallet::{p2pk, p2pkh, Wallet};
use arcade_chain::encode::write_varint;
use arcade_chain::hash::{merkle_root, sha256d};
use arcade_chain::kotia_pos::{check_kernel, STAKE_SUBSIDY, STAKE_TIMESTAMP_MASK};
use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256, Header, Tx};
use chaind_core::{ChainView, Stage};
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// a coin stakes from this depth on
const MATURITY: u32 = crate::kotia::STAKE_MIN_DEPTH;

/// A block is sent only on a tip a peer has confirmed (nothing newer) within this time. Against a stale tip: hearing
/// nobody (a peer gone, us cut off) we would otherwise stake on and on, alone, on our own branch (Kotia 2026-12-01:
/// the blocks stood 11 hours while the network went on). The header thread asks every 10 s at most while it is caught
/// up, and at once when a block is announced.
// 42 s: User 2026-12-01 (Header-Abfrage alle <=10 s, also Puffer fuer einen Reconnect; schlimmster Fall ~2-3 Slots blind)
const FRESH: Duration = Duration::from_secs(42);

/// At most this many bytes of mempool transactions in a staked block (Kotia's limit is 1 MB; room for the rest)
const MAX_TX_BYTES: usize = 500_000;
/// and so much signature-operation cost (a block's limit is 80,000; each coin of a Q address spent in it counts 400)
const MAX_TX_COST: u64 = 79_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Dry,
    Check,
    Live,
}

impl Mode {
    pub fn from_conf(v: Option<&str>) -> Result<Option<Mode>, String> {
        match v.unwrap_or("off") {
            "off" => Ok(None),
            "dry" => Ok(Some(Mode::Dry)),
            "check" => Ok(Some(Mode::Check)),
            "live" => Ok(Some(Mode::Live)),
            x => Err(format!("stake={x}: off, dry, check or live")),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Dry => "dry",
            Mode::Check => "check",
            Mode::Live => "live",
        }
    }
}

/// What getstakinginfo reports (written by the staker).
#[derive(Clone, Debug, Default)]
pub struct StakeState {
    /// a staker runs (any mode)
    pub enabled: bool,
    /// it would send a block now (live mode, synced, no stop file, mature coins, self test passed)
    pub staking: bool,
    /// "dry", "check" or "live"
    pub mode: &'static str,
    /// sum of the mature coins' values (satoshi)
    pub weight: u64,
    /// blocks it staked that are on the chain now: (time, reward in satoshi), the last 48 h
    pub stakes: Vec<(u32, u64)>,
}

pub struct Built {
    pub raw: Vec<u8>,
    pub header: Header,
    pub coinbase: Vec<u8>,
    /// the coinstake with its scriptSig left empty (what a comparison looks at)
    pub coinstake_blank: Vec<u8>,
}

impl Built {
    /// A block signed elsewhere (kotsign), seen as `build` would give it.
    pub fn from_raw(p: &ChainParams, raw: Vec<u8>) -> Result<Built, String> {
        let blk = Block::parse_with(&raw, &p.format).map_err(|e| format!("the signer's block does not parse: {e}"))?;
        if blk.txs.len() < 2 {
            return Err("the signer's block has no coinstake".into());
        }
        let coinstake_blank = blank_script_sig(&blk.txs[1]).ok_or("the signer's coinstake has no input")?;
        Ok(Built { header: blk.header, coinbase: blk.txs[0].raw.clone(), coinstake_blank, raw })
    }
}

/// The public key a coin's script pays to, when it is P2PK.
pub fn p2pk_key(script: &[u8]) -> Option<&[u8]> {
    let n = *script.first()? as usize;
    ((n == 33 || n == 65) && script.len() == n + 2 && script[n + 1] == 0xac).then(|| &script[1..1 + n])
}

fn push(v: &mut Vec<u8>, d: &[u8]) {
    write_varint(v, d.len() as u64);
    v.extend_from_slice(d);
}

fn script_num(n: u32) -> Vec<u8> {
    let mut v = Vec::new();
    let mut x = n;
    while x > 0 {
        v.push((x & 0xff) as u8);
        x >>= 8;
    }
    if v.last().is_some_and(|b| b & 0x80 != 0) {
        v.push(0);
    }
    v
}

/// The coinbase of a staked block: one empty output, and a script that begins with the height. With `commitment`, what the
/// block commits to its witnesses with, that is the last push of the script (the empty output has no room for it), and the
/// coinbase has a witness itself, 32 zero bytes (Kotia Core 28 GenerateCoinbaseCommitment). Returns the bytes without
/// that witness, which its id is the hash of, and with it.
pub fn coinbase(height: u32, time: u32, commitment: Option<&Hash256>) -> (Vec<u8>, Vec<u8>) {
    let mut ss = Vec::new();
    let n = script_num(height);
    ss.push(n.len() as u8);
    ss.extend_from_slice(&n);
    ss.push(0x00);
    if let Some(c) = commitment {
        ss.extend([0x24, 0xaa, 0x21, 0xa9, 0xed]);
        ss.extend(c.0);
    }
    let mut o = Vec::new();
    o.extend(1i32.to_le_bytes());
    o.extend(time.to_le_bytes());
    o.push(1);
    o.extend([0u8; 32]);
    o.extend(u32::MAX.to_le_bytes());
    push(&mut o, &ss);
    o.extend(u32::MAX.to_le_bytes());
    o.push(1);
    o.extend(0u64.to_le_bytes());
    o.push(0);
    if commitment.is_none() {
        o.extend(0u32.to_le_bytes());
        return (o.clone(), o);
    }
    // the marker behind the time, the witness before the lock time
    let full = [&o[..8], &[0, 1], &o[8..], &[1, 32], &[0; 32], &0u32.to_le_bytes()].concat();
    o.extend(0u32.to_le_bytes());
    (o, full)
}

/// Kotia Core's split (wallet.cpp CreateCoinStake, GetStakeSplitThreshold = 2 x 500 KOT): when what comes back (the
/// coin + the reward) is 1,000 KOT or more, it goes back in two outputs to the same script, the first half rounded down
/// to a CENT, the second the rest, so a big coin does not stake as one forever. User 2026-11-30: split as Kotia Core.
pub const STAKE_SPLIT_THRESHOLD: u64 = 1000 * 100_000_000;
const CENT: u64 = 1_000_000;

/// The values a coinstake pays back (after its empty first output) for `credit` = coin + reward.
pub fn stake_outputs(credit: u64) -> Vec<u64> {
    if credit >= STAKE_SPLIT_THRESHOLD {
        let first = credit / 2 / CENT * CENT;
        vec![first, credit - first]
    } else {
        vec![credit]
    }
}

fn coinstake(txid: &Hash256, vout: u32, script_sig: &[u8], out_script: &[u8], out_values: &[u64], time: u32) -> Vec<u8> {
    let mut o = Vec::new();
    o.extend(1i32.to_le_bytes());
    o.extend(time.to_le_bytes());
    o.push(1);
    o.extend_from_slice(&txid.0);
    o.extend(vout.to_le_bytes());
    push(&mut o, script_sig);
    o.extend(u32::MAX.to_le_bytes());
    o.push(1 + out_values.len() as u8);
    o.extend(0u64.to_le_bytes());
    o.push(0);
    for v in out_values {
        o.extend(v.to_le_bytes());
        push(&mut o, out_script);
    }
    o.extend(0u32.to_le_bytes());
    o
}

/// The staked block on `prev` (`height`) for the kernel coin (txid:vout, its value and script) at `time`.
/// `key`: the coin's key and its public key as the coin's script has it; None builds an unsigned block (only P2PK
/// coins then, whose key the script shows).
#[allow(clippy::too_many_arguments)]
#[allow(clippy::too_many_arguments)]
pub fn build(p: &ChainParams, version: i32, prev: Hash256, height: u32, time: u32, bits: u32, txid: &Hash256, vout: u32, value: u64, coin_script: &[u8], key: Option<(&SigningKey, &[u8])>,
             txs: &[Tx], fees: u64) -> Result<Built, String> {
    let pubkey: Vec<u8> = match (key, p2pk_key(coin_script)) {
        (Some((_, pk)), _) => pk.to_vec(),
        (None, Some(pk)) => pk.to_vec(),
        (None, None) => return Err("P2PKH coin: its key is needed to know the coinstake's script".into()),
    };
    if coin_script != p2pk(&pubkey).as_slice() && coin_script != p2pkh(&pubkey).as_slice() {
        return Err("the key does not belong to the coin".into());
    }
    let out_script = p2pk(&pubkey);
    let out_values = stake_outputs(value + STAKE_SUBSIDY + fees);
    let blank = coinstake(txid, vout, &[], &out_script, &out_values, time);
    let mut script_sig = Vec::new();
    if let Some((sk, pk)) = key {
        // legacy signature hash (the tx time is part of the tx): the spent script in the input, SIGHASH_ALL
        let mut pre = coinstake(txid, vout, coin_script, &out_script, &out_values, time);
        pre.extend(1u32.to_le_bytes());
        let d = sha256d(&pre);
        let sig: Signature = sk.sign_prehash(&d.0).map_err(|e| e.to_string())?;
        let sig = sig.normalize_s().unwrap_or(sig);
        let mut der = sig.to_der().as_bytes().to_vec();
        der.push(1);
        script_sig.push(der.len() as u8);
        script_sig.extend_from_slice(&der);
        if p2pk_key(coin_script).is_none() {
            script_sig.push(pk.len() as u8);
            script_sig.extend_from_slice(pk);
        }
    }
    let cs = coinstake(txid, vout, &script_sig, &out_script, &out_values, time);
    // once SegWit is on a block commits to its witnesses, also when it has none (as Kotia Core does; the coinbase itself
    // counts as zero there, a transaction without a witness as its id). Not in kotsign: its format has no SegWit
    let commitment = (p.format.segwit && switch::on(height)).then(|| {
        let ids: Vec<Hash256> = [Hash256::ZERO, sha256d(&cs)].into_iter().chain(txs.iter().map(|t| sha256d(&t.raw))).collect();
        sha256d(&[merkle_root(&ids).0, [0; 32]].concat())
    });
    let (cb_plain, cb) = coinbase(height, time, commitment.as_ref());
    let ids: Vec<Hash256> = [sha256d(&cb_plain), sha256d(&cs)].into_iter().chain(txs.iter().map(|t| t.txid)).collect();
    let header = Header { version, prev, merkle_root: merkle_root(&ids), time, bits, nonce: 0 };
    let mut raw = header.encode().to_vec();
    write_varint(&mut raw, 2 + txs.len() as u64);
    raw.extend_from_slice(&cb);
    raw.extend_from_slice(&cs);
    for t in txs {
        raw.extend_from_slice(&t.raw);
    }
    match key {
        Some((sk, _)) => {
            let id = p.block_id(&header);
            let sig: Signature = sk.sign_prehash(&id.0).map_err(|e| e.to_string())?;
            let sig = sig.normalize_s().unwrap_or(sig);
            push(&mut raw, sig.to_der().as_bytes());
        }
        None => raw.push(0),
    }
    Ok(Built { raw, header, coinbase: cb, coinstake_blank: blank })
}

/// A coinstake from a real block with its scriptSig taken out (to compare with Built::coinstake_blank).
pub fn blank_script_sig(cs: &arcade_chain::Tx) -> Option<Vec<u8>> {
    let i = cs.inputs.first()?;
    let outs: Vec<(u64, Vec<u8>)> = cs.outputs.iter().map(|o| (o.value, o.script_pubkey.clone())).collect();
    // what we build: one input, the empty output and one or two (split) outputs to one script
    if !(2..=3).contains(&outs.len()) || cs.inputs.len() != 1 || outs[1..].iter().any(|o| o.1 != outs[1].1) {
        return Some(Vec::new()); // a shape we do not build (several inputs, other scripts): never equal
    }
    let values: Vec<u64> = outs[1..].iter().map(|o| o.0).collect();
    let mut o = coinstake(&i.prevout.txid, i.prevout.vout, &[], &outs[1].1, &values, cs.time.unwrap_or(0));
    // keep the real first output and lock time in view too
    if outs[0].0 != 0 || !outs[0].1.is_empty() || cs.lock_time != 0 || cs.version != 1 || i.sequence != u32::MAX {
        o.push(0xff);
    }
    Some(o)
}

/// Everything a node will check of our staked block, checked here before it leaves: it parses as a staked block of
/// two transactions on `prev` at `time` with `bits`; the coinstake spends exactly the kernel coin, pays coin + 20 KOT
/// (no more, no less; split in two from 1,000 KOT as Kotia Core) to the P2PK of the coin's own key and nothing else; its
/// script verifies with Kotia's flags; the
/// kernel hits; the block signature verifies with the key in the coinstake.
#[allow(clippy::too_many_arguments)]
pub fn verify(p: &'static ChainParams, raw: &[u8], prev: Hash256, height: u32, time: u32, bits: u32, modifier: Option<&Hash256>,
              txid: &Hash256, vout: u32, value: u64, coin_script: &[u8], coin_time: u32, pubkey: &[u8], txs: &[Tx], fees: u64) -> Result<Hash256, String> {
    use k256::ecdsa::signature::hazmat::PrehashVerifier;
    let header = Header::parse(raw.get(..80).ok_or("short")?.try_into().unwrap());
    let id = p.block_id(&header);
    chaind_core::sync::check_raw(p, id, raw)?;
    let blk = Block::parse_with(raw, &p.format).map_err(|e| e.to_string())?;
    if blk.header.prev != prev || blk.header.time != time || blk.header.bits != bits || time & STAKE_TIMESTAMP_MASK != 0 {
        return Err("header (prev, time or bits) is not what was meant".into());
    }
    if !blk.is_proof_of_stake() || blk.txs.len() != 2 + txs.len() {
        return Err("not a staked block of coinbase, coinstake and the chosen transactions".into());
    }
    if blk.txs[2..].iter().zip(txs).any(|(a, b)| a.txid != b.txid || a.raw != b.raw) {
        return Err("the block does not carry exactly the chosen transactions".into());
    }
    if blk.txs[2..].iter().any(|t| t.time.is_none_or(|tt| tt > time) || t.is_coinbase() || t.is_coinstake()) {
        return Err("a transaction has a time after the block's or is a coinbase/coinstake".into());
    }
    let (cb, cs) = (&blk.txs[0], &blk.txs[1]);
    if cb.outputs.len() != 1 || cb.outputs[0].value != 0 || !cb.outputs[0].script_pubkey.is_empty() || cb.time != Some(time) {
        return Err("coinbase is not empty".into());
    }
    if cs.inputs.len() != 1 || cs.inputs[0].prevout.txid != *txid || cs.inputs[0].prevout.vout != vout || cs.time != Some(time) {
        return Err("coinstake does not spend exactly the kernel coin".into());
    }
    // the empty output, then coin + 20 KOT to the P2PK of the coin's key: in one output, or split as Kotia Core splits
    let want = stake_outputs(value + STAKE_SUBSIDY + fees);
    let back: Vec<u64> = cs.outputs.iter().skip(1).map(|o| o.value).collect();
    if cs.outputs.first().is_none_or(|o| o.value != 0 || !o.script_pubkey.is_empty()) || back != want
        || cs.outputs.iter().skip(1).any(|o| o.script_pubkey != p2pk(pubkey)) {
        return Err("coinstake does not pay coin + 20 KOT + fees back to the coin's own key (split as Kotia Core from 1,000 KOT)".into());
    }
    if coin_script != p2pk(pubkey).as_slice() && coin_script != p2pkh(pubkey).as_slice() {
        return Err("the coin is not this key's".into());
    }
    let sp = [chaind_core::consensus::Spent { value, script: coin_script, height: 1, coinbase: false, pegout: false }];
    chaind_core::consensus::tx_scripts(p, cs, &sp, height, crate::kotia::script_flags(time, height)).map_err(|e| format!("coinstake script: {}", e.why))?;
    if modifier.is_some_and(|m| !check_kernel(m, bits, coin_time, txid, vout, value, time)) {
        return Err("kernel does not hit".into());
    }
    let key = arcade_chain::kotia_pos::block_signing_key(&cs.outputs[1].script_pubkey).ok_or("no signing key in output 1")?;
    let vk = k256::ecdsa::VerifyingKey::from_sec1_bytes(key).map_err(|e| e.to_string())?;
    let s = Signature::from_der(blk.sig.as_deref().unwrap_or(&[])).map_err(|e| e.to_string())?;
    vk.verify_prehash(&blk.id.0, &s).map_err(|_| "block signature does not verify".to_string())?;
    Ok(blk.id)
}

/// Signing checked end to end with a throwaway key (no real coin): a P2PK and a P2PKH coin are staked, and the blocks
/// go through the checks any block goes through, and the check before sending refuses a block for another value or
/// another key.
pub fn self_test(p: &'static ChainParams) -> Result<(), String> {
    let mut b = [0u8; 32];
    std::io::Read::read_exact(&mut std::fs::File::open("/dev/urandom").map_err(|e| e.to_string())?, &mut b).map_err(|e| e.to_string())?;
    let sk = SigningKey::from_slice(&b).map_err(|e| e.to_string())?;
    let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
    let other = SigningKey::from_slice(&sha256d(&b).0).map_err(|e| e.to_string())?.verifying_key().to_encoded_point(true).as_bytes().to_vec();
    let time = 1_800_000_000 & !STAKE_TIMESTAMP_MASK;
    // a small coin (one output back) and a big one (987.67 KOT: coin + 20 KOT is over 1,000, split in two)
    for (script, v) in [p2pk(&pk), p2pkh(&pk)].into_iter().flat_map(|s| [(s.clone(), 123_456_789u64), (s, 98_767_000_000)]) {
        let txid = sha256d(&script);
        let built = build(p, 0x2000_0000, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, &txid, 3, v, &script, Some((&sk, &pk)), &[], 0)?;
        verify(p, &built.raw, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, None, &txid, 3, v, &script, 0, &pk, &[], 0)?;
        if verify(p, &built.raw, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, None, &txid, 3, v - 1, &script, 0, &pk, &[], 0).is_ok() {
            return Err("check before sending passed a block paying 1 satoshi too much".into());
        }
        if verify(p, &built.raw, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, None, &txid, 3, v, &script, 0, &other, &[], 0).is_ok() {
            return Err("check before sending passed a block for another key".into());
        }
    }
    Ok(())
}

/// A coin that may stake: value, height, its transaction's time, script.
#[derive(Clone)]
struct StakeCoin {
    value: u64,
    height: u32,
    time: u32,
    script: Vec<u8>,
}

/// The block for a hit, and why it may not be sent (None: it passed every check). A stake is never lost for a
/// transaction: if the block with `txs` cannot be made or does not pass, it is made again without them.
fn make_and_check(
    txs: &[Tx], fees: u64, make: impl Fn(&[Tx], u64) -> Result<Built, String>, check: impl Fn(&Built, &[Tx], u64) -> Result<(), String>, say: impl Fn(&str),
) -> (Result<Built, String>, Option<String>) {
    let once = |txs: &[Tx], fees: u64| {
        let built = make(txs, fees);
        let why = match &built {
            Ok(b) => check(b, txs, fees).err(),
            Err(e) => Some(e.clone()),
        };
        (built, why)
    };
    match once(txs, fees) {
        (_, Some(e)) if !txs.is_empty() => {
            say(&format!("{e}; built again without transactions"));
            once(&[], 0)
        }
        made => made,
    }
}

struct Hit {
    slot: u32,
    coin: OutPoint,
    built: Result<Built, String>,
    /// signed and passed every check (keys given)
    checked: bool,
}

fn read_watch(path: &str) -> HashSet<Vec<u8>> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            (l.len() % 2 == 0).then(|| (0..l.len()).step_by(2).map(|i| u8::from_str_radix(&l[i..i + 2], 16).ok()).collect::<Option<Vec<u8>>>()).flatten()
        })
        .filter(|s| !s.is_empty())
        .collect()
}

pub struct Staker {
    pub view: ChainView,
    pub idx: Arc<Index>,
    pub wallet: Option<Arc<Wallet>>,
    /// kotsign (conf `signer=`): signs for a wallet of public keys only (security review B-04)
    pub signer: Option<crate::signer::Client>,
    pub mode: Mode,
    pub watch_file: Option<String>,
    pub off_file: String,
    pub state: Arc<Mutex<StakeState>>,
}

impl Staker {
    fn say(&self, s: &str) {
        chaind_core::log::log(&self.view.chain, &format!("stake: {s}"));
    }

    /// The whole transaction `txid` from its block at `height` (for kotsign, which reads the coin from it itself; without
    /// its witness, which kotsign cannot read and the id does not cover).
    fn coin_tx(&self, txid: &Hash256, height: u32) -> Option<Vec<u8>> {
        let raw = self.view.block(height)?;
        let b = Block::parse_with(&raw, &self.view.params.format).ok()?;
        b.txs.iter().find(|t| t.txid == *txid).map(|t| t.raw_without_witness().into_owned())
    }

    /// The scripts staked: the wallet's, and in dry mode those of the watch file too.
    fn scripts(&self) -> HashSet<Vec<u8>> {
        let mut w = if self.mode == Mode::Dry { self.watch_file.as_deref().map(read_watch).unwrap_or_default() } else { HashSet::new() };
        if let Some(wl) = &self.wallet {
            w.extend(wl.scripts());
        }
        w
    }

    /// The mempool's transactions for a block at `time`, as Kotia Core takes them: in the order they came (a parent
    /// before its child), without one whose time is after the block's (bad-tx-time) or before a coin it spends
    /// (bad-txns-time-earlier-than-input), nor a child of one left out; up to MAX_TX_BYTES and MAX_TX_COST. With their fees.
    /// `witness`: those with a witness too.
    fn pick(&self, time: u32, witness: bool) -> (Vec<Tx>, u64) {
        let mp = self.view.mempool.lock().unwrap();
        let (mut out, mut fees, mut bytes, mut cost) = (Vec::new(), 0u64, 0usize, 0u64);
        let mut taken: HashMap<Hash256, u32> = HashMap::new();
        for id in &mp.order {
            let Some(t) = mp.txs.get(id) else { continue };
            let Some(tt) = t.tx.time else { continue };
            if tt > time || bytes + t.tx.raw.len() > MAX_TX_BYTES || cost + t.cost > MAX_TX_COST || (t.tx.has_witness() && !witness) {
                continue;
            }
            let inputs_ok = t.tx.inputs.iter().all(|i| {
                let src = if mp.txs.contains_key(&i.prevout.txid) { taken.get(&i.prevout.txid).copied() } else { self.idx.coin_time(&i.prevout.txid, i.prevout.vout) };
                src.is_some_and(|st| st <= tt)
            });
            if !inputs_ok {
                continue;
            }
            taken.insert(*id, tt);
            bytes += t.tx.raw.len();
            cost += t.cost;
            fees += t.fee;
            out.push(t.tx.clone());
        }
        (out, fees)
    }

    /// The staker thread: ends when the chain stops.
    pub fn run(self) {
        let p = self.view.params;
        let keyed = self.mode != Mode::Dry;
        if keyed && self.wallet.is_none() {
            self.say(&format!("mode {} needs the wallet's keys (wallet=): staking stays off", self.mode.name()));
            return;
        }
        if keyed && !self.wallet.as_ref().is_some_and(|w| w.has_secrets()) && self.signer.is_none() {
            self.say(&format!("mode {}: the wallet has public keys only and there is no signer= (kotsign): staking stays off", self.mode.name()));
            return;
        }
        if let Some(s) = &self.signer {
            self.say(&format!("blocks are signed by kotsign ({})", s.path));
        }
        let self_ok = match self_test(p) {
            Ok(()) => {
                self.say("self test with throwaway keys passed (P2PK and P2PKH coinstakes, scripts, block signature, check before sending)");
                true
            }
            Err(e) => {
                self.say(&format!("SELF TEST FAILED: {e}; nothing will be sent"));
                false
            }
        };
        let live = self.mode == Mode::Live;
        let mut scripts = self.scripts();
        let mtime = || self.watch_file.as_ref().and_then(|f| std::fs::metadata(f).and_then(|m| m.modified()).ok());
        let mut watch_mtime = mtime();
        self.say(&format!("mode {}; {} scripts; stop file {}", self.mode.name(), scripts.len(), self.off_file));
        {
            let mut s = self.state.lock().unwrap();
            s.enabled = true;
            s.mode = self.mode.name();
        }
        let mut coins: Vec<(OutPoint, StakeCoin)> = Vec::new();
        let mut known: HashSet<OutPoint> = HashSet::new();
        let mut scanned_at = u32::MAX;
        let (mut last_slot, mut seen_tip) = (0u32, 0u32);
        let mut sent_for: HashSet<u32> = HashSet::new();
        let mut off_said = false;
        // the last answer of tip_fresh, to say only its changes
        let mut fresh_said: Option<bool> = None;
        let mut hits: HashMap<u32, Vec<Hit>> = HashMap::new();
        let (mut n_hits, mut n_taken, mut n_missed, mut n_lost, mut tried) = (0u64, 0u64, 0u64, 0u64, 0u64);
        let (mut n_same, mut n_identical, mut n_differ, mut n_sent, mut n_refused) = (0u64, 0u64, 0u64, 0u64, 0u64);
        while !self.view.stopping() {
            std::thread::sleep(Duration::from_millis(500));
            let m = mtime();
            if m != watch_mtime {
                watch_mtime = m;
                scripts = self.scripts();
                scanned_at = u32::MAX;
                self.say(&format!("watch list now {} scripts", scripts.len()));
            }
            // only on a synced tip: stage Synchron, the index at the stored blocks
            let tip = self.idx.indexed();
            let synced = self.view.stage() == Stage::Synchron && tip == self.view.stored() && tip > 0;
            if !synced {
                self.state.lock().unwrap().staking = false;
                continue;
            }
            // blocks that came since: the ones our coins staked, were they foreseen, and is ours the same?
            if seen_tip == 0 {
                seen_tip = tip;
            }
            while seen_tip < tip {
                seen_tip += 1;
                let raw = self.view.block(seen_tip);
                let ours = raw.as_deref().and_then(|raw| Block::parse_with(raw, &p.format).ok()).filter(|b| {
                    b.is_proof_of_stake() && known.contains(&crate::index::outpoint(&b.txs[1].inputs[0].prevout.txid.0, b.txs[1].inputs[0].prevout.vout))
                });
                let mine = hits.remove(&seen_tip).unwrap_or_default();
                let was_ours = ours.is_some();
                match ours {
                    Some(blk) => {
                        let o = blk.txs[1].inputs[0].prevout;
                        let (t, k) = (blk.header.time, crate::index::outpoint(&o.txid.0, o.vout));
                        match mine.iter().find(|h| h.slot == t && h.coin == k) {
                            Some(h) => {
                                n_taken += 1;
                                match &h.built {
                                    Ok(bl) if h.checked && raw.as_deref() == Some(bl.raw.as_slice()) => {
                                        n_identical += 1;
                                        self.say(&format!("block {seen_tip} ({}:{} at {t}) - predicted, and ours is IDENTICAL byte for byte, signatures too", o.txid.to_hex(), o.vout));
                                        if sent_for.contains(&seen_tip) {
                                            let mut s = self.state.lock().unwrap();
                                            s.stakes.push((t, STAKE_SUBSIDY));
                                            s.stakes.retain(|x| x.0 + 48 * 3600 > t);
                                        }
                                    }
                                    Ok(bl) if bl.header.version == blk.header.version && bl.header.prev == blk.header.prev && bl.header.time == blk.header.time && bl.header.bits == blk.header.bits
                                        && bl.coinbase == blk.txs[0].raw && Some(&bl.coinstake_blank) == blank_script_sig(&blk.txs[1]).as_ref() && blk.txs.len() == 2 => {
                                        n_same += 1;
                                        self.say(&format!("block {seen_tip} ({}:{} at {t}) - predicted, ours the same apart from the signatures{}", o.txid.to_hex(), o.vout, if h.checked { " (signatures differ!)" } else { "" }));
                                    }
                                    Ok(_) => {
                                        n_differ += 1;
                                        self.say(&format!("block {seen_tip} ({}:{} at {t}) - predicted, but ours DIFFERS ({} txs)", o.txid.to_hex(), o.vout, blk.txs.len()));
                                    }
                                    Err(e) => self.say(&format!("block {seen_tip} ({}:{} at {t}) - predicted, ours not built: {e}", o.txid.to_hex(), o.vout)),
                                }
                            }
                            None => {
                                n_missed += 1;
                                self.say(&format!("block {seen_tip} staked by a coin of ours ({}:{} at {t}) - NOT PREDICTED ({} hits for this height)", o.txid.to_hex(), o.vout, mine.len()));
                            }
                        }
                    }
                    None if !mine.is_empty() => {
                        n_lost += 1;
                        self.say(&format!("block {seen_tip} went to another staker although we had {} hit(s) (race or late)", mine.len()));
                    }
                    None => {}
                }
                if seen_tip % 100 == 0 || was_ours {
                    self.say(&format!("totals hits {n_hits}, ours predicted {n_taken}, not predicted {n_missed}, hits lost {n_lost}, identical {n_identical}, same unsigned {n_same}, different {n_differ}, sent {n_sent}, refused by own check {n_refused}, kernels tried {tried}"));
                }
            }
            hits.retain(|h, _| *h > tip);
            sent_for.retain(|h| *h + 100 > tip);
            if scanned_at != tip {
                coins = scripts
                    .iter()
                    .filter_map(|s| crate::owner::owner_of(s).map(|o| (o, s)))
                    .flat_map(|(o, s)| self.idx.coins_of(&o).into_iter().map(move |(op, value, height, time)| (op, StakeCoin { value, height, time, script: s.clone() })))
                    .collect();
                known.extend(coins.iter().map(|c| c.0));
                if scanned_at == u32::MAX {
                    let total: u64 = coins.iter().map(|c| c.1.value).sum();
                    self.say(&format!("{} coins ({} KOT) at tip {tip}", coins.len(), total as f64 / 1e8));
                }
                scanned_at = tip;
                let weight: u64 = coins.iter().filter(|c| tip + 1 >= c.1.height + MATURITY).map(|c| c.1.value).sum();
                let mut s = self.state.lock().unwrap();
                s.weight = weight;
                s.staking = live && self_ok && weight > 0 && !std::path::Path::new(&self.off_file).exists();
            }
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as u32).unwrap_or(0);
            let slot = now & !STAKE_TIMESTAMP_MASK;
            if slot <= last_slot {
                continue;
            }
            last_slot = slot;
            // a peer has confirmed this tip lately? Else nothing goes out (a hit is still built and checked)
            let fresh = self.view.tip_fresh(FRESH);
            if fresh_said != Some(fresh.is_ok()) {
                match &fresh {
                    Ok(()) => self.say(&format!("tip {tip} confirmed by a peer: blocks may go out")),
                    Err(why) => self.say(&format!("tip {tip} not confirmed by a peer ({why}): no block is sent until one is")),
                }
                fresh_said = Some(fresh.is_ok());
            }
            {
                let mut s = self.state.lock().unwrap();
                s.staking = live && self_ok && s.weight > 0 && fresh.is_ok() && !std::path::Path::new(&self.off_file).exists();
            }
            // what a stake on the tip needs: the modifier after it, the next PoS bits, the tip's time
            let Some(state) = self.idx.pos_state(tip, |h| self.view.header(h)) else { continue };
            let Some(tiph) = self.view.header(tip) else { continue };
            let (modifier, bits) = (state.modifier, state.expected_bits(true));
            if slot <= tiph.time {
                continue;
            }
            let height = tip + 1;
            let tipid = self.view.id_at(tip).unwrap_or(Hash256::ZERO);
            for (k, c) in &coins {
                if height < c.height + MATURITY {
                    continue;
                }
                tried += 1;
                let txid = Hash256(k[..32].try_into().unwrap());
                let vout = u32::from_be_bytes(k[32..].try_into().unwrap());
                if !check_kernel(&modifier, bits, c.time, &txid, vout, c.value, slot) {
                    continue;
                }
                n_hits += 1;
                // the key: here (a wallet with secret keys) or in kotsign (chaind's public wallet + signer=, B-04)
                let local = if keyed { self.wallet.as_ref().and_then(|w| w.key_for_script(&c.script)) } else { None };
                let pk = if keyed { self.wallet.as_ref().and_then(|w| w.pubkey_for_script(&c.script)) } else { None };
                let remote = if local.is_none() && pk.is_some() { self.signer.as_ref() } else { None };
                let can_sign = local.is_some() || remote.is_some();
                // kotsign gets the coin's whole transaction: it reads value and script from it itself
                let coin_tx = remote.and_then(|_| self.coin_tx(&txid, c.height));
                // our own vote on SegWit, and never the bit of a mined block (bad-proof-type). Until 2026-12-29 the
                // version of the block before was taken over: a vote nobody here had cast
                let version = switch::version();
                // the mempool's transactions (only when we can sign: a dry/unkeyed hit is built bare to compare)
                let (txs, fees) = if can_sign { self.pick(slot, remote.is_none() && switch::on(height)) } else { (Vec::new(), 0) };
                let make = |txs: &[Tx], fees: u64| -> Result<Built, String> {
                    match remote {
                        Some(cl) => {
                            let ct = coin_tx.as_deref().ok_or("the coin's transaction is not in the block store")?;
                            Built::from_raw(p, cl.stake(version, tipid, height, slot, bits, ct, vout, txs, fees)?)
                        }
                        None => build(p, version, tipid, height, slot, bits, &txid, vout, c.value, &c.script, local, txs, fees),
                    }
                };
                let check = |b: &Built, txs: &[Tx], fees: u64| -> Result<(), String> {
                    let Some(pk) = pk.filter(|_| can_sign) else { return Err("no key".into()) };
                    verify(p, &b.raw, tipid, height, slot, bits, Some(&modifier), &txid, vout, c.value, &c.script, c.time, pk, txs, fees)?;
                    if !txs.is_empty() {
                        let blk = Block::parse_with(&b.raw, &p.format).map_err(|e| e.to_string())?;
                        self.idx.try_block(&self.view, &blk, height, &state).map_err(|e| format!("with {} transactions the index refuses it: {e}", txs.len()))?;
                    }
                    Ok(())
                };
                let (built, refused) = if can_sign {
                    make_and_check(&txs, fees, make, check, |e| self.say(&format!("block {height}: {e}")))
                } else {
                    (make(&[], 0), None)
                };
                if let (Ok(_), Some(e)) = (&built, &refused) {
                    n_refused += 1;
                    self.say(&format!("block {height}: our own check REFUSED it, not sent: {e}"));
                }
                let checked = can_sign && built.is_ok() && refused.is_none();
                let carried = built.as_ref().ok().and_then(|b| Block::parse_with(&b.raw, &p.format).ok()).map(|b| b.txs.len().saturating_sub(2)).unwrap_or(0);
                if checked && carried > 0 {
                    self.say(&format!("block {height}: carries {carried} transaction(s), fees {} KOT to the stake", fees as f64 / 1e8));
                }
                let what = match (&built, checked) {
                    (Err(e), _) => format!("not built: {e}"),
                    (Ok(_), true) => "built, signed, passed every check".to_string(),
                    (Ok(_), false) if can_sign => "built but refused".to_string(),
                    (Ok(_), false) => "built unsigned to compare".to_string(),
                };
                self.say(&format!("HIT for block {height} at slot {slot}: coin {}:{vout} ({} KOT) - {what}", txid.to_hex(), c.value as f64 / 1e8));
                if live && checked && self_ok && fresh.is_ok() && !sent_for.contains(&height) {
                    let still = self.idx.indexed() == tip && self.view.stored() == tip;
                    if std::path::Path::new(&self.off_file).exists() {
                        if !off_said {
                            self.say(&format!("{} exists: not sending", self.off_file));
                            off_said = true;
                        }
                    } else if still {
                        off_said = false;
                        if let Ok(b) = &built {
                            sent_for.insert(height);
                            n_sent += 1;
                            match self.view.blocks_out.send(&b.raw) {
                                Ok(n) => self.say(&format!("STAKED block {height} ({}), sent to {n} peers", p.block_id(&b.header).to_hex())),
                                Err(e) => self.say(&format!("STAKED block {height} ({}) NOT sent: {e}", p.block_id(&b.header).to_hex())),
                            }
                        }
                    }
                }
                hits.entry(height).or_default().push(Hit { slot, coin: *k, built, checked });
            }
        }
        self.say("stopped");
    }
}

/// Kotia Core's getstakinginfo, as chaind-old answered it: the staker's state, the network's stake weight estimated
/// from the last 72 staked blocks (their difficulty and spacing), the expected time to a stake.
pub fn stakinginfo(view: &ChainView, idx: &Index, state: Option<&Mutex<StakeState>>) -> serde_json::Value {
    let s = state.map(|m| m.lock().unwrap().clone()).unwrap_or_default();
    let tip = idx.indexed();
    let (mut kernels, mut secs, mut n, mut prev) = (0f64, 0u64, 0, None::<(u32, u32)>);
    let mut h = tip;
    let mut last_bits = 0;
    while h > 0 && n < 72 && tip - h < 10_000 {
        if let Some((_, true)) = idx.pos_at(h) {
            if let Some(hd) = view.header(h) {
                if last_bits == 0 {
                    last_bits = hd.bits;
                }
                if let Some((pb, pt)) = prev {
                    kernels += chaind_core::rpc::difficulty(pb) * 4294967296.0;
                    secs += pt.saturating_sub(hd.time) as u64;
                    n += 1;
                }
                prev = Some((hd.bits, hd.time));
            }
        }
        h -= 1;
    }
    let net = if secs > 0 { kernels / secs as f64 * 16.0 } else { 0.0 };
    let expected = if s.staking && s.weight > 0 { (1.0455 * 120.0 * net / s.weight as f64) as u64 } else { 0 };
    serde_json::json!({
        "enabled": s.enabled, "staking": s.staking, "errors": "", "difficulty": chaind_core::rpc::difficulty(last_bits),
        "search-interval": if s.enabled { 16 } else { 0 }, "weight": s.weight, "netstakeweight": net as u64,
        "expectedtime": expected,
        "chaind": {"mode": if s.enabled { s.mode } else { "off" }, "stakes": s.stakes.iter().map(|(t, r)| serde_json::json!({"time": t, "reward": *r as f64 / 1e8})).collect::<Vec<_>>()},
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::KOTIA_MAIN;

    #[test]
    fn self_test_passes() {
        self_test(&KOTIA_MAIN).unwrap();
    }

    #[test]
    fn split_as_kotia_core_did_in_real_blocks() {
        // blocks 1,550,163 and 1,550,371: coin + 20 KOT back in two outputs
        assert_eq!(stake_outputs(98_767_000_000 + STAKE_SUBSIDY), vec![50_383_000_000, 50_384_000_000]);
        assert_eq!(stake_outputs(99_636_000_000 + STAKE_SUBSIDY), vec![50_818_000_000, 50_818_000_000]);
        assert_eq!(stake_outputs(STAKE_SPLIT_THRESHOLD - 1), vec![STAKE_SPLIT_THRESHOLD - 1]);
        assert_eq!(stake_outputs(STAKE_SPLIT_THRESHOLD).len(), 2);
    }

    /// A Kotia transaction (version 1 with its time) spending a made-up coin to OP_TRUE
    fn some_tx(time: u32, n: u8) -> Tx {
        let mut raw = Vec::new();
        raw.extend(1i32.to_le_bytes());
        raw.extend(time.to_le_bytes());
        raw.push(1);
        raw.extend([n; 32]);
        raw.extend(0u32.to_le_bytes());
        raw.push(0);
        raw.extend(u32::MAX.to_le_bytes());
        raw.push(1);
        raw.extend(5_000u64.to_le_bytes());
        raw.extend([1, 0x51]);
        raw.extend(0u32.to_le_bytes());
        Tx::parse_with(&raw, &KOTIA_MAIN.format).unwrap()
    }

    #[test]
    fn a_block_carries_transactions_and_their_fees() {
        let p = &KOTIA_MAIN;
        let sk = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        let time = 1_800_000_000 & !STAKE_TIMESTAMP_MASK;
        let (script, v) = (p2pk(&pk), 123_456_789u64);
        let txid = sha256d(&script);
        let txs = [some_tx(time - 100, 1), some_tx(time, 2)];
        let fees = 3_000;
        let b = build(p, 0x2000_0000, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, &txid, 3, v, &script, Some((&sk, &pk)), &txs, fees).unwrap();
        let blk = Block::parse_with(&b.raw, &p.format).unwrap();
        assert_eq!(blk.txs.len(), 4);
        assert_eq!(blk.txs[2].txid, txs[0].txid);
        assert_eq!(blk.txs[1].outputs[1].value, v + STAKE_SUBSIDY + fees, "the fees go to the stake");
        let ok = |txs: &[Tx], fees| verify(p, &b.raw, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, None, &txid, 3, v, &script, 0, &pk, txs, fees);
        ok(&txs, fees).unwrap();
        assert!(ok(&txs, fees - 1).is_err(), "fees one satoshi off");
        assert!(ok(&txs[..1], fees).is_err(), "a transaction missing");
        assert!(ok(&[], 0).is_err(), "built with transactions, checked without");
        // a transaction from after the block's time is refused
        let late = [some_tx(time + 1, 3)];
        let b2 = build(p, 0x2000_0000, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, &txid, 3, v, &script, Some((&sk, &pk)), &late, 0).unwrap();
        assert!(verify(p, &b2.raw, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, None, &txid, 3, v, &script, 0, &pk, &late, 0).is_err());
    }

    /// Once SegWit is on a block of ours commits to the witnesses it carries: the node's own checks take it, and no copy
    /// with a witness missing or changed. The form is Kotia Core's (src/test/kotia_tests.cpp).
    #[test]
    fn a_block_commits_to_its_witnesses_once_segwit_is_on() {
        let p = &crate::kotia::PARAMS;
        let sk = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        let time = 1_800_000_000 & !STAKE_TIMESTAMP_MASK;
        let (script, v, height) = (p2pk(&pk), 123_456_789u64, 1_600_000);
        let coin = sha256d(&script);
        let plain = some_tx(time - 100, 1);
        // the same with a witness: the marker behind the time, the items before the lock time
        let end = plain.raw.len() - 4;
        let with = |item: u8| Tx::parse_with(&[&plain.raw[..8], &[0, 1], &plain.raw[8..end], &[1, 2, item, 8], &plain.raw[end..]].concat(), &p.format).unwrap();
        assert!(with(7).has_witness() && with(7).txid == plain.txid);
        let made = |txs: &[Tx]| build(p, 0x2000_0000, Hash256::ZERO, height, time, 0x1d00ffff, &coin, 3, v, &script, Some((&sk, &pk)), txs, 0).unwrap();
        let ok = |raw: &[u8], txs: &[Tx]| verify(p, raw, Hash256::ZERO, height, time, 0x1d00ffff, None, &coin, 3, v, &script, 0, &pk, txs, 0);
        let push = |b: &Block| b.txs[0].inputs[0].script_sig[4..].to_vec();
        switch::tests::with_start(height + 1, || {
            // the block before the start: as ever, and no witness gets in
            let b = made(&[plain.clone()]);
            let blk = Block::parse_with(&b.raw, &p.format).unwrap();
            assert_eq!((push(&blk), blk.txs[0].has_witness(), blk.witness_commitment()), (vec![0], false, None));
            ok(&b.raw, &[plain.clone()]).unwrap();
            assert!(ok(&made(&[with(7)]).raw, &[with(7)]).unwrap_err().contains("unexpected-witness"));
        });
        switch::tests::with_start(height, || {
            for txs in [vec![], vec![plain.clone()], vec![with(7)]] {
                let b = made(&txs);
                let blk = Block::parse_with(&b.raw, &p.format).unwrap();
                let c = blk.witness_commitment().unwrap().to_vec();
                assert_eq!(push(&blk), [&[0, 0x24, 0xaa, 0x21, 0xa9, 0xed][..], &c].concat());
                assert_eq!((blk.txs[0].inputs[0].witness.clone(), blk.txs[0].outputs.len(), b.coinbase.clone()), (vec![vec![0; 32]], 1, blk.txs[0].raw.clone()));
                assert_eq!(blk.commitment_for(&[0; 32]).0[..], c);
                ok(&b.raw, &txs).unwrap();
            }
            // the same block with another witness, or without them all: the id is the same, the copy is not whole
            let b = made(&[with(7)]);
            let changed = |from: &Tx, to: &[u8]| {
                let at = b.raw.windows(from.raw.len()).position(|w| w == from.raw).unwrap();
                [&b.raw[..at], to, &b.raw[at + from.raw.len()..]].concat()
            };
            let other = changed(&with(7), &with(9).raw);
            assert_eq!(p.block_id(&Header::parse(other[..80].try_into().unwrap())), p.block_id(&b.header));
            assert!(ok(&other, &[with(9)]).is_err());
            assert!(ok(&changed(&with(7), &plain.raw), &[plain.clone()]).is_err());
            assert!(ok(&Block::parse_with(&b.raw, &p.format).unwrap().encode_without_witness(), &[plain.clone()]).is_err());
            // kotsign's parameters: a block without a commitment, which may not carry a witness, is as right as before
            let b = build(&KOTIA_MAIN, 0x2000_0000, Hash256::ZERO, height, time, 0x1d00ffff, &coin, 3, v, &script, Some((&sk, &pk)), &[plain.clone()], 0).unwrap();
            assert!(Block::parse_with(&b.raw, &p.format).unwrap().witness_commitment().is_none());
            ok(&b.raw, &[plain.clone()]).unwrap();
        });
        // the self test of the staker's start goes through both
        self_test(p).unwrap();
        switch::tests::with_start(1, || self_test(p).unwrap());
    }

    #[test]
    fn a_stake_is_not_lost_for_a_transaction() {
        let sk = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        let time = 1_800_000_000 & !STAKE_TIMESTAMP_MASK;
        let script = p2pk(&pk);
        let made = |txs: &[Tx], fees: u64| build(&KOTIA_MAIN, 0x2000_0000, Hash256::ZERO, 2_000_000, time, 0x1d00ffff, &sha256d(&script), 3, 123_456_789, &script, Some((&sk, &pk)), txs, fees);
        let carried = |b: Result<Built, String>| Block::parse_with(&b.unwrap().raw, &KOTIA_MAIN.format).unwrap().txs.len() - 2;
        let (txs, said) = ([some_tx(time, 1)], std::cell::RefCell::new(Vec::new()));
        let say = |s: &str| said.borrow_mut().push(s.to_string());
        let ok = |_: &Built, _: &[Tx], _: u64| Ok(());
        let (b, why) = make_and_check(&txs, 5, made, ok, say);
        assert_eq!((carried(b), why, said.take().len()), (1, None, 0));
        // it cannot be made with them (the signer refuses one), or does not pass with them: without, and it says so
        let signer = |txs: &[Tx], fees: u64| if txs.is_empty() { made(txs, fees) } else { Err("signer: refused".to_string()) };
        let (b, why) = make_and_check(&txs, 5, signer, ok, say);
        assert_eq!((carried(b), why, said.take()), (0, None, vec!["signer: refused; built again without transactions".to_string()]));
        let index = |_: &Built, txs: &[Tx], _: u64| if txs.is_empty() { Ok(()) } else { Err("index: refused".to_string()) };
        let (b, why) = make_and_check(&txs, 5, made, index, say);
        assert_eq!((carried(b), why, said.take().len()), (0, None, 1));
        // what fails without transactions too is not sent
        let (b, why) = make_and_check(&txs, 5, made, |_: &Built, _: &[Tx], _: u64| Err("no".to_string()), say);
        assert_eq!((carried(b), why), (0, Some("no".to_string())));
        let (b, why) = make_and_check(&[], 0, |_: &[Tx], _: u64| Err("no signer".to_string()), ok, say);
        assert!(b.is_err() && why.is_some());
    }

    #[test]
    fn modes_from_conf() {
        assert_eq!(Mode::from_conf(None).unwrap(), None);
        assert_eq!(Mode::from_conf(Some("live")).unwrap(), Some(Mode::Live));
        assert!(Mode::from_conf(Some("yes")).is_err());
    }
}
