//! .arcade names on the ARCADE chain (ARCADE testnet only while it is tried: docs/ARCADENAMES.md).
//!
//! The ARCADE chain has no ord envelopes, so an inscription there is an **item** a transaction carries in an output:
//!
//! - **inline**: `OP_RETURN <"ains" ‖ 1 (version) ‖ type length (1) ‖ content type ‖ body>`, the body at most
//!   [`BODY_MAX`] bytes. Every arcade has every transaction, so every arcade reads the same items: names and site
//!   records are inline.
//! - **blob**: a blob record (arcade-arc `blob.rs`, `OP_RETURN "ablb" ‖ root ‖ length ‖ class ‖ encoding ‖ type`), the
//!   bytes in the block's blob section: pages and pictures, up to 4 MB each. The index keeps the record's script; its
//!   bytes are read from the blob store when asked.
//!
//! An item's id is `<txid>i<n>`, n counting the transaction's item outputs (both kinds) in output order, as ord ids
//! look on the coin chains, so a site record's `{"id"}` pages, /content and recursion read the same everywhere.
//!
//! **Held like an ord inscription.** A transaction's items sit on its first output that isn't an OP_RETURN (its
//! "item coin"); blob items are held by nobody (pages and pictures need no holder). Whoever can spend that coin holds
//! the inline items; a transaction that spends it carries them on to its own first
//! such output (all of an input's items, inputs in order). A transaction with no such output leaves them held by
//! nobody. So a name is sent by sending its coin, and the wallet never spends an item coin otherwise.
//!
//! **Names** are the coin chains' dns claims (names.rs `name_claim`): `{"p":"dns","op":"reg","name":"x.arcade"}` or the
//! text `x.arcade`, read by the strict ("spec") rule, ending in `.arcade`. The first claim of a name in chain order
//! wins, for good: of two claims in one block the one in the earlier transaction, of two in one transaction the one in
//! the earlier output. A name and a content type are ASCII only: a claim or record with any other character in its
//! name is no claim and no record (lowercasing other letters depends on the Unicode tables a toolchain ships, and an
//! index every arcade must agree on can't).
//!
//! **Sites** are the coin chains' `{"p":"mesh"}` records (sites.rs `parse`), inline, of a .arcade name. A record
//! counts only when its **maker held the name when it was made** (review of PR 98, 2026-12-06: before, a record counted
//! wherever it sat at the holder's address, so anyone could pay the holder dust with a record for their name and
//! replace their site). The maker is the address the transaction's first input spent from: only that address's key
//! can sign it. The holder is read at that point in chain order: after the transaction's own coins moved and the
//! items before the record in it, so a record in the transaction that sends the name away doesn't count, and one in
//! the transaction that claims the name does when the claim comes first and lands at the maker's address. The newest
//! record that counted is the name's site, whoever holds the name now: sending a name sends its site, the new holder's
//! next record replaces it, and the old holder's later records are never indexed. "Then", not "now", because it is
//! decided once, when the block is read, from that block and the ones before it: a lookup is one row, nothing is
//! judged again when a coin moves, and records that don't count leave no row to walk (a coinbase has no maker).
use crate::{launchpad, names, sites};
use arcade_chain::params::ChainParams;
use arcade_chaindb::{BlockCtx, ChainDb, Indexer};
use arcade_store::{KeyBuf, Result, TableDef};
use serde_json::{json, Value};

/// item id key → {ct, k: "in"|"blob", b?: body hex, s?: blob record script hex, h, n, m: maker address|null, by: where it was
/// put (its first output's address)|null}
/// (Tables "an2" and the indexer "arcnames.v2" since the maker rule: an arcade that tried v1 reads the chain again
/// under the new rule instead of keeping rows the old one wrote. "an3" and "arcnames.v3" since launches and mints, so
/// the index is read once more with those tables; "an4" and "arcnames.v4" since a launch's maker is its first input's
/// address, as a record's is, not where its first output goes.)
pub const ITEM: &str = "sites.an4.item";
/// item id key → {o: "txid:vout"|null, a: address|null}: where it sits now.
pub const AT: &str = "sites.an4.at";
/// coin key (txid ‖ vout) → [item ids]: the items riding on a coin.
pub const COIN: &str = "sites.an4.coin";
/// name → winning claim id.
pub const NAME: &str = "sites.an4.name";
/// name ‖ 0 ‖ height ‖ position ‖ n → record id: a name's records that counted (made by its holder then), in chain
/// order.
pub const SITE: &str = "sites.an4.site";
/// "count" → items so far (an item's number).
pub const COUNT: &str = "sites.an4.count";
/// Launches (docs/PIPELINE.md §2): "m" + manifest id key -> the launch id that counts; "l" + launch id key -> its terms
/// and how many are minted.
pub const LAUNCH: &str = "sites.an4.launch";
/// Mints: "n" + launch key + item number -> mint id; "i" + mint key -> {l, n, k (mint order)}; "a" + launch key + address
/// -> how many; "p" + launch key + position -> the item there (crate::launchpad::take).
pub const MINT: &str = "sites.an4.mint";
pub const TABLES: &[&str] = &[ITEM, AT, COIN, NAME, SITE, COUNT, LAUNCH, MINT];

pub const MARKER: &[u8; 4] = b"ains";
pub const VERSION: u8 = 1;
/// Most body bytes of an inline item (the ARCADE chain's record size, wallet ARCADE_CLASS_C_MAX less the head).
pub const BODY_MAX: usize = 1_000;
/// The namespace.
pub const ENDING: &str = ".arcade";
const BLOB_MARKER: &[u8; 4] = b"ablb";
const OP_RETURN: u8 = 0x6a;

/// The chains it runs on: ARCADE testnet only while it is tried (never mainnet).
pub fn runs_on(p: &ChainParams) -> bool {
    p.key == "arctest"
}

/// Whether these items are SHOWN or written anywhere: no (2026-12-07). The user's rule is one kind of inscription per
/// chain, with names, sites, collections and launches as indexes over it; these inline/blob "items" were a second kind
/// (PR 98), so every view (Browse, the Explorer, .arcade names, the Wallet) and every writer leaves them alone until
/// .arcade names are read over Arcade inscriptions (INSC). The index still runs ([`runs_on`]) so the wallet keeps
/// never spending a coin that carries one (arcaded ordsafe).
pub fn shown(p: &ChainParams) -> bool {
    let _ = p;
    false
}

/// The data of an `OP_RETURN <one push>` script.
fn pushed(script: &[u8]) -> Option<&[u8]> {
    let (&op, rest) = script.split_first()?;
    if op != OP_RETURN {
        return None;
    }
    let (&n, rest) = rest.split_first()?;
    let (len, rest) = match n {
        1..=75 => (n as usize, rest),
        0x4c => (*rest.first()? as usize, &rest[1..]),
        0x4d if rest.len() >= 2 => (u16::from_le_bytes([rest[0], rest[1]]) as usize, &rest[2..]),
        0x4e if rest.len() >= 4 => (u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize, &rest[4..]),
        _ => return None,
    };
    (rest.len() == len).then_some(rest)
}

/// An inline item's (content type, body).
pub fn inline(script: &[u8]) -> Option<(String, Vec<u8>)> {
    let d = pushed(script)?;
    if d.len() < 6 || &d[..4] != MARKER || d[4] != VERSION {
        return None;
    }
    let tl = d[5] as usize;
    let ct = std::str::from_utf8(d.get(6..6 + tl)?).ok()?;
    let body = &d[6 + tl..];
    (!ct.is_empty() && body.len() <= BODY_MAX).then(|| (ct.to_string(), body.to_vec()))
}

/// The push of an inline item (what goes after OP_RETURN).
pub fn payload(ct: &str, body: &[u8]) -> Option<Vec<u8>> {
    if ct.is_empty() || ct.len() > 255 || body.len() > BODY_MAX {
        return None;
    }
    let mut d = MARKER.to_vec();
    d.push(VERSION);
    d.push(ct.len() as u8);
    d.extend_from_slice(ct.as_bytes());
    d.extend_from_slice(body);
    Some(d)
}

/// A blob record's content type (the record itself is read with arcade-arc's `blob::Record::parse`).
fn blob_type(script: &[u8]) -> Option<String> {
    let d = pushed(script)?;
    if d.len() < 4 + 32 + 8 + 2 || &d[..4] != BLOB_MARKER {
        return None;
    }
    Some(String::from_utf8_lossy(&d[4 + 32 + 8 + 2..]).into_owned())
}

/// A .arcade name a claim's (content type, body) makes, if any.
pub fn claim_name(ct: &str, body: &[u8]) -> Option<String> {
    if !ct.is_ascii() {
        return None;
    }
    let (kind, raw) = names::name_claim(ct, body)?;
    // ASCII only (the module notes): never lowercased by Unicode tables.
    if !raw.is_ascii() {
        return None;
    }
    let name = names::normalise("spec", kind, &raw)?;
    name.ends_with(ENDING).then_some(name)
}

/// One label of a subname (`docs` of `docs.frog.arcade`): the label rule of names, ASCII only (inscnames, from v4).
pub fn sub_label(label: &str) -> bool {
    label.is_ascii() && names::spec_label(label)
}

/// The parent of a subname (`docs.frog.arcade` → `frog.arcade`); none for a name of one label.
pub fn parent_name(name: &str) -> Option<&str> {
    let rest = name.strip_suffix(ENDING)?;
    let (sub, parent_label) = rest.split_once('.')?;
    (!parent_label.contains('.')).then(|| &name[sub.len() + 1..])
}

/// A site record of a .arcade name an inline item's body makes, if any: sites.rs `parse`, the name as written ASCII
/// only (as [`claim_name`]).
pub fn record_of(body: &[u8]) -> Option<sites::Record> {
    let rec = sites::parse(body).filter(|r| r.name.ends_with(ENDING))?;
    // The name as written (of duplicates the last, as `parse` reads it); a number's text is ASCII.
    let written: Value = serde_json::from_slice(body).ok()?;
    if written["name"].as_str().is_some_and(|n| !n.is_ascii()) {
        return None;
    }
    Some(rec)
}

fn id_key(c: u16, txid: &[u8; 32], n: u32) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(txid).u32(n).done()
}

fn coin_key(c: u16, txid: &[u8; 32], vout: u32) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(txid).u32(vout).done()
}

fn name_key(c: u16, name: &str) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(name.as_bytes()).done()
}

fn site_prefix(c: u16, name: &str) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(name.as_bytes()).u8(0).done()
}

/// `<txid>i<n>` → (txid bytes in key order, n).
fn parse_id(id: &str) -> Option<([u8; 32], u32)> {
    let (t, n) = id.split_once('i')?;
    let mut b: [u8; 32] = hex::decode(t).ok()?.try_into().ok()?;
    b.reverse();
    Some((b, n.parse().ok()?))
}

fn id_text(txid: &[u8; 32], n: u32) -> String {
    let mut b = *txid;
    b.reverse();
    format!("{}i{n}", hex::encode(b))
}

pub struct ArcNamesIndexer;

impl Indexer for ArcNamesIndexer {
    fn name(&self) -> &'static str {
        "arcnames.v4"
    }
    fn tables(&self) -> Vec<TableDef> {
        TABLES.iter().map(|t| TableDef::plain(t)).collect()
    }
    fn start_height(&self, p: &ChainParams) -> u32 {
        if runs_on(p) { 0 } else { u32::MAX }
    }
    fn connect(&self, ctx: &BlockCtx) -> Result<()> {
        let p = ctx.params;
        if !runs_on(p) {
            return Ok(());
        }
        let (c, l, h) = (p.chain_no, ctx.l, ctx.height);
        let mut count: u64 = l.get(COUNT, b"count")?.and_then(|v| std::str::from_utf8(&v).ok()?.parse().ok()).unwrap_or(0);
        for (pos, tx) in ctx.block.txs.iter().enumerate() {
            let txid: [u8; 32] = tx.txid.0;
            // Who made its items: the address its first input spent from (a coinbase has none).
            let maker: Option<String> = if pos > 0 { ctx.prevouts.get(pos).and_then(|v| v.first()).and_then(|pv| crate::address::address_of(&pv.script, p)) } else { None };
            // Items on the coins it spends.
            let mut riding: Vec<String> = Vec::new();
            if pos > 0 {
                for i in &tx.inputs {
                    let k = coin_key(c, &i.prevout.txid.0, i.prevout.vout);
                    if let Some(v) = l.get(COIN, &k)? {
                        riding.extend(serde_json::from_slice::<Vec<String>>(&v).unwrap_or_default());
                        l.del(COIN, &k)?;
                    }
                }
            }
            // Where its items sit: the first output that isn't an OP_RETURN (for a blob transaction, its change: who
            // made it, the "by" a launch is checked against).
            let dest = tx.outputs.iter().enumerate().find(|(_, o)| o.script_pubkey.first() != Some(&OP_RETURN));
            let (at, addr) = match dest {
                Some((vout, o)) => (Some(format!("{}:{vout}", tx.txid.to_hex())), crate::address::address_of(&o.script_pubkey, p)),
                None => (None, None),
            };
            // Its own items.
            let mut made: Vec<(String, Option<(String, Vec<u8>)>)> = Vec::new();
            let mut n = 0u32;
            for o in &tx.outputs {
                let row = if let Some((ct, body)) = inline(&o.script_pubkey) {
                    Some((json!({"ct": ct, "k": "in", "b": hex::encode(&body), "h": h, "p": pos}), Some((ct, body))))
                } else {
                    blob_type(&o.script_pubkey).map(|ct| (json!({"ct": ct, "k": "blob", "s": hex::encode(&o.script_pubkey), "h": h, "p": pos}), None))
                };
                let Some((mut row, inl)) = row else { continue };
                row["n"] = json!(count);
                row["m"] = json!(maker);
                row["by"] = json!(addr);
                count += 1;
                l.put(ITEM, &id_key(c, &txid, n), row.to_string().as_bytes())?;
                made.push((id_text(&txid, n), inl));
                n += 1;
            }
            // Only inline items are held (a blob item, a page or picture, needs no holder, and its transaction's change
            // stays free to spend).
            let all: Vec<String> = riding.iter().cloned().chain(made.iter().filter(|(_, inl)| inl.is_some()).map(|(id, _)| id.clone())).collect();
            if all.is_empty() {
                continue;
            }
            for id in &all {
                if let Some((t, n)) = parse_id(id) {
                    l.put(AT, &id_key(c, &t, n), json!({"o": at, "a": addr}).to_string().as_bytes())?;
                }
            }
            if let Some((vout, _)) = dest {
                l.put(COIN, &coin_key(c, &txid, vout as u32), serde_json::to_vec(&all).unwrap_or_default().as_slice())?;
            }
            // Names claimed first, site records, launches, and (the first in a transaction) a mint.
            let mut minted = false;
            for (i, (id, inl)) in made.iter().enumerate() {
                if let Some(v) = inl.as_ref().filter(|(ct, _)| ct.starts_with("application/json")).and_then(|(_, b)| serde_json::from_slice::<Value>(b).ok()) {
                    match v["p"].as_str() {
                        Some("launch") => {
                            // Its maker, as a record's: the address its first input spent from. Not where its first
                            // output goes, which anybody can point at the manifest's maker (security review 12-07).
                            launch(l, c, h, id, &v, maker.as_deref())?;
                            continue;
                        }
                        Some("mint") if !minted => {
                            minted = true;
                            let skip = dest.map(|(vout, _)| vout);
                            let paid = |to: &str| launchpad::paid(tx.outputs.iter().enumerate().map(|(k, o)| (k, crate::address::address_of(&o.script_pubkey, p), o.value)), skip, to);
                            let spends = |slots: &str, supply: u64| tx.inputs.iter().any(|i| i.prevout.txid.to_hex() == slots && (i.prevout.vout as u64) < supply);
                            if let Some(lid) = launchpad::mint_of_body(&v) {
                                mint(l, c, h, id, &lid, addr.as_deref(), &paid, &spends, &launchpad::seed(&ctx.block.id.0, &txid))?;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                let Some((ct, body)) = inl else { continue };
                if let Some(name) = claim_name(ct, body) {
                    if l.get(NAME, &name_key(c, &name))?.is_none() {
                        l.put(NAME, &name_key(c, &name), id.as_bytes())?;
                    }
                } else if let Some(rec) = record_of(body) {
                    // It counts only when its maker holds the name at this point (the module notes); any other
                    // record leaves no row, so junk naming a name is never walked by a lookup of it.
                    let holder = match l.get(NAME, &name_key(c, &rec.name))?.and_then(|v| String::from_utf8(v).ok()).and_then(|cid| parse_id(&cid)) {
                        Some((t, n)) => l.get(AT, &id_key(c, &t, n))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()).and_then(|v| v["a"].as_str().map(String::from)),
                        None => None,
                    };
                    if maker.is_some() && maker == holder {
                        let k = KeyBuf::new().bytes(&site_prefix(c, &rec.name)).u32(h).u32(pos as u32).u32(i as u32).done();
                        l.put(SITE, &k, id.as_bytes())?;
                    }
                }
            }
        }
        l.put(COUNT, b"count", count.to_string().as_bytes())?;
        Ok(())
    }
}

/// Whether `tx` puts inline items on its first coin: it makes one, or spends a coin `spends_item` says carries some.
pub fn carries(tx: &arcade_chain::Tx, spends_item: impl Fn(&arcade_chain::OutPoint) -> bool) -> bool {
    tx.outputs.iter().any(|o| inline(&o.script_pubkey).is_some()) || tx.inputs.iter().any(|i| spends_item(&i.prevout))
}

// ---------------- launches and mints ----------------

fn pre_key(tag: u8, c: u16, id: &str) -> Option<Vec<u8>> {
    let (t, n) = parse_id(id)?;
    let mut k = vec![tag];
    k.extend_from_slice(&id_key(c, &t, n));
    Some(k)
}

/// A launch counts when its maker (the address its first input spent from) made the manifest (the manifest's "m", the
/// same rule) and its terms read (crate::launchpad); the first such launch of a manifest is the one.
fn launch(l: &arcade_chaindb::undo::Logged, c: u16, h: u32, id: &str, v: &Value, maker: Option<&str>) -> Result<()> {
    let (Some(t), Some(holder)) = (launchpad::terms(v), maker) else { return Ok(()) };
    let (Some(mk), Some(lk), Some((mt, mn))) = (pre_key(b'm', c, &t.manifest), pre_key(b'l', c, id), parse_id(&t.manifest)) else { return Ok(()) };
    let made_by = l.get(ITEM, &id_key(c, &mt, mn))?.and_then(|b| serde_json::from_slice::<Value>(&b).ok()).and_then(|r| r["m"].as_str().map(String::from));
    if made_by.as_deref() != Some(holder) || l.get(LAUNCH, &mk)?.is_some() {
        return Ok(());
    }
    l.put(LAUNCH, &mk, id.as_bytes())?;
    l.put(LAUNCH, &lk, launchpad::row(&t, holder, h).to_string().as_bytes())
}

/// A position of a launch's virtual item list (crate::launchpad::take).
fn pos_key(c: u16, lid: &str, j: u64) -> Vec<u8> {
    let mut k = pre_key(b'p', c, lid).unwrap_or_default();
    k.extend_from_slice(&(j as u32).to_be_bytes());
    k
}

/// A mint that counts (crate::launchpad::check) takes an item picked by sha256(block ‖ txid) from those left.
#[allow(clippy::too_many_arguments)]
fn mint(l: &arcade_chaindb::undo::Logged, c: u16, h: u32, id: &str, lid: &str, holder: Option<&str>, paid: &dyn Fn(&str) -> u64, spends: &dyn Fn(&str, u64) -> bool, seed: &[u8; 32]) -> Result<()> {
    let Some(holder) = holder else { return Ok(()) };
    let (Some(lk), Some(ik)) = (pre_key(b'l', c, lid), pre_key(b'i', c, id)) else { return Ok(()) };
    let Some(mut t) = l.get(LAUNCH, &lk)?.and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { return Ok(()) };
    let (minted, supply) = (t["minted"].as_u64().unwrap_or(0), t["supply"].as_u64().unwrap_or(0));
    let mut ak = pre_key(b'a', c, lid).unwrap_or_default();
    ak.extend_from_slice(holder.as_bytes());
    let mine: u64 = l.get(MINT, &ak)?.and_then(|b| std::str::from_utf8(&b).ok()?.parse().ok()).unwrap_or(0);
    let slot = t["slots"].as_str().is_some_and(|tx| spends(tx, supply));
    if launchpad::check(&t, h, mine, paid(t["pay"].as_str().unwrap_or("")), slot).is_err() {
        return Ok(());
    }
    let read = |j: u64| -> Result<Option<u64>> { Ok(l.get(MINT, &pos_key(c, lid, j))?.and_then(|b| Some(u32::from_be_bytes(b.as_slice().try_into().ok()?) as u64))) };
    let n = launchpad::take(seed, minted, supply, read, |j, item| l.put(MINT, &pos_key(c, lid, j), &(item as u32).to_be_bytes()))?;
    let mut nk = pre_key(b'n', c, lid).unwrap_or_default();
    nk.extend_from_slice(&(n as u32).to_be_bytes());
    l.put(MINT, &nk, id.as_bytes())?;
    l.put(MINT, &ik, json!({"l": lid, "n": n, "k": minted}).to_string().as_bytes())?;
    l.put(MINT, &ak, (mine + 1).to_string().as_bytes())?;
    t["minted"] = json!(minted + 1);
    l.put(LAUNCH, &lk, t.to_string().as_bytes())
}

/// Items of a launch not minted yet, at most `most` (a few to show; which one a mint gets is the block's pick).
pub fn not_minted(db: &ChainDb, c: u16, lid: &str, most: usize) -> Vec<u64> {
    let Some(t) = launch_info(db, c, lid) else { return Vec::new() };
    let read = |j: u64| -> std::result::Result<Option<u64>, ()> { Ok(get(db, c, MINT, &pos_key(c, lid, j)).and_then(|b| Some(u32::from_be_bytes(b.as_slice().try_into().ok()?) as u64))) };
    launchpad::not_minted(t["minted"].as_u64().unwrap_or(0), t["supply"].as_u64().unwrap_or(0), most, read).unwrap_or_default()
}

/// A launch's terms and count: {id, c, items, supply, price, pay, per, start, end, by, h, minted}.
pub fn launch_info(db: &ChainDb, c: u16, id: &str) -> Option<Value> {
    let mut v: Value = serde_json::from_slice(&get(db, c, LAUNCH, &pre_key(b'l', c, id)?)?).ok()?;
    v["id"] = json!(id);
    Some(v)
}

/// The launch that counts for a manifest.
pub fn launch_of(db: &ChainDb, c: u16, manifest: &str) -> Option<String> {
    String::from_utf8(get(db, c, LAUNCH, &pre_key(b'm', c, manifest)?)?).ok()
}

/// A mint's launch and item number.
pub fn mint_of(db: &ChainDb, c: u16, id: &str) -> Option<(String, u64)> {
    let v: Value = serde_json::from_slice(&get(db, c, MINT, &pre_key(b'i', c, id)?)?).ok()?;
    Some((v["l"].as_str()?.to_string(), v["n"].as_u64()?))
}

/// How many mints of launch `lid` count for `holder`: what `per` is checked against. Mints the holder has since sent
/// away still count, so this (never a count of what a wallet holds now) says whether one more would.
pub fn mints_by(db: &ChainDb, c: u16, lid: &str, holder: &str) -> u64 {
    let Some(mut ak) = pre_key(b'a', c, lid) else { return 0 };
    ak.extend_from_slice(holder.as_bytes());
    get(db, c, MINT, &ak).and_then(|b| std::str::from_utf8(&b).ok()?.parse().ok()).unwrap_or(0)
}

/// A launch's mints from item `from`, at most `most`: [{n, id, owner}].
pub fn mints(db: &ChainDb, c: u16, launch: &str, from: u32, most: usize) -> Vec<Value> {
    let Some(pre) = pre_key(b'n', c, launch) else { return Vec::new() };
    let rows = db.store(c).read(|r| r.scan_prefix(MINT, &pre)).unwrap_or_default();
    rows.into_iter().filter_map(|(k, id)| {
        let n = u32::from_be_bytes(k.get(pre.len()..pre.len() + 4)?.try_into().ok()?);
        let id = String::from_utf8(id).ok()?;
        (n >= from).then(|| json!({"n": n, "id": id, "owner": item(db, c, &id).and_then(|v| v["owner"].as_str().map(String::from))}))
    }).take(most).collect()
}

// ---------------- reading ----------------

fn get(db: &ChainDb, c: u16, table: &str, key: &[u8]) -> Option<Vec<u8>> {
    db.store(c).read(|r| r.get(table, key)).ok().flatten()
}

/// An item: {id, ct, k, b?, s?, h, n, m (its maker), at, owner}.
pub fn item(db: &ChainDb, c: u16, id: &str) -> Option<Value> {
    let (t, n) = parse_id(id)?;
    let mut v: Value = serde_json::from_slice(&get(db, c, ITEM, &id_key(c, &t, n))?).ok()?;
    let at: Value = get(db, c, AT, &id_key(c, &t, n)).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(json!({}));
    v["id"] = json!(id);
    v["at"] = at["o"].clone();
    v["owner"] = at["a"].clone();
    Some(v)
}

/// An inline item's (content type, body); a blob item's (content type, its record script) is in `item`'s "s".
pub fn inline_content(db: &ChainDb, c: u16, id: &str) -> Option<(String, Vec<u8>)> {
    let v = item(db, c, id)?;
    (v["k"] == "in").then(|| (v["ct"].as_str().unwrap_or("").to_string(), hex::decode(v["b"].as_str().unwrap_or("")).unwrap_or_default()))
}

/// The items riding on a coin (the wallet leaves such a coin alone).
pub fn on_coin(db: &ChainDb, c: u16, txid_hex: &str, vout: u32) -> Vec<String> {
    let Some(t) = hex::decode(txid_hex).ok().and_then(|b| <[u8; 32]>::try_from(b).ok()).map(|mut b| {
        b.reverse();
        b
    }) else {
        return Vec::new();
    };
    get(db, c, COIN, &coin_key(c, &t, vout)).and_then(|v| serde_json::from_slice(&v).ok()).unwrap_or_default()
}

/// A name's winning claim id.
pub fn claim_of(db: &ChainDb, c: u16, name: &str) -> Option<String> {
    get(db, c, NAME, &name_key(c, name)).and_then(|v| String::from_utf8(v).ok())
}

/// A record the index kept for `name` (its maker held the name when it was made): {id, number, height, name, pages,
/// chains, size, sha256, maker}.
fn record(db: &ChainDb, c: u16, id: &str, name: &str) -> Option<Value> {
    let v = item(db, c, id)?;
    let (_, body) = inline_content(db, c, id)?;
    let rec = record_of(&body).filter(|r| r.name == name)?;
    use sha2::Digest;
    Some(json!({"id": id, "number": v["n"], "height": v["h"], "name": rec.name, "pages": rec.pages_json(), "chains": rec.chains,
                "collections": rec.collections, "launch": rec.launch,
                "size": body.len(), "sha256": hex::encode(sha2::Sha256::digest(&body)), "maker": v["m"]}))
}

/// A name's site, as sites.rs `site` answers it on a coin chain: {name, claim, holder, page}.
pub fn site(db: &ChainDb, p: &ChainParams, name: &str) -> Value {
    let c = p.chain_no;
    let made = Some(name).filter(|n| n.is_ascii()).and_then(sites::site_name).filter(|n| n.ends_with(ENDING));
    let mut out = json!({"name": made, "claim": null, "holder": null, "page": null});
    let Some(made) = made else { return out };
    let Some(claim) = claim_of(db, c, &made) else { return out };
    let who = item(db, c, &claim).and_then(|v| v["owner"].as_str().map(String::from));
    out["claim"] = json!(claim);
    out["holder"] = json!(who);
    // The newest record that counted (a name nobody holds has no site).
    if who.is_some() {
        let recs = db.store(c).read(|r| r.scan_prefix(SITE, &site_prefix(c, &made))).unwrap_or_default();
        if let Some(page) = recs.iter().rev().find_map(|(_, id)| record(db, c, std::str::from_utf8(id).ok()?, &made)) {
            out["page"] = page;
        }
    }
    out
}

/// Every .arcade name with a site that counts, newest record first: [{name, page, number, height, title}].
pub fn directory(db: &ChainDb, p: &ChainParams) -> Vec<Value> {
    let c = p.chain_no;
    let pre = KeyBuf::new().u16(c).done();
    let rows = db.store(c).read(|r| r.scan_prefix(SITE, &pre)).unwrap_or_default();
    let mut names: Vec<String> = rows.iter().filter_map(|(k, _)| {
        let rest = k.get(2..)?;
        let end = rest.iter().position(|&b| b == 0)?;
        String::from_utf8(rest[..end].to_vec()).ok()
    }).collect();
    names.dedup();
    let mut out: Vec<Value> = names.iter().filter_map(|n| {
        let s = site(db, p, n);
        let page = s["page"].as_object()?;
        let rec = record_of(&inline_content(db, c, page["id"].as_str()?)?.1)?;
        Some(json!({"name": n, "page": page["id"], "number": page["number"], "height": page["height"], "title": sites::title_of(rec.page("/"))}))
    }).collect();
    out.sort_by_key(|v| std::cmp::Reverse(v["height"].as_u64().unwrap_or(0)));
    out
}

/// An id back from the txid and number of an id_key (after its chain).
fn id_of_key(rest: &[u8]) -> Option<String> {
    let mut t: [u8; 32] = rest.get(..32)?.try_into().ok()?;
    t.reverse();
    Some(format!("{}i{}", hex::encode(t), u32::from_be_bytes(rest.get(32..36)?.try_into().ok()?)))
}

/// The mints that count held by `address` (the Wallet's NFTs): [{id, l (its launch), n (its item), items (the launch's
/// items table), c (its manifest)}], newest mint first.
pub fn items_of(db: &ChainDb, c: u16, address: &str) -> Vec<Value> {
    let mut pre = vec![b'i'];
    pre.extend_from_slice(&KeyBuf::new().u16(c).done());
    let rows = db.store(c).read(|r| r.scan_prefix(MINT, &pre)).unwrap_or_default();
    let mut launches: std::collections::HashMap<String, Option<Value>> = std::collections::HashMap::new();
    let mut out: Vec<(u64, Value)> = rows.into_iter().filter_map(|(k, v)| {
        let id = id_of_key(k.get(pre.len()..)?)?;
        let m: Value = serde_json::from_slice(&v).ok()?;
        let it = item(db, c, &id)?;
        if it["owner"].as_str() != Some(address) {
            return None;
        }
        let lid = m["l"].as_str()?.to_string();
        let l = launches.entry(lid.clone()).or_insert_with(|| launch_info(db, c, &lid)).clone();
        let l = l.unwrap_or(Value::Null);
        Some((it["h"].as_u64().unwrap_or(0), json!({"id": id, "l": lid, "n": m["n"], "items": l["items"], "c": l["c"]})))
    }).collect();
    out.sort_by_key(|(h, _)| std::cmp::Reverse(*h));
    out.into_iter().map(|(_, v)| v).collect()
}

/// The .arcade names (winning claims) held by `address`.
pub fn names_of(db: &ChainDb, c: u16, address: &str) -> Vec<String> {
    let pre = KeyBuf::new().u16(c).done();
    let rows = db.store(c).read(|r| r.scan_prefix(NAME, &pre)).unwrap_or_default();
    rows.into_iter().filter_map(|(k, id)| {
        let name = String::from_utf8(k.get(2..)?.to_vec()).ok()?;
        let id = String::from_utf8(id).ok()?;
        (item(db, c, &id)?["owner"].as_str() == Some(address)).then_some(name)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_subname_has_one_label_more() {
        assert_eq!(parent_name("docs.frog.arcade"), Some("frog.arcade"));
        assert_eq!(parent_name("frog.arcade"), None);
        assert_eq!(parent_name("a.b.frog.arcade"), None);
        assert_eq!(parent_name("docs.frog.doge"), None);
        assert!(sub_label("docs") && sub_label("blog-2"));
        for no in ["", "-x", "x-", "fr_og", "d\u{f6}cs", "a.b"] {
            assert!(!sub_label(no), "{no}");
        }
        // A subname is never a claim.
        assert_eq!(claim_name("text/plain", b"docs.frog.arcade"), None);
    }

    #[test]
    fn a_mints_key_gives_its_id_back() {
        let id = "2f634a998dc89e2a004b4a373cf41a081431b5ed6d83fbbc9044574d684e9a88i7";
        let k = pre_key(b'i', 3, id).unwrap();
        let pre = [vec![b'i'], KeyBuf::new().u16(3).done()].concat();
        assert!(k.starts_with(&pre));
        assert_eq!(id_of_key(&k[pre.len()..]).as_deref(), Some(id));
        assert_eq!(id_of_key(&k[pre.len()..pre.len() + 20]), None);
    }

    #[test]
    fn inline_items_round_trip() {
        let d = payload("application/json", br#"{"p":"dns","op":"reg","name":"arcade.arcade"}"#).unwrap();
        let mut s = vec![OP_RETURN, 0x4c, d.len() as u8];
        s.extend_from_slice(&d);
        let (ct, body) = inline(&s).unwrap();
        assert_eq!(ct, "application/json");
        assert_eq!(claim_name(&ct, &body).as_deref(), Some("arcade.arcade"));
        assert_eq!(claim_name("text/plain", b"frog.arcade"), Some("frog.arcade".into()));
        assert_eq!(claim_name("text/plain", b"frog.doge"), None);
        assert_eq!(claim_name("text/plain", b"a.b.arcade"), None);
        assert!(payload("text/plain", &[b'x'; BODY_MAX + 1]).is_none());
        assert!(inline(&[OP_RETURN, 4, b'a', b'i', b'n', b's']).is_none());
    }

    /// Names are ASCII: case folds as ASCII does, and a name with any other character is no name here (its lowercase
    /// would depend on the toolchain's Unicode tables).
    #[test]
    fn names_fold_ascii_case_and_refuse_other_letters() {
        assert_eq!(claim_name("text/plain", b"FROG.Arcade"), Some("frog.arcade".into()));
        assert_eq!(claim_name("Text/Plain; charset=utf-8", b"  frog.arcade  "), Some("frog.arcade".into()));
        assert_eq!(claim_name("application/json", br#"{"p":"dns","op":"reg","name":"Frog-1.ARCADE"}"#), Some("frog-1.arcade".into()));
        // The Kelvin sign lowercases to an ASCII k, a capital sharp s to two letters, full-width letters to ASCII ones.
        for odd in ["fro\u{212a}.arcade", "stra\u{1e9e}e.arcade", "\u{ff46}rog.arcade", "fr\u{f6}g.arcade", "frog.arcad\u{0415}"] {
            assert_eq!(claim_name("text/plain", odd.as_bytes()), None, "{odd}");
            let json = serde_json::json!({"p": "dns", "op": "reg", "name": odd}).to_string();
            assert_eq!(claim_name("application/json", json.as_bytes()), None, "{odd}");
            let rec = serde_json::json!({"p": "mesh", "name": odd, "pages": {"/": "hi"}}).to_string();
            assert!(record_of(rec.as_bytes()).is_none(), "{odd}");
        }
        assert_eq!(claim_name("text/pla\u{131}n", b"frog.arcade"), None);
        let rec = |name: &str| serde_json::json!({"p": "mesh", "name": name, "pages": {"/": "caf\u{e9}"}}).to_string();
        assert_eq!(record_of(rec("Frog.ARCADE").as_bytes()).map(|r| r.name), Some("frog.arcade".into()), "a page's text may be any text");
        assert!(record_of(rec("frog.doge").as_bytes()).is_none());
    }

    #[test]
    fn ids_read_back() {
        let mut t = [0u8; 32];
        t[0] = 0xab;
        let id = id_text(&t, 3);
        assert!(sites::is_inscription_id(&id));
        assert_eq!(parse_id(&id), Some((t, 3)));
    }
}
