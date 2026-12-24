//! omniexplorer: der Omni-Explorer unter liteworlds.quest/omni-explorer (Plan /state/log/omni-explorer-plan-2026-12-24.md).
//!
//! Alles kommt aus dem Omni-Index von chaind (Lese-Ports auf 127.0.0.1). Was chaind nicht beantwortet (die neuesten
//! Transaktionen ueber alles, alle eines Tokens, die DEx-Kaeufe), steht in einer kleinen Liste je Kette (list.rs). Kein
//! Schluessel, kein Konto, nichts von Nutzern; die Liste laesst sich jederzeit neu lesen.
//!
//! Aufruf: OMNIEXPLORER_DIR=<daten> omniexplorer   (OMNIEXPLORER_HTTP, OMNIEXPLORER_LTC, _TLTC, _TBTC: Adressen)

mod api;
mod http;
mod list;
mod node;

use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("omniexplorer: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let dir = std::path::PathBuf::from(std::env::var("OMNIEXPLORER_DIR").map_err(|_| "OMNIEXPLORER_DIR is not set")?);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = std::fs::File::create(dir.join("lock")).map_err(|e| format!("lock: {e}"))?;
    lock.try_lock().map_err(|_| format!("{} is in use by another omniexplorer", dir.display()))?;
    let nets = [
        ("ltc", "Litecoin", "LTC", "OMNIEXPLORER_LTC", "127.0.0.1:9334"),
        ("tltc", "Litecoin testnet", "tLTC", "OMNIEXPLORER_TLTC", "127.0.0.1:19334"),
        ("tbtc", "Bitcoin testnet4", "tBTC", "OMNIEXPLORER_TBTC", "127.0.0.1:48334"),
    ];
    let mut all = Vec::new();
    for (id, name, unit, k, d) in nets {
        let l = Arc::new(list::List::open(&dir, id, name, unit, node::Node { addr: var(k, d) })?);
        eprintln!("omniexplorer {}: {id} at block {}, node {}", env!("CARGO_PKG_VERSION"), l.done(), l.node.addr);
        let run = l.clone();
        std::thread::spawn(move || run.run());
        all.push(l);
    }
    let r = http::serve(&var("OMNIEXPLORER_HTTP", "127.0.0.1:47740"), Arc::new(api::Api::new(all)));
    drop(lock);
    r
}
