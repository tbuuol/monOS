//! Was die Arcade fuer eine eingeschriebene Seite (App) aufbewahrt: arcade.storage (Stufe C der App-Laufzeit).
//! Eine Seite in der Sandbox hat keinen eigenen Browser-Speicher; das App-Fenster fragt hier fuer sie, je
//! angemeldetem Konto und Inschrift getrennt (<state>/pagestore/<sha256(Konto)[..16]>/<txid>.json). Die Seite selbst
//! erreicht das nie: nur das App-Fenster mit der Anmeldung des Nutzers (Cookie, SameSite=Strict; aus der Sandbox
//! geht kein Cookie mit).
//!
//! Grenzen wie die Arcades (dogecoin-arcade pagestore.py): Schluessel 256 Zeichen, Wert 64 KiB, je Seite 1 MiB und
//! 1000 Schluessel; je Schluessel die letzten 10 frueheren Werte (history), alle zusammen hoechstens 1 MiB je Seite.

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::App;

const MAX_KEY: usize = 256;
const MAX_VALUE: usize = 64 * 1024;
const MAX_TOTAL: usize = 1024 * 1024;
const MAX_KEYS: usize = 1000;
const HISTORY: usize = 10;
/// Sicherheits-Fix 2026-12-20 (A-04): alle frueheren Werte einer Seite zusammen hoechstens so viele Bytes. Vorher zaehlte
/// nur `items`: set + remove schob je Runde 64 KiB in die History, ohne Grenze (eine Datei hatte 391 MB). Darueber
/// fallen die aeltesten frueheren Werte weg, ueber alle Schluessel.
const MAX_HISTORY_TOTAL: usize = 1024 * 1024;

fn path(app: &App, account: &str, txid: &str) -> std::path::PathBuf {
    let who = hex::encode(&Sha256::digest(account.as_bytes())[..16]);
    app.cfg.state.join("pagestore").join(who).join(format!("{txid}.json"))
}

fn load(app: &App, account: &str, txid: &str) -> Value {
    std::fs::read_to_string(path(app, account, txid)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({"items": {}, "history": {}}))
}

fn save(app: &App, account: &str, txid: &str, v: &Value) -> Result<(), String> {
    let p = path(app, account, txid);
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, v.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

fn valid_page(txid: &str) -> Result<(), String> {
    if crate::appnets::inscription(txid).is_none() {
        return Err("no such inscription".into());
    }
    Ok(())
}

/// Alles fuer eine Seite
pub fn items(app: &App, account: &str, txid: &str) -> Result<Value, String> {
    valid_page(txid)?;
    Ok(load(app, account, txid)["items"].clone())
}

/// Eine Aenderung: set, remove, clear; oder history (fruehere Werte)
pub fn op(app: &App, account: &str, txid: &str, b: &Value) -> Result<Value, String> {
    valid_page(txid)?;
    let mut v = load(app, account, txid);
    let key = b["key"].as_str().unwrap_or("").to_string();
    let push_old = |v: &mut Value, k: &str| {
        if let Some(old) = v["items"].get(k).cloned() {
            let h = v["history"].as_object_mut().unwrap().entry(k.to_string()).or_insert(json!([]));
            let a = h.as_array_mut().unwrap();
            a.insert(0, json!({"value": old, "replaced": crate::now()}));
            a.truncate(HISTORY);
        }
    };
    match b["op"].as_str() {
        Some("set") => {
            let value = b["value"].as_str().map(String::from).unwrap_or_else(|| b["value"].to_string());
            if key.is_empty() || key.chars().count() > MAX_KEY {
                return Err(format!("a key is 1 to {MAX_KEY} characters"));
            }
            if value.chars().count() > MAX_VALUE {
                return Err(format!("a value is at most {MAX_VALUE} characters"));
            }
            let items = v["items"].as_object().cloned().unwrap_or_default();
            if !items.contains_key(&key) && items.len() >= MAX_KEYS {
                return Err(format!("at most {MAX_KEYS} keys per page"));
            }
            let total: usize = items.iter().filter(|(k, _)| **k != key).map(|(k, x)| k.len() + x.as_str().map_or(0, str::len)).sum::<usize>() + key.len() + value.len();
            if total > MAX_TOTAL {
                return Err("this page keeps at most 1 MiB".into());
            }
            push_old(&mut v, &key);
            v["items"][&key] = json!(value);
        }
        Some("remove") => {
            push_old(&mut v, &key);
            if let Some(o) = v["items"].as_object_mut() {
                o.remove(&key);
            }
        }
        Some("clear") => {
            let keys: Vec<String> = v["items"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
            for k in keys {
                push_old(&mut v, &k);
            }
            v["items"] = json!({});
        }
        Some("history") => {
            let h = v["history"].as_object().cloned().unwrap_or_default();
            let out: Map<String, Value> = if key.is_empty() { h } else { h.into_iter().filter(|(k, _)| *k == key).collect() };
            return Ok(json!({"history": out}));
        }
        _ => return Err("op must be set, remove, clear or history".into()),
    }
    trim_history(&mut v);
    save(app, account, txid, &v)?;
    Ok(json!({}))
}

/// Kuerzt die History auf MAX_HISTORY_TOTAL Bytes (Schluessel + Werte), die aeltesten frueheren Werte zuerst; leere
/// Schluessel fallen weg (Sicherheits-Fix 2026-12-20, A-04).
fn trim_history(v: &mut Value) {
    let Some(h) = v["history"].as_object_mut() else { return };
    let size = |e: &Value| e["value"].as_str().map_or_else(|| e["value"].to_string().len(), str::len);
    let mut total: usize = h.iter().map(|(k, a)| a.as_array().map_or(0, |a| a.iter().map(|e| k.len() + size(e)).sum())).sum();
    while total > MAX_HISTORY_TOTAL {
        // der aelteste fruehere Wert: in jeder Liste steht er hinten
        let Some(k) = h
            .iter()
            .filter_map(|(k, a)| a.as_array()?.last().map(|e| (k.clone(), e["replaced"].as_u64().unwrap_or(0))))
            .min_by_key(|x| x.1)
            .map(|x| x.0)
        else {
            break;
        };
        let a = h.get_mut(&k).and_then(Value::as_array_mut).unwrap();
        if let Some(e) = a.pop() {
            total -= k.len() + size(&e);
        }
        if a.is_empty() {
            h.remove(&k);
        }
    }
    h.retain(|_, a| a.as_array().is_some_and(|a| !a.is_empty()));
}

#[cfg(test)]
mod secfix_tests {
    use super::*;

    #[test]
    fn history_stays_within_its_total_oldest_first() {
        let big = "x".repeat(MAX_VALUE);
        let mut v = json!({"items": {}, "history": {}});
        // 40 Schluessel mit je einem frueheren Wert von 64 KiB = 2,5 MiB, Zeit = Nummer
        for i in 0..40u64 {
            v["history"][format!("k{i}")] = json!([{"value": big, "replaced": 1000 + i}]);
        }
        trim_history(&mut v);
        let h = v["history"].as_object().unwrap();
        let total: usize = h.iter().map(|(k, a)| a.as_array().unwrap().iter().map(|e| k.len() + e["value"].as_str().unwrap().len()).sum::<usize>()).sum();
        assert!(total <= MAX_HISTORY_TOTAL);
        assert!(h.len() >= 15);
        // die aeltesten sind weg, der neueste ist da
        assert!(!h.contains_key("k0"));
        assert!(h.contains_key("k39"));
    }

    #[test]
    fn a_small_history_is_left_alone() {
        let mut v = json!({"items": {"a": "1"}, "history": {"a": [{"value": "0", "replaced": 5}]}});
        let before = v.clone();
        trim_history(&mut v);
        assert_eq!(v, before);
    }
}
