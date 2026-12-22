//! Repositories der ARCADE-Chain, nur was in der Kette steht (arcade-v1 arcaded arcledger.rs repos/repo/items): die Texte
//! und Dateien dahinter sind Blobs, die holt und liefert der Admin (arcgit.rs)

use arcade_ledger::{engine as led, repos};
use arcade_store::KeyBuf;
use serde_json::{json, Value};

use crate::sync::Led;

type R = Result<Value, String>;

fn full(name: &str) -> Result<String, String> {
    repos::full_name(name, None).map_err(|e| format!("{name}: {e}"))
}

/// Zeilen mit diesem Anfang: (Schluessel dahinter, Wert)
fn scan(l: &Led, table: &str, pre: &[u8]) -> Result<Vec<(Vec<u8>, Value)>, String> {
    let rows = l.db.store(0).read(|r| r.scan_prefix(table, pre)).map_err(|e| e.to_string())?;
    Ok(rows.into_iter().map(|(k, v)| (k[pre.len()..].to_vec(), serde_json::from_slice(&v).unwrap_or(Value::Null))).collect())
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn number(k: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(k.get(..4)?.try_into().ok()?))
}

/// Ereignisse mit der Hoehe vorn im Schluessel
fn with_height(rows: Vec<(Vec<u8>, Value)>) -> Vec<Value> {
    rows.into_iter().filter_map(|(k, mut v)| {
        v.as_object_mut()?.insert("height".into(), json!(number(&k)?));
        Some(v)
    }).collect()
}

pub fn list(l: &Led, owner: Option<&str>) -> R {
    let owner = owner.map(|o| format!("{}/", crate::names::norm(o))).unwrap_or_default();
    let rows = scan(l, led::REPO, &KeyBuf::new().u16(l.c()).bytes(owner.as_bytes()).done())?;
    Ok(json!({"repos": rows.into_iter().map(|(k, v)| json!({"repo": format!("@{owner}{}", text(&k)), "manifest": v["m"], "fork": v["fork"], "pushes": v["n"]})).collect::<Vec<_>>()}))
}

pub fn one(l: &Led, name: &str) -> R {
    let f = full(name)?;
    let key = KeyBuf::new().u16(l.c()).bytes(f.as_bytes()).done();
    let row = l.db.store(0).read(|r| r.get(led::REPO, &key)).map_err(|e| e.to_string())?.ok_or_else(|| format!("no repository @{f} on the ARCADE chain"))?;
    let row: Value = serde_json::from_slice(&row).map_err(|e| e.to_string())?;
    let pre = [&key[..], &[0]].concat();
    let maint: Vec<String> = scan(l, led::REPO_MAINT, &pre)?.iter().map(|(k, _)| text(k)).collect();
    Ok(json!({"repo": format!("@{f}"), "manifest": row["m"], "fork": row["fork"], "pushes": row["n"], "by": row["by"], "height": row["h"],
        "maintainers": maint, "log": with_height(scan(l, led::REPO_LOG, &pre)?)}))
}

/// Issues und Pulls; `body` und die `b` der Ereignisse nennen Blobs
pub fn items(l: &Led, repo: &str, only: Option<u32>) -> R {
    let f = full(repo)?;
    let pre = KeyBuf::new().u16(l.c()).bytes(f.as_bytes()).u8(0).done();
    let mut out = Vec::new();
    for (k, v) in scan(l, led::REPO_ITEM, &pre)? {
        let Some(n) = number(&k).filter(|n| only.is_none_or(|o| o == *n)) else { continue };
        let events = with_height(scan(l, led::REPO_EVENT, &[&pre[..], &n.to_be_bytes()].concat())?);
        let state = ["", "open", "closed", "merged"].get(v["s"].as_u64().unwrap_or(0) as usize).copied().unwrap_or("");
        out.push(json!({"number": n, "kind": if v["k"] == 2 { "pull" } else { "issue" }, "by": v["by"], "state": state, "height": v["h"], "txid": v["txid"], "body": v["b"], "events": events}));
    }
    Ok(json!({"repo": format!("@{f}"), "items": out}))
}
