//! Packs: a coin's move recorded once, not once per inscription on it (scriptSig ord: Doginals,
//! Pepinals and the other "wonky ord" chains).
//!
//! Some coins carry millions of inscriptions (on Dogecoin, the change output of one address carries
//! about 3.3 million). Before packs, every move of such a coin rewrote three rows per
//! inscription (its `ord.v1.at` place, its old `ord.v1.loc` row gone, its new one added): about
//! 9.9 million rows and 995 MB of journal for one move, sealed by every arcade.
//!
//! Sats move in order: a transaction lines its inputs' units up one after another and hands them to
//! its outputs in that order. So inscriptions that sit together on a coin, at fixed distances from
//! each other, stay at those distances for as long as they land in one output. A pack is such a
//! group: each member at a fixed relative offset (`rel`) from the pack's base. When the pack's span
//! lands inside one output, only the pack's place changes: one row, whatever it holds.
//!
//! Tables (in the ord family's journal, beside the others; C = chain number):
//!   ord.v1.pack     C|pack id         -> txid 32 | vout u32 | base i64 | lo u64 | hi u64 | count u64
//!   ord.v1.member   C|pack id|rel u64|iid -> ()
//!   ord.v1.at       C|iid             -> b'P' | pack id | rel u64, for a member (45 bytes; a loose one's
//!                                        place is 44 bytes, as before)
//!   ord.v1.loc      C|txid|vout|[`ANCHOR_OFF`]|pack id -> (), one row for each pack a coin carries
//!
//! A member's place is (the pack's txid, vout, base + rel). Every member's `rel` is between `lo` and
//! `hi`; the member rows are exactly the pack's members (one that leaves loses its row).
//!
//! The anchor row in `ord.v1.loc` keeps everything that asks "does this coin carry inscriptions"
//! as it was: the bulk build's live coins, [`crate::ord::carries`], wallets keeping inscribed coins
//! apart. No inscription can be at [`ANCHOR_OFF`] (a coin holds less than 2^63 units).
//!
//! A spend of a coin carrying a pack:
//! - the whole `lo..=hi` span lands in one output: the pack row is rewritten and the anchor moves
//!   (journal line `P <pack> <txid>:<vout>:<base> <lo> <hi>`);
//! - otherwise the members are read: the output that gets the most of them keeps the pack (its
//!   `lo`/`hi` narrow to theirs), and every other member leaves it and is placed as a loose
//!   inscription, exactly as before packs (including going to the fee).
//!
//! A pack forms when at least [`PACK_MIN`] loose inscriptions that were carried (not born) in a
//! transaction land in one of its outputs: the pack id is that output's (txid, vout) in iid form,
//! its base the lowest of their offsets (journal line `F <pack> <txid>:<vout>:<base> <count>`).
//! Their move is journaled as any move is (an `M` line each); after it they are members.
//!
//! Riders (names, maps, tokens) see a pack's members only while they are loose. That loses nothing:
//! the only rider that reads moves (tokens: a DRC-20 transfer inscription's first move after its
//! reveal) acts on the first move only, and a member has always moved at least once (packs form
//! from carried inscriptions, never from births). An inscription that leaves a pack is a loose move
//! again and goes to the riders as before.
//!
//! Packs are consensus: they change the rows (and so the journals and sealed segments) from the
//! height they start at. [`PACKS_FROM`] lists those heights; a chain that isn't listed keeps the
//! old per-inscription rows.

use arcade_chain::params::ChainParams;
use arcade_chain::Hash256;
use arcade_store::key::{be_u32, be_u64};
use arcade_store::KeyBuf;

pub const PACK: &str = "ord.v1.pack";
pub const MEMBER: &str = "ord.v1.member";

/// The offset of a pack's anchor row in `ord.v1.loc`.
pub const ANCHOR_OFF: u64 = u64::MAX;

/// Carried inscriptions landing together in one output that form a pack.
pub const PACK_MIN: usize = 1_000;

/// CONSENSUS: the height (of that chain) each chain's ord index records packs from, by chain key.
/// A chain that isn't listed keeps per-inscription rows. Rows below a chain's height are unchanged,
/// so segments sealed below it stay valid. An arcade that indexed past it with an older release
/// still answers right (its loose rows form packs on their next move), but its journal from that
/// height to its upgrade differs from a fresh build's, so its ord segments there won't match the
/// listed ones until it rebuilds its ord index from that height.
///
/// Dogecoin from 5,780,000: the first 10,000-block ord segment where the change coin of
/// `DDz1H7AcqPgmKzFEP3pBHW5b1GWuWEoAAP` (about 3.3 million inscriptions, about 995 MB of journal a
/// move) makes ranges seal at 31 to 250+ GB (contributor's measurement, December 2026). A whole
/// segment is either all per-inscription or all packed.
///
/// (monOS: a list of its own, as it was before ARCADE rules version 12. That version's list packs every chain, for the
/// catalog of sealed segments; monOS seals none, and its own index would change form in the middle.)
pub const PACKS_FROM: &[(&str, u32)] = &[("doge", 5_780_000)];

/// The `ord.v1.state` row that says this index recorded packs from the chain's height (its value: that height,
/// u32 BE). It is written by the block at that height, so an index an older release carried past the height
/// (per-inscription rows there) has none: [`crate::ord::packed_rows_ok`] tells, and such an arcade seals no ord
/// segment from the height until it rebuilds its ord index from there (review of #91, point 5).
pub const MARKER: &[u8] = b"packs";

/// The height chain `p`'s ord index records packs from, if scheduled.
pub fn packs_from(p: &ChainParams) -> Option<u32> {
    PACKS_FROM.iter().find(|(k, _)| *k == p.key).map(|(_, h)| *h)
}

/// A pack's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pack {
    pub txid: Hash256,
    pub vout: u32,
    /// A member's offset in the coin is `base + rel` (base may be below 0 once `lo` has narrowed).
    pub base: i64,
    pub lo: u64,
    pub hi: u64,
    pub count: u64,
}

impl Pack {
    pub fn encode(&self) -> Vec<u8> {
        let mut v = Vec::with_capacity(68);
        v.extend_from_slice(&self.txid.0);
        v.extend_from_slice(&self.vout.to_be_bytes());
        v.extend_from_slice(&self.base.to_be_bytes());
        v.extend_from_slice(&self.lo.to_be_bytes());
        v.extend_from_slice(&self.hi.to_be_bytes());
        v.extend_from_slice(&self.count.to_be_bytes());
        v
    }

    pub fn decode(v: &[u8]) -> Option<Pack> {
        if v.len() != 68 {
            return None;
        }
        Some(Pack {
            txid: Hash256(v[..32].try_into().ok()?),
            vout: be_u32(v, 32),
            base: be_u64(v, 36) as i64,
            lo: be_u64(v, 44),
            hi: be_u64(v, 52),
            count: be_u64(v, 60),
        })
    }

    /// A member's offset in the pack's coin.
    pub fn offset(&self, rel: u64) -> u64 {
        (self.base as i128 + rel as i128).max(0) as u64
    }
}

pub fn pack_key(c: u16, id: &[u8; 36]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(id).done()
}

pub fn member_prefix(c: u16, id: &[u8; 36]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(id).done()
}

pub fn member_key(c: u16, id: &[u8; 36], rel: u64, iid: &[u8; 36]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(id).u64(rel).bytes(iid).done()
}

/// (rel, iid) of a member row's key.
pub fn member_of(key: &[u8]) -> Option<(u64, [u8; 36])> {
    let n = key.len();
    if n != 2 + 36 + 8 + 36 {
        return None;
    }
    Some((be_u64(key, 38), key[46..].try_into().ok()?))
}

/// A member's `ord.v1.at` value.
pub fn at_packed(id: &[u8; 36], rel: u64) -> Vec<u8> {
    let mut v = Vec::with_capacity(45);
    v.push(b'P');
    v.extend_from_slice(id);
    v.extend_from_slice(&rel.to_be_bytes());
    v
}

/// Where an `ord.v1.at` value says an inscription is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum At {
    Loose { txid: Hash256, vout: u32, off: u64 },
    Packed { id: [u8; 36], rel: u64 },
}

pub fn parse_at(v: &[u8]) -> Option<At> {
    match v.len() {
        44 => Some(At::Loose { txid: Hash256(v[..32].try_into().ok()?), vout: be_u32(v, 32), off: be_u64(v, 36) }),
        45 if v[0] == b'P' => Some(At::Packed { id: v[1..37].try_into().ok()?, rel: be_u64(v, 37) }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_round_trip() {
        let p = Pack { txid: Hash256([7; 32]), vout: 3, base: -5, lo: 5, hi: 9_000_000, count: 3_300_000 };
        assert_eq!(Pack::decode(&p.encode()), Some(p.clone()));
        assert_eq!(p.offset(5), 0);
        assert_eq!(p.offset(10), 5);
        let id = [9u8; 36];
        assert_eq!(parse_at(&at_packed(&id, 42)), Some(At::Packed { id, rel: 42 }));
        let mut loose = vec![1u8; 32];
        loose.extend_from_slice(&2u32.to_be_bytes());
        loose.extend_from_slice(&77u64.to_be_bytes());
        assert_eq!(parse_at(&loose), Some(At::Loose { txid: Hash256([1; 32]), vout: 2, off: 77 }));
        let iid = [4u8; 36];
        assert_eq!(member_of(&member_key(1, &id, 42, &iid)), Some((42, iid)));
    }

    #[test]
    fn scheduled_on_dogecoin_only() {
        let at = |k: &str| packs_from(arcade_chain::params::by_key(k).expect(k));
        assert_eq!(at("doge"), Some(5_780_000));
        // A whole ord segment (10,000 blocks) is either per-inscription or packed.
        assert_eq!(5_780_000 % 10_000, 0);
        for k in ["pep", "peptest", "dgb", "ltc", "btc", "shic", "wjk", "flop"] {
            assert_eq!(at(k), None, "{k}");
        }
    }
}
