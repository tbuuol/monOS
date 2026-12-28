//! Unser eigener Index geliehener Ketten: lentd auf dieser Box (chaind/lentd), Coins und Transaktionen aus Bloecken, die
//! mindestens drei Arcades gleich nennen und die dort einzeln geprueft sind. Plan "Eigene Knoten" Schritt 7 (Nutzer
//! 2026-12-22: "Wallet und Swaps je Kette umstellen, sobald ihr Index fertig ist; Unbestaetigte Tx und Senden weiter ueber
//! die Teiler").
//!
//! Alles hier antwortet nur, wenn lentd diese Kette bis zur Spitze gelesen hat (sonst sagt er -28). None heisst: unser
//! Index ist nicht (ganz) da. Coins, Kontostaende und wo eine Transaktion steht, fragen wir dann auch keinen anderen
//! (Nutzer 2026-12-24: "wir nehmen auch keine Index Daten an"); nur Hoehen und Block-Kennungen nennen weiter die Teiler.

use arcade_chain::{Hash256, Tx};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// So lange zaehlt ein Coin, den wir selbst gerade ausgegeben haben, als weg, auch wenn kein Teiler die Transaktion meldet
const SENT_KEEP: u64 = 3600;

#[cfg(not(test))]
fn port() -> Option<String> {
    Some("127.0.0.1:47730".into())
}
/// Tests fragen nie den laufenden lentd, nur ihren eigenen
#[cfg(test)]
fn port() -> Option<String> {
    tests::PORT.with(|p| p.borrow().clone())
}

fn many(net: &str, calls: &[(&str, Value)]) -> Option<Vec<Result<Value, String>>> {
    crate::wallets::post_batch(&port()?, &format!("/{net}"), calls).ok()
}

fn one(net: &str, method: &str, params: Value) -> Option<Value> {
    many(net, &[(method, params)])?.pop()?.ok()
}

/// Was lentd ueber diese Kette sagt (GET /status: height, top, state, why, pct, sharers, need); 2 s gemerkt
#[cfg(not(test))]
fn told(net: &str) -> Result<Value, String> {
    static T: Mutex<Option<(std::time::Instant, Value)>> = Mutex::new(None);
    let mut g = T.lock().unwrap();
    if g.as_ref().is_none_or(|(at, _)| at.elapsed().as_secs() >= 2) {
        *g = Some((std::time::Instant::now(), crate::wallets::fetch(&port().ok_or("no lentd")?, "/status")?));
    }
    Ok(g.as_ref().unwrap().1[net].clone())
}
#[cfg(test)]
fn told(_net: &str) -> Result<Value, String> {
    tests::TOLD.with(|t| t.borrow().clone()).ok_or_else(|| "no lentd".into())
}

/// Warum unser Index dieser Kette gerade nicht weiterliest oder noch nicht fertig ist, als Satz fuer den Nutzer, und bis zu
/// welchem Block er reicht; None: alles in Ordnung (Website-Plan 2026-12-26, K4: ein alter Stand sieht nicht frisch aus)
pub fn why(net: &str) -> Option<(String, u64)> {
    let name = crate::wallets::params(net).map_or("This chain", |p| p.name);
    let Ok(s) = told(net) else {
        return Some((format!("{name} is not answering on this arcade right now. Your coins are safe, please try again in a minute."), 0));
    };
    let n = |k: &str| s[k].as_u64().unwrap_or(0);
    let (h, top, sharers, need) = (n("height"), n("top"), n("sharers"), n("need"));
    let one = sharers == 1;
    Some((match s["state"].as_str()? {
        "off" => format!("Borrowing {name} is switched off on this arcade."),
        _ if sharers < need => format!("Only {sharers} arcade{} {name} right now, {need} are needed. New blocks come as soon as there are enough again.", if one { " shares" } else { "s share" }),
        // lentd antwortet bis zu 6 Bloecke hinter der Spitze (MAX_LAG)
        _ if h == 0 || h + 6 < top => format!("This arcade is still reading {name}: block {h} of {top}. The balance shows up as soon as it is complete."),
        "waiting" => format!("The arcades that share {name} do not agree on the newest block yet. It goes on by itself."),
        _ => return None,
    }, h))
}

/// Ein bestaetigter, nicht ausgegebener Coin
#[derive(Clone, Debug, PartialEq)]
pub struct Coin {
    pub txid: String,
    pub vout: u32,
    pub sats: u64,
    pub height: u64,
    pub confirmations: u64,
    pub coinbase: bool,
}

/// Die Coins dieser Adressen, in ihrer Reihenfolge; None: der Index dieser Kette ist nicht (ganz) da
pub fn coins(net: &str, addresses: &[String]) -> Option<Vec<Vec<Coin>>> {
    let r = one(net, "getaddresscoins", json!([addresses]))?;
    let mut by: HashMap<&str, Vec<Coin>> = HashMap::new();
    for c in r["coins"].as_array()? {
        by.entry(c["address"].as_str()?).or_default().push(Coin {
            txid: c["txid"].as_str()?.into(),
            vout: c["vout"].as_u64()?.try_into().ok()?,
            sats: c["sats"].as_u64()?,
            height: c["height"].as_u64()?,
            confirmations: c["confirmations"].as_u64()?,
            coinbase: c["coinbase"] == true,
        });
    }
    Some(addresses.iter().map(|a| by.get(a.as_str()).cloned().unwrap_or_default()).collect())
}

/// Wert und Zahl der Coins einer Adresse, ohne die Liste (bei sehr vielen Coins viel schneller)
pub fn balance(net: &str, address: &str) -> Option<(u64, u64)> {
    let r = one(net, "getaddressbalance", json!([address]))?;
    Some((r["sats"].as_u64()?, r["coins"].as_u64()?))
}

/// Die Hoehe, bis zu der gelesen ist (nur an der Spitze)
pub fn height(net: &str) -> Option<u32> {
    // gettxout prueft dort, ob der Index an der Spitze ist; getblockcount allein nennt auch einen halben Stand
    let a = many(net, &[("gettxout", json!(["00".repeat(32), 0])), ("getblockcount", json!([]))])?;
    a[0].as_ref().ok()?;
    a[1].as_ref().ok()?.as_u64()?.try_into().ok()
}

/// Der Block an `h`, einer der letzten 300: mindestens drei Arcades nannten ihn, und er haengt an unserem Index
pub fn block_id(net: &str, h: u32) -> Option<Hash256> {
    Hash256::from_hex(one(net, "getblockhash", json!([h]))?.as_str()?).ok()
}

/// In welchem Block eine Transaktion steht (lentd holt ihn dafuer noch einmal und sieht nach)
pub fn tx_height(net: &str, txid: &str) -> Option<u32> {
    one(net, "getrawtransaction", json!([txid]))?["height"].as_u64()?.try_into().ok()
}

/// Eine bestaetigte Transaktion und ihr Block (lentd nennt ihn und holt ihn noch einmal)
pub fn tx(net: &str, txid: &str) -> Option<(u32, Vec<u8>)> {
    let r = one(net, "getrawtransaction", json!([txid]))?;
    Some((r["height"].as_u64()?.try_into().ok()?, hex::decode(r["hex"].as_str()?).ok()?))
}
pub fn raw_tx(net: &str, txid: &str) -> Option<Vec<u8>> {
    tx(net, txid).map(|t| t.1)
}

/// Sind diese Ausgaenge verbraucht (in einem Block)? None: der Index ist nicht da
pub fn spent(net: &str, txid: &str, vouts: usize) -> Option<Vec<bool>> {
    let calls: Vec<(&str, Value)> = (0..vouts).map(|n| ("gettxout", json!([txid, n]))).collect();
    many(net, &calls)?.into_iter().map(|r| Some(r.ok()?.is_null())).collect()
}

/// Bestaetigungen einer Transaktion, von der eine der ersten vier Ausgaben noch nicht ausgegeben ist
pub fn confirmations(net: &str, txid: &str) -> Option<u64> {
    let calls: Vec<(&str, Value)> = (0..4).map(|n| ("gettxout", json!([txid, n]))).collect();
    many(net, &calls)?.into_iter().find_map(|r| r.ok()?["confirmations"].as_u64())
}

// ------------------------------------------------------------------ was noch in keinem Block steht

/// Eine Transaktion von hier, die ueber die Teiler hinausging
struct Gone {
    net: String,
    txid: String,
    at: u64,
    /// was sie ausgibt: (txid, Nummer)
    spends: Vec<(String, u32)>,
    /// was sie zahlt: (Skript, sat), in der Reihenfolge ihrer Ausgaenge
    pays: Vec<(Vec<u8>, u64)>,
}
impl Gone {
    fn fresh(&self) -> bool {
        self.at + SENT_KEEP > crate::now()
    }
}
fn sent_list() -> &'static Mutex<Vec<Gone>> {
    static S: OnceLock<Mutex<Vec<Gone>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Eine Transaktion ging gerade ueber die Teiler hinaus: ihre Eingaenge sind weg, und ihr Wechselgeld ist unterwegs, bevor
/// sie in einem Block steht
pub fn sent(net: &str, t: &Tx) {
    let txid = t.txid.to_hex();
    let mut g = sent_list().lock().unwrap();
    g.retain(|x| x.fresh() && !(x.net == net && x.txid == txid));
    g.push(Gone {
        net: net.into(),
        txid,
        at: crate::now(),
        spends: t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect(),
        pays: t.outputs.iter().map(|o| (o.script_pubkey.clone(), o.value)).collect(),
    });
}

/// Was unsere noch wartenden Transaktionen an diese Skripte zurueckzahlen, je Skript: (txid, Nummer, sat). Ob eine noch
/// wartet, sagt unser eigener Index: ihr erster Eingang ist dort noch nicht ausgegeben. Danach stehen ihre Ausgaenge dort.
pub fn coming(net: &str, scripts: &[&[u8]]) -> Vec<Vec<(String, u32, u64)>> {
    let mut out = vec![Vec::new(); scripts.len()];
    let list: Vec<(String, (String, u32), Vec<(Vec<u8>, u64)>)> = sent_list().lock().unwrap().iter()
        .filter(|x| x.net == net && x.fresh() && x.pays.iter().any(|p| scripts.contains(&p.0.as_slice())))
        .filter_map(|x| Some((x.txid.clone(), x.spends.first()?.clone(), x.pays.clone()))).collect();
    if list.is_empty() {
        return out;
    }
    let calls: Vec<(&str, Value)> = list.iter().map(|x| ("gettxout", json!([x.1 .0, x.1 .1]))).collect();
    let Some(there) = many(net, &calls) else { return out };
    for ((txid, first, pays), a) in list.into_iter().zip(there) {
        // ihr Eingang ist noch da - oder selbst Wechselgeld einer wartenden Transaktion von hier
        let waits = a.is_ok_and(|v| !v.is_null()) || ours_waits(net, &first.0);
        for (n, (s, sats)) in pays.into_iter().enumerate().filter(|_| waits) {
            if let Some(k) = scripts.iter().position(|x| *x == s.as_slice()) {
                if !leaving(net, &txid, n as u32) {
                    out[k].push((txid.clone(), n as u32, sats));
                }
            }
        }
    }
    out
}

/// Ging diese Transaktion von hier ueber die Teiler hinaus (die letzte Stunde)?
pub fn from_here(net: &str, txid: &str) -> bool {
    sent_list().lock().unwrap().iter().any(|x| x.net == net && x.txid == txid && x.fresh())
}

/// Ist `txid` selbst eine Transaktion von hier, die noch in keinem Block steht?
fn ours_waits(net: &str, txid: &str) -> bool {
    sent_list().lock().unwrap().iter().any(|x| x.net == net && x.fresh() && x.txid == txid) && spent(net, txid, 1).is_none_or(|s| s == [true]) && tx_height(net, txid).is_none()
}

/// Ist dieser Coin schon in einer wartenden Transaktion ausgegeben: einer von hier, oder einer, die mindestens zwei Teiler
/// melden (einer allein kann keinen Coin verstecken)
pub fn leaving(net: &str, txid: &str, vout: u32) -> bool {
    if sent_list().lock().unwrap().iter().any(|x| x.net == net && x.fresh() && x.spends.iter().any(|s| s.0 == txid && s.1 == vout)) {
        return true;
    }
    Hash256::from_hex(txid).is_ok_and(|t| crate::borrow::pool_spends(net, &t, vout) >= 2)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};

    thread_local! {
        pub static PORT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
        /// was lentd ueber seine Kette sagt (`told`)
        pub static TOLD: std::cell::RefCell<Option<Value>> = const { std::cell::RefCell::new(None) };
    }

    #[test]
    fn a_borrowed_chain_that_rests_says_why() {
        let say = |v: Value| { TOLD.with(|t| *t.borrow_mut() = Some(v)); why("doge") };
        let s = |state: &str, h: u64, sharers: u64| json!({"height": h, "top": 100, "state": state, "why": "x", "sharers": sharers, "need": 3});
        assert!(why("doge").unwrap().0.contains("is not answering"), "no lentd at all");
        assert_eq!(say(s("done", 100, 4)), None);
        assert_eq!(say(s("fetching", 97, 3)), None, "on its way to the newest block");
        assert_eq!(say(s("waiting", 100, 2)), Some(("Only 2 arcades share Dogecoin right now, 3 are needed. New blocks come as soon as there are enough again.".into(), 100)));
        assert_eq!(say(s("fetching", 40, 3)), Some(("This arcade is still reading Dogecoin: block 40 of 100. The balance shows up as soon as it is complete.".into(), 40)));
        assert_eq!(say(s("waiting", 99, 3)).unwrap().0, "The arcades that share Dogecoin do not agree on the newest block yet. It goes on by itself.");
        assert_eq!(say(s("off", 99, 0)).unwrap().0, "Borrowing Dogecoin is switched off on this arcade.");
    }

    /// Eigenes Wechselgeld auf einer geliehenen Kette bleibt sichtbar, bis es im Block und damit im Index steht
    #[test]
    fn own_change_stays_visible_until_its_block() {
        let first = "a7".repeat(32);
        let (mine, theirs) = (vec![0x51u8, 1], vec![0x51u8, 2]);
        let (id, raw) = crate::waiting::tests::tx("dgb", &[(&first, 0)], &[(100, theirs.clone()), (700, mine.clone())]);
        let p = crate::wallets::params("dgb").unwrap();
        sent("dgb", &Tx::parse_with(&hex::decode(raw).unwrap(), &p.format).unwrap());
        let (id2, raw2) = crate::waiting::tests::tx("dgb", &[(&id, 1)], &[(650, mine.clone())]);
        // der erste Eingang ist noch da: sie wartet; ihre Ausgaenge kennt der Index noch nicht
        let f1 = first.clone();
        fake(move |_, m, p| match m {
            "gettxout" => Ok(if p[0] == f1.as_str() { json!({"sats": 800, "confirmations": 9}) } else { Value::Null }),
            _ => Err((-5, "no")),
        });
        assert_eq!(coming("dgb", &[&mine]), [vec![(id.clone(), 1, 700)]]);
        assert_eq!(coming("dgb", &[&theirs, &[9]]), [vec![(id.clone(), 0, 100)], vec![]]);
        // das Wechselgeld gleich weiter ausgegeben: nur das neue zaehlt
        sent("dgb", &Tx::parse_with(&hex::decode(raw2).unwrap(), &p.format).unwrap());
        assert_eq!(coming("dgb", &[&mine]), [vec![(id2, 0, 650)]]);
        // im Block: der Eingang ist weg, die Ausgaenge stehen im Index
        fake(|_, m, _| if m == "gettxout" { Ok(Value::Null) } else { Ok(json!({"height": 7, "hex": ""})) });
        assert_eq!(coming("dgb", &[&mine]), [vec![]]);
        sent_list().lock().unwrap().retain(|x| x.net != "dgb");
    }

    /// Ein lentd fuer diesen Test: antwortet auf jeden Aufruf mit `f(Pfad, Methode, Parameter)`
    pub fn fake(f: impl Fn(&str, &str, &Value) -> Result<Value, (i64, &'static str)> + Send + 'static) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        PORT.with(|p| *p.borrow_mut() = Some(l.local_addr().unwrap().to_string()));
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut b = Vec::new();
                let mut buf = [0u8; 4096];
                let (head, len) = loop {
                    let n = s.read(&mut buf).unwrap();
                    b.extend_from_slice(&buf[..n]);
                    if let Some(at) = b.windows(4).position(|w| w == b"\r\n\r\n") {
                        let h = String::from_utf8_lossy(&b[..at]).to_string();
                        let len: usize = h.lines().find_map(|l| l.strip_prefix("Content-Length: ")).unwrap().parse().unwrap();
                        break (h, at + 4 + len);
                    }
                };
                while b.len() < len {
                    let n = s.read(&mut buf).unwrap();
                    b.extend_from_slice(&buf[..n]);
                }
                let path = head.split(' ').nth(1).unwrap();
                let q: Value = serde_json::from_slice(&b[b.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4..]).unwrap();
                let a: Vec<Value> = q.as_array().unwrap().iter().map(|c| match f(path, c["method"].as_str().unwrap(), &c["params"]) {
                    Ok(r) => json!({"id": c["id"], "result": r, "error": null}),
                    Err((code, m)) => json!({"id": c["id"], "result": null, "error": {"code": code, "message": m}}),
                }).collect();
                let out = json!(a).to_string();
                write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{out}", out.len()).unwrap();
            }
        });
    }

    #[test]
    fn an_index_that_is_not_at_the_tip_answers_nothing() {
        assert_eq!((coins("main", &["P".into()]), height("main")), (None, None), "no lentd at all");
        fake(|_, m, _| if m == "getblockcount" { Ok(json!(500)) } else { Err((-28, "still reading the chain")) });
        assert_eq!((coins("main", &["P".into()]), height("main"), block_id("main", 499)), (None, None, None));
        assert_eq!(balance("main", "P"), None);
        assert_eq!((confirmations("main", &"ab".repeat(32)), tx_height("main", &"ab".repeat(32))), (None, None));
    }

    #[test]
    fn coins_come_per_address_in_the_order_asked_for() {
        fake(|path, m, p| {
            assert_eq!(path, "/main");
            let c = |a: &str, n: u64| json!({"address": a, "txid": "ab".repeat(32), "vout": n, "sats": n * 100, "height": 7, "confirmations": 4, "coinbase": n == 2, "pegout": false});
            match m {
                "getaddresscoins" => {
                    assert_eq!(p[0], json!(["A", "B", "C"]));
                    Ok(json!({"height": 10, "coins": [c("B", 1), c("A", 2), c("B", 3)]}))
                }
                "getaddressbalance" => Ok(json!({"height": 10, "sats": 400, "coins": 2})),
                "getblockcount" => Ok(json!(10)),
                "gettxout" => Ok(if p[1] == 2 { json!({"sats": 5, "confirmations": 9}) } else { Value::Null }),
                "getblockhash" => Ok(json!(format!("{:064x}", p[0].as_u64().unwrap()))),
                _ => Err((-5, "no")),
            }
        });
        let v = coins("main", &["A".into(), "B".into(), "C".into()]).unwrap();
        assert_eq!(v.iter().map(|x| x.iter().map(|c| c.sats).collect::<Vec<_>>()).collect::<Vec<_>>(), [vec![200], vec![100, 300], vec![]]);
        assert_eq!(balance("main", "B"), Some((400, 2)));
        assert!(v[0][0].coinbase && !v[1][0].coinbase);
        assert_eq!((height("main"), confirmations("main", &"ab".repeat(32))), (Some(10), Some(9)));
        assert_eq!(block_id("main", 9).unwrap().to_hex(), format!("{:064x}", 9));
        assert_eq!(tx_height("main", &"ab".repeat(32)), None);
    }
}
