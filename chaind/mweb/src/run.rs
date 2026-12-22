//! Blocks in and out: the MWEB index follows the chain's txindex (never ahead of it) and reads the raw blocks itself.
//! It starts at block 0 (no fixed height, user 2026-12-21): a block without an extension block writes nothing, so the
//! index finds the chain's first MWEB block itself. A block whose extension block does not parse stops it (with the reason
//! in the status) instead of being passed over, so nothing goes missing unnoticed.

use crate::store::Store;
use arcade_chain::{Block, Hash256};
use std::time::{Duration, Instant};

pub trait Chain {
    fn stopping(&self) -> bool;
    /// how far the txindex is
    fn indexed(&self) -> u32;
    fn block(&self, h: u32) -> Option<Vec<u8>>;
    fn id_at(&self, h: u32) -> Option<Hash256>;
    fn format(&self) -> &arcade_chain::Format;
    fn say(&self, s: &str);
    fn wait(&self, d: Duration);
    fn status(&self, done: u32, error: Option<String>);
    /// blocks were taken in: their kernels and the MWEB outputs they spend (the mempool lets go of those transactions)
    fn confirmed(&self, kernels: &[[u8; 32]], spent: &[[u8; 32]]);
}

const PIECE: u32 = 5_000;
const PIECE_TIME: Duration = Duration::from_secs(10);

/// One round. Ok(true): it did something.
pub fn step(s: &Store, c: &dyn Chain) -> Result<bool, String> {
    let r = s.env.read_txn().map_err(crate::store::e)?;
    let (done, id) = s.done(&r)?;
    drop(r);
    if id.is_some() && c.id_at(done).map(|x| x.0) != id {
        let mut w = s.env.write_txn().map_err(crate::store::e)?;
        s.take_back(&mut w, done)?;
        w.commit().map_err(crate::store::e)?;
        c.say(&format!("mweb: block {done} is not on the best chain: taken back"));
        return Ok(true);
    }
    c.status(done, None);
    let target = c.indexed();
    if done >= target {
        return Ok(false);
    }
    let t0 = Instant::now();
    let mut w = s.env.write_txn().map_err(crate::store::e)?;
    let mut h = done + 1;
    let (mut kernels, mut spent) = (Vec::new(), Vec::new());
    while h <= target && h <= done + PIECE && t0.elapsed() < PIECE_TIME && !c.stopping() {
        let raw = c.block(h).ok_or_else(|| format!("block {h} is not on disk"))?;
        let Some(bid) = c.id_at(h) else { break };
        let b = Block::parse_with(&raw, c.format()).map_err(|e| format!("block {h} does not parse: {e}"))?;
        if b.id != bid {
            break;
        }
        if let Some(m) = crate::parse::parse(&b.extra).map_err(|e| format!("block {h}: {e}"))? {
            if m.height != u64::from(h) {
                return Err(format!("block {h}: its extension block says height {}", m.height));
            }
            s.connect(&mut w, h, b.header.time, &m)?;
            kernels.extend(m.kernels.iter().map(|k| k.id));
            spent.extend(m.inputs.iter().map(|i| i.output_id));
        }
        s.set_done(&mut w, h, bid.0)?;
        h += 1;
    }
    if h == done + 1 {
        return Ok(false);
    }
    w.commit().map_err(crate::store::e)?;
    if !kernels.is_empty() || !spent.is_empty() {
        c.confirmed(&kernels, &spent);
    }
    c.status(h - 1, None);
    Ok(true)
}

/// After a round that took `took`: while it catches up (a long round, hundreds of blocks read from the disk) it rests as
/// long as it worked, so the disk keeps half its time for the chain's own new blocks (user 2026-12-22, LTC main: "the
/// HDD should keep some air"); at the tip a round takes milliseconds and there is no rest
pub fn rest_after(took: Duration) -> Duration {
    if took >= Duration::from_secs(1) { took } else { Duration::ZERO }
}

pub fn run(s: &Store, c: &dyn Chain) {
    c.say("mweb: starts (from block 0, finds the first MWEB block itself)");
    while !c.stopping() {
        let t0 = Instant::now();
        match step(s, c) {
            Ok(true) => {
                let rest = rest_after(t0.elapsed());
                if !rest.is_zero() {
                    c.wait(rest);
                }
            }
            Ok(false) => c.wait(Duration::from_secs(2)),
            Err(e) => {
                c.say(&format!("mweb: {e}; again in a minute"));
                c.status(0, Some(e));
                c.wait(Duration::from_secs(60));
            }
        }
    }
    c.say("mweb: stopped");
}

#[cfg(test)]
mod rest_tests {
    use std::time::Duration;

    #[test]
    fn it_rests_as_long_as_it_read_while_catching_up_and_never_at_the_tip() {
        assert_eq!(super::rest_after(Duration::from_secs(10)), Duration::from_secs(10));
        assert_eq!(super::rest_after(Duration::from_millis(1500)), Duration::from_millis(1500));
        assert_eq!(super::rest_after(Duration::from_millis(40)), Duration::ZERO);
    }
}
