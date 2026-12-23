//! Der Speicher der ARCADE-Chain in Zahlen (nur lesen), fuer die App ARCADE Storage: dieselben Antworten wie
//! arcade-v1 crates/arcaded/src/arcstats.rs (explorer.arc_*), aus dem Register und Katalog der eigenen Kette.
//!   arc_storage_summary              Summen
//!   arc_segments {family?, source?, offset?, limit?}   jedes bestaetigte Stueck und wer es haelt
//!   arc_holders  {offset?, limit?}   wer wie viel Gewicht traegt
//!   arc_payouts  {blocks?}           die Coinbases der letzten Bloecke, je Epoche
//! Was v1 aus Meldungen des Mesh dazulegt (Blobs hier, zu wenige Kopien, eigener Anteil), fehlt: wir versiegeln nichts
//! und sammeln das nicht. Die @namen der Halter setzt der Admin ein.

use std::collections::{BTreeMap, HashMap};

use arcade_arc::block::{Key, Payout};
use arcade_arc::chain::Storage;
use arcade_arc::merkle::Hash;
use arcade_arc::params::{self, Net, COIN};
use arcade_arc::registry::{Earner, Registry};
use arcade_arc::{catalog, segment};
use serde_json::{json, Value};

use crate::node::{self, ArcChain};
use crate::settings::{def, NET};

const MAX_PAGE: usize = 500;

fn family_name(f: u8) -> &'static str {
    match f {
        segment::FAMILY_BLOCKS => "blocks",
        segment::FAMILY_ORD => "ord",
        2 => "ledger",
        3 => "profiles",
        4 => "messages",
        5 => "names",
        6 => "tokens",
        7 => "maps",
        8 => "tags",
        segment::FAMILY_COINS => "coins",
        segment::FAMILY_BLOBS => "blobs",
        segment::FAMILY_COLLECTIONS => "collections",
        segment::FAMILY_DOGEFEED => "dogefeed",
        segment::FAMILY_BLOBS_TEMP => "temporary blobs",
        segment::FAMILY_DUNES => "dunes",
        _ => "other",
    }
}

fn family_of(s: &str) -> Option<u8> {
    (0..=32u8).find(|f| family_name(*f) == s).or_else(|| s.parse().ok())
}

fn page(req: &Value) -> (usize, usize) {
    (req["offset"].as_u64().unwrap_or(0) as usize, (req["limit"].as_u64().unwrap_or(100) as usize).clamp(1, MAX_PAGE))
}

fn address_of(net: &Net, pay: &Payout) -> Option<String> {
    crate::rpc::address_of(&arcade_arc::script::pay_to(net, pay)?)
}

fn who(owner: &Key) -> Value {
    let id = hex::encode(owner);
    json!({"owner": id, "node": &id[..16], "tag": null})
}

fn add(w: &mut Value, more: Value) {
    if let (Some(w), Value::Object(m)) = (w.as_object_mut(), more) {
        w.extend(m);
    }
}

/// Je Stueck seine Kopien: (Kennung, Halter, verpasste Pruefungen, zaehlt ab, eingetragen in Block)
fn replicas(reg: &Registry) -> HashMap<Hash, Vec<(Hash, Key, u32, Option<u64>, u64)>> {
    let mut out: HashMap<Hash, Vec<_>> = HashMap::new();
    for (id, seg, owner, _) in reg.all_replicas() {
        out.entry(seg).or_default().push((id, owner, reg.replica_audit(&id).map_or(0, |a| a.1), reg.draw_from(&id), reg.replica(&id).map_or(0, |r| r.2)));
    }
    out
}

/// Jedes bestaetigte Stueck aller Ketten, die der Katalog kennt, und von ARCADE selbst
fn listed(reg: &Registry) -> Vec<&catalog::Listed> {
    let cat = reg.catalog();
    let mut keys: Vec<&str> = cat.net().listed.iter().chain(cat.net().listed_v4).copied().chain(arcade_chain::params::ALL_CHAINS.iter().map(|p| p.key)).chain([NET, def().params.key]).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter().flat_map(|k| segment::FAMILIES.iter().flat_map(move |f| cat.spans(k, *f).filter_map(|s| s.2))).collect()
}

fn block_seconds(chain: &ArcChain, net: &Net) -> f64 {
    let tip = chain.tip();
    let back = tip.height.min(100);
    match chain.id_at(tip.height - back).and_then(|id| chain.entry(&id)).map(|e| e.time) {
        Some(t) if back > 0 && tip.time > t => (tip.time - t) as f64 / back as f64,
        _ => net.block_seconds as f64,
    }
}

fn summary(net: &Net, chain: &ArcChain) -> Value {
    let (reg, tip) = (chain.storage(), chain.tip());
    let (cat, reps) = (reg.catalog(), replicas(reg));
    // Kette, Familie -> Stuecke, Bytes, Kopien, ohne Kopie
    let mut fams: BTreeMap<(String, &str), [u64; 4]> = BTreeMap::new();
    for l in listed(reg) {
        let n = reps.get(&l.id).map_or(0, |v| v.len() as u64);
        let f = fams.entry((l.entry.chain.to_string(), family_name(l.entry.family))).or_default();
        *f = [f[0] + 1, f[1] + l.entry.bytes, f[2] + n, f[3] + (n == 0) as u64];
    }
    let (segments, bytes) = cat.totals();
    let copies: u64 = reps.values().map(|v| v.len() as u64).sum();
    let secs = block_seconds(chain, net);
    let period = net.audit_period;
    json!({
        "chain": def().params.key, "height": tip.height, "time": tip.time,
        "segments": segments, "segment_bytes": bytes, "replicas": copies,
        "average_copies": if segments > 0 { copies as f64 / segments as f64 } else { 0.0 },
        "unheld_segments": fams.values().map(|f| f[3]).sum::<u64>(),
        "families": fams.iter().map(|((c, f), v)| json!({"chain": c, "family": f, "segments": v[0], "bytes": v[1], "replicas": v[2], "unheld": v[3]})).collect::<Vec<_>>(),
        "owners": reg.owners().len(), "genesis_earners": reg.genesis_earners().len(),
        "total_weight": reg.total_weight().to_string(), "drawing_weight": reg.drawing_weight().to_string(),
        "genesis_weight": reg.genesis_earners().iter().map(|g| g.1 as u128).sum::<u128>().to_string(),
        "pot": reg.pot(), "waiting_segments": cat.all_waiting().count(),
        "audit_period": period, "next_period_at": tip.height - tip.height % period + period,
        "epoch_blocks": params::EPOCH_BLOCKS, "block_seconds_target": net.block_seconds, "block_seconds_observed": secs,
        "block_reward": params::BLOCK_REWARD, "writer_reward": params::writer_reward(net, tip.height + 1),
        "issuance_per_month": (30.0 * 86400.0 / secs).round() as u64 * params::BLOCK_REWARD,
        "min_payout": params::MIN_PAYOUT, "blob_fee_per_kb": arcade_arc::blob::BLOB_FEE_PER_KB,
    })
}

fn segments(chain: &ArcChain, req: &Value) -> Result<Value, String> {
    let fam = match req["family"].as_str() {
        Some(s) => Some(family_of(s).ok_or_else(|| format!("unknown family {}", s.chars().take(40).collect::<String>()))?),
        None => req["family"].as_u64().map(|f| f as u8),
    };
    let (src, (offset, limit)) = (req["source"].as_str(), page(req));
    let (reg, tip) = (chain.storage(), chain.tip().height);
    let reps = replicas(reg);
    let mut all = listed(reg);
    all.retain(|l| fam.is_none_or(|f| l.entry.family == f) && src.is_none_or(|c| l.entry.chain == c));
    all.sort_by(|a, b| b.height.cmp(&a.height).then(a.entry.first.cmp(&b.entry.first)));
    let total = all.len();
    let rows: Vec<Value> = all.into_iter().skip(offset).take(limit).map(|l| {
        let held = reps.get(&l.id).map(Vec::as_slice).unwrap_or(&[]);
        let n = held.len() as u64;
        json!({
            "id": hex::encode(l.id), "chain": l.entry.chain, "family": family_name(l.entry.family),
            "first": l.entry.first, "last": l.entry.last, "bytes": l.entry.bytes, "root": hex::encode(l.entry.root),
            "poster": who(&l.entry.poster), "confirmed_at": l.height, "settled": l.settled(tip),
            "replicas": n, "weight_each": l.entry.bytes.checked_div(n).unwrap_or(0),
            "holders": held.iter().map(|(id, owner, missed, from, h)| {
                let mut w = who(owner);
                add(&mut w, json!({"replica": hex::encode(id), "missed": missed, "counts_from": from, "registered_at": h}));
                w
            }).collect::<Vec<_>>(),
            "floor": null, "short": null,
        })
    }).collect();
    Ok(json!({"segments": rows, "total": total, "offset": offset}))
}

fn holders(net: &Net, chain: &ArcChain, req: &Value) -> Value {
    let (offset, limit) = page(req);
    let (reg, tip) = (chain.storage(), chain.tip().height);
    let total = reg.total_weight().max(1) as f64;
    let window = params::CHALLENGE_DELAY + 2 * params::ANSWER_WINDOW;
    let mut rows: Vec<Value> = reg.owners().iter().map(|o| {
        let (reps, picks) = (reg.replicas_of(o), reg.audits_of(o));
        let passed = picks.iter().filter(|p| p.passed).count();
        let missed = picks.iter().filter(|p| !p.passed && tip > p.at + window).count();
        let (pay, turn, served, held) = (reg.owner_pay_weight(o), reg.turn_of(o), reg.verdicts_of(o), reg.held_of(o));
        let next = turn.map(|t| {
            let r = tip % net.audit_period;
            tip - r + if t > r { t } else { net.audit_period + t }
        });
        let mut w = who(o);
        add(&mut w, json!({
            "kind": "owner", "address": reg.payout_of(o).and_then(|p| address_of(net, &p)),
            "replicas": reps.len(), "bytes": reps.iter().map(|r| r.0).sum::<u64>(), "missing_audits": reps.iter().filter(|r| r.1 > 0).count(),
            "pay_weight": pay, "draw_weight": weight(reg, o), "share": pay as f64 / total,
            "audits": {"passed": passed, "missed": missed, "running": picks.len() - passed - missed},
            "accrued": reg.accrued_of(&Earner::Owner(*o)),
            "serving": {"served": served.0, "not_served": served.1, "held": held.0, "held_times": held.1},
            "turn": turn, "next_turn": next, "punished": reg.punished(o), "silenced_until": reg.silenced_until(o),
        }));
        w
    }).collect();
    rows.extend(reg.genesis_earners().into_iter().map(|(pay, weight_, keys, accrued)| json!({
        "kind": "genesis", "address": address_of(net, &pay), "keys": keys.iter().map(who).collect::<Vec<_>>(),
        "pay_weight": weight_, "draw_weight": keys.iter().map(|k| weight(reg, k)).sum::<u64>(), "share": weight_ as f64 / total, "accrued": accrued,
    })));
    rows.sort_by(|a, b| b["pay_weight"].as_u64().cmp(&a["pay_weight"].as_u64()));
    json!({"total": rows.len(), "holders": rows.into_iter().skip(offset).take(limit).collect::<Vec<_>>(), "offset": offset, "total_weight": reg.total_weight().to_string()})
}

fn weight(reg: &Registry, k: &Key) -> u64 {
    Storage::weight(reg, k)
}

fn payouts(net: &Net, chain: &ArcChain, req: &Value) -> Value {
    let want = req["blocks"].as_u64().unwrap_or(300).clamp(1, params::AUDIT_PERIOD_BLOCKS);
    let (reg, tip) = (chain.storage(), chain.tip().height);
    // wem ein Auszahlungs-Skript gehoert
    let mut names: HashMap<Vec<u8>, Value> = HashMap::new();
    for o in reg.owners() {
        if let Some((p, s)) = reg.payout_of(&o).and_then(|p| Some((p, arcade_arc::script::pay_to(net, &p)?))) {
            let mut w = who(&o);
            add(&mut w, json!({"address": address_of(net, &p), "kind": "owner"}));
            names.insert(s, w);
        }
    }
    for (pay, ..) in reg.genesis_earners() {
        if let Some(s) = arcade_arc::script::pay_to(net, &pay) {
            names.entry(s).or_insert_with(|| json!({"kind": "genesis", "address": address_of(net, &pay)}));
        }
    }
    #[derive(Default)]
    struct Epoch { first: u64, last: u64, blocks: u64, coinbase: u64, writer: u64, paid: u64, payouts: u64, to: BTreeMap<String, u64> }
    let mut epochs: BTreeMap<u64, Epoch> = BTreeMap::new();
    let mut totals: HashMap<String, (Value, u64, u64)> = HashMap::new();
    let from = tip.saturating_sub(want - 1).max(1);
    for h in from..=tip {
        let Some(block) = chain.id_at(h).and_then(|id| chain.block(&id)) else { continue };
        let Some(cb) = block.txs.first() else { continue };
        let e = epochs.entry(h / params::EPOCH_BLOCKS).or_insert_with(|| Epoch { first: h, ..Default::default() });
        e.last = h;
        e.blocks += 1;
        // der Anteil des Schreibers ist die letzte Ausgabe, an seine Auszahlungsadresse
        let (share, pay) = (params::writer_reward(net, h), reg.writer_payout(&block.header.writer));
        let end = cb.outputs.len();
        for (i, out) in cb.outputs.iter().enumerate() {
            e.coinbase += out.value;
            if i + 1 == end && share > 0 && out.value == share && pay.as_ref() == Some(&out.script_pubkey) {
                e.writer += out.value;
                continue;
            }
            e.paid += out.value;
            e.payouts += 1;
            let hex_ = hex::encode(&out.script_pubkey);
            let who = names.get(&out.script_pubkey).cloned().unwrap_or_else(|| json!({"kind": "unknown", "script": hex_}));
            let label = who["address"].as_str().map_or(hex_, String::from);
            *e.to.entry(label.clone()).or_default() += out.value;
            let t = totals.entry(label).or_insert((who, 0, 0));
            t.1 += out.value;
            t.2 += 1;
        }
    }
    let mut earners: Vec<Value> = totals.into_values().map(|(mut w, sats, n)| {
        add(&mut w, json!({"paid": sats, "payouts": n}));
        w
    }).collect();
    earners.sort_by(|a, b| b["paid"].as_u64().cmp(&a["paid"].as_u64()));
    json!({"from": from, "to": tip, "earners": earners, "pot": reg.pot(), "min_payout": params::MIN_PAYOUT, "coin": COIN,
           "epochs": epochs.iter().rev().map(|(n, e)| json!({"epoch": n, "first": e.first, "last": e.last, "blocks": e.blocks, "minted": e.blocks * params::BLOCK_REWARD,
               "coinbase": e.coinbase, "writer": e.writer, "paid": e.paid, "payouts": e.payouts, "to": e.to})).collect::<Vec<_>>(),
           "note": "coinbase = minted + fees; writer = the block writer's own share; paid = released to earners"})
}

pub fn read(name: &str, req: &Value) -> Result<Value, String> {
    let st = node::st();
    answer(&def().net, &st.chain, name, req)
}

fn answer(net: &Net, chain: &ArcChain, name: &str, req: &Value) -> Result<Value, String> {
    match name {
        "arc_storage_summary" => Ok(summary(net, chain)),
        "arc_segments" => segments(chain, req),
        "arc_holders" => Ok(holders(net, chain, req)),
        "arc_payouts" => Ok(payouts(net, chain, req)),
        _ => Err("unknown read".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Block 0: die Halter von Anfang an tragen alles Gewicht, es gibt noch nichts Versiegeltes; Unbekanntes wird abgelehnt
    #[test]
    fn the_reads_at_block_0() {
        let d = def();
        let chain = arcade_arc::chain::Chain::new(d.net, &d.genesis, crate::settings::Clock, crate::settings::registry().unwrap(), &d.checkpoints);
        let ask = |n: &str, q: Value| answer(&d.net, &chain, n, &q);
        let s = ask("arc_storage_summary", json!({})).unwrap();
        assert_eq!((s["height"].as_u64(), s["owners"].as_u64()), (Some(0), Some(0)));
        let h = ask("arc_holders", json!({"limit": 1})).unwrap();
        assert_eq!(h["total"], s["genesis_earners"]);
        assert_eq!((h["holders"].as_array().unwrap().len(), h["holders"][0]["kind"].as_str()), (1, Some("genesis")));
        let all = ask("arc_holders", json!({})).unwrap();
        let share: f64 = all["holders"].as_array().unwrap().iter().map(|x| x["share"].as_f64().unwrap()).sum();
        assert!((share - 1.0).abs() < 1e-9, "{share}");
        let g = ask("arc_segments", json!({"family": "blocks"})).unwrap();
        assert_eq!(g["total"].as_u64(), s["families"].as_array().unwrap().iter().filter(|f| f["family"] == "blocks").map(|f| f["segments"].as_u64()).sum());
        assert_eq!(ask("arc_payouts", json!({})).unwrap()["earners"], json!([]));
        assert!(ask("arc_segments", json!({"family": "nonsense"})).is_err() && ask("arc_blobs", json!({})).is_err());
    }
}
