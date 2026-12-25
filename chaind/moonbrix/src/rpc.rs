//! The read methods (mb_*). All read only; parameters as JSON values. Ok(None) = no such method.

use crate::cmd::id_hex;
use crate::rules::{hex, id_from_hex, ip_name_ok, part_of, tld_name};
use crate::store::{e, key, Store};
use crate::wire::{ip_parse, ip_text};
use chaind_core::kv::RoTxn;
use serde_json::{json, Value};

pub const METHODS: &[&str] = &[
    "mb_status", "mb_tld", "mb_tlds", "mb_ip", "mb_owner", "mb_files", "mb_inscription", "mb_property", "mb_balances", "mb_messages",
    "mb_msgkey", "mb_wallets", "mb_swaps", "mb_events", "mb_apps", "mb_outputs",
];

type Out = Result<Value, String>;

fn s<'a>(p: &'a [Value], i: usize, what: &str) -> Result<&'a str, String> {
    p.get(i).and_then(Value::as_str).ok_or_else(|| format!("parameter {} ({what}) missing", i + 1))
}

fn j(v: Option<Vec<u8>>) -> Value {
    v.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null)
}

fn scan(st: &Store, r: &RoTxn, pre: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>, String> {
    st.t.prefix_iter(r, pre).map_err(e)?.collect::<Result<_, _>>().map_err(e)
}

/// The owner of the IP a record names ("tld", "ip" as text)
fn ip_owner(st: &Store, r: &RoTxn, rec: &Value) -> Result<Value, String> {
    let (Some(t), Some(ip)) = (rec["tld"].as_str(), rec["ip"].as_str().and_then(ip_parse)) else { return Ok(Value::Null) };
    Ok(j(st.t.get(r, &key(b'I', &[t.as_bytes(), &ip])).map_err(e)?)["owner"].clone())
}

/// "1.2.3.4" or an IP name of the TLD
fn ip_of(st: &Store, r: &RoTxn, tld: &str, x: &str) -> Result<Option<[u8; 4]>, String> {
    if let Some(ip) = ip_parse(x) {
        return Ok(Some(ip));
    }
    let Some(n) = ip_name_ok(x) else { return Ok(None) };
    Ok(st.t.get(r, &key(b'N', &[tld.as_bytes(), n.as_bytes()])).map_err(e)?.and_then(|v| v.try_into().ok()))
}

/// IPs a question may name at once
const IPS_MOST: usize = 500;

type Ips = Vec<(String, [u8; 4])>;

/// [[tld, ip or name], ..]: the IPs, and those of them that are given out
pub fn ips(st: &Store, list: Option<&Value>) -> Result<(Ips, Ips), String> {
    let list = list.and_then(Value::as_array).filter(|l| l.len() <= IPS_MOST).ok_or(format!("parameter 1: a list of [tld, ip or name], at most {IPS_MOST}"))?;
    let r = st.env.read_txn().map_err(e)?;
    let (mut all, mut there) = (Vec::new(), Vec::new());
    for x in list {
        let x = x.as_array().ok_or("parameter 1: a list of [tld, ip or name]")?;
        let t = tld_name(s(x, 0, "tld")?).ok_or("not a TLD name")?;
        let Some(ip) = ip_of(st, &r, &t, s(x, 1, "ip or name")?)? else { continue };
        if st.t.get(&r, &key(b'I', &[t.as_bytes(), &ip])).map_err(e)?.is_some() {
            there.push((t.clone(), ip));
        }
        all.push((t, ip));
    }
    Ok((all, there))
}

pub fn call(st: &Store, method: &str, p: &[Value]) -> Option<Out> {
    let r = match st.env.read_txn() {
        Ok(r) => r,
        Err(x) => return Some(Err(e(x))),
    };
    let out = || -> Out {
        match method {
            "mb_status" => {
                let (done, _) = st.done(&r)?;
                Ok(json!({"height": done, "activation": j(st.t.get(&r, b"G").map_err(e)?)}))
            }
            "mb_tld" => {
                let t = tld_name(s(p, 0, "tld")?).ok_or("not a TLD name")?;
                let mut v = j(st.t.get(&r, &key(b'T', &[t.as_bytes()])).map_err(e)?);
                if v.is_null() {
                    return Ok(v);
                }
                let mut pre = key(b'I', &[t.as_bytes()]);
                pre.push(0);
                let ips: Vec<Value> = scan(st, &r, &pre)?.into_iter().filter_map(|(k, val)| {
                    let ip: [u8; 4] = k.get(pre.len()..)?.try_into().ok()?;
                    let mut x = j(Some(val));
                    x["ip"] = json!(ip_text(ip));
                    Some(x)
                }).collect();
                v["tld"] = json!(t);
                v["ips"] = json!(ips);
                Ok(v)
            }
            "mb_tlds" => Ok(json!(scan(st, &r, b"T")?.into_iter().map(|(k, v)| {
                let mut x = j(Some(v));
                x["tld"] = json!(String::from_utf8_lossy(&k[1..]));
                x["list"] = Value::Null;
                x
            }).collect::<Vec<_>>())),
            "mb_ip" => {
                let t = tld_name(s(p, 0, "tld")?).ok_or("not a TLD name")?;
                let Some(ip) = ip_of(st, &r, &t, s(p, 1, "ip or name")?)? else { return Ok(Value::Null) };
                let mut v = j(st.t.get(&r, &key(b'I', &[t.as_bytes(), &ip])).map_err(e)?);
                if !v.is_null() {
                    v["tld"] = json!(t);
                    v["ip"] = json!(ip_text(ip));
                    // what lives on the IP (user 2026-12-19: properties and apps belong to the IP)
                    let mut pre = key(b'U', &[t.as_bytes(), &ip]);
                    pre.push(0);
                    v["properties"] = json!(scan(st, &r, &pre)?.into_iter().map(|(k, _)| String::from_utf8_lossy(&k[pre.len()..]).into_owned()).collect::<Vec<_>>());
                    let mut pre = key(b'A', &[t.as_bytes(), &ip]);
                    pre.push(0);
                    v["apps"] = json!(scan(st, &r, &pre)?.into_iter().map(|(_, a)| j(Some(a))["name"].clone()).collect::<Vec<_>>());
                }
                Ok(v)
            }
            "mb_owner" => {
                let a = s(p, 0, "address")?;
                let mut pre = key(b'O', &[a.as_bytes()]);
                pre.push(0);
                let mut ips: Vec<Value> = Vec::new();
                for (k, _) in scan(st, &r, &pre)? {
                    let Some(rest) = k.get(pre.len()..) else { continue };
                    let (Some(t), Some(ip)) = (rest.get(..rest.len().saturating_sub(5)), rest.get(rest.len().saturating_sub(4)..)) else { continue };
                    let Ok(ip): Result<[u8; 4], _> = ip.try_into() else { continue };
                    let v = j(st.t.get(&r, &key(b'I', &[t, &ip])).map_err(e)?);
                    ips.push(json!({"tld": String::from_utf8_lossy(t), "ip": ip_text(ip), "name": v["name"], "since": v["since"]}));
                }
                // the name an address shows: its IP held the longest (user 2026-12-19), as name.tld, else ip.tld
                let since = |v: &Value| (v["since"][0].as_u64().unwrap_or(u64::MAX), v["since"][1].as_u64().unwrap_or(u64::MAX));
                ips.sort_by_key(since);
                let shown = ips.first().map(|v| {
                    let n = v["name"].as_str().filter(|n| !n.is_empty()).or(v["ip"].as_str()).unwrap_or_default();
                    format!("{n}.{}", v["tld"].as_str().unwrap_or_default())
                });
                let tlds: Vec<Value> = scan(st, &r, b"T")?.into_iter().filter(|(_, v)| j(Some(v.clone()))["owner"] == a)
                    .map(|(k, _)| json!(String::from_utf8_lossy(&k[1..]))).collect();
                Ok(json!({"address": a, "shown": shown, "tlds": tlds, "ips": ips, "wallets": j(st.t.get(&r, &key(b'W', &[a.as_bytes()])).map_err(e)?)}))
            }
            "mb_files" => {
                let t = tld_name(s(p, 0, "tld")?).ok_or("not a TLD name")?;
                let Some(ip) = ip_of(st, &r, &t, s(p, 1, "ip or name")?)? else { return Ok(json!([])) };
                let mut pre = key(b'F', &[t.as_bytes(), &ip]);
                pre.push(0);
                Ok(json!(scan(st, &r, &pre)?.into_iter().map(|(k, v)| {
                    let mut x = j(Some(v));
                    x["path"] = json!(String::from_utf8_lossy(&k[pre.len()..]));
                    x
                }).collect::<Vec<_>>()))
            }
            "mb_inscription" => {
                let id = id_from_hex(s(p, 0, "id")?).ok_or("not a transaction id")?;
                let mut v = j(st.t.get(&r, &key(b'D', &[&id])).map_err(e)?);
                if v.is_null() {
                    return Ok(v);
                }
                // the content: single at once, a big file from its parts and lists
                let with = p.get(1).and_then(Value::as_bool).unwrap_or(true);
                if with {
                    let data = if v["kind"] == "single" {
                        st.t.get(&r, &key(b'C', &[&id])).map_err(e)?.unwrap_or_default()
                    } else {
                        let mut data = Vec::new();
                        let mut parts: Vec<String> = v["parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                        let mut next = v["next"].as_str().map(str::to_string).unwrap_or_default();
                        loop {
                            for pid in parts.iter().filter_map(|x| id_from_hex(x)) {
                                let raw = st.t.get(&r, &key(b'P', &[&pid])).map_err(e)?.ok_or("a part is gone")?;
                                data.extend_from_slice(part_of(&raw).ok_or("a part is unreadable")?.1);
                            }
                            let Some(n) = id_from_hex(&next).filter(|n| *n != [0; 32]) else { break };
                            let l = j(st.t.get(&r, &key(b'M', &[&n])).map_err(e)?);
                            parts = l["parts"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                            next = l["next"].as_str().map(str::to_string).unwrap_or_default();
                        }
                        data
                    };
                    v["content"] = json!(hex(&data));
                }
                v["id"] = json!(id_hex(&id));
                Ok(v)
            }
            "mb_property" => {
                let mut v = j(st.t.get(&r, &key(b'R', &[s(p, 0, "ticker")?.to_ascii_uppercase().as_bytes()])).map_err(e)?);
                if !v.is_null() {
                    // the owner is whoever owns the property's IP now (user 2026-12-19)
                    v["owner"] = ip_owner(st, &r, &v)?;
                }
                Ok(v)
            }
            "mb_apps" => {
                // all apps, or those of one IP: [tld, ip or name]
                let pre = match p.first().and_then(Value::as_str) {
                    None => vec![b'A'],
                    Some(tld) => {
                        let t = tld_name(tld).ok_or("not a TLD name")?;
                        let Some(ip) = ip_of(st, &r, &t, s(p, 1, "ip or name")?)? else { return Ok(json!([])) };
                        let mut k = key(b'A', &[t.as_bytes(), &ip]);
                        k.push(0);
                        k
                    }
                };
                let mut out = Vec::new();
                for (_, v) in scan(st, &r, &pre)? {
                    let mut a = j(Some(v));
                    a["owner"] = ip_owner(st, &r, &a)?;
                    out.push(a);
                }
                Ok(json!(out))
            }
            "mb_balances" => {
                let a = s(p, 0, "address")?;
                let mut out = Vec::new();
                for (k, _) in scan(st, &r, b"R")? {
                    let tic = &k[1..];
                    if let Some(b) = st.t.get(&r, &key(b'B', &[tic, a.as_bytes()])).map_err(e)? {
                        out.push(json!({"ticker": String::from_utf8_lossy(tic), "balance": u64::from_be_bytes(b.try_into().unwrap_or_default())}));
                    }
                }
                Ok(json!(out))
            }
            "mb_messages" => {
                let t = tld_name(s(p, 0, "tld")?).ok_or("not a TLD name")?;
                let Some(ip) = ip_of(st, &r, &t, s(p, 1, "ip or name")?)? else { return Ok(json!([])) };
                let mut pre = key(b'X', &[t.as_bytes(), &ip]);
                pre.push(0);
                Ok(json!(scan(st, &r, &pre)?.into_iter().map(|(_, v)| j(Some(v))).collect::<Vec<_>>()))
            }
            "mb_msgkey" => {
                // the key to encrypt a message to an IP with: its message key, else the last one its owner showed
                let t = tld_name(s(p, 0, "tld")?).ok_or("not a TLD name")?;
                let Some(ip) = ip_of(st, &r, &t, s(p, 1, "ip or name")?)? else { return Ok(Value::Null) };
                let v = j(st.t.get(&r, &key(b'I', &[t.as_bytes(), &ip])).map_err(e)?);
                if v.is_null() {
                    return Ok(v);
                }
                if let Some(k) = v["key"].as_str() {
                    return Ok(json!({"key": k, "from": "msgkey"}));
                }
                let owner = v["owner"].as_str().unwrap_or_default();
                Ok(match st.t.get(&r, &key(b'K', &[owner.as_bytes()])).map_err(e)? {
                    Some(k) => json!({"key": hex(&k), "from": "shown"}),
                    None => Value::Null,
                })
            }
            "mb_wallets" => Ok(j(st.t.get(&r, &key(b'W', &[s(p, 0, "address")?.as_bytes()])).map_err(e)?)),
            "mb_swaps" => Ok(json!(scan(st, &r, b"S")?.into_iter().map(|(_, v)| j(Some(v))).collect::<Vec<_>>())),
            "mb_events" => {
                let h = p.first().and_then(Value::as_u64).ok_or("parameter 1 (height) missing")? as u32;
                Ok(json!(scan(st, &r, &key(b'E', &[&h.to_be_bytes()]))?.into_iter().map(|(_, v)| j(Some(v))).collect::<Vec<_>>()))
            }
            _ => Err(String::new()),
        }
    };
    if !METHODS.contains(&method) {
        return None;
    }
    Some(out())
}

/// The methods on a running chain: as `call`, `mb_status` with the build settings, and `mb_outputs`
pub fn call_on(mb: &crate::hook::Mb, method: &str, p: &[Value]) -> Option<Out> {
    match method {
        "mb_status" => Some(call(&mb.store, method, p)?.map(|mut v| {
            let b = &mb.build;
            v["chain"] = json!(mb.net.name);
            v["build"] = json!({"taproot": b.taproot, "opreturn_max": b.opreturn_max, "opreturn_count": b.opreturn_count, "tx_max": b.tx_max});
            v
        })),
        "mb_outputs" => Some(outputs(&mb.build, p)),
        _ => call(&mb.store, method, p),
    }
}

/// Where a payload goes as this box builds it: OP_RETURN outputs when it fits the conf, else a Taproot envelope (where
/// switched on). Parameters: payload (hex, "MB" included), optional x-only key (hex) for the envelope's leaf
/// (`<key> OP_CHECKSIG`; without one the leaf is the test form anyone can spend).
pub fn outputs(b: &crate::hook::Build, p: &[Value]) -> Out {
    let payload = unhex(s(p, 0, "payload hex")?).ok_or("payload: hex")?;
    if crate::cmd::Cmd::parse(&payload, true).is_err() && crate::cmd::Cmd::parse(&payload, false).is_err() {
        return Err("payload is no MoonBrix command".into());
    }
    if payload.len() > b.tx_max {
        return Err(format!("payload of {} bytes is more than moonbrix_tx_max ({}): split it into parts (command 14) and a metafile (15)", payload.len(), b.tx_max));
    }
    if let Some(scripts) = crate::extract::op_returns(&payload, b.opreturn_max, b.opreturn_count) {
        return Ok(json!({"via": "opreturn", "scripts": scripts.iter().map(|x| hex(x)).collect::<Vec<_>>()}));
    }
    if !b.taproot {
        return Err(format!("payload of {} bytes does not fit {} OP_RETURN of {} bytes and Taproot is off: split it into parts (14) and a metafile (15)", payload.len(), b.opreturn_count, b.opreturn_max));
    }
    let key: Option<[u8; 32]> = match p.get(1).and_then(Value::as_str) {
        Some(k) => Some(unhex(k).and_then(|v| v.try_into().ok()).ok_or("key: 32 bytes hex (x-only)")?),
        None => None,
    };
    Ok(json!({"via": "taproot", "leaf": hex(&crate::extract::envelope_script(key.as_ref(), &payload))}))
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hook::Build;

    #[test]
    fn outputs_follow_the_conf() {
        let small = hex(&crate::cmd::Cmd::ListClear { tld: "moon".into() }.encode());
        let big = hex(&crate::cmd::Cmd::Inscribe { mime: "text/plain".into(), name: "a".into(), data: vec![7; 500] }.encode());
        let kot = Build { taproot: false, opreturn_max: 80, opreturn_count: 1, tx_max: 100_000 };
        assert_eq!(outputs(&kot, &[json!(small)]).unwrap()["via"], "opreturn");
        assert!(outputs(&kot, &[json!(big)]).unwrap_err().contains("Taproot is off"));
        let more = Build { opreturn_count: 10, ..kot.clone() };
        assert_eq!(outputs(&more, &[json!(big)]).unwrap()["scripts"].as_array().unwrap().len(), 7);
        let tr = Build { taproot: true, ..kot.clone() };
        assert_eq!(outputs(&tr, &[json!(big)]).unwrap()["via"], "taproot");
        let tiny = Build { tx_max: 100, ..tr };
        assert!(outputs(&tiny, &[json!(big)]).unwrap_err().contains("moonbrix_tx_max"));
        assert!(outputs(&kot, &[json!("00ff")]).is_err());
    }
}
