//! Fragen an den eigenen Knoten (chaind) an seinem Lese-Port auf 127.0.0.1: JSON-RPC in Paketen

use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::Duration;

use serde_json::{json, Value};

pub struct Node {
    pub addr: String,
}

/// Fehler des Knotens: Nummer und Text (0 = gar keine Antwort)
pub type NodeErr = (i64, String);

/// Aufrufe je Paket (mehr als 1000 beantwortet chaind nicht)
const CALLS: usize = 1_000;

impl Node {
    /// Je Aufruf das Ergebnis oder der Fehler, in der Reihenfolge der Aufrufe
    pub fn many(&self, calls: &[(&str, Value)]) -> Result<Vec<Result<Value, NodeErr>>, NodeErr> {
        let none = |m: String| (0, m);
        let mut out = Vec::with_capacity(calls.len());
        for part in calls.chunks(CALLS) {
            let body = Value::Array(part.iter().enumerate().map(|(i, (m, p))| json!({"id": i, "method": m, "params": p})).collect()).to_string();
            let mut a = self.post(&body).map_err(none)?;
            let list = a.as_array_mut().filter(|l| l.len() == part.len()).ok_or_else(|| none("no list of answers".into()))?;
            for (i, a) in list.iter_mut().enumerate() {
                if a["id"].as_u64() != Some(i as u64) {
                    return Err(none("answers out of order".into()));
                }
                out.push(if a["error"].is_null() {
                    Ok(a["result"].take())
                } else {
                    Err((a["error"]["code"].as_i64().unwrap_or(-1), a["error"]["message"].as_str().unwrap_or("error").to_string()))
                });
            }
        }
        Ok(out)
    }

    pub fn one(&self, method: &str, params: Value) -> Result<Value, NodeErr> {
        self.many(&[(method, params)])?.remove(0)
    }

    fn post(&self, body: &str) -> Result<Value, String> {
        let at = self.addr.parse().map_err(|_| format!("bad address {}", self.addr))?;
        let mut s = TcpStream::connect_timeout(&at, Duration::from_secs(3)).map_err(|_| "the node is off".to_string())?;
        s.set_read_timeout(Some(Duration::from_secs(120))).ok();
        s.set_write_timeout(Some(Duration::from_secs(20))).ok();
        write!(s, "POST / HTTP/1.0\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", self.addr, body.len()).map_err(|e| e.to_string())?;
        let mut r = Vec::new();
        s.read_to_end(&mut r).map_err(|e| e.to_string())?;
        let at = r.windows(4).position(|w| w == b"\r\n\r\n").ok_or("the node gave no answer")? + 4;
        serde_json::from_slice(&r[at..]).map_err(|_| "the node's answer is not JSON".to_string())
    }
}
