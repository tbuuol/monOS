//! Block maps on ord ("<block>.pepemap", "<block>.dogemap", "<block>.bitmap", ...). The old
//! arcades only kept these out of the names; this index is new (V1.0) and follows the Bitmap
//! rules: the body is exactly "<n>.<namespace>" (text/plain, UTF-8, no whitespace, no leading
//! zeros, lowercase namespace ending in map/maps/mep), n is at most the height of the block the
//! claim was inscribed in, and the first claim (lowest inscription number) wins. The holder is
//! whoever holds the claim inscription now.
//!
//! Tables (riding on ord.v1, same commit; C = chain number):
//!   maps.v1.map  C|namespace (var)|n u64  -> number u64 | iid
//!
//! Derived (ord::DERIVED: not in the maps journal, index copies leave it out, each arcade builds it):
//!   maps.v1.iid  C|iid (36)               -> namespace (var)|n u64   the winning claims, by inscription
//!                C|b"m"                   -> the maps.v1.map key the background fill is past, or b"done"
//! A new winning claim gets its row in its block's commit (a reorg undoes it); the claims from before the table are
//! added by [`fill`], a few thousand at a time, without undo records: [`held`] checks each row against maps.v1.map
//! again, so a row a reorg of an old block left behind is never counted. Who holds a map is never kept here: [`held`]
//! starts from the coins an address holds now.

use crate::names::is_block_map;
use crate::ord::{iid_str, Born, OrdHook};
use arcade_chaindb::undo::Logged;
use arcade_chaindb::ChainDb;
use arcade_store::{KeyBuf, Result, TableDef};

pub const MAP: &str = "maps.v1.map";
pub const BY_IID: &str = "maps.v1.iid";

/// (n, namespace) of a valid map claim.
pub fn map_claim(ctype: &str, body: &[u8], height: u32) -> Option<(u64, String)> {
    let t = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if t != "text/plain" {
        return None;
    }
    let s = std::str::from_utf8(body).ok()?;
    let (n, ns) = s.split_once('.')?;
    if n.is_empty() || n.len() > 10 || !n.bytes().all(|b| b.is_ascii_digit()) || (n.len() > 1 && n.starts_with('0')) {
        return None;
    }
    if ns.is_empty() || ns.len() > 32 || !ns.bytes().all(|b| b.is_ascii_lowercase()) || !is_block_map(ns) {
        return None;
    }
    let n: u64 = n.parse().ok()?;
    if n > height as u64 {
        return None;
    }
    Some((n, ns.to_string()))
}

fn key(c: u16, ns: &str, n: u64) -> Vec<u8> {
    KeyBuf::new().u16(c).var(ns.as_bytes()).u64(n).done()
}

fn iid_key(c: u16, iid: &[u8]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(iid).done()
}

fn fill_key(c: u16) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(b"m").done()
}

/// (namespace, n) from a maps.v1.iid value (a maps.v1.map key without its chain number).
fn ns_n(v: &[u8]) -> Option<(String, u64)> {
    let len = *v.first()? as usize;
    let ns = std::str::from_utf8(v.get(1..1 + len)?).ok()?.to_string();
    let n = u64::from_be_bytes(v.get(1 + len..9 + len)?.try_into().ok()?);
    Some((ns, n))
}

pub struct MapsHook;

impl OrdHook for MapsHook {
    fn name(&self) -> &'static str {
        "maps"
    }
    fn tables(&self) -> Vec<TableDef> {
        vec![TableDef::plain(MAP)]
    }
    fn born(&self, l: &Logged, c: u16, b: &Born) -> Result<()> {
        if let Some((n, ns)) = map_claim(b.ctype, b.body, b.height) {
            let k = key(c, &ns, n);
            if l.get(MAP, &k)?.is_none() {
                let mut v = b.number.to_be_bytes().to_vec();
                v.extend_from_slice(b.iid);
                l.put(MAP, &k, &v)?;
                l.put(BY_IID, &iid_key(c, b.iid), &k[2..])?;
            }
        }
        Ok(())
    }
}

/// The winning claim of "<n>.<namespace>": (number, iid).
pub fn lookup(db: &ChainDb, c: u16, claim: &str) -> Option<(u64, String)> {
    let (n, ns) = claim.trim().split_once('.')?;
    let n: u64 = n.parse().ok()?;
    let v = db.store(c).read(|r| r.get(MAP, &key(c, &ns.to_ascii_lowercase(), n))).ok()??;
    (v.len() == 44).then(|| (u64::from_be_bytes(v[..8].try_into().unwrap()), iid_str(&v[8..])))
}

/// A map claim an address holds: "<n>.<ns>", its inscription number and id.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub ns: String,
    pub n: u64,
    pub number: u64,
    pub iid: String,
}

/// The winning map claims the coins of `script` hold now, ordered by namespace then block. Each is checked against
/// maps.v1.map (still the winning claim of its number).
pub fn held(db: &ChainDb, p: &arcade_chain::params::ChainParams, script: &[u8]) -> Result<Vec<Held>> {
    let c = p.chain_no;
    let ids = crate::ord::held_by(db, p, script)?;
    let mut out = db.store(c).read(|r| {
        let mut out = Vec::new();
        for id in &ids {
            let Some(b) = crate::ord::parse_iid(id) else { continue };
            let Some((ns, n)) = r.get(BY_IID, &iid_key(c, &b))?.as_deref().and_then(ns_n) else { continue };
            if let Some(m) = r.get(MAP, &key(c, &ns, n))? {
                if m.len() == 44 && m[8..] == b[..] {
                    out.push(Held { ns, n, number: u64::from_be_bytes(m[..8].try_into().unwrap()), iid: id.clone() });
                }
            }
        }
        Ok(out)
    })?;
    out.sort_by(|a, b| a.ns.cmp(&b.ns).then(a.n.cmp(&b.n)));
    Ok(out)
}

/// Whether maps.v1.iid has every claim from before it (the background [`fill`] is done).
pub fn filled(db: &ChainDb, c: u16) -> bool {
    db.store(c).read(|r| r.get(BY_IID, &fill_key(c))).ok().flatten().as_deref() == Some(&b"done"[..])
}

/// Adds up to `most` of the claims already in maps.v1.map to maps.v1.iid, in key order, and says whether it is done.
pub fn fill(db: &ChainDb, c: u16, most: usize) -> Result<bool> {
    let store = db.wstore(c)?;
    let mk = fill_key(c);
    let at = store.read(|r| r.get(BY_IID, &mk))?;
    if at.as_deref() == Some(&b"done"[..]) {
        return Ok(true);
    }
    let pre = KeyBuf::new().u16(c).done();
    let rows = store.read(|r| r.scan_after(MAP, &pre, at.as_deref(), most.max(1)))?;
    let done = rows.len() < most.max(1);
    store.write(|w| {
        for (k, v) in &rows {
            if v.len() == 44 {
                w.put(BY_IID, &iid_key(c, &v[8..]), &k[2..])?;
            }
        }
        match rows.last() {
            Some((k, _)) if !done => w.put(BY_IID, &mk, k),
            _ => w.put(BY_IID, &mk, b"done"),
        }
    })?;
    Ok(done)
}

/// Claimed blocks per namespace.
pub fn counts(db: &ChainDb, c: u16) -> Vec<(String, u64)> {
    let rows = db.store(c).read(|r| r.scan_prefix(MAP, &KeyBuf::new().u16(c).done())).unwrap_or_default();
    let mut out: Vec<(String, u64)> = Vec::new();
    for (k, _) in rows {
        let len = k[2] as usize;
        let ns = String::from_utf8_lossy(&k[3..3 + len]).into_owned();
        match out.last_mut() {
            Some((x, n)) if *x == ns => *n += 1,
            _ => out.push((ns, 1)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn claims() {
        assert_eq!(map_claim("text/plain;charset=utf-8", b"100000.pepemap", 200_000), Some((100_000, "pepemap".into())));
        assert_eq!(map_claim("text/plain", b"100000.pepemap", 99_999), None);
        assert_eq!(map_claim("text/plain", b"0100.dogemap", 1000), None);
        assert_eq!(map_claim("text/plain", b"0.bitmap", 10), Some((0, "bitmap".into())));
        assert_eq!(map_claim("text/plain", b"5.pepe", 10), None);
        assert_eq!(map_claim("text/plain", b"5.dogemap\n", 10), None);
    }
}
