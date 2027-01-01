//! MWEB in chaind (user 2026-12-21, plan /state/log/mweb-plan-2026-12-21.md): the box keeps every public MWEB datum
//! (outputs with what a wallet needs to scan them, the outputs spent, the kernels) per block; a wallet gets all of it
//! and scans it itself with its scan key; no key ever reaches the box. Testnet first (ltctest, chain.conf mweb=on).

pub mod mmr;
pub mod parse;
pub mod rpc;
pub mod run;
pub mod store;

pub use run::FROZEN;

use chaind_core::config::ChainConf;
use chaind_core::txindex::TxIndex;
use chaind_core::ChainView;
use std::sync::Arc;
use std::time::Duration;


pub struct Mw {
    pub store: Arc<store::Store>,
    /// the chain (best chain ids for `prev`, the header tip)
    pub view: ChainView,
}

/// chain.conf `mweb=on`, only on a chain with MWEB (Err: a bad value)
pub fn wanted(view: &ChainView, conf: &ChainConf) -> Result<bool, String> {
    let Some(v) = conf.get("mweb") else { return Ok(false) };
    let on = match v.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "yes" | "true" => true,
        "off" | "0" | "no" | "false" => false,
        _ => return Err(format!("chain.conf: mweb={v}: on or off")),
    };
    if on && !view.params.format.mweb {
        return Err(format!("chain.conf: mweb=on, but {} has no MWEB", view.params.key));
    }
    Ok(on)
}

pub fn open(view: &ChainView) -> Result<Arc<Mw>, String> {
    let store = Arc::new(store::Store::open(&view.dir.join("mweb.rocks"))?);
    Ok(Arc::new(Mw { store, view: view.clone() }))
}

/// The mempool's MWEB coins: unspent outputs as the index has them. On the store alone, never on `Mw`: `Mw` holds the chain
/// and with it the mempool, and in that circle a chain switched off kept its databases open (2026-12-24)
impl chaind_core::mempool::MwebCoins for store::Store {
    fn height(&self) -> u32 {
        self.env.read_txn().ok().and_then(|r| self.done(&r).ok()).map_or(0, |d| d.0)
    }
    fn mweb_coin(&self, id: &[u8; 32]) -> Option<([u8; 33], [u8; 33])> {
        let r = self.env.read_txn().ok()?;
        self.coin(&r, id).ok().flatten()
    }
}

impl Mw {
    pub fn call(&self, method: &str, p: &[serde_json::Value]) -> Option<Result<serde_json::Value, String>> {
        rpc::call(&self.store, &self.view, method, p)
    }
}

struct On {
    view: ChainView,
    tx: Arc<TxIndex>,
    rules: Option<run::Rules>,
}

impl run::Chain for On {
    fn stopping(&self) -> bool {
        self.view.stopping()
    }
    fn indexed(&self) -> u32 {
        self.tx.done().0
    }
    fn block(&self, h: u32) -> Option<Vec<u8>> {
        self.view.block(h)
    }
    fn id_at(&self, h: u32) -> Option<arcade_chain::Hash256> {
        self.view.id_at(h)
    }
    fn format(&self) -> &arcade_chain::Format {
        &self.view.params.format
    }
    fn say(&self, s: &str) {
        chaind_core::log::log(&self.view.chain, s)
    }
    fn wait(&self, d: Duration) {
        self.view.wait_for_blocks(d)
    }
    fn confirmed(&self, kernels: &[[u8; 32]], spent: &[[u8; 32]]) {
        self.view.mempool.lock().unwrap().mweb_confirmed(kernels, spent);
    }
    fn rules(&self) -> Option<&run::Rules> {
        self.rules.as_ref()
    }
    fn mweb_from(&self) -> Option<u32> {
        self.view.params.block_rules.and_then(|r| r.mweb_from)
    }
    fn again(&self, h: u32, id: arcade_chain::Hash256, good: &dyn Fn(&arcade_chain::Block) -> Result<(), String>) -> Result<(), String> {
        self.view.blocks_out.again(h, id, good)
    }
    fn status(&self, done: u32, error: Option<String>) {
        if error.is_none() {
            self.view.index_at("mweb", done, 0);
        }
        self.view.index_error("mweb", error);
    }
}

/// The thread, behind the txindex; `rules`: what else a block's MWEB part has to keep goes into the log
pub fn spawn(view: &ChainView, mw: &Arc<Mw>, tx: &Arc<TxIndex>, rules: bool) -> Result<std::thread::JoinHandle<()>, String> {
    let on = On { view: view.clone(), tx: tx.clone(), rules: rules.then(|| run::Rules::of(&view.chain)) };
    let mw = mw.clone();
    std::thread::Builder::new().name(format!("{}-mweb", view.chain)).spawn(move || run::run(&mw.store, &on)).map_err(|e| e.to_string())
}
