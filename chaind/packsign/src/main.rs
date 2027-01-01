//! packsign: holds the key of the main script (parent) of the card packs and signs packs, nothing else (user 2026-12-31).
//! A process of its own with its own uid; plan /state/log/nft-packs-plan-2026-12-31.md.
//!
//!   packsign --new-key <file> --chain ltctest|ltc     a new key (never over an existing file); prints its address
//!   packsign --key <file> --sale <file> --web-key <file> --state <dir> --sock <socket>
//!
//! sale.json (root's): {"chain", "parent": inscription id, "payout": address, "min_price": litoshi, "packs": 1680}

mod desk;
mod pack;

use arcade_chain::hash::sha256;
use arcade_chain::params::{ChainParams, LITECOIN_MAIN, LITECOIN_TEST};
use arcade_chain::{Hash256, OutPoint};
use desk::{hexs, unhex, Desk, Net, Place, Sale, SendErr};
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// the most packs of the Litecoin edition (engine.js: 8,400 cards)
const MOST: u64 = 1_680;
/// a payment with many inputs is long
const MAX_LINE: u64 = 1 << 20;

fn chain(name: &str) -> Result<(&'static ChainParams, &'static str), String> {
    match name {
        "ltctest" => Ok((&LITECOIN_TEST, "127.0.0.1:19334")),
        "ltc" => Ok((&LITECOIN_MAIN, "127.0.0.1:9334")),
        _ => Err(format!("{name}: only ltctest and ltc")),
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// chaind's share port (no cookie)
struct Node(&'static str);

enum NodeErr {
    Said(String),
    Down(String),
    Silent(String),
}

impl From<NodeErr> for String {
    fn from(e: NodeErr) -> String {
        match e {
            NodeErr::Said(e) | NodeErr::Down(e) | NodeErr::Silent(e) => format!("node: {e}"),
        }
    }
}

impl Node {
    fn call(&self, method: &str, params: Value) -> Result<Value, NodeErr> {
        let body = json!({"id": 1, "method": method, "params": params}).to_string();
        let addr = self.0.parse().map_err(|_| NodeErr::Down("address".into()))?;
        let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(|e| NodeErr::Down(e.to_string()))?;
        let silent = |e: std::io::Error| NodeErr::Silent(e.to_string());
        s.set_read_timeout(Some(Duration::from_secs(10))).map_err(silent)?;
        s.set_write_timeout(Some(Duration::from_secs(10))).map_err(silent)?;
        write!(s, "POST / HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).map_err(silent)?;
        let mut a = Vec::new();
        s.take(16 << 20).read_to_end(&mut a).map_err(silent)?;
        let at = a.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| NodeErr::Silent("no HTTP answer".into()))?;
        let v: Value = serde_json::from_slice(&a[at + 4..]).map_err(|e| NodeErr::Silent(e.to_string()))?;
        match &v["error"] {
            Value::Null => Ok(v["result"].clone()),
            // still starting: it did not look at it
            e => Err(NodeErr::Said(e["message"].as_str().unwrap_or("error").into())),
        }
    }
}

impl Net for Node {
    fn output(&self, op: &OutPoint) -> Result<Option<(u64, Vec<u8>, u64)>, String> {
        let v = self.call("gettxout", json!([op.txid.to_hex(), op.vout, true]))?;
        if v.is_null() {
            return Ok(None);
        }
        let value = v["value"].as_f64().map(|x| (x * 1e8).round() as u64);
        let script = v["scriptPubKey"]["hex"].as_str().and_then(unhex);
        Ok(Some((value.ok_or("no value")?, script.ok_or("no script")?, v["confirmations"].as_u64().ok_or("no confirmations")?)))
    }
    fn in_chain(&self, op: &OutPoint) -> Result<Option<u64>, String> {
        let v = self.call("gettxout", json!([op.txid.to_hex(), op.vout, false]))?;
        if v.is_null() {
            return Ok(None);
        }
        Ok(Some(v["value"].as_f64().map(|x| (x * 1e8).round() as u64).ok_or("no value")?))
    }
    fn place(&self, txid: &Hash256) -> Result<Place, String> {
        match self.call("getrawtransaction", json!([txid.to_hex()])) {
            Ok(v) if v["hex"].is_string() => Ok(if v["height"].is_u64() { Place::Block } else { Place::Waiting }),
            Ok(_) => Err("node: no transaction in the answer".into()),
            Err(NodeErr::Said(e)) if e.starts_with("No such mempool") => Ok(Place::Nowhere),
            Err(e) => Err(e.into()),
        }
    }
    fn send(&self, raw: &[u8]) -> Result<(), SendErr> {
        match self.call("sendrawtransaction", json!([hexs(raw)])) {
            Ok(_) => Ok(()),
            Err(NodeErr::Said(e) | NodeErr::Down(e)) => Err(SendErr::Refused(e)),
            Err(NodeErr::Silent(e)) => Err(SendErr::Unknown(e)),
        }
    }
}

fn one(desk: &Desk, s: UnixStream) {
    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    let mut line = String::new();
    if BufReader::new((&s).take(MAX_LINE)).read_line(&mut line).is_err() {
        return;
    }
    let a = serde_json::from_str(&line).map_or_else(|_| json!({"code": "refused", "error": "not JSON"}), |v| desk.answer(&v, now()));
    let _ = (&s).write_all(format!("{a}\n").as_bytes());
}

fn run(args: &[String]) -> Result<(), String> {
    let get = |k: &str| args.iter().position(|a| a == k).and_then(|i| args.get(i + 1)).cloned();
    let need = |k: &str| get(k).ok_or(format!("{k} is missing"));
    let read = |f: &str| std::fs::read_to_string(f).map_err(|e| format!("{f}: {e}"));
    if hexs(&sha256(pack::MINT.as_bytes())) != pack::MINT_SHA256 {
        return Err("the mint file in this program is not the approved one".into());
    }
    if let Some(f) = get("--new-key") {
        let (p, _) = chain(&need("--chain")?)?;
        let mut b = [0u8; 32];
        std::fs::File::open("/dev/urandom").and_then(|mut r| r.read_exact(&mut b)).map_err(|e| format!("/dev/urandom: {e}"))?;
        let key = SigningKey::from_slice(&b).map_err(|e| e.to_string())?;
        let mut o = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&f).map_err(|e| format!("{f}: {e}"))?;
        o.write_all(format!("{}\n", hexs(&b)).as_bytes()).and_then(|_| o.sync_all()).map_err(|e| format!("{f}: {e}"))?;
        println!("{}", chaind_core::addr::address_of(p, &pack::own_script(&key)).ok_or("no address")?.1);
        return Ok(());
    }
    let sf = need("--sale")?;
    let v: Value = serde_json::from_str(&read(&sf)?).map_err(|e| format!("{sf}: {e}"))?;
    let name = v["chain"].as_str().ok_or("sale: chain")?;
    let (p, rpc) = chain(name)?;
    let sale = Sale {
        chain: name.into(),
        parent: pack::Parent::new(v["parent"].as_str().ok_or("sale: parent")?)?,
        payout: v["payout"].as_str().and_then(|a| chaind_core::addr::script_of(p, a)).ok_or("sale: payout is no address of this chain")?,
        min_price: v["min_price"].as_u64().ok_or("sale: min_price")?,
        packs: v["packs"].as_u64().filter(|n| (1..=MOST).contains(n)).ok_or("sale: packs")?,
    };
    let kf = need("--key")?;
    // nothing of the file is ever in a message
    let key = unhex(read(&kf)?.trim()).and_then(|b| SigningKey::from_slice(&b).ok()).ok_or(format!("{kf}: no key"))?;
    let wf = need("--web-key")?;
    let web = unhex(read(&wf)?.trim()).ok_or(format!("{wf}: not hex"))?;
    let desk = Arc::new(Desk::new(p, sale, key, web, PathBuf::from(need("--state")?).join("state.json"), Box::new(Node(rpc)))?);
    let sock = need("--sock")?;
    let _ = std::fs::remove_file(&sock);
    let l = UnixListener::bind(&sock).map_err(|e| format!("{sock}: {e}"))?;
    // who may come in is the folder's business
    std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o666)).map_err(|e| e.to_string())?;
    eprintln!("packsign: {name}, socket {sock}");
    let d = desk.clone();
    std::thread::spawn(move || loop {
        d.tick(now());
        std::thread::sleep(Duration::from_secs(3));
    });
    for c in l.incoming() {
        match c {
            Ok(s) => one(&desk, s),
            Err(e) => eprintln!("packsign: accept: {e}"),
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("packsign: {e}");
        std::process::exit(1);
    }
}
