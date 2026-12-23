//! The transaction index, as Core's `txindex=1`: where every transaction of the chain lies, and nothing else.
//!
//! Its own RocksDB database beside the coin index (`<chain dir>/txindex.rocks`), with its own height: it can be moved
//! aside and made again without the coin index noticing. Its own thread reads the raw blocks and follows the coin
//! index, never ahead of it and never holding it up.
//!
//! The keys as Bitcoin Core makes them (txindex_key.h; user 2026-12-13: "txindex auf core standard mit 5 bytes"):
//!
//!   tx    5 bytes of the salted SipHash-2-4 of the txid | VARINT(height) | byte offset of the tx in the block (3,
//!         BE) -> nothing
//!   meta  "done" -> the highest block it holds; "done_id" -> that block's id; "salt" -> the SipHash key (16 bytes,
//!         random, made once); "format" -> "core5"
//!
//! What a key promises is checked: the transaction is read at its offset (only it, as Core seeks into the block file)
//! and its txid compared, so a key shared by two transactions costs one more read, never a wrong answer. A key left
//! by a block a reorg took away is the same: the block now at that height does not hold that transaction there. The
//! salt is the node's own, so nobody can make transactions whose keys collide on purpose.

use arcade_chain::{Block, Format, Hash256, Reader, Tx};
use crate::coreenc::{get_varint, put_varint};
use crate::kv::{Env, RwTxn, Table};
use crate::ChainView;
use serde_json::{json, Value};
use std::hash::Hasher;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// keys per commit while it catches up
const PIECE: usize = 4_000_000;
/// the longest a commit waits for more keys
const PIECE_TIME: Duration = Duration::from_secs(30);
/// the bytes of the hashed txid in a key (Core: HASH_PREFIX_SIZE 5)
const HASH_PREFIX: usize = 5;
/// what meta "format" says for these keys
const FORMAT: &[u8] = b"core5";

pub struct TxIndex {
    env: Env,
    tx: Table,
    meta: Table,
    salt: (u64, u64),
}

/// Where a block's transactions start in its raw bytes, from the parsed block and the length of the raw block: what is
/// behind them (the block signature, MWEB's extension) is known, and the transactions' bytes are exactly theirs
pub fn tx_offsets(b: &Block, raw_len: usize) -> Result<Vec<u32>, String> {
    let sig = b.sig.as_ref().map_or(0, |s| compact_len(s.len()) + s.len());
    let txs: usize = b.txs.iter().map(|t| t.raw.len()).sum();
    let mut at = raw_len.checked_sub(b.extra.len() + sig + txs).ok_or("block shorter than its transactions")?;
    let mut out = Vec::with_capacity(b.txs.len());
    for t in &b.txs {
        out.push(u32::try_from(at).ok().filter(|&x| x < 1 << 24).ok_or("a transaction past 16 MiB in its block")?);
        at += t.raw.len();
    }
    Ok(out)
}

fn compact_len(n: usize) -> usize {
    match n {
        0..=0xfc => 1,
        0xfd..=0xffff => 3,
        0x1_0000..=0xffff_ffff => 5,
        _ => 9,
    }
}

impl TxIndex {
    pub fn open(dir: &Path) -> Result<TxIndex, String> {
        let path = dir.join("txindex.rocks");
        std::fs::create_dir_all(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let env = Env::open(&path).map_err(|e| e.to_string())?;
        let e = |x: crate::kv::Error| x.to_string();
        let mut w = env.write_txn().map_err(e)?;
        let t = TxIndex::open_in(&env, &mut w, "meta")?;
        w.commit().map_err(e)?;
        Ok(t)
    }

    /// Its tables in a database that holds others too (lentd: coins, transactions and the note of a borrowed chain are
    /// written in one go), made by the caller's transaction; `meta`: the name of its own small table there
    pub fn open_in(env: &Env, w: &mut RwTxn, meta: &str) -> Result<TxIndex, String> {
        let e = |x: crate::kv::Error| x.to_string();
        let tx = env.create_table(w, "tx").map_err(e)?;
        let meta = env.create_table(w, meta).map_err(e)?;
        // a txindex of the old keys (8 bytes of the txid): made again (it is only where transactions lie; user
        // 2026-12-13: all indexes are built again)
        if meta.get(w, b"format").map_err(e)?.as_deref() != Some(FORMAT) {
            tx.clear(w).map_err(e)?;
            meta.clear(w).map_err(e)?;
            let mut salt = [0u8; 16];
            std::fs::File::open("/dev/urandom").and_then(|mut f| std::io::Read::read_exact(&mut f, &mut salt)).map_err(|x| format!("salt: {x}"))?;
            meta.put(w, b"salt", &salt).map_err(e)?;
            meta.put(w, b"format", FORMAT).map_err(e)?;
        }
        let salt = meta.get(w, b"salt").map_err(e)?.filter(|v| v.len() == 16).ok_or("txindex: no salt")?;
        let salt = (u64::from_le_bytes(salt[..8].try_into().unwrap()), u64::from_le_bytes(salt[8..].try_into().unwrap()));
        Ok(TxIndex { env: env.clone(), tx, meta, salt })
    }

    /// The first bytes of a key: the salted SipHash-2-4 of the txid, cut to HASH_PREFIX
    fn prefix(&self, txid: &Hash256) -> [u8; HASH_PREFIX] {
        let mut h = siphasher::sip::SipHasher24::new_with_keys(self.salt.0, self.salt.1);
        h.write(&txid.0);
        h.finish().to_be_bytes()[..HASH_PREFIX].try_into().unwrap()
    }

    fn key(&self, txid: &Hash256, height: u32, off: u32) -> Vec<u8> {
        let mut k = Vec::with_capacity(HASH_PREFIX + 5 + 3);
        k.extend_from_slice(&self.prefix(txid));
        put_varint(&mut k, height as u64);
        k.extend_from_slice(&off.to_be_bytes()[1..]);
        k
    }

    /// The highest block it holds, and that block's id
    pub fn done(&self) -> (u32, Option<[u8; 32]>) {
        let Ok(r) = self.env.read_txn() else { return (0, None) };
        let h = self.meta.get(&r, b"done").ok().flatten().and_then(|v| v.try_into().ok()).map(u32::from_be_bytes).unwrap_or(0);
        let id = self.meta.get(&r, b"done_id").ok().flatten().and_then(|v| v.try_into().ok());
        (h, id)
    }

    /// The blocks `from..` as one commit: their transactions' keys, sorted, and the new height. `blocks` are in height
    /// order, each with the length of its raw block, and follow on the height it holds.
    pub fn add(&self, from: u32, blocks: &[(Block, usize)]) -> Result<(), String> {
        let e = |x: crate::kv::Error| x.to_string();
        let mut w = self.env.write_txn().map_err(e)?;
        self.add_in(&mut w, from, blocks)?;
        w.commit().map_err(e)
    }

    /// As `add`, in the caller's transaction
    pub fn add_in(&self, w: &mut RwTxn, from: u32, blocks: &[(Block, usize)]) -> Result<(), String> {
        let e = |x: crate::kv::Error| x.to_string();
        let mut keys: Vec<(Vec<u8>, Option<Box<[u8]>>)> = Vec::new();
        for (i, (b, len)) in blocks.iter().enumerate() {
            let h = from + i as u32;
            let offs = tx_offsets(b, *len).map_err(|x| format!("block {h}: {x}"))?;
            keys.extend(b.txs.iter().zip(offs).map(|(t, off)| (self.key(&t.txid, h, off), Some(Box::<[u8]>::from(&[][..])))));
        }
        keys.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let Some((last, _)) = blocks.last() else { return Ok(()) };
        w.append(self.tx, keys.into_iter()).map_err(e)?;
        self.meta.put(w, b"done", &(from + blocks.len() as u32 - 1).to_be_bytes()).map_err(e)?;
        self.meta.put(w, b"done_id", &last.id.0).map_err(e)
    }

    /// Back to a height (a reorg): the blocks above it come again. Their keys stay; a lookup checks the transaction.
    fn back_to(&self, h: u32, id: Option<Hash256>) -> Result<(), String> {
        let e = |x: crate::kv::Error| x.to_string();
        let mut w = self.env.write_txn().map_err(e)?;
        self.meta.put(&mut w, b"done", &h.to_be_bytes()).map_err(e)?;
        match id {
            Some(id) => self.meta.put(&mut w, b"done_id", &id.0).map_err(e)?,
            None => self.meta.delete(&mut w, b"done_id").map_err(e)?,
        }
        w.commit().map_err(e)
    }

    /// Where a transaction lies: (height, byte offset in the block, the transaction), checked in the block of the best
    /// chain. `read(height, offset)` gives the raw block from that byte to its end (ChainView::block_from). None: not in
    /// the chain up to the height it holds.
    pub fn find(&self, txid: &Hash256, read: &dyn Fn(u32, u32) -> Option<Vec<u8>>, fmt: &Format) -> Result<Option<(u32, u32, Tx)>, String> {
        let r = self.env.read_txn().map_err(|e| e.to_string())?;
        let found: Vec<Vec<u8>> = self.tx.prefix_iter(&r, &self.prefix(txid)).map_err(|e| e.to_string())?.map(|x| x.map(|(k, _)| k)).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
        drop(r);
        for k in found {
            let mut at = HASH_PREFIX;
            let Some(h) = get_varint(&k, &mut at).and_then(|h| u32::try_from(h).ok()) else { continue };
            let Some(o) = k.get(at..at + 3) else { continue };
            let off = u32::from_be_bytes([0, o[0], o[1], o[2]]);
            let Some(bytes) = read(h, off) else { continue };
            let Ok(t) = Tx::decode_with(&mut Reader::new(&bytes), fmt) else { continue };
            if t.txid == *txid {
                return Ok(Some((h, off, t)));
            }
        }
        Ok(None)
    }

    /// How much it takes on disk (status)
    pub fn disk_bytes(&self) -> u64 {
        self.env.size_on_disk()
    }
}

/// getrawtransaction <txid> [height]: from the mempool, else from the block at `height` of the active chain, else
/// (no height) where the txindex says, checked in that block: {"hex", "height": h | null}
pub fn getrawtransaction(view: &ChainView, tx: Option<&TxIndex>, p: &[Value]) -> Result<Value, crate::module::RpcError> {
    let txid = p.first().and_then(Value::as_str).and_then(|s| arcade_chain::Hash256::from_hex(s).ok()).ok_or((-8, "txid (hex) [height]".to_string()))?;
    let height = match p.get(1) {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.as_u64().and_then(|h| u32::try_from(h).ok()).ok_or((-8, "height: a block height".to_string()))?),
    };
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    if let Some(t) = view.mempool.lock().unwrap().txs.get(&txid) {
        return Ok(json!({"hex": hex(&t.tx.raw), "height": null}));
    }
    let v = view;
    let Some(h) = height else {
        let tx = tx.ok_or_else(|| (-5, format!("No such mempool transaction {} (a confirmed one needs its block height)", txid.to_hex())))?;
        return match tx.find(&txid, &|h, off| v.block_from(h, off), &v.params.format).map_err(|e| (-1, e))? {
            Some((h, _, t)) => Ok(json!({"hex": hex(&t.raw), "height": h})),
            None => Err((-5, format!("No such mempool or blockchain transaction {} (the txindex is at block {})", txid.to_hex(), tx.done().0))),
        };
    };
    let not_found = || (-5, format!("No such mempool transaction {} nor in that block", txid.to_hex()));
    let b = v.block(h).and_then(|raw| arcade_chain::Block::parse_with(&raw, &v.params.format).ok()).ok_or_else(|| (-5, format!("Block {h} is not on disk")))?;
    let t = b.txs.iter().find(|t| t.txid == txid).ok_or_else(not_found)?;
    Ok(json!({"hex": hex(&t.raw), "height": h}))
}

/// The thread: follows the coin index (`indexed`), never ahead of it. `back`: the blocks it makes again after a
/// reorg (as many as the chain module's coin index keeps for one).
pub fn run(view: ChainView, tx: Arc<TxIndex>, back: u32, indexed: impl Fn() -> u32) {
    let say = |s: &str| crate::log::log(&view.chain, &format!("txindex: {s}"));
    let parse = |h: u32| -> Result<(Block, usize), String> {
        let raw = view.block(h).ok_or_else(|| format!("block {h} is not on disk"))?;
        Block::parse_with(&raw, &view.params.format).map(|b| (b, raw.len())).map_err(|e| format!("block {h} does not parse: {e}"))
    };
    let (start, _) = tx.done();
    say(&format!("starts at block {start}"));
    let mut last_say = Instant::now();
    let t_all = Instant::now();
    while !view.stopping() {
        let (done, id) = tx.done();
        view.index_at("txindex", done, 0);
        // a reorg: the block it holds last is not the best chain's any more
        if done > 0 && id.is_some() && view.id_at(done).map(|x| x.0) != id {
            let to = done.saturating_sub(back);
            say(&format!("block {done} is not on the best chain: back to {to}"));
            if let Err(e) = tx.back_to(to, view.id_at(to)) {
                view.index_error("txindex", Some(format!("cannot go back: {e}")));
                say(&format!("cannot go back: {e}; again in a minute"));
                view.wait_for_blocks(Duration::from_secs(60));
            }
            continue;
        }
        let target = indexed();
        if done >= target {
            view.wait_for_blocks(Duration::from_secs(2));
            continue;
        }
        let t0 = Instant::now();
        let (mut blocks, mut n) = (Vec::new(), 0);
        let mut h = done + 1;
        while h <= target && n < PIECE && t0.elapsed() < PIECE_TIME && !view.stopping() {
            match parse(h) {
                Ok(b) => {
                    n += b.0.txs.len();
                    blocks.push(b);
                }
                Err(e) => {
                    view.index_error("txindex", Some(e.clone()));
                    say(&format!("{e}; again in a minute"));
                    break;
                }
            }
            h += 1;
        }
        if blocks.is_empty() {
            view.wait_for_blocks(Duration::from_secs(60));
            continue;
        }
        let top = done + blocks.len() as u32;
        // the last block must still be the best chain's when it is written (a reorg while reading)
        if view.id_at(top).map(|x| x.0) != blocks.last().map(|b| b.0.id.0) {
            continue;
        }
        if let Err(e) = tx.add(done + 1, &blocks) {
            view.index_error("txindex", Some(format!("stopped at block {}: {e}", done + 1)));
            say(&format!("stopped at block {}: {e}; again in a minute", done + 1));
            view.wait_for_blocks(Duration::from_secs(60));
            continue;
        }
        view.index_at("txindex", top, 0);
        view.index_error("txindex", None);
        if last_say.elapsed() > Duration::from_secs(60) || top == target && top - done > 1000 {
            say(&format!("block {top} of {target}: {n} transactions in {:.1} s, {:.0} s since start, {} MB on disk", t0.elapsed().as_secs_f32(), t_all.elapsed().as_secs_f32(), tx.disk_bytes() >> 20));
            last_say = Instant::now();
        }
    }
    say("stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A raw block: an empty header, the count, the transactions (no AuxPoW: version 0)
    fn raw_block(txs: &[Tx]) -> Vec<u8> {
        let mut v = vec![0u8; 80];
        v.push(txs.len() as u8);
        for t in txs {
            v.extend_from_slice(&t.raw);
        }
        v
    }

    fn tx(salt: u32) -> Tx {
        let mut v = 1i32.to_le_bytes().to_vec();
        v.push(1);
        v.extend([0u8; 32]);
        v.extend(0xffff_ffffu32.to_le_bytes());
        v.push(4);
        v.extend(salt.to_le_bytes());
        v.extend(0xffff_ffffu32.to_le_bytes());
        v.push(1);
        v.extend(50u64.to_le_bytes());
        v.push(1);
        v.push(0x51);
        v.extend(0u32.to_le_bytes());
        Tx::parse(&v).unwrap()
    }

    fn parsed(raw: &[u8]) -> (Block, usize) {
        (Block::parse_with(raw, &Format::BITCOIN).unwrap(), raw.len())
    }

    #[test]
    fn keys_as_core_and_offsets() {
        let d = std::env::temp_dir().join(format!("chaind-txindex-k-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let t = TxIndex::open(&d).unwrap();
        // 5 bytes hash, VARINT(300) = 2 bytes, 3 bytes offset
        let k = t.key(&tx(1).txid, 300, 81);
        assert_eq!(k.len(), 5 + 2 + 3);
        assert_eq!(&k[7..], &[0, 0, 81]);
        let raw = raw_block(&[tx(1), tx(2), tx(3)]);
        let (b, len) = parsed(&raw);
        let offs = tx_offsets(&b, len).unwrap();
        for (o, x) in offs.iter().zip(&b.txs) {
            assert_eq!(&raw[*o as usize..*o as usize + x.raw.len()], &x.raw[..]);
        }
        // the salt stays across opens; another node's differs
        let p = t.prefix(&tx(1).txid);
        drop(t);
        assert_eq!(TxIndex::open(&d).unwrap().prefix(&tx(1).txid), p);
        let d2 = d.with_extension("other");
        let _ = std::fs::remove_dir_all(&d2);
        assert_ne!(TxIndex::open(&d2).unwrap().prefix(&tx(1).txid), p);
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    #[test]
    fn finds_every_transaction_and_checks_the_block() {
        let d = std::env::temp_dir().join(format!("chaind-txindex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let t = TxIndex::open(&d).unwrap();
        let raws: Vec<Vec<u8>> = (1..=5u32).map(|h| raw_block(&(0..h).map(|i| tx(h * 100 + i)).collect::<Vec<_>>())).collect();
        let chain: Vec<(Block, usize)> = raws.iter().map(|r| parsed(r)).collect();
        t.add(1, &chain[..2]).unwrap();
        t.add(3, &chain[2..]).unwrap();
        assert_eq!(t.done().0, 5);
        let fmt = Format::BITCOIN;
        let at = |h: u32, off: u32| raws.get(h as usize - 1).and_then(|r| r.get(off as usize..)).map(|x| x.to_vec());
        for (i, (b, _)) in chain.iter().enumerate() {
            for x in &b.txs {
                let (h, _, got) = t.find(&x.txid, &at, &fmt).unwrap().unwrap();
                assert_eq!((h, got.txid), (i as u32 + 1, x.txid));
            }
        }
        assert!(t.find(&tx(999).txid, &at, &fmt).unwrap().is_none());
        // a reorg replaced block 5: its old transactions are not found, though their keys are still there
        let gone = chain[4].0.txs[0].txid;
        let five = raw_block(&[tx(7)]);
        let other = |h: u32, off: u32| if h == 5 { five.get(off as usize..).map(|x| x.to_vec()) } else { at(h, off) };
        assert!(t.find(&gone, &other, &fmt).unwrap().is_none());
        t.back_to(3, Some(Hash256([3; 32]))).unwrap();
        assert_eq!(t.done(), (3, Some([3u8; 32])));
        drop(t);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_old_txindex_is_cleared() {
        let d = std::env::temp_dir().join(format!("chaind-txindex-old-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        {
            let env = Env::open(&d.join("txindex.rocks")).unwrap_or_else(|_| {
                std::fs::create_dir_all(d.join("txindex.rocks")).unwrap();
                Env::open(&d.join("txindex.rocks")).unwrap()
            });
            let mut w = env.write_txn().unwrap();
            let tx = env.create_table(&mut w, "tx").unwrap();
            let meta = env.create_table(&mut w, "meta").unwrap();
            tx.put(&mut w, &[1u8; 16], &[]).unwrap();
            meta.put(&mut w, b"done", &77u32.to_be_bytes()).unwrap();
            w.commit().unwrap();
        }
        let t = TxIndex::open(&d).unwrap();
        assert_eq!(t.done(), (0, None));
        drop(t);
        let _ = std::fs::remove_dir_all(&d);
    }
}
