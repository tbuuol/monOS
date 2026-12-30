//! arcledger: der Ledger der Arcade fuer Pepecoin testnet (tPEP) und ARCADE testnet (tARC): Tokens, Guthaben, Orderbuch,
//! Angebote, Inschriften, Sammlungen, @namen, Profile, Folgen, Beitraege, Reaktionen, App-Eintraege, Repos; dazu die Ordinals von tPEP mit ihren Namen, und die Webseiten
//! auf Namen beider Ketten (sites.rs).
//!
//! Die Regeln sind die von arcade-v1, unveraendert (vendor/arcade-ledger); Bloecke und Transaktionen kommen aus den
//! eigenen Knoten (chaind, arcnode), hier liegt nur der Ledger (LMDB, je Kette ein Verzeichnis). Kein Schluessel, nichts
//! von Nutzern: alles hier laesst sich jederzeit aus den Bloecken neu lesen.
//!
//! Aufruf: ARCLEDGER_DIR=<daten> arcledger   (ARCLEDGER_HTTP, ARCLEDGER_TPEP, ARCLEDGER_TARC: Adressen, s. main)

mod chains;
mod explore;
mod feed;
mod git;
mod http;
mod live;
mod market;
mod names;
mod node;
mod page;
mod prize;
mod q;
mod sites;
mod sitetext;
mod swaps;
mod sync;
mod write;

use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("arcledger: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let dir = std::path::PathBuf::from(std::env::var("ARCLEDGER_DIR").map_err(|_| "ARCLEDGER_DIR is not set")?);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    // eine Instanz je Verzeichnis (LMDB verlangt das): die Sperre haelt, solange das Programm laeuft
    let lock = std::fs::File::create(dir.join("lock")).map_err(|e| format!("lock: {e}"))?;
    lock.try_lock().map_err(|_| format!("{} is in use by another arcledger", dir.display()))?;
    let (tpep, tarc) = (var("ARCLEDGER_TPEP", "127.0.0.1:44875"), var("ARCLEDGER_TARC", "127.0.0.1:47711"));
    let open = |c, addr: &str| sync::Led::open(&dir, c, node::Node { addr: addr.into() }).map(Arc::new);
    let leds = vec![open(chains::tpep(), &tpep)?, open(chains::tarc()?, &tarc)?];
    // Ordinals und ihre Namen: ein eigener Lauf neben dem Ledger derselben Kette
    let ords = vec![open(chains::tpep_ord(), &tpep)?];
    // was auf den Coins der ARCADE-Chain liegt: nur fuer /held
    let coins = open(chains::tarc_coins()?, &tarc)?;
    // das Orderbuch der Atomic Swaps: nur fuer /swaps
    let swaps = open(chains::tarc_swaps()?, &tarc)?;
    for l in leds.iter().chain(&ords).chain([&coins, &swaps]) {
        eprintln!("arcledger {}: {} at block {:?}, node {}", env!("CARGO_PKG_VERSION"), l.chain.dir, l.db.height().ok().flatten(), l.node.addr);
        let l = l.clone();
        // ein Fehler im Faden (panic = abort) beendet das Programm: die Aufsicht startet es neu, statt still zu stehen
        std::thread::spawn(move || l.run());
    }
    let r = http::serve(&var("ARCLEDGER_HTTP", "127.0.0.1:47720"), leds, ords, coins, swaps);
    drop(lock);
    r
}
