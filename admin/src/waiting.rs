//! Eigene Transaktionen, die noch auf ihren Block warten (Website-Plan 2026-12-26, Paket 2).
//!
//! * Eine Reservierung wird nie zweimal bezahlt (LW1): ist die Zahlung schon unterwegs, sagt das der Mempool unseres
//!   eigenen Knotens. Die Seite fragt danach (/api/paying), und jedes Angebot fuer eine Zahlung sieht selbst noch einmal nach
//!   (omni.rs dexpay, mbx.rs offer, ord.rs mb_offer). So gilt es auf jedem Geraet und nach jedem Neuladen.
//! * Eine zweite Aktion vor dem naechsten Block (D4): reicht das bestaetigte Geld nicht, zaehlt auch das Wechselgeld der
//!   eigenen wartenden Transaktionen. Fremde Eingaenge zaehlen nie mit: die kann ihr Absender noch zuruecknehmen.
//!
//! Gefragt wird nur der eigene Knoten der Kette; gemerkt wird nichts.

use std::collections::{HashMap, HashSet};

use arcade_chain::params::ChainParams;
use arcade_chain::Tx;
use serde_json::{json, Value};

/// Ein Aufruf am Lese-Port der Kette
pub type Ask<'a> = &'a dyn Fn(&str, Value) -> Result<Value, String>;

/// Ein Ausgang: (txid, Nummer)
type Out = (String, u32);

/// So viele wartende Transaktionen einer Adresse sehen wir hoechstens nach
const MOST: usize = 200;
/// So weit gehen wir in einer Reihe eigener wartender Transaktionen zurueck (mehr nimmt kein Mempool an)
const DEEP: usize = 25;

fn coins(ask: Ask, address: &str, with_mempool: bool) -> Result<Vec<Value>, String> {
    let r = ask("getaddresscoins", if with_mempool { json!([address]) } else { json!([address, false]) })?;
    r["coins"].as_array().or_else(|| r.as_array()).cloned().ok_or_else(|| "the index did not answer".to_string())
}

fn out_of(c: &Value) -> Option<Out> {
    Some((c["txid"].as_str()?.to_ascii_lowercase(), c["vout"].as_u64()?.try_into().ok()?))
}

fn young(c: &Value) -> bool {
    c["confirmations"].as_u64() == Some(0)
}

/// Transaktionen aus dem Mempool, jede nur einmal geholt
struct Pool<'a> {
    ask: Ask<'a>,
    p: &'a ChainParams,
    seen: HashMap<String, Option<Tx>>,
}

impl Pool<'_> {
    /// Die wartende Transaktion `txid`; None: sie wartet nicht (mehr) oder ist unbekannt
    fn get(&mut self, txid: &str) -> Option<&Tx> {
        if !self.seen.contains_key(txid) {
            let t = (self.ask)("getrawtransaction", json!([txid, 1])).ok().filter(|r| r["height"].is_null())
                .and_then(|r| hex::decode(r["hex"].as_str()?).ok()).and_then(|raw| Tx::parse_with(&raw, &self.p.format).ok())
                .filter(|t| t.txid.to_hex() == txid);
            self.seen.insert(txid.to_string(), t);
        }
        self.seen.get(txid)?.as_ref()
    }
}

fn ins(t: &Tx) -> Vec<Out> {
    t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect()
}

/// Die wartenden Transaktionen, die Coins von `from` ausgeben und an `to` zahlen
pub fn from_to(ask: Ask, p: &ChainParams, from: &str, to: &str) -> Result<Vec<Tx>, String> {
    // was auf `from` lag, bevor der Mempool es ausgab. Fehlt davon nichts, wartet auch nichts: die Coins des Empfaengers
    // (das koennen sehr viele sein) sind dann gar nicht zu holen
    let had: HashSet<Out> = coins(ask, from, false)?.iter().filter_map(out_of).collect();
    let now: HashSet<Out> = coins(ask, from, true)?.iter().filter_map(out_of).collect();
    if had.iter().all(|o| now.contains(o)) {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = Vec::new();
    for c in coins(ask, to, true)?.iter().filter(|c| young(c)) {
        if let Some((t, _)) = out_of(c).filter(|(t, _)| !ids.contains(t)) {
            ids.push(t);
        }
    }
    ids.truncate(MOST);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let own = hex::decode(crate::wallets::script_to(p, from)?).unwrap_or_default();
    let mut pool = Pool { ask, p, seen: HashMap::new() };
    let mut list = Vec::new();
    for id in ids {
        let Some(t) = pool.get(&id).cloned() else { continue };
        // ... oder Wechselgeld, das selbst noch wartet
        if ins(&t).iter().any(|i| had.contains(i) || pool.get(&i.0).and_then(|x| x.outputs.get(i.1 as usize)).is_some_and(|o| o.script_pubkey == own)) {
            list.push(t);
        }
    }
    Ok(list)
}

/// Das Wechselgeld eigener wartender Transaktionen auf `from`, das ein Befehl ausgeben darf: jeder Eingang war ein eigener,
/// freier Coin (oder wieder solches Wechselgeld). `more`: weitere eigene Adressen dieser Kette, von denen eine Zahlung auch genommen
/// haben kann (Paket 5). `mark` setzt "held" an Coins mit Inscription oder Runes (ordguard.rs)
pub fn change(ask: Ask, p: &ChainParams, from: &str, more: &[&str], mark: &dyn Fn(&mut Vec<Value>)) -> Result<Vec<Value>, String> {
    let mut list: Vec<Value> = coins(ask, from, true)?.into_iter().filter(young).collect();
    if list.is_empty() {
        return Ok(list);
    }
    list.truncate(MOST);
    let (mut own, mut free): (Vec<Vec<u8>>, HashSet<Out>) = (Vec::new(), HashSet::new());
    for a in std::iter::once(&from).chain(more) {
        let mut had = coins(ask, a, false)?;
        mark(&mut had);
        free.extend(had.iter().filter(|c| c["held"].is_null()).filter_map(out_of));
        own.push(hex::decode(crate::wallets::script_to(p, a)?).unwrap_or_default());
    }
    let mut pool = Pool { ask, p, seen: HashMap::new() };
    list.retain(|c| out_of(c).is_some_and(|o| ours(&mut pool, &o.0, &own, &mut free, 0) && free.contains(&o)));
    Ok(list)
}

/// Gibt `txid` nur freie eigene Coins aus? Dann ist auch frei, was sie an eigene Adressen zurueckgibt
fn ours(pool: &mut Pool, txid: &str, own: &[Vec<u8>], free: &mut HashSet<Out>, depth: usize) -> bool {
    let Some(t) = pool.get(txid).cloned() else { return false };
    let all = !t.inputs.is_empty() && ins(&t).iter().all(|i| free.contains(i) || (depth < DEEP && ours(pool, &i.0, own, free, depth + 1) && free.contains(i)));
    if all {
        free.extend(t.outputs.iter().enumerate().filter(|(_, o)| own.contains(&o.script_pubkey)).map(|(n, _)| (txid.to_string(), n as u32)));
    }
    all
}

/// Ist genau dieser MoonBrix-Befehl mit seiner Zahlung an `to` schon unterwegs? (die Transaktion)
pub fn same_command(ask: Ask, p: &ChainParams, from: &str, to: &str, payload: &[u8]) -> Result<Option<Tx>, String> {
    let is = |t: &Tx| t.outputs.iter().any(|o| o.script_pubkey.first() == Some(&0x6a) && o.script_pubkey.ends_with(payload));
    Ok(from_to(ask, p, from, to)?.into_iter().find(is))
}

/// Was ein zweiter Versuch zu hoeren bekommt
pub fn already(txid: &str) -> String {
    format!("This is already paid and waits for its block (transaction {txid}). Nothing was sent again.")
}

/// Was auf die eigene Adresse noch wartet, fuer eine Absage aus Geldmangel; leer, wenn nichts wartet. `counted`: eigenes
/// Wechselgeld, das schon mitgezaehlt wurde
pub fn note(coins: &[Value], counted: &[Value], unit: &str) -> String {
    let had: HashSet<Out> = counted.iter().filter_map(out_of).collect();
    let n: u64 = coins.iter().filter(|c| young(c) && !out_of(c).is_some_and(|o| had.contains(&o))).map(|c| c["sats"].as_u64().unwrap_or(0)).sum();
    if n == 0 { String::new() } else { format!(" {} {unit} on this address wait for the next block; you can use them after it.", crate::fmt_pep(n)) }
}

/// POST /api/paying: {"chain", "from", "to", "payload"?} -> {"txid", "sats"}, wenn diese Zahlung schon wartet, sonst {}.
/// Mit "payload" ein MoonBrix-Befehl (hex), ohne die Zahlung einer Omnilayer-Reservierung (Kaeufer an Verkaeufer).
pub fn api(b: &Value) -> Result<Value, String> {
    let s = |k: &str| b[k].as_str().unwrap_or("").trim().to_string();
    let (net, from, to) = (s("chain"), s("from"), s("to"));
    let port = crate::wallets::own_port(&net).ok_or("this chain is not an own node here")?;
    let p = crate::wallets::params(&net).ok_or("unknown chain")?;
    let ask = |m: &str, q: Value| crate::wallets::share_rpc(port, m, q);
    if b["payload"].is_string() {
        let payload = hex::decode(s("payload")).map_err(|_| "payload: hex")?;
        if payload.get(..2) != Some(b"MB".as_slice()) {
            return Err("payload: not a MoonBrix command".into());
        }
        let want = crate::wallets::script_to(p, &to)?;
        return Ok(same_command(&ask, p, &from, &to, &payload)?.map_or(json!({}), |t| {
            json!({"txid": t.txid.to_hex(), "sats": t.outputs.iter().filter(|o| hex::encode(&o.script_pubkey) == want).map(|o| o.value).sum::<u64>()})
        }));
    }
    let (sats, txid) = crate::omni::paying(&net, &ask, p, &from, &to)?;
    Ok(txid.map_or(json!({}), |t| json!({"txid": t, "sats": sats})))
}

/// GET /api/txstate?chain=&txid=: kennt diese Arcade die Transaktion? {"known", "height", "sure"}; ohne Hoehe wartet sie.
/// Damit sieht die Seite nach, ob eine Zahlung hinausging, wenn beim Senden die Verbindung abriss (Website-Plan 2026-12-26,
/// PB2). "sure" = false: geliehene Kette, dort kennt sie vielleicht nur ein anderer. Gesendet wird hier nie etwas.
pub fn state(net: &str, txid: &str) -> Result<Value, String> {
    crate::wallets::params(net).ok_or("unknown chain")?;
    let h = arcade_chain::Hash256::from_hex(txid).map_err(|_| "txid: 64 hex characters".to_string())?;
    let id = h.to_hex();
    let Some(port) = crate::wallets::own_port(net) else {
        let height = crate::lent::tx_height(net, &id);
        return Ok(json!({"known": height.is_some() || crate::lent::from_here(net, &id) || crate::borrow::pool_tx(net, &h).is_some(), "height": height, "sure": false}));
    };
    // arcnode gibt nur mit `true` mehr als das Rohe; bei chaind ist der zweite Wert eine Blockhoehe
    let q = if net == crate::arc::NET { json!([id, true]) } else { json!([id]) };
    let tip = || crate::wallets::share_quick(port, "getblockcount", json!([])).ok()?.as_u64();
    told(crate::wallets::share_quick(port, "getrawtransaction", q), &tip).map_err(|e| crate::wallets::plain(net, &e))
}

/// So viele Transaktionen beantwortet `states` auf einmal
const MANY: usize = 50;

/// POST /api/txstate: der Stand mehrerer eigener Transaktionen (Activity der Seite). {"states": [{chain, txid, known, height,
/// sure} oder {chain, txid, error}], "tips": {Kette: Hoehe}}; die Ketten nebeneinander: eine, die haengt, haelt keine auf
pub fn states(list: &Value) -> Value {
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for x in list.as_array().into_iter().flatten().take(MANY) {
        let (Some(net), Some(id)) = (x[0].as_str(), x[1].as_str()) else { continue };
        match by.iter_mut().find(|b| b.0 == net) {
            Some(b) => b.1.push(id.to_string()),
            None => by.push((net.to_string(), vec![id.to_string()])),
        }
    }
    let got: Vec<(String, Vec<Value>, Option<u64>)> = std::thread::scope(|s| {
        let all: Vec<_> = by.into_iter().map(|(net, ids)| s.spawn(move || {
            let l = ids.iter().map(|id| {
                let mut v = known(&net, id).unwrap_or_else(|e| json!({"error": e}));
                (v["chain"], v["txid"]) = (json!(net), json!(id));
                v
            }).collect();
            let tip = match crate::wallets::own_port(&net) {
                Some(port) if net != crate::arc::NET => crate::wallets::share_quick(port, "getblockcount", json!([])).ok().and_then(|h| h.as_u64()),
                Some(_) => crate::arc::node_height().ok(),
                None => crate::lent::height(&net).map(u64::from),
            };
            (net, l, tip)
        })).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut tips = json!({});
    for (net, _, tip) in &got {
        tips[net] = json!(tip);
    }
    json!({"states": got.into_iter().flat_map(|g| g.1).collect::<Vec<_>>(), "tips": tips})
}

/// `state` fuer eine Liste. Geliehen fragt es zuerst den Index nach einem Ausgang, der noch da ist (meist das Wechselgeld):
/// das kostet keinen Block von einem Teiler
fn known(net: &str, txid: &str) -> Result<Value, String> {
    if crate::wallets::own_port(net).is_none() {
        if let (Some(tip), Some(n)) = (crate::lent::height(net), crate::lent::confirmations(net, txid)) {
            return Ok(json!({"known": true, "height": (u64::from(tip) + 1).saturating_sub(n), "sure": true}));
        }
        // sie wartet noch: dafuer genuegt, was Teiler melden und was von hier hinausging
        let h = arcade_chain::Hash256::from_hex(txid).map_err(|_| "txid: 64 hex characters".to_string())?;
        if crate::borrow::pool_tx(net, &h).is_some() {
            return Ok(json!({"known": true, "height": null, "sure": false}));
        }
    }
    state(net, txid)
}

/// Die Antwort des eigenen Knotens: nur "No such ..." heisst unbekannt, jeder andere Fehler heisst "weiss ich gerade nicht".
/// Bei chaind ist es erst sicher, wenn sein TX-Index bis zum neuesten Block reicht: davor kann sie schon in einem Block stehen
fn told(r: Result<Value, String>, tip: &dyn Fn() -> Option<u64>) -> Result<Value, String> {
    match r {
        Ok(v) => Ok(json!({"known": true, "height": v["height"].as_u64(), "sure": true})),
        Err(e) if e.starts_with("No such") => {
            let read = e.split("the txindex is at block ").nth(1).and_then(|s| s.trim_end_matches(')').parse::<u64>().ok());
            let sure = match read {
                Some(n) => tip().is_some_and(|t| n >= t),
                None => !e.contains("needs its block height"),
            };
            Ok(json!({"known": false, "height": null, "sure": sure}))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Eine Transaktion (roh, hex) und ihre txid: Eingaenge (txid, Nummer), Ausgaenge (sat, Skript)
    pub fn tx(net: &str, spends: &[(&str, u32)], pays: &[(u64, Vec<u8>)]) -> (String, String) {
        let p = crate::wallets::params(net).unwrap();
        let mut v = 1u32.to_le_bytes().to_vec();
        if p.format.tx_time {
            v.extend(1_800_000_000u32.to_le_bytes());
        }
        v.push(spends.len() as u8);
        for (t, n) in spends {
            v.extend(arcade_chain::Hash256::from_hex(t).unwrap().0);
            v.extend(n.to_le_bytes());
            v.extend([0, 255, 255, 255, 255]);
        }
        v.push(pays.len() as u8);
        for (sats, s) in pays {
            v.extend(sats.to_le_bytes());
            v.push(s.len() as u8);
            v.extend(s);
        }
        v.extend([0; 4]);
        let t = Tx::parse_with(&v, &p.format).unwrap();
        (t.txid.to_hex(), hex::encode(v))
    }

    pub fn addr(n: u8) -> (String, Vec<u8>) {
        let p = crate::wallets::params("ltctest").unwrap();
        let a = crate::b58check(p.p2pkh_version, &[n; 20]);
        let s = hex::decode(crate::wallets::script_to(p, &a).unwrap()).unwrap();
        (a, s)
    }

    /// Ein Knoten mit diesen Coins im Index und diesen wartenden Transaktionen
    pub fn node(index: Vec<(String, String, u32, u64)>, pool: Vec<(String, String)>) -> impl Fn(&str, Value) -> Result<Value, String> {
        let p = crate::wallets::params("ltctest").unwrap();
        move |m: &str, q: Value| {
            let txs: Vec<Tx> = pool.iter().map(|(_, h)| Tx::parse_with(&hex::decode(h).unwrap(), &p.format).unwrap()).collect();
            let gone: HashSet<Out> = txs.iter().flat_map(ins).collect();
            match m {
                "getaddresscoins" => {
                    let (a, with) = (q[0].as_str().unwrap(), q[1] != false);
                    let own = hex::decode(crate::wallets::script_to(p, a).unwrap()).unwrap();
                    let mut l: Vec<Value> = index.iter().filter(|c| c.0 == a && !(with && gone.contains(&(c.1.clone(), c.2))))
                        .map(|c| json!({"txid": c.1, "vout": c.2, "sats": c.3, "confirmations": 5, "height": 9})).collect();
                    for t in txs.iter().filter(|_| with) {
                        for (n, o) in t.outputs.iter().enumerate().filter(|(n, o)| o.script_pubkey == own && !gone.contains(&(t.txid.to_hex(), *n as u32))) {
                            l.push(json!({"txid": t.txid.to_hex(), "vout": n, "sats": o.value, "confirmations": 0, "height": null}));
                        }
                    }
                    Ok(json!({"height": 10, "coins": l}))
                }
                "getrawtransaction" => pool.iter().find(|x| q[0] == x.0.as_str()).map(|x| json!({"hex": x.1, "height": null})).ok_or("No such mempool transaction".into()),
                _ => Err(format!("{m}?")),
            }
        }
    }

    #[test]
    fn a_waiting_payment_is_found_and_only_that_one() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (seller, theirs), (_, other)) = (addr(1), addr(2), addr(3));
        let c = "aa".repeat(32);
        let pay = [vec![0x6a, 5], b"MB\x22xy".to_vec()].concat();
        let index = vec![(me.clone(), c.clone(), 0, 900), (addr(3).0, "bb".repeat(32), 1, 900)];
        let quiet = node(index.clone(), vec![]);
        assert!(from_to(&quiet, p, &me, &seller).unwrap().is_empty());
        // meine Zahlung und eine fremde an denselben Verkaeufer
        let a = tx("ltctest", &[(&c, 0)], &[(0, pay.clone()), (500, theirs.clone()), (300, mine.clone())]);
        let b = tx("ltctest", &[(&"bb".repeat(32), 1)], &[(0, [vec![0x6a, 5], b"MB\x22zz".to_vec()].concat()), (500, theirs.clone()), (300, other)]);
        let busy = node(index.clone(), vec![b.clone(), a.clone()]);
        let l = from_to(&busy, p, &me, &seller).unwrap();
        assert_eq!(l.iter().map(|t| t.txid.to_hex()).collect::<Vec<_>>(), [a.0.clone()]);
        assert_eq!(same_command(&busy, p, &me, &seller, b"MB\x22xy").unwrap().unwrap().txid.to_hex(), a.0);
        assert!(same_command(&busy, p, &me, &seller, b"MB\x22zz").unwrap().is_none(), "somebody else's");
        // bezahlt aus Wechselgeld, das selbst noch wartet
        let d = tx("ltctest", &[(&a.0, 2)], &[(200, theirs)]);
        let row = node(index, vec![a.clone(), d.clone()]);
        assert_eq!(from_to(&row, p, &me, &seller).unwrap().len(), 2);
    }

    #[test]
    fn only_no_such_means_unknown() {
        let told = |r| super::told(r, &|| Some(5));
        assert_eq!(told(Ok(json!({"hex": "", "height": null}))).unwrap(), json!({"known": true, "height": null, "sure": true}));
        assert_eq!(told(Ok(json!({"hex": "", "height": 7}))).unwrap()["height"], 7);
        assert!(told(Err(crate::wallets::SILENT.into())).is_err() && told(Err("the index is still being built".into())).is_err());
        // chaind: sicher unbekannt erst, wenn sein TX-Index den neuesten Block kennt
        let no = |s: &str| json!({"known": false, "height": null, "sure": s == "sure"});
        let at = |n: u32| Err(format!("No such mempool or blockchain transaction ab (the txindex is at block {n})"));
        assert_eq!((told(at(5)).unwrap(), told(at(4)).unwrap()), (no("sure"), no("")));
        assert_eq!(super::told(at(5), &|| None).unwrap(), no(""));
        // ohne TX-Index weiss chaind es nie, arcnode ("No such transaction") immer
        assert_eq!(told(Err("No such mempool transaction ab (a confirmed one needs its block height)".into())).unwrap(), no(""));
        assert_eq!(told(Err("No such transaction".into())).unwrap(), no("sure"));
    }

    #[test]
    fn own_change_may_go_on_foreign_money_and_inscriptions_not() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (_, theirs)) = (addr(1), addr(2));
        let (c, held, foreign) = ("aa".repeat(32), "cc".repeat(32), "bb".repeat(32));
        let (second, both) = (addr(3).0, "dd".repeat(32));
        let index = vec![(me.clone(), c.clone(), 0, 900), (me.clone(), held.clone(), 0, 100), (addr(2).0, foreign.clone(), 1, 900), (second.clone(), both.clone(), 0, 300)];
        let mark = |l: &mut Vec<Value>| l.iter_mut().filter(|x| x["txid"] == "cc".repeat(32).as_str()).for_each(|x| x["held"] = json!("inscription"));
        let a = tx("ltctest", &[(&c, 0)], &[(100, theirs.clone()), (700, mine.clone())]);
        let b = tx("ltctest", &[(&a.0, 1)], &[(100, theirs.clone()), (500, mine.clone())]);
        let gift = tx("ltctest", &[(&foreign, 1)], &[(60, mine.clone())]);
        let moved = tx("ltctest", &[(&held, 0)], &[(50, theirs.clone()), (40, mine.clone())]);
        let ask = node(index.clone(), vec![a, b.clone(), gift, moved]);
        let told = |l: &[Value]| l.iter().map(|x| (x["txid"].as_str().unwrap().to_string(), x["sats"].as_u64().unwrap())).collect::<Vec<_>>();
        let l = change(&ask, p, &me, &[], &mark).unwrap();
        assert_eq!(told(&l), [(b.0, 500)]);
        // aus zwei eigenen Adressen bezahlt: eigenes Wechselgeld nur, wenn beide genannt sind
        let mix = tx("ltctest", &[(&c, 0), (&both, 0)], &[(1_000, theirs), (190, mine)]);
        let ask2 = node(index, vec![mix.clone()]);
        assert!(change(&ask2, p, &me, &[], &mark).unwrap().is_empty());
        assert_eq!(told(&change(&ask2, p, &me, &[&second], &mark).unwrap()), [(mix.0, 190)]);
        let all = coins(&ask, &me, true).unwrap();
        assert_eq!(note(&all, &[], "tLTC"), " 0.00000600 tLTC on this address wait for the next block; you can use them after it.");
        assert_eq!(note(&all, &l, "tLTC"), " 0.00000100 tLTC on this address wait for the next block; you can use them after it.", "the change counted already");
        assert_eq!(note(&[], &[], "tLTC"), "");
    }
}
