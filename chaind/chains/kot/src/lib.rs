//! chaind chain module: Kotia. One chain, `kotia` (mainnet; Kotia's test network has no public nodes).
//!
//! What is Kotia's own and not the core's: its parameters (`kotia::PARAMS`), its index run (the UTXO set
//! grouped by address, the stake modifier of every block, and Kotia's rules: proof of work and proof of stake mixed
//! from the start, only stake after block 1,000,000, and since 2027 Scrypt again besides; `index.rs`, `kotia.rs`, taken
//! over from chaind-old), what its headers say of their blocks (`headers.rs`), the start of SegWit, Taproot and the
//! `qkot1z...` addresses (`switch.rs`), the signatures of the `Q...` addresses (`mldsa.rs`), all as in Kotia Core 28; the RPC
//! methods that read that index (`getaddresscoins`), and the transaction index of the core (`getrawtransaction`, user
//! 2026-12-11). The module never touches the network: it reads the raw blocks the
//! core has put on disk, and it indexes only from stage Live on.
//!
//! The wallet (`wallet.rs`, stage C) answers Kotia Core's wallet calls when the chain's conf names a key file
//! (`wallet=<file>`). The staker (`stake.rs`, stage D) runs when the conf says `stake=dry|check|live` (default off),
//! and getstakinginfo reports on it.

mod headers;
mod index;
mod kotia;
mod mldsa;
mod owner;
mod pool;
mod switch;
#[cfg(test)]
mod v28;
mod values;
pub mod stake;
pub mod faucet;
pub mod signer;
pub mod wallet;

pub use index::{outpoint, Index, OutPoint};

use arcade_chain::params::ChainParams;
use chaind_core::config::ChainConf;
use chaind_core::mempool::Moment;
use chaind_core::module::{ChainRpc, ModuleRun, RpcError};
use chaind_core::{ChainModule, ChainView};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Kot;

impl ChainModule for Kot {
    fn name(&self) -> &'static str {
        "kot"
    }

    fn params(&self, chain: &str) -> Option<&'static ChainParams> {
        match chain {
            "kotia" => Some(&kotia::PARAMS),
            _ => None,
        }
    }

    /// 10 sat/vByte (Kotia Core main.h DEFAULT_MIN_RELAY_TX_FEE 10000)
    fn min_fee_per_kb(&self, chain: &str) -> Option<u64> {
        self.params(chain).map(|_| 10_000)
    }

    /// Mined and staked blocks in one chain: what a header has to look like, and what it counts (Kotia Core 28)
    fn header_rules(&self, chain: &str) -> Option<Arc<dyn chaind_core::module::HeaderRules>> {
        self.params(chain).map(|_| Arc::new(headers::Headers::default()) as _)
    }

    fn pool_rule(&self, chain: &str) -> Option<chaind_core::mempool::PoolRule> {
        self.params(chain).map(|_| pool::rule as _)
    }

    fn start(&self, _chain: &str, view: ChainView, conf: &ChainConf) -> Result<ModuleRun, String> {
        // without it no block with a coin of a Q address could be judged
        mldsa::ready()?;
        let idx = Arc::new(index::Index::open(&view.dir)?);
        let name = format!("{}-idx", view.chain);
        // the wallet: only with a key file; nothing of it is logged but counts
        let wallet = match conf.get("wallet") {
            Some(f) => {
                let (w, n, labelled) = wallet::Wallet::load(view.params, f)?;
                chaind_core::log::log(&view.chain, &format!("wallet: {n} keys ({labelled} with a label)"));
                Some(Arc::new(w))
            }
            None => None,
        };
        // the staker (stage D): off unless the conf says stake=dry|check|live
        let mode = stake::Mode::from_conf(conf.get("stake"))?;
        let stake_state = Arc::new(std::sync::Mutex::new(stake::StakeState::default()));
        let mut handles = Vec::new();
        if let Some(mode) = mode {
            let s = stake::Staker {
                view: view.clone(),
                idx: idx.clone(),
                wallet: wallet.clone(),
                signer: conf.get("signer").map(|s| crate::signer::Client { path: s.to_string() }),
                mode,
                watch_file: conf.get("stake_watch").map(String::from),
                off_file: conf.get("stake_off").map(String::from).unwrap_or_else(|| view.dir.join("stake-off").display().to_string()),
                state: stake_state.clone(),
            };
            handles.push(std::thread::Builder::new().name(format!("{}-stake", view.chain)).spawn(move || s.run()).map_err(|e| e.to_string())?);
        }
        // the transaction index (as Core's txindex=1, user 2026-12-11): its own database and thread behind the coin
        // index, as on Litecoin; staking and wallet never wait for it
        let tx = Arc::new(chaind_core::txindex::TxIndex::open(&view.dir)?);
        // MoonBrix (plan 2026-12-18, S3; chain.conf moonbrix=on): its own database and thread behind the txindex,
        // from block 0; its activation on Kotia points at "Mono was here" (block 1,236,675)
        let mb = match chaind_moonbrix::hook::wanted(&view, conf)? {
            Some((net, build)) => Some(chaind_moonbrix::hook::open(&view, net, build)?),
            None => None,
        };
        if let Some(m) = &mb {
            handles.push(chaind_moonbrix::hook::spawn(&view, m, &tx)?);
        }
        let (tx_view, tx_idx, tx_t) = (view.clone(), idx.clone(), tx.clone());
        handles.push(std::thread::Builder::new().name(format!("{}-tx", view.chain)).spawn(move || chaind_core::txindex::run(tx_view, tx_t, index::UNDO_KEEP, move || tx_idx.indexed())).map_err(|e| e.to_string())?);
        let txindex = tx.clone();
        let rpc = Arc::new(KotRpc { view: view.clone(), idx: idx.clone(), wallet, stake: stake_state, tx, mb });
        let idx_for_coins = idx.clone();
        handles.push(std::thread::Builder::new().name(name).spawn(move || index::run(view, idx)).map_err(|e| e.to_string())?);
        Ok(ModuleRun { handles, rpc: Some(rpc), coins: Some(Arc::new(index::Coins(idx_for_coins))), txindex: Some(txindex) })
    }
}

/// The module's RPC: what its index can answer.
struct KotRpc {
    view: ChainView,
    idx: Arc<index::Index>,
    wallet: Option<Arc<wallet::Wallet>>,
    stake: Arc<std::sync::Mutex<stake::StakeState>>,
    tx: Arc<chaind_core::txindex::TxIndex>,
    /// MoonBrix (chain.conf moonbrix=on): the mb_* methods
    mb: Option<Arc<chaind_moonbrix::hook::Mb>>,
}

impl ChainRpc for KotRpc {
    fn call(&self, method: &str, p: &[Value]) -> Option<Result<Value, RpcError>> {
        match method {
            "getaddresscoins" => Some(self.address_coins(p)),
            "getstakinginfo" => Some(Ok(stake::stakinginfo(&self.view, &self.idx, Some(&self.stake)))),
            "getrawtransaction" => Some(chaind_core::txindex::getrawtransaction(&self.view, Some(&self.tx), p)),
            "mb_waiting" => Some(chaind_moonbrix::hook::waiting(&self.view, &self.tx, self.mb.as_ref()?, p).map_err(|e| (-8, e))),
            m if m.starts_with("mb_") => chaind_moonbrix::rpc::call_on(self.mb.as_ref()?, method, p).map(|r| r.map_err(|e| (-8, e))),
            _ => self.wallet.as_ref().and_then(|w| wallet::call(&self.view, &self.idx, w, method, p)),
        }
    }

    /// For the box's other services on the share port (no cookie, reads only): the coins of an address and a
    /// transaction (as on Litecoin; user 2026-12-11).
    /// The arcade page shows the balance on this chain with it (2026-12-01).
    fn shared(&self) -> &'static [&'static str] {
        // with MoonBrix (chain.conf moonbrix=on, plan S4): its mb_* methods too, all read only
        static WITH_MB: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
        match self.mb {
            None => &["getaddresscoins", "getrawtransaction"],
            Some(_) => WITH_MB.get_or_init(|| [&["getaddresscoins", "getrawtransaction", "mb_waiting"][..], chaind_moonbrix::rpc::METHODS].concat()),
        }
    }
}

impl KotRpc {
    /// The coins of an address (or a list of them), from the index, in the same form as the Litecoin module's (and
    /// chaind's first generation). Until the chain is Live the index is empty: then it is an error.
    fn address_coins(&self, p: &[Value]) -> Result<Value, RpcError> {
        let addrs: Vec<String> = match p.first() {
            Some(Value::String(a)) => vec![a.clone()],
            Some(Value::Array(v)) => v.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            _ => return Err((-8, "address or list of addresses".into())),
        };
        if !self.view.is_live() {
            return Err((-28, "the chain is still in its first sync (stage init): no index yet".into()));
        }
        let with_mempool = p.get(1).and_then(|v| v.as_bool()).unwrap_or(true);
        let mut asked = Vec::with_capacity(addrs.len());
        for a in &addrs {
            let script = chaind_core::addr::script_of(self.view.params, a).ok_or_else(|| (-5, format!("Invalid address {a}")))?;
            let owner = owner::owner_of(&script).ok_or_else(|| (-5, format!("Invalid address {a}")))?;
            asked.push((a.as_str(), script, owner));
        }
        let at = self.idx.indexed();
        // the mempool first and only for a moment, as in the Litecoin module
        let nr: HashMap<&[u8], usize> = asked.iter().enumerate().map(|(i, x)| (&x.1[..], i)).collect();
        let seen = if with_mempool { self.view.mempool.lock().unwrap().moment(&|s| nr.get(s).copied()) } else { Moment::default() };
        Ok(json!({"height": at, "coins": self.coins_seen(&asked, at, seen)}))
    }

    /// The coins of these (address, script, owner): those of the index, without what a waiting transaction spends, and what
    /// waiting ones pay, both as `seen` has it from before the index is read
    fn coins_seen(&self, asked: &[(&str, Vec<u8>, owner::Owner)], at: u32, seen: Moment) -> Vec<Value> {
        let index: Vec<_> = asked.iter().map(|x| self.idx.utxos_of(&x.2)).collect();
        let (spent, paid) = seen.with(index.iter().flatten().map(|c| c.0));
        let parts = |op: &chaind_core::mempool::OutKey| (arcade_chain::Hash256(op[..32].try_into().unwrap()).to_hex(), u32::from_be_bytes(op[32..].try_into().unwrap()));
        let mut out = Vec::new();
        for ((a, script, _), coins) in asked.iter().zip(index) {
            let script_hex: String = script.iter().map(|x| format!("{x:02x}")).collect();
            for (op, sats, height, coinbase) in coins.into_iter().filter(|c| !spent.contains(&c.0)) {
                let (txid, vout) = parts(&op);
                out.push(json!({"address": a, "txid": txid, "vout": vout, "sats": sats, "height": height,
                    "confirmations": at.saturating_sub(height) + 1, "coinbase": coinbase, "scriptPubKey": script_hex}));
            }
            for (_, op, sats) in paid.iter().filter(|p| asked[p.0].1 == *script) {
                let (txid, vout) = parts(op);
                out.push(json!({"address": a, "txid": txid, "vout": vout, "sats": sats, "height": null,
                    "confirmations": 0, "coinbase": false, "scriptPubKey": script_hex}));
            }
        }
        out
    }
}

/// Index the blocks stored in `store` from 0 to `to` into a FRESH index at `dir`, with every rule checked from block
/// `check_from` on, as the index run checks the blocks above Live. For checking the module against real data
/// (a copy of chaind-old's blocks); never run on a live chain's directory. Returns the modifier after each block in
/// `report(height, modifier, staked)` and stops at the first broken rule.
pub fn replay(store: &chaind_core::store::ChainStore, dir: &std::path::Path, to: u32, check_from: u32, mut report: impl FnMut(u32, &arcade_chain::Hash256, bool)) -> Result<Index, String> {
    let p = &kotia::PARAMS;
    let rules = kotia::rules();
    mldsa::ready()?;
    switch::changed(to, &|h| store.header(h));
    let idx = Index::open(dir)?;
    if idx.indexed() != 0 {
        return Err(format!("{}: not a fresh index", dir.display()));
    }
    let header = |h: u32| store.header(h).map(|x| x.1);
    let mtp = |h: u32| -> Option<u32> {
        let mut t: Vec<u32> = (0..11u32).take_while(|i| *i <= h).map(|i| header(h - i).map(|x| x.time)).collect::<Option<_>>()?;
        t.sort_unstable();
        t.get(t.len() / 2).copied()
    };
    let mut st = kotia::PosState::genesis();
    let mut h = 0;
    while h < to {
        let mut w = idx.env.write_txn().map_err(|e| e.to_string())?;
        let end = (h + 5000).min(to);
        while h < end {
            let next = h + 1;
            let raw = store.block(next).ok_or_else(|| format!("block {next} is not stored"))?;
            // the block is the one its header names (id, merkle root, shape), as the core checks a downloaded one
            let id = store.id_at(next).ok_or_else(|| format!("no header for block {next}"))?;
            chaind_core::sync::check_raw(p, id, &raw).map_err(|e| format!("block {next}: {e}"))?;
            let b = arcade_chain::Block::parse_with(&raw, &p.format).map_err(|e| format!("block {next} does not parse: {e}"))?;
            index::index_block(&idx, &mut w, p, &rules, &b, next, &mut st, next >= check_from, &mtp).map_err(|e| format!("block {next}: {e}"))?;
            report(next, &st.modifier, b.is_proof_of_stake());
            h = next;
        }
        idx.set_indexed(&mut w, h)?;
        w.commit().map_err(|e| e.to_string())?;
    }
    Ok(idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Hash256, Tx};
    use chaind_core::mempool::Mempool;
    use chaind_core::module::Progress;
    use chaind_core::ram::Pool;
    use chaind_core::store::ChainStore;
    use std::sync::atomic::Ordering;
    use std::sync::Mutex;

    /// A Kotia transaction (version, nTime, one input, outputs, lock time) on output 0 of `on`, which pays to the script
    /// "true" behind its hash; `None` = a coinbase
    fn tx(on: Option<Hash256>, outputs: &[(u64, Vec<u8>)]) -> Tx {
        let mut v = [&1i32.to_le_bytes()[..], &1_700_000_000u32.to_le_bytes(), &[1]].concat();
        v.extend(on.unwrap_or(Hash256::ZERO).0);
        v.extend(if on.is_some() { 0 } else { u32::MAX }.to_le_bytes());
        v.extend([2, 1, 0x51]);
        v.extend(u32::MAX.to_le_bytes());
        v.push(outputs.len() as u8);
        for (value, s) in outputs {
            v.extend(value.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend([0; 4]);
        Tx::parse_with(&v, &kotia::PARAMS.format).unwrap()
    }

    /// A Live Kotia with an empty index: the module's interface, the index, the mempool, the directory, an address anybody
    /// may spend from and its script
    fn live(name: &str) -> (KotRpc, Arc<index::Index>, Arc<Mutex<Mempool>>, std::path::PathBuf, String, Vec<u8>) {
        let d = std::env::temp_dir().join(format!("chaind-kot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let progress = Arc::new(Progress::default());
        progress.live.store(true, Ordering::SeqCst);
        let pool = Arc::new(Pool::new(1 << 20));
        let mempool = Arc::new(Mutex::new(Mempool::new("kotia", pool.clone(), 1000)));
        let view = ChainView { chain: "kotia".into(), params: &kotia::PARAMS, dir: d.clone(), store: Arc::new(ChainStore::open(&d).unwrap()), progress, mem: pool, mempool: mempool.clone(), blocks_out: Default::default() };
        let idx = Arc::new(index::Index::open(&d).unwrap());
        let tx = Arc::new(chaind_core::txindex::TxIndex::open(&d).unwrap());
        let rpc = KotRpc { view, idx: idx.clone(), wallet: None, stake: Default::default(), tx, mb: None };
        let script = [&[0xa9, 20][..], &arcade_chain::hash::hash160(&[0x51]), &[0x87]].concat();
        let addr = chaind_core::addr::address_of(&kotia::PARAMS, &script).unwrap().1;
        (rpc, idx, mempool, d, addr, script)
    }

    /// As in the Litecoin module: a coin counts once, whether the index or the mempool hears of a block first
    #[test]
    fn waiting_transactions_count_once_for_an_address() {
        let (rpc, idx, mempool, d, addr, script) = live("waiting");
        let index = |t: &Tx, h: u32| {
            let mut w = idx.env.write_txn().unwrap();
            idx.apply_tx(&mut w, t, h, &mut index::Undo::default()).unwrap();
            idx.set_indexed(&mut w, h.max(1000)).unwrap();
            w.commit().unwrap();
        };
        // per coin: txid, vout, value, height
        let coins = |p: &[Value]| -> Vec<(String, u64, u64, Option<u64>)> {
            let v = rpc.call("getaddresscoins", p).unwrap().unwrap();
            v["coins"].as_array().unwrap().iter().map(|c| (c["txid"].as_str().unwrap().into(), c["vout"].as_u64().unwrap(), c["sats"].as_u64().unwrap(), c["height"].as_u64())).collect()
        };
        let (cb, other) = (tx(None, &[(10_000_000, script.clone())]), tx(None, &[(500, script.clone())]));
        index(&cb, 5);
        index(&other, 6);
        // `a` spends the coin of 10,000,000 and pays the address twice, `b` spends one of those and pays it again
        let a = tx(Some(cb.txid), &[(5_000_000, script.clone()), (4_000_000, script.clone())]);
        let b = tx(Some(a.txid), &[(4_500_000, script.clone())]);
        for t in [&a, &b] {
            mempool.lock().unwrap().accept(&kotia::PARAMS, &t.raw, &index::Coins(idx.clone())).unwrap();
        }
        let (t_cb, t_other, t_a, t_b) = (cb.txid.to_hex(), other.txid.to_hex(), a.txid.to_hex(), b.txid.to_hex());
        let (free, a1, b0) = ((t_other, 0, 500, Some(6)), (t_a.clone(), 1, 4_000_000, None), (t_b, 0, 4_500_000, None));
        assert_eq!(coins(&[json!(addr)]), [free.clone(), a1, b0.clone()], "the block's, then the waiting ones in their order");
        assert_eq!(coins(&[json!([addr.clone(), addr.clone()])]).len(), 6, "asked for twice, answered twice");
        // without the mempool: what the blocks have
        let mut c = coins(&[json!(addr), json!(false)]);
        c.sort_by_key(|c| c.3);
        assert_eq!(c, [(t_cb, 0, 10_000_000, Some(5)), free.clone()]);
        // `a` is in a block, the mempool has not heard of it yet
        index(&a, 1001);
        let mut c = coins(&[json!(addr)]);
        c.sort_by_key(|c| (c.3.is_none(), c.3));
        assert_eq!(c, [free, (t_a, 1, 4_000_000, Some(1001)), b0]);
        assert_eq!(rpc.call("getaddresscoins", &[json!("nonsense")]).unwrap().unwrap_err().0, -5);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An address of very many coins takes its time; the mempool is free meanwhile (user 2026-12-26)
    #[test]
    fn a_long_address_query_leaves_the_mempool_free() {
        let (rpc, idx, mempool, d, addr, script) = live("long");
        let mut w = idx.env.write_txn().unwrap();
        for n in 0..200u32 {
            let t = tx(None, &vec![(1_000 + n as u64, script.clone()); 200]);
            idx.apply_tx(&mut w, &t, n + 1, &mut index::Undo::default()).unwrap();
        }
        w.commit().unwrap();
        let (mut free, mut held) = (0, 0);
        let n = std::thread::scope(|s| {
            let asked = s.spawn(|| rpc.call("getaddresscoins", &[json!(addr)]).unwrap().unwrap()["coins"].as_array().unwrap().len());
            while !asked.is_finished() {
                *(if mempool.try_lock().is_ok() { &mut free } else { &mut held }) += 1;
                std::thread::sleep(std::time::Duration::from_micros(50));
            }
            asked.join().unwrap()
        });
        assert_eq!(n, 40_000);
        assert!(free > 10 * held, "free {free}, held {held}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
