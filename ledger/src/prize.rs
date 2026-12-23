//! Gewinn-Toepfe auf der Kette (arcade-v1 arcaded prizesvc.rs) und die Ergebnisse, die ein Schiedsrichter unterschrieben
//! hat (refereesvc.rs): nur lesen, in deren Form.
//!
//! Ein Topf ist eine Inschrift vom Typ application/vnd.arcade.prizepool. Los n steht auf fund:first+2n (das Stueck) und
//! fund:first+2n+1 (eine Muenze); es ist frei, solange das Stueck unverbraucht ist.

use std::collections::HashMap;

use arcade_chain::tx::OutPoint;
use arcade_chain::Hash256;
use arcade_ledger::{address, amount, engine};
use serde_json::{json, Value};

use crate::names::Ask;
use crate::q::Q;
use crate::sync::Led;

const POOL_TYPE: &str = "application/vnd.arcade.prizepool";
/// Mehr Lose als eine Funding-Transaktion je haben kann: ein Topf, der mehr nennt, ist keiner
const MOST_LOTS: i64 = 10_000;

/// OP_IF <Topf> CHECKSIGVERIFY <Schiedsrichter> CHECKSIG OP_ELSE <Ersteller> CHECKSIG OP_ENDIF
fn redeem_script(pool: &[u8], referee: &[u8], creator: &[u8]) -> Option<Vec<u8>> {
    if [pool, referee, creator].iter().any(|k| k.len() != 33 || !(k[0] == 2 || k[0] == 3)) {
        return None;
    }
    Some([&[0x63, 33], pool, &[0xad, 33], referee, &[0xac, 0x67, 33], creator, &[0xac, 0x68]].concat())
}

fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

fn there(v: &Value) -> bool {
    !v.is_null()
}

/// Ein Topf aus seiner Inschrift; None: keiner
fn pool_of(l: &Led, r: &Value, said: &Value) -> Option<Value> {
    let p = said.get("prizepool").filter(|p| p.is_object())?;
    let creator = r["creator"].as_str()?;
    if !r["content_type"].as_str().unwrap_or("").starts_with(POOL_TYPE) || p["creator"].as_str() != Some(creator) {
        return None;
    }
    let kind = if p["kind"] == "nft" { "nft" } else { "token" };
    let pieces: Vec<String> = p["pieces"].as_array().map(|a| a.iter().map(|x| x.as_str().map(str::to_lowercase).unwrap_or_else(|| x.to_string())).collect()).unwrap_or_default();
    let count = int(&p["count"]).filter(|n| (0..=MOST_LOTS).contains(n))?;
    if kind == "nft" && pieces.len() as i64 != count {
        return None;
    }
    let referee = &p["referee"];
    let mut out = json!({
        "txid": r["txid"], "number": r["number"], "creator": creator, "kind": kind, "pieces": pieces,
        "first": if there(&p["first"]) { int(&p["first"])? } else { 1 },
        "once": p["once"].as_bool().unwrap_or(false),
        "name": said["name"].as_str().unwrap_or("").chars().take(60).collect::<String>(),
        "pool": p["pool"].as_str()?, "pubkey": p["pubkey"].as_str()?, "index": int(&p["index"])?,
        "property_id": int(&p["property_id"]).unwrap_or(0), "lot": int(&p["lot"]).unwrap_or(0),
        "count": count, "price": int(&p["price"])?, "each": int(&p["each"])?,
        "fund": p["fund"].as_str()?.to_lowercase(), "game": p["game"].as_str().unwrap_or("").to_lowercase(),
        "height": r["block_height"], "referee": Value::Null,
        "fee": if p["fee"] == "pool" && there(referee) { "pool" } else { "" },
    });
    out["claim_hash"] = json!(p["claim_hash"].as_str()?.to_lowercase());
    if there(referee) {
        // die Adresse muss die sein, die diese drei Schluessel ergeben, der dritte der des Erstellers
        let key = |v: &Value| v.as_str().and_then(|s| hex::decode(s).ok());
        let creator_pub = key(&p["creator_pubkey"])?;
        let (_, h) = address::decode_base58check(creator)?;
        if address::hash160(&creator_pub)[..] != h[..] {
            return None;
        }
        let redeem = redeem_script(&key(&p["pubkey"])?, &key(&referee["pubkey"])?, &creator_pub)?;
        if address::address_of(&address::p2sh_script(&address::hash160(&redeem)), l.chain.params)? != p["pool"].as_str()? {
            return None;
        }
        out["redeem"] = json!(hex::encode(&redeem));
        out["referee_pubkey"] = json!(referee["pubkey"].as_str()?.to_lowercase());
        let hours = referee["seed_hours"].as_f64().filter(|h| *h > 0.0).map(|h| h.min(720.0)).unwrap_or(2.0);
        let object = |v: &Value, d: Value| if v.is_object() { v.clone() } else { d };
        out["referee"] = json!({
            "node": referee["node"].as_str().unwrap_or(""), "judge": referee["judge"].as_str()?.to_lowercase(),
            "require": object(&referee["require"], json!({"won": true})),
            "params": if referee["params"].is_null() { json!({}) } else { referee["params"].clone() },
            "seed_hours": (hours * 3600.0).floor() / 3600.0, "facts": object(&referee["facts"], json!({})), "session": referee["session"] == true});
    }
    Some(out)
}

/// Alle Toepfe der Kette, aelteste zuerst; `deleted`: ihr Ersteller hat sie spaeter geschlossen
fn pools(l: &Led) -> Vec<Value> {
    let (mut gone, mut out) = (Vec::new(), Vec::new());
    for r in l.inscriptions().iter().rev() {
        let raw = r["json"].as_str().unwrap_or("");
        if !raw.contains("\"prizepool") {
            continue;
        }
        let Ok(said) = serde_json::from_str::<Value>(raw) else { continue };
        if let Some(g) = said.get("prizepool_delete").filter(|g| !g.is_null() && **g != false) {
            gone.push((r["creator"].clone(), g["pool"].as_str().or(g.as_str()).unwrap_or("").to_lowercase()));
        } else if let Some(p) = pool_of(l, r, &said) {
            out.push(p);
        }
    }
    for p in &mut out {
        p["deleted"] = json!(gone.iter().any(|(c, t)| p["creator"] == *c && p["txid"] == t.as_str()));
    }
    out
}

/// Die Lose eines Topfs und wo ihre Stuecke stehen
fn places(p: &Value) -> Vec<(i64, OutPoint)> {
    let (Some(fund), Some(first)) = (p["fund"].as_str().and_then(|f| Hash256::from_hex(f).ok()), p["first"].as_i64()) else { return vec![] };
    (0..p["count"].as_i64().unwrap_or(0)).filter_map(|n| Some((n, OutPoint { txid: fund, vout: u32::try_from(first.checked_add(2 * n)?).ok()? }))).collect()
}

/// Je Los-Ausgabe: (unverbraucht, wird gerade ausgegeben)
type Coins = HashMap<OutPoint, (bool, bool)>;

/// Fuer alle diese Toepfe in einem Zug (eine Seite kann Dutzende haben)
fn coins(l: &Led, ps: &[&Value]) -> Result<Coins, String> {
    let outs: Vec<OutPoint> = ps.iter().flat_map(|p| places(p)).map(|x| x.1).collect();
    Ok(outs.iter().copied().zip(l.coins(&outs)?).collect())
}

/// (freie Lose, Lose, die gerade abgeholt werden)
fn lots(l: &Led, p: &Value, coins: &Coins) -> (Vec<i64>, u64) {
    let (mut free, mut waiting) = (Vec::new(), 0);
    for (n, o) in &places(p) {
        let (there, spent) = coins.get(o).copied().unwrap_or((false, false));
        if there && spent {
            waiting += 1;
        } else if there && (p["kind"] != "nft" || l.inscription(p["pieces"][*n as usize].as_str().unwrap_or("")).is_some_and(|i| i["owner"] == p["pool"])) {
            free.push(*n);
        }
    }
    (free, waiting)
}

/// Warum ein Topf gerade nichts auszahlt, oder ""
fn refusal(l: &Led, p: &Value, page: &str) -> &'static str {
    let game = p["game"].as_str().unwrap_or("");
    if p["deleted"] == true {
        "that prize pool was deleted by its creator"
    } else if !game.is_empty() && l.inscription(game).is_none_or(|i| i["owner"] != p["creator"]) {
        "this prize pays out only while its creator holds the page it belongs to"
    } else if !page.is_empty() && !game.is_empty() && page != game {
        "this prize belongs to another page"
    } else {
        ""
    }
}

fn what(l: &Led, p: &Value) -> String {
    if p["kind"] == "nft" {
        let named = l.collection_items().iter().find(|i| i["txid"] == p["pieces"][0]).and_then(|i| i["collection"].as_str().map(|n| format!("a piece of {n}")));
        return named.unwrap_or_else(|| "a piece".into());
    }
    let (pid, lot) = (p["property_id"].as_u64().unwrap_or(0) as u32, p["lot"].as_u64().unwrap_or(0));
    match crate::market::prop(l, pid) {
        Some(t) => format!("{} {}", amount::token_plain(engine::divisible(&t), lot), t["name"].as_str().unwrap_or("")),
        None => format!("{lot} of token #{pid}"),
    }
}

/// Ein Topf, wie eine Seite ihn sieht: seine Bedingungen und was noch da ist
fn card(l: &Led, p: &Value, page: &str, coins: &Coins) -> Value {
    let why = refusal(l, p, page);
    let (free, waiting) = lots(l, p, coins);
    let free = if why.is_empty() { free } else { vec![] };
    let mut c: serde_json::Map<String, Value> = ["txid", "number", "creator", "kind", "pool", "index", "property_id", "lot", "count", "price", "game", "deleted", "once", "name", "fee", "referee"]
        .iter().map(|k| (k.to_string(), p[*k].clone())).collect();
    for (k, v) in [("pool_id", p["txid"].clone()), ("total", p["count"].clone()), ("what", json!(what(l, p))), ("waiting", json!(waiting)),
        ("lots_left", json!(free.len())), ("open", json!(!free.is_empty())), ("free", json!(free)), ("why", json!(why))] {
        c.insert(k.into(), v);
    }
    Value::Object(c)
}

/// /r/prizepool/<Topf>, /r/claimpools/<Seite> (alle ihrer Toepfe), /r/claimpool/<Seite> (der neueste mit Token)
pub fn route(l: &Led, name: &str, key: &str) -> Result<(u16, Value), String> {
    let none = |e: &str| Ok((404, json!({"error": e})));
    let row = l.inscription(key);
    let Some(id) = row.as_ref().and_then(|i| i["txid"].as_str()) else {
        return none(if name == "prizepool" { "no such prize pool" } else { "no such inscription" });
    };
    if name == "prizepool" {
        return match pools(l).iter().find(|p| p["txid"] == id) {
            Some(p) => Ok((200, card(l, p, "", &coins(l, &[p])?))),
            None => none("no such prize pool"),
        };
    }
    let mut ps = pools(l);
    ps.retain(|p| p["game"] == id && p["deleted"] != true);
    ps.sort_by_key(|p| std::cmp::Reverse(p["height"].as_u64()));
    if name == "claimpools" {
        let coins = coins(l, &ps.iter().collect::<Vec<_>>())?;
        return Ok((200, json!({"inscription": id, "pools": ps.iter().map(|p| card(l, p, id, &coins)).collect::<Vec<_>>()})));
    }
    let Some(p) = ps.iter().find(|p| p["kind"] == "token") else {
        return Ok((200, json!({"inscription": id, "open": false, "listing": Value::Null, "lots_left": 0, "what": "", "price": 0})));
    };
    let (c, r) = (card(l, p, id, &coins(l, &[p])?), &p["referee"]);
    Ok((200, json!({"inscription": id, "kind": "chain", "pool": p["txid"], "open": c["open"], "listing": Value::Null,
        "lots_left": c["lots_left"], "free": c["free"], "what": c["what"], "price": p["price"], "fee": p["fee"],
        "referee": if r.is_null() { Value::Null } else { json!({"node": r["node"], "judge": r["judge"], "require": r["require"]}) }})))
}

/// Der Topf, aus dem eine Seite auszahlt, mit allem, was das Abholen eines Loses braucht: `pool`, sonst ihr neuester mit
/// Token; `game` true: einer ihrer Toepfe mit Schiedsrichter. Gebaut und geprueft wird das Los im Admin (claim.rs).
pub fn plan(ask: &Ask, a: &Value) -> Result<Value, String> {
    let l = ask.l;
    let page = l.inscription(a["page"].as_str().unwrap_or("")).and_then(|i| i["txid"].as_str().map(String::from)).ok_or("there is no such page on this chain")?;
    let mut ps = pools(l);
    let p = match a["pool"].as_str().filter(|k| !k.is_empty()) {
        Some(k) => {
            let id = l.inscription(k).map(|i| i["txid"].clone()).ok_or("there is no such prize pool on this chain")?;
            ps.into_iter().find(|p| p["txid"] == id).ok_or("there is no such prize pool on this chain")?
        }
        None => {
            let game = a["game"] == true;
            ps.retain(|p| p["game"] == page.as_str() && p["deleted"] != true && if game { !p["referee"].is_null() } else { p["kind"] == "token" });
            ps.sort_by_key(|p| std::cmp::Reverse(p["height"].as_u64()));
            ps.into_iter().next().ok_or(if game { "this game has no refereed pool" } else { "this page has nothing left to pay out" })?
        }
    };
    let (free, waiting) = lots(l, &p, &coins(l, &[&p])?);
    let mut out = p.clone();
    for (k, v) in [("net", json!(l.chain.net)), ("page", json!(page)), ("free", json!(free)), ("waiting", json!(waiting)), ("why", json!(refusal(l, &p, &page))), ("what", json!(what(l, &p))),
        ("creator_tag", json!(p["creator"].as_str().and_then(|c| ask.tag_of(c))))] {
        out[k] = v;
    }
    Ok(out)
}

// ------------------------------------------------------------------ Schiedsrichter

/// JSON, wie der Schiedsrichter es unterschreibt: Schluessel sortiert, ohne Leerzeichen, alles ausser ASCII als \uXXXX
/// (arcade-v1 arcade-mesh canon.rs)
fn canonical(v: &Value) -> String {
    match v {
        Value::Array(a) => format!("[{}]", a.iter().map(canonical).collect::<Vec<_>>().join(",")),
        Value::Object(m) => {
            let mut keys: Vec<&String> = m.keys().collect();
            keys.sort();
            format!("{{{}}}", keys.iter().map(|k| format!("{}:{}", text(k), canonical(&m[*k]))).collect::<Vec<_>>().join(","))
        }
        Value::String(s) => text(s),
        o => o.to_string(),
    }
}

fn text(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ' '..='~' => out.push(ch),
            c => c.encode_utf16(&mut [0u16; 2]).iter().for_each(|u| out.push_str(&format!("\\u{u:04x}"))),
        }
    }
    out.push('"');
    out
}

fn attestation_message(referee: &str, judge: &str, result: &Value, address: &str, content: &str) -> String {
    canonical(&json!({"v": 1, "referee": referee.to_lowercase(), "judge": judge.to_lowercase(), "result": result, "address": address, "content": content.to_lowercase()}))
}

/// Unterschrift des Schiedsrichters ueber genau diesen Inhalt fuer genau diese Adresse?
fn attested(att: &Value, content: &str, address: &str) -> bool {
    use secp256k1::{ecdsa::Signature, Message, PublicKey, SECP256K1};
    use sha2::{Digest, Sha256};
    let s = |k: &str| att[k].as_str();
    let (Some(referee), Some(judge), Some(a), Some(c), Some(sig)) = (s("referee"), s("judge"), s("address"), s("content"), s("sig")) else { return false };
    if !c.eq_ignore_ascii_case(content) || a != address || att.get("result").is_none() {
        return false;
    }
    let digest: [u8; 32] = Sha256::digest(attestation_message(referee, judge, &att["result"], a, c)).into();
    let (Ok(pk), Ok(der)) = (hex::decode(referee), hex::decode(sig)) else { return false };
    let (Ok(pk), Ok(mut sig)) = (PublicKey::from_slice(&pk), Signature::from_der(&der)) else { return false };
    sig.normalize_s();
    SECP256K1.verify_ecdsa(&Message::from_digest(digest), &sig, &pk).is_ok()
}

/// GET /r/verified/<Richter>?referee=&after=&limit=: Inschriften mit einem gueltig unterschriebenen Ergebnis, neueste zuerst
pub fn verified(ask: &Ask, judge: &str, q: &Q) -> (u16, Value) {
    let l = ask.l;
    let no = |code: u16, e: String| (code, json!({"error": e}));
    let Some(row) = l.inscription(judge) else { return no(404, "there is no such judge".into()) };
    if !row["content_type"].as_str().unwrap_or("").contains("javascript") {
        return no(404, format!("#{} is not JavaScript, so it cannot judge", row["number"]));
    }
    let judge = row["txid"].as_str().unwrap_or("").to_lowercase();
    let Some(trusted) = q.given("referee").map(str::to_lowercase) else {
        return no(400, "name the referee to trust (?referee=<its key>): this arcade is no referee, and its operator has named none".into());
    };
    let after = q.get("after").and_then(|a| a.parse::<i64>().ok()).unwrap_or(-1);
    let limit = q.num("limit", 50).clamp(1, 200) as usize;
    let mut tags: HashMap<String, Option<String>> = HashMap::new();
    let out: Vec<Value> = l.inscriptions().iter().filter(|r| after < 0 || r["number"].as_i64().is_some_and(|n| n < after)).filter_map(|r| {
        let raw = r["json"].as_str().filter(|j| j.contains("\"attested\""))?;
        let mut said: Value = serde_json::from_str(raw).ok()?;
        let att = said.as_object_mut()?.remove("attested")?;
        let creator = r["creator"].as_str()?;
        let is = |k: &str, w: &str| att[k].as_str().is_some_and(|v| v.eq_ignore_ascii_case(w));
        if !is("judge", &judge) || !is("referee", &trusted) || !attested(&att, r["sha256"].as_str()?, creator) {
            return None;
        }
        let tag = tags.entry(creator.to_string()).or_insert_with(|| ask.tag_of(creator)).clone();
        Some(json!({"id": r["txid"], "number": r["number"], "creator": creator, "creatortag": tag, "block": r["block_height"], "result": att["result"], "json": said}))
    }).take(limit).collect();
    let next = out.last().map(|r| r["number"].clone());
    (200, json!({"judge": judge, "referee": trusted, "results": out, "next": next}))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Faelle aus arcade-v1 (crates/arcaded/tests/data/attestations.json), vom urspruenglichen Schiedsrichter unterschrieben
    #[test]
    fn results_signed_by_the_original_referee_check_here() {
        let v: Value = serde_json::from_str(include_str!("testdata/attestations.json")).unwrap();
        assert!(!v["cases"].as_array().unwrap().is_empty());
        for c in v["cases"].as_array().unwrap() {
            let att = &c["att"];
            let s = |k: &str| c[k].as_str().unwrap();
            assert_eq!(attestation_message(att["referee"].as_str().unwrap(), att["judge"].as_str().unwrap(), &att["result"], s("address"), s("content")), s("message"));
            assert!(attested(att, s("content"), s("address")));
            assert!(!attested(att, s("content"), "nOther") && !attested(att, &"00".repeat(32), s("address")));
            let mut bad = att.clone();
            bad["result"] = json!("something else");
            assert!(!attested(&bad, s("content"), s("address")));
        }
    }

    #[test]
    fn a_refereed_pool_needs_three_real_keys() {
        let k = |b: u8| [&[2u8][..], &[b; 32]].concat();
        assert_eq!(redeem_script(&k(1), &k(2), &k(3)).unwrap().len(), 3 * 33 + 9);
        assert!(redeem_script(&k(1), &k(2), &[4; 33]).is_none() && redeem_script(&[], &k(2), &k(3)).is_none());
    }
}
