//! The MWEB index's RPC (all read only, also on the share port). Nothing here knows or filters by a wallet: the
//! whole index goes out the same to everyone, a wallet scans it itself.
//!
//! - `mweb_status` -> {height, tip, first, outputs, inputs, kernels, unknown_inputs, bytes}; first = the lowest block
//!   with MWEB data (null: none yet), tip = the chain's header tip
//! - `mweb_data [from_height, after]` -> {data, next, height, hash, prev, tip}: the records from `from_height` on in
//!   block order, about PAGE bytes per call; `next` (hex) goes back as `after` for the next page, null at the end.
//!   hash = id of block `height` (how far the index is), prev = id of block from_height-1 on the best chain: a wallet
//!   that kept its state up to a block compares it and scans everything again if it differs (user 2026-12-21: on a
//!   reorg the whole index again). The same answer for everyone, nothing about the wallet.
//!   `data` is base64 of records: kind u8 ('I', 'K', 'O', 'T') | height u32 LE | length u16 LE | the value as in
//!   store.rs.

use crate::store::{e, Store};
use serde_json::{json, Value};
use std::ops::Bound;

pub const METHODS: &[&str] = &["mweb_status", "mweb_data"];

/// Bytes of records per page
pub const PAGE: usize = 1 << 20;

/// What the RPC needs from the chain (ChainView, in tests a stand-in)
pub trait Best {
    fn id_at(&self, h: u32) -> Option<[u8; 32]>;
    fn tip(&self) -> u32;
}

impl Best for chaind_core::ChainView {
    fn id_at(&self, h: u32) -> Option<[u8; 32]> {
        chaind_core::ChainView::id_at(self, h).map(|x| x.0)
    }
    fn tip(&self) -> u32 {
        self.htip()
    }
}

pub fn call(s: &Store, c: &dyn Best, method: &str, p: &[Value]) -> Option<Result<Value, String>> {
    Some(match method {
        "mweb_status" => status(s, c),
        "mweb_data" => data(s, c, p),
        _ => return None,
    })
}

fn status(s: &Store, c: &dyn Best) -> Result<Value, String> {
    let r = s.env.read_txn().map_err(e)?;
    let (done, _) = s.done(&r)?;
    let first = match s.t.range(&r, (Bound::Unbounded, Bound::Unbounded)).map_err(e)?.next() {
        Some(x) => {
            let (k, _) = x.map_err(e)?;
            k.get(..4).map(|b| u32::from_be_bytes(b.try_into().expect("4")))
        }
        None => None,
    };
    Ok(json!({
        "height": done, "tip": c.tip(), "first": first,
        "outputs": s.count(&r, b"nO")?, "inputs": s.count(&r, b"nI")?, "kernels": s.count(&r, b"nK")?,
        "unknown_inputs": s.count(&r, b"nU")?,
        "bytes": s.env.disk_bytes("mw"),
    }))
}

fn unhex(x: &str) -> Option<Vec<u8>> {
    if x.len() % 2 != 0 {
        return None;
    }
    (0..x.len()).step_by(2).map(|i| u8::from_str_radix(x.get(i..i + 2)?, 16).ok()).collect()
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn b64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        o.push(A[(n >> 18) as usize & 63] as char);
        o.push(A[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    o
}

fn data(s: &Store, c: &dyn Best, p: &[Value]) -> Result<Value, String> {
    let from = p.first().and_then(Value::as_u64).unwrap_or(0).min(u64::from(u32::MAX)) as u32;
    let after = match p.get(1).and_then(Value::as_str) {
        Some(a) if !a.is_empty() => Some(unhex(a).filter(|k| k.len() == 9).ok_or("after: the next value of the last page")?),
        _ => None,
    };
    let r = s.env.read_txn().map_err(e)?;
    let (done, hash) = s.done(&r)?;
    // the block before `from`: as the index has it (its last KEEP blocks), older from the best chain
    let prev = match from.checked_sub(1) {
        Some(h) if h <= done => s.id_at(&r, h)?.or_else(|| c.id_at(h)),
        _ => None,
    };
    let lo = from.to_be_bytes();
    let range = match &after {
        Some(a) => (Bound::Excluded(&a[..]), Bound::Unbounded),
        None => (Bound::Included(&lo[..]), Bound::Unbounded),
    };
    let mut out = Vec::with_capacity(PAGE + 1024);
    let mut last: Option<Vec<u8>> = None;
    let mut more = false;
    for x in s.t.range(&r, range).map_err(e)? {
        let (k, v) = x.map_err(e)?;
        if k.len() != 9 {
            continue;
        }
        if out.len() >= PAGE {
            more = true;
            break;
        }
        out.push(k[4]);
        out.extend_from_slice(&u32::from_be_bytes(k[..4].try_into().expect("4")).to_le_bytes());
        out.extend_from_slice(&(v.len().min(u16::MAX as usize) as u16).to_le_bytes());
        out.extend_from_slice(&v[..v.len().min(u16::MAX as usize)]);
        last = Some(k);
    }
    Ok(json!({
        "data": b64(&out), "next": if more { last.map(|k| hex(&k)) } else { None }, "height": done,
        "hash": hash.map(|h| hex(&h)), "prev": prev.map(|h| hex(&h)), "tip": c.tip(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fake;
    impl Best for Fake {
        fn id_at(&self, h: u32) -> Option<[u8; 32]> {
            Some([h as u8 ^ 0xee; 32])
        }
        fn tip(&self) -> u32 {
            500
        }
    }

    /// status finds the first MWEB block itself; data gives hash (how far) and prev (the block before `from`)
    #[test]
    fn first_hash_prev() {
        use crate::parse::{MwBlock, Output};
        let p = std::env::temp_dir().join(format!("mweb-rpc-{}", std::process::id()));
        let s = Store::open(&p).unwrap();
        let st = call(&s, &Fake, "mweb_status", &[]).unwrap().unwrap();
        assert_eq!((st["height"].as_u64(), st["first"].is_null(), st["tip"].as_u64()), (Some(0), true, Some(500)));
        let mut w = s.env.write_txn().unwrap();
        for h in 1..=12u32 {
            if h == 10 {
                let o = Output { id: [1; 32], commitment: [8; 33], sender: [2; 33], ko: [3; 33], std: None };
                let b = MwBlock { height: 10, output_mmr: 0, kernel_mmr: 0, inputs: vec![], outputs: vec![o], kernels: vec![] };
                s.connect(&mut w, 10, 100, &b).unwrap();
            }
            s.set_done(&mut w, h, [h as u8; 32]).unwrap();
        }
        w.commit().unwrap();
        let st = call(&s, &Fake, "mweb_status", &[]).unwrap().unwrap();
        assert_eq!((st["height"].as_u64(), st["first"].as_u64()), (Some(12), Some(10)));
        let d = call(&s, &Fake, "mweb_data", &[json!(11)]).unwrap().unwrap();
        assert_eq!(d["hash"], json!(hex(&[12; 32])));
        assert_eq!(d["prev"], json!(hex(&[10; 32])));
        assert_eq!(d["data"], json!(""));
        let d = call(&s, &Fake, "mweb_data", &[json!(0)]).unwrap().unwrap();
        assert!(d["prev"].is_null());
        assert!(!d["data"].as_str().unwrap().is_empty());
        // beyond the index: no prev
        assert!(call(&s, &Fake, "mweb_data", &[json!(20)]).unwrap().unwrap()["prev"].is_null());
        drop(s);
        let _ = std::fs::remove_dir_all(&p);
    }

    #[test]
    fn base64_as_rfc4648() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }
}
