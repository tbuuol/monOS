//! The stored Kotia chain against the module's rules: every block from 1 on is checked as the index run checks the blocks
//! above Live. Runs only when asked, on a COPY of the chain's blocks directory (core.state, headers.dat, blkpos.dat,
//! blocks.dat):
//!
//!   KOT_COPY=<the copy> KOT_IDX=<empty dir> cargo test -p chaind-kot --release --test whole_chain -- --ignored --nocapture
//!
//! It stops at the first block a rule refuses. At the end the coins left must be what the blocks were allowed to make.
//! Before that the headers alone go through the rules that decide which chain is the best one, and their work must be the
//! one Kotia Core 28.4.0 has built in for block 1,567,000.

use arcade_chain::kotia_pos::STAKE_SUBSIDY;
use arcade_chain::params::KOTIA_VALUE_RULES;
use arcade_chain::pow::U256;
use arcade_chain::{Block, Hash256};
use chaind_core::module::{ChainModule, Refused};
use chaind_core::store::ChainStore;
use std::path::PathBuf;

#[test]
#[ignore]
fn every_stored_block_keeps_the_rules() {
    let (Ok(copy), Ok(idx_dir)) = (std::env::var("KOT_COPY"), std::env::var("KOT_IDX")) else { panic!("set KOT_COPY and KOT_IDX") };
    let store = ChainStore::open(&PathBuf::from(copy)).unwrap();
    let (_, stored, _, _) = store.read_state();
    let t0 = std::time::Instant::now();
    let rules = chaind_kot::Kot.header_rules("kotia").unwrap();
    let at = |h: u32| store.header(h);
    let mut work = rules.work(&at(0).unwrap().1);
    let mut run = rules.on_top_of(0, &at).unwrap();
    for h in 1..=stored {
        let (id, header) = at(h).unwrap();
        if let Err(Refused::Broken(why) | Refused::Early(why)) = run.next(&id, &header) {
            panic!("header {h}: {why}");
        }
        work = work.checked_add(rules.work(&header)).unwrap();
        if h == 1_567_000 {
            // nMinimumChainWork
            assert_eq!(work, U256([0x1ccd_59e6_8c91_3f47, 0x2cb, 0, 0]));
        }
    }
    drop(run);
    eprintln!("headers 1..={stored}: every rule held, work {:x?}, {:.0} s", work.to_be_bytes(), t0.elapsed().as_secs_f64());

    let (mut mined, mut staked, mut allowed) = (0u32, 0u32, 0u128);
    let mut last_mined = [0; 2];
    let t0 = std::time::Instant::now();
    let idx = chaind_kot::replay(&store, &PathBuf::from(idx_dir), stored, 1, |h, _, is_staked| {
        if is_staked {
            staked += 1;
            allowed += STAKE_SUBSIDY as u128;
        } else {
            mined += 1;
            last_mined = [h, last_mined[0]];
            allowed += (KOTIA_VALUE_RULES.subsidy)(h, &Hash256::ZERO) as u128;
        }
        if h % 100_000 == 0 {
            eprintln!("  block {h}, {:.0} s", t0.elapsed().as_secs_f64());
        }
    })
    .expect("a stored block breaks a rule");
    eprintln!("blocks 1..={stored}: every rule held, {mined} mined, {staked} staked, {:.0} s", t0.elapsed().as_secs_f64());

    // up to block 1,000,000 only the body tells a mined block: where the next mined one goes on from, once there is one
    if stored < 1_570_000 {
        assert_eq!(last_mined, [999_999, 999_997]);
    }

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
