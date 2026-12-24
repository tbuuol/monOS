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

/// Eine bestaetigte Transaktion (lentd nennt den Block und holt ihn noch einmal)
pub fn raw_tx(net: &str, txid: &str) -> Option<Vec<u8>> {
    hex::decode(one(net, "getrawtransaction", json!([txid]))?["hex"].as_str()?).ok()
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

type Spent = HashMap<(String, String, u32), u64>;
fn sent_list() -> &'static Mutex<Spent> {
    static S: OnceLock<Mutex<Spent>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Eine Transaktion ging gerade ueber die Teiler hinaus: ihre Eingaenge sind weg, bevor sie in einem Block steht
pub fn sent(net: &str, t: &Tx) {
    let mut g = sent_list().lock().unwrap();
    let now = crate::now();
    g.retain(|_, at| *at + SENT_KEEP > now);
    for i in &t.inputs {
        g.insert((net.into(), i.prevout.txid.to_hex(), i.prevout.vout), now);
    }
}

/// Ist dieser Coin schon in einer wartenden Transaktion ausgegeben: einer von hier, oder einer, die mindestens zwei Teiler
/// melden (einer allein kann keinen Coin verstecken)
pub fn leaving(net: &str, txid: &str, vout: u32) -> bool {
    if sent_list().lock().unwrap().get(&(net.to_string(), txid.to_string(), vout)).is_some_and(|at| *at + SENT_KEEP > crate::now()) {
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
