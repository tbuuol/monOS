//! A reorg and the mempool, as Core's DisconnectedBlockTransactions + MaybeUpdateMempoolForReorg (validation.cpp):
//! the transactions of the blocks a reorg takes back come into the mempool again, and what the mempool held stays,
//! each checked again on the new chain; what a new block confirms or spends fails the check and is gone. Nothing is
//! announced again (Core neither; user: no automatic resending).
//!
//! What comes back waits in the mempool itself (`Mempool::bring_back`), with what the last stop left (since 2026-12-27).
//!
//! The old blocks: blocks.dat only grows, a replaced block stays at its place; its height then points to the new
//! one. So the index notes where each block it takes near the tip lies (in RAM, the last KEEP: a reorg right after a
//! restart finds none of the blocks before it, their transactions are then not taken again).
//!
//! Until 2026-12-17 the mempool was emptied at a reorg and nothing came back (tBTC 166852: a DEx accept and its
//! payment, both confirmed on the old branch, were gone from chaind until another node's miner took them again).

use crate::mempool::{CoinSource, Mempool};
use crate::module::ChainView;
use arcade_chain::params::ChainParams;
use arcade_chain::Block;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How many blocks below the tip it keeps the place of (as deep as the coin index can take back)
pub const KEEP: u32 = 300;
/// The most bytes of old blocks' transactions taken again (Core: MAX_DISCONNECTED_TX_POOL_BYTES, 20 MB)
pub const MAX_BYTES: usize = 20_000_000;
/// How long the mempool is held at a time while transactions come back, and how long that goes on before the index looks
/// for a new block again
const PIECE: Duration = Duration::from_millis(30);
const ROUND: Duration = Duration::from_secs(1);

/// The index is at the tip: what is on its way back into the mempool (after a start, a reorg) goes through its checks again,
/// in pieces, so that everybody else gets at the mempool in between. true: there is more, call it again soon.
pub fn bring_back(view: &ChainView, coins: &dyn CoinSource) -> bool {
    let end = Instant::now() + ROUND;
    while !view.stopping() {
        let (more, through) = view.mempool.lock().unwrap().bring_back(view.params, coins, Instant::now() + PIECE);
        if let Some((taken, of, late)) = through {
            let wait = if late > 0 { format!(", {late} wait for the MWEB index") } else { String::new() };
            crate::log::log(&view.chain, &format!("mempool: {taken} of {of} transactions taken again{wait}"));
        }
        if !more || Instant::now() >= end {
            return more;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

#[derive(Default)]
pub struct ReorgPool {
    /// height -> where the block the index took lies in blocks.dat (offset, length)
    recent: BTreeMap<u32, (u64, u32)>,
}

impl ReorgPool {
    pub fn new() -> ReorgPool {
        ReorgPool::default()
    }

    /// The index took block `h` (Live): where it lies
    pub fn took(&mut self, h: u32, pos: Option<(u64, u32)>) {
        match pos {
            Some(p) => {
                self.recent.insert(h, p);
            }
            None => {
                self.recent.remove(&h);
            }
        }
        if h > KEEP {
            self.recent = self.recent.split_off(&(h - KEEP));
        }
    }

    /// A reorg took the blocks above `fork` back: their transactions (not the coinbase) and the mempool's wait for the
    /// new tip; the mempool is empty until then (what it held was checked against the old branch). `read`: a raw
    /// block at a place; `pos`: a PoS chain, its coinstakes stay out too (as PoS Core variants). Returns how many
    /// transactions of old blocks were taken.
    pub fn taken_back(&mut self, fork: u32, read: &dyn Fn(u64, u32) -> Option<Vec<u8>>, params: &ChainParams, pos: bool, mp: &mut Mempool) -> usize {
        let old = self.recent.split_off(&(fork + 1));
        let (mut taken, mut bytes) = (Vec::new(), 0);
        'blocks: for (off, len) in old.into_values() {
            let Some(raw) = read(off, len) else { continue };
            let Ok(b) = Block::parse_with(&raw, &params.format) else { continue };
            for t in b.txs.into_iter().filter(|t| !t.is_coinbase() && !(pos && t.is_coinstake())) {
                if bytes + t.raw.len() > MAX_BYTES {
                    break 'blocks;
                }
                bytes += t.raw.len();
                taken.push(t);
            }
        }
        let n = taken.len();
        mp.start_over(taken);
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mempool::{outkey, Coin, OutKey, TEST_MIN_FEE_PER_KB};
    use crate::ram::Pool;
    use arcade_chain::Hash256;
    use std::collections::HashMap;
    use std::sync::Arc;

    struct Coins(HashMap<OutKey, Coin>);

    impl CoinSource for Coins {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            200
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

    fn id(raw: &[u8]) -> Hash256 {
        arcade_chain::Tx::parse(raw).unwrap().txid
    }

    fn coinbase(h: u8) -> Vec<u8> {
        tx(&[(Hash256([0; 32]), 0xffff_ffff)], &[(50, vec![0x51, h])])
    }

    /// A block (header zeros) appended to `file`: its place there
    fn block(file: &mut Vec<u8>, txs: &[&[u8]]) -> (u64, u32) {
        let off = file.len() as u64;
        file.extend([0u8; 80]);
        file.push(txs.len() as u8);
        for t in txs {
            file.extend(*t);
        }
        (off, (file.len() as u64 - off) as u32)
    }

    fn coins(keys: &[u8]) -> Coins {
        Coins(keys.iter().map(|k| (outkey(&Hash256([*k; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] })).collect())
    }

    #[test]
    fn a_reorg_brings_back_the_old_blocks_transactions_not_what_the_new_chain_spent() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), TEST_MIN_FEE_PER_KB);
        let mut rp = ReorgPool::new();
        let mut file = Vec::new();
        // in the mempool before: a (coin 1); old block 5: b (coin 2)
        let a = tx(&[(Hash256([1; 32]), 0)], &[(9_000_000, vec![0x51])]);
        mp.accept(p, &a, &coins(&[1, 2, 3])).unwrap();
        let b = tx(&[(Hash256([2; 32]), 0)], &[(9_000_000, vec![0x51])]);
        rp.took(4, Some(block(&mut file, &[&coinbase(4)])));
        rp.took(5, Some(block(&mut file, &[&coinbase(5), &b])));
        let n = rp.taken_back(4, &|off, len| file.get(off as usize..(off + len as u64) as usize).map(|s| s.to_vec()), p, false, &mut mp);
        assert_eq!(n, 1, "b, not the coinbase");
        assert!(mp.txs.is_empty() && mp.comes(&id(&a)) && mp.comes(&id(&b)) && !mp.loaded());
        assert_eq!(rp.recent.keys().copied().collect::<Vec<_>>(), vec![4], "the block at the fork stays");
        // the new 5 spent coin 1 (as a conflicting tx) and coin 3: a fails, b comes back
        assert_eq!(mp.bring_back(p, &coins(&[2]), Instant::now() + ROUND), (false, Some((1, 2, 0))));
        assert!(mp.txs.contains_key(&id(&b)) && !mp.txs.contains_key(&id(&a)));
        assert!(!mp.comes(&id(&a)) && !mp.comes(&id(&b)));
        assert_eq!(mp.bring_back(p, &coins(&[2]), Instant::now() + ROUND), (false, None));
    }

    #[test]
    fn it_keeps_the_places_of_the_last_keep_blocks() {
        let mut rp = ReorgPool::new();
        for h in 1..=400 {
            rp.took(h, Some((h as u64, 1)));
        }
        assert_eq!(rp.recent.len(), KEEP as usize + 1);
        assert_eq!(rp.recent.keys().next(), Some(&100));
        rp.took(400, None);
        assert!(!rp.recent.contains_key(&400));
    }

    #[test]
    fn a_pos_chain_leaves_its_coinstakes_out() {
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let stake = tx(&[(Hash256([2; 32]), 0)], &[(0, vec![]), (10_500_000, vec![0x51])]);
        for (pos, want) in [(true, 0), (false, 1)] {
            let mut mp = Mempool::new("t", Arc::new(Pool::new(64 << 20)), TEST_MIN_FEE_PER_KB);
            let mut rp = ReorgPool::new();
            let mut file = Vec::new();
            rp.took(5, Some(block(&mut file, &[&coinbase(5), &stake])));
            assert_eq!(rp.taken_back(4, &|off, len| file.get(off as usize..(off + len as u64) as usize).map(|s| s.to_vec()), p, pos, &mut mp), want);
        }
    }
}
