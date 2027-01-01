//! ordexplorer: der Ordinals-Explorer unter liteworlds.quest/ord-explorer (Plan /state/log/ord-explorer-plan-2026-12-24.md).
//!
//! Alles kommt aus dem Ordinals-Index von chaind (Lese-Ports auf 127.0.0.1). Hier liegt nur je Kette eine Liste der
//! Inschriften, die ord auf seiner Startseite zeigen wuerde (list.rs), damit die Seite nach Bild, Video, 3D ... filtern
//! kann. Kein Schluessel, kein Konto, nichts von Nutzern; die Liste laesst sich jederzeit neu lesen.
//!
//! Aufruf: ORDEXPLORER_DIR=<daten> ordexplorer   (ORDEXPLORER_HTTP, ORDEXPLORER_LTC, _TLTC, _TBTC: Adressen)

mod api;
mod content;
mod http;
mod list;
mod node;
mod packs;

use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("ordexplorer: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let dir = std::path::PathBuf::from(std::env::var("ORDEXPLORER_DIR").map_err(|_| "ORDEXPLORER_DIR is not set")?);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = std::fs::File::create(dir.join("lock")).map_err(|e| format!("lock: {e}"))?;
    lock.try_lock().map_err(|_| format!("{} is in use by another ordexplorer", dir.display()))?;
    // die Namen der Protokoll-Abfragen je Kette (chaind protocols/src/rpc.rs)
    const LTC: [&str; 3] = ["ltc20_", "ltcnames_", "litemaps_"];
    const BTC: [&str; 3] = ["brc20_", "sns_", "bitmap_"];
    let nets = [
        ("ltc", "Litecoin", LTC, "ORDEXPLORER_LTC", "127.0.0.1:9334"),
        ("tltc", "Litecoin testnet", LTC, "ORDEXPLORER_TLTC", "127.0.0.1:19334"),
        ("tbtc", "Bitcoin testnet4", BTC, "ORDEXPLORER_TBTC", "127.0.0.1:48334"),
    ];
    let mut all = Vec::new();
    for (id, name, protocols, k, d) in nets {
        let l = Arc::new(list::List::open(&dir, id, name, protocols, node::Node { addr: var(k, d) })?);
        eprintln!("ordexplorer {}: {id}, {} known, node {}", env!("CARGO_PKG_VERSION"), l.read().len(), l.node.addr);
        let run = l.clone();
        std::thread::spawn(move || run.run());
        all.push(l);
    }
    http::serve(&var("ORDEXPLORER_HTTP", "127.0.0.1:47750"), Arc::new(api::Api::new(all, packs::Packs::new(dir.join("packs.json")))))
}
