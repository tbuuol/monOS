//! NFTs (user 2026-12-25, as OmniLite): the tokens of a property of kind 4, numbered 1, 2, 3 .. in it. One is minted per
//! transaction; they are sent one by one or as a range without a gap. Each has three texts of at most 255 bytes that are
//! only stored, never read: grant (set when minted, for ever), issuer (whoever owns the property), holder (whoever
//! holds the NFT).
//!
//! Who holds what stands as ranges, split and joined as OmniLite does it (nftdb.cpp MoveNonFungibleTokens), so that
//! sending a range costs a few rows however long it is.
//!
//! Keys: `n ticker start` a range {"e": last id, "o": holder, "at": "" free, "o<id>" in an offer, "a<id>" reserved};
//! `m holder ticker start` the holder's ranges; `t ticker id` the texts of one NFT.

use crate::cmd::id_hex;
use crate::rules::{holds_ip_of, no, Ctx, Out};
use crate::store::{key, R, St};
use crate::wire::Addr;
use serde_json::{json, Value};

/// The property kind of NFTs
pub const KIND: u64 = 4;
/// The most bytes of a text (as OmniLite's string fields)
pub const TEXT_MAX: usize = 255;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Range {
    pub s: u64,
    pub e: u64,
    pub o: String,
    pub at: String,
}

fn range_key(tic: &str, s: u64) -> Vec<u8> {
    key(b'n', &[tic.as_bytes(), &s.to_be_bytes()])
}

pub fn text_key(tic: &str, id: u64) -> Vec<u8> {
    key(b't', &[tic.as_bytes(), &id.to_be_bytes()])
}

pub fn holder_key(addr: &str, tic: &str, s: u64) -> Vec<u8> {
    key(b'm', &[addr.as_bytes(), tic.as_bytes(), &s.to_be_bytes()])
}

/// A range from its row
pub fn range_of(k: &[u8], v: &[u8]) -> Option<Range> {
    let s = u64::from_be_bytes(k.get(k.len().checked_sub(8)?..)?.try_into().ok()?);
    let v: Value = serde_json::from_slice(v).ok()?;
    Some(Range { s, e: v["e"].as_u64()?, o: v["o"].as_str()?.to_string(), at: v["at"].as_str()?.to_string() })
}

/// The bounds of the keys that may hold the range with `id`: the last one is it, if it reaches that far
pub fn bounds(tic: &str, id: u64) -> (Vec<u8>, Vec<u8>) {
    (range_key(tic, 0), range_key(tic, id))
}

fn at(st: &St, tic: &str, id: u64) -> R<Option<Range>> {
    let (lo, hi) = bounds(tic, id);
    Ok(st.last_in(&lo, &hi)?.and_then(|(k, v)| range_of(&k, &v)).filter(|r| r.s <= id && id <= r.e))
}

fn put(st: &mut St, tic: &str, r: &Range) -> R<()> {
    st.jput(&range_key(tic, r.s), &json!({"e": r.e, "o": r.o, "at": r.at}))?;
    st.put(&holder_key(&r.o, tic, r.s), &[])
}

fn del(st: &mut St, tic: &str, r: &Range) -> R<()> {
    st.del(&range_key(tic, r.s))?;
    st.del(&holder_key(&r.o, tic, r.s))
}

/// A range that is in no other, joined with its neighbours of the same holder and state
fn add(st: &mut St, tic: &str, mut r: Range) -> R<()> {
    let same = |a: &Range, b: &Range| a.o == b.o && a.at == b.at;
    if r.s > 1 {
        if let Some(l) = at(st, tic, r.s - 1)?.filter(|l| same(l, &r)) {
            del(st, tic, &l)?;
            r.s = l.s;
        }
    }
    if let Some(n) = r.e.checked_add(1) {
        if let Some(x) = at(st, tic, n)?.filter(|x| same(x, &r)) {
            del(st, tic, &x)?;
            r.e = x.e;
        }
    }
    put(st, tic, &r)
}

/// Whether `holder` holds every NFT from `s` to `e` in state `state`: one unbroken range has them all
pub fn holds(st: &St, tic: &str, s: u64, e: u64, holder: &str, state: &str) -> R<bool> {
    if s == 0 || s > e {
        return Ok(false);
    }
    Ok(at(st, tic, s)?.is_some_and(|r| r.e >= e && r.o == holder && r.at == state))
}

/// `s`..=`e` (inside one range) goes to `holder` in state `state`
pub fn give(st: &mut St, tic: &str, s: u64, e: u64, holder: &str, state: &str) -> R<()> {
    let r = at(st, tic, s)?.filter(|r| s >= 1 && s <= e && r.e >= e).ok_or_else(|| format!("moonbrix: {tic} #{s}-{e} is not one range"))?;
    del(st, tic, &r)?;
    if r.s < s {
        put(st, tic, &Range { e: s - 1, ..r.clone() })?;
    }
    if r.e > e {
        put(st, tic, &Range { s: e + 1, ..r })?;
    }
    add(st, tic, Range { s, e, o: holder.into(), at: state.into() })
}

/// The property `ticker` if its tokens are NFTs: (ticker in capitals, its record)
fn property(st: &St, ticker: &str) -> R<Result<(String, Value), String>> {
    let tic = ticker.to_ascii_uppercase();
    let Some(p) = st.jget(&key(b'R', &[tic.as_bytes()]))? else { return Ok(Err("no such property".into())) };
    if p["kind"].as_u64() != Some(KIND) {
        return Ok(Err("the property has no NFTs".into()));
    }
    Ok(Ok((tic, p)))
}

/// 28: one NFT, the next id, to the sender
pub fn mint(st: &mut St, c: &Ctx, ticker: &str, grant: &str) -> Out {
    let (tic, mut p) = match property(st, ticker)? { Ok(x) => x, Err(why) => return Ok(Err(why)) };
    if !holds_ip_of(st, &p, &c.sender)? {
        return Ok(no("only the owner of the property mints"));
    }
    if grant.len() > TEXT_MAX {
        return Ok(no("grant data: at most 255 bytes"));
    }
    let Some(id) = p["supply"].as_u64().unwrap_or(0).checked_add(1) else { return Ok(no("no id left")) };
    p["supply"] = json!(id);
    st.jput(&key(b'R', &[tic.as_bytes()]), &p)?;
    st.jput(&text_key(&tic, id), &json!({"grant": grant, "issuer": "", "holder": "", "h": c.h, "txid": id_hex(&c.txid)}))?;
    add(st, &tic, Range { s: id, e: id, o: c.sender.clone(), at: String::new() })?;
    c.note(json!({"ticker": tic, "id": id}));
    Ok(Ok(()))
}

/// 29: `from`..=`last` to an address. One of them missing (or on the DEX): nothing moves.
pub fn send(st: &mut St, c: &Ctx, ticker: &str, from: u64, last: u64, to: &Addr) -> Out {
    let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
    let (tic, _) = match property(st, ticker)? { Ok(x) => x, Err(why) => return Ok(Err(why)) };
    if !holds(st, &tic, from, last, &c.sender, "")? {
        return Ok(no("the sender does not hold all of these NFTs free"));
    }
    give(st, &tic, from, last, &to, "")?;
    Ok(Ok(()))
}

/// 30: the issuer (field 1) or holder (field 2) text of one NFT
pub fn data(st: &mut St, c: &Ctx, ticker: &str, id: u64, field: u8, text: &str) -> Out {
    let (tic, p) = match property(st, ticker)? { Ok(x) => x, Err(why) => return Ok(Err(why)) };
    let k = text_key(&tic, id);
    let Some(mut v) = st.jget(&k)? else { return Ok(no("no such NFT")) };
    if text.len() > TEXT_MAX {
        return Ok(no("NFT data: at most 255 bytes"));
    }
    match field {
        1 => {
            if !holds_ip_of(st, &p, &c.sender)? {
                return Ok(no("only the owner of the property sets issuer data"));
            }
            v["issuer"] = json!(text);
        }
        2 => {
            if !holds(st, &tic, id, id, &c.sender, "")? {
                return Ok(no("only who holds the NFT free sets holder data"));
            }
            v["holder"] = json!(text);
        }
        _ => return Ok(no("NFT data field is 1 (issuer) or 2 (holder)")),
    }
    st.jput(&k, &v)?;
    Ok(Ok(()))
}
