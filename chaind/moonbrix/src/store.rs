//! MoonBrix's own database (`moonbrix.rocks`): the state in one table `mb` (keys by a letter, rules.rs), the undo of
//! the last blocks in `mb_undo`, and `mb_meta` (how far it is, the ids of its last blocks).
//!
//! Every write of a block goes through `St`, which keeps what was there before (key, old value) under the block's
//! height; taking a block back writes those back in reverse. Undo is kept for the last KEEP blocks.

use chaind_core::kv::{Env, RoTxn, RwTxn, Table};
use serde_json::Value;
use std::ops::Bound;

pub type R<T> = Result<T, String>;

/// Blocks whose undo is kept (a reorg deeper than this needs a rebuild)
pub const KEEP: u32 = 300;

/// The rules a database was read with. Raise it with every change of what a command means: each node then reads its
/// chain again from the activation on. 2: NFTs, DEX, folders (2026-12-25). 3: the prices of the TLDs end after a year.
/// 4: wallet proofs of Bitcoin Testnet4 addresses hold (2026-12-29; until then a record with one was refused as a whole).
/// 5: swap offers of ARCADE, Litecoin, Bitcoin and Pepecoin testnet (2026-12-30).
pub const RULES: u32 = 5;

pub fn e(x: chaind_core::kv::Error) -> String {
    x.to_string()
}

pub struct Store {
    pub env: Env,
    pub t: Table,
    pub undo: Table,
    pub meta: Table,
}

impl Store {
    pub fn open(path: &std::path::Path) -> R<Store> {
        std::fs::create_dir_all(path).map_err(|x| format!("{}: {x}", path.display()))?;
        let env = Env::open(path).map_err(e)?;
        let mut w = env.write_txn().map_err(e)?;
        let t = env.create_table(&mut w, "mb").map_err(e)?;
        let undo = env.create_table(&mut w, "mb_undo").map_err(e)?;
        let meta = env.create_table(&mut w, "mb_meta").map_err(e)?;
        w.commit().map_err(e)?;
        Ok(Store { env, t, undo, meta })
    }

    /// The last block it holds (0 = none) and that block's id
    pub fn done(&self, r: &RoTxn) -> R<(u32, Option<[u8; 32]>)> {
        let h = self.meta.get(r, b"done").map_err(e)?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes).unwrap_or(0);
        Ok((h, self.id_at(r, h)?))
    }

    /// The id it kept of block `h` (its last KEEP blocks)
    pub fn id_at(&self, r: &RoTxn, h: u32) -> R<Option<[u8; 32]>> {
        Ok(self.meta.get(r, &[b"id".as_slice(), &h.to_be_bytes()].concat()).map_err(e)?.and_then(|v| v.try_into().ok()))
    }

    /// Block `h` (id `id`) is through
    pub fn set_done(&self, w: &mut RwTxn, h: u32, id: [u8; 32]) -> R<()> {
        self.meta.put(w, b"done", &h.to_be_bytes()).map_err(e)?;
        self.meta.put(w, &[b"id".as_slice(), &h.to_be_bytes()].concat(), &id).map_err(e)?;
        // forget what is too old to be taken back
        if h > KEEP {
            let old = h - KEEP;
            self.meta.delete(w, &[b"id".as_slice(), &old.to_be_bytes()].concat()).map_err(e)?;
            let lo = 0u32.to_be_bytes();
            let hi = old.to_be_bytes();
            self.undo.delete_range(w, (Bound::Included(&lo[..]), Bound::Excluded(&hi[..]))).map_err(e)?;
        }
        Ok(())
    }

    /// Whether it was read with today's rules
    pub fn rules_ok(&self, r: &RoTxn) -> R<bool> {
        Ok(self.meta.get(r, b"rules").map_err(e)?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes) == Some(RULES))
    }

    /// The rules it was read with are not today's (`rules_ok`): forget everything and read again from the activation on (before it
    /// nothing is written). Returns the height it stands at now, if it did.
    pub fn follow_rules(&self, w: &mut RwTxn) -> R<Option<u32>> {
        let g: Option<Value> = self.t.get(w, b"G").map_err(e)?.and_then(|v| serde_json::from_slice(&v).ok());
        let from = g.and_then(|g| g["h"].as_u64()).map(|h| (h as u32).saturating_sub(1));
        if let Some(h) = from {
            self.t.clear(w).map_err(e)?;
            self.undo.clear(w).map_err(e)?;
            self.meta.clear(w).map_err(e)?;
            self.meta.put(w, b"done", &h.to_be_bytes()).map_err(e)?;
        }
        self.meta.put(w, b"rules", &RULES.to_be_bytes()).map_err(e)?;
        Ok(from)
    }

    /// Take block `h` back (the highest first): its writes in reverse, then `done` = h - 1
    pub fn take_back(&self, w: &mut RwTxn, h: u32) -> R<()> {
        let pre = h.to_be_bytes();
        let rows: Vec<(Vec<u8>, Vec<u8>)> = self.undo.rev_prefix_iter(w, &pre).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        if rows.is_empty() && self.id_at(w, h)?.is_none() {
            return Err(format!("moonbrix: block {h} cannot be taken back (no undo kept)"));
        }
        for (k, v) in rows {
            let (key, old) = undo_decode(&v).ok_or("moonbrix: undo record unreadable")?;
            match old {
                Some(o) => self.t.put(w, &key, &o).map_err(e)?,
                None => self.t.delete(w, &key).map_err(e)?,
            }
            self.undo.delete(w, &k).map_err(e)?;
        }
        self.meta.delete(w, &[b"id".as_slice(), &h.to_be_bytes()].concat()).map_err(e)?;
        self.meta.put(w, b"done", &h.saturating_sub(1).to_be_bytes()).map_err(e)?;
        Ok(())
    }
}

fn undo_encode(key: &[u8], old: Option<&[u8]>) -> Vec<u8> {
    let mut v = Vec::with_capacity(3 + key.len() + old.map_or(0, |o| o.len()));
    v.extend((key.len() as u16).to_be_bytes());
    v.extend_from_slice(key);
    match old {
        Some(o) => {
            v.push(1);
            v.extend_from_slice(o);
        }
        None => v.push(0),
    }
    v
}

fn undo_decode(v: &[u8]) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    let n = u16::from_be_bytes(v.get(..2)?.try_into().ok()?) as usize;
    let key = v.get(2..2 + n)?.to_vec();
    match v.get(2 + n)? {
        0 => Some((key, None)),
        1 => Some((key, Some(v[3 + n..].to_vec()))),
        _ => None,
    }
}

/// The writes of one block: reads see them, and each keeps what it replaced
pub struct St<'a, 't> {
    pub w: &'a mut RwTxn<'t>,
    s: &'a Store,
    h: u32,
    seq: u32,
}

impl<'a, 't> St<'a, 't> {
    pub fn new(s: &'a Store, w: &'a mut RwTxn<'t>, h: u32) -> St<'a, 't> {
        St { w, s, h, seq: 0 }
    }

    pub fn height(&self) -> u32 {
        self.h
    }

    /// Where the writes stand now, for `back_to`
    pub fn mark(&self) -> u32 {
        self.seq
    }

    /// Take back this block's writes since `mark` (a command that turns out to be rejected after it wrote)
    pub fn back_to(&mut self, mark: u32) -> R<()> {
        while self.seq > mark {
            self.seq -= 1;
            let mut uk = self.h.to_be_bytes().to_vec();
            uk.extend(self.seq.to_be_bytes());
            let v = self.s.undo.get(self.w, &uk).map_err(e)?.ok_or("moonbrix: undo record missing")?;
            let (key, old) = undo_decode(&v).ok_or("moonbrix: undo record unreadable")?;
            match old {
                Some(o) => self.s.t.put(self.w, &key, &o).map_err(e)?,
                None => self.s.t.delete(self.w, &key).map_err(e)?,
            }
            self.s.undo.delete(self.w, &uk).map_err(e)?;
        }
        Ok(())
    }

    /// The last row with a key from `lo` to `hi`
    pub fn last_in(&self, lo: &[u8], hi: &[u8]) -> R<Option<(Vec<u8>, Vec<u8>)>> {
        self.s.t.rev_range(self.w, (Bound::Included(lo), Bound::Included(hi))).map_err(e)?.next().transpose().map_err(e)
    }

    pub fn get(&self, k: &[u8]) -> R<Option<Vec<u8>>> {
        self.s.t.get(self.w, k).map_err(e)
    }

    pub fn has(&self, k: &[u8]) -> R<bool> {
        Ok(self.get(k)?.is_some())
    }

    fn keep(&mut self, k: &[u8]) -> R<()> {
        let old = self.get(k)?;
        let mut uk = self.h.to_be_bytes().to_vec();
        uk.extend(self.seq.to_be_bytes());
        self.seq += 1;
        self.s.undo.put(self.w, &uk, &undo_encode(k, old.as_deref())).map_err(e)
    }

    pub fn put(&mut self, k: &[u8], v: &[u8]) -> R<()> {
        self.keep(k)?;
        self.s.t.put(self.w, k, v).map_err(e)
    }

    pub fn del(&mut self, k: &[u8]) -> R<()> {
        if self.has(k)? {
            self.keep(k)?;
            self.s.t.delete(self.w, k).map_err(e)?;
        }
        Ok(())
    }

    pub fn jget(&self, k: &[u8]) -> R<Option<Value>> {
        Ok(self.get(k)?.and_then(|v| serde_json::from_slice(&v).ok()))
    }

    pub fn jput(&mut self, k: &[u8], v: &Value) -> R<()> {
        self.put(k, &serde_json::to_vec(v).map_err(|x| x.to_string())?)
    }

    pub fn u64get(&self, k: &[u8]) -> R<u64> {
        Ok(self.get(k)?.and_then(|v| v.try_into().ok()).map(u64::from_be_bytes).unwrap_or(0))
    }

    pub fn u64put(&mut self, k: &[u8], v: u64) -> R<()> {
        if v == 0 { self.del(k) } else { self.put(k, &v.to_be_bytes()) }
    }

    /// Keys under a prefix (with values)
    pub fn scan(&self, pre: &[u8]) -> R<Vec<(Vec<u8>, Vec<u8>)>> {
        self.s.t.prefix_iter(self.w, pre).map_err(e)?.collect::<Result<_, _>>().map_err(e)
    }
}

/// A key: a letter, then the parts with 0 between them (names hold no 0 byte)
pub fn key(letter: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut k = vec![letter];
    for (i, p) in parts.iter().enumerate() {
        if i > 0 {
            k.push(0);
        }
        k.extend_from_slice(p);
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("mb-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn a_block_is_taken_back_exactly() {
        let dir = tmp("undo");
        let s = Store::open(&dir).unwrap();
        let mut w = s.env.write_txn().unwrap();
        {
            let mut st = St::new(&s, &mut w, 1);
            st.put(b"a", b"1").unwrap();
            st.put(b"b", b"x").unwrap();
        }
        s.set_done(&mut w, 1, [1; 32]).unwrap();
        {
            let mut st = St::new(&s, &mut w, 2);
            st.put(b"a", b"2").unwrap();
            st.put(b"a", b"3").unwrap();
            st.del(b"b").unwrap();
            st.put(b"c", b"new").unwrap();
        }
        s.set_done(&mut w, 2, [2; 32]).unwrap();
        w.commit().unwrap();
        let mut w = s.env.write_txn().unwrap();
        s.take_back(&mut w, 2).unwrap();
        assert_eq!(s.t.get(&w, b"a").unwrap(), Some(b"1".to_vec()));
        assert_eq!(s.t.get(&w, b"b").unwrap(), Some(b"x".to_vec()));
        assert_eq!(s.t.get(&w, b"c").unwrap(), None);
        assert_eq!(s.done(&w).unwrap(), (1, Some([1; 32])));
        w.commit().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
