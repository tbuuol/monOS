//! Sekunden je Block (Website-Plan 2026-12-26, LW8): neben Bloecken nennt die Seite die Zeit ("next block, about 2 min").
//! Auf eigenen Ketten gemessen ueber die letzten 100 Bloecke, sonst (und bis zur ersten Messung) der Sollwert der Kette.

use serde_json::json;
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

const BLOCKS: u64 = 100;
/// So oft wird neu gemessen
const EVERY: Duration = Duration::from_secs(600);

static KNOWN: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// Womit die Kette rechnet
fn target(net: &str) -> u64 {
    match net {
        "btc" | "btctest" => 600,
        "ltc" | "ltctest" | "arctest" => 150,
        "kot" => crate::swaps::KOT_SPACING,
        "dgb" | "dgbtest" => 15,
        _ => 60,
    }
}

/// Aus den Zeiten des ersten und des letzten von BLOCKS Bloecken; None, wenn sie nichts Brauchbares sagen
fn between(first: u64, last: u64) -> Option<u64> {
    Some(last.checked_sub(first)? / BLOCKS).filter(|s| *s > 0).map(|s| s.min(6 * 3600))
}

pub fn of(net: &str) -> u64 {
    KNOWN.lock().unwrap().get(net).copied().unwrap_or_else(|| target(net))
}

fn measure(net: &str, port: &str) -> Option<u64> {
    let ask = |m: &str, q| if net == crate::arc::NET { crate::arc::ask(m, q) } else { crate::wallets::share_quick(port, m, q) };
    let time = |h: u64| ask("getblockheader", json!([ask("getblockhash", json!([h])).ok()?])).ok()?["time"].as_u64();
    let tip = ask("getblockcount", json!([])).ok()?.as_u64()?;
    between(time(tip.checked_sub(BLOCKS)?)?, time(tip)?)
}

pub fn run() {
    loop {
        for (net, port) in crate::wallets::own_nets() {
            if let Some(s) = measure(net, port) {
                KNOWN.lock().unwrap().insert(net, s);
            }
        }
        // ein Knoten, der noch hochfaehrt, bekommt bald eine zweite Gelegenheit
        let all = crate::wallets::own_nets().iter().all(|(n, _)| KNOWN.lock().unwrap().contains_key(n));
        std::thread::sleep(if all { EVERY } else { Duration::from_secs(30) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measured_over_the_last_blocks_else_the_target() {
        assert_eq!((of("btc"), of("dgb"), of("doge"), of("ltctest")), (600, 15, 60, 150));
        assert_eq!(between(1_000, 1_000 + 100 * 70 + 50), Some(70));
        // Zeiten koennen rueckwaerts gehen, und eine Kette kann stehen
        assert_eq!((between(5, 4), between(5, 50), between(0, 100 * 86_400)), (None, None, Some(21_600)));
    }
}
