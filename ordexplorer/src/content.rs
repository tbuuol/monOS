//! Der Inhalt der Inschriften, so wie er auf der Kette steht, und was eingeschriebene Seiten unter /r/... fragen (ord's
//! "recursive endpoints", server/r.rs). Nichts davon ist je Teil unserer Seite: jede Antwort traegt eine Sandbox ohne
//! eigene Herkunft (kein Zugriff auf die Arcade, ihre Cookies oder ihren Speicher) und darf nur Inschriften dieser Box
//! nachladen, nichts von aussen.
//!
//!   /on/<kette>/content/<id>     der Inhalt (Delegate aufgeloest), wie ord /content/<id>
//!   /on/<kette>/r/...            wie ord /r/..., dazu /blockheight, /blockhash, /blocktime
//!   /on/<kette>/frame.js         steht vorn in jeder HTML-Inschrift: lenkt ihre Abfragen auf die richtige Kette
//!   /any/content/<id>            Kette unbekannt (eine Inschrift laedt "/content/<id>"): Kennungen gibt es nur einmal

use std::io::Read;

use serde_json::{json, Value};

use crate::http::{Reply, Request};
use crate::list::{Kind, List};
use crate::node::NodeErr;

/// Auch entpackt nie mehr als das
const MAX_BODY: usize = 24 << 20;
/// Zeigt eine Inschrift auf eine andere, bleibt das fuer immer so (ord: 14 Tage)
const LONG: &str = "public, max-age=1209600, immutable";
const FRAME: &str = include_str!("frame.js");

/// Eine Id: 64 Hex, i, Nummer
pub fn is_id(s: &str) -> bool {
    s.split_once('i').is_some_and(|(t, n)| t.len() == 64 && t.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) && (1..=9).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Fuer jede Antwort hier. Die Sandbox selbst (Content-Security-Policy) setzt Caddy, Baustein (ordcontent) im Caddyfile:
/// dort steht schon die Regel der Seite, eine zweite von hier kaeme nur dazu.
fn for_the_sandbox(mut r: Reply) -> Reply {
    // die Sandbox hat keine Herkunft: ohne das laedt sie weder Module noch Daten. Es ist alles oeffentlich
    r.headers.push(("Access-Control-Allow-Origin", "*".into()));
    r.headers.push(("Cross-Origin-Resource-Policy", "cross-origin".into()));
    r.headers.push(("Referrer-Policy", "no-referrer".into()));
    r
}

fn text(code: u16, m: &str) -> Reply {
    Reply::new(code, "text/plain;charset=utf-8", m.as_bytes().to_vec())
}

fn failed((code, m): NodeErr) -> Reply {
    match code {
        0 | -28 => text(503, "the node does not answer right now"),
        _ => text(404, &m),
    }
}

fn js(v: Value) -> Reply {
    Reply::new(200, "application/json", v.to_string().into_bytes())
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let d = |c: u8| (c as char).to_digit(16).map(|x| x as u8);
    s.as_bytes().chunks(2).map(|p| Some(d(p[0])? << 4 | d(p[1])?)).collect()
}

pub struct Content {
    pub ctype: String,
    pub encoding: Option<String>,
    pub body: Vec<u8>,
}

impl Content {
    pub fn load(l: &List, id: &str) -> Result<Content, NodeErr> {
        let mut v = l.node.one("ord_content", json!([id]))?;
        // die Hex-Zeichen gleich wieder hergeben: bis zu 8 MB
        let hex = match v["body"].take() {
            Value::String(s) => s,
            _ => return Err((-5, "no content".into())),
        };
        Ok(Content { ctype: v["content_type"].as_str().unwrap_or("application/octet-stream").to_string(), encoding: v["content_encoding"].as_str().map(String::from),
            body: unhex(&hex).ok_or((-1, "content unreadable".to_string()))? })
    }

    /// Entpackt, wenn noetig; None = geht nicht
    pub fn plain(self) -> Option<Vec<u8>> {
        match self.encoding.as_deref() {
            None | Some("" | "identity") => Some(self.body),
            Some("br") => {
                let mut out = Vec::new();
                brotli_decompressor::Decompressor::new(&self.body[..], 4096).take(MAX_BODY as u64 + 1).read_to_end(&mut out).ok()?;
                (out.len() <= MAX_BODY).then_some(out)
            }
            _ => None,
        }
    }
}

/// Der Verweis auf frame.js kommt gleich hinter den Doctype (davor waere es der alte Darstellungsmodus)
fn with_frame(html: Vec<u8>, net: &str) -> Vec<u8> {
    let start = html.iter().position(|c| !c.is_ascii_whitespace() && !matches!(c, 0xef | 0xbb | 0xbf)).unwrap_or(0);
    let head = &html[start..];
    let at = if head.len() >= 9 && head[..9].eq_ignore_ascii_case(b"<!doctype") { head.iter().position(|c| *c == b'>').map_or(0, |p| start + p + 1) } else { 0 };
    let tag = format!("<script src=/ord-explorer/on/{net}/frame.js></script>");
    [&html[..at], tag.as_bytes(), &html[at..]].concat()
}

/// "bytes=a-b" (eine einzige Spanne); Safari spielt Video und Ton nur damit ab
fn range(h: &str, len: usize) -> Option<(usize, usize)> {
    let (a, b) = h.strip_prefix("bytes=")?.split_once('-')?;
    let (a, b) = match (a.trim(), b.trim()) {
        ("", n) => (len.checked_sub(n.parse::<usize>().ok()?.min(len))?, len.checked_sub(1)?),
        (a, "") => (a.parse().ok()?, len.checked_sub(1)?),
        (a, b) => (a.parse().ok()?, b.parse::<usize>().ok()?.min(len.checked_sub(1)?)),
    };
    (a <= b && a < len).then_some((a, b))
}

fn content(l: &List, id: &str, q: &Request) -> Reply {
    if !is_id(id) {
        return text(400, "not an inscription id");
    }
    let c = match Content::load(l, id) {
        Ok(c) => c,
        Err(e) => return failed(e),
    };
    // nur druckbares ASCII in die Kopfzeile
    let ctype: String = c.ctype.chars().filter(|x| x.is_ascii() && !x.is_ascii_control()).take(120).collect();
    let html = Kind::of(&ctype) == Kind::Html;
    let mut r = if html || q.encodings.split(',').all(|e| Some(e.split(';').next().unwrap_or("").trim()) != c.encoding.as_deref()) {
        let Some(body) = c.plain() else { return text(406, "this content is packed in a way this server cannot open") };
        let body = if html { with_frame(body, l.id) } else { body };
        match range(&q.range, body.len()).filter(|_| !html) {
            Some((a, b)) => {
                let mut r = Reply::new(206, &ctype, body[a..=b].to_vec());
                r.headers.push(("Content-Range", format!("bytes {a}-{b}/{}", body.len())));
                r
            }
            None => Reply::new(200, &ctype, body),
        }
    } else {
        let e = c.encoding.clone().unwrap_or_default();
        let mut r = Reply::new(200, &ctype, c.body);
        r.headers.push(("Content-Encoding", e));
        r
    };
    r.headers.push(("Accept-Ranges", if html { "none" } else { "bytes" }.into()));
    r.headers.push(("Vary", "Accept-Encoding".into()));
    r.headers.push(("Cache-Control", if html { "public, max-age=3600".into() } else { LONG.into() }));
    if q.query.split('&').any(|x| x == "download") {
        r.headers.push(("Content-Disposition", format!("attachment; filename=\"{}\"", file_name(id, &ctype))));
    }
    r
}

/// Dateiname zum Herunterladen: die Id mit der ueblichen Endung
fn file_name(id: &str, ctype: &str) -> String {
    let base = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let end = match base.as_str() {
        "application/pdf" => "pdf",
        "application/json" => "json",
        "model/gltf-binary" => "glb",
        "model/gltf+json" => "gltf",
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        "audio/mpeg" => "mp3",
        "text/plain" => "txt",
        b if matches!(b.split('/').next(), Some("image" | "video" | "audio" | "font" | "model" | "text")) => {
            b.split('/').nth(1).filter(|e| e.len() <= 5 && e.bytes().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin")
        }
        _ => "bin",
    };
    format!("{id}.{end}")
}

/// api::InscriptionRecursive aus ord_inscription und ord_details; `short` = api::RelativeInscriptionRecursive
fn recursive(i: &Value, delegate: Option<&Value>) -> Value {
    let satpoint = i["satpoint"].as_str().unwrap_or("");
    let mut v = json!({"charms": i["charms"], "fee": i["fee"], "height": i["height"], "id": i["id"], "number": i["number"], "sat": i["sat"],
        "output": satpoint.rsplit_once(':').map_or(satpoint, |x| x.0), "satpoint": satpoint, "timestamp": i["timestamp"]});
    if let Some(d) = delegate {
        for k in ["address", "content_length", "content_type", "value"] {
            v[k] = i[k].clone();
        }
        v["delegate"] = d.clone();
    }
    v
}

fn r(l: &List, seg: &[&str]) -> Result<Reply, NodeErr> {
    let n = &l.node;
    let missing = |m: &str| (-5, m.to_string());
    let page = |p: Option<&&str>| p.map_or(Some(0), |p| p.parse::<u32>().ok()).ok_or(missing("no such page"));
    let id = |s: &str| if is_id(s) { Ok(()) } else { Err(missing("not an inscription id")) };
    let height = || n.one("ord_status", json!([])).map(|v| v["height"].clone());
    let hash_of = |q: &str| if q.len() == 64 { Ok(json!(q)) } else { n.one("getblockhash", json!([q.parse::<u32>().map_err(|_| missing("block not found"))?])) };
    let relatives = |method: &str, key: &str, i: &str, p: u32| {
        let v = n.one(method, json!([i, p]))?;
        let calls: Vec<_> = v["ids"].as_array().into_iter().flatten().map(|x| ("ord_inscription", json!([x]))).collect();
        // alles oder nichts: fehlte eine in der Liste, zaehlte das Script der Karten-Packs alle folgenden falsch (2026-12-31)
        let list = n.many(&calls)?.into_iter().map(|x| x.map(|x| recursive(&x, None))).collect::<Result<Vec<_>, _>>()?;
        Ok(js(json!({key: list, "more": v["more"], "page": p})))
    };
    let plain = |v: &Value| text(200, &v.as_str().map_or_else(|| v.to_string(), String::from));
    Ok(match seg {
        ["blockheight"] => plain(&height()?),
        ["r", "blockheight"] => plain(&height()?),
        ["blocktime"] | ["r", "blocktime"] => plain(&n.one("getblockheader", json!([n.one("getblockhash", json!([height()?]))?]))?["time"]),
        ["blockhash"] => plain(&n.one("getblockhash", json!([height()?]))?),
        ["blockhash", h] => plain(&hash_of(h)?),
        ["r", "blockhash"] => js(n.one("getblockhash", json!([height()?]))?),
        ["r", "blockhash", h] => js(hash_of(h)?),
        ["r", "block", q] => js(n.one("getblock", json!([hash_of(q)?, 0]))?),
        // ord's blockinfo ohne die Gebuehren-Zahlen: die braeuchten getblockstats, das chaind hier nicht beantwortet
        ["r", "blockinfo", q] => {
            let b = n.one("getblock", json!([hash_of(q)?, 1]))?;
            let bits = b["bits"].as_str().and_then(|x| u32::from_str_radix(x, 16).ok());
            js(json!({"bits": bits, "chainwork": b["chainwork"], "confirmations": b["confirmations"], "difficulty": b["difficulty"], "hash": b["hash"], "height": b["height"],
                "median_time": b["mediantime"], "merkle_root": b["merkleroot"], "next_block": b["nextblockhash"], "nonce": b["nonce"], "previous_block": b["previousblockhash"],
                "timestamp": b["time"], "total_size": b["size"], "total_weight": b["weight"], "transaction_count": b["nTx"], "version": b["version"]}))
        }
        ["r", "inscription", i] => {
            id(i)?;
            let v = n.one("ord_inscription", json!([i]))?;
            if v.is_null() {
                return Err(missing("inscription not found"));
            }
            js(recursive(&v, Some(&n.one("ord_details", json!([i]))?["delegate"])))
        }
        ["r", "metadata", i] => {
            id(i)?;
            match n.one("ord_details", json!([i]))?["metadata"].take() {
                Value::Null => return Err(missing("inscription metadata not found")),
                m => js(m),
            }
        }
        ["r", "children" | "parents", i, "inscriptions", p @ ..] if p.len() < 2 => {
            id(i)?;
            let what = if seg[1] == "children" { ("ord_children", "children") } else { ("ord_parents", "parents") };
            relatives(what.0, what.1, i, page(p.first())?)?
        }
        ["r", "children", i, p @ ..] if p.len() < 2 => {
            id(i)?;
            js(n.one("ord_children", json!([i, page(p.first())?]))?)
        }
        ["r", "parents", i, p @ ..] if p.len() < 2 => {
            id(i)?;
            js(n.one("ord_parents", json!([i, page(p.first())?]))?)
        }
        ["r", "utxo", o] => {
            let v = n.one("ord_output", json!([o]))?;
            js(json!({"inscriptions": v["inscriptions"], "runes": v["runes"], "sat_ranges": v["sat_ranges"], "value": v["value"]}))
        }
        ["r", "sat", ..] => return Err(missing("this server has no sat index")),
        _ => return Err(missing("not found")),
    })
}

/// Alles unter /on/<kette>/... und /any/...
pub fn answer(lists: &[std::sync::Arc<List>], seg: &[&str], q: &Request) -> Reply {
    let of = |net: &str| lists.iter().find(|l| l.id == net);
    let r = match seg {
        ["any", "content", id] if is_id(id) => {
            // welche Kette kennt sie? Kennungen sind Transaktionen, es gibt sie nur auf einer
            let l = lists.iter().find(|l| l.node.one("ord_parents", json!([id])).is_ok());
            l.map_or_else(|| text(404, "no such inscription"), |l| content(l, id, q))
        }
        ["on", net, rest @ ..] => match (of(net), rest) {
            (Some(_), ["frame.js"]) => {
                let mut r = Reply::new(200, "text/javascript;charset=utf-8", FRAME.as_bytes().to_vec());
                r.headers.push(("Cache-Control", "public, max-age=3600".into()));
                r
            }
            // ohne Delegate dasselbe; mit Delegate hat die Inschrift in aller Regel keinen eigenen Inhalt
            (Some(l), ["content", id]) => content(l, id, q),
            (Some(l), ["r", "undelegated-content", id]) if is_id(id) => match l.node.one("ord_details", json!([id])) {
                Ok(d) if d["delegate"].is_null() => content(l, id, q),
                Ok(_) => text(404, "inscription content not found"),
                Err(e) => failed(e),
            },
            (Some(l), rest) => self::r(l, rest).unwrap_or_else(failed),
            _ => text(404, "no such chain"),
        },
        _ => text(404, "not found"),
    };
    for_the_sandbox(r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_frame_goes_behind_the_doctype() {
        let f = |s: &str| String::from_utf8(with_frame(s.as_bytes().to_vec(), "ltc")).unwrap();
        const T: &str = "<script src=/ord-explorer/on/ltc/frame.js></script>";
        assert_eq!(f("\n<!DOCTYPE html><html>x"), format!("\n<!DOCTYPE html>{T}<html>x"));
        assert_eq!(f("<b>x"), format!("{T}<b>x"));
        assert_eq!(f(""), T);
        assert_eq!(f("<!doctype"), format!("{T}<!doctype"));
    }

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(range("bytes=2-3", 10), Some((2, 3)));
        assert_eq!(range("bytes=2-300", 10), Some((2, 9)));
        assert_eq!(range("bytes=-4", 10), Some((6, 9)));
        for bad in ["", "bytes=10-", "bytes=5-2", "bytes=a-b", "bytes=0-1,3-4"] {
            assert_eq!(range(bad, 10), None, "{bad}");
        }
        assert_eq!(range("bytes=0-", 0), None);
    }

    #[test]
    fn ids_and_names() {
        let t = "ab".repeat(32);
        assert!(is_id(&format!("{t}i0")) && is_id(&format!("{t}i4294")));
        for bad in [t.clone(), format!("{t}i"), format!("{t}ix"), format!("{}i0", "AB".repeat(32)), format!("{t}i0/..")] {
            assert!(!is_id(&bad), "{bad}");
        }
        assert!(file_name(&t, "image/webp").ends_with(".webp") && file_name(&t, "x/\"y").ends_with(".bin") && file_name(&t, "application/pdf").ends_with(".pdf"));
        assert_eq!(unhex("00ff"), Some(vec![0, 255]));
        assert_eq!((unhex("0"), unhex("zz")), (None, None));
    }
}
