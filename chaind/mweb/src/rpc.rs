//! The MWEB index's RPC (all read only, also on the share port). Nothing here knows or filters by a wallet: the
//! whole index goes out the same to everyone, a wallet scans it itself.
//!
//! - `mweb_status` -> {height, first, outputs, inputs, kernels, unknown_inputs, bytes}
//! - `mweb_data [from_height, after]` -> {data, next, height}: the records from `from_height` on in block order,
//!   about PAGE bytes per call; `next` (hex) goes back as `after` for the next page, null at the end.
//!   `data` is base64 of records: kind u8 ('I', 'K', 'O', 'T') | height u32 LE | length u16 LE | the value as in
//!   store.rs.

use crate::store::{e, Store};
use serde_json::{json, Value};
use std::ops::Bound;

pub const METHODS: &[&str] = &["mweb_status", "mweb_data"];

/// Bytes of records per page
pub const PAGE: usize = 1 << 20;

pub fn call(s: &Store, first: u32, method: &str, p: &[Value]) -> Option<Result<Value, String>> {
    Some(match method {
        "mweb_status" => status(s, first),
        "mweb_data" => data(s, p),
        _ => return None,
    })
}

fn status(s: &Store, first: u32) -> Result<Value, String> {
    let r = s.env.read_txn().map_err(e)?;
    let (done, _) = s.done(&r)?;
    Ok(json!({
        "height": done, "first": first,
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

fn data(s: &Store, p: &[Value]) -> Result<Value, String> {
    let from = p.first().and_then(Value::as_u64).unwrap_or(0).min(u64::from(u32::MAX)) as u32;
    let after = match p.get(1).and_then(Value::as_str) {
        Some(a) if !a.is_empty() => Some(unhex(a).filter(|k| k.len() == 9).ok_or("after: the next value of the last page")?),
        _ => None,
    };
    let r = s.env.read_txn().map_err(e)?;
    let (done, _) = s.done(&r)?;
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
    Ok(json!({"data": b64(&out), "next": if more { last.map(|k| hex(&k)) } else { None }, "height": done}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_as_rfc4648() {
        assert_eq!(b64(b""), "");
        assert_eq!(b64(b"f"), "Zg==");
        assert_eq!(b64(b"fo"), "Zm8=");
        assert_eq!(b64(b"foo"), "Zm9v");
        assert_eq!(b64(b"foobar"), "Zm9vYmFy");
    }
}
