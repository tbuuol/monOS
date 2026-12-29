//! Arbeit an Repos auf ARCADE aus Apps heraus (Plan v1-apps-ledger Schritt 5, arcade-v1 arcaded reposvc.rs): push, fork,
//! maintainer, item_open, item_comment, item_state. Immer als der @name des Betrachters auf ARCADE.
//!
//! Wie bei jeder Bitte einer App baut die Box nur; das Fenster zeigt eine Karte und der Browser signiert. Dateien und
//! Texte reisen als Blobs in einer eigenen Transaktion, der Eintrag danach nennt sie: das sind zwei Transaktionen, die
//! zweite gibt das Wechselgeld der ersten aus. Der Browser signiert beide nacheinander, bevor die erste gesendet wird
//! (so bleibt keine bezahlt liegen, wenn das Fenster zugeht). Bei einem push wartet die fertig signierte zweite hier,
//! bis das Manifest in einem Block steht (hoechstens 45 Minuten).
//!
//! Alles nur im RAM: nach einem Neustart sind offene Bitten weg, und der push wird noch einmal gestellt (seine Dateien
//! sind dann schon auf der Kette und kosten nichts mehr). Die Regeln prueft das Ledger-Programm (write.rs repo).

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use arcade_arc::blob::{self, Class, Encoding, Record};
use base64::Engine;
use serde_json::{json, Value};

use crate::viewer::Ticket;
use crate::{arc, arcpay, ledger, now, App};

/// v1: die neuen Dateien eines push hoechstens (ein Block fasst 4 MB Blobs)
const MAX_PUSH: usize = 3_800_000;
/// So gross ist der Koerper einer solchen Bitte hoechstens (Dateien in base64, dazu das Manifest)
pub const MAX_BODY: u64 = 5_600_000;
/// Text eines Eintrags oder Kommentars
const MAX_TEXT: usize = 60_000;
const MAX_WAITING: usize = 5;
/// Dateien aller offenen Bitten zusammen
const MAX_HELD: usize = 48 << 20;
const ASK_FOR: u64 = 3600;
const KEEP_FOR: u64 = 6 * 3600;
/// v1: so lange wartet ein push auf seinen Block
const WAIT: Duration = Duration::from_secs(45 * 60);

const PACK: &str = "application/x-git-packed-objects";
const IDX: &str = "application/x-git-packed-objects-toc";
const JSON: &str = "application/json";

type Out = Result<Value, (u16, String)>;

#[derive(Clone)]
struct Job {
    id: String,
    account: String,
    /// die ARCADE-Adresse des Betrachters
    address: String,
    card: String,
    page: String,
    op: String,
    /// die Frage an das Ledger-Programm; ihr "blob" ist die Kennung des letzten Blobs (Manifest oder Text)
    args: Value,
    what: String,
    repo: String,
    blobs: Vec<(Vec<u8>, &'static str)>,
    status: &'static str, // pending | sent | denied | failed | expired
    state: &'static str,  // asked | working | done | failed
    step: String,
    txids: Vec<String>,
    error: String,
    created: u64,
    /// das offene Angebot, und die schon signierte Blob-Transaktion: (Angebot, hex, txid)
    offer: String,
    first: Option<(Value, String, String)>,
}

static JOBS: Mutex<Option<HashMap<String, Job>>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut HashMap<String, Job>) -> R) -> R {
    let mut g = JOBS.lock().unwrap_or_else(|e| e.into_inner());
    let m = g.get_or_insert_with(HashMap::new);
    let t = now();
    for j in m.values_mut().filter(|j| j.status == "pending" && t.saturating_sub(j.created) > ASK_FOR) {
        j.status = "expired";
        j.blobs.clear();
        j.first = None;
    }
    m.retain(|_, j| t.saturating_sub(j.created) <= KEEP_FOR);
    f(m)
}

pub fn has(id: &str) -> bool {
    with(|m| m.contains_key(id))
}

fn change(id: &str, f: impl FnOnce(&mut Job)) {
    with(|m| {
        if let Some(j) = m.get_mut(id) {
            f(j)
        }
    })
}

/// Die Adresse des Betrachters auf ARCADE (derselbe Schluessel wie auf der Kette der App)
fn arc_address(t: &Ticket) -> Option<String> {
    crate::appchain::is_app_net(t.net).then(|| crate::appchain::form(arc::NET, &t.address))
}

// ------------------------------------------------------------------ die Seite bittet (r.rs)

/// GET /r/repo/me
pub fn me(t: &Ticket) -> (u16, Value) {
    let Some(a) = arc_address(t) else { return (200, json!({"tag": null, "error": "repositories are for apps on tARC and tPEP"})) };
    (200, match ledger::holder(arc::NET, "address", &a) {
        Ok(h) => json!({"tag": h.map(|h| h.0), "address": a, "chain": arc::NET}),
        Err(e) => json!({"tag": null, "error": e}),
    })
}

fn told(j: &Job) -> Value {
    let e = |s: &str| if s.is_empty() { Value::Null } else { json!(s) };
    json!({"id": j.id, "status": j.status, "op": j.op, "what": j.what, "error": e(&j.error),
        "repo": {"state": j.state, "step": j.step, "txids": j.txids, "error": e(&j.error)}})
}

/// GET /r/repo/req/<id>, nur fuer die Seite und das Konto, die gebeten haben
pub fn status(t: &Ticket, id: &str) -> (u16, Value) {
    match with(|m| m.get(id).filter(|j| j.account == t.account && j.page == t.page).map(told)) {
        Some(v) => (200, v),
        None => (404, json!({"error": "no such request"})),
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn blob_id(bytes: &[u8]) -> String {
    hex::encode(arc::blob_id(bytes))
}

/// Die Dateien eines push, das Manifest zuletzt: jede Pack-Datei mit ihrem Verzeichnis. Eine Seite kann keine
/// ARCADE-Kennungen bilden; das Manifest nennt neue Packs beim Namen (ihre Pruefsumme), die Kennungen kommen hier dazu.
/// `known`: ob die Kette einen Blob schon traegt, den das Manifest nennt.
fn push_files(b: &Value, known: impl Fn(&[String]) -> Vec<String>) -> Result<(Vec<(Vec<u8>, &'static str)>, Value), String> {
    let mut files: Vec<(Vec<u8>, &'static str)> = Vec::new();
    for x in b["files"].as_array().ok_or("files required")? {
        let bytes = base64::engine::general_purpose::STANDARD.decode(s(x, "b64")).map_err(|_| "a file isn't base64")?;
        let kind = [PACK, IDX, JSON].into_iter().find(|k| *k == s(x, "type"))
            .ok_or_else(|| format!("a push carries git packs, their indexes and a manifest, not {}", s(x, "type").chars().take(60).collect::<String>()))?;
        files.push((bytes, kind));
    }
    if files.iter().map(|f| f.0.len()).sum::<usize>() > MAX_PUSH {
        return Err(format!("a push from an app is at most {} MB at once", MAX_PUSH / 1_000_000));
    }
    let mut m: Value = files.pop().filter(|f| f.1 == JSON).and_then(|f| serde_json::from_slice(&f.0).ok()).ok_or("the last file is the manifest")?;
    if m["git"] != "manifest" || !m["refs"].is_object() || !m["packs"].is_array() {
        return Err("the manifest isn't a git manifest".into());
    }
    let mut new: HashMap<String, (String, String)> = HashMap::new();
    for w in files.chunks(2) {
        let [(pack, PACK), (idx, IDX)] = w else { return Err("packs come with their indexes".into()) };
        if pack.len() < 32 || !pack.starts_with(b"PACK") || idx.is_empty() {
            return Err("packs come with their indexes".into());
        }
        new.insert(hex::encode(&pack[pack.len() - 20..]), (blob_id(pack), blob_id(idx)));
    }
    let mut old: Vec<(String, String)> = Vec::new();
    for p in m["packs"].as_array_mut().into_iter().flatten() {
        let name = s(p, "name").to_string();
        if let Some((pack, idx)) = new.get(&name) {
            p["pack"] = json!(pack);
            p["idx"] = json!(idx);
            continue;
        }
        for k in ["pack", "idx"] {
            old.push((name.clone(), s(p, k).to_lowercase()));
        }
    }
    let ids: Vec<String> = old.iter().map(|o| o.1.clone()).collect();
    let there = if ids.is_empty() { vec![] } else { known(&ids) };
    if let Some((name, _)) = old.iter().find(|o| !there.contains(&o.1)) {
        return Err(format!("the manifest names pack {}, which isn't on the ARCADE chain", name.chars().take(60).collect::<String>()));
    }
    files.push((serde_json::to_vec(&m).map_err(|e| e.to_string())?, JSON));
    Ok((files, m))
}

/// Welche dieser Blobs auf der Kette sind: was das jetzige Manifest des Repos schon nennt, sonst fragt es den Knoten
fn on_chain(repo: &str, ids: &[String]) -> Vec<String> {
    let mut have: Vec<String> = Vec::new();
    if let Ok(r) = ledger::explore(arc::NET, "git_repo", &json!({"name": repo.trim_start_matches('@')})) {
        if let Some(m) = crate::appnets::blob(s(&r, "manifest")).and_then(|b| serde_json::from_slice::<Value>(&b.2).ok()) {
            have.extend(m["packs"].as_array().into_iter().flatten().flat_map(|p| [s(p, "pack").to_string(), s(p, "idx").to_string()]));
        }
    }
    let ask: Vec<&String> = ids.iter().filter(|i| !have.contains(i)).collect();
    let more: Vec<String> = ask.into_iter().filter(|i| arc::blob_height(i).is_some()).cloned().collect();
    have.extend(more);
    have
}

/// Was die Bitte verlangt: (Frage an das Ledger-Programm, Blobs)
fn read(op: &str, b: &Value, tag: &str) -> Result<(Value, Vec<(Vec<u8>, &'static str)>), String> {
    let mut args = json!({"op": op});
    let keys: &[&str] = match op {
        "push" => &["repo", "branch", "message", "base", "force", "merge"],
        "fork" => &["from", "name"],
        "maintainer" => &["repo", "tag", "add"],
        "item_open" => &["repo", "kind", "title"],
        "item_comment" => &["repo", "number", "review"],
        "item_state" => &["repo", "number", "state", "manifest"],
        _ => return Err(format!("no repository op called {}", op.chars().take(40).collect::<String>())),
    };
    for k in keys.iter().filter(|k| !b[**k].is_null()) {
        args[*k] = if let Some(t) = b[*k].as_str() { json!(t.chars().take(256).collect::<String>()) } else if b[*k].is_object() || b[*k].is_array() { return Err(format!("{k} is a single value")) } else { b[*k].clone() };
    }
    let mut blobs = Vec::new();
    match op {
        "push" => {
            let repo = s(b, "repo").trim_start_matches('@').to_lowercase();
            let repo = if repo.contains('/') { repo } else { format!("{tag}/{repo}") };
            let (files, m) = push_files(b, |ids| on_chain(&repo, ids))?;
            // worauf der push gebaut ist: was die Seite nennt, sonst das "prev" ihres Manifests (null: ein neues Repo)
            if args["base"].is_null() {
                match m.get("prev") {
                    Some(Value::String(p)) => args["base"] = json!(p.trim().to_lowercase()),
                    Some(Value::Null) => args["base"] = json!(""),
                    _ => {}
                }
            }
            args["bytes"] = json!(files.iter().map(|f| f.0.len()).sum::<usize>());
            blobs = files;
        }
        "item_open" | "item_comment" => {
            if s(b, "body").len() > MAX_TEXT {
                return Err("the text is at most 60 KB".into());
            }
            let mut t = json!({"body": s(b, "body")});
            if op == "item_open" {
                t["title"] = args["title"].clone();
                for k in ["from", "manifest", "head"].into_iter().filter(|k| b[*k].is_string()) {
                    t[k] = json!(s(b, k).chars().take(256).collect::<String>());
                }
            }
            blobs.push((serde_json::to_vec(&t).map_err(|e| e.to_string())?, JSON));
        }
        _ => {}
    }
    if let Some(l) = blobs.last() {
        args["blob"] = json!(blob_id(&l.0));
    }
    Ok((args, blobs))
}

/// POST /r/repo/<op>
pub fn file(_app: &App, t: &Ticket, op: &str, b: &Value) -> (u16, Value) {
    let no = |c: u16, e: String| (c, json!({"error": e}));
    if !b.is_object() {
        return no(400, "send a JSON object".into());
    }
    let Some(address) = arc_address(t) else { return no(400, "repositories are for apps on tARC and tPEP".into()) };
    let tag = match ledger::holder(arc::NET, "address", &address) {
        Ok(Some(h)) => h.0,
        Ok(None) => return no(400, "this wallet has no @tag on the ARCADE chain yet: claim one first".into()),
        Err(e) => return no(503, e),
    };
    let (args, blobs) = match read(op, b, &tag) {
        Ok(x) => x,
        Err(e) => return no(400, e),
    };
    let plan = match ledger::plan(arc::NET, "repo", &address, &args) {
        Ok(p) => p,
        Err(e) => return no(400, e),
    };
    let size: usize = blobs.iter().map(|b| b.0.len()).sum();
    let j = Job {
        id: crate::sendreq::new_id(), account: t.account.clone(), address, card: t.card.clone(), page: t.page.clone(), op: op.into(), args,
        what: s(&plan, "what").into(), repo: s(&plan, "repo").into(), blobs, status: "pending", state: "asked", step: String::new(),
        txids: vec![], error: String::new(), created: now(), offer: String::new(), first: None,
    };
    with(|m| {
        if m.values().filter(|x| x.account == j.account && x.status == "pending").count() >= MAX_WAITING {
            return no(429, format!("{MAX_WAITING} requests are already waiting"));
        }
        if m.values().flat_map(|x| &x.blobs).map(|b| b.0.len()).sum::<usize>() + size > MAX_HELD || m.len() >= 2000 {
            return no(503, "This arcade is very busy right now. Please try again in a few minutes.".into());
        }
        let v = told(&j);
        m.insert(j.id.clone(), j);
        (202, v)
    })
}

// ------------------------------------------------------------------ das Fenster antwortet (public.rs, mit Anmeldung)

fn for_window(j: &Job) -> Value {
    json!({"id": j.id, "kind": "repo", "op": j.op, "what": j.what, "to": format!("@{}", j.repo), "to_address": "", "to_tag": null, "amount": "", "sats": 0,
        "inscription": "", "name": "", "label": "", "note": "", "status": j.status, "created": j.created, "steps": if j.blobs.is_empty() { 1 } else { 2 },
        "net": arc::NET, "chain_name": crate::appnets::name_of(arc::NET), "unit": crate::wallets::unit(arc::NET), "testnet": true})
}

/// Die offenen Bitten dieser App an dieses Konto
pub fn waiting(account: &str, card: &str) -> Vec<Value> {
    let mut l: Vec<Job> = with(|m| m.values().filter(|j| j.account == account && j.card == card && j.status == "pending").cloned().collect());
    l.sort_by_key(|j| j.created);
    l.iter().map(for_window).collect()
}

fn mine(app: &App, account: &str, id: &str) -> Result<Job, (u16, String)> {
    let j = with(|m| m.get(id).filter(|j| j.account == account).cloned()).ok_or((404, "no such request".to_string()))?;
    if j.status != "pending" {
        return Err((409, format!("this request is {}", j.status)));
    }
    if !crate::viewer::wallet_allowed(app, account, &j.card) || crate::viewer::enabled_app(app, &j.card).is_none() {
        return Err((403, "this app has no wallet access any more".into()));
    }
    Ok(j)
}

/// Die Ausgaben des Eintrags, nach den Regeln am jetzigen Stand (v1: hoechstens 1028 Bytes, also immer Class C)
fn record(j: &Job) -> Result<Vec<(u64, String)>, (u16, String)> {
    let plan = ledger::plan(arc::NET, "repo", &j.address, &j.args).map_err(|e| (409, e))?;
    crate::writes::outputs(arc::NET, &j.address, None, &plan).map_err(|e| (400, e))
}

/// Die naechste Transaktion dieser Bitte, unsigniert: {offer, tx, steps, step, fee: Gebuehr aller Schritte}
pub fn build(app: &App, account: &str, id: &str) -> Out {
    let j = mine(app, account, id)?;
    let outs = record(&j)?;
    let mut v = if j.blobs.is_empty() {
        arcpay::fund_outputs(app, &j.address, outs, "#Repo by app")?
    } else if let Some((tx, _, txid)) = &j.first {
        let (t, n, sats) = arcpay::change_of(tx, txid).ok_or((500, "the first transaction left no change".to_string()))?;
        arcpay::fund_after(app, &j.address, (&t, n, sats), &outs)?
    } else {
        let after = arcpay::record_fee(&outs);
        let (scripts, paid) = records(&j.blobs)?;
        // v1: berechnet wie der naechste Block urteilt
        let tip = arc::node_height().map_err(|e| (503, e))?;
        let fee = blob::fee_at(&arc::net(), tip + 1, &paid);
        // das Wechselgeld muss fuer den Eintrag reichen und ueber dem Mindestrest liegen
        let mut v = arcpay::fund_blobs(app, &j.address, scripts, fee, after.max(arcade_arc::params::DUST))?;
        v["fee"] = json!(v["tx"]["fee"].as_u64().unwrap_or(0) + after);
        v
    };
    if v["fee"].is_null() {
        v["fee"] = v["tx"]["fee"].clone();
    }
    v["measure"] = json!(false);
    v["steps"] = json!(if j.blobs.is_empty() { 1 } else { 2 });
    v["step"] = json!(if j.first.is_some() { 2 } else { 1 });
    let offer = s(&v, "offer").to_string();
    change(id, |x| x.offer = offer);
    v["request"] = for_window(&j);
    Ok(v)
}

/// Je Blob sein Eintrag, und was bezahlt werden muss: nur Blobs, die noch nicht auf der Kette sind
fn records(blobs: &[(Vec<u8>, &'static str)]) -> Result<(Vec<String>, Vec<(Class, u64)>), (u16, String)> {
    let (mut scripts, mut paid, mut seen) = (Vec::new(), Vec::new(), Vec::new());
    for (bytes, kind) in blobs {
        let r = Record::of(bytes, Class::Permanent, Encoding::Plain, kind);
        let id = hex::encode(r.id(&arc::net()));
        if !seen.contains(&id) && arc::blob_height(&id).is_none() {
            paid.push((Class::Permanent, bytes.len() as u64));
        }
        seen.push(id);
        scripts.push(hex::encode(r.script()));
    }
    Ok((scripts, paid))
}

/// Eine signierte Transaktion. Fehlt noch eine, wird diese nur gemerkt ({next: true}); sonst geht alles hinaus.
pub fn send(app: &App, account: &str, id: &str, b: &Value) -> Out {
    let j = mine(app, account, id)?;
    if j.offer.is_empty() || b["offer"].as_str() != Some(j.offer.as_str()) {
        return Err((400, "not the transaction built for this request - nothing sent".into()));
    }
    let (_, tx, _) = app.offers.lock().unwrap().get(&j.offer).cloned().ok_or((404, "offer unknown (build it again)".to_string()))?;
    let hexs = s(b, "hex").trim().to_string();
    let t = arcpay::checked(&tx, &hexs)?;
    if t.raw.len() > arcade_arc::coins::MAX_ONE_TX_BYTES {
        return Err((400, "too many files for one transaction: send fewer at once".into()));
    }
    let txid = t.txid.to_hex();
    if !j.blobs.is_empty() && j.first.is_none() {
        change(id, |x| x.first = Some((tx, hexs, txid)));
        return Ok(json!({"ok": true, "next": true}));
    }
    record(&j)?;
    // nur einmal: ab hier ist die Bitte beantwortet
    let taken = with(|m| m.get_mut(id).filter(|x| x.status == "pending").map(|x| {
        x.status = "sent";
        x.state = "working";
    }));
    if taken.is_none() {
        return Err((409, "this request is already answered".into()));
    }
    let again = |e: String| {
        if crate::wallets::unsure(&e) {
            // der Knoten schwieg beim Senden: vielleicht ging es hinaus. Dann fragt die Bitte nicht noch einmal
            change(id, |x| {
                x.state = "failed";
                x.step.clear();
                x.error = "the ARCADE node went silent while sending: look at the repository before you try again".into();
            });
            return (502, e);
        }
        // nichts gesendet: die Bitte wartet weiter, von vorn
        change(id, |x| {
            x.status = "pending";
            x.state = "asked";
            x.first = None;
        });
        (502, format!("the ARCADE chain refused it: {e} - nothing sent"))
    };
    let Some((ftx, fhex, ftxid)) = j.first.clone() else {
        arc::broadcast(&hexs).map_err(again)?;
        arcpay::note(&tx, &txid, false);
        done(id, &txid);
        crate::log(&format!("Repo-Bitte {} gesendet: {txid}", j.op));
        return Ok(json!({"ok": true, "txid": txid}));
    };
    for (bytes, _) in &j.blobs {
        arc::put_blob(bytes).map_err(|e| again(crate::wallets::plain(arc::NET, &e)))?;   // hier ist noch nichts gesendet
    }
    arc::broadcast(&fhex).map_err(again)?;
    arcpay::note(&ftx, &ftxid, true);
    crate::log(&format!("Repo-Bitte {}: Blobs gesendet: {ftxid}", j.op));
    change(id, |x| {
        x.txids.push(ftxid.clone());
        x.step = if j.op == "push" { "waiting for the packs to be in a block" } else { "" }.into();
        x.blobs.clear();
        x.first = None;
    });
    let wait = if j.op == "push" { j.args["blob"].as_str().map(String::from) } else { None };
    let last = Last { id: id.to_string(), job: j, tx, hexs, txid: txid.clone(), first: ftxid };
    match wait {
        Some(manifest) => {
            std::thread::spawn(move || {
                let stop = Instant::now() + WAIT;
                while arc::blob_height(&manifest).is_none() {
                    if Instant::now() > stop {
                        return last.fail("the packs weren't in a block within 45 minutes");
                    }
                    std::thread::sleep(Duration::from_secs(5));
                }
                last.send();
            });
        }
        None => last.send(),
    }
    Ok(json!({"ok": true, "txid": txid}))
}

/// Der fertig signierte Eintrag, der auf seine Blobs folgt
struct Last {
    id: String,
    job: Job,
    tx: Value,
    hexs: String,
    txid: String,
    first: String,
}

impl Last {
    fn send(self) {
        change(&self.id, |x| x.step = "pointing the repository at the new commit".into());
        // hat sich das Repo inzwischen bewegt, lehnt der Block den Eintrag ab: dann lieber gar nicht erst senden
        if let Err((_, e)) = record(&self.job) {
            return self.fail(&e);
        }
        if let Err(e) = arc::broadcast(&self.hexs) {
            return self.fail(&e);
        }
        arcpay::note(&self.tx, &self.txid, false);
        crate::log(&format!("Repo-Bitte {} gesendet: {}", self.job.op, self.txid));
        done(&self.id, &self.txid);
    }
    fn fail(self, why: &str) {
        arcpay::release(&self.first);
        crate::log(&format!("Repo-Bitte {}: {why}", self.job.op));
        change(&self.id, |x| {
            x.state = "failed";
            x.step.clear();
            x.error = why.to_string();
        });
    }
}

fn done(id: &str, txid: &str) {
    change(id, |x| {
        x.txids.push(txid.to_string());
        x.state = "done";
        x.step = "sent".into();
        x.blobs.clear();
    });
}

/// Nein
pub fn deny(app: &App, account: &str, id: &str) -> Out {
    mine(app, account, id)?;
    change(id, |x| {
        x.status = "denied";
        x.state = "failed";
        x.error = "the player said no".into();
        x.blobs.clear();
        x.first = None;
    });
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(b: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(b)
    }

    #[test]
    fn a_push_fills_in_the_blob_ids_of_its_new_packs() {
        let pack = [&b"PACK"[..], &[1; 40], &[0xab; 20]].concat();
        let idx = vec![7u8; 90];
        let name = "ab".repeat(20);
        let old = "cd".repeat(32);
        let m = json!({"git": "manifest", "refs": {"refs/heads/main": "00"}, "prev": null, "packs": [{"name": name, "pack": "", "idx": ""}, {"name": "old", "pack": old, "idx": old}]});
        let f = |m: &Value| json!({"files": [{"type": PACK, "b64": b64(&pack)}, {"type": IDX, "b64": b64(&idx)}, {"type": JSON, "b64": b64(m.to_string().as_bytes())}]});
        let (files, got) = push_files(&f(&m), |ids| ids.to_vec()).unwrap();
        assert_eq!(files.len(), 3);
        assert_eq!((got["packs"][0]["pack"].as_str(), got["packs"][0]["idx"].as_str()), (Some(blob_id(&pack).as_str()), Some(blob_id(&idx).as_str())));
        assert_eq!(serde_json::from_slice::<Value>(&files[2].0).unwrap(), got);
        // ein alter Pack, den die Kette nicht hat
        assert!(push_files(&f(&m), |_| vec![]).unwrap_err().contains("names pack old"));
        // kein Manifest zuletzt, Pack ohne Verzeichnis, fremde Art
        let mut x = f(&m);
        x["files"].as_array_mut().unwrap().pop();
        assert!(push_files(&x, |i| i.to_vec()).is_err());
        let mut x = f(&m);
        x["files"].as_array_mut().unwrap().remove(1);
        assert!(push_files(&x, |i| i.to_vec()).is_err());
        assert!(push_files(&json!({"files": [{"type": "text/html", "b64": ""}]}), |i| i.to_vec()).is_err());
    }

    #[test]
    fn a_text_travels_as_a_blob_the_record_names() {
        let (a, blobs) = read("item_open", &json!({"repo": "x/y", "kind": "issue", "title": "T", "body": "B", "head": "h", "evil": 1}), "me").unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&blobs[0].0).unwrap(), json!({"title": "T", "body": "B", "head": "h"}));
        assert_eq!(a["blob"], blob_id(&blobs[0].0));
        assert!(a["evil"].is_null() && a["body"].is_null());
        assert!(read("item_comment", &json!({"repo": "x/y", "number": 1, "body": "x".repeat(60_001)}), "me").is_err());
        assert!(read("fork", &json!({"from": {"a": 1}}), "me").is_err());
        assert!(read("nope", &json!({}), "me").is_err());
        assert!(read("fork", &json!({"from": "x/y"}), "me").unwrap().1.is_empty());
    }
}
