//! mbexplorer: der MoonBrix-Explorer unter liteworlds.quest/moonbrix-explorer (Plan
//! /state/log/moonbrix-explorer-plan-2026-12-25.md).
//!
//! Alles kommt aus dem MoonBrix-Index von chaind (Lese-Ports auf 127.0.0.1). Was chaind nicht beantwortet (die neuesten
//! Befehle ueber alles, der Verlauf eines Tokens, einer IP, einer Adresse), steht in einer kleinen Liste je Kette (list.rs).
//! Kein Schluessel, kein Konto, nichts von Nutzern; die Liste laesst sich jederzeit neu lesen.
//!
//! Was ein Befehl enthaelt, lesen dieselben Quelldateien wie in chaind (cmd.rs, wire.rs, extract.rs, addr.rs): so sagen
//! Explorer und Knoten nie Verschiedenes. Ob er gilt, sagt immer der Knoten.
//!
//! Aufruf: MBEXPLORER_DIR=<daten> mbexplorer   (MBEXPLORER_HTTP, MBEXPLORER_KOT, _LTC, _TLTC, _BTC, _TBTC: Adressen)

mod api;
mod http;
mod list;
mod node;
mod show;

#[allow(dead_code)]
#[path = "../../chaind/core/src/addr.rs"]
mod addr;
#[allow(dead_code)]
#[path = "../../chaind/moonbrix/src/cmd.rs"]
mod cmd;
#[allow(dead_code)]
#[path = "../../chaind/moonbrix/src/extract.rs"]
mod extract;
#[allow(dead_code)]
#[path = "../../chaind/moonbrix/src/wire.rs"]
mod wire;

#[cfg(test)]
mod tests;

use arcade_chain::params;
use std::sync::Arc;

fn main() {
    if let Err(e) = run() {
        eprintln!("mbexplorer: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
    let dir = std::path::PathBuf::from(std::env::var("MBEXPLORER_DIR").map_err(|_| "MBEXPLORER_DIR is not set")?);
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let lock = std::fs::File::create(dir.join("lock")).map_err(|e| format!("lock: {e}"))?;
    lock.try_lock().map_err(|_| format!("{} is in use by another mbexplorer", dir.display()))?;
    // eine Kette ohne Aktivierung sieht niemand: sie erscheint von selbst, sobald sie eine hat
    let nets = [
        ("kot", "Kotia", "KOT", &params::KOTIA_MAIN, "MBEXPLORER_KOT", "127.0.0.1:44884"),
        ("ltc", "Litecoin", "LTC", &params::LITECOIN_MAIN, "MBEXPLORER_LTC", "127.0.0.1:9334"),
        ("btc", "Bitcoin", "BTC", &params::BITCOIN_MAIN, "MBEXPLORER_BTC", "127.0.0.1:8334"),
        ("tltc", "Litecoin testnet", "tLTC", &params::LITECOIN_TEST, "MBEXPLORER_TLTC", "127.0.0.1:19334"),
        ("tbtc", "Bitcoin testnet4", "tBTC", &params::BITCOIN_TEST4, "MBEXPLORER_TBTC", "127.0.0.1:48334"),
    ];
    let mut all = Vec::new();
    for (id, name, unit, params, k, d) in nets {
        let net = list::Net { id, name, unit, params, mono_ref: id == "kot" };
        let l = Arc::new(list::List::open(&dir, net, node::Node { addr: var(k, d) })?);
        eprintln!("mbexplorer {}: {id} at block {}, node {}", env!("CARGO_PKG_VERSION"), l.done(), l.node.addr);
        let run = l.clone();
        std::thread::spawn(move || run.run());
        all.push(l);
    }
    let r = http::serve(&var("MBEXPLORER_HTTP", "127.0.0.1:47760"), Arc::new(api::Api::new(all)));
    drop(lock);
    r
}
