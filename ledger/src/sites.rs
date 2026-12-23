//! Webseiten auf Namen (App "Browser"; arcade-v1 namesites.rs und explorer.rs insc_site, dieselben Antworten):
//!
//!   /r/sites, /r/site/<adresse>, /r/mesh...   was eine Seite fragt
//!   /site/<kette>/<adresse>, /lib/<kette>/... die Seite selbst
//!
//! Die Regeln stehen in vendor/arcade-ledger: .arcade-Namen auf der ARCADE-Chain (inscnames), Namen der Ordinals wie
//! yours.pepe auf Pepecoin testnet (names, sites). .mesh-Namen liegen auf Pepecoin mainnet; diese Kette lesen wir nicht.
//!
//! Dateien liefert der Admin aus (er hat die Inhalte): hier steht, welche es ist und welchen sha256 sie haben muss. Eine
//! Seite, die auf eine Adresse im Web zeigt ("mirror"), wird nie von dort geholt; gezeigt wird ihre eingeschriebene Fassung.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use arcade_chain::Hash256;
use arcade_ledger::{arcnames, content, inscnames, ord, sites};
use serde_json::{json, Map, Value};

use crate::names::Ask;
use crate::page::Answer;
use crate::q::{decode, Q};
use crate::sitetext::{close, draw, esc, quote};
use crate::sync::Led;

const NO_MESH: &str = ".mesh names live on Pepecoin mainnet, and this arcade does not read the inscriptions of that chain";
/// So viele Deploys liest eine Anfrage hoechstens (der des Namens zaehlt mit)
const MOUNTS: usize = 4;
/// Ein Deploy auf der ARCADE-Chain ist hoechstens so gross
const DEPLOY_MOST: usize = 1 << 20;
/// Gelesene Deploys, die im Speicher bleiben (ihre Kennung ist die Transaktion: der Inhalt aendert sich nie)
const KEEP: usize = 32;

pub struct Web<'a> {
    pub leds: &'a [Arc<Led>],
    pub ords: &'a [Arc<Led>],
}

fn html(code: u16, body: String) -> Value {
    json!({"code": code, "type": "text/html; charset=utf-8", "html": body})
}

fn say(code: u16, what: &str) -> Value {
    html(code, format!("<!doctype html><meta charset=utf-8><p>{}</p>", esc(what)))
}

fn is_arcade(l: &Led) -> bool {
    inscnames::runs_on(l.chain.params)
}

/// Eine Ordinals-Kennung, wie der Index sie nimmt
fn ord_id(id: &str) -> String {
    let id = id.trim().to_ascii_lowercase();
    if id.len() == 64 { format!("{id}i0") } else { id }
}

impl<'a> Web<'a> {
    /// Die Ketten, deren Namen hier gelesen werden
    fn chains(&self) -> Vec<&'a Led> {
        self.ords.iter().chain(self.leds.iter().filter(|l| is_arcade(l))).map(|l| l.as_ref()).collect()
    }

    fn chain(&self, name: &str) -> Option<&'a Led> {
        self.chains().into_iter().find(|l| name == l.chain.params.key || name == l.chain.net)
    }

    /// Der Name auf dieser Kette: {name, claim, holder, page, site, ...}
    fn site_of(&self, l: &Led, name: &str) -> Result<Value, String> {
        l.ready()?;
        if is_arcade(l) {
            return Ok(self.arcade_site(l, name));
        }
        let mut v = sites::site(&l.db, l.chain.params, name, &newest(l));
        v["scanning"] = json!(false);
        Ok(v)
    }

    /// Ein .arcade-Name (v1 explorer.rs insc_site)
    fn arcade_site(&self, l: &Led, name: &str) -> Value {
        let ask = Ask { l, all: self.leds };
        let (db, c) = (&l.db, l.c());
        let name = name.trim().to_ascii_lowercase();
        let history = inscnames::history(db, c, &name);
        // ein Untername hat keinen eigenen Claim: er gehoert dem Halter des oberen, sobald etwas auf ihm liegt
        let parent = arcnames::parent_name(&name);
        let (claim, holder) = match inscnames::claim(db, c, parent.unwrap_or(&name)) {
            Some((i, o)) if parent.is_none_or(|p| !history.is_empty() || inscnames::subnames(db, c, p).contains(&name)) => (Some(i), o),
            _ => (None, None),
        };
        let now = inscnames::site(db, c, &name);
        let page = now.as_ref().map(|s| {
            let born = s["id"].as_str().and_then(|id| inscnames::born_of(db, c, id)).unwrap_or_default();
            json!({"id": s["id"], "kind": s["kind"], "height": s["h"], "number": born["n"]})
        });
        let subs = if parent.is_none() { json!(inscnames::subnames(db, c, &name)) } else { Value::Null };
        let above = inscnames::parent_of(db, c, &name).map(|mut p| {
            p["holder_tag"] = json!(p["holder"].as_str().and_then(|o| ask.tag_of(o)));
            p
        });
        json!({"name": name, "claim": claim, "holder": holder, "holder_tag": holder.as_deref().and_then(|o| ask.tag_of(o)), "site": now, "page": page,
            "history": history, "parent": above, "subs": subs, "format": "arcade inscriptions", "scanning": inscnames::hole(db, c).is_some()})
    }

    /// Jeder Name dieser Kette mit einer Seite; gilt bis zum naechsten Block
    fn directory(&self, l: &Led) -> Result<Arc<Vec<Value>>, String> {
        type Kept = HashMap<&'static str, (Hash256, Arc<Vec<Value>>)>;
        static DIRS: Mutex<Option<Kept>> = Mutex::new(None);
        l.ready()?;
        let tip = l.tip_id()?;
        if let Some((at, v)) = DIRS.lock().unwrap().get_or_insert_with(HashMap::new).get(l.chain.dir) {
            if *at == tip {
                return Ok(v.clone());
            }
        }
        let mut rows: Vec<Value> = if is_arcade(l) {
            inscnames::names(&l.db, l.c()).into_iter().map(|(n, _)| {
                let mut v = self.arcade_site(l, &n);
                v["number"] = v["page"]["number"].clone();
                v["height"] = v["page"]["height"].clone();
                v["page"] = v["page"]["id"].clone();
                v
            }).collect()
        } else {
            sites::directory(&l.db, l.chain.params, &newest(l), false)
        };
        rows.iter_mut().for_each(|r| r["chain"] = json!(l.chain.net));
        let rows = Arc::new(rows);
        DIRS.lock().unwrap().get_or_insert_with(HashMap::new).insert(l.chain.dir, (tip, rows.clone()));
        Ok(rows)
    }

    /// Alle Ketten, die neueste Seite zuerst. Err: keine antwortet gerade
    fn all(&self) -> Result<Vec<Value>, String> {
        let said: Vec<_> = self.chains().into_iter().map(|l| self.directory(l)).collect();
        if said.iter().all(|r| r.is_err()) {
            return Err(said.into_iter().find_map(|r| r.err()).unwrap_or_else(|| "no chain with names is read here".into()));
        }
        let mut names: Vec<Value> = said.into_iter().flatten().flat_map(|v| v.to_vec()).collect();
        names.sort_by_key(|n| std::cmp::Reverse(n["height"].as_u64().unwrap_or(0)));
        Ok(names)
    }

    /// GET /r/<...>, was hierher gehoert
    pub fn read(&self, seg: &[&str], q: &Q) -> Option<Answer> {
        let away = |e: String| (503, json!({"detail": e}));
        Some(match seg {
            ["mesh", ..] => away(NO_MESH.into()),
            ["sites"] => {
                let (page, per) = (q.num("page", 0) as usize, q.num("per", 50).clamp(1, 200) as usize);
                match self.all() {
                    Ok(names) => {
                        let part: Vec<&Value> = names.iter().skip(page.saturating_mul(per)).take(per).collect();
                        (200, json!({"names": part, "total": names.len(), "page": page, "pages": names.len().div_ceil(per)}))
                    }
                    Err(e) => away(e),
                }
            }
            ["site", rest @ ..] if !rest.is_empty() => {
                let (code, mut out, _) = self.any(&rest.join("/"), q.get("chain").unwrap_or(""));
                // die Seite, die der Fragende schon hat, nicht noch einmal
                if code == 200 && q.given("have").is_some_and(|h| out["page"] == h) && !out["body"].is_null() {
                    out.as_object_mut().unwrap().remove("body");
                    out["unchanged"] = json!(true);
                }
                (code, out)
            }
            _ => return None,
        })
    }

    /// Die Seite eines beliebigen Namens: (Status, Antwort, die Seite selbst)
    fn any(&self, address: &str, chain: &str) -> (u16, Value, Option<sites::Page>) {
        let (name, path) = sites::split_address(address, true);
        let Some(name) = name else {
            return (400, json!({"detail": "not a name: label.ending, like yours.mesh or yours.pepe", "address": address}), None);
        };
        if sites::has_dot_segment(&path) || sites::has_dot_segment(&decode(&path.replace('+', "%2B"))) {
            return (400, json!({"detail": "a page's path can't go through . or ..", "address": address}), None);
        }
        let mut out = json!({"name": name, "path": path});
        let stop = |mut out: Value, code: u16, why: String| {
            out["detail"] = json!(why);
            (code, out, None)
        };
        if sites::is_mesh(&name) && chain.is_empty() {
            return stop(out, 404, format!("{NO_MESH}."));
        }
        let on: Vec<&Led> = if chain.is_empty() { self.chains() } else { self.chain(chain).into_iter().collect() };
        if on.is_empty() {
            return stop(out, 404, format!("This arcade does not read the names of {chain}."));
        }
        let mut found = Vec::new();
        let mut silent = None;
        for l in &on {
            match self.site_of(l, &name) {
                Ok(s) if !s["claim"].is_null() => found.push((*l, s)),
                Ok(_) => {}
                Err(e) => silent = Some(e),
            }
        }
        let paged: Vec<&(&Led, Value)> = found.iter().filter(|(_, s)| !s["page"].is_null()).collect();
        if paged.len() > 1 {
            out["choices"] = paged.iter().map(|(l, s)| json!({"chain": l.chain.net, "page": s["page"]["id"], "holder": s["holder"], "looked_up_by": null})).collect();
            return stop(out, 300, format!("{name} has a site on more than one chain"));
        }
        if found.is_empty() {
            if let Some(e) = silent {
                return stop(out, 503, e);
            }
            let mut known: Vec<String> = self.all().unwrap_or_default().iter().filter_map(|n| n["name"].as_str().map(String::from)).collect();
            known.sort();
            known.dedup();
            let near = close(&name, &known);
            let meant = if near.is_empty() { String::new() } else { format!(" Did you mean {}?", near.join(" or ")) };
            let here = on.iter().map(|l| l.chain.params.name).collect::<Vec<_>>().join(" or ");
            out["suggest"] = json!(near);
            // nur von den Ketten die Rede, die hier gelesen werden: auf einer anderen kann es den Namen geben
            return stop(out, 404, format!("Nobody has claimed {name} on {here}.{meant}"));
        }
        let (l, said) = paged.first().copied().unwrap_or(&found[0]);
        let net = l.chain.net;
        out["chain"] = json!(net);
        out["holder"] = said["holder"].clone();
        out["claim"] = said["claim"].clone();
        out["looked_up_by"] = Value::Null;
        let url = json!(format!("/site/{}/{}{path}", quote(net), quote(&name)));
        if said["site"]["kind"] == "deploy" {
            out["chain_key"] = json!(l.chain.params.key);
            out["kind"] = json!("deploy");
            out["deploy"] = said["site"]["id"].clone();
            out["history"] = said["history"].clone();
            out["url"] = url;
            return (200, out, None);
        }
        if said["page"].is_null() {
            return stop(out, 404, format!("{name} has no site yet."));
        }
        let pages = fields(&mut out, &said["page"]);
        for k in ["chains", "collections", "launch"] {
            out[if k == "chains" { "chains_declared" } else { k }] = said["page"][k].clone();
        }
        out["chain_key"] = json!(l.chain.params.key);
        let mut page = pages.get(&path).and_then(sites::Page::from_json);
        // ein Spiegel auf "/" gilt fuer jeden Pfad; darunter die eingeschriebene Seite
        if let Some(sites::Page::Mirror { url, .. }) = pages.get("/").and_then(sites::Page::from_json) {
            let id = match &page {
                Some(sites::Page::Id(i)) => Some(i.clone()),
                Some(sites::Page::Mirror { id, .. } | sites::Page::App { id, .. }) => id.clone(),
                _ => None,
            };
            page = Some(sites::Page::Mirror { url, id });
        }
        let Some(page) = page else { return stop(out, 404, format!("{name} has no page {path}.")) };
        out["kind"] = json!(page.kind());
        out["url"] = url;
        match &page {
            sites::Page::Text(body) => {
                out["pictures"] = json!(sites::pictures_of(body));
                out["body"] = json!(body);
            }
            sites::Page::App { chain, txid, id } => {
                out.as_object_mut().unwrap().remove("url");
                out["app"] = json!({"chain": chain, "txid": txid});
                out["detail"] = json!(format!("{name} opens an app: open it from the Apps tab."));
                if let Some(id) = id {
                    out["fallback"] = json!(id);
                }
            }
            sites::Page::Mirror { url, id } => {
                out["mirror"] = json!({"url": url, "live": false, "allowed": false});
                if let Some(id) = id {
                    out["inscription"] = json!(id);
                }
            }
            sites::Page::Id(id) => out["inscription"] = json!(id),
            sites::Page::Html(_) => {}
        }
        (200, out, Some(page))
    }

    // -------------------------------------------------------------- ausliefern

    /// /site/<kette>/<adresse> und /lib/<kette>/<name oder ~deploy>/<pfad>: {code, type, html} oder {code, location}
    /// oder {code, file: {chain, id, entry, sha256: [...]}}
    pub fn serve(&self, path: &str) -> Option<Value> {
        let (lib, rest) = match path.strip_prefix("/site/") {
            Some(r) => (false, r),
            None => (true, path.strip_prefix("/lib/")?),
        };
        let word = |s: &str| decode(&s.replace('+', "%2B"));
        let (chain, address) = rest.split_once('/').unwrap_or((rest, ""));
        let (chain, address) = (word(chain), word(address));
        let (first, path) = match address.split_once('/') {
            Some((n, r)) => (n.to_ascii_lowercase(), format!("/{r}")),
            None => (address.to_ascii_lowercase(), "/".to_string()),
        };
        let Some(l) = self.chain(&chain) else { return Some(say(404, &format!("This arcade does not read the names of {chain}."))) };
        if let (true, Some(id)) = (lib, first.strip_prefix('~')) {
            if !sites::is_inscription_id(&ord_id(id)) {
                return Some(say(404, "~ takes a deploy's inscription id"));
            }
            return Some(self.deployed(l, id, &format!("deploy {}", &id[..12]), &path));
        }
        let said = match self.site_of(l, &first) {
            Ok(s) => s,
            Err(e) => return Some(say(503, &e)),
        };
        if let (true, Some(id)) = (said["site"]["kind"] == "deploy", said["site"]["id"].as_str()) {
            return Some(self.deployed(l, id, &first, &path));
        }
        if lib {
            return Some(say(404, &format!("{first} has no deploy on {chain} that counts")));
        }
        let (code, out, page) = self.any(&address, &chain);
        let to = |id: String| json!({"code": 307, "location": format!("/content/{}", quote(&id))});
        Some(match page {
            Some(sites::Page::Id(id) | sites::Page::App { id: Some(id), .. } | sites::Page::Mirror { id: Some(id), .. }) => to(id),
            Some(sites::Page::Mirror { url, id: None }) => say(200, &format!("This page shows {url} (the web, not the chain) and has no inscribed copy. This arcade does not load pages from the web.")),
            Some(sites::Page::Html(h)) => html(200, h),
            Some(sites::Page::Text(body)) => {
                let name = out["name"].as_str().unwrap_or("");
                let title = out["title"].as_str().filter(|t| !t.is_empty()).unwrap_or(name);
                html(200, format!("<!doctype html><meta charset=utf-8><meta name=viewport content='width=device-width,initial-scale=1'><title>{}</title>{}", esc(title), draw(&body, name, &format!("/site/{}/", quote(l.chain.net)))))
            }
            Some(sites::Page::App { id: None, .. }) | None => say(code, out["detail"].as_str().unwrap_or("")),
        })
    }

    fn deployed(&self, l: &Led, id: &str, label: &str, path: &str) -> Value {
        let Some(d) = deploy(l, id) else { return say(503, &format!("{label}'s deploy can't be read here yet.")) };
        let mut seen = vec![inscnames::norm(id)];
        let Some(f) = lookup(&|i| deploy(l, i), &d, path, &mut seen) else { return say(404, &format!("{label} has no {path} in its deploy.")) };
        // was der Deploy mit der Datei nennt und was der des Namens fuer den Pfad nennt: beides muss stimmen
        let sha: Vec<Value> = f.sha256.map(Value::from).into_iter().chain(d["sha256"].get(path).filter(|v| v.is_string()).cloned()).collect();
        let id = if is_arcade(l) { inscnames::norm(&f.id) } else { ord_id(&f.id) };
        json!({"code": 200, "file": {"chain": l.chain.net, "id": id, "entry": f.entry, "sha256": sha}})
    }

    /// Eine Ordinals-Inschrift (<txid>i0) einer Kette, deren Ordinals hier gelesen werden: {type, hex}
    pub fn ordinal(&self, id: &str) -> Option<Value> {
        self.ords.iter().find_map(|l| ord::content(&l.db, l.chain.params, id).ok()).map(|(ct, b)| json!({"type": ct, "hex": hex::encode(b)}))
    }
}

/// Seiten-Eintraege, Deploys und Deploy-Schluessel unter den Ordinals, das Neueste zuerst
fn newest(l: &Led) -> Vec<(u64, String)> {
    let c = l.c();
    let mut r = sites::records(&l.db, c, 0, ord::count(&l.db, c));
    r.reverse();
    r.truncate(sites::SCAN);
    r
}

fn fields(out: &mut Value, page: &Value) -> Map<String, Value> {
    let pages = page["pages"].as_object().cloned().unwrap_or_default();
    let mut paths: Vec<&String> = pages.keys().collect();
    paths.sort();
    out["page"] = page["id"].clone();
    for k in ["number", "size", "sha256"] {
        out[k] = page[k].clone();
    }
    out["paths"] = json!(paths);
    out["title"] = json!(sites::title_of(pages.get("/").and_then(sites::Page::from_json).as_ref()));
    pages
}

/// Das JSON eines Deploys
fn deploy(l: &Led, id: &str) -> Option<Arc<Value>> {
    type Kept = HashMap<(u16, String), Arc<Value>>;
    static SEEN: Mutex<Option<Kept>> = Mutex::new(None);
    let (p, key) = (l.chain.params, (l.c(), inscnames::norm(id)));
    if let Some(v) = SEEN.lock().unwrap().get_or_insert_with(HashMap::new).get(&key) {
        return Some(v.clone());
    }
    let bytes = if is_arcade(l) { content::content(&l.db, p, &key.1).ok()?.bytes } else { ord::content(&l.db, p, &ord_id(id)).ok()?.1 };
    if bytes.len() > DEPLOY_MOST {
        return None;
    }
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    if v["p"] != "deploy" || v["v"] != 2 {
        return None;
    }
    let v = Arc::new(v);
    let mut g = SEEN.lock().unwrap();
    let m = g.get_or_insert_with(HashMap::new);
    if m.len() >= KEEP {
        m.clear();
    }
    m.insert(key, v.clone());
    Some(v)
}

#[derive(Debug, PartialEq)]
struct Found {
    id: String,
    /// Der Eintrag, unter dem sie steht ("/index.html" fuer "/")
    entry: String,
    sha256: Option<String>,
}

/// Was hinter dem Mount `prefix` uebrig bleibt; nur an einem "/": "/a" haelt "/a" und "/a/x", nicht "/abc"
fn under<'p>(want: &'p str, prefix: &str) -> Option<&'p str> {
    let rest = want.strip_prefix(prefix.trim_end_matches('/'))?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// Welche Datei `path` in einem Deploy meint, auch in den eingehaengten (`fetch`: ein Deploy nach seiner Kennung).
/// `seen`: jeder Deploy, den diese Anfrage schon gelesen hat
fn lookup(fetch: &dyn Fn(&str) -> Option<Arc<Value>>, d: &Value, path: &str, seen: &mut Vec<String>) -> Option<Found> {
    let want = if path.is_empty() || path == "/" { d["entry"].as_str().unwrap_or("/index.html").to_string() } else { path.to_string() };
    let tries = if want.ends_with('/') { vec![format!("{want}index.html")] } else { vec![want.clone(), format!("{want}.html"), format!("{want}/index.html")] };
    for t in tries {
        if let Some(id) = d["map"].get(&t).and_then(Value::as_str) {
            return Some(Found { id: id.to_string(), sha256: d["sha256"].get(&t).and_then(Value::as_str).map(String::from), entry: t });
        }
    }
    let mut mounts: Vec<(&String, &Value)> = d["mount"].as_object().map(|m| m.iter().collect()).unwrap_or_default();
    mounts.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    for (prefix, id) in mounts {
        let (Some(rest), Some(id)) = (under(&want, prefix), id.as_str().map(inscnames::norm)) else { continue };
        if seen.contains(&id) {
            continue;
        }
        if seen.len() >= MOUNTS {
            return None;
        }
        let Some(sub) = fetch(&id) else { continue };
        seen.push(id);
        if let Some(f) = lookup(fetch, &sub, if rest.is_empty() { "/" } else { rest }, seen) {
            return Some(f);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_finds_its_file_also_in_mounted_deploys() {
        let id = |b: &str| b.repeat(32);
        let lib = Arc::new(json!({"p": "deploy", "v": 2, "entry": "/index.html", "map": {"/index.html": id("a1"), "/x.js": id("a2")}, "mount": {"/loop": id("ee")}}));
        let top = json!({"entry": "/start.html", "map": {"/start.html": id("b1"), "/about.html": id("b2"), "/docs/index.html": id("b3")},
            "mount": {"/lib/": id("dd"), "/loop": id("ee")}, "sha256": {"/about.html": "ff"}});
        let me = Arc::new(top.clone());
        let fetch = |i: &str| if i == id("dd") { Some(lib.clone()) } else if i == id("ee") { Some(me.clone()) } else { None };
        let at = |p: &str| lookup(&fetch, &top, p, &mut vec![id("ee")]).map(|f| (f.id[..2].to_string(), f.entry, f.sha256));
        let f = |i: &str, e: &str, s: Option<&str>| Some((i.to_string(), e.to_string(), s.map(String::from)));
        assert_eq!(at("/"), f("b1", "/start.html", None));
        assert_eq!(at("/about"), f("b2", "/about.html", Some("ff")));
        assert_eq!(at("/docs"), at("/docs/"));
        assert_eq!(at("/lib/x.js"), f("a2", "/x.js", None));
        assert_eq!(at("/lib"), f("a1", "/index.html", None));
        // nur an einer Pfadgrenze, und keine Schleife
        assert_eq!((at("/library"), at("/loop/loop/x"), at("/none")), (None, None, None));
    }
}
