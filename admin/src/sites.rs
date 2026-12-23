//! Webseiten auf Namen ausliefern: /site/<kette>/<name>/<pfad> und /lib/... (App "Browser"; v1-Apps-Plan Schritt 4).
//! Welche Seite oder Datei gemeint ist, sagt der Ledger nach den Regeln von arcade-v1 (arcledger sites.rs); hier kommen
//! die Bytes dazu, und jede Datei, fuer die der Deploy einen sha256 nennt, wird dagegen geprueft. Ausgeliefert wird alles
//! wie eine Inschrift: in der Sandbox, ohne Zugriff auf die Arcade um sie herum (content.rs CSP).

use std::borrow::Cow;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::App;

pub struct Reply {
    pub code: u16,
    pub ctype: Cow<'static, str>,
    pub body: Vec<u8>,
}

const HTML: &str = "text/html; charset=utf-8";
/// So gross darf ein gepackter Blob ausgepackt hoechstens werden
const UNPACKED_MOST: u64 = 64 << 20;

fn say(code: u16, what: &str) -> Reply {
    let what = what.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    Reply { code, ctype: HTML.into(), body: format!("<!doctype html><meta charset=utf-8><p>{what}</p>").into_bytes() }
}

/// Der Inhaltstyp der Antwort: einer aus dieser Liste, nach der Inschrift oder (ein Blob hat keinen) nach dem Pfad
fn served_type(ct: &str, path: &str) -> &'static str {
    let base = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let end = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match (base.as_str(), end.as_str()) {
        ("text/html", _) | ("", "html" | "htm") => "text/html; charset=utf-8",
        ("text/css", _) | ("", "css") => "text/css; charset=utf-8",
        ("text/javascript" | "application/javascript", _) | ("", "js" | "mjs") => "text/javascript; charset=utf-8",
        ("application/json", _) | ("", "json") => "application/json",
        ("image/svg+xml", _) | ("", "svg") => "image/svg+xml",
        ("image/png", _) | ("", "png") => "image/png",
        ("image/jpeg", _) | ("", "jpg" | "jpeg") => "image/jpeg",
        ("image/webp", _) | ("", "webp") => "image/webp",
        ("image/gif", _) | ("", "gif") => "image/gif",
        ("font/woff2", _) | ("", "woff2") => "font/woff2",
        ("text/plain", _) | ("", "txt") => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn unpack(gz: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(gz).take(UNPACKED_MOST + 1).read_to_end(&mut out).ok()?;
    (out.len() as u64 <= UNPACKED_MOST).then_some(out)
}

/// Eine Datei eines Deploys: (Inhaltstyp, Bytes). Auf der ARCADE-Chain eine Inschrift, sonst ein Blob
fn file(chain: &str, id: &str) -> Option<(String, Vec<u8>)> {
    if chain != "arctest" {
        return crate::ledger::ordinal(id);
    }
    if let Some((i, b)) = crate::appnets::content(id) {
        return Some((i.ctype, b));
    }
    let (_, enc, b) = crate::appnets::blob(id).or_else(|| crate::arcblob::fetch(id).ok().and_then(|_| crate::appnets::blob(id)))?;
    Some((String::new(), if enc == 1 { unpack(&b)? } else { b }))
}

/// Jeder genannte sha256 muss stimmen
fn matches(want: &Value, b: &[u8]) -> bool {
    let is = hex::encode(Sha256::digest(b));
    want.as_array().into_iter().flatten().all(|w| w.as_str().is_some_and(|w| w.trim().eq_ignore_ascii_case(&is)))
}

pub fn serve(app: &App, path: &str) -> Reply {
    let v = match crate::ledger::site(path) {
        Ok(v) => v,
        Err(e) => return say(503, &e),
    };
    let code = v["code"].as_u64().unwrap_or(503) as u16;
    // die Seite ist eine Inschrift: ihr Inhalt gleich hier (arcade-v1 leitet nach /content/<id> um; das darf bei uns nur die
    // Arcade selbst einrahmen, nicht eine App)
    if let Some(id) = v["location"].as_str().and_then(|l| l.strip_prefix("/content/")) {
        return match crate::content::get(app, id) {
            Ok((ct, body)) => Reply { code: 200, ctype: crate::content::safe_type(&ct).to_string().into(), body },
            Err((code, e)) => say(code, &e),
        };
    }
    if let Some(h) = v["html"].as_str() {
        return Reply { code, ctype: HTML.into(), body: h.as_bytes().to_vec() };
    }
    let f = &v["file"];
    let (Some(chain), Some(id), Some(entry)) = (f["chain"].as_str(), f["id"].as_str(), f["entry"].as_str()) else {
        return say(503, "this arcade's ledger is not answering right now, try again in a moment");
    };
    let Some((ct, b)) = file(chain, id) else { return say(502, &format!("{entry} ({id}) isn't readable here yet.")) };
    if !matches(&f["sha256"], &b) {
        return say(502, &format!("{entry} doesn't match the hash its deploy gives."));
    }
    Reply { code, ctype: served_type(&ct, entry).into(), body: b }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn files_are_checked_and_typed() {
        let sha = hex::encode(Sha256::digest(b"x"));
        assert!(matches(&json!([]), b"x") && matches(&json!([sha.to_uppercase(), sha]), b"x"));
        assert!(!matches(&json!([sha, "00"]), b"x") && !matches(&json!([1]), b"x"));
        assert_eq!(served_type("text/html;charset=utf-8", "/a.txt"), "text/html; charset=utf-8");
        assert_eq!((served_type("", "/a.mjs"), served_type("evil/type\r\nX: 1", "/a.js")), ("text/javascript; charset=utf-8", "application/octet-stream"));
    }

    #[test]
    fn packed_files_come_out_and_damaged_ones_do_not() {
        use std::io::Write;
        let mut g = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        g.write_all(b"hello").unwrap();
        let g = g.finish().unwrap();
        assert_eq!(unpack(&g).as_deref(), Some(&b"hello"[..]));
        assert!(unpack(&g[..g.len() - 9]).is_none() && unpack(b"no gzip").is_none());
    }

    #[test]
    fn what_is_said_is_text() {
        assert!(say(404, "<b>").body.ends_with(b"&lt;b&gt;</p>"));
        assert_eq!(say(503, "x").ctype, HTML);
    }
}
