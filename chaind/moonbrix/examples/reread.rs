//! The chain of a running node read with the rules of this source, into an empty database, and its answers next to the
//! node's: before a node gets new rules, only what the change is about may differ.
//!
//!   cargo run --release --example reread -p chaind-moonbrix -- <chain key> <address of the RPC share port> [file]
//!
//! It only reads (the share port needs no cookie). `file`: transactions that never went out, one per line, its last word
//! the hex (what a test stand kept back). They are read in one block above the tip, in their order; printed is what the
//! rules say to each of them.

use arcade_chain::{Hash256, Tx};
use chaind_moonbrix::run::{connect, step, Chain, Lookup};
use chaind_moonbrix::store::{Store, RULES};
use chaind_moonbrix::{net_of, rpc, Net};
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::time::{Duration, Instant};

struct Node {
    at: String,
    net: &'static Net,
    tip: u32,
    own: Vec<Tx>,
}

impl Node {
    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let body = json!({"id": 1, "method": method, "params": params}).to_string();
        let mut s = std::net::TcpStream::connect(&self.at).map_err(|e| format!("{}: {e}", self.at))?;
        s.set_read_timeout(Some(Duration::from_secs(60))).map_err(|e| e.to_string())?;
        s.write_all(format!("POST / HTTP/1.0\r\nHost: node\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).map_err(|e| e.to_string())?;
        let mut b = Vec::new();
        s.read_to_end(&mut b).map_err(|e| e.to_string())?;
        let at = b.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no HTTP answer")? + 4;
        let v: Value = serde_json::from_slice(&b[at..]).map_err(|e| format!("{method}: {e}"))?;
        if v["error"].is_null() { Ok(v["result"].clone()) } else { Err(format!("{method}: {}", v["error"])) }
    }

    fn hash(&self, h: u32) -> Result<String, String> {
        self.ask("getblockhash", json!([h]))?.as_str().map(String::from).ok_or_else(|| format!("no block {h}"))
    }
}

fn bytes(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 {
        return None;
    }
    (0..hex.len() / 2).map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

impl Lookup for Node {
    fn find(&self, txid: &Hash256) -> Result<Option<(u32, Tx)>, String> {
        if let Some(t) = self.own.iter().find(|t| t.txid == *txid) {
            return Ok(Some((self.tip + 1, t.clone())));
        }
        let Ok(v) = self.ask("getrawtransaction", json!([txid.to_hex()])) else { return Ok(None) };
        let raw = v["hex"].as_str().and_then(bytes).ok_or("getrawtransaction: no hex")?;
        let h = v["height"].as_u64().map_or(u32::MAX, |h| h as u32);
        Tx::parse_with(&raw, self.format()).map(|t| Some((h, t))).map_err(|e| format!("{}: {e}", txid.to_hex()))
    }
}

impl Chain for Node {
    fn stopping(&self) -> bool { false }
    fn indexed(&self) -> u32 { self.tip }
    fn block(&self, h: u32) -> Option<Vec<u8>> {
        let id = self.hash(h).ok()?;
        self.ask("getblock", json!([id, false])).ok()?.as_str().and_then(bytes)
    }
    fn id_at(&self, h: u32) -> Option<Hash256> { Hash256::from_hex(&self.hash(h).ok()?).ok() }
    fn format(&self) -> &arcade_chain::Format { &self.net.params().format }
    fn say(&self, s: &str) { println!("{s}") }
    fn wait(&self, _: Duration) {}
    fn status(&self, _: u32, _: Option<String>) {}
}

fn main() -> Result<(), String> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (Some(key), Some(at)) = (a.first(), a.get(1)) else { return Err("reread <chain key> <address of the share port> [file]".into()) };
    let net = net_of(key).ok_or("MoonBrix does not run on this chain")?;
    let mut n = Node { at: at.clone(), net, tip: 0, own: vec![] };
    let status = n.ask("mb_status", json!([]))?;
    let from = status["activation"]["h"].as_u64().ok_or("not active there")? as u32;
    n.tip = status["height"].as_u64().ok_or("mb_status: no height")? as u32;
    println!("{}: blocks {from} to {}, the node has rules {}, this source {RULES}", net.name, n.tip, status["rules"]);

    let dir = std::env::temp_dir().join(format!("mb-reread-{key}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(&dir)?;
    let mut w = s.env.write_txn().map_err(|e| e.to_string())?;
    s.set_done(&mut w, from - 1, n.id_at(from - 1).ok_or("no block before the activation")?.0)?;
    w.commit().map_err(|e| e.to_string())?;
    let t = Instant::now();
    while step(&s, net, &n)? {}
    println!("read in {:.0} s", t.elapsed().as_secs_f64());

    let mine = |m: &str, p: &Value| rpc::call(&s, m, p.as_array().unwrap()).unwrap_or(Err("no such method".into()));
    let (mut asked, mut commands, mut other) = (0u32, 0usize, 0u32);
    let mut compare = |m: &str, p: Value| -> Result<Value, String> {
        let (x, mut y) = (mine(m, &p), n.ask(m, p.clone()));
        // the height it stands at moves on while this runs
        if let (Ok(x), Ok(y)) = (&x, &mut y) {
            if y["height"].is_number() {
                y["height"] = x["height"].clone();
            }
        }
        asked += 1;
        if x.as_ref().ok() != y.as_ref().ok() || x.is_ok() != y.is_ok() {
            other += 1;
            println!("DIFFERENT {m} {p}\n   node  {}\n   here  {}", y.unwrap_or_else(|e| json!(e)), x.clone().unwrap_or_else(|e| json!(e)));
        }
        x
    };
    // every command of every block, and what became of it
    let mut senders = std::collections::BTreeSet::new();
    for h in from..=n.tip {
        for e in compare("mb_events", json!([h]))?.as_array().unwrap() {
            commands += 1;
            senders.insert(e["sender"].as_str().unwrap_or("").to_string());
        }
    }
    // the state they left
    let here = rpc::call(&s, "mb_status", &[]).unwrap()?;
    println!("activation {}, height {}", if here["activation"] == status["activation"] { "the same" } else { "DIFFERENT" }, here["height"]);
    for m in ["mb_swaps", "mb_apps", "mb_tlds", "mb_properties"] {
        let v = compare(m, json!([]))?;
        for x in v.as_array().into_iter().flatten() {
            if m == "mb_tlds" {
                let t = compare("mb_tld", json!([x["tld"]]))?;
                for i in t["ips"].as_array().into_iter().flatten() {
                    for q in ["mb_ip", "mb_files", "mb_msgkey", "mb_messages"] {
                        let _ = compare(q, json!([x["tld"], i["ip"]]));
                    }
                }
            }
            if m == "mb_properties" {
                for q in ["mb_property", "mb_holders", "mb_offers"] {
                    let _ = compare(q, json!([x["ticker"]]));
                }
            }
        }
    }
    for x in senders.iter().filter(|x| !x.is_empty()) {
        for q in ["mb_owner", "mb_balances", "mb_nfts", "mb_trades", "mb_wallets"] {
            let _ = compare(q, json!([x]));
        }
    }
    println!("{commands} commands of {} senders, {asked} answers compared, {other} different", senders.len());

    if let Some(f) = a.get(2) {
        let text = std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"))?;
        let mut txs = Vec::new();
        for l in text.lines() {
            match l.split_whitespace().last().and_then(bytes).and_then(|b| Tx::parse_with(&b, n.format()).ok()) {
                Some(t) => txs.push(t),
                None => println!("not a transaction: {}", l.chars().take(60).collect::<String>()),
            }
        }
        n.own = txs.clone();
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as u32;
        let mut w = s.env.write_txn().map_err(|e| e.to_string())?;
        let k = connect(&s, &mut w, net, &n, n.tip + 1, time, &txs)?;
        w.commit().map_err(|e| e.to_string())?;
        println!("--- {} transactions that never went out, {k} with a command, as block {}", txs.len(), n.tip + 1);
        for e in rpc::call(&s, "mb_events", &[json!(n.tip + 1)]).unwrap()?.as_array().unwrap() {
            println!("op {} from {}: {} {}", e["op"], e["sender"].as_str().unwrap_or(""), if e["ok"] == true { "taken" } else { "REFUSED" }, e["why"].as_str().unwrap_or(""));
        }
        println!("swaps now: {}", rpc::call(&s, "mb_swaps", &[]).unwrap()?);
    }
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}
