//! Karten-Packs (Nutzer 2026-12-31, Plan /state/log/nft-packs-plan-2026-12-31.md): ein Pack = eine Transaktion mit genau fuenf
//! Kindern des Haupt-Scripts. Den Schluessel des Haupt-Scripts hat nur packsign (chaind/packsign): dort wird das Pack gebaut,
//! geprueft, gezaehlt und gesendet. Hier entstehen die Zahlung des Kaeufers und die Anfragen, dazu die Liste aller Karten.
//!
//!   GET  /api/packs/state?chain=   Preis, verkauft, eigene Kaeufe
//!   GET  /api/packs/cards?chain=   alle Kinder in der Reihenfolge der Kette und die Hashes ihrer Bloecke (daraus rechnet das Script)
//!   POST /api/packs/offer {chain, address, x, rate}   Zahlung und Pack zum Pruefen und Unterschreiben
//!   POST /api/packs/buy {chain, offer: {id, sig}, hex}
//!
//! packs.json, je Kette: {"on", "price", "all": fuer jeden, sonst nur "who": Kotia-Adressen der Konten}
use super::*;
use crate::ord::Node;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const CHAINS: [&str; 2] = ["ltctest", "ltc"];
/// Ueber so vielen Bloecken gilt die Reihenfolge der Karten als fest
const SETTLED: u64 = 20;
type Fail = (u16, String);

fn settings(app: &App) -> Value {
    std::fs::read(app.cfg.state.join("packs.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_else(|| json!({}))
}

fn hmac(key: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut k = [0u8; 64];
    k[..key.len()].copy_from_slice(key);
    let pad = |x: u8| k.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    sha256(&[&pad(0x5c)[..], &sha256(&[&pad(0x36)[..], msg].concat())].concat()).to_vec()
}

/// Derselbe Text wie in packsign (desk.rs signed_text)
fn signed_text(time: u64, salt: &str, body: &str) -> String {
    format!("packsign 1\n{time}\n{salt}\n{body}")
}

/// Eine Frage an packsign. Err: es antwortet nicht; eine Absage steht als "code" und "error" in der Antwort
fn ask(app: &App, chain: &str, req: Value) -> Result<Value, String> {
    let off = |e: String| {
        log(&format!("Packs: {e}"));
        "The packs are not reachable right now.".to_string()
    };
    let key = std::fs::read_to_string(app.cfg.state.join("packs.key")).ok().and_then(|k| hex::decode(k.trim()).ok()).filter(|k| (32..=64).contains(&k.len()))
        .ok_or_else(|| off("packs.key: kein Schluessel".into()))?;
    let mut salt = [0u8; 32];
    getrandom::getrandom(&mut salt).map_err(|e| off(e.to_string()))?;
    let (salt, time, body) = (hex::encode(salt), now(), req.to_string());
    let mac = hex::encode(hmac(&key, signed_text(time, &salt, &body).as_bytes()));
    let dir = std::env::var("ADMIN_PACKSIGN").unwrap_or_else(|_| "/run/packsign".into());
    let s = UnixStream::connect(format!("{dir}/{chain}.sock")).map_err(|e| off(e.to_string()))?;
    let _ = s.set_read_timeout(Some(Duration::from_secs(40)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
    (&s).write_all(format!("{}\n", json!({"time": time, "salt": salt, "mac": mac, "body": body})).as_bytes()).map_err(|e| off(e.to_string()))?;
    let mut line = String::new();
    BufReader::new((&s).take(8 << 20)).read_line(&mut line).map_err(|e| off(e.to_string()))?;
    serde_json::from_str(&line).map_err(|e| off(e.to_string()))
}

/// Die Absage von packsign als Satz fuer die Seite
fn said(v: &Value) -> Fail {
    let e = v["error"].as_str().unwrap_or("");
    match v["code"].as_str().unwrap_or("") {
        "soldout" => (409, "All packs are sold.".into()),
        "open" => (409, "Your last pack waits for its block. You can buy the next one after that.".into()),
        "payment" => (400, format!("The payment was not accepted ({e}). Nothing was sent.")),
        _ => (409, format!("The pack could not be ordered ({e}). Nothing was sent.")),
    }
}

/// Darf dieses Konto die Packs sehen?
fn allowed(s: &Value, address: &str) -> bool {
    s["all"] == true || !address.is_empty() && s["who"].as_array().is_some_and(|l| l.iter().any(|w| w.as_str() == Some(address)))
}

pub fn api(app: &App, pk: &str, address: &str, method: &str, op: &str, query: &str, body: &Value) -> Result<Value, Fail> {
    let chain = if method == "GET" { query.split('&').find_map(|x| x.strip_prefix("chain=")).unwrap_or("") } else { body["chain"].as_str().unwrap_or("") };
    let chain = *CHAINS.iter().find(|c| **c == chain).ok_or((404, "no packs on this chain".to_string()))?;
    let set = settings(app)[chain].clone();
    if !allowed(&set, address) {
        if (method, op) == ("GET", "state") {
            return Ok(json!({"none": true}));
        }
        return Err((404, "no packs here".into()));
    }
    let n = crate::ord::net(chain).filter(|n| n.net == chain).or((chain == "ltc").then_some(&crate::ord::LTC_MB)).ok_or((404, "no Ordinals on this chain".to_string()))?;
    let price = set["price"].as_u64();
    let down = |e: String| (503, e);
    match (method, op) {
        ("GET", "state") => {
            let v = ask(app, chain, json!({"op": "info"})).map_err(down)?;
            // die Kaeufe der anderen gehen niemanden etwas an
            let mine: Vec<Value> = v["orders"].as_array().into_iter().flatten().filter(|o| o["who"] == pk)
                .map(|o| json!({"id": o["id"], "at": o["at"], "state": o["state"], "seen": o["seen"], "pack": o["pack"], "block": o["block"], "price": o["price"]})).collect();
            Ok(json!({"parent": v["parent"], "packs": v["packs"], "sold": v["sold"], "price": price, "on": set["on"] == true && price.is_some(), "stuck": v["broken"] == true, "mine": mine}))
        }
        ("GET", "cards") => {
            let node = crate::ord::live(n).map_err(|e| (409, e))?;
            let v = ask(app, chain, json!({"op": "info"})).map_err(down)?;
            cards(&node, chain, v["parent"].as_str().unwrap_or("")).map_err(down)
        }
        ("POST", "offer") => {
            let price = price.filter(|_| set["on"] == true).ok_or((409, "The sale is closed right now.".to_string()))?;
            let node = crate::ord::live(n).map_err(|e| (409, e))?;
            crate::ord::pack_room(&node, n, pk).map_err(|e| (400, e))?;
            let (to, x, rate) = (body["address"].as_str().unwrap_or(""), body["x"].as_str().unwrap_or(""), body["rate"].as_f64().unwrap_or(0.0));
            let q = ask(app, chain, json!({"op": "quote", "who": pk, "to": to, "x": x, "price": price, "rate": rate.ceil().max(1.0) as u64})).map_err(down)?;
            if q["code"].is_string() {
                return Err(said(&q));
            }
            let leaf = hex::encode(crate::ord::tap_leaf(&hex::decode(q["script"].as_str().unwrap_or("")).map_err(|_| down("script".into()))?));
            let mut tx = crate::ord::pack_payment(&node, n, to, q["pay_to"].as_str().unwrap_or(""), &leaf, q["value"].as_u64().ok_or(down("value".into()))?, rate, q["room"].as_bool()).map_err(|e| (400, e))?;
            // fuer die Bestellung: genau das, wonach gefragt wurde
            tx["pack"] = json!({"to": to, "x": x, "price": price});
            let id = crate::wallets::store_offer(app, chain, &tx, pk);
            Ok(json!({"offer": id, "tx": tx, "txid": crate::ord::txid_of(&tx).map_err(|e| (400, e))?, "pack": q, "price": price, "unit": n.unit}))
        }
        ("POST", "buy") => {
            // "offer": {"id", "sig"}: die Unterschrift fuer das Pack reist mit der Nummer des Angebots
            let (id, hexs) = (body["offer"]["id"].as_str().unwrap_or(""), body["hex"].as_str().unwrap_or(""));
            let gone = || (400, "This offer is no longer there. Please start again.".to_string());
            let (label, tx, owner) = app.offers.lock().unwrap().get(id).cloned().ok_or_else(gone)?;
            if owner != pk || tx["chain"] != chain || !tx["pack"].is_object() {
                return Err(gone());
            }
            let p = crate::wallets::params(chain).ok_or((404, "unknown chain".to_string()))?;
            let t = hex::decode(hexs).ok().and_then(|b| arcade_chain::Tx::parse_with(&b, &p.format).ok()).filter(|t| crate::wallets::is_offered(&tx, t))
                .ok_or((400, "That is not the offered transaction – nothing sent.".to_string()))?;
            // erst herausnehmen, dann bestellen: ein zweiter Klick findet nichts mehr
            app.offers.lock().unwrap().remove(id).ok_or_else(gone)?;
            let (k, txid) = (&tx["pack"], t.txid.to_hex());
            // vor der Bestellung gemerkt: reisst die Verbindung ab, ist die Zahlung vielleicht draussen, und Recover muss sie kennen
            crate::ord::notes_after_send(pk, &tx, &txid);
            let r = ask(app, chain, json!({"op": "order", "who": pk, "to": k["to"], "x": k["x"], "price": k["price"], "payment": hexs, "sig": body["offer"]["sig"]})).map_err(down)?;
            if r["code"].is_string() {
                crate::ord::note_remove(pk, &[format!("{txid}:0")]);
                app.offers.lock().unwrap().insert(id.to_string(), (label, tx, owner));
                return Err(said(&r));
            }
            crate::waiting::sent(&tx, &txid);
            Ok(json!({"txid": txid}))
        }
        _ => Err((404, "unknown".into())),
    }
}

// ------------------------------------------------------------------ Alle Karten
/// Was schon gelesen ist, je Kette: die Kinder in ihrer Reihenfolge (id, Hoehe) und die Hashes ihrer Bloecke
#[derive(Default, Clone)]
struct Read1 {
    parent: String,
    tip: String,
    list: Vec<(String, u64)>,
    hashes: std::collections::BTreeMap<u64, String>,
}

static SEEN: Mutex<std::collections::BTreeMap<String, Read1>> = Mutex::new(std::collections::BTreeMap::new());

/// Liest nach, was seit dem letzten Block dazukam. Alles oder nichts: eine Karte, die fehlt, machte alle spaeteren falsch
fn read(node: &dyn Node, old: &Read1, parent: &str) -> Result<Read1, String> {
    let height = |v: Value| v["height"].as_u64().ok_or_else(|| "The index of this arcade does not answer right now.".to_string());
    let at = height(node.call("ord_status", json!([]))?)?;
    let hash = |h: u64| node.call("getblockhash", json!([h])).and_then(|v| v.as_str().map(String::from).ok_or_else(|| "no block".to_string()));
    let tip = hash(at)?;
    if old.parent == parent && old.tip == tip {
        return Ok(old.clone());
    }
    let mut r = Read1 { parent: parent.into(), tip, ..Default::default() };
    if old.parent == parent {
        // was tief genug liegt, bleibt; nachgesehen am letzten Block davon
        let keep = old.list.iter().take_while(|c| c.1 + SETTLED <= at).count();
        let last = old.list[..keep].last().map(|c| c.1);
        if last.is_none_or(|h| hash(h).is_ok_and(|x| old.hashes.get(&h) == Some(&x))) {
            r.list = old.list[..keep].to_vec();
            r.hashes = old.hashes.iter().filter(|(h, _)| last.is_some_and(|l| **h <= l)).map(|(h, x)| (*h, x.clone())).collect();
        }
    }
    let mut page = r.list.len() / 100;
    r.list.truncate(page * 100);
    loop {
        let v = node.call("ord_children", json!([parent, page]))?;
        for id in v["ids"].as_array().ok_or("no list of cards")? {
            let id = id.as_str().ok_or("card")?;
            let h = height(node.call("ord_inscription", json!([id]))?)?;
            if let std::collections::btree_map::Entry::Vacant(e) = r.hashes.entry(h) {
                e.insert(hash(h)?);
            }
            r.list.push((id.into(), h));
        }
        if v["more"] != true {
            break;
        }
        page += 1;
    }
    // kam waehrenddessen ein Block, passt es vielleicht nicht zusammen
    if hash(at)? != r.tip || height(node.call("ord_status", json!([]))?)? != at {
        return Err("A new block came in just now. Please try again.".into());
    }
    Ok(r)
}

/// {"parent", "txs": [[txid, Hoehe, [Nummern]]], "hashes": {Hoehe: Hash}}: je Pack eine Zeile
fn cards(node: &dyn Node, chain: &str, parent: &str) -> Result<Value, String> {
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let old = seen.get(chain).cloned().unwrap_or_default();
    let r = read(node, &old, parent)?;
    let mut txs: Vec<(String, u64, Vec<u64>)> = Vec::new();
    for (id, h) in &r.list {
        let (t, i) = id.split_once('i').ok_or("card")?;
        let i = i.parse().map_err(|_| "card")?;
        match txs.last_mut().filter(|x| x.0 == t) {
            Some(x) => x.2.push(i),
            None => txs.push((t.into(), *h, vec![i])),
        }
    }
    let v = json!({"parent": parent, "tip": r.tip, "txs": txs, "hashes": r.hashes.iter().map(|(h, x)| (h.to_string(), x)).collect::<std::collections::BTreeMap<_, _>>()});
    seen.insert(chain.into(), r);
    Ok(v)
}

// ------------------------------------------------------------------ Reiter "Packs" der Admin-Seite
pub fn overview(app: &App) -> Value {
    let s = settings(app);
    let l: Vec<Value> = CHAINS.iter().filter(|c| s[**c].is_object()).map(|c| {
        let mut v = ask(app, c, json!({"op": "info"})).unwrap_or_else(|_| json!({"error": "Der Signierdienst der Packs antwortet nicht."}));
        // auf dem Weg, dazu haengende mit ihrem Grund; fertige zaehlen nur
        if let Some(o) = v["orders"].as_array_mut() {
            o.retain(|o| o["state"] == "paid" || o["state"] == "sent" && o["block"].is_null());
        }
        (v["chain"], v["unit"], v["set"]) = (json!(c), json!(if *c == "ltc" { "LTC" } else { "tLTC" }), s[*c].clone());
        v
    }).collect();
    json!({"sales": l})
}

/// Was der Betreiber unterschreibt (app.js baut dieselbe Zeile): "packs <Kette> resend" oder "packs <Kette> price=.. on=. all=. who=a,b"
pub fn line(b: &Value) -> Option<String> {
    let chain = b["chain"].as_str()?;
    if b["resend"] == true {
        return Some(format!("packs {chain} resend"));
    }
    let who: Vec<&str> = b["who"].as_array()?.iter().map(|w| w.as_str()).collect::<Option<_>>()?;
    let yes = |k: &str| u8::from(b[k] == true);
    Some(format!("packs {chain} price={} on={} all={} who={}", b["price"].as_u64()?, yes("on"), yes("all"), who.join(",")))
}

/// {chain, price, on, all, who} speichern, oder {chain, resend: true}: haengende Packs noch einmal senden (nie von selbst)
pub fn set(app: &App, b: &Value) -> Result<Value, String> {
    let mut s = settings(app);
    let chain = b["chain"].as_str().filter(|c| s[*c].is_object()).ok_or("Auf dieser Kette gibt es keine Packs.")?;
    if b["resend"] == true {
        let v = ask(app, chain, json!({"op": "resend"}))?;
        return if v["code"].is_string() { Err(format!("Der Knoten hat die Packs nicht angenommen: {}", v["error"].as_str().unwrap_or(""))) } else { Ok(v) };
    }
    let info = ask(app, chain, json!({"op": "info"}))?;
    let price = b["price"].as_u64().ok_or("Der Preis fehlt.")?;
    if price < info["min_price"].as_u64().unwrap_or(0) || price > 0 && price < 1_000 {
        return Err("Der Preis liegt unter dem Mindestpreis.".into());
    }
    let who = b["who"].as_array().ok_or("Die Liste der Konten fehlt.")?.iter().map(|a| {
        crate::home::home_address(a.as_str().unwrap_or("")).ok_or_else(|| "Das ist keine Kotia-Adresse.".to_string())
    }).collect::<Result<Vec<_>, _>>()?;
    s[chain] = json!({"on": b["on"] == true, "price": price, "all": b["all"] == true, "who": who});
    crate::arc::write_atomic(&app.cfg.state.join("packs.json"), s.to_string().as_bytes())?;
    log(&format!("Packs {chain}: Preis {price}, Verkauf {}, {}", if b["on"] == true { "an" } else { "aus" }, if b["all"] == true { "fuer alle".to_string() } else { format!("{} Konten", who.len()) }));
    Ok(json!({"ok": true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[test]
    fn the_operator_signs_every_value() {
        assert_eq!(line(&json!({"chain": "ltctest", "price": 1000000, "on": true, "who": ["Ka", "Kb"]})).unwrap(), "packs ltctest price=1000000 on=1 all=0 who=Ka,Kb");
        assert_eq!(line(&json!({"chain": "ltc", "resend": true})).unwrap(), "packs ltc resend");
        assert_eq!((line(&json!({"chain": "ltc"})), line(&json!({"chain": "ltc", "price": 1, "who": [1]}))), (None, None));
    }

    #[test]
    fn only_the_named_accounts_until_it_is_open_to_all() {
        let s = json!({"on": true, "all": false, "who": ["Ka"]});
        assert!(allowed(&s, "Ka") && !allowed(&s, "Kb") && !allowed(&s, "") && !allowed(&Value::Null, "Ka"));
        assert!(allowed(&json!({"all": true}), "Kb"));
    }

    /// (Hoehe, Karten mit Hoehe, Kennzeichen der Bloecke ab einer Hoehe)
    struct Chain { tip: Cell<u64>, cards: RefCell<Vec<(String, u64)>>, fork: Cell<(u64, char)>, asked: Cell<usize>, fail: Cell<bool> }
    impl Node for Chain {
        fn call(&self, m: &str, p: Value) -> Result<Value, String> {
            let l = self.cards.borrow();
            Ok(match m {
                "ord_status" => json!({"height": self.tip.get()}),
                "getblockhash" => { let h = p[0].as_u64().unwrap(); let (at, c) = self.fork.get(); json!(format!("{}{h}", if h >= at { c } else { 'a' })) }
                "ord_children" => {
                    let from = p[1].as_u64().unwrap() as usize * 100;
                    json!({"ids": l.iter().skip(from).take(100).map(|c| c.0.clone()).collect::<Vec<_>>(), "more": l.len() > from + 100})
                }
                _ => { self.asked.set(self.asked.get() + 1); if self.fail.get() { return Err("down".into()); } json!({"height": l.iter().find(|c| p[0] == c.0.as_str()).unwrap().1}) }
            })
        }
    }

    #[test]
    fn cards_are_read_on_and_a_reorg_reads_them_again() {
        let pack = |n: u64, h: u64| (0..5).map(move |i| (format!("{n:064x}i{i}"), h));
        let c = Chain { tip: Cell::new(150), cards: RefCell::new((1..=50).flat_map(|n| pack(n, 100 + n)).collect()), fork: Cell::new((1000, 'a')), asked: Cell::new(0), fail: Cell::new(false) };
        let v = cards(&c, "t1", "P").unwrap();
        assert_eq!((v["txs"].as_array().unwrap().len(), &v["txs"][49][2], &v["hashes"]["150"]), (50, &json!([0, 1, 2, 3, 4]), &json!("a150")));
        // derselbe Block: nichts wird noch einmal gefragt
        let n = c.asked.get();
        cards(&c, "t1", "P").unwrap();
        assert_eq!(c.asked.get(), n);
        // ein Block mehr: nur das Ende
        c.tip.set(151);
        c.cards.borrow_mut().extend(pack(51, 151));
        assert_eq!(cards(&c, "t1", "P").unwrap()["txs"].as_array().unwrap().len(), 51);
        assert!(c.asked.get() - n <= 155, "{}", c.asked.get() - n);
        // die letzten drei Bloecke ersetzt: andere Hashes, fruehere bleiben
        c.fork.set((149, 'b'));
        let v = cards(&c, "t1", "P").unwrap();
        assert_eq!((&v["hashes"]["148"], &v["hashes"]["149"], &v["hashes"]["151"]), (&json!("a148"), &json!("b149"), &json!("b151")));
        // eine Karte ohne Antwort: lieber keine Liste
        c.fail.set(true);
        c.tip.set(152);
        assert!(cards(&c, "t1", "P").is_err());
    }
}
