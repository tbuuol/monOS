//! Current-state ledger hashes (spec 7.2) and logical state hashes (spec 7.3).

use crate::addr::hex;
use crate::amount::scaled_u128;
use crate::hash::{canonical_hash, rows_hash, utf16_cmp, StateStream};
use crate::ltc20::{balance_load, Reservation, Token};
use crate::names::domain;
use crate::place::Places;
use crate::store::{seq_of, u32_at, Db, Plugin, R};
use crate::Config;
use chaind_core::kv::RoTxn;
use serde_json::{json, Value};
use std::collections::HashMap;

pub const OPI_REVISION: &str = "7933f5d05d978fc226df8126026ed92f8c45d03b";
pub const APP_VERSION: &str = "0.1.1";
pub const RULESET: &str = "litecoin-ord-cf15b1ca/sparse-v2";
/// Bitcoin (user 2026-12-11): the same port of ord, with Bitcoin's parameters
pub const BTC_RULESET: &str = "bitcoin-ord-cf15b1ca/sparse-v2";

/// The ruleset of this thread's chain
pub fn ruleset() -> &'static str {
  match crate::chain() {
    crate::Chain::Litecoin => RULESET,
    crate::Chain::Bitcoin => BTC_RULESET,
  }
}

/// Plugin identities (spec 9.1): (kind, version, parameters, state schema). Bitcoin (user 2026-12-11): its own tag,
/// ticker bytes, suffixes and Unicode 17 lowercasing (Litecoin unchanged)
pub fn identity(p: Plugin, cfg: &Config) -> (&'static str, &'static str, Value, &'static str) {
  let btc = crate::chain() == crate::Chain::Bitcoin;
  match p {
    Plugin::Litemaps if btc => (
      "maps",
      "opi-numbered-claims-v1",
      json!({"constraint":"canonical_block_height_lte_inscription_height","mime":"opi_text_plain_exact_or_params",
        "opi_revision":OPI_REVISION,"profile":"opi-classic-v2","suffix":".bitmap"}),
      "map-ledger-v1",
    ),
    Plugin::Ltc20 if btc => (
      "tokens",
      "brc20-fixed-point-v1/unicode-17.0.0",
      json!({"max_decimals":18,"network":cfg.network_report,"opi_revision":OPI_REVISION,"profile":"opi-classic-v2",
        "protocol_tag":"brc-20","rules":"fixed-point-v1","ticker_bytes":[4,5,6]}),
      "opi-classic-token-ledger-v1",
    ),
    Plugin::Names if btc => (
      "names",
      "opi-sns-v2/unicode-(17, 0, 0)",
      json!({"all_domains":true,"constraint":"opi_sns","opi_revision":OPI_REVISION,"profile":"opi-classic-v2","suffix":null}),
      "opi-sns-ledger-v1",
    ),
    Plugin::Litemaps => (
      "maps",
      "opi-numbered-claims-v1",
      json!({"constraint":"canonical_block_height_lte_inscription_height","mime":"opi_text_plain_prefix",
        "opi_revision":OPI_REVISION,"profile":"opi-classic-v2","suffix":".litemap"}),
      "map-ledger-v1",
    ),
    Plugin::Ltc20 => (
      "tokens",
      "ltc20-fixed-point-v1/unicode-16.0.0",
      json!({"max_decimals":18,"network":cfg.network_report,"opi_revision":OPI_REVISION,"profile":"opi-classic-v2",
        "protocol_tag":"ltc-20","rules":"fixed-point-v1","ticker_bytes":[4,5]}),
      "opi-classic-token-ledger-v1",
    ),
    Plugin::Names => (
      "names",
      "opi-sns-v2/unicode-(16, 0, 0)",
      json!({"all_domains":false,"constraint":"opi_sns","opi_revision":OPI_REVISION,"profile":"opi-classic-v2","suffix":".ltc"}),
      "opi-sns-ledger-v1",
    ),
  }
}

fn context(cfg: &Config, id: &str, schema: &str, parameters: Value) -> Value {
  json!({"chain":crate::chain().name(),"network":cfg.network,"start_height":cfg.start,"id":id,"schema":schema,"parameters":parameters})
}

/// Every balance (tick, script, available, reserved)
pub fn balances(r: &RoTxn, db: &Db) -> R<Vec<(String, Vec<u8>, u128, u128)>> {
  let mut out = Vec::new();
  db.prefix(r, b"tB", &mut |k, v| {
    let rest = &k[2..];
    let z = rest.iter().position(|&b| b == 0).ok_or("ltc20: balance key unreadable")?;
    let (a, res) = balance_load(v);
    out.push((String::from_utf8_lossy(&rest[..z]).to_string(), v[32..].to_vec(), a, res));
    Ok(true)
  })?;
  Ok(out)
}

pub fn tokens(r: &RoTxn, db: &Db) -> R<Vec<Token>> {
  let mut out = Vec::new();
  db.prefix(r, b"tT", &mut |_, v| {
    out.push(serde_json::from_slice(v).map_err(|e| e.to_string())?);
    Ok(true)
  })?;
  Ok(out)
}

/// Every name with its inscription's sequence number, by the number
pub fn names(r: &RoTxn, db: &Db) -> R<Vec<(String, u32)>> {
  let mut out = Vec::new();
  db.prefix(r, b"nI", &mut |k, v| {
    out.push((String::from_utf8_lossy(v).into_owned(), u32_at(k, 2)));
    Ok(true)
  })?;
  Ok(out)
}

/// Every claimed block with its inscription's sequence number, by the block
pub fn claims(r: &RoTxn, db: &Db) -> R<Vec<(u32, u32)>> {
  let mut out = Vec::new();
  db.prefix(r, b"mR", &mut |k, v| {
    out.push((u32_at(k, 2), seq_of(v)?));
    Ok(true)
  })?;
  Ok(out)
}

/// Every namespace with its inscription's sequence number
pub fn namespaces(r: &RoTxn, db: &Db) -> R<Vec<(String, u32)>> {
  let mut out = Vec::new();
  db.prefix(r, b"nS", &mut |_, v| {
    let text = v.get(4..).ok_or("names: namespace unreadable")?;
    out.push((String::from_utf8_lossy(text).into_owned(), seq_of(&v[..4])?));
    Ok(true)
  })?;
  Ok(out)
}

/// Decimals of every token
fn decimals(r: &RoTxn, db: &Db) -> R<HashMap<String, u8>> {
  Ok(tokens(r, db)?.into_iter().map(|t| (t.ticker, t.dec)).collect())
}

/// current_balances_hash (spec 7.2)
pub fn ledger_ltc20(r: &RoTxn, db: &Db) -> R<String> {
  let dec = decimals(r, db)?;
  let mut rows: Vec<(String, String, String)> = Vec::new();
  for (tick, script, a, res) in balances(r, db)? {
    if a + res == 0 {
      continue;
    }
    let d = *dec.get(&tick).unwrap_or(&18);
    let row = format!("{};{tick};{};{}", hex(&script), scaled_u128(a + res, d), scaled_u128(a, d));
    rows.push((hex(&script), tick, row));
  }
  rows.sort_by(|x, y| utf16_cmp(&x.0, &y.0).then_with(|| utf16_cmp(&x.1, &y.1)));
  let mut out: Vec<String> = rows.into_iter().map(|x| x.2).collect();
  // BRC2.0 (Bitcoin): then `prog;<wallet>;<ticker>;<amount>` of every non-zero EVM balance, wallet then ticker in
  // JavaScript order (OPI api/brc20.rs prog_balance_entries; brc20-spec H4)
  let mut prog = prog_balances(r, db)?;
  prog.sort_by(|x, y| utf16_cmp(&x.0, &y.0).then_with(|| utf16_cmp(&x.1, &y.1)));
  out.extend(prog.into_iter().map(|(w, t, a)| format!("prog;{w};{t};{a}")));
  Ok(rows_hash(&out))
}

/// Every non-zero BRC2.0 balance: (wallet, ticker, amount); empty on Litecoin
pub fn prog_balances(r: &RoTxn, db: &Db) -> R<Vec<(String, String, u128)>> {
  let mut v = Vec::new();
  db.prefix(r, b"tM", &mut |k, val| {
    let rest = &k[2..];
    if rest.len() >= 42 {
      let amount: u128 = std::str::from_utf8(val).ok().and_then(|s| s.parse().ok()).ok_or("brc20prog: balance unreadable")?;
      v.push((String::from_utf8_lossy(&rest[..42]).into_owned(), String::from_utf8_lossy(&rest[42..]).into_owned(), amount));
    }
    Ok(true)
  })?;
  Ok(v)
}

/// The number of wallets with a non-zero BRC2.0 balance of `ticker` (OPI prog_holders)
pub fn prog_holders(r: &RoTxn, db: &Db, ticker: &str) -> R<u64> {
  let mut n = 0u64;
  db.prefix(r, &crate::store::k(&[b"tL", &crate::store::be32(ticker.len() as u32), ticker.as_bytes()]), &mut |_, _| {
    n += 1;
    Ok(true)
  })?;
  Ok(n)
}

/// current_bitmaps_hash
pub fn ledger_maps(r: &RoTxn, db: &Db, at: &mut Places) -> R<String> {
  let c = claims(r, db)?;
  let ids = at.ids(&c.iter().map(|x| x.1).collect::<Vec<_>>())?;
  Ok(rows_hash(&c.iter().map(|(h, seq)| format!("{h};{}", ids[seq])).collect::<Vec<_>>()))
}

/// current_sns_names_hash
pub fn ledger_names(r: &RoTxn, db: &Db, at: &mut Places) -> R<String> {
  let mut n = at.registrations(names(r, db)?.into_iter().map(|(n, seq)| (n, None, seq)).collect())?;
  n.sort_by_key(|x| x.number);
  Ok(rows_hash(&n.iter().map(|x| format!("{};{};{};{}", x.name, domain(&x.name), x.id, x.number)).collect::<Vec<_>>()))
}

/// The records of a plugin's logical state, in hash order
pub fn plugin_records(r: &RoTxn, db: &Db, p: Plugin, at: &mut Places) -> R<Vec<(String, Value)>> {
  let mut out = Vec::new();
  match p {
    Plugin::Ltc20 => {
      let mut toks = tokens(r, db)?;
      toks.sort_by(|a, b| a.ticker.as_bytes().cmp(b.ticker.as_bytes()));
      for t in &toks {
        out.push((
          format!("token/{}", t.ticker),
          json!({"ticker":t.ticker,"deployment":t.deployment,"decimals":t.dec,"maximum":t.max.to_string(),
            "mint_limit":t.lim.to_string(),"minted":t.minted.to_string(),"burned":t.burned.to_string(),
            "unattributed":t.unattributed.to_string(),"holders":t.holders,"self_mint":t.self_mint}),
        ));
      }
      let mut bal: Vec<(String, Value)> = balances(r, db)?
        .into_iter()
        .filter(|x| x.2 + x.3 > 0)
        .map(|(t, s, a, res)| (format!("balance/{t}/{}", hex(&s)), json!({"available":a.to_string(),"reserved":res.to_string()})))
        .collect();
      bal.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      out.extend(bal);
      let mut tr = Vec::new();
      db.prefix(r, b"tR", &mut |_, v| {
        let res: Reservation = serde_json::from_slice(v).map_err(|e| e.to_string())?;
        tr.push((
          format!("transfer/{}", res.insc.id),
          json!({"ticker":res.ticker,"sender_script":res.sender,"amount":res.amount.to_string(),
            "inscription":res.insc.projection(),"original_ticker":res.original}),
        ));
        Ok(true)
      })?;
      tr.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      out.extend(tr);
    }
    Plugin::Names => {
      let mut n = Vec::new();
      let mut assets = Vec::new();
      for (name, seq) in names(r, db)? {
        let insc = at.insc(seq)?;
        assets.push((format!("asset/{}", insc.id), json!(format!("name/{name}"))));
        n.push((format!("name/{name}"), json!({"name":name,"claimed_height":null,"inscription":insc.projection()})));
      }
      n.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      assets.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      let mut ns = Vec::new();
      for x in at.registrations(namespaces(r, db)?.into_iter().map(|(n, seq)| (n, None, seq)).collect())? {
        ns.push((format!("namespace/{}", x.name), json!({"namespace":x.name,"inscription_id":x.id,"inscription_number":x.number})));
      }
      ns.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      out.extend(n);
      out.extend(assets);
      out.extend(ns);
    }
    Plugin::Litemaps => {
      let mut c = Vec::new();
      let mut assets = Vec::new();
      for (h, seq) in claims(r, db)? {
        let insc = at.insc(seq)?;
        assets.push((format!("asset/{}", insc.id), json!(format!("claim/{h}"))));
        c.push((format!("claim/{h}"), json!({"name":format!("{h}{}", crate::maps::suffix()),"claimed_height":h,"inscription":insc.projection()})));
      }
      c.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      assets.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
      out.extend(c);
      out.extend(assets);
    }
  }
  Ok(out)
}

/// (hash, record count) of a plugin
pub fn plugin_hash(r: &RoTxn, db: &Db, cfg: &Config, p: Plugin, at: &mut Places) -> R<(String, u64)> {
  let (_, _, params, schema) = identity(p, cfg);
  let mut s = StateStream::new(&context(cfg, p.id(), schema, params))?;
  for (k, v) in plugin_records(r, db, p, at)? {
    s.record(&k, &v)?;
  }
  let n = s.records();
  Ok((s.finish(), n))
}

/// The checkpoint of a report: the tip block
pub struct Checkpoint {
  pub height: u32,
  pub hash: String,
  pub previous_hash: String,
  pub timestamp: u32,
}

/// The hash report (spec 7.3): `plugins` in id order. Without the engine's part (2026-12-24): it hashes every
/// inscription's tracking state, which is not kept any more
pub fn report(cfg: &Config, cp: &Checkpoint, plugins: &[(Plugin, String, u64)]) -> R<Value> {
  let mut s = StateStream::new(&context(cfg, "combined", "combined-state-v1", json!({})))?;
  let mut list = Vec::new();
  for (p, h, n) in plugins {
    let (_, version, params, schema) = identity(*p, cfg);
    s.record(&format!("plugin/{}", p.id()), &json!({"schema": schema, "hash": h}))?;
    list.push(json!({"id": p.id(), "version": version, "parameters": params, "schema": schema, "hash": h, "records": n}));
  }
  let state_hash = s.finish();
  let commitment = canonical_hash(&json!({"domain":"ord-metaprotocol/checkpoint/v1","state_hash":state_hash,
    "height":cp.height,"block_hash":cp.hash}))?;
  Ok(json!({
    "algorithm":"sha256","encoding":"ord-metaprotocol-state-v1","application_version":APP_VERSION,"index_ruleset":ruleset(),
    "context":{"chain":crate::chain().name(),"network":cfg.network_report,"start_height":cfg.start},
    "checkpoint":{"height":cp.height,"hash":cp.hash,"previous_hash":cp.previous_hash,"timestamp":cp.timestamp},
    "engine": null,
    "plugins": list, "state_hash": state_hash, "checkpoint_commitment": commitment,
  }))
}
