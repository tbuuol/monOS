//! MWEB on tLTC (user 2026-12-21, plan /state/log/mweb-plan-2026-12-21.md): the box hands out its whole MWEB index
//! (chaind mweb_status / mweb_data) the same to everyone; the page scans it itself with the scan key, which never
//! leaves the browser. Nothing here knows or keeps which wallet asks.

use serde_json::{json, Value};

/// Chains whose chaind keeps the MWEB index (chain.conf mweb=on); testnet first
pub const NETS: &[&str] = &["ltctest"];

pub fn api(query: &str) -> Result<Value, String> {
    let q = |k: &str| query.split('&').find_map(|x| x.strip_prefix(k)).unwrap_or_default().to_string();
    let chain = q("chain=");
    if !NETS.contains(&chain.as_str()) {
        return Err("no MWEB on this chain here".into());
    }
    let port = crate::wallets::own_port(&chain).ok_or("this chain is not an own node here")?;
    match q("op=").as_str() {
        "status" => crate::wallets::share_rpc(port, "mweb_status", json!([])),
        "data" => {
            let from = q("from=").parse::<u64>().unwrap_or(0);
            let after = q("after=");
            if !after.chars().all(|c| c.is_ascii_hexdigit()) || after.len() > 18 {
                return Err("after: the next value of the last page".into());
            }
            crate::wallets::share_rpc(port, "mweb_data", json!([from, after]))
        }
        _ => Err("op: status or data".into()),
    }
}

/// MWEB-Teil einer Transaktion abtrennen (wie chaind mwebzkp::split, Litecoin SerializeTransaction: Flag 0x08 = MWEB-Teil
/// nach den Witnesses, vor der Sperrzeit): (dieselbe Transaktion ohne ihn, der MWEB-Teil, reine MWEB-Transaktion).
/// Ok(None): keiner.
pub fn split(raw: &[u8]) -> Result<Option<(Vec<u8>, Vec<u8>, bool)>, String> {
    if raw.len() < 10 || raw[4] != 0 || raw[5] == 0 || raw[5] & 8 == 0 {
        return Ok(None);
    }
    let flags = raw[5];
    if flags & !9 != 0 {
        return Err("unknown transaction flags".into());
    }
    let mut o = 6usize;
    let short = || "transaction too short".to_string();
    let count = |o: &mut usize| -> Result<usize, String> {
        let b = *raw.get(*o).ok_or_else(short)?;
        *o += 1;
        let n = match b {
            0xfd => u16::from_le_bytes(raw.get(*o..*o + 2).ok_or_else(short)?.try_into().unwrap()) as usize,
            0xfe => u32::from_le_bytes(raw.get(*o..*o + 4).ok_or_else(short)?.try_into().unwrap()) as usize,
            0xff => return Err("count too large".into()),
            _ => return Ok(b as usize),
        };
        *o += if b == 0xfd { 2 } else { 4 };
        Ok(n)
    };
    let skip = |o: &mut usize, n: usize| -> Result<(), String> {
        *o = o.checked_add(n).filter(|x| *x <= raw.len()).ok_or_else(short)?;
        Ok(())
    };
    let nin = count(&mut o)?;
    for _ in 0..nin {
        skip(&mut o, 36)?;
        let l = count(&mut o)?;
        skip(&mut o, l + 4)?;
    }
    let nout = count(&mut o)?;
    for _ in 0..nout {
        skip(&mut o, 8)?;
        let l = count(&mut o)?;
        skip(&mut o, l)?;
    }
    let after_out = o;
    if flags & 1 != 0 {
        for _ in 0..nin {
            for _ in 0..count(&mut o)? {
                let l = count(&mut o)?;
                skip(&mut o, l)?;
            }
        }
    }
    let rest = &raw[o..];
    if rest.len() < 5 {
        return Err(short());
    }
    match rest[0] {
        0 => return Ok(None),
        1 => {}
        _ => return Err("bad MWEB part".into()),
    }
    let mweb = rest[1..rest.len() - 4].to_vec();
    let mut canonical = raw[..4].to_vec();
    if flags & 1 != 0 {
        canonical.extend_from_slice(&[0, flags & !8]);
        canonical.extend_from_slice(&raw[6..o]);
    } else {
        canonical.extend_from_slice(&raw[6..after_out]);
    }
    canonical.extend_from_slice(&rest[rest.len() - 4..]);
    Ok(Some((canonical, mweb, nin == 0 && nout == 0)))
}

/// Eine reine MWEB-Transaktion (MWEB -> MWEB, Peg-out), im Browser gebaut und signiert: an den eigenen Knoten, der sie
/// wie Litecoin prueft (chaind mempool) und an die Peers mit MWEB weitergibt. Die Box sieht nur, was jeder Peer auch
/// sieht; gemerkt wird nichts. Die txid kommt aus den Bytes (BLAKE3 des MWEB-Teils), nie aus einer Antwort.
pub fn send(chain: &str, hexs: &str) -> Result<Value, String> {
    if !NETS.contains(&chain) {
        return Err("no MWEB on this chain here".into());
    }
    let port = crate::wallets::own_port(chain).ok_or("this chain is not an own node here")?;
    let raw = hex::decode(hexs.trim()).map_err(|_| "not a transaction")?;
    let Some((_, mweb, true)) = split(&raw)? else { return Err("not a pure MWEB transaction".into()) };
    crate::wallets::share_rpc(port, "sendrawtransaction", json!([hexs.trim()]))?;
    let mut id = *blake3::hash(&mweb).as_bytes();
    id.reverse();
    let txid = hex::encode(id);
    crate::log(&format!("MWEB gesendet ({chain}): {txid}"));
    Ok(json!({"txid": txid, "chain": chain}))
}

/// Ein Peg-in-Ausgang: OP_9 PUSH32 <Kernel-ID> (script/standard.cpp GetScriptForPegin)
pub fn pegin_script(kernel_hex: &str) -> Result<String, String> {
    let k = kernel_hex.trim().to_ascii_lowercase();
    if k.len() != 64 || !k.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("peg-in: the kernel id (64 hex) is missing".into());
    }
    Ok(format!("5920{k}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_pure_and_pegin() {
        let mw = vec![0x11u8; 50];
        let raw = [&[2u8, 0, 0, 0, 0, 8, 0, 0, 1][..], &mw, &[0; 4]].concat();
        assert_eq!(split(&raw).unwrap(), Some((vec![2, 0, 0, 0, 0, 0, 0, 0, 0, 0], mw.clone(), true)));
        // SegWit-Eingang + Peg-in-Ausgang: Flag 09 -> 01
        let mut c = vec![2u8, 0, 0, 0, 0, 1, 1];
        c.extend_from_slice(&[0xaa; 36]);
        c.extend_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 1]);
        c.extend_from_slice(&5u64.to_le_bytes());
        c.extend_from_slice(&[34, 0x59, 0x20]);
        c.extend_from_slice(&[0x33; 32]);
        c.extend_from_slice(&[2, 1, 0xaa, 1, 0xbb]);
        let mut full = c.clone();
        full[5] = 9;
        full.push(1);
        full.extend_from_slice(&mw);
        full.extend_from_slice(&[0; 4]);
        c.extend_from_slice(&[0; 4]);
        assert_eq!(split(&full).unwrap(), Some((c.clone(), mw, false)));
        assert_eq!(split(&c).unwrap(), None);
        assert_eq!(pegin_script(&"ab".repeat(32)).unwrap(), format!("5920{}", "ab".repeat(32)));
        assert!(pegin_script("xyz").is_err());
    }
}
