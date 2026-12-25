//! Coins von den alten Arcade-Adressen umziehen (Nutzer 2026-12-25, Plan /state/log/alte-adressen-plan-2026-12-25.md).
//!
//! Die Legacy-Arcade und arcade-v1 leiteten zu Beginn jedes Mainnet (ausser Bitcoin) ueber Dogecoins Coin-Type 3 ab, wir
//! nehmen die registrierten (wallet.js SLIP44). Mit denselben 12 Woertern liegen Coins von damals also an anderen Adressen.
//! Der Browser leitet sie ab und nennt sie hier; diese Datei sagt, was dort liegt, und baut die Transaktion, die es an
//! die neue Adresse bringt. Signiert wird im Browser, gesendet ueber /api/chainsend. Gespeichert wird nichts.
//!
//! Inschriften ziehen mit um (Vorbild v1 pathsvc.rs): Eingang i geht ganz auf Ausgang i, sats fliessen der Reihe nach, also
//! bleibt alles auf seinem Coin. Wo wir einen Ord-Index haben, gilt das fuer die Coins mit Inschrift; auf geliehenen
//! Ketten kennen wir sie nicht, dort geht JEDER Coin so. Runen gehen ohne Runestone alle an den ersten Ausgang: ein Coin
//! mit Runen reist deshalb allein (nur mit Coins fuer die Gebuehr hinter ihm).

use crate::wallets::{self, Src};
use serde_json::{json, Map, Value};
use std::collections::HashSet;

/// Adressen je Kette (8 Plaetze x 4 Arten) und Eingaenge je Transaktion
const MAX_ADDRS: usize = 40;
const MAX_COINS: usize = 100;
/// Von so vielen Coins mit Inschrift oder Runen wird der Inhalt genannt
const MAX_DETAILS: usize = 50;

/// Dogecoin Core 1.14 und seine Ableger: ein Ausgang unter 0.01 kostet 0.01 mehr Gebuehr (weicher Staub), unter 0.001
/// wird er nicht weitergeleitet (harter Staub). Dort liegen Inschriften meist auf 0.001. (v1 ordwrite.rs SOFT_DUST)
const DOGE_FAMILY: &[&str] = &["main", "doge", "lky", "wjk", "flop", "shic"];
const SOFT_DUST: u64 = 1_000_000;
const HARD_DUST: u64 = 100_000;

#[derive(Clone, Debug, PartialEq)]
struct Coin {
    txid: String,
    vout: u32,
    sats: u64,
    address: String,
    script: String,
    kind: &'static str,
    /// ordguard.rs: "" frei, sonst "inscription", "runes", "inscription and runes", "unchecked"
    held: String,
    /// bestaetigt und reif
    ripe: bool,
}

impl Coin {
    fn plain(&self) -> bool {
        self.ripe && self.held.is_empty()
    }
    fn runes(&self) -> bool {
        self.ripe && self.held.contains("runes")
    }
    fn inscribed(&self) -> bool {
        self.ripe && self.held == "inscription"
    }
    fn input(&self) -> Value {
        json!({"txid": self.txid, "vout": self.vout, "script": self.script, "amount": self.sats, "address": self.address, "kind": self.kind})
    }
}

fn kind_of(s: &[u8]) -> Option<&'static str> {
    wallets::kind_of(s).or_else(|| (s.len() == 34 && s[0] == 0x51 && s[1] == 32).then_some("taproot"))
}

/// Die genannten Adressen, geprueft: (Adresse, Skript, Art)
fn addresses(net: &str, given: &Value) -> Result<Vec<(String, Vec<u8>, &'static str)>, String> {
    let (p, _) = wallets::chain_of(net)?;
    let list = given.as_array().ok_or("addresses missing")?;
    if list.is_empty() || list.len() > MAX_ADDRS {
        return Err(format!("1 to {MAX_ADDRS} addresses"));
    }
    list.iter().map(|a| {
        let a = a.as_str().ok_or("address")?;
        let s = hex::decode(wallets::script_to(p, a)?).map_err(|_| "address")?;
        let kind = kind_of(&s).ok_or("This address type is not kept here.")?;
        Ok((a.to_string(), s, kind))
    }).collect()
}

fn coins(net: &str, addrs: &[(String, Vec<u8>, &'static str)]) -> Result<Vec<Coin>, String> {
    let names: Vec<String> = addrs.iter().map(|a| a.0.clone()).collect();
    wallets::coins_at(net, &names)?.into_iter().map(|c| {
        let at = addrs.iter().find(|a| Some(a.0.as_str()) == c["address"].as_str()).ok_or("the index answered for another address")?;
        let conf = c["confirmations"].as_u64().unwrap_or(0);
        Ok(Coin {
            txid: c["txid"].as_str().ok_or("txid")?.to_ascii_lowercase(),
            vout: c["vout"].as_u64().and_then(|v| v.try_into().ok()).ok_or("vout")?,
            sats: c["sats"].as_u64().ok_or("sats")?,
            address: at.0.clone(),
            script: hex::encode(&at.1),
            kind: at.2,
            held: c["held"].as_str().unwrap_or("").into(),
            ripe: conf > 0 && c["immature"] != true && !wallets::pegout_maturing(&c),
        })
    }).collect()
}

fn sum(cs: &[&Coin]) -> Value {
    json!({"coins": cs.len(), "sats": cs.iter().map(|c| c.sats).sum::<u64>()})
}

// ------------------------------------------------------------------ Was liegt dort

/// {chains: {ltc: [Adressen], ...}} -> je Kette, was auf den alten Adressen liegt
pub fn find(b: &Value) -> Result<Value, String> {
    let chains = b["chains"].as_object().ok_or("chains missing")?;
    if chains.len() > 12 {
        return Err("too many chains".into());
    }
    let mut out = Map::new();
    for (net, given) in chains {
        out.insert(net.clone(), look(net, given).unwrap_or_else(|e| json!({"error": e})));
    }
    Ok(json!({"chains": out}))
}

fn look(net: &str, given: &Value) -> Result<Value, String> {
    let (_, src) = wallets::chain_of(net)?;
    let addrs = addresses(net, given)?;
    let cs = coins(net, &addrs)?;
    let of = |f: &dyn Fn(&Coin) -> bool| sum(&cs.iter().filter(|c| f(c)).collect::<Vec<_>>());
    let mut v = json!({
        "unit": wallets::unit(net), "borrowed": src == Src::Borrowed, "min_rate": wallets::min_rate(net),
        "per_started_kb": DOGE_FAMILY.contains(&net),
        "plain": of(&|c| c.plain()), "inscribed": of(&|c| c.inscribed()), "runes": of(&|c| c.runes()),
        "unchecked": of(&|c| c.ripe && c.held == "unchecked"), "waiting": of(&|c| !c.ripe),
        "waiting_at": cs.iter().filter(|c| !c.ripe).map(|c| c.address.clone()).collect::<HashSet<_>>(),
        "plain_at": cs.iter().filter(|c| c.plain()).map(|c| c.address.clone()).collect::<HashSet<_>>(),
        "held": cs.iter().filter(|c| c.inscribed() || c.runes()).map(|c| json!([format!("{}:{}", c.txid, c.vout), c.held])).collect::<Vec<_>>(),
    });
    if let (Some(n), Some(port)) = (crate::ord::net(net), wallets::own_port(net)) {
        v["contents"] = contents(port, &cs);
        let t = tokens(port, n, &addrs)?;
        for k in ["omni", "omni_unread", "ltc20", "token_name", "ltc20_unread"] {
            v[k] = t[k].clone();
        }
    }
    if net == "kot" {
        if let Some(port) = wallets::own_port(net) {
            let calls: Vec<(&str, Value)> = addrs.iter().map(|a| ("mb_owner", json!([a.0]))).collect();
            let got = wallets::share_batch(port, &calls).unwrap_or_default();
            v["moonbrix"] = json!(got.into_iter().flatten().filter(|o| {
                ["ips", "tlds"].iter().any(|k| o[k].as_array().is_some_and(|l| !l.is_empty()))
            }).map(|o| json!({"address": o["address"], "shown": o["shown"], "ips": o["ips"].as_array().map_or(0, Vec::len), "tlds": o["tlds"]})).collect::<Vec<_>>());
        }
    }
    Ok(v)
}

/// Inschriften (Ids) und Runen (Namen) auf den ersten gesperrten Coins
fn contents(port: &str, cs: &[Coin]) -> Value {
    let list: Vec<&Coin> = cs.iter().filter(|c| c.inscribed() || c.runes()).take(MAX_DETAILS).collect();
    if list.is_empty() {
        return json!([]);
    }
    let calls: Vec<(&str, Value)> = list.iter().map(|c| ("ord_output", json!([format!("{}:{}", c.txid, c.vout)]))).collect();
    let got = wallets::share_batch(port, &calls).unwrap_or_default();
    json!(got.into_iter().flatten().map(|o| {
        let ids = o["inscriptions"].as_array().cloned().unwrap_or_default();
        json!({"coin": o["outpoint"], "value": o["value"], "count": ids.len(), "inscriptions": ids.iter().take(5).collect::<Vec<_>>(),
            "runes": o["runes"].as_object().map(|m| m.keys().cloned().collect::<Vec<_>>()).unwrap_or_default()})
    }).collect::<Vec<_>>())
}

/// Guthaben, die an der Adresse haengen und nicht am Coin: Omni (nur Legacy und Nested) und LTC-20
fn tokens(port: &str, n: &crate::ord::Net, addrs: &[(String, Vec<u8>, &'static str)]) -> Result<Value, String> {
    let omni_at: Vec<_> = addrs.iter().filter(|a| matches!(a.2, "legacy" | "nested")).collect();
    let (mut omni, mut unread) = (Vec::new(), false);
    let calls: Vec<(&str, Value)> = omni_at.iter().map(|a| ("omni_getallbalancesforaddress", json!([a.0]))).collect();
    for (a, r) in omni_at.iter().zip(wallets::share_batch(port, &calls)?) {
        let list = match r {
            Ok(v) => v.as_array().cloned().unwrap_or_default(),
            Err(e) if e.contains("not found") => continue,
            Err(_) => {
                unread = true;
                continue;
            }
        };
        if list.is_empty() {
            continue;
        }
        let more = wallets::share_batch(port, &[("omni_listpendingtransactions", json!([a.0])), ("omni_getnonfungibletokens", json!([a.0]))])?;
        let get = |i: usize| more.get(i).and_then(|r| r.as_ref().ok()).and_then(|v| v.as_array().cloned());
        let nft = get(1).unwrap_or_default();
        unread |= get(0).is_none() || get(1).is_none();
        omni.push(json!({"address": a.0, "kind": a.2, "pending": get(0).is_none_or(|l| !l.is_empty()),
            "tokens": list.iter().map(|t| {
                let ranges = nft.iter().find(|x| x["propertyid"] == t["propertyid"]).map(|x| x["tokens"].clone());
                json!({"propertyid": t["propertyid"], "name": t["name"], "balance": t["balance"], "reserved": t["reserved"], "frozen": t["frozen"], "nft": ranges})
            }).collect::<Vec<_>>()}));
    }
    let calls: Vec<(String, Value)> = addrs.iter().map(|a| (format!("{}address_balances", n.tokens), json!([{"address": a.0}]))).collect();
    let calls: Vec<(&str, Value)> = calls.iter().map(|(m, p)| (m.as_str(), p.clone())).collect();
    let (mut ticks, mut tick_unread) = (Vec::new(), false);
    for (a, r) in addrs.iter().zip(wallets::share_batch(port, &calls)?) {
        let Ok(r) = r else {
            tick_unread = true;
            continue;
        };
        for t in r["balances"].as_array().into_iter().flatten() {
            ticks.push(json!({"address": a.0, "tick": t["tick"], "available": t["available_balance"], "total": t["total_balance"], "decimals": t["decimals"]}));
        }
    }
    Ok(json!({"omni": omni, "omni_unread": unread, "ltc20": ticks, "token_name": n.token_name, "ltc20_unread": tick_unread}))
}

/// Ein Omni-Guthaben, das sich senden laesst: verfuegbar und nicht eingefroren
fn movable(t: &Value) -> bool {
    let some = |k: &str| t[k].as_str().is_some_and(|s| s.bytes().any(|c| (b'1'..=b'9').contains(&c)));
    some("balance") && !some("frozen")
}

/// Alte Adressen, deren Geld noch bleibt: dort liegen Omni-Token, und deren Umzug braucht einen Coin dieser Adresse
fn hold(tokens: &Value) -> HashSet<String> {
    tokens["omni"].as_array().into_iter().flatten()
        .filter(|a| a["tokens"].as_array().is_some_and(|l| l.iter().any(movable)))
        .filter_map(|a| a["address"].as_str().map(String::from)).collect()
}

// ------------------------------------------------------------------ Die Transaktion

/// Kleinster Ausgang fuer einen Coin, der ganz umzieht, und was ein Ausgang unter dem weichen Staub mehr kostet
fn least(net: &str, to: &str) -> u64 {
    if DOGE_FAMILY.contains(&net) { HARD_DUST } else { wallets::dust_hex(net, to) }
}
fn soft(net: &str, values: &[u64]) -> u64 {
    if DOGE_FAMILY.contains(&net) { values.iter().filter(|v| **v < SOFT_DUST).count() as u64 * SOFT_DUST } else { 0 }
}

/// Ein Schritt des Umzugs
#[derive(Debug)]
struct Step {
    /// "small", "runes", "coins" (eigener Index), "each" (geliehen: jeder Coin 1:1)
    what: &'static str,
    inputs: Vec<Coin>,
    values: Vec<u64>,
    /// weicher Staub: Teil der Gebuehr, der nicht nach Groesse geht
    soft: u64,
    /// Coins, die danach noch umziehen koennen
    left: usize,
}

/// `funds` der Reihe nach dazu, bis `need` und ein Rest ueber `dust` da ist: (Coins, Rest)
fn fund(funds: &[&Coin], have: u64, need: u64, dust: u64) -> Option<(Vec<Coin>, u64)> {
    let (mut total, mut took, mut enough) = (have, Vec::new(), None);
    if total == need || total >= need + dust {
        return Some((took, total - need));
    }
    if total > need {
        enough = Some(0);
    }
    for c in funds.iter().take(MAX_COINS) {
        took.push((*c).clone());
        total += c.sats;
        if total == need || total >= need + dust {
            return Some((took, total - need));
        }
        if total > need && enough.is_none() {
            enough = Some(took.len());
        }
    }
    // der Rest bleibt unter der Staubgrenze: er geht in die Gebuehr
    enough.map(|n| {
        took.truncate(n);
        (took, 0)
    })
}

/// Der naechste Schritt mit genau `fee` Gebuehr (dazu der weiche Staub). `old`: Coins der alten Adressen, `payer`: Coins der
/// neuen Adresse, `stay`: Adressen, deren freies Geld noch bleibt
fn step(net: &str, borrowed: bool, old: &[Coin], payer: &[Coin], stay: &HashSet<String>, to: &str, fee: u64) -> Result<Step, String> {
    let (dust, least) = (wallets::dust_hex(net, to), least(net, to));
    let by_size = |mut l: Vec<Coin>| {
        l.sort_by(|a, b| b.sats.cmp(&a.sats).then(a.txid.cmp(&b.txid)).then(a.vout.cmp(&b.vout)));
        l
    };
    let own: Vec<Coin> = by_size(payer.iter().filter(|c| c.plain()).cloned().collect());
    let plain: Vec<Coin> = by_size(old.iter().filter(|c| c.plain() && !stay.contains(&c.address)).cloned().collect());
    let poor = || format!("Not enough free coins for the fee: neither the old addresses nor your new address hold {} {} to spare.", crate::fmt_pep(fee), wallets::unit(net));
    if borrowed {
        // kleinste zuerst, der groesste zuletzt: von seinem Ende geht die Gebuehr
        let mut list: Vec<Coin> = plain.iter().filter(|c| c.sats >= least).cloned().collect();
        if list.is_empty() {
            return Err("Nothing to move: the coins there are too small to be sent.".into());
        }
        let last = list.remove(0);
        let left = list.len().saturating_sub(MAX_COINS - 1);
        list.drain(..left);
        list.sort_by_key(|c| c.sats);
        list.push(last);
        let mut values: Vec<u64> = list.iter().map(|c| c.sats).collect();
        let n = values.len();
        let extra = soft(net, &values);
        if values[n - 1] >= fee + extra + dust.max(SOFT_DUST * u64::from(DOGE_FAMILY.contains(&net))) {
            values[n - 1] -= fee + extra;
            return Ok(Step { what: "each", inputs: list, values, soft: extra, left });
        }
        let (more, rest) = fund(&own.iter().collect::<Vec<_>>(), 0, fee + extra, dust).ok_or_else(poor)?;
        list.extend(more);
        if rest > 0 {
            values.push(rest);
        }
        return Ok(Step { what: "each", inputs: list, values, soft: extra, left });
    }
    let funds: Vec<&Coin> = plain.iter().chain(&own).collect();
    let movable = old.iter().filter(|c| c.inscribed() || c.runes()).count() + plain.len();
    let single = |c: &Coin, what: &'static str| -> Result<Step, String> {
        let first = c.sats.max(least);
        let (more, rest) = fund(&funds, c.sats, first + fee, dust).ok_or_else(poor)?;
        let used = more.iter().filter(|m| plain.contains(m)).count();
        let mut inputs = vec![c.clone()];
        inputs.extend(more);
        let mut values = vec![first];
        if rest > 0 {
            values.push(rest);
        }
        Ok(Step { what, inputs, values, soft: 0, left: movable - 1 - used })
    };
    if let Some(c) = old.iter().find(|c| c.runes()) {
        return single(c, "runes");
    }
    if let Some(c) = old.iter().find(|c| c.inscribed() && c.sats < least) {
        return single(c, "small");
    }
    let mut inputs: Vec<Coin> = old.iter().filter(|c| c.inscribed()).take(MAX_COINS).cloned().collect();
    let mut values: Vec<u64> = inputs.iter().map(|c| c.sats).collect();
    let money: Vec<Coin> = plain.iter().take(MAX_COINS - inputs.len()).cloned().collect();
    if inputs.is_empty() && money.is_empty() {
        return Err("Nothing to move right now.".into());
    }
    let left = movable - inputs.len() - money.len();
    let have: u64 = money.iter().map(|c| c.sats).sum();
    let alone = inputs.is_empty();
    inputs.extend(money);
    if have >= fee + dust {
        values.push(have - fee);
    } else if alone {
        return Err(format!("The free coins there ({} {}) are worth less than the fee – nothing to move.", crate::fmt_pep(have), wallets::unit(net)));
    } else {
        let (more, rest) = fund(&own.iter().collect::<Vec<_>>(), have, fee, dust).ok_or_else(poor)?;
        inputs.extend(more);
        if rest > 0 {
            values.push(rest);
        }
    }
    Ok(Step { what: "coins", inputs, values, soft: 0, left })
}

/// {chain, addresses, to, fee} -> Angebot fuer den naechsten Schritt. `to`: die neue Adresse des Kontos (LTC, DGB: Native
/// SegWit, sonst Legacy); reicht das Geld der alten Adressen nicht fuer die Gebuehr, zahlen freie Coins von dort
pub fn offer(app: &crate::App, account: &str, b: &Value) -> Result<Value, String> {
    let net = b["chain"].as_str().unwrap_or("");
    let (p, src) = wallets::chain_of(net)?;
    let old_at = addresses(net, &b["addresses"])?;
    let new_at = addresses(net, &json!([b["to"]]))?;
    let want = if p.format.segwit && p.bech32_hrp.is_some() { "native" } else { "legacy" };
    if new_at[0].2 != want || old_at.iter().any(|a| a.0 == new_at[0].0) {
        return Err("The new address must be this account's own receiving address.".into());
    }
    let to = hex::encode(&new_at[0].1);
    let stay = match (crate::ord::net(net), wallets::own_port(net)) {
        (Some(n), Some(port)) => {
            let t = tokens(port, n, &old_at)?;
            if t["omni_unread"] == true {
                return Err("Omni does not answer right now – try again in a moment (tokens there would lose their coin).".into());
            }
            hold(&t)
        }
        _ => HashSet::new(),
    };
    let s = step(net, src == Src::Borrowed, &coins(net, &old_at)?, &coins(net, &new_at)?, &stay, &to, b["fee"].as_u64().unwrap_or(0))?;
    let fee = s.inputs.iter().map(|c| c.sats).sum::<u64>() - s.values.iter().sum::<u64>();
    let segwit = s.inputs.iter().any(|c| c.kind != "legacy");
    let mut tx = json!({"version": if segwit { 2 } else { 1 }, "locktime": 0, "inputs": s.inputs.iter().map(Coin::input).collect::<Vec<_>>(),
        "outputs": s.values.iter().map(|v| json!({"value": v, "script": to})).collect::<Vec<_>>(), "fee": fee, "chain": net, "kind": "old"});
    if p.format.tx_time {
        tx["time"] = json!(crate::now());
    }
    let id = wallets::store_offer(app, net, &tx, account);
    Ok(json!({"offer": id, "tx": tx, "step": s.what, "soft": s.soft, "left": s.left, "stay": stay, "unit": wallets::unit(net), "testnet": wallets::is_testnet(net)}))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TO: &str = "0014d0c4a3ef09e997b6e99e397e518fe3e41a118ca1";
    const TO_PEP: &str = "76a914d0c4a3ef09e997b6e99e397e518fe3e41a118ca188ac";

    fn c(n: u8, sats: u64, held: &str) -> Coin {
        Coin { txid: format!("{n:02x}").repeat(32), vout: 0, sats, address: format!("old{}", n % 2), script: String::new(), kind: "legacy", held: held.into(), ripe: true }
    }
    fn go(net: &str, borrowed: bool, old: &[Coin], own: &[Coin], fee: u64) -> Result<Step, String> {
        let to = if net == "main" { TO_PEP } else { TO };
        let s = step(net, borrowed, old, own, &HashSet::new(), to, fee)?;
        let (i, o): (u64, u64) = (s.inputs.iter().map(|c| c.sats).sum(), s.values.iter().sum());
        assert!(i - o >= fee + s.soft, "at least the asked fee");
        assert!(i - o < fee + s.soft + wallets::dust_hex(net, to), "never more than dust on top");
        Ok(s)
    }
    fn ids(s: &Step) -> Vec<u8> {
        s.inputs.iter().map(|c| u8::from_str_radix(&c.txid[..2], 16).unwrap()).collect()
    }

    /// Wo ein sat eines Eingangs landet: (Ausgang, Stelle), wie Ord rechnet
    fn sat(s: &Step, input: usize, offset: u64) -> Option<(usize, u64)> {
        let mut at = s.inputs[..input].iter().map(|c| c.sats).sum::<u64>() + offset;
        for (n, v) in s.values.iter().enumerate() {
            if at < *v {
                return Some((n, at));
            }
            at -= v;
        }
        None
    }

    #[test]
    fn inscribed_coins_go_whole_and_first_the_money_pays() {
        let s = go("ltc", false, &[c(1, 500_000, ""), c(2, 10_000, "inscription"), c(3, 9_000, "inscription"), c(4, 70_000, "")], &[c(9, 1_000_000, "")], 600).unwrap();
        assert_eq!((s.what, ids(&s), s.values.clone(), s.left), ("coins", vec![2, 3, 1, 4], vec![10_000, 9_000, 569_400], 0));
        for i in 0..2 {
            assert_eq!((sat(&s, i, 0), sat(&s, i, 8_999)), (Some((i, 0)), Some((i, 8_999))), "every sat stays on its own coin");
        }
        // kein Geld dort: die neue Adresse zahlt, hinter den Inschriften
        let s = go("ltc", false, &[c(2, 10_000, "inscription"), c(4, 100, "")], &[c(8, 5_000, ""), c(9, 90_000, "")], 600).unwrap();
        assert_eq!((ids(&s), s.values.clone()), (vec![2, 4, 9], vec![10_000, 89_500]));
        assert!(go("ltc", false, &[c(2, 10_000, "inscription")], &[], 600).unwrap_err().contains("Not enough free coins"));
        assert!(go("ltc", false, &[c(4, 100, "")], &[c(9, 90_000, "")], 600).unwrap_err().contains("less than the fee"), "dust is not moved at a loss");
    }

    #[test]
    fn runes_travel_alone_and_come_first() {
        let old = [c(1, 500_000, ""), c(2, 10_000, "inscription"), c(3, 10_000, "runes"), c(4, 10_000, "inscription and runes")];
        let s = go("ltc", false, &old, &[], 400).unwrap();
        assert_eq!((s.what, ids(&s), s.values.clone(), s.left), ("runes", vec![3, 1], vec![10_000, 499_600], 2));
        let s = go("ltc", false, &old[3..], &[c(9, 50_000, "")], 400).unwrap();
        assert_eq!((s.what, ids(&s), s.values.clone()), ("runes", vec![4, 9], vec![10_000, 49_600]));
    }

    #[test]
    fn a_coin_under_the_dust_limit_is_filled_up() {
        let s = go("ltc", false, &[c(1, 500_000, ""), c(2, 546, "inscription"), c(3, 10_000, "inscription")], &[], 400).unwrap();
        assert_eq!((s.what, ids(&s), s.values.clone()), ("small", vec![2, 1], vec![2_940, 497_206]));
        assert_eq!(sat(&s, 0, 545), Some((0, 545)));
    }

    #[test]
    fn what_is_not_ripe_checked_or_free_stays() {
        let mut young = c(5, 80_000, "");
        young.ripe = false;
        let s = go("ltc", false, &[young.clone(), c(1, 500_000, ""), c(3, 10_000, "unchecked")], &[], 400).unwrap();
        assert_eq!(ids(&s), [1]);
        assert!(go("ltc", false, &[young, c(3, 10_000, "unchecked")], &[], 400).is_err());
        // Omni-Token an "old1": dessen Geld bleibt, die Inschrift dort geht
        let stay = HashSet::from(["old1".to_string()]);
        let s = step("ltc", false, &[c(1, 500_000, ""), c(2, 90_000, ""), c(3, 10_000, "inscription")], &[], &stay, TO, 400).unwrap();
        assert_eq!((ids(&s), s.values), (vec![3, 2], vec![10_000, 89_600]));
    }

    #[test]
    fn on_a_borrowed_chain_every_coin_goes_whole() {
        // PEP: 0.001-Ausgaenge (Doginals) kosten je 0.01 mehr, der groesste zahlt an seinem Ende
        let old = [c(1, 5_000_000_000, ""), c(2, 100_000, ""), c(3, 2_000_000, ""), c(4, 99_999, "")];
        let s = go("main", true, &old, &[], 100_000).unwrap();
        assert_eq!((s.what, ids(&s), s.values.clone(), s.soft), ("each", vec![2, 3, 1], vec![100_000, 2_000_000, 4_998_900_000], 1_000_000));
        for i in 0..3 {
            assert_eq!(sat(&s, i, 0), Some((i, 0)));
        }
        // nur kleine: ein Coin der neuen Adresse zahlt, hinter allen
        let s = go("main", true, &old[1..3], &[c(9, 900_000_000, "")], 100_000).unwrap();
        assert_eq!((ids(&s), s.values.clone()), (vec![2, 3, 9], vec![100_000, 2_000_000, 898_900_000]));
        // DGB hat keinen weichen Staub
        let s = go("dgb", true, &[c(1, 10_000, ""), c(2, 9_000_000, "")], &[], 40_000).unwrap();
        assert_eq!((ids(&s), s.values.clone(), s.soft), (vec![1, 2], vec![10_000, 8_960_000], 0));
        assert!(go("dgb", true, &[c(1, 10_000, "")], &[], 40_000).is_err());
    }

    #[test]
    fn many_coins_go_in_parts() {
        let many = |held: &str| (0..150u8).map(|n| c(n, 100_000 + u64::from(n), held)).collect::<Vec<_>>();
        let s = go("ltc", false, &many(""), &[], 9_000).unwrap();
        assert_eq!((s.inputs.len(), s.values.len(), s.left), (100, 1, 50));
        let s = go("ltc", false, &many("inscription"), &[c(200, 9_000_000, "")], 9_000).unwrap();
        assert_eq!((s.inputs.len(), s.values.len(), s.left), (101, 101, 50));
        let s = go("dgb", true, &many(""), &[], 90_000).unwrap();
        assert_eq!((s.inputs.len(), s.values.len(), s.left), (100, 100, 50));
        assert_eq!(s.values[..99], s.inputs[..99].iter().map(|c| c.sats).collect::<Vec<_>>()[..]);
    }

    #[test]
    fn money_waits_only_for_tokens_that_can_move() {
        let t = |b: &str, f: &str| json!({"omni": [{"address": "A", "tokens": [{"balance": b, "frozen": f}]}]});
        assert_eq!(hold(&t("0.00000001", "0.00000000")), HashSet::from(["A".to_string()]));
        assert!(hold(&t("0.00000000", "0.00000000")).is_empty() && hold(&t("5", "5")).is_empty());
    }
}
