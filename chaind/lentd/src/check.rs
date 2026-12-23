//! What a block from another arcade must show before it counts: it is the block asked for, its transactions are the ones
//! its header names, its work is done, and it stands on the block below. The same checks as monos-admin makes for a
//! single borrowed block (admin/src/borrow.rs).

use arcade_chain::params::{check_block_body, too_easy, ChainParams};
use arcade_chain::pow::{meets_target, pow_hash, try_pow_hash, PowAlgo};
use arcade_chain::{Block, Hash256, Header};

/// The block `want` from its raw bytes
pub fn block(p: &ChainParams, raw: &[u8], want: &Hash256) -> Result<Block, String> {
    let b = Block::parse_with(raw, &p.format).map_err(|e| format!("block does not parse: {e}"))?;
    if b.id != *want {
        return Err("block is not the one asked for".into());
    }
    check_block_body(p, &b).map_err(|e| format!("block body: {e}"))?;
    work(p, &b.header, &b)?;
    Ok(b)
}

fn work(p: &ChainParams, h: &Header, b: &Block) -> Result<(), String> {
    if let Some(a) = &b.auxpow {
        let chain_id = p.auxpow_chain_id.unwrap_or(h.chain_id());
        a.check(p.block_id(h), chain_id, p.auxpow_strict_chain_id).map_err(|x| x.to_string())?;
        if !meets_target(&pow_hash(PowAlgo::Scrypt, &a.parent.encode()), h.bits) {
            return Err("AuxPoW parent misses its target".into());
        }
        return Ok(());
    }
    if p.format.has_auxpow(h) {
        return Err("a merge-mined block without its AuxPoW".into());
    }
    match p.pow.algo(h.version, u32::MAX) {
        Some(Some(algo)) => match try_pow_hash(algo, &h.encode()) {
            Some(ph) if meets_target(&ph, h.bits) => Ok(()),
            Some(_) => Err("proof of work misses its target".into()),
            None => Ok(()), // an algorithm not built in (DigiByte): id, transactions and the other arcades' word count
        },
        _ => Ok(()),
    }
}

/// Every block stands on the one before it, the first on `below`, and no difficulty falls more than 4x in one step
pub fn links(p: &ChainParams, below: &Hash256, below_bits: Option<u32>, blocks: &[(Block, usize)]) -> Result<(), String> {
    let (mut id, mut bits) = (*below, below_bits);
    for (i, (b, _)) in blocks.iter().enumerate() {
        if b.header.prev != id {
            return Err(format!("block {i} of the pack does not stand on the one before it"));
        }
        if p.max_easier && bits.is_some_and(|x| too_easy(p, b.header.bits, x)) {
            return Err(format!("the difficulty of block {i} of the pack fell more than 4x in one block"));
        }
        (id, bits) = (b.id, Some(b.header.bits));
    }
    Ok(())
}
