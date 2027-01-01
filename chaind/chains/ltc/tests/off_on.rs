//! A chain switched off and on again in the chain list comes back in the same process: all its databases were closed.
//! 2026-12-24: with mweb=on they stayed open (the mempool held the MWEB index, which held the chain and its mempool),
//! and the chain only came back after a restart of chaind.
//! And what waits for a block outlives that, and a restart of the program (2026-12-27).

use arcade_chain::params::LITECOIN_REGTEST;
use arcade_chain::{Hash256, Header, Tx};
use chaind_core::engine::Engine;
use chaind_core::store::ChainStore;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait(what: &str, f: impl Fn() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(45), "{what}: not within 45 s");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn free_port() -> u16 {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

/// chaind with one chain (Litecoin regtest, no peer) in a directory of its own
struct Node {
    d: PathBuf,
    share: u16,
    running: Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>,
}

impl Node {
    fn new(tag: &str, extra: &str) -> Node {
        let d = std::env::temp_dir().join(format!("chaind-offon-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let conf = d.join("data/ltcregtest");
        std::fs::create_dir_all(&conf).unwrap();
        let (rpc, share, listen, nobody) = (free_port(), free_port(), free_port(), free_port());
        std::fs::write(
            conf.join("chain.conf"),
            format!("peers=127.0.0.1:{nobody}\nrpc=127.0.0.1:{rpc}\nrpc_share=127.0.0.1:{share}\nlisten=127.0.0.1:{listen}\n{extra}"),
        )
        .unwrap();
        Node { d, share, running: None }
    }

    /// where the chain is kept
    fn data(&self) -> PathBuf {
        self.d.join("data/ltcregtest/data")
    }

    fn set(&self, s: &str) {
        std::fs::write(self.d.join("chains.list"), s).unwrap();
    }

    fn on(&self) {
        self.set("ltcregtest = ltc\n");
    }

    /// the cookie: there while the chain runs, gone when it has stopped
    fn runs(&self) -> bool {
        self.data().join(".cookie").exists()
    }

    fn start(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        let (s, l, data) = (stop.clone(), self.d.join("chains.list"), self.d.join("data"));
        let t = std::thread::spawn(move || Engine::new(vec![Box::new(chaind_ltc::Ltc)], l, data, 64 << 20).run(&s));
        self.running = Some((stop, t));
    }

    fn stop(&mut self) {
        let (stop, t) = self.running.take().unwrap();
        stop.store(true, Ordering::SeqCst);
        t.join().unwrap();
    }

    fn off_and_on(&self, round: u32) {
        self.set("# nothing\n");
        wait(&format!("off, round {round}"), || !self.runs());
        self.on();
        wait(&format!("on again, round {round}"), || self.runs());
    }

    /// An answer of the share port; None while nobody is there
    fn ask(&self, method: &str, params: Value) -> Option<Value> {
        let mut s = TcpStream::connect(("127.0.0.1", self.share)).ok()?;
        let body = json!({"id": 1, "method": method, "params": params}).to_string();
        write!(s, "POST / HTTP/1.1\r\nHost: x\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).ok()?;
        let mut a = String::new();
        s.read_to_string(&mut a).ok()?;
        let v: Value = serde_json::from_str(a.split_once("\r\n\r\n")?.1.trim()).ok()?;
        assert!(v["error"].is_null(), "{method}: {}", v["error"]);
        Some(v["result"].clone())
    }
}

fn off_and_on(tag: &str, extra: &str) {
    let mut n = Node::new(tag, extra);
    n.on();
    n.start();
    wait("the first start", || n.runs());
    for round in 1..=2 {
        n.off_and_on(round);
    }
    n.stop();
    let _ = std::fs::remove_dir_all(&n.d);
}

#[test]
fn a_chain_comes_back_after_off_and_on() {
    off_and_on("plain", "");
}

#[test]
fn a_chain_with_mweb_comes_back_after_off_and_on() {
    off_and_on("mweb", "mweb=on\n");
}

/// P2WSH of OP_TRUE: pays anyone, and is a standard output (what waits is asked for that since 1.3.0)
fn open() -> Vec<u8> {
    [&[0, 32][..], &arcade_chain::hash::sha256(&[0x51])].concat()
}

/// Blocks 1..=n on disk (nobody asks what is on disk for its work), each pays 50 LTC to anyone; stage Live. The coinbases.
fn blocks(dir: &Path, n: u8) -> Vec<Tx> {
    let p = &LITECOIN_REGTEST;
    let s = ChainStore::open(dir).unwrap();
    let mut parent = p.genesis_header().unwrap();
    s.put_header(0, &p.genesis_hash(), &parent).unwrap();
    let mut made = Vec::new();
    for h in 1..=n {
        // its height first (BIP34)
        let script = [&match h { 1..=16 => vec![0x50 + h], 17..=127 => vec![1, h], _ => vec![2, h, 0] }[..], &[0]].concat();
        let cb = [&[1, 0, 0, 0, 1][..], &[0; 32], &[0xff; 4], &[script.len() as u8], &script, &[0xff; 4], &[1], &5_000_000_000u64.to_le_bytes(), &[34], &open(), &[0; 4]].concat();
        let cb = Tx::parse_with(&cb, &p.format).unwrap();
        let head = Header { version: 0x2000_0000, prev: p.block_id(&parent), merkle_root: cb.txid, time: parent.time + 60, bits: 0x207f_ffff, nonce: 0 };
        s.put_header(h as u32, &p.block_id(&head), &head).unwrap();
        s.put_block(h as u32, &[&head.encode()[..], &[1], &cb.raw].concat()).unwrap();
        parent = head;
        made.push(cb);
    }
    s.write_state(n as u32, n as u32, true, 0).unwrap();
    made
}

fn spend(on: Hash256, value: u64) -> String {
    let raw = [&[2, 0, 0, 0, 0, 1, 1][..], &on.0, &[0; 4], &[0], &[0xfe, 0xff, 0xff, 0xff], &[1], &value.to_le_bytes(), &[34], &open(), &[1, 1, 0x51], &[0; 4]].concat();
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

/// What waits for a block is there again after its chain was off, and after a restart of the program: in its order, with the
/// time it came
#[test]
fn what_waits_for_a_block_outlives_off_and_on_and_a_restart() {
    for (tag, extra) in [("waits", ""), ("waits-mweb", "mweb=on\n")] {
        let mut n = Node::new(tag, extra);
        let cb = blocks(&n.data(), 102);
        let file = n.data().join("mempool.dat");
        n.on();
        n.start();
        let info = |n: &Node| n.ask("getmempoolinfo", json!([])).unwrap_or_default();
        wait("the first start", || n.runs() && n.ask("getchainstage", json!([])).is_some_and(|s| s["indexed"] == 102));
        assert_eq!((info(&n)["loaded"].clone(), info(&n)["size"].clone()), (json!(false), json!(0)), "no file, no block yet: nobody knows what waits");
        let a = n.ask("sendrawtransaction", json!([spend(cb[0].txid, 4_999_000_000)])).unwrap();
        let ida = Hash256::from_hex(a.as_str().unwrap()).unwrap();
        // the clock's second has to differ, else the time proves nothing
        std::thread::sleep(Duration::from_millis(1100));
        n.ask("sendrawtransaction", json!([spend(ida, 4_998_000_000)])).unwrap();
        let before = (n.ask("getrawmempool", json!([])).unwrap(), n.ask("getrawmempool", json!([true])).unwrap());
        assert_eq!(before.0.as_array().unwrap().len(), 2);
        let there = |n: &Node, when: &str| {
            wait(when, || info(n)["loaded"] == true && info(n)["size"] == 2);
            assert_eq!((n.ask("getrawmempool", json!([])).unwrap(), n.ask("getrawmempool", json!([true])).unwrap()), before, "{when}");
            assert!(!file.exists(), "{when}: read, then removed");
        };
        n.off_and_on(1);
        there(&n, "after off and on");
        n.stop();
        assert!(file.exists());
        n.start();
        there(&n, "after a restart");
        n.stop();
        // the file is gone (a power cut would have left none): nothing is there, and that is said
        std::fs::remove_file(&file).unwrap();
        n.start();
        wait("a start without a file", || info(&n)["size"] == 0);
        assert_eq!(info(&n)["loaded"], false);
        n.stop();
        let _ = std::fs::remove_dir_all(&n.d);
    }
}
