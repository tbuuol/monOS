//! The catalog (docs/ARCADECHAIN.md §2.4): which segments of the listed chains exist, as
//! every arcade agrees on them.
//!
//! For each family of each listed chain the catalog holds a row of **spans**, from height 0
//! on, each starting where the one before ended. A span holds one confirmed segment, or
//! nothing where the segment it held was proved wrong and removed.
//!
//! - An arcade with draw weight **offers** an entry for a span that is open: the one after
//!   the last, or a removed entry's (same first and last height).
//! - Arcades with draw weight **attest** to it. Offering an entry is attesting to it. A key
//!   stands behind one entry for a first height at a time.
//! - An entry is **confirmed** in the block that brings the weight behind it over half of all
//!   draw weight, counted as the weights are in that block. The other entries offered for
//!   its span are dropped with their attestations.
//! - From rules version 3 (§15 step 11), a segment of **blocks or coins** — the families a fraud proof can take out —
//!   is confirmed with **more than a tenth** of the draw weight, so a chain kept by few arcades is listed too. Such a
//!   segment is in its **challenge window** for [`CHALLENGE_WINDOW`] blocks: listed, so fraud proofs and reveal demands
//!   can reach it, but no replica of it registers (so it earns nothing) until the window is over.
//! - From rules version 4 (ARCADE issue #14, testnet only: mainnet's schedule has no version 4, so it keeps the
//!   numbers above), **every family** confirms with more than a tenth, the index families too, with the same challenge
//!   window when it is less than half. On today's testnet (two genesis writers of 1 GiB each) one writer alone lists
//!   an index segment; that is intended.
//! - A removed entry is never taken again.
//! - From rules version 10 (docs/ARC-ROOTS.md), a merge-mined chain's blocks entries offered from then on have a
//!   **canonical** root (each block's AuxPoW left out, segment::canonical_block); one offered before can't be confirmed
//!   any more. A raw-form listing of those with no registered replica may be **superseded** by an entry of the same
//!   heights in canonical form, confirmed as any entry is; the old id is kept as superseded (not proved wrong).
//! - From rules version 10 too, a listing (any chain, any family) that no registered replica but its poster's has held
//!   for [`Net::orphan_periods`] audit periods is **orphaned**: another entry for its heights may be offered, and it
//!   is confirmed only while the listing is still orphaned, by at least [`params::ORPHAN_MIN_BACKERS`] distinct keys
//!   that backed it within the last audit period, whose weight alone passes the usual rule.
//!
//! What this can't check is whether the root is the right one: that is what the attesters
//! say, and what reveal demands and fraud proofs settle when they lie.

use crate::block::{self, Attest, BlockError, CatalogEntry, Item, Key};
use crate::merkle::Hash;
use crate::params::{self, Net};
use crate::segment;
use std::collections::{BTreeMap, HashMap, HashSet};

/// Blocks a segment confirmed by a tenth of the weight waits before replicas of it register (§15 step 11).
pub const CHALLENGE_WINDOW: u64 = 100;

/// Whether a family's segments confirm with a tenth of the draw weight at `height`: from rules version 3 those a fraud
/// proof can take out (blocks; coins), from version 4 (#14, testnet only; mainnet keeps half for the index families)
/// every family, the index families too. Below a half such a segment has its challenge window ([`Listed::settled`]).
pub fn light_family(net: &Net, family: u8, height: u64) -> bool {
    params::rules_v4(net, height) || net.rules_at(height) >= 3 && (family == segment::FAMILY_BLOCKS || family == segment::FAMILY_COINS)
}

/// The draw weights the catalog counts with.
pub trait Weights {
    fn weight(&self, key: &Key) -> u64;
    /// All draw weight.
    fn total(&self) -> u128;
    /// Registered replicas of a listed segment (rules version 10: a raw merge-mined listing with none may be
    /// superseded by its canonical form). Without a registry behind it, taken as held.
    fn holders(&self, _segment: &Hash) -> u64 {
        1
    }
    /// Since which block a listed segment has had no registered replica owned by any key but `poster` (0: never had
    /// one), or None while it has one (rules version 10: an orphaned listing may be replaced). Without a registry
    /// behind it, taken as held.
    fn unheld_from(&self, _segment: &Hash, _poster: &Key) -> Option<u64> {
        None
    }
}

/// A confirmed segment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listed {
    /// Its segment id.
    pub id: Hash,
    pub entry: CatalogEntry,
    /// The height of the block that confirmed it.
    pub height: u64,
    /// Confirmed with less than half of the draw weight (a tenth or more): in its challenge window until
    /// `height + CHALLENGE_WINDOW`.
    pub light: bool,
    /// Its root is over the canonical form of its blocks (rules version 10, segment::canonical_at when it was offered).
    pub canon: bool,
}

impl Listed {
    /// Whether replicas of it may register at `height` (its challenge window over, if it has one).
    pub fn settled(&self, height: u64) -> bool {
        !self.light || height >= self.height + CHALLENGE_WINDOW
    }
}

/// An entry that waits for attestations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub entry: CatalogEntry,
    /// The keys behind it: its poster, then the attesters in the order they came.
    pub behind: Vec<Key>,
    /// Its root is over the canonical form of its blocks (segment::canonical_at at the block that offered it).
    pub canon: bool,
    /// The block each key of `behind` backed it in (its offer, then each attestation).
    pub at: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Span {
    first: u64,
    last: u64,
    listed: Option<Listed>,
}

/// One family of one chain.
type Line = (String, u8);

fn line_of(e: &CatalogEntry) -> Line {
    (e.chain.clone(), e.family)
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Op {
    Offered(Hash),
    /// `id` was offered again from rules version 12; the candidate it took the place of ([`before_packs`]).
    Renewed(Hash, Candidate),
    Attested(Hash),
    /// `id` took its span; `dropped` is every entry that was offered for it, `id`'s too; `replaced` the listing it
    /// superseded there (rules version 10).
    Confirmed { id: Hash, dropped: Vec<(Hash, Candidate)>, new_span: bool, replaced: Option<Listed> },
    Removed(Listed),
}

/// What one block did, for taking it back.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Undo(Vec<Op>);

impl Undo {
    /// The listings this block superseded (rules version 10): their replicas go with them.
    pub fn superseded(&self) -> Vec<Hash> {
        self.0.iter().filter_map(|op| match op {
            Op::Confirmed { replaced: Some(old), .. } => Some(old.id),
            _ => None,
        }).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Catalog {
    net: Net,
    /// Bytes of blocks a segment must hold (`params::SEGMENT_BYTES`; less on local test chains).
    full: u64,
    lines: BTreeMap<Line, Vec<Span>>,
    waiting: BTreeMap<Hash, Candidate>,
    /// Where each confirmed segment is: its line and its span's place in it.
    listed: HashMap<Hash, (Line, usize)>,
    removed: HashSet<Hash>,
    /// Listings another entry of the same heights took the place of (rules version 10): the one that did, and the
    /// superseded listing's own entry (a batch committed before still proves its replica against it, registry::proof_item).
    superseded: HashMap<Hash, (Hash, CatalogEntry)>,
}

/// Whether `e`, offered or confirmed in the block at `made`, is an ord entry that reaches its chain's pack height from
/// before the rules version its packed rows are listed from ([`arcade_chain::params::ord_packs_rules`]), read at
/// `height`, where that version is in force: its rows may be one for each inscription, which no arcade with packs can
/// make or check. It can't be confirmed any more, and a listing of it gives way to an entry offered since. Only on the
/// chains rules version 12 schedules packs on: Dogecoin's, from version 9, were judged without this and still are.
fn before_packs(net: &Net, e: &CatalogEntry, made: u64, height: u64) -> bool {
    arcade_chain::params::ord_packs_rules(&e.chain) == 12
        && segment::ord_rows_wait(net, &e.chain, e.family, e.last, made) && !segment::ord_rows_wait(net, &e.chain, e.family, e.last, height)
}

fn no(what: &'static str) -> BlockError {
    BlockError::Invalid(what)
}

impl Catalog {
    pub fn new(net: Net, full: u64) -> Self {
        Catalog { net, full, lines: BTreeMap::new(), waiting: BTreeMap::new(), listed: HashMap::new(), removed: HashSet::new(), superseded: HashMap::new() }
    }

    pub fn net(&self) -> Net {
        self.net
    }

    pub fn segment_bytes(&self) -> u64 {
        self.full
    }

    /// A confirmed segment by its id.
    pub fn get(&self, id: &Hash) -> Option<&Listed> {
        let (line, at) = self.listed.get(id)?;
        self.lines.get(line)?.get(*at)?.listed.as_ref()
    }

    /// An entry that waits, by its segment id.
    pub fn waiting(&self, id: &Hash) -> Option<&Candidate> {
        self.waiting.get(id)
    }

    /// Every entry that waits, in id order.
    pub fn all_waiting(&self) -> impl Iterator<Item = (&Hash, &Candidate)> {
        self.waiting.iter()
    }

    /// The spans of one family of one chain, in height order: (first, last, its segment).
    pub fn spans(&self, chain: &str, family: u8) -> impl Iterator<Item = (u64, u64, Option<&Listed>)> {
        self.lines.get(&(chain.to_string(), family)).into_iter().flatten().map(|s| (s.first, s.last, s.listed.as_ref()))
    }

    /// The first height of the next segment of this family of this chain.
    pub fn next(&self, chain: &str, family: u8) -> u64 {
        self.lines.get(&(chain.to_string(), family)).and_then(|spans| spans.last()).map_or(0, |s| s.last + 1)
    }

    /// Confirmed segments, and the bytes in them.
    pub fn totals(&self) -> (usize, u64) {
        let all = self.lines.values().flatten().filter_map(|s| s.listed.as_ref());
        all.fold((0, 0), |(n, bytes), l| (n + 1, bytes + l.entry.bytes))
    }

    /// Was this segment id confirmed once and then proved wrong?
    pub fn was_removed(&self, id: &Hash) -> bool {
        self.removed.contains(id)
    }

    /// The listing that took this one's place, if another entry of its heights superseded it (rules version 10).
    pub fn superseded_by(&self, id: &Hash) -> Option<Hash> {
        self.superseded.get(id).map(|x| x.0)
    }

    /// The entry of a listing another entry superseded (rules version 10).
    pub fn superseded_entry(&self, id: &Hash) -> Option<&CatalogEntry> {
        self.superseded.get(id).map(|x| &x.1)
    }

    /// The listing of the span of `line` starting at `first`, if it has one.
    fn listing(&self, line: &Line, first: u64) -> Option<&Listed> {
        let spans = self.lines.get(line)?;
        let at = spans.binary_search_by_key(&first, |s| s.first).ok()?;
        spans[at].listed.as_ref()
    }

    /// Whether `old`, listed, may be superseded at `height` by an entry of the same heights whose root is `canon`ical
    /// (rules version 10): a raw-form listing of a merge-mined chain's blocks with no registered replica, by its
    /// canonical form ([`Catalog::raw_unheld`]); an orphaned listing ([`Catalog::orphaned`]), by any other entry; or,
    /// from rules version 12, an ord listing from before its chain's packed rows were listed ([`before_packs`]), held
    /// or not: arcades with packs can't hold or check its rows.
    fn supersedable(&self, old: &Listed, canon: bool, height: u64, weights: &impl Weights) -> bool {
        self.raw_unheld(old, canon, height, weights) || before_packs(&self.net, &old.entry, old.height, height) || self.orphaned(old, height, weights)
    }

    /// A raw-form listing of a merge-mined chain's blocks no one holds, and a canonical entry for it (rules version 10).
    fn raw_unheld(&self, old: &Listed, canon: bool, height: u64, weights: &impl Weights) -> bool {
        params::rules_v10(&self.net, height)
            && canon
            && !old.canon
            && old.entry.family == segment::FAMILY_BLOCKS
            && segment::merge_mined(&old.entry.chain)
            && weights.holders(&old.id) == 0
    }

    /// Whether a listing is orphaned at `height` (rules version 10): no registered replica of it owned by any key but
    /// its poster's since the later of the block that confirmed it and the block the last such replica went, for
    /// [`Net::orphan_periods`] audit periods.
    pub fn orphaned(&self, old: &Listed, height: u64, weights: &impl Weights) -> bool {
        let window = self.net.orphan_periods.saturating_mul(self.net.audit_period);
        params::rules_v10(&self.net, height)
            && weights.unheld_from(&old.id, &old.entry.poster).is_some_and(|from| height >= from.max(old.height).saturating_add(window))
    }

    /// The weight behind a candidate that counts at `height`: everyone's; for one that would replace an orphaned
    /// listing, only the keys that backed it within the last audit period, and none unless there are at least
    /// [`params::ORPHAN_MIN_BACKERS`] of them with draw weight.
    fn counted(&self, c: &Candidate, recent_only: bool, height: u64, weights: &impl Weights) -> u128 {
        if !recent_only {
            return c.behind.iter().map(|key| weights.weight(key) as u128).sum();
        }
        let since = height.saturating_sub(self.net.audit_period);
        let recent: Vec<u64> = c.behind.iter().zip(&c.at).filter(|(_, at)| **at >= since).map(|(key, _)| weights.weight(key)).filter(|w| *w > 0).collect();
        if recent.len() < params::ORPHAN_MIN_BACKERS {
            return 0;
        }
        recent.iter().map(|w| *w as u128).sum()
    }

    /// Whether an entry of the listed segment `id`'s heights, offered at `height`, may take its place (rules version
    /// 10): what an arcade asks before it offers one. Its confirmation is judged again at its block.
    pub fn may_supersede(&self, id: &Hash, height: u64, weights: &impl Weights) -> bool {
        let Some(old) = self.get(id) else { return false };
        let canon = segment::canonical_at(&self.net, &old.entry.chain, old.entry.family, height);
        self.supersedable(old, canon, height, weights)
    }

    /// A candidate in the raw form of a merge-mined chain's blocks once their canonical form applies (rules version
    /// 10), or an ord one from before its chain's packed rows were listed ([`before_packs`]): it can't be confirmed, and
    /// its keys don't stand behind it.
    pub fn stale(&self, c: &Candidate, height: u64) -> bool {
        !c.canon && segment::canonical_at(&self.net, &c.entry.chain, c.entry.family, height) || before_packs(&self.net, &c.entry, c.at[0], height)
    }

    /// Take in a block's catalog entries and attestations, in the block's order. Other items
    /// are someone else's. On an error nothing has changed.
    pub fn apply(&mut self, items: &[Item], height: u64, weights: &impl Weights) -> Result<Undo, BlockError> {
        let mut undo = Undo::default();
        for item in items {
            let done = match item {
                Item::CatalogEntry(e) => self.offer(e, height, weights, &mut undo),
                Item::Attest(a) => self.attest(a, height, weights, &mut undo),
                _ => Ok(()),
            };
            if let Err(e) = done {
                self.undo(undo);
                return Err(e);
            }
        }
        Ok(undo)
    }

    /// May an entry be offered for `first..=last` of this line? The next span; a removed entry's; or, from rules
    /// version 10, a listed one the entry may supersede ([`Catalog::supersedable`]).
    fn open(&self, line: &Line, first: u64, last: u64, canon: bool, height: u64, weights: &impl Weights) -> bool {
        let spans = self.lines.get(line).map(Vec::as_slice).unwrap_or(&[]);
        if first == spans.last().map_or(0, |s| s.last + 1) {
            return true;
        }
        match spans.binary_search_by_key(&first, |s| s.first) {
            Ok(at) => spans[at].last == last && spans[at].listed.as_ref().is_none_or(|old| self.supersedable(old, canon, height, weights)),
            Err(_) => false,
        }
    }

    /// Does `key` stand behind an entry that waits for the span starting at `first`? (Not one that can no longer be
    /// confirmed, [`Catalog::stale`].)
    fn stands(&self, line: &Line, first: u64, key: &Key, height: u64) -> bool {
        self.waiting.values().any(|c| c.entry.first == first && c.entry.family == line.1 && c.entry.chain == line.0 && c.behind.contains(key) && !self.stale(c, height))
    }

    fn offer(&mut self, e: &CatalogEntry, height: u64, weights: &impl Weights, undo: &mut Undo) -> Result<(), BlockError> {
        if !self.net.is_listed_at(&e.chain, height) {
            return Err(no("catalog entry: not a listed chain"));
        }
        if !segment::family_at(&self.net, e.family, height) {
            return Err(no("catalog entry: no such family"));
        }
        // Packed ord rows (arcade_ledger::ordpack) of Dogecoin are listed from rules version 9 only (params::rules_v9).
        // The chains whose packs came with version 12 are NOT refused before it: releases that don't know version 12
        // take such an entry (rows one for each inscription, as they make them), so refusing it here would split the
        // chain between releases. What was offered or listed that way gives way from version 12 instead
        // ([`before_packs`]), and this release's own packed rows aren't offered earlier (segment::ord_rows_wait).
        if e.family == segment::FAMILY_ORD
            && !params::rules_v9(&self.net, height)
            && arcade_chain::params::ord_packs_rules(&e.chain) == 9
            && arcade_chain::params::ord_packs_from(&e.chain).is_some_and(|h| e.last >= h as u64)
        {
            return Err(no("catalog entry: packed ord rows are listed from rules version 9"));
        }
        if !segment::whole_ranges(e.first, e.last) {
            return Err(no("catalog entry: not whole ranges"));
        }
        let line = line_of(e);
        let canon = segment::canonical_at(&self.net, &e.chain, e.family, height);
        // The table, then at least a full segment of blocks. An entry that would supersede a listing (rules version 10)
        // has its span fixed already, so it may hold fewer bytes than a full segment (its canonical form drops the
        // AuxPoW; the listing it replaces may have claimed more than those heights hold), but never less than the
        // table and the least a height's unit can be (`segment::least_unit`: a header for a block): a smaller one has
        // nothing a fraud proof (registry::bad_header_item, block_in) or a reveal demand could take it out by.
        let replacing = params::rules_v10(&self.net, height) && self.listing(&line, e.first).is_some();
        let heights = e.last - e.first + 1;
        let units = if replacing { heights.checked_mul(segment::least_unit(e.family)) } else { Some(self.full) };
        let least = heights.checked_mul(segment::ROW).zip(units).and_then(|(table, units)| table.checked_add(units));
        if least.map_or(true, |least| e.bytes < least) {
            return Err(no("catalog entry: not a full segment"));
        }
        if !block::verify(&e.poster, &e.message(&self.net), &e.sig) {
            return Err(BlockError::BadSignature("catalog entry"));
        }
        if weights.weight(&e.poster) == 0 {
            return Err(no("catalog entry: its poster has no draw weight"));
        }
        let id = e.segment(&self.net);
        if self.removed.contains(&id) {
            return Err(no("catalog entry: proved wrong before"));
        }
        // One offered before its chain's packed rows were listed can't be confirmed any more ([`before_packs`]); the
        // same bytes offered again from then on start afresh. (A segment's id doesn't name its poster: without this,
        // anyone could offer the right packed rows early and keep them from ever being listed.)
        let renewed = self.waiting.get(&id).is_some_and(|c| before_packs(&self.net, &c.entry, c.at[0], height));
        if self.waiting.contains_key(&id) && !renewed {
            return Err(no("catalog entry: offered already"));
        }
        if self.listed.contains_key(&id) || self.superseded.contains_key(&id) {
            return Err(no("catalog entry: listed already"));
        }
        if !self.open(&line, e.first, e.last, canon, height, weights) {
            return Err(no("catalog entry: not the next segment of its chain"));
        }
        if self.stands(&line, e.first, &e.poster, height) {
            return Err(no("catalog entry: its poster stands behind another for these heights"));
        }
        let was = self.waiting.insert(id, Candidate { entry: e.clone(), behind: vec![e.poster], canon, at: vec![height] });
        undo.0.push(match was {
            Some(old) => Op::Renewed(id, old),
            None => Op::Offered(id),
        });
        self.settle(&id, height, weights, undo);
        Ok(())
    }

    fn attest(&mut self, a: &Attest, height: u64, weights: &impl Weights, undo: &mut Undo) -> Result<(), BlockError> {
        let Some(c) = self.waiting.get(&a.segment) else {
            return Err(no("attestation: no such entry waits"));
        };
        if !block::verify(&a.attester, &a.message(&self.net), &a.sig) {
            return Err(BlockError::BadSignature("attestation"));
        }
        if weights.weight(&a.attester) == 0 {
            return Err(no("attestation: its signer has no draw weight"));
        }
        if self.stands(&line_of(&c.entry), c.entry.first, &a.attester, height) {
            return Err(no("attestation: its signer stands behind an entry for these heights already"));
        }
        let c = self.waiting.get_mut(&a.segment).expect("found above");
        c.behind.push(a.attester);
        c.at.push(height);
        undo.0.push(Op::Attested(a.segment));
        self.settle(&a.segment, height, weights, undo);
        Ok(())
    }

    /// Confirm the waiting entry `id` if more than half of all draw weight is behind it (a tenth, for the families
    /// fraud proofs reach from rules version 3, and for every family from version 4).
    fn settle(&mut self, id: &Hash, height: u64, weights: &impl Weights, undo: &mut Undo) {
        let c = &self.waiting[id];
        if self.stale(c, height) {
            return;
        }
        // A listed span is taken only by an entry that may supersede its listing, judged again at this block.
        let old = self.listing(&line_of(&c.entry), c.entry.first).cloned();
        if old.as_ref().is_some_and(|old| old.entry.last != c.entry.last || !self.supersedable(old, c.canon, height, weights)) {
            return;
        }
        // Replacing an orphaned listing (not a raw merge-mined one by its canonical form, nor one from before packs, whose
        // rivals were all offered since): recent backers only, two or more.
        let recent_only = old.as_ref().is_some_and(|old| !self.raw_unheld(old, c.canon, height, weights) && !before_packs(&self.net, &old.entry, old.height, height));
        let behind = self.counted(c, recent_only, height, weights);
        let half = behind * 2 > weights.total();
        let light = !half && light_family(&self.net, c.entry.family, height) && behind * 10 > weights.total();
        if !half && !light {
            return;
        }
        let (line, first, last) = (line_of(&c.entry), c.entry.first, c.entry.last);
        let rivals: Vec<Hash> = self.waiting.iter().filter(|(_, o)| o.entry.first == first && line_of(&o.entry) == line).map(|(id, _)| *id).collect();
        let dropped: Vec<(Hash, Candidate)> = rivals.into_iter().map(|id| (id, self.waiting.remove(&id).expect("just listed"))).collect();
        let own = &dropped.iter().find(|(other, _)| other == id).expect("its own").1;
        let (entry, canon) = (own.entry.clone(), own.canon);
        let listed = Some(Listed { id: *id, entry, height, light, canon });
        if let Some(old) = &old {
            self.listed.remove(&old.id);
            self.superseded.insert(old.id, (*id, old.entry.clone()));
        }
        let spans = self.lines.entry(line.clone()).or_default();
        let (at, new_span) = match spans.binary_search_by_key(&first, |s| s.first) {
            Ok(at) => {
                spans[at].listed = listed;
                (at, false)
            }
            Err(_) => {
                spans.push(Span { first, last, listed });
                (spans.len() - 1, true)
            }
        };
        self.listed.insert(*id, (line, at));
        undo.0.push(Op::Confirmed { id: *id, dropped, new_span, replaced: old });
    }

    /// Block 0's catalog (§10): the final genesis list's entries, confirmed at height 0 with no weight behind them yet
    /// (the list itself is what stands behind them: every one has a replica that passed a full audit). Each is checked
    /// as an offer is (a listed chain and family, whole ranges, a full segment, its poster's signature), and each
    /// chain's entries must run from height 0 with no gap or overlap.
    pub fn list_at_genesis(&mut self, entries: &[CatalogEntry]) -> Result<(), BlockError> {
        if !self.lines.is_empty() {
            return Err(no("genesis catalog: only an empty catalog"));
        }
        let mut sorted: Vec<&CatalogEntry> = entries.iter().collect();
        sorted.sort_by(|a, b| line_of(a).cmp(&line_of(b)).then(a.first.cmp(&b.first)));
        for e in sorted {
            if !self.net.is_listed_at(&e.chain, 0) || !segment::family_at(&self.net, e.family, 0) || !segment::whole_ranges(e.first, e.last) {
                return Err(no("genesis catalog: not a listed chain, family or whole ranges"));
            }
            let least = (e.last - e.first + 1).checked_mul(segment::ROW).and_then(|table| table.checked_add(self.full));
            if least.map_or(true, |least| e.bytes < least) {
                return Err(no("genesis catalog: not a full segment"));
            }
            if !block::verify(&e.poster, &e.message(&self.net), &e.sig) {
                return Err(BlockError::BadSignature("genesis catalog entry"));
            }
            let line = line_of(e);
            let id = e.segment(&self.net);
            let spans = self.lines.entry(line.clone()).or_default();
            if e.first != spans.last().map_or(0, |s| s.last + 1) || self.listed.contains_key(&id) {
                return Err(no("genesis catalog: a chain's entries must run from 0 with no gap or overlap"));
            }
            let canon = segment::canonical_at(&self.net, &e.chain, e.family, 0);
            spans.push(Span { first: e.first, last: e.last, listed: Some(Listed { id, entry: e.clone(), height: 0, light: false, canon }) });
            let at = spans.len() - 1;
            self.listed.insert(id, (line, at));
        }
        Ok(())
    }

    /// Take a confirmed segment out: it was proved wrong, or its holders didn't answer. Its
    /// span stays where it is and is open for another entry. `false` when `id` isn't listed.
    pub fn remove(&mut self, id: &Hash, undo: &mut Undo) -> bool {
        let Some((line, at)) = self.listed.remove(id) else { return false };
        let listed = self.lines.get_mut(&line).expect("listed")[at].listed.take().expect("listed");
        self.removed.insert(*id);
        undo.0.push(Op::Removed(listed));
        true
    }

    /// Take back what one block did; blocks are taken back newest first.
    pub fn undo(&mut self, undo: Undo) {
        for op in undo.0.into_iter().rev() {
            match op {
                Op::Offered(id) => {
                    self.waiting.remove(&id);
                }
                Op::Renewed(id, old) => {
                    self.waiting.insert(id, old);
                }
                Op::Attested(id) => {
                    let c = self.waiting.get_mut(&id).expect("it waited");
                    c.behind.pop();
                    c.at.pop();
                }
                Op::Confirmed { id, dropped, new_span, replaced } => {
                    let (line, at) = self.listed.remove(&id).expect("it was listed");
                    let spans = self.lines.get_mut(&line).expect("its line");
                    if new_span {
                        spans.pop();
                        if spans.is_empty() {
                            self.lines.remove(&line);
                        }
                    } else {
                        spans[at].listed = None;
                    }
                    if let Some(old) = replaced {
                        self.superseded.remove(&old.id);
                        self.listed.insert(old.id, (line.clone(), at));
                        self.lines.get_mut(&line).expect("its line")[at].listed = Some(old);
                    }
                    self.waiting.extend(dropped);
                }
                Op::Removed(listed) => {
                    let line = line_of(&listed.entry);
                    let spans = self.lines.get_mut(&line).expect("its line");
                    let at = spans.binary_search_by_key(&listed.entry.first, |s| s.first).expect("its span");
                    self.removed.remove(&listed.id);
                    self.listed.insert(listed.id, (line, at));
                    spans[at].listed = Some(listed);
                }
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::params::{MAINNET, RANGE, TESTNET};
    use ed25519_dalek::SigningKey;

    // The testnet as it ran before its 2026-11-15 restart (rules 1, then 2 from 1,065): what these tests were written for.
    const NET: Net = Net { rules: &[(1, 0), (2, 1_065)], ..TESTNET };
    const FULL: u64 = 1_000;

    struct Held(Vec<(Key, u64)>);

    impl Weights for Held {
        fn weight(&self, key: &Key) -> u64 {
            self.0.iter().find(|(k, _)| k == key).map_or(0, |(_, w)| *w)
        }
        fn total(&self) -> u128 {
            self.0.iter().map(|(_, w)| *w as u128).sum()
        }
    }

    fn secret(who: u8) -> SigningKey {
        SigningKey::from_bytes(&[who; 32])
    }

    fn key(who: u8) -> Key {
        secret(who).verifying_key().to_bytes()
    }

    /// Arcades 1 to 4 hold 10, 20, 30 and 40; arcade 9 holds nothing.
    fn held() -> Held {
        Held((1..=4).map(|who| (key(who), who as u64 * 10)).collect())
    }

    /// `who`'s entry for ranges `from..=to` of `chain`; `root` tells entries apart.
    pub(crate) fn entry_on(net: &Net, who: &SigningKey, chain: &str, from: u64, to: u64, bytes: u64, root: u8) -> CatalogEntry {
        let mut e = CatalogEntry {
            chain: chain.into(),
            family: segment::FAMILY_BLOCKS,
            first: from * RANGE,
            last: (to + 1) * RANGE - 1,
            bytes,
            manifest: [root; 32],
            root: [root; 32],
            poster: who.verifying_key().to_bytes(),
            sig: [0; 64],
        };
        e.sig = block::sign(who, &e.message(net));
        e
    }

    pub(crate) fn attest_on(net: &Net, who: &SigningKey, segment: Hash) -> Attest {
        let mut a = Attest { segment, attester: who.verifying_key().to_bytes(), sig: [0; 64] };
        a.sig = block::sign(who, &a.message(net));
        a
    }

    /// One range holds this many bytes when it is just full.
    fn just_full(ranges: u64) -> u64 {
        ranges * RANGE * segment::ROW + FULL
    }

    fn entry(who: u8, from: u64, to: u64, root: u8) -> CatalogEntry {
        entry_on(&NET, &secret(who), "doge", from, to, just_full(to - from + 1), root)
    }

    fn attest(who: u8, segment: Hash) -> Attest {
        attest_on(&NET, &secret(who), segment)
    }

    fn refused(c: &mut Catalog, item: Item) -> BlockError {
        let before = c.clone();
        let e = c.apply(&[item], 7, &held()).unwrap_err();
        assert_eq!(*c, before);
        e
    }

    #[test]
    fn an_entry_is_confirmed_by_more_than_half_the_weight() {
        let mut c = Catalog::new(NET, FULL);
        let empty = c.clone();
        let e = entry(1, 0, 0, 1);
        let id = e.segment(&NET);

        // Offered by 10 of 100: it waits.
        let u1 = c.apply(&[Item::CatalogEntry(e.clone())], 5, &held()).unwrap();
        assert_eq!(c.waiting(&id).unwrap().behind, vec![key(1)]);
        assert_eq!((c.get(&id), c.next("doge", 0)), (None, 0));
        let offered = c.clone();

        // 10 + 40 is exactly half: not enough. With 20 more it is.
        let u2 = c.apply(&[Item::Attest(attest(4, id))], 6, &held()).unwrap();
        assert!(c.get(&id).is_none());
        let half = c.clone();
        let u3 = c.apply(&[Item::Attest(attest(2, id))], 7, &held()).unwrap();
        assert_eq!(c.get(&id), Some(&Listed { id, entry: e.clone(), height: 7, light: false, canon: false }));
        assert!(c.waiting(&id).is_none());
        assert_eq!(c.next("doge", 0), RANGE);
        assert_eq!(c.spans("doge", 0).map(|(first, last, l)| (first, last, l.is_some())).collect::<Vec<_>>(), vec![(0, RANGE - 1, true)]);
        assert_eq!(c.totals(), (1, e.bytes));
        // Another chain's row is its own.
        assert_eq!(c.next("pep", 0), 0);

        // Block by block, back to nothing.
        c.undo(u3);
        assert_eq!(c, half);
        c.undo(u2);
        assert_eq!(c, offered);
        c.undo(u1);
        assert_eq!(c, empty);

        // All in one block is the same as one by one; a holder of more than half needs nobody.
        let u = c.apply(&[Item::CatalogEntry(e.clone()), Item::Attest(attest(4, id)), Item::Attest(attest(2, id))], 7, &held()).unwrap();
        assert!(c.get(&id).is_some());
        c.undo(u);
        assert_eq!(c, empty);
        let alone = Held(vec![(key(1), 51), (key(2), 49)]);
        c.apply(&[Item::CatalogEntry(e)], 5, &alone).unwrap();
        assert!(c.get(&id).is_some());
    }

    #[test]
    fn from_rules_version_3_a_tenth_lists_blocks_with_a_challenge_window() {
        const NET3: Net = Net { rules: &[(1, 0), (2, 1), (3, 2)], ..TESTNET };
        let mut c = Catalog::new(NET3, FULL);
        let e = entry_on(&NET3, &secret(1), "doge", 0, 0, just_full(1), 1);
        let id = e.segment(&NET3);
        // 10 of 100 is a tenth, not more: it waits. Arcade 2's 20 more make 30: listed, light.
        c.apply(&[Item::CatalogEntry(e.clone())], 5, &held()).unwrap();
        assert!(c.get(&id).is_none());
        c.apply(&[Item::Attest(attest_on(&NET3, &secret(2), id))], 6, &held()).unwrap();
        let l = c.get(&id).unwrap();
        assert!(l.light && l.height == 6);
        assert!(!l.settled(6) && !l.settled(6 + CHALLENGE_WINDOW - 1) && l.settled(6 + CHALLENGE_WINDOW));
        // Before rules version 3 (height 1 here) the same weight isn't enough.
        let mut old = Catalog::new(NET3, FULL);
        old.apply(&[Item::CatalogEntry(e.clone()), Item::Attest(attest_on(&NET3, &secret(2), id))], 1, &held()).unwrap();
        assert!(old.get(&id).is_none());
        // An index family still needs more than half.
        let mut ix = entry_on(&NET3, &secret(1), "doge", 0, 0, just_full(1), 2);
        ix.family = segment::FAMILY_ORD;
        ix.sig = block::sign(&secret(1), &ix.message(&NET3));
        let ix_id = ix.segment(&NET3);
        let mut c2 = Catalog::new(NET3, FULL);
        c2.apply(&[Item::CatalogEntry(ix), Item::Attest(attest_on(&NET3, &secret(2), ix_id))], 6, &held()).unwrap();
        assert!(c2.get(&ix_id).is_none());
        // A tenth lists it at once, so later attestations find nothing waiting; a poster with more than half lists it
        // with no window.
        assert!(c.apply(&[Item::Attest(attest_on(&NET3, &secret(4), id))], 7, &held()).is_err());
        let mut c3 = Catalog::new(NET3, FULL);
        c3.apply(&[Item::CatalogEntry(e)], 6, &Held(vec![(key(1), 51), (key(2), 49)])).unwrap();
        assert!(c3.get(&id).is_some_and(|l| !l.light && l.settled(6)));
    }

    #[test]
    fn from_rules_version_4_a_tenth_lists_index_segments_too() {
        const NET4: Net = Net { rules: &[(3, 0), (4, 10)], ..TESTNET };
        let index = |who: u8, root: u8| {
            let mut e = entry_on(&NET4, &secret(who), "doge", 0, 0, just_full(1), root);
            e.family = segment::FAMILY_ORD;
            e.sig = block::sign(&secret(who), &e.message(&NET4));
            e
        };
        let tenth = Held(vec![(key(1), 10), (key(2), 90)]);
        let over = Held(vec![(key(1), 11), (key(2), 89)]);
        let e = index(1, 1);
        let id = e.segment(&NET4);
        // From version 4 (height 10): a tenth isn't enough, just over a tenth lists it, in its challenge window.
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(e.clone())], 10, &tenth).unwrap();
        assert!(c.get(&id).is_none() && c.waiting(&id).is_some());
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(e.clone())], 10, &over).unwrap();
        let l = c.get(&id).unwrap();
        assert!(l.light && !l.settled(10 + CHALLENGE_WINDOW - 1) && l.settled(10 + CHALLENGE_WINDOW));
        // Before it (height 9) an index family still needs more than half: 49 of 100 waits, 51 lists it, no window.
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(e.clone())], 9, &over).unwrap();
        assert!(c.get(&id).is_none());
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(e.clone())], 9, &Held(vec![(key(1), 49), (key(2), 51)])).unwrap();
        assert!(c.get(&id).is_none());
        c.apply(&[Item::CatalogEntry(index(2, 2))], 9, &Held(vec![(key(1), 49), (key(2), 51)])).unwrap();
        assert!(c.get(&index(2, 2).segment(&NET4)).is_some_and(|l| !l.light));
        // Blocks keep what version 3 gave them: more than a tenth, with the window; a tenth waits.
        let b = entry_on(&NET4, &secret(1), "doge", 0, 0, just_full(1), 3);
        let bid = b.segment(&NET4);
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(b.clone())], 10, &tenth).unwrap();
        assert!(c.get(&bid).is_none());
        c.apply(&[Item::Attest(attest_on(&NET4, &secret(2), bid))], 11, &tenth).unwrap();
        assert!(c.get(&bid).is_some_and(|l| !l.light), "everybody behind it: more than half");
        let mut c = Catalog::new(NET4, FULL);
        c.apply(&[Item::CatalogEntry(b)], 10, &over).unwrap();
        assert!(c.get(&bid).is_some_and(|l| l.light));
        // Which families a tenth lists, by version; mainnet runs version 4 from block 0, so a tenth lists them all there.
        for f in segment::FAMILIES.iter().copied() {
            let raw = f == segment::FAMILY_BLOCKS || f == segment::FAMILY_COINS;
            assert_eq!(light_family(&NET4, f, 9), raw);
            assert!(light_family(&NET4, f, 10));
            assert!((0..1_000_000).step_by(997).all(|h| light_family(&MAINNET, f, h)));
        }
    }

    #[test]
    fn packed_ord_segments_are_listed_from_rules_version_9_only() {
        const NET8: Net = Net { rules: &[(3, 0), (4, 1), (8, 5)], ..TESTNET };
        const NET9: Net = Net { rules: &[(3, 0), (4, 1), (8, 5), (9, 10)], ..TESTNET };
        let h = arcade_chain::params::ord_packs_from("doge").unwrap() as u64;
        let ord = |net: &Net, chain: &str, range: u64| {
            let mut e = entry_on(net, &secret(1), chain, range, range, just_full(1), 1);
            e.family = segment::FAMILY_ORD;
            e.sig = block::sign(&secret(1), &e.message(net));
            e
        };
        let packed = || no("catalog entry: packed ord rows are listed from rules version 9");
        let offer = |net: Net, e: &CatalogEntry, at: u64| Catalog::new(net, FULL).apply(&[Item::CatalogEntry(e.clone())], at, &held());
        // Dogecoin's ord from the pack height: refused below version 9, taken from it.
        let first_packed = h / RANGE;
        assert_eq!(offer(NET8, &ord(&NET8, "doge", first_packed), 9), Err(packed()));
        assert_eq!(offer(NET9, &ord(&NET9, "doge", first_packed), 9), Err(packed()));
        // From it, and below the pack height or on a chain without packs, this rule refuses nothing (a lone entry this
        // far up is still refused as not the chain's next segment; that rule is the catalog's own).
        assert_ne!(offer(NET9, &ord(&NET9, "doge", first_packed), 10), Err(packed()));
        assert_ne!(offer(NET8, &ord(&NET8, "doge", first_packed - 1), 9), Err(packed()));
        assert_ne!(offer(NET8, &ord(&NET8, "pep", first_packed), 9), Err(packed()));
        assert!(offer(NET8, &ord(&NET8, "doge", 0), 9).is_ok(), "the first segment below it is taken as before");
        // A release before this one knows version 8 at most: it stops at version 9's first block. (This one knows 10,
        // arc roots.)
        assert!(params::RULES_KNOWN >= 9);
    }

    /// On the testnet's own schedule (second review of #91: the rule had no height anywhere, so arcades with it
    /// refused blocks older ones took): the catalog refuses Dogecoin ord rows from the pack height up to block
    /// 12,999 and takes them from 13,000; rows that end below the pack height are taken at any height, as before.
    #[test]
    fn the_testnet_lists_packed_ord_segments_from_block_13_000() {
        let v9 = params::RULES_V9_HEIGHT;
        assert_eq!(v9, 13_000);
        let h = arcade_chain::params::ord_packs_from("doge").unwrap() as u64;
        let last_plain = h / RANGE - 1;
        // Dogecoin's ord rows from block 0 to the end of range `to`, as one entry: the chain's next segment, so
        // nothing but the pack rule can refuse it.
        let ord = |to: u64| {
            let mut e = entry_on(&TESTNET, &secret(1), "doge", 0, to, just_full(to + 1), 1);
            e.family = segment::FAMILY_ORD;
            e.sig = block::sign(&secret(1), &e.message(&TESTNET));
            e
        };
        let packed = || no("catalog entry: packed ord rows are listed from rules version 9");
        let offer = |e: &CatalogEntry, at: u64| Catalog::new(TESTNET, FULL).apply(&[Item::CatalogEntry(e.clone())], at, &held()).map(|_| ());
        let reaching = ord(last_plain + 1);
        assert_eq!(reaching.last, h + RANGE - 1);
        for at in [params::RULES_V7_HEIGHT, 12_500, v9 - 1] {
            assert_eq!(offer(&reaching, at), Err(packed()), "at block {at}");
        }
        for at in [v9, v9 + 1, 1_000_000] {
            assert_eq!(offer(&reaching, at), Ok(()), "at block {at}");
        }
        // Ending below the pack height: taken on either side of 13,000.
        let below = ord(last_plain);
        assert_eq!(below.last, h - 1);
        for at in [params::RULES_V7_HEIGHT, v9 - 1, v9, v9 + 1] {
            assert_eq!(offer(&below, at), Ok(()), "at block {at}");
        }
        // A chain without packs (Kotia has no ord index), and another family of Dogecoin's, are not this rule's business
        // at any height.
        let mut pep = entry_on(&TESTNET, &secret(1), "kot", 0, last_plain + 1, just_full(last_plain + 2), 1);
        pep.family = segment::FAMILY_ORD;
        pep.sig = block::sign(&secret(1), &pep.message(&TESTNET));
        let blocks = entry_on(&TESTNET, &secret(1), "doge", 0, last_plain + 1, just_full(last_plain + 2), 1);
        for at in [v9 - 1, v9] {
            assert_eq!(offer(&pep, at), Ok(()));
            assert_eq!(offer(&blocks, at), Ok(()));
        }
        // Mainnet runs version 9 from block 0 (with the testnet's other versions): it lists packed ord rows at every height.
        let mut main = entry_on(&MAINNET, &secret(1), "doge", 0, last_plain + 1, just_full(last_plain + 2), 1);
        main.family = segment::FAMILY_ORD;
        main.sig = block::sign(&secret(1), &main.message(&MAINNET));
        for at in [1, v9, params::MAINNET_V8_HEIGHT, params::MAINNET_V8_HEIGHT + 1_000_000] {
            assert_eq!(Catalog::new(MAINNET, FULL).apply(&[Item::CatalogEntry(main.clone())], at, &held()).map(|_| ()), Ok(()), "mainnet at block {at}");
        }
    }

    /// `who`'s ord entry for ranges `0..=to` of `chain`.
    fn ord_entry(net: &Net, who: u8, chain: &str, to: u64, root: u8) -> CatalogEntry {
        let mut e = entry_on(net, &secret(who), chain, 0, to, (to + 1) * RANGE * (segment::ROW + segment::least_unit(segment::FAMILY_ORD)) + FULL, root);
        e.family = segment::FAMILY_ORD;
        e.sig = block::sign(&secret(who), &e.message(net));
        e
    }

    /// Releases that don't know rules version 12 take an ord entry of any chain but
    /// Dogecoin's at every testnet height, so this one must too, or a block with one splits the chain by release. Only
    /// what this arcade offers and attests itself waits for block 25,000.
    #[test]
    fn an_ord_entry_older_releases_take_is_taken_below_rules_version_12_too() {
        let v12 = params::RULES_V12_HEIGHT;
        assert_eq!(v12, 25_000);
        let offer = |net: Net, e: &CatalogEntry, at: u64| Catalog::new(net, FULL).apply(&[Item::CatalogEntry(e.clone())], at, &held()).map(|_| ());
        for chain in ["ltc", "btc", "jkc", "ltctest", "pep", "dgb", "dgbtest", "flop", "wjk"] {
            let h = arcade_chain::params::ord_packs_from(chain).unwrap_or_else(|| panic!("{chain} has packs")) as u64;
            assert_eq!(h % RANGE, 0, "{chain}: a whole segment either way");
            assert_eq!(arcade_chain::params::ord_packs_rules(chain), 12, "{chain}");
            let reaching = ord_entry(&TESTNET, 1, chain, h / RANGE, 1);
            let below = ord_entry(&TESTNET, 1, chain, h / RANGE - 1, 1);
            for at in [params::RULES_V9_HEIGHT, params::RULES_V11_HEIGHT, v12 - 1, v12, v12 + 1, 1_000_000] {
                assert_eq!(offer(TESTNET, &reaching, at), Ok(()), "{chain} at block {at}");
                assert_eq!(offer(TESTNET, &below, at), Ok(()), "{chain} below its pack height at block {at}");
                // What this arcade offers itself: packed rows from version 12 only.
                assert_eq!(segment::ord_rows_wait(&TESTNET, chain, segment::FAMILY_ORD, reaching.last, at), at < v12, "{chain} at block {at}");
                assert!(!segment::ord_rows_wait(&TESTNET, chain, segment::FAMILY_ORD, below.last, at));
                assert!(!segment::ord_rows_wait(&TESTNET, chain, segment::FAMILY_BLOCKS, reaching.last, at));
            }
        }
        // Dogecoin's packs came with version 9 and stay with it: refused below it, as in every release.
        assert_eq!(arcade_chain::params::ord_packs_rules("doge"), 9);
        let doge = ord_entry(&TESTNET, 1, "doge", arcade_chain::params::ord_packs_from("doge").unwrap() as u64 / RANGE, 1);
        assert_eq!(offer(TESTNET, &doge, params::RULES_V9_HEIGHT - 1), Err(no("catalog entry: packed ord rows are listed from rules version 9")));
        assert_eq!(offer(TESTNET, &doge, params::RULES_V9_HEIGHT), Ok(()));
        // Mainnet has no version 12: nothing is refused that older releases take, and this arcade offers none.
        let main = ord_entry(&MAINNET, 1, "ltc", arcade_chain::params::ord_packs_from("ltc").unwrap() as u64 / RANGE, 1);
        assert_eq!(offer(MAINNET, &main, 1), Ok(()));
        assert!(segment::ord_rows_wait(&MAINNET, "ltc", segment::FAMILY_ORD, main.last, u64::MAX));
    }

    /// Weights with every segment held by one replica that isn't its poster's.
    struct HeldAll(Held);

    impl Weights for HeldAll {
        fn weight(&self, key: &Key) -> u64 {
            self.0.weight(key)
        }
        fn total(&self) -> u128 {
            self.0.total()
        }
        fn holders(&self, _: &Hash) -> u64 {
            1
        }
    }

    /// An ord listing from before its chain's packed rows were listed gives way from rules version 12 on to an entry of
    /// its heights offered since, held or not; one that only waited can't be confirmed any more. Taking the blocks back
    /// brings every state back.
    #[test]
    fn from_rules_version_12_ord_rows_from_before_packs_give_way() {
        let (net, v12) = (TESTNET, params::RULES_V12_HEIGHT);
        let w = HeldAll(held());
        let to = arcade_chain::params::ord_packs_from("ltc").unwrap() as u64 / RANGE;
        let old = ord_entry(&net, 3, "ltc", to, 1);
        let old_id = old.segment(&net);
        let new = ord_entry(&net, 2, "ltc", to, 2);
        let new_id = new.segment(&net);

        // Listed below version 12 (30 of 100 behind it): nothing takes its place there.
        let mut c = Catalog::new(net, FULL);
        c.apply(&[Item::CatalogEntry(old.clone())], v12 - 2, &w).unwrap();
        assert!(c.get(&old_id).is_some());
        assert!(!c.may_supersede(&old_id, v12 - 1, &w));
        assert_eq!(c.clone().apply(&[Item::CatalogEntry(new.clone())], v12 - 1, &w), Err(no("catalog entry: not the next segment of its chain")));
        // From version 12 an entry of the same heights does, though someone holds the old one.
        assert!(c.may_supersede(&old_id, v12, &w));
        let before = c.clone();
        let u = c.apply(&[Item::CatalogEntry(new.clone())], v12, &w).unwrap();
        assert_eq!(u.superseded(), vec![old_id]);
        assert_eq!((c.superseded_by(&old_id), c.get(&new_id).map(|l| l.height)), (Some(new_id), Some(v12)));
        assert_eq!(c.next("ltc", segment::FAMILY_ORD), (to + 1) * RANGE);
        // A listing made from version 12 on stays.
        assert!(!c.may_supersede(&new_id, v12 + 1, &w));
        c.undo(u);
        assert_eq!(c, before);
        // Dogecoin's rows are packed from rules version 9: a listing from before it isn't touched, by any version.
        let early = TESTNET.rules.iter().find(|r| r.0 == 9).unwrap().1 - 1;
        let doge = ord_entry(&net, 3, "doge", arcade_chain::params::ord_packs_from("doge").unwrap() as u64 / RANGE, 1);
        assert!(segment::ord_rows_wait(&net, "doge", segment::FAMILY_ORD, doge.last, early));
        assert!([early + 1, v12 - 1, v12].iter().all(|h| !before_packs(&net, &doge, early, *h)));
        assert!(before_packs(&net, &old, early, v12));
        // One that ends below the pack height stays as well, and so does another family's.
        let below = ord_entry(&net, 3, "ltc", to - 1, 1);
        let blocks = entry_on(&net, &secret(3), "ltc", 0, to, just_full(to + 1), 1);
        let mut c = Catalog::new(net, FULL);
        c.apply(&[Item::CatalogEntry(below.clone()), Item::CatalogEntry(blocks.clone())], v12 - 2, &w).unwrap();
        assert!(!c.may_supersede(&below.segment(&net), v12, &w) && !c.may_supersede(&blocks.segment(&net), v12, &w));

        // One that only waits (10 of 100): from version 12 attestations don't confirm it, and its backers may stand
        // behind another entry.
        let waits = ord_entry(&net, 1, "ltc", to, 1);
        let mut c = Catalog::new(net, FULL);
        c.apply(&[Item::CatalogEntry(waits)], v12 - 1, &w).unwrap();
        let before = c.clone();
        let u = c.apply(&[Item::Attest(attest_on(&net, &secret(4), old_id))], v12, &w).unwrap();
        assert!(c.get(&old_id).is_none() && c.waiting(&old_id).is_some());
        let u2 = c.apply(&[Item::CatalogEntry(ord_entry(&net, 4, "ltc", to, 2))], v12 + 1, &w).unwrap();
        assert!(c.get(&new_id).is_some() && c.waiting(&old_id).is_none());
        c.undo(u2);
        c.undo(u);
        assert_eq!(c, before);

        // The right packed rows offered early by someone don't keep them out: offered again, they start afresh, with
        // none of the keys behind them from before.
        let mut c = Catalog::new(net, FULL);
        c.apply(&[Item::CatalogEntry(ord_entry(&net, 1, "ltc", to, 2))], v12 - 1, &w).unwrap();
        let before = c.clone();
        assert_eq!(c.clone().apply(&[Item::CatalogEntry(new.clone())], v12 - 1, &w), Err(no("catalog entry: offered already")));
        let u = c.apply(&[Item::CatalogEntry(new.clone())], v12, &w).unwrap();
        assert_eq!(c.get(&new_id).map(|l| l.entry.poster), Some(key(2)));
        c.undo(u);
        assert_eq!(c, before);
        let few = HeldAll(Held(vec![(key(1), 60), (key(2), 5), (key(3), 35)]));
        let mut c = Catalog::new(net, FULL);
        c.apply(&[Item::CatalogEntry(ord_entry(&net, 2, "ltc", to, 2))], v12 - 1, &few).unwrap();
        let before = c.clone();
        let u = c.apply(&[Item::CatalogEntry(new.clone())], v12, &few).unwrap();
        assert_eq!(c.waiting(&new_id).map(|x| (x.behind.clone(), x.at.clone())), Some((vec![key(2)], vec![v12])), "5 of 100: it waits, afresh");
        assert_eq!(c.clone().apply(&[Item::CatalogEntry(new)], v12 + 1, &few), Err(no("catalog entry: offered already")));
        c.undo(u);
        assert_eq!(c, before);
    }

    #[test]
    fn the_dogefeed_family_is_taken_from_rules_version_4_only() {
        const NET4: Net = Net { rules: &[(3, 0), (4, 10)], ..TESTNET };
        let of = |net: &Net, family: u8| {
            let mut e = entry_on(net, &secret(1), "doge", 0, 0, just_full(1), 1);
            e.family = family;
            e.sig = block::sign(&secret(1), &e.message(net));
            e
        };
        let unknown = || no("catalog entry: no such family");
        let offer = |c: &mut Catalog, e: &CatalogEntry, h: u64| {
            let before = c.clone();
            let r = c.apply(&[Item::CatalogEntry(e.clone())], h, &held());
            if r.is_err() {
                assert_eq!(*c, before);
            }
            r
        };
        // Below version 4: refused as an unknown family is (13 is one). Mainnet runs version 4 from block 0: taken.
        let d = of(&NET4, segment::FAMILY_DOGEFEED);
        assert_eq!(offer(&mut Catalog::new(NET4, FULL), &d, 9), Err(unknown()));
        assert_eq!(offer(&mut Catalog::new(NET4, FULL), &of(&NET4, 13), 9), Err(unknown()));
        assert_ne!(offer(&mut Catalog::new(MAINNET, FULL), &of(&MAINNET, segment::FAMILY_DOGEFEED), 500_000), Err(unknown()));
        assert!(Catalog::new(NET4, FULL).list_at_genesis(&[d.clone()]).is_err(), "nor in block 0's list");
        // From version 4: taken as any family; an unknown family and collections (11, kept, not listed) still aren't.
        let mut c = Catalog::new(NET4, FULL);
        offer(&mut c, &d, 10).unwrap();
        assert!(c.waiting(&d.segment(&NET4)).is_some() || c.get(&d.segment(&NET4)).is_some());
        assert_eq!(offer(&mut Catalog::new(NET4, FULL), &of(&NET4, 13), 10), Err(unknown()));
        assert_eq!(offer(&mut Catalog::new(NET4, FULL), &of(&NET4, segment::FAMILY_COLLECTIONS), 10), Err(unknown()));
        // The families before version 4 are taken at every height, as before.
        for f in [0u8, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10] {
            assert!((0..20).all(|h| segment::family_at(&NET4, f, h)) && segment::family_at(&MAINNET, f, 0), "family {f}");
        }
        assert!(!segment::family_at(&NET4, segment::FAMILY_DOGEFEED, 9) && segment::family_at(&NET4, segment::FAMILY_DOGEFEED, 10));
    }

    #[test]
    fn the_winner_drops_its_rivals_and_the_next_span_opens() {
        let mut c = Catalog::new(NET, FULL);
        let (right, wrong, longer) = (entry(1, 0, 0, 1), entry(2, 0, 0, 2), entry(3, 0, 1, 3));
        let ids = [right.segment(&NET), wrong.segment(&NET), longer.segment(&NET)];
        // Three entries for the heights from 0: two roots, and one that takes two ranges.
        c.apply(&[Item::CatalogEntry(right.clone()), Item::CatalogEntry(wrong), Item::CatalogEntry(longer)], 5, &held()).unwrap();
        assert_eq!(c.all_waiting().count(), 3);
        // The second range can't be offered before the first is settled.
        assert_eq!(refused(&mut c, Item::CatalogEntry(entry(4, 1, 1, 4))), no("catalog entry: not the next segment of its chain"));
        let before = c.clone();
        // 4 joins 1: 50 of 100, not enough. A key stands behind one entry for a first height.
        c.apply(&[Item::Attest(attest(4, ids[0]))], 6, &held()).unwrap();
        assert_eq!(refused(&mut c, Item::Attest(attest(4, ids[1]))), no("attestation: its signer stands behind an entry for these heights already"));
        assert_eq!(refused(&mut c, Item::Attest(attest(4, ids[0]))), no("attestation: its signer stands behind an entry for these heights already"));
        assert_eq!(refused(&mut c, Item::Attest(attest(2, ids[0]))), no("attestation: its signer stands behind an entry for these heights already"));
        assert_eq!(refused(&mut c, Item::CatalogEntry(entry(1, 0, 0, 9))), no("catalog entry: its poster stands behind another for these heights"));
        c.undo(Undo(vec![Op::Attested(ids[0])]));
        assert_eq!(c, before);

        // 3 and 4 hold 70: 4's attestation to 3's entry confirms it, and the others are gone.
        let u = c.apply(&[Item::Attest(attest(4, ids[2]))], 6, &held()).unwrap();
        assert_eq!(c.get(&ids[2]).unwrap().entry.last, 2 * RANGE - 1);
        assert_eq!(c.all_waiting().count(), 0);
        assert_eq!(c.next("doge", 0), 2 * RANGE);
        assert_eq!(refused(&mut c, Item::Attest(attest(4, ids[0]))), no("attestation: no such entry waits"));
        assert_eq!(refused(&mut c, Item::CatalogEntry(right)), no("catalog entry: not the next segment of its chain"));
        // Everybody is free again for the next span.
        c.apply(&[Item::CatalogEntry(entry(1, 2, 2, 5)), Item::CatalogEntry(entry(2, 2, 2, 6))], 8, &held()).unwrap();
        assert_eq!(c.all_waiting().count(), 2);
        // Taking the confirming block back brings the three back as they were.
        let mut back = Catalog::new(NET, FULL);
        back.apply(&[Item::CatalogEntry(entry(1, 0, 0, 1)), Item::CatalogEntry(entry(2, 0, 0, 2)), Item::CatalogEntry(entry(3, 0, 1, 3))], 5, &held()).unwrap();
        let mut again = back.clone();
        let u2 = again.apply(&[Item::Attest(attest(4, ids[2]))], 6, &held()).unwrap();
        assert_eq!(u, u2);
        again.undo(u2);
        assert_eq!(again, back);
    }

    #[test]
    fn what_an_entry_must_be() {
        let mut c = Catalog::new(NET, FULL);
        let good = entry(1, 0, 0, 1);
        let resigned = |change: &dyn Fn(&mut CatalogEntry)| {
            let mut e = good.clone();
            change(&mut e);
            e.sig = block::sign(&secret(1), &e.message(&NET));
            Item::CatalogEntry(e)
        };
        assert_eq!(refused(&mut c, resigned(&|e| e.chain = "mine".into())), no("catalog entry: not a listed chain"));
        assert_eq!(refused(&mut c, resigned(&|e| e.family = 11)), no("catalog entry: no such family"));
        for change in [(|e| e.first = 1) as fn(&mut CatalogEntry), |e| e.last -= 1, |e| e.last = u64::MAX, |e| (e.first, e.last) = (RANGE, RANGE - 1)] {
            assert_eq!(refused(&mut c, resigned(&change)), no("catalog entry: not whole ranges"));
        }
        assert_eq!(refused(&mut c, resigned(&|e| e.bytes -= 1)), no("catalog entry: not a full segment"));
        assert_eq!(refused(&mut c, resigned(&|e| e.bytes = 0)), no("catalog entry: not a full segment"));
        // A second range with only one range's bytes isn't full either.
        assert_eq!(refused(&mut c, resigned(&|e| e.last += RANGE)), no("catalog entry: not a full segment"));
        assert_eq!(refused(&mut c, Item::CatalogEntry(entry(1, 1, 1, 1))), no("catalog entry: not the next segment of its chain"));
        assert_eq!(refused(&mut c, Item::CatalogEntry(entry(9, 0, 0, 1))), no("catalog entry: its poster has no draw weight"));
        // Signed for the other network, by another key, or changed after signing.
        assert_eq!(refused(&mut c, Item::CatalogEntry(entry_on(&MAINNET, &secret(1), "doge", 0, 0, just_full(1), 1))), BlockError::BadSignature("catalog entry"));
        let mut stolen = good.clone();
        stolen.poster = key(2);
        assert_eq!(refused(&mut c, Item::CatalogEntry(stolen)), BlockError::BadSignature("catalog entry"));
        let mut pointer = good.clone();
        pointer.manifest[0] ^= 1;
        assert_eq!(refused(&mut c, Item::CatalogEntry(pointer)), BlockError::BadSignature("catalog entry"));

        // The good one waits; the same segment can't be offered again, by anyone.
        c.apply(&[Item::CatalogEntry(good.clone())], 5, &held()).unwrap();
        assert_eq!(refused(&mut c, Item::CatalogEntry(good.clone())), no("catalog entry: offered already"));
        let mut copy = good.clone();
        copy.poster = key(2);
        copy.sig = block::sign(&secret(2), &copy.message(&NET));
        assert_eq!(refused(&mut c, Item::CatalogEntry(copy)), no("catalog entry: offered already"));

        // Attestations: for an entry that waits, signed, by a key with weight.
        let id = good.segment(&NET);
        assert_eq!(refused(&mut c, Item::Attest(attest(2, [7; 32]))), no("attestation: no such entry waits"));
        assert_eq!(refused(&mut c, Item::Attest(attest(9, id))), no("attestation: its signer has no draw weight"));
        assert_eq!(refused(&mut c, Item::Attest(attest_on(&MAINNET, &secret(2), id))), BlockError::BadSignature("attestation"));
        let mut other = attest(2, id);
        other.attester = key(3);
        assert_eq!(refused(&mut c, Item::Attest(other)), BlockError::BadSignature("attestation"));

        // One bad item and the whole block's items are as if never seen.
        let before = c.clone();
        assert!(c.apply(&[Item::Attest(attest(2, id)), Item::Attest(attest(4, id)), Item::CatalogEntry(entry(9, 1, 1, 2))], 6, &held()).is_err());
        assert_eq!(c, before);
    }

    #[test]
    fn a_removed_entry_leaves_its_span_open() {
        let mut c = Catalog::new(NET, FULL);
        let w = Held(vec![(key(1), 60), (key(2), 40)]);
        // Three segments: ranges 0, 1 to 2, and 3.
        let entries = [entry(1, 0, 0, 1), entry(1, 1, 2, 2), entry(1, 3, 3, 3)];
        let ids: Vec<Hash> = entries.iter().map(|e| e.segment(&NET)).collect();
        for e in &entries {
            c.apply(&[Item::CatalogEntry(e.clone())], 5, &w).unwrap();
        }
        assert_eq!(c.totals().0, 3);
        let whole = c.clone();

        // The middle one is proved wrong.
        let mut u = Undo::default();
        assert!(c.remove(&ids[1], &mut u));
        assert!(!c.remove(&ids[1], &mut u));
        assert!(!c.remove(&[9; 32], &mut u));
        assert!(c.get(&ids[1]).is_none() && c.was_removed(&ids[1]));
        assert!(c.get(&ids[0]).is_some() && c.get(&ids[2]).is_some());
        assert_eq!(c.spans("doge", 0).map(|(first, _, l)| (first / RANGE, l.is_some())).collect::<Vec<_>>(), vec![(0, true), (1, false), (3, true)]);
        assert_eq!(c.next("doge", 0), 4 * RANGE);
        let holed = c.clone();

        // It is never taken again. Its span takes another root for the same heights only.
        let again = |c: &mut Catalog, e: CatalogEntry| c.apply(&[Item::CatalogEntry(e)], 9, &w).map(|_| ());
        assert_eq!(again(&mut c, entries[1].clone()), Err(no("catalog entry: proved wrong before")));
        assert_eq!(again(&mut c, entry(1, 1, 1, 4)), Err(no("catalog entry: not the next segment of its chain")));
        assert_eq!(again(&mut c, entry(1, 1, 3, 4)), Err(no("catalog entry: not the next segment of its chain")));
        assert_eq!(again(&mut c, entry(1, 2, 2, 4)), Err(no("catalog entry: not the next segment of its chain")));
        assert_eq!(c, holed);
        // 2 offers the right one (it waits), and the row goes on at its end meanwhile.
        let right = entry(2, 1, 2, 5);
        let u2 = c.apply(&[Item::CatalogEntry(right.clone()), Item::CatalogEntry(entry(1, 4, 4, 6))], 9, &w).unwrap();
        assert_eq!(c.next("doge", 0), 5 * RANGE);
        let u3 = c.apply(&[Item::Attest(attest(1, right.segment(&NET)))], 10, &w).unwrap();
        assert_eq!(c.get(&right.segment(&NET)).unwrap().height, 10);
        assert_eq!(c.spans("doge", 0).filter(|(_, _, l)| l.is_some()).count(), 4);
        assert_eq!(c.spans("doge", 0).map(|(first, _, _)| first / RANGE).collect::<Vec<_>>(), vec![0, 1, 3, 4]);

        // And all of it back.
        c.undo(u3);
        c.undo(u2);
        assert_eq!(c, holed);
        c.undo(u);
        assert_eq!(c, whole);
    }

    #[test]
    fn a_shibacoin_segment_is_listed_from_rules_version_4_on_the_testnet() {
        const NET4: Net = Net { rules: &[(1, 0), (2, 1), (3, 2), (4, 100)], ..TESTNET };
        let e = entry_on(&NET4, &secret(1), "shic", 0, 0, just_full(1), 1);
        let offer = |c: &mut Catalog, height: u64| c.apply(&[Item::CatalogEntry(e.clone())], height, &held()).map(|_| ());
        // Below the version 4 height Shibacoin isn't listed: the entry is refused and changes nothing.
        let mut c = Catalog::new(NET4, FULL);
        assert_eq!(offer(&mut c, 99), Err(no("catalog entry: not a listed chain")));
        assert_eq!(c, Catalog::new(NET4, FULL));
        // From it, the same entry is taken.
        offer(&mut c, 100).unwrap();
        let id = e.segment(&NET4);
        assert!(c.waiting(&id).is_some() || c.get(&id).is_some());
        // Mainnet never lists it, whatever the height.
        let main = Net { rules: &[(2, 0), (4, 100)], ..MAINNET };
        let mut m = Catalog::new(main, FULL);
        let e = entry_on(&main, &secret(1), "shic", 0, 0, just_full(1), 1);
        assert_eq!(m.apply(&[Item::CatalogEntry(e)], 100, &held()).map(|_| ()), Err(no("catalog entry: not a listed chain")));
    }

    /// Weights with the registered replicas of some segments (the registry's count; 0 for any other).
    struct HeldWith(Held, Vec<(Hash, u64)>);

    impl Weights for HeldWith {
        fn weight(&self, key: &Key) -> u64 {
            self.0.weight(key)
        }
        fn total(&self) -> u128 {
            self.0.total()
        }
        fn holders(&self, segment: &Hash) -> u64 {
            self.1.iter().find(|(s, _)| s == segment).map_or(0, |x| x.1)
        }
    }

    const NET10: Net = Net { rules: &[(3, 0), (4, 1), (10, 100)], ..TESTNET };

    /// Rules version 10 (docs/ARC-ROOTS.md, the tester's 94 Dogecoin segments): a raw-form listing of a merge-mined
    /// chain's blocks that no one holds is superseded by an entry of its heights in canonical form; one that is held,
    /// one of another chain, and anything before version 10 stay as they are.
    #[test]
    fn from_rules_version_10_a_raw_merge_mined_listing_no_one_holds_is_superseded_by_its_canonical_form() {
        let held_by = |n: u64, seg: Hash| HeldWith(Held(vec![(key(1), 60), (key(2), 40)]), vec![(seg, n)]);
        let on = |chain: &str, who: u8, root: u8, bytes: u64| Item::CatalogEntry(entry_on(&NET10, &secret(who), chain, 0, 0, bytes, root));
        // Segments of 1 MB of blocks here: a range's canonical form is at least its 10,000 headers (800 kB).
        const BIG: u64 = 1_000_000;
        let just_full = |ranges: u64| ranges * RANGE * segment::ROW + BIG;
        let mut c = Catalog::new(NET10, BIG);
        let raw = entry_on(&NET10, &secret(1), "doge", 0, 0, just_full(1), 1);
        let raw_id = raw.segment(&NET10);
        c.apply(&[Item::CatalogEntry(raw.clone())], 50, &held_by(0, raw_id)).unwrap();
        assert!(!c.get(&raw_id).unwrap().canon);
        let listed = c.clone();
        // Its canonical form holds fewer bytes (no AuxPoW): under the size floor of a new span, but over the least an
        // entry replacing a listing must hold (the table and a header per block).
        let canon_bytes = just_full(1) - 100;
        let not_next = Err(no("catalog entry: not the next segment of its chain"));
        // Before version 10, nothing takes a listed span, held or not (an entry under the floor is refused for that,
        // as it always was); nor from it while the listing is held.
        assert_eq!(c.apply(&[on("doge", 2, 2, canon_bytes)], 99, &held_by(0, raw_id)).map(|_| ()), Err(no("catalog entry: not a full segment")));
        assert_eq!(c.apply(&[on("doge", 2, 2, just_full(1))], 99, &held_by(0, raw_id)).map(|_| ()), not_next);
        assert_eq!(c.apply(&[on("doge", 2, 2, canon_bytes)], 100, &held_by(1, raw_id)).map(|_| ()), not_next);
        assert_eq!(c, listed);
        // From it, with no holder: 2's 40 is more than a tenth (blocks): the canonical entry takes the span.
        let new = entry_on(&NET10, &secret(2), "doge", 0, 0, canon_bytes, 2);
        let new_id = new.segment(&NET10);
        let u = c.apply(&[Item::CatalogEntry(new.clone())], 100, &held_by(0, raw_id)).unwrap();
        assert_eq!(u.superseded(), vec![raw_id]);
        let l = c.get(&new_id).unwrap();
        assert!(l.canon && l.light && l.height == 100);
        assert!(c.get(&raw_id).is_none() && !c.was_removed(&raw_id));
        assert!(canon_bytes > RANGE * (segment::ROW + 80));
        assert_eq!(c.superseded_by(&raw_id), Some(new_id));
        assert_eq!(c.spans("doge", 0).map(|(f, l, x)| (f, l, x.map(|x| x.id))).collect::<Vec<_>>(), vec![(0, RANGE - 1, Some(new_id))]);
        assert_eq!((c.next("doge", 0), c.totals()), (RANGE, (1, canon_bytes)));
        // The old one is never offered again; a canonical listing isn't superseded by another canonical one.
        assert_eq!(c.apply(&[Item::CatalogEntry(raw)], 101, &held_by(0, new_id)).map(|_| ()), Err(no("catalog entry: listed already")));
        assert_eq!(c.apply(&[on("doge", 1, 3, canon_bytes)], 101, &held_by(0, new_id)).map(|_| ()), not_next);
        // Taken back: as it was.
        c.undo(u);
        assert_eq!(c, listed);

        // Another chain (not merge-mined): its raw roots are its roots; nothing supersedes them.
        let mut c = Catalog::new(NET10, BIG);
        let ltc = entry_on(&NET10, &secret(1), "ltc", 0, 0, just_full(1), 1);
        c.apply(&[Item::CatalogEntry(ltc.clone())], 50, &held_by(0, ltc.segment(&NET10))).unwrap();
        assert!(!c.get(&ltc.segment(&NET10)).unwrap().canon);
        assert_eq!(c.apply(&[on("ltc", 2, 2, canon_bytes)], 100, &held_by(0, ltc.segment(&NET10))).map(|_| ()), not_next);
        // And a new ltc entry from version 10 is not canonical.
        let next = entry_on(&NET10, &secret(1), "ltc", 1, 1, just_full(1), 3);
        c.apply(&[Item::CatalogEntry(next.clone())], 100, &held_by(0, [0; 32])).unwrap();
        assert!(!c.get(&next.segment(&NET10)).unwrap().canon);
    }

    /// An entry that would replace a listing (rules version 10) still has a size floor: the table and the least unit
    /// per height (a header per block, a byte per index record). Under it, it is refused: one claiming 1 byte, or
    /// only its table, could never be taken out by a fraud proof or a reveal demand.
    #[test]
    fn from_rules_version_10_a_replacement_under_its_size_floor_is_refused() {
        let held_by = |seg: Hash| HeldWith(Held(vec![(key(1), 60), (key(2), 40)]), vec![(seg, 0)]);
        let table = RANGE * segment::ROW;
        let floor = Err(no("catalog entry: not a full segment"));
        // A raw Dogecoin listing no one holds, superseded by its canonical form.
        let mut c = Catalog::new(NET10, FULL);
        let raw = entry_on(&NET10, &secret(1), "doge", 0, 0, just_full(1), 1);
        let raw_id = raw.segment(&NET10);
        c.apply(&[Item::CatalogEntry(raw)], 50, &held_by(raw_id)).unwrap();
        let listed = c.clone();
        let canon = |bytes: u64| Item::CatalogEntry(entry_on(&NET10, &secret(2), "doge", 0, 0, bytes, 2));
        for bytes in [1, table, table + 80 * RANGE - 1] {
            assert_eq!(c.apply(&[canon(bytes)], 100, &held_by(raw_id)).map(|_| ()), floor);
            assert_eq!(c, listed);
        }
        let u = c.apply(&[canon(table + 80 * RANGE)], 100, &held_by(raw_id)).unwrap();
        assert_eq!(u.superseded(), vec![raw_id]);

        // An orphaned index listing (family 2): the table and a byte per height.
        const NETC: Net = Net { rules: &[(3, 0), (4, 1), (10, 100)], audit_period: 100, orphan_periods: 4, ..TESTNET };
        let w = |seg: Hash| Unheld(Held(vec![(key(1), 50), (key(2), 25), (key(3), 25)]), vec![(seg, Some(0))]);
        let index = |who: u8, bytes: u64, root: u8| CatalogEntry { family: 2, ..entry_on(&NETC, &secret(who), "ltc", 0, 0, bytes, root) };
        let signed = |mut e: CatalogEntry, who: u8| {
            e.sig = block::sign(&secret(who), &e.message(&NETC));
            e
        };
        let mut c = Catalog::new(NETC, FULL);
        let old = signed(index(1, just_full(1), 1), 1);
        let old_id = old.segment(&NETC);
        c.apply(&[Item::CatalogEntry(old)], 50, &w(old_id)).unwrap();
        for bytes in [1, table, table + RANGE - 1] {
            let e = signed(index(2, bytes, 2), 2);
            assert_eq!(c.apply(&[Item::CatalogEntry(e)], 450, &w(old_id)).map(|_| ()), floor);
        }
        let new = signed(index(2, table + RANGE, 2), 2);
        let new_id = new.segment(&NETC);
        c.apply(&[Item::CatalogEntry(new), Item::Attest(attest_on(&NETC, &secret(3), new_id))], 450, &w(old_id)).unwrap();
        assert_eq!(c.superseded_by(&old_id), Some(new_id));
    }

    /// A raw-form entry of a merge-mined chain's blocks offered before rules version 10 can't be confirmed from it (it
    /// would be judged in the wrong form), and doesn't hold its keys: they offer and attest the canonical one.
    #[test]
    fn from_rules_version_10_a_raw_merge_mined_candidate_is_never_confirmed() {
        let w = Held(vec![(key(1), 5), (key(2), 5), (key(3), 90)]);
        let mut c = Catalog::new(NET10, FULL);
        let raw = entry_on(&NET10, &secret(1), "doge", 0, 0, just_full(1), 1);
        let raw_id = raw.segment(&NET10);
        c.apply(&[Item::CatalogEntry(raw)], 99, &w).unwrap();
        assert!(c.waiting(&raw_id).is_some_and(|x| !x.canon));
        // 3's 90 behind it from block 100: still waiting.
        c.apply(&[Item::Attest(attest_on(&NET10, &secret(3), raw_id))], 100, &w).unwrap();
        assert!(c.get(&raw_id).is_none() && c.waiting(&raw_id).is_some());
        // Its poster offers the canonical one, 3 attests it: listed, canonical; the raw one dropped with it.
        let canon = entry_on(&NET10, &secret(1), "doge", 0, 0, just_full(1), 2);
        let id = canon.segment(&NET10);
        c.apply(&[Item::CatalogEntry(canon), Item::Attest(attest_on(&NET10, &secret(3), id))], 101, &w).unwrap();
        assert!(c.get(&id).is_some_and(|l| l.canon && !l.light));
        assert!(c.waiting(&raw_id).is_none());
        // Before version 10 the same raw entry is confirmed as ever, not canonical.
        let mut old = Catalog::new(NET10, FULL);
        let raw = entry_on(&NET10, &secret(1), "doge", 0, 0, just_full(1), 1);
        old.apply(&[Item::CatalogEntry(raw), Item::Attest(attest_on(&NET10, &secret(3), raw_id))], 99, &w).unwrap();
        assert!(old.get(&raw_id).is_some_and(|l| !l.canon));
    }

    /// Weights with the registry's view of who holds what: for each segment, since when no one but its poster has
    /// held it (None: someone does). Every segment counts as held (so only the orphan rule applies).
    struct Unheld(Held, Vec<(Hash, Option<u64>)>);

    impl Weights for Unheld {
        fn weight(&self, key: &Key) -> u64 {
            self.0.weight(key)
        }
        fn total(&self) -> u128 {
            self.0.total()
        }
        fn unheld_from(&self, segment: &Hash, _poster: &Key) -> Option<u64> {
            self.1.iter().find(|(s, _)| s == segment).and_then(|x| x.1)
        }
    }

    /// Rules version 10, orphan listings (docs/ARC-ROOTS.md): a listing no one but its poster has held for
    /// `orphan_periods` audit periods is replaced by another entry of its heights only with two or more recent backers
    /// whose weight passes the rule; not with one, not while (or once) a holder is there, not before the window is
    /// over, not with backing older than an audit period, and not before version 10. Any chain: Litecoin here.
    #[test]
    fn from_rules_version_10_an_orphan_listing_is_replaced_by_two_recent_backers() {
        const NETC: Net = Net { rules: &[(3, 0), (4, 1), (10, 100)], audit_period: 100, orphan_periods: 4, ..TESTNET };
        let w3 = |unheld: Option<u64>, seg: Hash| Unheld(Held(vec![(key(1), 50), (key(2), 25), (key(3), 25), (key(4), 25)]), vec![(seg, unheld)]);
        // A header per block over the table: what a replacement holds at least (FULL is smaller here).
        let ltc = |who: u8, root: u8| entry_on(&NETC, &secret(who), "ltc", 0, 0, just_full(1) + 80 * RANGE, root);
        let mut c = Catalog::new(NETC, FULL);
        let old = ltc(1, 1);
        let old_id = old.segment(&NETC);
        // Listed at 50 by key 1 (50 of 125: over a tenth), never held by anyone else.
        c.apply(&[Item::CatalogEntry(old.clone())], 50, &w3(Some(0), old_id)).unwrap();
        assert!(c.get(&old_id).is_some());
        let listed = c.clone();
        let new = ltc(2, 2);
        let new_id = new.segment(&NETC);
        let not_next = Err(no("catalog entry: not the next segment of its chain"));
        let offer = |c: &mut Catalog, h: u64, w: &Unheld| c.apply(&[Item::CatalogEntry(new.clone())], h, w).map(|_| ());
        // The window: 4 periods of 100 from its listing (50): 450. Not before; not while someone else holds it.
        assert_eq!(offer(&mut c, 449, &w3(Some(0), old_id)), not_next);
        assert_eq!(offer(&mut c, 500, &w3(None, old_id)), not_next);
        // A holder that went at 300: the window runs from there (700).
        assert_eq!(offer(&mut c, 699, &w3(Some(300), old_id)), not_next);
        assert_eq!(c, listed);
        // At 450: offered by key 2 alone, 25 of 125 (over a tenth): one backer isn't enough.
        let u1 = c.apply(&[Item::CatalogEntry(new.clone())], 450, &w3(Some(0), old_id)).unwrap();
        assert!(c.get(&new_id).is_none() && c.waiting(&new_id).is_some_and(|x| x.at == vec![450]));
        // A holder came meanwhile: key 3's attestation doesn't confirm it.
        let held_again = c.clone();
        c.apply(&[Item::Attest(attest_on(&NETC, &secret(3), new_id))], 460, &w3(None, old_id)).unwrap();
        assert!(c.get(&new_id).is_none() && c.get(&old_id).is_some());
        c = held_again;
        // Still orphaned: key 3's attestation makes two recent backers (50 of 125): the old listing is replaced.
        let u2 = c.apply(&[Item::Attest(attest_on(&NETC, &secret(3), new_id))], 460, &w3(Some(0), old_id)).unwrap();
        assert_eq!(u2.superseded(), vec![old_id]);
        assert_eq!(c.superseded_by(&old_id), Some(new_id));
        assert!(c.get(&old_id).is_none() && c.get(&new_id).is_some_and(|l| l.height == 460 && !l.canon));
        assert_eq!(c.spans("ltc", 0).map(|(f, l, x)| (f, l, x.map(|x| x.id))).collect::<Vec<_>>(), vec![(0, RANGE - 1, Some(new_id))]);
        c.undo(u2);
        c.undo(u1);
        assert_eq!(c, listed);

        // Backing older than an audit period doesn't count: key 2 at 450, key 3 at 551 (since 451) is one recent
        // backer; key 4 at 552 makes two.
        c.apply(&[Item::CatalogEntry(new.clone())], 450, &w3(Some(0), old_id)).unwrap();
        c.apply(&[Item::Attest(attest_on(&NETC, &secret(3), new_id))], 551, &w3(Some(0), old_id)).unwrap();
        assert!(c.get(&new_id).is_none());
        c.apply(&[Item::Attest(attest_on(&NETC, &secret(4), new_id))], 552, &w3(Some(0), old_id)).unwrap();
        assert!(c.get(&new_id).is_some() && c.get(&old_id).is_none());

        // The poster alone can't keep it: its own entry for those heights is one more candidate, and two others list theirs.
        let mut c = listed.clone();
        let rival = ltc(1, 9);
        c.apply(&[Item::CatalogEntry(rival.clone())], 450, &w3(Some(0), old_id)).unwrap();
        c.apply(&[Item::CatalogEntry(new.clone()), Item::Attest(attest_on(&NETC, &secret(3), new_id))], 451, &w3(Some(0), old_id)).unwrap();
        assert!(c.get(&new_id).is_some() && c.waiting(&rival.segment(&NETC)).is_none());

        // Before version 10 nothing replaces a listing, however long no one has held it.
        const NET9: Net = Net { rules: &[(3, 0), (4, 1), (10, 100_000)], ..NETC };
        let mut c = Catalog::new(NET9, FULL);
        let old = entry_on(&NET9, &secret(1), "ltc", 0, 0, just_full(1), 1);
        let old_id = old.segment(&NET9);
        c.apply(&[Item::CatalogEntry(old)], 50, &w3(Some(0), old_id)).unwrap();
        let new = entry_on(&NET9, &secret(2), "ltc", 0, 0, just_full(1), 2);
        assert_eq!(c.apply(&[Item::CatalogEntry(new)], 99_999, &w3(Some(0), old_id)).map(|_| ()), not_next);
    }
}
