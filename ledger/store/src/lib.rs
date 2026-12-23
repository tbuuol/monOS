//! Ablage des Ledgers: eine LMDB je Kette. Namen und Aufrufe wie arcade-v1 crates/arcade-store, damit die Regeln dort
//! (vendor/arcade-ledger) unveraendert bleiben; nur was sie und chaindb brauchen. src/key.rs ist unveraendert von dort.
//!
//! Alle Tabellen werden beim Oeffnen genannt; eine unbekannte ist ein Fehler, nie eine leere Antwort. Geschrieben wird
//! nur in `Store::write`: ganz oder gar nicht.

pub mod key;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use heed::types::Bytes;
use heed::{Database, Env, EnvOpenOptions, RoTxn, RwTxn};

pub use key::KeyBuf;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("lmdb: {0}")]
    Lmdb(#[from] heed::Error),
    #[error("table `{0}` is not declared")]
    UnknownTable(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, StoreError>;

#[derive(Clone, Copy, Debug)]
pub struct TableDef {
    pub name: &'static str,
}

impl TableDef {
    pub const fn plain(name: &'static str) -> Self {
        TableDef { name }
    }
}

type Db = Database<Bytes, Bytes>;
type Row = (Vec<u8>, Vec<u8>);

/// Obergrenze der Datei (nur Adressraum, belegt wird, was drinsteht)
const MAP: usize = 16 << 30;

pub struct Store {
    env: Env,
    dbs: HashMap<&'static str, Db>,
}

impl Store {
    pub fn open(dir: impl AsRef<Path>, tables: &[TableDef]) -> Result<Store> {
        let dir = dir.as_ref();
        std::fs::create_dir_all(dir).map_err(|e| StoreError::Other(format!("{}: {e}", dir.display())))?;
        // Sicher, solange nur ein Programm die Datei offen hat (main.rs: eine Instanz je Verzeichnis)
        let env = unsafe { EnvOpenOptions::new().map_size(MAP).max_dbs(tables.len() as u32 + 4).max_readers(64).open(dir)? };
        let mut w = env.write_txn()?;
        let mut dbs = HashMap::new();
        for t in tables {
            dbs.insert(t.name, env.create_database(&mut w, Some(t.name))?);
        }
        w.commit()?;
        Ok(Store { env, dbs })
    }

    pub fn read<T>(&self, f: impl FnOnce(&ReadTxn) -> Result<T>) -> Result<T> {
        f(&ReadTxn { txn: self.env.read_txn()?, dbs: &self.dbs })
    }

    pub fn write<T>(&self, f: impl FnOnce(&WriteTxn) -> Result<T>) -> Result<T> {
        let w = WriteTxn { txn: RefCell::new(self.env.write_txn()?), dbs: &self.dbs };
        let got = f(&w)?;
        w.txn.into_inner().commit()?;
        Ok(got)
    }

    /// Belegte Bytes auf der Platte
    pub fn bytes(&self) -> u64 {
        self.env.real_disk_size().unwrap_or(0)
    }
}

fn db(dbs: &HashMap<&'static str, Db>, table: &str) -> Result<Db> {
    dbs.get(table).copied().ok_or_else(|| StoreError::UnknownTable(table.into()))
}

fn scan(t: &RoTxn, d: Db, prefix: &[u8], after: Option<&[u8]>, limit: usize) -> Result<Vec<Row>> {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    // LMDB sucht nicht nach einem leeren Schluessel
    let from = match after {
        Some(a) if !a.is_empty() => Excluded(a),
        _ if prefix.is_empty() => Unbounded,
        _ => Included(prefix),
    };
    let mut out = Vec::new();
    for r in d.range(t, &(from, Unbounded))? {
        let (k, v) = r?;
        if out.len() >= limit || !k.starts_with(prefix) {
            break;
        }
        out.push((k.to_vec(), v.to_vec()));
    }
    Ok(out)
}

/// Der letzte Eintrag unter `prefix`
fn last(t: &RoTxn, d: Db, prefix: &[u8]) -> Result<Option<Row>> {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let mut upper = prefix.to_vec();
    while upper.last() == Some(&0xff) {
        upper.pop();
    }
    if let Some(b) = upper.last_mut() {
        *b += 1;
    }
    let to = if upper.is_empty() { Unbounded } else { Excluded(&upper[..]) };
    let from = if prefix.is_empty() { Unbounded } else { Included(prefix) };
    let found = d.rev_range(t, &(from, to))?.next().transpose()?;
    Ok(found.filter(|(k, _)| k.starts_with(prefix)).map(|(k, v)| (k.to_vec(), v.to_vec())))
}

pub struct ReadTxn<'db> {
    txn: RoTxn<'db>,
    dbs: &'db HashMap<&'static str, Db>,
}

pub struct WriteTxn<'db> {
    txn: RefCell<RwTxn<'db>>,
    dbs: &'db HashMap<&'static str, Db>,
}

macro_rules! read_methods {
    ($me:ident, $txn:expr) => {
        pub fn get(&self, table: &str, key: &[u8]) -> Result<Option<Vec<u8>>> {
            let $me = self;
            Ok(db(self.dbs, table)?.get(&$txn, key)?.map(<[u8]>::to_vec))
        }

        pub fn contains(&self, table: &str, key: &[u8]) -> Result<bool> {
            Ok(self.get(table, key)?.is_some())
        }

        /// Alles, dessen Schluessel mit `prefix` beginnt, in der Reihenfolge der Schluessel
        pub fn scan_prefix(&self, table: &str, prefix: &[u8]) -> Result<Vec<Row>> {
            self.scan_after(table, prefix, None, usize::MAX)
        }

        pub fn scan_prefix_limit(&self, table: &str, prefix: &[u8], limit: usize) -> Result<Vec<Row>> {
            self.scan_after(table, prefix, None, limit)
        }

        /// Hoechstens `limit` Eintraege unter `prefix`, hinter `after` (ausschliesslich) beginnend
        pub fn scan_after(&self, table: &str, prefix: &[u8], after: Option<&[u8]>, limit: usize) -> Result<Vec<Row>> {
            let $me = self;
            scan(&$txn, db(self.dbs, table)?, prefix, after, limit)
        }

        /// (Zeilen, Bytes, letzter Schluessel) unter `prefix`
        #[allow(clippy::type_complexity)]
        pub fn sum_prefix(&self, table: &str, prefix: &[u8], after: Option<&[u8]>, limit: usize) -> Result<(u64, u64, Option<Vec<u8>>)> {
            let rows = self.scan_after(table, prefix, after, limit)?;
            Ok((rows.len() as u64, rows.iter().map(|(k, v)| (k.len() + v.len()) as u64).sum(), rows.last().map(|r| r.0.clone())))
        }

        pub fn last_with_prefix(&self, table: &str, prefix: &[u8]) -> Result<Option<Row>> {
            let $me = self;
            last(&$txn, db(self.dbs, table)?, prefix)
        }
    };
}

impl ReadTxn<'_> {
    read_methods!(me, me.txn);
}

impl WriteTxn<'_> {
    read_methods!(me, me.txn.borrow());

    pub fn put(&self, table: &str, key: &[u8], value: &[u8]) -> Result<()> {
        Ok(db(self.dbs, table)?.put(&mut self.txn.borrow_mut(), key, value)?)
    }

    pub fn del(&self, table: &str, key: &[u8]) -> Result<bool> {
        Ok(db(self.dbs, table)?.delete(&mut self.txn.borrow_mut(), key)?)
    }

    pub fn clear(&self, table: &str) -> Result<()> {
        Ok(db(self.dbs, table)?.clear(&mut self.txn.borrow_mut())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fresh(name: &str) -> (Store, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("arcledger-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        (Store::open(&d, &[TableDef::plain("a"), TableDef::plain("b")]).unwrap(), d)
    }

    #[test]
    fn rows_come_in_key_order_and_only_under_their_prefix() {
        let (s, d) = fresh("order");
        s.write(|w| {
            for k in [&b"x1"[..], b"x3", b"x2", b"y", b"w\xff", b"x\xff\xff"] {
                w.put("a", k, k)?;
            }
            w.put("a", b"x2", b"")?;
            Ok(())
        }).unwrap();
        s.read(|r| {
            let keys = |v: Vec<Row>| v.into_iter().map(|x| x.0).collect::<Vec<_>>();
            assert_eq!(keys(r.scan_prefix("a", b"x")?), [&b"x1"[..], b"x2", b"x3", b"x\xff\xff"]);
            assert_eq!(keys(r.scan_after("a", b"x", Some(b"x1"), 2)?), [&b"x2"[..], b"x3"]);
            assert_eq!(keys(r.scan_after("a", b"x", Some(b"x\xff\xff"), 2)?), [] as [&[u8]; 0]);
            assert_eq!(r.last_with_prefix("a", b"x")?.unwrap().0, b"x\xff\xff");
            assert_eq!(r.last_with_prefix("a", b"w")?.unwrap().0, b"w\xff");
            assert_eq!(r.last_with_prefix("a", b"x\xff")?.unwrap().0, b"x\xff\xff");
            assert_eq!(r.last_with_prefix("a", b"v")?, None);
            assert_eq!(r.get("a", b"x2")?.as_deref(), Some(&b""[..]));
            assert_eq!(r.scan_prefix("a", b"")?.len(), 6);
            assert_eq!(r.last_with_prefix("a", b"")?.unwrap().0, b"y");
            assert!(r.scan_prefix("b", b"")?.is_empty() && r.last_with_prefix("b", b"")?.is_none());
            assert!(matches!(r.get("c", b"x"), Err(StoreError::UnknownTable(_))));
            // zwei Leser zugleich in einem Faden
            s.read(|q| q.get("a", b"y")).unwrap().unwrap();
            Ok(())
        }).unwrap();
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_write_is_whole_or_not_at_all_and_long_keys_fit() {
        let (s, d) = fresh("whole");
        let long = vec![7u8; 1500];
        s.write(|w| w.put("b", &long, b"1")).unwrap();
        let e: Result<()> = s.write(|w| {
            w.del("b", &long)?;
            w.put("a", b"k", b"v")?;
            assert_eq!(w.get("a", b"k")?.as_deref(), Some(&b"v"[..]), "a write reads its own rows");
            Err(StoreError::Other("no".into()))
        });
        assert!(e.is_err());
        s.read(|r| {
            assert!(r.contains("b", &long)? && !r.contains("a", b"k")?);
            Ok(())
        }).unwrap();
        drop(s);
        std::fs::remove_dir_all(d).unwrap();
    }
}
