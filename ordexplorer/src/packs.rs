//! Karten-Packs (Nutzer 2026-12-31): die Seite zeichnet die eigenen Karten selbst, mit der eigenen Kopie des Haupt-Scripts
//! (/cards-engine.js), statt fremdes HTML auszufuehren. Dafuer braucht sie alle Karten in ihrer Reihenfolge und die Hashes
//! ihrer Bloecke. Eine Karte ist nur, was vom Haupt-Script abstammt und genau den freigegebenen Inhalt hat.
//!
//! <daten>/packs.json: {"tltc": "<Haupt-Script>"}; ohne die Datei gibt es auf keiner Kette Karten.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::content;
use crate::list::List;
use crate::node::NodeErr;

/// Byte fuer Byte wie in admin/web/arcade/packsign.js und chaind/packsign/mint.html
const MINT: &str = "<!doctype html><meta charset=\"utf-8\"><body><script src=\"/content/PARENT_ID\"></script>";
/// ord's Seiten
const PAGE: usize = 100;

/// Was gelesen ist: gilt, solange es keinen Reorg gab (cuts); Kinder kommen nur hinten dazu
#[derive(Default, Clone)]
struct Seen {
    cuts: u64,
    parent: String,
    /// (Id, Hoehe, echte Karte?)
    list: Vec<(String, u64, bool)>,
    hashes: BTreeMap<u64, String>,
}

pub struct Packs {
    file: PathBuf,
    seen: Mutex<HashMap<&'static str, Seen>>,
}

/// Steht an der Inschrift genau der freigegebene Inhalt?
fn genuine(c: &Value, parent: &str) -> bool {
    c["content_encoding"].is_null() && c["body"].as_str().and_then(content::unhex).is_some_and(|b| b == MINT.replace("PARENT_ID", parent).as_bytes())
}

/// {"parent", "txs": [[txid, Hoehe, [Nummern]]], "hashes": {Hoehe: Hash}, "other": [Kinder, die keine Karten sind]}
fn told(s: &Seen) -> Value {
    let mut txs: Vec<(&str, u64, Vec<u64>)> = Vec::new();
    for (id, h, _) in &s.list {
        let Some((t, i)) = id.split_once('i') else { continue };
        let i = i.parse().unwrap_or(0);
        match txs.last_mut().filter(|x| x.0 == t) {
            Some(x) => x.2.push(i),
            None => txs.push((t, *h, vec![i])),
        }
    }
    let other: Vec<&str> = s.list.iter().filter(|c| !c.2).map(|c| c.0.as_str()).collect();
    json!({"parent": s.parent, "txs": txs, "hashes": s.hashes, "other": other})
}

impl Packs {
    pub fn new(file: PathBuf) -> Packs {
        Packs { file, seen: Mutex::default() }
    }

    fn parent(&self, net: &str) -> Option<String> {
        let v: Value = serde_json::from_slice(&std::fs::read(&self.file).ok()?).ok()?;
        v[net].as_str().filter(|p| content::is_id(p)).map(String::from)
    }

    pub fn all(&self, l: &List) -> Result<Value, NodeErr> {
        let Some(parent) = self.parent(l.id) else { return Ok(json!({"parent": null})) };
        let cuts = l.read().cuts;
        // einer liest, die anderen warten: danach steht es fuer alle da
        let mut all = self.seen.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = all.get(l.id).filter(|s| s.cuts == cuts && s.parent == parent).cloned().unwrap_or(Seen { cuts, parent: parent.clone(), ..Default::default() });
        let mut page = s.list.len() / PAGE;
        loop {
            let v = l.node.one("ord_children", json!([parent, page]))?;
            let bad = || (-1, "no list of cards".to_string());
            let ids: Vec<&str> = v["ids"].as_array().ok_or_else(bad)?.iter().map(Value::as_str).collect::<Option<_>>().ok_or_else(bad)?;
            // was von dieser Seite schon da ist, muss dasselbe sein, sonst von vorn
            let have = s.list.len() - page * PAGE;
            if ids.len() < have || s.list[page * PAGE..].iter().zip(&ids).any(|(a, b)| a.0 != **b) {
                all.remove(l.id);
                return Err((0, "the chain is changing right now".into()));
            }
            let new = &ids[have..];
            let mut calls: Vec<(&str, Value)> = new.iter().map(|i| ("ord_inscription", json!([i]))).collect();
            calls.extend(new.iter().map(|i| ("ord_content", json!([i]))));
            // alles oder nichts: eine Karte, die fehlt, machte alle spaeteren falsch
            let got = l.node.many(&calls)?.into_iter().collect::<Result<Vec<_>, _>>()?;
            let mut add = Vec::new();
            for (k, id) in new.iter().enumerate() {
                add.push((id.to_string(), got[k]["height"].as_u64().ok_or_else(bad)?, genuine(&got[new.len() + k], &parent)));
            }
            let mut want: Vec<u64> = add.iter().map(|c| c.1).filter(|h| !s.hashes.contains_key(h)).collect();
            want.dedup();
            let calls: Vec<(&str, Value)> = want.iter().map(|h| ("getblockhash", json!([h]))).collect();
            for (h, r) in want.iter().zip(l.node.many(&calls)?) {
                s.hashes.insert(*h, r?.as_str().ok_or_else(bad)?.to_string());
            }
            s.list.extend(add);
            if v["more"] != true {
                break;
            }
            page += 1;
        }
        let out = told(&s);
        all.insert(l.id, s);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_approved_content_is_a_card() {
        let p = format!("{}i0", "ab".repeat(32));
        let hex = |t: &str| t.bytes().map(|b| format!("{b:02x}")).collect::<String>();
        let good = MINT.replace("PARENT_ID", &p);
        assert_eq!(good.len(), 142);
        assert!(genuine(&json!({"body": hex(&good), "content_encoding": null}), &p));
        assert!(!genuine(&json!({"body": hex(&good), "content_encoding": "br"}), &p));
        assert!(!genuine(&json!({"body": hex(&format!("{good} ")), "content_encoding": null}), &p));
        assert!(!genuine(&json!({"body": hex(&MINT.replace("PARENT_ID", &p.replace('a', "c"))), "content_encoding": null}), &p));
        assert!(!genuine(&json!({}), &p));
    }

    #[test]
    fn a_line_for_each_pack() {
        let c = |t: &str, i: u32, h, ok| (format!("{}i{i}", t.repeat(64)), h, ok);
        let s = Seen { list: vec![c("a", 0, 5, true), c("a", 1, 5, true), c("b", 0, 6, false)], parent: "p".into(), ..Default::default() };
        let v = told(&s);
        assert_eq!(v["txs"], json!([["a".repeat(64), 5, [0, 1]], ["b".repeat(64), 6, [0]]]));
        assert_eq!(v["other"], json!([format!("{}i0", "b".repeat(64))]));
    }
}
