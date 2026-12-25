//! Ein Befehl als JSON, so wie die Seite ihn zeigt. Mengen und Preise als Text (JavaScript kann keine 64 Bit), Namen von
//! TLDs klein und Ticker gross, wie der Knoten sie fuehrt.

use arcade_chain::params::ChainParams;
use arcade_chain::Tx;
use serde_json::{json, Value};

use crate::addr::address_of;
use crate::cmd::{id_hex, Cmd, Id, What, APP_RIGHTS};
use crate::extract;
use crate::wire::{ip_text, Addr};

fn id(x: &Id) -> Value {
    if *x == [0; 32] { Value::Null } else { json!(id_hex(x)) }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn prices(p: &[(u8, u64)]) -> Value {
    p.iter().map(|(from, n)| json!([from, n.to_string()])).collect()
}

/// Der Befehl einer Transaktion: (Nummer, Inhalt); Err = warum er sich nicht lesen laesst
pub fn command(p: &ChainParams, mono_ref: bool, tx: &Tx) -> Result<(u64, Value), String> {
    let (_, payload) = extract::payload(tx).ok_or("no MoonBrix command in this transaction")??;
    let c = Cmd::parse(&payload, mono_ref)?;
    Ok((c.op(), fields(p, &c)))
}

pub fn fields(p: &ChainParams, c: &Cmd) -> Value {
    // eine Art Adresse, die es auf der Kette nicht gibt, lehnt der Knoten ab; hier steht sie dann als Skript
    let to = |a: &Addr| address_of(p, &a.script()).map_or_else(|| format!("script {}", hex(&a.script())), |x| x.1);
    let low = |t: &str| t.to_ascii_lowercase();
    let up = |t: &str| t.to_ascii_uppercase();
    let n = |x: &u64| x.to_string();
    match c {
        Cmd::Activate { text, genesis, fee_addr, prices: list, mono, message } => {
            json!({"text": text, "genesis": id(genesis), "fee": fee_addr, "prices": prices(list), "mono": mono.as_ref().map(id_hex), "message": message})
        }
        Cmd::SetFees { fee_addr, prices: list } => json!({"fee": fee_addr, "prices": prices(list)}),
        Cmd::TldClaim { tld, mode, message } => json!({"tld": low(tld), "mode": mode, "message": message}),
        Cmd::TldGive { tld, to: a } | Cmd::ListAdd { tld, to: a } | Cmd::ListRemove { tld, to: a } => json!({"tld": low(tld), "to": to(a)}),
        Cmd::ListMode { tld, mode } => json!({"tld": low(tld), "mode": mode}),
        Cmd::ListClear { tld } => json!({"tld": low(tld)}),
        Cmd::IpLimit { tld, limit } => json!({"tld": low(tld), "limit": n(limit)}),
        Cmd::IpClaim { tld, ip } => json!({"tld": low(tld), "ip": ip_text(*ip)}),
        Cmd::IpGive { tld, ip, to: a } => json!({"tld": low(tld), "ip": ip_text(*ip), "to": to(a)}),
        Cmd::IpName { tld, ip, name } => json!({"tld": low(tld), "ip": ip_text(*ip), "name": low(name)}),
        Cmd::MsgKey { tld, ip, key } => json!({"tld": low(tld), "ip": ip_text(*ip), "key": hex(key)}),
        Cmd::Inscribe { mime, name, data } => json!({"mime": mime, "name": name, "size": data.len()}),
        Cmd::Part { data } => json!({"size": data.len()}),
        Cmd::Meta { next, parts, head } => {
            let mut v = json!({"next": id(next), "parts": parts.iter().map(id_hex).collect::<Vec<_>>()});
            if let Some((mime, name, sha)) = head {
                v["mime"] = json!(mime);
                v["name"] = json!(name);
                v["sha"] = json!(hex(sha));
            }
            v
        }
        Cmd::Folder { tld, ip, path } | Cmd::FileDelete { tld, ip, path } | Cmd::FolderDelete { tld, ip, path } => json!({"tld": low(tld), "ip": ip_text(*ip), "path": path}),
        Cmd::File { tld, ip, path, id: x } => json!({"tld": low(tld), "ip": ip_text(*ip), "path": path, "id": id(x)}),
        Cmd::Move { tld, ip, path, to } => json!({"tld": low(tld), "ip": ip_text(*ip), "path": path, "new_path": to}),
        Cmd::PropCreate { tld, ip, kind, name, ticker, supply } => {
            json!({"tld": low(tld), "ip": ip_text(*ip), "kind": kind, "name": name, "ticker": up(ticker), "supply": supply.as_ref().map(n)})
        }
        Cmd::TokenSend { ticker, amount, to: a } => json!({"ticker": up(ticker), "amount": n(amount), "to": to(a)}),
        Cmd::Mint { ticker, amount } => json!({"ticker": up(ticker), "amount": n(amount)}),
        // der Text ist verschluesselt: hier steht nur, wie lang er ist
        Cmd::Message { tld, ip, cipher } => json!({"tld": low(tld), "ip": ip_text(*ip), "size": cipher.len()}),
        Cmd::Wallets { set, proofs } => json!({"set": n(set), "proofs": proofs.iter().map(|(coin, a, _)| json!([coin, a])).collect::<Vec<_>>()}),
        Cmd::SwapOffer { x, n: give, y, m, dmin, key: _, exp } => json!({"x": x, "n": n(give), "y": y, "m": n(m), "dmin": dmin, "exp": n(exp)}),
        Cmd::SwapTake { offer, d, lock, .. } => json!({"offer": id(offer), "d": d, "lock": id(lock)}),
        Cmd::SwapCancel { offer } => json!({"offer": id(offer)}),
        Cmd::App { tld, ip, name, about, version, genre, players, play, cover, icon, rights } => json!({
            "tld": low(tld), "ip": ip_text(*ip), "name": name, "about": about, "version": version, "genre": genre, "players": players,
            "play": id(play), "cover": id(cover), "icon": id(icon), "rights": right_names(*rights)}),
        Cmd::NftMint { ticker, grant } => json!({"ticker": up(ticker), "grant": grant}),
        Cmd::NftSend { ticker, from, last, to: a } => json!({"ticker": up(ticker), "first": n(from), "last": n(last), "to": to(a)}),
        Cmd::NftData { ticker, id, field, text } => json!({"ticker": up(ticker), "first": n(id), "last": n(id), "field": field, "text": text}),
        Cmd::Sell { replaces, ticker, what, price, window } => {
            let mut v = json!({"replaces": id(replaces), "ticker": up(ticker), "price": n(price), "window": window});
            match what {
                What::Amount(a) => v["amount"] = json!(n(a)),
                What::Nfts(a, b) => {
                    v["first"] = json!(n(a));
                    v["last"] = json!(n(b));
                }
            }
            v
        }
        Cmd::SellCancel { offer } => json!({"offer": id(offer)}),
        Cmd::Accept { offer, amount } => json!({"offer": id(offer), "amount": n(amount)}),
        Cmd::Pay { accept } => json!({"accept": id(accept)}),
    }
}

/// Die Rechte einer App als Namen
pub fn right_names(bits: u64) -> Vec<&'static str> {
    APP_RIGHTS.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::params::{KOTIA_MAIN, LITECOIN_TEST};

    /// Echte Transaktionen: Kotia 1a2364ef… (10 ARC gesendet) und tLTC 1fb13f00… (NFT 1 bis 2 angeboten), gekuerzt um Unterschriften
    #[test]
    fn real_payloads_read_as_the_node_reads_them() {
        let raw = |s: &str| (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect::<Vec<_>>();
        let c = Cmd::parse(&raw("4d421403415243e8070058c19042bcab817bafd7fec71c94dfd92f43e073"), true).unwrap();
        let v = fields(&KOTIA_MAIN, &c);
        assert_eq!((c.op(), &v["ticker"], &v["amount"]), (20, &json!("ARC"), &json!("1000")));
        assert!(v["to"].as_str().unwrap().starts_with('K'));
        let c = Cmd::parse(&raw("4d421f00000000000000000000000000000000000000000000000000000000000000000454415254010102b0ea012a"), false).unwrap();
        assert_eq!(fields(&LITECOIN_TEST, &c), json!({"replaces": null, "ticker": "TART", "first": "1", "last": "2", "price": "30000", "window": 42}));
    }

    #[test]
    fn a_kind_of_address_the_chain_does_not_have_is_shown_as_its_script() {
        let c = Cmd::TldGive { tld: "MoOn".into(), to: Addr::P2wpkh([7; 20]) };
        assert_eq!(fields(&LITECOIN_TEST, &c)["tld"], "moon");
        assert!(fields(&LITECOIN_TEST, &c)["to"].as_str().unwrap().starts_with("tltc1q"));
        assert!(fields(&KOTIA_MAIN, &c)["to"].as_str().unwrap().starts_with("script 0014"));
    }

    #[test]
    fn a_message_shows_only_its_length_and_an_app_its_rights() {
        let v = fields(&KOTIA_MAIN, &Cmd::Message { tld: "lwq".into(), ip: [1, 0, 0, 1], cipher: vec![1; 99] });
        assert_eq!(v, json!({"tld": "lwq", "ip": "1.0.0.1", "size": 99}));
        assert_eq!(right_names(1 | 64), vec!["wallet", "groups"]);
    }
}
