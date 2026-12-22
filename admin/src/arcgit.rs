//! Arcade Git: Repositories der ARCADE-Chain lesen und mit jedem git klonen. Was in der Kette steht (Repos, Pushes, Issues,
//! Pulls), sagt der eigene Ledger (ledger.rs, arcledger git.rs); die Texte und Dateien dahinter sind Blobs, die hier liegen
//! oder von den verbundenen Arcades kommen (arcblob.rs). Bis 2026-12-22 stand hier ein eigener, kleinerer Ledger.
//!
//! Lese-Schnittstelle fuer Apps wie arcade-v1 (arcgit.rs page_read):
//!   GET /r/git/repos?owner=   GET /r/git/repo?name=@o/n   GET /r/git/items?repo=@o/n[&number=]
//! Antwort {ok, result} oder {ok:false, error}.
//!
//! Dazu die @namen genau der ARCADE-Chain: fuer den Betreiber (Admin-Panel, about.json fuer meshd), dessen Konto dort bleibt.

use serde_json::{json, Value};

use crate::arc::NET;
use crate::explorer::pct_decode;
use crate::ledger;

/// Hoehe des zuletzt gelesenen Blocks (None: der Ledger antwortet nicht)
pub fn height() -> Option<u32> {
    ledger::height(NET)
}

/// Steht der Ledger auf dem obersten ARCADE-Block?
pub fn caught_up() -> bool {
    ledger::caught_up(NET)
}

/// Der @tag einer ARCADE-Adresse
pub fn tag_of_address(a: &str) -> Result<Option<String>, String> {
    Ok(ledger::holder(NET, "address", a)?.map(|h| h.0))
}

/// Wer den @tag auf ARCADE haelt: (ARCADE-Adresse, Hoehe des Claims)
pub fn tag_holder(tag: &str) -> Result<Option<(String, u32)>, String> {
    Ok(ledger::holder(NET, "tag", tag)?.map(|(_, a, h)| (a, h)))
}

// ------------------------------------------------------------------ Lesen

/// Der Text eines Eintrags: sein Blob als JSON (nur was hier liegt; texts() holt vorher, was fehlt)
fn body_of(hash: &str) -> Value {
    crate::appnets::blob(hash).and_then(|b| serde_json::from_slice(&b.2).ok()).unwrap_or(Value::Null)
}

/// Die Texte zu den Eintraegen und ihren Ereignissen
fn texts(mut v: Value) -> Value {
    let shown = |w: &Value| matches!(w.as_str(), Some("comment" | "review" | "open"));
    let Some(items) = v["items"].as_array_mut() else { return v };
    let mut need: Vec<String> = Vec::new();
    for i in items.iter() {
        need.extend(i["body"].as_str().map(String::from));
        need.extend(i["events"].as_array().into_iter().flatten().filter(|e| shown(&e["w"])).filter_map(|e| e["b"].as_str().map(String::from)));
    }
    crate::arcblob::fetch_all(need);
    for i in items {
        for e in i["events"].as_array_mut().into_iter().flatten().filter(|e| shown(&e["w"])) {
            e["text"] = body_of(e["b"].as_str().unwrap_or(""));
        }
        if let Some(o) = i.as_object_mut() {
            let b = o.remove("body").unwrap_or(Value::Null);
            o.insert("text".into(), body_of(b.as_str().unwrap_or("")));
        }
    }
    v
}

/// GET /r/git/<repos|repo|items>: (Status, Antwort). None fuer jeden anderen Pfad.
pub fn page_read(path: &str, query: &str) -> Option<(u16, Value)> {
    let rest = path.strip_prefix("/r/git/")?;
    if !matches!(rest, "repos" | "repo" | "items") {
        return Some((404, json!({"ok": false, "error": "no such git read"})));
    }
    let args: serde_json::Map<String, Value> = query.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (k.to_string(), json!(pct_decode(v)))).filter(|(_, v)| v != "").collect();
    Some(match ledger::explore(NET, &format!("git_{rest}"), &Value::Object(args)) {
        Ok(v) => (200, json!({"ok": true, "result": texts(v)})),
        Err(e) => (if e.contains("no repository") { 404 } else { 400 }, json!({"ok": false, "error": e})),
    })
}

// ------------------------------------------------------------------ git clone (Gits einfaches HTTP-Protokoll)

/// Groesste aus mehreren Blobs zusammengesetzte Datei
const MAX_FILE: usize = 64 << 20;

/// Die Bytes eines Blobs, ungepackt: hier gespeichert oder von den verbundenen Arcades geholt; eine Datei aus mehreren
/// Blobs (Datei-Manifest {"arcade": "file", "parts": [[id, Laenge], ...]}, arcade-v1 arcblob.rs) zusammengesetzt
fn blob_bytes(id: &str, depth: u8) -> Result<Vec<u8>, String> {
    let get = || crate::appnets::blob(id);
    let (_, enc, bytes) = get().or_else(|| crate::arcblob::fetch(id).ok().and_then(|_| get())).ok_or_else(|| format!("blob {id} isn't here nor at the arcades linked to this one"))?;
    if enc != 0 {
        return Err(format!("blob {id} is compressed, which this arcade can't serve to git yet"));
    }
    if depth == 0 && bytes.first() == Some(&b'{') {
        if let Ok(m) = serde_json::from_slice::<Value>(&bytes) {
            if m["arcade"] == "file" {
                let mut out = Vec::new();
                for p in m["parts"].as_array().into_iter().flatten() {
                    out.extend(blob_bytes(p[0].as_str().unwrap_or(""), 1)?);
                    if out.len() > MAX_FILE {
                        return Err("file too large".into());
                    }
                }
                return Ok(out);
            }
        }
    }
    Ok(bytes)
}

/// GET /git/@owner/name/<info/refs | HEAD | objects/info/packs | objects/pack/pack-<sha>.(pack|idx)>:
/// (Status, Typ, Bytes). Wie arcade-v1 arcgit.rs: jedes git klont damit, ohne etwas auf der Arcade ausser Dateien.
pub fn git_http(path: &str) -> Option<(u16, &'static str, Vec<u8>)> {
    let rest = path.strip_prefix("/git/@")?;
    let mut it = rest.splitn(3, '/');
    let (owner, name, file) = (it.next()?, it.next()?, it.next().unwrap_or(""));
    let text = |code: u16, s: String| Some((code, "text/plain; charset=utf-8", s.into_bytes()));
    // was gar kein Name sein kann, geht nicht erst an den Ledger
    let plain = |n: &str| n.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)) && !n.starts_with('.') && !n.is_empty();
    if !plain(owner) || !plain(name) {
        return text(404, "no such repository\n".into());
    }
    let mid = match ledger::explore(NET, "git_repo", &json!({"name": format!("{owner}/{name}")})) {
        Ok(r) => r["manifest"].as_str().unwrap_or("").to_string(),
        Err(e) => return text(if caught_up() { 404 } else { 503 }, format!("{e}\n")),
    };
    let m: Value = match blob_bytes(&mid, 1).and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string())) {
        Ok(m) if m["git"] == "manifest" => m,
        Ok(_) => return text(502, "the repository's manifest isn't a git manifest\n".into()),
        Err(e) => return text(502, format!("{e}\n")),
    };
    match file {
        "info/refs" => {
            let mut out = String::new();
            let refs = m["refs"].as_object().cloned().unwrap_or_default();
            for (r, sha) in refs.iter().filter(|(r, _)| r.as_str() != "HEAD") {
                out.push_str(&format!("{}\t{r}\n", sha.as_str().unwrap_or("")));
            }
            text(200, out)
        }
        "HEAD" => text(200, format!("ref: {}\n", m["head"].as_str().unwrap_or("refs/heads/main"))),
        "objects/info/packs" => {
            let mut out = String::new();
            for p in m["packs"].as_array().into_iter().flatten() {
                out.push_str(&format!("P pack-{}.pack\n", p["name"].as_str().unwrap_or("")));
            }
            out.push('\n');
            text(200, out)
        }
        f => {
            let Some(p) = f.strip_prefix("objects/pack/pack-") else { return text(404, "not found\n".into()) };
            let (sha, kind) = if let Some(s) = p.strip_suffix(".pack") { (s, "pack") } else if let Some(s) = p.strip_suffix(".idx") { (s, "idx") } else { return text(404, "not found\n".into()) };
            let Some(entry) = m["packs"].as_array().into_iter().flatten().find(|x| x["name"].as_str() == Some(sha)) else { return text(404, "not found\n".into()) };
            match blob_bytes(entry[kind].as_str().unwrap_or(""), 0) {
                Ok(b) => Some((200, "application/octet-stream", b)),
                Err(e) => text(502, format!("{e}\n")),
            }
        }
    }
}
