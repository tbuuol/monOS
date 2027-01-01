//! The line between the core and a chain module.
//!
//! A module is everything one chain has of its own: its parameters, and what it does with the blocks the core has
//! put on disk (its index run, staking, its own database, its own RPC methods). The core offers it a `ChainView`:
//! read access to the headers and raw blocks, a stop flag, the memory pool and a place to say how far it has got.
//! The module never touches the network and the core never looks inside a module.

use crate::config::ChainConf;
use crate::ram::Pool;
use crate::store::ChainStore;
use arcade_chain::params::ChainParams;
use arcade_chain::pow::U256;
use arcade_chain::{Hash256, Header};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// What a chain module offers the core.
pub trait ChainModule: Send + Sync {
    /// The module's name, as the chain list names it ("ltc").
    fn name(&self) -> &'static str;

    /// The parameters of the chain `chain` (the list's name, e.g. "ltctest"): None if this module has no such chain.
    fn params(&self, chain: &str) -> Option<&'static ChainParams>;

    /// The least fee per 1000 vbytes a transaction pays to be taken into the mempool and passed on (what the coin's own
    /// nodes relay from), for every chain `params` knows. It is the module's to say: the core has no value of its own and
    /// no setting for it (user 2026-12-24).
    fn min_fee_per_kb(&self, chain: &str) -> Option<u64>;

    /// What the module says of the chain's headers beyond the core's own rules (Kotia: mined and staked blocks in one
    /// chain, and what each of them counts). None: the core's rules are all there is, and it reckons the work itself.
    fn header_rules(&self, _chain: &str) -> Option<Arc<dyn HeaderRules>> {
        None
    }

    /// What the chain's own nodes ask of a transaction that waits for a block, beyond the core's checks.
    fn policy(&self, _chain: &str) -> Option<crate::standard::Policy> {
        None
    }

    /// What its nodes check of a transaction by a rule of their own, if the chain has one
    fn pool_rule(&self, _chain: &str) -> Option<crate::mempool::PoolRule> {
        None
    }

    /// Start the module's work for this chain. Returns at once with its threads (they end when `view.stopping()`; the
    /// core waits for them) and, if the module answers RPC methods of its own, the object that answers them.
    /// `view.dir` is the chain's directory (the module keeps its database below it).
    fn start(&self, chain: &str, view: ChainView, conf: &ChainConf) -> Result<ModuleRun, String>;
}

/// Reads a header of the best chain, with its id, by its height.
pub type HeaderAt<'a> = &'a dyn Fn(u32) -> Option<(Hash256, Header)>;

/// Why a header is not taken.
#[derive(Debug)]
pub enum Refused {
    /// it breaks a rule: whoever sent it is wrong
    Broken(String),
    /// its time has not come by our clock: it may be taken in a moment, and nobody is to blame
    Early(String),
}

/// A chain's own header rules. The core asks them after its own, while it holds the lock on the header chain.
pub trait HeaderRules: Send + Sync {
    /// The rules for headers one after the other on top of the block at `height` of the best chain.
    fn on_top_of(&self, height: u32, at: HeaderAt) -> Result<Box<dyn HeaderRun + '_>, String>;
    /// What a header adds to its chain: the branch with the most work is the best one.
    fn work(&self, h: &Header) -> U256;
    /// No header is taken that lies this many blocks or more below the end of the chain we have.
    fn max_reorg(&self) -> u32;
    /// The best chain is another one now, up to height `tip` (also once at the start).
    fn changed(&self, tip: u32, at: HeaderAt);
    /// From this height on the blocks have witnesses: they are asked only from peers that have them too.
    /// u32::MAX: that is not known yet.
    fn witness_from(&self) -> u32;
}

/// Headers of one branch, each on top of the one before.
pub trait HeaderRun {
    fn next(&mut self, id: &Hash256, h: &Header) -> Result<(), Refused>;
}

/// A module's running work for one chain.
pub struct ModuleRun {
    pub handles: Vec<std::thread::JoinHandle<()>>,
    pub rpc: Option<Arc<dyn ChainRpc>>,
    /// the confirmed coins, for the mempool's checks (None: the chain takes no unconfirmed transactions)
    pub coins: Option<Arc<dyn crate::mempool::CoinSource>>,
    /// the transaction index, for gettxout's "version" (None: the module keeps none)
    pub txindex: Option<Arc<crate::txindex::TxIndex>>,
}

/// An RPC error as Core reports it: code, message.
pub type RpcError = (i64, String);

/// RPC methods a module answers itself (its index: e.g. the coins of an address). The core asks the module first; a
/// method the module does not know (None) the core answers, or reports as unknown.
pub trait ChainRpc: Send + Sync {
    fn call(&self, method: &str, params: &[serde_json::Value]) -> Option<Result<serde_json::Value, RpcError>>;

    /// The methods of the module that the share port may answer too (reads only).
    fn shared(&self) -> &'static [&'static str] {
        &[]
    }
}

/// The three stages of a chain.
///
/// - `Init`: the first big sync. Strictly one after the other: first the headers up to where the peers have no more,
///   then the raw blocks up to them, and again until nothing new comes. A module does not index yet.
/// - `Live`: headers and raw blocks are on the current height. The core follows the tip; the module's index run is
///   allowed now and catches up on what is on disk.
/// - `Synchron`: Live, and the module has indexed everything that is on disk (index = blocks = headers).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Init,
    Live,
    Synchron,
}

impl Stage {
    pub fn name(self) -> &'static str {
        match self {
            Stage::Init => "init",
            Stage::Live => "live",
            Stage::Synchron => "synchron",
        }
    }
}

/// Where an index of its own stands. `lag`: how far behind the blocks on disk it stays on purpose when it has caught
/// up (Ord: its confirmations); `error`: why it stopped, until a piece goes through again.
#[derive(Clone, Debug, Default)]
pub struct IndexState {
    pub height: u32,
    pub lag: u32,
    pub error: Option<String>,
}

/// Progress both sides report and the module waits on.
#[derive(Default)]
pub struct Progress {
    pub htip: AtomicU32,
    pub stored: AtomicU32,
    /// set by the module: the highest block it has processed
    pub indexed: AtomicU32,
    /// the highest block the module's index has taken in, also when it is not written yet (a rebuild collects many
    /// blocks in memory first): for the monitor (plan monitor-ram-index 2026-12-12); never below `indexed`
    pub indexed_ram: AtomicU32,
    /// The raw stage the core persists: false = Init, true = Live (Synchron is not stored: it is worked out, see `stage`).
    pub live: AtomicBool,
    /// Init only: 0 = headers (until the peers have no more), 1 = blocks up to `phase_target`. They run one after the other.
    pub init_phase: std::sync::atomic::AtomicU8,
    pub phase_target: AtomicU32,
    /// the height at which the chain went Live: blocks up to it are history (their scripts are not run, the proof of
    /// work is trusted, as with assume-valid); every block above it is checked in full
    pub live_at: AtomicU32,
    pub stop: AtomicBool,
    wake: (Mutex<()>, Condvar),
    /// The last time a peer answered our getheaders with nothing newer, and the tip it was asked about. A tip no peer
    /// has confirmed lately may be stale (we hear nobody): the staker sends nothing on it (Kotia, 2026-12-01).
    confirmed: Mutex<Option<(std::time::Instant, Hash256)>>,
    /// The indexes of their own beside the module's (txindex, Omni, Ord ...): where each stands, for
    /// getblockchaininfo and the monitor's chain tiles (2026-12-11)
    pub indexes: Mutex<std::collections::BTreeMap<String, IndexState>>,
    /// Security fix 2026-12-20 (B-01): the height of a stored block the module found breaking the chain's rules, and
    /// why; the core drops its branch (sync.rs heal / discard_from)
    pub(crate) unusable: Mutex<Option<(u32, String)>>,
}

impl Progress {
    /// The block the module reported unusable, once (sync.rs takes it)
    pub fn take_unusable(&self) -> Option<(u32, String)> {
        self.unusable.lock().unwrap().take()
    }

    /// The stage now: Init until the core says Live; Live becomes Synchron while the module's index has caught up
    /// with every block on disk and the blocks with every header.
    pub fn stage(&self) -> Stage {
        if !self.live.load(Ordering::SeqCst) {
            return Stage::Init;
        }
        let (h, s, i) = (self.htip.load(Ordering::SeqCst), self.stored.load(Ordering::SeqCst), self.indexed.load(Ordering::SeqCst));
        if s >= h && i >= s {
            Stage::Synchron
        } else {
            Stage::Live
        }
    }

    /// A peer has nothing newer than this tip (the header thread, on an empty answer).
    pub fn confirm(&self, tip: Hash256) {
        *self.confirmed.lock().unwrap() = Some((std::time::Instant::now(), tip));
    }

    /// Has a peer confirmed this very tip within `max`? Err says why not.
    pub fn tip_confirmed(&self, tip: Hash256, max: Duration) -> Result<(), String> {
        match *self.confirmed.lock().unwrap() {
            None => Err("no peer has confirmed a tip yet".into()),
            Some((_, t)) if t != tip => Err("no peer has confirmed this tip yet".into()),
            Some((at, _)) if at.elapsed() > max => Err(format!("last confirmed by a peer {} s ago", at.elapsed().as_secs())),
            Some(_) => Ok(()),
        }
    }

    pub fn wake(&self) {
        let _g = self.wake.0.lock().unwrap();
        self.wake.1.notify_all();
    }

    fn wait(&self, d: Duration) {
        let g = self.wake.0.lock().unwrap();
        // a stop wakes everybody once: who comes to wait after that must not (one that had just seen new blocks slept on for
        // a minute, 2026-12-27)
        if !self.stop.load(Ordering::SeqCst) {
            let _ = self.wake.1.wait_timeout(g, d).unwrap();
        }
    }
}

/// A block the module made (Kotia's staker) going out to the coin's network: the engine wires it to the chain's
/// connections (net.rs). Checked first (it must parse and match its own header), then sent to every connected peer; it
/// enters our own chain the usual way, when the peers announce it back.
#[derive(Default)]
pub struct BlockOut {
    relay: Mutex<Option<Arc<crate::net::Net>>>,
}

impl BlockOut {
    pub fn set(&self, r: Arc<crate::net::Net>) {
        *self.relay.lock().unwrap() = Some(r);
    }
    /// Send a finished block. Ok(peers it went to) or why not.
    pub fn send(&self, raw: &[u8]) -> Result<usize, String> {
        let r = self.relay.lock().unwrap().clone().ok_or("this chain sends no blocks (its module gives no coins)")?;
        r.send_block(raw)
    }
    /// The block at `height` once more, from another peer: the module found the copy on disk not whole, in what the
    /// block's hash does not cover. The first copy that passes `good` takes its place (net/again.rs). Takes as long as the
    /// peers take (at most 8 x 20 s). Err: why the copy on disk stays.
    pub fn again(&self, height: u32, id: Hash256, good: &dyn Fn(&arcade_chain::Block) -> Result<(), String>) -> Result<(), String> {
        let r = self.relay.lock().unwrap().clone().ok_or("this chain has no peers to ask (its module gives no coins)")?;
        r.block_again(height, id, good)
    }
}

/// What the core offers a module for one chain.
#[derive(Clone)]
pub struct ChainView {
    pub chain: String,
    pub params: &'static ChainParams,
    pub dir: PathBuf,
    pub store: Arc<ChainStore>,
    pub progress: Arc<Progress>,
    pub mem: Arc<Pool>,
    /// the chain's unconfirmed transactions (the core relays them; the module confirms them away and reads them)
    pub mempool: Arc<Mutex<crate::mempool::Mempool>>,
    /// blocks the module made, out to the network (see BlockOut)
    pub blocks_out: Arc<BlockOut>,
}

impl ChainView {
    pub fn stopping(&self) -> bool {
        self.progress.stop.load(Ordering::Relaxed)
    }
    pub fn htip(&self) -> u32 {
        self.progress.htip.load(Ordering::SeqCst)
    }
    /// The highest height whose raw block is on disk, in order from the start.
    pub fn stored(&self) -> u32 {
        self.progress.stored.load(Ordering::SeqCst)
    }
    pub fn stage(&self) -> Stage {
        self.progress.stage()
    }
    /// The module may index only from stage Live on (Live or Synchron); in Init it waits and holds no memory.
    pub fn is_live(&self) -> bool {
        self.progress.stage() != Stage::Init
    }
    /// The height at which the chain went Live: blocks up to it are history, blocks above it are checked in full.
    pub fn live_at(&self) -> u32 {
        self.progress.live_at.load(Ordering::SeqCst)
    }
    /// A raw block of the best chain, up to `stored` only (what lies above in the files is not on the best chain).
    pub fn block(&self, height: u32) -> Option<Vec<u8>> {
        if height > self.stored() {
            return None;
        }
        self.store.block(height)
    }
    /// A raw block of the best chain from byte `off` to its end (the txindex reads one transaction)
    pub fn block_from(&self, height: u32, off: u32) -> Option<Vec<u8>> {
        if height > self.stored() {
            return None;
        }
        self.store.block_from(height, off)
    }
    /// A block id of the best chain, up to the best header only: after a reorg to a shorter branch with more work, the
    /// file still holds old headers above the tip, and a module must not take them for the chain.
    pub fn id_at(&self, height: u32) -> Option<Hash256> {
        if height > self.htip() {
            return None;
        }
        self.store.id_at(height)
    }
    pub fn header(&self, height: u32) -> Option<Header> {
        if height > self.htip() {
            return None;
        }
        self.store.header(height).map(|x| x.1)
    }
    /// An index of its own reports its height (and the blocks it stays behind on purpose)
    pub fn index_at(&self, name: &str, height: u32, lag: u32) {
        let mut m = self.progress.indexes.lock().unwrap();
        let s = m.entry(name.to_string()).or_default();
        s.height = height;
        s.lag = lag;
    }
    /// ... that it has stopped (Some: why) or goes on again (None)
    pub fn index_error(&self, name: &str, error: Option<String>) {
        self.progress.indexes.lock().unwrap().entry(name.to_string()).or_default().error = error;
    }
    pub fn set_indexed(&self, height: u32) {
        self.progress.indexed.store(height, Ordering::SeqCst);
        self.progress.indexed_ram.store(height, Ordering::SeqCst);
    }
    /// The index has taken in block `height`, not written yet (getblockchaininfo `indexed_ram`)
    pub fn set_indexed_ram(&self, height: u32) {
        self.progress.indexed_ram.store(height, Ordering::SeqCst);
    }
    /// Security fix 2026-12-20 (B-01): the block at `height` (above what the module has indexed) breaks the chain's
    /// rules. The core drops the branch from there and does not take that header again for a while; the module
    /// then waits for the blocks of another branch as usual.
    pub fn block_unusable(&self, height: u32, why: &str) {
        *self.progress.unusable.lock().unwrap() = Some((height, why.to_string()));
    }
    /// Sleep until the core has stored more blocks, the chain is stopped, or `d` has passed.
    pub fn wait_for_blocks(&self, d: Duration) {
        self.progress.wait(d);
    }
    /// The module has work (or has not): the pool counts the chain for its floor only while someone has.
    pub fn set_busy(&self, busy: bool) {
        self.mem.set_active(&self.chain, "module", busy);
    }
    /// Is our tip the network's, as far as we can tell: a peer confirmed it (nothing newer) within `max`.
    pub fn tip_fresh(&self, max: Duration) -> Result<(), String> {
        let tip = self.store.id_at(self.htip()).ok_or("no tip")?;
        self.progress.tip_confirmed(tip, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tip_counts_as_fresh_only_when_a_peer_confirmed_it_lately() {
        let p = Progress::default();
        let (a, b) = (Hash256([1; 32]), Hash256([2; 32]));
        assert!(p.tip_confirmed(a, Duration::from_secs(120)).is_err()); // nobody yet
        p.confirm(a);
        assert!(p.tip_confirmed(a, Duration::from_secs(120)).is_ok());
        assert!(p.tip_confirmed(b, Duration::from_secs(120)).is_err()); // a newer tip of ours: not confirmed yet
        std::thread::sleep(Duration::from_millis(5));
        assert!(p.tip_confirmed(a, Duration::from_millis(1)).is_err()); // too long ago
        p.confirm(b);
        assert!(p.tip_confirmed(b, Duration::from_secs(120)).is_ok());
        assert!(p.tip_confirmed(a, Duration::from_secs(120)).is_err());
    }

    /// Whoever waits when the stop comes is woken, and nobody starts to wait after it
    #[test]
    fn a_stop_ends_every_wait() {
        let p = std::sync::Arc::new(Progress::default());
        let q = p.clone();
        let waits = std::thread::spawn(move || q.wait(Duration::from_secs(60)));
        std::thread::sleep(Duration::from_millis(50));
        let t = std::time::Instant::now();
        p.stop.store(true, Ordering::SeqCst);
        p.wake();
        waits.join().unwrap();
        p.wait(Duration::from_secs(60));
        assert!(t.elapsed() < Duration::from_secs(20));
    }
}

/// Lower the scheduling priority of the calling thread by `n` (nice; Linux: per thread). For work that should give way,
/// e.g. Ord's optional parts (user 2026-12-13)
pub fn nice_thread(n: i32) {
    // SAFETY: plain syscalls on the calling thread
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        let now = libc::getpriority(libc::PRIO_PROCESS, tid);
        libc::setpriority(libc::PRIO_PROCESS, tid, now + n);
    }
}
