//! A chain's files in its directory. The core keeps no database: coins and indexes are the module's (its own DB).
//!
//!   headers.dat  the best chain's headers, 112 bytes each at height * 112: block id (32) + header (80)
//!   blocks.dat   raw blocks as they came, appended; blkpos.dat: 12 bytes per height (offset u64, length u32)
//!   core.state   htip and stored (heights), written whole and renamed in place
//!
//! The formats are the same as chaind's first generation, so a directory of raw blocks from there can be adopted.

use arcade_chain::{Hash256, Header};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, RwLock};

pub const HREC: u64 = 112;

pub struct ChainStore {
    dir: PathBuf,
    headers: File,
    blocks: File,
    blkpos: File,
    blocks_len: AtomicU64,
    /// block id (first 8 bytes) -> height on the best chain; rebuilt from headers.dat at start
    ids: RwLock<HashMap<u64, u32>>,
    state: Mutex<()>,
    /// one block is put in its place at a time
    put: Mutex<()>,
}

fn open(dir: &Path, name: &str) -> std::io::Result<File> {
    OpenOptions::new().read(true).write(true).create(true).truncate(false).open(dir.join(name))
}

fn key8(id: &Hash256) -> u64 {
    u64::from_le_bytes(id.0[..8].try_into().unwrap())
}

impl ChainStore {
    pub fn open(dir: &Path) -> Result<ChainStore, String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let f = |n: &str| open(dir, n).map_err(|e| format!("{}/{n}: {e}", dir.display()));
        let blocks = f("blocks.dat")?;
        let len = blocks.metadata().map(|m| m.len()).unwrap_or(0);
        Ok(ChainStore {
            dir: dir.to_path_buf(),
            headers: f("headers.dat")?,
            blkpos: f("blkpos.dat")?,
            blocks,
            blocks_len: len.into(),
            ids: RwLock::new(HashMap::new()),
            state: Mutex::new(()),
            put: Mutex::new(()),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Take over the raw blocks of a directory of chaind's first generation (same files: headers.dat, blocks.dat,
    /// blkpos.dat), so a chain need not be downloaded again (Kotia, plan stage B, 2026-11-30). `from` is only read; `to`
    /// must hold no headers yet. The state written is the highest height up to which every header links to the one
    /// below and every block is there, starting at `genesis`; stage Init (not Live): the core goes on from there, and
    /// the module indexes everything when the chain is Live. With `live` the state says Live at that height at once.
    /// Returns that height.
    pub fn adopt(from: &Path, to: &Path, genesis: &Hash256, live: bool) -> Result<u32, String> {
        std::fs::create_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
        if std::fs::metadata(to.join("headers.dat")).map(|m| m.len()).unwrap_or(0) > 0 {
            return Err(format!("{} already holds headers: nothing taken over", to.display()));
        }
        for n in ["headers.dat", "blocks.dat", "blkpos.dat"] {
            std::fs::copy(from.join(n), to.join(n)).map_err(|e| format!("{} -> {}: {e}", from.join(n).display(), to.join(n).display()))?;
        }
        let st = ChainStore::open(to)?;
        match st.header(0) {
            Some((id, _)) if id == *genesis => {}
            _ => return Err("block 0 is not this chain's genesis: nothing taken over".into()),
        }
        let n = (std::fs::metadata(to.join("headers.dat")).map_err(|e| e.to_string())?.len() / HREC) as u32;
        let mut top = 0;
        let mut below = *genesis;
        for h in 1..n {
            let Some((id, hd)) = st.header(h) else { break };
            if hd.prev != below || st.block_len(h) == 0 {
                break;
            }
            below = id;
            top = h;
        }
        // live: the adopted blocks count as checked and current (stage Live at once, live_at = their height; the user's
        // choice for Kotia 2026-11-30, whose peers were gone: the data was checked in full by chaind-old and by the replay)
        st.write_state(top, top, live, if live { top } else { 0 })?;
        Ok(top)
    }

    /// The stored length of block `height` (0: not stored), without reading it.
    pub fn block_len(&self, height: u32) -> u32 {
        let mut p = [0u8; 12];
        if self.blkpos.read_exact_at(&mut p, height as u64 * 12).is_err() {
            return 0;
        }
        u32::from_le_bytes(p[8..].try_into().unwrap())
    }

    // ---- headers.dat ----
    pub fn put_header(&self, height: u32, id: &Hash256, h: &Header) -> Result<(), String> {
        let mut rec = [0u8; HREC as usize];
        rec[..32].copy_from_slice(&id.0);
        rec[32..].copy_from_slice(&h.encode());
        self.headers.write_all_at(&rec, height as u64 * HREC).map_err(|e| format!("headers.dat: {e}"))
    }

    pub fn header(&self, height: u32) -> Option<(Hash256, Header)> {
        let mut rec = [0u8; HREC as usize];
        self.headers.read_exact_at(&mut rec, height as u64 * HREC).ok()?;
        Some((Hash256(rec[..32].try_into().unwrap()), Header::parse(rec[32..].try_into().unwrap())))
    }

    pub fn id_at(&self, height: u32) -> Option<Hash256> {
        let mut id = [0u8; 32];
        self.headers.read_exact_at(&mut id, height as u64 * HREC).ok()?;
        Some(Hash256(id))
    }

    // ---- id -> height ----
    pub fn index_id(&self, id: &Hash256, height: u32) {
        self.ids.write().unwrap().insert(key8(id), height);
    }

    pub fn unindex_id(&self, id: &Hash256) {
        self.ids.write().unwrap().remove(&key8(id));
    }

    /// The height of a block id on the best chain.
    pub fn height_of(&self, id: &Hash256) -> Option<u32> {
        let h = *self.ids.read().unwrap().get(&key8(id))?;
        (self.id_at(h).as_ref() == Some(id)).then_some(h)
    }

    /// The heights of all block ids up to `htip`, from headers.dat in big pieces (one id at a time took 33 of the 50 seconds
    /// a start of six chains took, 2026-12-26)
    pub fn load_ids(&self, htip: u32) {
        const PIECE: usize = 65_536 * HREC as usize;
        let all = htip as usize + 1;
        // room for the blocks to come, so that it need not grow soon
        let mut m = HashMap::with_capacity(all + all / 16);
        let mut buf = vec![0u8; PIECE.min(all * HREC as usize)];
        let mut h = 0;
        while h < all {
            let want = buf.len().min((all - h) * HREC as usize);
            let mut got = 0;
            while got < want {
                match self.headers.read_at(&mut buf[got..want], h as u64 * HREC + got as u64) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            for rec in buf[..got].chunks_exact(HREC as usize) {
                m.insert(u64::from_le_bytes(rec[..8].try_into().unwrap()), h as u32);
                h += 1;
            }
            if got < want {
                break;
            }
        }
        *self.ids.write().unwrap() = m;
    }

    // ---- blocks.dat ----
    pub fn put_block(&self, height: u32, raw: &[u8]) -> Result<(), String> {
        let _g = self.put.lock().unwrap();
        self.put_block_locked(height, raw)
    }

    /// Another copy of the block at `height` in place of the one there (net/again.rs); only while the best chain has that
    /// block there. A reorg puts its own block there later, never before: the headers change first.
    pub fn replace_block(&self, height: u32, id: &Hash256, raw: &[u8]) -> Result<(), String> {
        let _g = self.put.lock().unwrap();
        if self.id_at(height).as_ref() != Some(id) {
            return Err("the block is not on the best chain any more".into());
        }
        self.put_block_locked(height, raw)
    }

    fn put_block_locked(&self, height: u32, raw: &[u8]) -> Result<(), String> {
        let off = self.blocks_len.fetch_add(raw.len() as u64, Ordering::SeqCst);
        self.blocks.write_all_at(raw, off).map_err(|e| format!("blocks.dat: {e}"))?;
        let mut p = [0u8; 12];
        p[..8].copy_from_slice(&off.to_le_bytes());
        p[8..].copy_from_slice(&(raw.len() as u32).to_le_bytes());
        self.blkpos.write_all_at(&p, height as u64 * 12).map_err(|e| format!("blkpos.dat: {e}"))
    }

    pub fn block(&self, height: u32) -> Option<Vec<u8>> {
        let mut p = [0u8; 12];
        self.blkpos.read_exact_at(&mut p, height as u64 * 12).ok()?;
        let off = u64::from_le_bytes(p[..8].try_into().unwrap());
        let n = u32::from_le_bytes(p[8..].try_into().unwrap()) as usize;
        if n == 0 {
            return None;
        }
        let mut v = vec![0u8; n];
        self.blocks.read_exact_at(&mut v, off).ok()?;
        Some(v)
    }

    /// Where the block at `height` lies in blocks.dat (offset, length). blocks.dat only grows: a block a reorg replaced
    /// stays readable at its old place (block_at), though its height now points to the new one.
    pub fn block_pos(&self, height: u32) -> Option<(u64, u32)> {
        let mut p = [0u8; 12];
        self.blkpos.read_exact_at(&mut p, height as u64 * 12).ok()?;
        let n = u32::from_le_bytes(p[8..].try_into().unwrap());
        (n > 0).then(|| (u64::from_le_bytes(p[..8].try_into().unwrap()), n))
    }

    /// The raw block at a place `block_pos` gave
    pub fn block_at(&self, off: u64, len: u32) -> Option<Vec<u8>> {
        let mut v = vec![0u8; len as usize];
        self.blocks.read_exact_at(&mut v, off).ok()?;
        Some(v)
    }

    /// A raw block from byte `off` to its end (the txindex: one transaction, as Core seeks to it in the block file)
    pub fn block_from(&self, height: u32, off: u32) -> Option<Vec<u8>> {
        let mut p = [0u8; 12];
        self.blkpos.read_exact_at(&mut p, height as u64 * 12).ok()?;
        let at = u64::from_le_bytes(p[..8].try_into().unwrap());
        let n = u32::from_le_bytes(p[8..].try_into().unwrap());
        if n == 0 || off >= n {
            return None;
        }
        let mut v = vec![0u8; (n - off) as usize];
        self.blocks.read_exact_at(&mut v, at + off as u64).ok()?;
        Some(v)
    }

    pub fn sync_files(&self) {
        let _ = self.headers.sync_data();
        let _ = self.blocks.sync_data();
        let _ = self.blkpos.sync_data();
    }

    // ---- core.state ----
    /// (htip, stored, live, live_at); 0, 0, false, 0 when the directory is new
    pub fn read_state(&self) -> (u32, u32, bool, u32) {
        let t = std::fs::read_to_string(self.dir.join("core.state")).unwrap_or_default();
        let get = |k: &str| t.lines().find_map(|l| l.strip_prefix(k)).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
        (get("htip="), get("stored="), get("live=") == 1, get("live_at="))
    }

    /// Files first (so what the state says is on disk), then the state, atomically.
    pub fn write_state(&self, htip: u32, stored: u32, live: bool, live_at: u32) -> Result<(), String> {
        let _g = self.state.lock().unwrap();
        self.sync_files();
        let tmp = self.dir.join("core.state.tmp");
        std::fs::write(&tmp, format!("htip={htip}\nstored={stored}\nlive={}\nlive_at={live_at}\n", live as u8)).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, self.dir.join("core.state")).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("chaind-store-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn blocks_state_and_ids_round_trip() {
        let d = tmp("a");
        let s = ChainStore::open(&d).unwrap();
        s.put_block(1, b"hello").unwrap();
        s.put_block(2, b"world!").unwrap();
        assert_eq!(s.block(1).unwrap(), b"hello");
        assert_eq!(s.block(2).unwrap(), b"world!");
        assert!(s.block(3).is_none());
        assert_eq!(s.read_state(), (0, 0, false, 0));
        s.write_state(7, 2, true, 5).unwrap();
        drop(s);
        let s = ChainStore::open(&d).unwrap();
        assert_eq!(s.read_state(), (7, 2, true, 5));
        assert_eq!(s.block(2).unwrap(), b"world!");
        s.put_block(3, b"again").unwrap(); // appends after what was there
        assert_eq!(s.block(3).unwrap(), b"again");
        assert_eq!(s.block(1).unwrap(), b"hello");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_block_is_replaced_only_while_it_is_on_the_best_chain() {
        let d = tmp("c");
        let s = ChainStore::open(&d).unwrap();
        let (a, b) = (Hash256([1u8; 32]), Hash256([2u8; 32]));
        s.put_header(3, &a, &Header::parse(&[0u8; 80])).unwrap();
        s.put_block(3, b"a changed copy").unwrap();
        s.put_block(4, b"next").unwrap();
        let old = s.block_pos(3).unwrap();
        s.replace_block(3, &a, b"whole").unwrap();
        assert_eq!((s.block(3).unwrap(), s.block(4).unwrap()), (b"whole".to_vec(), b"next".to_vec()));
        assert_eq!(s.block_at(old.0, old.1).unwrap(), b"a changed copy", "the old one stays readable at its place");
        // a reorg came in between
        s.put_header(3, &b, &Header::parse(&[0u8; 80])).unwrap();
        assert!(s.replace_block(3, &a, b"late").is_err());
        assert_eq!(s.block(3).unwrap(), b"whole");
        assert!(s.replace_block(9, &a, b"x").is_err());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Read in pieces: every id of every height, also where a piece ends, up to the height asked for or the end of the file
    #[test]
    fn all_ids_are_found_again_after_a_start() {
        let d = tmp("ids");
        let s = ChainStore::open(&d).unwrap();
        let id = |h: u32| Hash256(arcade_chain::hash::sha256(&h.to_le_bytes()));
        let n = 65_536 * 2 + 10;
        let all: Vec<u8> = (0..n).flat_map(|h| [&id(h).0[..], &[0; 80]].concat()).collect();
        s.headers.write_all_at(&all, 0).unwrap();
        for (htip, last) in [(n - 1, n - 1), (65_535, 65_535), (65_536, 65_536), (7, 7), (n + 1000, n - 1), (0, 0)] {
            s.load_ids(htip);
            assert_eq!(s.ids.read().unwrap().len() as u32, last + 1);
            for h in (0..=last).step_by(if last > 1000 { 101 } else { 1 }).chain([last]) {
                assert_eq!(s.height_of(&id(h)), Some(h));
            }
            assert_eq!(s.height_of(&id(last + 1)), None);
        }
        // a last one cut short does not count
        s.headers.set_len(5 * HREC + 40).unwrap();
        s.load_ids(20);
        assert_eq!((s.height_of(&id(4)), s.height_of(&id(5)), s.ids.read().unwrap().len()), (Some(4), None, 5));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn headers_and_height_of() {
        let d = tmp("b");
        let s = ChainStore::open(&d).unwrap();
        let h = Header::parse(&[0u8; 80]);
        let id = Hash256([9u8; 32]);
        s.put_header(5, &id, &h).unwrap();
        s.index_id(&id, 5);
        assert_eq!(s.id_at(5), Some(id));
        assert_eq!(s.height_of(&id), Some(5));
        s.unindex_id(&id);
        assert_eq!(s.height_of(&id), None);
        s.load_ids(5);
        assert_eq!(s.height_of(&id), Some(5));
        let _ = std::fs::remove_dir_all(&d);
    }
}
