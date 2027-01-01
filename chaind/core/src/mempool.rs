//! Unconfirmed transactions, the same for every chain: checked as a block's would be (the coins they spend exist and
//! are not spent twice, amounts, coinbase maturity, lock time, scripts with the next block's flags) plus a minimum
//! fee; dropped when a block confirms them or spends what they spend. Where the coins come from is the module's
//! (its index): it hands the core a `CoinSource`. The memory the mempool holds is taken from the process' one pool.
//!
//! The checks are those of chaind 0.1's mempool (src/mempool.rs), unchanged.
//!
//! A peer's transaction that spends a coin we do not know is set aside for a while and checked again after the next
//! block (user 2026-12-09): the network may have a block before our index does, and what spends its coins was refused
//! and forgotten for good (tLTC: 21 of 21 missing transactions spent coins of the block we were late with).
//!
//! Since 2026-12-27 it outlives a restart, as Core's mempool.dat: a chain that stops writes what waits (`save`), the next
//! start reads it (`load`) and checks every one again (`bring_back`), as after a reorg. Nothing of it is announced (user: no
//! automatic resending). And it has Core's limits: 300 MB a chain, 14 days.
//!
//! Since 2027-01-01 Bitcoin's is that of Bitcoin Core 32 and Litecoin's that of Litecoin Core 24 (user): what a chain's nodes
//! ask for is its module's ([`Policy`], standard.rs). On Bitcoin a transaction that pays more takes the place of those that
//! spend the same coins, and groups of 64 wait together. Kotia and Pepecoin name no policy: nothing changed for them.

use crate::consensus::{self, Spent};
use crate::ram::Pool;
use crate::standard::{self, Chunk, Policy};
use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, Tx};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The minimum fee the tests work with; a real chain's comes from its module (`ChainModule::min_fee_per_kb`)
#[cfg(test)]
pub const TEST_MIN_FEE_PER_KB: u64 = 100_000;
/// The largest transaction taken: Core's MAX_STANDARD_TX_WEIGHT (400,000 weight units = 100 kvB). Weight = size without
/// witness x 3 + full size, so witness data (inscriptions) counts a quarter (until 2026-12-11 the full size was held
/// against 100,000 bytes: a reveal over 100 kB was refused with tx-size although Core relays it).
pub const MAX_TX_WEIGHT: usize = 400_000;
/// Why a transaction is refused whose coin is not there: unknown (yet) or spent.
pub const MISSING: &str = "bad-txns-inputs-missingorspent";
/// How long a chain of waiting transactions may get, the new one counted: Core's DEFAULT_ANCESTOR_LIMIT. Kotia Core
/// (qKotia main.h), Litecoin and Bitcoin Core have the same, so nobody passes a longer one on.
pub const MAX_ANCESTORS: usize = 25;
/// The most memory a chain's mempool takes (Core's DEFAULT_MAX_MEMPOOL_SIZE_MB, 300): over it, what pays least goes
pub const MAX_USAGE: u64 = 300_000_000;
/// How long a transaction waits at most, in seconds (Core's DEFAULT_MEMPOOL_EXPIRY_HOURS, 336)
pub const EXPIRES: u64 = 336 * 3600;
/// What the last stop left is a picture of what waits in the network for so long; later (the box was off) too much is missing
const FRESH: Duration = Duration::from_secs(600);
/// The first bytes of the file a stopped chain leaves; then for each transaction: when it came (8 bytes), its length (4),
/// its bytes
const FILE_HEAD: &[u8] = b"chaind-mempool-1\n";
/// Core's DEFAULT_BYTES_PER_SIGOP (policy.h): weight per unit of signature-operation cost for the fee
pub const BYTES_PER_SIGOP: u64 = 20;

/// What a chain's own nodes ask of a transaction besides, given the coins it spends and the height it could be mined at
/// (`ChainModule::pool_rule`): what it counts on top of [`sigop_cost`], or why it is not taken.
pub type PoolRule = fn(&Tx, &[Coin], u32) -> Result<u64, String>;

/// GetTransactionSigOpCost: legacy (every scriptSig and output, inexact) x 4, P2SH redeem scripts x 4, witness scripts
pub fn sigop_cost(tx: &Tx, spent: &[Coin]) -> u64 {
    use arcade_chain::sigops;
    let mut cost = 4 * sigops::legacy_sig_ops(tx) as u64;
    for (inp, c) in tx.inputs.iter().zip(spent) {
        if sigops::is_p2sh(&c.script) {
            cost += 4 * sigops::p2sh_sig_op_count(&inp.script_sig) as u64;
        }
        cost += sigops::witness_sig_op_count(&inp.script_sig, &c.script, &inp.witness, true) as u64;
    }
    cost
}

/// Transactions set aside at most, and for how long (Core: DEFAULT_MAX_ORPHAN_TRANSACTIONS, ORPHAN_TX_EXPIRE_TIME).
pub const MAX_WAITING: usize = 100;
pub const WAIT_FOR: std::time::Duration = std::time::Duration::from_secs(20 * 60);

/// A coin as the mempool and the checks need it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Coin {
    pub value: u64,
    pub height: u32,
    pub coinbase: bool,
    /// a Litecoin MWEB peg-out (a HogEx output after the first): it matures too, sooner
    pub pegout: bool,
    pub script: Vec<u8>,
}

/// MWEB (Litecoin, chain.conf mweb=on; user 2026-12-21, plan /state/log/mweb-senden-plan-2026-12-21.md): the confirmed
/// MWEB coins as the module's MWEB index has them.
pub trait MwebCoins: Send + Sync {
    /// the block they are at (the MWEB index follows the coin index)
    fn height(&self) -> u32;
    /// an unspent MWEB output by its id: (commitment, receiver key Ko)
    fn mweb_coin(&self, output_id: &[u8; 32]) -> Option<([u8; 33], [u8; 33])>;
}

/// The MWEB part of a mempool transaction: what it confirms (kernels), spends (MWEB outputs) and makes.
#[derive(Clone, Debug)]
pub struct MwInfo {
    pub kernels: Vec<[u8; 32]>,
    pub spent: Vec<[u8; 32]>,
    pub outputs: Vec<[u8; 32]>,
    pub weight: u64,
    pub only: bool,
}

/// A transaction as the wire has it, its MWEB part split off (Litecoin): the canonical part parsed as any other
/// transaction (its txid; a pure MWEB transaction's txid is BLAKE3 of its MWEB part), `raw` the whole bytes.
pub struct Decoded {
    pub tx: Tx,
    pub mweb: Option<(chaind_mwebzkp::MwTx, chaind_mwebzkp::Split)>,
}

pub fn decode(params: &ChainParams, raw: &[u8]) -> Result<Decoded, String> {
    if params.format.mweb {
        if let Some(s) = chaind_mwebzkp::split(raw).map_err(|_| "TX decode failed".to_string())? {
            let mw = chaind_mwebzkp::parse(&s.mweb).map_err(|e| format!("bad-mweb-txn ({e})"))?;
            let mut tx = Tx::parse_with(&s.canonical, &params.format).map_err(|_| "TX decode failed".to_string())?;
            if s.only {
                tx.txid = Hash256(chaind_mwebzkp::mweb_txid(&s.mweb));
            }
            tx.raw = raw.to_vec();
            return Ok(Decoded { tx, mweb: Some((mw, s)) });
        }
    }
    Ok(Decoded { tx: Tx::parse_with(raw, &params.format).map_err(|_| "TX decode failed".to_string())?, mweb: None })
}

/// The confirmed coins, as the module's index has them.
pub trait CoinSource: Send + Sync {
    fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin>;
    /// The block the coins are at (the index's height).
    fn height(&self) -> u32;
}

pub type OutKey = [u8; 36];

pub fn outkey(txid: &Hash256, vout: u32) -> OutKey {
    let mut k = [0u8; 36];
    k[..32].copy_from_slice(&txid.0);
    k[32..].copy_from_slice(&vout.to_be_bytes());
    k
}

pub struct MemTx {
    pub tx: Tx,
    pub fee: u64,
    /// its size as the fee counts it, in vbytes (Core's vsize: the witness a quarter, signature operations); 0 for a pure
    /// MWEB transaction, which takes no room in the block's own part
    pub vsize: u64,
    /// what its signature operations count in a block (GetTransactionSigOpCost)
    pub cost: u64,
    /// its weight as `vsize` comes from it (the signature operations in it), not rounded
    pub weight: u64,
    pub time: u64,
    /// Litecoin: its MWEB part (a pure MWEB transaction, a peg-in)
    pub mweb: Option<MwInfo>,
    /// what it takes here, see [`memory`]
    pub memory: u64,
}

/// The room a transaction pays for: its vbytes, and 100 for each unit of MWEB weight (what the MWEB fee is worked out on)
fn room(vsize: u64, mweb: Option<&MwInfo>) -> u64 {
    (vsize + mweb.map_or(0, |m| m.weight * 100)).max(1)
}

/// What a waiting transaction takes in memory, about: its bytes as they came and once more taken apart, its lists (every
/// script and every witness item is one of its own), its places in the maps
fn memory(tx: &Tx) -> u64 {
    use std::mem::size_of;
    const OWN: usize = 16;
    let inputs: usize = tx.inputs.iter().map(|i| size_of::<arcade_chain::TxIn>() + OWN + i.witness.len() * (size_of::<Vec<u8>>() + OWN) + 2 * size_of::<(OutKey, Hash256)>()).sum();
    let outputs = tx.outputs.len() * (size_of::<arcade_chain::TxOut>() + OWN);
    (2 * tx.raw.len() + inputs + outputs + 2 * size_of::<(Hash256, MemTx)>()) as u64
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// CFeeRate::GetFee: what `size` costs at so much for 1000, rounded up
fn fee_for(per_kb: u64, size: u64) -> u64 {
    (per_kb * size).div_ceil(1000)
}

/// The median time past of the block at a height of the chain
pub type Mtp = Box<dyn Fn(u32) -> Option<u32> + Send + Sync>;

/// What waiting transactions do to the coins of some output scripts, as the mempool stood at one moment. Taken in one go
/// and BEFORE the index is read, so the mempool is free again while the index is: a block that comes in between then only
/// makes a coin known twice (`with` counts it once), it never makes a spent one look free.
#[derive(Default)]
pub struct Moment {
    /// every outpoint a waiting transaction spends
    spent: Vec<OutKey>,
    /// what they pay to the scripts asked for and none of them spends again, in the order they came: (which script,
    /// outpoint, value)
    paid: Vec<(usize, OutKey, u64)>,
}

impl Moment {
    /// Together with the coins the index has (read after this moment): those of them a waiting transaction spends, and what
    /// is paid but in no block yet.
    pub fn with(self, index: impl Iterator<Item = OutKey>) -> (HashSet<OutKey>, Vec<(usize, OutKey, u64)>) {
        if self.spent.is_empty() && self.paid.is_empty() {
            return Default::default();
        }
        let index: HashSet<OutKey> = index.collect();
        (self.spent.into_iter().filter(|k| index.contains(k)).collect(), self.paid.into_iter().filter(|p| !index.contains(&p.1)).collect())
    }
}

/// A peer's transaction whose coins were not there at block `at`.
struct Waiting {
    id: Hash256,
    raw: Vec<u8>,
    /// the connection it came from
    from: u64,
    at: u32,
    since: std::time::Instant,
}

/// A transaction on its way back into the mempool, see `bring_back`.
struct Back {
    id: Hash256,
    raw: Vec<u8>,
    /// when it came at first
    time: u64,
    mweb: bool,
}

pub struct Mempool {
    chain: String,
    pool: std::sync::Arc<Pool>,
    pub txs: HashMap<Hash256, MemTx>,
    /// outpoint -> the mempool transaction spending it
    spent_by: HashMap<OutKey, Hash256>,
    /// in the order they came
    pub order: Vec<Hash256>,
    pub bytes: u64,
    /// the memory all of them take, and how much that may be
    pub usage: u64,
    pub max_usage: u64,
    /// what the last one paid for its room that had to go for others (sat for a vbyte): who pays no more is refused until
    /// there is room again (Core's rolling minimum fee)
    floor: f64,
    pub min_fee_per_kb: u64,
    /// the chain's own rule, where its module has one (Kotia)
    rule: Option<PoolRule>,
    /// what the chain's nodes ask for besides, and the median times past for its lock times (Bitcoin, Litecoin)
    policy: Option<Policy>,
    mtp: Option<Mtp>,
    /// set aside, oldest first
    waiting: Vec<Waiting>,
    /// on their way back (a start, a reorg), in the order to check them; `late`: those that wait for the MWEB index
    back: VecDeque<Back>,
    late: Vec<Back>,
    /// their ids: nobody is asked for these
    back_ids: HashSet<Hash256>,
    /// how many of them were taken again, of how many looked at since the last word about it
    brought: (usize, usize),
    /// where the last stop left them; removed when all are through
    file: Option<PathBuf>,
    /// whether what waits in the network can be here: not after a start that found no file, or one from long ago, until a
    /// block came
    complete: bool,
    /// the coins have been at the tip since the start (a block that is only caught up with says nothing)
    at_tip: bool,
    /// MWEB (chain.conf mweb=on): the confirmed MWEB coins; without them no MWEB transaction is taken
    mweb: Option<Arc<dyn MwebCoins>>,
    /// MWEB output id spent -> the mempool transaction spending it; kernel and output ids -> the transaction
    mw_spent: HashMap<[u8; 32], Hash256>,
    mw_kernels: HashMap<[u8; 32], Hash256>,
    mw_outputs: HashMap<[u8; 32], Hash256>,
}

impl Mempool {
    pub fn new(chain: &str, pool: std::sync::Arc<Pool>, min_fee_per_kb: u64) -> Mempool {
        Mempool {
            chain: chain.to_string(),
            pool,
            txs: HashMap::new(),
            spent_by: HashMap::new(),
            order: Vec::new(),
            bytes: 0,
            usage: 0,
            max_usage: MAX_USAGE,
            floor: 0.0,
            min_fee_per_kb,
            rule: None,
            policy: None,
            mtp: None,
            waiting: Vec::new(),
            back: VecDeque::new(),
            late: Vec::new(),
            back_ids: HashSet::new(),
            brought: (0, 0),
            file: None,
            complete: false,
            at_tip: false,
            mweb: None,
            mw_spent: HashMap::new(),
            mw_kernels: HashMap::new(),
            mw_outputs: HashMap::new(),
        }
    }

    /// The transactions `f` wants, in the order they came
    pub fn txs_with(&self, f: &dyn Fn(&Tx) -> bool) -> Vec<Tx> {
        self.order.iter().filter_map(|id| self.txs.get(id)).filter(|t| f(&t.tx)).map(|t| t.tx.clone()).collect()
    }

    /// The chain's own rule for what waits here, before anything comes in
    pub fn set_rule(&mut self, rule: PoolRule) {
        self.rule = Some(rule);
    }

    /// What the chain's nodes ask for, before anything comes in; `mtp` from the chain's headers
    pub fn set_policy(&mut self, policy: Policy, mtp: Mtp) {
        self.policy = Some(policy);
        self.mtp = Some(mtp);
    }

    /// MWEB transactions from now on, checked against these coins (the MWEB index)
    pub fn set_mweb(&mut self, coins: Arc<dyn MwebCoins>) {
        self.mweb = Some(coins);
    }

    /// The MWEB index took blocks: what they confirm (kernels) leaves, and what spends the same MWEB outputs.
    pub fn mweb_confirmed(&mut self, kernels: &[[u8; 32]], spent: &[[u8; 32]]) {
        let done: HashSet<Hash256> = kernels.iter().filter_map(|k| self.mw_kernels.get(k)).copied().collect();
        for id in done {
            self.take_out(&id);
        }
        let void: HashSet<Hash256> = spent.iter().filter_map(|o| self.mw_spent.get(o)).copied().collect();
        for id in void {
            self.remove(&id);
        }
        self.tidy();
    }

    /// An output of a mempool transaction (an unconfirmed parent).
    pub fn coin(&self, k: &OutKey) -> Option<Coin> {
        let txid = Hash256(k[..32].try_into().unwrap());
        let vout = u32::from_be_bytes(k[32..].try_into().unwrap());
        let t = self.txs.get(&txid)?;
        let o = t.tx.outputs.get(vout as usize)?;
        Some(Coin { value: o.value, height: u32::MAX, coinbase: false, pegout: false, script: o.script_pubkey.clone() })
    }

    /// The mempool transaction that spends an outpoint, if one does.
    pub fn spends(&self, k: &OutKey) -> Option<Hash256> {
        self.spent_by.get(k).copied()
    }

    /// See [`Moment`]; `which` gives the number of a script asked for.
    pub fn moment(&self, which: &dyn Fn(&[u8]) -> Option<usize>) -> Moment {
        let mut paid = Vec::new();
        for (id, t) in self.order.iter().filter_map(|id| Some((id, self.txs.get(id)?))) {
            for (v, o) in t.tx.outputs.iter().enumerate() {
                let Some(n) = which(&o.script_pubkey) else { continue };
                let k = outkey(id, v as u32);
                if self.spends(&k).is_none() {
                    paid.push((n, k, o.value));
                }
            }
        }
        Moment { spent: self.spent_by.keys().copied().collect(), paid }
    }

    /// Would `tx` make a chain of waiting transactions longer than Core takes (CalculateMemPoolAncestors)? Each one it
    /// builds on counts once, however many ways lead there, and itself.
    fn chain_too_long(&self, tx: &Tx) -> bool {
        let mut on: HashSet<Hash256> = HashSet::new();
        let mut todo = vec![tx];
        while let Some(t) = todo.pop() {
            for i in &t.inputs {
                let Some(parent) = self.txs.get(&i.prevout.txid) else { continue };
                if on.insert(i.prevout.txid) {
                    if on.len() >= MAX_ANCESTORS {
                        return true;
                    }
                    todo.push(&parent.tx);
                }
            }
        }
        false
    }

    /// The waiting transactions it builds on, each once
    fn parents(&self, tx: &Tx) -> Vec<Hash256> {
        let mut p: Vec<Hash256> = Vec::new();
        for i in &tx.inputs {
            if self.txs.contains_key(&i.prevout.txid) && !p.contains(&i.prevout.txid) {
                p.push(i.prevout.txid);
            }
        }
        p
    }

    /// The waiting transactions that spend its outputs, each once
    fn children(&self, id: &Hash256) -> Vec<Hash256> {
        let n = self.txs.get(id).map_or(0, |t| t.tx.outputs.len() as u32);
        let mut c: Vec<Hash256> = Vec::new();
        for by in (0..n).filter_map(|v| self.spends(&outkey(id, v))) {
            if !c.contains(&by) {
                c.push(by);
            }
        }
        c
    }

    /// These and all that come after them (`down`) or before them
    fn with_all(&self, from: &[Hash256], down: bool) -> HashSet<Hash256> {
        let mut seen: HashSet<Hash256> = from.iter().copied().collect();
        let mut todo = from.to_vec();
        while let Some(x) = todo.pop() {
            let next = if down { self.children(&x) } else { self.txs.get(&x).map_or(Vec::new(), |t| self.parents(&t.tx)) };
            todo.extend(next.into_iter().filter(|n| seen.insert(*n)));
        }
        seen
    }

    /// The groups these are in: everything that hangs together through parents and children, without what is in `gone`. In
    /// the order found; the same start gives the same order.
    fn groups(&self, of: &[Hash256], gone: &HashSet<Hash256>) -> Vec<Vec<Hash256>> {
        let mut seen: HashSet<Hash256> = HashSet::new();
        let mut out = Vec::new();
        for start in of {
            if gone.contains(start) || !self.txs.contains_key(start) || !seen.insert(*start) {
                continue;
            }
            let mut group = vec![*start];
            let mut at = 0;
            while let Some(x) = group.get(at).copied() {
                let near = [self.parents(&self.txs[&x].tx), self.children(&x)].concat();
                group.extend(near.into_iter().filter(|n| !gone.contains(n) && seen.insert(*n)));
                at += 1;
            }
            out.push(group);
        }
        out
    }

    /// A group in the order it would be mined, in chunks; `more`: a transaction that is not in the mempool yet, built on
    /// some of them
    fn chunks_of(&self, group: &[Hash256], more: Option<(&Tx, Chunk)>) -> Vec<(Chunk, Vec<Hash256>)> {
        let nr: HashMap<Hash256, usize> = group.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        let on = |t: &Tx| -> Vec<usize> {
            let mut p: Vec<usize> = t.inputs.iter().filter_map(|i| nr.get(&i.prevout.txid).copied()).collect();
            p.sort_unstable();
            p.dedup();
            p
        };
        let mut sizes: Vec<Chunk> = Vec::with_capacity(group.len() + 1);
        let mut parents: Vec<Vec<usize>> = Vec::with_capacity(group.len() + 1);
        for t in group.iter().map(|id| &self.txs[id]) {
            sizes.push(Chunk { fee: t.fee, size: t.weight.max(1) });
            parents.push(on(&t.tx));
        }
        if let Some((t, size)) = more {
            sizes.push(size);
            parents.push(on(t));
        }
        standard::chunks(&sizes, &parents).into_iter().map(|(c, ids)| (c, ids.into_iter().filter_map(|i| group.get(i).copied()).collect())).collect()
    }

    /// Transactions of version 3 (Bitcoin Core 32, SingleTRUCChecks): two in a row at most, the second one small, and
    /// nothing else with them. Ok(Some): the other child of its parent, which it may take the place of.
    fn truc(&self, tx: &Tx, vsize: u64, conflicts: &[Hash256]) -> Result<Option<Hash256>, String> {
        let no = |why: &str| Err(format!("TRUC-violation, {why}"));
        let parents = self.parents(tx);
        for p in &parents {
            match (tx.version == 3, self.txs[p].tx.version == 3) {
                (false, true) => return no("a transaction of another version cannot spend from one of version 3"),
                (true, false) => return no("version 3 cannot spend from a waiting transaction of another version"),
                _ => {}
            }
        }
        if tx.version != 3 {
            return Ok(None);
        }
        if vsize > 10_000 {
            return no("version 3 is too big: 10000 virtual bytes at most");
        }
        if parents.len() > 1 {
            return no("too many ancestors");
        }
        let Some(parent) = parents.first() else { return Ok(None) };
        if !self.parents(&self.txs[parent].tx).is_empty() {
            return no("too many ancestors");
        }
        if vsize > 1_000 {
            return no("a version 3 child is too big: 1000 virtual bytes at most");
        }
        let mut others = self.with_all(&[*parent], true);
        others.remove(parent);
        if others.is_empty() || others.iter().any(|o| conflicts.contains(o)) {
            return Ok(None);
        }
        let one = *others.iter().next().unwrap();
        if others.len() == 1 && self.with_all(&[one], false).len() == 2 {
            return Ok(Some(one));
        }
        no("its parent has a child already")
    }

    /// Whether it may take the place of `conflicts` and what builds on them (ReplacementChecks, rules 3 to 6 of Core's
    /// doc/policy/mempool-replacements.md), and whether its group stays within the limits. Ok: everything that goes.
    fn place(&self, p: &Policy, tx: &Tx, own: Chunk, vsize: u64, conflicts: &[Hash256]) -> Result<HashSet<Hash256>, String> {
        let gone = self.with_all(conflicts, true);
        if let (Some(more), false) = (p.replace, conflicts.is_empty()) {
            if !self.with_all(&self.parents(tx), false).is_disjoint(&conflicts.iter().copied().collect()) {
                return Err("bad-txns-spends-conflicting-tx".into());
            }
            if self.groups(conflicts, &HashSet::new()).len() > 100 {
                return Err("too many potential replacements".into());
            }
            let paid: u64 = gone.iter().map(|id| self.txs[id].fee).sum();
            let least = paid + fee_for(more, vsize);
            if own.fee < least {
                return Err(format!("insufficient fee, rejecting replacement: {} < {least}", own.fee));
            }
        }
        let Some((count, vbytes)) = p.cluster else { return Ok(gone) };
        let parents = self.parents(tx);
        let joined: Vec<Hash256> = self.groups(&parents, &gone).concat();
        let size = own.size + joined.iter().map(|id| self.txs[id].weight.max(1)).sum::<u64>();
        if joined.len() + 1 > count || size > vbytes * 4 {
            // (the page knows the second half of this from the chains of 25)
            return Err(format!("too-large-cluster, too many unconfirmed ancestors or descendants [limit: {count} transactions, {vbytes} vbytes]"));
        }
        if !conflicts.is_empty() {
            let of: Vec<Hash256> = [conflicts, &parents].concat();
            let old = self.groups(&of, &HashSet::new());
            // what is left of them, the groups that come apart each by itself
            let rest: Vec<Hash256> = old.concat().into_iter().filter(|id| !joined.contains(id)).collect();
            let sizes = |v: Vec<(Chunk, Vec<Hash256>)>| v.into_iter().map(|c| c.0);
            let before: Vec<Chunk> = old.iter().flat_map(|g| sizes(self.chunks_of(g, None))).collect();
            let after: Vec<Chunk> = self.groups(&rest, &gone).iter().flat_map(|g| sizes(self.chunks_of(g, None))).chain(sizes(self.chunks_of(&joined, Some((tx, own))))).collect();
            if !standard::improves(&before, &after) {
                return Err("replacement-failed, insufficient feerate: does not improve feerate diagram".into());
            }
        }
        Ok(gone)
    }

    /// Take one transaction out, only itself: a block has it. What spends its outputs stays, they are coins of the
    /// chain now (user 2026-12-25: until then the children went too, and our miner never saw them again). Whoever calls it
    /// calls `tidy` when all are out.
    fn take_out(&mut self, txid: &Hash256) -> Option<MemTx> {
        let t = self.txs.remove(txid)?;
        for i in &t.tx.inputs {
            self.spent_by.remove(&outkey(&i.prevout.txid, i.prevout.vout));
        }
        if let Some(m) = &t.mweb {
            for k in &m.kernels {
                self.mw_kernels.remove(k);
            }
            for o in &m.spent {
                self.mw_spent.remove(o);
            }
            for o in &m.outputs {
                self.mw_outputs.remove(o);
            }
        }
        self.bytes = self.bytes.saturating_sub(t.tx.raw.len() as u64);
        self.usage = self.usage.saturating_sub(t.memory);
        self.pool.give_back(&self.chain, t.memory);
        Some(t)
    }

    /// The order without what is gone, once for all that went (once for each of them, a block took seconds on a full mempool)
    fn tidy(&mut self) {
        if self.order.len() != self.txs.len() {
            let txs = &self.txs;
            self.order.retain(|x| txs.contains_key(x));
        }
    }

    /// A transaction that is void: whatever spent its outputs goes too, and what spent theirs (one after the other from a
    /// list, however many there are)
    fn remove(&mut self, txid: &Hash256) {
        let mut todo = vec![*txid];
        while let Some(id) = todo.pop() {
            let Some(t) = self.take_out(&id) else { continue };
            todo.extend((0..t.tx.outputs.len() as u32).filter_map(|v| self.spends(&outkey(&id, v))));
        }
    }

    /// A block came: its transactions are confirmed (what builds on them stays), and what spends the same coins as they
    /// do is void. What waited too long goes as well.
    pub fn block_connected(&mut self, txs: &[Tx]) {
        self.complete |= self.at_tip;
        for t in txs {
            self.take_out(&t.txid);
            if !t.is_coinbase() {
                for i in &t.inputs {
                    if let Some(c) = self.spent_by.get(&outkey(&i.prevout.txid, i.prevout.vout)).copied() {
                        self.remove(&c);
                    }
                }
            }
        }
        let now = now();
        let old: Vec<Hash256> = self.txs.iter().filter(|(_, t)| t.time + EXPIRES < now).map(|(id, _)| *id).collect();
        for id in old {
            self.remove(&id);
        }
        self.tidy();
    }

    /// What a transaction pays for its room; one whose children pay more counts together with them (Core's descendant score)
    fn rate(&self, id: &Hash256) -> f64 {
        let (mut fee, mut room) = (0, 0);
        let mut own = 0.0;
        let mut seen = HashSet::from([*id]);
        let mut todo = vec![*id];
        while let Some(x) = todo.pop() {
            let Some(t) = self.txs.get(&x) else { continue };
            let its = self::room(t.vsize, t.mweb.as_ref());
            if x == *id {
                own = t.fee as f64 / its as f64;
            }
            fee += t.fee;
            room += its;
            todo.extend((0..t.tx.outputs.len() as u32).filter_map(|v| self.spends(&outkey(&x, v))).filter(|c| seen.insert(*c)));
        }
        own.max(fee as f64 / room.max(1) as f64)
    }

    /// Over its limit: what pays least for its room goes, and what builds on it (Core's TrimToSize). A twentieth is free
    /// afterwards, so that not every transaction that comes starts it again.
    fn trim(&mut self) {
        if let Some(more) = self.policy.and_then(|p| p.cluster.map(|_| p.replace.unwrap_or(0))) {
            return self.trim_chunks(more);
        }
        let mut all: Vec<(f64, Hash256)> = self.order.iter().map(|id| (self.rate(id), *id)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (rate, id) in all {
            if self.usage <= self.max_usage / 20 * 19 {
                break;
            }
            self.remove(&id);
            self.floor = rate;
        }
        self.tidy();
    }

    /// The same where groups wait together (Core 31 and later): the chunk that would be mined last goes first. Whoever comes
    /// next has to pay more than it did, by what a replacement has to pay more.
    fn trim_chunks(&mut self, more: u64) {
        let groups = self.groups(&self.order, &HashSet::new());
        // (the last chunk of a group pays the least in it: nothing that stays builds on what goes)
        let mut all: Vec<(Chunk, Vec<Hash256>)> = groups.iter().flat_map(|g| self.chunks_of(g, None).into_iter().rev()).collect();
        all.sort_by(|a, b| a.0.rate(&b.0));
        for (c, ids) in all {
            if self.usage <= self.max_usage / 20 * 19 {
                break;
            }
            for id in ids {
                self.remove(&id);
            }
            self.floor = c.fee as f64 * 4.0 / c.size as f64 + more as f64 / 1000.0;
        }
        self.tidy();
    }

    /// The least a transaction pays here now, per 1000 vbytes
    pub fn min_fee_now(&self) -> u64 {
        self.min_fee_per_kb.max((self.floor * 1000.0) as u64)
    }

    /// A reorg: what was checked against the old branch is not known to hold; start empty (what is set aside stays).
    pub fn clear(&mut self) {
        self.txs.clear();
        self.spent_by.clear();
        self.order.clear();
        self.mw_spent.clear();
        self.mw_kernels.clear();
        self.mw_outputs.clear();
        self.bytes = 0;
        self.pool.give_back(&self.chain, std::mem::take(&mut self.usage));
    }

    // ---- back again after a start or a reorg ----

    fn comes_back(&mut self, id: Hash256, raw: Vec<u8>, time: u64, mweb: bool) {
        self.back_ids.insert(id);
        self.back.push_back(Back { id, raw, time, mweb });
    }

    /// A reorg: what was checked against the old branch is not known to hold. The transactions of the blocks taken back
    /// (`old`, in their order), then what waits here, then what was on its way back already (it may build on that, never
    /// the other way round) are checked again at the new tip.
    pub fn start_over(&mut self, old: Vec<Tx>) {
        let before: Vec<Back> = std::mem::take(&mut self.late).into_iter().chain(std::mem::take(&mut self.back)).collect();
        self.brought = (0, 0);
        let now = now();
        for t in old {
            self.comes_back(t.txid, t.raw, now, false);
        }
        let here: Vec<Back> = self.order.iter().filter_map(|id| self.txs.get(id)).map(|t| Back { id: t.tx.txid, raw: t.tx.raw.clone(), time: t.time, mweb: t.mweb.is_some() }).collect();
        self.clear();
        for b in here.into_iter().chain(before) {
            self.comes_back(b.id, b.raw, b.time, b.mweb);
        }
    }

    /// On its way back: it is checked soon.
    pub fn comes(&self, id: &Hash256) -> bool {
        self.back_ids.contains(id)
    }

    /// Whether everything is back, and whether a block came since a start that had nothing to bring back (Core's `loaded`,
    /// and more than that: before, what is here is no picture of what waits in the network)
    pub fn loaded(&self) -> bool {
        self.complete && self.back.is_empty()
    }

    /// Check what is on its way back, until `until`; to be called when the coins are at the tip. Nothing is announced. Returns
    /// whether there is more, and when a round is through (taken again, of how many, how many still wait for the MWEB
    /// index).
    pub fn bring_back(&mut self, params: &ChainParams, coins: &dyn CoinSource, until: Instant) -> (bool, Option<(usize, usize, usize)>) {
        self.at_tip = true;
        // what has an MWEB part is checked against the MWEB index: not before that is where the coins are
        let mweb_late = self.mweb.as_ref().is_some_and(|m| m.height() < coins.height());
        if !mweb_late {
            for b in std::mem::take(&mut self.late).into_iter().rev() {
                self.back.push_front(b);
            }
        }
        if self.back.is_empty() {
            self.all_back();
            return (false, None);
        }
        let now = now();
        while let Some(b) = self.back.pop_front() {
            let r = match () {
                _ if b.time + EXPIRES < now => Err("too old".to_string()),
                _ if b.mweb && mweb_late => Err(MISSING.to_string()),
                _ => self.accept_at(params, &b.raw, coins, b.time),
            };
            // one that builds on one that waits for the MWEB index waits with it
            if r.as_ref().is_err_and(|e| e == MISSING) && mweb_late && (b.mweb || !self.late.is_empty()) {
                self.late.push(b);
            } else {
                self.back_ids.remove(&b.id);
                self.brought.0 += usize::from(r.is_ok());
                self.brought.1 += 1;
            }
            if Instant::now() >= until && !self.back.is_empty() {
                return (true, None);
            }
        }
        // a peer's child of one that was still on its way was set aside: it need not wait for a block
        for w in &mut self.waiting {
            w.at = u32::MAX;
        }
        self.all_back();
        let (taken, of) = std::mem::take(&mut self.brought);
        (false, Some((taken, of, self.late.len())))
    }

    /// Nothing is on its way back any more: what the last stop left is not needed again
    fn all_back(&mut self) {
        if self.late.is_empty() {
            self.back_ids.clear();
            if let Some(f) = self.file.take() {
                let _ = std::fs::remove_file(f);
            }
        }
    }

    /// Write what waits here, each with when it came, for the next start; what is still on its way back too. Returns how
    /// many.
    pub fn save(&self, file: &Path) -> Result<usize, String> {
        let new = file.with_extension("new");
        let here = self.order.iter().filter_map(|id| self.txs.get(id)).map(|t| (t.time, &t.tx.raw));
        let mut n = 0;
        (|| {
            let mut w = std::io::BufWriter::new(std::fs::File::create(&new)?);
            w.write_all(FILE_HEAD)?;
            for (time, raw) in here.chain(self.late.iter().chain(&self.back).map(|b| (b.time, &b.raw))) {
                w.write_all(&time.to_le_bytes())?;
                w.write_all(&(raw.len() as u32).to_le_bytes())?;
                w.write_all(raw)?;
                n += 1;
            }
            w.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            std::fs::rename(&new, file)
        })()
        .map_err(|e: std::io::Error| format!("{}: {e}", file.display()))?;
        Ok(n)
    }

    /// Read what the last stop left: it waits for `bring_back`. Returns how many. A file that ends too soon gives what is
    /// whole in it, and an error.
    pub fn load(&mut self, params: &ChainParams, file: &Path) -> Result<usize, String> {
        let all = match std::fs::read(file) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let mut b = all.strip_prefix(FILE_HEAD).ok_or_else(|| format!("{} is not a mempool of this program", file.display()))?;
        self.file = Some(file.to_path_buf());
        let mut n = 0;
        while !b.is_empty() {
            let next = b.split_at_checked(12).and_then(|(head, rest)| Some((head, rest.split_at_checked(u32::from_le_bytes(head[8..].try_into().unwrap()) as usize)?)));
            let Some((head, (raw, rest))) = next else { return Err(format!("{} ends too soon: {n} transactions read", file.display())) };
            b = rest;
            if let Ok(d) = decode(params, raw) {
                self.comes_back(d.tx.txid, d.tx.raw, u64::from_le_bytes(head[..8].try_into().unwrap()), d.mweb.is_some());
                n += 1;
            }
        }
        self.complete = std::fs::metadata(file).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().unwrap_or_default() < FRESH);
        Ok(n)
    }

    /// Check a transaction against the confirmed coins and the mempool and take it in. Ok(txid) or Core's reason.
    pub fn accept(&mut self, params: &ChainParams, raw: &[u8], coins: &dyn CoinSource) -> Result<Hash256, String> {
        self.accept_at(params, raw, coins, now())
    }

    /// The same for one that came at `time`
    fn accept_at(&mut self, params: &ChainParams, raw: &[u8], coins: &dyn CoinSource, time: u64) -> Result<Hash256, String> {
        let Decoded { tx, mweb } = decode(params, raw)?;
        // Litecoin MWEB: the canonical part counts as the block will have it (without the MWEB part); a pure MWEB
        // transaction has none (GetTransactionWeight)
        let only = mweb.as_ref().is_some_and(|m| m.1.only);
        let canon_len = mweb.as_ref().map_or(raw.len(), |m| m.1.canonical.len());
        if tx.is_coinbase() {
            return Err("coinbase".into());
        }
        if !only && (tx.inputs.is_empty() || tx.outputs.is_empty()) {
            return Err("bad-txns-vin-empty / vout-empty".into());
        }
        // proof of stake (Kotia's CheckTransaction and AcceptToMemoryPool): a coinstake is only valid in a block, and an
        // output is empty only there
        if params.value_rules.is_some_and(|v| v.stake_reward.is_some()) && tx.outputs.iter().any(|o| o.is_empty()) {
            return Err(if tx.is_coinstake() { "coinstake" } else { "bad-txns-vout-empty" }.into());
        }
        if tx.encode_legacy().len() * 3 + canon_len > MAX_TX_WEIGHT {
            return Err("tx-size".into());
        }
        let policy = self.policy;
        if let Some(p) = &policy {
            if p.standard {
                standard::outputs_and_form(p, &tx, &mweb.as_ref().map_or(Vec::new(), |m| m.0.pegouts()))?;
            }
            // a transaction as short as a node of the block's hash tree (CVE-2017-12842)
            if !only && tx.encode_legacy().len() < p.min_size {
                return Err("tx-size-small".into());
            }
        }
        if self.txs.contains_key(&tx.txid) {
            return Err("txn-already-in-mempool".into());
        }
        let tip = coins.height();
        let height = tip + 1;
        let mut seen = std::collections::HashSet::new();
        let mut spent = Vec::with_capacity(tx.inputs.len());
        // waiting transactions that spend the same coins; they go if this one may take their place
        let mut conflicts: Vec<Hash256> = Vec::new();
        for i in &tx.inputs {
            let k = outkey(&i.prevout.txid, i.prevout.vout);
            if !seen.insert(k) {
                return Err("bad-txns-inputs-duplicate".into());
            }
            if let Some(by) = self.spends(&k) {
                if policy.is_none_or(|p| p.replace.is_none()) {
                    return Err("txn-mempool-conflict".into());
                }
                if !conflicts.contains(&by) {
                    conflicts.push(by);
                }
            }
            let c = match self.coin(&k) {
                Some(c) => c,
                None => coins.coin(&i.prevout.txid, i.prevout.vout).ok_or(MISSING)?,
            };
            spent.push(c);
        }
        let vr = params.value_rules.ok_or("no coin rules for this chain")?;
        let (mut vin, mut vout) = (0u128, 0u128);
        for c in &spent {
            vin += c.value as u128;
            if c.coinbase && c.height != u32::MAX && height.saturating_sub(c.height) < (vr.maturity)(c.height) {
                return Err("bad-txns-premature-spend-of-coinbase".into());
            }
        }
        for o in &tx.outputs {
            if o.value > vr.max_money {
                return Err("bad-txns-vout-toolarge".into());
            }
            vout += o.value as u128;
        }
        if vin < vout {
            return Err("bad-txns-in-belowout".into());
        }
        let mut fee = (vin - vout) as u64;
        if let Some(p) = policy.as_ref().filter(|p| p.standard) {
            standard::inputs(p, &tx, &spent)?;
        }
        let extra_cost = self.rule.map_or(Ok(0), |rule| rule(&tx, &spent, height))?;
        // Litecoin MWEB (Node::CheckTransaction, Policy::IsStandardTx/CheckWeight, CheckTxInputs, CheckTransactionMWEB)
        let mut mw_need = 0u64;
        let mut mw_extra = 0u64;
        let mut info = None;
        if let Some((m, _)) = &mweb {
            let src = self.mweb.clone().ok_or("this node takes no MWEB transactions")?;
            m.standard()?;
            let mut pegins = HashMap::new();
            for o in &tx.outputs {
                if let Some(k) = chaind_mwebzkp::pegin_kernel(&o.script_pubkey) {
                    if pegins.insert(k, o.value).is_some() {
                        return Err("duplicate-tx-pegins".into());
                    }
                }
            }
            let kp = m.pegins();
            if kp.len() != pegins.len() || kp.iter().any(|(k, v)| pegins.get(k) != Some(v)) {
                return Err("pegin-mismatch".into());
            }
            // with canonical inputs: only peg-in kernels (no aggregation, mweb_policy.cpp)
            if !only && pegins.keys().copied().collect::<HashSet<_>>() != m.kernel_ids().into_iter().collect::<HashSet<_>>() {
                return Err("kernel-mismatch".into());
            }
            for (v, s) in m.pegouts() {
                if chaind_mwebzkp::pegin_kernel(&s).is_some() {
                    return Err("mweb-pegout-pegin-script".into());
                }
                if v > vr.max_money {
                    return Err("bad-txns-vout-toolarge".into());
                }
            }
            if m.kernel_ids().iter().any(|k| self.mw_kernels.contains_key(k)) || m.output_ids().iter().any(|o| self.mw_outputs.contains_key(o)) {
                return Err("txn-mempool-conflict".into());
            }
            for i in &m.inputs {
                if self.mw_spent.contains_key(&i.output_id) {
                    return Err("txn-mempool-conflict".into());
                }
                if policy.is_some_and(|p| p.frozen.contains(&i.output_id)) {
                    return Err("bad-txns-frozen-mweb-output".into());
                }
                let (c, ko) = src.mweb_coin(&i.output_id).ok_or(MISSING)?;
                if c != i.commit || ko != i.ko {
                    return Err("bad-txns-input-mismatch".into());
                }
            }
            // IsFinalTx: the highest lock height of its kernels
            if policy.is_some() && m.kernels.iter().filter_map(|k| k.lock).any(|l| l > u64::from(height)) {
                return Err("non-final".into());
            }
            m.validate().map_err(|e| format!("bad-mweb-txn ({e})"))?;
            fee = fee.checked_add(m.fee().ok_or("bad-txns-mwebfee-outofrange")?).ok_or("bad-txns-mwebfee-outofrange")?;
            let w = m.weight();
            // GetMWEBAdmissionFee: the flat 100 per weight, or the rate on 100 vbytes per weight if that is more
            mw_need = chaind_mwebzkp::admission_fee(w).max(self.min_fee_per_kb * w * 100 / 1000);
            mw_extra = chaind_mwebzkp::extra_weight(m, only);
            info = Some(MwInfo { kernels: m.kernel_ids(), spent: m.spent_ids(), outputs: m.output_ids(), weight: w, only });
        } else if params.format.mweb && tx.outputs.iter().any(|o| chaind_mwebzkp::pegin_kernel(&o.script_pubkey).is_some()) {
            // a peg-in without its MWEB part (Node::CheckTransaction)
            return Err("pegin-count-mismatch".into());
        }
        // per 1000 vbytes, as Core counts them: a SegWit transaction's witness weighs a quarter (BIP141); until 2026-12-01
        // the raw size was taken, so a SegWit payment at the coin's minimum rate was refused
        let weight = if only { 0 } else { (tx.encode_legacy().len() * 3 + canon_len) as u64 } + mw_extra;
        // ... and with the signature operations as Core (GetVirtualTransactionSize, -bytespersigop 20): a transaction
        // counts at least sigop cost x 20 weight. A bare CHECKMULTISIG output counts 20 sigops (= 400 vbytes): an Omni
        // Class B transaction at the plain size was taken here but refused by the network (user 2026-12-16)
        let cost = sigop_cost(&tx, &spent) + extra_cost;
        let adjusted = weight.max(cost * BYTES_PER_SIGOP);
        let vsize = adjusted.div_ceil(4);
        if policy.is_some() && cost > standard::MAX_SIGOPS_COST {
            return Err(format!("bad-txns-too-many-sigops, {cost}"));
        }
        // (the nodes round up; without a policy it stays as it always was here)
        let need = if policy.is_some() { fee_for(self.min_fee_per_kb, vsize) } else { self.min_fee_per_kb * vsize / 1000 } + mw_need;
        if fee < need {
            return Err(format!("min relay fee not met: {fee} < {need} (66: insufficient priority)"));
        }
        if self.usage <= self.max_usage / 10 * 9 {
            self.floor = 0.0;
        } else if fee as f64 / room(vsize, info.as_ref()) as f64 <= self.floor {
            return Err("mempool min fee not met".into());
        }
        // BIP113: a lock time is held against the median time past, as in the next block
        let past = match (&policy, &self.mtp) {
            (Some(_), Some(mtp)) => Some((mtp, mtp(tip).ok_or("the median time past can't be read here")?)),
            _ => None,
        };
        if !arcade_chain::sigops::is_final(&tx, height, past.as_ref().map_or(now() as u32, |p| p.1)) {
            return Err("non-final".into());
        }
        if let Some((mtp, before)) = past {
            // BIP68: a coin that still waits itself will be in the next block at the earliest
            let heights: Vec<u32> = spent.iter().map(|c| if c.height == u32::MAX { height } else { c.height }).collect();
            let (h, t) = arcade_chain::sigops::sequence_locks(&tx, &heights, &mut |h| mtp(h).map(i64::from)).ok_or("a coin's median time past can't be read here")?;
            if h >= i64::from(height) || t >= i64::from(before) {
                return Err("non-BIP68-final, non-final".into());
            }
        }
        if policy.is_none_or(|p| p.cluster.is_none()) && self.chain_too_long(&tx) {
            return Err(format!("too-long-mempool-chain, too many unconfirmed ancestors [limit: {MAX_ANCESTORS}]"));
        }
        let mut gone = HashSet::new();
        if let Some(p) = &policy {
            if p.truc {
                if let Some(other) = self.truc(&tx, vsize, &conflicts)? {
                    conflicts.push(other);
                }
            }
            gone = self.place(p, &tx, Chunk { fee, size: adjusted.max(1) }, vsize, &conflicts)?;
        }
        if let Some(flags) = consensus::script_flags(params, height, true) {
            let flags = if policy.is_some() { flags | standard::SCRIPT_FLAGS } else { flags };
            let sp: Vec<Spent> = spent.iter().map(|c| Spent { value: c.value, script: &c.script, height: c.height.min(tip), coinbase: c.coinbase, pegout: c.pegout }).collect();
            // Litecoin MWEB: the scripts are checked on the canonical part (libbitcoinconsensus knows no MWEB part; the
            // signatures do not cover it)
            let canon;
            let checked = match &mweb {
                Some((_, s)) => {
                    canon = Tx { raw: s.canonical.clone(), ..tx.clone() };
                    &canon
                }
                None => &tx,
            };
            consensus::tx_scripts(params, checked, &sp, height, flags).map_err(|e| if policy.is_some() { format!("mempool-script-verify-flag-failed (input script: {})", e.why) } else { format!("mandatory-script-verify-flag-failed ({})", e.why) })?;
        }
        // its memory comes from the process' pool: a full pool refuses it (the chain's own work goes first)
        let memory = memory(&tx);
        if !self.pool.try_take(&self.chain, memory) {
            return Err("mempool full".into());
        }
        let txid = tx.txid;
        // what it takes the place of (nothing of `gone` is among what it builds on, see `place`)
        for id in &gone {
            self.take_out(id);
        }
        if !gone.is_empty() {
            self.tidy();
        }
        for i in &tx.inputs {
            self.spent_by.insert(outkey(&i.prevout.txid, i.prevout.vout), txid);
        }
        if let Some(m) = &info {
            for k in &m.kernels {
                self.mw_kernels.insert(*k, txid);
            }
            for o in &m.spent {
                self.mw_spent.insert(*o, txid);
            }
            for o in &m.outputs {
                self.mw_outputs.insert(*o, txid);
            }
        }
        self.bytes += raw.len() as u64;
        self.usage += memory;
        self.order.push(txid);
        self.txs.insert(txid, MemTx { tx, fee, vsize, cost, weight: adjusted, time, mweb: info, memory });
        if self.usage > self.max_usage {
            self.trim();
            if !self.txs.contains_key(&txid) {
                return Err("mempool full".into());
            }
        }
        Ok(txid)
    }

    // ---- set aside until the next block ----

    /// Set a transaction aside that was refused with [`MISSING`] at block `at`. The oldest one makes room.
    pub fn set_aside(&mut self, id: Hash256, raw: &[u8], from: u64, at: u32) {
        if self.is_waiting(&id) {
            return;
        }
        if self.waiting.len() >= MAX_WAITING {
            self.drop_waiting(0);
        }
        if self.pool.try_take(&self.chain, raw.len() as u64) {
            self.waiting.push(Waiting { id, raw: raw.to_vec(), from, at, since: std::time::Instant::now() });
        }
    }

    pub fn is_waiting(&self, id: &Hash256) -> bool {
        self.waiting.iter().any(|w| w.id == *id)
    }

    fn drop_waiting(&mut self, i: usize) -> Waiting {
        let w = self.waiting.remove(i);
        self.pool.give_back(&self.chain, w.raw.len() as u64);
        w
    }

    /// Check again what was set aside at another block than the coins are at now (nothing to do while no block came).
    /// What passes is in the mempool; returned with the connection it came from. What still misses a coin stays until
    /// WAIT_FOR is over; what fails for any other reason goes.
    pub fn recheck(&mut self, params: &ChainParams, coins: &dyn CoinSource) -> Vec<(Hash256, u64)> {
        let mut taken = Vec::new();
        let mut i = 0;
        while i < self.waiting.len() {
            if self.waiting[i].since.elapsed() >= WAIT_FOR || self.txs.contains_key(&self.waiting[i].id) {
                self.drop_waiting(i);
            } else {
                i += 1;
            }
        }
        let tip = coins.height();
        if self.waiting.iter().all(|w| w.at == tip) {
            return taken;
        }
        // again while one was taken: another may spend its outputs
        loop {
            let before = taken.len();
            let mut i = 0;
            while i < self.waiting.len() {
                let raw = std::mem::take(&mut self.waiting[i].raw);
                let r = self.accept(params, &raw, coins);
                self.waiting[i].raw = raw;
                match r {
                    Err(e) if e == MISSING => i += 1,
                    Ok(id) => {
                        let w = self.drop_waiting(i);
                        taken.push((id, w.from));
                    }
                    Err(_) => {
                        self.drop_waiting(i);
                    }
                }
            }
            if taken.len() == before {
                break;
            }
        }
        for w in &mut self.waiting {
            w.at = tip;
        }
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// Coins a test hands the mempool: anyone-can-spend scripts (OP_TRUE), so no signature is needed and the script
    /// check still runs.
    struct Coins(HashMap<OutKey, Coin>, u32);

    impl CoinSource for Coins {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            self.1
        }
    }

    fn tx(inputs: &[(Hash256, u32)], outputs: &[(u64, Vec<u8>)]) -> Vec<u8> {
        let mut v = 2i32.to_le_bytes().to_vec();
        v.push(inputs.len() as u8);
        for (t, n) in inputs {
            v.extend(t.0);
            v.extend(n.to_le_bytes());
            v.push(0);
            v.extend(0xffff_fffeu32.to_le_bytes());
        }
        v.push(outputs.len() as u8);
        for (val, s) in outputs {
            v.extend(val.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend(0u32.to_le_bytes());
        v
    }

    fn setup() -> (Mempool, Coins, &'static ChainParams) {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let mut m = HashMap::new();
        let op_true = vec![0x51];
        m.insert(outkey(&Hash256([1; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: op_true.clone() });
        m.insert(outkey(&Hash256([2; 32]), 0), Coin { value: 10_000_000, height: 195, coinbase: true, pegout: false, script: op_true });
        (Mempool::new("t", Arc::new(Pool::new(64 << 20)), TEST_MIN_FEE_PER_KB), Coins(m, 200), p)
    }

    #[test]
    fn a_good_transaction_is_taken_and_its_coins_are_marked_spent() {
        let (mut mp, coins, p) = setup();
        let raw = tx(&[(Hash256([1; 32]), 0)], &[(9_000_000, vec![0x51])]);
        let id = mp.accept(p, &raw, &coins).unwrap();
        assert!(mp.txs.contains_key(&id));
        assert_eq!(mp.spends(&outkey(&Hash256([1; 32]), 0)), Some(id));
        assert_eq!(mp.txs[&id].fee, 1_000_000);
        // the same again, or another spending the same coin: refused
        assert_eq!(mp.accept(p, &raw, &coins).unwrap_err(), "txn-already-in-mempool");
        let other = tx(&[(Hash256([1; 32]), 0)], &[(8_000_000, vec![0x51])]);
        assert_eq!(mp.accept(p, &other, &coins).unwrap_err(), "txn-mempool-conflict");
        // a child of the unconfirmed one is fine
        let child = tx(&[(id, 0)], &[(8_000_000, vec![0x51])]);
        let idc = mp.accept(p, &child, &coins).unwrap();
        // a block confirms the parent: it leaves, the child stays and still marks its coin as spent
        let t = Tx::parse(&raw).unwrap();
        mp.block_connected(&[t]);
        assert!(!mp.txs.contains_key(&id) && mp.txs.contains_key(&idc));
        assert_eq!((mp.order.clone(), mp.bytes), (vec![idc], child.len() as u64));
        assert_eq!(mp.spends(&outkey(&id, 0)), Some(idc));
        // the next block has the child
        mp.block_connected(&[Tx::parse(&child).unwrap()]);
        assert!(mp.txs.is_empty() && mp.order.is_empty() && mp.bytes == 0);
        // a block has another spend of the same coin: the mempool's one is void, and its child with it
        mp.accept(p, &raw, &coins).unwrap();
        mp.accept(p, &child, &coins).unwrap();
        mp.block_connected(&[Tx::parse(&other).unwrap()]);
        assert!(mp.txs.is_empty() && mp.bytes == 0);
    }

    /// The fee counts the signature operations as Core does: two bare 1-of-3 multisig outputs (Omni Class B) count
    /// 2 x 20 sigops = 800 vbytes, whatever the size
    #[test]
    fn bare_multisig_outputs_count_their_sigops_for_the_fee() {
        let (_, coins, p) = setup();
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), 1000);
        let ms: Vec<u8> = [&[0x51u8][..], &[33], &[2; 33], &[33], &[3; 33], &[33], &[2; 33], &[0x53, 0xae]].concat();
        let size = tx(&[(Hash256([1; 32]), 0)], &[(7_860, ms.clone()), (7_860, ms.clone()), (0, vec![0x51])]).len() as u64;
        assert!(size < 300);
        // the plain size paid: refused, it needs 800
        let low = tx(&[(Hash256([1; 32]), 0)], &[(7_860, ms.clone()), (7_860, ms.clone()), (10_000_000 - 15_720 - size, vec![0x51])]);
        assert_eq!(mp.accept(p, &low, &coins).unwrap_err(), format!("min relay fee not met: {size} < 800 (66: insufficient priority)"));
        let ok = tx(&[(Hash256([1; 32]), 0)], &[(7_860, ms.clone()), (7_860, ms), (10_000_000 - 15_720 - 800, vec![0x51])]);
        let id = mp.accept(p, &ok, &coins).unwrap();
        assert_eq!(mp.txs[&id].vsize, 800, "and this size is what it says of itself");
    }

    /// What a chain's own nodes ask besides (Kotia): the rule may refuse, and what it counts takes room as signature
    /// operations do
    #[test]
    fn the_chains_own_rule_has_its_say() {
        fn rule(t: &Tx, spent: &[Coin], height: u32) -> Result<u64, String> {
            assert_eq!((spent.len(), spent[0].value, height), (1, 10_000_000, 201));
            if t.outputs[0].value == 1_000 { Err("not here".into()) } else { Ok(400) }
        }
        let (_, coins, p) = setup();
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), 1000);
        mp.set_rule(rule);
        let pay = |value| tx(&[(Hash256([1; 32]), 0)], &[(value, vec![0x51])]);
        assert_eq!(mp.accept(p, &pay(1_000), &coins).unwrap_err(), "not here");
        // 400 x 20 weight are 2,000 vbytes
        assert_eq!(mp.accept(p, &pay(10_000_000 - 1_999), &coins).unwrap_err(), "min relay fee not met: 1999 < 2000 (66: insufficient priority)");
        let id = mp.accept(p, &pay(10_000_000 - 2_000), &coins).unwrap();
        assert_eq!((mp.txs[&id].vsize, mp.txs[&id].cost), (2_000, 400));
    }

    /// Size is weight (Core MAX_STANDARD_TX_WEIGHT): a 150 kB witness (an inscription's reveal) is taken, the same
    /// bytes without witness are not
    #[test]
    fn size_is_weight_witness_counts_a_quarter() {
        let (mut mp, mut coins, p) = setup();
        // P2WSH coin whose script drops 300 items and leaves OP_TRUE
        let script: Vec<u8> = std::iter::repeat_n(0x6d, 150).chain([0x51]).collect();
        let spk: Vec<u8> = [&[0x00, 0x20][..], &arcade_chain::hash::sha256(&script)].concat();
        coins.0.insert(outkey(&Hash256([3; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: spk });
        let base = tx(&[(Hash256([3; 32]), 0)], &[(5_000_000, vec![0x51])]);
        let mut raw = base[..4].to_vec();
        raw.extend([0x00, 0x01]);
        raw.extend(&base[4..base.len() - 4]);
        raw.extend([0xfd, 0x2d, 0x01]); // 301 items
        for _ in 0..300 {
            raw.extend([0xfd, 0xf4, 0x01]);
            raw.extend([7u8; 500]);
        }
        raw.push(script.len() as u8);
        raw.extend(&script);
        raw.extend(0u32.to_le_bytes());
        assert!(raw.len() > 150_000);
        let id = mp.accept(p, &raw, &coins).unwrap();
        assert_eq!(mp.txs[&id].vsize, (base.len() as u64 * 3 + raw.len() as u64).div_ceil(4));
        // 110 kB in the base part (an output script that big) weighs 440,000: refused
        let mut big = tx(&[(Hash256([1; 32]), 0)], &[(9_000_000, vec![0x51])]);
        let n = big.len();
        big.truncate(n - 4 - 1 - 1); // drop output script (len + OP_TRUE) and locktime
        big.extend([0xfe]);
        big.extend(110_000u32.to_le_bytes());
        big.extend(vec![0x51; 110_000]);
        big.extend(0u32.to_le_bytes());
        assert_eq!(mp.accept(p, &big, &coins).unwrap_err(), "tx-size");
    }

    #[test]
    fn the_checks_refuse_what_they_should() {
        let (mut mp, coins, p) = setup();
        // missing coin
        assert_eq!(mp.accept(p, &tx(&[(Hash256([9; 32]), 0)], &[(1, vec![0x51])]), &coins).unwrap_err(), "bad-txns-inputs-missingorspent");
        // more out than in
        assert_eq!(mp.accept(p, &tx(&[(Hash256([1; 32]), 0)], &[(20_000_000, vec![0x51])]), &coins).unwrap_err(), "bad-txns-in-belowout");
        // fee too low
        assert!(mp.accept(p, &tx(&[(Hash256([1; 32]), 0)], &[(9_999_999, vec![0x51])]), &coins).unwrap_err().starts_with("min relay fee"));
        // a young coinbase coin (made at 195, the next block is 201: regtest maturity 100)
        assert_eq!(mp.accept(p, &tx(&[(Hash256([2; 32]), 0)], &[(1, vec![0x51])]), &coins).unwrap_err(), "bad-txns-premature-spend-of-coinbase");
        // duplicate input
        assert_eq!(mp.accept(p, &tx(&[(Hash256([1; 32]), 0), (Hash256([1; 32]), 0)], &[(1, vec![0x51])]), &coins).unwrap_err(), "bad-txns-inputs-duplicate");
        assert!(mp.txs.is_empty());
    }

    #[test]
    fn a_proof_of_stake_chain_takes_no_coinstake_and_no_empty_output() {
        let (mut mp, coins, ltc) = setup();
        let kot = &arcade_chain::params::KOTIA_MAIN;
        // Kotia's layout: the transaction's time after the version
        let timed = |raw: Vec<u8>| [&raw[..4], &1_700_000_000u32.to_le_bytes(), &raw[4..]].concat();
        let pay = |outputs: &[(u64, Vec<u8>)]| tx(&[(Hash256([1; 32]), 0)], outputs);
        let stake = pay(&[(0, vec![]), (9_000_000, vec![0x51])]);
        let empty = pay(&[(9_000_000, vec![0x51]), (0, vec![])]);
        assert_eq!(mp.accept(kot, &timed(stake.clone()), &coins).unwrap_err(), "coinstake");
        assert_eq!(mp.accept(kot, &timed(empty.clone()), &coins).unwrap_err(), "bad-txns-vout-empty");
        assert!(mp.accept(kot, &timed(pay(&[(9_000_000, vec![0x51])])), &coins).is_ok());
        // elsewhere both are transactions like any other
        for raw in [stake, empty] {
            let (mut mp, coins, _) = setup();
            assert!(mp.accept(ltc, &raw, &coins).is_ok());
        }
    }

    #[test]
    fn a_script_that_fails_is_refused() {
        let (mut mp, mut coins, p) = setup();
        // OP_FALSE: nobody can spend it
        coins.0.insert(outkey(&Hash256([3; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x00] });
        let e = mp.accept(p, &tx(&[(Hash256([3; 32]), 0)], &[(9_000_000, vec![0x51])]), &coins).unwrap_err();
        assert!(e.starts_with("mandatory-script-verify-flag-failed"), "{e}");
    }

    #[test]
    fn its_memory_comes_from_the_pool_and_goes_back() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let pool = Arc::new(Pool::new(64 << 20));
        let (_, coins, _) = setup();
        let mut mp = Mempool::new("t", pool.clone(), TEST_MIN_FEE_PER_KB);
        let raw = tx(&[(Hash256([1; 32]), 0)], &[(9_000_000, vec![0x51])]);
        mp.accept(p, &raw, &coins).unwrap();
        // as it came, taken apart, in the maps: more than twice its bytes
        assert!(mp.usage > 2 * raw.len() as u64 && mp.usage < 2_000, "{}", mp.usage);
        assert_eq!((pool.used_by("t"), mp.bytes), (mp.usage, raw.len() as u64));
        mp.clear();
        assert_eq!((pool.used_by("t"), mp.usage, mp.bytes), (0, 0, 0));
        assert!(mp.txs.is_empty() && mp.order.is_empty());
    }

    /// Each one spends the one before, up to Core's limit; a block with the first makes room for one more
    #[test]
    fn a_chain_of_waiting_transactions_ends_where_cores_does() {
        let (mut mp, coins, p) = setup();
        let pay = |on: Hash256, value: u64| tx(&[(on, 0)], &[(value, vec![0x51])]);
        let too_long = "too-long-mempool-chain, too many unconfirmed ancestors [limit: 25]";
        let (mut on, mut chain) = (Hash256([1; 32]), Vec::new());
        for i in 1..=MAX_ANCESTORS as u64 {
            chain.push(pay(on, 10_000_000 - i * 10_000));
            on = mp.accept(p, chain.last().unwrap(), &coins).unwrap();
        }
        let one_more = pay(on, 9_000_000);
        assert_eq!(mp.accept(p, &one_more, &coins).unwrap_err(), too_long);
        mp.block_connected(&[Tx::parse(&chain[0]).unwrap()]);
        assert!(mp.accept(p, &one_more, &coins).is_ok());
        // one that two ways lead to counts once: root, a and b on it, and one on both are four
        let (mut mp, coins, p) = setup();
        let root = mp.accept(p, &tx(&[(Hash256([1; 32]), 0)], &[(4_000_000, vec![0x51]), (4_000_000, vec![0x51])]), &coins).unwrap();
        let a = mp.accept(p, &tx(&[(root, 0)], &[(3_900_000, vec![0x51])]), &coins).unwrap();
        let b = mp.accept(p, &tx(&[(root, 1)], &[(3_900_000, vec![0x51])]), &coins).unwrap();
        let mut on = mp.accept(p, &tx(&[(a, 0), (b, 0)], &[(7_000_000, vec![0x51])]), &coins).unwrap();
        for i in 1..=MAX_ANCESTORS as u64 - 4 {
            on = mp.accept(p, &pay(on, 7_000_000 - i * 10_000), &coins).unwrap();
        }
        assert_eq!(mp.accept(p, &pay(on, 5_000_000), &coins).unwrap_err(), too_long);
    }

    /// 10,000 waiting transactions, each spending the one before, put in as they are (`accept` takes no such chain): gone in
    /// one go, on a thread with a small stack
    #[test]
    fn a_void_chain_of_any_length_goes_as_a_whole() {
        let goes = |how: fn(&mut Mempool)| {
            let work = move || {
                let (mut mp, _, _) = setup();
                let mut on = Hash256([1; 32]);
                for i in 0..10_000 {
                    let t = Tx::parse(&tx(&[(on, 0)], &[(i, vec![0x51])])).unwrap();
                    let len = t.raw.len() as u64;
                    assert!(mp.pool.try_take(&mp.chain, len));
                    mp.spent_by.insert(outkey(&on, 0), t.txid);
                    on = t.txid;
                    mp.order.push(on);
                    mp.bytes += len;
                    mp.usage += len;
                    mp.txs.insert(on, MemTx { tx: t, fee: 1, vsize: len, cost: 0, weight: 4 * len, time: now(), mweb: None, memory: len });
                }
                how(&mut mp);
                assert!(mp.txs.is_empty() && mp.order.is_empty() && mp.spent_by.is_empty());
                assert_eq!((mp.bytes, mp.pool.used()), (0, 0));
            };
            std::thread::Builder::new().stack_size(256 << 10).spawn(work).unwrap().join().unwrap();
        };
        // a block spends the first one's coin another way; a reorg
        goes(|mp| mp.block_connected(&[Tx::parse(&tx(&[(Hash256([1; 32]), 0)], &[(77_777, vec![0x51])])).unwrap()]));
        goes(|mp| mp.clear());
    }

    /// A directory of its own for a test's files
    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("chaind-mempool-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn soon() -> Instant {
        Instant::now() + std::time::Duration::from_secs(60)
    }

    /// (id, when it came) in their order
    fn all(mp: &Mempool) -> Vec<(Hash256, u64)> {
        mp.order.iter().map(|id| (*id, mp.txs[id].time)).collect()
    }

    /// What waits when a chain stops is there again after the next start: in the same order, with the time it came, checked
    /// again; what a block confirmed meanwhile and what waited for 14 days is not
    #[test]
    fn it_outlives_a_restart() {
        let (mut mp, mut coins, p) = setup();
        for k in 3..=6 {
            coins.0.insert(outkey(&Hash256([k; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] });
        }
        let pay = |on: Hash256, value| tx(&[(on, 0)], &[(value, vec![0x51])]);
        let t = now();
        let a = mp.accept_at(p, &pay(Hash256([1; 32]), 9_000_000), &coins, t - 500).unwrap();
        let b = mp.accept_at(p, &pay(a, 8_000_000), &coins, t - 400).unwrap();
        let gone = mp.accept_at(p, &pay(Hash256([3; 32]), 9_000_000), &coins, t - 300).unwrap();
        mp.accept_at(p, &pay(Hash256([4; 32]), 9_000_000), &coins, t - EXPIRES - 60).unwrap();
        let c = mp.accept_at(p, &pay(Hash256([5; 32]), 9_000_000), &coins, t - 100).unwrap();
        let file = dir("restart").join("mempool.dat");
        assert_eq!(mp.save(&file).unwrap(), 5);
        // the next start: nothing is here yet, everybody can see that, and nobody is asked for what comes
        coins.0.remove(&outkey(&Hash256([3; 32]), 0));
        let (mut new, _, _) = setup();
        assert_eq!(new.load(p, &file).unwrap(), 5);
        assert!(new.txs.is_empty() && new.comes(&a) && new.comes(&gone) && !new.loaded());
        // a peer's child of one still on its way is set aside; when all are through it is tried without a new block
        let child = pay(c, 8_000_000);
        assert_eq!(new.accept(p, &child, &coins).unwrap_err(), MISSING);
        new.set_aside(Hash256([77; 32]), &child, 9, coins.height());
        assert!(new.recheck(p, &coins).is_empty());
        assert_eq!(new.bring_back(p, &coins, soon()), (false, Some((3, 5, 0))));
        assert_eq!(all(&new), vec![(a, t - 500), (b, t - 400), (c, t - 100)]);
        assert!(new.loaded() && !new.comes(&a) && !new.comes(&gone));
        assert!(!file.exists(), "it has done its work");
        assert_eq!(new.recheck(p, &coins).iter().map(|x| x.1).collect::<Vec<_>>(), vec![9]);
        // nothing waits: the next start knows that nothing waited, one without a file knows nothing until a block came
        let (empty, _, _) = setup();
        assert_eq!(empty.save(&file).unwrap(), 0);
        let (mut new, _, _) = setup();
        assert_eq!((new.load(p, &file).unwrap(), new.loaded()), (0, true));
        assert_eq!((new.bring_back(p, &coins, soon()), new.loaded(), file.exists()), ((false, None), true, false));
        let (mut new, _, _) = setup();
        assert_eq!((new.load(p, &file).unwrap(), new.loaded()), (0, false));
        new.block_connected(&[]);
        assert!(!new.loaded(), "a block it catches up with says nothing");
        new.bring_back(p, &coins, soon());
        assert!(!new.loaded());
        new.block_connected(&[]);
        assert!(new.loaded(), "at the tip a block came");
        // nor does one that was left long ago: too much came meanwhile
        assert_eq!(mp.save(&file).unwrap(), 5);
        std::fs::File::options().write(true).open(&file).unwrap().set_modified(std::time::SystemTime::now() - FRESH).unwrap();
        let (mut new, _, _) = setup();
        assert_eq!(new.load(p, &file).unwrap(), 5);
        new.bring_back(p, &coins, soon());
        assert_eq!((new.txs.len(), new.loaded()), (3, false));
    }

    /// Piece by piece; a stop in between keeps what is here and what is still to come
    #[test]
    fn a_stop_while_they_come_back_loses_none() {
        let (mut mp, _, p) = setup();
        let coins = Coins((0..50).map(|k| (outkey(&Hash256([k; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] })).collect(), 200);
        let ids: Vec<Hash256> = (0..50).map(|k| mp.accept_at(p, &tx(&[(Hash256([k; 32]), 0)], &[(9_000_000, vec![0x51])]), &coins, now() - 1000 + k as u64).unwrap()).collect();
        let want = all(&mp);
        let file = dir("pieces").join("mempool.dat");
        mp.save(&file).unwrap();
        let (mut new, _, _) = setup();
        new.load(p, &file).unwrap();
        // no time at all: one goes through at a time
        for k in 1..=20 {
            assert_eq!(new.bring_back(p, &coins, Instant::now()), (true, None));
            assert_eq!(new.txs.len(), k);
        }
        assert!(file.exists() && !new.loaded());
        assert_eq!(new.save(&file).unwrap(), 50);
        let (mut last, _, _) = setup();
        assert_eq!(last.load(p, &file).unwrap(), 50);
        assert_eq!(last.bring_back(p, &coins, soon()), (false, Some((50, 50, 0))));
        assert_eq!(all(&last), want);
        // a reorg while they come back: what is here first, then the rest
        last.save(&file).unwrap();
        let (mut new, _, _) = setup();
        new.load(p, &file).unwrap();
        for _ in 0..20 {
            new.bring_back(p, &coins, Instant::now());
        }
        let old = Tx::parse(&tx(&[(ids[0], 0)], &[(1_000, vec![0x51])])).unwrap();
        new.start_over(vec![old.clone()]);
        assert!(new.txs.is_empty() && new.pool.used() == 0 && new.back.len() == 51 && new.comes(&old.txid));
        // (the old block's one spends what comes after it: that coin is not there)
        assert_eq!(new.bring_back(p, &coins, soon()), (false, Some((50, 51, 0))));
        assert_eq!(all(&new), want);
    }

    #[test]
    fn a_damaged_file_gives_what_is_whole_in_it_and_never_stops_a_start() {
        let (mut mp, coins, p) = setup();
        let a = mp.accept(p, &tx(&[(Hash256([1; 32]), 0)], &[(9_000_000, vec![0x51])]), &coins).unwrap();
        mp.accept(p, &tx(&[(a, 0)], &[(8_000_000, vec![0x51])]), &coins).unwrap();
        let file = dir("damaged").join("mempool.dat");
        mp.save(&file).unwrap();
        let whole = std::fs::read(&file).unwrap();
        for cut in [1, 30, 70] {
            std::fs::write(&file, &whole[..whole.len() - cut]).unwrap();
            let (mut new, _, _) = setup();
            assert!(new.load(p, &file).unwrap_err().ends_with("ends too soon: 1 transactions read"));
            assert_eq!(new.bring_back(p, &coins, soon()), (false, Some((1, 1, 0))));
            assert!(new.txs.contains_key(&a) && !new.loaded() && !file.exists());
        }
        // a length no file has; not ours; bytes that are no transaction
        std::fs::write(&file, [FILE_HEAD, &[0; 8], &[0xff; 4], &[1, 2, 3]].concat()).unwrap();
        assert!(setup().0.load(p, &file).unwrap_err().contains("ends too soon"));
        std::fs::write(&file, b"something else").unwrap();
        let (mut new, _, _) = setup();
        assert!(new.load(p, &file).unwrap_err().ends_with("is not a mempool of this program"));
        assert_eq!(new.bring_back(p, &coins, soon()), (false, None));
        assert!(file.exists(), "not ours to remove");
        std::fs::write(&file, [FILE_HEAD, &[0; 8], &[3, 0, 0, 0], &[1, 2, 3]].concat()).unwrap();
        assert_eq!(setup().0.load(p, &file).unwrap(), 0);
    }

    /// Core's limits: over its size, what pays least for its room goes with what builds on it, one whose child pays for both
    /// stays; a block takes away what waited for 14 days
    #[test]
    fn a_full_mempool_drops_what_pays_least_and_old_ones_go() {
        let (_, _, p) = setup();
        let coins = Coins((0..100).map(|k| (outkey(&Hash256([k; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] })).collect(), 200);
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), 1000);
        let pay = |on: Hash256, value: u64, fee: u64| tx(&[(on, 0)], &[(value - fee, vec![0x51])]);
        // the poorest, with a child that pays as little; a poor one whose child pays for both; then ever richer ones
        let poor = mp.accept(p, &pay(Hash256([0; 32]), 10_000_000, 100), &coins).unwrap();
        let child = mp.accept(p, &pay(poor, 9_999_900, 101), &coins).unwrap();
        let carried = mp.accept(p, &pay(Hash256([1; 32]), 10_000_000, 102), &coins).unwrap();
        let carrier = mp.accept(p, &pay(carried, 9_999_898, 50_000), &coins).unwrap();
        let one = mp.usage / 4;
        mp.max_usage = one * 20;
        let rich: Vec<Hash256> = (2..18).map(|k| mp.accept(p, &pay(Hash256([k; 32]), 10_000_000, 200 + k as u64), &coins).unwrap()).collect();
        assert_eq!((mp.txs.len(), mp.usage), (20, one * 20), "full, and no more than that");
        // one more: the poorest goes and its child with it, no other
        let more = mp.accept(p, &pay(Hash256([50; 32]), 10_000_000, 300), &coins).unwrap();
        assert!(!mp.txs.contains_key(&poor) && !mp.txs.contains_key(&child));
        assert_eq!(mp.order, [&[carried, carrier][..], &rich, &[more]].concat());
        assert_eq!((mp.usage, mp.pool.used()), (one * 19, one * 19));
        assert_eq!(mp.min_fee_now(), (100 + 101) * 1000 / (2 * mp.txs[&more].vsize), "what the poorest and its child paid");
        // the poorest of all itself: refused; what pays no more than what went is refused at once
        mp.accept(p, &pay(Hash256([51; 32]), 10_000_000, 301), &coins).unwrap();
        assert_eq!(mp.accept(p, &pay(Hash256([52; 32]), 10_000_000, 150), &coins).unwrap_err(), "mempool full");
        assert_eq!((mp.txs.len(), mp.spends(&outkey(&Hash256([52; 32]), 0))), (19, None));
        assert!(!mp.txs.contains_key(&rich[0]) && mp.txs.contains_key(&rich[1]) && mp.txs.contains_key(&carried));
        assert_eq!(mp.accept(p, &pay(Hash256([53; 32]), 10_000_000, 202), &coins).unwrap_err(), "mempool min fee not met");
        assert_eq!(mp.txs.len(), 19);
        mp.accept(p, &pay(Hash256([53; 32]), 10_000_000, 302), &coins).unwrap();
        // a block makes room: whoever pays the least anybody may pay is welcome again
        let had: Vec<Tx> = mp.order[15..].iter().map(|id| mp.txs[id].tx.clone()).collect();
        mp.block_connected(&had);
        let last = mp.accept(p, &pay(Hash256([54; 32]), 10_000_000, 100), &coins).unwrap();
        assert_eq!((mp.min_fee_now(), mp.txs.len(), mp.order.last()), (1000, 16, Some(&last)));
        // 14 days: gone with the next block, with what builds on it
        let old = rich[2];
        mp.txs.get_mut(&old).unwrap().time = now() - EXPIRES - 1;
        mp.txs.get_mut(&rich[1]).unwrap().time = now() - EXPIRES + 60;
        mp.block_connected(&[]);
        assert!(!mp.txs.contains_key(&old) && mp.txs.contains_key(&rich[1]) && mp.order.len() == 15);
        // a pure MWEB transaction pays for 100 a unit of its weight, not for nothing
        assert_eq!(room(0, Some(&MwInfo { kernels: vec![], spent: vec![], outputs: vec![], weight: 39, only: true })), 3_900);
    }

    /// A full block out of a full mempool: one pass through the order, not one for each transaction
    #[test]
    fn a_big_block_leaves_a_big_mempool_in_no_time() {
        let (mut mp, _, _) = setup();
        let mut txs = Vec::new();
        for i in 0..100_000u32 {
            let mut on = [7; 32];
            on[..4].copy_from_slice(&i.to_le_bytes());
            let t = Tx::parse(&tx(&[(Hash256(on), 0)], &[(1, vec![0x51])])).unwrap();
            mp.spent_by.insert(outkey(&Hash256(on), 0), t.txid);
            mp.order.push(t.txid);
            if i % 10 == 0 {
                txs.push(t.clone());
            }
            mp.txs.insert(t.txid, MemTx { tx: t, fee: 1, vsize: 60, cost: 0, weight: 240, time: now(), mweb: None, memory: 0 });
        }
        let t = Instant::now();
        mp.block_connected(&txs);
        assert_eq!((mp.txs.len(), mp.order.len()), (90_000, 90_000));
        assert!(t.elapsed().as_millis() < 1_000, "{:?}", t.elapsed());
    }

    /// The index is read after the mempool: whatever a block did in between, a coin counts once and a spent one never looks
    /// free
    #[test]
    fn a_moment_of_the_mempool_fits_an_index_read_later() {
        let (mut mp, coins, p) = setup();
        // a pays me and someone else; b spends what a paid me and pays me again
        let a = mp.accept(p, &tx(&[(Hash256([1; 32]), 0)], &[(5_000_000, vec![0x51]), (4_000_000, vec![0x52])]), &coins).unwrap();
        let b = mp.accept(p, &tx(&[(a, 0)], &[(4_900_000, vec![0x51])]), &coins).unwrap();
        let (coin, a0, b0, free) = (outkey(&Hash256([1; 32]), 0), outkey(&a, 0), outkey(&b, 0), outkey(&Hash256([9; 32]), 0));
        let with = |index: [OutKey; 2]| mp.moment(&|s| (s == [0x51]).then_some(3)).with(index.into_iter());
        // no block in between: the index has the coin a spends
        assert_eq!(with([coin, free]), (HashSet::from([coin]), vec![(3, b0, 4_900_000)]));
        // a is in a block now: what it paid me is there, and b spends it
        assert_eq!(with([a0, free]), (HashSet::from([a0]), vec![(3, b0, 4_900_000)]));
        // both are in a block: mine is in the index and not waiting any more
        assert_eq!(with([b0, free]), (HashSet::new(), vec![]));
        // nothing waits
        let (empty, _, _) = setup();
        assert_eq!(empty.moment(&|_| Some(0)).with([coin, free].into_iter()), (HashSet::new(), vec![]));
    }

    #[test]
    fn what_misses_a_coin_waits_for_the_next_block() {
        let (mut mp, mut coins, p) = setup();
        // a child of a child of a coin that the next block brings
        let a = tx(&[(Hash256([7; 32]), 0)], &[(9_000_000, vec![0x51])]);
        let ida = Tx::parse(&a).unwrap().txid;
        let b = tx(&[(ida, 0)], &[(8_000_000, vec![0x51])]);
        let idb = Tx::parse(&b).unwrap().txid;
        // and one whose coin never comes
        let never = tx(&[(Hash256([8; 32]), 0)], &[(1, vec![0x51])]);
        let idn = Tx::parse(&never).unwrap().txid;
        for (raw, id, from) in [(&b, idb, 5), (&never, idn, 6), (&a, ida, 4)] {
            assert_eq!(mp.accept(p, raw, &coins).unwrap_err(), MISSING);
            mp.set_aside(id, raw, from, coins.height());
        }
        // no new block: nothing is checked, even if the coin were there
        coins.0.insert(outkey(&Hash256([7; 32]), 0), Coin { value: 10_000_000, height: 201, coinbase: false, pegout: false, script: vec![0x51] });
        assert!(mp.recheck(p, &coins).is_empty());
        // the block is there: the parent first, then its child; each with the peer it came from
        coins.1 += 1;
        assert_eq!(mp.recheck(p, &coins), vec![(ida, 4), (idb, 5)]);
        assert!(mp.txs.contains_key(&ida) && mp.txs.contains_key(&idb));
        assert!(mp.is_waiting(&idn) && !mp.is_waiting(&ida));
        assert!(mp.recheck(p, &coins).is_empty());
        // its time is over
        mp.waiting[0].since = std::time::Instant::now().checked_sub(WAIT_FOR).unwrap();
        assert!(mp.recheck(p, &coins).is_empty());
        assert!(!mp.is_waiting(&idn));
    }

    #[test]
    fn what_fails_otherwise_after_the_block_goes_and_the_room_is_limited() {
        let (mut mp, mut coins, p) = setup();
        // its coin comes, but it pays out more than that
        let bad = tx(&[(Hash256([7; 32]), 0)], &[(20_000_000, vec![0x51])]);
        let id = Tx::parse(&bad).unwrap().txid;
        mp.set_aside(id, &bad, 1, coins.height());
        coins.0.insert(outkey(&Hash256([7; 32]), 0), Coin { value: 10_000_000, height: 201, coinbase: false, pegout: false, script: vec![0x51] });
        coins.1 += 1;
        assert!(mp.recheck(p, &coins).is_empty());
        assert!(!mp.is_waiting(&id) && mp.txs.is_empty());
        // at most MAX_WAITING: the oldest makes room
        for n in 0..=MAX_WAITING as u32 {
            let mut h = [9u8; 32];
            h[..4].copy_from_slice(&n.to_le_bytes());
            mp.set_aside(Hash256(h), &bad, 1, coins.height());
        }
        assert_eq!(mp.waiting.len(), MAX_WAITING);
        let mut first = [9u8; 32];
        first[..4].copy_from_slice(&0u32.to_le_bytes());
        assert!(!mp.is_waiting(&Hash256(first)));
    }
}

/// What the nodes of Bitcoin (Core 32) and Litecoin (Core 24) ask for, in the mempool
#[cfg(test)]
mod policy_tests {
    use super::*;
    use arcade_chain::params::{BITCOIN_REGTEST, LITECOIN_REGTEST};

    const BTC: Policy = Policy { standard: true, max_version: 3, min_size: 65, dust_per_kb: 3_000, legacy_sigops: Some(2_500), anchor: true, truc: true, replace: Some(100), cluster: Some((64, 101_000)), frozen: &[] };
    const LTC: Policy = Policy { max_version: 2, min_size: 82, dust_per_kb: 30_000, legacy_sigops: None, anchor: false, truc: false, replace: None, cluster: None, ..BTC };
    const HEIGHT: u32 = 1_000;

    struct Coins(HashMap<OutKey, Coin>);
    impl CoinSource for Coins {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            HEIGHT
        }
    }

    /// P2WSH of OP_TRUE: a standard output that needs no signature
    fn open() -> Vec<u8> {
        [&[0, 32][..], &arcade_chain::hash::sha256(&[0x51])].concat()
    }

    /// The coins [n; 32]:0 of 1,000,000, each at height n
    fn setup(policy: Policy) -> (Mempool, Coins, &'static ChainParams) {
        let (fee, p) = if policy.truc { (100, &BITCOIN_REGTEST) } else { (1_000, &LITECOIN_REGTEST) };
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), fee);
        // a block every 600 seconds
        mp.set_policy(policy, Box::new(|h| Some(1_000_000 + 600 * h)));
        let coin = |n: u32| Coin { value: 1_000_000, height: n, coinbase: false, pegout: false, script: open() };
        (mp, Coins((1..=250u8).map(|n| (outkey(&Hash256([n; 32]), 0), coin(n.into()))).collect()), p)
    }

    struct T {
        version: i32,
        from: Vec<(Hash256, u32)>,
        sequence: u32,
        to: Vec<(u64, Vec<u8>)>,
        lock: u32,
    }

    fn pay(from: &[(Hash256, u32)], to: &[u64]) -> T {
        T { version: 2, from: from.to_vec(), sequence: 0xffff_fffd, to: to.iter().map(|v| (*v, open())).collect(), lock: 0 }
    }

    impl T {
        fn v3(mut self) -> T {
            self.version = 3;
            self
        }
        /// so many bytes of data more
        fn data(mut self, n: u16) -> T {
            self.to.push((0, [&[0x6a, 0x4d][..], &n.to_le_bytes(), &vec![0; n.into()]].concat()));
            self
        }
        fn raw(&self) -> Vec<u8> {
            let mut v = self.version.to_le_bytes().to_vec();
            v.extend([0, 1, self.from.len() as u8]);
            for (t, n) in &self.from {
                v.extend(t.0);
                v.extend(n.to_le_bytes());
                v.push(0);
                v.extend(self.sequence.to_le_bytes());
            }
            v.push(self.to.len() as u8);
            for (value, s) in &self.to {
                v.extend(value.to_le_bytes());
                if s.len() < 0xfd { v.push(s.len() as u8) } else { v.push(0xfd); v.extend((s.len() as u16).to_le_bytes()) }
                v.extend(s);
            }
            for _ in &self.from {
                v.extend([1, 1, 0x51]);
            }
            v.extend(self.lock.to_le_bytes());
            v
        }
    }

    const fn c(n: u8) -> (Hash256, u32) {
        (Hash256([n; 32]), 0)
    }

    /// Nothing is left behind of what went
    fn whole(mp: &Mempool) {
        assert_eq!(mp.order.len(), mp.txs.len());
        assert!(mp.order.iter().all(|id| mp.txs.contains_key(id)));
        assert_eq!(mp.bytes, mp.txs.values().map(|t| t.tx.raw.len() as u64).sum::<u64>());
        assert_eq!(mp.usage, mp.txs.values().map(|t| t.memory).sum::<u64>());
        assert_eq!(mp.spent_by.len(), mp.txs.values().map(|t| t.tx.inputs.len()).sum::<usize>());
    }

    #[test]
    fn who_pays_more_takes_the_place() {
        let (mut mp, coins, p) = setup(BTC);
        let a = mp.accept(p, &pay(&[c(1)], &[990_000]).raw(), &coins).unwrap();
        let child = mp.accept(p, &pay(&[(a, 0)], &[970_000]).raw(), &coins).unwrap();
        let other = mp.accept(p, &pay(&[c(2)], &[999_000]).raw(), &coins).unwrap();
        let size = mp.txs[&a].vsize;
        // 10,000 and the child's 20,000, and 0.1 sat/vB for itself
        let least = 30_000 + size.div_ceil(10);
        let e = mp.accept(p, &pay(&[c(1)], &[1_000_000 - least + 1]).raw(), &coins).unwrap_err();
        assert_eq!(e, format!("insufficient fee, rejecting replacement: {} < {least}", least - 1));
        assert_eq!(mp.txs.len(), 3, "nothing went");
        let b = mp.accept(p, &pay(&[c(1)], &[1_000_000 - least]).raw(), &coins).unwrap();
        assert!(mp.txs.contains_key(&b) && mp.txs.contains_key(&other) && !mp.txs.contains_key(&a) && !mp.txs.contains_key(&child));
        assert_eq!(mp.spends(&outkey(&c(1).0, 0)), Some(b));
        whole(&mp);
        // one that replaces both at once
        let d = mp.accept(p, &pay(&[c(1), c(2)], &[1_900_000]).raw(), &coins).unwrap();
        assert_eq!(mp.order, [d]);
        whole(&mp);
        // it cannot build on what it takes the place of
        let e = mp.accept(p, &pay(&[c(1), (d, 0)], &[100_000]).raw(), &coins).unwrap_err();
        assert_eq!(e, "bad-txns-spends-conflicting-tx");
        // on Litecoin the first one stays
        let (mut mp, coins, p) = setup(LTC);
        mp.accept(p, &pay(&[c(1)], &[990_000]).raw(), &coins).unwrap();
        assert_eq!(mp.accept(p, &pay(&[c(1)], &[100_000]).raw(), &coins).unwrap_err(), "txn-mempool-conflict");
    }

    /// Rule 6: more fee in all, but for so many bytes that the miner has less of it
    #[test]
    fn a_big_one_with_a_low_rate_replaces_nothing() {
        let (mut mp, coins, p) = setup(BTC);
        let a = mp.accept(p, &pay(&[c(1)], &[990_000]).raw(), &coins).unwrap();
        let big = pay(&[c(1)], &[980_000]).data(20_000);
        assert_eq!(mp.accept(p, &big.raw(), &coins).unwrap_err(), "replacement-failed, insufficient feerate: does not improve feerate diagram");
        // a transaction whose script fails replaces nothing either
        let mut bad = pay(&[c(1)], &[900_000]).raw();
        let n = bad.len();
        bad[n - 5] = 0x52;
        assert!(mp.accept(p, &bad, &coins).unwrap_err().starts_with("mempool-script-verify-flag-failed"));
        assert_eq!(mp.order, [a]);
        whole(&mp);
    }

    #[test]
    fn sixty_four_wait_together() {
        let (mut mp, coins, p) = setup(BTC);
        let mut last = c(1);
        for i in 1..=64u64 {
            last = (mp.accept(p, &pay(&[last], &[1_000_000 - i * 1_000]).raw(), &coins).unwrap(), 0);
        }
        let next = pay(&[last], &[900_000]).raw();
        let e = mp.accept(p, &next, &coins).unwrap_err();
        // (admin/web/arcade/kit.js knows it by these words)
        assert!(e.starts_with("too-large-cluster") && e.contains("too many unconfirmed ancestors"), "{e}");
        // a block has the first: room for one more
        let first = mp.txs[&mp.order[0]].tx.clone();
        mp.block_connected(&[first]);
        mp.accept(p, &next, &coins).unwrap();
        // siblings count too, and bytes: 101,000 together
        let (mut mp, coins, p) = setup(BTC);
        let top = mp.accept(p, &pay(&[c(1)], &[300_000, 300_000, 300_000]).raw(), &coins).unwrap();
        mp.accept(p, &pay(&[(top, 0)], &[200_000]).data(50_000).raw(), &coins).unwrap();
        assert!(mp.accept(p, &pay(&[(top, 1)], &[200_000]).data(51_000).raw(), &coins).unwrap_err().starts_with("too-large-cluster"));
        mp.accept(p, &pay(&[(top, 2)], &[200_000]).data(50_000).raw(), &coins).unwrap();
        // on Litecoin it ends at 25, as before
        let (mut mp, coins, p) = setup(LTC);
        let mut last = c(1);
        for i in 1..=25u64 {
            last = (mp.accept(p, &pay(&[last], &[1_000_000 - i * 1_000]).raw(), &coins).unwrap(), 0);
        }
        assert!(mp.accept(p, &pay(&[last], &[900_000]).raw(), &coins).unwrap_err().starts_with("too-long-mempool-chain"));
    }

    #[test]
    fn version_3_waits_in_pairs() {
        let (mut mp, coins, p) = setup(BTC);
        let why = |r: Result<Hash256, String>| r.unwrap_err();
        let a = mp.accept(p, &pay(&[c(1)], &[400_000, 400_000]).v3().raw(), &coins).unwrap();
        assert!(why(mp.accept(p, &pay(&[(a, 0)], &[300_000]).raw(), &coins)).contains("another version cannot spend"));
        assert!(why(mp.accept(p, &pay(&[(a, 0)], &[300_000]).v3().data(1_000).raw(), &coins)).contains("child is too big"));
        let b = mp.accept(p, &pay(&[(a, 0)], &[390_000]).v3().raw(), &coins).unwrap();
        assert!(why(mp.accept(p, &pay(&[(b, 0)], &[300_000]).v3().raw(), &coins)).contains("too many ancestors"));
        // the other child takes the place of the first, if it pays more
        assert!(why(mp.accept(p, &pay(&[(a, 1)], &[395_000]).v3().raw(), &coins)).starts_with("insufficient fee"));
        let d = mp.accept(p, &pay(&[(a, 1)], &[380_000]).v3().raw(), &coins).unwrap();
        assert_eq!(mp.order, [a, d]);
        whole(&mp);
        let two = mp.accept(p, &pay(&[c(2)], &[900_000]).raw(), &coins).unwrap();
        assert!(why(mp.accept(p, &pay(&[(two, 0)], &[800_000]).v3().raw(), &coins)).contains("another version"));
        assert!(why(mp.accept(p, &pay(&[c(3)], &[800_000]).v3().data(10_000).raw(), &coins)).contains("too big"));
    }

    /// BIP68 and BIP113 (the tip is at 1,000, its median time past 1,600,000)
    #[test]
    fn lock_times_are_held_against_the_next_block() {
        for policy in [BTC, LTC, Policy { standard: false, ..LTC }] {
            let (mut mp, coins, p) = setup(policy);
            let mut go = |from: u8, sequence: u32, lock: u32| mp.accept(p, &T { sequence, lock, ..pay(&[c(from)], &[900_000]) }.raw(), &coins).err().unwrap_or_default();
            assert_eq!((go(1, 0, 1_000), go(2, 0, 1_001)), (String::new(), "non-final".into()));
            // (sequence 0 alone: no wait at all)
            // a coin of height 200 is 801 blocks deep in the next block
            assert_eq!((go(200, 801, 0), go(201, 801, 0)), (String::new(), "non-BIP68-final, non-final".into()));
            // in units of 512 seconds from the median time past before the coin's block: 801 x 600 seconds for height 200
            let t = |n: u32| 1 << 22 | n;
            assert_eq!((go(199, t(938), 0), go(203, t(939), 0)), (String::new(), "non-BIP68-final, non-final".into()));
        }
        let (mut mp, coins, p) = setup(BTC);
        let mut at = |from: u8, lock: u32| mp.accept(p, &T { lock, ..pay(&[c(from)], &[900_000]) }.raw(), &coins).err().unwrap_or_default();
        // a time as lock counts from 500,000,000 on: this chain's clock is long before it
        assert_eq!(at(1, 500_000_000), "non-final");
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), 100);
        mp.set_policy(BTC, Box::new(|_| Some(1_700_000_000)));
        let mut at = |from: u8, lock: u32| mp.accept(p, &T { lock, ..pay(&[c(from)], &[900_000]) }.raw(), &coins).err().unwrap_or_default();
        assert_eq!((at(1, 1_699_999_999), at(2, 1_700_000_000)), (String::new(), "non-final".into()), "the clock is later, and says nothing");
        // an unconfirmed coin counts as of the next block
        let (mut mp, coins, p) = setup(BTC);
        let a = mp.accept(p, &pay(&[c(1)], &[900_000]).raw(), &coins).unwrap();
        assert_eq!(mp.accept(p, &T { sequence: 1, ..pay(&[(a, 0)], &[800_000]) }.raw(), &coins).unwrap_err(), "non-BIP68-final, non-final");
    }

    /// Where the nodes do not ask for it (Litecoin's testnet), anything goes as before
    #[test]
    fn standard_is_asked_only_where_the_nodes_do() {
        // (four of them: below 82 bytes nobody takes it, standard or not)
        let odd = T { to: vec![(200_000, vec![0x51]); 4], ..pay(&[c(1)], &[]) }.raw();
        let (mut mp, coins, p) = setup(LTC);
        assert_eq!(mp.accept(p, &odd, &coins).unwrap_err(), "scriptpubkey");
        let (mut mp, coins, p) = setup(Policy { standard: false, ..LTC });
        mp.accept(p, &odd, &coins).unwrap();
        // the strict script flags are asked everywhere: two things left on the stack
        let (mut mp, mut coins, p) = setup(Policy { standard: false, ..LTC });
        coins.0.insert(outkey(&Hash256([251; 32]), 0), Coin { value: 1_000_000, height: 5, coinbase: false, pegout: false, script: vec![0x51, 0x51] });
        let mut two = pay(&[(Hash256([251; 32]), 0)], &[900_000]).raw();
        let n = two.len();
        two.drain(n - 7..n - 4);
        two.drain(4..6);
        assert!(mp.accept(p, &two, &coins).unwrap_err().starts_with("mempool-script-verify-flag-failed"));
    }

    /// A full mempool lets go of what would be mined last, and whoever comes next pays more than that
    #[test]
    fn a_full_one_lets_go_of_the_last_chunk() {
        let (mut mp, coins, p) = setup(BTC);
        // the parent pays little, its child for both; the third pays less than they do together
        let a = mp.accept(p, &pay(&[c(1)], &[999_900]).raw(), &coins).unwrap();
        let b = mp.accept(p, &pay(&[(a, 0)], &[950_000]).raw(), &coins).unwrap();
        let low = mp.accept(p, &pay(&[c(2)], &[999_000]).raw(), &coins).unwrap();
        let (fee, size) = (mp.txs[&low].fee as f64, mp.txs[&low].weight as f64 / 4.0);
        mp.max_usage = mp.usage - 1;
        mp.trim();
        assert_eq!(mp.order, [a, b]);
        assert!((mp.floor - (fee / size + 0.1)).abs() < 1e-6);
        whole(&mp);
        // then the two together
        mp.max_usage = 1;
        mp.trim();
        assert!(mp.txs.is_empty());
        whole(&mp);
    }
}

/// MWEB in the mempool (Litecoin): transactions built in the browser (mwebtx.js), checked as Litecoin does
#[cfg(test)]
mod mweb_tests {
    use super::*;

    fn load(n: &str) -> Vec<u8> {
        let p = format!("{}/../mwebzkp/testdata/{n}", env!("CARGO_MANIFEST_DIR"));
        let s = std::fs::read_to_string(p).unwrap();
        (0..s.trim().len()).step_by(2).map(|i| u8::from_str_radix(&s.trim()[i..i + 2], 16).unwrap()).collect()
    }

    struct Coins(HashMap<OutKey, Coin>);
    impl CoinSource for Coins {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            200
        }
    }
    /// the MWEB coins: the inputs' own (commitment, Ko), as the index would have them
    struct Mw(HashMap<[u8; 32], ([u8; 33], [u8; 33])>, std::sync::atomic::AtomicU32);
    impl MwebCoins for Mw {
        fn height(&self) -> u32 {
            self.1.load(std::sync::atomic::Ordering::SeqCst)
        }
        fn mweb_coin(&self, id: &[u8; 32]) -> Option<([u8; 33], [u8; 33])> {
            self.0.get(id).copied()
        }
    }

    fn only(mw: &[u8]) -> Vec<u8> {
        [&[2, 0, 0, 0, 0, 8, 0, 0, 1][..], mw, &[0; 4]].concat()
    }

    fn setup(known: bool) -> (Mempool, Coins) {
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), 1000);
        let mut m = HashMap::new();
        if known {
            for n in ["js-mweb-to-mweb.hex", "js-pegout.hex"] {
                for i in chaind_mwebzkp::parse(&load(n)).unwrap().inputs {
                    m.insert(i.output_id, (i.commit, i.ko));
                }
            }
        }
        mp.set_mweb(Arc::new(Mw(m, 200.into())));
        let mut c = HashMap::new();
        c.insert(outkey(&Hash256([7; 32]), 0), Coin { value: 30_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] });
        (mp, Coins(c))
    }

    #[test]
    fn mweb_to_mweb_is_taken_and_leaves_with_its_kernel() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        assert!(p.format.mweb);
        let mw = load("js-mweb-to-mweb.hex");
        let t = chaind_mwebzkp::parse(&mw).unwrap();
        // the coin it spends not known (yet): set aside as any other
        let (mut mp, coins) = setup(false);
        assert_eq!(mp.accept(p, &only(&mw), &coins).unwrap_err(), MISSING);
        let (mut mp, coins) = setup(true);
        let id = mp.accept(p, &only(&mw), &coins).unwrap();
        assert_eq!(id.0, chaind_mwebzkp::mweb_txid(&mw));
        assert_eq!((mp.txs[&id].fee, mp.txs[&id].vsize), (3_900, 0), "it takes no room in the block's own part");
        assert_eq!(mp.accept(p, &only(&mw), &coins).unwrap_err(), "txn-already-in-mempool");
        // the same coin spent again (the peg-out spends it too): conflict
        assert_eq!(mp.accept(p, &only(&load("js-pegout.hex")), &coins).unwrap_err(), "txn-mempool-conflict");
        // the MWEB index takes the block with its kernel: gone
        mp.mweb_confirmed(&t.kernel_ids(), &[]);
        assert!(mp.txs.is_empty() && mp.mw_spent.is_empty() && mp.mw_kernels.is_empty());
        // a changed byte: refused
        let mut bad = mw.clone();
        bad[64 + 1 + 1 + 32 + 33 + 33 + 33 + 5] ^= 1;
        assert!(mp.accept(p, &only(&bad), &coins).is_err());
    }

    /// After a start (or a reorg) an MWEB transaction is checked when the MWEB index is where the coins are, not before; what
    /// may build on it waits with it, everything else is there at once
    #[test]
    fn what_has_an_mweb_part_comes_back_after_the_mweb_index() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let (mut mp, mut coins) = setup(true);
        let pay = |on: [u8; 32], value: u64| {
            let out = [&value.to_le_bytes()[..], &[1, 0x51]].concat();
            [&[2, 0, 0, 0, 1][..], &on, &[0; 5], &[0xfe, 0xff, 0xff, 0xff, 1], &out, &[0; 4]].concat()
        };
        let mw = mp.accept(p, &only(&load("js-mweb-to-mweb.hex")), &coins).unwrap();
        let plain = mp.accept(p, &pay([7; 32], 29_000_000), &coins).unwrap();
        coins.0.insert(outkey(&Hash256([8; 32]), 0), Coin { value: 9_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] });
        let orphan = mp.accept(p, &pay([8; 32], 8_000_000), &coins).unwrap();
        coins.0.remove(&outkey(&Hash256([8; 32]), 0));
        let file = std::env::temp_dir().join(format!("chaind-mempool-mweb-{}", std::process::id()));
        assert_eq!(mp.save(&file).unwrap(), 3);
        let (mut new, _) = setup(true);
        let at = Arc::new(Mw(HashMap::new(), 199.into()));
        let real = new.mweb.take().unwrap();
        new.set_mweb(at.clone());
        new.load(p, &file).unwrap();
        let soon = Instant::now() + std::time::Duration::from_secs(60);
        assert_eq!(new.bring_back(p, &coins, soon), (false, Some((1, 1, 2))));
        assert_eq!(new.order, vec![plain]);
        // that is enough for the fees; nobody is asked for the others, and the file stays for them
        assert!(new.loaded() && new.comes(&mw) && new.comes(&orphan) && file.exists());
        assert_eq!(new.bring_back(p, &coins, soon), (false, None));
        assert_eq!(new.save(&file).unwrap(), 3, "a stop now loses none");
        // the MWEB index is there
        new.set_mweb(real);
        assert_eq!(new.bring_back(p, &coins, soon), (false, Some((1, 2, 0))));
        assert_eq!(new.order, vec![plain, mw]);
        assert!(!new.comes(&orphan) && !file.exists());
        // ... with a block that has it: not taken again
        let (mut new, _) = setup(false);
        new.comes_back(mw, only(&load("js-mweb-to-mweb.hex")), now(), true);
        assert_eq!(new.bring_back(p, &coins, soon), (false, Some((0, 1, 0))));
    }

    /// GetTransactionWeight: a peg-out output counts as a CTxOut x 4 at the relay rate, on top of 100 per weight
    #[test]
    fn pegout_pays_its_output_bytes_too() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let (mut mp, coins) = setup(true);
        assert_eq!(mp.accept(p, &only(&load("js-pegout.hex")), &coins).unwrap_err(), "min relay fee not met: 2200 < 2231 (66: insufficient priority)");
    }

    /// What Litecoin Core 24 asks besides: outputs that are frozen, kernels that are locked
    #[test]
    fn a_frozen_output_and_a_locked_kernel_are_refused() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let mw = load("js-mweb-to-mweb.hex");
        let policy = |frozen: &'static [[u8; 32]]| Policy { standard: true, max_version: 2, min_size: 82, dust_per_kb: 30_000, legacy_sigops: None, anchor: false, truc: false, replace: None, cluster: None, frozen };
        let time = || Box::new(|h| Some(600 * h));
        let (mut mp, coins) = setup(true);
        mp.set_policy(policy(&[[9; 32]]), time());
        mp.accept(p, &only(&mw), &coins).unwrap();
        let (mut mp, coins) = setup(true);
        let id = chaind_mwebzkp::parse(&mw).unwrap().inputs[0].output_id;
        mp.set_policy(policy(Box::leak(vec![id].into_boxed_slice())), time());
        assert_eq!(mp.accept(p, &only(&mw), &coins).unwrap_err(), "bad-txns-frozen-mweb-output");
        // the same kernel with a lock height behind its fee (its signature no longer fits: that is asked later). The next
        // block is 201.
        let k = chaind_mwebzkp::parse(&mw).unwrap().kernels[0].clone();
        let fee = [0x9d, 0x3c]; // 3,900 as Litecoin writes it
        let at = mw.windows(3).rposition(|w| w[0] == k.features && w[1..] == fee).unwrap();
        let locked = |l: [u8; 2]| [&mw[..at], &[k.features | 8], &fee, &l, &mw[at + 3..]].concat();
        let (mut mp, coins) = setup(true);
        mp.set_policy(policy(&[]), time());
        assert_eq!(mp.accept(p, &only(&locked([0x80, 0x4a])), &coins).unwrap_err(), "non-final", "202");
        assert!(mp.accept(p, &only(&locked([0x80, 0x49])), &coins).unwrap_err().starts_with("bad-mweb-txn"), "201");
    }

    #[test]
    fn pegin_needs_its_output_and_its_mweb_part() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let (mut mp, coins) = setup(true);
        let mw = load("js-pegin.hex");
        let kid = load("js-pegin.kernel");
        let canon = |amount: u64| -> Vec<u8> {
            let mut v = vec![2, 0, 0, 0, 1];
            v.extend([7u8; 32]);
            v.extend(0u32.to_le_bytes());
            v.push(0);
            v.extend(0xffff_fffeu32.to_le_bytes());
            v.push(2);
            v.extend(amount.to_le_bytes());
            v.extend([34, 0x59, 0x20]);
            v.extend(&kid);
            v.extend(9_000_000u64.to_le_bytes());
            v.extend([1, 0x51]);
            v
        };
        let with = |c: Vec<u8>| -> Vec<u8> { [&c[..4], &[0, 8], &c[4..], &[1], &mw, &[0; 4]].concat() };
        // without the MWEB part: refused (Core: pegin-count-mismatch)
        let plain = [canon(20_000_000), vec![0; 4]].concat();
        assert_eq!(mp.accept(p, &plain, &coins).unwrap_err(), "pegin-count-mismatch");
        // another amount than the kernel's
        assert_eq!(mp.accept(p, &with(canon(19_000_000)), &coins).unwrap_err(), "pegin-mismatch");
        // right: taken, its txid is that of the canonical part, the fee both parts
        let raw = with(canon(20_000_000));
        let id = mp.accept(p, &raw, &coins).unwrap();
        assert_eq!(id, Tx::parse_with(&[canon(20_000_000), vec![0; 4]].concat(), &p.format).unwrap().txid);
        assert_eq!(mp.txs[&id].fee, 1_000_000 + 2_100);
        assert!(mp.txs[&id].mweb.as_ref().is_some_and(|m| !m.only));
        // the block has it without the MWEB part: it leaves by its txid
        mp.block_connected(&[Tx::parse_with(&[canon(20_000_000), vec![0; 4]].concat(), &p.format).unwrap()]);
        assert!(mp.txs.is_empty() && mp.mw_kernels.is_empty());
    }
}
