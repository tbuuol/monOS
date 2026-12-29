//! A whole Kotia node (engine, core and module, as chaind runs them) and one peer, both on this machine, with the
//! chain's first 25 blocks (mined up to 22, then staked). The node has 22 of them and gets the others from the peer; it
//! checks every one of them as it checks each block above Live.

use arcade_chain::p2p::{encode_message, node_nonce, read_message, version_payload_with};
use arcade_chain::params::{ChainParams, KOTIA_MAIN};
use arcade_chain::{Block, Hash256, Tx};
use chaind_core::engine::Engine;
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const P: &ChainParams = &KOTIA_MAIN;
/// blocks the node starts with
const HAS: usize = 22;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// Blocks 1 to 25
fn blocks() -> Vec<Block> {
    let bytes = |l: &str| (0..l.len()).step_by(2).map(|i| u8::from_str_radix(&l[i..i + 2], 16).unwrap()).collect::<Vec<u8>>();
    include_str!("../testdata/blocks-1-to-25.hex").lines().map(|l| Block::parse_with(&bytes(l), &P.format).unwrap()).collect()
}

/// The peer: gives the headers and the blocks it is asked for; a block that has another copy in `first` comes as that
/// copy the first time.
struct Peer {
    blocks: Vec<Block>,
    first: Mutex<HashMap<Hash256, Vec<u8>>>,
}

impl Peer {
    fn talk(&self, mut s: TcpStream) -> arcade_chain::p2p::Result<()> {
        let ids = |p: &[u8], at: usize, step: usize| p[at..].chunks_exact(step).map(|c| Hash256(c[step - 32..].try_into().unwrap())).collect::<Vec<_>>();
        loop {
            let m = read_message(&mut s, P.magic)?;
            let mut say = |cmd: &str, payload: &[u8]| s.write_all(&encode_message(P.magic, cmd, payload));
            match m.command.as_str() {
                "version" => {
                    let mut v = version_payload_with(P, None, self.blocks.len() as i32, true, 1);
                    v[72..80].copy_from_slice(&(node_nonce() ^ 1).to_le_bytes()); // another node than the one it talks to
                    say("version", &v)?;
                    say("verack", &[])?;
                }
                "ping" => say("pong", &m.payload)?,
                "getheaders" => {
                    // version, count, the ids the node has (newest first), stop
                    let known = ids(&m.payload, 5, 32);
                    let from = self.blocks.iter().rposition(|b| known.contains(&b.id)).map_or(0, |i| i + 1);
                    let mut p = vec![(self.blocks.len() - from) as u8];
                    for b in &self.blocks[from..] {
                        p.extend(b.header.encode());
                        p.extend([0, 0]);
                    }
                    say("headers", &p)?;
                }
                "getdata" => {
                    for id in ids(&m.payload, 1, 36) {
                        let Some(b) = self.blocks.iter().find(|b| b.id == id) else { continue };
                        let other = self.first.lock().unwrap().remove(&id);
                        say("block", &other.unwrap_or_else(|| b.encode()))?;
                    }
                }
                _ => {}
            }
        }
    }
}

struct Node {
    dir: std::path::PathBuf,
    rpc: u16,
    stop: Arc<AtomicBool>,
    run: Option<JoinHandle<()>>,
}

impl Node {
    /// A node that is Live at block 22, with this peer only.
    fn start(name: &str, peer: Peer) -> Node {
        let dir = std::env::temp_dir().join(format!("chaind-kot-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let base = dir.join("data/kotia");
        std::fs::create_dir_all(base.join("data")).unwrap();
        {
            let store = chaind_core::store::ChainStore::open(&base.join("data")).unwrap();
            store.put_header(0, &P.genesis_hash(), &P.genesis_header().unwrap()).unwrap();
            for (i, b) in peer.blocks[..HAS].iter().enumerate() {
                store.put_header(i as u32 + 1, &b.id, &b.header).unwrap();
                store.put_block(i as u32 + 1, &b.encode()).unwrap();
            }
            store.write_state(HAS as u32, HAS as u32, true, 0).unwrap();
        }
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let rpc = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        std::fs::write(base.join("chain.conf"), format!("peers={}\nper_peer=16\nrpc_share=127.0.0.1:{rpc}\n", l.local_addr().unwrap())).unwrap();
        let peer = Arc::new(peer);
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let peer = peer.clone();
                std::thread::spawn(move || peer.talk(s));
            }
        });
        let list = dir.join("chains.list");
        std::fs::write(&list, "kotia = kot\n").unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let (s, data) = (stop.clone(), dir.join("data"));
        let run = std::thread::spawn(move || Engine::new(vec![Box::new(chaind_kot::Kot)], list, data, 64 << 20).run(&s));
        Node { dir, rpc, stop, run: Some(run) }
    }

    /// What the node answers: its result, or its error's message.
    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let body = json!({"id": 1, "method": method, "params": params}).to_string();
        let mut s = TcpStream::connect(("127.0.0.1", self.rpc)).map_err(|e| e.to_string())?;
        write!(s, "POST / HTTP/1.0\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len()).map_err(|e| e.to_string())?;
        let mut a = String::new();
        s.read_to_string(&mut a).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(a.split_once("\r\n\r\n").ok_or("no answer")?.1).map_err(|e| e.to_string())?;
        match v["error"]["message"].as_str() {
            Some(e) => Err(e.to_string()),
            None => Ok(v["result"].clone()),
        }
    }

    /// The coins of an address, waited for until the node has checked and indexed block `height`.
    fn coins_at(&self, address: &str, height: usize) -> Vec<Value> {
        let t = Instant::now();
        loop {
            match self.ask("getaddresscoins", json!([address])) {
                Ok(v) if v["height"] == json!(height) => return v["coins"].as_array().unwrap().clone(),
                last => assert!(t.elapsed() < Duration::from_secs(60), "not at block {height} within a minute: {last:?}"),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Node {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.run.take().unwrap().join();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// The first miner's address and the output script of block 1.
fn miner(blocks: &[Block]) -> (String, Vec<u8>) {
    let script = blocks[0].txs[0].outputs[0].script_pubkey.clone();
    (chaind_core::addr::address_of(P, &script).unwrap().1, script)
}

#[test]
fn a_block_is_taken_as_its_staker_signed_it() {
    let blocks = blocks();
    let copy = |i: usize, sig: Vec<u8>, extra: Vec<u8>| (blocks[i].id, Block { sig: Some(sig), extra, ..blocks[i].clone() }.encode());
    let sig = |i: usize| blocks[i].sig.clone().unwrap();
    let theirs: Signature = SigningKey::from_slice(&[0x22; 32]).unwrap().sign_prehash(&blocks[22].id.0).unwrap();
    let s = Signature::from_der(&sig(23)).unwrap();
    let other_s = Signature::from_scalars(s.r().to_bytes(), (-*s.s()).to_bytes()).unwrap();
    let first = HashMap::from([
        copy(22, theirs.to_der().as_bytes().to_vec(), vec![]),
        copy(23, other_s.to_der().as_bytes().to_vec(), vec![]),
        copy(24, sig(24), vec![0]),
    ]);
    let node = Node::start("arrival", Peer { blocks: blocks.clone(), first: Mutex::new(first) });
    node.coins_at(&miner(&blocks).0, 25);
    for b in &blocks[HAS..] {
        assert!(b.is_proof_of_stake());
        assert_eq!(node.ask("getblock", json!([b.id.to_hex(), 0])).unwrap(), json!(hex(&b.encode())));
    }
}

#[test]
fn a_payment_without_its_owners_signature_is_not_taken_and_not_shown() {
    let blocks = blocks();
    let (address, script) = miner(&blocks);
    let node = Node::start("payment", Peer { blocks: blocks.clone(), first: Mutex::default() });
    let coins = node.coins_at(&address, 25);
    let coin = coins.iter().find(|c| c["confirmations"].as_u64().unwrap() > 20).expect("a coin that may be spent");
    // all of it to another address, signed with a key that is not its owner's, or not at all
    let to = chaind_core::addr::address_of(P, &[&[0x76, 0xa9, 20][..], &[7; 20], &[0x88, 0xac]].concat()).unwrap().1;
    let pay = |script_sig: &[u8]| {
        let mut v = 1i32.to_le_bytes().to_vec();
        v.extend(blocks[24].header.time.to_le_bytes());
        v.push(1);
        v.extend(Hash256::from_hex(coin["txid"].as_str().unwrap()).unwrap().0);
        v.extend((coin["vout"].as_u64().unwrap() as u32).to_le_bytes());
        v.push(script_sig.len() as u8);
        v.extend(script_sig);
        v.extend(u32::MAX.to_le_bytes());
        v.push(1);
        v.extend((coin["sats"].as_u64().unwrap() - 1_000_000).to_le_bytes());
        v.push(25);
        v.extend(chaind_core::addr::script_of(P, &to).unwrap());
        v.extend(0u32.to_le_bytes());
        Tx::parse_with(&v, &P.format).unwrap()
    };
    let theirs: Signature = SigningKey::from_slice(&[0x22; 32]).unwrap().sign_prehash(&[1; 32]).unwrap();
    let mut signed = theirs.to_der().as_bytes().to_vec();
    signed.push(1);
    signed.insert(0, signed.len() as u8);
    assert_eq!(coin["scriptPubKey"], json!(hex(&script)));
    for t in [pay(&signed), pay(&[])] {
        let e = node.ask("sendrawtransaction", json!([hex(&t.raw)])).unwrap_err();
        assert!(e.contains("mandatory-script-verify-flag-failed"), "{e}");
    }
    assert!(node.coins_at(&to, 25).is_empty());
    assert_eq!(node.coins_at(&address, 25), coins);
}
