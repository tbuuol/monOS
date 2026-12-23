//! Launches and mints, the same rules on every chain (docs/ARCADENAMES.md "Launches", the kit's PIPELINE.md §2).
//!
//! Pure functions: the .arcade index (crate::arcnames) and the coin chains' ord index call them with what they read,
//! and keep the state in their own undo-logged tables.
//!
//! - A **launch** `{"p":"launch","v":1,"c":<manifest id>,"items":<items table id>,"supply","price","pay",
//!   "per"?,"start"?,"end"?,"slots"?,"sigs"?}` counts when its maker also made the manifest; the first such launch of
//!   a manifest is the one.
//! - A **mint** `{"p":"mint","l":<launch id>}` counts when the block is inside the launch's window, items are left, its
//!   holder is under `per`, and its transaction pays at least `price` to `pay`, not counting the output that holds the
//!   mint. With `slots` it must also spend one of the launch's slot coins (below).
//! - **Which item.** A mint that counts gets one item picked from those not minted yet, seeded by
//!   sha256(block hash ‖ mint txid), both as stored (internal byte order). Nobody knows which until a block takes it.
//!   The pick is a Fisher-Yates step over a virtual list of the items: position j holds item j until a write says
//!   otherwise, positions below `minted` are taken, so one read and at most one write per mint.
//! - **Slots** (docs/LAUNCH-SLOTS.md): `slots` names a transaction of the maker's; its outputs 0..supply are slot coins.
//!   A mint counts only when it spends one of them, so two mints for one slot are a double spend: one is never mined
//!   and never pays. The maker pre-signs each slot SINGLE|ANYONECANPAY over output 1 paying `pay` the price plus the
//!   slot's value (`sigs` names the item holding those signatures), so anybody can complete it and nobody can change
//!   what the maker gets.
use serde_json::{json, Value};

pub const SUPPLY_MAX: u64 = 1_000_000;
/// A launch with slots makes one slot coin per item, all in one transaction.
pub const SLOTS_MAX: u64 = 2_000;

/// A launch's terms read from its body, or None when it isn't one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terms {
    pub manifest: String,
    pub items: String,
    pub supply: u64,
    pub price: u64,
    pub pay: String,
    pub per: Option<u64>,
    pub start: Option<u64>,
    pub end: Option<u64>,
    /// The slot transaction's txid, as displayed.
    pub slots: Option<String>,
    /// The item holding the slots' signatures.
    pub sigs: Option<String>,
}

fn is_txid(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn terms(v: &Value) -> Option<Terms> {
    if v["p"] != "launch" {
        return None;
    }
    let id = |k: &str| v[k].as_str().map(str::to_lowercase).filter(|s| crate::sites::is_inscription_id(s));
    let slots = match &v["slots"] {
        Value::Null => None,
        s => Some(s.as_str().map(str::to_lowercase).filter(|s| is_txid(s))?),
    };
    let max = if slots.is_some() { SLOTS_MAX } else { SUPPLY_MAX };
    Some(Terms {
        manifest: id("c")?,
        items: id("items")?,
        supply: v["supply"].as_u64().filter(|s| (1..=max).contains(s))?,
        price: v["price"].as_u64()?,
        pay: v["pay"].as_str().filter(|a| !a.is_empty() && a.len() <= 100)?.to_string(),
        per: v["per"].as_u64(),
        start: v["start"].as_u64(),
        end: v["end"].as_u64(),
        sigs: if slots.is_some() { id("sigs") } else { None },
        slots,
    })
}

/// The row an index keeps for a launch that counts (`by` its maker, `h` its block).
pub fn row(t: &Terms, by: &str, h: u32) -> Value {
    json!({"c": t.manifest, "items": t.items, "supply": t.supply, "price": t.price, "pay": t.pay, "per": t.per,
           "start": t.start, "end": t.end, "slots": t.slots, "sigs": t.sigs, "by": by, "h": h, "minted": 0})
}

/// The launch a mint body names.
pub fn mint_of_body(v: &Value) -> Option<String> {
    (v["p"] == "mint").then(|| v["l"].as_str().map(str::to_lowercase)).flatten().filter(|s| crate::sites::is_inscription_id(s))
}

/// Why a mint doesn't count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoCount {
    Closed,
    SoldOut,
    OverPer,
    Underpaid,
    NoSlot,
}

/// Whether a mint at height `h` counts against a launch `row`: `mine` mints its holder has already, `paid` to the
/// launch's `pay`, `slot` whether it spends one of the launch's slots (ignored without slots).
pub fn check(row: &Value, h: u32, mine: u64, paid: u64, slot: bool) -> Result<(), NoCount> {
    let open = row["start"].as_u64().is_none_or(|s| h as u64 >= s) && row["end"].as_u64().is_none_or(|e| h as u64 <= e);
    if !open {
        return Err(NoCount::Closed);
    }
    if left(row) == 0 {
        return Err(NoCount::SoldOut);
    }
    if row["per"].as_u64().is_some_and(|p| mine >= p) {
        return Err(NoCount::OverPer);
    }
    if paid < row["price"].as_u64().unwrap_or(u64::MAX) {
        return Err(NoCount::Underpaid);
    }
    if row["slots"].is_string() && !slot {
        return Err(NoCount::NoSlot);
    }
    Ok(())
}

/// How many are left to mint.
pub fn left(row: &Value) -> u64 {
    row["supply"].as_u64().unwrap_or(0).saturating_sub(row["minted"].as_u64().unwrap_or(0))
}

/// What a mint's transaction pays `pay`: outputs as (index, address, value), not counting output `skip` (the one
/// holding the mint).
pub fn paid<'a>(outputs: impl IntoIterator<Item = (usize, Option<String>, u64)>, skip: Option<usize>, pay: &'a str) -> u64 {
    outputs.into_iter().filter(|(k, a, _)| Some(*k) != skip && a.as_deref() == Some(pay)).map(|(_, _, v)| v).sum()
}

/// sha256(block hash ‖ mint txid).
pub fn seed(block: &[u8; 32], txid: &[u8; 32]) -> [u8; 32] {
    arcade_chain::hash::sha256(&[&block[..], &txid[..]].concat())
}

/// The position the seed picks among `left` items not minted yet (positions `minted`..`supply`).
pub fn position(seed: &[u8; 32], minted: u64, supply: u64) -> u64 {
    let left = supply.saturating_sub(minted).max(1);
    minted + u64::from_be_bytes(seed[..8].try_into().unwrap_or_default()) % left
}

/// Take the item a seed picks: `get(pos)` reads what a position holds when written, `put(pos, item)` writes it. The
/// item number.
pub fn take<E>(seed: &[u8; 32], minted: u64, supply: u64, mut get: impl FnMut(u64) -> Result<Option<u64>, E>, mut put: impl FnMut(u64, u64) -> Result<(), E>) -> Result<u64, E> {
    let j = position(seed, minted, supply);
    let picked = get(j)?.unwrap_or(j);
    if j != minted {
        let first = get(minted)?.unwrap_or(minted);
        put(j, first)?;
    }
    Ok(picked)
}

/// Items not minted yet, at most `most`: positions `minted`.. as `get` reads them.
pub fn not_minted<E>(minted: u64, supply: u64, most: usize, mut get: impl FnMut(u64) -> Result<Option<u64>, E>) -> Result<Vec<u64>, E> {
    (minted..supply).take(most).map(|j| Ok(get(j)?.unwrap_or(j))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn every_item_is_picked_once() {
        let mut m: HashMap<u64, u64> = HashMap::new();
        let supply = 50;
        let mut got: Vec<u64> = (0..supply)
            .map(|i| {
                let s = seed(&[i as u8; 32], &[7; 32]);
                let cell = std::cell::RefCell::new(&mut m);
                take::<()>(&s, i, supply, |j| Ok(cell.borrow().get(&j).copied()), |j, v| {
                    cell.borrow_mut().insert(j, v);
                    Ok(())
                })
                .unwrap()
            })
            .collect();
        assert_ne!(got[..10], (0..10).collect::<Vec<_>>()[..], "not in order");
        got.sort();
        assert_eq!(got, (0..supply).collect::<Vec<_>>());
    }

    #[test]
    fn terms_read_and_slots_cap() {
        let id = format!("{}i0", "ab".repeat(32));
        let v = json!({"p": "launch", "c": id, "items": id, "supply": 3, "price": 5, "pay": "a"});
        assert_eq!(terms(&v).unwrap().supply, 3);
        let mut s = v.clone();
        s["slots"] = json!("cd".repeat(32));
        s["supply"] = json!(SLOTS_MAX + 1);
        assert!(terms(&s).is_none());
        s["slots"] = json!("nope");
        assert!(terms(&s).is_none(), "a slots field that doesn't read refuses the launch");
        let r = row(&terms(&v).unwrap(), "a", 1);
        assert_eq!(check(&r, 1, 0, 5, false), Ok(()));
        assert_eq!(check(&r, 1, 0, 4, false), Err(NoCount::Underpaid));
    }
}
