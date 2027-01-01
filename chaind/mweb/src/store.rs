//! The MWEB index's own database (`<chain dir>/mweb.rocks`).
//!
//! Table `mw`: key = height (4, BE) | kind (1) | seq (4, BE), so one range read from a height gives everything from
//! there in block order, and a reorg deletes one height's range:
//! - `I` an output spent in the block: its output id (32)
//! - `K` a kernel: id 32 | features 1 | fee u64 LE | peg-in u64 LE | lock height u32 LE (0: none) | n u16 LE |
//!   n x (amount u64 LE | script length u16 LE | script)
//! - `O` an output: flags 1 (1: standard fields) | id 32 | commitment 33 | Ke 33 | Ko 33 | view tag 1 |
//!   masked value u64 LE | masked nonce 16 (zeros where there are no standard fields) = 157 bytes
//! - `T` the block's time u32 LE (only blocks with MWEB data)
//! Table `mw_id`: output id -> height | seq (which outputs exist; an input with an unknown id is counted).
//! Table `mw_spent`: output id -> height of the block that spent it (for the mempool: is an MWEB coin still unspent;
//! 2026-12-21 sending, filled from the `I` rows once when it is new: meta `v` = 2).
//! Table `mw_meta`: `done` (height), `id`|height (block ids of the last KEEP blocks), counters.

use crate::parse::{Kernel, MwBlock, Output};
use chaind_core::kv::{Env, RoTxn, RwTxn, Table};
use std::ops::Bound;

pub type R<T> = Result<T, String>;

/// Blocks whose ids are kept (a reorg deeper than this needs a rebuild)
pub const KEEP: u32 = 300;
/// Bytes of an output record
pub const OUT_LEN: usize = 157;

pub fn e(x: chaind_core::kv::Error) -> String {
    x.to_string()
}

pub struct Store {
    pub env: Env,
    pub t: Table,
    pub ids: Table,
    pub spent: Table,
    pub meta: Table,
}

pub fn key(h: u32, kind: u8, seq: u32) -> [u8; 9] {
    let mut k = [0u8; 9];
    k[..4].copy_from_slice(&h.to_be_bytes());
    k[4] = kind;
    k[5..].copy_from_slice(&seq.to_be_bytes());
    k
}

pub fn out_record(o: &Output) -> Vec<u8> {
    let mut v = Vec::with_capacity(OUT_LEN);
    v.push(u8::from(o.std.is_some()));
    v.extend_from_slice(&o.id);
    v.extend_from_slice(&o.commitment);
    match &o.std {
        Some(s) => {
            v.extend_from_slice(&s.ke);
            v.extend_from_slice(&o.ko);
            v.push(s.view_tag);
            v.extend_from_slice(&s.masked_value.to_le_bytes());
            v.extend_from_slice(&s.masked_nonce);
        }
        None => {
            v.extend_from_slice(&[0; 33]);
            v.extend_from_slice(&o.ko);
            v.extend_from_slice(&[0; 1 + 8 + 16]);
        }
    }
    v
}

pub fn kernel_record(k: &Kernel) -> Vec<u8> {
    let mut v = Vec::with_capacity(32 + 1 + 8 + 8 + 4 + 2);
    v.extend_from_slice(&k.id);
    v.push(k.features);
    v.extend_from_slice(&k.fee.to_le_bytes());
    v.extend_from_slice(&k.pegin.to_le_bytes());
    v.extend_from_slice(&k.lock_height.unwrap_or(0).to_le_bytes());
    let n = k.pegouts.len().min(u16::MAX as usize);
    v.extend_from_slice(&(n as u16).to_le_bytes());
    for (amount, script) in k.pegouts.iter().take(n) {
        v.extend_from_slice(&amount.to_le_bytes());
        let s = &script[..script.len().min(u16::MAX as usize)];
        v.extend_from_slice(&(s.len() as u16).to_le_bytes());
        v.extend_from_slice(s);
    }
    v
}

/// Counters in mw_meta
pub const COUNTERS: [&[u8]; 4] = [b"nO", b"nI", b"nK", b"nU"];

impl Store {
    pub fn open(path: &std::path::Path) -> R<Store> {
        std::fs::create_dir_all(path).map_err(|x| format!("{}: {x}", path.display()))?;
        let env = Env::open(path).map_err(e)?;
        let mut w = env.write_txn().map_err(e)?;
        let t = env.create_table(&mut w, "mw").map_err(e)?;
        let ids = env.create_table(&mut w, "mw_id").map_err(e)?;
        let meta = env.create_table(&mut w, "mw_meta").map_err(e)?;
        let spent = env.create_table(&mut w, "mw_spent").map_err(e)?;
        // an index from before mw_spent: filled from its I rows, once
        if meta.get(&w, b"v").map_err(e)?.is_none() {
            let rows: Vec<(Vec<u8>, Vec<u8>)> = t.range(&w, (Bound::Unbounded, Bound::Unbounded)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
            for (k, v) in rows.iter().filter(|(k, _)| k.get(4) == Some(&b'I')) {
                spent.put(&mut w, v, &k[..4]).map_err(e)?;
            }
            meta.put(&mut w, b"v", &2u32.to_be_bytes()).map_err(e)?;
        }
        w.commit().map_err(e)?;
        Ok(Store { env, t, ids, spent, meta })
    }

    /// An unspent MWEB output: (commitment, Ko)
    pub fn coin(&self, r: &RoTxn, id: &[u8; 32]) -> R<Option<([u8; 33], [u8; 33])>> {
        if self.spent.get(r, id).map_err(e)?.is_some() {
            return Ok(None);
        }
        let Some(at) = self.ids.get(r, id).map_err(e)? else { return Ok(None) };
        let (h, seq) = (u32::from_be_bytes(at[..4].try_into().unwrap()), u32::from_be_bytes(at[4..8].try_into().unwrap()));
        let Some(rec) = self.t.get(r, &key(h, b'O', seq)).map_err(e)? else { return Ok(None) };
        Ok(Some((rec[33..66].try_into().unwrap(), rec[99..132].try_into().unwrap())))
    }

    pub fn done(&self, r: &RoTxn) -> R<(u32, Option<[u8; 32]>)> {
        let h = self.meta.get(r, b"done").map_err(e)?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes).unwrap_or(0);
        Ok((h, self.id_at(r, h)?))
    }

    pub fn id_at(&self, r: &RoTxn, h: u32) -> R<Option<[u8; 32]>> {
        Ok(self.meta.get(r, &[b"id".as_slice(), &h.to_be_bytes()].concat()).map_err(e)?.and_then(|v| v.try_into().ok()))
    }

    pub fn count(&self, r: &RoTxn, c: &[u8]) -> R<u64> {
        Ok(self.meta.get(r, c).map_err(e)?.and_then(|v| v.try_into().ok()).map(u64::from_be_bytes).unwrap_or(0))
    }

    fn add(&self, w: &mut RwTxn, c: &[u8], d: i64) -> R<()> {
        let n = self.count(w, c)? as i64 + d;
        self.meta.put(w, c, &(n.max(0) as u64).to_be_bytes()).map_err(e)
    }

    pub fn set_done(&self, w: &mut RwTxn, h: u32, id: [u8; 32]) -> R<()> {
        self.meta.put(w, b"done", &h.to_be_bytes()).map_err(e)?;
        self.meta.put(w, &[b"id".as_slice(), &h.to_be_bytes()].concat(), &id).map_err(e)?;
        if h > KEEP {
            self.meta.delete(w, &[b"id".as_slice(), &(h - KEEP).to_be_bytes()].concat()).map_err(e)?;
        }
        Ok(())
    }

    /// One block's MWEB data (height `h`, block time `time`)
    pub fn connect(&self, w: &mut RwTxn, h: u32, time: u32, m: &MwBlock) -> R<()> {
        if m.inputs.is_empty() && m.outputs.is_empty() && m.kernels.is_empty() {
            return Ok(());
        }
        self.t.put(w, &key(h, b'T', 0), &time.to_le_bytes()).map_err(e)?;
        // the outputs first: an input may spend an output of this same block (2026-12-21: 1,658 of 6,356 on tLTC)
        for (i, o) in m.outputs.iter().enumerate() {
            self.t.put(w, &key(h, b'O', i as u32), &out_record(o)).map_err(e)?;
            self.ids.put(w, &o.id, &[h.to_be_bytes(), (i as u32).to_be_bytes()].concat()).map_err(e)?;
        }
        let mut unknown = 0i64;
        for (i, x) in m.inputs.iter().enumerate() {
            self.t.put(w, &key(h, b'I', i as u32), &x.output_id).map_err(e)?;
            self.spent.put(w, &x.output_id, &h.to_be_bytes()).map_err(e)?;
            if self.ids.get(w, &x.output_id).map_err(e)?.is_none() {
                unknown += 1;
            }
        }
        for (i, k) in m.kernels.iter().enumerate() {
            self.t.put(w, &key(h, b'K', i as u32), &kernel_record(k)).map_err(e)?;
        }
        self.add(w, b"nO", m.outputs.len() as i64)?;
        self.add(w, b"nI", m.inputs.len() as i64)?;
        self.add(w, b"nK", m.kernels.len() as i64)?;
        if unknown > 0 {
            self.add(w, b"nU", unknown)?;
            self.meta.put(w, &[b"u".as_slice(), &h.to_be_bytes()].concat(), &(unknown as u64).to_be_bytes()).map_err(e)?;
        }
        Ok(())
    }

    /// Take block `h` back (the highest first)
    pub fn take_back(&self, w: &mut RwTxn, h: u32) -> R<()> {
        if self.id_at(w, h)?.is_none() {
            return Err(format!("mweb: block {h} cannot be taken back (id not kept)"));
        }
        let lo = h.to_be_bytes();
        let hi = (h + 1).to_be_bytes();
        let rows: Vec<(Vec<u8>, Vec<u8>)> = self.t.range(w, (Bound::Included(&lo[..]), Bound::Excluded(&hi[..]))).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        let (mut o, mut i, mut k) = (0i64, 0i64, 0i64);
        for (key, v) in &rows {
            match key.get(4) {
                Some(b'O') => {
                    o += 1;
                    if let Some(id) = v.get(1..33) {
                        self.ids.delete(w, id).map_err(e)?;
                    }
                }
                Some(b'I') => {
                    i += 1;
                    self.spent.delete(w, v).map_err(e)?;
                }
                Some(b'K') => k += 1,
                _ => {}
            }
            self.t.delete(w, key).map_err(e)?;
        }
        self.add(w, b"nO", -o)?;
        self.add(w, b"nI", -i)?;
        self.add(w, b"nK", -k)?;
        let uk = [b"u".as_slice(), &h.to_be_bytes()].concat();
        if let Some(u) = self.meta.get(w, &uk).map_err(e)?.and_then(|v| v.try_into().ok()).map(u64::from_be_bytes) {
            self.add(w, b"nU", -(u as i64))?;
            self.meta.delete(w, &uk).map_err(e)?;
        }
        self.meta.delete(w, &[b"id".as_slice(), &h.to_be_bytes()].concat()).map_err(e)?;
        self.meta.put(w, b"done", &h.saturating_sub(1).to_be_bytes()).map_err(e)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{Input, Output};

    fn out(n: u8) -> Output {
        Output { id: [n; 32], commitment: [8; 33], sender: [2; 33], ko: [3; 33], std: None }
    }

    /// an input that spends an output of the same block is no unknown input; a reorg takes the block back whole
    #[test]
    fn same_block_spend_and_take_back() {
        let p = std::env::temp_dir().join(format!("mweb-store-{}", std::process::id()));
        let s = Store::open(&p).unwrap();
        let mut w = s.env.write_txn().unwrap();
        let b1 = MwBlock { height: 10, inputs: vec![], outputs: vec![out(1)], kernels: vec![], ..Default::default() };
        s.connect(&mut w, 10, 100, &b1).unwrap();
        s.set_done(&mut w, 10, [10; 32]).unwrap();
        // block 11: spends 1 (earlier block) and 2 (this block), and 9 nobody has seen
        let b2 = MwBlock { height: 11, inputs: vec![Input { output_id: [1; 32], coin: ([0; 33], [0; 33]) }, Input { output_id: [2; 32], coin: ([0; 33], [0; 33]) }, Input { output_id: [9; 32], coin: ([0; 33], [0; 33]) }], outputs: vec![out(2), out(3)], kernels: vec![], ..Default::default() };
        s.connect(&mut w, 11, 200, &b2).unwrap();
        s.set_done(&mut w, 11, [11; 32]).unwrap();
        w.commit().unwrap();
        let r = s.env.read_txn().unwrap();
        assert_eq!((s.count(&r, b"nO").unwrap(), s.count(&r, b"nI").unwrap(), s.count(&r, b"nU").unwrap()), (3, 3, 1));
        // spent: 1 and 2; 3 is unspent
        assert_eq!(s.coin(&r, &[1; 32]).unwrap(), None);
        assert_eq!(s.coin(&r, &[2; 32]).unwrap(), None);
        assert_eq!(s.coin(&r, &[3; 32]).unwrap(), Some(([8; 33], [3; 33])));
        drop(r);
        let mut w = s.env.write_txn().unwrap();
        s.take_back(&mut w, 11).unwrap();
        w.commit().unwrap();
        let r = s.env.read_txn().unwrap();
        assert_eq!((s.count(&r, b"nO").unwrap(), s.count(&r, b"nI").unwrap(), s.count(&r, b"nU").unwrap()), (1, 0, 0));
        assert!(s.ids.get(&r, &[2; 32]).unwrap().is_none());
        assert_eq!(s.done(&r).unwrap().0, 10);
        // output 1 is unspent again after the take-back, with its commitment and Ko
        assert_eq!(s.coin(&r, &[1; 32]).unwrap(), Some(([8; 33], [3; 33])));
        drop(r);
        drop(s);
        let _ = std::fs::remove_dir_all(&p);
    }
}
