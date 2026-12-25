//! MoonBrix Ende-zu-Ende auf einem privaten Bitcoin-Regtest (Plan 2026-12-18, S2).
//!
//!   cargo run --release --example regtest -p chaind-moonbrix -- <chaind-Programm> <leeres Arbeitsverzeichnis>
//!
//! Wie der Omni-Regtest ist das Werkzeug selbst die Kette: es baut Bloecke, signiert echte P2PKH-Transaktionen, baut
//! Taproot-Commit und -Reveal (Blatt `OP_FALSE OP_IF "MB" .. OP_ENDIF OP_TRUE`, Skriptpfad) und gibt alles ueber P2P an
//! ein echtes chaind (nur btcregtest, chain.conf `moonbrix=on`). Danach fragt es chaind ueber die mb_*-Methoden und
//! vergleicht mit den erwarteten Werten. Am Ende eine Reorg, die einen Token-Versand wieder verschwinden laesst.

use arcade_chain::hash::{hash160, merkle_root, sha256d};
use arcade_chain::p2p::{encode_message, read_message, version_payload};
use arcade_chain::params::BITCOIN_REGTEST;
use arcade_chain::{Hash256, Header};
use chaind_moonbrix::cmd::{id_hex, id_of, Cmd};
use chaind_moonbrix::extract::{envelope_script, op_returns};
use chaind_moonbrix::wire::Addr;
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use k256::elliptic_curve::ops::Reduce;
use k256::elliptic_curve::sec1::ToEncodedPoint;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const P: &arcade_chain::params::ChainParams = &BITCOIN_REGTEST;
const COIN: u64 = 100_000_000;
const FEE: u64 = 10_000;

// ------------------------------------------------------------------ Schluessel und Transaktionen

struct Key {
    sk: SigningKey,
    pubkey: Vec<u8>,
    hash: [u8; 20],
}

fn key(n: u8) -> Key {
    let sk = SigningKey::from_bytes(&[n; 32].into()).unwrap();
    let pubkey = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
    let hash = hash160(&pubkey);
    Key { sk, pubkey, hash }
}

fn p2pkh(h: &[u8; 20]) -> Vec<u8> {
    let mut s = vec![0x76, 0xa9, 20];
    s.extend(h);
    s.extend([0x88, 0xac]);
    s
}

fn addr(script: &[u8]) -> String {
    chaind_core::addr::address_of(P, script).unwrap().1
}

fn varint(v: &mut Vec<u8>, n: u64) {
    arcade_chain::encode::write_varint(v, n);
}

#[derive(Clone)]
struct Coin {
    txid: Hash256,
    vout: u32,
    value: u64,
    owner: usize,
}

/// `wit`: je Eingang der Zeugenstapel (leer: ohne Zeugen); einer nicht leer -> mit Segwit-Kennung
fn serialize_w(ins: &[(Hash256, u32, Vec<u8>)], outs: &[(u64, Vec<u8>)], wit: &[Vec<Vec<u8>>]) -> Vec<u8> {
    let segwit = wit.iter().any(|w| !w.is_empty());
    let mut v = 2i32.to_le_bytes().to_vec();
    if segwit {
        v.extend([0, 1]);
    }
    varint(&mut v, ins.len() as u64);
    for (txid, vout, script) in ins {
        v.extend(txid.0);
        v.extend(vout.to_le_bytes());
        varint(&mut v, script.len() as u64);
        v.extend(script);
        v.extend(0xffff_fffdu32.to_le_bytes());
    }
    varint(&mut v, outs.len() as u64);
    for (val, s) in outs {
        v.extend(val.to_le_bytes());
        varint(&mut v, s.len() as u64);
        v.extend(s);
    }
    if segwit {
        for w in wit {
            varint(&mut v, w.len() as u64);
            for item in w {
                varint(&mut v, item.len() as u64);
                v.extend(item);
            }
        }
    }
    v.extend(0u32.to_le_bytes());
    v
}

fn serialize(ins: &[(Hash256, u32, Vec<u8>)], outs: &[(u64, Vec<u8>)]) -> Vec<u8> {
    serialize_w(ins, outs, &[])
}

fn push(s: &mut Vec<u8>, d: &[u8]) {
    chaind_moonbrix::extract::push(s, d);
}

/// Eine Transaktion, die diese P2PKH-Muenzen mit SIGHASH_ALL signiert ausgibt
fn sign(keys: &[Key], ins: &[Coin], outs: &[(u64, Vec<u8>)]) -> (Hash256, Vec<u8>) {
    let mut sigs = Vec::new();
    for i in 0..ins.len() {
        let parts: Vec<(Hash256, u32, Vec<u8>)> = ins.iter().enumerate().map(|(j, c)| (c.txid, c.vout, if i == j { p2pkh(&keys[c.owner].hash) } else { vec![] })).collect();
        let mut m = serialize(&parts, outs);
        m.extend(1u32.to_le_bytes());
        let digest = sha256d(&m);
        let k = &keys[ins[i].owner];
        let sig: Signature = k.sk.sign_prehash(&digest.0).unwrap();
        let sig = sig.normalize_s().unwrap_or(sig);
        let mut der = sig.to_der().as_bytes().to_vec();
        der.push(1);
        let mut script = Vec::new();
        push(&mut script, &der);
        push(&mut script, &k.pubkey);
        sigs.push(script);
    }
    let parts: Vec<(Hash256, u32, Vec<u8>)> = ins.iter().zip(sigs).map(|(c, s)| (c.txid, c.vout, s)).collect();
    let raw = serialize(&parts, outs);
    (sha256d(&raw), raw)
}

// ------------------------------------------------------------------ Taproot (Skriptpfad ohne Signatur)

fn tagged(tag: &str, msg: &[u8]) -> [u8; 32] {
    let t = Sha256::digest(tag.as_bytes());
    let mut h = Sha256::new();
    h.update(t);
    h.update(t);
    h.update(msg);
    h.finalize().into()
}

/// (Ausgabeskript, Kontrollblock) fuer ein einziges Blatt `leaf` unter einem festen internen Schluessel
fn taproot(leaf: &[u8]) -> (Vec<u8>, Vec<u8>) {
    // interner Schluessel: x von 7*G mit geradem y (lift_x)
    let internal = key(7).sk.verifying_key().to_encoded_point(true);
    let px: [u8; 32] = internal.x().unwrap().as_slice().try_into().unwrap();
    let even = k256::PublicKey::from_sec1_bytes(&[&[2u8][..], &px].concat()).unwrap();
    let mut lm = vec![0xc0];
    varint(&mut lm, leaf.len() as u64);
    lm.extend(leaf);
    let leaf_hash = tagged("TapLeaf", &lm);
    let t = tagged("TapTweak", &[&px[..], &leaf_hash].concat());
    let ts = <k256::Scalar as Reduce<k256::U256>>::reduce_bytes(&t.into());
    let q = (even.to_projective() + k256::ProjectivePoint::GENERATOR * ts).to_affine();
    let qe = q.to_encoded_point(true);
    let qx: [u8; 32] = qe.x().unwrap().as_slice().try_into().unwrap();
    let parity = qe.as_bytes()[0] & 1;
    let mut out = vec![0x51, 0x20];
    out.extend(qx);
    let mut control = vec![0xc0 | parity];
    control.extend(px);
    (out, control)
}

// ------------------------------------------------------------------ Die Kette (das Werkzeug ist der Peer)

struct Node {
    active: Vec<(Hash256, Header)>,
    raw: HashMap<Hash256, Vec<u8>>,
}

impl Node {
    fn new() -> Node {
        let g = P.genesis_header().unwrap();
        Node { active: vec![(P.genesis_hash(), g)], raw: HashMap::new() }
    }

    fn height(&self) -> u32 {
        self.active.len() as u32 - 1
    }

    /// Einen Block auf die Spitze: Coinbase an `to` (mit Witness-Commitment, falls ein Segwit-Tx dabei ist), dann `txs`
    fn mine(&mut self, time: u32, to: &[u8; 20], txs: &[(Hash256, Hash256, Vec<u8>)], tag: u32) -> (Hash256, Coin) {
        let h = self.height() + 1;
        let mut cbs = vec![0x04];
        cbs.extend(h.to_le_bytes());
        cbs.push(0x04);
        cbs.extend(tag.to_le_bytes());
        let mut outs = vec![(50 * COIN, p2pkh(to))];
        let segwit = txs.iter().any(|(id, wid, _)| id != wid);
        if segwit {
            let mut wids = vec![Hash256::ZERO];
            wids.extend(txs.iter().map(|t| t.1));
            let root = merkle_root(&wids);
            let commit = sha256d(&[&root.0[..], &[0u8; 32]].concat());
            let mut s = vec![0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed];
            s.extend(commit.0);
            outs.push((0, s));
        }
        let wit = if segwit { vec![vec![vec![0u8; 32]]] } else { vec![] };
        let cb = serialize_w(&[(Hash256::ZERO, 0xffff_ffff, cbs.clone())], &outs, &wit);
        let cb_id = sha256d(&serialize(&[(Hash256::ZERO, 0xffff_ffff, cbs)], &outs));
        let mut ids = vec![cb_id];
        ids.extend(txs.iter().map(|t| t.0));
        let mut header = Header { version: 0x2000_0000, prev: self.active.last().unwrap().0, merkle_root: merkle_root(&ids), time, bits: 0x207f_ffff, nonce: 0 };
        let id = loop {
            let id = P.block_id(&header);
            if id.0[31] < 0x7f {
                break id;
            }
            header.nonce += 1;
        };
        let mut raw = header.encode().to_vec();
        varint(&mut raw, ids.len() as u64);
        raw.extend(&cb);
        for (_, _, t) in txs {
            raw.extend(t);
        }
        self.raw.insert(id, raw);
        self.active.push((id, header));
        (id, Coin { txid: cb_id, vout: 0, value: 50 * COIN, owner: usize::MAX })
    }

    fn fork_at(&mut self, height: u32) {
        self.active.truncate(height as usize + 1);
    }
}

fn serve(node: Arc<Mutex<Node>>, mut s: TcpStream) {
    let magic = P.magic;
    let send = |s: &mut TcpStream, cmd: &str, p: &[u8]| s.write_all(&encode_message(magic, cmd, p));
    loop {
        let Ok(m) = read_message(&mut s, magic) else { return };
        let r = match m.command.as_str() {
            "version" => {
                let h = node.lock().unwrap().height() as i32;
                send(&mut s, "version", &version_payload(P, None, h, false)).and_then(|_| send(&mut s, "verack", &[]))
            }
            "ping" => send(&mut s, "pong", &m.payload),
            "getheaders" => {
                let b = &m.payload;
                let mut r = arcade_chain::encode::Reader::new(&b[4..]);
                let n = r.varint().unwrap_or(0) as usize;
                let loc: Vec<Hash256> = (0..n).filter_map(|_| r.hash().ok()).collect();
                let node = node.lock().unwrap();
                let from = loc.iter().find_map(|l| node.active.iter().position(|(id, _)| id == l)).unwrap_or(0) + 1;
                let to = (from + 2000).min(node.active.len());
                let mut out = Vec::new();
                varint(&mut out, (to.saturating_sub(from)) as u64);
                for (_, h) in &node.active[from.min(to)..to] {
                    out.extend(h.encode());
                    out.push(0);
                }
                drop(node);
                send(&mut s, "headers", &out)
            }
            "getdata" => {
                let mut r = arcade_chain::encode::Reader::new(&m.payload);
                let n = r.varint().unwrap_or(0) as usize;
                let mut res = Ok(());
                for _ in 0..n {
                    let (Ok(kind), Ok(id)) = (r.u32(), r.hash()) else { break };
                    let raw = node.lock().unwrap().raw.get(&id).cloned();
                    res = match (kind & 0x3fff_ffff, raw) {
                        (2, Some(raw)) => send(&mut s, "block", &raw),
                        _ => {
                            let mut nf = vec![1u8];
                            nf.extend(kind.to_le_bytes());
                            nf.extend(id.0);
                            send(&mut s, "notfound", &nf)
                        }
                    };
                }
                res
            }
            _ => Ok(()),
        };
        if r.is_err() {
            return;
        }
    }
}

fn listen(node: Arc<Mutex<Node>>) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let n = node.clone();
            std::thread::spawn(move || serve(n, s));
        }
    });
    port
}

// ------------------------------------------------------------------ chaind fragen

fn b64(b: &[u8]) -> String {
    const A: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(A[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

fn rpc_raw(port: u16, cookie: &Path, method: &str, params: Value) -> Option<Value> {
    let auth = b64(std::fs::read_to_string(cookie).ok()?.trim().as_bytes());
    let body = json!({"method": method, "params": params, "id": 1}).to_string();
    let mut s = TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(10))).ok()?;
    write!(s, "POST / HTTP/1.1\r\nHost: x\r\nAuthorization: Basic {auth}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).ok()?;
    let mut out = String::new();
    s.read_to_string(&mut out).ok()?;
    serde_json::from_str(out.split("\r\n\r\n").nth(1)?).ok()
}

/// Warten, bis MoonBrix in chaind an `height` ist (und die Spitze `id` hat)
fn wait_mb(port: u16, cookie: &Path, height: u32, id: &Hash256) {
    let t = Instant::now();
    loop {
        let at = rpc_raw(port, cookie, "mb_status", json!([])).and_then(|v| v["result"]["height"].as_u64());
        let tip = rpc_raw(port, cookie, "getbestblockhash", json!([])).and_then(|v| v["result"].as_str().map(String::from));
        if at == Some(height as u64) && tip.as_deref() == Some(id.to_hex().as_str()) {
            return;
        }
        if t.elapsed() > Duration::from_secs(180) {
            panic!("MoonBrix kam nicht an Block {height} ({}): steht bei {at:?}, Spitze {tip:?}", id.to_hex());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

// ------------------------------------------------------------------ Der Ablauf

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (chaind, work) = (PathBuf::from(&a[1]), PathBuf::from(&a[2]));
    assert!(!work.exists() || std::fs::read_dir(&work).unwrap().next().is_none(), "das Arbeitsverzeichnis muss leer sein");
    // A Protokoll-Besitzer, F Gebuehrenadresse, B TLD-Besitzer, C und D andere, M Miner
    let keys: Vec<Key> = (1..=6).map(key).collect();
    let (ka, kf, kb, kc, kd, km) = (0usize, 1usize, 2usize, 3usize, 4usize, 5usize);
    let ad = |k: usize| addr(&p2pkh(&keys[k].hash));
    let node = Arc::new(Mutex::new(Node::new()));
    let (p1, p2) = (listen(node.clone()), listen(node.clone()));
    let rpc_port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as u32;
    let mut time = now - 4 * 3600;
    let mut next_time = || {
        time += 60;
        time
    };

    // 104 Bloecke: 1 an A, 2 an B, 3 an C, 4 an D, der Rest an M (Coinbase reift nach 100)
    let mut coins: Vec<Option<Coin>> = vec![None; 6];
    {
        let mut n = node.lock().unwrap();
        for h in 1..=104u32 {
            let owner = match h {
                1 => ka,
                2 => kb,
                3 => kc,
                4 => kd,
                _ => km,
            };
            let (_, mut c) = n.mine(next_time(), &keys[owner].hash, &[], h);
            if h <= 4 {
                c.owner = owner;
                coins[owner] = Some(c);
            }
        }
    }

    let data = work.join("data");
    std::fs::create_dir_all(data.join("btcregtest")).unwrap();
    std::fs::write(work.join("chains.list"), "btcregtest = btc\n").unwrap();
    let idx = work.join("idx");
    std::fs::write(
        data.join("btcregtest/chain.conf"),
        format!(
            "peers=127.0.0.1:{p1},127.0.0.1:{p2}\nrpc=127.0.0.1:{rpc_port}\ndir={}\nblocks_dir={}\nper_peer=2\nmax_peers=2\ndownloaders=1\nbatch=16\nrelay=0\nmoonbrix=on\n",
            idx.display(),
            work.join("blocks").display()
        ),
    )
    .unwrap();
    let log = std::fs::File::create(work.join("chaind.log")).unwrap();
    let mut child = std::process::Command::new(&chaind)
        .args(["--list", work.join("chains.list").to_str().unwrap(), "--data", data.to_str().unwrap(), "--ram-mb", "128"])
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let cookie = idx.join(".cookie");
    let rpc = |m: &str, p: Value| -> Value {
        let v = rpc_raw(rpc_port, &cookie, m, p.clone()).unwrap_or_else(|| panic!("{m} {p}: keine Antwort"));
        assert!(v["error"].is_null(), "{m} {p}: {}", v["error"]);
        v["result"].clone()
    };
    let mut checks = 0u32;
    let mut check = |what: &str, ok: bool, got: &Value| {
        checks += 1;
        if ok {
            println!("  ok  {what}");
        } else {
            panic!("FALSCH: {what}: {got}");
        }
    };

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let tip = node.lock().unwrap().active[104].0;
        wait_mb(rpc_port, &cookie, 104, &tip);
        println!("chaind: an Block 104, MoonBrix laeuft");

        let coins = std::cell::RefCell::new(coins);
        // das Ziel eines Befehls: die Adresse steht im Befehl (Nutzer 2026-12-25)
        let at = |k: usize| Addr::P2pkh(keys[k].hash);
        // eine Transaktion von `who` an sich selbst: OP_RETURN mit dem Befehl, Zahlungen, Wechselgeld
        let tx = |who: usize, cmd: &Cmd, pay: &[(usize, u64)]| -> (Hash256, Hash256, Vec<u8>) {
            let from = coins.borrow()[who].clone().unwrap();
            let mut outs: Vec<(u64, Vec<u8>)> = op_returns(&cmd.encode(), 80, 100).unwrap().into_iter().map(|s| (0, s)).collect();
            for (k, v) in pay {
                outs.push((*v, p2pkh(&keys[*k].hash)));
            }
            let spent: u64 = FEE + pay.iter().map(|p| p.1).sum::<u64>();
            let change = from.value - spent;
            outs.push((change, p2pkh(&keys[who].hash)));
            let (id, raw) = sign(&keys, &[from], &outs);
            coins.borrow_mut()[who] = Some(Coin { txid: id, vout: outs.len() as u32 - 1, value: change, owner: who });
            (id, id, raw)
        };
        let block = |txs: Vec<(Hash256, Hash256, Vec<u8>)>, tag: u32, t: u32| -> (u32, Hash256) {
            let (h, id) = {
                let mut n = node.lock().unwrap();
                let (id, _) = n.mine(t, &keys[km].hash, &txs, tag);
                (n.height(), id)
            };
            wait_mb(rpc_port, &cookie, h, &id);
            (h, id)
        };
        let events = |h: u32| rpc("mb_events", json!([h]));
        // [[ticker, balance], ..] of an address
        let held = |a: String| Value::Array(rpc("mb_balances", json!([a])).as_array().unwrap().iter().map(|b| json!([b["ticker"], b["balance"]])).collect());

        // 105: B schickt einen Befehl vor der Aktivierung (zaehlt nicht), dann aktiviert A; 106: C versucht es noch einmal
        let prices = vec![(1u8, 50_000u64), (4, 20_000)];
        let act = |fee: usize, text: &str| Cmd::Activate { text: text.into(), genesis: id_of(&P.genesis_hash()), fee_addr: ad(fee), prices: prices.clone(), mono: None, message: "Mono was here".into() };
        let early = tx(kb, &Cmd::TldClaim { tld: "early".into(), mode: 1, message: String::new() }, &[(kf, 50_000)]);
        let wrong = tx(kd, &act(kd, "MoonBrix on Bitcoin activated"), &[]);
        let a1 = tx(ka, &act(kf, "MoonBrix on Bitcoin Regtest activated"), &[]);
        let (h, _) = block(vec![early, wrong, a1.clone()], 105, next_time());
        let st = rpc("mb_status", json!([]));
        check("Aktivierung durch A", st["activation"]["owner"] == ad(ka) && st["activation"]["txid"] == a1.0.to_hex(), &st);
        let ev = events(h);
        check("vorher nichts gespeichert, falscher Text abgelehnt", ev.as_array().unwrap().len() == 2 && ev[0]["why"] == "not this chain's activation text" && ev[1]["ok"] == true && rpc("mb_tld", json!(["early"])).is_null(), &ev);
        let a2 = tx(kc, &act(kc, "MoonBrix on Bitcoin Regtest activated"), &[]);
        let (h, _) = block(vec![a2], 106, next_time());
        let ev = events(h);
        check("zweite Aktivierung abgelehnt", ev[0]["ok"] == false && rpc("mb_status", json!([]))["activation"]["owner"] == ad(ka), &ev);

        // 107: B kauft "moon" (Schwarzliste), C will "moon" auch, B "x" ohne Gebuehr
        let t1 = tx(kb, &Cmd::TldClaim { tld: "Moon".into(), mode: 1, message: "first".into() }, &[(kf, 20_000)]);
        let t2 = tx(kc, &Cmd::TldClaim { tld: "moon".into(), mode: 0, message: String::new() }, &[(kf, 20_000)]);
        let t3 = tx(kb, &Cmd::TldClaim { tld: "x".into(), mode: 0, message: String::new() }, &[(kf, 20_000)]);
        let (h, _) = block(vec![t1, t2, t3], 107, next_time());
        let ev = events(h);
        check("TLD moon an B, doppelt und zu billig abgelehnt", ev[0]["ok"] == true && ev[1]["why"] == "TLD is taken" && ev[2]["why"] == "fee not paid" && rpc("mb_tld", json!(["moon"]))["owner"] == ad(kb), &ev);

        // 108: C nimmt 1.2.3.4, dann noch 1.2.3.5 (Grenze 1); B nimmt 10.0.0.1 und 10.0.0.2 (eigene TLD); 0.0.0.0 geht nie
        let ip = |tld: &str, ip: [u8; 4]| Cmd::IpClaim { tld: tld.into(), ip };
        let txs = vec![
            tx(kc, &ip("moon", [1, 2, 3, 4]), &[]),
            tx(kb, &ip("moon", [10, 0, 0, 1]), &[]),
        ];
        block(txs, 108, next_time());
        let txs = vec![
            tx(kc, &ip("moon", [1, 2, 3, 5]), &[]),
            tx(kb, &ip("moon", [10, 0, 0, 2]), &[]),
            tx(kb, &ip("moon", [0, 0, 0, 0]), &[]),
        ];
        let (h, _) = block(txs, 109, next_time());
        let ev = events(h);
        check("IP-Grenze fuer Fremde, eigene TLD frei, 0.0.0.0 gesperrt", ev[0]["why"] == "the TLD's IP limit for this address is reached" && ev[1]["ok"] == true && ev[2]["ok"] == false, &ev);

        // 110: B nennt 10.0.0.1 "home", C will "home" auch; B gibt 10.0.0.2 an D; B setzt D auf die Schwarzliste
        let txs = vec![
            tx(kb, &Cmd::IpName { tld: "moon".into(), ip: [10, 0, 0, 1], name: "Home".into() }, &[]),
            tx(kc, &Cmd::IpName { tld: "moon".into(), ip: [1, 2, 3, 4], name: "home".into() }, &[]),
            tx(kb, &Cmd::IpGive { tld: "moon".into(), ip: [10, 0, 0, 2], to: at(kd) }, &[]),
        ];
        let (h, _) = block(txs, 110, next_time());
        let ev = events(h);
        let home = rpc("mb_ip", json!(["moon", "home"]));
        check("IP-Name home -> 10.0.0.1, doppelt abgelehnt", home["ip"] == "10.0.0.1" && ev[1]["why"] == "the name is taken in this TLD", &home);
        let d = rpc("mb_owner", json!([ad(kd)]));
        // Besitz zaehlt ab der Weitergabe (Block 110), nicht ab dem Claim (109); gezeigt wird die am laengsten gehaltene IP
        check("10.0.0.2 gehoert jetzt D, seit 110, gezeigt als 10.0.0.2.moon",
            d["ips"].as_array().map(Vec::len) == Some(1) && d["ips"][0]["ip"] == "10.0.0.2" && d["ips"][0]["since"][0] == 110 && d["shown"] == "10.0.0.2.moon", &d);
        let b = rpc("mb_owner", json!([ad(kb)]));
        check("B zeigt home.moon (10.0.0.1 seit 108)", b["shown"] == "home.moon" && b["ips"][0]["since"][0] == 108, &b);
        let txs = vec![tx(kb, &Cmd::ListAdd { tld: "moon".into(), to: at(kd) }, &[])];
        block(txs, 111, next_time());
        let txs = vec![tx(kd, &ip("moon", [5, 5, 5, 5]), &[])];
        let (h, _) = block(txs, 112, next_time());
        let ev = events(h);
        check("D auf der Schwarzliste darf nicht", ev[0]["why"] == "the TLD's list does not allow this address", &ev);

        // 113/114: Taproot: B schreibt eine Inschrift (1500 Bytes) in Commit + Reveal; im Reveal steht dazu ein
        // OP_RETURN-Befehl, der wegen Taproot-Vorrang nicht zaehlt
        let content: Vec<u8> = (0..1500u32).map(|i| (i % 251) as u8).collect();
        let ins = Cmd::Inscribe { mime: "application/octet-stream".into(), name: "blob.bin".into(), data: content.clone() };
        let leaf = envelope_script(None, &ins.encode());
        let (tr_out, control) = taproot(&leaf);
        let from = coins.borrow()[kb].clone().unwrap();
        let commit_val = 100_000u64;
        let change = from.value - commit_val - FEE;
        let (commit_id, commit_raw) = sign(&keys, &[from], &[(commit_val, tr_out), (change, p2pkh(&keys[kb].hash))]);
        coins.borrow_mut()[kb] = Some(Coin { txid: commit_id, vout: 1, value: change, owner: kb });
        block(vec![(commit_id, commit_id, commit_raw)], 113, next_time());
        let decoy = op_returns(&Cmd::TldClaim { tld: "decoy".into(), mode: 0, message: String::new() }.encode(), 80, 1).unwrap().remove(0);
        let reveal_outs = vec![(0u64, decoy), (commit_val - FEE, p2pkh(&keys[kb].hash))];
        let ins_no_wit = [(commit_id, 0u32, vec![])];
        let reveal_id = sha256d(&serialize(&ins_no_wit, &reveal_outs));
        let reveal_raw = serialize_w(&ins_no_wit, &reveal_outs, &[vec![leaf.clone(), control]]);
        let reveal_wid = sha256d(&reveal_raw);
        let (h, _) = block(vec![(reveal_id, reveal_wid, reveal_raw)], 114, next_time());
        let ev = events(h);
        let insc = rpc("mb_inscription", json!([reveal_id.to_hex()]));
        check("Taproot-Inschrift von B (Absender aus dem Commit), Inhalt stimmt", ev[0]["ok"] == true && insc["sender"] == ad(kb) && insc["content"] == json!(chaind_moonbrix::rules::hex(&content)), &ev);
        check("Taproot hat Vorrang vor dem OP_RETURN", rpc("mb_tld", json!(["decoy"])).is_null(), &insc);

        // 115-117: grosse Datei: drei Teile, eine Liste (hinten), der Kopf zuletzt
        let parts: Vec<Vec<u8>> = (0..3u8).map(|i| vec![i + 1; 60]).collect();
        let pt: Vec<_> = parts.iter().map(|d| tx(kb, &Cmd::Part { data: d.clone() }, &[])).collect();
        let pid: Vec<[u8; 32]> = pt.iter().map(|t| id_of(&t.0)).collect();
        block(pt, 115, next_time());
        let list = tx(kb, &Cmd::Meta { next: [0; 32], parts: vec![pid[2]], head: None }, &[]);
        let list_id = id_of(&list.0);
        block(vec![list], 116, next_time());
        let sha: [u8; 32] = Sha256::digest(parts.concat()).into();
        let head = tx(kb, &Cmd::Meta { next: list_id, parts: vec![pid[0], pid[1]], head: Some(("text/plain".into(), "big.txt".into(), sha)) }, &[]);
        let bad = tx(kc, &Cmd::Meta { next: list_id, parts: vec![pid[0]], head: Some(("text/plain".into(), "steal.txt".into(), sha)) }, &[]);
        let head_id = head.0;
        let (h, _) = block(vec![head, bad], 117, next_time());
        let ev = events(h);
        let big = rpc("mb_inscription", json!([head_id.to_hex()]));
        check("grosse Datei zusammengesetzt, SHA-256 geprueft", big["size"] == 180 && big["content"] == json!(chaind_moonbrix::rules::hex(&parts.concat())), &big);
        check("fremde Teile abgelehnt", ev[1]["why"] == "a part is from another sender", &ev);

        // 118: Ordner und Dateien bei B: site/, site/index.html -> Taproot-Inschrift, site/big.txt -> grosse Datei
        let f = |path: &str, id: Option<Hash256>| match id {
            Some(i) => Cmd::File { tld: "moon".into(), ip: [10, 0, 0, 1], path: path.into(), id: id_of(&i) },
            None => Cmd::Folder { tld: "moon".into(), ip: [10, 0, 0, 1], path: path.into() },
        };
        let txs = vec![tx(kb, &f("site", None), &[])];
        block(txs, 118, next_time());
        let txs = vec![tx(kb, &f("site/index.html", Some(reveal_id)), &[]), tx(kb, &f("nope/x", Some(head_id)), &[])];
        let (h, _) = block(txs, 119, next_time());
        let txs = vec![tx(kb, &f("site/big.txt", Some(head_id)), &[])];
        block(txs, 120, next_time());
        let files = rpc("mb_files", json!(["moon", "home"]));
        check("Ordner und Dateien", files.as_array().unwrap().len() == 3 && events(h)[1]["why"] == "the folder does not exist", &files);

        // 121: Property MBX (fest, 1000), B schickt C 100; C will minten
        let txs = vec![tx(kb, &Cmd::PropCreate { tld: "moon".into(), ip: [10, 0, 0, 1], kind: 0, name: "MoonBrix".into(), ticker: "mbx".into(), supply: Some(1000) }, &[])];
        block(txs, 121, next_time());
        let txs = vec![tx(kb, &Cmd::TokenSend { ticker: "MBX".into(), amount: 100, to: at(kc) }, &[]), tx(kc, &Cmd::Mint { ticker: "MBX".into(), amount: 5 }, &[])];
        let (h, _) = block(txs, 122, next_time());
        let bc = held(ad(kc));
        check("Token: 100 MBX bei C, Minten abgelehnt", bc == json!([["MBX", 100]]) && events(h)[1]["ok"] == false, &bc);

        // 1221: das Ziel steht nur im Befehl: ein Ausgang an A aendert nichts (C bekommt), an sich selbst wird abgelehnt;
        // eine Taproot-Adresse als Ziel geht
        let tr = Addr::P2tr([7; 32]);
        let txs = vec![
            tx(kb, &Cmd::TokenSend { ticker: "MBX".into(), amount: 5, to: at(kc) }, &[(ka, 546)]),
            tx(kb, &Cmd::TokenSend { ticker: "MBX".into(), amount: 5, to: at(kb) }, &[(kc, 546)]),
            tx(kc, &Cmd::TokenSend { ticker: "MBX".into(), amount: 3, to: tr.clone() }, &[]),
            tx(kc, &Cmd::TokenSend { ticker: "MBX".into(), amount: 2, to: at(kb) }, &[]),
        ];
        let (h, _) = block(txs, 1221, next_time());
        let ev = events(h);
        check("Ziel nur aus dem Befehl", ev[0]["ok"] == true && ev[1]["why"] == "the target is the sender" && ev[2]["ok"] == true && ev[3]["ok"] == true
            && held(ad(ka)) == json!([]) && held(ad(kc)) == json!([["MBX", 100]]) && held(addr(&tr.script())) == json!([["MBX", 3]]), &ev);

        // 123: Nachricht von C an home.moon; der Schluessel dafuer ist der, den B zuletzt gezeigt hat
        let txs = vec![tx(kc, &Cmd::Message { tld: "moon".into(), ip: [10, 0, 0, 1], cipher: vec![0xab; 80] }, &[])];
        block(txs, 123, next_time());
        let msgs = rpc("mb_messages", json!(["moon", "home"]));
        let mk = rpc("mb_msgkey", json!(["moon", "home"]));
        check("Nachricht abgelegt, Schluessel = gezeigter von B", msgs.as_array().unwrap().len() == 1 && mk["key"] == json!(chaind_moonbrix::rules::hex(&keys[kb].pubkey)) && mk["from"] == "shown", &mk);

        // 124: Wallet-Beweis von B fuer seine Regtest-Adresse; dann einer mit falscher Signatur
        let msg = chaind_moonbrix::rules::proof_message(&ad(kb), "btcregtest", &ad(kb));
        let dig = chaind_moonbrix::rules::proof_digest(&msg);
        let (sig, rid): (Signature, k256::ecdsa::RecoveryId) = keys[kb].sk.sign_prehash_recoverable(&dig).unwrap();
        let mut s65 = [0u8; 65];
        s65[0] = 31 + rid.to_byte();
        s65[1..].copy_from_slice(&sig.to_bytes());
        let mut bad65 = s65;
        bad65[10] ^= 1;
        let txs = vec![tx(kb, &Cmd::Wallets { set: 1, proofs: vec![("btcregtest".into(), ad(kb), s65)] }, &[])];
        block(txs, 124, next_time());
        let txs = vec![tx(kb, &Cmd::Wallets { set: 2, proofs: vec![("btcregtest".into(), ad(kb), bad65)] }, &[])];
        let (h, _) = block(txs, 125, next_time());
        let w = rpc("mb_wallets", json!([ad(kb)]));
        check("Wallet-Beweis gilt, falscher abgelehnt", w["set"] == 1 && events(h)[0]["why"] == "wallet proof 1 does not hold", &w);

        // 126: Swap: B bietet an, A (ohne IP) darf nicht, C nimmt
        let k33: [u8; 33] = keys[kb].pubkey.clone().try_into().unwrap();
        let offer = tx(kb, &Cmd::SwapOffer { x: 2, n: 1000, y: 5, m: 2000, dmin: 4, key: k33, exp: 200 }, &[]);
        let a_offer = tx(ka, &Cmd::SwapOffer { x: 2, n: 1, y: 5, m: 1, dmin: 4, key: k33, exp: 200 }, &[]);
        let offer_id = id_of(&offer.0);
        let (h, _) = block(vec![offer, a_offer], 126, next_time());
        check("Angebot nur mit IP", events(h)[1]["why"] == "a swap offer needs an IP", &events(h));
        let kc33: [u8; 33] = keys[kc].pubkey.clone().try_into().unwrap();
        let txs = vec![tx(kc, &Cmd::SwapTake { offer: offer_id, h: [9; 32], d: 6, key: kc33, lock: [8; 32], vout: 0, t: now as u64 }, &[])];
        block(txs, 127, next_time());
        let sw = rpc("mb_swaps", json!([]));
        check("Swap angenommen", sw[0]["state"] == "taken" && sw[0]["id"] == id_hex(&offer_id), &sw);

        // 1271-1274: Apps (27) und Properties gehoeren der IP (Nutzer 2026-12-19)
        let app = |name: &str, version: &str, play: Hash256, cover: [u8; 32]| Cmd::App {
            tld: "moon".into(), ip: [10, 0, 0, 1], name: name.into(), about: "ein Spiel".into(), version: version.into(), genre: "arcade".into(),
            players: "1".into(), play: id_of(&play), cover, icon: [0; 32], rights: 1 | 2,
        };
        let txs = vec![
            tx(kb, &app("Moon Run", "1.0", reveal_id, id_of(&head_id)), &[]),
            tx(kb, &app("Moon Run", "1.0", reveal_id, [0; 32]), &[]),
            tx(ka, &app("Fremd", "1.0", reveal_id, [0; 32]), &[]),
            tx(kb, &Cmd::PropCreate { tld: "moon".into(), ip: [10, 0, 0, 1], kind: 1, name: "Mono".into(), ticker: "mono".into(), supply: None }, &[]),
        ];
        let (h, _) = block(txs, 1271, next_time());
        let ev = events(h);
        check("App: Cover muss ein Bild sein, nur der IP-Besitzer", ev[0]["why"] == "the cover is not an image" && ev[1]["ok"] == true && ev[2]["why"] == "the sender does not own the IP", &ev);
        let txs = vec![tx(kb, &app("moon run", "1.1", reveal_id, [0; 32]), &[]), tx(kb, &Cmd::Mint { ticker: "MONO".into(), amount: 7 }, &[])];
        block(txs, 1272, next_time());
        let apps = rpc("mb_apps", json!(["moon", "home"]));
        check("neue Version ersetzt die alte ganz", apps.as_array().map(Vec::len) == Some(1) && apps[0]["version"] == "1.1" && apps[0]["rights"] == json!(["wallet", "multiplayer"]) && apps[0]["owner"] == ad(kb), &apps);
        // B gibt 10.0.0.1 an C: Property und App gehen mit
        let txs = vec![tx(kb, &Cmd::IpGive { tld: "moon".into(), ip: [10, 0, 0, 1], to: at(kc) }, &[])];
        block(txs, 1273, next_time());
        let txs = vec![
            tx(kb, &Cmd::Mint { ticker: "MONO".into(), amount: 1 }, &[]),
            tx(kc, &Cmd::Mint { ticker: "MONO".into(), amount: 3 }, &[]),
            tx(kc, &app("Moon Run", "2.0", reveal_id, [0; 32]), &[]),
        ];
        let (h, _) = block(txs, 1274, next_time());
        let ev = events(h);
        let mono = rpc("mb_property", json!(["MONO"]));
        let ipv = rpc("mb_ip", json!(["moon", "10.0.0.1"]));
        check("nach der Weitergabe mintet C, nicht mehr B; Spielseite muss von C sein",
            ev[0]["why"] == "only the owner of the property's IP mints" && ev[1]["ok"] == true && ev[2]["why"] == "the play page is another sender's inscription"
            && mono["owner"] == ad(kc) && mono["creator"] == ad(kb) && mono["total"] == "10", &ev);
        check("die IP zeigt ihre Properties und Apps", ipv["properties"] == json!(["MBX", "MONO"]) && ipv["apps"] == json!(["moon run"]) && rpc("mb_apps", json!([]))[0]["owner"] == ad(kc), &ipv);

        // 1281-1284: Ordner verschieben und loeschen, NFT minten, anbieten, annehmen, bezahlen (Plan 2026-12-25)
        let ip = [10, 0, 0, 1];
        let txs = vec![tx(kc, &Cmd::Move { tld: "moon".into(), ip, path: "site".into(), to: "web".into() }, &[]),
            tx(kc, &Cmd::PropCreate { tld: "moon".into(), ip, kind: 4, name: "Art".into(), ticker: "ART".into(), supply: None }, &[])];
        block(txs, 1281, next_time());
        let files = rpc("mb_files", json!(["moon", "home"]));
        check("Ordner samt Inhalt verschoben", files.as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect::<Vec<_>>() == ["web", "web/big.txt", "web/index.html"], &files);
        let mint = |g: &str| Cmd::NftMint { ticker: "ART".into(), grant: g.into() };
        block(vec![tx(kc, &mint("eins"), &[]), tx(kc, &mint(""), &[]), tx(kc, &Cmd::FolderDelete { tld: "moon".into(), ip, path: "web".into() }, &[])], 1282, next_time());
        let offer = tx(kc, &Cmd::Sell { replaces: [0; 32], ticker: "ART".into(), what: chaind_moonbrix::cmd::What::Nfts(1, 2), price: 30_000, window: 5 }, &[]);
        let oid = id_of(&offer.0);
        block(vec![offer], 1283, next_time());
        let take = tx(kb, &Cmd::Accept { offer: oid, amount: 2 }, &[]);
        let aid = id_of(&take.0);
        let (h, _) = block(vec![take], 1284, next_time());
        let t = rpc("mb_trades", json!([ad(kb)]));
        check("Ordner geloescht, NFT-Range reserviert", rpc("mb_files", json!(["moon", "home"])) == json!([]) && events(h)[0]["ok"] == true && t["buys"][0]["price"] == "30000" && t["buys"][0]["until"] == h + 5, &t);
        // zu wenig bezahlt: nichts passiert; dann der volle Preis
        let (h, _) = block(vec![tx(kb, &Cmd::Pay { accept: aid }, &[(kc, 29_999)]), tx(kb, &Cmd::Pay { accept: aid }, &[(kc, 30_000)])], 1285, next_time());
        let (ev, n) = (events(h), rpc("mb_nft", json!(["ART", 1])));
        check("bezahlt: ganz oder gar nicht, die NFTs gehoeren B", ev[0]["ok"] == false && ev[1]["ok"] == true && n["holder"] == ad(kb) && n["data"]["grant"] == "eins"
            && rpc("mb_nfts", json!([ad(kb), null, null, 10])).as_array().unwrap().len() == 1, &ev);

        // 128: Reorg: B schickt D 50 MBX, der Block verschwindet (zwei andere an seiner Stelle)
        let fork = node.lock().unwrap().height();
        let snapshot = coins.borrow().clone();
        let txs = vec![tx(kb, &Cmd::TokenSend { ticker: "MBX".into(), amount: 50, to: at(kd) }, &[])];
        block(txs, 128, next_time());
        check("vor der Reorg: D hat 50", held(ad(kd)) == json!([["MBX", 50]]), &Value::Null);
        *coins.borrow_mut() = snapshot;
        node.lock().unwrap().fork_at(fork);
        let t = next_time();
        {
            let mut n = node.lock().unwrap();
            n.mine(t, &keys[km].hash, &[], 9128);
        }
        let (_, _) = block(vec![], 9129, next_time() + 1);
        let bd = held(ad(kd));
        let bb = held(ad(kb));
        check("nach der Reorg: D hat nichts, B wieder 897 MBX (und seine 7 MONO)", bd == json!([]) && bb == json!([["ART", 2], ["MBX", 897], ["MONO", 7]]), &bb);
    }));
    let _ = child.kill();
    let _ = child.wait();
    match result {
        Ok(()) => println!("ALLES GUT: {checks} Pruefungen"),
        Err(_) => {
            println!("Log: {}", work.join("chaind.log").display());
            std::process::exit(1);
        }
    }
}
