//! The stored Kotia chain against the module's rules: every block from 1 on is checked as the index run checks the blocks
//! above Live. Runs only when asked, on a COPY of the chain's blocks directory (core.state, headers.dat, blkpos.dat,
//! blocks.dat):
//!
//!   KOT_COPY=<the copy> KOT_IDX=<empty dir> cargo test -p chaind-kot --release --test whole_chain -- --ignored --nocapture
//!
//! It stops at the first block a rule refuses. At the end the coins left must be what the blocks were allowed to make.

use arcade_chain::kotia_pos::STAKE_SUBSIDY;
use arcade_chain::params::KOTIA_VALUE_RULES;
use arcade_chain::{Block, Hash256};
use chaind_core::store::ChainStore;
use std::path::PathBuf;

#[test]
#[ignore]
fn every_stored_block_keeps_the_rules() {
    let (Ok(copy), Ok(idx_dir)) = (std::env::var("KOT_COPY"), std::env::var("KOT_IDX")) else { panic!("set KOT_COPY and KOT_IDX") };
    let store = ChainStore::open(&PathBuf::from(copy)).unwrap();
    let (_, stored, _, _) = store.read_state();
    let (mut mined, mut staked, mut allowed) = (0u32, 0u32, 0u128);
    let t0 = std::time::Instant::now();
    let idx = chaind_kot::replay(&store, &PathBuf::from(idx_dir), stored, 1, |h, _, is_staked| {
        if is_staked {
            staked += 1;
            allowed += STAKE_SUBSIDY as u128;
        } else {
            mined += 1;
            allowed += (KOTIA_VALUE_RULES.subsidy)(h, &Hash256::ZERO) as u128;
        }
        if h % 100_000 == 0 {
            eprintln!("  block {h}, {:.0} s", t0.elapsed().as_secs_f64());
        }
    })
    .expect("a stored block breaks a rule");
    eprintln!("blocks 1..={stored}: every rule held, {mined} mined, {staked} staked, {:.0} s", t0.elapsed().as_secs_f64());

    // what the blocks made: the coins left, and what went into outputs nobody can spend
    let (mut coins, mut left) = (0u64, 0u128);
    idx.each_utxo(|_, v, _, _, _| {
        coins += 1;
        left += v as u128;
    })
    .unwrap();
    let mut burnt = 0u128;
    for h in 1..=stored {
        let b = Block::parse_with(&store.block(h).unwrap(), &arcade_chain::params::KOTIA_MAIN.format).unwrap();
        burnt += b.txs.iter().flat_map(|t| &t.outputs).filter(|o| o.script_pubkey.first() == Some(&0x6a)).map(|o| o.value as u128).sum::<u128>();
    }
    eprintln!("coins {coins} (counted {}), worth {left} sat; in OP_RETURN {burnt} sat; allowed {allowed} sat; fees nobody took {}", idx.utxo_count(), allowed as i128 - (left + burnt) as i128);
    assert_eq!(coins, idx.utxo_count());
    assert!(left + burnt <= allowed, "more coins than the blocks may have made");
}
