//! A segment's bytes (docs/ARCADECHAIN.md §2.1, §2.4): where a source chain is cut into
//! segments, what a segment of blocks holds byte for byte, and its root.
//!
//! Everything here follows from the source chain alone, so every arcade that keeps the chain
//! makes the same segments with the same roots, and exactly one root is right for each.
//!
//! A segment of the **blocks** family, for heights `first..=last`:
//!
//! ```text
//! blocks   each block as its chain sends it (header, then transactions), in height order,
//!          the first at byte 0
//! table    one u64 (little-endian) per height: where that block starts, counted in bytes
//!          from the start of the segment
//! ```
//!
//! The blocks come first (Martin 2026-11-12) so a segment is sealed block by block as its blocks arrive: a block's
//! bytes are where they'll stay before the segment is cut, and only the table, known once it is, goes on the end.
//!
//! The root is the Merkle root (merkle.rs) over these bytes cut into 127-byte leaves, the last
//! leaf filled up with zeros.

use crate::merkle::{self, Hash, MerkleError, RootBuilder};
use crate::params;
use crate::sloth::DATA_LEAF;

/// The blocks family (a catalog entry's `family`).
pub const FAMILY_BLOCKS: u8 = 0;
/// The ord index's journals (§2.2, §14.17): the same layout, with each height's journal record
/// (arcade_chaindb::journal) in place of its block.
pub const FAMILY_ORD: u8 = 1;
/// The families (2 to 8: the other indexes in the same layout, arcade_chaindb::journal: ledger,
/// profiles, messages, names, tokens, maps, tags; 12 dogefeed from rules version 4) the catalog
/// lists. Which of them it takes at a height: [`family_at`].
pub const FAMILIES: &[u8] = &[FAMILY_BLOCKS, FAMILY_ORD, 2, 3, 4, 5, 6, 7, 8, FAMILY_COINS, FAMILY_BLOBS, FAMILY_DOGEFEED, FAMILY_BLOBS_TEMP, FAMILY_DUNES, FAMILY_HDPLAY];
/// The coins each block spends (Martin 2026-11-12): with the blocks, everything the coin tables and the address index
/// are rebuilt from. Per height: u32 count, then per input of every transaction but the coinbase, in block order: the
/// coin's txid (32), vout (u32), value (u64), the height it was made at (u32), 1 if a coinbase made it else 0, its
/// script (u32 length + bytes). All little-endian.
pub const FAMILY_COINS: u8 = 9;
/// The ARCADE chain's blobs (§15 step 2, crate::blob): per height, the blobs that block brought, in its order: a varint
/// count, then each as a varint length and its bytes (a block that brought none: the count 0). Sealed, audited and paid
/// as any family, so the arcades that keep the blobs are paid for keeping them.
pub const FAMILY_BLOBS: u8 = 10;
/// The collections index's journals: kept for it, not listed (no chain-agreed journal yet: the collections are read
/// by a background pass, not in the block's commit, from transaction bodies an arcade may not hold).
pub const FAMILY_COLLECTIONS: u8 = 11;
/// The dogefeed (D://) index's journals (arcade_chaindb::journal::DOGEFEED), in the same layout as ord's: listed from
/// rules version 4 (ARCADE issue #6, testnet only so far).
pub const FAMILY_DOGEFEED: u8 = 12;
/// The ARCADE chain's Temporary blobs (rules version 5, docs/FOGSTORE.md): per height, the blobs of class Temporary (and
/// those a boost brought first) that block brought, in the layout of [`FAMILY_BLOBS`]. Sealed, audited and paid as any
/// family, so a Temporary blob's copies count for its floor; its keepers drop it after its time. From rules version 5
/// on, [`FAMILY_BLOBS`] holds only Permanent and Release blobs, as before.
pub const FAMILY_BLOBS_TEMP: u8 = 13;
/// The dunes index's journals (arcade_chaindb::journal::DUNES, docs/DUNES.md), in the same layout as ord's: listed
/// from rules version [`params::RULES_DUNES`] (10, with arc roots: [`params::dunes_listed`]); before that an
/// arcade seals and keeps them, and the catalog refuses them as an unknown family.
pub const FAMILY_DUNES: u8 = 14;
/// HDPlay's journals (arcade_chaindb::journal::HDPLAY, docs/HDPLAY.md): the ord rider kept with the maps index, in the
/// same layout as ord's, from HDPlay's own start block (empty records before it). Listed from rules version
/// [`params::RULES_HDPLAY`] ([`params::hdplay_listed`]); before that an arcade seals and keeps them, and the catalog
/// refuses them as an unknown family, as dunes before version 10.
pub const FAMILY_HDPLAY: u8 = 15;

/// Whether the catalog takes entries of `family` in the ARCADE block at `height`: one of [`FAMILIES`], and dogefeed
/// only from rules version 4 ([`params::rules_v4`]), Temporary blobs only from rules version 5 ([`params::rules_v5`]);
/// before that it is refused as an unknown family is.
pub fn family_at(net: &params::Net, family: u8, height: u64) -> bool {
    FAMILIES.contains(&family) && (family != FAMILY_DOGEFEED || params::rules_v4(net, height)) && (family != FAMILY_BLOBS_TEMP || params::rules_v5(net, height))
        && (family != FAMILY_DUNES || params::dunes_listed(net, height))
        && (family != FAMILY_HDPLAY || params::hdplay_listed(net, height))
}

/// Whether an ord segment of `chain` ending at `last` reaches the height its rows are packed from
/// ([`arcade_chain::params::ord_packs_from`]) while the ARCADE block at `height` is still below the rules version they
/// are listed from ([`arcade_chain::params::ord_packs_rules`]). An arcade with packs neither offers nor attests such a
/// segment; the catalog still takes one from a release that knows no packs there (catalog::Catalog, `offer`).
pub fn ord_rows_wait(net: &params::Net, chain: &str, family: u8, last: u64, height: u64) -> bool {
    family == FAMILY_ORD
        && arcade_chain::params::ord_packs_from(chain).is_some_and(|h| last >= h as u64)
        && net.rules_at(height) < arcade_chain::params::ord_packs_rules(chain)
}

/// Is `chain` (V1.0's key) merge-mined: may its blocks carry AuxPoW (`Format::auxpow`)? Only these have a canonical
/// form that differs from the bytes as the chain sends them (docs/ARC-ROOTS.md).
pub fn merge_mined(chain: &str) -> bool {
    arcade_chain::params::by_key(chain).is_some_and(|p| p.format.auxpow)
}

/// Whether a catalog entry offered in the ARCADE block at `height` for `family` of `chain` has a canonical root (rules
/// version 10, docs/ARC-ROOTS.md): the blocks of a merge-mined chain, each block with its AuxPoW left out
/// ([`canonical_block`]). Every other family and chain, and everything before version 10: the bytes as they are.
pub fn canonical_at(net: &params::Net, chain: &str, family: u8, height: u64) -> bool {
    family == FAMILY_BLOCKS && params::rules_v10(net, height) && merge_mined(chain)
}

/// A block in canonical form (rules version 10): as its chain sends it with the AuxPoW cut out, so `header (80) ‖ tx
/// count ‖ transactions ‖ [signature] ‖ [trailing bytes]`. The id fixes the header and the header's Merkle root every
/// transaction, so every valid copy of a block has the same canonical form whatever AuxPoW it travelled with. A block
/// without AuxPoW (and every block of a chain whose format has none) is its own canonical form. Fails when the header
/// or the AuxPoW doesn't parse.
pub fn canonical_block<'a>(fmt: &arcade_chain::Format, raw: &'a [u8]) -> Result<std::borrow::Cow<'a, [u8]>, arcade_chain::DecodeError> {
    let Some((at, len)) = auxpow_span(fmt, raw)? else { return Ok(std::borrow::Cow::Borrowed(raw)) };
    let mut out = Vec::with_capacity(raw.len() - len);
    out.extend_from_slice(&raw[..at]);
    out.extend_from_slice(&raw[at + len..]);
    Ok(std::borrow::Cow::Owned(out))
}

/// Where a block's AuxPoW lies in it (offset, length), if it has one.
pub fn auxpow_span(fmt: &arcade_chain::Format, raw: &[u8]) -> Result<Option<(usize, usize)>, arcade_chain::DecodeError> {
    let mut r = arcade_chain::Reader::new(raw);
    let header = arcade_chain::Header::decode(&mut r)?;
    if !fmt.has_auxpow(&header) {
        return Ok(None);
    }
    let at = r.pos();
    arcade_chain::auxpow::AuxPow::decode(&mut r)?;
    Ok(Some((at, r.pos() - at)))
}

/// A canonical block made whole again with an AuxPoW (`auxpow` empty: none): what its chain sends.
pub fn with_auxpow(canonical: &[u8], auxpow: &[u8]) -> Vec<u8> {
    let at = canonical.len().min(80);
    let mut out = Vec::with_capacity(canonical.len() + auxpow.len());
    out.extend_from_slice(&canonical[..at]);
    out.extend_from_slice(auxpow);
    out.extend_from_slice(&canonical[at..]);
    out
}

/// Bytes of one table row.
pub const ROW: u64 = 8;

/// The fewest bytes one height's unit of `family` can hold: a block is at least its 80-byte header (in any form); a
/// journal or coins record at least its 4-byte count, a blobs record its count's byte (1 for every family but blocks).
/// The size floor of an entry that replaces a listing (rules version 10, catalog::Catalog::offer).
pub fn least_unit(family: u8) -> u64 {
    if family == FAMILY_BLOCKS {
        80
    } else {
        1
    }
}

/// A run of whole ranges that makes one segment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first: u64,
    pub last: u64,
    /// Bytes of its blocks (without the table).
    pub block_bytes: u64,
}

impl Span {
    pub fn heights(&self) -> u64 {
        self.last - self.first + 1
    }

    /// Bytes of the whole segment: the table, then the blocks.
    pub fn bytes(&self) -> u64 {
        table_bytes(self.heights()) + self.block_bytes
    }
}

pub fn table_bytes(heights: u64) -> u64 {
    heights * ROW
}

/// Is `first..=last` made of whole ranges?
pub fn whole_ranges(first: u64, last: u64) -> bool {
    first % params::RANGE == 0 && last >= first && last % params::RANGE == params::RANGE - 1
}

/// Cuts a chain into segments. `range_bytes[i]` is the bytes of the blocks in range `i`
/// (heights `i * RANGE ..= i * RANGE + RANGE - 1`), for every range that is complete, from
/// range 0 on. A segment starts where the one before ended and takes ranges until its blocks
/// hold at least `full` bytes; ranges left over at the end wait for more.
///
/// A segment never changes once it is cut: more ranges at the end only add segments.
pub fn cut(range_bytes: &[u64], full: u64) -> Vec<Span> {
    let mut out = Vec::new();
    let (mut first, mut sum) = (0u64, 0u64);
    for (i, &b) in range_bytes.iter().enumerate() {
        sum = sum.saturating_add(b);
        if sum >= full {
            let last = (i as u64 + 1) * params::RANGE - 1;
            out.push(Span { first, last, block_bytes: sum });
            first = last + 1;
            sum = 0;
        }
    }
    out
}

/// [`cut`] from range `from` on (heights `from * RANGE` up), the ranges before it left as they are: a family whose
/// units changed form (rules version 10, canonical merge-mined blocks) is cut on from where its listed segments end.
pub fn cut_from(range_bytes: &[u64], from: usize, full: u64) -> Vec<Span> {
    let rest = range_bytes.get(from..).unwrap_or(&[]);
    let shift = from as u64 * params::RANGE;
    cut(rest, full).into_iter().map(|s| Span { first: s.first + shift, last: s.last + shift, ..s }).collect()
}

/// The table of a segment whose blocks have these sizes, in height order (it follows the blocks).
pub fn table(block_sizes: &[u64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(block_sizes.len() * ROW as usize);
    let mut at = 0u64;
    for &size in block_sizes {
        out.extend_from_slice(&at.to_le_bytes());
        at += size;
    }
    out
}

/// Where the table row of `height` lies in a segment that starts at height `first` and whose blocks hold
/// `block_bytes` (the table starts there).
pub fn row_at(block_bytes: u64, first: u64, height: u64) -> u64 {
    block_bytes + (height - first) * ROW
}

/// The leaves that hold bytes `at .. at + len` (`len > 0`): the first leaf and how many.
pub fn leaves_of(at: u64, len: u64) -> (u64, u64) {
    let first = at / DATA_LEAF as u64;
    let last = (at + len - 1) / DATA_LEAF as u64;
    (first, last - first + 1)
}

/// Builds a segment's root from its bytes, fed in order in pieces of any size.
#[derive(Default)]
pub struct Rooter {
    tree: RootBuilder,
    leaf: Vec<u8>,
    bytes: u64,
}

impl Rooter {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, mut data: &[u8]) {
        self.bytes += data.len() as u64;
        while !data.is_empty() {
            let take = (DATA_LEAF - self.leaf.len()).min(data.len());
            self.leaf.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.leaf.len() == DATA_LEAF {
                self.tree.push_leaf(&self.leaf);
                self.leaf.clear();
            }
        }
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// The root and the number of bytes it covers.
    pub fn finish(mut self) -> Result<(Hash, u64), MerkleError> {
        if !self.leaf.is_empty() {
            self.leaf.resize(DATA_LEAF, 0);
            self.tree.push_leaf(&self.leaf);
        }
        Ok((self.tree.finish()?, self.bytes))
    }
}

/// Leaves of a segment in a row, with the hashes that tie them to its root.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Index of the first leaf.
    pub first: u64,
    pub leaves: Vec<[u8; DATA_LEAF]>,
    pub path: Vec<Hash>,
}

impl Run {
    /// Cut out of a whole segment held in memory (tests, and segments small enough).
    pub fn of(segment: &[u8], first: u64, count: u64) -> Result<Run, MerkleError> {
        let all: Vec<[u8; DATA_LEAF]> = segment
            .chunks(DATA_LEAF)
            .map(|c| {
                let mut leaf = [0u8; DATA_LEAF];
                leaf[..c.len()].copy_from_slice(c);
                leaf
            })
            .collect();
        let hashes: Vec<Hash> = all.iter().map(|l| merkle::leaf_hash(l)).collect();
        let path = merkle::run_path(&hashes, first, count)?;
        Ok(Run { first, leaves: all[first as usize..(first + count) as usize].to_vec(), path })
    }

    /// Are these the leaves at this place of the segment with this root and size?
    /// Bytes as a run from offset 0 with no path: for reading a record with the same code that reads proofs.
    pub fn of_bytes(bytes: &[u8]) -> Run {
        let leaves = bytes.chunks(crate::sloth::DATA_LEAF).map(|c| {
            let mut l = [0u8; crate::sloth::DATA_LEAF];
            l[..c.len()].copy_from_slice(c);
            l
        }).collect();
        Run { first: 0, leaves, path: Vec::new() }
    }

    pub fn proves(&self, root: &Hash, segment_bytes: u64) -> bool {
        let hashes: Vec<Hash> = self.leaves.iter().map(|l| merkle::leaf_hash(l)).collect();
        merkle::verify_run(root, segment_bytes.div_ceil(DATA_LEAF as u64), self.first, &hashes, &self.path)
    }

    /// Bytes `at .. at + len` of the segment, when the run holds all of them.
    pub fn bytes(&self, at: u64, len: u64) -> Option<Vec<u8>> {
        let start = self.first.checked_mul(DATA_LEAF as u64)?;
        let from = at.checked_sub(start)?;
        let to = from.checked_add(len)?;
        if to > (self.leaves.len() * DATA_LEAF) as u64 {
            return None;
        }
        Some(self.leaves.iter().flatten().copied().skip(from as usize).take(len as usize).collect())
    }

    /// The table row at `at`: where a block starts.
    pub fn row(&self, at: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(at, ROW)?.try_into().ok()?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Dunes segments come with rules version 10 (the testnet from 15,000), not with version 9 (ord packs, testnet from
    /// 13,000); mainnet from block 0.
    #[test]
    fn dunes_are_listed_with_arc_roots_not_with_ord_packs() {
        let (v9, v10) = (params::RULES_V9_HEIGHT, params::RULES_V10_HEIGHT);
        for h in [0, v9, v10 - 1] {
            assert!(!family_at(&params::TESTNET, FAMILY_DUNES, h), "dunes listed at {h}");
        }
        for h in [v10, v10 + 1, u64::MAX] {
            assert!(family_at(&params::TESTNET, FAMILY_DUNES, h), "dunes not listed at {h}");
        }
        // Mainnet runs version 10 from block 0: dunes listed from the start.
        for h in [0, v9, v10, u64::MAX] {
            assert!(family_at(&params::MAINNET, FAMILY_DUNES, h), "dunes not listed on mainnet at {h}");
        }
        assert!(family_at(&params::TESTNET, FAMILY_ORD, v9));
    }

    #[test]
    fn a_chain_is_cut_the_same_whatever_comes_after() {
        let r = params::RANGE;
        // Ranges of 300, 300, 500, 1200, 100, 100 bytes; a segment is full at 1000.
        let sizes = [300, 300, 500, 1200, 100, 100];
        let spans = cut(&sizes, 1000);
        assert_eq!(
            spans,
            vec![
                Span { first: 0, last: 3 * r - 1, block_bytes: 1100 },
                Span { first: 3 * r, last: 4 * r - 1, block_bytes: 1200 },
            ]
        );
        assert!(spans.iter().all(|s| whole_ranges(s.first, s.last)));
        assert_eq!(spans[0].bytes(), 3 * r * ROW + 1100);
        // Fewer or more ranges at the end never move a cut already made.
        for n in 0..=sizes.len() {
            let part = cut(&sizes[..n], 1000);
            assert_eq!(part[..], spans[..part.len()], "{n} ranges");
        }
        let mut more = sizes.to_vec();
        more.extend([900, 5]);
        assert_eq!(cut(&more, 1000)[..2], spans[..]);
        assert_eq!(cut(&more, 1000)[2], Span { first: 4 * r, last: 7 * r - 1, block_bytes: 1100 });
        assert!(cut(&[], 1000).is_empty());
        assert!(cut(&[999], 1000).is_empty());
        // Exactly full counts as full.
        assert_eq!(cut(&[1000], 1000).len(), 1);
    }

    #[test]
    fn whole_ranges_only() {
        let r = params::RANGE;
        assert!(whole_ranges(0, r - 1));
        assert!(whole_ranges(2 * r, 5 * r - 1));
        assert!(!whole_ranges(1, r - 1));
        assert!(!whole_ranges(0, r));
        assert!(!whole_ranges(r, r - 1));
    }

    fn segment(sizes: &[u64]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for (i, &s) in sizes.iter().enumerate() {
            bytes.extend(std::iter::repeat_n(i as u8 + 1, s as usize));
        }
        bytes.extend(table(sizes));
        bytes
    }

    #[test]
    fn the_table_says_where_each_block_starts() {
        let sizes = [81, 300, 5, 1000];
        let bytes = segment(&sizes);
        assert_eq!(bytes.len() as u64, table_bytes(4) + 1386);
        let mut at = 0;
        for (i, &s) in sizes.iter().enumerate() {
            let r = row_at(1386, 0, i as u64) as usize;
            let row = u64::from_le_bytes(bytes[r..r + 8].try_into().unwrap());
            assert_eq!(row, at);
            assert!(bytes[row as usize..(row + s) as usize].iter().all(|&b| b == i as u8 + 1));
            at += s;
        }
        assert_eq!(row_at(1386, 70_000, 70_003), 1386 + 24);
    }

    #[test]
    fn the_root_is_the_same_however_the_bytes_are_fed() {
        for len in [1usize, 126, 127, 128, 254, 1000, 12_345] {
            let bytes: Vec<u8> = (0..len).map(|i| (i * 7 + len) as u8).collect();
            let leaves: Vec<Hash> = bytes
                .chunks(DATA_LEAF)
                .map(|c| {
                    let mut l = [0u8; DATA_LEAF];
                    l[..c.len()].copy_from_slice(c);
                    merkle::leaf_hash(&l)
                })
                .collect();
            let want = merkle::root(&leaves).unwrap();
            for step in [1usize, 5, 127, 128, 1000, len] {
                let mut r = Rooter::new();
                for part in bytes.chunks(step) {
                    r.push(part);
                }
                assert_eq!(r.bytes(), len as u64);
                assert_eq!(r.finish().unwrap(), (want, len as u64), "{len} bytes fed {step} at a time");
            }
        }
        assert_eq!(Rooter::new().finish(), Err(MerkleError::Empty));
        // Bytes of zeros at the end are not the same segment as a shorter one: the size is
        // part of the segment's id (block.rs), and the leaf count follows from the size.
        let mut a = Rooter::new();
        a.push(&[1; 127]);
        let mut b = Rooter::new();
        b.push(&[1; 127]);
        b.push(&[0; 1]);
        assert_ne!(a.finish().unwrap(), b.finish().unwrap());
    }

    #[test]
    fn a_run_shows_bytes_of_the_segment_and_nothing_else() {
        let sizes = [81, 300, 5, 1000];
        let bytes = segment(&sizes);
        let mut r = Rooter::new();
        r.push(&bytes);
        let (root, len) = r.finish().unwrap();

        // The row of the third block, then that block's bytes.
        let at = row_at(1386, 0, 2);
        let (first, count) = leaves_of(at, ROW);
        let run = Run::of(&bytes, first, count).unwrap();
        assert!(run.proves(&root, len));
        let start = run.row(at).unwrap();
        assert_eq!(start, 81 + 300);
        let (first, count) = leaves_of(start, 5);
        let block = Run::of(&bytes, first, count).unwrap();
        assert!(block.proves(&root, len));
        assert_eq!(block.bytes(start, 5).unwrap(), vec![3u8; 5]);
        // Bytes the run doesn't hold aren't given.
        assert_eq!(block.bytes(start, 5 + 127), None);
        assert_eq!(block.bytes(0, 1).filter(|_| block.first > 0), None);
        assert_eq!(block.bytes(u64::MAX, 2), None);

        // A run that spans leaves.
        let (first, count) = leaves_of(100, 400);
        assert_eq!((first, count), (0, 4));
        let wide = Run::of(&bytes, first, count).unwrap();
        assert!(wide.proves(&root, len));
        assert_eq!(wide.bytes(100, 400).unwrap(), bytes[100..500]);

        // A changed byte or another place: no proof.
        let mut bent = wide.clone();
        bent.leaves[1][3] ^= 1;
        assert!(!bent.proves(&root, len));
        let mut moved = wide.clone();
        moved.first += 1;
        assert!(!moved.proves(&root, len));
        // A size that gives the tree another shape around the run: no proof. (A root alone
        // doesn't fix the size: a run can prove under two sizes whose trees are alike around
        // it. The size is fixed by the catalog entry, which the segment's id is made from, and
        // an entry's size is right or wrong together with its root.)
        assert!(!wide.proves(&root, 5 * 127));
        assert!(!wide.proves(&root, 3 * 127));
        assert!(wide.proves(&root, len + 127));
        // The last leaf is filled with zeros, and its run still proves.
        let (first, count) = leaves_of(len - 1, 1);
        let end = Run::of(&bytes, first, count).unwrap();
        assert!(end.proves(&root, len));
        assert_eq!(leaves_of(0, 127), (0, 1));
        assert_eq!(leaves_of(126, 2), (0, 2));
        assert_eq!(leaves_of(127, 1), (1, 1));
    }

    /// A segment's root from its units, made as every arcade makes it: the units, then the table.
    fn root_of(units: &[Vec<u8>]) -> Hash {
        let mut r = Rooter::new();
        for u in units {
            r.push(u);
        }
        r.push(&table(&units.iter().map(|u| u.len() as u64).collect::<Vec<_>>()));
        r.finish().unwrap().0
    }

    /// Flopcoin block 335,921 as its P2P peers sent it (2026-12-06), merge-mined.
    const FLOP: &[u8] = include_bytes!("testdata/flop-335921.bin");

    /// Rules version 10 (docs/ARC-ROOTS.md): two copies of one merge-mined block that differ only in their AuxPoW have
    /// one canonical form, so one root; a changed transaction byte is another root; a block (or chain) without AuxPoW
    /// is its own canonical form, so its roots are as they were.
    #[test]
    fn merge_mined_blocks_with_other_auxpow_have_one_canonical_root() {
        let flop = arcade_chain::params::by_key("flop").unwrap();
        let fmt = &flop.format;
        let id = arcade_chain::Block::parse_with(FLOP, fmt).unwrap().id;
        let (at, len) = auxpow_span(fmt, FLOP).unwrap().expect("merge-mined");
        assert_eq!(at, 80);
        // Another, equally shaped AuxPoW: a byte inside the parent coinbase's script (header 80, then its version 4,
        // one input, outpoint 36, script length 1). The same block (the id covers the header only).
        let mut other = FLOP.to_vec();
        other[80 + 4 + 1 + 36 + 1 + 2] ^= 1;
        assert_eq!(arcade_chain::Block::parse_with(&other, fmt).unwrap().id, id);
        let (a, b) = (canonical_block(fmt, FLOP).unwrap(), canonical_block(fmt, &other).unwrap());
        assert_eq!(a, b);
        assert_eq!(a.len(), FLOP.len() - len);
        assert_eq!(&a[..80], &FLOP[..80]);
        assert_eq!(&a[80..], &FLOP[80 + len..]);
        // The raw roots differ (the tester's 94 Dogecoin segments); the canonical ones don't.
        let filler = vec![7u8; 300];
        let raw1 = root_of(&[filler.clone(), FLOP.to_vec()]);
        let raw2 = root_of(&[filler.clone(), other.clone()]);
        assert_ne!(raw1, raw2);
        let c1 = root_of(&[filler.clone(), a.to_vec()]);
        assert_eq!(c1, root_of(&[filler.clone(), b.to_vec()]));
        // Made whole again with its own AuxPoW: the block as its chain sends it.
        assert_eq!(with_auxpow(&a, &FLOP[at..at + len]), FLOP);
        assert_eq!(with_auxpow(&a, &other[at..at + len]), other);
        // A changed transaction byte (the last transaction's lock time): another canonical form, another root.
        let mut txs = FLOP.to_vec();
        *txs.last_mut().unwrap() ^= 1;
        let t = canonical_block(fmt, &txs).unwrap();
        assert_ne!(t, a);
        assert_ne!(root_of(&[filler.clone(), t.to_vec()]), c1);
        // A bad AuxPoW (cut short) doesn't parse: no canonical form.
        assert!(canonical_block(fmt, &FLOP[..120]).is_err());
        // A format without merge mining (Litecoin, Bitcoin): the bytes as they are, the root as it was.
        for k in ["ltc", "btc", "dgb"] {
            let p = arcade_chain::params::by_key(k).unwrap();
            assert!(!p.format.auxpow && !merge_mined(k));
            assert!(matches!(canonical_block(&p.format, FLOP).unwrap(), std::borrow::Cow::Borrowed(x) if x == FLOP));
        }
        // A merge-mined chain's block without the AuxPoW flag (Dogecoin before 371,337): its own canonical form.
        let mut plain = FLOP.to_vec();
        plain[1] &= !1; // version bit 8 (the AuxPoW flag) off
        assert!(auxpow_span(fmt, &plain).unwrap().is_none());
        assert!(matches!(canonical_block(fmt, &plain).unwrap(), std::borrow::Cow::Borrowed(_)));
    }

    #[test]
    fn the_canonical_form_applies_to_merge_mined_blocks_from_rules_version_10() {
        let net = params::Net { rules: &[(3, 0), (9, 50), (10, 100)], ..params::TESTNET };
        for k in ["doge", "dogetest", "pep", "peptest", "flop", "shic", "bel", "lky", "jkc"] {
            assert!(merge_mined(k), "{k}");
            assert!(!canonical_at(&net, k, FAMILY_BLOCKS, 99) && canonical_at(&net, k, FAMILY_BLOCKS, 100), "{k}");
            // Only the blocks: every index family, the coins family, keep their bytes.
            for f in [FAMILY_ORD, FAMILY_COINS, FAMILY_DOGEFEED] {
                assert!(!canonical_at(&net, k, f, u64::MAX));
            }
        }
        for k in ["ltc", "ltctest", "btc", "dgb", "dgbtest", "kot", "arctest", "arc", "nosuchchain"] {
            assert!(!canonical_at(&net, k, FAMILY_BLOCKS, u64::MAX), "{k}");
        }
        // The testnet from its version 10 height; mainnet not at all.
        let v10 = params::RULES_V10_HEIGHT;
        assert!(!canonical_at(&params::TESTNET, "doge", FAMILY_BLOCKS, v10 - 1));
        assert!(canonical_at(&params::TESTNET, "doge", FAMILY_BLOCKS, v10) && canonical_at(&params::TESTNET, "doge", FAMILY_BLOCKS, u64::MAX));
        assert!(!canonical_at(&params::TESTNET, "ltc", FAMILY_BLOCKS, u64::MAX) && !canonical_at(&params::TESTNET, "doge", FAMILY_ORD, u64::MAX));
        // Mainnet runs version 10 from block 0: merge-mined blocks are listed in canonical form from the start.
        assert!([0, v10, u64::MAX].iter().all(|h| canonical_at(&params::MAINNET, "doge", FAMILY_BLOCKS, *h)));
    }

    #[test]
    fn a_family_is_cut_on_from_a_range_as_it_is_from_zero() {
        let full = 100;
        let ranges = [60, 50, 120, 10, 30, 70, 100];
        // From range 0, the same as cut.
        assert_eq!(cut_from(&ranges, 0, full), cut(&ranges, full));
        // From range 2 (where an earlier cut's listed segments end): only what comes after, shifted.
        let r = params::RANGE;
        let from2 = cut_from(&ranges, 2, full);
        assert_eq!(from2[0], Span { first: 2 * r, last: 3 * r - 1, block_bytes: 120 });
        assert_eq!(from2[1], Span { first: 3 * r, last: 6 * r - 1, block_bytes: 110 });
        assert_eq!(from2[2], Span { first: 6 * r, last: 7 * r - 1, block_bytes: 100 });
        assert!(cut_from(&ranges, 99, full).is_empty());
    }
}
