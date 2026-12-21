//! MWEB in chaind (user 2026-12-21, plan /state/log/mweb-plan-2026-12-21.md): the box keeps every public MWEB datum
//! (outputs with what a wallet needs to scan them, the outputs spent, the kernels) per block; a wallet gets all of it
//! and scans it itself with its scan key; no key ever reaches the box. Testnet first (ltctest, chain.conf mweb=on).

pub mod parse;
pub mod rpc;
pub mod run;
pub mod store;

use chaind_core::config::ChainConf;
use chaind_core::txindex::TxIndex;
use chaind_core::ChainView;
use std::sync::Arc;
use std::time::Duration;

/// The first block with an extension block (testnet4: 2,215,584, arcade-chain testdata; elsewhere from 0, blocks
/// without one hold nothing)
pub fn first_of(chain: &str) -> u32 {
    match chain {
        "ltctest" => 2_215_584,
        _ => 0,
    }
}

pub struct Mw {
    pub store: Arc<store::Store>,
    pub first: u32,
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
    Ok(Arc::new(Mw { store, first: first_of(&view.chain) }))
}

impl Mw {
    pub fn call(&self, method: &str, p: &[serde_json::Value]) -> Option<Result<serde_json::Value, String>> {
        rpc::call(&self.store, self.first, method, p)
    }
}

struct On {
    view: ChainView,
    tx: Arc<TxIndex>,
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
    fn status(&self, done: u32, error: Option<String>) {
        if error.is_none() {
            self.view.index_at("mweb", done, 0);
        }
        self.view.index_error("mweb", error);
    }
}

/// The thread, behind the txindex
pub fn spawn(view: &ChainView, mw: &Arc<Mw>, tx: &Arc<TxIndex>) -> Result<std::thread::JoinHandle<()>, String> {
    let on = On { view: view.clone(), tx: tx.clone() };
    let mw = mw.clone();
    std::thread::Builder::new().name(format!("{}-mweb", view.chain)).spawn(move || run::run(&mw.store, mw.first, &on)).map_err(|e| e.to_string())
}
