//! Jede App auf ihrer eigenen Kette (Plan v1-apps-ledger Schritt 1, Nutzer 2026-12-22: "jede App sollte ihre eigene
//! Wallet sehen", "tPEP und tARC apps sehen die @names"). Welche Kette eine Anfrage meint, sagt die Seite, die fragt:
//! ihr Betrachter-Ticket (viewer.rs), oder - bei Gaesten - die Seite selbst, die sich als Pass nennt (?v=<txid>; das ist
//! kein Geheimnis und oeffnet nichts, was nicht ohnehin jeder lesen darf). Ohne beides: ARCADE, wie bisher.
//!
//! @names: der eigene Ledger (ledger.rs, arcledger names.rs) - zuerst die Namen der Kette selbst, dann die von ARCADE nach
//! dem Schluessel der Adresse, wie arcade-v1 hometag.rs: ein Schluessel ist auf tARC und tPEP dieselbe Person.
//! MoonBrix-Seiten (Kotia, tLTC, tBTC) behalten Kotia.

use serde_json::{json, Value};

use crate::App;

const TPEP: &str = "test";

/// tARC und tPEP: die Ketten mit eigenem Wallet und @names in Apps
pub fn is_app_net(net: &str) -> bool {
    net == crate::arc::NET || net == TPEP
}

/// Die Kette der Seite `txid`: dort, wo sie eingeschrieben ist; sonst (MoonBrix) die Heimat Kotia
pub fn of_page(txid: &str) -> &'static str {
    crate::appnets::net_of(txid).unwrap_or(crate::home::home().net)
}

/// Die Seite, die sich selbst nennt (Gast): eine txid
fn names_itself(tok: &str) -> bool {
    tok.len() == 64 && tok.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

/// Die Kette, auf der eine Anfrage an /r/ beantwortet wird
pub fn of_request(app: &App, query: &str, pass: &str, origin: Option<&str>) -> &'static str {
    if let Some(t) = crate::viewer::viewer_of(app, query, pass, origin) {
        return t.net;
    }
    let tok = crate::viewer::from_request(query, pass, origin);
    if names_itself(&tok) { of_page(&tok) } else { crate::arc::NET }
}

fn versions(net: &str) -> (u8, u8) {
    crate::wallets::params(net).map(|p| (p.p2pkh_version, p.p2sh_version)).unwrap_or((crate::home::home().pkh, crate::home::home().p2sh))
}

/// Die Versions-Zahl der P2PKH-Adressen auf `net`
pub fn pkh(net: &str) -> u8 {
    versions(net).0
}

/// Die P2PKH-Adresse eines Schluessels auf `net`
pub fn address(net: &str, h: &[u8; 20]) -> String {
    crate::b58check(versions(net).0, h)
}

/// Dieselbe Adresse in der Schreibweise von `net`; Unbekanntes bleibt, wie es ist
pub fn form(net: &str, addr: &str) -> String {
    let (pkh, p2sh) = versions(net);
    match crate::home::decode(&crate::home::norm(addr)) {
        Some((v, h)) if v == crate::home::home().pkh => crate::b58check(pkh, &h),
        Some((v, h)) if v == crate::home::home().p2sh => crate::b58check(p2sh, &h),
        _ => addr.trim().to_string(),
    }
}

/// Der Name einer Adresse, wie Apps auf `net` ihn sehen (ohne @)
pub fn tag(app: &App, net: &str, addr: &str) -> Option<String> {
    if !is_app_net(net) {
        return crate::names::tag_of(app, addr);
    }
    crate::ledger::read(net, &["address", &crate::ledger::encode(addr)], "")?["tag"].as_str().map(str::to_string)
}

/// Wer den Namen haelt, als Adresse auf `net`
pub fn holder(app: &App, net: &str, name: &str) -> Option<String> {
    if !is_app_net(net) {
        return crate::names::holder(app, name).map(|h| h.address);
    }
    crate::ledger::read(net, &["tag", &crate::ledger::encode(name.trim())], "")?["address"].as_str().map(str::to_string)
}

/// Bestaetigungen einer Transaktion auf `net` (0: wartet), None: hier unbekannt
pub fn confirmations(net: &str, txid: &str) -> Option<u64> {
    if net == crate::arc::NET {
        return crate::arc::confirmations(txid);
    }
    let Some(port) = crate::wallets::own_port(net) else {
        // geliehen: unser eigener Index, sonst das Wort eines Teilers
        if let Some(n) = crate::lent::confirmations(net, txid) {
            return Some(n);
        }
        return (0..4).find_map(|n| {
            let (_, a) = crate::borrow::call(net, &[("gettxout".into(), json!([txid, n, true]))]).ok()?;
            a.first()?.get("r").filter(|r| !r.is_null())?["confirmations"].as_u64()
        });
    };
    let height = |v: &Value| v["height"].as_u64().filter(|h| *h > 0);
    match crate::wallets::share_rpc(port, "getrawtransaction", json!([txid])) {
        Ok(v) => match height(&v) {
            Some(h) => {
                let tip = crate::wallets::share_rpc(port, "getblockcount", json!([])).ok()?.as_u64()?;
                Some((tip + 1).saturating_sub(h))
            }
            None => Some(0),
        },
        Err(_) => {
            let pool = crate::wallets::share_rpc(port, "getrawmempool", json!([])).ok()?;
            pool.as_array()?.iter().any(|t| t.as_str() == Some(txid)).then_some(0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_key_in_the_form_of_each_chain() {
        let h = [7u8; 20];
        let (tpep, tarc, kot) = (address(TPEP, &h), address(crate::arc::NET, &h), address("kot", &h));
        assert!(tpep.starts_with('n') && kot.starts_with('K'), "{tpep} {kot}");
        for a in [&tpep, &tarc, &kot] {
            assert_eq!(form(TPEP, a), tpep);
            assert_eq!(form(crate::arc::NET, a), tarc);
        }
        // P2SH bleibt P2SH, Fremdes bleibt, wie es ist
        assert_eq!(form(crate::arc::NET, &crate::b58check(196, &h)), crate::b58check(crate::arc::params().p2sh_version, &h));
        assert_eq!(form(TPEP, "1BoatSLRHtKNngkdXEeobR76b53LETtpyT"), "1BoatSLRHtKNngkdXEeobR76b53LETtpyT");
        assert_eq!(form(TPEP, "kaputt"), "kaputt");
    }

    #[test]
    fn a_guest_page_names_itself_by_its_txid_only() {
        assert!(names_itself(&"ab".repeat(32)));
        assert!(!names_itself(&"AB".repeat(32)) && !names_itself("ab") && !names_itself(&"zz".repeat(32)) && !names_itself(""));
        // unbekannte Seite: Kotia (MoonBrix); die Ketten mit @names sind nur tARC und tPEP
        assert_eq!(of_page(&"ab".repeat(32)), "kot");
        assert!(is_app_net("test") && is_app_net("arctest") && !is_app_net("kot") && !is_app_net("main"));
    }
}
