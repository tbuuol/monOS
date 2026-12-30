//! Das Orderbuch der Atomic Swaps auf der ARCADE-Chain (Plan /state/log/swap-plan-2026-12-30.md, Teil B): ein eigener Lauf
//! neben dem Ledger, damit der dafuer nicht neu gelesen wird und seine Pruefsummen bleiben. Fuer die Regeln von arcade-v1 ist
//! ein "SWAP"-Eintrag eine gueltige Nachricht ohne Wirkung (engine.rs any_data).
//!
//! AnyData "SWAP" ‖ 1 (Fassung) ‖ Art, Zahlen big endian (docs/arcadechain.md, Abschnitt 9):
//!   1 Angebot   x u8, n u64, y u8, m u64, dmin u16, Schluessel 33, exp u32 (Hoehe dieser Chain)
//!   2 Annahme   Angebot 32, H 32, d u16, Schluessel 33, Sperre 32, vout u32, T u32
//!   3 Rueckzug  Angebot 32
//!
//! Hier steht nur, was die Chain sagt. Ob jemand einen @namen haelt, ob seine Coins da sind und ob es zu einer Annahme eine
//! Sperre gibt, prueft der Admin (swaps.rs). Deshalb nimmt dieser Lauf jede Annahme auf, unter ihrer Sperre und ihrem Absender,
//! und gibt Angebote nur nach Anbieter heraus: Eintraege anderer stehen niemandem im Weg.

use arcade_chain::params::ChainParams;
use arcade_chaindb::{BlockCtx, ChainDb, Indexer};
use arcade_ledger::extract;
use arcade_store::{Result, TableDef};
use serde_json::{json, Value};

/// txid (32) -> die Zeile, in der Form von MoonBrix (mb_swaps)
const OFFER: &str = "swap.offer";
/// Anbieter ‖ 0 ‖ Hoehe (u32) ‖ Stelle im Block (u32) -> txid
const BY: &str = "swap.by";
/// Angebot (32) ‖ Sperre (32) ‖ Absender -> die Annahme
const TAKE: &str = "swap.take";

/// Ab hier gibt es Angebote: die vom Dezember 2026 (vor dem Umzug nach Kotia) sollen nicht wiederkommen
pub const START: u32 = 25_800;
/// So viele Zeilen je Anbieter (die neuesten)
const OWN_MOST: usize = 50;
/// Fristen von Anbieter und Annehmendem (Stunden) und wie lange ein Angebot hoechstens gilt: 7 Tage zu 150 s, mit Aufschlag
const D_MIN: u16 = 2;
const D_MAX: u16 = 48;
pub const VALID_MAX: u32 = 7 * 86_400 / 150 + 100;

pub struct SwapIndexer;

#[derive(Debug, PartialEq)]
enum Rec {
    Offer { x: u8, n: u64, y: u8, m: u64, dmin: u16, key: [u8; 33], exp: u32 },
    Take { offer: [u8; 32], h: [u8; 32], d: u16, key: [u8; 33], lock: [u8; 32], vout: u32, t: u32 },
    Cancel { offer: [u8; 32] },
}

/// Die naechsten N Bytes
fn cut<const N: usize>(b: &mut &[u8]) -> Option<[u8; N]> {
    let (a, rest) = b.split_at_checked(N)?;
    *b = rest;
    a.try_into().ok()
}

fn parse(data: &[u8]) -> Option<Rec> {
    let mut b = data.strip_prefix(b"SWAP\x01")?;
    let kind = cut::<1>(&mut b)?[0];
    let r = &mut b;
    let rec = match kind {
        1 => Rec::Offer { x: cut::<1>(r)?[0], n: u64::from_be_bytes(cut(r)?), y: cut::<1>(r)?[0], m: u64::from_be_bytes(cut(r)?),
            dmin: u16::from_be_bytes(cut(r)?), key: cut(r)?, exp: u32::from_be_bytes(cut(r)?) },
        2 => Rec::Take { offer: cut(r)?, h: cut(r)?, d: u16::from_be_bytes(cut(r)?), key: cut(r)?, lock: cut(r)?,
            vout: u32::from_be_bytes(cut(r)?), t: u32::from_be_bytes(cut(r)?) },
        3 => Rec::Cancel { offer: cut(r)? },
        _ => return None,
    };
    b.is_empty().then_some(rec)
}

fn key_ok(k: &[u8; 33]) -> bool {
    secp256k1::PublicKey::from_slice(k).is_ok()
}

/// txids stehen in den Eintraegen und Schluesseln so, wie ein Explorer sie zeigt
fn of(c: u16, parts: &[&[u8]]) -> Vec<u8> {
    [&c.to_be_bytes()[..], &parts.concat()].concat()
}

impl Indexer for SwapIndexer {
    fn name(&self) -> &'static str {
        "swaps.v1"
    }
    fn tables(&self) -> Vec<TableDef> {
        [OFFER, BY, TAKE].into_iter().map(TableDef::plain).collect()
    }
    fn start_height(&self, _: &ChainParams) -> u32 {
        START
    }
    fn connect(&self, ctx: &BlockCtx) -> Result<()> {
        let (p, l, h) = (ctx.params, ctx.l, ctx.height);
        let c = p.chain_no;
        for (pos, tx) in ctx.block.txs.iter().enumerate().skip(1) {
            let Some(prev) = ctx.prevouts.get(pos).filter(|v| !v.is_empty()) else { continue };
            let prev: Vec<extract::Prevout> = prev.iter().map(|o| extract::Prevout { value: o.value, script: o.script.clone() }).collect();
            let Some(Ok(a)) = extract::extract(tx, &prev, p) else { continue };
            // "arcd" ist schon weg: Fassung (2) ‖ Art (2) ‖ Daten; 200 = AnyData
            let Some(rec) = a.payload.strip_prefix(&[0, 0, 0, 200]).and_then(parse) else { continue };
            let id = tx.txid.to_hex();
            let raw = hex::decode(&id).unwrap_or_default();
            match rec {
                Rec::Offer { x, n, y, m, dmin, key, exp } => {
                    if x == y || n == 0 || m == 0 || !(D_MIN..=D_MAX).contains(&dmin) || !key_ok(&key) || exp <= h || exp > h + VALID_MAX {
                        continue;
                    }
                    l.put(OFFER, &of(c, &[&raw]), json!({"id": id, "maker": a.sender, "x": x, "n": n, "y": y, "m": m, "dmin": dmin, "pub": hex::encode(key),
                        "exp": exp, "state": "open", "h": h, "time": ctx.block.header.time}).to_string().as_bytes())?;
                    l.put(BY, &of(c, &[a.sender.as_bytes(), &[0], &h.to_be_bytes(), &(pos as u32).to_be_bytes()]), &raw)?;
                }
                Rec::Take { offer, h: hash, d, key, lock, vout, t } => {
                    let Some(o) = l.get(OFFER, &of(c, &[&offer]))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()) else { continue };
                    let open = o["state"] == "open" && o["exp"].as_u64().is_some_and(|e| e >= u64::from(h));
                    if !open || o["maker"] == a.sender || !key_ok(&key) || d > D_MAX || o["dmin"].as_u64().is_none_or(|m| u64::from(d) < m) {
                        continue;
                    }
                    let k = of(c, &[&offer, &lock, a.sender.as_bytes()]);
                    if l.get(TAKE, &k)?.is_none() {
                        l.put(TAKE, &k, json!({"taker": a.sender, "H": hex::encode(hash), "d": d, "pub": hex::encode(key), "lock": hex::encode(lock), "vout": vout,
                            "T": t, "t": ctx.block.header.time, "h": h, "txid": id}).to_string().as_bytes())?;
                    }
                }
                Rec::Cancel { offer } => {
                    let k = of(c, &[&offer]);
                    let Some(mut o) = l.get(OFFER, &k)?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()) else { continue };
                    if o["maker"] == a.sender && o["state"] == "open" {
                        o["state"] = json!("cancelled");
                        o["cancel"] = json!({"h": h, "txid": id});
                        l.put(OFFER, &k, o.to_string().as_bytes())?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// {by: [Adresse ..], takes: [[Angebot, Sperre, Absender] ..]} -> {rows: [die Angebote dieser Anbieter, neueste zuerst],
/// takes: [die Annahme oder null, in der Reihenfolge der Frage]}
pub fn read(db: &ChainDb, c: u16, ask: &Value) -> std::result::Result<Value, String> {
    let list = |k: &str| ask[k].as_array().cloned().unwrap_or_default();
    let id = |v: &Value| v.as_str().and_then(|s| hex::decode(s).ok()).filter(|b| b.len() == 32);
    db.store(c).read(|r| {
        let mut rows: Vec<Value> = Vec::new();
        for who in list("by").iter().filter_map(Value::as_str) {
            for (_, raw) in r.scan_prefix(BY, &of(c, &[who.as_bytes(), &[0]]))?.into_iter().rev().take(OWN_MOST) {
                rows.extend(r.get(OFFER, &of(c, &[&raw]))?.and_then(|v| serde_json::from_slice(&v).ok()));
            }
        }
        let mut takes: Vec<Value> = Vec::new();
        for t in list("takes") {
            let got = match (id(&t[0]), id(&t[1]), t[2].as_str()) {
                (Some(o), Some(l), Some(who)) => r.get(TAKE, &of(c, &[&o, &l, who.as_bytes()]))?.and_then(|v| serde_json::from_slice(&v).ok()),
                _ => None,
            };
            takes.push(got.unwrap_or(Value::Null));
        }
        Ok(json!({"rows": rows, "takes": takes}))
    }).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Block, Hash256, Header, Tx};
    use arcade_chaindb::Prevout;

    fn pk(n: u8) -> [u8; 33] {
        secp256k1::SecretKey::from_slice(&[n; 32]).unwrap().public_key(secp256k1::SECP256K1).serialize()
    }
    fn offer(x: u8, y: u8, dmin: u16, exp: u32) -> Vec<u8> {
        [&b"SWAP\x01\x01"[..], &[x], &5_000_000u64.to_be_bytes(), &[y], &100_000u64.to_be_bytes(), &dmin.to_be_bytes(), &pk(1), &exp.to_be_bytes()].concat()
    }
    fn take(offer: &str, d: u16, lock: u8) -> Vec<u8> {
        [&b"SWAP\x01\x02"[..], &hex::decode(offer).unwrap(), &[9; 32], &d.to_be_bytes(), &pk(2), &[lock; 32], &3u32.to_be_bytes(), &77u32.to_be_bytes()].concat()
    }
    fn cancel(offer: &str) -> Vec<u8> {
        [&b"SWAP\x01\x03"[..], &hex::decode(offer).unwrap()].concat()
    }
    /// Eine Transaktion von Schluessel-Kennung `who` mit diesem Eintrag; `n` macht sie einmalig
    fn tx(p: &ChainParams, n: u32, data: &[u8]) -> Tx {
        let d = [&b"arcd\x00\x00\x00\xc8"[..], data].concat();
        let mut o = 1u32.to_le_bytes().to_vec();
        o.push(1);
        o.extend([7; 32]);
        o.extend(n.to_le_bytes());
        o.push(0);
        o.extend([0xff; 4]);
        o.push(1);
        o.extend(0u64.to_le_bytes());
        let s = [&[0x6a, 0x4c, d.len() as u8][..], &d].concat();
        o.push(s.len() as u8);
        o.extend(s);
        o.extend(0u32.to_le_bytes());
        Tx::parse_with(&o, &p.format).unwrap()
    }
    fn addr(p: &ChainParams, who: u8) -> String {
        arcade_ledger::address::address_of(&script(who), p).unwrap()
    }
    fn script(who: u8) -> Vec<u8> {
        [&[0x76, 0xa9, 20][..], &[who; 20], &[0x88, 0xac]].concat()
    }

    #[test]
    fn a_record_is_read_whole_or_not_at_all() {
        let o = offer(2, 3, 6, 30_000);
        assert_eq!(parse(&o), Some(Rec::Offer { x: 2, n: 5_000_000, y: 3, m: 100_000, dmin: 6, key: pk(1), exp: 30_000 }));
        assert_eq!((o.len(), take(&"ab".repeat(32), 6, 4).len(), cancel(&"ab".repeat(32)).len()), (63, 145, 38));
        for bad in [&o[..o.len() - 1], &[&o[..], &[0]].concat(), b"SWAP\x02\x01", b"SWAP\x01\x09", b"SWAP", b"INSC\x01\x01"] {
            assert_eq!(parse(bad), None);
        }
    }

    #[test]
    fn offers_takes_and_withdrawals_and_the_way_back() {
        let chain = crate::chains::tarc_swaps().unwrap();
        let (p, c) = (chain.params, chain.params.chain_no);
        let d = std::env::temp_dir().join(format!("arcledger-swaps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let db = ChainDb::open(&d, chain.ixs, Box::new(|_| Ok(None))).unwrap();
        let step = |h: u32, list: &[(u8, Tx)]| {
            let txs = std::iter::once(tx(p, 1_000_000 + h, b"-")).chain(list.iter().map(|x| x.1.clone())).collect();
            let head = Header { version: 1, prev: Hash256([0; 32]), merkle_root: Hash256([0; 32]), time: 1_800_000_000 + h, bits: 0, nonce: 0 };
            let b = Block { id: Hash256([(h % 251) as u8; 32]), header: head, auxpow: None, txs, sig: None, extra: vec![] };
            let prev = std::iter::once(vec![]).chain(list.iter().map(|x| vec![Prevout { value: 9, script: script(x.0) }])).collect();
            db.connect(p, chain.ixs, &[(h, b, prev)], 0).unwrap();
        };
        let ask = |v: Value| read(&db, c, &v).unwrap();
        // 1 bietet an; aussen vor: gleiche Kette, zu kurze Frist, abgelaufen, zu lang
        let good = tx(p, 1, &offer(2, 3, 6, START + 50));
        let id = good.txid.to_hex();
        step(START, &[(1, good), (1, tx(p, 2, &offer(2, 2, 6, START + 50))), (1, tx(p, 3, &offer(2, 3, 1, START + 50))), (1, tx(p, 4, &offer(2, 3, 6, START))),
            (1, tx(p, 5, &offer(2, 3, 6, START + VALID_MAX + 1)))]);
        let r = ask(json!({"by": [addr(p, 1), addr(p, 2)]}));
        assert_eq!(r["rows"].as_array().unwrap().len(), 1, "{r}");
        assert_eq!((&r["rows"][0]["id"], &r["rows"][0]["state"], &r["rows"][0]["maker"], &r["rows"][0]["time"]), (&json!(id), &json!("open"), &json!(addr(p, 1)), &json!(1_800_000_000 + START)));
        // 2 und 3 nehmen an, der Anbieter selbst nicht, zu kurze Frist nicht; dieselbe Sperre im Namen eines anderen steht daneben
        step(START + 1, &[(3, tx(p, 10, &take(&id, 6, 4))), (2, tx(p, 11, &take(&id, 8, 4))), (1, tx(p, 12, &take(&id, 8, 5))), (2, tx(p, 13, &take(&id, 4, 6)))]);
        let lock = |n: u8| hex::encode([n; 32]);
        let t = ask(json!({"takes": [[id, lock(4), addr(p, 2)], [id, lock(4), addr(p, 3)], [id, lock(5), addr(p, 1)], [id, lock(6), addr(p, 2)], ["x", 1, 2]]}));
        assert_eq!((&t["takes"][0]["d"], &t["takes"][0]["vout"], &t["takes"][0]["T"], &t["takes"][1]["d"]), (&json!(8), &json!(3), &json!(77), &json!(6)));
        assert!((2..5).all(|i| t["takes"][i].is_null()), "{t}");
        // nur der Anbieter zieht zurueck; danach nimmt niemand mehr an
        step(START + 2, &[(2, tx(p, 20, &cancel(&id)))]);
        assert_eq!(ask(json!({"by": [addr(p, 1)]}))["rows"][0]["state"], "open");
        step(START + 3, &[(1, tx(p, 21, &cancel(&id))), (2, tx(p, 22, &take(&id, 8, 8)))]);
        assert_eq!(ask(json!({"by": [addr(p, 1)]}))["rows"][0]["state"], "cancelled");
        assert!(ask(json!({"takes": [[id, lock(8), addr(p, 2)]]}))["takes"][0].is_null());
        // Umordnung: der Rueckzug faellt weg, dann die Annahme, dann das Angebot
        assert!(db.disconnect().unwrap() && ask(json!({"by": [addr(p, 1)]}))["rows"][0]["state"] == "open");
        assert!(db.disconnect().unwrap() && db.disconnect().unwrap());
        assert!(ask(json!({"takes": [[id, lock(4), addr(p, 2)]]}))["takes"][0].is_null());
        assert!(db.disconnect().unwrap() && ask(json!({"by": [addr(p, 1)]}))["rows"] == json!([]));
        drop(db);
        std::fs::remove_dir_all(d).unwrap();
    }
}
