//! MoonBrix on this module's chains (plan 2026-12-18, S2/S3): only when chain.conf says `moonbrix=on`. Its own
//! database (`<chain dir>/moonbrix.rocks`) and thread, behind the txindex; it reads the raw blocks itself and finds
//! senders through the txindex.

use chaind_core::config::ChainConf;
use chaind_core::txindex::TxIndex;
use chaind_core::ChainView;
use chaind_moonbrix::run::{Chain, Lookup};
use chaind_moonbrix::store::Store;
use chaind_moonbrix::Net;
use std::sync::Arc;
use std::time::Duration;

/// The chain's MoonBrix net, when it runs here and is switched on
pub fn net(view: &ChainView, conf: &ChainConf) -> Option<&'static Net> {
    let on = matches!(conf.get("moonbrix").map(str::to_ascii_lowercase).as_deref(), Some("on" | "1" | "yes" | "true"));
    on.then(|| chaind_moonbrix::net_of(view.params.key)).flatten()
}

pub fn open(view: &ChainView) -> Result<Arc<Store>, String> {
    Store::open(&view.dir.join("moonbrix.rocks")).map(Arc::new)
}

struct On {
    view: ChainView,
    tx: Arc<TxIndex>,
}

impl Lookup for On {
    fn find(&self, txid: &arcade_chain::Hash256) -> Result<Option<(u32, arcade_chain::Tx)>, String> {
        let read = |h: u32, o: u32| self.view.block_from(h, o);
        Ok(self.tx.find(txid, &read, &self.view.params.format)?.map(|(h, _, t)| (h, t)))
    }
}

impl Chain for On {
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
            self.view.index_at("moonbrix", done, 0);
        }
        self.view.index_error("moonbrix", error);
    }
}

pub fn spawn(view: &ChainView, net: &'static Net, store: &Arc<Store>, tx: &Arc<TxIndex>) -> Result<std::thread::JoinHandle<()>, String> {
    let on = On { view: view.clone(), tx: tx.clone() };
    let s = store.clone();
    std::thread::Builder::new().name(format!("{}-mb", view.chain)).spawn(move || chaind_moonbrix::run::run(&s, net, &on)).map_err(|e| e.to_string())
}
