//! What the header of an extension block commits to, computed again (libmw: mmr/MMRUtil.cpp, mmr/Leaf.h, mmr/LeafSet.cpp,
//! node/CoinsViewCache.cpp ApplyBlockChanges). The canonical block names the header (HogEx, first output), the header
//! names these three, so with them right every output, every spend and every kernel of the copy is the chain's:
//! - output root: a Merkle mountain range over the ids of all outputs there have ever been, in the order of the chain
//! - leafset root: one bit per output, 1 = unspent
//! - kernel root: a mountain range over the kernels of this block alone (parse.rs)
//!
//! `State` holds the first two in memory (Litecoin 2026-12: 475,000 outputs, 62,000 unspent, about 6 MB). It is read from
//! the index's rows when the chain starts and after a reorg, never kept on disk.

use crate::parse::{hash, MwBlock};
use crate::store::{e, Store, R};
use chaind_core::kv::RoTxn;
use std::collections::{HashMap, HashSet};
use std::ops::Bound;

pub type Hash = [u8; 32];

/// A Merkle mountain range as far as its root needs it: its peaks. Nodes are numbered in the order they come to be (a
/// leaf, then every parent it completes); a node's number goes into its hash.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mmr {
    leaves: u64,
    /// the highest first: one per bit set in `leaves`
    peaks: Vec<Hash>,
}

impl Mmr {
    pub fn leaves(&self) -> u64 {
        self.leaves
    }

    /// How many nodes there are: the number the next one gets
    fn nodes(&self) -> u64 {
        2 * self.leaves - u64::from(self.leaves.count_ones())
    }

    pub fn add(&mut self, data: &[u8]) {
        let mut at = self.nodes();
        let mut len = Vec::with_capacity(9);
        arcade_chain::encode::write_varint(&mut len, data.len() as u64);
        let mut h = hash(&[&at.to_le_bytes(), &len, data]);
        // every peak of the new one's size joins it
        for _ in 0..self.leaves.trailing_ones() {
            at += 1;
            let left = self.peaks.pop().expect("a peak per bit");
            h = hash(&[&at.to_le_bytes(), &left, &h]);
        }
        self.peaks.push(h);
        self.leaves += 1;
    }

    /// The peaks bagged from the right; 32 zeros while there is no leaf
    pub fn root(&self) -> Hash {
        let n = self.nodes().to_le_bytes();
        let mut it = self.peaks.iter().rev();
        let Some(last) = it.next() else { return [0; 32] };
        it.fold(*last, |right, left| hash(&[&n, left, &right]))
    }
}

/// One bit per output, the first one highest in the first byte
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeafSet(Vec<u8>);

impl LeafSet {
    pub fn add(&mut self, leaf: u64) {
        let i = (leaf / 8) as usize;
        if self.0.len() <= i {
            self.0.resize(i + 1, 0);
        }
        self.0[i] |= 0x80 >> (leaf % 8);
    }

    pub fn remove(&mut self, leaf: u64) {
        if let Some(b) = self.0.get_mut((leaf / 8) as usize) {
            *b &= !(0x80 >> (leaf % 8));
        }
    }

    pub fn root(&self) -> Hash {
        hash(&[&self.0])
    }
}

/// All outputs up to a block
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub outputs: Mmr,
    set: LeafSet,
    /// output id -> its leaf
    unspent: HashMap<Hash, u64>,
}

/// What a block that passed makes of the state (`State::take`)
#[derive(Debug)]
pub struct Next {
    outputs: Mmr,
    set: LeafSet,
    made: Vec<(Hash, u64)>,
    gone: Vec<Hash>,
}

impl State {
    /// The state after block `done`, from the index's rows: per block the outputs first, then what it spends
    pub fn read(s: &Store, r: &RoTxn, done: u32) -> R<State> {
        let mut st = State::default();
        let hi = done.saturating_add(1).to_be_bytes();
        let mut spent: (u32, Vec<Hash>) = (0, Vec::new());
        for x in s.t.range(r, (Bound::Unbounded, Bound::Excluded(&hi[..]))).map_err(e)? {
            let (k, v) = x.map_err(e)?;
            let (Some(h), Some(kind)) = (k.get(..4), k.get(4)) else { continue };
            let h = u32::from_be_bytes(h.try_into().expect("4"));
            if h != spent.0 {
                st.spend(&mut spent.1)?;
                spent.0 = h;
            }
            match kind {
                // kinds sort I, K, O, T: what a block spends stands before its outputs, but may be one of them
                b'I' => spent.1.push(v.try_into().map_err(|_| "mweb: a bad I row")?),
                b'O' => {
                    let id: Hash = v.get(1..33).and_then(|x| x.try_into().ok()).ok_or("mweb: a bad O row")?;
                    st.put(id);
                }
                _ => {}
            }
        }
        st.spend(&mut spent.1)?;
        Ok(st)
    }

    pub(crate) fn put(&mut self, id: Hash) {
        let leaf = self.outputs.leaves();
        self.outputs.add(&id);
        self.set.add(leaf);
        self.unspent.insert(id, leaf);
    }

    pub(crate) fn spend(&mut self, ids: &mut Vec<Hash>) -> R<()> {
        for id in ids.drain(..) {
            let leaf = self.unspent.remove(&id).ok_or("mweb: the index spends an output it does not have")?;
            self.set.remove(leaf);
        }
        Ok(())
    }

    /// Is this the state the header of block `m` names (the state after `m`)?
    pub fn is_after(&self, m: &MwBlock) -> bool {
        self.outputs.leaves() == m.output_mmr && self.outputs.root() == m.output_root && self.set.root() == m.leafset_root
    }

    /// The state after the next block, if the block is whole: Core's rules in Core's order. Nothing changes here.
    pub fn next(&self, m: &MwBlock) -> Result<Next, String> {
        let mut outputs = self.outputs.clone();
        let mut made: Vec<(Hash, u64)> = Vec::with_capacity(m.outputs.len());
        let mut new: HashMap<Hash, u64> = HashMap::with_capacity(m.outputs.len());
        for o in &m.outputs {
            let leaf = outputs.leaves();
            if self.unspent.contains_key(&o.id) || new.insert(o.id, leaf).is_some() {
                return Err("an output there already is (mweb-connect-failed-duplicates)".into());
            }
            outputs.add(&o.id);
            made.push((o.id, leaf));
        }
        if outputs.leaves() != m.output_mmr || outputs.root() != m.output_root {
            return Err("its outputs are not the ones its header names (mweb-connect-failed-mmr-mismatch)".into());
        }
        let mut set = self.set.clone();
        for (_, leaf) in &made {
            set.add(*leaf);
        }
        let mut gone = Vec::with_capacity(m.inputs.len());
        let mut seen = HashSet::with_capacity(m.inputs.len());
        for i in &m.inputs {
            let leaf = new.get(&i.output_id).or_else(|| self.unspent.get(&i.output_id));
            let Some(leaf) = leaf.filter(|_| seen.insert(i.output_id)) else {
                return Err("it spends an output that is not there or spent (mweb-connect-failed-utxo-missing)".into());
            };
            set.remove(*leaf);
            gone.push(i.output_id);
        }
        if set.root() != m.leafset_root {
            return Err("what it spends is not what its header names (mweb-connect-failed-mmr-mismatch)".into());
        }
        Ok(Next { outputs, set, made, gone })
    }

    pub fn take(&mut self, n: Next) {
        self.outputs = n.outputs;
        self.set = n.set;
        self.unspent.extend(n.made);
        for id in &n.gone {
            self.unspent.remove(id);
        }
    }

    pub fn unspent(&self) -> usize {
        self.unspent.len()
    }

    /// Tests: the unspent outputs, the oldest first
    #[cfg(test)]
    pub(crate) fn unspent_ids(&self) -> Vec<Hash> {
        let mut v: Vec<_> = self.unspent.iter().map(|(id, leaf)| (*leaf, *id)).collect();
        v.sort_unstable();
        v.into_iter().map(|x| x.1).collect()
    }

    #[cfg(test)]
    pub(crate) fn leafset_root(&self) -> Hash {
        self.set.root()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hx(b: &[u8]) -> String {
        hex::encode(b)
    }

    /// libmw Test_MMR.cpp "MMRTest"
    #[test]
    fn roots_as_libmw() {
        let mut m = Mmr::default();
        assert_eq!(m.root(), [0; 32]);
        for i in 0..4u8 {
            m.add(&[i, i + 1, i + 2]);
        }
        assert_eq!((m.leaves(), m.nodes()), (4, 7));
        assert_eq!(hx(&m.root()), "9ab6e3c4a8594b9846b39b6beefe8f704c1de720f28426ddf3898bd4f8d6e45f");
        m.add(&[4, 5, 6]);
        assert_eq!((m.leaves(), m.nodes()), (5, 8));
        assert_eq!(hx(&m.root()), "376ef1612abbb461ab78f317569c9a19d054f2c928c79410d50403564b91c5f7");
    }

    /// The peaks alone give the same root as the whole tree with every node kept (Core's way), for every size
    #[test]
    fn peaks_are_enough() {
        fn whole(leaves: &[Vec<u8>]) -> Hash {
            let mut nodes: Vec<(u32, Hash)> = Vec::new();
            let mut peaks: Vec<(u32, Hash)> = Vec::new();
            for d in leaves {
                let mut h = hash(&[&(nodes.len() as u64).to_le_bytes(), &[d.len() as u8], d]);
                let mut size = 0;
                nodes.push((size, h));
                while peaks.last().is_some_and(|p| p.0 == size) {
                    let l = peaks.pop().unwrap().1;
                    h = hash(&[&(nodes.len() as u64).to_le_bytes(), &l, &h]);
                    size += 1;
                    nodes.push((size, h));
                }
                peaks.push((size, h));
            }
            let n = (nodes.len() as u64).to_le_bytes();
            let mut it = peaks.iter().rev();
            let Some(last) = it.next() else { return [0; 32] };
            it.fold(last.1, |r, l| hash(&[&n, &l.1, &r]))
        }
        let mut m = Mmr::default();
        let mut l = Vec::new();
        for i in 0..200u8 {
            m.add(&[i; 32]);
            l.push(vec![i; 32]);
            assert_eq!(m.root(), whole(&l), "{i}");
        }
    }

    /// libmw Test_LeafSet.cpp
    #[test]
    fn leafset_as_libmw() {
        let mut s = LeafSet::default();
        assert_eq!(s.root(), hash(&[]));
        for (leaf, want) in [(0, 0x80u8), (1, 0xc0), (2, 0xe0)] {
            s.add(leaf);
            assert_eq!(s.root(), hash(&[&[want]]));
        }
        s.remove(1);
        assert_eq!(s.root(), hash(&[&[0xa0]]));
        s.add(8);
        assert_eq!(s.root(), hash(&[&[0xa0, 0x80]]));
    }
}
