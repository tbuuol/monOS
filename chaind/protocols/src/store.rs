//! The table of the protocols (one per protocol in Ord's database, `<sink name>-lean`) and its keys.
//!
//! Only what counts now (user 2026-12-24: genesis and current state, no history, for every protocol): no row per move,
//! per block or per change. Where an inscription is and who owns it stands in Ord's tables (place.rs reads it there).
//!
//! | key | value |
//! |---|---|
//! | `done` | last block processed (u32 BE) |
//! | `O` txid vout | the inscriptions on an output that this table follows (Ord's UTXO-entry format): open transfers, |
//! | | BRC2.0 inscriptions not moved yet, deploys of self-mint tokens (parents of their mints); gone when spent |
//! | p `h` | the last block's height, event hash, cumulative hash, event count of plugin p (4 + 32 + 32 + 4 bytes) |
//! | `tT` tick | token | `tB` tick 0 script | balance (available, reserved u128 BE) |
//! | `tW` len script tick | the tickers a script ever held | `tR` seq | open transfer reservation |
//! | `tn` len script seq / `tN` tick 0 seq | open reservations by sender / by ticker |
//! | `ti` seq | what a valid inscription did: kind, amount, ticker (`Did`) |
//! | `tP` id / `tG` seq / `tC` `tM` `tL` `tE` | BRC-20 on Bitcoin: predeploys, open BRC2.0 inscriptions, EVM (brc20.rs) |
//! | `nR` name / `nS` namespace | sequence number of the first registration | `nI` seq | name |
//! | `mR` height | sequence number of the first claim | `mI` seq | height |
//!
//! p = `m` (litemaps), `t` (ltc20), `n` (ltc_names). len = u16 BE length of the script.

use crate::addr::{address_of, hex, unhex};
use chaind_core::kv::{self, Env, RoTxn, RwTxn, Table};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::ops::Bound;

pub type R<T> = Result<T, String>;

fn e(x: kv::Error) -> String {
  x.to_string()
}

/// The longest key stored (the keys below were laid out for it)
pub const MAX_KEY: usize = 511;

pub struct Db {
  kv: Table,
}

impl Db {
  pub fn open(env: &Env, w: &mut RwTxn, name: &str) -> R<Db> {
    Ok(Db { kv: env.create_table(w, name).map_err(e)? })
  }

  /// A table that is there (None: there is none)
  pub fn open_there(env: &Env, name: &str) -> Option<Db> {
    env.open_table(name).map(|kv| Db { kv })
  }

  /// Its table in the database (for a RAM layer of it alone)
  pub fn table(&self) -> chaind_core::kv::Table {
    self.kv
  }

  /// A key longer than that (a query with a long text) cannot be stored, so it is not there
  pub fn get(&self, r: &RoTxn, k: &[u8]) -> R<Option<Vec<u8>>> {
    if k.len() > MAX_KEY {
      return Ok(None);
    }
    self.kv.get(r, k).map_err(e)
  }

  pub fn has(&self, r: &RoTxn, k: &[u8]) -> R<bool> {
    Ok(self.get(r, k)?.is_some())
  }

  pub fn put(&self, w: &mut RwTxn, k: &[u8], v: &[u8]) -> R<()> {
    self.kv.put(w, k, v).map_err(e)
  }

  pub fn del(&self, w: &mut RwTxn, k: &[u8]) -> R<()> {
    self.kv.delete(w, k).map_err(e)?;
    Ok(())
  }

  pub fn get_json<T: for<'a> Deserialize<'a>>(&self, r: &RoTxn, k: &[u8]) -> R<Option<T>> {
    match self.get(r, k)? {
      Some(v) => Ok(Some(serde_json::from_slice(&v).map_err(|x| format!("protocols: record unreadable: {x}"))?)),
      None => Ok(None),
    }
  }

  pub fn put_json<T: Serialize>(&self, w: &mut RwTxn, k: &[u8], v: &T) -> R<()> {
    self.put(w, k, &serde_json::to_vec(v).map_err(|x| x.to_string())?)
  }

  /// Entries from `lower` (inclusive) up to `upper`, forward or backward; the visitor ends with false
  pub fn visit(&self, r: &RoTxn, lower: Bound<&[u8]>, upper: Bound<&[u8]>, rev: bool, f: &mut dyn FnMut(&[u8], &[u8]) -> R<bool>) -> R<()> {
    let long = |x: &Bound<&[u8]>| matches!(x, Bound::Included(k) | Bound::Excluded(k) if k.len() > MAX_KEY);
    if long(&lower) || long(&upper) {
      // only query texts get this long; no stored key starts with them
      return Ok(());
    }
    let b = (lower, upper);
    if rev {
      for x in self.kv.rev_range(r, b).map_err(e)? {
        let (k, v) = x.map_err(e)?;
        if !f(&k, &v)? {
          break;
        }
      }
    } else {
      for x in self.kv.range(r, b).map_err(e)? {
        let (k, v) = x.map_err(e)?;
        if !f(&k, &v)? {
          break;
        }
      }
    }
    Ok(())
  }

  /// All entries with this prefix
  pub fn prefix(&self, r: &RoTxn, pre: &[u8], f: &mut dyn FnMut(&[u8], &[u8]) -> R<bool>) -> R<()> {
    if pre.len() > MAX_KEY {
      return Ok(());
    }
    for x in self.kv.prefix_iter(r, pre).map_err(e)? {
      let (k, v) = x.map_err(e)?;
      if !f(&k, &v)? {
        break;
      }
    }
    Ok(())
  }

  /// Entries with this prefix, backwards
  pub fn prefix_rev(&self, r: &RoTxn, pre: &[u8], f: &mut dyn FnMut(&[u8], &[u8]) -> R<bool>) -> R<()> {
    if pre.len() > MAX_KEY {
      return Ok(());
    }
    for x in self.kv.rev_prefix_iter(r, pre).map_err(e)? {
      let (k, v) = x.map_err(e)?;
      if !f(&k, &v)? {
        break;
      }
    }
    Ok(())
  }

  /// Every entry, in key order (tests compare tables with it)
  pub fn dump(&self, r: &RoTxn) -> R<Vec<(Vec<u8>, Vec<u8>)>> {
    let mut out = Vec::new();
    for x in self.kv.iter(r).map_err(e)? {
      let (k, v) = x.map_err(e)?;
      out.push((k, v));
    }
    Ok(out)
  }

  /// Drop everything (a reset: the next catch-up replays from the start height)
  pub fn clear(&self, w: &mut RwTxn) -> R<()> {
    self.kv.clear(w).map_err(e)
  }
}

/// Key from parts
pub fn k(parts: &[&[u8]]) -> Vec<u8> {
  let mut v = Vec::with_capacity(parts.iter().map(|p| p.len()).sum());
  for p in parts {
    v.extend_from_slice(p);
  }
  v
}

/// Scripts longer than this are keyed by their SHA-256 (MAX_KEY)
pub const KEY_SCRIPT_MAX: usize = 256;

/// A script as a key part: its length in front (so a shorter script is not a prefix of a longer one's key); a
/// script longer than KEY_SCRIPT_MAX becomes 0xFFFF + its SHA-256 (the script itself is kept in the value where a
/// reader needs it)
pub fn lscript(s: &[u8]) -> Vec<u8> {
  if s.len() > KEY_SCRIPT_MAX {
    let mut v = vec![0xff, 0xff];
    v.extend_from_slice(&crate::hash::sha256(s));
    return v;
  }
  let mut v = (s.len() as u16).to_be_bytes().to_vec();
  v.extend_from_slice(s);
  v
}

/// Texts (names, namespaces: up to 2048 bytes) longer than this are keyed by their first KEY_TEXT_MAX bytes and
/// the SHA-256 of the whole text; a shorter text is its own key, so prefix scans still find every text by its start
pub const KEY_TEXT_MAX: usize = 400;

pub fn ktext(t: &str) -> Vec<u8> {
  let b = t.as_bytes();
  if b.len() > KEY_TEXT_MAX {
    let mut v = b[..KEY_TEXT_MAX].to_vec();
    v.extend_from_slice(&crate::hash::sha256(b));
    return v;
  }
  b.to_vec()
}

pub fn be32(n: u32) -> [u8; 4] {
  n.to_be_bytes()
}

pub fn u32_at(b: &[u8], at: usize) -> u32 {
  u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

pub const DONE: &[u8] = b"done";

/// Where an inscription is (spec 6.1)
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub enum Loc {
  Output { txid: String, vout: u32, offset: u64 },
  Burned,
  Lost,
  Unbound,
  Untrackable,
}

impl Loc {
  /// {"Output":{"outpoint","offset"}} or "Burned" / "Lost" / "Unbound" / "Untrackable"
  pub fn json(&self) -> Value {
    match self {
      Loc::Output { txid, vout, offset } => json!({"Output": {"outpoint": format!("{txid}:{vout}"), "offset": offset}}),
      Loc::Burned => json!("Burned"),
      Loc::Lost => json!("Lost"),
      Loc::Unbound => json!("Unbound"),
      Loc::Untrackable => json!("Untrackable"),
    }
  }

  /// ["output", txid, vout, "offset"] / ["burned"] / ... (spec 7.3)
  pub fn projection(&self) -> Value {
    match self {
      Loc::Output { txid, vout, offset } => json!(["output", txid, vout, offset.to_string()]),
      Loc::Burned => json!(["burned"]),
      Loc::Lost => json!(["lost"]),
      Loc::Unbound => json!(["unbound"]),
      Loc::Untrackable => json!(["untrackable"]),
    }
  }
}

/// An inscription as the protocols see it: identity and current place
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Insc {
  pub id: String,
  pub seq: u32,
  pub number: i32,
  /// genesis height, transaction index, envelope index
  pub height: u32,
  pub tx: u32,
  pub index: u32,
  pub vindicated: bool,
  /// owner script (hex), only for location Output
  pub owner: Option<String>,
  pub loc: Loc,
}

impl Insc {
  pub fn cursed(&self) -> bool {
    self.number < 0
  }

  pub fn owner_bytes(&self) -> Option<Vec<u8>> {
    self.owner.as_deref().and_then(unhex)
  }

  /// The inscription record of a registration (spec 6.1)
  pub fn json(&self) -> Value {
    let owner = self.owner.as_ref().map(|s| {
      let address = unhex(s).and_then(|b| address_of(&b));
      json!({"script": s, "address": address})
    });
    json!({
      "id": self.id, "sequence": self.seq, "number": self.number, "genesis_height": self.height,
      "transaction_index": self.tx, "envelope_index": self.index, "cursed": self.cursed(),
      "vindicated": self.vindicated, "owner": owner, "location": self.loc.json(),
    })
  }

  /// The inscription projection of the state hashes (spec 7.3)
  pub fn projection(&self) -> Value {
    json!({
      "id": self.id, "sequence": self.seq.to_string(), "number": self.number.to_string(), "height": self.height,
      "transaction_index": self.tx, "envelope_index": self.index, "cursed": self.cursed(), "vindicated": self.vindicated,
      "owner_script": self.owner, "location": self.loc.projection(),
    })
  }
}

/// The table's own occupancy (way B, 2026-12-15), since 2026-12-24 only of the inscriptions it follows
pub fn key_occupied(txid: &[u8; 32], vout: u32) -> Vec<u8> {
  k(&[b"O", txid, &be32(vout)])
}

/// Per-plugin keys
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plugin {
  Litemaps,
  Ltc20,
  Names,
}

pub const PLUGINS: [Plugin; 3] = [Plugin::Litemaps, Plugin::Ltc20, Plugin::Names];

impl Plugin {
  pub fn byte(self) -> u8 {
    match self {
      Plugin::Litemaps => b'm',
      Plugin::Ltc20 => b't',
      Plugin::Names => b'n',
    }
  }

  /// The plugin's name in entries, event ids and state output. Bitcoin (user 2026-12-11): brc20 / sns / bitmap, as its
  /// RPC prefixes; Litecoin unchanged
  pub fn id(self) -> &'static str {
    match (crate::chain(), self) {
      (crate::Chain::Bitcoin, Plugin::Litemaps) => "bitmap",
      (crate::Chain::Bitcoin, Plugin::Ltc20) => "brc20",
      (crate::Chain::Bitcoin, Plugin::Names) => "sns",
      (_, Plugin::Litemaps) => "litemaps",
      (_, Plugin::Ltc20) => "ltc20",
      (_, Plugin::Names) => "ltc_names",
    }
  }

  /// Its table (`protocols-<name>`, the name it is switched on with in chain.conf's ord_protocols): on Bitcoin
  /// brc20 / sns / bitmap, on Litecoin ltc20 / names / litemaps (user 2026-12-15: the names of the chain, not only in
  /// the display)
  pub fn table(self, chain: crate::Chain) -> &'static str {
    match (chain, self) {
      (crate::Chain::Bitcoin, Plugin::Ltc20) => "protocols-brc20",
      (crate::Chain::Bitcoin, Plugin::Names) => "protocols-sns",
      (crate::Chain::Bitcoin, Plugin::Litemaps) => "protocols-bitmap",
      (_, Plugin::Ltc20) => "protocols-ltc20",
      (_, Plugin::Names) => "protocols-names",
      (_, Plugin::Litemaps) => "protocols-litemaps",
    }
  }

  /// Tables of a chain from before its own names (Bitcoin until 2026-12-15 had Litecoin's): dropped at the start, the
  /// protocols build again under their names
  pub fn old_tables(chain: crate::Chain) -> &'static [&'static str] {
    match chain {
      crate::Chain::Bitcoin => &["protocols-ltc20", "protocols-names", "protocols-litemaps"],
      _ => &[],
    }
  }

  /// A plugin by name: this chain's names, and on Bitcoin also the Litecoin ones (asked before the rename)
  pub fn by_id(id: &str) -> Option<Plugin> {
    match (crate::chain(), id) {
      (crate::Chain::Bitcoin, "bitmap") => Some(Plugin::Litemaps),
      (crate::Chain::Bitcoin, "brc20") => Some(Plugin::Ltc20),
      (crate::Chain::Bitcoin, "sns") => Some(Plugin::Names),
      (_, "litemaps") => Some(Plugin::Litemaps),
      (_, "ltc20") => Some(Plugin::Ltc20),
      (_, "ltc_names" | "ltc-names") => Some(Plugin::Names),
      _ => None,
    }
  }

  pub fn key(self, kind: u8, rest: &[&[u8]]) -> Vec<u8> {
    let mut v = vec![self.byte(), kind];
    for p in rest {
      v.extend_from_slice(p);
    }
    v
  }

  /// The hash record of the last block (no history of them)
  pub fn key_hash(self) -> Vec<u8> {
    self.key(b'h', &[])
  }
}

/// The hash record of a plugin at the last block
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockHash {
  pub height: u32,
  pub block: String,
  pub cumulative: String,
  pub count: u32,
}

impl BlockHash {
  pub fn store(&self) -> Vec<u8> {
    let mut v = self.height.to_be_bytes().to_vec();
    v.extend(unhex(&self.block).unwrap_or_default());
    v.extend(unhex(&self.cumulative).unwrap_or_default());
    v.extend(self.count.to_be_bytes());
    v
  }

  pub fn load(v: &[u8]) -> Option<BlockHash> {
    if v.len() != 72 {
      return None;
    }
    Some(BlockHash { height: u32_at(v, 0), block: hex(&v[4..36]), cumulative: hex(&v[36..68]), count: u32_at(v, 68) })
  }
}

/// What a valid token inscription did, short (`ti`): for its page. Whether a transfer is settled says its open
/// reservation (`tR`, there or gone); a BRC2.0 inscription carries it here.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Did {
  pub kind: u8,
  pub moved: bool,
  /// token units; 0 = none
  pub amount: u128,
  /// the ticker as written; empty = none
  pub original: String,
}

impl Did {
  pub const DEPLOY: u8 = 1;
  pub const MINT: u8 = 2;
  pub const TRANSFER: u8 = 3;
  pub const PREDEPLOY: u8 = 4;
  pub const PROG_DEPLOY: u8 = 5;
  pub const PROG_CALL: u8 = 6;
  pub const PROG_TRANSACT: u8 = 7;
  pub const PROG_WITHDRAW: u8 = 8;

  pub fn new(kind: u8, amount: u128, original: &str) -> Did {
    Did { kind, moved: false, amount, original: original.to_string() }
  }

  /// kind (the top bit: moved), length of the amount, the amount without leading zeros, the ticker
  pub fn store(&self) -> Vec<u8> {
    let a = self.amount.to_be_bytes();
    let a = &a[a.iter().position(|&b| b != 0).unwrap_or(16)..];
    let mut v = vec![self.kind | if self.moved { 0x80 } else { 0 }, a.len() as u8];
    v.extend_from_slice(a);
    v.extend_from_slice(self.original.as_bytes());
    v
  }

  pub fn load(v: &[u8]) -> Option<Did> {
    let n = usize::from(*v.get(1)?);
    let a = v.get(2..2 + n).filter(|_| n <= 16)?;
    let mut b = [0u8; 16];
    b[16 - n..].copy_from_slice(a);
    let original = String::from_utf8(v[2 + n..].to_vec()).ok()?;
    Some(Did { kind: v[0] & 0x7f, moved: v[0] & 0x80 != 0, amount: u128::from_be_bytes(b), original })
  }
}

pub fn key_did(seq: u32) -> Vec<u8> {
  k(&[b"ti", &be32(seq)])
}

/// A sequence number as a value
pub fn seq_of(v: &[u8]) -> R<u32> {
  Ok(u32::from_be_bytes(v.try_into().map_err(|_| "protocols: sequence number unreadable")?))
}

impl Db {
  /// Number of entries for status reports (a large table: an estimate)
  pub fn rows(&self, r: &RoTxn) -> R<u64> {
    self.kv.rows(r).map_err(e)
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn did_there_and_back() {
    for (kind, moved, amount, t) in [(Did::DEPLOY, false, 0, "ordi"), (Did::MINT, false, 1, "ORDI"), (Did::PROG_WITHDRAW, true, u128::MAX, "a\u{212A}bc"), (Did::PROG_CALL, true, 0, "")] {
      let d = Did { kind, moved, amount, original: t.to_string() };
      assert_eq!(Did::load(&d.store()), Some(d));
    }
    assert_eq!(Did::new(Did::MINT, 1000, "test").store().len(), 2 + 2 + 4);
    assert_eq!(Did::load(&[]), None);
    assert_eq!(Did::load(&[1, 17]), None);
  }
}
