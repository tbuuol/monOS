//! Was eine App schreiben will (Plan v1-apps-ledger Schritt 5): eine Bitte gegen den Bestand und das, was gerade wartet,
//! pruefen und sagen, was dafuer auf die Kette muss - Worte fuer die Karte, Nutzlast, Ausgaben. Hier wird nichts gebaut,
//! nichts unterschrieben und nichts gesendet: das tun Admin und Browser. Die Regeln und Nutzlasten sind die von arcade-v1
//! (arcaded walletsvc.rs, marketsvc.rs, reposvc.rs, arcledger.rs).
//!
//!   GET /write/<token|place|cancel|take|state|claim|repo|announce|name|post|act|follow|a_...>?net=&who=<Adresse>&args=<json>
//!     -> {what, net, payload (hex, ohne "arcd"), outs: [{address, value | null = kleinste Ausgabe}], to}
//!     claim -> der ganze Topf, seine freien Lose und warum er nicht auszahlt

use arcade_ledger::engine as led;
use arcade_ledger::market::{self as mk, Order};
use arcade_ledger::repos::{self, RepoOp, RepoStore};
use arcade_ledger::address::decode_base58check;
use arcade_ledger::{amount, cards, index, tags};
use arcade_msg::public::Announce;
use arcade_store::KeyBuf;
use serde_json::{json, Value};

use crate::market::{pool, prop, unit, DUST};
use crate::names::{moved, Ask};
use crate::sync::Led;

type R = Result<Value, String>;

const MOST_UNITS: u64 = i64::MAX as u64;
/// Mehr Stuecke fasst eine Nutzlast ohnehin nicht (arcade-msg envelope MAX_PAYLOAD)
const MOST_ITEMS: usize = 100;

pub fn plan(ask: &Ask, op: &str, who: &str, a: &Value) -> R {
    // Feed, Profil, Folgen, Regungen auf ARCADE (feed.rs)
    if let Some(r) = crate::feed::plan(ask, op, who, a) {
        return r;
    }
    match op {
        "token" => token(ask, who, a),
        // der Markt steht nach den Regeln nur auf der Heimat-Kette; eine App gibt nur die Wallet ihrer eigenen Kette aus
        "place" | "cancel" | "take" => {
            if !std::ptr::eq(ask.l, ask.home()) {
                return Err("the token market is on Pepecoin testnet only: an app on another chain can read it, not trade on it".into());
            }
            trade(ask.l, op, who, a)
        }
        "state" => state(ask.l, who, a),
        "claim" => crate::prize::plan(ask, a),
        "announce" => announce(ask.l, who, a),
        "name" => name(ask.l, a),
        "repo" => {
            let l = ask.all.iter().find(|l| l.chain.params.key == "arctest").ok_or("the ARCADE chain isn't running here")?;
            let who = moved(who, ask.l.chain.params, l.chain.params).ok_or("not an address of this chain")?;
            repo(l, &who, a)
        }
        _ => Err("not a write of the ledger".into()),
    }
}

fn answer(l: &Led, what: String, payload: &[u8], outs: Value, to: Value) -> Value {
    json!({"what": what, "net": l.chain.net, "payload": hex::encode(payload), "outs": outs, "to": to})
}

/// Version 0, die Art, dann die Felder (Omni-Form)
fn payload(kind: u16, fields: &[&[u8]]) -> Vec<u8> {
    [&[0, 0][..], &kind.to_be_bytes(), &fields.concat()].concat()
}

fn words(l: &Led, pid: u32, units: u64) -> String {
    if pid == 0 {
        return format!("{} {}", amount::token_plain(true, units), unit(l.chain.params));
    }
    let p = prop(l, pid).unwrap_or(Value::Null);
    format!("{} {}", amount::token_plain(led::divisible(&p), units), p["name"].as_str().unwrap_or("tokens"))
}

fn free(l: &Led, who: &str, pid: u32) -> u64 {
    let have = led::holdings(&l.db, l.c(), who).into_iter().find(|h| h.0 == pid).map_or(0, |h| h.1);
    let leaving: u64 = crate::page::moves(l, who).1.iter().filter(|m| m["kind"] == "token" && m["property_id"] == pid).filter_map(|m| m["units"].as_u64()).sum();
    // was wartende Verkaufs-Auftraege gleich zuruecklegen, ist auch nicht mehr frei
    let offered: u64 = pool(l).orders.iter().filter(|o| o.address == who && o.sale_property == pid).map(|o| o.sale_amount).sum();
    have.saturating_sub(leaving).saturating_sub(offered)
}

/// Eine Nummer als Zahl oder Text
fn number(v: &Value) -> Option<u32> {
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).and_then(|n| u32::try_from(n).ok())
}

fn tradable(l: &Led, pid: u32) -> Result<Value, String> {
    let p = prop(l, pid).ok_or_else(|| format!("no such token {pid}"))?;
    if p["type"] == 5 {
        return Err(format!("token {pid} is non-fungible: its pieces move one by one, not by amount"));
    }
    Ok(p)
}

/// "1.5" in kleinsten Einheiten; ein nicht teilbarer Token hat keine Nachkommastellen
pub fn units_of(text: &str, divisible: bool) -> Result<u64, String> {
    let t = text.trim();
    let places = if divisible { 8 } else { 0 };
    let (whole, frac) = t.split_once('.').unwrap_or((t, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if (whole.is_empty() && frac.is_empty()) || !digits(whole) || !digits(frac) || frac.len() > places || whole.len() > 19 {
        return Err(if divisible { "an amount is like \"1.5\", at most 8 decimals" } else { "this token has no decimals: an amount is a whole number" }.into());
    }
    let n: u128 = format!("{whole}{frac:0<places$}").parse().map_err(|_| "not an amount")?;
    u64::try_from(n).ok().filter(|n| (1..=MOST_UNITS).contains(n)).ok_or_else(|| "an amount above zero is needed".into())
}

// ------------------------------------------------------------------ Token senden

fn token(ask: &Ask, who: &str, a: &Value) -> R {
    let l = ask.l;
    let pid = number(&a["propertyid"]).ok_or("say which token (propertyid)")?;
    let p = tradable(l, pid)?;
    let text = match &a["amount"] { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), _ => return Err("say how much (amount)".into()) };
    let units = units_of(&text, led::divisible(&p))?;
    let to = a["to"].as_str().unwrap_or("");
    let have = free(l, who, pid);
    if have < units {
        return Err(format!("this wallet has {} free, not {}", words(l, pid, have), words(l, pid, units)));
    }
    let mut v = answer(l, words(l, pid, units), &payload(0, &[&pid.to_be_bytes(), &units.to_be_bytes()]), json!([{"address": to, "value": null}]), json!(to));
    v["units"] = json!(units);
    v["propertyid"] = json!(pid);
    Ok(v)
}

// ------------------------------------------------------------------ Markt

/// Art 25: `sa` von `sale` fuer `wa` von `want`
fn order_payload(kind: u16, sale: u32, sa: u64, want: u32, wa: u64) -> Vec<u8> {
    payload(kind, &[&sale.to_be_bytes(), &sa.to_be_bytes(), &want.to_be_bytes(), &wa.to_be_bytes()])
}

fn units(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.trim().parse().ok()).filter(|n| (1..=MOST_UNITS).contains(n))
}

/// {asset: Nummer | "coin", amount: kleinste Einheiten}
fn side(l: &Led, v: &Value) -> Result<(u32, u64), String> {
    let name = match &v["asset"] { Value::Number(n) => Some(n.to_string()), Value::String(s) => Some(s.clone()), _ => None };
    let pid = crate::market::side(l, name.as_deref()).map_err(|_| "a side is {asset: property id or \"coin\", amount: base units}")?;
    if pid != 0 {
        tradable(l, pid)?;
    }
    Ok((pid, units(&v["amount"]).ok_or("an amount is a whole number of base units above zero")?))
}

fn on_book(l: &Led, a: &Value) -> Result<Order, String> {
    let id = a["order"].as_str().unwrap_or("").trim().to_lowercase();
    mk::book_orders(&l.db, l.c()).into_iter().find(|o| o.txid == id).ok_or_else(|| "that order is not on the book (filled, cancelled, or not in a block yet)".into())
}

fn trade(l: &Led, op: &str, who: &str, a: &Value) -> R {
    match op {
        "place" => {
            let ((sale, sa), (want, wa)) = (side(l, &a["give"])?, side(l, &a["get"])?);
            if sale == want {
                return Err("an order gives one asset for another".into());
            }
            if sale != 0 && want != 0 && led::gates(l.chain.params).token_pairs_from.is_none() {
                return Err("this chain's ledger trades tokens for its coin only".into());
            }
            if sale != 0 && free(l, who, sale) < sa {
                return Err(format!("this wallet does not hold {} free", words(l, sale, sa)));
            }
            let said = if sale == 0 { format!("buy {} for {}", words(l, want, wa), words(l, sale, sa)) } else { format!("sell {} for {}", words(l, sale, sa), words(l, want, wa)) };
            Ok(answer(l, format!("an order to {said}, resting on the book until it is taken or cancelled"), &order_payload(25, sale, sa, want, wa), json!([]), Value::Null))
        }
        "cancel" => {
            let o = on_book(l, a)?;
            if o.address != who {
                return Err("that order is not this wallet's".into());
            }
            let said = format!("a cancel: take back your order selling {} for {} (and any other of yours at that price on that pair)",
                words(l, o.sale_property, o.sale_amount), words(l, o.want_property, o.want_amount));
            Ok(answer(l, said, &order_payload(26, o.sale_property, o.sale_amount, o.want_property, o.want_amount), json!([]), Value::Null))
        }
        _ => {
            let o = on_book(l, a)?;
            if o.want_property != 0 || o.sale_property == 0 {
                return Err("only an ask, tokens for coins, can be taken".into());
            }
            if o.address == who {
                return Err("that is your own order; cancel it instead of taking it".into());
            }
            tradable(l, o.sale_property)?;
            let n = units(&a["amount"]).ok_or("take an amount above zero, in base units")?;
            let p = pool(l);
            if mk::cancelled(std::slice::from_ref(&o), &p).contains(&o.txid) {
                return Err("its maker is cancelling that order right now; nothing was sent".into());
            }
            let left = o.reserved.saturating_sub(p.taking.get(&o.txid).copied().unwrap_or(0));
            if left == 0 {
                return Err("somebody is buying all of this order right now; wait for its block".into());
            }
            if n > left {
                return Err(format!("that order has {} left to buy; take that much or less", words(l, o.sale_property, left)));
            }
            let need = price(&o, n);
            if need < DUST {
                return Err(format!("that comes to {}, under the {} the network carries to one address; take more", words(l, 0, need), words(l, 0, DUST)));
            }
            let id: [u8; 32] = hex::decode(&o.txid).ok().and_then(|b| b.try_into().ok()).ok_or("bad order id")?;
            Ok(answer(l, format!("a take: buy {} for {} from the order book", words(l, o.sale_property, n), words(l, 0, need)),
                &payload(29, &[&o.sale_property.to_be_bytes(), &n.to_be_bytes(), &id]), json!([{"address": o.address, "value": need}]), json!(o.address)))
        }
    }
}

/// Was `n` Einheiten dieses Angebots kosten: die Rechnung der Regeln, abgerundet
fn price(o: &Order, n: u64) -> u64 {
    (o.want_amount as u128 * n as u128 / o.sale_amount as u128) as u64
}

// ------------------------------------------------------------------ Spielstand je Gegenstand

/// {"f": Familie, "u": [[Stueck, Nummer, Stand], ...]} als Nachricht der Art 11. Nur der Herausgeber, den das Spiel in
/// seiner Karte nennt, schreibt; gelesen wird je Stueck die hoechste Nummer (page.rs state)
fn state(l: &Led, who: &str, a: &Value) -> R {
    let page = l.inscription(a["page"].as_str().unwrap_or("")).ok_or("there is no such page on this chain")?;
    let family = cards::parse(page["json"].as_str().unwrap_or("")).map(|c| c.family).filter(|f| !f.is_empty()).ok_or("this page declares no game, so it keeps no state")?;
    let games = crate::page::state_games(l);
    let (_, decl, name) = games.get(&family).ok_or("this game declares no state in its card")?;
    let publisher = decl["publisher"].as_str().unwrap_or("");
    if publisher != who {
        return Err(format!("only the publisher {name} names writes its state ({})", if publisher.is_empty() { "it names none" } else { publisher }));
    }
    let items = a["items"].as_array().filter(|i| (1..=MOST_ITEMS).contains(&i.len())).ok_or("items is a list of {piece, state}")?;
    let mut updates: Vec<Value> = Vec::new();
    for i in items {
        let id = i["piece"].as_str().or(i["inscription"].as_str()).or(i["id"].as_str()).ok_or("an item is {piece: inscription id, state}")?;
        let piece = l.inscription(id).ok_or_else(|| format!("there is no inscription {id}"))?["txid"].clone();
        if i["state"].is_null() || updates.iter().any(|u| u[0] == piece) {
            return Err("each piece is named once, with its state".into());
        }
        let last = crate::page::state(l, piece.as_str().unwrap_or(""), Some(&family))["seq"].as_u64();
        let seq = i["seq"].as_u64().unwrap_or(last.map_or(1, |s| s + 1));
        if last.is_some_and(|s| seq <= s) {
            return Err(format!("the state of {id} is already at number {}", last.unwrap_or(0)));
        }
        updates.push(json!([piece, seq, i["state"]]));
    }
    let mut p = payload(200, &[arcade_msg::MAGIC, &[arcade_msg::envelope::VERSION, arcade_msg::envelope::GAMESTATE]]);
    p.extend_from_slice(json!({"f": family, "u": updates}).to_string().as_bytes());
    if p.len() > arcade_msg::envelope::MAX_PAYLOAD + 4 {
        return Err("too much state for one transaction: update fewer pieces at once".into());
    }
    let n = updates.len();
    let mut v = answer(l, format!("the state of {n} {} of {name}", if n == 1 { "piece" } else { "pieces" }), &p, json!([]), Value::Null);
    v["updates"] = updates.iter().map(|u| json!({"piece": u[0], "seq": u[1], "state": u[2]})).collect();
    Ok(v)
}

// ------------------------------------------------------------------ Messenger-Schluessel und @namen (Arcade-Ebene der Webseite)

/// Den Messenger-Schluessel veroeffentlichen (arcade-v1 msgsvc.rs announce_with): das schon veroeffentlichte Profil
/// bleibt stehen (Name, Bild, Text, Link, Adressen anderer Ketten), nur der Schluessel wird ersetzt.
fn announce(l: &Led, who: &str, a: &Value) -> R {
    let key: [u8; 32] = a["key"].as_str().and_then(|k| hex::decode(k).ok()).and_then(|k| k.try_into().ok()).ok_or("key: 32 bytes in hex")?;
    let me: [u8; 20] = decode_base58check(who).filter(|(v, _)| *v == l.chain.params.p2pkh_version).and_then(|(_, h)| h.try_into().ok()).ok_or("not an address of this chain")?;
    let e = |x: arcade_store::StoreError| x.to_string();
    let tag = index::tag_of(&l.db, l.c(), who).map_err(e)?;
    let old = index::profile(&l.db, l.c(), who).map_err(e)?;
    if old.as_ref().is_some_and(|p| p["pubkey"] == hex::encode(key) && p["stated"] == true) {
        return Err("this key is already published for your address".into());
    }
    Ok(answer(l, "your messenger key".into(), &payload(200, &[&announcement(key, me, tag, old.as_ref()).encode()]), json!([]), Value::Null))
}

fn announcement(key: [u8; 32], me: [u8; 20], tag: Option<String>, old: Option<&Value>) -> Announce {
    let text = |k: &str| old.and_then(|v| v[k].as_str()).filter(|s| !s.is_empty()).map(String::from);
    let mut n = Announce {
        key,
        hash160: Some(me),
        name: text("name").or(tag.clone()).unwrap_or_default(),
        tag,
        // der Ledger nennt das Bild, wie eine txid gezeigt wird (umgedreht)
        pfp: text("pfp").and_then(|x| hex::decode(x).ok()).and_then(|mut b| { b.reverse(); b.try_into().ok() }),
        bio: text("bio"),
        url: text("url"),
        ..Default::default()
    };
    for x in old.and_then(|v| v["linked"].as_array()).into_iter().flatten() {
        let (Some(net), Some(ad)) = (x["chain"].as_str(), x["address"].as_str()) else { continue };
        let h = match ad.strip_prefix("h160:") {
            Some(h) => hex::decode(h).ok(),
            None => decode_base58check(ad).map(|(_, h)| h),
        };
        let Some(h) = h.and_then(|h| <[u8; 20]>::try_from(h).ok()) else { continue };
        match net {
            "main" | "test" => n.other = Some(h),
            "doge" => n.doge = Some(h),
            _ => n.chains.push((net.to_string(), h)),
        }
    }
    n
}

/// Einen freien @namen nehmen (tags.rs claim_payload). Ein gerade freigegebener geht eine Zeit lang nur mit vorher
/// hinterlegter Zusage (engine.rs tag_reveal): dann lieber nichts senden als eine Gebuehr verlieren.
fn name(l: &Led, a: &Value) -> R {
    let tag = crate::names::norm(a["tag"].as_str().unwrap_or(""));
    let p = tags::claim_payload(&tag);
    match tags::parse(&p) {
        Some(Ok(_)) => {}
        Some(Err(e)) => return Err(format!("@{tag}: {e}")),
        None => return Err("not a name".into()),
    }
    let e = |x: arcade_store::StoreError| x.to_string();
    if index::tag_row(&l.db, l.c(), &tag).map_err(e)?.is_some() {
        return Err("taken".into());
    }
    let key = KeyBuf::new().u16(l.c()).bytes(tag.as_bytes()).done();
    let rel: Option<Value> = l.db.store(l.c()).read(|r| r.get(led::TAG_REL, &key)).map_err(e)?.and_then(|v| serde_json::from_slice(&v).ok());
    if let (Some(rel), Some(x)) = (rel, tags::expiry(l.c())) {
        let end = rel["h"].as_u64().unwrap_or(0) + x.reveal_blocks as u64;
        if u64::from(l.db.height().map_err(e)?.unwrap_or(0)) + 1 < end {
            return Err(format!("@{tag} was just released: it is free for everyone from block {end}"));
        }
    }
    Ok(answer(l, format!("the name @{tag}"), &p, json!([]), Value::Null))
}

// ------------------------------------------------------------------ Repos

/// Der Bestand, an dem die Regel der Kette (repos::apply_at) probeweise laeuft: gelesen wird der Ledger, geschrieben nichts
struct Dry<'a>(&'a Led);

impl Dry<'_> {
    fn row(&self, table: &str, key: Vec<u8>) -> Result<Option<Value>, String> {
        let v = self.0.db.store(0).read(|r| r.get(table, &key)).map_err(|e| e.to_string())?;
        Ok(v.map(|v| serde_json::from_slice(&v).unwrap_or(Value::Null)))
    }
    fn key(&self, name: &str) -> KeyBuf {
        KeyBuf::new().u16(self.0.c()).bytes(name.as_bytes())
    }
}

fn id32(v: &Value) -> Option<[u8; 32]> {
    hex::decode(v.as_str()?).ok()?.try_into().ok()
}

impl RepoStore for Dry<'_> {
    type E = String;
    fn repo(&self, name: &str) -> Result<Option<repos::Repo>, String> {
        let Some(r) = self.row(led::REPO, self.key(name).done())? else { return Ok(None) };
        Ok(Some(repos::Repo { manifest: id32(&r["m"]).ok_or("a repository row this arcade cannot read")?, fork: r["fork"].as_str().map(String::from), pushes: r["n"].as_u64().unwrap_or(0) }))
    }
    fn set_repo(&mut self, _: &str, _: &repos::Repo, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn is_maintainer(&self, name: &str, tag: &str) -> Result<bool, String> {
        let key = self.key(name).u8(0).bytes(tag.as_bytes()).done();
        Ok(self.0.db.store(0).read(|r| r.get(led::REPO_MAINT, &key)).map_err(|e| e.to_string())?.is_some())
    }
    fn set_maintainer(&mut self, _: &str, _: &str, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn next_number(&mut self, _: &str) -> Result<u32, String> {
        Ok(1)
    }
    fn item(&self, name: &str, number: u32) -> Result<Option<repos::Item>, String> {
        let key = [self.key(name).u8(0).done(), number.to_be_bytes().to_vec()].concat();
        let Some(i) = self.row(led::REPO_ITEM, key)? else { return Ok(None) };
        Ok(Some(repos::Item { kind: i["k"].as_u64().unwrap_or(0) as u8, by: i["by"].as_str().unwrap_or("").into(), state: i["s"].as_u64().unwrap_or(0) as u8, body: id32(&i["b"]).unwrap_or_default() }))
    }
    fn set_item(&mut self, _: &str, _: u32, _: &repos::Item) -> Result<(), String> {
        Ok(())
    }
    fn event(&mut self, _: &str, _: u32, _: &str, _: &str, _: u8, _: &[u8; 32]) -> Result<(), String> {
        Ok(())
    }
}

/// `a`: {op, repo, ...}; Blobs (Manifest, Text) nennt der Admin mit ihrer Kennung. Ohne sie nur Worte und Pruefung.
fn repo(l: &Led, who: &str, a: &Value) -> R {
    let tag = index::tag_of(&l.db, l.c(), who).ok().flatten().ok_or("this wallet has no @tag on the ARCADE chain yet: claim one first")?;
    let s = |k: &str| a[k].as_str().unwrap_or("");
    let full = |n: &str, mine: bool| repos::full_name(n, mine.then_some(tag.as_str())).map_err(|e| format!("{n}: {e}"));
    let mut dry = Dry(l);
    let blob = id32(&a["blob"]).unwrap_or([0; 32]);
    let title = |t: &str| t.chars().filter(|c| !c.is_control()).take(80).collect::<String>();
    let num = || number(&a["number"]).ok_or("number required");
    let op = s("op");
    let (name, what, p) = match op {
        "push" => {
            let f = full(s("repo"), true)?;
            let (branch, msg) = (title(s("branch")), title(s("message")));
            let kb = a["bytes"].as_u64().unwrap_or(0).div_ceil(1000);
            if let Some(n) = number(&a["merge"]) {
                (f.clone(), format!("merge pull request #{n} into @{f} ({kb} new KB)"), repos::state_payload(&f, n, repos::STATE_MERGED, &blob))
            } else {
                // base "" oder null: ein neues Repo; ohne Angabe das, worauf es jetzt steht
                let now = dry.repo(&f)?.map_or(repos::NO_BASE, |r| r.manifest);
                let base = match a["base"].as_str().map(str::trim) {
                    None => now,
                    Some("") => repos::NO_BASE,
                    Some(_) => id32(&json!(s("base").trim().to_lowercase())).ok_or("base is a manifest blob id (64 hex), or \"\" for a new repository")?,
                };
                let force = a["force"] == true;
                let what = format!("{}push {}{} to @{f} ({kb} new KB)", if force { "force-" } else { "" }, if msg.is_empty() { "a commit".into() } else { format!("“{msg}”") },
                    if branch.is_empty() { String::new() } else { format!(" on {branch}") });
                let mut v = (f.clone(), what, repos::push_onto_payload(&f, &blob, &base, force));
                if !repos::base_checked(l.c(), l.db.height().map_err(|e| e.to_string())?.unwrap_or(0) as u64 + 1) {
                    v.2 = repos::push_payload(&f, &blob);
                }
                v
            }
        }
        "fork" => {
            let src = full(s("from"), false)?;
            let f = full(if s("name").is_empty() { src.split('/').nth(1).unwrap_or("") } else { s("name") }, true)?;
            (f.clone(), format!("fork @{src} as @{f}"), repos::fork_payload(&f, &src))
        }
        "maintainer" => {
            let (f, t) = (full(s("repo"), true)?, crate::names::norm(s("tag")));
            if t.is_empty() || t.len() > 40 {
                return Err("say which @tag".into());
            }
            let add = a["add"].as_bool().unwrap_or(true);
            (f.clone(), format!("{} @{t} {} the maintainers of @{f}", if add { "add" } else { "remove" }, if add { "to" } else { "from" }), repos::maintainer_payload(&f, add, &t))
        }
        "item_open" => {
            let f = full(s("repo"), false)?;
            let pull = matches!(s("kind"), "pull" | "pr" | "pull_request");
            if s("title").trim().is_empty() {
                return Err("a title is needed".into());
            }
            (f.clone(), format!("open {} “{}” on @{f}", if pull { "a pull request" } else { "an issue" }, title(s("title"))),
                repos::open_payload(&f, if pull { repos::KIND_PULL } else { repos::KIND_ISSUE }, &blob))
        }
        "item_comment" => {
            let (f, n) = (full(s("repo"), false)?, num()?);
            let (verdict, said) = match s("review") {
                "" | "comment" => (0, format!("comment on #{n} of @{f}")),
                "approve" => (1, format!("approve #{n} on @{f}")),
                "changes" => (2, format!("ask for changes on #{n} of @{f}")),
                r => return Err(format!("review is approve or changes, not {}", title(r))),
            };
            (f.clone(), said, repos::comment_payload(&f, n, verdict, &blob))
        }
        "item_state" => {
            let (f, n) = (full(s("repo"), false)?, num()?);
            let (st, verb) = match s("state") {
                "open" => (repos::STATE_OPEN, "reopen"),
                "closed" => (repos::STATE_CLOSED, "close"),
                "merged" => (repos::STATE_MERGED, "merge"),
                _ => return Err("state is open, closed or merged".into()),
            };
            let m = if s("manifest").is_empty() { None } else { Some(id32(&a["manifest"]).ok_or("manifest is 64 hex")?) };
            if st == repos::STATE_MERGED && m.is_none() {
                return Err("a merge names the manifest the repository moves to".into());
            }
            (f.clone(), format!("{verb} #{n} on @{f}"), repos::state_payload(&f, n, st, &m.unwrap_or([0; 32])))
        }
        _ => return Err(format!("no repository op called {}", title(op))),
    };
    // dieselbe Regel, die der Block spaeter anwendet: was sie ablehnt, wird nicht erst bezahlt
    let v4 = repos::base_checked(l.c(), l.db.height().map_err(|e| e.to_string())?.unwrap_or(0) as u64 + 1);
    let parsed: RepoOp = repos::parse(&p).ok_or("not a repository record")??;
    repos::apply_at(&mut dry, &parsed, Some(&tag), v4)?.map_err(|e| format!("@{name}: {e}"))?;
    let mut v = answer(l, what, &p, json!([]), json!(format!("@{name}")));
    v["repo"] = json!(name);
    v["tag"] = json!(tag);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Werte aus arcade-v1 (arcaded/tests/data/market_payloads.json), von der urspruenglichen Arcade
    #[test]
    fn market_payloads_are_the_originals() {
        let v: Value = serde_json::from_str(include_str!("testdata/market_payloads.json")).unwrap();
        for c in v.as_array().unwrap() {
            let (f, kind) = (&c["f"], c["type"].as_u64().unwrap() as u16);
            let n = |i: usize| f[i].as_u64().unwrap();
            let p = if kind == 29 { payload(29, &[&(n(0) as u32).to_be_bytes(), &n(1).to_be_bytes(), &id32(&f[2]).unwrap()]) } else { order_payload(kind, n(0) as u32, n(1), n(2) as u32, n(3)) };
            assert_eq!(hex::encode(p), c["hex"].as_str().unwrap());
        }
    }

    #[test]
    fn a_new_key_keeps_the_published_profile() {
        let pic = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
        let old = json!({"name": "Al", "pfp": pic, "bio": "hi", "url": "https://x.y", "linked": [{"chain": "doge", "address": arcade_ledger::address::base58check(30, &[3; 20])}, {"chain": "zzz", "address": format!("h160:{}", "04".repeat(20))}]});
        let p = payload(200, &[&announcement([9; 32], [7; 20], Some("alice".into()), Some(&old)).encode()]);
        let a = index::parse_announcement(&p).unwrap();
        assert_eq!((a.pubkey, a.stated_h160, a.name.as_deref(), a.tag.as_deref()), ([9; 32], Some([7; 20]), Some("Al"), Some("alice")));
        assert_eq!((a.pfp.as_deref(), a.bio.as_deref(), a.url.as_deref(), a.doge_h160), (Some(pic), Some("hi"), Some("https://x.y"), Some([3; 20])));
        assert_eq!(a.chains, vec![("zzz".to_string(), [4; 20])]);
        // ohne Profil und ohne @namen
        let a = index::parse_announcement(&payload(200, &[&announcement([9; 32], [7; 20], None, None).encode()])).unwrap();
        assert_eq!((a.stated_h160, a.tag), (Some([7; 20]), None));
    }

    #[test]
    fn amounts_follow_the_token() {
        assert_eq!(units_of("1.5", true), Ok(150_000_000));
        assert_eq!(units_of(".00000001", true), Ok(1));
        assert_eq!(units_of("25", false), Ok(25));
        for (t, d) in [("1.5", false), ("1.123456789", true), ("0", true), ("", true), (".", true), ("-1", true), ("1e3", false), ("99999999999999999999", false), ("9223372036854775808", false), ("+1", false)] {
            assert!(units_of(t, d).is_err(), "{t} {d}");
        }
    }

    #[test]
    fn a_take_pays_what_the_rule_checks() {
        let o = Order { txid: String::new(), block_height: 0, position: 0, address: String::new(), sale_property: 7, sale_amount: 3, want_property: 0, want_amount: 10, reserved: 3, pending: false };
        assert_eq!((price(&o, 1), price(&o, 2), price(&o, 3)), (3, 6, 10));
        let big = Order { sale_amount: MOST_UNITS, want_amount: MOST_UNITS, ..o };
        assert_eq!(price(&big, MOST_UNITS), MOST_UNITS);
    }
}
