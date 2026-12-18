//! The read methods (mb_*). All read only; parameters as JSON values. Ok(None) = no such method.

use crate::cmd::id_hex;
use crate::rules::{hex, id_from_hex, ip_name_ok, part_of, tld_name};
use crate::store::{e, key, Store};
use crate::wire::{ip_parse, ip_text};
use chaind_core::kv::RoTxn;
use serde_json::{json, Value};

pub const METHODS: &[&str] = &[
    "mb_status", "mb_tld", "mb_tlds", "mb_ip", "mb_owner", "mb_files", "mb_inscription", "mb_property", "mb_balances", "mb_messages",
    "mb_msgkey", "mb_wallets", "mb_swaps", "mb_events",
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

/// "1.2.3.4" or an IP name of the TLD
fn ip_of(st: &Store, r: &RoTxn, tld: &str, x: &str) -> Result<Option<[u8; 4]>, String> {
    if let Some(ip) = ip_parse(x) {
        return Ok(Some(ip));
    }
    let Some(n) = ip_name_ok(x) else { return Ok(None) };
    Ok(st.t.get(r, &key(b'N', &[tld.as_bytes(), n.as_bytes()])).map_err(e)?.and_then(|v| v.try_into().ok()))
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
                }
                Ok(v)
            }
            "mb_owner" => {
                let a = s(p, 0, "address")?;
                let mut pre = key(b'O', &[a.as_bytes()]);
                pre.push(0);
                let ips: Vec<Value> = scan(st, &r, &pre)?.into_iter().filter_map(|(k, _)| {
                    let rest = k.get(pre.len()..)?;
                    let (t, ip) = (rest.get(..rest.len().checked_sub(5)?)?, rest.get(rest.len() - 4..)?);
                    let ip: [u8; 4] = ip.try_into().ok()?;
                    Some(json!({"tld": String::from_utf8_lossy(t), "ip": ip_text(ip)}))
                }).collect();
                let tlds: Vec<Value> = scan(st, &r, b"T")?.into_iter().filter(|(_, v)| j(Some(v.clone()))["owner"] == a)
                    .map(|(k, _)| json!(String::from_utf8_lossy(&k[1..]))).collect();
                Ok(json!({"address": a, "tlds": tlds, "ips": ips, "wallets": j(st.t.get(&r, &key(b'W', &[a.as_bytes()])).map_err(e)?)}))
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
            "mb_property" => Ok(j(st.t.get(&r, &key(b'R', &[s(p, 0, "ticker")?.to_ascii_uppercase().as_bytes()])).map_err(e)?)),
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
