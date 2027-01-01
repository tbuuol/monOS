//! Blocks in and out: the MWEB index follows the chain's txindex (never ahead of it) and reads the raw blocks itself.
//! It starts at block 0 (no fixed height, user 2026-12-21): a block without an extension block writes nothing, so the
//! index finds the chain's first MWEB block itself.
//!
//! The block's hash does not cover its MWEB part, so every copy is checked here before anything of it is written
//! (Litecoin Core: mweb_node.cpp ContextualCheckBlock, CoinsViewCache::ApplyBlockChanges): the HogEx names the header, the
//! header names the kernels, all outputs so far and which of them are unspent (mmr.rs). A copy that fails is fetched once
//! more from another peer (`Chain::again`); until a whole one is there the index stands at the block before, with the
//! reason in the status. Not checked: amounts and signatures in the MWEB part, the miners' work stands for them.

use crate::mmr::State;
use crate::parse::MwBlock;
use crate::store::Store;
use arcade_chain::{Block, Hash256};
use std::time::{Duration, Instant};

pub trait Chain {
    fn stopping(&self) -> bool;
    /// how far the txindex is
    fn indexed(&self) -> u32;
    /// None: not on disk (yet, or not any more: a reorg)
    fn block(&self, h: u32) -> Option<Vec<u8>>;
    fn id_at(&self, h: u32) -> Option<Hash256>;
    fn format(&self) -> &arcade_chain::Format;
    fn say(&self, s: &str);
    fn wait(&self, d: Duration);
    fn status(&self, done: u32, error: Option<String>);
    /// blocks were taken in: their kernels and the MWEB outputs they spend (the mempool lets go of those transactions)
    fn confirmed(&self, kernels: &[[u8; 32]], spent: &[[u8; 32]]);
    /// from this height on every block has an MWEB part (None: not known, regtest)
    fn mweb_from(&self) -> Option<u32>;
    /// what Litecoin Core 24 asks of a block's MWEB part besides (None: nothing is asked)
    fn rules(&self) -> Option<&Rules> {
        None
    }
    /// Block `h` once more from another peer; the first copy that passes `good` takes the place of the one on disk
    fn again(&self, h: u32, id: Hash256, good: &dyn Fn(&Block) -> Result<(), String>) -> Result<(), String>;
}

/// MWEB outputs that must not be spent any more (Litecoin Core 24, chainparams.cpp GetFrozenMWEBOutputIDs; not on testnet)
pub const FROZEN: [[u8; 32]; 1] = [[
    0x2f, 0x3a, 0x08, 0xd9, 0xf5, 0xef, 0x5f, 0x38, 0x83, 0x86, 0xc1, 0x1e, 0xfe, 0x93, 0x53, 0x94, 0xb1, 0x4b, 0x52, 0x42, 0x20, 0xcf, 0xf4, 0xec, 0x5c, 0x81, 0x94, 0x2b, 0x82, 0xe6, 0x94, 0xf7,
]];
fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The one block whose inputs say something else of their coins than the coins do (mweb_input_metadata_grandfather_blockhash)
const OTHER_INPUTS: &str = "d1695b5d115f86927a9763768218118ba88b315844e1a0681fa08f6f008be622";
/// KERNEL_LOCK_HEIGHT_GRANDFATHER_HEIGHT: above it a kernel's lock height is a rule of the block
const LOCKS_ABOVE: u32 = 3_110_000;

/// Rules of a block's MWEB part that came with Litecoin Core 0.21.5.x and 24 (mweb_node.cpp, Block.cpp). Here they only go
/// into the log (user 2027-01-01), as `rules=check` does with the other rules of a block.
pub struct Rules {
    pub frozen: &'static [[u8; 32]],
    /// from this height a kernel that says it has peg-outs has some
    pub pegouts_from: u32,
    /// and one that says it has extra data
    pub extra_from: u32,
}

impl Rules {
    pub fn of(chain: &str) -> Rules {
        match chain {
            "ltcmain" => Rules { frozen: &FROZEN, pegouts_from: 3_154_440, extra_from: 3_172_640 },
            "ltctest" => Rules { frozen: &[], pegouts_from: 0, extra_from: 0 },
            _ => Rules { frozen: &FROZEN, pegouts_from: 0, extra_from: 0 },
        }
    }

    /// What block `h` breaks; `coin`: an output from before this block
    fn broken(&self, m: &MwBlock, h: u32, id: &str, coin: &dyn Fn(&[u8; 32]) -> Option<([u8; 33], [u8; 33])>) -> Vec<String> {
        let mut out = Vec::new();
        for k in &m.kernels {
            if let Some(l) = k.lock_height.filter(|l| h > LOCKS_ABOVE && *l > h) {
                out.push(format!("kernel {} is locked until {l}", hex(&k.id)));
            }
            if h >= self.pegouts_from && k.features & 0x04 != 0 && k.pegouts.is_empty() {
                out.push(format!("kernel {}: pegout feature set without pegouts (bad-mweb-empty-pegout)", hex(&k.id)));
            }
            if h >= self.extra_from && k.empty_extra {
                out.push(format!("kernel {}: extra data feature set without extra data (bad-mweb-empty-extradata)", hex(&k.id)));
            }
        }
        for i in &m.inputs {
            if self.frozen.contains(&i.output_id) {
                out.push(format!("frozen MWEB output {} spent (frozen-mweb-output-spent)", hex(&i.output_id)));
            }
            let own = m.outputs.iter().find(|o| o.id == i.output_id).map(|o| (o.commitment, o.ko));
            if id != OTHER_INPUTS && own.or_else(|| coin(&i.output_id)).is_some_and(|c| c != i.coin) {
                out.push(format!("an input says something else of output {} than the output does", hex(&i.output_id)));
            }
        }
        out
    }
}

/// This copy of block `h`, as far as it can be told without the outputs before it: its extension block (None: there is
/// none at this height) is the one the canonical block names. What the names stand for is left: `State::next`.
pub fn whole(b: &Block, h: u32, from: Option<u32>) -> Result<Option<MwBlock>, String> {
    b.check_uncovered(false, from).map_err(|e| e.to_string())?;
    let Some(m) = crate::parse::parse(&b.extra)? else {
        return if from.is_some_and(|f| h >= f) { Err("there is no MWEB part (mweb-missing)".into()) } else { Ok(None) };
    };
    let hogaddr = b.txs.last().filter(|t| t.hogex).and_then(|t| t.outputs.first()).and_then(|o| o.script_pubkey.strip_prefix(&[0x58, 0x20]));
    if hogaddr != Some(&m.hash[..]) {
        return Err("its MWEB header is not the one its HogEx names (mweb-hash-mismatch)".into());
    }
    if m.height != u64::from(h) {
        return Err(format!("its extension block says height {} (mweb-height-mismatch)", m.height));
    }
    Ok(Some(m))
}

const PIECE: u32 = 5_000;
const PIECE_TIME: Duration = Duration::from_secs(10);

/// One round. Ok(true): it did something. `st`: all outputs up to the block the index is at (None: not read yet; whatever
/// goes wrong with the database leaves None)
pub fn step(s: &Store, c: &dyn Chain, st: &mut Option<State>) -> Result<bool, String> {
    let mut have = st.take();
    let r = round(s, c, &mut have);
    // after an error of a block the state is still the one of the block before it
    if matches!(r, Ok(_) | Err(Stop::Block(_))) {
        *st = have;
    }
    r.map_err(|e| match e {
        Stop::Block(e) | Stop::Else(e) => e,
    })
}

/// Why a round ended
enum Stop {
    /// a block that is not whole, and no better copy: everything before it is written
    Block(String),
    /// the database, or an index that does not fit
    Else(String),
}

impl From<String> for Stop {
    fn from(e: String) -> Stop {
        Stop::Else(e)
    }
}

fn take_back(s: &Store, h: u32) -> Result<(), String> {
    let mut w = s.env.write_txn().map_err(crate::store::e)?;
    s.take_back(&mut w, h)?;
    w.commit().map_err(crate::store::e)
}

fn round(s: &Store, c: &dyn Chain, st: &mut Option<State>) -> Result<bool, Stop> {
    let from = c.mweb_from();
    let r = s.env.read_txn().map_err(crate::store::e)?;
    let (done, id) = s.done(&r)?;
    if id.is_some() && c.id_at(done).map(|x| x.0) != id {
        drop(r);
        *st = None;
        take_back(s, done)?;
        c.say(&format!("mweb: block {done} is not on the best chain: taken back"));
        return Ok(true);
    }
    if st.is_none() {
        let t0 = Instant::now();
        let got = State::read(s, &r, done)?;
        // the last block's header names what there is after it: do the rows say the same?
        if id.is_some() {
            let Some(raw) = c.block(done) else { return Ok(false) };
            let fits = Block::parse_with(&raw, c.format()).map_err(|e| e.to_string()).and_then(|b| whole(&b, done, from));
            if let Some(why) = match fits {
                Ok(None) => None,
                Ok(Some(m)) => (!got.is_after(&m)).then(|| "the index does not have what its header names".to_string()),
                Err(e) => Some(e),
            } {
                // rows of a copy that was not whole (nothing was checked before 2026-12-27): block by block back to
                // where they are right, and from there with the check
                drop(r);
                take_back(s, done)?;
                c.say(&format!("mweb: block {done}: {why}: taken back"));
                return Ok(true);
            }
        }
        c.say(&format!("mweb: {} outputs up to block {done}, {} of them unspent, as its header says ({} ms)", got.outputs.leaves(), got.unspent(), t0.elapsed().as_millis()));
        *st = Some(got);
    }
    drop(r);
    c.status(done, None);
    let target = c.indexed();
    if done >= target {
        return Ok(false);
    }
    let Some(st) = st.as_mut() else { return Ok(false) };
    let t0 = Instant::now();
    let mut w = s.env.write_txn().map_err(crate::store::e)?;
    let mut h = done + 1;
    let (mut kernels, mut spent) = (Vec::new(), Vec::new());
    let mut bad: Option<(Hash256, String)> = None;
    while h <= target && h <= done + PIECE && t0.elapsed() < PIECE_TIME && !c.stopping() {
        // not there, or another one: a reorg is under way, the next round sees it
        let (Some(raw), Some(bid)) = (c.block(h), c.id_at(h)) else { break };
        let b = match Block::parse_with(&raw, c.format()) {
            Ok(b) if b.id != bid => break,
            Ok(b) => b,
            Err(e) => {
                bad = Some((bid, format!("does not parse: {e}")));
                break;
            }
        };
        match whole(&b, h, from).and_then(|m| m.map(|m| st.next(&m).map(|n| (m, n))).transpose()) {
            Ok(Some((m, n))) => {
                if let Some(rules) = c.rules() {
                    for why in rules.broken(&m, h, &b.id.to_hex(), &|id| s.coin(&w, id).ok().flatten()) {
                        c.say(&format!("rules: mweb: block {h} ({}) breaks a rule: {why}", b.id.to_hex()));
                    }
                }
                s.connect(&mut w, h, b.header.time, &m)?;
                st.take(n);
                kernels.extend(m.kernels.iter().map(|k| k.id));
                spent.extend(m.inputs.iter().map(|i| i.output_id));
            }
            Ok(None) => {}
            Err(e) => {
                bad = Some((bid, e));
                break;
            }
        }
        s.set_done(&mut w, h, bid.0)?;
        h += 1;
    }
    // what came before a bad block is written all the same
    if h > done + 1 {
        w.commit().map_err(crate::store::e)?;
        if !kernels.is_empty() || !spent.is_empty() {
            c.confirmed(&kernels, &spent);
        }
        c.status(h - 1, None);
    } else {
        drop(w);
    }
    let Some((id, why)) = bad else { return Ok(h > done + 1) };
    let why = format!("block {h}: this copy is not whole: {why}");
    c.say(&format!("mweb: {why}; asking another peer for it"));
    c.status(h - 1, Some(format!("{why}; asking another peer for it")));
    let st = &*st;
    match c.again(h, id, &|b| whole(b, h, from).and_then(|m| m.map_or(Ok(()), |m| st.next(&m).map(drop)))) {
        Ok(()) => Ok(true),
        Err(e) => Err(Stop::Block(format!("{why}; {e}"))),
    }
}

/// After a round that took `took`: while it catches up (a long round, hundreds of blocks read from the disk) it rests as
/// long as it worked, so the disk keeps half its time for the chain's own new blocks (user 2026-12-22, LTC main: "the
/// HDD should keep some air"); at the tip a round takes milliseconds and there is no rest
pub fn rest_after(took: Duration) -> Duration {
    if took >= Duration::from_secs(1) { took } else { Duration::ZERO }
}

pub fn run(s: &Store, c: &dyn Chain) {
    c.say("mweb: starts (from block 0, finds the first MWEB block itself)");
    let mut st = None;
    while !c.stopping() {
        let t0 = Instant::now();
        match step(s, c, &mut st) {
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
                // a whole minute, also when new blocks come meanwhile: the peers are not asked over and over
                let end = Instant::now() + Duration::from_secs(60);
                while !c.stopping() && Instant::now() < end {
                    c.wait(end.saturating_duration_since(Instant::now()));
                }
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

#[cfg(test)]
mod rule_tests {
    use super::*;
    use crate::parse::{Input, Kernel};

    #[test]
    fn a_block_that_breaks_a_rule_is_named() {
        let main = Rules::of("ltcmain");
        let kernel = |features, lock_height, empty_extra| Kernel { id: [1; 32], features, fee: 0, pegin: 0, pegouts: vec![], lock_height, empty_extra };
        let with = |k: Kernel| MwBlock { kernels: vec![k], ..Default::default() };
        let n = |r: &Rules, m: &MwBlock, h| r.broken(m, h, "00", &|_| Some(([1; 33], [2; 33]))).len();
        // a lock height counts above 3,110,000
        let m = with(kernel(8, Some(3_110_002), false));
        assert_eq!([3_110_000, 3_110_001, 3_110_002].map(|h| n(&main, &m, h)), [0, 1, 0]);
        // empty fields, each from its height; on testnet from the start
        let (pegout, extra) = (with(kernel(4, None, false)), with(kernel(0x20, None, true)));
        assert_eq!([3_154_439, 3_154_440].map(|h| n(&main, &pegout, h)), [0, 1]);
        assert_eq!([3_172_639, 3_172_640].map(|h| n(&main, &extra, h)), [0, 1]);
        assert_eq!((n(&Rules::of("ltctest"), &pegout, 1), n(&Rules::of("ltctest"), &extra, 1)), (1, 1));
        // the frozen output; an input that says something else than its coin, but for the one block
        let spend = |id, c| MwBlock { inputs: vec![Input { output_id: id, coin: ([1; 33], [c; 33]) }], ..Default::default() };
        assert_eq!((n(&main, &spend(FROZEN[0], 2), 9), n(&Rules::of("ltctest"), &spend(FROZEN[0], 2), 9), n(&main, &spend([7; 32], 2), 9), n(&main, &spend([7; 32], 3), 9)), (1, 0, 0, 1));
        assert!(main.broken(&spend([7; 32], 3), 9, OTHER_INPUTS, &|_| Some(([1; 33], [2; 33]))).is_empty());
        assert_eq!(hex(&FROZEN[0]), "2f3a08d9f5ef5f388386c11efe935394b14b524220cff4ec5c81942b82e694f7");
    }
}

#[cfg(test)]
mod check_tests {
    //! A made-up chain whose MWEB blocks are right in every hash, and copies of them that are not
    use super::*;
    use crate::mmr::Hash;
    use crate::parse::{hash, parse};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    const FMT: arcade_chain::Format = arcade_chain::Format::LITECOIN;
    /// the first block with an MWEB part
    const FROM: u32 = 3;

    fn varint(mut n: u64) -> Vec<u8> {
        let mut o = vec![(n & 0x7f) as u8];
        while n > 0x7f {
            n = (n >> 7) - 1;
            o.push((n & 0x7f) as u8 | 0x80);
        }
        o.reverse();
        o
    }

    /// An output's bytes and its id
    fn output(seed: u16) -> (Vec<u8>, Hash) {
        let s = |n: usize, x: u8| -> Vec<u8> { (0..n).map(|i| x ^ (seed as u8) ^ (seed >> 8) as u8 ^ i as u8).chain([]).collect() };
        let head = [s(33, 1), s(33, 2), s(33, 3)].concat();
        let msg = [vec![1], s(33, 4), vec![seed as u8], u64::from(seed).to_le_bytes().to_vec(), s(16, 5)].concat();
        let (proof, sig) = (s(crate::parse::PROOF, 6), s(64, 7));
        let id = hash(&[&head, &hash(&[&msg]), &hash(&[&proof]), &sig]);
        ([head, msg, proof, sig].concat(), id)
    }

    fn input(id: &Hash) -> Vec<u8> {
        [&[0][..], id, &[1; 66], &[2; 64]].concat()
    }

    fn kernel(seed: u16) -> Vec<u8> {
        [&[1, 5][..], &seed.to_le_bytes(), &[3; 31], &[4; 64]].concat()
    }

    /// The parts of an extension block; `head` None: the header that fits them after `st`
    #[derive(Clone)]
    struct Ext {
        height: u32,
        inputs: Vec<Hash>,
        outputs: Vec<u16>,
        kernels: Vec<u16>,
    }

    impl Ext {
        /// Header and body
        fn made(&self, st: &State) -> (Vec<u8>, Vec<u8>) {
            let mut after = st.clone();
            let mut kernels = crate::mmr::Mmr::default();
            for k in &self.kernels {
                kernels.add(&kernel(*k));
            }
            for o in &self.outputs {
                after.put(output(*o).1);
            }
            after.spend(&mut self.inputs.clone()).unwrap();
            let head = [varint(self.height.into()), after.outputs.root().to_vec(), kernels.root().to_vec(), after.leafset_root().to_vec(), vec![0; 64], varint(after.outputs.leaves()), varint(kernels.leaves())].concat();
            (head, self.body())
        }
        fn body(&self) -> Vec<u8> {
            let list = |v: Vec<Vec<u8>>| [vec![v.len() as u8], v.concat()].concat();
            [list(self.inputs.iter().map(input).collect()), list(self.outputs.iter().map(|o| output(*o).0).collect()), list(self.kernels.iter().map(|k| kernel(*k)).collect())].concat()
        }
    }

    /// A block: coinbase and HogEx (naming `hog`), then `extra`. `marked`: the HogEx carries its marker
    fn block(h: u32, salt: u8, hog: Option<Hash>, marked: bool, extra: &[u8]) -> Vec<u8> {
        let tx = |script: &[u8], from: u8, to: &[u8], marked: bool| {
            let mut o = 2i32.to_le_bytes().to_vec();
            if marked {
                o.extend([0, 8]);
            }
            o.push(1);
            o.extend([from; 32]);
            o.extend(if from == 0 { u32::MAX } else { 0 }.to_le_bytes());
            o.push(script.len() as u8);
            o.extend(script);
            o.extend([0xff; 4]);
            o.push(1);
            o.extend(1u64.to_le_bytes());
            o.push(to.len() as u8);
            o.extend(to);
            if marked {
                o.push(0);
            }
            o.extend([0; 4]);
            o
        };
        let to = hog.map_or(vec![0x51], |x| [&[0x58, 0x20][..], &x].concat());
        let mut o = arcade_chain::Header { version: 2, prev: Hash256::ZERO, merkle_root: Hash256([salt; 32]), time: 1000 + h, bits: 0x207f_ffff, nonce: h }.encode().to_vec();
        o.push(2);
        o.extend(tx(&arcade_chain::sigops::height_push(h), 0, &[0x51], false));
        o.extend(tx(&[], 9, &to, marked));
        o.extend(extra);
        o
    }

    #[derive(Default)]
    struct Fake {
        /// by height, from 1
        blocks: RefCell<Vec<Vec<u8>>>,
        /// what the other peers have of a block
        peers: RefCell<HashMap<Hash256, Vec<Vec<u8>>>>,
        asked: Cell<u32>,
        said: RefCell<Vec<String>>,
        state: RefCell<(u32, Option<String>)>,
    }

    fn id(raw: &[u8]) -> Hash256 {
        Block::parse_with(raw, &FMT).unwrap().id
    }

    impl Chain for Fake {
        fn stopping(&self) -> bool {
            false
        }
        fn indexed(&self) -> u32 {
            self.blocks.borrow().len() as u32
        }
        fn block(&self, h: u32) -> Option<Vec<u8>> {
            self.blocks.borrow().get(h.checked_sub(1)? as usize).cloned()
        }
        fn id_at(&self, h: u32) -> Option<Hash256> {
            self.block(h).map(|b| id(&b))
        }
        fn format(&self) -> &arcade_chain::Format {
            &FMT
        }
        fn say(&self, s: &str) {
            self.said.borrow_mut().push(s.into());
        }
        fn wait(&self, _: Duration) {}
        fn status(&self, done: u32, error: Option<String>) {
            if error.is_none() {
                self.state.borrow_mut().0 = done;
            }
            self.state.borrow_mut().1 = error;
        }
        fn confirmed(&self, _: &[[u8; 32]], _: &[[u8; 32]]) {}
        fn mweb_from(&self) -> Option<u32> {
            Some(FROM)
        }
        fn again(&self, h: u32, i: Hash256, good: &dyn Fn(&Block) -> Result<(), String>) -> Result<(), String> {
            self.asked.set(self.asked.get() + 1);
            for raw in self.peers.borrow().get(&i).into_iter().flatten() {
                let b = Block::parse_with(raw, &FMT).unwrap();
                assert_eq!(b.id, i);
                if good(&b).is_ok() {
                    self.blocks.borrow_mut()[h as usize - 1] = raw.clone();
                    return Ok(());
                }
            }
            Err("no better copy".into())
        }
    }

    /// Blocks 1.. : 1 and 2 without MWEB, then a few that make and spend outputs; `salt`: another branch
    fn made(st: &mut State, from: u32, to: u32, salt: u8) -> (Vec<Ext>, Vec<Vec<u8>>) {
        let (mut exts, mut raws) = (vec![], vec![]);
        for h in from..=to {
            if h < FROM {
                raws.push(block(h, salt, None, false, &[]));
                continue;
            }
            let n = h as u16 * 8 + u16::from(salt) * 4096;
            // each block makes 3, spends one of its own and one of the block before; every 4th makes and spends nothing
            let e = match h % 4 {
                0 => Ext { height: h, inputs: vec![], outputs: vec![], kernels: vec![] },
                _ => {
                    let before: Vec<Hash> = st.unspent_ids().into_iter().take(usize::from(h % 4 == 2)).collect();
                    Ext { height: h, inputs: before.into_iter().chain([output(n + 1).1]).collect(), outputs: vec![n, n + 1, n + 2], kernels: vec![n, n + 1] }
                }
            };
            let (head, body) = e.made(st);
            let extra = [vec![1], head.clone(), body].concat();
            raws.push(block(h, salt, Some(hash(&[&head])), true, &extra));
            let m = parse(&extra).unwrap().unwrap();
            let next = st.next(&m).unwrap();
            st.take(next);
            exts.push(e);
        }
        (exts, raws)
    }

    fn store(n: &str) -> (Store, std::path::PathBuf) {
        let p = std::env::temp_dir().join(format!("mweb-run-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        (Store::open(&p).unwrap(), p)
    }

    fn rounds(s: &Store, c: &Fake, st: &mut Option<State>) -> Result<(), String> {
        while step(s, c, st)? {}
        Ok(())
    }

    fn at(s: &Store) -> u32 {
        s.done(&s.env.read_txn().unwrap()).unwrap().0
    }

    #[test]
    fn whole_blocks_go_in_and_the_state_is_the_same_read_again() {
        let mut want = State::default();
        let (_, raws) = made(&mut want, 1, 30, 0);
        let c = Fake { blocks: RefCell::new(raws), ..Default::default() };
        let (s, p) = store("good");
        let mut st = None;
        rounds(&s, &c, &mut st).unwrap();
        assert_eq!(at(&s), 30);
        assert_eq!(st.as_ref(), Some(&want));
        assert_eq!(c.asked.get(), 0);
        // from the rows alone, for every height: what a start finds
        let r = s.env.read_txn().unwrap();
        for h in 1..=30 {
            let got = State::read(&s, &r, h).unwrap();
            let b = Block::parse_with(&c.block(h).unwrap(), &FMT).unwrap();
            match whole(&b, h, Some(FROM)).unwrap() {
                Some(m) => assert!(got.is_after(&m), "{h}"),
                None => assert_eq!(got, State::default()),
            }
        }
        assert_eq!(State::read(&s, &r, 30).unwrap(), want);
        drop(r);
        // a start: read once, checked against the last block, nothing written
        let mut st = None;
        assert_eq!(step(&s, &c, &mut st), Ok(false));
        assert_eq!(st, Some(want));
        drop(s);
        let _ = std::fs::remove_dir_all(&p);
    }

    /// Every way a peer can change a copy: refused with its reason, nothing of the block written, what came before it
    /// written; the whole copy of another peer then goes in
    #[test]
    fn a_changed_copy_is_refused_and_another_one_fetched() {
        const H: u32 = 10;
        let mut st = State::default();
        let (_, raws) = made(&mut st, 1, H - 1, 0);
        let before = st.clone();
        let (exts, last) = made(&mut st, H, H, 0);
        let (e, right) = (exts[0].clone(), last[0].clone());
        let (_, more) = made(&mut st, H + 1, H + 2, 0);
        let (head, _) = e.made(&before);
        let hog = Some(hash(&[&head]));
        let copy = |marked: bool, extra: Vec<u8>| block(H, 0, hog, marked, &extra);
        let body = |f: &dyn Fn(&mut Ext)| {
            let mut x = e.clone();
            f(&mut x);
            [vec![1], head.clone(), x.body()].concat()
        };
        let good = body(&|_| {});
        assert_eq!(copy(true, good.clone()), right);
        let old = before.unspent_ids();
        // one byte of the first output's masked value: 1 + header, the inputs' list, 99 bytes of keys, features, Ke, tag
        let mut value = good.clone();
        let inputs = 1 + e.inputs.len() * (1 + 32 + 66 + 64);
        value[1 + head.len() + inputs + 1 + 99 + 1 + 33 + 1] ^= 1;
        // a header made anew for the changed body: then the HogEx does not name it
        let mut fake = e.clone();
        fake.outputs[0] = 7;
        let (fh, fb) = fake.made(&before);
        let other = {
            let x = parse(&Block::parse_with(raws.last().unwrap(), &FMT).unwrap().extra).unwrap().unwrap();
            assert_eq!(x.height, u64::from(H) - 1);
            Block::parse_with(raws.last().unwrap(), &FMT).unwrap().extra
        };
        let wrong: Vec<(&str, Vec<u8>, &str)> = vec![
            ("no MWEB part", copy(true, vec![]), "mweb-missing"),
            ("a 0 for it", copy(true, vec![0]), "mweb-missing"),
            ("the HogEx not marked", copy(false, good.clone()), "hogex-missing"),
            ("neither", copy(false, vec![]), "hogex-missing"),
            ("cut short", copy(true, good[..good.len() - 5].to_vec()), "more items than bytes"),
            ("bytes behind it", copy(true, [good.clone(), vec![0]].concat()), "bytes left"),
            ("another block's", copy(true, other), "mweb-hash-mismatch"),
            ("its own header", copy(true, [vec![1], fh, fb].concat()), "mweb-hash-mismatch"),
            ("an output less", copy(true, body(&|x| { x.outputs.pop(); })), "mmr-mismatch"),
            ("an output more", copy(true, body(&|x| x.outputs.push(9))), "mmr-mismatch"),
            ("another output", copy(true, body(&|x| x.outputs[1] = 9)), "mmr-mismatch"),
            ("outputs in another order", copy(true, body(&|x| x.outputs.swap(0, 1))), "mmr-mismatch"),
            ("an output twice", copy(true, body(&|x| x.outputs[1] = x.outputs[0])), "duplicates"),
            ("one byte of a masked value", copy(true, value), "mmr-mismatch"),
            ("an input less", copy(true, body(&|x| { x.inputs.pop(); })), "mmr-mismatch"),
            ("an input more", copy(true, body(&|x| x.inputs.push(*old.last().unwrap()))), "mmr-mismatch"),
            ("an input twice", copy(true, body(&|x| x.inputs.push(x.inputs[0]))), "utxo-missing"),
            ("a foreign input", copy(true, body(&|x| x.inputs[0] = [7; 32])), "utxo-missing"),
            ("a kernel less", copy(true, body(&|x| { x.kernels.pop(); })), "bad-blk-mweb"),
            ("another kernel", copy(true, body(&|x| x.kernels[0] = 3)), "bad-blk-mweb"),
            ("kernels in another order", copy(true, body(&|x| x.kernels.swap(0, 1))), "bad-blk-mweb"),
        ];
        for (n, (what, raw, reason)) in wrong.iter().enumerate() {
            assert_eq!(id(raw), id(&right), "{what}: the block's hash is the same");
            let c = Fake { blocks: RefCell::new([raws.clone(), vec![raw.clone()], more.clone()].concat()), ..Default::default() };
            let (s, p) = store(&format!("bad{n}"));
            let mut st = None;
            let e = step(&s, &c, &mut st).unwrap_err();
            assert!(e.contains(reason) && e.contains("no better copy"), "{what}: {e}");
            assert_eq!((at(&s), c.asked.get()), (H - 1, 1), "{what}: the blocks before it are in, it is not");
            assert!(c.state.borrow().1.as_ref().unwrap().contains(reason));
            assert_eq!(st.as_ref(), Some(&before), "{what}: the state is still the one before the block");
            // the other peers have only other wrong ones: still not
            c.peers.borrow_mut().insert(id(&right), wrong.iter().map(|x| x.1.clone()).collect());
            assert!(step(&s, &c, &mut st).unwrap_err().contains(reason));
            assert_eq!(at(&s), H - 1);
            // and then one has the whole block
            c.peers.borrow_mut().get_mut(&id(&right)).unwrap().push(right.clone());
            rounds(&s, &c, &mut st).unwrap();
            assert_eq!((at(&s), c.asked.get()), (H + 2, 3), "{what}");
            assert_eq!(c.block(H).unwrap(), right);
            assert_eq!(c.state.borrow().clone(), (H + 2, None));
            drop(s);
            let _ = std::fs::remove_dir_all(&p);
        }
    }

    #[test]
    fn a_reorg_goes_back_and_on_with_the_other_branch() {
        for (fork, len) in [(29, 2), (25, 9), (2, 40)] {
            let mut st0 = State::default();
            let (_, common) = made(&mut st0, 1, fork, 0);
            let (mut a, mut b) = (st0.clone(), st0);
            let (_, ours) = made(&mut a, fork + 1, 30, 1);
            let (_, theirs) = made(&mut b, fork + 1, fork + len, 2);
            let c = Fake { blocks: RefCell::new([common.clone(), ours].concat()), ..Default::default() };
            let (s, p) = store(&format!("reorg{fork}"));
            let mut st = None;
            rounds(&s, &c, &mut st).unwrap();
            assert_eq!((at(&s), st.as_ref()), (30, Some(&a)));
            *c.blocks.borrow_mut() = [common, theirs].concat();
            rounds(&s, &c, &mut st).unwrap();
            assert_eq!((at(&s), st.as_ref()), (fork + len, Some(&b)));
            assert_eq!(c.asked.get(), 0);
            drop(s);
            let _ = std::fs::remove_dir_all(&p);
        }
    }

    /// Rows of a changed copy from before anything was checked: taken back until the rest is right, then the block is
    /// checked, refused and fetched once more
    #[test]
    fn an_index_that_took_a_changed_copy_goes_back_and_mends_itself() {
        let mut st = State::default();
        let (exts, raws) = made(&mut st, 1, 12, 0);
        let (s, p) = store("mend");
        let c = Fake { blocks: RefCell::new(raws[..9].to_vec()), ..Default::default() };
        rounds(&s, &c, &mut None).unwrap();
        // block 10 came with an output less, and blocks 11 and 12 on top of it
        let mut x = exts[10 - FROM as usize].clone();
        x.outputs.pop();
        let right = Block::parse_with(&raws[9], &FMT).unwrap();
        let hog: Hash = right.txs[1].outputs[0].script_pubkey[2..].try_into().unwrap();
        let head = right.extra[1..right.extra.len() - exts[10 - FROM as usize].body().len()].to_vec();
        let changed = block(10, 0, Some(hog), true, &[vec![1], head, x.body()].concat());
        assert_eq!(id(&changed), right.id);
        *c.blocks.borrow_mut() = [raws[..9].to_vec(), vec![changed.clone()], raws[10..].to_vec()].concat();
        c.peers.borrow_mut().insert(right.id, vec![raws[9].clone()]);
        for h in 10..=12u32 {
            let b = Block::parse_with(&c.block(h).unwrap(), &FMT).unwrap();
            let mut w = s.env.write_txn().unwrap();
            s.connect(&mut w, h, 1, &parse(&b.extra).unwrap().unwrap()).unwrap();
            s.set_done(&mut w, h, b.id.0).unwrap();
            w.commit().unwrap();
        }
        let mut got = None;
        rounds(&s, &c, &mut got).unwrap();
        assert_eq!((at(&s), got), (12, Some(st)));
        assert_eq!((c.asked.get(), c.block(10).unwrap()), (1, raws[9].clone()));
        assert_eq!(c.said.borrow().iter().filter(|x| x.contains("taken back")).count(), 3);
        drop(s);
        let _ = std::fs::remove_dir_all(&p);
    }

    /// A block that is not there (a reorg under way) is no error: nothing happens, the next round looks again
    #[test]
    fn a_block_not_on_disk_is_waited_for() {
        struct Gap(Fake);
        impl Chain for Gap {
            fn stopping(&self) -> bool { false }
            fn indexed(&self) -> u32 { self.0.indexed() + 1 }
            fn block(&self, h: u32) -> Option<Vec<u8>> { self.0.block(h) }
            fn id_at(&self, h: u32) -> Option<Hash256> { self.0.id_at(h) }
            fn format(&self) -> &arcade_chain::Format { &FMT }
            fn say(&self, s: &str) { self.0.say(s) }
            fn wait(&self, _: Duration) {}
            fn status(&self, done: u32, e: Option<String>) { self.0.status(done, e) }
            fn confirmed(&self, _: &[[u8; 32]], _: &[[u8; 32]]) {}
            fn mweb_from(&self) -> Option<u32> { Some(FROM) }
            fn again(&self, h: u32, i: Hash256, g: &dyn Fn(&Block) -> Result<(), String>) -> Result<(), String> { self.0.again(h, i, g) }
        }
        let (_, raws) = made(&mut State::default(), 1, 6, 0);
        let c = Gap(Fake { blocks: RefCell::new(raws), ..Default::default() });
        let (s, p) = store("gap");
        let mut st = None;
        assert_eq!(step(&s, &c, &mut st), Ok(true));
        assert_eq!(step(&s, &c, &mut st), Ok(false));
        assert_eq!((at(&s), c.0.state.borrow().clone()), (6, (6, None)));
        drop(s);
        let _ = std::fs::remove_dir_all(&p);
    }
}
