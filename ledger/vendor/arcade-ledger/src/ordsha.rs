//! Inscriptions by their content's sha256, so a file can be found on chain before anyone inscribes it again (the
//! Inscribe helper's "already on chain?", and shared libraries: inscribe once, used by many).
//!
//! Table `ord.v1.sha` (C = chain number; derived, so index copies leave it out and each arcade builds it):
//!   C | sha256 (32)  -> number u64 | iid (36)   the oldest inscription with exactly these bytes
//!   C | b"m"         -> upto u64 | end u64      the background pass: numbers below `upto` are hashed, up to `end`
//!                                               (numbers from `end` on are added by the ord index with each block)
//!
//! The ord indexer adds a row for each new inscription in the block's own commit ([`add`]), so a reorg undoes it. The
//! older ones are hashed by [`backfill`], a few thousand at a time, without undo records: a reorg of an old block can
//! leave a row for bytes that are no longer there, so [`find`]'s callers check the bytes again before they rely on it.
//! Empty bodies (a delegate, or nothing) aren't kept.

use arcade_chain::params::ChainParams;
use arcade_chaindb::undo::Logged;
use arcade_chaindb::ChainDb;
use arcade_store::key::be_u64;
use arcade_store::{KeyBuf, Result};
use sha2::{Digest, Sha256};

pub const SHA: &str = "ord.v1.sha";

fn key(c: u16, sha: &[u8; 32]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(sha).done()
}

fn meta_key(c: u16) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(b"m").done()
}

fn val(number: u64, iid: &[u8]) -> Vec<u8> {
    let mut v = number.to_be_bytes().to_vec();
    v.extend_from_slice(iid);
    v
}

pub fn sha256(body: &[u8]) -> [u8; 32] {
    Sha256::digest(body).into()
}

/// A new inscription, in its block's commit: kept unless these bytes are already on this chain.
pub fn add(l: &Logged, c: u16, number: u64, iid: &[u8], body: &[u8]) -> Result<()> {
    if body.is_empty() {
        return Ok(());
    }
    let k = key(c, &sha256(body));
    if l.get(SHA, &k)?.is_none() {
        l.put(SHA, &k, &val(number, iid))?;
    }
    Ok(())
}

/// The oldest inscription seen with these bytes: (number, "<txid>i0").
pub fn find(db: &ChainDb, c: u16, sha: &[u8; 32]) -> Option<(u64, String)> {
    let v = db.store(c).read(|r| r.get(SHA, &key(c, sha))).ok()??;
    (v.len() == 44).then(|| (be_u64(&v, 0), crate::ord::iid_str(&v[8..])))
}

/// The background pass: (upto, end), or None before it started.
pub fn state(db: &ChainDb, c: u16) -> Option<(u64, u64)> {
    let v = db.store(c).read(|r| r.get(SHA, &meta_key(c))).ok()??;
    (v.len() == 16).then(|| (be_u64(&v, 0), be_u64(&v, 8)))
}

/// Hash up to `most` of the older inscriptions (oldest first) and say how far the pass is: (upto, end). The first call
/// sets `end` to the chain's next number then; every inscription from there on is hashed as the ord index reads it.
pub fn backfill(db: &ChainDb, p: &ChainParams, most: u64) -> Result<(u64, u64)> {
    let c = p.chain_no;
    let store = db.wstore(c)?;
    let (upto, end) = match state(db, c) {
        Some(s) => s,
        None => {
            let next = store.read(|r| r.get(crate::ord::STATE, &KeyBuf::new().u16(c).bytes(b"next").done()))?.map(|v| be_u64(&v, 0)).unwrap_or(0);
            (0, next)
        }
    };
    let stop = end.min(upto.saturating_add(most));
    let local = |h: &arcade_chain::Hash256| db.tx_raw(p, h).ok().flatten().and_then(|(raw, _)| arcade_chain::Tx::parse_with(&raw, &p.format).ok());
    let mut rows: Vec<(Vec<u8>, u64, Vec<u8>)> = Vec::new();
    for n in upto..stop {
        let Some(iid) = store.read(|r| r.get(crate::ord::NUM, &KeyBuf::new().u16(c).u64(n).done()))? else { continue };
        let Some(meta) = crate::ord::inscription(db, p, &crate::ord::iid_str(&iid)) else { continue };
        let Ok(body) = crate::ord::body_of(p, &meta, &local) else { continue };
        if !body.is_empty() {
            rows.push((key(c, &sha256(&body)), n, iid));
        }
    }
    store.write(|w| {
        for (k, n, iid) in &rows {
            // The oldest wins: the pass runs oldest first, but a newer one may be there from the ord index already.
            let older = w.get(SHA, k)?.is_some_and(|v| v.len() == 44 && be_u64(&v, 0) <= *n);
            if !older {
                w.put(SHA, k, &val(*n, iid))?;
            }
        }
        let mut m = stop.to_be_bytes().to_vec();
        m.extend_from_slice(&end.to_be_bytes());
        w.put(SHA, &meta_key(c), &m)
    })?;
    Ok((stop, end))
}
