//! A chain switched off and on again in the chain list comes back in the same process: all its databases were closed.
//! 2026-12-24: with mweb=on they stayed open (the mempool held the MWEB index, which held the chain and its mempool),
//! and the chain only came back after a restart of chaind.

use chaind_core::engine::Engine;
use std::net::TcpListener;
use std::path::Path;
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

fn off_and_on(tag: &str, extra: &str) {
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
    let list = d.join("chains.list");
    let set = |s: &str| std::fs::write(&list, s).unwrap();
    set("ltcregtest = ltc\n");
    let stop = Arc::new(AtomicBool::new(false));
    let (s, l, data) = (stop.clone(), list.clone(), d.join("data"));
    let t = std::thread::spawn(move || Engine::new(vec![Box::new(chaind_ltc::Ltc)], l, data, 64 << 20).run(&s));
    // the cookie: there while the chain runs, gone when it has stopped
    let cookie = conf.join("data/.cookie");
    let runs = |p: &Path| p.exists();
    wait("the first start", || runs(&cookie));
    for round in 1..=2 {
        set("# nothing\n");
        wait(&format!("off, round {round}"), || !runs(&cookie));
        set("ltcregtest = ltc\n");
        wait(&format!("on again, round {round}"), || runs(&cookie));
    }
    stop.store(true, Ordering::SeqCst);
    t.join().unwrap();
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_chain_comes_back_after_off_and_on() {
    off_and_on("plain", "");
}

#[test]
fn a_chain_with_mweb_comes_back_after_off_and_on() {
    off_and_on("mweb", "mweb=on\n");
}
