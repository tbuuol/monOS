//! Inschriften ausliefern: GET /content/<txid> (Stufe A der App-Laufzeit). appnets.rs setzt jede Inschrift aus ihren
//! Stuecken zusammen, prueft sie gegen den sha256 ihres Manifests und legt sie als Datei ab; hier wird nur gelesen.
//!
//! Ausgeliefert wie bei den Arcades (dogecoin-arcade web content.py CONTENT_HEADERS): in einer Sandbox ohne
//! eigenen Ursprung - die Seite hat keine Cookies, keinen Zugriff auf die Seite um sie herum und keinen auf den
//! Browser-Speicher dieser Arcade (wo die verschluesselten Woerter der Nutzer liegen) -, laden darf sie nur von
//! dieser Arcade, nichts von fremden Servern. Eingebettet werden darf sie nur von Seiten dieser Arcade.
//!
//! Eigener Server auf 127.0.0.1 (ADMIN_CONTENT_LISTEN, Standard :8098) mit mehreren Arbeitern, damit das Holen von
//! Stuecken den Rest nicht aufhaelt. Caddy reicht /content/* der Arcade-Seite hierher.

use std::sync::Arc;


use crate::{log, App};

const WORKERS: usize = 4;

/// Die Kopfzeilen jeder Inschrift (wie die Arcades, dazu frame-ancestors: nur Seiten dieser Arcade betten ein)
const CSP: &str = "sandbox allow-scripts allow-pointer-lock; default-src 'self' data: blob:; \
    script-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:; style-src 'self' 'unsafe-inline' data:; \
    img-src 'self' data: blob:; media-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; \
    frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";


/// Der Inhalt einer Inschrift: (Inhaltstyp, Bytes) oder (HTTP-Status, Grund)
pub fn get(_app: &App, txid: &str) -> Result<(String, Vec<u8>), (u16, String)> {
    if txid.len() != 64 || !txid.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
        return Err((400, "not an inscription id".into()));
    }
    // INSC (tARC, tPEP) liegt schon geprueft als Datei (appnets.rs); sonst eine MoonBrix-Inschrift (Kotia, tLTC, tBTC)
    crate::appnets::content(txid).map(|(i, b)| (i.ctype, b)).or_else(|| crate::mbx::inscription(txid)).ok_or((404, "no such inscription".to_string()))
}

/// Inhaltstypen, die als Seite oder Bild/Ton gezeigt werden duerfen, gekuerzt; alles andere als Download
fn safe_type(ct: &str) -> String {
    // Sicherheits-Fix 2026-12-20 (A-01): nur druckbares ASCII - sonst lehnt tiny_http den Header ab (Absturz)
    let ct: String = ct.chars().filter(|c| c.is_ascii() && !c.is_ascii_control()).take(120).collect();
    if ct.is_empty() { "application/octet-stream".into() } else { ct }
}

fn header_of(req: &tiny_http::Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|x| x.field.equiv(name)).map(|x| x.value.as_str().to_string())
}

pub fn serve(app: Arc<App>, listen: String) {
    if !listen.starts_with("127.0.0.1:") {
        return log("content: nur auf 127.0.0.1");
    }
    let server = match tiny_http::Server::http(&listen) {
        Ok(s) => Arc::new(s),
        Err(e) => return log(&format!("content: kann nicht auf {listen} lauschen: {e}")),
    };
    log(&format!("content auf {listen}"));
    for _ in 0..WORKERS {
        let (server, app) = (server.clone(), app.clone());
        std::thread::spawn(move || loop {
            // Sicherheits-Fix 2026-12-20 (A-03): endet die Annahme (z.B. keine fds mehr), endet der Prozess; admin-supervise startet neu
            let Ok(mut req) = server.recv() else {
                log("content: Annahme beendet - Prozess endet, admin-supervise startet neu");
                std::process::exit(1)
            };
            let url = req.url().to_string();
            let path = url.split('?').next().unwrap_or("");
            let h = |s: &str| s.parse::<tiny_http::Header>().unwrap_or_else(|_| "X-Header-Dropped: 1".parse().unwrap());
            // Shims der App-Laufzeit (eigener Code, Nachrichten wie die Arcades): /r/storage.js, /r/app.js, /r/access.js
            let shim = match path {
                "/r/storage.js" => Some(include_str!("../web/shims/storage.js")),
                "/r/app.js" => Some(include_str!("../web/shims/app.js")),
                "/r/access.js" => Some(include_str!("../web/shims/access.js")),
                "/r/realtime.js" => Some(include_str!("../web/shims/realtime.js")),
                "/r/swap.js" => Some(include_str!("../web/shims/swap.js")),
                _ => None,
            };
            if let Some(js) = shim {
                let _ = req.respond(tiny_http::Response::from_string(js)
                    .with_header(h("Content-Type: application/javascript; charset=utf-8"))
                    .with_header(h("Access-Control-Allow-Origin: *"))
                    .with_header(h("Cache-Control: public, max-age=3600")));
                continue;
            }
            // Aufrufe der Apps an /r/: jede Seite darf fragen (CORS *). Die Sandbox schickt vorher OPTIONS - fuer jede
            // Bitte (POST) und fuer jedes GET mit dem Seiten-Pass (Kopfzeile X-Arcade-Page, shims/page.js)
            if path.starts_with("/r/") && req.method().as_str() == "OPTIONS" {
                let _ = req.respond(tiny_http::Response::empty(204)
                    .with_header(h("Access-Control-Allow-Origin: *"))
                    .with_header(h("Access-Control-Allow-Methods: POST, GET, OPTIONS"))
                    .with_header(h("Access-Control-Allow-Headers: Content-Type, X-Arcade-Page"))
                    .with_header(h("Access-Control-Max-Age: 600")));
                continue;
            }
            // der Seiten-Pass (viewer.rs from_request): zaehlt nur zusammen mit einer Origin-Kopfzeile
            let pass = header_of(&req, "X-Arcade-Page").unwrap_or_default();
            let origin = header_of(&req, "Origin");
            if req.method().as_str() == "POST" && path.starts_with("/r/") {
                let query = url.split_once('?').map(|x| x.1).unwrap_or("").to_string();
                let mut body = String::new();
                let most = 16 * 1024;
                let _ = std::io::Read::read_to_string(&mut std::io::Read::take(req.as_reader(), most), &mut body);
                let body: serde_json::Value = serde_json::from_str(&body).unwrap_or(serde_json::Value::Null);
                let (code, v) = crate::r::post(&app, path, &query, &pass, origin.as_deref(), &body).unwrap_or((404, serde_json::json!({"error": "not answered by this arcade yet"})));
                let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code)
                    .with_header(h("Content-Type: application/json; charset=utf-8"))
                    .with_header(h("Access-Control-Allow-Origin: *"))
                    .with_header(h("Cache-Control: no-store")));
                continue;
            }
            // Explorer (explorer.rs): in einem eigenen Faden, geliehene Ketten antworten erst nach einer Frage ans Mesh
            if path.starts_with("/r/explorer/") && req.method().as_str() == "GET" {
                let (app, path, query) = (app.clone(), path.to_string(), url.split_once('?').map(|x| x.1.to_string()).unwrap_or_default());
                std::thread::spawn(move || {
                    let h = |s: &str| s.parse::<tiny_http::Header>().unwrap_or_else(|_| "X-Header-Dropped: 1".parse().unwrap());
                    let (code, v) = crate::explorer::page_read(&app, &path, &query).unwrap_or((404, serde_json::json!({"ok": false, "error": "unknown"})));
                    let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code)
                        .with_header(h("Content-Type: application/json; charset=utf-8"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h("Cache-Control: no-store")));
                });
                continue;
            }
            // Lese-Schnittstellen fuer Apps (r.rs)
            if req.method().as_str() == "GET" {
                let query = url.split_once('?').map(|x| x.1).unwrap_or("");
                if let Some((code, v)) = crate::r::handle(&app, path, query, &pass, origin.as_deref()) {
                    let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code)
                        .with_header(h("Content-Type: application/json; charset=utf-8"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h("Cache-Control: no-store")));
                    continue;
                }
            }
            let resp = match (req.method().as_str(), path.strip_prefix("/content/")) {
                ("GET", Some(t)) | ("HEAD", Some(t)) => match get(&app, t) {
                    Ok((ct, b)) => {
                    // mit Betrachter-Ticket (?v=, viewer.rs) gerahmt: eine HTML-Seite bekommt es als Seiten-Pass, aber
                    // nur wenn das Ticket fuer genau diese Seite gilt
                    let ticket = crate::viewer::from_request(url.split_once('?').map(|x| x.1).unwrap_or(""), "", None);
                    let b = if !ticket.is_empty() && safe_type(&ct).to_ascii_lowercase().starts_with("text/html") && crate::viewer::ticket_for_page(&app, &ticket, t) {
                        crate::viewer::with_pass(&b, &ticket)
                    } else {
                        b
                    };
                    tiny_http::Response::from_data(b)
                        .with_header(h(&format!("Content-Type: {}", safe_type(&ct))))
                        .with_header(h(&format!("Content-Security-Policy: {CSP}")))
                        .with_header(h("X-Content-Type-Options: nosniff"))
                        // das Ticket steht in der Adresse der Seite: es geht als Pass-Kopfzeile mit, nie als Referer
                        .with_header(h("Referrer-Policy: no-referrer"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h(if ticket.is_empty() {
                            "Cache-Control: public, max-age=31536000, immutable"
                        } else {
                            "Cache-Control: private, no-store" // das Ticket eines Betrachters gehoert in keinen Cache
                        }))
                    }
                    Err((code, e)) => tiny_http::Response::from_data(e.into_bytes()).with_status_code(code)
                        .with_header(h("Content-Type: text/plain; charset=utf-8")).with_header(h("Cache-Control: no-store")),
                },
                _ => tiny_http::Response::from_data(b"not found".to_vec()).with_status_code(404),
            };
            let _ = req.respond(resp);
        });
    }
}

#[cfg(test)]
mod secfix_tests {
    // Sicherheits-Fix 2026-12-20 (A-01): ein Content-Type mit Nicht-ASCII darf den Dienst nicht beenden
    #[test]
    fn non_ascii_content_type_gives_a_valid_header() {
        for ct in ["text/html; charset=\u{e4}", "\u{1f600}", "image/png\u{7f}", ""] {
            let v = super::safe_type(ct);
            assert!(format!("Content-Type: {v}").parse::<tiny_http::Header>().is_ok(), "{ct:?} -> {v:?}");
        }
        assert_eq!(super::safe_type("text/html; charset=\u{e4}"), "text/html; charset=");
    }
}
