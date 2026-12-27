//! Was die Arcade fuer eine App aufbewahrt: arcade.storage (Stufe C der App-Laufzeit).
//! Eine Seite in der Sandbox hat keinen eigenen Browser-Speicher; das App-Fenster fragt hier fuer sie, je
//! angemeldetem Konto und App getrennt (<state>/pagestore/<sha256(Konto)[..16]>/app-<sha256(App)[..16]>.json).
//! Die App ist ihre feste Kennung (apps.rs: Chain, IP oder Ersteller, Name), nicht die Inschrift: eine neue Version findet den
//! Stand der alten (Website-Plan 2026-12-26, D10; in arcade-v1 beginnt man dann bei null), und MoonBrix-Apps koennen auch
//! speichern (D5). Bis dahin hing er an der Spielseite: eine solche Datei wird beim ersten Zugriff umbenannt. Die Seite selbst
//! erreicht das nie: nur das App-Fenster mit der Anmeldung des Nutzers (Cookie, SameSite=Strict; aus der Sandbox
//! geht kein Cookie mit).
//!
//! Grenzen wie die Arcades (dogecoin-arcade pagestore.py): Schluessel 256 Zeichen, Wert 64 KiB, je Seite 1 MiB und
//! 1000 Schluessel; je Schluessel die letzten 10 frueheren Werte (history), alle zusammen hoechstens 1 MiB je Seite.

use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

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

/// Die Datei eines Kontos fuer eine App. `which`: ihre Seite, Karte (auch die einer aelteren Version) oder Kennung
fn path(app: &App, account: &str, which: &str) -> Result<PathBuf, String> {
    let id = |t: &str| crate::apps::find(app, t).and_then(|a| a["id"].as_str().map(String::from));
    let key = id(which).ok_or("this app is not enabled on this arcade")?;
    let who = hex::encode(&Sha256::digest(account.as_bytes())[..16]);
    Ok(place(&app.cfg.state.join("pagestore").join(who), &key, &|t| id(t).as_deref() == Some(key.as_str())))
}

/// Die Datei der App `key` in `dir`; gibt es noch keine, wird die einer ihrer Seiten von frueher (`same`) dazu, die juengste
fn place(dir: &Path, key: &str, same: &dyn Fn(&str) -> bool) -> PathBuf {
    let p = dir.join(format!("app-{}.json", hex::encode(&Sha256::digest(key.as_bytes())[..16])));
    if !p.exists() {
        let old = std::fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| {
            e.path().file_stem().and_then(|s| s.to_str()).is_some_and(|t| t.len() == 64 && e.path().extension().is_some_and(|x| x == "json") && same(t))
        }).max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok());
        if let Some(e) = old {
            if let Err(why) = std::fs::rename(e.path(), &p) {
                crate::log(&format!("Speicher einer App: {why}"));
            }
        }
    }
    p
}

fn load(p: &Path) -> Value {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({"items": {}, "history": {}}))
}

fn save(p: &Path, v: &Value) -> Result<(), String> {
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, v.to_string()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// Alles fuer eine App
pub fn items(app: &App, account: &str, which: &str) -> Result<Value, String> {
    Ok(load(&path(app, account, which)?)["items"].clone())
}

/// Eine Aenderung: set, remove, clear; oder history (fruehere Werte)
pub fn op(app: &App, account: &str, which: &str, b: &Value) -> Result<Value, String> {
    let file = path(app, account, which)?;
    let mut v = load(&file);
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
    save(&file, &v)?;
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

    /// D10: der Stand einer App ueberlebt eine neue Version; eine Datei von frueher (je Spielseite) wird beim ersten Zugriff
    /// ihre, eine fremde bleibt liegen
    #[test]
    fn a_save_from_before_becomes_the_apps() {
        let d = std::env::temp_dir().join(format!("pagestore-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (old, newer, other) = ("a1".repeat(32), "a2".repeat(32), "a3".repeat(32));
        // noch gar nichts da: ein neuer Pfad, nichts wird angelegt
        let same = |t: &str| t == old || t == newer;
        let p = place(&d, "app:arctest:ME:chess", &same);
        assert!(!p.exists() && !d.exists());
        std::fs::create_dir_all(&d).unwrap();
        let put = |t: &str, v: &str, at: u64| {
            let f = d.join(format!("{t}.json"));
            std::fs::write(&f, json!({"items": {"k": v}, "history": {}}).to_string()).unwrap();
            std::fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at)).unwrap();
        };
        put(&old, "first", 1_000);
        put(&newer, "second", 2_000);
        put(&other, "not mine", 3_000);
        assert_eq!(load(&place(&d, "app:arctest:ME:chess", &same))["items"], json!({"k": "second"}), "the newest of its own");
        assert!(d.join(format!("{old}.json")).exists() && d.join(format!("{other}.json")).exists() && !d.join(format!("{newer}.json")).exists());
        // ab jetzt zaehlt nur noch ihre eigene Datei
        save(&p, &json!({"items": {"k": "third"}, "history": {}})).unwrap();
        assert_eq!(load(&place(&d, "app:arctest:ME:chess", &same))["items"], json!({"k": "third"}));
        assert_ne!(place(&d, "app:kot:7:chess", &|_| false), p);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
