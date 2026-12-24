//! Ein kleiner Webserver auf 127.0.0.1, hinter Caddy (/ord-explorer/api/..., /ord-explorer/on/...): nur GET, eine Anfrage
//! je Verbindung. Caddy nennt den Besucher in X-Forwarded-For; je Besucher gibt es zwei Grenzen: fuer Fragen und, weiter,
//! fuer Inhalte (eine Seite voller Bilder sind schnell fuenfzig).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api::Api;

const HANDS: usize = 16;
const MAX_HEAD: u64 = 16 * 1024;
/// Anfragen je Besucher: so viele am Stueck, danach so viele je Sekunde
const ASK: (f64, f64) = (120.0, 4.0);
const CONTENT: (f64, f64) = (600.0, 20.0);
const MAX_VISITORS: usize = 20_000;

pub struct Request {
    pub path: String,
    pub query: String,
    pub encodings: String,
    pub range: String,
    who: String,
}

pub struct Reply {
    pub code: u16,
    pub ctype: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Arc<[u8]>,
}

impl Reply {
    pub fn new(code: u16, ctype: &str, body: Vec<u8>) -> Reply {
        Reply { code, ctype: ctype.to_string(), headers: Vec::new(), body: body.into() }
    }

    pub fn json(code: u16, body: Arc<[u8]>) -> Reply {
        Reply { code, ctype: "application/json".into(), headers: Vec::new(), body }
    }

    fn error(code: u16, m: &str) -> Reply {
        Reply::json(code, serde_json::json!({"error": m}).to_string().into_bytes().into())
    }
}

struct Limits {
    rule: (f64, f64),
    seen: Mutex<HashMap<String, (f64, Instant)>>,
}

impl Limits {
    fn new(rule: (f64, f64)) -> Limits {
        Limits { rule, seen: Mutex::default() }
    }

    fn allow(&self, who: &str, now: Instant) -> bool {
        let (burst, per_second) = self.rule;
        let mut m = self.seen.lock().unwrap();
        if m.len() >= MAX_VISITORS {
            // wer wieder voll waere, muss nicht gemerkt bleiben
            m.retain(|_, (left, at)| *left + now.duration_since(*at).as_secs_f64() * per_second < burst);
            if m.len() >= MAX_VISITORS {
                m.clear();
            }
        }
        let e = m.entry(who.to_string()).or_insert((burst, now));
        e.0 = (e.0 + now.duration_since(e.1).as_secs_f64() * per_second).min(burst);
        e.1 = now;
        if e.0 < 1.0 {
            return false;
        }
        e.0 -= 1.0;
        true
    }
}

/// Ein Besucher: die IPv4-Adresse, bei IPv6 das /64 (ein Anschluss hat Billionen davon)
fn visitor(forwarded: &str) -> String {
    match forwarded.rsplit(',').next().unwrap_or("").trim().parse::<IpAddr>() {
        Ok(IpAddr::V4(a)) => a.to_string(),
        Ok(IpAddr::V6(a)) => format!("{:x?}", &a.segments()[..4]),
        Err(_) => "local".into(),
    }
}

/// Die Anfrage; Err = Status
fn head(s: &TcpStream) -> Result<Request, u16> {
    let mut r = BufReader::new(Read::take(s, MAX_HEAD));
    let mut line = String::new();
    r.read_line(&mut line).map_err(|_| 400u16)?;
    let mut w = line.split_whitespace();
    let (method, url) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
    if method != "GET" {
        return Err(405);
    }
    let (path, query) = url.split_once('?').unwrap_or((url, ""));
    let mut q = Request { path: path.to_string(), query: query.to_string(), encodings: String::new(), range: String::new(), who: visitor("") };
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).map_err(|_| 400u16)? == 0 {
            return Err(400);
        }
        let h = h.trim_end();
        if h.is_empty() {
            return Ok(q);
        }
        if let Some((k, v)) = h.split_once(':') {
            let v = v.trim();
            match k.to_ascii_lowercase().as_str() {
                "x-forwarded-for" => q.who = visitor(v),
                "accept-encoding" => q.encodings = v.to_string(),
                "range" => q.range = v.to_string(),
                _ => {}
            }
        }
    }
}

fn one(s: TcpStream, api: &Api, limits: &[Limits; 2]) {
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
    s.set_write_timeout(Some(Duration::from_secs(20))).ok();
    let r = match head(&s) {
        Err(405) => Reply::error(405, "GET only"),
        Err(c) => Reply::error(c, "bad request"),
        Ok(q) if !limits[usize::from(!q.path.starts_with("/api/"))].allow(&q.who, Instant::now()) => Reply::error(429, "Too many requests. Please wait a moment."),
        Ok(q) => api.answer(&q),
    };
    let mut h = format!("HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\nX-Content-Type-Options: nosniff\r\n", r.code, if r.code < 300 { "OK" } else { "Error" }, r.ctype, r.body.len());
    if !r.headers.iter().any(|x| x.0 == "Cache-Control") {
        h.push_str("Cache-Control: no-store\r\n");
    }
    for (k, v) in &r.headers {
        // Werte von der Kette kommen nur gefiltert hierher; ein Umbruch darf trotzdem nie durch
        h.push_str(&format!("{k}: {}\r\n", v.replace(['\r', '\n'], " ")));
    }
    h.push_str("\r\n");
    let mut s = s;
    let _ = s.write_all(h.as_bytes()).and_then(|_| s.write_all(&r.body));
}

pub fn serve(addr: &str, api: Arc<Api>) -> Result<(), String> {
    let l = Arc::new(TcpListener::bind(addr).map_err(|e| format!("http {addr}: {e}"))?);
    let limits = Arc::new([Limits::new(ASK), Limits::new(CONTENT)]);
    let hands: Vec<_> = (0..HANDS).map(|_| {
        let (l, api, limits) = (l.clone(), api.clone(), limits.clone());
        std::thread::spawn(move || loop {
            match l.accept() {
                Ok((s, _)) => one(s, &api, &limits),
                Err(_) => std::thread::sleep(Duration::from_millis(100)),
            }
        })
    }).collect();
    for h in hands {
        let _ = h.join();
    }
    Err("http: the server stopped".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_visitor_is_an_ipv4_address_or_an_ipv6_line() {
        assert_eq!(visitor("9.9.9.9, 1.2.3.4"), "1.2.3.4");
        assert_eq!(visitor("2001:db8:1:2:3:4:5:6"), visitor("2001:db8:1:2::9"));
        assert_ne!(visitor("2001:db8:1:2::9"), visitor("2001:db8:1:3::9"));
    }

    #[test]
    fn too_many_requests_have_to_wait() {
        let (l, t) = (Limits::new(ASK), Instant::now());
        assert!((0..ASK.0 as u32).all(|_| l.allow("a", t)));
        assert!(!l.allow("a", t) && l.allow("b", t));
        assert!(l.allow("a", t + Duration::from_secs(1)));
    }
}
