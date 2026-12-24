//! MoonBrix in a chain module (plan 2026-12-18, S3): only when chain.conf says `moonbrix=on`. Its own database
//! (`<chain dir>/moonbrix.rocks`) and thread, behind the chain's txindex; it reads the raw blocks itself and finds
//! senders through the txindex. Used by the ltc module (Litecoin, Bitcoin and their testnets) and the kot module.
//!
//! The other chain.conf values (spec §13) only say how this box BUILDS commands (`mb_outputs`); reading is the same
//! on every node and never depends on the conf.

use crate::run::{Chain, Lookup};
use crate::store::Store;
use crate::Net;
use chaind_core::config::ChainConf;
use chaind_core::txindex::TxIndex;
use chaind_core::ChainView;
use std::sync::Arc;
use std::time::Duration;

/// How this box builds commands (chain.conf; spec §13)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Build {
    /// Taproot envelopes (only where the chain has Taproot)
    pub taproot: bool,
    /// data bytes in one OP_RETURN
    pub opreturn_max: usize,
    /// OP_RETURN outputs in one transaction
    pub opreturn_count: usize,
    /// the most payload bytes one transaction may carry (larger: parts and lists, spec §8)
    pub tx_max: usize,
}

/// The chain has Taproot (bech32 addresses; Kotia has none)
pub fn has_taproot(net: &Net) -> bool {
    net.params().bech32_hrp.is_some()
}

/// Kotia: bytes per OP_RETURN and OP_RETURNs per transaction (user 2026-12-19)
pub const KOT_OPRETURN_MAX: usize = 15_000;
pub const KOT_OPRETURN_COUNT: usize = 6;

impl Build {
    /// The defaults: OP_RETURN as most nodes relay it (80 bytes, one per transaction), Taproot where the chain has it,
    /// 100,000 bytes per transaction (Core's standard size). Kotia relays 15,000 bytes per OP_RETURN and up to 6 of
    /// them per transaction (user 2026-12-19).
    pub fn default_for(net: &Net) -> Build {
        if net.key == "kot" {
            return Build { taproot: false, opreturn_max: KOT_OPRETURN_MAX, opreturn_count: KOT_OPRETURN_COUNT, tx_max: 100_000 };
        }
        Build { taproot: has_taproot(net), opreturn_max: 80, opreturn_count: 1, tx_max: 100_000 }
    }

    pub fn from_conf(net: &Net, conf: &ChainConf) -> Result<Build, String> {
        let mut b = Build::default_for(net);
        if let Some(v) = conf.get("moonbrix_taproot") {
            b.taproot = on(v).ok_or_else(|| format!("chain.conf: moonbrix_taproot={v}: on or off"))?;
            if b.taproot && !has_taproot(net) {
                return Err(format!("chain.conf: moonbrix_taproot=on, but {} has no Taproot", net.name));
            }
        }
        let num = |k: &str, d: usize| -> Result<usize, String> {
            match conf.get(k) {
                None => Ok(d),
                Some(v) => v.trim().parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(|| format!("chain.conf: {k}={v}: a number above 0")),
            }
        };
        b.opreturn_max = num("moonbrix_opreturn_max", b.opreturn_max)?;
        b.opreturn_count = num("moonbrix_opreturn_count", b.opreturn_count)?;
        b.tx_max = num("moonbrix_tx_max", b.tx_max)?;
        Ok(b)
    }
}

fn on(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "yes" | "true" => Some(true),
        "off" | "0" | "no" | "false" => Some(false),
        _ => None,
    }
}

/// MoonBrix on a chain: what the RPC needs
pub struct Mb {
    pub net: &'static Net,
    pub store: Arc<Store>,
    pub build: Build,
}

/// The chain's MoonBrix net and build settings, when it runs here and is switched on (Err: a bad conf value)
pub fn wanted(view: &ChainView, conf: &ChainConf) -> Result<Option<(&'static Net, Build)>, String> {
    let Some(v) = conf.get("moonbrix") else { return Ok(None) };
    if !on(v).ok_or_else(|| format!("chain.conf: moonbrix={v}: on or off"))? {
        return Ok(None);
    }
    let net = crate::net_of(view.params.key).ok_or_else(|| format!("chain.conf: moonbrix=on, but MoonBrix does not run on {}", view.params.key))?;
    Ok(Some((net, Build::from_conf(net, conf)?)))
}

/// Open the database (before any thread starts)
pub fn open(view: &ChainView, net: &'static Net, build: Build) -> Result<Arc<Mb>, String> {
    let store = Arc::new(Store::open(&view.dir.join("moonbrix.rocks"))?);
    Ok(Arc::new(Mb { net, store, build }))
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

/// Finds a transaction among the waiting ones first, then in the best chain
struct OrPool(On);

impl Lookup for OrPool {
    fn find(&self, txid: &arcade_chain::Hash256) -> Result<Option<(u32, arcade_chain::Tx)>, String> {
        if let Some(t) = self.0.view.mempool.lock().unwrap().txs.get(txid) {
            return Ok(Some((u32::MAX, t.tx.clone())));
        }
        self.0.find(txid)
    }
}

/// `mb_waiting([[tld, ip or name], ..])` (user 2026-12-24): the messages to these IPs that wait in the mempool, read
/// only; a chain module with a mempool answers it itself
pub fn waiting(view: &ChainView, tx: &Arc<TxIndex>, mb: &Mb, p: &[serde_json::Value]) -> Result<serde_json::Value, String> {
    let (to, there) = crate::rpc::ips(&mb.store, p.first())?;
    // copied out of the pool first: nothing else is asked while it is locked
    let txs: Vec<arcade_chain::Tx> = view.mempool.lock().unwrap().txs_with(&crate::extract::maybe);
    let look = OrPool(On { view: view.clone(), tx: tx.clone() });
    Ok(serde_json::json!(crate::run::waiting(mb.net, &look, &txs, &to, &|t, ip| there.iter().any(|x| x.0 == t && x.1 == ip))))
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

/// The thread, behind the txindex
pub fn spawn(view: &ChainView, mb: &Arc<Mb>, tx: &Arc<TxIndex>) -> Result<std::thread::JoinHandle<()>, String> {
    let on = On { view: view.clone(), tx: tx.clone() };
    let mb = mb.clone();
    std::thread::Builder::new().name(format!("{}-mb", view.chain)).spawn(move || crate::run::run(&mb.store, mb.net, &on)).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_defaults_follow_the_chain() {
        assert_eq!(Build::default_for(&crate::KOTIA), Build { taproot: false, opreturn_max: 15_000, opreturn_count: 6, tx_max: 100_000 });
        assert!(Build::default_for(&crate::LITECOIN_TEST4).taproot);
        assert!(Build::default_for(&crate::BITCOIN_TEST4).taproot);
    }
}
