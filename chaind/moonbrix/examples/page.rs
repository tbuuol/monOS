//! A small chain of its own to try the wallet page's MoonBrix tabs in a browser, without coins and without a node:
//! the page's real files, the real bytes of every command, the real rules.
//!
//!   cargo run --release --example page -p chaind-moonbrix -- <admin/web/arcade> [port]
//!
//! GET  /              page.html; every other path is a file of the web directory, /content/<id> an inscription
//! POST /mb            {"method", "params"}: the read methods (mb_status with "tip")
//! POST /send          {"from", "payload" (hex), "pay": [{"to", "value"}]} -> {"txid"}: waits for the next block
//! The accounts are 01.., 02.., 03.. and 09.., the protocol owner (T.as(3)).
//! POST /block         {"n"}: n blocks, the first with everything that waits
//! Only 127.0.0.1, only for tests.

use arcade_chain::{Block, Format, Hash256, OutPoint, Tx, TxIn, TxOut};
use chaind_moonbrix::cmd::{id_of, Cmd};
use chaind_moonbrix::run::{step, Chain, Lookup};
use chaind_moonbrix::store::Store;
use chaind_moonbrix::wire::Addr;
use chaind_moonbrix::{extract, rpc, Net, BITCOIN_REGTEST};
use serde_json::{json, Value};
use std::io::{Read, Write};

/// The regtest, with a short "year" so that the end of the TLD prices can be tried
static NET: &Net = &Net { price_blocks: 48, ..BITCOIN_REGTEST };

#[derive(Default)]
struct Small {
    blocks: Vec<Block>,
    raw: Vec<Vec<u8>>,
    coins: Vec<Tx>,
    wait: Vec<Vec<u8>>,
    n: u32,
}

impl Lookup for Small {
    fn find(&self, txid: &Hash256) -> Result<Option<(u32, Tx)>, String> {
        Ok(self.coins.iter().find(|t| t.txid == *txid).map(|t| (1, t.clone())))
    }
}

impl Chain for Small {
    fn stopping(&self) -> bool { false }
    fn indexed(&self) -> u32 { self.raw.len() as u32 }
    fn block(&self, h: u32) -> Option<Vec<u8>> { self.raw.get(h as usize - 1).cloned() }
    fn id_at(&self, h: u32) -> Option<Hash256> { self.blocks.get(h as usize - 1).map(|b| b.id) }
    fn format(&self) -> &Format { &NET.params().format }
    fn say(&self, s: &str) { println!("{s}"); }
    fn wait(&self, _: std::time::Duration) {}
    fn status(&self, _: u32, _: Option<String>) {}
}

fn varint(b: &mut Vec<u8>, n: u64) {
    arcade_chain::encode::write_varint(b, n);
}

fn raw_tx(prev: Hash256, outs: &[(Vec<u8>, u64)], nonce: u32) -> Vec<u8> {
    let mut b = 1u32.to_le_bytes().to_vec();
    b.push(1);
    b.extend(prev.0);
    b.extend(if prev.0 == [0; 32] { u32::MAX } else { 0 }.to_le_bytes());
    b.push(0);
    b.extend([0xff; 4]);
    varint(&mut b, outs.len() as u64);
    for (s, v) in outs {
        b.extend(v.to_le_bytes());
        varint(&mut b, s.len() as u64);
        b.extend(s);
    }
    b.extend(nonce.to_le_bytes());
    b
}

fn script(addr: &str) -> Option<Vec<u8>> {
    // the test accounts: P2PKH addresses of the hashes 01.., 02.., ..
    (1..=9u8).map(|n| Addr::P2pkh([n; 20]).script()).find(|s| address(s) == addr)
}

fn address(s: &[u8]) -> String {
    chaind_core::addr::address_of(NET.params(), s).unwrap().1
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

impl Small {
    fn send(&mut self, from: &str, payload: &[u8], pay: &[(Vec<u8>, u64)]) -> Result<Hash256, String> {
        let who = script(from).ok_or("from: not a test account")?;
        let coin = self.coins.iter().find(|t| t.outputs[0].script_pubkey == who).ok_or("no coin")?.txid;
        let mut outs: Vec<(Vec<u8>, u64)> = extract::op_returns(payload, 15_000, 6).ok_or("too large")?.into_iter().map(|s| (s, 0)).collect();
        outs.extend(pay.iter().cloned());
        self.n += 1;
        let raw = raw_tx(coin, &outs, self.n);
        let id = Tx::parse_with(&raw, self.format()).map_err(|e| format!("{e:?}"))?.txid;
        self.wait.push(raw);
        Ok(id)
    }

    fn mine(&mut self, s: &Store) -> Result<(), String> {
        let txs = std::mem::take(&mut self.wait);
        let mut b = vec![0u8; 80];
        b[4..8].copy_from_slice(&(self.raw.len() as u32).to_le_bytes());
        varint(&mut b, 1 + txs.len() as u64);
        b.extend(raw_tx(Hash256([0; 32]), &[(vec![0x51], self.raw.len() as u64)], self.raw.len() as u32));
        b.extend(txs.concat());
        self.blocks.push(Block::parse_with(&b, self.format()).map_err(|e| format!("{e:?}"))?);
        self.raw.push(b);
        while step(s, NET, self)? {}
        Ok(())
    }
}

fn answer(c: &mut Small, s: &Store, path: &str, b: &Value) -> Result<Value, String> {
    match path {
        "/mb" => {
            let (m, p) = (b["method"].as_str().ok_or("method")?, b["params"].as_array().cloned().unwrap_or_default());
            let mut v = rpc::call(s, m, &p).ok_or("unknown method")??;
            if m == "mb_status" {
                v["tip"] = json!(c.raw.len());
            }
            Ok(v)
        }
        "/send" => {
            let pay: Vec<(Vec<u8>, u64)> = b["pay"].as_array().cloned().unwrap_or_default().iter()
                .map(|p| Some((script(p["to"].as_str()?)?, p["value"].as_u64()?))).collect::<Option<_>>().ok_or("pay")?;
            let id = c.send(b["from"].as_str().ok_or("from")?, &unhex(b["payload"].as_str().unwrap_or("")).ok_or("payload")?, &pay)?;
            Ok(json!({"txid": id.to_hex()}))
        }
        "/block" => {
            for _ in 0..b["n"].as_u64().unwrap_or(1) {
                c.mine(s)?;
            }
            Ok(json!({"height": c.raw.len()}))
        }
        _ => Err("unknown".into()),
    }
}

fn main() {
    let web = std::path::PathBuf::from(std::env::args().nth(1).expect("the web directory"));
    let port: u16 = std::env::args().nth(2).and_then(|p| p.parse().ok()).unwrap_or(4488);
    let dir = std::env::temp_dir().join(format!("mb-page-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(&dir).expect("store");
    let mut c = Small::default();
    for n in 1..=9u8 {
        c.coins.push(Tx { version: 1, time: None, lock_time: 0, txid: Hash256([n; 32]), raw: vec![], hogex: false,
            inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([0; 32]), vout: 0 }, script_sig: vec![], sequence: 0, witness: vec![] }],
            outputs: vec![TxOut { value: 1000, script_pubkey: Addr::P2pkh([n; 20]).script() }] });
    }
    let owner = address(&Addr::P2pkh([9; 20]).script());
    c.mine(&s).unwrap();
    for cmd in [Cmd::Activate { text: NET.activation_text(), genesis: id_of(&NET.params().genesis_hash()), fee_addr: owner.clone(), prices: vec![(1, 5000), (4, 2000)], mono: None, message: "".into() },
        Cmd::TldClaim { tld: "lwq".into(), mode: 1, message: "".into() }] {
        c.send(&owner, &cmd.encode(), &[(Addr::P2pkh([9; 20]).script(), 5000)]).unwrap();
        c.mine(&s).unwrap();
    }
    let accounts: Vec<String> = [1, 2, 3, 9u8].into_iter().map(|n| address(&Addr::P2pkh([n; 20]).script())).collect();
    println!("accounts {accounts:?}\nhttp://127.0.0.1:{port}/");
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).expect("port");
    for mut t in l.incoming().flatten() {
        let _ = t.set_read_timeout(Some(std::time::Duration::from_secs(5)));
        let (mut req, mut buf) = (Vec::new(), [0u8; 65536]);
        let (head, len) = loop {
            let Ok(k @ 1..) = t.read(&mut buf) else { break (0, 0) };
            req.extend(&buf[..k]);
            if let Some(i) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                let h = String::from_utf8_lossy(&req[..i]).to_lowercase();
                break (i + 4, h.lines().find_map(|l| l.strip_prefix("content-length:")?.trim().parse().ok()).unwrap_or(0usize));
            }
        };
        while head > 0 && req.len() < head + len {
            let Ok(k @ 1..) = t.read(&mut buf) else { break };
            req.extend(&buf[..k]);
        }
        let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
        let mut w = line.split(' ');
        let (method, url) = (w.next().unwrap_or(""), w.next().unwrap_or("/"));
        let path = url.split('?').next().unwrap_or("/");
        let (code, kind, body) = if method == "POST" {
            let b = serde_json::from_slice(&req[head..]).unwrap_or(Value::Null);
            match answer(&mut c, &s, path, &b) {
                Ok(v) => (200, "application/json".into(), json!({"result": v}).to_string().into_bytes()),
                Err(e) => (400, "application/json".into(), json!({"error": e}).to_string().into_bytes()),
            }
        } else if let Some(id) = path.strip_prefix("/content/") {
            match rpc::call(&s, "mb_inscription", &[json!(id)]) {
                Some(Ok(v)) if v.is_object() => (200, v["mime"].as_str().unwrap_or("").to_string(), unhex(v["content"].as_str().unwrap_or("")).unwrap_or_default()),
                _ => (404, "text/plain".into(), vec![]),
            }
        } else if path == "/" {
            (200, "text/html".into(), include_str!("page.html").replace("ACCOUNTS", &json!(accounts).to_string()).into_bytes())
        } else {
            let kind = match path.rsplit('.').next() { Some("js") => "text/javascript", Some("css") => "text/css", Some("wasm") => "application/wasm", _ => "application/octet-stream" };
            match (path.contains(".."), std::fs::read(web.join(path.trim_start_matches('/')))) {
                (false, Ok(b)) => (200, kind.into(), b),
                _ => (404, "text/plain".into(), vec![]),
            }
        };
        let _ = write!(t, "HTTP/1.1 {code} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n", body.len());
        let _ = t.write_all(&body);
    }
}
