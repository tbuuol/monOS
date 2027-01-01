//! The Kotia module's index run: the UTXO set grouped by address (as the Litecoin module's), the stake modifier of
//! every block, and Kotia's rules from stage Live on.
//!
//! One RocksDB database per chain (`<chain dir>/index.rocks`), its own, written only by this module:
//!
//!   out   outpoint (36)  -> owner (33) | value u64 BE | height u32 BE | tx time u32 BE | flags (1: coinbase/coinstake)
//!                           [| script: ONLY for an owner of kind OTHER, whose script cannot be told from the owner]
//!   addr  owner (33) | outpoint (36) | value u64 BE | height u32 BE -> nothing  (an owner's UTXOs together)      
//!   pos   height u32 BE  -> stake modifier after the block (32) | 1 if staked else 0      (every block: the staker and
//!                           the difficulty rule read back from here)
//!   ids   height u32 BE  -> block id (32)      the last UNDO_KEEP blocks: tells a reorg
//!   undo  height u32 BE  -> what the block spent and made, to take it back (the last UNDO_KEEP blocks)
//!   amounts height u32 BE -> the amounts of the coins the block spent, in input order, VARINT(CompressAmount) each
//!                           (EVERY block, kept for ever, as Core keeps its rev files; user 2026-12-13: on all chains)
//!   meta  "indexed"      -> the highest block the index holds; "utxos" -> how many coins `out` holds (u64 BE);
//!         "amounts"      -> set when the index was made with `amounts` from block 0 (an older one needs a rebuild)
//!
//! Kotia's own (as chaind-old and Kotia Core): a coin carries the time of its transaction (the kernel of a stake
//! needs it); outputs of a coinstake mature as a coinbase's; an empty output (value 0, no script: the first output of
//! every coinstake and the coinbase of a staked block) never enters the set (CTxOut::IsUnspendable).
//! Kotia's rules are checked for every block above the height at which the chain went Live: its own (`kotia.rs`: work or
//! stake, signature, difficulty, time stamps), the coin and block rules (`chaind_core::consensus` with `kotia::rules`)
//! and the scripts. The modifier is carried for every block.

use crate::kotia::{Kernel, PosState, Seen};
use crate::owner::{owner_of, script_of_owner, Owner, OTHER, OWNER_LEN};
use arcade_chain::{Block, Hash256, Tx};
use chaind_core::consensus::{self, Spent};
use chaind_core::mempool::{Coin, CoinSource};
use chaind_core::ChainView;
use chaind_core::kv::{self, Env, RoTxn, RwTxn, Table};
use std::path::Path;
use std::time::{Duration, Instant};

/// What a block spent is kept this far back: for a reorg, and for the wallet's listtransactions (chaind-old kept it
/// for every block; Kotia's records are small: a few hundred bytes a block)
pub const UNDO_KEEP: u32 = crate::wallet::HISTORY_BLOCKS;
/// Blocks in one write transaction, and the longest one runs.
const BATCH_BLOCKS: u32 = 2000;
const BATCH_TIME: Duration = Duration::from_secs(5);
/// What a batch holds from the pool while it works.
const LEASE: u64 = 32 << 20;

/// the fixed part of an `out` record
const OUT_LEN: usize = OWNER_LEN + 8 + 4 + 4 + 1;
const ADDR_LEN: usize = 36 + 8 + 4;
const COINBASE: u8 = 1;
const POS_LEN: usize = 33;

pub type OutPoint = [u8; 36];

pub struct Index {
    pub env: Env,
    meta: Table,
    out: Table,
    addr: Table,
    pos: Table,
    ids: Table,
    undo: Table,
    amounts: Table,
}

pub fn outpoint(txid: &[u8; 32], vout: u32) -> OutPoint {
    let mut k = [0u8; 36];
    k[..32].copy_from_slice(txid);
    k[32..].copy_from_slice(&vout.to_be_bytes());
    k
}

/// An `out` record, read.
struct Rec {
    owner: Owner,
    value: u64,
    height: u32,
    time: u32,
    flags: u8,
    /// only for an owner of kind OTHER
    script: Vec<u8>,
}

impl Rec {
    fn encode(&self) -> Vec<u8> {
        let mut r = Vec::with_capacity(OUT_LEN + self.script.len());
        r.extend_from_slice(&self.owner);
        r.extend(self.value.to_be_bytes());
        r.extend(self.height.to_be_bytes());
        r.extend(self.time.to_be_bytes());
        r.push(self.flags);
        if self.owner[0] == OTHER {
            r.extend_from_slice(&self.script);
        }
        r
    }

    fn decode(b: &[u8]) -> Option<Rec> {
        if b.len() < OUT_LEN {
            return None;
        }
        let o = OWNER_LEN;
        Some(Rec {
            owner: b[..o].try_into().ok()?,
            value: u64::from_be_bytes(b[o..o + 8].try_into().ok()?),
            height: u32::from_be_bytes(b[o + 8..o + 12].try_into().ok()?),
            time: u32::from_be_bytes(b[o + 12..o + 16].try_into().ok()?),
            flags: b[OUT_LEN - 1],
            script: b[OUT_LEN..].to_vec(),
        })
    }

    /// The coin it stands for, with its script (made again from the owner, or the one stored for OTHER).
    fn coin(&self) -> Option<Coin> {
        let script = if self.owner[0] == OTHER { self.script.clone() } else { script_of_owner(&self.owner)? };
        Some(Coin { value: self.value, height: self.height, coinbase: self.flags & COINBASE != 0, pegout: false, script })
    }
}

fn addr_key(owner: &Owner, val: &[u8; ADDR_LEN]) -> [u8; OWNER_LEN + ADDR_LEN] {
    let mut k = [0u8; OWNER_LEN + ADDR_LEN];
    k[..OWNER_LEN].copy_from_slice(owner);
    k[OWNER_LEN..].copy_from_slice(val);
    k
}

fn addr_val(op: &OutPoint, value: u64, height: u32) -> [u8; ADDR_LEN] {
    let mut v = [0u8; ADDR_LEN];
    v[..36].copy_from_slice(op);
    v[36..44].copy_from_slice(&value.to_be_bytes());
    v[44..].copy_from_slice(&height.to_be_bytes());
    v
}

/// As Kotia Core (CTxOut::IsUnspendable): an OP_RETURN output, and an empty one (value 0, no script), never become
/// coins. (OP_RETURN: `owner_of` gives no owner.)
fn unspendable(value: u64, script: &[u8]) -> bool {
    value == 0 && script.is_empty()
}

/// A spent coin with the time of its transaction (the kernel of a stake needs it).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpentCoin {
    pub coin: Coin,
    pub time: u32,
}

/// What a block changed, to take it back.
#[derive(Default)]
pub struct Undo {
    /// outpoint, out record (as stored): spent by the block
    spent: Vec<(OutPoint, Vec<u8>)>,
    /// outpoint, owner, value: made by the block
    made: Vec<(OutPoint, Owner, u64)>,
}

impl Undo {
    fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(8 + self.spent.len() * (40 + OUT_LEN) + self.made.len() * (36 + OWNER_LEN + 8));
        v.extend((self.spent.len() as u32).to_be_bytes());
        v.extend((self.made.len() as u32).to_be_bytes());
        for (op, r) in &self.spent {
            v.extend(op);
            v.extend((r.len() as u32).to_be_bytes());
            v.extend(r);
        }
        for (op, o, val) in &self.made {
            v.extend(op);
            v.extend(o);
            v.extend(val.to_be_bytes());
        }
        v
    }

    fn decode(b: &[u8]) -> Option<Undo> {
        let ns = u32::from_be_bytes(b.get(..4)?.try_into().ok()?) as usize;
        let nm = u32::from_be_bytes(b.get(4..8)?.try_into().ok()?) as usize;
        let mut p = 8;
        let mut u = Undo::default();
        for _ in 0..ns {
            let op: OutPoint = b.get(p..p + 36)?.try_into().ok()?;
            let n = u32::from_be_bytes(b.get(p + 36..p + 40)?.try_into().ok()?) as usize;
            u.spent.push((op, b.get(p + 40..p + 40 + n)?.to_vec()));
            p += 40 + n;
        }
        for _ in 0..nm {
            let op: OutPoint = b.get(p..p + 36)?.try_into().ok()?;
            let o: Owner = b.get(p + 36..p + 36 + OWNER_LEN)?.try_into().ok()?;
            let val = u64::from_be_bytes(b.get(p + 36 + OWNER_LEN..p + 36 + OWNER_LEN + 8)?.try_into().ok()?);
            u.made.push((op, o, val));
            p += 36 + OWNER_LEN + 8;
        }
        Some(u)
    }
}

impl Index {
    pub fn open(dir: &Path) -> Result<Index, String> {
        let path = dir.join("index.rocks");
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let env = Env::open(&path).map_err(|e| e.to_string())?;
        let mut w = env.write_txn().map_err(|e| e.to_string())?;
        let e = |x: kv::Error| x.to_string();
        let meta = env.create_table(&mut w, "meta").map_err(e)?;
        let out = env.create_table(&mut w, "out").map_err(e)?;
        let addr = env.create_table(&mut w, "addr").map_err(e)?;
        let pos = env.create_table(&mut w, "pos").map_err(e)?;
        let ids = env.create_table(&mut w, "ids").map_err(e)?;
        let undo = env.create_table(&mut w, "undo").map_err(e)?;
        let amounts = env.create_table(&mut w, "amounts").map_err(e)?;
        // the amount log from block 0 (user 2026-12-13): an index made before it has none and needs a rebuild
        if meta.get(&w, b"amounts").map_err(e)?.is_none() {
            let indexed = meta.get(&w, b"indexed").map_err(e)?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes).unwrap_or(0);
            if indexed > 0 {
                return Err(format!("the index holds blocks up to {indexed} without the amount log; it needs a rebuild (move {} aside)", path.display()));
            }
            meta.put(&mut w, b"amounts", &[1]).map_err(e)?;
        }
        w.commit().map_err(|x| x.to_string())?;
        Ok(Index { env, meta, out, addr, pos, ids, undo, amounts })
    }

    pub fn indexed(&self) -> u32 {
        let Ok(r) = self.env.read_txn() else { return 0 };
        self.meta.get(&r, b"indexed").ok().flatten().and_then(|v| v.try_into().ok()).map(u32::from_be_bytes).unwrap_or(0)
    }

    /// How many UTXOs the index holds (kept as a number: no scan).
    pub fn utxo_count(&self) -> u64 {
        let Ok(r) = self.env.read_txn() else { return 0 };
        self.utxos(&r)
    }

    fn utxos(&self, r: &RoTxn) -> u64 {
        self.meta.get(r, b"utxos").ok().flatten().and_then(|v| v.try_into().ok()).map(u64::from_be_bytes).unwrap_or(0)
    }

    /// The count of UTXOs moves with the coins, in the same transaction
    fn count_utxos(&self, w: &mut RwTxn, made: usize, spent: usize) -> Result<(), String> {
        let n = (self.utxos(w) + made as u64).checked_sub(spent as u64).ok_or("the count of UTXOs went below zero")?;
        self.meta.put(w, b"utxos", &n.to_be_bytes()).map_err(|e| e.to_string())
    }

    /// The UTXOs of an owner: (outpoint, value, height, coinbase), read in one transaction (a consistent picture).
    pub fn utxos_of(&self, owner: &Owner) -> Vec<(OutPoint, u64, u32, bool)> {
        let Ok(r) = self.env.read_txn() else { return vec![] };
        let Ok(it) = self.addr.prefix_iter(&r, &owner[..]) else { return vec![] };
        it.flatten()
            .filter_map(|(k, _)| {
                let v = k.get(OWNER_LEN..)?;
                let op: OutPoint = v.get(..36)?.try_into().ok()?;
                let value = u64::from_be_bytes(v.get(36..44)?.try_into().ok()?);
                let height = u32::from_be_bytes(v.get(44..48)?.try_into().ok()?);
                let coinbase = self.out.get(&r, &op[..]).ok().flatten().and_then(|rec| rec.get(OUT_LEN - 1).copied()).is_some_and(|f| f & COINBASE != 0);
                Some((op, value, height, coinbase))
            })
            .collect()
    }

    /// The UTXOs of an owner with their transactions' times: (outpoint, value, height, tx time). For the staker.
    pub fn coins_of(&self, owner: &Owner) -> Vec<(OutPoint, u64, u32, u32)> {
        let Ok(r) = self.env.read_txn() else { return vec![] };
        let Ok(it) = self.addr.prefix_iter(&r, &owner[..]) else { return vec![] };
        it.flatten()
            .filter_map(|(k, _)| {
                let v = k.get(OWNER_LEN..)?;
                let op: OutPoint = v.get(..36)?.try_into().ok()?;
                let rec = Rec::decode(&self.out.get(&r, &op[..]).ok()??)?;
                Some((op, rec.value, rec.height, rec.time))
            })
            .collect()
    }

    /// A confirmed coin, with its script.
    pub fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
        let r = self.env.read_txn().ok()?;
        Rec::decode(&self.out.get(&r, &outpoint(&txid.0, vout)[..]).ok()??)?.coin()
    }

    /// The time of the transaction that made a confirmed coin (Kotia's tx time; the staker checks a mempool
    /// transaction is not older than its inputs, bad-txns-time-earlier-than-input).
    pub fn coin_time(&self, txid: &Hash256, vout: u32) -> Option<u32> {
        let r = self.env.read_txn().ok()?;
        Some(Rec::decode(&self.out.get(&r, &outpoint(&txid.0, vout)[..]).ok()??)?.time)
    }

    /// Block `b` at `height` on top of `state`, checked as the index checks every block when it connects it (coins,
    /// coin and block rules, scripts, Kotia's rules), in a write transaction that is never committed: nothing is
    /// written. For the staker before a block with transactions leaves (user 2026-12-19).
    pub fn try_block(&self, view: &ChainView, b: &Block, height: u32, state: &PosState) -> Result<(), String> {
        let rules = crate::kotia::rules();
        let mut st = state.clone();
        let mut w = self.env.write_txn().map_err(|e| e.to_string())?;
        let r = index_block(self, &mut w, view.params, &rules, b, height, &mut st, true, &|x| mtp(view, x));
        drop(w);
        r
    }

    /// Every UTXO: (outpoint, value, height, tx time, coinbase/coinstake). For comparing with another node's set.
    pub fn each_utxo(&self, mut f: impl FnMut(&OutPoint, u64, u32, u32, bool)) -> Result<(), String> {
        let r = self.env.read_txn().map_err(|e| e.to_string())?;
        for kv in self.out.iter(&r).map_err(|e| e.to_string())? {
            let (k, v) = kv.map_err(|e| e.to_string())?;
            let op: OutPoint = k.try_into().map_err(|_| "bad out key")?;
            let rec = Rec::decode(&v).ok_or("bad out record")?;
            f(&op, rec.value, rec.height, rec.time, rec.flags & COINBASE != 0);
        }
        Ok(())
    }

    /// One transaction: its inputs leave the set, its outputs enter it. Returns the coins it spent, in input order
    /// (empty for a coinbase), with their transactions' times.
    pub fn apply_tx(&self, w: &mut RwTxn, tx: &Tx, height: u32, undo: &mut Undo) -> Result<Vec<SpentCoin>, String> {
        let coinbase = tx.is_coinbase();
        let mut spent = Vec::new();
        let (made_before, mut replaced) = (undo.made.len(), 0);
        if !coinbase {
            for i in &tx.inputs {
                let op = outpoint(&i.prevout.txid.0, i.prevout.vout);
                let raw = match self.out.get(w, &op[..]).map_err(|e| e.to_string())? {
                    Some(r) => r,
                    None => return Err(format!("tx {}: input {}:{} is not in the set (bad-txns-inputs-missingorspent)", tx.txid.to_hex(), i.prevout.txid.to_hex(), i.prevout.vout)),
                };
                let rec = Rec::decode(&raw).ok_or("out record unreadable")?;
                spent.push(SpentCoin { coin: rec.coin().ok_or("out record: no script for its owner")?, time: rec.time });
                self.out.delete(w, &op[..]).map_err(|e| e.to_string())?;
                self.addr.delete(w, &addr_key(&rec.owner, &addr_val(&op, rec.value, rec.height))).map_err(|e| e.to_string())?;
                undo.spent.push((op, raw));
            }
        }
        // a coinstake's outputs mature as a coinbase's
        let flags = if coinbase || tx.is_coinstake() { COINBASE } else { 0 };
        let time = tx.time.unwrap_or(0);
        for (n, o) in tx.outputs.iter().enumerate() {
            if unspendable(o.value, &o.script_pubkey) {
                continue;
            }
            if let Some(owner) = owner_of(&o.script_pubkey) {
                let op = outpoint(&tx.txid.0, n as u32);
                let rec = Rec { owner, value: o.value, height, time, flags, script: o.script_pubkey.clone() };
                if coinbase && self.out.get(w, &op[..]).map_err(|e| e.to_string())?.is_some() {
                    replaced += 1;
                }
                self.out.put(w, &op[..], &rec.encode()).map_err(|e| e.to_string())?;
                self.addr.put(w, &addr_key(&owner, &addr_val(&op, o.value, height)), &[]).map_err(|e| e.to_string())?;
                undo.made.push((op, owner, o.value));
            }
        }
        self.count_utxos(w, undo.made.len() - made_before, spent.len() + replaced)?;
        Ok(spent)
    }

    /// One block's coins: its transactions in order (an output may be spent later in the same block). Returns the
    /// coins each transaction spent.
    pub fn apply_block(&self, w: &mut RwTxn, b: &Block, height: u32) -> Result<Vec<Vec<SpentCoin>>, String> {
        let mut undo = Undo::default();
        let mut spent = Vec::with_capacity(b.txs.len());
        for tx in &b.txs {
            spent.push(self.apply_tx(w, tx, height, &mut undo)?);
        }
        self.ids.put(w, &height.to_be_bytes(), &b.id.0).map_err(|e| e.to_string())?;
        self.undo.put(w, &height.to_be_bytes(), &undo.encode()).map_err(|e| e.to_string())?;
        // the amounts the block spent, for ever (Core's rev files, only the amounts)
        let log = chaind_core::coreenc::put_amounts(spent.iter().flatten().map(|c| c.coin.value));
        self.amounts.put(w, &height.to_be_bytes(), &log).map_err(|e| e.to_string())?;
        if height > UNDO_KEEP {
            let old = (height - UNDO_KEEP).to_be_bytes();
            let _ = self.ids.delete(w, &old);
            let _ = self.undo.delete(w, &old);
        }
        Ok(spent)
    }

    /// The stake modifier after block `height`, and whether it was staked.
    pub fn put_pos(&self, w: &mut RwTxn, height: u32, modifier: &Hash256, staked: bool) -> Result<(), String> {
        let mut v = [0u8; POS_LEN];
        v[..32].copy_from_slice(&modifier.0);
        v[32] = staked as u8;
        self.pos.put(w, &height.to_be_bytes(), &v).map_err(|e| e.to_string())
    }

    fn pos_in(&self, r: &RoTxn, height: u32) -> Option<(Hash256, bool)> {
        let v = self.pos.get(r, &height.to_be_bytes()[..]).ok()??;
        (v.len() == POS_LEN).then(|| (Hash256(v[..32].try_into().unwrap()), v[32] == 1))
    }

    /// The stake modifier after block `height`, and whether it was staked (for the staker and for comparing).
    pub fn pos_at(&self, height: u32) -> Option<(Hash256, bool)> {
        let r = self.env.read_txn().ok()?;
        self.pos_in(&r, height)
    }

    /// What block `height` spent: (outpoint, (value, script)), from its undo record (the last UNDO_KEEP blocks).
    pub fn spent_in(&self, height: u32) -> Option<Vec<(OutPoint, (u64, Vec<u8>))>> {
        let r = self.env.read_txn().ok()?;
        let u = Undo::decode(&self.undo.get(&r, &height.to_be_bytes()[..]).ok()??)?;
        u.spent.iter().map(|(op, raw)| {
            let c = Rec::decode(raw)?.coin()?;
            Some((*op, (c.value, c.script)))
        }).collect()
    }

    /// A coin block `height` spent, as it was: (value, script, height, tx time). From the block's undo record (the
    /// last UNDO_KEEP blocks).
    pub fn spent_coin(&self, height: u32, op: &OutPoint) -> Option<(u64, Vec<u8>, u32, u32)> {
        let r = self.env.read_txn().ok()?;
        let u = Undo::decode(&self.undo.get(&r, &height.to_be_bytes()[..]).ok()??)?;
        let (_, raw) = u.spent.iter().find(|(o, _)| o == op)?;
        let rec = Rec::decode(raw)?;
        let c = rec.coin()?;
        Some((c.value, c.script, rec.height, rec.time))
    }

    /// Take the block at `height` back (a reorg).
    pub fn unapply_block(&self, w: &mut RwTxn, height: u32) -> Result<(), String> {
        let key = height.to_be_bytes();
        let rec = self.undo.get(w, &key[..]).map_err(|e| e.to_string())?.ok_or_else(|| format!("no undo record for block {height} (a reorg deeper than {UNDO_KEEP}: index again)"))?;
        let u = Undo::decode(&rec).ok_or("undo record unreadable")?;
        self.count_utxos(w, u.spent.len(), u.made.len())?;
        // the spent coins back first, then the block's own away: a coin the block made and spent again is in both
        // lists and must end up gone (as Core's DisconnectBlock; the other way round it came back as a coin that
        // does not exist, tBTC reorgs 2026-12-13)
        for (op, raw) in u.spent.iter().rev() {
            let r = Rec::decode(raw).ok_or("undo: out record unreadable")?;
            self.out.put(w, &op[..], &raw[..]).map_err(|e| e.to_string())?;
            self.addr.put(w, &addr_key(&r.owner, &addr_val(op, r.value, r.height)), &[]).map_err(|e| e.to_string())?;
        }
        for (op, owner, value) in u.made.iter().rev() {
            self.out.delete(w, &op[..]).map_err(|e| e.to_string())?;
            self.addr.delete(w, &addr_key(&owner, &addr_val(op, *value, height))).map_err(|e| e.to_string())?;
        }
        self.ids.delete(w, &key[..]).map_err(|e| e.to_string())?;
        self.undo.delete(w, &key[..]).map_err(|e| e.to_string())?;
        self.pos.delete(w, &key[..]).map_err(|e| e.to_string())?;
        self.amounts.delete(w, &key[..]).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn set_indexed(&self, w: &mut RwTxn, h: u32) -> Result<(), String> {
        self.meta.put(w, b"indexed", &h.to_be_bytes()).map_err(|e| e.to_string())
    }

    fn id_at(&self, h: u32) -> Option<[u8; 32]> {
        let r = self.env.read_txn().ok()?;
        self.ids.get(&r, &h.to_be_bytes()[..]).ok().flatten().and_then(|v| v.try_into().ok())
    }

    /// The Kotia state on top of block `tip`: modifier and kinds from `pos`, bits and times from the headers.
    pub fn pos_state(&self, tip: u32, header: impl Fn(u32) -> Option<arcade_chain::Header>) -> Option<PosState> {
        let r = self.env.read_txn().ok()?;
        PosState::load(tip, |h| {
            let (m, staked) = self.pos_in(&r, h)?;
            let hd = header(h)?;
            Some((m, staked, Seen { bits: hd.bits, time: hd.time }))
        })
    }
}

/// The index as the core's mempool asks it: the confirmed coins and the height they are at.
pub struct Coins(pub std::sync::Arc<Index>);

impl CoinSource for Coins {
    fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
        self.0.coin(txid, vout)
    }
    fn height(&self) -> u32 {
        self.0.indexed()
    }
}

/// The median time past at a height (its time and the 10 before it), from the headers.
fn mtp(view: &ChainView, h: u32) -> Option<u32> {
    let mut t: Vec<u32> = (0..11u32).take_while(|i| *i <= h).map(|i| view.header(h - i).map(|x| x.time)).collect::<Option<_>>()?;
    t.sort_unstable();
    t.get(t.len() / 2).copied()
}

/// Kotia Core CheckInputs: no transaction is older than a coin it spends, coinstakes too
/// (bad-txns-time-earlier-than-input).
fn not_older_than_inputs(txs: &[Tx], coins: &[Vec<SpentCoin>]) -> Result<(), String> {
    for (tx, spent) in txs.iter().zip(coins) {
        let t = tx.time.unwrap_or(0);
        if let Some(c) = spent.iter().find(|c| c.time > t) {
            return Err(format!("tx {}: time {t} before its input's {} (bad-txns-time-earlier-than-input)", tx.txid.to_hex(), c.time));
        }
    }
    Ok(())
}

/// The rules of a block that need the coins it spends (`coins[i]` for transaction i, in input order): transaction times,
/// the coin and block rules (`rules`: [`crate::kotia::rules`]), what the block may make in all, and every script.
fn check_coins(rules: &arcade_chain::params::ChainParams, b: &Block, height: u32, coins: &[Vec<SpentCoin>], mtp: &dyn Fn(u32) -> Option<u32>) -> Result<(), String> {
    not_older_than_inputs(&b.txs, coins)?;
    let spent: Vec<Vec<Spent>> = coins
        .iter()
        .map(|v| v.iter().map(|c| Spent { value: c.coin.value, script: &c.coin.script, height: c.coin.height, coinbase: c.coin.coinbase, pegout: false }).collect())
        .collect();
    let broke = |e: consensus::Broken| format!("tx {}: {}", e.tx.to_hex(), e.why);
    consensus::check(rules, b, height, &spent, None, mtp).map_err(broke)?;
    crate::kotia::no_more_than_the_reward(b, spent.iter().flatten().map(|s| s.value as u128).sum(), height)?;
    // a transaction's signatures cover its time, which `check` does not hand to the verifier
    let flags = crate::kotia::script_flags(b.header.time, height);
    for (tx, sp) in b.txs.iter().zip(&spent).skip(1) {
        consensus::tx_scripts(rules, tx, sp, height, flags).map_err(broke)?;
    }
    Ok(())
}

/// One block on top of `state`: its coins, and when `full` every rule of Kotia; the state moves on and the modifier is
/// written. Used by the index run and by the replay of stored blocks.
pub fn index_block(idx: &Index, w: &mut RwTxn, view_params: &'static arcade_chain::params::ChainParams, rules: &arcade_chain::params::ChainParams, b: &Block, height: u32, state: &mut PosState, full: bool, mtp: &dyn Fn(u32) -> Option<u32>) -> Result<(), String> {
    index_block_why(idx, w, view_params, rules, b, height, state, full, mtp).map_err(|e| e.why)
}

/// Why a block did not go into the index. Security fix 2026-12-20 (B-01): `rule` = the block breaks Kotia's rules
/// (kernel, signature, bits, inputs' times, the transaction rules): the core may drop its branch. Not for what the
/// store says (a coin not found, a write that failed): that may be our own fault, and the branch stays.
pub struct BlockFail {
    pub rule: bool,
    pub why: String,
}

pub fn index_block_why(idx: &Index, w: &mut RwTxn, view_params: &'static arcade_chain::params::ChainParams, rules: &arcade_chain::params::ChainParams, b: &Block, height: u32, state: &mut PosState, full: bool, mtp: &dyn Fn(u32) -> Option<u32>) -> Result<(), BlockFail> {
    let store = |why: String| BlockFail { rule: false, why };
    let rule = |why: String| BlockFail { rule: true, why };
    let coins = idx.apply_block(w, b, height).map_err(store)?;
    if full {
        // Kotia's rules before the state moves (the kernel is the coin the coinstake's first input spent)
        let kernel = if b.is_proof_of_stake() {
            coins.get(1).and_then(|c| c.first()).map(|k| Kernel { value: k.coin.value, height: k.coin.height, tx_time: k.time })
        } else {
            None
        };
        // the parent's median time past decides whether Scrypt is back (only asked above the last PoW height)
        let reactivated = height > crate::kotia::LAST_POW_BLOCK
            && crate::kotia::scrypt_reactivated(height, mtp(height - 1).ok_or_else(|| store(format!("no median time past at {}", height - 1)))?);
        state.check(view_params, b, height, kernel, reactivated).map_err(rule)?;
        check_coins(rules, b, height, &coins, mtp).map_err(rule)?;
    }
    let staked = state.step(b);
    idx.put_pos(w, height, &state.modifier, staked).map_err(store)
}

/// The index thread: follows what the core has stored, from stage Live on. Ends when the chain stops.
pub fn run(view: ChainView, idx: std::sync::Arc<Index>) {
    let say = |s: &str| chaind_core::log::log(&view.chain, &format!("index: {s}"));
    // the coin and block rules a block is checked against when it is connected
    let rules = crate::kotia::rules();
    let mut last_say = Instant::now();
    let mut state: Option<PosState> = None;
    // a reorg's transactions back into the mempool (Core's MaybeUpdateMempoolForReorg)
    let mut rp = chaind_core::reorgpool::ReorgPool::new();
    say(&format!("starts at block {}", idx.indexed()));
    // what is on disk counts from the start (else a chain catching up showed 0 until its first write)
    view.set_indexed(idx.indexed());
    while !view.stopping() {
        // a reorg: the blocks we hold above the fork are of the old branch
        let mut indexed = idx.indexed();
        let mut fork = indexed;
        while fork > 0 && idx.id_at(fork).is_some_and(|id| view.id_at(fork).map(|x| x.0) != Some(id)) {
            fork -= 1;
        }
        if fork < indexed {
            say(&format!("reorg: taking back blocks {}..{indexed}", fork + 1));
            let r = (|| {
                let mut w = idx.env.write_txn().map_err(|e| e.to_string())?;
                for h in (fork + 1..=indexed).rev() {
                    idx.unapply_block(&mut w, h)?;
                }
                idx.set_indexed(&mut w, fork)?;
                w.commit().map_err(|e| e.to_string())
            })();
            if let Err(e) = r {
                say(&format!("cannot take the blocks back: {e}; waiting a minute"));
                view.wait_for_blocks(Duration::from_secs(60));
                continue;
            }
            indexed = fork;
            state = None;
            view.set_indexed(indexed);
            // what the mempool took was checked against the old branch: it waits with the old blocks' transactions
            // for the new tip and is checked again there
            let n = rp.taken_back(fork, &|off, len| view.store.block_at(off, len), view.params, true, &mut view.mempool.lock().unwrap());
            say(&format!("mempool: {n} transactions of the blocks taken back wait for the new tip"));
        }
        // Init (headers, then blocks) comes first: the index waits for the flag Live
        if !view.is_live() {
            view.set_busy(false);
            view.wait_for_blocks(Duration::from_secs(5));
            continue;
        }
        let stored = view.stored();
        if indexed >= stored {
            // at the tip after a start or a reorg: what comes back goes through the mempool's checks again (not announced)
            if indexed >= view.htip() && chaind_core::reorgpool::bring_back(&view, &Coins(idx.clone())) {
                continue;
            }
            view.set_busy(false);
            view.set_indexed(indexed);
            view.wait_for_blocks(Duration::from_secs(2));
            continue;
        }
        // the Kotia state on top of what is indexed (read back once, then carried along)
        if state.is_none() {
            state = idx.pos_state(indexed, |h| view.header(h));
            if state.is_none() {
                say(&format!("no stake modifier for block {indexed}: index again from 0"));
                view.wait_for_blocks(Duration::from_secs(60));
                continue;
            }
        }
        view.set_busy(true);
        // a working set from the process' pool: waits if other chains hold it
        if !view.mem.take(&view.chain, LEASE, Duration::from_secs(10)) {
            continue;
        }
        let live_at = view.live_at();
        let t0 = Instant::now();
        let mut confirmed: Vec<Block> = Vec::new();
        let mut st = state.clone().unwrap();
        // security fix 2026-12-20 (B-01): the block that broke Kotia's rules, for the core (it drops its branch)
        let mut broke: Option<u32> = None;
        let result = (|| -> Result<u32, String> {
            let mut w = idx.env.write_txn().map_err(|e| e.to_string())?;
            let mut h = indexed;
            let mut n = 0;
            while h < stored && n < BATCH_BLOCKS && t0.elapsed() < BATCH_TIME && !view.stopping() {
                let next = h + 1;
                let Some(raw) = view.block(next) else { break };
                let b = Block::parse_with(&raw, &view.params.format).map_err(|e| format!("block {next} on disk does not parse: {e}"))?;
                index_block_why(&idx, &mut w, view.params, &rules, &b, next, &mut st, next > live_at, &|x| mtp(&view, x))
                    .map_err(|e| {
                        if e.rule {
                            broke = Some(next);
                        }
                        format!("block {next} breaks the rules: {}", e.why)
                    })?;
                if next > live_at {
                    confirmed.push(b);
                }
                h = next;
                n += 1;
            }
            idx.set_indexed(&mut w, h)?;
            w.commit().map_err(|e| e.to_string())?;
            Ok(h)
        })();
        view.mem.give_back(&view.chain, LEASE);
        match result {
            Ok(h) => {
                state = Some(st);
                view.set_indexed(h);
                // what the new blocks confirm leaves the mempool, and what spends the same coins
                if !confirmed.is_empty() {
                    let mut mp = view.mempool.lock().unwrap();
                    for b in &confirmed {
                        mp.block_connected(&b.txs);
                    }
                    // where they lie, for a reorg (the confirmed ones are the last of the batch)
                    for x in h + 1 - confirmed.len() as u32..=h {
                        rp.took(x, view.store.block_pos(x));
                    }
                }
                if last_say.elapsed() > Duration::from_secs(30) {
                    let u = idx.utxo_count();
                    say(&format!("block {h} of {stored} on disk: {u} UTXOs"));
                    last_say = Instant::now();
                }
            }
            Err(e) => {
                // the state stays as it was before the batch (the batch was not written)
                say(&format!("stopped at block {}: {e}; trying again in a minute", indexed + 1));
                if let Some(h) = broke {
                    view.block_unusable(h, &e);
                }
                view.wait_for_blocks(Duration::from_secs(60));
            }
        }
    }
    say("stopped");
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn p2pkh(b: u8) -> Vec<u8> {
        let mut s = vec![0x76, 0xa9, 20];
        s.extend([b; 20]);
        s.extend([0x88, 0xac]);
        s
    }

    /// A Kotia transaction (PPCoin layout: version, nTime, inputs, outputs, lock time), parsed back so its txid is real.
    fn tx(time: u32, inputs: &[(Hash256, u32)], outputs: &[(u64, Vec<u8>)]) -> Tx {
        let mut v = 1i32.to_le_bytes().to_vec();
        v.extend(time.to_le_bytes());
        v.push(inputs.len() as u8);
        for (t, n) in inputs {
            v.extend(t.0);
            v.extend(n.to_le_bytes());
            v.push(0);
            v.extend(0xffff_ffffu32.to_le_bytes());
        }
        v.push(outputs.len() as u8);
        for (val, s) in outputs {
            v.extend(val.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend(0u32.to_le_bytes());
        Tx::parse_with(&v, &arcade_chain::params::KOTIA_MAIN.format).unwrap()
    }

    fn open_tmp(n: &str) -> (Index, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("chaind-kot-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        (Index::open(&d).unwrap(), d)
    }

    fn apply(i: &Index, t: &Tx, h: u32) -> Vec<SpentCoin> {
        let mut u = Undo::default();
        let mut w = i.env.write_txn().unwrap();
        let s = i.apply_tx(&mut w, t, h, &mut u).unwrap();
        w.commit().unwrap();
        s
    }

    #[test]
    fn a_coin_keeps_its_transaction_time_for_the_kernel() {
        let (i, d) = open_tmp("time");
        let cb = tx(1_600_000_000, &[(Hash256::ZERO, 0xffff_ffff)], &[(50, p2pkh(1))]);
        assert_eq!(cb.time, Some(1_600_000_000));
        apply(&i, &cb, 3);
        let pay = tx(1_600_000_100, &[(cb.txid, 0)], &[(40, p2pkh(2))]);
        let s = apply(&i, &pay, 30);
        assert_eq!(s[0].time, 1_600_000_000);
        assert_eq!((s[0].coin.value, s[0].coin.height, s[0].coin.coinbase), (50, 3, true));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_transaction_older_than_a_coin_it_spends_is_refused() {
        let (i, d) = open_tmp("earlier");
        let cb = tx(1_600_000_000, &[(Hash256::ZERO, 0xffff_ffff)], &[(50, p2pkh(1)), (50, p2pkh(1))]);
        apply(&i, &cb, 3);
        let ok = tx(1_600_000_000, &[(cb.txid, 0)], &[(40, p2pkh(2))]);
        let early = tx(1_599_999_999, &[(cb.txid, 1)], &[(40, p2pkh(2))]);
        let s_ok = apply(&i, &ok, 30);
        not_older_than_inputs(std::slice::from_ref(&ok), &[s_ok]).unwrap();
        let s_early = apply(&i, &early, 30);
        let e = not_older_than_inputs(std::slice::from_ref(&early), &[s_early]).unwrap_err();
        assert!(e.contains("bad-txns-time-earlier-than-input"), "{e}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn empty_outputs_are_not_coins_and_coinstake_outputs_mature_like_a_coinbase() {
        let (i, d) = open_tmp("stake");
        let cb = tx(1, &[(Hash256::ZERO, 0xffff_ffff)], &[(50, p2pkh(1))]);
        apply(&i, &cb, 1);
        // a coinstake: one input, output 0 empty, output 1 the staker's
        let cs = tx(2, &[(cb.txid, 0)], &[(0, vec![]), (70, p2pkh(1))]);
        assert!(cs.is_coinstake());
        apply(&i, &cs, 30);
        assert!(i.coin(&cs.txid, 0).is_none(), "the empty output is no coin");
        let c = i.coin(&cs.txid, 1).unwrap();
        assert!(c.coinbase, "a coinstake's output matures as a coinbase's");
        assert_eq!(i.utxo_count(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn undo_takes_a_block_back_with_its_modifier() {
        let (i, d) = open_tmp("undo");
        let cb = tx(1, &[(Hash256::ZERO, 0xffff_ffff)], &[(50, p2pkh(1))]);
        apply(&i, &cb, 1);
        let pay = tx(2, &[(cb.txid, 0)], &[(50, p2pkh(2))]);
        let mut u = Undo::default();
        let mut w = i.env.write_txn().unwrap();
        i.apply_tx(&mut w, &pay, 2, &mut u).unwrap();
        i.undo.put(&mut w, &2u32.to_be_bytes()[..], &u.encode()).unwrap();
        i.put_pos(&mut w, 2, &Hash256([7; 32]), true).unwrap();
        w.commit().unwrap();
        assert_eq!(i.pos_at(2), Some((Hash256([7; 32]), true)));
        let mut w = i.env.write_txn().unwrap();
        i.unapply_block(&mut w, 2).unwrap();
        w.commit().unwrap();
        assert_eq!(i.coin(&cb.txid, 0).unwrap().value, 50);
        assert!(i.coin(&pay.txid, 0).is_none());
        assert_eq!(i.pos_at(2), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn undo_drops_a_coin_the_block_made_and_spent_again() {
        // tBTC reorgs 2026-12-13 (same code here): such a coin came back after the block was taken back
        let (i, d) = open_tmp("undo-chain");
        let cb = tx(1, &[(Hash256::ZERO, 0xffff_ffff)], &[(50, p2pkh(1))]);
        apply(&i, &cb, 1);
        let pay = tx(2, &[(cb.txid, 0)], &[(50, p2pkh(2))]);
        let on = tx(3, &[(pay.txid, 0)], &[(50, p2pkh(3))]);
        let mut u = Undo::default();
        let mut w = i.env.write_txn().unwrap();
        i.apply_tx(&mut w, &pay, 2, &mut u).unwrap();
        i.apply_tx(&mut w, &on, 2, &mut u).unwrap();
        i.undo.put(&mut w, &2u32.to_be_bytes()[..], &u.encode()).unwrap();
        w.commit().unwrap();
        let mut w = i.env.write_txn().unwrap();
        i.unapply_block(&mut w, 2).unwrap();
        w.commit().unwrap();
        assert_eq!(i.utxo_count(), 1);
        assert!(i.coin(&pay.txid, 0).is_none(), "the coin made and spent in block 2 came back");
        assert!(i.utxos_of(&owner_of(&p2pkh(2)).unwrap()).is_empty(), "its address entry came back");
        assert!(i.utxos_of(&owner_of(&p2pkh(3)).unwrap()).is_empty());
        assert_eq!(i.coin(&cb.txid, 0).unwrap().value, 50);
        let _ = std::fs::remove_dir_all(&d);
    }

    // ---- whole blocks, checked as the index run checks each one above Live ----

    use crate::kotia::{no_more_than_the_reward, rules, LAST_POW_BLOCK, PARAMS, SCRYPT_REACTIVATION_TIME};
    use crate::wallet::p2pk;
    use arcade_chain::hash::{merkle_root, sha256d};
    use arcade_chain::params::KOTIA_MAIN;
    use arcade_chain::Header;
    use k256::ecdsa::signature::hazmat::PrehashSigner;
    use k256::ecdsa::{Signature, SigningKey};
    use std::sync::Arc;

    const H: u32 = LAST_POW_BLOCK + 566_000;
    /// a stake slot before Scrypt is back, and one after
    const T: u32 = 1_798_300_000;
    const T_BACK: u32 = SCRYPT_REACTIVATION_TIME + 3_600 - (SCRYPT_REACTIVATION_TIME + 3_600) % 16;
    const KOT: u64 = 100_000_000;
    /// worth just so much that its kernel hits at the easiest target (all but one hash in a million)
    const KERNEL: u64 = 1 << 20;

    fn key() -> (SigningKey, Vec<u8>) {
        let sk = SigningKey::from_slice(&[0x11; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        (sk, pk)
    }

    fn sign(sk: &SigningKey, digest: &Hash256) -> Vec<u8> {
        let s: Signature = sk.sign_prehash(&digest.0).unwrap();
        s.normalize_s().unwrap_or(s).to_der().as_bytes().to_vec()
    }

    fn encode(version: i32, time: u32, coin: &(Hash256, u32), script_sig: &[u8], sequence: u32, outputs: &[(u64, Vec<u8>)]) -> Vec<u8> {
        let mut v = version.to_le_bytes().to_vec();
        v.extend(time.to_le_bytes());
        v.push(1);
        v.extend(coin.0 .0);
        v.extend(coin.1.to_le_bytes());
        v.push(script_sig.len() as u8);
        v.extend(script_sig);
        v.extend(sequence.to_le_bytes());
        v.push(outputs.len() as u8);
        for (val, s) in outputs {
            v.extend(val.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend(0u32.to_le_bytes());
        v
    }

    /// A signed transaction spending output `vout` of `from` (its script takes a signature, a P2PKH the key too).
    fn spend(sk: &SigningKey, version: i32, time: u32, from: &Tx, vout: u32, sequence: u32, outputs: &[(u64, Vec<u8>)]) -> Tx {
        let (coin, script) = ((from.txid, vout), &from.outputs[vout as usize].script_pubkey);
        let mut pre = encode(version, time, &coin, script, sequence, outputs);
        pre.extend(1u32.to_le_bytes());
        let mut sig = sign(sk, &sha256d(&pre));
        sig.push(1);
        let mut ss = vec![sig.len() as u8];
        ss.extend(&sig);
        if script.first() == Some(&0x76) {
            let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
            ss.push(pk.len() as u8);
            ss.extend(&pk);
        }
        Tx::parse_with(&encode(version, time, &coin, &ss, sequence, outputs), &KOTIA_MAIN.format).unwrap()
    }

    /// An index with a coin to stake (`kernel`:0) and one of 50 KOT to pay with (`money`:0, P2PKH of the same key).
    struct World {
        idx: Arc<Index>,
        dir: std::path::PathBuf,
        kernel: Tx,
        money: Tx,
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn world(name: &str, extra: &[(u64, Vec<u8>)]) -> World {
        let (idx, dir) = open_tmp(name);
        let (_, pk) = key();
        let none = [(Hash256::ZERO, u32::MAX)];
        let kernel = tx(T - 90_000, &none, &[(KERNEL, p2pk(&pk))]);
        let mut outs = vec![(50 * KOT, crate::wallet::p2pkh(&pk))];
        outs.extend_from_slice(extra);
        let money = tx(T - 90_000, &none, &outs);
        apply(&idx, &kernel, H - 700);
        apply(&idx, &money, H - 700);
        World { idx: Arc::new(idx), dir, kernel, money }
    }

    impl World {
        /// A signed staked block at `time` that carries `txs` and takes `over` more than the 20 KOT.
        fn staked(&self, time: u32, txs: &[Tx], over: u64) -> Block {
            let (sk, pk) = key();
            let bits = PosState::genesis().expected_bits(true);
            let b = crate::stake::build(&PARAMS, 0x2000_0000, Hash256([7; 32]), H, time, bits, &self.kernel.txid, 0, KERNEL, &p2pk(&pk), Some((&sk, &pk)), txs, over).unwrap();
            Block::parse_with(&b.raw, &PARAMS.format).unwrap()
        }

        /// The same staked block with coinstake output 1 = `script` (0 KOT) and the coin behind it, the block signed anew.
        fn staked_with_key_in(&self, script: &[u8]) -> Block {
            let (sk, pk) = key();
            let b = self.staked(T, &[], 0);
            let cs = spend(&sk, 1, T, &self.kernel, 0, u32::MAX, &[(0, vec![]), (0, script.to_vec()), (KERNEL + 20 * KOT, p2pk(&pk))]);
            self.block(b.header.version, T, b.header.bits, 0, &[b.txs[0].clone(), cs], true)
        }

        fn block(&self, version: i32, time: u32, bits: u32, nonce: u32, txs: &[Tx], signed: bool) -> Block {
            let ids: Vec<Hash256> = txs.iter().map(|t| t.txid).collect();
            let header = Header { version, prev: Hash256([7; 32]), merkle_root: merkle_root(&ids), time, bits, nonce };
            let mut raw = header.encode().to_vec();
            raw.push(txs.len() as u8);
            txs.iter().for_each(|t| raw.extend_from_slice(&t.raw));
            let sig = if signed { sign(&key().0, &KOTIA_MAIN.block_id(&header)) } else { vec![] };
            raw.push(sig.len() as u8);
            raw.extend(sig);
            Block::parse_with(&raw, &PARAMS.format).unwrap()
        }

        /// A proof-of-work block after Scrypt is back whose coinbase pays `pays`, with `txs`.
        fn mined(&self, pays: u64, txs: &[Tx], nonce: u32) -> Block {
            let mut ss = arcade_chain::sigops::height_push(H);
            ss.push(0);
            let cb = encode(1, T_BACK, &(Hash256::ZERO, u32::MAX), &ss, u32::MAX, &[(pays, p2pkh(9))]);
            let mut all = vec![Tx::parse_with(&cb, &KOTIA_MAIN.format).unwrap()];
            all.extend_from_slice(txs);
            self.block(0x2800_0000, T_BACK, PosState::genesis().expected_bits(false), nonce, &all, false)
        }

        /// The block on top of the index, every rule checked; nothing is kept.
        fn put(&self, b: &Block) -> Result<(), String> {
            let mut w = self.idx.env.write_txn().unwrap();
            let before = b.header.time - 600;
            index_block(&self.idx, &mut w, &PARAMS, &rules(), b, H, &mut PosState::genesis(), true, &|_| Some(before))
        }

        /// Only the rules that need the coins (a proof-of-work block's work left out).
        fn put_coins(&self, b: &Block) -> Result<(), String> {
            let mut w = self.idx.env.write_txn().unwrap();
            let coins = self.idx.apply_block(&mut w, b, H).unwrap();
            check_coins(&rules(), b, H, &coins, &|_| None)
        }

        fn pay(&self, time: u32, to: u64) -> Tx {
            spend(&key().0, 1, time, &self.money, 0, u32::MAX, &[(to, p2pkh(3))])
        }
    }

    fn refused(r: Result<(), String>, why: &str) {
        let e = r.expect_err(&format!("taken, though it breaks {why}"));
        assert!(e.contains(why), "refused for something else: {e}");
    }

    #[test]
    fn a_staked_block_with_a_payment_goes_in() {
        let w = world("ok", &[]);
        w.put(&w.staked(T, &[], 0)).unwrap();
        // the fee goes to the staker
        w.put(&w.staked(T, &[w.pay(T - 5, 50 * KOT - 1_000)], 1_000)).unwrap();
    }

    #[test]
    fn a_payment_needs_its_owners_signature_over_its_time_too() {
        let w = world("sig", &[]);
        let stranger = SigningKey::from_slice(&[0x22; 32]).unwrap();
        let theirs = spend(&stranger, 1, T - 5, &w.money, 0, u32::MAX, &[(49 * KOT, p2pkh(3))]);
        refused(w.put(&w.staked(T, &[theirs], 0)), "script check failed");
        let mut raw = w.pay(T - 5, 49 * KOT).raw;
        raw[4] ^= 1; // another time than the one signed
        refused(w.put(&w.staked(T, &[Tx::parse_with(&raw, &KOTIA_MAIN.format).unwrap()], 0)), "script check failed");
    }

    #[test]
    fn nobody_pays_out_more_than_there_is() {
        let w = world("sum", &[]);
        refused(w.put(&w.staked(T, &[w.pay(T - 5, 50 * KOT + 1)], 0)), "bad-txns-in-belowout");
        // the staker: the 20 KOT and the fees, not a satoshi more
        refused(w.put(&w.staked(T, &[], 1)), "bad-cs-amount");
        refused(w.put(&w.staked(T, &[w.pay(T - 5, 50 * KOT - 1_000)], 1_001)), "bad-cs-amount");
        // the miner: the 100 KOT and the fees
        w.put_coins(&w.mined(100 * KOT, &[], 0)).unwrap();
        w.put_coins(&w.mined(100 * KOT + 1_000, &[w.pay(T - 5, 50 * KOT - 1_000)], 0)).unwrap();
        refused(w.put_coins(&w.mined(100 * KOT + 1, &[], 0)), "bad-cb-amount");
        refused(w.put_coins(&w.mined(100 * KOT + 1_001, &[w.pay(T - 5, 50 * KOT - 1_000)], 0)), "bad-cb-amount");
    }

    #[test]
    fn a_coinstake_is_the_second_transaction_or_none() {
        let w = world("place", &[]);
        let shaped = |to: u64| spend(&key().0, 1, T - 5, &w.money, 0, u32::MAX, &[(0, vec![]), (to, p2pkh(3))]);
        let small = spend(&key().0, 1, T - 5, &w.kernel, 0, u32::MAX, &[(1, p2pkh(3))]);
        for to in [49 * KOT, 51 * KOT, 5_000_000 * KOT] {
            refused(w.put(&w.mined(100 * KOT, &[small.clone(), shaped(to)], 0)), "bad-cs-multiple");
            refused(w.put(&w.staked(T, &[shaped(to)], 0)), "bad-cs-multiple");
        }
        // the sum of the whole block says so on its own
        let spent = (50 * KOT + KERNEL) as u128;
        no_more_than_the_reward(&w.mined(100 * KOT, &[small.clone(), shaped(50 * KOT)], 0), spent, H).unwrap();
        refused(no_more_than_the_reward(&w.mined(100 * KOT, &[small, shaped(50 * KOT + KERNEL)], 0), spent, H), "bad-blk-amount");
    }

    #[test]
    fn a_payment_has_no_empty_output() {
        let w = world("empty", &[]);
        let pay = spend(&key().0, 1, T - 5, &w.money, 0, u32::MAX, &[(50 * KOT, p2pkh(3)), (0, vec![])]);
        refused(w.put(&w.staked(T, &[pay], 0)), "bad-txns-vout-empty");
        // no value or no script alone is fine
        let pay = spend(&key().0, 1, T - 5, &w.money, 0, u32::MAX, &[(0, vec![0x6a]), (50 * KOT, vec![])]);
        w.put(&w.staked(T, &[pay], 0)).unwrap();
    }

    #[test]
    fn the_mempool_takes_a_payment_only_with_its_owners_signature() {
        let w = world("pool", &[]);
        let mut t = w.idx.env.write_txn().unwrap();
        w.idx.set_indexed(&mut t, H - 1).unwrap();
        t.commit().unwrap();
        let p = &crate::kotia::PARAMS;
        let mut mp = chaind_core::mempool::Mempool::new("t", Arc::new(chaind_core::ram::Pool::new(64 << 20)), 10_000);
        let mut take = |raw: &[u8]| mp.accept(p, raw, &Coins(w.idx.clone())).map(|_| ());
        let script = "mandatory-script-verify-flag-failed";
        let out = [(49 * KOT, p2pkh(3))];
        let stranger = SigningKey::from_slice(&[0x22; 32]).unwrap();
        refused(take(&spend(&stranger, 1, T - 5, &w.money, 0, u32::MAX, &out).raw), script);
        refused(take(&encode(1, T - 5, &(w.money.txid, 0), &[], u32::MAX, &out)), script);
        let good = w.pay(T - 5, 49 * KOT).raw;
        let mut later = good.clone();
        later[4] ^= 1; // another time than the one signed
        refused(take(&later), script);
        // a coinstake comes in a block only, and an empty output too
        let with = |outs: &[(u64, Vec<u8>)]| spend(&key().0, 1, T - 5, &w.money, 0, u32::MAX, outs).raw;
        refused(take(&with(&[(0, vec![]), (49 * KOT, p2pkh(3))])), "coinstake");
        refused(take(&with(&[(49 * KOT, p2pkh(3)), (0, vec![])])), "bad-txns-vout-empty");
        take(&good).unwrap();
    }

    // ---- the new kinds of addresses (Kotia Core 28) in whole blocks ----

    use crate::switch::tests::with_start;
    use crate::v28;
    use arcade_chain::hash::hash160;
    use arcade_chain::{TxIn, TxOut};

    /// A payment of the coins `coins` of `money` (output and script each, 10 KOT) to one address, 1 KOT of fee; not signed.
    fn unsigned(w: &World, coins: &[(u32, Vec<u8>)]) -> v28::Spend {
        let input = |vout: u32| TxIn { prevout: arcade_chain::OutPoint { txid: w.money.txid, vout }, script_sig: vec![], sequence: u32::MAX, witness: vec![] };
        v28::Spend {
            tx: Tx {
                version: 2,
                time: Some(T - 5),
                inputs: coins.iter().map(|c| input(c.0)).collect(),
                outputs: vec![TxOut { value: (10 * coins.len() as u64 - 1) * KOT, script_pubkey: p2pkh(3) }],
                lock_time: 0,
                txid: Hash256::ZERO,
                raw: vec![],
                hogex: false,
            },
            coins: coins.iter().map(|c| (10 * KOT, c.1.clone())).collect(),
        }
    }

    /// A world with a coin of each new kind, 10 KOT each: `money`:1 on a `Q...` address, 2 on `qkot1z...`, 3 on `kot1q...`,
    /// 4 on `kot1p...`. With the payment of the first one, and the one of the three that need SegWit.
    fn new_kinds(name: &str) -> (World, v28::Spend, v28::Spend) {
        let key = v28::Key::new(1);
        let ((sk, pk), (tap_sk, tap_pk)) = (v28::ecdsa_key(), v28::schnorr_key());
        let scripts = [
            key.q_script(),
            v28::pay_to(v28::leaf_hash(&key.script(), 0xc0)),
            [&[0, 20][..], &hash160(&pk)].concat(),
            [&[0x51, 32][..], &tap_pk].concat(),
        ];
        let w = world(name, &scripts.clone().map(|s| (10 * KOT, s)));
        let [q, p2mr, v0, v1] = scripts;
        let mut old = unsigned(&w, &[(1, q.clone())]);
        old.tx.inputs[0].script_sig = key.q_input(&old.plain_hash(0, &q));
        let mut new = unsigned(&w, &[(2, p2mr), (3, v0), (4, v1)]);
        new.tx.inputs[0].witness = vec![new.p2mr_sign(0, &key, &key.script(), &v28::Options::default()), key.script(), vec![0xc1]];
        new.tx.inputs[1].witness = vec![v28::ecdsa_sign(&sk, &new.v0_hash(1, &crate::wallet::p2pkh(&pk), true)), pk];
        new.tx.inputs[2].witness = vec![v28::schnorr_sign(&tap_sk, &new.v1_hash(2, None, "KotiaTapSighash"))];
        (w, old, new)
    }

    /// The block commits to its witnesses: with SegWit on it goes in with exactly these, before that with none.
    #[test]
    fn a_staked_block_with_witnesses() {
        let (w, q, s) = new_kinds("witness");
        let pays = [q.read(), s.read()];
        let b = with_start(H, || w.staked(T, &pays, 2 * KOT));
        assert!(b.witness_commitment().is_some() && !b.txs[2].has_witness() && b.txs[3].has_witness());
        // the same block with other transactions, signed as well
        let with = |txs: &[Tx]| w.block(b.header.version, T, b.header.bits, 0, txs, true);
        assert_eq!(with(&b.txs).id, b.id);
        // one witness another one, all of them gone, the coinbase's own gone: the id is the same
        let mut other = s.clone();
        other.tx.inputs[2].witness[0][5] ^= 1;
        let swapped = |i: usize, t: Tx| {
            let mut txs = b.txs.clone();
            txs[i] = t;
            let copy = with(&txs);
            assert_eq!(copy.id, b.id);
            copy
        };
        let bare = |t: &Tx| Tx::parse_with(&t.raw_without_witness(), &PARAMS.format).unwrap();
        with_start(H, || {
            w.put(&b).unwrap();
            w.put(&with(&b.txs)).unwrap();
            for copy in [swapped(3, other.read()), swapped(3, bare(&b.txs[3]))] {
                refused(w.put(&copy), "does not match the block's witness commitment");
            }
            refused(w.put(&swapped(0, bare(&b.txs[0]))), "bad-witness-nonce-size");
            // a wrong signature that the block does commit to
            refused(w.put(&w.staked(T, &[other.read()], KOT)), "input 2: script check failed");
        });
        // a block that commits to nothing: as long as it has no witness it is fine (kotsign makes such ones)
        let (without, with_witness) = with_start(H + 1, || (w.staked(T, &pays[..1], KOT), w.staked(T, &pays, 2 * KOT)));
        assert!(without.witness_commitment().is_none() && with_witness.witness_commitment().is_none());
        with_start(H, || {
            w.put(&without).unwrap();
            refused(w.put(&with_witness), "witness data in a block without a witness commitment");
        });
        // before SegWit is on: no witness, whether the block commits to it or not
        with_start(H + 1, || {
            w.put(&without).unwrap();
            for b in [&with_witness, &b] {
                refused(w.put(b), "before SegWit is on (unexpected-witness)");
            }
        });
    }

    /// Up to the start whoever comes may take a coin that only a witness guards; from then on its owner alone.
    #[test]
    fn coins_that_need_a_witness_are_guarded_from_the_start_on() {
        let (w, _, s) = new_kinds("guard");
        let mut anyone = s.clone();
        anyone.tx.inputs.iter_mut().for_each(|i| i.witness.clear());
        let anyone = anyone.read();
        with_start(H + 1, || w.put(&w.staked(T, &[anyone.clone()], KOT)).unwrap());
        with_start(H, || refused(w.put(&w.staked(T, &[anyone.clone()], KOT)), "script check failed"));
    }

    /// The rule of the `Q...` addresses holds in every block, whatever the stakers decide on.
    #[test]
    fn a_coin_of_a_q_address_moves_with_its_signature_alone() {
        let (w, q, _) = new_kinds("q");
        let mut other = q.clone();
        other.tx.outputs[0].value -= 1; // not what was signed
        let mut none = q.clone();
        none.tx.inputs[0].script_sig.clear();
        let mut key = q.clone();
        key.tx.inputs[0].script_sig = v28::Key::new(2).q_input(&q.plain_hash(0, &q.coins[0].1)); // somebody else's
        for start in [H, H + 1, u32::MAX] {
            with_start(start, || {
                w.put(&w.staked(T, &[q.read()], KOT)).unwrap();
                refused(w.put(&w.staked(T, &[other.read()], KOT + 1)), "input 0: script check failed");
                refused(w.put(&w.staked(T, &[none.read()], KOT)), "input 0: script check failed");
                refused(w.put(&w.staked(T, &[key.read()], KOT)), "input 0: script check failed");
            });
        }
    }

    /// The node's own pool, with the rule of Kotia's nodes: a `Q...` coin at once, SegWit when it is on.
    #[test]
    fn the_mempool_takes_the_new_kinds_when_they_are_guarded() {
        let (w, q, s) = new_kinds("newpool");
        let mut t = w.idx.env.write_txn().unwrap();
        w.idx.set_indexed(&mut t, H - 1).unwrap();
        t.commit().unwrap();
        let pool = || {
            let mut mp = chaind_core::mempool::Mempool::new("t", Arc::new(chaind_core::ram::Pool::new(64 << 20)), 10_000);
            mp.set_rule(crate::pool::rule);
            mp
        };
        let take = |raw: &[u8]| pool().accept(&PARAMS, raw, &Coins(w.idx.clone())).map(|_| ());
        // a payment of an old coin to this script
        let to = |script: Vec<u8>| spend(&key().0, 1, T - 5, &w.money, 0, u32::MAX, &[(49 * KOT, script)]).raw;
        let mut broken = q.clone();
        broken.tx.inputs[0].script_sig[10] ^= 1;
        let mut longer = q.clone();
        longer.tx.inputs[0].script_sig.insert(0, 0x51);
        for start in [H + 1, H] {
            with_start(start, || {
                take(&q.read().raw).unwrap();
                take(&to(q.coins[0].1.clone())).unwrap();
                refused(take(&broken.read().raw), "mandatory-script-verify-flag-failed");
                refused(take(&longer.read().raw), "bad-txns-nonstandard-inputs");
            });
        }
        with_start(H + 1, || {
            refused(take(&s.read().raw), "no-witness-yet");
            s.coins.iter().for_each(|c| refused(take(&to(c.1.clone())), "until SegWit is on"));
        });
        with_start(H, || {
            s.coins.iter().for_each(|c| take(&to(c.1.clone())).unwrap());
            refused(take(&to([&[0x53, 32][..], &[7; 32]].concat())), "anyone could spend it");
            // both at once: what they count in a block is 400 for the Q coin, 1 for the P2WPKH input, 4 for each output
            let mut mp = pool();
            let ids = [&q, &s].map(|s| mp.accept(&PARAMS, &s.read().raw, &Coins(w.idx.clone())).unwrap());
            assert_eq!(ids.map(|id| mp.txs[&id].cost), [404, 5]);
            // a witness weighs a quarter
            let t = s.read();
            assert_eq!(mp.txs[&t.txid].vsize, (3 * t.encode_legacy().len() as u64 + t.raw.len() as u64).div_ceil(4));
        });
    }

    #[test]
    fn a_block_may_spend_a_young_reward() {
        // Kotia's nodes do not ask a block for the 20 confirmations (only the pool and a stake's kernel wait)
        let w = world("young", &[]);
        let cb = tx(T - 100, &[(Hash256::ZERO, u32::MAX)], &[(100 * KOT, crate::wallet::p2pkh(&key().1))]);
        apply(&w.idx, &cb, H - 1);
        let pay = spend(&key().0, 1, T - 5, &cb, 0, u32::MAX, &[(100 * KOT, p2pkh(3))]);
        w.put(&w.staked(T, &[pay], 0)).unwrap();
    }

    #[test]
    fn check_sequence_verify_holds() {
        // <5> OP_CHECKSEQUENCEVERIFY OP_DROP <key> OP_CHECKSIG
        let mut lock = vec![0x55, 0xb2, 0x75];
        lock.extend(p2pk(&key().1));
        let w = world("csv", &[(7 * KOT, lock)]);
        let pay = |version, sequence| spend(&key().0, version, T - 5, &w.money, 1, sequence, &[(7 * KOT, p2pkh(3))]);
        w.put(&w.staked(T, &[pay(2, 5)], 0)).unwrap();
        w.put(&w.staked(T, &[pay(2, 6)], 0)).unwrap();
        refused(w.put(&w.staked(T, &[pay(2, 4)], 0)), "script check failed");
        refused(w.put(&w.staked(T, &[pay(1, 5)], 0)), "script check failed");
        refused(w.put(&w.staked(T, &[pay(2, u32::MAX)], 0)), "script check failed");
    }

    #[test]
    fn the_block_key_in_every_form_kotia_reads() {
        let w = world("key", &[]);
        let pk = key().1;
        let full = key().0.verifying_key().to_encoded_point(false).as_bytes().to_vec();
        let with = |head: &[u8], k: &[u8], tail: &[u8]| [head, k, tail].concat();
        let mut hybrid = full.clone();
        hybrid[0] = 6 + (full[64] & 1);
        let mut wrong = full.clone();
        wrong[0] = 7 - (full[64] & 1);
        for ok in [
            with(&[33], &pk, &[0xac]),
            with(&[0x4c, 33], &pk, &[0xac]),
            with(&[0x4d, 33, 0], &pk, &[0xac]),
            with(&[65], &full, &[0xac]),
            with(&[65], &hybrid, &[0xac]),
            with(&[0x6a, 33], &pk, &[]),
            with(&[0x6a, 0x4c, 33], &pk, &[]),
            with(&[0x6a, 33], &pk, &[1, 7, 0x51]),
        ] {
            w.put(&w.staked_with_key_in(&ok)).unwrap_or_else(|e| panic!("{ok:02x?}: {e}"));
        }
        let other = SigningKey::from_slice(&[0x22; 32]).unwrap().verifying_key().to_encoded_point(true).as_bytes().to_vec();
        for bad in [
            with(&[65], &wrong, &[0xac]),
            with(&[33], &other, &[0xac]),
            with(&[33], &pk, &[]),
            with(&[33], &pk, &[0xac, 0x61]),
            with(&[0x6a, 33], &pk, &[0xac]),
            with(&[0x6a, 65], &hybrid, &[]),
            crate::wallet::p2pkh(&pk),
            vec![],
        ] {
            refused(w.put(&w.staked_with_key_in(&bad)), "bad-block-signature");
        }
    }

    /// The nonce with which the block of the next test meets Scrypt's easiest target. When that block changes: search it
    /// again with `cargo test -p chaind-kot --release mine_the_test_block -- --ignored --nocapture`.
    const NONCE: u32 = 1082770;

    fn mined_with_payment(w: &World, nonce: u32) -> Block {
        w.mined(100 * KOT + 1_000, &[w.pay(T - 5, 50 * KOT - 1_000)], nonce)
    }

    /// Its header: one that has its proof of work, for the rules of the headers.
    pub(crate) fn mined_header() -> Header {
        mined_with_payment(&world("header", &[]), NONCE).header
    }

    #[test]
    fn a_mined_block_with_a_payment_goes_in_once_scrypt_is_back() {
        let w = world("mined", &[]);
        let b = mined_with_payment(&w, NONCE);
        w.put(&b).unwrap();
    }

    /// A block as the box's own miner builds it (miner/kot.py), on top of this world: the file is made by
    /// `python3 miner/test_miner.py muster <the payment>`, the payment by the next test.
    #[test]
    fn a_block_of_our_own_miner_goes_in() {
        let w = world("ours", &[]);
        let hex = include_str!("../testdata/mined-by-our-miner.hex").trim();
        let raw: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        let read = |raw: &[u8]| Block::parse_with(raw, &PARAMS.format).unwrap();
        let b = read(&raw);
        assert_eq!((b.txs.len(), &b.txs[1].raw), (2, &w.pay(T - 5, 50 * KOT - 1_000).raw));
        assert_eq!((b.txs[0].outputs.len(), b.txs[0].outputs[0].value), (1, 100 * KOT + 1_000));
        chaind_core::sync::check_raw(&PARAMS, b.id, &raw).unwrap();
        w.put(&b).unwrap();

        // without bit 27, and before Scrypt is back
        let mut staked = raw.clone();
        staked[3] = 0x20;
        refused(w.put(&read(&staked)), "bad-proof-type");
        let mut wr = w.idx.env.write_txn().unwrap();
        let early = index_block(&w.idx, &mut wr, &PARAMS, &rules(), &b, H, &mut PosState::genesis(), true, &|_| Some(SCRYPT_REACTIVATION_TIME - 1));
        drop(wr);
        refused(early, "bad-pow-height");
        // another nonce has no work, and a satoshi more is too much
        let mut idle = raw.clone();
        idle[76] ^= 1;
        refused(w.put(&read(&idle)), "high-hash");
        let (pays, mut greedy) = ((100 * KOT + 1_000).to_le_bytes(), raw.clone());
        let at = raw.windows(8).position(|x| x == pays).unwrap();
        greedy[at] += 1;
        refused(w.put_coins(&read(&greedy)), "bad-cb-amount");
    }

    #[test]
    #[ignore]
    fn the_payment_for_our_own_miner() {
        let raw = world("print", &[]).pay(T - 5, 50 * KOT - 1_000).raw;
        println!("PAY {} {H} {T_BACK}", raw.iter().map(|b| format!("{b:02x}")).collect::<String>());
    }

    #[test]
    #[ignore]
    fn mine_the_test_block() {
        let w = world("mine", &[]);
        let b = mined_with_payment(&w, 0);
        let (n, step) = (std::sync::atomic::AtomicU32::new(u32::MAX), 3u32);
        std::thread::scope(|s| {
            for start in 0..step {
                let (n, mut h) = (&n, b.header);
                s.spawn(move || {
                    h.nonce = start;
                    while n.load(std::sync::atomic::Ordering::Relaxed) == u32::MAX {
                        let ph = arcade_chain::pow::try_pow_hash(arcade_chain::pow::PowAlgo::Scrypt, &h.encode()).unwrap();
                        if arcade_chain::pow::meets_target(&ph, h.bits) {
                            n.store(h.nonce, std::sync::atomic::Ordering::Relaxed);
                        }
                        h.nonce += step;
                    }
                });
            }
        });
        println!("const NONCE: u32 = {};", n.into_inner());
    }
}
