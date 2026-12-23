//! .arcade names, sites, deploys, launches and mints over Arcade inscriptions (INSC), ARCADE chains only
//! (~/app-protocol/INSC-NAMES-DEPLOY.md; the user's rule of 2026-12-07: one kind of inscription per chain, and names,
//! sites, collections and launches are index protocols that read it).
//!
//! It reads each block's own ledger digest rows (`engine::ROWS`, written by the ledger in the same commit and kept per
//! height), so a walk behind the tip reads exactly what a live block did:
//!
//! - `inscription|itx|number|creator|pos|ctype|total|sha|chunks`: an inscription is born. A one-piece text/plain or
//!   JSON one is read from the transaction that completed it (position `pos` in the block).
//! - `inscription_move|txid|insc|from|to|pos|how`: an inscription changes owner.
//!
//! **The rows are text, and one field of them is the inscriber's to choose** (the content type: up to 255 raw bytes,
//! `|` and newlines included), so they are never split into lines and believed (review of PR 116, 2026-12-07: a
//! content type of `x\ninscription_move|0|<a claim>|a|<me>|0|t` read as a move and took the name; an
//! `inscription|…` line in it made anyone the "creator" of a deploy or a launch). [`events`] walks the rows from the
//! front instead. A row that begins `inscription|<id>|` must be, byte for byte, the row the ledger writes for the
//! inscription `<id>` it keeps (`engine::INSCRIPTION`: creator, height, position, content type, length, hash and
//! pieces never change once written; only `owner` does, and it isn't read), and all of it is taken as that one row,
//! whatever its content type holds. Every other row has no free text (ids, numbers, addresses, hex), ends at its
//! newline, and a move is exactly its seven fields. A block whose rows don't read this way is not guessed at: the
//! index stops there ([`hole`]) and is made again at the next start.
//!
//! It never reads a block the ledger hasn't: the ledger's own progress is checked in the same write, and a block
//! found ahead of it stops the index the same way (before, it found no rows, read nothing and moved on for good).
//!
//! An inscription's id here is its txid (64 hex); "<txid>i0" is taken as the same id, so JSON written the ord way
//! names it too.
//!
//! The index is `inscnames.v4` (tables `sites.in4.*`) since subnames (v3: a name changing hands empties its site; v2:
//! since these rules); an arcade that kept an older one walks ARCADE again.
//!
//! **Subnames are their parent's** (the user's rules, 2026-12-13: a subdomain is valid only while its wallet holds the
//! main domain; a sale of the domain transfers the rights to the content assembled under the name, and its new owner
//! must be able to keep the site exactly as it was without every subdomain inscription being sent along).
//! `docs.frog.arcade` has no claim of its own: it is part of `frog.arcade`, its holder is `frog.arcade`'s holder, and
//! it moves with it.
//! - **A subname exists when the parent's side deploys it**: a deploy (or record) named `docs.frog.arcade` counts when
//!   its maker held `frog.arcade` then, or was a deploy key of `frog.arcade`, or a deploy key of that subname only
//!   (added by the parent's holder). One level only; a claim inscription of a subname is nothing.
//! - **When the parent changes hands**, the parent and every subname go dark (a `moved` row each) and every deploy key
//!   of them is dropped, as for any name.
//! - **Adopt: the new holder keeps the whole site with one inscription.** `{"p":"deploy","v":2,"name":"frog.arcade",
//!   "adopt":"<the deploy that was the site when it moved>","drop"?:["blog"]}` from the parent's holder (not a key)
//!   brings back the parent's last site and each dark subname's last site (those in `drop` stay dark), as rows of its own
//!   (`adopted`: the adopt's id). Files and deploys are served by id whoever made them; the adopt is the new holder
//!   saying they stand behind them, so the Explorer shows who made each deploy and who adopted it. An adopt naming
//!   anything else counts for nothing; a subname the new holder already deployed keeps its own deploy.
//!
//! **A name that changes hands has no site until its new holder deploys** (2026-12-07): the move is kept in the name's
//! history as a `moved` row at its height and position, and the site is the newest row only when that row is a record
//! or deploy. Blocks and mounted deploys are served by id whoever holds anything, so a library mounted by its deploy id
//! keeps working through any sale.
//!
//! | Body | Rule |
//! | --- | --- |
//! | `x.arcade`, or `{"p":"dns","op":"reg","name":"x.arcade"}` | a claim: the first in chain order wins for good; the holder is that inscription's owner |
//! | `{"p":"mesh", ...}` | a v1 site record: counts when its creator held the name then |
//! | `{"p":"deploy","v":2,"name",...}` | counts when its creator held the name then, or was its deploy key then; the newest that counts is the site |
//! | `{"p":"deploy-key","name","key","op":"add"/"remove"}` | made by the holder: lets `key` deploy for the name; every key of a name is dropped for good when the name changes hands (it does not come back if the name returns) |
//! | `{"p":"launch",...}` / `{"p":"mint","l"}` | as `launchpad`: the maker is the creator, who must have made the manifest; a mint pays the price in its own transaction |

use crate::arcnames;
use crate::extract::{class_b_marker, detect_class, extract, Prevout};
use crate::launchpad;
use crate::payload::{decode, Msg};
use arcade_chain::params::ChainParams;
use arcade_chaindb::undo::Logged;
use arcade_chaindb::{BlockCtx, ChainDb, Indexer};
use arcade_store::{KeyBuf, Result, TableDef};
use serde_json::{json, Value};

pub const INDEX: &str = "inscnames.v4";
pub const CLAIM: &str = "sites.in4.claim"; // C|name -> claim id
pub const NAME_OF: &str = "sites.in4.nameof"; // C|claim id -> name (the winning claims only)
pub const OWN: &str = "sites.in4.own"; // C|id -> owner (claims and mints)
pub const BORN: &str = "sites.in4.born"; // C|id -> {creator, ct, h, n} (every inscription: who made what)
pub const SITE: &str = "sites.in4.site"; // C|name|h|pos -> {id, kind: "record"|"deploy", adopted?} or {kind: "moved", to} or {kind: "dropped", by}
pub const KEY: &str = "sites.in4.key"; // C|name|address -> the holder who added it (removed, or the name moved: no row)
pub const SUBS: &str = "sites.in4.subs"; // C|parent|0|label -> "" (every subname that has had a site row or deploy key)
pub const LAUNCH: &str = "sites.in4.launch"; // C|'l'|id -> terms JSON + minted; C|'m'|manifest -> launch id
pub const MINT: &str = "sites.in4.mint"; // C|'i'|id -> {l, n}; C|'n'|launch|n -> id; C|'a'|launch|addr -> count; C|'p'|launch|j -> item
pub const HOLE: &str = "sites.in4.hole"; // C -> the first height not read (u32 BE): the index stopped there
const TABLES: [&str; 10] = [CLAIM, NAME_OF, OWN, BORN, SITE, KEY, SUBS, LAUNCH, MINT, HOLE];
/// The index and tables of before (v1: rows split into lines and believed). Nothing reads them; a start deletes them.
pub const OLD: (&str, [&str; 7]) = ("inscnames.v1", ["sites.in1.claim", "sites.in1.own", "sites.in1.born", "sites.in1.site", "sites.in1.key", "sites.in1.launch", "sites.in1.mint"]);
/// The most one piece of an INSC inscription holds (engine: capacity 7,646 − 18).
pub const ONE_PIECE: u64 = 7_628;

/// The ARCADE chains (testnet while tried).
pub fn runs_on(p: &ChainParams) -> bool {
    p.key == "arctest"
}

/// An id as kept here: the txid, lowercase ("<txid>i0" and "<txid>" are the same inscription).
pub fn norm(id: &str) -> String {
    let id = id.trim().to_lowercase();
    match id.strip_suffix("i0") {
        Some(t) if t.len() == 64 => t.to_string(),
        _ => id,
    }
}

fn k(c: u16) -> KeyBuf {
    KeyBuf::new().u16(c)
}

/// The body of the one-piece INSC inscription `id` that the transaction at `pos` completed, sent by `creator`: its
/// first `total` bytes, as the ledger keeps it. None when that transaction isn't that inscription (its txid is the id,
/// its sender the creator, its content type `ct`).
fn body_in(p: &ChainParams, ctx: &BlockCtx, b: &Born) -> Option<Vec<u8>> {
    let tx = ctx.block.txs.get(b.pos)?;
    if tx.txid.to_hex() != b.id {
        return None;
    }
    let marker = class_b_marker(p);
    detect_class(tx, &marker, p)?;
    let prev: Vec<Prevout> = ctx.prevouts.get(b.pos)?.iter().map(|x| Prevout { value: x.value, script: x.script.clone() }).collect();
    let atx = extract(tx, &prev, p)?.ok()?;
    if atx.sender != b.creator {
        return None;
    }
    let Msg::AnyData(data) = decode(&atx.payload).ok()?.msg else { return None };
    // "INSC" 1 1 | id8 | countdown u16 | clen u16 | body: one piece is countdown 0 holding the whole manifest stream.
    if data.len() < 18 || &data[..4] != b"INSC" || data[5] != 1 || u16::from_be_bytes([data[14], data[15]]) != 0 {
        return None;
    }
    let clen = u16::from_be_bytes([data[16], data[17]]) as usize;
    let mut m = crate::engine::manifest(data.get(18..18 + clen)?).ok()?;
    if m.ctype != b.ct || m.total as u64 != b.total || m.content.len() < m.total as usize {
        return None;
    }
    // The ledger keeps the first `total` bytes (what the hash covers); bytes after them are not the inscription.
    m.content.truncate(m.total as usize);
    Some(m.content)
}

/// An inscription born in a block, as the ledger wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Born {
    pub id: String,
    pub number: u64,
    pub creator: String,
    pub pos: usize,
    pub ct: String,
    pub total: u64,
    pub chunks: u64,
}

/// What a block's rows say that this index reads, in the ledger's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Born(Born),
    /// An inscription went to a new owner.
    Move { id: String, to: String, pos: u32 },
}

fn is_id(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
}

/// The births and moves in the rows the ledger wrote for block `h`. `insc(id)` answers the ledger's own record of an
/// inscription (`engine::INSCRIPTION`). None when the rows don't read (see the module's notes): never a guess.
///
/// A birth row is taken whole, by rebuilding it from the ledger's record and comparing every byte, so nothing inside
/// a content type is ever read as a row of its own. Every other row ends at its newline.
pub fn events<E>(rows: &[u8], h: u32, insc: impl Fn(&str) -> std::result::Result<Option<Value>, E>) -> std::result::Result<Option<Vec<Event>>, E> {
    let Ok(mut rest) = std::str::from_utf8(rows) else { return Ok(None) };
    let mut out = Vec::new();
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("inscription|") {
            let Some(id) = after.get(..64).filter(|id| is_id(id) && after.as_bytes().get(64) == Some(&b'|')) else { return Ok(None) };
            let Some(v) = insc(id)? else { return Ok(None) };
            let (Some(number), Some(creator), Some(pos), Some(ct), Some(total), Some(sha), Some(chunks)) =
                (v["number"].as_u64(), v["creator"].as_str(), v["position"].as_u64(), v["content_type"].as_str(), v["content_len"].as_u64(), v["sha256"].as_str(), v["chunks"].as_u64())
            else {
                return Ok(None);
            };
            let row = format!("inscription|{id}|{number}|{creator}|{pos}|{ct}|{total}|{sha}|{chunks}\n");
            if v["block_height"].as_u64() != Some(h as u64) || !rest.starts_with(&row) {
                return Ok(None);
            }
            out.push(Event::Born(Born { id: id.to_string(), number, creator: creator.to_string(), pos: pos as usize, ct: ct.to_string(), total, chunks }));
            rest = &rest[row.len()..];
            continue;
        }
        let Some(end) = rest.find('\n') else { return Ok(None) };
        let line = &rest[..end];
        rest = &rest[end + 1..];
        if line.starts_with("inscription_move|") {
            let f: Vec<&str> = line.split('|').collect();
            if f.len() != 7 || !is_id(f[2]) || f[4].is_empty() {
                return Ok(None);
            }
            let Ok(pos) = f[5].parse::<u32>() else { return Ok(None) };
            out.push(Event::Move { id: f[2].to_string(), to: f[4].to_string(), pos });
        }
    }
    Ok(Some(out))
}

fn get_json(l: &Logged, t: &str, key: &[u8]) -> Result<Option<Value>> {
    Ok(l.get(t, key)?.and_then(|b| serde_json::from_slice(&b).ok()))
}

fn owner_of(l: &Logged, c: u16, id: &str) -> Result<Option<String>> {
    Ok(l.get(OWN, &k(c).bytes(id.as_bytes()).done())?.and_then(|b| String::from_utf8(b).ok()))
}

/// The name that holds `name`: its parent for a subname, else itself.
fn top(name: &str) -> &str {
    arcnames::parent_name(name).unwrap_or(name)
}

/// The labels of a parent's subnames that have had a site row or a deploy key.
fn subs_in(l: &Logged, c: u16, parent: &str) -> Result<Vec<String>> {
    let pre = k(c).bytes(parent.as_bytes()).u8(0).done();
    Ok(l.scan(SUBS, &pre)?.into_iter().filter_map(|(kk, _)| String::from_utf8(kk.get(pre.len()..)?.to_vec()).ok()).collect())
}

/// A name goes dark: its deploy keys are dropped for good and a `moved` row is its newest.
fn go_dark(l: &Logged, c: u16, name: &str, h: u32, pos: u32, to: &str) -> Result<()> {
    for (kk, _) in l.scan(KEY, &k(c).bytes(name.as_bytes()).u8(0).done())? {
        l.del(KEY, &kk)?;
    }
    l.put(SITE, &k(c).bytes(name.as_bytes()).u8(0).u32(h).u32(pos).done(), json!({"kind": "moved", "to": to}).to_string().as_bytes())
}

/// The site a dark name had before it went dark: its newest row is `moved`, and this is the newest row before the
/// `moved` rows in a row. None when it isn't dark, had no site, or an adopt dropped it.
fn before_dark(l: &Logged, c: u16, name: &str) -> Result<Option<Value>> {
    let rows = l.scan(SITE, &k(c).bytes(name.as_bytes()).u8(0).done())?;
    let mut newest_first = rows.iter().rev().filter_map(|(_, v)| serde_json::from_slice::<Value>(v).ok());
    match newest_first.next() {
        Some(x) if x["kind"] == "moved" => Ok(newest_first.find(|x| x["kind"] != "moved").filter(|x| x["kind"] != "dropped")),
        _ => Ok(None),
    }
}

fn holder_of(l: &Logged, c: u16, name: &str) -> Result<Option<String>> {
    match l.get(CLAIM, &k(c).bytes(name.as_bytes()).done())?.and_then(|b| String::from_utf8(b).ok()) {
        Some(cid) => owner_of(l, c, &cid),
        None => Ok(None),
    }
}

pub struct InscNamesIndexer;

/// How far the ledger has read this chain, as the write in hand sees it (the ledger's block of a live commit
/// included: it is connected first).
fn ledger_at(l: &Logged, c: u16) -> Result<Option<u32>> {
    use arcade_chaindb::schema::{k_state, STATE};
    let name = Indexer::name(&crate::engine::LedgerIndexer);
    Ok(l.get(STATE, &k_state(c, &format!("ix:{name}")))?.and_then(|v| Some(u32::from_be_bytes(v.get(..4)?.try_into().ok()?))))
}

/// Stop the index at `h`: nothing from here on is read until it is made again (arcaded does at its next start).
/// Undo-logged like every row, so a reorg that takes the block back takes this back too.
fn stop_at(l: &Logged, c: u16, h: u32, why: &str) -> Result<()> {
    eprintln!("inscnames: stopped at block {h} ({why}); .arcade names and launches stay as of block {} until the index is made again at the next start", h.saturating_sub(1));
    l.put(HOLE, &k(c).done(), &h.to_be_bytes())
}

impl Indexer for InscNamesIndexer {
    fn name(&self) -> &'static str {
        INDEX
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
        // Stopped earlier: a block read after one that wasn't would decide names without what came before.
        if l.get(HOLE, &k(c).done())?.is_some() {
            return Ok(());
        }
        // Before the ledger's first block there are no rows to read.
        if h < Indexer::start_height(&crate::engine::LedgerIndexer, p) {
            return Ok(());
        }
        // The ledger hasn't read this block: its rows aren't written yet, and "no rows" would be read as "nothing
        // happened" and never looked at again (review of PR 116: the index got ahead of a ledger that was being made
        // again, and skipped those blocks for good).
        if ledger_at(l, c)?.is_none_or(|at| at < h) {
            return stop_at(l, c, h, "the ledger hasn't read this block yet");
        }
        let Some(rows) = l.get(crate::engine::ROWS, &k(c).u32(h).done())? else { return Ok(()) };
        let insc = |id: &str| get_json(l, crate::engine::INSCRIPTION, &k(c).bytes(id.as_bytes()).done());
        let Some(evs) = events(&rows, h, insc)? else {
            return stop_at(l, c, h, "the ledger's rows for it don't read");
        };
        // In the order the ledger made them (the block's transaction order).
        for ev in evs {
            match ev {
                Event::Born(b) => {
                    l.put(BORN, &k(c).bytes(b.id.as_bytes()).done(), json!({"creator": b.creator, "ct": b.ct, "h": h, "n": b.number}).to_string().as_bytes())?;
                    let base = b.ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                    if b.chunks != 1 || b.total > ONE_PIECE || !(base == "text/plain" || base == "application/json") {
                        continue;
                    }
                    let Some(body) = body_in(p, ctx, &b) else { continue };
                    born(l, c, h, b.pos, &b.id, &b.creator, &b.ct, &body, ctx, p)?;
                }
                Event::Move { id, to, pos } => {
                    let key = k(c).bytes(id.as_bytes()).done();
                    if l.get(OWN, &key)?.is_none() {
                        continue;
                    }
                    l.put(OWN, &key, to.as_bytes())?;
                    // A name that changes hands loses its deploy keys for good: the new holder never added them, and
                    // they don't come back if the name returns to the holder who did.
                    // And its site goes dark until the new holder deploys or adopts it (later in this block counts), and
                    // so does every subname of it: they are the name's and move with it.
                    if let Some(name) = l.get(NAME_OF, &key)?.and_then(|b| String::from_utf8(b).ok()) {
                        go_dark(l, c, &name, h, pos, &to)?;
                        for label in subs_in(l, c, &name)? {
                            go_dark(l, c, &format!("{label}.{name}"), h, pos, &to)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn born(l: &Logged, c: u16, h: u32, pos: usize, id: &str, creator: &str, ct: &str, body: &[u8], ctx: &BlockCtx, p: &ChainParams) -> Result<()> {
    // A claim: the first in chain order wins, for good. (A subname has no claim: it is its parent's.)
    if let Some(name) = arcnames::claim_name(ct, body) {
        let key = k(c).bytes(name.as_bytes()).done();
        if l.get(CLAIM, &key)?.is_none() {
            l.put(CLAIM, &key, id.as_bytes())?;
            l.put(NAME_OF, &k(c).bytes(id.as_bytes()).done(), name.as_bytes())?;
            l.put(OWN, &k(c).bytes(id.as_bytes()).done(), creator.as_bytes())?;
        }
        return Ok(());
    }
    let Ok(v) = serde_json::from_slice::<Value>(body) else { return Ok(()) };
    // A name of one label, or a subname of one (`docs.frog.arcade`).
    let name = || {
        let n = v["name"].as_str()?.trim().to_ascii_lowercase();
        let ok = match arcnames::parent_name(&n) {
            Some(parent) => arcnames::claim_name("text/plain", parent.as_bytes()).as_deref() == Some(parent) && arcnames::sub_label(&n[..n.len() - parent.len() - 1]),
            None => n.ends_with(arcnames::ENDING),
        };
        ok.then_some(n)
    };
    // The holder of the name (of a subname: of its parent).
    let holds = |name: &str| -> Result<bool> { Ok(holder_of(l, c, top(name))?.as_deref() == Some(creator)) };
    let site_row = |name: &str, row: Value| -> Result<()> {
        if let Some(parent) = arcnames::parent_name(name) {
            l.put(SUBS, &k(c).bytes(parent.as_bytes()).u8(0).bytes(name[..name.len() - parent.len() - 1].as_bytes()).done(), b"")?;
        }
        l.put(SITE, &k(c).bytes(name.as_bytes()).u8(0).u32(h).u32(pos as u32).done(), row.to_string().as_bytes())
    };
    match v["p"].as_str() {
        Some("mesh") => {
            if let Some(n) = name().filter(|n| holds(n).unwrap_or(false)) {
                site_row(&n, json!({"id": id, "kind": "record"}))?;
            }
        }
        Some("deploy") if v["v"] == 2 => {
            let Some(n) = name() else { return Ok(()) };
            // Adopt: the new holder of a name that changed hands brings back its site and its subnames' sites.
            if v["adopt"].as_str().is_some_and(|a| !a.trim().is_empty()) {
                if arcnames::parent_name(&n).is_none() && holds(&n)? {
                    adopt(l, c, &n, &v, id, &site_row)?;
                }
                return Ok(());
            }
            // A deploy key is the holder's who added it: its row goes when the name moves (the check that the adder
            // still holds the name stays as a second lock). A subname also takes its parent's keys.
            let holder = holder_of(l, c, top(&n))?;
            let key_of = |name: &str| -> Result<bool> {
                let added_by = l.get(KEY, &k(c).bytes(name.as_bytes()).u8(0).bytes(creator.as_bytes()).done())?;
                Ok(holder.is_some() && added_by.as_deref() == holder.as_deref().map(str::as_bytes))
            };
            if holds(&n)? || key_of(&n)? || (n != top(&n) && key_of(top(&n))?) {
                site_row(&n, json!({"id": id, "kind": "deploy"}))?;
            }
        }
        Some("deploy-key") => {
            let (Some(n), Some(key)) = (name(), v["key"].as_str()) else { return Ok(()) };
            if !holds(&n)? {
                return Ok(());
            }
            let kk = k(c).bytes(n.as_bytes()).u8(0).bytes(key.trim().as_bytes()).done();
            // A subname's key is dropped when its parent moves: the parent knows its subname from here on.
            if let Some(parent) = arcnames::parent_name(&n) {
                l.put(SUBS, &k(c).bytes(parent.as_bytes()).u8(0).bytes(n[..n.len() - parent.len() - 1].as_bytes()).done(), b"")?;
            }
            match v["op"].as_str() {
                Some("remove") => l.del(KEY, &kk)?,
                _ => l.put(KEY, &kk, creator.as_bytes())?,
            }
        }
        Some("launch") => launch(l, c, h, id, &v, creator)?,
        Some("mint") => {
            if let Some(lid) = launchpad::mint_of_body(&v) {
                let tx = &ctx.block.txs[pos];
                let outputs: Vec<(usize, Option<String>, u64)> =
                    tx.outputs.iter().enumerate().map(|(n, o)| (n, crate::address::wallet_address_of(&o.script_pubkey, p), o.value)).collect();
                mint(l, c, h, id, &norm(&lid), creator, &outputs, &launchpad::seed(&ctx.block.id.0, &tx.txid.0))?;
            }
        }
        _ => {}
    }
    Ok(())
}

/// An adopt by `name`'s holder: when `name` is dark and the site it had then is `adopt`, that site is back, and so is
/// each dark subname's, as rows of this adopt's; those in `drop` get a `dropped` row and stay dark. Anything else:
/// nothing.
fn adopt(l: &Logged, c: u16, name: &str, v: &Value, id: &str, site_row: &dyn Fn(&str, Value) -> Result<()>) -> Result<()> {
    let Some(want) = v["adopt"].as_str().map(norm) else { return Ok(()) };
    let Some(was) = before_dark(l, c, name)? else { return Ok(()) };
    if was["id"].as_str().map(norm).as_deref() != Some(want.as_str()) {
        return Ok(());
    }
    let back = |x: &Value| json!({"id": x["id"], "kind": x["kind"], "adopted": id});
    site_row(name, back(&was))?;
    let drop: Vec<String> = v["drop"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(|s| s.trim().to_ascii_lowercase())).collect()).unwrap_or_default();
    for label in subs_in(l, c, name)? {
        let sub = format!("{label}.{name}");
        if let Some(x) = before_dark(l, c, &sub)? {
            // Dropped: it stays dark, and a later adopt of this site doesn't bring it back either.
            site_row(&sub, if drop.contains(&label) { json!({"kind": "dropped", "by": id}) } else { back(&x) })?;
        }
    }
    Ok(())
}

/// A launch counts when its creator made the manifest it names, its terms read, and it is the manifest's first.
fn launch(l: &Logged, c: u16, h: u32, id: &str, v: &Value, creator: &str) -> Result<()> {
    let Some(t) = launchpad::terms(v) else { return Ok(()) };
    let man = norm(&t.manifest);
    let made_by = get_json(l, BORN, &k(c).bytes(man.as_bytes()).done())?.and_then(|b| b["creator"].as_str().map(String::from));
    let mk = k(c).u8(b'm').bytes(man.as_bytes()).done();
    if made_by.as_deref() != Some(creator) || l.get(LAUNCH, &mk)?.is_some() || t.slots.is_some() {
        return Ok(());
    }
    l.put(LAUNCH, &k(c).u8(b'l').bytes(id.as_bytes()).done(), launchpad::row(&t, creator, h).to_string().as_bytes())?;
    l.put(LAUNCH, &mk, id.as_bytes())
}

/// A mint counts when it passes `launchpad::check` (the price paid to the payee in its own transaction; no slots on
/// Arcade inscriptions yet); it takes the item the block picks.
#[allow(clippy::too_many_arguments)]
fn mint(l: &Logged, c: u16, h: u32, id: &str, lid: &str, creator: &str, outputs: &[(usize, Option<String>, u64)], seed: &[u8; 32]) -> Result<()> {
    let lk = k(c).u8(b'l').bytes(lid.as_bytes()).done();
    let Some(mut t) = get_json(l, LAUNCH, &lk)? else { return Ok(()) };
    let pay = t["pay"].as_str().unwrap_or("").to_string();
    // What the transaction pays the payee (any address kind). A minter who is the payee pays themselves.
    let paid: u64 = launchpad::paid(outputs.iter().cloned(), None, &pay);
    let ak = k(c).u8(b'a').bytes(lid.as_bytes()).u8(0).bytes(creator.as_bytes()).done();
    let mine: u64 = l.get(MINT, &ak)?.and_then(|b| std::str::from_utf8(&b).ok()?.parse().ok()).unwrap_or(0);
    if launchpad::check(&t, h, mine, paid, false).is_err() {
        return Ok(());
    }
    let (minted, supply) = (t["minted"].as_u64().unwrap_or(0), t["supply"].as_u64().unwrap_or(0));
    let pk = |j: u64| k(c).u8(b'p').bytes(lid.as_bytes()).u8(0).u32(j as u32).done();
    let read = |j: u64| -> Result<Option<u64>> { Ok(l.get(MINT, &pk(j))?.and_then(|b| Some(u32::from_be_bytes(b.as_slice().try_into().ok()?) as u64))) };
    let n = launchpad::take(seed, minted, supply, read, |j, item| l.put(MINT, &pk(j), &(item as u32).to_be_bytes()))?;
    l.put(MINT, &k(c).u8(b'n').bytes(lid.as_bytes()).u8(0).u32(n as u32).done(), id.as_bytes())?;
    l.put(MINT, &k(c).u8(b'i').bytes(id.as_bytes()).done(), json!({"l": lid, "n": n}).to_string().as_bytes())?;
    l.put(MINT, &ak, (mine + 1).to_string().as_bytes())?;
    l.put(OWN, &k(c).bytes(id.as_bytes()).done(), creator.as_bytes())?;
    t["minted"] = json!(minted + 1);
    l.put(LAUNCH, &lk, t.to_string().as_bytes())
}

// ---------------- reading ----------------

/// The height the index stopped at, when it did (the ledger was behind it, or a block's rows didn't read): what it
/// answers is as of the block before, and arcaded makes it again at its next start.
pub fn hole(db: &ChainDb, c: u16) -> Option<u32> {
    rget(db, c, HOLE, &k(c).done()).and_then(|v| Some(u32::from_be_bytes(v.get(..4)?.try_into().ok()?)))
}

fn rget(db: &ChainDb, c: u16, t: &str, key: &[u8]) -> Option<Vec<u8>> {
    db.store(c).read(|r| r.get(t, key)).ok().flatten()
}

/// A name's claim id and holder (the claim's owner now).
pub fn claim(db: &ChainDb, c: u16, name: &str) -> Option<(String, Option<String>)> {
    let id = String::from_utf8(rget(db, c, CLAIM, &k(c).bytes(name.to_ascii_lowercase().as_bytes()).done())?).ok()?;
    let owner = rget(db, c, OWN, &k(c).bytes(id.as_bytes()).done()).and_then(|b| String::from_utf8(b).ok());
    Some((id, owner))
}

/// Every record and deploy that counted for a name, newest first: [{id, kind, h}].
pub fn history(db: &ChainDb, c: u16, name: &str) -> Vec<Value> {
    let pre = k(c).bytes(name.to_ascii_lowercase().as_bytes()).u8(0).done();
    let rows = db.store(c).read(|r| r.scan_prefix(SITE, &pre)).unwrap_or_default();
    let mut out: Vec<Value> = rows
        .into_iter()
        .filter_map(|(key, v)| {
            let mut x: Value = serde_json::from_slice(&v).ok()?;
            x["h"] = json!(u32::from_be_bytes(key.get(pre.len()..pre.len() + 4)?.try_into().ok()?));
            Some(x)
        })
        .collect();
    out.reverse();
    out
}

/// The name's site now: its newest counting deploy or record {id, kind, h, adopted?}; none when the name changed hands
/// since (until its new holder deploys or adopts), and none for a subname whose parent isn't claimed.
pub fn site(db: &ChainDb, c: u16, name: &str) -> Option<Value> {
    if !counts_now(db, c, name) {
        return None;
    }
    history(db, c, name).into_iter().next().filter(|x| x["kind"] != "moved" && x["kind"] != "dropped")
}

/// Whether a name counts now: a name of one label whenever it is claimed; a subname whenever its parent is (its holder
/// is the parent's holder).
pub fn counts_now(db: &ChainDb, c: u16, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    claim(db, c, arcnames::parent_name(&name).unwrap_or(&name)).is_some()
}

/// Who holds a name now: of a subname, its parent's holder.
pub fn holder(db: &ChainDb, c: u16, name: &str) -> Option<String> {
    let name = name.to_ascii_lowercase();
    claim(db, c, arcnames::parent_name(&name).unwrap_or(&name)).and_then(|x| x.1)
}

/// For a subname, its parent: {name, claimed, holder}. None for a name of one label.
pub fn parent_of(db: &ChainDb, c: u16, name: &str) -> Option<Value> {
    let name = name.to_ascii_lowercase();
    let parent = arcnames::parent_name(&name)?;
    let pc = claim(db, c, parent);
    Some(json!({"name": parent, "claimed": pc.is_some(), "holder": pc.and_then(|x| x.1)}))
}

/// The subnames of a name that have had a site or a deploy key, by label: ["blog.frog.arcade", "docs.frog.arcade"].
pub fn subnames(db: &ChainDb, c: u16, name: &str) -> Vec<String> {
    let name = name.to_ascii_lowercase();
    let pre = k(c).bytes(name.as_bytes()).u8(0).done();
    db.store(c)
        .read(|r| r.scan_prefix(SUBS, &pre))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, _)| Some(format!("{}.{name}", String::from_utf8(key.get(pre.len()..)?.to_vec()).ok()?)))
        .collect()
}

/// Every claimed name: [(name, claim id)].
pub fn names(db: &ChainDb, c: u16) -> Vec<(String, String)> {
    let pre = k(c).done();
    db.store(c)
        .read(|r| r.scan_prefix(CLAIM, &pre))
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, v)| Some((String::from_utf8(key.get(2..)?.to_vec()).ok()?, String::from_utf8(v).ok()?)))
        .collect()
}

/// The names an address holds now.
pub fn names_of(db: &ChainDb, c: u16, address: &str) -> Vec<String> {
    names(db, c).into_iter().filter(|(_, id)| rget(db, c, OWN, &k(c).bytes(id.as_bytes()).done()).as_deref() == Some(address.as_bytes())).map(|(n, _)| n).collect()
}

/// Whether `address` may deploy for `name` now: its holder (a subname's: its parent's), one of its deploy keys, or (for a
/// subname) one of its parent's.
pub fn may_deploy(db: &ChainDb, c: u16, name: &str, address: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let Some(holder) = holder(db, c, &name) else { return false };
    let key_of = |n: &str| rget(db, c, KEY, &k(c).bytes(n.as_bytes()).u8(0).bytes(address.as_bytes()).done()).as_deref() == Some(holder.as_bytes());
    holder == address || key_of(&name) || arcnames::parent_name(&name).is_some_and(key_of)
}

/// A launch's row (terms, by, h, minted) and id.
pub fn launch_info(db: &ChainDb, c: u16, id: &str) -> Option<Value> {
    let id = norm(id);
    let mut v: Value = serde_json::from_slice(&rget(db, c, LAUNCH, &k(c).u8(b'l').bytes(id.as_bytes()).done())?).ok()?;
    v["id"] = json!(id);
    Some(v)
}

/// Who holds a claim or a mint now (None for any other inscription: this index follows only those).
pub fn owner_now(db: &ChainDb, c: u16, id: &str) -> Option<String> {
    rget(db, c, OWN, &k(c).bytes(norm(id).as_bytes()).done()).and_then(|b| String::from_utf8(b).ok())
}

/// The launch that counts for a manifest.
pub fn launch_of(db: &ChainDb, c: u16, manifest: &str) -> Option<String> {
    String::from_utf8(rget(db, c, LAUNCH, &k(c).u8(b'm').bytes(norm(manifest).as_bytes()).done())?).ok()
}

/// A launch's mints from item `from`, at most `most`: [{n, id, owner}].
pub fn mints(db: &ChainDb, c: u16, lid: &str, from: u32, most: usize) -> Vec<Value> {
    let pre = k(c).u8(b'n').bytes(norm(lid).as_bytes()).u8(0).done();
    let rows = db.store(c).read(|r| r.scan_prefix(MINT, &pre)).unwrap_or_default();
    rows.into_iter()
        .filter_map(|(key, id)| {
            let n = u32::from_be_bytes(key.get(pre.len()..pre.len() + 4)?.try_into().ok()?);
            let id = String::from_utf8(id).ok()?;
            (n >= from).then(|| json!({"n": n, "id": id, "owner": rget(db, c, OWN, &k(c).bytes(id.as_bytes()).done()).and_then(|b| String::from_utf8(b).ok())}))
        })
        .take(most)
        .collect()
}

/// Items of a launch not minted yet, at most `most`.
pub fn not_minted(db: &ChainDb, c: u16, lid: &str, most: usize) -> Vec<u64> {
    let lid = norm(lid);
    let Some(t) = launch_info(db, c, &lid) else { return Vec::new() };
    let read = |j: u64| -> std::result::Result<Option<u64>, ()> {
        Ok(rget(db, c, MINT, &k(c).u8(b'p').bytes(lid.as_bytes()).u8(0).u32(j as u32).done()).and_then(|b| Some(u32::from_be_bytes(b.as_slice().try_into().ok()?) as u64)))
    };
    launchpad::not_minted(t["minted"].as_u64().unwrap_or(0), t["supply"].as_u64().unwrap_or(0), most, read).unwrap_or_default()
}

/// A mint that counts: (launch, item).
pub fn mint_of(db: &ChainDb, c: u16, id: &str) -> Option<(String, u64)> {
    let v: Value = serde_json::from_slice(&rget(db, c, MINT, &k(c).u8(b'i').bytes(norm(id).as_bytes()).done())?).ok()?;
    Some((v["l"].as_str()?.to_string(), v["n"].as_u64()?))
}

/// How many mints of launch `lid` count for `address` as their creator: what `per` is checked against. Mints it has
/// since sent away count too (the rule counts mints made, not mints held), so this, never a count of what a wallet
/// holds now, says whether one more would count.
pub fn mints_by(db: &ChainDb, c: u16, lid: &str, address: &str) -> u64 {
    rget(db, c, MINT, &k(c).u8(b'a').bytes(norm(lid).as_bytes()).u8(0).bytes(address.as_bytes()).done()).and_then(|b| std::str::from_utf8(&b).ok()?.parse().ok()).unwrap_or(0)
}

/// Who made an inscription (its creator), its content type and height.
pub fn born_of(db: &ChainDb, c: u16, id: &str) -> Option<Value> {
    serde_json::from_slice(&rget(db, c, BORN, &k(c).bytes(norm(id).as_bytes()).done())?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_the_ord_way_are_the_same_inscription() {
        let t = "ab".repeat(32);
        assert_eq!(norm(&format!("{t}i0")), t);
        assert_eq!(norm(&t.to_uppercase()), t);
        assert_eq!(norm(&format!("{t}i1")), format!("{t}i1"));
    }

    fn rec(id: &str, h: u32, pos: u64, creator: &str, ct: &str) -> Value {
        json!({"txid": id, "number": 4, "creator": creator, "owner": "whoever", "block_height": h, "position": pos, "content_type": ct, "content_len": 5, "sha256": "ee".repeat(32), "chunks": 1})
    }
    fn row_of(v: &Value) -> String {
        format!("inscription|{}|{}|{}|{}|{}|{}|{}|{}\n", v["txid"].as_str().unwrap(), v["number"], v["creator"].as_str().unwrap(), v["position"], v["content_type"].as_str().unwrap(), v["content_len"], v["sha256"].as_str().unwrap(), v["chunks"])
    }

    /// Review of PR 116 (2026-12-07): rows were split at newlines and `|`, and a content type holds both.
    #[test]
    fn rows_are_read_whole_and_a_content_type_is_never_a_row() {
        let (a, b, claim) = ("aa".repeat(32), "bb".repeat(32), "cc".repeat(32));
        let mv = format!("inscription_move|{}|{claim}|ann|eve|3|transfer", "00".repeat(32));
        let fake_birth = format!("inscription|{b}|9|ann|1|application/json|5|{}|1", "ee".repeat(32));
        let evil = format!("x\n{mv}\n{fake_birth}\narcade_tx|");
        let known = [rec(&a, 7, 1, "eve", &evil), rec(&b, 6, 1, "bob", "text/plain")];
        let insc = |id: &str| Ok::<_, ()>(known.iter().find(|v| v["txid"] == id).cloned());
        let rows = format!("{}arcade_tx|{a}|1|C|200|0|eve||00|1\n{mv}\n", row_of(&known[0]));
        let evs = events(rows.as_bytes(), 7, insc).unwrap().expect("the rows read");
        assert_eq!(evs.len(), 2, "{evs:?}");
        assert!(matches!(&evs[0], Event::Born(x) if x.id == a && x.creator == "eve" && x.ct == evil && x.pos == 1));
        // The one real move (a row of its own, after the birth) is read; the one inside the content type was not.
        assert_eq!(evs[1], Event::Move { id: claim.clone(), to: "eve".into(), pos: 3 });
        // Rows that don't read are never guessed at: a birth the ledger doesn't keep, one it keeps for another block
        // or with another creator, a move with a field too many, a row without its newline.
        let none = |rows: String, h: u32| assert_eq!(events(rows.as_bytes(), h, insc).unwrap(), None, "{rows:?}");
        none(format!("{fake_birth}\n"), 7);
        none(row_of(&known[1]), 7);
        none(row_of(&rec(&a, 7, 1, "ann", &evil)), 7);
        none(format!("{mv}|more\n"), 7);
        none(format!("inscription_move|x|{claim}|ann||3|transfer\n"), 7);
        none("arcade_tx|no newline".into(), 7);
        assert_eq!(events(b"", 7, insc).unwrap(), Some(vec![]));
        assert_eq!(events(b"pair_trade|x|0|1\ntag_awarded|frog|a|t|7\n", 7, insc).unwrap(), Some(vec![]));
    }
}
