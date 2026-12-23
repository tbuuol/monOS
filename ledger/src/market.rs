//! Der Markt auf der Kette, nur lesen: Maerkte, Buch, Abschluesse, Kerzen (arcade-v1 arcaded marketsvc.rs, dieselben
//! Antworten). Wie dort steht er auf der Heimat-Kette des Ledgers, Pepecoin testnet: auf ARCADE gibt es nach den Regeln
//! keinen. Nicht hier: Tausch zwischen Ketten und DigiDollar (stehen in keinem Ledger), eigene Auftraege (Schreiben).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arcade_chain::params::ChainParams;
use arcade_chain::Hash256;
use arcade_ledger::engine as led;
use arcade_ledger::market::{self as mk, Book, CancelKind, Order, Pool, PoolCancel, Row};
use serde_json::{json, Value};

use crate::q::Q;
use crate::sync::Led;

const DEPTH: usize = 50;
const MAX_DEPTH: usize = 500;
const FRESH: Duration = Duration::from_secs(60);
/// claims.rs: Gebuehr je kB und kleinste Ausgabe auf Pepecoin
const FEE_PER_KB: u64 = 1_000_000;
pub const DUST: u64 = 1_000_000;

pub fn unit(p: &ChainParams) -> &'static str {
    if p.key == "arctest" { "ARCADEtest" } else { "PEPtest" }
}

pub fn prop(l: &Led, pid: u32) -> Option<Value> {
    led::property(&l.db, l.c(), pid).ok().flatten()
}

/// Der Mempool, wie das Buch ihn liest: Auftraege, Ruecknahmen und Annahmen, die noch in keinem Block stehen
pub fn pool(l: &Led) -> Pool {
    use arcade_ledger::payload::{decode, Msg};
    let token_pairs = led::gates(l.chain.params).token_pairs_from.is_some();
    let mut out = Pool::default();
    for (txid, atx) in l.waiting() {
        let Ok(d) = decode(&atx.payload) else { continue };
        let cancel = |sale: u32, want: u32, kind: CancelKind| PoolCancel { address: atx.sender.clone(), sale_property: sale, want_property: want, kind };
        match d.msg {
            Msg::Take { amount, order, .. } => *out.taking.entry(hex::encode(order)).or_insert(0) += amount,
            Msg::CancelEcosystem { .. } => out.cancels.push(cancel(0, 0, CancelKind::Ecosystem)),
            Msg::CancelPair { sale, want } => out.cancels.push(cancel(sale, want, CancelKind::Pair)),
            Msg::CancelPrice { sale, sale_amount, want, want_amount } => out.cancels.push(cancel(sale, want, CancelKind::Price { sale_amount, want_amount })),
            Msg::Trade { sale, sale_amount, want, want_amount } => {
                let range = |n: u64| n > 0 && n < (1u64 << 63);
                let known = |p: u32| p == 0 || prop(l, p).is_some();
                if sale == want || (sale != 0 && want != 0 && !token_pairs) || !range(sale_amount) || !range(want_amount) || !known(sale) || !known(want) {
                    continue;
                }
                out.orders.push(Order {
                    txid: txid.to_hex(), block_height: 0, position: 0, address: atx.sender.clone(),
                    sale_property: sale, sale_amount, want_property: want, want_amount, reserved: 0, pending: true,
                });
            }
            _ => {}
        }
    }
    out
}

fn standing(l: &Led, with_pool: bool) -> (Vec<Order>, Pool) {
    let mined = mk::book_orders(&l.db, l.c());
    let pool = if with_pool { pool(l) } else { Pool::default() };
    (mk::standing(mined, with_pool.then_some(&pool)), pool)
}

/// Eine Seite des Markts: Nummer eines Tokens, oder die Muenze (0, "coin", ihr Kuerzel)
pub fn side(l: &Led, v: Option<&str>) -> Result<u32, String> {
    let s = v.ok_or("give base and quote: a property id, or coin")?.trim();
    if s.eq_ignore_ascii_case("coin") || s == "0" || s.eq_ignore_ascii_case(unit(l.chain.params)) {
        return Ok(0);
    }
    s.parse::<u32>().map_err(|_| format!("{s} is not a property id or coin"))
}

fn asset(l: &Led, pid: u32) -> Value {
    let p = l.chain.params;
    if pid == 0 {
        return json!({"network": p.key, "kind": "coin", "asset": unit(p), "property_id": 0, "name": unit(p), "divisible": true});
    }
    let t = prop(l, pid);
    json!({"network": p.key, "kind": "token", "asset": pid.to_string(), "property_id": pid,
        "name": t.as_ref().map(|t| t["name"].clone()).unwrap_or(Value::Null), "divisible": t.as_ref().is_some_and(led::divisible)})
}

fn row_json(r: &Row, taking: &HashMap<String, u64>) -> Value {
    json!({"order": r.order.txid, "maker": r.order.address, "base": r.base, "quote": r.quote,
        "price": {"num": r.price.num, "den": r.price.den, "each": r.price.f64()},
        "pending": r.order.pending, "crosses": r.crosses, "height": r.order.block_height,
        "taking": taking.get(&r.order.txid).copied().unwrap_or(0), "venue": "ledger", "live": true, "partial": true})
}

fn book_json(l: &Led, base: u32, quote: u32, b: &Book, pool: &Pool) -> Value {
    let first = |rows: &[Row]| rows.iter().find(|r| !r.order.pending).map(|r| r.price.f64());
    let spread = match (first(&b.asks), first(&b.bids)) {
        (Some(a), Some(bi)) => json!({"ask": a, "bid": bi}),
        _ => Value::Null,
    };
    let rows = |v: &[Row]| v.iter().map(|r| row_json(r, &pool.taking)).collect::<Vec<_>>();
    json!({"base": asset(l, base), "quote": asset(l, quote), "asks": rows(&b.asks), "bids": rows(&b.bids), "spread": spread})
}

/// Alle Abschluesse, einmal je Block gelesen (live.rs)
#[derive(Default)]
pub struct Traded {
    pairs: Vec<mk::PairTrade>,
    takes: Vec<Value>,
}

impl Traded {
    pub fn read(l: &Led) -> Traded {
        let mut takes = mk::takes(&l.db, l.c(), None);
        let ids: Vec<Hash256> = takes.iter().map(|v| v["txid"].as_str().and_then(|t| Hash256::from_hex(t).ok()).unwrap_or(Hash256::ZERO)).collect();
        for (v, h) in takes.iter_mut().zip(l.places(&ids).unwrap_or_default()) {
            v["height"] = json!(h);
        }
        Traded { pairs: mk::pair_trades_all(&l.db, l.c()), takes }
    }
}

/// Was auf BASE/QUOTE gehandelt wurde, neuestes zuerst
fn trades(l: &Led, all: &Traded, base: u32, quote: u32, limit: usize) -> Vec<Value> {
    let mut out: Vec<Value> = if base != 0 && quote != 0 {
        mk::pair_trades(&all.pairs, base, quote, limit)
    } else {
        let pid = base.max(quote);
        let token_is_base = quote == 0;
        all.takes.iter().filter(|v| v["property_id"].as_u64() == Some(pid as u64)).filter_map(|v| {
            let txid = v["txid"].as_str()?;
            let (tokens, coins) = (v["tokens"].as_u64()?, v["coins"].as_u64()?);
            let (b, q) = if token_is_base { (tokens, coins) } else { (coins, tokens) };
            Some(json!({"height": v["height"], "txid": txid, "base": b, "quote": q,
                // der Annehmer hat die Token gekauft
                "side": if token_is_base { "buy" } else { "sell" }, "taker": Value::Null, "maker": v["maker"]}))
        }).collect()
    };
    out.sort_by(|a, b| (b["height"].as_u64(), b["txid"].as_str()).cmp(&(a["height"].as_u64(), a["txid"].as_str())));
    out.truncate(limit);
    let times = l.times(&out.iter().map(|v| v["height"].as_u64().map_or(u32::MAX, |h| h as u32)).collect::<Vec<_>>());
    for (v, t) in out.iter_mut().zip(times) {
        v["at"] = json!(t);
        v["id"] = v["txid"].clone();
    }
    out
}

/// Kerzen zu `span` Sekunden, aelteste zuerst, `count` bis zum neuesten Block; null, wo nichts gehandelt wurde
fn candles(ts: Vec<Value>, now: u64, span: u64, count: usize) -> Vec<Value> {
    let span = span.clamp(60, 30 * 86_400);
    let count = count.clamp(1, 1000);
    let end = (now / span + 1) * span;
    let start = end.saturating_sub(span * count as u64);
    let mut buckets: Vec<Option<(f64, f64, f64, f64, u64)>> = vec![None; count];
    for t in ts.iter().rev() {
        let (Some(at), Some(b), Some(q)) = (t["at"].as_u64(), t["base"].as_u64(), t["quote"].as_u64()) else { continue };
        if at < start || at >= end || b == 0 {
            continue;
        }
        let i = ((at - start) / span) as usize;
        let p = q as f64 / b as f64;
        buckets[i] = Some(match buckets[i] {
            None => (p, p, p, p, b),
            Some((o, h, l, _, v)) => (o, h.max(p), l.min(p), p, v + b),
        });
    }
    buckets.into_iter().enumerate().map(|(i, x)| match x {
        Some((o, h, l, c, v)) => json!({"t": start + i as u64 * span, "o": o, "h": h, "l": l, "c": c, "v": v}),
        None => Value::Null,
    }).collect()
}

/// Alle Maerkte: jeder Token gegen die Muenze und jedes Token-Paar mit einem Auftrag oder Abschluss
fn markets(l: &Led) -> Vec<Value> {
    let (orders, _) = standing(l, true);
    let all = l.traded();
    let mut list: Vec<(u32, u32)> = mk::coin_markets(&orders).into_iter().map(|p| (p, 0)).collect();
    list.extend(all.takes.iter().filter_map(|t| t["property_id"].as_u64()).map(|p| (p as u32, 0)));
    list.extend(mk::token_markets(&orders, &all.pairs));
    list.sort_unstable();
    list.dedup();
    let now = l.tip_time();
    list.into_iter().map(|(base, quote)| {
        let b = mk::pair_book(&orders, base, quote, MAX_DEPTH);
        let ts = trades(l, &all, base, quote, 1000);
        let price = |t: &Value| -> Option<f64> { Some(t["quote"].as_u64()? as f64 / t["base"].as_u64().filter(|b| *b > 0)? as f64) };
        let today = |t: &&Value| t["at"].as_u64().is_some_and(|a| a + 86_400 >= now);
        let last = ts.first().and_then(price);
        let before = ts.iter().find(|t| t["at"].as_u64().is_some_and(|a| a + 86_400 < now)).and_then(price);
        let change = match (last, before) {
            (Some(l), Some(b)) if b > 0.0 => json!((l - b) / b),
            _ => Value::Null,
        };
        json!({"base": asset(l, base), "quote": asset(l, quote), "venue": "ledger", "last": last, "change_24h": change,
            "volume_24h": ts.iter().filter(today).filter_map(|t| t["base"].as_u64()).sum::<u64>(), "asks": b.asks.len(), "bids": b.bids.len()})
    }).collect()
}

fn markets_kept(l: &Led) -> Arc<Vec<Value>> {
    static KEPT: Mutex<Option<(Instant, Arc<Vec<Value>>)>> = Mutex::new(None);
    let mut g = KEPT.lock().unwrap();
    if let Some((_, v)) = g.as_ref().filter(|(at, _)| at.elapsed() < FRESH) {
        return v.clone();
    }
    let v = Arc::new(markets(l));
    *g = Some((Instant::now(), v.clone()));
    v
}

/// GET /r/book/<Token>[?address=]
pub fn book(l: &Led, pid: u32, address: Option<&str>) -> Option<Value> {
    let p = prop(l, pid)?;
    let (orders, pool) = standing(l, true);
    let b = mk::coin_book(&orders, pid, DEPTH);
    let side = |rows: &[Row]| -> Vec<Value> {
        rows.iter().filter(|r| address.is_none_or(|a| a.is_empty() || r.order.address == a))
            .map(|r| json!({"order": r.order.txid, "address": r.order.address, "tokens": r.base, "coins": r.quote,
                "pending": r.order.pending, "taking": pool.taking.get(&r.order.txid).copied().unwrap_or(0)}))
            .collect()
    };
    Some(json!({"property_id": pid, "name": p["name"], "divisible": led::divisible(&p), "asks": side(&b.asks), "bids": side(&b.bids)}))
}

fn pair_of(l: &Led, q: &Q) -> Result<(u32, u32), String> {
    let (base, quote) = (side(l, q.get("base"))?, side(l, q.get("quote"))?);
    if base == quote {
        return Err("a market is two different assets".into());
    }
    match [base, quote].into_iter().find(|p| *p != 0 && prop(l, *p).is_none()) {
        Some(p) => Err(format!("no such property {p}")),
        None => Ok((base, quote)),
    }
}

/// Was ein Markt nennen kann, passend zu `q` (Name oder Nummer): die Muenze, dann Token
fn assets(l: &Led, q: &str) -> Vec<Value> {
    let q = q.trim().to_lowercase();
    let mut out = Vec::new();
    if unit(l.chain.params).to_lowercase().contains(&q) || "coin".contains(&q) {
        let mut a = asset(l, 0);
        a["icon"] = json!("5c94ebc6f08ea85d0480ee5ecf91617218b143d9cf27fbc13e7e5b7b247cb7f4");
        out.push(a);
    }
    for (pid, p) in mk::properties(&l.db, l.c()) {
        // Typ 5: nicht teilbar in Stuecke, nicht am Buch gehandelt
        if p["type"] != 5 && (p["name"].as_str().unwrap_or("").to_lowercase().contains(&q) || pid.to_string() == q) {
            out.push(asset(l, pid));
        }
        if out.len() >= 200 {
            break;
        }
    }
    out
}

fn terms(l: &Led, q: &Q) -> Result<Value, String> {
    let (give, get) = (side(l, q.get("give"))?, side(l, q.get("get"))?);
    let why = if give == get {
        "a trade is two different assets"
    } else if give != 0 && get != 0 && led::gates(l.chain.params).token_pairs_from.is_none() {
        "this chain's ledger trades tokens for its coin only"
    } else {
        ""
    };
    Ok(json!({"network_fees": FEE_PER_KB * 300 / 1000, "operator_bps": 0, "lock_reserve": 0, "confirmations": 0, "lock_hours": 0,
        "cap": Value::Null, "min_fill": DUST, "modes": ["fast"], "slice": Value::Null,
        "supported": why.is_empty(), "why_not": why, "venue": "ledger"}))
}

/// GET /r/market/<name>
pub fn read(l: &Led, name: &str, q: &Q) -> Result<Value, String> {
    match name {
        "markets" | "pairs" => Ok(json!(*markets_kept(l))),
        "book" => {
            let (base, quote) = pair_of(l, q)?;
            let (orders, pool) = standing(l, q.num("pool", 1) != 0);
            let depth = (q.num("depth", DEPTH as u64) as usize).clamp(1, MAX_DEPTH);
            Ok(book_json(l, base, quote, &mk::pair_book(&orders, base, quote, depth), &pool))
        }
        "trades" => {
            let (base, quote) = pair_of(l, q)?;
            let limit = q.num("limit", 100).clamp(1, 5000) as usize;
            let before = q.get("before").and_then(|v| v.parse::<u64>().ok());
            let mut v = trades(l, &l.traded(), base, quote, if before.is_some() { 100_000 } else { limit });
            if let Some(b) = before {
                v.retain(|t| t["height"].as_u64().is_some_and(|h| h < b));
                v.truncate(limit);
            }
            Ok(json!(v))
        }
        "candles" => {
            let (base, quote) = pair_of(l, q)?;
            Ok(json!(candles(trades(l, &l.traded(), base, quote, 100_000), l.tip_time(), q.num("span", 3600), q.num("count", 48) as usize)))
        }
        "assets" => Ok(json!(assets(l, q.get("q").unwrap_or("")))),
        "terms" => terms(l, q),
        _ => Err(format!("{name} is not a market read of this arcade")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candles_gather_trades_by_time() {
        // neueste zuerst, wie trades() sie gibt
        let ts = vec![json!({"at": 7300, "base": 10, "quote": 40}), json!({"at": 7210, "base": 10, "quote": 10}), json!({"at": 7200, "base": 5, "quote": 10}), json!({"at": 10, "base": 1, "quote": 1}), json!({"at": null, "base": 1, "quote": 9})];
        let c = candles(ts, 7400, 3600, 2);
        assert_eq!(c, vec![Value::Null, json!({"t": 7200, "o": 2.0, "h": 4.0, "l": 1.0, "c": 4.0, "v": 25})]);
    }
}
