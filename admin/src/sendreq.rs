//! Senden fuer eingeschriebene Apps (Stufe E2 der App-Laufzeit): POST /r/send ist eine BITTE, nie eine Aktion.
//!
//! * Die Seite (in der Sandbox, ohne Ursprung) bittet: Coins an eine Adresse oder @name, oder eine Inschrift, die
//!   der Betrachter besitzt. Wer bittet, zeigt das Ticket des Fensters (viewer.rs); die App muss die Wallet sehen
//!   duerfen (Zustimmung) und freigeschaltet sein. Antwort 202 {id, status: "pending"}; die Seite fragt
//!   GET /r/send/<id>, bis "sent" (mit txid), "denied", "failed" oder "expired" kommt (wie die Arcades, app.py
//!   r_send / _ask_the_reader / _page_send_told). Mit "ref" (die eigene Kennung der Seite) wird dieselbe Bitte nicht
//!   zweimal gestellt: die erste wird so gezeigt, wie sie jetzt steht.
//! * Das App-Fenster des Betrachters sieht die offenen Bitten seiner Seite (/api/sendreqs), laesst die Box die
//!   UNSIGNIERTE Transaktion bauen (fund(), Coins nur von der Adresse des Kontos), zeigt Empfaenger, Betrag oder
//!   Inschrift und Gebuehr. Nur nach dem Ja signiert der Browser (Tresor mit dem Passwort, crypto.js signTx) und die
//!   Box sendet genau diese Transaktion (send_offer prueft Inputs und Outputs). Die Box hat keine Schluessel.
//! * Inschrift uebertragen: OP_RETURN "arcd" + AnyData-Kopf + "INSC" 01 02 <txid, Leitungs-Reihenfolge>, dazu eine
//!   kleine Ausgabe an den Empfaenger, die nach determine_reference (appindex.rs reference) die Referenz ist; das
//!   Wechselgeld geht an den Absender und zaehlt dort nicht. Nur der jetzige Besitzer.
//! * Token, Markt und Spielstaende (Plan v1-apps-ledger Schritt 5): dieselbe Bitte, dieselbe Karte. Was sie tut und ob
//!   es geht, sagt das Ledger-Programm (`plan`, arcledger write.rs), beim Bitten, beim Bau und vor dem Senden.
//! * Gesendet wird auf der Kette der App (Nutzer 2026-12-22, appchain.rs): tPEP-Apps von der tPEP-Adresse des Kontos,
//!   tARC-Apps von seiner tARC-Adresse, an eine Adresse dieser Kette oder einen @name. MoonBrix-Seiten bleiben bei
//!   Coins auf Kotia. Adressen anderer Netze werden abgelehnt.

use std::collections::HashMap;
use std::sync::Mutex;

use serde_json::{json, Value};

use crate::{appchain, now, App, ANYDATA, COIN, INSC, MARKER};

const ASK_FOR: u64 = 3600; // eine unbeantwortete Bitte verfaellt
const KEEP_FOR: u64 = 6 * 3600;
const MAX_WAITING: usize = 5; // offene Bitten je Betrachter
const MAX_REF: usize = 64;
const MAX_ROWS: usize = 5000;

#[derive(Clone, Debug)]
pub struct Ask {
    pub id: String,
    pub account: String,
    pub address: String, // des Kontos auf `net`
    pub net: &'static str, // die Kette der App
    pub card: String,
    pub page: String,
    pub kind: String, // coins | inscription | token | market | state | social
    pub to: String,   // wie gebeten (Adresse oder @name)
    pub to_address: String,
    pub amount: String, // wie gebeten (Coins), "1" bei einer Inschrift
    pub sats: u64,
    pub inscription: String,
    pub name: String, // "#<Nummer> (<Name>)" einer Inschrift
    pub label: String,
    pub note: String,
    pub r#ref: String,
    pub status: String, // pending | approved | sent | denied | failed | expired
    pub txid: String,
    pub error: String,
    pub created: u64,
    pub offer: String, // das gebaute Angebot (fund), nur dieses wird gesendet
    pub what: String,  // token, market, state: was die Bitte tut, in den Worten des Ledgers
    pub plan: Value,   // und die Frage an ihn: {op, args}, beim Bau und beim Senden noch einmal gestellt
    pub fee: u64,
    pub tried: u64, // wann gesendet wurde, als der Knoten dabei schwieg ("approved" mit txid)
}

impl Ask {
    fn to_json(&self) -> Value {
        json!({"id": self.id, "account": self.account, "address": self.address, "net": self.net, "card": self.card, "page": self.page,
            "kind": self.kind, "to": self.to, "to_address": self.to_address, "amount": self.amount, "sats": self.sats,
            "inscription": self.inscription, "name": self.name, "label": self.label, "note": self.note, "ref": self.r#ref,
            "status": self.status, "txid": self.txid, "error": self.error, "created": self.created, "what": self.what, "plan": self.plan, "fee": self.fee})
    }
    fn from_json(v: &Value) -> Option<Ask> {
        let s = |k: &str| v[k].as_str().map(String::from);
        Some(Ask {
            id: s("id")?, account: s("account")?, address: s("address")?, net: known_net(v["net"].as_str())?, card: s("card")?, page: s("page")?, kind: s("kind")?,
            to: s("to")?, to_address: s("to_address")?, amount: s("amount")?, sats: v["sats"].as_u64()?,
            inscription: s("inscription")?, name: s("name")?, label: s("label")?, note: s("note")?, r#ref: s("ref")?,
            status: s("status")?, txid: s("txid")?, error: s("error")?, created: v["created"].as_u64()?, offer: String::new(),
            what: s("what").unwrap_or_default(), plan: v["plan"].clone(), fee: v["fee"].as_u64().unwrap_or(0), tried: 0,
        })
    }
}

/// Die Ketten, auf denen Apps senden (aus sendreqs.json; Bitten von frueher ohne Kette: Kotia)
fn known_net(n: Option<&str>) -> Option<&'static str> {
    let home = crate::home::home().net;
    [home, crate::arc::NET, "test"].into_iter().find(|k| *k == n.unwrap_or(home))
}

struct Store {
    path: std::path::PathBuf,
    rows: HashMap<String, Ask>,
}

static STORE: Mutex<Option<Store>> = Mutex::new(None);

fn with<R>(app: &App, f: impl FnOnce(&mut Store) -> R) -> R {
    let mut g = STORE.lock().unwrap();
    let s = g.get_or_insert_with(|| {
        let path = app.cfg.state.join("sendreqs.json");
        let raw: Vec<Value> = std::fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let rows = raw.iter().filter_map(Ask::from_json).map(|a| (a.id.clone(), a)).collect();
        Store { path, rows }
    });
    tidy(s, now());
    f(s)
}

fn tidy(s: &mut Store, t: u64) {
    for a in s.rows.values_mut() {
        if a.status == "pending" && t.saturating_sub(a.created) > ASK_FOR {
            a.status = "expired".into();
        }
    }
    s.rows.retain(|_, a| t.saturating_sub(a.created) <= KEEP_FOR);
}

fn save(s: &Store) {
    let v: Vec<Value> = s.rows.values().map(Ask::to_json).collect();
    let tmp = s.path.with_extension("new");
    if std::fs::write(&tmp, Value::Array(v).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &s.path);
    }
}

/// Wie eine Seite eine Bitte sieht (app.py _page_send_told)
fn told(a: &Ask, confirmations: Option<u64>) -> Value {
    let mut v = json!({"id": a.id, "kind": a.kind, "to": a.to, "amount": a.amount, "propertyid": a.plan["args"]["propertyid"],
        "status": a.status, "txid": a.txid, "error": a.error, "chain": a.net});
    if a.kind == "inscription" {
        v["inscription"] = json!(a.inscription);
    }
    if !a.what.is_empty() {
        v["what"] = json!(a.what);
    }
    if a.fee > 0 {
        v["fee"] = json!(a.fee);
    }
    if let Some(c) = confirmations {
        v["confirmations"] = json!(c);
        v["confirmed"] = json!(c > 0);
    }
    v
}

/// Was das Fenster fuer die Karte braucht
fn for_window(app: &App, a: &Ask) -> Value {
    let at = if appchain::is_app_net(a.net) { "@" } else { "" };
    let tag = appchain::tag(app, a.net, &a.to_address).map(|t| format!("{at}{t}"));
    json!({"id": a.id, "kind": a.kind, "to": a.to, "to_address": a.to_address, "to_tag": tag, "amount": a.amount, "sats": a.sats,
        "inscription": a.inscription, "name": a.name, "label": a.label, "note": a.note, "status": a.status, "created": a.created, "what": a.what,
        "net": a.net, "chain_name": crate::appnets::name_of(a.net), "unit": crate::wallets::unit(a.net), "testnet": crate::wallets::is_testnet(a.net)})
}

// ------------------------------------------------------------------ Bau

/// Betrag in PEP ("1.5", 1.5) -> Satoshi; hoechstens 8 Nachkommastellen
pub fn parse_amount(v: &Value) -> Option<u64> {
    let s = match v {
        Value::String(s) => s.trim().to_string(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let (whole, frac) = s.split_once('.').unwrap_or((&s, ""));
    if whole.is_empty() && frac.is_empty() || !whole.bytes().all(|c| c.is_ascii_digit()) || !frac.bytes().all(|c| c.is_ascii_digit()) || frac.len() > 8 || whole.len() > 10 {
        return None;
    }
    let w: u64 = if whole.is_empty() { 0 } else { whole.parse().ok()? };
    let f: u64 = if frac.is_empty() { 0 } else { format!("{frac:0<8}").parse().ok()? };
    w.checked_mul(COIN)?.checked_add(f)
}

/// Die Nutzlast einer Uebertragung (OP_RETURN-Daten): "arcd" + AnyData-Kopf + "INSC" 01 02 + txid, so wie sie angezeigt
/// wird (die Arcades schreiben bytes.fromhex(txid), nicht umgedreht)
pub fn transfer_data(txid: &str) -> Option<Vec<u8>> {
    let t = hex::decode(txid).ok().filter(|b| b.len() == 32)?;
    let mut d = MARKER.to_vec();
    d.extend_from_slice(&0u16.to_be_bytes());
    d.extend_from_slice(&ANYDATA.to_be_bytes());
    d.extend_from_slice(INSC);
    d.extend_from_slice(&[1, 2]);
    d.extend_from_slice(&t);
    Some(d)
}

/// Das Ausgabe-Skript (hex) einer Adresse auf der Kette der App
fn script_on(net: &str, to: &str) -> Result<String, String> {
    let p = crate::wallets::params(net).ok_or("this chain is not here")?;
    let s = crate::wallets::script_to(p, to).map_err(|_| format!("not a {} address (other networks are refused)", p.name))?;
    // die Seite prueft die Bitten der Apps auf Kotia gegen Classic-Adressen
    if hex::decode(&s).is_ok_and(|s| crate::wallets::kind_of(&s) == Some("pq")) {
        return Err(format!("apps pay to Classic addresses of {} only (they begin with K)", p.name));
    }
    Ok(s)
}

/// Die Ausgaben, die eine Bitte verlangt (das Wechselgeld haengt der Bau an)
pub fn outputs(net: &str, kind: &str, to_address: &str, sats: u64, inscription: &str) -> Result<Vec<(u64, String)>, String> {
    let to = script_on(net, to_address)?;
    match kind {
        "coins" => Ok(vec![(sats, to)]),
        "inscription" if appchain::is_app_net(net) => {
            let dust = crate::wallets::dust_hex(net, &to);
            Ok(vec![(0, crate::op_return_script(&transfer_data(inscription).ok_or("not an inscription id")?)), (dust, to)])
        }
        "inscription" => Err("inscriptions are sent by apps on tARC and tPEP only".into()),
        // Guthaben bei einem Dienst: die Zahlung traegt den Vermerk in den Daten (v1 pay_with_memo)
        "credit" if net == crate::arc::NET && !inscription.is_empty() && inscription.len() <= MEMO => {
            Ok(vec![(0, crate::op_return_script(&[crate::MARKER, &[0, 0, 0, 0xc8], inscription.as_bytes()].concat())), (sats, to)])
        }
        _ => Err("a page may ask for coins or an inscription".into()),
    }
}

pub fn resolve_to(app: &App, net: &str, to: &str) -> Result<String, String> {
    let t = to.trim();
    let named = if appchain::is_app_net(net) { t.starts_with('@') } else { crate::wallets::name_parts(t).is_some() };
    if named {
        return appchain::holder(app, net, t).ok_or_else(|| format!("nobody holds {t}"));
    }
    // nur Adressen dieser Kette: andere Netze haben andere Versionsbytes
    script_on(net, t).map(|_| t.to_string())
}

/// Meint die Seite mit "chain" ihre eigene Kette? (arcade-v1 nennt tPEP "peptest")
fn same_chain(net: &str, said: &str) -> bool {
    let s = said.trim();
    s.is_empty() || s == net || (net == "test" && s == "peptest")
}

/// Gehoert die Inschrift auf dieser Kette (noch) dieser Adresse?
fn owns(net: &str, txid: &str, address: &str) -> bool {
    crate::r::find(net, txid).is_some_and(|(_, i)| crate::home::same_key(&i.owner, address))
}

// ------------------------------------------------------------------ die Seite bittet (r.rs)

/// POST /r/send: die Bitte des Betrachters `t` (geprueft: Ticket, freigeschaltet, Zustimmung)
pub fn file(app: &App, t: &crate::viewer::Ticket, b: &Value) -> (u16, Value) {
    if !b.is_object() {
        return (400, json!({"error": "send a JSON object"}));
    }
    let r#ref = match &b["ref"] {
        Value::Null => String::new(),
        Value::String(s) if !s.is_empty() && s.chars().count() <= MAX_REF => s.clone(),
        _ => return (400, json!({"error": format!("ref must be a string of 1 to {MAX_REF} characters, the page's own name for this send (asked again with the same ref, it is not sent twice)")})),
    };
    if b["chain"].as_str().is_some_and(|c| !same_chain(t.net, c)) {
        return (400, json!({"error": format!("this app is on {}: it sends on that chain only (chain \"{}\")", crate::appnets::name_of(t.net), t.net)}));
    }
    if !r#ref.is_empty() {
        if let Some(first) = with(app, |s| s.rows.values().find(|a| a.account == t.account && a.r#ref == r#ref).cloned()) {
            let mut v = told(&first, None);
            v["repeat"] = json!(true);
            return (200, v);
        }
    }
    let kind = b["kind"].as_str().unwrap_or("").to_string();
    if !matches!(kind.as_str(), "coins" | "inscription" | "token") {
        return (400, json!({"error": "a page may ask for coins, a token or an inscription"}));
    }
    let to = b["to"].as_str().unwrap_or("").trim().to_string();
    if to.is_empty() {
        return (400, json!({"error": "say who to pay and how much"}));
    }
    let to_address = match resolve_to(app, t.net, &to) {
        Ok(a) => a,
        Err(e) => return (400, json!({"error": e})),
    };
    if crate::home::same_key(&to_address, &t.address) {
        return (400, json!({"error": "that is the player's own address"}));
    }
    let (mut amount, mut sats, mut inscription, mut name) = ("1".to_string(), 0u64, String::new(), String::new());
    let (mut what, mut plan) = (String::new(), Value::Null);
    if kind == "coins" {
        let Some(s) = parse_amount(&b["amount"]) else { return (400, json!({"error": "say who to pay and how much (amount in coins, e.g. \"1.5\")"})) };
        let least = crate::wallets::dust_for(t.net, &to_address).unwrap_or(0);
        if s < least {
            return (400, json!({"error": format!("at least {} coins", crate::nice(least))}));
        }
        sats = s;
        amount = match &b["amount"] { Value::String(x) => x.trim().to_string(), v => v.to_string() };
    } else if kind == "token" {
        amount = match &b["amount"] { Value::String(x) => x.trim().to_string(), v => v.to_string() };
        plan = json!({"op": "token", "args": {"propertyid": b["propertyid"], "amount": b["amount"], "to": to_address}});
        match planned(t.net, &t.address, &plan) {
            Ok(v) => what = v["what"].as_str().unwrap_or("").to_string(),
            Err(e) => return (400, json!({"error": e})),
        }
    } else {
        let Some((txid, piece)) = crate::r::find(t.net, b["inscription"].as_str().unwrap_or("")) else { return (400, json!({"error": "there is no such inscription"})) };
        if !crate::home::same_key(&piece.owner, &t.address) {
            return (400, json!({"error": "that inscription is not yours to send"}));
        }
        let title = serde_json::from_str::<Value>(&piece.json).ok().and_then(|j| j["name"].as_str().map(|s| s.chars().take(60).collect::<String>()));
        name = format!("#{}", piece.number) + &title.map(|n| format!(" ({n})")).unwrap_or_default();
        inscription = txid;
    }
    let clip = |k: &str, n: usize| b[k].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(n).collect::<String>();
    put(app, Ask {
        id: String::new(), account: t.account.clone(), address: t.address.clone(), net: t.net, card: t.card.clone(), page: t.page.clone(),
        kind, to: to.chars().take(120).collect(), to_address, amount: amount.chars().take(40).collect(), sats, inscription, name,
        label: clip("label", 60), note: clip("note", 140), r#ref, status: "pending".into(), txid: String::new(), error: String::new(),
        created: now(), offer: String::new(), what, plan, fee: 0, tried: 0,
    })
}

/// So lang ist ein Vermerk hoechstens (v1 svc.pay), so wenig kostet ein Kauf mindestens (0,01 tARC)
const MEMO: usize = 80;
const CREDIT_LEAST: u64 = 1_000_000;

/// Guthaben bei einem Dienst einer anderen Arcade kaufen: {to, amount, memo, label}, immer auf ARCADE
pub fn file_credit(app: &App, t: &crate::viewer::Ticket, b: &Value) -> (u16, Value) {
    let no = |e: &str| (400, json!({"error": e}));
    let (to, memo) = (b["to"].as_str().unwrap_or("").trim(), b["memo"].as_str().unwrap_or(""));
    if memo.is_empty() || memo.len() > MEMO || !memo.bytes().all(|c| (0x20..0x7f).contains(&c)) {
        return no(&format!("memo: 1 to {MEMO} plain characters"));
    }
    if let Err(e) = script_on(t.net, to) {
        return no(&e);
    }
    if crate::home::same_key(to, &t.address) {
        return no("that is the player's own address");
    }
    let Some(sats) = parse_amount(&b["amount"]).filter(|s| *s >= CREDIT_LEAST) else { return no("buy at least 0.01 tARC") };
    put(app, Ask {
        id: String::new(), account: t.account.clone(), address: t.address.clone(), net: t.net, card: t.card.clone(), page: t.page.clone(),
        kind: "credit".into(), to: to.into(), to_address: to.into(), amount: crate::fmt_pep(sats), sats, inscription: String::new(), name: memo.into(),
        label: b["label"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(60).collect(), note: String::new(), r#ref: String::new(),
        status: "pending".into(), txid: String::new(), error: String::new(), created: now(), offer: String::new(), what: String::new(), plan: Value::Null, fee: 0, tried: 0,
    })
}

/// Eine Bitte, deren Inhalt das Ledger-Programm kennt: Markt (place, cancel, take) oder Spielstand (state)
pub fn file_plan(app: &App, t: &crate::viewer::Ticket, kind: &str, op: &str, args: Value) -> (u16, Value) {
    let plan = json!({"op": op, "args": args});
    let v = match planned(t.net, &t.address, &plan) {
        Ok(v) => v,
        Err(e) => return (400, json!({"ok": false, "error": e})),
    };
    let to = v["to"].as_str().unwrap_or("").to_string();
    let sats = v["outs"].as_array().into_iter().flatten().filter_map(|o| o["value"].as_u64()).sum();
    let (code, mut r) = put(app, Ask {
        id: String::new(), account: t.account.clone(), address: t.address.clone(), net: t.net, card: t.card.clone(), page: t.page.clone(),
        kind: kind.into(), to: to.clone(), to_address: to, amount: String::new(), sats, inscription: String::new(), name: String::new(),
        label: String::new(), note: String::new(), r#ref: String::new(), status: "pending".into(), txid: String::new(), error: String::new(),
        created: now(), offer: String::new(), what: v["what"].as_str().unwrap_or("").into(), plan, fee: 0, tried: 0,
    });
    if !v["updates"].is_null() {
        r["updates"] = v["updates"].clone();
    }
    (code, r)
}

/// Was das Ledger-Programm zu dieser Bitte jetzt sagt
fn planned(net: &str, who: &str, plan: &Value) -> Result<Value, String> {
    if !appchain::is_app_net(net) {
        return Err("tokens and records are written by apps on tPEP and tARC only".into());
    }
    crate::ledger::plan(net, plan["op"].as_str().unwrap_or(""), who, &plan["args"])
}

fn put(app: &App, mut a: Ask) -> (u16, Value) {
    with(app, |s| {
        let waiting = s.rows.values().filter(|x| x.account == a.account && x.status == "pending").count();
        if waiting >= MAX_WAITING {
            return (429, json!({"error": format!("{MAX_WAITING} requests are already waiting")}));
        }
        if s.rows.len() >= MAX_ROWS {
            return (503, json!({"error": "This arcade is very busy right now. Please try again in a few minutes."}));
        }
        a.id = new_id();
        let v = told(&a, None);
        s.rows.insert(a.id.clone(), a);
        save(s);
        (202, v)
    })
}

pub fn new_id() -> String {
    let mut b = [0u8; 12];
    getrandom::getrandom(&mut b).ok();
    base64::Engine::encode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, b)
}

/// Bitten, bei denen der Knoten beim Senden schwieg: nachsehen, ob die Zahlung hinausging. Bis das klar ist, wird nicht noch
/// einmal gefragt; gesendet wird hier nie etwas (Website-Plan 2026-12-26, PB2)
fn settle(app: &App, want: impl Fn(&Ask) -> bool) {
    let open: Vec<Ask> = with(app, |s| s.rows.values().filter(|a| a.status == "approved" && !a.txid.is_empty() && want(a)).cloned().collect());
    for a in open {
        let Ok(v) = crate::waiting::state(a.net, &a.txid) else { continue };
        match went(&v, now().saturating_sub(a.tried)) {
            Some(true) => set(app, &a.id, |x| x.status = "sent".into()),
            Some(false) => set(app, &a.id, |x| {
                x.status = "pending".into();
                x.txid.clear();
            }),
            None => {}
        }
    }
}

/// Ging sie hinaus? Der Knoten kennt sie: ja. Er kennt sie nach einer Minute sicher nicht: nein. Sonst: noch offen
fn went(state: &Value, age: u64) -> Option<bool> {
    if state["known"] == true {
        Some(true)
    } else {
        (state["sure"] == true && age > 60).then_some(false)
    }
}

/// GET /r/send/<id>: wie die Bitte steht (mit Bestaetigungen, wenn gesendet)
pub fn status(app: &App, id: &str) -> (u16, Value) {
    settle(app, |a| a.id == id);
    let Some(a) = with(app, |s| s.rows.get(id).cloned()) else { return (404, json!({"error": "no such request"})) };
    let conf = if a.status == "sent" && !a.txid.is_empty() {
        appchain::confirmations(a.net, &a.txid)
    } else {
        None
    };
    (200, told(&a, conf))
}

// ------------------------------------------------------------------ das Fenster antwortet (public.rs, mit Anmeldung)

/// Die offenen Bitten dieser App an dieses Konto
pub fn waiting(app: &App, account: &str, card: &str) -> Value {
    settle(app, |a| a.account == account && a.card == card);
    let mut rows: Vec<Ask> = with(app, |s| s.rows.values().filter(|a| a.account == account && a.card == card && a.status == "pending").cloned().collect());
    rows.sort_by_key(|a| a.created);
    json!({"requests": rows.iter().map(|a| for_window(app, a)).collect::<Vec<_>>()})
}

fn mine(app: &App, account: &str, id: &str) -> Result<Ask, (u16, String)> {
    let a = with(app, |s| s.rows.get(id).cloned()).ok_or((404, "no such request".to_string()))?;
    if a.account != account {
        return Err((404, "no such request".into()));
    }
    if a.status != "pending" {
        return Err((409, format!("this request is {}", a.status)));
    }
    if !crate::viewer::wallet_allowed(app, account, &a.card) || crate::viewer::enabled_app(app, &a.card).is_none() {
        return Err((403, "this app has no wallet access any more".into()));
    }
    Ok(a)
}

/// Die unsignierte Transaktion zur Bitte (Coins nur von der Adresse des Kontos): {offer, tx, fee}. Coins auf Kotia mit
/// genau b.fee Gebuehr (der Browser baut zuerst mit 0, signiert, liest die Groesse ab, wie bei jeder Zahlung).
/// `key`: der oeffentliche Schluessel der Adresse, nur fuer lange Eintraege (Class B) noetig.
pub fn build(app: &App, account: &str, id: &str, key: Option<&[u8]>, b: &Value) -> Result<Value, (u16, String)> {
    let mut a = mine(app, account, id)?;
    if a.kind == "inscription" && !owns(a.net, &a.inscription, &a.address) {
        fail(app, id, "that inscription is not yours to send any more");
        return Err((409, "that inscription is not yours to send any more".into()));
    }
    let outs = if a.plan.is_null() {
        outputs(a.net, &a.kind, &a.to_address, a.sats, if a.kind == "credit" { &a.name } else { &a.inscription })
    } else {
        planned(a.net, &a.address, &a.plan).and_then(|v| {
            a.what = v["what"].as_str().unwrap_or("").into();
            crate::writes::outputs(a.net, &a.address, key, &v)
        })
    }.map_err(|e| (400, e))?;
    // ARCADE: Gebuehr und Coins wie arcade-v1 (arcpay.rs, steht mit dem Bau fest); sonst misst der Browser
    let mut v = if a.net == crate::arc::NET {
        crate::arcpay::fund_outputs(app, &a.address, outs, "#Sent by app")?
    } else {
        let fee = b["fee"].as_u64().unwrap_or(0);
        let outs = outs.into_iter().map(|(v, s)| json!({"value": v, "script": s})).collect();
        if a.net == crate::mbx::NET {
            crate::mbx::fund(app, &a.address, outs, fee).map_err(|e| (400, e))?
        } else {
            crate::wallets::fund_on(app, &a.address, a.net, outs, fee).map_err(|e| (400, e))?
        }
    };
    v["measure"] = json!(a.net != crate::arc::NET);
    let offer = v["offer"].as_str().unwrap_or("").to_string();
    with(app, |s| {
        if let Some(x) = s.rows.get_mut(id) {
            x.offer = offer;
            x.what = a.what.clone();
        }
    });
    v["request"] = for_window(app, &a);
    Ok(v)
}

/// Nach dem Ja: die im Browser signierte Transaktion senden (nur genau das gebaute Angebot)
pub fn send(app: &App, account: &str, id: &str, b: &Value) -> Result<Value, (u16, String)> {
    let a = mine(app, account, id)?;
    let offer = with(app, |s| s.rows.get(id).map(|x| x.offer.clone())).unwrap_or_default();
    if offer.is_empty() || b["offer"].as_str() != Some(offer.as_str()) {
        return Err((400, "not the transaction built for this request - nothing sent".into()));
    }
    if a.kind == "inscription" && !owns(a.net, &a.inscription, &a.address) {
        fail(app, id, "that inscription is not yours to send any more");
        return Err((409, "that inscription is not yours to send any more".into()));
    }
    if !a.plan.is_null() {
        // seit dem Bau kann sich der Stand geaendert haben (Angebot weg, Token schon unterwegs)
        planned(a.net, &a.address, &a.plan).map_err(|e| (409, format!("{e} - nothing sent")))?;
    }
    let fee = app.offers.lock().unwrap().get(&offer).and_then(|o| o.1["fee"].as_u64()).unwrap_or(0);
    set(app, id, |x| x.status = "approved".into());
    match crate::send_offer(app, &a.address, b) {
        Ok((txid, _)) => {
            set(app, id, |x| {
                x.status = "sent".into();
                x.txid = txid.clone();
                x.fee = fee;
            });
            crate::log(&format!("App-Bitte {} gesendet: {txid}", a.kind));
            Ok(json!({"ok": true, "txid": txid}))
        }
        Err((c, e)) if crate::wallets::unsure(&e) => {
            // der Knoten schwieg: ob sie hinausging, klaert `settle`
            set(app, id, |x| {
                x.txid = b["hex"].as_str().and_then(|h| crate::swaps::txid_of(a.net, h.trim()).ok()).unwrap_or_default();
                x.fee = fee;
                x.tried = now();
            });
            Err((c, e))
        }
        Err((c, e)) => {
            // nicht gesendet: die Bitte wartet weiter (z. B. falsches Passwort, neu signieren)
            set(app, id, |x| x.status = "pending".into());
            Err((c, e))
        }
    }
}

/// Nein
pub fn deny(app: &App, account: &str, id: &str) -> Result<Value, (u16, String)> {
    mine(app, account, id)?;
    set(app, id, |x| {
        x.status = "denied".into();
        x.error = "the player said no".into();
    });
    Ok(json!({"ok": true}))
}

fn set(app: &App, id: &str, f: impl FnOnce(&mut Ask)) {
    with(app, |s| {
        if let Some(x) = s.rows.get_mut(id) {
            f(x);
        }
        save(s);
    });
}

fn fail(app: &App, id: &str, why: &str) {
    set(app, id, |x| {
        x.status = "failed".into();
        x.error = why.into();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payment_nobody_answered_for_is_looked_up_first() {
        let v = |known: bool, sure: bool| json!({"known": known, "height": null, "sure": sure});
        assert_eq!(went(&v(true, true), 0), Some(true));
        // gleich danach kann der Knoten sie noch annehmen; erst nach einer Minute gilt sein Nein
        assert_eq!((went(&v(false, true), 5), went(&v(false, true), 61)), (None, Some(false)));
        assert_eq!(went(&v(false, false), 9999), None, "geliehen: ein Nein ist keines");
    }

    #[test]
    fn amounts() {
        assert_eq!(parse_amount(&json!("1.5")), Some(150_000_000));
        assert_eq!(parse_amount(&json!(2)), Some(200_000_000));
        assert_eq!(parse_amount(&json!("0.00000001")), Some(1));
        assert_eq!(parse_amount(&json!(".5")), Some(50_000_000));
        assert_eq!(parse_amount(&json!("1.000000001")), None);
        assert_eq!(parse_amount(&json!("-1")), None);
        assert_eq!(parse_amount(&json!("1e3")), None);
        assert_eq!(parse_amount(&json!("")), None);
        assert_eq!(parse_amount(&json!(".")), None);
        assert_eq!(parse_amount(&json!(null)), None);
    }

    #[test]
    fn transfer_payload_names_the_shown_txid() {
        let txid = format!("ff{}", "00".repeat(31));
        let d = transfer_data(&txid).unwrap();
        assert_eq!(&d[..14], b"arcd\x00\x00\x00\xc8INSC\x01\x02");
        assert_eq!(d.len(), 14 + 32);
        assert_eq!(d[14], 0xff); // wie angezeigt (bytes.fromhex), nicht umgedreht
        assert!(transfer_data("xyz").is_none());
    }

    #[test]
    fn credit_carries_its_memo_and_only_on_arcade() {
        let a = crate::appchain::address(crate::arc::NET, &[7; 20]);
        let o = outputs(crate::arc::NET, "credit", &a, 5_000_000, "arcade-models nX").unwrap();
        assert_eq!((o.len(), o[0].0, o[1].0), (2, 0, 5_000_000));
        assert!(o[0].1.starts_with("6a") && o[0].1.ends_with(&format!("61726364000000c8{}", hex::encode("arcade-models nX"))));
        assert!(outputs(crate::arc::NET, "credit", &a, 5_000_000, "").is_err());
        assert!(outputs(crate::arc::NET, "credit", &a, 5_000_000, &"x".repeat(81)).is_err());
        let p = crate::appchain::address("test", &[7; 20]);
        assert!(outputs("test", "credit", &p, 5_000_000, "arcade-models nX").is_err());
    }

    #[test]
    fn each_app_sends_on_its_own_chain_only() {
        let h = [7u8; 20];
        let pay = format!("76a914{}88ac", "07".repeat(20));
        for net in ["kot", "test", crate::arc::NET] {
            for other in ["kot", "test", crate::arc::NET, "main"] {
                let o = outputs(net, "coins", &appchain::address(other, &h), 100, "");
                assert_eq!(o.is_ok(), net == other, "{net} -> {other}");
            }
            assert!(outputs(net, "coins", "1BoatSLRHtKNngkdXEeobR76b53LETtpyT", 100, "").is_err());
            assert_eq!(outputs(net, "coins", &appchain::address(net, &h), 100, "").unwrap(), vec![(100, pay.clone())]);
        }
        // eine Inschrift: auf tARC und tPEP, mit dem Staub der Kette; auf Kotia nicht
        for (net, dust) in [("test", 1_000_000), (crate::arc::NET, crate::home::arcade().dust)] {
            let o = outputs(net, "inscription", &appchain::address(net, &h), 0, &"ab".repeat(32)).unwrap();
            assert_eq!(o[1], (dust, pay.clone()), "{net}");
        }
        assert!(outputs("kot", "inscription", &appchain::address("kot", &h), 0, &"ab".repeat(32)).is_err());
    }

    #[test]
    fn a_page_names_its_own_chain_and_old_requests_are_kotia() {
        assert!(same_chain("test", "") && same_chain("test", "peptest") && same_chain("test", "test") && same_chain("arctest", " arctest "));
        assert!(!same_chain("test", "arctest") && !same_chain("arctest", "peptest") && !same_chain("kot", "test"));
        assert_eq!(known_net(None), Some("kot"));
        assert_eq!(known_net(Some("test")), Some("test"));
        assert_eq!(known_net(Some("main")), None);
    }
}
