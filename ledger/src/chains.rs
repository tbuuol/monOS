//! Die beiden Ketten, deren Ledger wir fuehren, und die Hoehen, ab denen eine Regel dort gilt (wie arcade-v1 sie beim
//! Start setzt: crates/arcaded/src/arcsvc.rs, walletproofs.rs, asocial.rs, arecord.rs). Nach einer Regel-Aenderung dort:
//! vendor/arcade-ledger tauschen, die Hoehen hier nachziehen, ihre RULES hochzaehlen (dann liest das Programm neu ein).

use arcade_arc::chain::Genesis;
use arcade_arc::params::{Net, BLOCK_SECONDS, COIN, TESTNET};
use arcade_chain::params::{by_key, ChainParams};
use arcade_chain::Hash256;
use arcade_chaindb::Indexer;
use arcade_ledger::arcnames::ArcNamesIndexer;
use arcade_ledger::engine::LedgerIndexer;
use arcade_ledger::index::ProfileIndexer;
use arcade_ledger::inscnames::InscNamesIndexer;
use arcade_ledger::messages::MessageIndexer;
use arcade_ledger::ord::{ord_start, OrdIndexer};
use arcade_ledger::{aproto, repos, tags};
use serde_json::Value;
use std::sync::OnceLock;

/// Stand der Regeln und der Tabellen: weicht der gespeicherte ab, wird neu eingelesen. Je Leser eine Zahl, damit eine
/// Aenderung am einen nicht auch die anderen neu lesen laesst.
const TPEP_RULES: &str = "arcade-v1 c870e259 / 1";
/// 2: mit den .arcade-Namen (inscnames)
const TARC_RULES: &str = "arcade-v1 c870e259 / 2";
const ORD_RULES: &str = "arcade-v1 c870e259 / ord 1";
const COIN_RULES: &str = "arcade-v1 c870e259 / coins 1";
const SWAP_RULES: &str = "swaps 1";

/// Der Ledger der Arcade: Tokens, Markt, Inschriften, @namen, Profile, Beitraege
const LEDGER: [&dyn Indexer; 3] = [&LedgerIndexer, &ProfileIndexer, &MessageIndexer];
/// Dazu die .arcade-Namen und ihre Seiten. Sie lesen, was der Ledger im selben Block geschrieben hat: nach ihm
const WITH_NAMES: [&dyn Indexer; 4] = [&LedgerIndexer, &ProfileIndexer, &MessageIndexer, &InscNamesIndexer];

const SETTINGS: &str = include_str!("arctest.json");
/// Der Ledger, den Block 0 der ARCADE-Chain uebernimmt (arcade-v1 crates/arcaded/arctest-ledger.json)
const SNAPSHOT: &[u8] = include_bytes!("arctest-ledger.json");

/// Woher die Bloecke kommen und in welcher Form
pub enum Kind {
    /// chaind: Bloecke der Muenze, wie sie im Netz stehen
    Coin,
    /// arcnode: Bloecke der ARCADE-Chain; Block 0 hat nur Kennung und Zeit
    Arc { net: Net, zero: Hash256, time: u64, ledger: [u8; 32] },
}

pub struct Chain {
    /// Name im Mesh
    pub net: &'static str,
    /// Verzeichnis, und wie das Programm diesen Lauf nennt
    pub dir: &'static str,
    pub params: &'static ChainParams,
    pub kind: Kind,
    pub start: u32,
    pub rules: &'static str,
    pub ixs: &'static [&'static dyn Indexer],
}

pub fn tpep() -> Chain {
    let params = by_key("test").expect("Pepecoin testnet is built in");
    Chain { net: "test", dir: "test", params, kind: Kind::Coin, start: params.index_start, rules: TPEP_RULES, ixs: &LEDGER }
}

/// Die Ordinals von Pepecoin testnet mit ihren Namen (yours.pepe): ein eigener Lauf, weil er 1,46 Millionen Bloecke
/// frueher beginnt als der Ledger. Jede Kette hat nur einen davon.
pub fn tpep_ord() -> Chain {
    static IX: OnceLock<OrdIndexer> = OnceLock::new();
    static IXS: OnceLock<[&dyn Indexer; 1]> = OnceLock::new();
    let ixs = IXS.get_or_init(|| [IX.get_or_init(|| OrdIndexer::new(&["names"]))]);
    let c = tpep();
    Chain { dir: "test-ord", start: ord_start(c.params).expect("Pepecoin testnet has ordinals"), rules: ORD_RULES, ixs, ..c }
}

pub fn tarc() -> Result<Chain, String> {
    let v: Value = serde_json::from_str(SETTINGS).map_err(|e| e.to_string())?;
    let g = &v["genesis"];
    let h32 = |k: &str| -> Result<[u8; 32], String> {
        hex::decode(g[k].as_str().unwrap_or("")).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| format!("arctest.json: genesis.{k}"))
    };
    let opt = |k: &str| if g[k].is_string() { h32(k).map(Some) } else { Ok(None) };
    let net = TESTNET;
    let genesis = Genesis {
        time: g["time"].as_u64().ok_or("arctest.json: genesis.time")?,
        closed_list: h32("closed_list")?,
        final_list: h32("final_list")?,
        beacon_1: h32("beacon_1")?,
        beacon_2: h32("beacon_2")?,
        difficulty: g["difficulty"].as_str().and_then(|d| d.parse().ok()).ok_or("arctest.json: genesis.difficulty")?,
        code: opt("code")?,
        ledger: opt("ledger")?,
    };
    let zero = genesis.id(&net);
    let p = arcade_arc::store::chain_params(&net, &zero);
    let c = p.chain_no;
    // arcsvc.rs (Settings, Standardwerte; arctest.json setzt keine eigenen): 12 Monate ohne Aktivitaet, 30 Tage Frist
    tags::set_expiry(c, Some(tags::Expiry { idle: 365 * 86_400, grace: 30 * 86_400, reveal_blocks: (86_400 / BLOCK_SECONDS) as u32, checkin_fee: COIN / 10, warn: 90 * 86_400 }));
    repos::set_base_check_from(c, arcade_arc::params::rules_v4_from(&net));
    aproto::set_wallets_from(c, Some(2_000));
    aproto::set_taproot_proofs_from(c, None);
    aproto::set_social_from(c, Some(2_120));
    aproto::set_app_from(c, Some(6_300));
    let ledger = genesis.ledger.ok_or("arctest.json: genesis.ledger")?;
    Ok(Chain { net: "arctest", dir: "arctest", params: p, kind: Kind::Arc { net, zero, time: genesis.time, ledger }, start: p.index_start, rules: TARC_RULES, ixs: &WITH_NAMES })
}

/// Auf welchen Coins der ARCADE-Chain etwas liegt (die Stuecke von arcnames, je Coin): ein eigener Lauf, damit der Ledger
/// dafuer nicht neu gelesen wird. Nur diese Zuordnung gilt; die Namen selbst liest der Ledger (inscnames).
pub fn tarc_coins() -> Result<Chain, String> {
    Ok(Chain { dir: "arctest-coins", rules: COIN_RULES, ixs: &[&ArcNamesIndexer], ..tarc()? })
}

/// Das Orderbuch der Atomic Swaps (swaps.rs): ein eigener Lauf ab swaps::START, der Ledger wird dafuer nicht neu gelesen
pub fn tarc_swaps() -> Result<Chain, String> {
    Ok(Chain { dir: "arctest-swaps", start: crate::swaps::START, rules: SWAP_RULES, ixs: &[&crate::swaps::SwapIndexer], ..tarc()? })
}

/// Der Stand, den Block 0 nennt, geprueft gegen dessen Pruefsumme
pub fn snapshot(want: &[u8; 32]) -> Result<Value, String> {
    use sha2::{Digest, Sha256};
    if Sha256::digest(SNAPSHOT)[..] != want[..] {
        return Err("the ledger snapshot here is not the one ARCADE's block 0 names".into());
    }
    serde_json::from_slice(SNAPSHOT).map_err(|e| format!("snapshot: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_chains_are_the_ones_our_nodes_follow() {
        let p = tpep();
        assert_eq!((p.params.chain_no, p.start), (1, 1_496_133));
        assert_eq!((tpep_ord().net, tpep_ord().start), ("test", 34_237));
        let a = tarc().unwrap();
        assert_eq!(a.start, 0);
        assert!(arcade_ledger::inscnames::runs_on(a.params) && !arcade_ledger::inscnames::runs_on(p.params));
        let Kind::Arc { zero, ledger, .. } = &a.kind else { panic!() };
        // Block 0, wie ihn arcnode nennt (getblockhash 0)
        assert_eq!(zero.to_hex(), "afc2b0cf1de63951967e98c69480d2701dc0b10a90e85e02e096c043534c913a");
        assert_eq!(snapshot(ledger).unwrap()["tags"].as_array().unwrap().len(), 322);
        assert!(snapshot(&[0; 32]).is_err());
        let k = tarc_coins().unwrap();
        assert_eq!((k.net, k.dir, k.start, k.params.chain_no), ("arctest", "arctest-coins", 0, a.params.chain_no));
        assert!(k.ixs.len() == 1 && arcade_ledger::arcnames::runs_on(k.params));
        assert_ne!(a.params.chain_no, p.params.chain_no);
        let s = tarc_swaps().unwrap();
        assert_eq!((s.net, s.dir, s.start, s.ixs.len()), ("arctest", "arctest-swaps", crate::swaps::START, 1));
    }
}
