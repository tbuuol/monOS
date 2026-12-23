//! What stays of a borrowed chain: the coins and where every transaction lies, in chaind's own tables (chains/ltc
//! index.rs, core txindex.rs) but in ONE database, so that a pack's coins, transactions and the note how far we are get
//! written in one go. After a crash the chain stands at the end of a pack: nothing twice, nothing missing.
//!
//!   note  height u32 BE -> block id (32) | bits u32 BE    the last KEEP blocks; the highest is the note itself
//!
//! The last KEEP blocks can be taken back (a reorg).

use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256};
use chaind_core::kv::Table;
use chaind_core::txindex::TxIndex;
use chaind_ltc::{Index, UNDO_KEEP};
use rayon::prelude::*;
use std::path::Path;

pub const KEEP: u32 = UNDO_KEEP;

pub struct Store {
    pub idx: Index,
    pub tx: TxIndex,
    note: Table,
    genesis: Note,
}

/// The last block written: its height, id and difficulty (None: the first block of a chain whose header is not known)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    pub height: u32,
    pub id: Hash256,
    pub bits: Option<u32>,
}

impl Store {
    pub fn open(dir: &Path, p: &ChainParams) -> Result<Store, String> {
        let idx = Index::open_lent(dir)?;
        let e = |x: chaind_core::kv::Error| x.to_string();
        let mut w = idx.env.write_txn().map_err(e)?;
        let tx = TxIndex::open_in(&idx.env, &mut w, "txmeta")?;
        let note = idx.env.create_table(&mut w, "note").map_err(e)?;
        w.commit().map_err(e)?;
        let genesis = Note { height: 0, id: p.genesis_hash(), bits: p.genesis_header().map(|h| h.bits) };
        let s = Store { idx, tx, note, genesis };
        s.note()?; // unreadable: say it now
        Ok(s)
    }

    /// How far we are
    pub fn note(&self) -> Result<Note, String> {
        let h = self.idx.indexed();
        self.at(h).ok_or_else(|| format!("no note for block {h}: the index is broken, it must be made again"))
    }

    /// Block `h`, if it is one of the last KEEP
    pub fn at(&self, h: u32) -> Option<Note> {
        if h == 0 {
            return Some(self.genesis);
        }
        let r = self.idx.env.read_txn().ok()?;
        let v = self.note.get(&r, &h.to_be_bytes()).ok()??;
        Some(Note { height: h, id: Hash256(v.get(..32)?.try_into().ok()?), bits: Some(u32::from_be_bytes(v.get(32..36)?.try_into().ok()?)) })
    }

    /// A pack: the blocks after the note, each with the length of its raw bytes. `settled`: no reorg reaches them, so they
    /// are gathered in memory first and leave hardly any undo.
    pub fn write(&self, blocks: &[(Block, usize)], settled: bool) -> Result<u32, String> {
        let r = self.write_in(blocks, settled);
        if r.is_err() {
            self.idx.buffer_drop();
        }
        r
    }

    fn write_in(&self, blocks: &[(Block, usize)], settled: bool) -> Result<u32, String> {
        let e = |x: chaind_core::kv::Error| x.to_string();
        let at = self.note()?;
        let (Some((first, _)), n) = (blocks.first(), blocks.len() as u32) else { return Ok(at.height) };
        if first.header.prev != at.id {
            return Err(format!("the pack does not stand on our block {}", at.height));
        }
        let end = at.height + n;
        let mut w = self.idx.env.write_txn().map_err(e)?;
        let mut looked: Vec<Option<Vec<Option<Vec<u8>>>>> = if settled {
            self.idx.buffer_begin();
            blocks.par_iter().map(|(b, _)| self.idx.look_up(b).map(Some)).collect::<Result<_, _>>()?
        } else {
            vec![None; blocks.len()]
        };
        for (i, (b, _)) in blocks.iter().enumerate() {
            let h = at.height + 1 + i as u32;
            self.idx.apply_block_with(&mut w, b, h, &NoBlocks, looked[i].take()).map_err(|x| format!("block {h}: {x}"))?;
        }
        self.idx.set_indexed(&mut w, end)?;
        for h in at.height.saturating_sub(KEEP)..=at.height {
            if h + KEEP <= end {
                self.note.delete(&mut w, &h.to_be_bytes()).map_err(e)?;
            }
        }
        for (i, (b, _)) in blocks.iter().enumerate().skip(blocks.len().saturating_sub(KEEP as usize)) {
            let mut v = b.id.0.to_vec();
            v.extend(b.header.bits.to_be_bytes());
            self.note.put(&mut w, &(at.height + 1 + i as u32).to_be_bytes(), &v).map_err(e)?;
        }
        // last: what is appended is not seen by this transaction's own reads
        self.idx.buffer_flush(&mut w)?;
        self.tx.add_in(&mut w, at.height + 1, blocks)?;
        w.commit().map_err(e)?;
        Ok(end)
    }

    /// Take the blocks above `h` back (a reorg), in one go. A transaction's old place stays in the table; a lookup checks
    /// what it finds there.
    pub fn back_to(&self, h: u32) -> Result<(), String> {
        let e = |x: chaind_core::kv::Error| x.to_string();
        let top = self.idx.indexed();
        let mut w = self.idx.env.write_txn().map_err(e)?;
        for x in (h + 1..=top).rev() {
            self.idx.unapply_block(&mut w, x)?;
            self.note.delete(&mut w, &x.to_be_bytes()).map_err(e)?;
        }
        self.idx.set_indexed(&mut w, h)?;
        w.commit().map_err(e)
    }

    /// Bytes on disk: (coins, transactions)
    pub fn bytes(&self) -> (u64, u64) {
        let tx = self.idx.env.disk_bytes("tx");
        (self.idx.env.size_on_disk().saturating_sub(tx), tx)
    }
}

struct NoBlocks;
impl chaind_core::sink::BlockSource for NoBlocks {
    fn block(&self, _: u32) -> Option<Block> {
        None
    }
}
