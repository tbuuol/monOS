//! Inschriften ausliefern: GET /content/<txid> (Stufe A der App-Laufzeit). appnets.rs setzt jede Inschrift aus ihren
//! Stuecken zusammen, prueft sie gegen den sha256 ihres Manifests und legt sie als Datei ab; hier wird nur gelesen.
//!
//! Ausgeliefert wie bei den Arcades (dogecoin-arcade web content.py CONTENT_HEADERS): in einer Sandbox ohne
//! eigenen Ursprung - die Seite hat keine Cookies, keinen Zugriff auf die Seite um sie herum und keinen auf den
//! Browser-Speicher dieser Arcade (wo die verschluesselten Woerter der Nutzer liegen) -, laden darf sie nur von
//! dieser Arcade, nichts von fremden Servern. Eingebettet werden darf sie nur von Seiten dieser Arcade.
//!
//! Eigener Server auf 127.0.0.1 (ADMIN_CONTENT_LISTEN, Standard :8098) mit mehreren Arbeitern, damit das Holen von
//! Stuecken den Rest nicht aufhaelt. Caddy reicht /content/* der Arcade-Seite hierher, ebenso /site/* und /lib/*
//! (Webseiten auf Namen, sites.rs).

use std::sync::Arc;


use crate::{log, App};

const WORKERS: usize = 4;

/// Die Kopfzeilen jeder Inschrift (wie die Arcades, dazu frame-ancestors: nur Seiten dieser Arcade betten ein)
const CSP: &str = "sandbox allow-scripts allow-pointer-lock; default-src 'self' data: blob:; \
    script-src 'self' 'unsafe-inline' 'unsafe-eval' data: blob:; style-src 'self' 'unsafe-inline' data:; \
    img-src 'self' data: blob:; media-src 'self' data: blob:; font-src 'self' data:; connect-src 'self'; \
    frame-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'self'";


/// Fuer Webseiten auf Namen dasselbe ohne frame-ancestors (wie arcade-v1 site_csp): die App "Browser" zeigt sie in ihrem
/// Rahmen und laeuft selbst in einer Sandbox, hat also keine Herkunft, die sich hier nennen liesse
fn site_csp() -> &'static str {
    CSP.split_once("; frame-ancestors").map_or(CSP, |c| c.0)
}

/// Der Inhalt einer Inschrift: (Inhaltstyp, Bytes) oder (HTTP-Status, Grund)
pub fn get(_app: &App, txid: &str) -> Result<(String, Vec<u8>), (u16, String)> {
    // <txid>i<n>, die Schreibweise der Ordinals: "i0" meint auch eine Arcade-Inschrift, sonst eine Ordinals-Inschrift von tPEP
    if let Some((t, n)) = txid.split_once('i').filter(|(t, n)| t.len() == 64 && (1..=6).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())) {
        let own = if n == "0" { get(_app, t).ok() } else { None };
        return own.or_else(|| crate::ledger::ordinal(txid)).ok_or((404, "no such inscription".to_string()));
    }
    if txid.len() != 64 || !txid.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()) {
        return Err((400, "not an inscription id".into()));
    }
    // INSC (tARC, tPEP) liegt schon geprueft als Datei (appnets.rs); sonst eine MoonBrix-Inschrift (Kotia, tLTC, tBTC)
    crate::appnets::content(txid).map(|(i, b)| (i.ctype, b)).or_else(|| crate::mbx::inscription(txid)).ok_or((404, "no such inscription".to_string()))
}

/// Inhaltstypen, die als Seite oder Bild/Ton gezeigt werden duerfen, gekuerzt; alles andere als Download
pub fn safe_type(ct: &str) -> String {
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
                "/r/moonbrix.js" => Some(include_str!("../web/shims/moonbrix.js")),
                "/r/realtime.js" => Some(include_str!("../web/shims/realtime.js")),
                "/r/swap.js" => Some(include_str!("../web/shims/swap.js")),
                "/r/market.js" => Some(include_str!("../web/shims/market.js")),
                "/r/feed.js" => Some(include_str!("../web/shims/feed.js")),
                "/r/contacts.js" => Some(include_str!("../web/shims/contacts.js")),
                "/r/groups.js" => Some(include_str!("../web/shims/groups.js")),
                "/r/social.js" => Some(include_str!("../web/shims/social.js")),
                "/r/state.js" => Some(include_str!("../web/shims/state.js")),
                "/r/svc.js" => Some(include_str!("../web/shims/svc.js")),
                "/r/llm.js" => Some(include_str!("../web/shims/llm.js")),
                "/r/node.js" => Some(include_str!("../web/shims/node.js")),
                "/r/owner.js" => Some(include_str!("../web/shims/owner.js")),
                "/r/files.js" => Some(include_str!("../web/shims/files.js")),
                "/r/folder.js" => Some(include_str!("../web/shims/folder.js")),
                "/r/apps.js" => Some(include_str!("../web/shims/apps.js")),
                "/r/theme.js" => Some(include_str!("../web/shims/theme.js")),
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
                // Bitten an Repos (repoask.rs) bringen Texte und Packs mit: so viel liest die Box nur von einer Seite, deren
                // Betrachter zugestimmt hat, und nur POSTS_AT_ONCE zugleich. Jede Bitte in einem eigenen Faden: das
                // Ledger-Programm und der Knoten werden gefragt
                let big = path.starts_with("/r/repo/") && crate::r::may_push(&app, &query, &pass, origin.as_deref());
                let most = if big { crate::repoask::MAX_BODY } else { 16 * 1024 };
                let (app, path, slot) = (app.clone(), path.to_string(), Slot::of(&POSTS_BUSY, POSTS_AT_ONCE));
                std::thread::spawn(move || {
                    let h = |s: &str| s.parse::<tiny_http::Header>().unwrap_or_else(|_| "X-Header-Dropped: 1".parse().unwrap());
                    let (code, v) = if slot.is_none() {
                        (503, serde_json::json!({"error": "busy, try again in a moment"}))
                    } else {
                        let mut body = Vec::new();
                        let _ = std::io::Read::read_to_end(&mut std::io::Read::take(req.as_reader(), most + 1), &mut body);
                        if body.len() as u64 > most {
                            (413, serde_json::json!({"error": format!("a request is at most {} KB", most / 1000)}))
                        } else {
                            let body: serde_json::Value = serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null);
                            crate::r::post(&app, &path, &query, &pass, origin.as_deref(), &body).unwrap_or((404, serde_json::json!({"error": "not answered by this arcade yet"})))
                        }
                    };
                    let _ = req.respond(tiny_http::Response::from_string(v.to_string()).with_status_code(code)
                        .with_header(h("Content-Type: application/json; charset=utf-8"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h("Cache-Control: no-store")));
                });
                continue;
            }
            // Arcade Git, nur lesen (arcgit.rs, arcblob.rs): jede Frage in einem eigenen Faden, weil Blobs erst von den
            // verbundenen Arcades kommen koennen (bis ~60 s); hoechstens GIT_AT_ONCE zugleich
            if (path.starts_with("/r/git/") || path.starts_with("/git/@")) && matches!(req.method().as_str(), "GET" | "HEAD") {
                let (path, query) = (path.to_string(), url.split_once('?').map(|x| x.1.to_string()).unwrap_or_default());
                let job = move || {
                    let slot = Slot::wait(&GIT_BUSY, GIT_AT_ONCE);
                    let h = |s: &str| s.parse::<tiny_http::Header>().unwrap_or_else(|_| "X-Header-Dropped: 1".parse().unwrap());
                    let a = if slot.is_some() { git_answer(&path, &query) } else { GitAnswer::text(503, "busy, try again in a moment\n") };
                    let mut r = tiny_http::Response::from_data(a.bytes).with_status_code(a.code)
                        .with_header(h(&format!("Content-Type: {}", a.ct)))
                        .with_header(h("X-Content-Type-Options: nosniff"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h(if a.keep { "Cache-Control: public, max-age=31536000, immutable" } else { "Cache-Control: no-store" }));
                    if a.gz {
                        r = r.with_header(h("Content-Encoding: gzip"));
                    }
                    let _ = req.respond(r);
                };
                std::thread::spawn(job);
                continue;
            }
            // Webseiten auf Namen (sites.rs): wie eine Inschrift in der Sandbox. Eigener Faden: der Ledger fragt den Knoten,
            // und ein Blob kann erst von einer anderen Arcade kommen
            if (path.starts_with("/site/") || path.starts_with("/lib/")) && matches!(req.method().as_str(), "GET" | "HEAD") {
                let (app, path, slot) = (app.clone(), path.to_string(), Slot::of(&GIT_BUSY, GIT_AT_ONCE));
                std::thread::spawn(move || {
                    let h = |s: &str| s.parse::<tiny_http::Header>().unwrap_or_else(|_| "X-Header-Dropped: 1".parse().unwrap());
                    let a = if slot.is_some() { crate::sites::serve(&app, &path) } else {
                        crate::sites::Reply { code: 503, ctype: "text/plain".into(), body: b"busy, try again in a moment\n".to_vec() }
                    };
                    let r = tiny_http::Response::from_data(a.body).with_status_code(a.code)
                        .with_header(h(&format!("Content-Type: {}", a.ctype)))
                        .with_header(h(&format!("Content-Security-Policy: {}", site_csp())))
                        .with_header(h("X-Content-Type-Options: nosniff"))
                        .with_header(h("Referrer-Policy: no-referrer"))
                        .with_header(h("Access-Control-Allow-Origin: *"))
                        .with_header(h("Cache-Control: no-store"));
                    let _ = req.respond(r);
                });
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
                    let _ = req.respond(tiny_http::Response::from_string(crate::r::text(&v)).with_status_code(code)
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
                        .with_header(h(if ticket.is_empty() || ticket == t {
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

use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::time::{Duration, Instant};

/// Fragen an Arcade Git, die zugleich beantwortet werden, und Bitten von Apps (POST)
const GIT_AT_ONCE: usize = 16;
const POSTS_AT_ONCE: usize = 8;
static GIT_BUSY: AtomicUsize = AtomicUsize::new(0);
static POSTS_BUSY: AtomicUsize = AtomicUsize::new(0);

/// Ein Platz, solange er gehalten wird
struct Slot(&'static AtomicUsize);

/// So viele duerfen auf einen Platz warten, und wie lange: Kikos Seite fragt ueber 400 kleine Blobs auf einmal
const WAITING_MOST: usize = 800;
const WAIT_FOR: Duration = Duration::from_secs(40);
static WAITING: AtomicUsize = AtomicUsize::new(0);

impl Slot {
    /// Wie `of`, aber wartet auf einen Platz; None nur, wenn schon sehr viele warten oder es zu lange dauert
    fn wait(busy: &'static AtomicUsize, most: usize) -> Option<Slot> {
        if let Some(s) = Slot::of(busy, most) {
            return Some(s);
        }
        let _place = Slot::of(&WAITING, WAITING_MOST)?;
        let end = Instant::now() + WAIT_FOR;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
            if let Some(s) = Slot::of(busy, most) {
                return Some(s);
            }
        }
        None
    }

    fn of(busy: &'static AtomicUsize, most: usize) -> Option<Slot> {
        busy.fetch_update(SeqCst, SeqCst, |n| (n < most).then_some(n + 1)).ok().map(|_| Slot(busy))
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.0.fetch_sub(1, SeqCst);
    }
}

struct GitAnswer {
    code: u16,
    ct: &'static str,
    bytes: Vec<u8>,
    gz: bool,
    /// unveraenderlich (ein Blob heisst nach seinem Inhalt): darf im Cache bleiben
    keep: bool,
}

impl GitAnswer {
    fn text(code: u16, s: &str) -> GitAnswer {
        GitAnswer { code, ct: "text/plain; charset=utf-8", bytes: s.as_bytes().to_vec(), gz: false, keep: false }
    }
}

/// GET /r/git/blob/<id> (roh; als gzip gespeicherte mit Content-Encoding), /r/git/<repos|repo|items>, /git/@owner/name/...
fn git_answer(path: &str, query: &str) -> GitAnswer {
    if let Some(id) = path.strip_prefix("/r/git/blob/") {
        let got = crate::appnets::blob(id).or_else(|| crate::arcblob::fetch(id).ok().and_then(|_| crate::appnets::blob(id)));
        return match got {
            Some((_, enc, bytes)) => GitAnswer { code: 200, ct: "application/octet-stream", bytes, gz: enc == 1, keep: true },
            None => GitAnswer::text(404, "no such blob here nor at the arcades linked to this one"),
        };
    }
    if let Some((code, v)) = crate::arcgit::page_read(path, query) {
        return GitAnswer { code, ct: "application/json; charset=utf-8", bytes: v.to_string().into_bytes(), gz: false, keep: false };
    }
    match crate::arcgit::git_http(path) {
        Some((code, ct, bytes)) => GitAnswer { code, ct, bytes, gz: false, keep: false },
        None => GitAnswer::text(404, "not found\n"),
    }
}

#[cfg(test)]
mod git_tests {
    use super::*;

    #[test]
    fn git_slots_are_limited_and_come_back() {
        let v: Vec<Slot> = std::iter::from_fn(|| Slot::of(&GIT_BUSY, GIT_AT_ONCE)).collect();
        assert_eq!(v.len(), GIT_AT_ONCE);
        assert!(Slot::of(&GIT_BUSY, GIT_AT_ONCE).is_none());
        drop(v);
        assert!(Slot::of(&GIT_BUSY, GIT_AT_ONCE).is_some());
        // wer wartet, bekommt den naechsten freien Platz
        static B: AtomicUsize = AtomicUsize::new(0);
        let held = Slot::of(&B, 1).unwrap();
        let t = std::thread::spawn(|| Slot::wait(&B, 1).is_some());
        std::thread::sleep(Duration::from_millis(30));
        drop(held);
        assert!(t.join().unwrap());
        assert_eq!((B.load(SeqCst), WAITING.load(SeqCst)), (0, 0));
    }

    #[test]
    fn bad_git_paths_are_refused() {
        assert_eq!(git_answer("/r/git/blob/../../secret", "").code, 404);
        assert_eq!(git_answer("/r/git/nothing", "").code, 404);
        assert_eq!(git_answer("/git/@", "").code, 404);
        assert_eq!(git_answer("/git/@a/../../etc/passwd", "").code, 404);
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
