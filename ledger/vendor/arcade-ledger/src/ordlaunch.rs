//! Launches and mints on the coin chains (testnets only: peptest, dgbtest, ltctest, dogetest): ord inscriptions with
//! the same JSON as on the ARCADE chain, under the same rules (crate::launchpad).
//!
//! Read, not indexed: a read replays the chain's launch and mint inscriptions in inscription-number order (the ord
//! index tags each one's JSON "p" as `proto`, so the rest are skipped cheaply). A scriptSig inscription gets its number
//! when its last reveal is in a block, so the order is the chain's own and a reorg needs nothing special; the caller
//! keeps one per tip, read by one thread at a time (arcaded's arcnamesvc::book).
//!
//! **Chain data alone, or no book.** Every launch and mint needs transactions read here (its reveals, and for a launch
//! the coin its first reveal spends). When one isn't kept by this arcade the read fails with an error that says so:
//! before, the entry was dropped in silence, so an arcade missing a transaction counted other mints, gave other item
//! numbers, and nobody could tell (review of PR 115, 2026-12-07).
//!
//! On a coin chain:
//! - **Creator** of an inscription: the address of output 0 of its last reveal transaction (where the inscriber puts
//!   it).
//! - **Maker**: the key that signs its first reveal ([`reveal_key`]): the key in the Doginal lock the reveal spends
//!   (`<key> OP_CHECKSIGVERIFY … OP_TRUE`, a P2SH coin), or in the Taproot leaf (`<key> OP_CHECKSIG` and the envelope).
//!   It is written as that key's Legacy address (a Taproot key as hex). A launch counts when its maker is the
//!   manifest's maker and the manifest was inscribed before it. Not the creator: anybody can inscribe a launch to the
//!   manifest's creator. And not, as from 2026-12-07 until this rule, the address that paid for the commit: anybody
//!   the maker ever paid at a P2SH or Taproot address could use that payment as a "commit" and launch the maker's
//!   collection with themselves as payee, and the maker's own launch didn't count when its commit happened to spend
//!   another of the wallet's address kinds first (review of PR 115).
//! - **Payment**: the mint's last reveal transaction pays at least `price` to `pay` (any address kind, SegWit as bech32) in outputs other than output 0
//!   (the one that holds the mint).
//! - **Holder** for `per`: the mint's creator (an address, and the minter picks it: `per` slows a wallet down, it does
//!   not stop a person). [`Book::mints_by`] is the count a mint is checked against: mints made, not mints held now.
//! - **Which item**: sha256(hash of the block the mint is in ‖ the mint's txid), as on ARCADE.
//! - `slots` is an ARCADE-chain rule for now: a coin-chain launch naming slots doesn't count.
use crate::{address, launchpad, ord};
use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, Tx};
use arcade_chaindb::ChainDb;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};

pub const CHAINS: &[&str] = &["peptest", "dgbtest", "ltctest", "dogetest"];

/// Whether launches are read on `p` (its testnet, and the regtests the tests use).
pub fn runs_on(p: &ChainParams) -> bool {
    CHAINS.contains(&p.key) || p.key.ends_with("regtest")
}

/// One launch or mint inscription as the replay needs it.
pub struct Entry {
    pub id: String,
    pub h: u32,
    pub block: [u8; 32],
    pub body: Value,
    /// Where it was born: its block's height (`h`) and its position there. A launch's manifest must be born before it.
    pub pos: u64,
    pub creator: Option<String>,
    /// A launch's maker: the key that signs its first reveal ([`reveal_key`]); it must be the manifest's.
    pub maker: Option<String>,
    /// The last reveal's outputs: (index, address, value).
    pub outputs: Vec<(usize, Option<String>, u64)>,
    /// The last reveal's txid: one payment counts for one mint, as on ARCADE (the first mint in a transaction).
    pub reveal: String,
}

/// What a replay found.
#[derive(Default)]
pub struct Book {
    /// Launch id -> its row (launchpad::row, with `minted`).
    pub launches: HashMap<String, Value>,
    /// Manifest id -> the launch that counts.
    pub of_manifest: HashMap<String, String>,
    /// Mint id -> (launch, item).
    pub mints: HashMap<String, (String, u64)>,
    /// Launch -> item -> mint id.
    pub items: HashMap<String, BTreeMap<u64, String>>,
    /// Launch -> position -> item (launchpad::take).
    pos: HashMap<String, HashMap<u64, u64>>,
    /// (launch, holder) -> mints.
    per: HashMap<(String, String), u64>,
    /// Reveal transactions whose payment a mint already counted.
    paid_by: std::collections::HashSet<String>,
}

impl Book {
    /// Replay `entries` in chain order; `maker_of(manifest, (h, pos))` answers the maker of a manifest born before
    /// that place in the chain (None: no such manifest then), or an error when it can't be read here: then there is
    /// no book.
    pub fn replay(entries: impl IntoIterator<Item = Entry>, maker_of: &dyn Fn(&str, (u32, u64)) -> Result<Option<String>, String>) -> Result<Book, String> {
        let mut b = Book::default();
        for e in entries {
            if let Some(t) = launchpad::terms(&e.body) {
                let Some(by) = e.maker.as_deref() else { continue };
                if t.slots.is_some() || b.of_manifest.contains_key(&t.manifest) || maker_of(&t.manifest, (e.h, e.pos))?.as_deref() != Some(by) {
                    continue;
                }
                b.of_manifest.insert(t.manifest.clone(), e.id.clone());
                b.launches.insert(e.id.clone(), launchpad::row(&t, by, e.h));
            } else if let Some(lid) = launchpad::mint_of_body(&e.body) {
                let (Some(holder), Some(row)) = (e.creator.clone(), b.launches.get_mut(&lid)) else { continue };
                // Two mints finished in one reveal share its outputs: only the first counts (security review 12-07).
                if b.paid_by.contains(&e.reveal) {
                    continue;
                }
                let mine = b.per.get(&(lid.clone(), holder.clone())).copied().unwrap_or(0);
                let paid = launchpad::paid(e.outputs.iter().cloned(), Some(0), row["pay"].as_str().unwrap_or(""));
                if launchpad::check(row, e.h, mine, paid, false).is_err() {
                    continue;
                }
                let (minted, supply) = (row["minted"].as_u64().unwrap_or(0), row["supply"].as_u64().unwrap_or(0));
                let Ok(txid) = Hash256::from_hex(e.id.split('i').next().unwrap_or("")) else { continue };
                let pos = b.pos.entry(lid.clone()).or_default();
                let cell = std::cell::RefCell::new(pos);
                let n = launchpad::take::<()>(&launchpad::seed(&e.block, &txid.0), minted, supply, |j| Ok(cell.borrow().get(&j).copied()), |j, v| {
                    cell.borrow_mut().insert(j, v);
                    Ok(())
                })
                .unwrap_or(0);
                row["minted"] = json!(minted + 1);
                b.per.insert((lid.clone(), holder), mine + 1);
                b.items.entry(lid.clone()).or_default().insert(n, e.id.clone());
                b.paid_by.insert(e.reveal.clone());
                b.mints.insert(e.id, (lid, n));
            }
        }
        Ok(b)
    }

    /// How many mints of launch `lid` count for `holder` (their creator): what `per` is checked against. Mints the
    /// holder has since sent away still count, so a wallet asks this, never how many it holds now, before it pays
    /// for another (review of PR 115: mint `per`, send one away, mint again: paid, and no item).
    pub fn mints_by(&self, lid: &str, holder: &str) -> u64 {
        self.per.get(&(lid.to_string(), holder.to_string())).copied().unwrap_or(0)
    }

    /// Items of a launch not minted yet, at most `most`.
    pub fn not_minted(&self, lid: &str, most: usize) -> Vec<u64> {
        let Some(row) = self.launches.get(lid) else { return Vec::new() };
        let pos = self.pos.get(lid);
        launchpad::not_minted::<()>(row["minted"].as_u64().unwrap_or(0), row["supply"].as_u64().unwrap_or(0), most, |j| Ok(pos.and_then(|p| p.get(&j).copied()))).unwrap_or_default()
    }
}

fn tx_here(db: &ChainDb, p: &ChainParams, txid: &Hash256, what: &str) -> Result<Tx, String> {
    let raw = db.tx_raw(p, txid).map_err(|e| e.to_string())?.ok_or_else(|| {
        format!("this arcade doesn't keep transaction {} ({what}), so it can't read {}'s launches and mints as every other arcade does: an arcade keeping all of the chain's transactions answers", txid.to_hex(), p.name)
    })?;
    Tx::parse_with(&raw.0, &p.format).map_err(|e| format!("transaction {} doesn't parse: {e}", txid.to_hex()))
}

fn txid_at(row: &Value, last: bool) -> Option<Hash256> {
    let txs = row["txs"].as_array()?;
    Hash256::from_hex(if last { txs.last() } else { txs.first() }?.as_str()?).ok()
}

fn creator(p: &ChainParams, tx: &Tx) -> Option<String> {
    tx.outputs.first().and_then(|o| address::wallet_address_of(&o.script_pubkey, p))
}

fn ord_row(db: &ChainDb, p: &ChainParams, id: &str) -> Option<Value> {
    let iid = ord::resolve(db, p.chain_no, id)?;
    serde_json::from_slice(&db.ord_read(p.chain_no, |o| o.insc(&iid)).ok()??).ok()
}

/// The creator of inscription `id` on `p`.
pub fn creator_of(db: &ChainDb, p: &ChainParams, id: &str) -> Option<String> {
    let row = ord_row(db, p, id)?;
    creator(p, &tx_here(db, p, &txid_at(&row, true)?, "a reveal").ok()?)
}

/// The key of a Taproot inscription leaf, when the script is that and nothing else: `<32-byte key> OP_CHECKSIG`, then
/// only envelopes (`OP_FALSE OP_IF`, pushes, `OP_ENDIF`). Anything more could let the script pass without the key's
/// signature (`<key> OP_CHECKSIG OP_NOT` passes with an empty one), so such a script names no maker.
fn leaf_key(s: &[u8]) -> Option<&[u8]> {
    if s.len() < 34 || s[0] != 32 || s[33] != 0xac {
        return None;
    }
    let mut i = 34;
    while i < s.len() {
        if s.get(i..i + 2) != Some(&[0x00, 0x63][..]) {
            return None;
        }
        i += 2;
        loop {
            let op = *s.get(i)?;
            i += 1;
            let n = match op {
                0x68 => break,
                0x00 | 0x4f | 0x51..=0x60 => 0,
                1..=75 => op as usize,
                0x4c => {
                    i += 1;
                    *s.get(i - 1)? as usize
                }
                0x4d => {
                    i += 2;
                    u16::from_le_bytes(s.get(i - 2..i)?.try_into().ok()?) as usize
                }
                0x4e => {
                    i += 4;
                    u32::from_le_bytes(s.get(i - 4..i)?.try_into().ok()?) as usize
                }
                _ => return None,
            };
            i = i.checked_add(n).filter(|e| *e <= s.len())?;
        }
    }
    Some(&s[1..33])
}

/// The key that signs a reveal: the transaction `tx` spending, with its input 0, a coin locked by `spent` (that
/// output's script). The key's Legacy address on a scriptSig (Doginals) chain, the key as hex on a Taproot one. None
/// when input 0 isn't an inscription lock that only that key's signature over the whole transaction opens:
///
/// - **Doginals**: `spent` is the P2SH of the scriptSig's last push, and that redeem script is exactly
///   `<33-byte key> OP_CHECKSIGVERIFY`, drops, `OP_TRUE` (arcade_wallet::ordwrite::redeem); the signature it checks
///   (the push before it) signs every input and output (SIGHASH_ALL, not ANYONECANPAY).
/// - **Taproot**: `spent` is a P2TR coin spent by its script path, the leaf is [`leaf_key`]'s, and the one other
///   witness item is the signature (64 bytes, or 65 ending in SIGHASH_ALL).
///
/// Only the holder of that key can make such a transaction, whoever paid for the coin it spends.
pub fn reveal_key(p: &ChainParams, tx: &Tx, spent: &[u8]) -> Option<String> {
    let input = tx.inputs.first()?;
    if ord::dialect(p) == ord::Dialect::Ord {
        if spent.len() != 34 || spent[0] != 0x51 || spent[1] != 32 {
            return None;
        }
        let mut w: &[Vec<u8>] = &input.witness;
        if w.len() >= 2 && w.last()?.first() == Some(&0x50) {
            w = &w[..w.len() - 1]; // the annex
        }
        let [sig, leaf, control] = w else { return None };
        let whole = sig.len() == 64 || (sig.len() == 65 && sig[64] == 0x01);
        if !whole || control.len() < 33 || (control.len() - 33) % 32 != 0 {
            return None;
        }
        return leaf_key(leaf).map(hex::encode);
    }
    // The pushes as every node reads them (a P2SH spend's scriptSig is pushes only; its last is the redeem script).
    let pushes = ord::push_datas(&input.script_sig, ord::Dialect::Pepecoin)?;
    let [.., sig, r] = pushes.as_slice() else { return None };
    if r.len() < 36 || r[0] != 33 || r[34] != 0xad || *r.last()? != 0x51 || !r[35..r.len() - 1].iter().all(|op| matches!(op, 0x6d | 0x75)) {
        return None;
    }
    if spent != address::p2sh_script(&address::hash160(r)).as_slice() {
        return None;
    }
    // The signature's last byte says what it signs: all of the transaction (1), with no ANYONECANPAY (0x80).
    if sig.last().is_none_or(|t| t & 0x9f != 0x01) {
        return None;
    }
    Some(address::base58check(p.p2pkh_version, &address::hash160(&r[1..34])))
}

/// An inscription's maker (its ord row): the key that signs its first reveal ([`reveal_key`]). An error when the
/// reveal or the transaction it spends isn't kept here.
fn maker(db: &ChainDb, p: &ChainParams, row: &Value) -> Result<Option<String>, String> {
    let Some(first) = txid_at(row, false) else { return Ok(None) };
    let first = tx_here(db, p, &first, "an inscription's first reveal")?;
    let Some(spends) = first.inputs.first().map(|i| i.prevout) else { return Ok(None) };
    let commit = tx_here(db, p, &spends.txid, "the commit of a launch or of its collection's manifest")?;
    Ok(commit.outputs.get(spends.vout as usize).and_then(|o| reveal_key(p, &first, &o.script_pubkey)))
}

/// The maker of inscription `id` on `p` (see [`reveal_key`]); None for no such inscription.
pub fn maker_of(db: &ChainDb, p: &ChainParams, id: &str) -> Result<Option<String>, String> {
    match ord_row(db, p, id) {
        Some(row) => maker(db, p, &row),
        None => Ok(None),
    }
}

fn place(row: &Value) -> Option<(u32, u64)> {
    Some((row["h"].as_u64()? as u32, row["p"].as_u64()?))
}

/// Replay `p`'s launches and mints (empty off the chains it runs on). An error, and no book, when the ord index or a
/// transaction a launch or mint needs can't be read here (see the module's notes).
pub fn read(db: &ChainDb, p: &ChainParams) -> Result<Book, String> {
    if !runs_on(p) {
        return Ok(Book::default());
    }
    let c = p.chain_no;
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut after: Option<u64> = None;
    loop {
        let (last, rows) = db
            .ord_read(c, |o| {
                let mut rows = Vec::new();
                let nums = o.nums_after(after, 2000)?;
                for (n, iid) in &nums {
                    if let Some(v) = o.insc(iid)? {
                        if v.windows(8).any(|w| w == b"\"launch\"") || v.windows(6).any(|w| w == b"\"mint\"") {
                            rows.push((*n, iid.clone(), v));
                        }
                    }
                }
                Ok((nums.last().map(|x| x.0), rows))
            })
            .map_err(|e| format!("{}'s inscription index can't be read here: {e}", p.name))?;
        for (_, iid, v) in rows {
            if let Ok(row) = serde_json::from_slice::<Value>(&v) {
                if matches!(row["proto"].as_str(), Some("launch" | "mint")) {
                    found.push((ord::iid_str(&iid), row));
                }
            }
        }
        match last {
            Some(l) => after = Some(l),
            None => break,
        }
    }
    let mut entries = Vec::with_capacity(found.len());
    for (id, row) in found {
        // A row without its place or its reveals isn't one the ord index wrote: on every arcade alike, so skipped.
        let (Some((h, pos)), Some(last)) = (place(&row), txid_at(&row, true)) else { continue };
        let tx = tx_here(db, p, &last, "the reveal of a launch or mint")?;
        let (_, body) = ord::content(db, p, &id).map_err(|e| format!("inscription {id} (a launch or mint on {}) can't be read here: {e}", p.name))?;
        // Not JSON after all: on every arcade alike.
        let Ok(body) = serde_json::from_slice::<Value>(&body) else { continue };
        let block = db.hash_at(c, h).map_err(|e| e.to_string())?.ok_or_else(|| format!("{} block {h} isn't here", p.name))?.0;
        entries.push(Entry {
            maker: if row["proto"] == "launch" { maker(db, p, &row)? } else { None },
            id,
            h,
            pos,
            block,
            body,
            creator: creator(p, &tx),
            // Every address kind as a wallet writes it (SegWit as bech32): a DigiByte or Litecoin wallet is paid at
            // its SegWit address, which the ledger's address_of (Legacy and P2SH only) can't name (12-07: a priced
            // Digi mint paid dgbt1q… and didn't count).
            outputs: tx.outputs.iter().enumerate().map(|(k, o)| (k, address::wallet_address_of(&o.script_pubkey, p), o.value)).collect(),
            reveal: tx.txid.to_hex(),
        });
    }
    // A manifest counts for a launch only when it was born before it: a launch's verdict never changes afterwards.
    Book::replay(entries, &|m, at| match ord_row(db, p, m) {
        Some(row) if place(&row).is_some_and(|born| born < at) => maker(db, p, &row),
        _ => Ok(None),
    })
}

/// A launch's answer, as arcade.launch_info gives it on ARCADE.
pub fn launch_info(book: &Book, lid: &str, from: u64, most: usize) -> Option<Value> {
    let mut v = book.launches.get(lid)?.clone();
    v["id"] = json!(lid);
    v["left"] = json!(launchpad::left(&v));
    v["sample"] = json!(book.not_minted(lid, 6));
    let mints: Vec<Value> = book.items.get(lid).map(|m| m.range(from..).take(most).map(|(n, id)| json!({"n": n, "id": id})).collect()).unwrap_or_default();
    v["mints"] = json!(mints);
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(b: u8) -> String {
        format!("{}i0", format!("{b:02x}").repeat(32))
    }

    #[test]
    fn coin_chain_launches_and_mints_follow_the_same_rules() {
        let (man, table, l, l2) = (id(1), id(2), id(3), id(4));
        let launch = |lid: &str, by: &str| Entry {
            id: lid.into(),
            h: 10,
            block: [9; 32],
            body: json!({"p": "launch", "v": 1, "c": man, "items": table, "supply": 2, "price": 500, "pay": "maker", "per": 1}),
            pos: 1,
            creator: Some("maker".into()),
            maker: Some(by.into()),
            outputs: vec![],
            reveal: lid.into(),
        };
        let mint = |mid: String, who: &str, paid: u64, h: u32| Entry {
            id: mid.clone(),
            h,
            block: [h as u8; 32],
            body: json!({"p": "mint", "l": l}),
            pos: 1,
            creator: Some(who.into()),
            maker: Some(who.into()),
            reveal: mid.clone(),
            outputs: vec![(0, Some(who.into()), 546), (1, Some("maker".into()), paid)],
        };
        let entries = vec![
            launch(&l2, "thief"),
            launch(&l, "maker"),
            mint(id(10), "cat", 499, 11),
            mint(id(11), "cat", 500, 11),
            Entry { reveal: id(11), ..mint(id(15), "dan", 500, 11) },
            mint(id(12), "cat", 500, 12),
            mint(id(13), "dan", 500, 12),
            mint(id(14), "eve", 500, 13),
        ];
        let b = Book::replay(entries, &|m, _| Ok((m == man).then(|| "maker".to_string()))).unwrap();
        assert_eq!(b.of_manifest.get(&man), Some(&l), "only the manifest's creator launches");
        assert!(!b.mints.contains_key(&id(10)), "underpaid");
        assert!(b.mints.contains_key(&id(11)));
        assert!(!b.mints.contains_key(&id(15)), "a second mint in the same reveal pays nothing more");
        assert!(!b.mints.contains_key(&id(12)), "over per");
        assert!(b.mints.contains_key(&id(13)));
        assert!(!b.mints.contains_key(&id(14)), "sold out");
        let mut got: Vec<u64> = [11, 13].iter().map(|k| b.mints[&id(*k)].1).collect();
        got.sort();
        assert_eq!(got, vec![0, 1]);
        let info = launch_info(&b, &l, 0, 10).unwrap();
        assert_eq!((info["minted"].as_u64(), info["left"].as_u64()), (Some(2), Some(0)));
        // What `per` is checked against: mints made by the address, wherever they are held now.
        assert_eq!((b.mints_by(&l, "cat"), b.mints_by(&l, "dan"), b.mints_by(&l, "eve")), (1, 1, 0));

        // A manifest that can't be read here: no book at all, never one that leaves the launch out.
        let e = Book::replay(vec![launch(&l, "maker")], &|_, _| Err("transaction x isn't kept here".to_string())).err().expect("no book");
        assert!(e.contains("isn't kept here"), "{e}");
        // A manifest not born before the launch (the reader answers None for it): the launch doesn't count.
        let b = Book::replay(vec![launch(&l, "maker")], &|_, at| Ok((at > (10, 1)).then(|| "maker".to_string()))).unwrap();
        assert!(b.launches.is_empty());
    }

    /// A Taproot leaf names its key only when the key's signature is all that opens it.
    #[test]
    fn a_taproot_leaf_names_its_key_only_when_nothing_else_opens_it() {
        let key = [7u8; 32];
        let leaf = |tail: &[u8]| [&[32u8][..], &key, &[0xac], tail].concat();
        let envelope = [&[0x00, 0x63, 3][..], b"ord", &[0x51, 2, b'a', b'b', 0x00, 0x4c, 3, 1, 2, 3, 0x68]].concat();
        assert_eq!(leaf_key(&leaf(&envelope)), Some(&key[..]));
        assert_eq!(leaf_key(&leaf(&[&envelope[..], &envelope[..]].concat())), Some(&key[..]), "two envelopes");
        assert_eq!(leaf_key(&leaf(&[])), Some(&key[..]));
        // <key> OP_CHECKSIG OP_NOT passes with an empty signature: not the key's doing.
        assert_eq!(leaf_key(&leaf(&[0x91])), None);
        assert_eq!(leaf_key(&leaf(&[&envelope[..], &[0x75, 0x51]].concat())), None, "more script after the envelope");
        // An OP_ELSE inside the envelope would run what follows it.
        assert_eq!(leaf_key(&leaf(&[0x00, 0x63, 0x67, 0x91, 0x68])), None);
        assert_eq!(leaf_key(&leaf(&[0x00, 0x63, 0x4c, 200, 1, 0x68])), None, "a push longer than the script");
        assert_eq!(leaf_key(&leaf(&[0x00, 0x63, 1, 2])), None, "no OP_ENDIF");
        assert_eq!(leaf_key(&[&[33u8][..], &[2; 33], &[0xac]].concat()), None, "not a 32-byte key");
    }
}
