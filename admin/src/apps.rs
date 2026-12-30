//! Apps dieser Arcade: welche die Nutzer sehen und starten koennen. Standard: ALLE aus - ausser unserer eigenen
//! App LiteWorldsQuest (nicht eingeschrieben, laeuft auf dieser Box), die als Sonderfall an ist. Der Betreiber
//! schaltet in der Admin-Oberflaeche um (signiert mit seinem Konto; <state>/apps.json).
//!
//! Eingeschriebene Apps (App-Karten auf ARCADE, der Heimat, und auf Kotia; appnets.rs) sind jede zuerst aus; ihr
//! Schalter haengt an Chain, Ersteller und Name (app:<Chain>:<Ersteller>:<name>), so gilt er auch fuer neue Versionen
//! derselben App.

use serde_json::{json, Map, Value};

use crate::App;

pub struct BuiltIn {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub about: &'static str,
    /// Bild fuer die App-Karte (Weg auf der Seite)
    pub image: &'static str,
    /// an, solange der Betreiber nichts anderes sagt
    pub default_on: bool,
}

pub const BUILTIN: &[BuiltIn] = &[
    BuiltIn {
        id: "lwq",
        image: "/lwq-cover.svg",
        name: "LiteWorldsQuest",
        url: "/lwq-beta/client/",
        about: "The role-playing game of this arcade (runs here on the box, not inscribed).",
        default_on: true,
    },
    // nur ein Schalter, keine App-Karte (url leer): swaps.rs enabled()
    BuiltIn {
        id: "swaps",
        image: "",
        name: "Atomic Swaps",
        url: "",
        about: "HTLC swaps between tARC, tLTC, tBTC and tPEP, and between LTC, BTC and PEP (real coins, Pepecoin is borrowed), with KOT once “KOT in Atomic Swaps” is on. Test coins are never swapped for real ones. The box never holds keys or coins.",
        default_on: true,
    },
    // auch nur ein Schalter: swaps.rs trading() (Nutzer 2026-12-29)
    BuiltIn {
        id: "swaps-kot",
        image: "",
        name: "KOT in Atomic Swaps",
        url: "",
        about: "Lets people start swaps of KOT against LTC, BTC and PEP. Off: KOT is missing there, swaps that already run go on.",
        default_on: false,
    },
];

/// Ist dieser eingebaute Schalter an? (ohne App, z. B. "swaps")
pub fn builtin_on(id: &str) -> bool {
    let v: Value = std::fs::read_to_string(crate::appnets::state_path("apps.json")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}));
    BUILTIN.iter().find(|b| b.id == id).is_some_and(|b| is_on(&v, id, b.default_on))
}

fn path(app: &App) -> std::path::PathBuf {
    app.cfg.state.join("apps.json")
}

fn settings(app: &App) -> Value {
    std::fs::read_to_string(path(app)).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(json!({}))
}

fn is_on(v: &Value, id: &str, default_on: bool) -> bool {
    v["apps"][id].as_bool().unwrap_or(default_on)
}

/// Woher der App-Store INSC-Apps liest (Nutzer 2026-12-19): nur noch tARC und tPEP. Davor kommen die MoonBrix-Apps
/// (Befehl 27) von Kotia, tLTC und tBTC (mbx::NETS, Kotia zuerst).
const SOURCES: [&str; 2] = [crate::arc::NET, "test"];

/// Die MoonBrix-Apps (Befehl 27) aller MoonBrix-Ketten: (Chain, App, Schalter app:mb:<Chain>:<tld>:<ip>:<name>). Der
/// Schalter haengt an der IP und dem Namen: eine neue Version (gleicher Name) bleibt eingeschaltet, auch nach Weitergabe
/// der IP (die App gehoert der IP, Nutzer 2026-12-19).
fn moonbrix() -> Vec<(&'static str, Value, String)> {
    let mut out = Vec::new();
    for net in crate::mbx::NETS {
        for a in crate::mbx::apps(net) {
            let slug = crate::insc::app_key("", a["name"].as_str().unwrap_or("")).trim_start_matches("app:").trim_start_matches(':').to_string();
            let id = format!("app:mb:{net}:{}:{}:{slug}", a["tld"].as_str().unwrap_or(""), a["ip"].as_str().unwrap_or(""));
            out.push((net, a, id));
        }
    }
    out
}

/// Ein Bild einer MoonBrix-App als Weg fuer die Seite (chaind hat beim Befehl geprueft, dass es ein Bild ist)
fn mb_image(a: &Value, k: &str) -> Option<String> {
    a[k].as_str().map(|id| format!("/content/{id}"))
}

fn has(a: &Value, right: &str) -> bool {
    a["rights"].as_array().is_some_and(|r| r.iter().any(|x| x == right))
}

/// Alle eingeschriebenen Apps dieser Chains: (Chain, Karte, Schalter app:<Chain>:<Ersteller>:<name>, appnets.rs)
fn inscribed() -> Vec<(&'static str, crate::insc::Card, String)> {
    let mut other = crate::appnets::cards();
    other.retain(|(net, _)| SOURCES.contains(net));
    other.sort_by_key(|(net, _)| SOURCES.iter().position(|n| n == net));
    other.into_iter().map(|(net, c)| {
        let id = id_on(net, &c.creator, c.game["name"].as_str().unwrap_or(""));
        (net, c, id)
    }).collect()
}

/// Die feste Kennung einer INSC-App: Chain, Ersteller und Name, ueber alle Versionen gleich
fn id_on(net: &str, creator: &str, name: &str) -> String {
    crate::insc::app_key(creator, name).replacen("app:", &format!("app:{net}:"), 1)
}

/// Eine eingeschaltete App zu ihrer Kennung, zur Karte oder zur Spielseite, auch zu denen einer aelteren Version (Website-
/// Plan 2026-12-26, D10): ihr Eintrag, wie ihn `public_list` nennt
pub fn find(app: &App, which: &str) -> Option<Value> {
    let list = public_list(app)["apps"].as_array().cloned().unwrap_or_default();
    pick(&list, which, &|t| crate::appnets::app_of(t).map(|(net, creator, name)| id_on(net, &creator, &name)))
}

fn pick(list: &[Value], which: &str, older: &dyn Fn(&str) -> Option<String>) -> Option<Value> {
    let by = |k: &str, v: &str| list.iter().find(|a| a[k] == v && a["card"].is_string()).cloned();
    by("id", which).or_else(|| by("card", which)).or_else(|| by("page", which)).or_else(|| by("id", &older(which)?))
}

/// Eine Inschrift auf irgendeiner Chain: (Inhaltstyp, Ersteller)
fn insc_any(txid: &str) -> Option<(String, String)> {
    crate::appnets::inscription(txid).map(|(_, i)| (i.ctype, i.creator))
}

fn chain_name_mb(net: &str) -> &'static str {
    match net {
        "kot" => "Kotia",
        "ltctest" => "Litecoin Testnet",
        "btctest" => "Bitcoin Testnet",
        "ltc" => "Litecoin",
        "btc" => "Bitcoin",
        _ => "?",
    }
}

fn chain_name(net: &str) -> String {
    crate::appnets::name_of(net)
}

/// Alle Schalter, die es gibt: eigene Apps und je eingeschriebene App (Chain+Ersteller+Name) eine
fn known_ids() -> Vec<String> {
    let mut v: Vec<String> = BUILTIN.iter().map(|b| b.id.to_string()).collect();
    v.extend(moonbrix().into_iter().map(|(_, _, id)| id));
    v.extend(inscribed().into_iter().map(|(_, _, id)| id));
    v
}

/// Fuer die Admin-Oberflaeche: alle Apps mit Schalter
pub fn status(app: &App) -> Value {
    let v = settings(app);
    let mut list: Vec<Value> = BUILTIN
        .iter()
        .map(|b| json!({"id": b.id, "name": b.name, "url": b.url, "about": b.about, "builtin": true, "on": is_on(&v, b.id, b.default_on)}))
        .collect();
    let names = crate::names::all_by_addr(app);
    for (net, a, id) in moonbrix() {
        let owner = a["owner"].as_str().unwrap_or("");
        list.push(json!({"id": id, "name": a["name"], "about": a["about"], "version": a["version"], "genre": a["genre"], "players": a["players"],
            "creator": owner, "tag": names.get(owner), "txid": a["txid"], "height": a["h"], "chain": net, "chain_name": chain_name_mb(net),
            "ip": format!("{}.{}", a["ip"].as_str().unwrap_or(""), a["tld"].as_str().unwrap_or("")), "rights": a["rights"],
            "wallet": has(&a, "wallet"), "media": has(&a, "media"), "multiplayer": has(&a, "multiplayer"), "builtin": false, "on": is_on(&v, &id, false)}));
    }
    for (net, c, id) in inscribed() {
        let g = &c.game;
        // @name des Erstellers (names.rs, ARCADE; je Schluessel)
        let tag = names.get(&c.creator);
        list.push(json!({"id": id, "name": g["name"], "about": g["description"], "version": g["version"], "genre": g["genre"],
            "creator": c.creator, "tag": tag, "txid": c.txid, "height": c.h, "chain": net, "chain_name": chain_name(net),
            "wallet": g["wallet"], "media": g["media"], "multiplayer": g["multiplayer"], "builtin": false, "on": is_on(&v, &id, false)}));
    }
    let mut chains: Vec<Value> = crate::appnets::status();
    chains.retain(|c| c["chain"].as_str().is_some_and(|x| SOURCES.contains(&x)));
    chains.sort_by_key(|c| SOURCES.iter().position(|n| c["chain"].as_str() == Some(*n)));
    let first = chains.first().cloned().unwrap_or(Value::Null);
    let (h, n) = (first["height"].as_u64().unwrap_or(0) as u32, first["inscriptions"].as_u64().unwrap_or(0));
    json!({"apps": list, "index": {"height": h, "inscriptions": n}, "chains": chains})
}

/// Bilder einer App-Karte ("cover", "icon": Inschrift-IDs im JSON der Karte, wie die Arcades sie schreiben), als Weg
/// fuer die Seite (/content/<id>); nur Bilder, die als Inschrift im Index sind und ein Bild-Typ haben. Aus dem rohen JSON
/// der Karten-Inschrift gelesen, damit schon gespeicherte Karten (ohne "icon") sie auch haben.
fn card_images(txid: &str) -> (Option<String>, Option<String>) {
    let Some(json) = crate::appnets::inscription(txid).map(|(_, i)| i.json) else { return (None, None) };
    let Ok(said) = serde_json::from_str::<Value>(&json) else { return (None, None) };
    let Some(g) = ["app", "game"].iter().find_map(|k| said.get(*k).filter(|x| x.is_object())) else { return (None, None) };
    let pick = |k: &str| -> Option<String> {
        let id = g[k].as_str()?.to_ascii_lowercase();
        if id.len() != 64 || !id.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let (ctype, _) = insc_any(&id)?;
        ctype.to_ascii_lowercase().starts_with("image/").then(|| format!("/content/{id}"))
    };
    (pick("cover"), pick("icon"))
}

/// Fuer die Nutzer-Seite und das App-Fenster: nur die eingeschalteten
pub fn public_list(app: &App) -> Value {
    let v = settings(app);
    let mut list: Vec<Value> = BUILTIN.iter().filter(|b| !b.url.is_empty() && is_on(&v, b.id, b.default_on)).map(|b| json!({"id": b.id, "name": b.name, "url": b.url, "about": b.about, "cover": b.image, "icon": b.image})).collect();
    // eingeschriebene, die der Betreiber eingeschaltet hat: Karte und die Seite, die Spielen oeffnet (play, sonst die Karte)
    let names = crate::names::all_by_addr(app);
    for (net, a, id) in moonbrix() {
        if !is_on(&v, &id, false) {
            continue;
        }
        let (Some(card), Some(page)) = (a["txid"].as_str(), a["play"].as_str()) else { continue };
        let owner = a["owner"].as_str().unwrap_or("");
        list.push(json!({"id": id, "name": a["name"], "about": a["about"], "card": card, "page": page, "url": format!("/app/?app={id}"),
            "by": names.get(owner), "creator": owner, "chain": net, "chain_name": chain_name_mb(net), "wallet": has(&a, "wallet"), "media": has(&a, "media"), "multiplayer": has(&a, "multiplayer"),
            "genre": a["genre"], "players": a["players"], "rights": a["rights"], "version": a["version"], "cover": mb_image(&a, "cover"), "icon": mb_image(&a, "icon")}));
    }
    for (net, c, id) in inscribed() {
        let g = &c.game;
        if !is_on(&v, &id, false) {
            continue;
        }
        let page = g["play"].as_str().filter(|p| insc_any(p).is_some_and(|i| i.1 == c.creator)).unwrap_or(&c.txid).to_string();
        let (cover, icon) = card_images(&c.txid);
        list.push(json!({"id": id, "name": g["name"], "about": g["description"], "card": c.txid, "page": page, "url": format!("/app/?app={id}"),
            "creator": c.creator, "chain": net, "chain_name": chain_name(net), "wallet": g["wallet"], "media": g["media"], "multiplayer": g["multiplayer"],
            "genre": g["genre"], "players": g["players"], "version": g["version"], "cover": cover, "icon": icon}));
    }
    json!({"apps": list})
}

/// GET /api/apps: dieselbe Liste, dazu wer die Apps gemacht hat (E1): bei tARC und tPEP der @name aus dem ARCADE-Ledger,
/// bei MoonBrix der Name des IP-Besitzers. Nur hier, denn `public_list` baut auch jede Anfrage einer App.
/// `trades`: ob Spieler hier miteinander tauschen koennen; das App-Fenster sagt es dann sofort (E27)
pub fn listed(app: &App) -> Value {
    let mut v = public_list(app);
    v["trades"] = json!(crate::trade::TRADES_OPEN);
    for a in v["apps"].as_array_mut().into_iter().flatten() {
        let (Some(net), Some(who)) = (a["chain"].as_str(), a["creator"].as_str()) else { continue };
        if SOURCES.contains(&net) {
            a["by"] = maker(net, who, crate::now(), &|| crate::appchain::tag(app, net, who)).map_or(Value::Null, |t| json!(format!("@{t}")));
        }
    }
    v
}

/// Der Name eines Erstellers, 60 s gemerkt (auch "keiner")
fn maker(net: &str, who: &str, now: u64, ask: &dyn Fn() -> Option<String>) -> Option<String> {
    static M: std::sync::Mutex<std::collections::BTreeMap<String, (u64, Option<String>)>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let k = format!("{net} {who}");
    if let Some((_, n)) = M.lock().unwrap().get(&k).filter(|(at, _)| now < at + 60) {
        return n.clone();
    }
    let n = ask();
    let mut m = M.lock().unwrap();
    if m.len() > 2000 {
        m.clear();
    }
    m.insert(k, (now, n.clone()));
    n
}

/// GET /r/apps?q=&offset=&limit=: die eingeschriebenen Apps, die der Betreiber eingeschaltet hat, nach Namen, in der Form
/// von arcade-v1 (appsvc.rs page_list). Der Besitzer kommt aus dem Ledger, sonst aus dem App-Index.
pub fn page_list(app: &App, query: &str) -> Value {
    let get = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(k)?.strip_prefix('=')).map(crate::explorer::pct_decode).unwrap_or_default();
    let v = settings(app);
    let mut rows: Vec<Value> = Vec::new();
    for (net, a, id) in moonbrix().into_iter().filter(|x| is_on(&v, &x.2, false)) {
        let owner = a["owner"].as_str().unwrap_or("");
        rows.push(json!({"id": id, "chain": chain_key(net), "chain_name": chain_name_mb(net), "txid": a["txid"], "name": a["name"], "version": a["version"],
            "category": a["genre"], "about": a["about"], "by": crate::names::tag_of(app, owner), "creator": owner, "owner": owner, "icon": mb_image(&a, "cover")}));
    }
    for (net, c, id) in inscribed().into_iter().filter(|x| is_on(&v, &x.2, false)) {
        let g = &c.game;
        let owner = crate::r::find(net, &c.txid).map(|(_, i)| i.owner);
        rows.push(json!({"id": id, "chain": chain_key(net), "chain_name": chain_name(net), "txid": c.txid, "name": g["name"], "version": g["version"],
            "category": g["genre"], "about": g["description"], "by": crate::appchain::tag(app, net, &c.creator), "creator": c.creator, "owner": owner, "icon": card_images(&c.txid).0}));
    }
    page_of(rows, &get("q"), get("offset").parse().unwrap_or(0), get("limit").parse().unwrap_or(100))
}

/// arcade-v1 nennt tPEP "peptest"
fn chain_key(net: &'static str) -> &'static str {
    if net == "test" { "peptest" } else { net }
}

fn page_of(mut rows: Vec<Value>, q: &str, offset: usize, limit: usize) -> Value {
    let q = q.trim().to_lowercase();
    let low = |r: &Value, k: &str| r[k].as_str().unwrap_or("").to_lowercase();
    rows.retain(|r| q.is_empty() || ["name", "about", "category", "by"].iter().any(|k| low(r, k).contains(&q)));
    rows.sort_by_key(|r| (low(r, "name"), low(r, "id")));
    let total = rows.len();
    let page: Vec<Value> = rows.into_iter().skip(offset).take(limit.clamp(1, 500)).map(|mut r| {
        r["installed"] = json!(true);
        r
    }).collect();
    let more = total > offset.saturating_add(page.len());
    json!({"apps": page, "total": total, "more": more})
}

/// Was der Betreiber signiert: "monos-apps\n<Knoten>\n<Zufallszahl>\napps <id>=1|0 ..." ueber die gesendeten
/// Schalter, nach id sortiert (so baut die Seite sie auch)
pub fn message(node: &str, nonce: &str, apps: &Map<String, Value>) -> String {
    let parts: Vec<String> = apps.iter().map(|(k, v)| format!("{k}={}", if v.as_bool() == Some(true) { 1 } else { 0 })).collect();
    format!("monos-apps\n{node}\n{nonce}\napps {}", parts.join(" "))
}

pub fn save(app: &App, apps: &Map<String, Value>) -> Result<(), String> {
    let known = known_ids();
    if let Some(k) = apps.keys().find(|k| !known.contains(k)) {
        return Err(format!("unbekannte App {k}"));
    }
    let mut v = settings(app);
    if !v["apps"].is_object() {
        v = json!({"apps": {}});
    }
    for (k, on) in apps {
        v["apps"][k] = json!(on.as_bool() == Some(true));
    }
    let p = path(app);
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &p).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// D10: ein Link auf eine aeltere Version oeffnet dieselbe App; ein Dienst (ohne Karte) ist keine
    #[test]
    fn an_app_is_found_by_its_id_its_card_its_page_and_by_older_ones() {
        let a = json!({"id": "app:arctest:ME:chess", "card": "c2", "page": "p2"});
        let list = [json!({"id": "chat", "name": "Chat"}), a.clone()];
        let older = |t: &str| (t == "c1" || t == "p1").then(|| "app:arctest:ME:chess".to_string());
        for t in ["app:arctest:ME:chess", "c2", "p2", "c1", "p1"] {
            assert_eq!(pick(&list, t, &older), Some(a.clone()), "{t}");
        }
        for t in ["chat", "", "x"] {
            assert_eq!(pick(&list, t, &older), None, "{t}");
        }
    }

    #[test]
    fn a_makers_name_is_asked_for_once_a_minute() {
        let n = std::cell::Cell::new(0);
        let ask = || { n.set(n.get() + 1); Some(format!("name{}", n.get())) };
        assert_eq!(maker("arctest", "M", 100, &ask).as_deref(), Some("name1"));
        assert_eq!(maker("arctest", "M", 159, &ask).as_deref(), Some("name1"));
        assert_eq!(maker("test", "M", 159, &ask).as_deref(), Some("name2"), "another chain");
        assert_eq!(maker("arctest", "M", 160, &ask).as_deref(), Some("name3"));
    }
}
