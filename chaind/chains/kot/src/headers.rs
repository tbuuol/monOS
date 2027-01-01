//! What Kotia's headers say without their blocks, and what they count (Kotia Core 28: GetHeaderProof,
//! ContextualCheckBlockHeader, GetBlockProof).
//!
//! Above block 1,000,000 the version tells a mined block from a staked one. So the difficulty a block of that kind must
//! have is known before its body comes, and with it the work it adds: the chain with the most work is the valid one, not
//! the one with the most blocks. A staked block today counts as much as tens of thousands of mined ones; whoever mines
//! alone makes a longer chain, but never a heavier one. Because the bits are checked here nobody can claim more work than
//! the difficulty gives, and a mined header has to show its proof of work as well. Whether a staked one was made with
//! coins only its body tells; a branch whose blocks do not come or are wrong is dropped by the core as before.

use crate::kotia::{bits_after, scrypt_reactivated, Seen, SCRYPT_POW_VERSION_BIT, V2_TIME};
use crate::switch;
use crate::values::{LAST_MINED, LAST_POW_BLOCK, MAX_REORG, SCRYPT_REACTIVATION_TIME};
use arcade_chain::kotia_pos::{FUTURE_DRIFT, STAKE_TIMESTAMP_MASK};
use arcade_chain::params::MEDIAN_TIME_SPAN;
use arcade_chain::pow::{meets_target, try_pow_hash, work_from_bits, PowAlgo, U256};
use arcade_chain::{Hash256, Header};
use chaind_core::module::{HeaderAt, HeaderRules, HeaderRun, Refused};
use std::sync::Mutex;

/// The rules of Kotia's headers, for the core.
#[derive(Default)]
pub struct Headers {
    /// what the header checked last leaves for the next one, so that it is not read back every time
    last: Mutex<Option<Tail>>,
}

/// What the next header needs from the chain under it.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Tail {
    height: u32,
    id: Hash256,
    /// the times of this block and the 10 before it, the newest last
    times: Vec<u32>,
    /// the last two staked and the last two mined blocks, the newest first; None: only their bodies say so
    pos: [Option<Seen>; 2],
    pow: [Option<Seen>; 2],
}

/// The median of up to 11 block times (GetMedianTimeOfLastBlocks).
fn median(times: &[u32]) -> u32 {
    let mut t = times.to_vec();
    t.sort_unstable();
    t.get(t.len() / 2).copied().unwrap_or(0)
}

/// Is the header at `height` that of a mined block? None: the header does not say it (up to LAST_POW_BLOCK).
/// `before`: the times of the 11 blocks before it.
fn mined(h: &Header, height: u32, before: &[u32]) -> Option<bool> {
    (height > LAST_POW_BLOCK).then(|| h.version & SCRYPT_POW_VERSION_BIT != 0 && scrypt_reactivated(height, median(before)))
}

fn put(slot: &mut [Option<Seen>; 2], s: Seen) {
    slot[1] = slot[0].replace(s);
}

impl Tail {
    /// Read back from the chain, for a header on top of the block at `height`.
    fn load(height: u32, at: HeaderAt) -> Result<Tail, String> {
        let read = |h: u32| at(h).ok_or_else(|| format!("header {h} is not there"));
        let times = |last: u32| (last.saturating_sub(MEDIAN_TIME_SPAN as u32 - 1)..=last).map(|h| read(h).map(|x| x.1.time)).collect::<Result<Vec<u32>, String>>();
        let mut t = Tail { height, id: read(height)?.0, times: times(height)?, pos: [None, None], pow: [None, None] };
        let older = |slot: &mut [Option<Seen>; 2], s: Seen| {
            if let Some(free) = slot.iter_mut().find(|x| x.is_none()) {
                *free = Some(s);
            }
        };
        let mut h = height;
        while h > LAST_POW_BLOCK && (t.pos[1].is_none() || t.pow[1].is_none()) {
            let hd = read(h)?.1;
            let s = Seen { bits: hd.bits, time: hd.time };
            // the times are only asked where the version claims a mined block
            let is_mined = hd.version & SCRYPT_POW_VERSION_BIT != 0 && mined(&hd, h, &times(h - 1)?) == Some(true);
            older(if is_mined { &mut t.pow } else { &mut t.pos }, s);
            // from here down everything is staked until LAST_POW_BLOCK
            if hd.time < SCRYPT_REACTIVATION_TIME && t.pos[1].is_some() {
                break;
            }
            h -= 1;
        }
        for x in LAST_MINED {
            if x <= height {
                let hd = read(x)?.1;
                older(&mut t.pow, Seen { bits: hd.bits, time: hd.time });
            }
        }
        Ok(t)
    }

    /// The rules of a header on top of this, `now` being the time; then it is the last one itself.
    fn next(&mut self, id: &Hash256, h: &Header, now: u64) -> Result<(), Refused> {
        let broken = |why: String| Err(Refused::Broken(why));
        let height = self.height + 1;
        // (the median time past of Kotia is the time of the block itself, since protocol v2)
        if self.times.last().is_some_and(|last| h.time <= *last) {
            return broken("not later than its parent (time-too-old)".into());
        }
        if h.version < 7 && h.time >= V2_TIME {
            return broken(format!("block version {} too old (bad-version)", h.version));
        }
        let seen = Seen { bits: h.bits, time: h.time };
        if let Some(mined) = mined(h, height, &self.times) {
            if h.time as u64 > now + FUTURE_DRIFT as u64 {
                return Err(Refused::Early(format!("{} s ahead of our clock (time-too-new)", h.time as u64 - now)));
            }
            if !mined && h.time & STAKE_TIMESTAMP_MASK != 0 {
                return broken("a staked block at a time that is no multiple of 16 s (bad-pos-time)".into());
            }
            let slot = if mined { &mut self.pow } else { &mut self.pos };
            if let [Some(last), Some(before)] = *slot {
                let want = bits_after(last, before);
                if h.bits != want {
                    return broken(format!("bits {:08x}, a {} block here has {want:08x} (bad-diffbits)", h.bits, if mined { "mined" } else { "staked" }));
                }
            }
            if mined && !try_pow_hash(PowAlgo::Scrypt, &h.encode()).is_some_and(|x| meets_target(&x, h.bits)) {
                return broken("proof of work misses its target (high-hash)".into());
            }
            put(slot, seen);
        } else if LAST_MINED.contains(&height) {
            put(&mut self.pow, seen);
        }
        if self.times.len() == MEDIAN_TIME_SPAN {
            self.times.remove(0);
        }
        self.times.push(h.time);
        (self.height, self.id) = (height, *id);
        Ok(())
    }
}

/// Headers one after the other on one branch.
struct Run<'a> {
    of: &'a Headers,
    tail: Tail,
}

impl HeaderRun for Run<'_> {
    fn next(&mut self, id: &Hash256, h: &Header) -> Result<(), Refused> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        self.tail.next(id, h, now)
    }
}

impl Drop for Run<'_> {
    fn drop(&mut self) {
        *self.of.last.lock().unwrap_or_else(|e| e.into_inner()) = Some(self.tail.clone());
    }
}

impl HeaderRules for Headers {
    fn on_top_of(&self, height: u32, at: HeaderAt) -> Result<Box<dyn HeaderRun + '_>, String> {
        // it depends on nothing but the blocks up to that id: right whenever that is the block we stand on
        let known = self.last.lock().unwrap_or_else(|e| e.into_inner()).take();
        let tail = match known.filter(|t| t.height == height && at(height).is_some_and(|x| x.0 == t.id)) {
            Some(t) => t,
            None => Tail::load(height, at)?,
        };
        Ok(Box::new(Run { of: self, tail }))
    }

    fn work(&self, h: &Header) -> U256 {
        work_from_bits(h.bits)
    }

    fn max_reorg(&self) -> u32 {
        MAX_REORG
    }

    fn changed(&self, tip: u32, at: HeaderAt) {
        switch::changed(tip, at);
    }

    fn witness_from(&self) -> u32 {
        switch::start()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::kotia_pos::next_bits;

    /// where the made-up chain begins: under it lies what LAST_MINED and the first staked blocks need
    const FROM: u32 = LAST_POW_BLOCK - 20;
    const LIMIT: u32 = 0x1e0f_ffff;
    const STAKED: i32 = 0x2000_0000;
    const MINED: i32 = STAKED | SCRYPT_POW_VERSION_BIT;
    /// one staked block every 112 s, all with the bits their predecessors ask for: a little too fast, so it gets harder
    const STEP: u32 = 112;

    /// A chain from FROM on. Up to LAST_POW_BLOCK mined blocks, then staked ones, `n` in all.
    struct Chain(Vec<(Hash256, Header)>);

    impl Chain {
        fn new(first_time: u32, n: u32) -> Chain {
            let mut c = Chain(Vec::new());
            for i in 0..n {
                let bits = if FROM + i <= LAST_POW_BLOCK { 0x1d3f_ffff } else { c.want(false) };
                c.push(c.header(STAKED, first_time + i * STEP, bits));
            }
            c
        }
        fn tip(&self) -> u32 {
            FROM + self.0.len() as u32 - 1
        }
        fn at(&self, h: u32) -> Option<(Hash256, Header)> {
            self.0.get(h.checked_sub(FROM)? as usize).copied()
        }
        fn header(&self, version: i32, time: u32, bits: u32) -> Header {
            Header { version, prev: self.0.last().map_or(Hash256::ZERO, |x| x.0), merkle_root: Hash256::ZERO, time, bits, nonce: 0 }
        }
        fn push(&mut self, h: Header) {
            self.0.push((h.hash(), h));
        }
        fn tail(&self) -> Tail {
            Tail::load(self.tip(), &|h| self.at(h)).unwrap()
        }
        /// the bits the next block of a kind has; the limit where the last two are not known
        fn want(&self, mined: bool) -> u32 {
            let t = self.tail();
            let last = if mined { t.pow } else { t.pos };
            match last {
                [Some(a), Some(b)] => next_bits(a.bits, a.time, b.time),
                _ => LIMIT,
            }
        }
        fn last_time(&self) -> u32 {
            self.0.last().unwrap().1.time
        }
        /// The answer to a header on top; now = its own time.
        fn ask(&self, h: Header) -> Result<(), String> {
            self.ask_at(h, h.time as u64)
        }
        fn ask_at(&self, h: Header, now: u64) -> Result<(), String> {
            self.tail().next(&h.hash(), &h, now).map_err(|e| match e {
                Refused::Broken(w) => w,
                Refused::Early(w) => format!("early: {w}"),
            })
        }
    }

    /// a time on the stake mask, long before the reactivation, and one after it
    const BEFORE: u32 = 1_790_000_000 - 1_790_000_000 % 16;
    const AFTER: u32 = SCRYPT_REACTIVATION_TIME + 100_000 - (SCRYPT_REACTIVATION_TIME + 100_000) % 16;

    #[test]
    fn a_staked_header_has_exactly_the_bits_of_its_kind() {
        let c = Chain::new(BEFORE, 60);
        let (time, want) = (c.last_time() + STEP, c.want(false));
        c.ask(c.header(STAKED, time, want)).unwrap();
        // one step harder would be more work, one easier less: neither is taken
        assert_ne!(want, LIMIT);
        for bits in [want - 1, want + 1, 0x1b00_ffff, LIMIT] {
            assert!(c.ask(c.header(STAKED, time, bits)).unwrap_err().contains("bad-diffbits"), "{bits:08x}");
        }
        // before the reactivation bit 27 says nothing: the block is staked all the same
        c.ask(c.header(MINED, time, want)).unwrap();
    }

    #[test]
    fn the_times_of_a_header() {
        let c = Chain::new(BEFORE, 60);
        let (last, want) = (c.last_time(), c.want(false));
        assert!(c.ask(c.header(STAKED, last, want)).unwrap_err().contains("time-too-old"));
        assert!(c.ask(c.header(STAKED, last - 16, want)).unwrap_err().contains("time-too-old"));
        assert!(c.ask(c.header(STAKED, last + 17, want)).unwrap_err().contains("bad-pos-time"));
        c.ask(c.header(STAKED, last + 16, want)).unwrap();
        // 15 s ahead of our clock is fine, more is too early, and nobody's fault
        let h = c.header(STAKED, last + 32, want);
        c.ask_at(h, h.time as u64 - 15).unwrap();
        let e = c.ask_at(h, h.time as u64 - 16).unwrap_err();
        assert!(e.starts_with("early: 16 s") && e.contains("time-too-new"), "{e}");
        assert!(c.ask(c.header(6, last + 32, want)).unwrap_err().contains("bad-version"));
    }

    #[test]
    fn a_mined_header_shows_its_work_and_has_the_bits_of_the_mined_ones() {
        let c = Chain::new(AFTER, 60);
        // the first one after the pause goes on from the last two before it
        let two = LAST_MINED.map(|h| c.at(h).unwrap().1);
        let want = next_bits(two[0].bits, two[0].time, two[1].time);
        assert_eq!(c.want(true), want);
        // on the real chain (block 999,999 with its bits, 65 s after 999,997)
        assert_eq!(next_bits(0x1c04_4523, 1_717_185_620, 1_717_185_555), 0x1c03_9e21);
        assert_ne!(want, c.want(false));
        // no multiple of 16 s is asked of it
        let time = c.last_time() + 3;
        assert!(c.ask(c.header(MINED, time, want)).unwrap_err().contains("high-hash"));
        assert!(c.ask(c.header(MINED, time, c.want(false))).unwrap_err().contains("bad-diffbits"));
        assert!(c.ask(c.header(MINED, time, LIMIT)).unwrap_err().contains("bad-diffbits"));
        // without the bit it is a staked one
        assert!(c.ask(c.header(STAKED, time, want)).unwrap_err().contains("bad-pos-time"));

        // one that has its work, at the easiest target (the block of the index's own test): it is the last mined one then
        let h = crate::index::tests::mined_header();
        let c = Chain::new(h.time - 16 - 59 * STEP, 60);
        let mut t = c.tail();
        t.pow = [Some(Seen { bits: LIMIT, time: 100_000 }), Some(Seen { bits: LIMIT, time: 1_000 })];
        let pos = t.pos;
        let mut other = t.clone();
        assert!(t.next(&h.hash(), &h, h.time as u64).is_ok());
        assert_eq!((t.pow, t.pos), ([Some(Seen { bits: LIMIT, time: h.time }), Some(Seen { bits: LIMIT, time: 100_000 })], pos));
        assert_eq!((t.height, t.id, *t.times.last().unwrap(), t.times.len()), (c.tip() + 1, h.hash(), h.time, 11));
        // anything else in it is another hash
        let h = Header { nonce: h.nonce + 1, ..h };
        assert!(matches!(other.next(&h.hash(), &h, h.time as u64), Err(Refused::Broken(w)) if w.contains("high-hash")));
    }

    #[test]
    fn scrypt_comes_back_with_the_median_of_the_eleven_blocks_before() {
        // the reactivation lies between the times of these blocks
        let first = SCRYPT_REACTIVATION_TIME - SCRYPT_REACTIVATION_TIME % 16 - 40 * STEP;
        let c = Chain::new(first, 60);
        for n in 25..60u32 {
            let part = Chain(c.0[..n as usize].to_vec());
            let mut last: Vec<u32> = part.0[n as usize - 11..].iter().map(|x| x.1.time).collect();
            last.sort_unstable();
            let on = last[5] >= SCRYPT_REACTIVATION_TIME;
            let h = part.header(MINED, part.last_time() + 16, 0);
            assert_eq!(mined(&h, part.tip() + 1, &part.tail().times), Some(on), "{n}");
            assert_eq!(mined(&Header { version: STAKED, ..h }, part.tip() + 1, &part.tail().times), Some(false));
        }
        assert_eq!(mined(&c.header(MINED, AFTER, 0), LAST_POW_BLOCK, &[AFTER; 11]), None);
    }

    /// What is carried along is the same as what is read back: over LAST_POW_BLOCK, and on staked and mined blocks in turn.
    #[test]
    fn carried_along_and_read_back_are_the_same() {
        let c = Chain::new(BEFORE, 60);
        let mut t = Chain(c.0[..11].to_vec()).tail();
        for n in 12..=60 {
            let (id, h) = c.0[n - 1];
            assert!(t.next(&id, &h, h.time as u64).is_ok(), "{n}");
            assert_eq!(t, Chain(c.0[..n].to_vec()).tail(), "{n}");
        }

        let mut c = Chain::new(AFTER, 40);
        let rules = Headers::default();
        let mut t = c.tail();
        for i in 0..60u32 {
            // the mined ones without their work: that is asked above, here only the order of the two kinds matters
            let is_mined = i % 5 == 1 || i % 7 == 2;
            let time = c.last_time() + 16 + if is_mined { i % 9 } else { 16 - (c.last_time() + 16) % 16 };
            let h = c.header(if is_mined { MINED } else { STAKED }, time, c.want(is_mined));
            if is_mined {
                put(&mut t.pow, Seen { bits: h.bits, time });
                t.times.remove(0);
                t.times.push(time);
                (t.height, t.id) = (t.height + 1, h.hash());
            } else {
                assert!(t.next(&h.hash(), &h, time as u64).is_ok(), "{i}");
            }
            c.push(h);
            assert_eq!(t, c.tail(), "{i}");
        }
        // what a run leaves is used only on the very same block
        *rules.last.lock().unwrap() = Some(Tail { times: vec![7], ..t.clone() });
        drop(rules.on_top_of(c.tip(), &|h| c.at(h)).unwrap());
        assert_eq!(rules.last.lock().unwrap().as_ref().unwrap().times, [7]);
        *rules.last.lock().unwrap() = Some(Tail { id: Hash256([1; 32]), times: vec![7], ..t.clone() });
        drop(rules.on_top_of(c.tip(), &|h| c.at(h)).unwrap());
        assert_eq!(rules.last.lock().unwrap().as_ref(), Some(&t));
        assert!(rules.on_top_of(c.tip() + 1, &|h| c.at(h)).is_err());
    }

    /// Why this is here: thousands of mined blocks do not weigh as much as one staked one of today.
    #[test]
    fn a_staked_block_outweighs_thousands_of_mined_ones() {
        let rules = Headers::default();
        let c = Chain::new(BEFORE, 1);
        // the difficulties of December 2026: staked about 2.4 million, the first mined block after the pause about 71
        let (staked, mined) = (rules.work(&c.header(STAKED, 0, 0x1a06_e8f5)), rules.work(&c.header(MINED, 0, 0x1c03_9b5e)));
        assert!(mined.mul_u64(30_000).unwrap() < staked && staked < mined.mul_u64(40_000).unwrap());
        assert_eq!(rules.max_reorg(), 500);
    }
}
