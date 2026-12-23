//! lentd: borrowed chains with an index of our own (user 2026-12-22, plan "Eigene Knoten" step 4). Their blocks come over
//! the mesh from arcades that share the chain, 1000 at a time, are checked and compared with at least three arcades, and
//! are never stored: only the coins and where each transaction lies stay (store.rs).
//!
//! Environment: LENTD_DIR (data; one directory per chain), LENTD_NETS (comma list of mesh names), LENTD_BORROW (the
//! operator's switches, written by monos-admin; no file: nothing is borrowed), LENTD_MESH (meshd's socket), LENTD_LISTEN.

#[global_allocator]
static ALLOC: mimalloc::MiMalloc = mimalloc::MiMalloc;

mod chain;
mod check;
mod fetch;
mod http;
mod mesh;
mod store;
#[cfg(test)]
mod tests;

use arcade_chain::params::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// The chains that can be borrowed this way: name in the mesh, name shown, rules
fn known(net: &str) -> Option<(&'static str, &'static str, &'static ChainParams)> {
    [("main", "PEP", &PEPECOIN_MAIN), ("doge", "DOGE", &DOGECOIN_MAIN), ("dgb", "DGB", &DIGIBYTE_MAIN)].into_iter().find(|x| x.0 == net)
}

/// The operator's switch for a chain
fn switched_on(file: &std::path::Path, net: &str) -> bool {
    let v = std::fs::read(file).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
    v.is_some_and(|v| v[net] == true)
}

fn main() {
    chaind_core::log::init();
    let env = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.into());
    let dir = PathBuf::from(env("LENTD_DIR", "/state/lentd/data"));
    chaind_core::kv::set_block_cache(256 << 20);
    let stop = Arc::new(AtomicBool::new(false));
    for sig in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::flag::register(sig, stop.clone()).expect("signal handler");
    }
    let mesh = mesh::Mesh::new(&env("LENTD_MESH", "/run/meshd/ext.sock"));
    let mut chains = Vec::new();
    for n in env("LENTD_NETS", "main").split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let Some((net, name, params)) = known(n) else {
            eprintln!("error: {n} is no chain that is borrowed here");
            std::process::exit(2)
        };
        match store::Store::open(&dir.join(net), params) {
            Ok(s) => chains.push(chain::Chain::new(name, fetch::Lender::new(net, params, mesh.clone(), stop.clone()), s)),
            Err(e) => {
                eprintln!("error: {net}: {e}");
                std::process::exit(1)
            }
        }
    }
    let listen = env("LENTD_LISTEN", "127.0.0.1:47730");
    let l = std::net::TcpListener::bind(&listen).unwrap_or_else(|e| {
        eprintln!("error: {listen}: {e}");
        std::process::exit(1)
    });
    let borrow = PathBuf::from(env("LENTD_BORROW", "/state/arcade/borrow.json"));
    std::thread::spawn(move || mesh.run());
    let runs: Vec<_> = chains
        .iter()
        .map(|c| {
            let (c, file) = (c.clone(), borrow.clone());
            std::thread::spawn(move || c.run(&|net| switched_on(&file, net)))
        })
        .collect();
    let chains = Arc::new(chains);
    std::thread::spawn(move || http::serve(l, chains));
    while !stop.load(Ordering::Relaxed) && !runs.iter().all(|r| r.is_finished()) {
        std::thread::sleep(Duration::from_millis(200));
    }
    let died = !stop.load(Ordering::Relaxed);
    stop.store(true, Ordering::Relaxed);
    for r in runs {
        let _ = r.join();
    }
    // a chain's thread that ended by itself: node-supervise starts the program again
    std::process::exit(died as i32);
}
