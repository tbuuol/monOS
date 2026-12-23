//! The door on this box (127.0.0.1 only): GET /status, and per chain POST /<net> with JSON-RPC as chaind's share port
//! speaks it (one call or a list). Read only.
//!
//!   getblockcount
//!   getaddresscoins <address | [addresses]>    confirmed coins, as chaind (unconfirmed ones stay the sharers' word)
//!   getaddressbalance <address>                 {height, sats, coins (how many)}, without the list
//!   getblockhash <height>                      one of the last 300 blocks
//!   gettxout <txid> <vout>                     a confirmed coin that is not spent, or null
//!   getrawtransaction <txid>                   its block is fetched once more and checked: {"hex", "height"}

use crate::chain::Chain;
use arcade_chain::Hash256;
use serde_json::{json, Map, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

const MAX_BODY: usize = 1 << 20;
const MAX_OPEN: usize = 32;
const MAX_CALLS: usize = 500;

pub fn serve(l: TcpListener, chains: Arc<Vec<Arc<Chain>>>) {
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    for s in l.incoming().flatten() {
        if OPEN.fetch_add(1, Ordering::SeqCst) >= MAX_OPEN {
            OPEN.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let c = chains.clone();
        std::thread::spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| one(s, &c)));
            OPEN.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn one(s: TcpStream, chains: &[Arc<Chain>]) -> std::io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    s.set_write_timeout(Some(Duration::from_secs(30)))?;
    let mut r = BufReader::new(s.try_clone()?).take((MAX_BODY + 16384) as u64);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut w = line.split_whitespace();
    let (method, path) = (w.next().unwrap_or("").to_string(), w.next().unwrap_or("").to_string());
    let mut len = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let (code, out) = if method == "GET" && path == "/status" {
        ("200 OK", Value::Object(chains.iter().map(|c| (c.lender.net.to_string(), c.status())).collect::<Map<_, _>>()))
    } else if let Some(c) = chains.iter().find(|c| method == "POST" && path.trim_start_matches('/') == c.lender.net) {
        if len > MAX_BODY {
            ("413 Payload Too Large", json!({"error": "too large"}))
        } else {
            let mut b = vec![0; len];
            r.read_exact(&mut b)?;
            match serde_json::from_slice::<Value>(&b) {
                Ok(Value::Array(v)) if v.len() <= MAX_CALLS => ("200 OK", Value::Array(v.iter().map(|q| answer(c, q)).collect())),
                Ok(q @ Value::Object(_)) => ("200 OK", answer(c, &q)),
                _ => ("400 Bad Request", json!({"error": "one call or a list of at most 500"})),
            }
        }
    } else {
        ("404 Not Found", json!({"error": "not here"}))
    };
    let b = out.to_string();
    let mut s = s;
    write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len())?;
    s.write_all(b.as_bytes())
}

fn answer(c: &Chain, q: &Value) -> Value {
    let none = Vec::new();
    match call(c, q["method"].as_str().unwrap_or(""), q["params"].as_array().unwrap_or(&none)) {
        Ok(r) => json!({"id": q["id"], "result": r, "error": null}),
        Err((code, m)) => json!({"id": q["id"], "result": null, "error": {"code": code, "message": m}}),
    }
}

pub fn call(c: &Chain, method: &str, p: &[Value]) -> Result<Value, (i64, String)> {
    let txid = || p.first().and_then(Value::as_str).and_then(|s| Hash256::from_hex(s).ok()).ok_or((-8, "txid (hex)".to_string()));
    match method {
        "getblockcount" => Ok(json!(c.store.idx.indexed())),
        "getblockhash" => {
            let h = p.first().and_then(Value::as_u64).and_then(|h| u32::try_from(h).ok()).ok_or((-8, "height".to_string()))?;
            c.ready()?;
            c.store.at(h).map(|n| json!(n.id.to_hex())).ok_or((-8, format!("only the last {} blocks are known by height here", crate::store::KEEP)))
        }
        "getaddressbalance" => {
            let a = p.first().and_then(Value::as_str).ok_or((-8, "address".to_string()))?;
            let at = c.ready()?;
            let script = chaind_core::addr::script_of(c.lender.params, a).ok_or_else(|| (-5, format!("Invalid address {a}")))?;
            let (sats, n) = c.store.idx.balance_of_script(&script);
            Ok(json!({"height": at, "sats": sats, "coins": n}))
        }
        "getaddresscoins" => {
            let addrs: Vec<&str> = match p.first() {
                Some(Value::String(a)) => vec![a],
                Some(Value::Array(v)) => v.iter().filter_map(Value::as_str).collect(),
                _ => return Err((-8, "address or list of addresses".into())),
            };
            let at = c.ready()?;
            let mut out = Vec::new();
            for a in addrs {
                let script = chaind_core::addr::script_of(c.lender.params, a).ok_or_else(|| (-5, format!("Invalid address {a}")))?;
                for (op, sats, height, coinbase, pegout) in c.store.idx.utxos_of_script(&script) {
                    let id = Hash256(op[..32].try_into().unwrap());
                    out.push(json!({"address": a, "txid": id.to_hex(), "vout": u32::from_be_bytes(op[32..].try_into().unwrap()), "sats": sats,
                        "height": height, "confirmations": at.saturating_sub(height) + 1, "coinbase": coinbase, "pegout": pegout, "scriptPubKey": hex::encode(&script)}));
                }
            }
            Ok(json!({"height": at, "coins": out}))
        }
        "gettxout" => {
            let (id, vout) = (txid()?, p.get(1).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or((-8, "vout".to_string()))?);
            let at = c.ready()?;
            Ok(c.store.idx.coin(&id, vout).map_or(Value::Null, |k| {
                json!({"sats": k.value, "value": k.value as f64 / 1e8, "height": k.height, "confirmations": at.saturating_sub(k.height) + 1, "coinbase": k.coinbase,
                    "scriptPubKey": {"hex": hex::encode(&k.script)}})
            }))
        }
        "getrawtransaction" => {
            let id = txid()?;
            c.ready()?;
            let failed = std::cell::RefCell::new(None);
            let read = |h: u32, off: u32| match c.lender.block_at(h) {
                Ok(raw) => raw.get(off as usize..).map(<[u8]>::to_vec),
                Err(e) => {
                    *failed.borrow_mut() = Some(e);
                    None
                }
            };
            match c.store.tx.find(&id, &read, &c.lender.params.format).map_err(|e| (-1, e))? {
                Some((h, _, t)) => Ok(json!({"hex": hex::encode(&t.raw), "height": h})),
                None => Err(failed.take().map_or((-5, "No such transaction in the chain".into()), |e| (-1, e))),
            }
        }
        _ => Err((-32601, format!("{method}: not answered here"))),
    }
}
