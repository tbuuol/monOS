//! Ein kleiner Webserver auf 127.0.0.1, hinter Caddy (/moonbrix-explorer/api/...): nur GET, eine Anfrage je Verbindung.
//! Caddy nennt den Besucher in X-Forwarded-For; je Besucher gibt es eine Grenze.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::api::Api;

const HANDS: usize = 8;
const MAX_HEAD: u64 = 16 * 1024;
/// Anfragen je Besucher: so viele am Stueck, danach so viele je Sekunde
const BURST: f64 = 120.0;
const PER_SECOND: f64 = 4.0;
const MAX_VISITORS: usize = 20_000;

#[derive(Default)]
struct Limits(Mutex<HashMap<String, (f64, Instant)>>);

impl Limits {
    fn allow(&self, who: &str, now: Instant) -> bool {
        let mut m = self.0.lock().unwrap();
        if m.len() >= MAX_VISITORS {
            // wer wieder voll waere, muss nicht gemerkt bleiben
            m.retain(|_, (left, at)| *left + now.duration_since(*at).as_secs_f64() * PER_SECOND < BURST);
            if m.len() >= MAX_VISITORS {
                m.clear();
            }
        }
        let e = m.entry(who.to_string()).or_insert((BURST, now));
        e.0 = (e.0 + now.duration_since(e.1).as_secs_f64() * PER_SECOND).min(BURST);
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

/// Pfad mit Frage und Besucher; Err = Status
fn head(s: &TcpStream) -> Result<(String, String), u16> {
    let mut r = BufReader::new(Read::take(s, MAX_HEAD));
    let mut line = String::new();
    r.read_line(&mut line).map_err(|_| 400u16)?;
    let mut w = line.split_whitespace();
    let (method, url) = (w.next().unwrap_or(""), w.next().unwrap_or("").to_string());
    if method != "GET" {
        return Err(405);
    }
    let mut who = String::new();
    loop {
        let mut h = String::new();
        if r.read_line(&mut h).map_err(|_| 400u16)? == 0 {
            return Err(400);
        }
        let h = h.trim_end();
        if h.is_empty() {
            return Ok((url, visitor(&who)));
        }
        if let Some((k, v)) = h.split_once(':') {
            if k.eq_ignore_ascii_case("x-forwarded-for") {
                who = v.trim().to_string();
            }
        }
    }
}

fn one(s: TcpStream, api: &Api, limits: &Limits) {
    s.set_read_timeout(Some(Duration::from_secs(10))).ok();
    s.set_write_timeout(Some(Duration::from_secs(20))).ok();
    let error = |m: &str| Arc::<str>::from(serde_json::json!({"error": m}).to_string());
    let (code, body) = match head(&s) {
        Err(405) => (405, error("GET only")),
        Err(c) => (c, error("bad request")),
        Ok((_, who)) if !limits.allow(&who, Instant::now()) => (429, error("Too many requests. Please wait a moment.")),
        Ok((url, _)) => api.answer(&url),
    };
    let mut s = s;
    let _ = write!(s, "HTTP/1.1 {code} {}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", if code == 200 { "OK" } else { "Error" }, body.len());
    let _ = s.write_all(body.as_bytes());
}

pub fn serve(addr: &str, api: Arc<Api>) -> Result<(), String> {
    let l = Arc::new(TcpListener::bind(addr).map_err(|e| format!("http {addr}: {e}"))?);
    let limits = Arc::new(Limits::default());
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
        let (l, t) = (Limits::default(), Instant::now());
        assert!((0..BURST as u32).all(|_| l.allow("a", t)));
        assert!(!l.allow("a", t) && l.allow("b", t));
        assert!(l.allow("a", t + Duration::from_secs(1)));
    }
}
