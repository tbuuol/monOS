//! Was die Ledger-Regeln (vendor/arcade-ledger) von einer Kette brauchen, mit den Namen von arcade-v1
//! crates/arcade-chaindb: ein Block mit den Ausgaben, die er ausgibt (BlockCtx), das Schreiben mit Rueckweg (undo::Logged)
//! und das Lesen (ChainDb). Bloecke und Transaktionen liegen bei unseren Knoten, hier nur der Ledger.

use arcade_chain::params::ChainParams;
use arcade_chain::{Block, Hash256};
use arcade_store::{Result, Store, StoreError, TableDef, WriteTxn};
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
}

pub mod journal {
    pub const LEDGER: u8 = 2;
    pub const PROFILES: u8 = 3;
    pub const MESSAGES: u8 = 4;
    pub const TAGS: u8 = 8;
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
                    ix.connect(&BlockCtx { l: &l, params: p, block, height: *h, prevouts })?;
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
