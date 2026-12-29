//! When SegWit, Taproot and the `qkot1z...` addresses of Kotia start (Kotia Core 28.4.0, versionbits.cpp). The staked
//! blocks decide: at every height that 1,000 divides, the last 1,000 staked ones below it are counted. As soon as 750 of
//! them carry bit 3 in their version, the new kinds start 10,000 blocks later, and nothing stops that any more. Mined
//! blocks (version bit 27) are passed over: a miner cannot decide this, and cannot hold it up.
//!
//! All of it comes from the headers of the best chain alone, so it is known before the first block it matters for: the
//! core tells every change of its headers (`headers.rs`), also when it goes back to an earlier branch.
//! (The rule of the `Q...` addresses is not part of this. It holds in every block.)

use crate::kotia::SCRYPT_POW_VERSION_BIT;
use crate::values::VOTE;
use arcade_chain::Hash256;
use chaind_core::module::HeaderAt;
use std::sync::atomic::{AtomicU32, Ordering::SeqCst};
use std::sync::Mutex;

/// How the blocks decide (Consensus::Params: the deployment, and the numbers around it).
pub struct Vote {
    /// the bit of the version that says yes
    pub bit: u32,
    /// the count begins with the first period that follows a block of this time
    pub start_time: u32,
    /// blocks in a period, and staked blocks in a count
    pub window: u32,
    /// so many of them have to say yes
    pub need: u32,
    /// periods from the decision to the start
    pub wait: u32,
}

/// Where it stands for the blocks of one period.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// nothing is counted yet
    Waiting,
    /// at the end of this period the blocks are counted
    Counting,
    /// decided at the end of the period before period `from`
    Decided { from: u32 },
}

impl State {
    /// The state of period `k`, from that of the one before it.
    fn next(self, v: &Vote, k: u32, at: HeaderAt) -> Option<State> {
        let last = k * v.window - 1;
        Some(match self {
            State::Waiting if at(last)?.1.time >= v.start_time => State::Counting,
            State::Counting if count(v, last, at)? >= v.need => State::Decided { from: k },
            same => same,
        })
    }

    /// The first block with the new kinds.
    fn start(self, v: &Vote) -> Option<u32> {
        match self {
            State::Decided { from } => Some((from + v.wait) * v.window),
            _ => None,
        }
    }

    /// Do our own blocks of period `k` say yes? As long as it is counted, and on until the start.
    fn says_yes(self, v: &Vote, k: u32) -> bool {
        match self {
            State::Waiting => false,
            State::Counting => true,
            State::Decided { from } => k < from + v.wait,
        }
    }
}

/// How many of the last staked blocks up to height `last` say yes. None: a header is missing.
fn count(v: &Vote, last: u32, at: HeaderAt) -> Option<u32> {
    let (mut counted, mut yes) = (0, 0);
    for h in (0..=last).rev() {
        let version = at(h)?.1.version;
        if version & SCRYPT_POW_VERSION_BIT != 0 {
            continue;
        }
        counted += 1;
        // version bits (BIP 9): the top three bits are 001
        if version as u32 & 0xe000_0000 == 0x2000_0000 && version >> v.bit & 1 == 1 {
            yes += 1;
        }
        if counted == v.window {
            break;
        }
    }
    Some(yes)
}

/// What was worked out last: the period a block on top of the best header belongs to, its state, and the id of the
/// block before the period (0 for the first one), which says on which chain that holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Known {
    k: u32,
    id: Hash256,
    state: State,
}

/// The state for a block on top of the header at `tip`. `known`, an earlier answer, saves the way as far as it still
/// belongs to this chain. None: a header is missing.
fn after(v: &Vote, tip: u32, at: HeaderAt, known: Option<Known>) -> Option<Known> {
    let k = (tip + 1) / v.window;
    let id_before = |k: u32| if k == 0 { Some(Hash256::ZERO) } else { at(k * v.window - 1).map(|x| x.0) };
    let (mut j, mut state) = match known.filter(|x| x.k <= k && id_before(x.k) == Some(x.id)) {
        Some(x) => (x.k, x.state),
        // from the last period that follows a block from before the start of the count: nothing was counted until there
        None => {
            let mut j = k;
            while j > 0 && at(j * v.window - 1)?.1.time >= v.start_time {
                j -= 1;
            }
            (j, State::Waiting)
        }
    };
    while j < k {
        j += 1;
        state = state.next(v, j, at)?;
    }
    Some(Known { k, id: id_before(k)?, state })
}

/// the first height with the new kinds; u32::MAX: not decided
static START: AtomicU32 = AtomicU32::new(u32::MAX);
static LAST: Mutex<Option<Known>> = Mutex::new(None);

/// The best chain of headers is another one now, up to height `tip`.
pub fn changed(tip: u32, at: HeaderAt) {
    let say = |s: String| chaind_core::log::log("kotia", &s);
    let mut last = LAST.lock().unwrap();
    let Some(now) = after(&VOTE, tip, at, *last) else {
        return say(format!("SegWit, Taproot and qkot1z: the headers under {tip} are not complete, nothing counted"));
    };
    if last.is_none_or(|x| (x.k, x.id) != (now.k, now.id)) && now.state == State::Counting {
        let yes = count(&VOTE, now.k * VOTE.window - 1, at).unwrap_or(0);
        say(format!("SegWit, Taproot and qkot1z: {yes} of the last {} staked blocks say yes, {} decide", VOTE.window, VOTE.need));
    }
    *last = Some(now);
    let start = now.state.start(&VOTE).unwrap_or(u32::MAX);
    if START.swap(start, SeqCst) != start {
        say(if start == u32::MAX { "SegWit, Taproot and qkot1z: not decided any more, another branch is the best one".into() } else { format!("SegWit, Taproot and qkot1z: decided, they start with block {start}") });
    }
}

/// The first height with SegWit, Taproot and `qkot1z...`; u32::MAX as long as it is not decided.
pub fn start() -> u32 {
    #[cfg(test)]
    if let Some(h) = tests::FIXED.with(|f| f.get()) {
        return h;
    }
    START.load(SeqCst)
}

/// Do they hold in a block at this height?
pub fn on(height: u32) -> bool {
    height >= start()
}

/// The version of a staked block of ours on top of the best header.
pub fn version() -> i32 {
    let yes = LAST.lock().unwrap().is_some_and(|x| x.state.says_yes(&VOTE, x.k));
    0x2000_0000 | if yes { 1 << VOTE.bit } else { 0 }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use arcade_chain::hash::sha256d;
    use arcade_chain::Header;
    use std::cell::Cell;

    thread_local! {
        /// for the tests of the rules: the start as this thread sees it
        pub static FIXED: Cell<Option<u32>> = const { Cell::new(None) };
    }

    /// Runs `f` as if the new kinds started at this height.
    pub fn with_start<R>(height: u32, f: impl FnOnce() -> R) -> R {
        let before = FIXED.with(|c| c.replace(Some(height)));
        let r = f();
        FIXED.with(|c| c.set(before));
        r
    }

    // the versions of Kotia Core's own test (src/test/versionbits_tests.cpp)
    const OLD: i32 = 0x2000_0000;
    const NEW: i32 = OLD | 1 << 3;
    /// does not count, whatever else it says
    const MINED: i32 = NEW | 1 << 27;
    const V: Vote = Vote { bit: 3, start_time: 1_798_761_600, window: 1_000, need: 750, wait: 10 };

    /// Headers with nothing in them but what is counted.
    struct Chain(Vec<(Hash256, Header)>);

    impl Chain {
        fn new() -> Chain {
            Chain(Vec::new())
        }
        /// blocks of this version until there are `n`
        fn mine(&mut self, n: usize, time: u32, version: i32) -> &mut Chain {
            while self.0.len() < n {
                let h = Header { version, prev: self.0.last().map_or(Hash256::ZERO, |x| x.0), merkle_root: Hash256::ZERO, time, bits: 0, nonce: 0 };
                self.0.push((sha256d(&h.encode()), h));
            }
            self
        }
        fn known(&self, before: Option<Known>) -> Known {
            after(&V, self.0.len() as u32 - 1, &|h| self.0.get(h as usize).copied(), before).unwrap()
        }
        /// The state on top of the chain; it does not matter what was known before.
        fn state(&self, before: &mut Option<Known>) -> State {
            let now = self.known(*before);
            assert_eq!(now, self.known(None));
            *before = Some(now);
            now.state
        }
        fn count(&self) -> u32 {
            count(&V, self.0.len() as u32 - 1, &|h| self.0.get(h as usize).copied()).unwrap()
        }
    }

    /// Kotia Core's `staked_blocks_start_the_new_addresses`, step for step
    #[test]
    fn staked_blocks_start_the_new_addresses() {
        let t = V.start_time;
        let (mut c, mut k) = (Chain::new(), None);
        assert_eq!(c.mine(1000, t - 1, NEW).state(&mut k), State::Waiting);
        assert!(!k.unwrap().state.says_yes(&V, 1));
        assert_eq!(c.mine(2000, t, OLD).state(&mut k), State::Counting);
        assert!(k.unwrap().state.says_yes(&V, 2));
        // a miner alone changes nothing
        assert_eq!(c.mine(3000, t, MINED).state(&mut k), State::Counting);
        assert_eq!(c.count(), 0);
        // 749 of the last 1000 staked blocks are not enough
        assert_eq!(c.mine(3251, t, OLD).mine(4000, t, NEW).state(&mut k), State::Counting);
        assert_eq!(c.count(), 749);
        // with mined ones in between it is still the last 1000 staked ones that decide, but only at the end of a period
        assert_eq!(c.mine(4500, t, MINED).mine(4501, t, NEW).mine(4999, t, MINED).state(&mut k), State::Counting);
        assert_eq!(c.count(), 750);
        assert_eq!(c.mine(5000, t, MINED).state(&mut k), State::Decided { from: 5 });
        // now everybody has ten periods to update, and nothing stops it any more
        for h in (5000..15_000).step_by(1000) {
            for n in [h, h + 1, h + 999] {
                let s = c.mine(n, t, OLD).state(&mut k);
                assert_eq!((s, s.start(&V)), (State::Decided { from: 5 }, Some(15_000)));
                assert!(s.says_yes(&V, k.unwrap().k), "block {n}");
            }
        }
        // the start: whoever builds on it says nothing any more
        for n in [15_000, 15_001, 20_000] {
            let s = c.mine(n, t, OLD).state(&mut k);
            assert_eq!(s.start(&V), Some(15_000));
            assert!(!s.says_yes(&V, k.unwrap().k), "block {n}");
        }
    }

    /// Kotia Core's `statistics_of_the_last_staked_blocks`
    #[test]
    fn mined_blocks_leave_the_count_where_it_is() {
        let t = V.start_time;
        // less blocks than are looked at, and only mined ones at first
        let mut c = Chain::new();
        assert_eq!(c.mine(10, t, MINED).count(), 0);
        assert_eq!(c.mine(11, t, NEW).mine(12, t, OLD).mine(13, t, NEW).count(), 2);
        // 750 are enough, also if there were only 751 staked blocks since the beginning
        assert_eq!(c.mine(1000, t, MINED).known(None).state, State::Counting);
        assert_eq!(c.mine(1252, t, MINED).mine(2000, t, NEW).known(None).state, State::Decided { from: 2 });
        // 250 of the last 1000 may be old ones, one more is too much
        for (old, state) in [(250, State::Decided { from: 3 }), (251, State::Counting)] {
            let mut c = Chain::new();
            c.mine(1000, t, OLD).mine(2000, t, MINED).mine(3000 - old, t, NEW).mine(3000, t, OLD);
            assert_eq!(c.known(None).state, state, "{old}");
        }
        let mut c = Chain::new();
        assert_eq!(c.mine(1000, t, OLD).mine(1750, t, NEW).mine(2000, t, MINED).known(None).state, State::Decided { from: 2 });
    }

    /// Bit 3 counts only in a version of the kind that names bits
    #[test]
    fn other_versions_say_nothing() {
        let t = V.start_time;
        for (version, yes) in [(NEW, 10), (NEW | 1 << 28, 10), (NEW | 1, 10), (1 << 3, 0), (0x6000_0008, 0), (-1, 0), (i32::MIN | 8, 0), (OLD, 0), (7, 0)] {
            assert_eq!(Chain::new().mine(10, t, version).count(), yes, "{version:08x}");
        }
    }

    /// Another branch: what was decided on the old one is worked out again
    #[test]
    fn a_reorg_takes_the_decision_back() {
        let t = V.start_time;
        let (mut a, mut k) = (Chain::new(), None);
        assert_eq!(a.mine(1999, t, NEW).state(&mut k), State::Counting);
        assert_eq!(a.mine(2100, t, NEW).state(&mut k), State::Decided { from: 2 });
        // the blocks from 1700 on are others now: 700 say yes
        let mut b = Chain(a.0[..1700].to_vec());
        assert_eq!(b.mine(2100, t, OLD).state(&mut k), State::Counting);
        assert_eq!(b.count(), 600);
        // and shorter than the boundary: not counted yet
        a.0.truncate(1990);
        assert_eq!(a.state(&mut k), State::Counting);
        assert_eq!(a.mine(2000, t, NEW).state(&mut k), State::Decided { from: 2 });
        // a header that is missing: no answer
        assert!(after(&V, 1999, &|h| if h == 1500 { None } else { a.0.get(h as usize).copied() }, None).is_none());
    }

    /// The numbers of the main network, as v28.4.0 has them (src/test/kotia_tests.cpp)
    #[test]
    fn the_numbers_of_the_main_network() {
        assert_eq!((VOTE.bit, VOTE.start_time, VOTE.window, VOTE.need, VOTE.wait), (V.bit, V.start_time, V.window, V.need, V.wait));
        assert!(VOTE.start_time < crate::values::SCRYPT_REACTIVATION_TIME);
        // nothing is decided in a program that has seen no headers, and a test may set it for itself
        assert_eq!((start(), on(u32::MAX - 1), version()), (u32::MAX, false, OLD));
        with_start(100, || assert!(!on(99) && on(100)));
        assert!(!on(100));
    }
}
