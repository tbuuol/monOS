//! What the mempool's rules (ChainModule::policy) would say of transactions that exist, only reading, over a running node's
//! RPC: every waiting one goes into a mempool of its own here, and those of the last blocks are asked for their form and
//! inputs. `policycheck <chain> <port> <cookie file> <blocks>`

use arcade_chain::{Block, Hash256, Tx};
use chaind_core::mempool::{Coin, CoinSource, Mempool};
use chaind_core::{ram::Pool, standard, ChainModule};
use serde_json::{json, Value};
use std::sync::Mutex;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::sync::Arc;

#[derive(Clone)]
struct Node {
    port: u16,
    auth: String,
}

impl Node {
    fn call(&self, method: &str, params: Value) -> Option<Value> {
        let body = json!({"id": 1, "method": method, "params": params}).to_string();
        let mut s = std::net::TcpStream::connect(("127.0.0.1", self.port)).ok()?;
        write!(s, "POST / HTTP/1.1\r\nHost: x\r\nAuthorization: Basic {}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", self.auth, body.len()).ok()?;
        let mut r = Vec::new();
        s.read_to_end(&mut r).ok()?;
        let at = r.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
        let v: Value = serde_json::from_slice(&r[at..]).ok()?;
        v.get("result").filter(|x| !x.is_null()).cloned()
    }
}

fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    b.chunks(3).map(|c| {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        (0..4).map(|i| if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' }).collect::<String>()
    }).collect()
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

struct Coins<'a> {
    node: &'a Node,
    format: &'a arcade_chain::Format,
    tip: u32,
    seen: Mutex<HashMap<Hash256, Option<(Tx, u32)>>>,
}

impl CoinSource for Coins<'_> {
    fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
        let mut seen = self.seen.lock().unwrap();
        let t = seen.entry(*txid).or_insert_with(|| {
            let v = self.node.call("getrawtransaction", json!([txid.to_hex()]))?;
            Some((Tx::parse_with(&unhex(v["hex"].as_str()?), self.format).ok()?, v["height"].as_u64()? as u32))
        });
        let (t, height) = t.as_ref()?;
        let o = t.outputs.get(vout as usize)?;
        Some(Coin { value: o.value, height: *height, coinbase: t.is_coinbase(), pegout: t.hogex && vout > 0, script: o.script_pubkey.clone() })
    }
    fn height(&self) -> u32 {
        self.tip
    }
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (chain, port, cookie, blocks) = (&a[1], a[2].parse().unwrap(), std::fs::read_to_string(&a[3]).unwrap(), a[4].parse::<u32>().unwrap());
    let module: Box<dyn ChainModule> = if chain.starts_with("btc") { Box::new(chaind_ltc::Btc) } else { Box::new(chaind_ltc::Ltc) };
    let (params, policy) = (module.params(chain).unwrap(), module.policy(chain).unwrap());
    let node = Node { port, auth: base64(cookie.trim().as_bytes()) };
    let tip = node.call("getblockcount", json!([])).expect("no answer").as_u64().unwrap() as u32;
    let coins = Coins { node: &node, format: &params.format, tip, seen: Mutex::default() };
    // the first word of an answer, how often, and one example
    let mut why: BTreeMap<String, (usize, String)> = BTreeMap::new();
    let mut note = |e: String, id: &str| {
        let e = e.split(" [").next().unwrap().split(':').next().unwrap().to_string();
        let x = why.entry(e).or_default();
        x.0 += 1;
        x.1 = id.to_string();
    };

    let mut mp = Mempool::new(chain, Arc::new(Pool::new(512 << 20)), module.min_fee_per_kb(chain).unwrap());
    let n = node.clone();
    mp.set_policy(policy, Box::new(move |h| n.call("getblockheader", n.call("getblockhash", json!([h])).map(|x| json!([x]))?)?["mediantime"].as_u64().map(|x| x as u32)));
    let ids = node.call("getrawmempool", json!([])).unwrap();
    let ids = ids.as_array().unwrap();
    let (mut taken, mut gone, mut mweb) = (0, 0, 0);
    for id in ids.iter().map(|x| x.as_str().unwrap()) {
        let Some(hex) = node.call("getrawtransaction", json!([id])).and_then(|v| v["hex"].as_str().map(str::to_string)) else { gone += 1; continue };
        let raw = unhex(&hex);
        // (the MWEB part is checked against coins that are not to be had over RPC)
        if raw.len() > 6 && raw[4] == 0 && raw[5] & 8 != 0 {
            mweb += 1;
            continue;
        }
        match mp.accept(params, &raw, &coins) {
            Ok(_) => taken += 1,
            Err(e) => note(e, id),
        }
    }
    println!("{chain} at {tip}: {} waiting: {taken} taken, {gone} gone meanwhile, {mweb} with MWEB not asked", ids.len());
    for (e, (n, id)) in &why {
        println!("  {n:5} {e}   ({id})");
    }

    why.clear();
    let (mut all, mut odd) = (0, 0);
    for h in tip + 1 - blocks..=tip {
        let hash = node.call("getblockhash", json!([h])).unwrap();
        let raw = unhex(node.call("getblock", json!([hash, 0])).unwrap().as_str().unwrap());
        let b = Block::parse_with(&raw, &params.format).unwrap();
        for t in b.txs.iter().filter(|t| !t.is_coinbase() && !t.hogex) {
            all += 1;
            let spent: Option<Vec<Coin>> = t.inputs.iter().map(|i| coins.coin(&i.prevout.txid, i.prevout.vout)).collect();
            let Some(spent) = spent else { continue };
            let r = standard::outputs_and_form(&policy, t, &[]).and_then(|()| standard::inputs(&policy, t, &spent));
            if let Err(e) = r {
                odd += 1;
                let x = why.entry(e).or_default();
                x.0 += 1;
                x.1 = t.txid.to_hex();
            }
        }
        coins.seen.lock().unwrap().clear();
    }
    println!("{chain}: {all} transactions in the last {blocks} blocks, {odd} that the rules for waiting ones would not take{}", if policy.standard { "" } else { " (not asked on this chain)" });
    for (e, (n, id)) in &why {
        println!("  {n:5} {e}   ({id})");
    }
}
