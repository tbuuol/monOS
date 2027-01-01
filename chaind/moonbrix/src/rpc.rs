//! The read methods (mb_*). All read only; parameters as JSON values. Ok(None) = no such method.

use crate::cmd::id_hex;
use crate::{dex, nft};
use crate::rules::{hex, id_from_hex, ip_name_ok, part_of, tld_name};
use crate::store::{e, key, Store};
use crate::wire::{ip_parse, ip_text};
use chaind_core::kv::RoTxn;
use serde_json::{json, Value};

pub const METHODS: &[&str] = &[
    "mb_status", "mb_tld", "mb_tlds", "mb_ip", "mb_owner", "mb_files", "mb_inscription", "mb_property", "mb_balances", "mb_messages", "mb_sent",
    "mb_msgkey", "mb_wallets", "mb_swaps", "mb_events", "mb_apps", "mb_outputs",
    "mb_properties", "mb_holders", "mb_nft", "mb_nfts", "mb_offers", "mb_offer", "mb_trades", "mb_parts",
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

/// Rows an answer in pages holds at most
const PAGE: usize = 500;

fn page(p: &[Value], i: usize) -> usize {
    p.get(i).and_then(Value::as_u64).map_or(PAGE, |n| (n as usize).clamp(1, PAGE))
}

/// The rows under `pre` whose key goes on after `after`, at most `most`
fn scan_after(st: &Store, r: &RoTxn, pre: &[u8], after: Option<&[u8]>, most: usize) -> Result<Vec<(Vec<u8>, Vec<u8>)>, String> {
    use std::ops::Bound::{Excluded, Included, Unbounded};
    let from = [pre, after.unwrap_or_default()].concat();
    let lo = if after.is_some() { Excluded(&from[..]) } else { Included(&from[..]) };
    let mut out = Vec::new();
    for x in st.t.range(r, (lo, Unbounded)).map_err(e)?.take(most) {
        let (k, v) = x.map_err(e)?;
        if !k.starts_with(pre) {
            break;
        }
        out.push((k, v));
    }
    Ok(out)
}

/// A prefix and the 0 byte after it: the keys that go on with another part
fn pre(letter: u8, parts: &[&[u8]]) -> Vec<u8> {
    let mut k = key(letter, parts);
    k.push(0);
    k
}

/// Divisible (kinds 2 and 3): one token is 100,000,000 of the smallest unit every command counts in; else 1 is 1
/// (user 2026-12-25)
fn decimals(kind: &Value) -> u8 {
    if kind == 2 || kind == 3 { 8 } else { 0 }
}

fn u64_at(st: &Store, r: &RoTxn, k: &[u8]) -> Result<u64, String> {
    Ok(st.t.get(r, k).map_err(e)?.and_then(|v| v.try_into().ok()).map_or(0, u64::from_be_bytes))
}

/// Amounts as text: a page's numbers are exact only to 2^53
fn texts(mut v: Value, names: &[&str]) -> Value {
    for n in names {
        if let Some(x) = v[*n].as_u64() {
            v[*n] = json!(x.to_string());
        }
    }
    v
}

/// A property as the methods show it: its owner is whoever owns its IP now (user 2026-12-19)
fn property(st: &Store, r: &RoTxn, mut v: Value) -> Out {
    v["owner"] = ip_owner(st, r, &v)?;
    v["decimals"] = json!(decimals(&v["kind"]));
    v["total"] = json!(v["supply"].as_u64().unwrap_or(0).to_string());
    Ok(v)
}

/// An offer or an acceptance as the methods show it
fn trade(st: &Store, r: &RoTxn, v: Value) -> Out {
    let p = j(st.t.get(r, &key(b'R', &[v["ticker"].as_str().unwrap_or_default().as_bytes()])).map_err(e)?);
    let mut v = texts(v, &["amount", "left", "price"]);
    v["decimals"] = json!(decimals(&p["kind"]));
    v["name"] = p["name"].clone();
    Ok(v)
}

/// free, offered, reserved of a ticker at an address (NFTs: how many)
fn balances(st: &Store, r: &RoTxn, tic: &str, a: &str, nfts: bool) -> Result<[u64; 3], String> {
    if !nfts {
        return Ok([u64_at(st, r, &dex::a_key(tic, a))?, u64_at(st, r, &dex::b_key(tic, a))?, u64_at(st, r, &dex::c_key(tic, a))?]);
    }
    let mut n = [0u64; 3];
    for (k, _) in scan(st, r, &pre(b'm', &[a.as_bytes(), tic.as_bytes()]))? {
        if let Some(x) = range_at(st, r, tic, &k)? {
            n[state(&x.at)] += x.e - x.s + 1;
        }
    }
    Ok(n)
}

fn state(at: &str) -> usize {
    match at.as_bytes().first() {
        None => 0,
        Some(b'o') => 1,
        _ => 2,
    }
}

/// The range a holder's row points at (its key ends with the first id)
fn range_at(st: &Store, r: &RoTxn, tic: &str, k: &[u8]) -> Result<Option<nft::Range>, String> {
    let rk = [&pre(b'n', &[tic.as_bytes()])[..], &k[k.len() - 8..]].concat();
    Ok(st.t.get(r, &rk).map_err(e)?.and_then(|v| nft::range_of(&rk, &v)))
}

fn range_json(tic: &str, x: &nft::Range) -> Value {
    let name = ["free", "offered", "reserved"][state(&x.at)];
    json!({"ticker": tic, "from": x.s, "to": x.e, "holder": x.o, "state": name, "in": x.at.get(1..)})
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
                let v = j(st.t.get(&r, &key(b'R', &[s(p, 0, "ticker")?.to_ascii_uppercase().as_bytes()])).map_err(e)?);
                if v.is_null() { Ok(v) } else { property(st, &r, v) }
            }
            "mb_properties" => {
                // [after ticker, how many]: every property of the chain, by ticker
                let after = p.first().and_then(Value::as_str).map(|t| t.to_ascii_uppercase());
                let mut out = Vec::new();
                for (_, v) in scan_after(st, &r, b"R", after.as_deref().map(str::as_bytes), page(p, 1))? {
                    out.push(property(st, &r, j(Some(v)))?);
                }
                Ok(json!(out))
            }
            "mb_holders" => {
                // [ticker, after address, how many]: who holds how much, by address
                let tic = s(p, 0, "ticker")?.to_ascii_uppercase();
                let after = p.get(1).and_then(Value::as_str);
                let most = page(p, 2);
                let prop = j(st.t.get(&r, &key(b'R', &[tic.as_bytes()])).map_err(e)?);
                let mut all: std::collections::BTreeMap<String, [u64; 3]> = Default::default();
                if prop["kind"] == nft::KIND {
                    let pre = pre(b'n', &[tic.as_bytes()]);
                    for (k, v) in scan(st, &r, &pre)? {
                        let Some(x) = nft::range_of(&k, &v) else { continue };
                        if after.is_none_or(|a| x.o.as_str() > a) {
                            all.entry(x.o.clone()).or_default()[state(&x.at)] += x.e - x.s + 1;
                        }
                    }
                } else {
                    for (i, letter) in [b'B', b'b', b'c'].into_iter().enumerate() {
                        let pre = pre(letter, &[tic.as_bytes()]);
                        for (k, v) in scan_after(st, &r, &pre, after.map(str::as_bytes), most)? {
                            let a = String::from_utf8_lossy(&k[pre.len()..]).into_owned();
                            all.entry(a).or_default()[i] = v.try_into().map_or(0, u64::from_be_bytes);
                        }
                    }
                    // an address in this page may have another balance past the end of that list's page
                    let first: Vec<String> = all.keys().take(most).cloned().collect();
                    for a in &first {
                        all.insert(a.clone(), balances(st, &r, &tic, a, false)?);
                    }
                }
                Ok(json!(all.into_iter().take(most).map(|(a, [f, o, c])| json!({"address": a, "free": f.to_string(), "offered": o.to_string(), "reserved": c.to_string()})).collect::<Vec<_>>()))
            }
            "mb_nft" => {
                // [ticker, id]: always one NFT
                let tic = s(p, 0, "ticker")?.to_ascii_uppercase();
                let id = p.get(1).and_then(Value::as_u64).ok_or("parameter 2 (id) missing")?;
                let mut v = j(st.t.get(&r, &nft::text_key(&tic, id)).map_err(e)?);
                if v.is_null() {
                    return Ok(v);
                }
                let (lo, hi) = nft::bounds(&tic, id);
                let last = st.t.rev_range(&r, (std::ops::Bound::Included(&lo[..]), std::ops::Bound::Included(&hi[..]))).map_err(e)?.next().transpose().map_err(e)?;
                let x = last.and_then(|(k, v)| nft::range_of(&k, &v)).ok_or("the NFT has no holder")?;
                v["data"] = json!({"grant": v["grant"], "issuer": v["issuer"], "holder": v["holder"]});
                for n in ["grant", "issuer"] {
                    v.as_object_mut().expect("object").remove(n);
                }
                v["ticker"] = json!(tic);
                v["id"] = json!(id);
                v["holder"] = json!(x.o);
                v["state"] = range_json(&tic, &x)["state"].clone();
                v["in"] = json!(x.at.get(1..));
                Ok(v)
            }
            "mb_nfts" => {
                // [address, ticker or null, after [ticker, first id] , how many]: its ranges
                let a = s(p, 0, "address")?;
                let pre = match p.get(1).and_then(Value::as_str) {
                    Some(t) => pre(b'm', &[a.as_bytes(), t.to_ascii_uppercase().as_bytes()]),
                    None => pre(b'm', &[a.as_bytes()]),
                };
                let after = p.get(2).filter(|x| x.is_array()).map(|x| {
                    let k = nft::holder_key(a, x[0].as_str().unwrap_or_default(), x[1].as_u64().unwrap_or(0));
                    k.get(pre.len()..).unwrap_or_default().to_vec()
                });
                let mut out = Vec::new();
                for (k, _) in scan_after(st, &r, &pre, after.as_deref(), page(p, 3))? {
                    let tic = String::from_utf8_lossy(k.get(a.len() + 2..k.len() - 9).unwrap_or_default()).into_owned();
                    if let Some(x) = range_at(st, &r, &tic, &k)? {
                        out.push(range_json(&tic, &x));
                    }
                }
                Ok(json!(out))
            }
            "mb_offers" => {
                // [ticker or null, after offer id, how many]: the open offers
                let pre = match p.first().and_then(Value::as_str) {
                    Some(t) => pre(b'q', &[t.to_ascii_uppercase().as_bytes()]),
                    None => vec![b'o'],
                };
                let after = p.get(1).and_then(Value::as_str).and_then(id_from_hex);
                let mut out = Vec::new();
                for (k, _) in scan_after(st, &r, &pre, after.as_ref().map(|x| &x[..]), page(p, 2))? {
                    let id = k[k.len() - 32..].try_into().expect("32 bytes");
                    out.push(trade(st, &r, j(st.t.get(&r, &dex::offer_key(&id)).map_err(e)?))?);
                }
                Ok(json!(out))
            }
            "mb_offer" => {
                let id = id_from_hex(s(p, 0, "offer id")?).ok_or("not a transaction id")?;
                let v = j(st.t.get(&r, &dex::offer_key(&id)).map_err(e)?);
                if v.is_null() { Ok(v) } else { trade(st, &r, v) }
            }
            "mb_trades" => {
                // [address]: its offers, and its acceptances as buyer and as seller
                let a = s(p, 0, "address")?;
                let list = |letter: u8, of: &dyn Fn(&crate::cmd::Id) -> Vec<u8>| -> Result<Vec<Value>, String> {
                    let mut out = Vec::new();
                    for (k, _) in scan(st, &r, &pre(letter, &[a.as_bytes()]))? {
                        let id = k[k.len() - 32..].try_into().expect("32 bytes");
                        out.push(trade(st, &r, j(st.t.get(&r, &of(&id)).map_err(e)?))?);
                    }
                    Ok(out)
                };
                let (buys, sells): (Vec<Value>, Vec<Value>) = list(b'v', &dex::accept_key)?.into_iter().partition(|x| x["buyer"] == a);
                Ok(json!({"address": a, "height": st.done(&r)?.0, "offers": list(b's', &dex::offer_key)?, "buys": buys, "sells": sells}))
            }
            "mb_parts" => {
                // [[part id, ..]] (at most 100): sender, size and SHA-256 of each part, null where there is none
                use sha2::{Digest, Sha256};
                let list = p.first().and_then(Value::as_array).filter(|l| l.len() <= 100).ok_or("parameter 1: a list of at most 100 part ids")?;
                let mut out = Vec::new();
                for x in list {
                    let id = x.as_str().and_then(id_from_hex).ok_or("not a transaction id")?;
                    let raw = st.t.get(&r, &key(b'P', &[&id])).map_err(e)?;
                    out.push(raw.as_deref().and_then(part_of).map_or(Value::Null, |(who, data)| json!({"sender": who, "size": data.len(), "sha": hex(&Sha256::digest(data))})));
                }
                Ok(json!(out))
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
                for (k, v) in scan(st, &r, b"R")? {
                    let tic = String::from_utf8_lossy(&k[1..]).into_owned();
                    let q = j(Some(v));
                    let [f, o, c] = balances(st, &r, &tic, a, q["kind"] == nft::KIND)?;
                    if f | o | c != 0 {
                        out.push(json!({"ticker": tic, "name": q["name"], "kind": q["kind"], "decimals": decimals(&q["kind"]), "balance": f,
                            "free": f.to_string(), "offered": o.to_string(), "reserved": c.to_string()}));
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
            "mb_sent" => {
                // what an address sent, the newest first, at most PAGE: [address, from this height on]
                let pre = pre(b'V', &[s(p, 0, "address")?.as_bytes()]);
                let from = p.get(1).and_then(Value::as_u64).unwrap_or(0);
                let mut out = Vec::new();
                for x in st.t.rev_prefix_iter(&r, &pre).map_err(e)?.take(PAGE) {
                    let (k, v) = x.map_err(e)?;
                    let at = &k[pre.len()..];   // height (4) | 0 | txid (32)
                    if at.len() != 37 || (u32::from_be_bytes(at[..4].try_into().unwrap()) as u64) < from {
                        break;
                    }
                    let mut v = j(Some(v));
                    let (Some(t), Some(ip)) = (v["tld"].as_str().map(str::to_string), v["ip"].as_str().and_then(ip_parse)) else { continue };
                    let m = j(st.t.get(&r, &key(b'X', &[t.as_bytes(), &ip, &at[..4], &at[5..]])).map_err(e)?);
                    v["name"] = j(st.t.get(&r, &key(b'I', &[t.as_bytes(), &ip])).map_err(e)?)["name"].clone();
                    for f in ["txid", "h", "time", "cipher"] {
                        v[f] = m[f].clone();
                    }
                    out.push(v);
                }
                Ok(json!(out))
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
            v["rules"] = json!(crate::store::RULES);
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
        // Bitcoin: up to 420 bytes in one OP_RETURN, one more goes to Taproot; Litecoin from 81 on (user 2026-12-25)
        let of = |n: usize| {
            let make = |d: usize| crate::cmd::Cmd::Inscribe { mime: "text/plain".into(), name: "a".into(), data: vec![7; d] }.encode();
            make(n - (make(0).len()))
        };
        let via = |net: &'static crate::Net, n: usize| {
            let p = of(n);
            assert_eq!(p.len(), n);
            outputs(&Build::default_for(net), &[json!(hex(&p))]).unwrap()["via"].as_str().unwrap().to_string()
        };
        for net in [&crate::BITCOIN, &crate::BITCOIN_TEST4] {
            assert_eq!((via(net, 81).as_str(), via(net, 420).as_str(), via(net, 421).as_str()), ("opreturn", "opreturn", "taproot"));
        }
        assert_eq!((via(&crate::LITECOIN, 80).as_str(), via(&crate::LITECOIN, 81).as_str()), ("opreturn", "taproot"));
    }
}
