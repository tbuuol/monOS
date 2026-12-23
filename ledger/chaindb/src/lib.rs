//! Was die Ledger-Regeln (vendor/arcade-ledger) von einer Kette brauchen, mit den Namen von arcade-v1
//! crates/arcade-chaindb: ein Block mit den Ausgaben, die er ausgibt (BlockCtx), das Schreiben mit Rueckweg (undo::Logged)
//! und das Lesen (ChainDb). Bloecke und Transaktionen liegen bei unseren Knoten, hier nur der Ledger.

use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256, OutPoint, Tx};
use arcade_store::{KeyBuf, ReadTxn, Result, Store, StoreError, TableDef, WriteTxn};
use undo::Logged;

/// Hoehe u32 -> Kennung (32) | Rueckweg des Blocks (undo::encode). Der Rueckweg nur, solange er noch gebraucht werden kann.
pub const BLOCKS: &str = "chain.blocks";
/// "h" -> gelesen bis (u32)
pub const STATE: &str = "chain.state";

pub struct Prevout {
    pub value: u64,
    pub script: Vec<u8>,
}

pub struct BlockCtx<'a, 'b, 'db> {
    pub l: &'a Logged<'b, 'db>,
    pub params: &'a ChainParams,
    pub block: &'a Block,
    pub height: u32,
    /// Je Transaktion, je Eingang; leer fuer die Coinbase und fuer Transaktionen, die keine der Arcade sind
    pub prevouts: &'a [Vec<Prevout>],
}

pub trait Indexer: Send + Sync {
    fn name(&self) -> &'static str;
    fn tables(&self) -> Vec<TableDef>;
    /// Die erste Hoehe, die er auf dieser Kette liest
    fn start_height(&self, params: &ChainParams) -> u32;
    fn connect(&self, ctx: &BlockCtx) -> Result<()>;
    /// Journale der ARCADE-Chain (nur fuer das Versiegeln; hier nicht gefuehrt)
    fn journals(&self) -> Vec<(u8, Vec<&'static str>)> {
        Vec::new()
    }
    /// Kann er mit den Transaktionen auskommen, die ihn angehen? (Ordinals)
    fn bulk(&self) -> Option<&dyn Bulk> {
        None
    }
}

/// Ein Block fuer einen Leser, der nur wenige Transaktionen braucht (arcade-v1 indexer.rs SparseCtx): die, die er selbst
/// nennt, und die, die eine Muenze aus seiner Tabelle ausgeben. Den Wert einer ausgegebenen Muenze erfragt er einzeln.
pub struct SparseCtx<'a, 'b, 'db> {
    pub l: &'a Logged<'b, 'db>,
    pub params: &'a ChainParams,
    pub height: u32,
    pub hash: Hash256,
    /// (Stelle im Block, Transaktion), in der Reihenfolge des Blocks
    pub txs: &'a [(u32, Tx)],
    pub value: &'a dyn Fn(&OutPoint) -> Result<u64>,
    /// Beide nur fuer Ordinals der Bitcoin-Art; hier nie gefragt
    pub whole: &'a dyn Fn() -> Result<(Block, Vec<Vec<Prevout>>)>,
    pub values: &'a dyn Fn() -> Result<(Block, Vec<Vec<u64>>)>,
}

pub trait Bulk: Send + Sync {
    /// Geht ihn diese Transaktion schon nach ihren eigenen Bytes an?
    fn candidate(&self, params: &ChainParams, tx: &Tx) -> bool;
    /// Die Tabelle, deren Schluessel (Kette | txid | vout | ...) die Muenzen nennen, deren Ausgeben ihn angeht
    fn live_table(&self) -> &'static str;
    fn connect_sparse(&self, ctx: &SparseCtx) -> Result<()>;
    fn coinbase(&self, _params: &ChainParams) -> bool {
        false
    }
    fn slim(&self, _params: &ChainParams) -> bool {
        false
    }
    fn whole_values(&self, _params: &ChainParams) -> bool {
        false
    }
    fn warm_keys(&self, _chain: u16, _live_key: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        Vec::new()
    }
}

/// Eine nicht ausgegebene Ausgabe
pub struct Coin {
    pub value: u64,
    pub height: u32,
    pub script: Vec<u8>,
}

pub mod schema {
    pub use crate::STATE;

    /// Der Stand eines Lesers: "ix:<name>" -> gelesen bis (u32)
    pub fn k_state(c: u16, name: &str) -> Vec<u8> {
        arcade_store::KeyBuf::new().u16(c).bytes(name.as_bytes()).done()
    }
}

/// Die Ordinals einer Kette in einer Lesung (arcade-v1 ixord.rs OrdView, ohne dessen Index-Dateien)
pub struct OrdView<'a> {
    r: &'a ReadTxn<'a>,
    c: u16,
}

impl OrdView<'_> {
    fn at(&self, table: &str, key: &[u8]) -> Result<Option<Vec<u8>>> {
        self.r.get(table, &KeyBuf::new().u16(self.c).bytes(key).done())
    }

    pub fn num(&self, n: u64) -> Result<Option<Vec<u8>>> {
        self.at("ord.v1.num", &n.to_be_bytes())
    }

    pub fn ids(&self, iid: &[u8]) -> Result<Option<Vec<u8>>> {
        self.at("ord.v1.ids", iid)
    }

    pub fn insc(&self, iid: &[u8]) -> Result<Option<Vec<u8>>> {
        self.at("ord.v1.insc", iid)
    }

    pub fn block(&self, h: u32) -> Result<Option<Vec<u8>>> {
        self.at("ord.v1.block", &h.to_be_bytes())
    }

    /// Bis zu `limit` (Nummer, Kennung) hinter `after`, nach der Nummer
    pub fn nums_after(&self, after: Option<u64>, limit: usize) -> Result<Vec<(u64, Vec<u8>)>> {
        let key = |n: u64| KeyBuf::new().u16(self.c).u64(n).done();
        let rows = self.r.scan_after("ord.v1.num", &KeyBuf::new().u16(self.c).done(), after.map(key).as_deref(), limit)?;
        Ok(rows.into_iter().map(|(k, v)| (arcade_store::key::be_u64(&k, 2), v)).collect())
    }
}

pub mod journal {
    pub const ORD: u8 = 1;
    pub const LEDGER: u8 = 2;
    pub const PROFILES: u8 = 3;
    pub const MESSAGES: u8 = 4;
    pub const TAGS: u8 = 8;

    pub fn rider_family(_name: &str) -> Option<u8> {
        None
    }
}

/// Eine Transaktion vom Knoten: (Bytes, Hoehe)
pub type TxSource = Box<dyn Fn(&Hash256) -> std::result::Result<Option<(Vec<u8>, Option<u32>)>, String> + Send + Sync>;

/// Der Ledger EINER Kette (die Regeln nennen die Kettennummer mit, sie steht auch in jedem Schluessel)
pub struct ChainDb {
    store: Store,
    tx: TxSource,
}

impl ChainDb {
    pub fn open(dir: &std::path::Path, indexers: &[&dyn Indexer], tx: TxSource) -> Result<ChainDb> {
        let mut t = vec![TableDef::plain(BLOCKS), TableDef::plain(STATE)];
        t.extend(indexers.iter().flat_map(|i| i.tables()));
        Ok(ChainDb { store: Store::open(dir, &t)?, tx })
    }

    pub fn store(&self, _c: u16) -> &Store {
        &self.store
    }

    /// Gelesen bis zu dieser Hoehe
    pub fn height(&self) -> Result<Option<u32>> {
        self.store.read(|r| Ok(r.get(STATE, b"h")?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes)))
    }

    pub fn hash_at(&self, _c: u16, height: u32) -> Result<Option<Hash256>> {
        self.store.read(|r| Ok(r.get(BLOCKS, &height.to_be_bytes())?.and_then(|v| v.get(..32)?.try_into().ok()).map(Hash256)))
    }

    pub fn tx_raw(&self, _p: &ChainParams, txid: &Hash256) -> Result<Option<(Vec<u8>, Option<u32>)>> {
        (self.tx)(txid).map_err(StoreError::Other)
    }

    pub fn wstore(&self, _c: u16) -> Result<&Store> {
        Ok(&self.store)
    }

    pub fn ord_read<T>(&self, c: u16, f: impl FnOnce(&OrdView) -> Result<T>) -> Result<T> {
        self.store.read(|r| f(&OrdView { r, c }))
    }

    /// Die Ausgabe, wie sie im Block steht. Ob sie noch da ist, sagt der Knoten hier nicht: gefragt wird nur nach Muenzen,
    /// auf denen nach dem Stand des Index eine Inschrift liegt, und die hat bis dahin niemand ausgegeben.
    pub fn coin(&self, p: &ChainParams, op: &OutPoint) -> Result<Option<Coin>> {
        let Some((raw, Some(height))) = self.tx_raw(p, &op.txid)? else { return Ok(None) };
        let t = Tx::parse_with(&raw, &p.format).map_err(|e| StoreError::Other(format!("transaction {}: {e}", op.txid.to_hex())))?;
        Ok(t.outputs.get(op.vout as usize).map(|o| Coin { value: o.value, height, script: o.script_pubkey.clone() }))
    }

    /// Die Muenzen einer Adresse liegen beim Knoten, nicht hier
    pub fn coins_for_script(&self, _p: &ChainParams, _script: &[u8]) -> Result<Vec<(OutPoint, u64, u32)>> {
        Err(StoreError::Other("coins by address are not kept here".into()))
    }

    /// Nur die Transaktionen des Blocks, die den Leser angehen (Bulk). Eine zu viel aendert nichts, eine zu wenig schon:
    /// wer eine Muenze einer Transaktion ausgibt, die schon dabei ist, ist immer auch dabei.
    fn sparse(&self, ix: &dyn Bulk, l: &Logged, p: &ChainParams, block: &Block, height: u32) -> Result<()> {
        let mut near: std::collections::HashSet<[u8; 32]> = Default::default();
        let mut txs = Vec::new();
        for (i, t) in block.txs.iter().enumerate().skip(1) {
            let mut take = ix.candidate(p, t) || t.inputs.iter().any(|x| near.contains(&x.prevout.txid.0));
            for x in &t.inputs {
                if take {
                    break;
                }
                let k = KeyBuf::new().u16(p.chain_no).bytes(&x.prevout.txid.0).u32(x.prevout.vout).done();
                take = !l.w().scan_prefix_limit(ix.live_table(), &k, 1)?.is_empty();
            }
            if take {
                near.insert(t.txid.0);
                txs.push((i as u32, t.clone()));
            }
        }
        let value = |op: &OutPoint| -> Result<u64> {
            // aus demselben Block, sonst vom Knoten
            if let Some(o) = block.txs.iter().find(|t| t.txid == op.txid).and_then(|t| t.outputs.get(op.vout as usize)) {
                return Ok(o.value);
            }
            self.coin(p, op)?.map(|c| c.value).ok_or_else(|| StoreError::Other(format!("the node does not have transaction {}", op.txid.to_hex())))
        };
        let never = || StoreError::Other("only for ordinals of the Bitcoin kind".into());
        ix.connect_sparse(&SparseCtx { l, params: p, height, hash: block.id, txs: &txs, value: &value, whole: &|| Err(never()), values: &|| Err(never()) })
    }

    /// Bloecke anschliessen, alle in einer Schreibung. `keep`: ab dieser Hoehe wird der Rueckweg behalten.
    pub fn connect(&self, p: &ChainParams, ixs: &[&dyn Indexer], blocks: &[(u32, Block, Vec<Vec<Prevout>>)], keep: u32) -> Result<()> {
        self.store.write(|w| {
            for (h, block, prevouts) in blocks {
                let at = w.get(STATE, b"h")?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes);
                if at.is_some_and(|a| a + 1 != *h) {
                    return Err(StoreError::Other(format!("block {h} does not follow {at:?}")));
                }
                let l = Logged::new(w);
                for ix in ixs.iter().filter(|i| *h >= i.start_height(p)) {
                    match ix.bulk() {
                        Some(b) => self.sparse(b, &l, p, block, *h)?,
                        None => ix.connect(&BlockCtx { l: &l, params: p, block, height: *h, prevouts })?,
                    }
                    // ein Leser darf auf dem Stand eines anderen aufbauen (.arcade-Namen auf dem Ledger)
                    if ixs.len() > 1 {
                        l.put(STATE, &schema::k_state(p.chain_no, &format!("ix:{}", ix.name())), &h.to_be_bytes())?;
                    }
                }
                let mut row = block.id.0.to_vec();
                if *h >= keep {
                    row.extend(undo::encode(&l.into_ops()));
                }
                w.put(BLOCKS, &h.to_be_bytes(), &row)?;
                w.put(STATE, b"h", &h.to_be_bytes())?;
            }
            // alte Rueckwege weg (die Kennung bleibt)
            if let Some((first, _, _)) = blocks.first() {
                let n = blocks.len() as u32;
                for h in (first.saturating_sub(n)..=first + n).filter_map(|h| h.checked_sub(undo::DEPTH)) {
                    if let Some(v) = w.get(BLOCKS, &h.to_be_bytes())?.filter(|v| v.len() > 32) {
                        w.put(BLOCKS, &h.to_be_bytes(), &v[..32])?;
                    }
                }
            }
            Ok(())
        })
    }

    /// Den obersten Block zuruecknehmen; Ok(false): sein Rueckweg ist nicht mehr da (dann neu von vorn)
    pub fn disconnect(&self) -> Result<bool> {
        self.store.write(|w| {
            let Some(h) = w.get(STATE, b"h")?.and_then(|v| v.try_into().ok()).map(u32::from_be_bytes) else { return Ok(false) };
            let row = w.get(BLOCKS, &h.to_be_bytes())?.unwrap_or_default();
            let Some(ops) = row.get(32..).filter(|o| !o.is_empty()) else { return Ok(false) };
            undo::apply(w, &undo::decode(ops)?)?;
            w.del(BLOCKS, &h.to_be_bytes())?;
            match h.checked_sub(1).filter(|b| w.contains(BLOCKS, &b.to_be_bytes()).unwrap_or(false)) {
                Some(b) => w.put(STATE, b"h", &b.to_be_bytes())?,
                None => {
                    w.del(STATE, b"h")?;
                }
            }
            Ok(true)
        })
    }

    /// Alles leeren (neu von vorn)
    pub fn wipe(&self, ixs: &[&dyn Indexer]) -> Result<()> {
        self.store.write(|w: &WriteTxn| {
            for t in ixs.iter().flat_map(|i| i.tables()) {
                w.clear(t.name)?;
            }
            w.clear(BLOCKS)?;
            w.clear(STATE)
        })
    }
}

pub mod undo {
    //! Jede Aenderung eines Blocks mit dem Wert davor, damit er sich bei einem Reorg genau zuruecknehmen laesst
    use arcade_store::{Result, StoreError, WriteTxn};
    use std::cell::RefCell;

    /// So viele Bloecke lassen sich zuruecknehmen
    pub const DEPTH: u32 = 1_000;

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct UndoOp {
        pub table: String,
        pub key: Vec<u8>,
        pub old: Option<Vec<u8>>,
    }

    pub struct Logged<'a, 'db> {
        w: &'a WriteTxn<'db>,
        ops: RefCell<Vec<UndoOp>>,
    }

    impl<'a, 'db> Logged<'a, 'db> {
        pub fn new(w: &'a WriteTxn<'db>) -> Self {
            Logged { w, ops: RefCell::default() }
        }

        /// Zum Lesen, was Logged nicht hat; geschrieben wird nur ueber put und del
        pub fn w(&self) -> &'a WriteTxn<'db> {
            self.w
        }

        pub fn get(&self, table: &str, key: &[u8]) -> Result<Option<Vec<u8>>> {
            self.w.get(table, key)
        }

        pub fn scan(&self, table: &str, prefix: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>> {
            self.w.scan_prefix(table, prefix)
        }

        /// Hoechstens `limit` Zeilen hinter `after`, und der Schluessel, hinter dem es weitergeht (None: das war alles)
        #[allow(clippy::type_complexity)]
        pub fn scan_page(&self, table: &str, prefix: &[u8], after: Option<&[u8]>, limit: usize) -> Result<(Vec<(Vec<u8>, Vec<u8>)>, Option<Vec<u8>>)> {
            let rows = self.w.scan_after(table, prefix, after, limit.max(1))?;
            let next = if rows.len() == limit.max(1) { rows.last().map(|r| r.0.clone()) } else { None };
            Ok((rows, next))
        }

        pub fn put(&self, table: &str, key: &[u8], val: &[u8]) -> Result<()> {
            let old = self.get(table, key)?;
            if old.as_deref() == Some(val) {
                return Ok(());
            }
            self.w.put(table, key, val)?;
            self.ops.borrow_mut().push(UndoOp { table: table.into(), key: key.to_vec(), old });
            Ok(())
        }

        pub fn del(&self, table: &str, key: &[u8]) -> Result<()> {
            if let Some(old) = self.get(table, key)? {
                self.w.del(table, key)?;
                self.ops.borrow_mut().push(UndoOp { table: table.into(), key: key.to_vec(), old: Some(old) });
            }
            Ok(())
        }

        pub fn into_ops(self) -> Vec<UndoOp> {
            self.ops.into_inner()
        }
    }

    pub fn apply(w: &WriteTxn, ops: &[UndoOp]) -> Result<()> {
        for op in ops.iter().rev() {
            match &op.old {
                Some(v) => w.put(&op.table, &op.key, v)?,
                None => {
                    w.del(&op.table, &op.key)?;
                }
            }
        }
        Ok(())
    }

    /// Nie leer (die Anzahl steht vorn): ein Block ohne Aenderungen hat einen Rueckweg, einer ohne Rueckweg nicht
    pub fn encode(ops: &[UndoOp]) -> Vec<u8> {
        let mut o = (ops.len() as u32).to_le_bytes().to_vec();
        let mut put = |b: &[u8]| {
            o.extend_from_slice(&(b.len() as u32).to_le_bytes());
            o.extend_from_slice(b);
        };
        for op in ops {
            put(op.table.as_bytes());
            put(&op.key);
            match &op.old {
                Some(v) => {
                    put(&[1]);
                    put(v);
                }
                None => put(&[0]),
            }
        }
        o
    }

    pub fn decode(b: &[u8]) -> Result<Vec<UndoOp>> {
        let bad = || StoreError::Other("a block's undo record is damaged".into());
        let mut at = 0usize;
        let n = u32::from_le_bytes(b.get(..4).ok_or_else(bad)?.try_into().unwrap());
        at += 4;
        let mut take = || -> Result<Vec<u8>> {
            let len = u32::from_le_bytes(b.get(at..at + 4).ok_or_else(bad)?.try_into().unwrap()) as usize;
            let v = b.get(at + 4..at + 4 + len).ok_or_else(bad)?.to_vec();
            at += 4 + len;
            Ok(v)
        };
        let mut out = Vec::new();
        for _ in 0..n {
            let table = String::from_utf8(take()?).map_err(|_| bad())?;
            let key = take()?;
            let old = if take()? == [1] { Some(take()?) } else { None };
            out.push(UndoOp { table, key, old });
        }
        if at != b.len() {
            return Err(bad());
        }
        Ok(out)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use arcade_store::{Store, TableDef};

        #[test]
        fn a_block_goes_back_exactly() {
            let d = std::env::temp_dir().join(format!("arcledger-undo-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            let s = Store::open(&d, &[TableDef::plain("t")]).unwrap();
            s.write(|w| { w.put("t", b"a", b"1")?; w.put("t", b"b", b"") }).unwrap();
            let before = s.read(|r| r.scan_prefix("t", b"")).unwrap();
            let ops = s.write(|w| {
                let l = Logged::new(w);
                l.put("t", b"a", b"2")?;
                l.put("t", b"a", b"3")?;
                l.del("t", b"b")?;
                l.put("t", b"c", b"")?;
                l.put("t", b"c", b"")?;
                l.del("t", b"nothing")?;
                Ok(l.into_ops())
            }).unwrap();
            assert_eq!(ops.len(), 4);
            let ops = decode(&encode(&ops)).unwrap();
            assert!(decode(&encode(&ops)[..9]).is_err() && !encode(&[]).is_empty());
            s.write(|w| apply(w, &ops)).unwrap();
            assert_eq!(s.read(|r| r.scan_prefix("t", b"")).unwrap(), before);
            drop(s);
            std::fs::remove_dir_all(d).unwrap();
        }
    }
}
