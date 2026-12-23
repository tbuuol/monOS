//! Asking linked arcades over the mesh: meshd's local socket (meshd/src/ext.rs), frames of kind `cr` as monos-admin
//! uses them. Only questions go out; what other arcades ask is monos-admin's to answer.
//!
//! Both services see every `cr` frame. An answer finds its question by its id, and ours start far above monos-admin's,
//! at a random place, so neither takes the other's answer.

use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

/// A linked arcade that shares a chain
#[derive(Clone, Debug, PartialEq)]
pub struct Sharer {
    pub peer: String,
    pub height: u32,
    pub rtt_ms: f64,
}

pub type Call = (&'static str, Value);

/// The arcades we are linked to (a trait: the tests bring their own)
pub trait Arcades: Send + Sync {
    /// Who shares `net`, the fastest first
    fn sharers(&self, net: &str) -> Vec<Sharer>;
    /// One question of up to 500 calls: for each {"r": result} or {"e": error}
    fn ask(&self, peer: &str, net: &str, calls: &[Call]) -> Result<Vec<Value>, String>;
}

const TIMEOUT: Duration = Duration::from_secs(60);
const CHUNK: usize = 48 * 1024;
const MAX_ANSWER: usize = 64 << 20;

struct Waiting {
    peer: String,
    next: u64,
    body: Vec<u8>,
    /// asked packed: the answer may come packed
    packed: bool,
    tx: mpsc::Sender<Result<(Vec<u8>, bool), String>>,
}

#[derive(Default)]
struct St {
    offers: HashMap<String, Map<String, Value>>,
    rtt: HashMap<String, f64>,
    waiting: HashMap<u64, Waiting>,
    next_id: u64,
    /// arcades that take questions only unpacked
    plain: HashSet<String>,
}

pub struct Mesh {
    path: String,
    out: Mutex<Option<UnixStream>>,
    st: Mutex<St>,
}

fn encode(h: &Value, blob: &[u8]) -> Vec<u8> {
    let head = serde_json::to_vec(h).expect("JSON");
    let mut v = Vec::with_capacity(6 + head.len() + blob.len());
    v.extend_from_slice(&((2 + head.len() + blob.len()) as u32).to_be_bytes());
    v.extend_from_slice(&(head.len() as u16).to_be_bytes());
    v.extend_from_slice(&head);
    v.extend_from_slice(blob);
    v
}

fn read_frame(r: &mut impl Read) -> std::io::Result<(Value, Vec<u8>)> {
    let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_be_bytes(len) as usize;
    if !(2..=80 * 1024).contains(&n) {
        return Err(bad("frame size"));
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b)?;
    let hl = u16::from_be_bytes([b[0], b[1]]) as usize;
    if 2 + hl > n {
        return Err(bad("head length"));
    }
    let h = serde_json::from_slice(&b[2..2 + hl]).map_err(|_| bad("head"))?;
    Ok((h, b.split_off(2 + hl)))
}

impl Mesh {
    pub fn new(path: &str) -> Arc<Mesh> {
        let mut r = [0u8; 8];
        let _ = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut r));
        // 2^45 .. 2^46: exact in JSON everywhere
        let first = (1u64 << 45) + (u64::from_le_bytes(r) >> 20);
        Arc::new(Mesh { path: path.into(), out: Mutex::new(None), st: Mutex::new(St { next_id: first, ..Default::default() }) })
    }

    /// Holds the connection to meshd, for ever
    pub fn run(self: Arc<Self>) {
        loop {
            if let Ok(mut s) = UnixStream::connect(&self.path) {
                let _ = s.write_all(&encode(&json!({"op": "hello", "kinds": ["cr"]}), b""));
                *self.out.lock().unwrap() = s.try_clone().ok();
                chaind_core::log::log("", "linked to meshd");
                let mut r = std::io::BufReader::with_capacity(256 << 10, s);
                let why = loop {
                    match read_frame(&mut r) {
                        Ok((h, blob)) => self.on_frame(&h, &blob),
                        Err(e) => break e,
                    }
                };
                *self.out.lock().unwrap() = None;
                let gone: Vec<String> = self.st.lock().unwrap().offers.keys().cloned().collect();
                gone.iter().for_each(|p| self.down(p));
                self.st.lock().unwrap().waiting.clear();
                chaind_core::log::log("", &format!("meshd is gone ({why})"));
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    }

    fn down(&self, peer: &str) {
        let mut g = self.st.lock().unwrap();
        g.offers.remove(peer);
        let ids: Vec<u64> = g.waiting.iter().filter(|(_, w)| w.peer == peer).map(|(i, _)| *i).collect();
        for w in ids.iter().filter_map(|i| g.waiting.remove(i)).collect::<Vec<_>>() {
            let _ = w.tx.send(Err("the sharing arcade went away".into()));
        }
    }

    fn on_frame(&self, h: &Value, blob: &[u8]) {
        match h["op"].as_str() {
            Some("down") => {
                if let Some(p) = h["peer"].as_str() {
                    self.down(p);
                }
            }
            Some("links") => {
                let mut g = self.st.lock().unwrap();
                for l in h["links"].as_array().into_iter().flatten() {
                    if let (Some(p), Some(r)) = (l["peer"].as_str(), l["rtt_ms"].as_f64()) {
                        g.rtt.insert(p.into(), r);
                    }
                }
            }
            Some("frame") => {
                let (Some(peer), f) = (h["peer"].as_str(), &h["h"]) else { return };
                match f["op"].as_str() {
                    Some("offer") => {
                        let mut g = self.st.lock().unwrap();
                        match f["nets"].as_object().filter(|m| !m.is_empty()) {
                            Some(m) => g.offers.insert(peer.into(), m.clone()),
                            None => g.offers.remove(peer),
                        };
                    }
                    Some("a") => self.on_answer(peer, f, blob),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn on_answer(&self, peer: &str, f: &Value, blob: &[u8]) {
        let Some(id) = f["id"].as_u64() else { return };
        let mut g = self.st.lock().unwrap();
        let Some(w) = g.waiting.get_mut(&id).filter(|w| w.peer == peer) else { return };
        let done = if let Some(e) = f["err"].as_str() {
            Some(Err(e.chars().take(200).collect()))
        } else if f["z"] == 1 && !w.packed {
            Some(Err("compressed answer (not asked for)".into()))
        } else if f["seq"].as_u64() != Some(w.next) {
            Some(Err("a piece of the answer is missing".into()))
        } else if w.body.len() + blob.len() > MAX_ANSWER {
            Some(Err("answer too large".into()))
        } else {
            w.next += 1;
            w.body.extend_from_slice(blob);
            (f["end"] == true).then(|| Ok((std::mem::take(&mut w.body), f["z"] == 1)))
        };
        if let Some(r) = done {
            if let Some(w) = g.waiting.remove(&id) {
                let _ = w.tx.send(r);
            }
        }
    }

    fn send(&self, peer: &str, h: Value, blob: &[u8]) -> bool {
        let g = self.out.lock().unwrap();
        let Some(mut s) = g.as_ref() else { return false };
        s.write_all(&encode(&json!({"op": "send", "peer": peer, "h": h}), blob)).is_ok()
    }
}

impl Arcades for Mesh {
    fn sharers(&self, net: &str) -> Vec<Sharer> {
        let g = self.st.lock().unwrap();
        let mut v: Vec<Sharer> = g
            .offers
            .iter()
            .filter_map(|(p, o)| Some(Sharer { peer: p.clone(), height: o.get(net)?["h"].as_u64()?.try_into().ok()?, rtt_ms: g.rtt.get(p).copied().unwrap_or(9e9) }))
            .collect();
        v.sort_by(|a, b| a.rtt_ms.total_cmp(&b.rtt_ms).then_with(|| a.peer.cmp(&b.peer)));
        v
    }

    /// Packed (zlib) both ways, as arcades with the first generation's program take it: less than half the bytes on the
    /// way. Who does not know that is asked plainly from then on.
    fn ask(&self, peer: &str, net: &str, calls: &[Call]) -> Result<Vec<Value>, String> {
        let data = Value::Array(calls.iter().map(|(m, p)| json!([m, p])).collect()).to_string().into_bytes();
        if !self.st.lock().unwrap().plain.contains(peer) {
            match self.ask_once(peer, net, &data, true, calls.len()) {
                Err(e) if e.contains("not a batch") => {
                    self.st.lock().unwrap().plain.insert(peer.into());
                }
                r => return r,
            }
        }
        self.ask_once(peer, net, &data, false, calls.len())
    }
}

impl Mesh {
    fn ask_once(&self, peer: &str, net: &str, data: &[u8], packed: bool, calls: usize) -> Result<Vec<Value>, String> {
        let (tx, rx) = mpsc::channel();
        let id = {
            let mut g = self.st.lock().unwrap();
            g.next_id += 1;
            let id = g.next_id;
            g.waiting.insert(id, Waiting { peer: peer.into(), next: 0, body: Vec::new(), packed, tx });
            id
        };
        let small = if packed { pack(data) } else { data.to_vec() };
        let n = small.chunks(CHUNK).count();
        for (seq, part) in small.chunks(CHUNK).enumerate() {
            let mut h = json!({"t": "cr", "op": "q", "id": id, "net": net, "seq": seq, "end": seq + 1 == n});
            if packed {
                h["z"] = json!(1);
            }
            if !self.send(peer, h, part) {
                self.st.lock().unwrap().waiting.remove(&id);
                return Err("meshd not reachable".into());
            }
        }
        let got = rx.recv_timeout(TIMEOUT);
        self.st.lock().unwrap().waiting.remove(&id);
        let (body, z) = got.map_err(|_| "no answer".to_string())??;
        let body = if z { unpack(&body, MAX_ANSWER)? } else { body };
        match serde_json::from_slice(&body) {
            Ok(Value::Array(a)) if a.len() == calls => Ok(a),
            _ => Err("the answer is not the list asked for".into()),
        }
    }
}

fn pack(b: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    e.write_all(b).and_then(|_| e.finish()).expect("memory")
}

/// Never more than `most` bytes come out, whatever a stranger packed
fn unpack(b: &[u8], most: usize) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    flate2::read::ZlibDecoder::new(b).take(most as u64 + 1).read_to_end(&mut v).map_err(|e| format!("the packed answer is broken: {e}"))?;
    if v.len() > most {
        return Err("answer too large".into());
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// meshd's side of the socket: an offer comes in, a question goes out, its answer comes back in pieces between
    /// answers that are not ours
    #[test]
    fn asks_over_the_socket_and_takes_only_its_own_answers() {
        let path = std::env::temp_dir().join(format!("lentd-mesh-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).unwrap();
        let m = Mesh::new(path.to_str().unwrap());
        let m2 = m.clone();
        std::thread::spawn(move || m2.run());
        let (mut s, _) = l.accept().unwrap();
        let (h, _) = read_frame(&mut s).unwrap();
        assert_eq!(h, json!({"op": "hello", "kinds": ["cr"]}));
        let peer = |h: Value| json!({"op": "frame", "peer": "aa", "h": h});
        s.write_all(&encode(&peer(json!({"t": "cr", "op": "offer", "nets": {"main": {"h": 77, "b": "x"}}})), b"")).unwrap();
        s.write_all(&encode(&json!({"op": "links", "links": [{"peer": "aa", "rtt_ms": 12.5}]}), b"")).unwrap();
        while m.sharers("main") != [Sharer { peer: "aa".into(), height: 77, rtt_ms: 12.5 }] {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(m.sharers("doge").is_empty());
        let answer = |s: &mut UnixStream, pieces: &mut dyn FnMut(u64) -> Vec<(Value, &'static [u8])>| {
            let (h, blob) = read_frame(s).unwrap();
            let blob = if h["h"]["z"] == 1 { unpack(&blob, 1000).unwrap() } else { blob };
            assert_eq!((h["op"].as_str(), h["peer"].as_str(), h["h"]["net"].as_str()), (Some("send"), Some("aa"), Some("main")));
            assert_eq!(blob, br#"[["getblockhash",[1]]]"#);
            let id = h["h"]["id"].as_u64().unwrap();
            assert!(id > 1 << 45 && id < 1 << 53);
            for (h, b) in pieces(id) {
                s.write_all(&encode(&h, b)).unwrap();
            }
        };
        let ask = || {
            let m = m.clone();
            std::thread::spawn(move || m.ask("aa", "main", &[("getblockhash", json!([1]))]))
        };
        let a = |id: u64, seq: u64, end: bool| json!({"t": "cr", "op": "a", "id": id, "seq": seq, "end": end});
        let t = ask();
        answer(&mut s, &mut |id| {
            vec![(peer(a(1, 0, true)), b"[1]"), (json!({"op": "frame", "peer": "bb", "h": a(id, 0, true)}), b"[2]"), (peer(a(id, 0, false)), br#"[{"r":"#), (peer(a(id, 1, true)), br#""ab"}]"#)]
        });
        assert_eq!(t.join().unwrap(), Ok(vec![json!({"r": "ab"})]));
        // a packed answer in two pieces
        let t = ask();
        let small: &'static [u8] = pack(br#"[{"r":"cd"}]"#).leak();
        let z = |id, seq, end| {
            let mut h = a(id, seq, end);
            h["z"] = json!(1);
            peer(h)
        };
        answer(&mut s, &mut |id| vec![(z(id, 0, false), &small[..5]), (z(id, 1, true), &small[5..])]);
        assert_eq!(t.join().unwrap(), Ok(vec![json!({"r": "cd"})]));
        // a lost piece is an error, never a wrong answer; a link that ends does not leave us waiting
        let t = ask();
        answer(&mut s, &mut |id| vec![(peer(a(id, 0, false)), br#"[{"r":"#), (peer(a(id, 2, true)), br#""ab"}]"#)]);
        assert!(t.join().unwrap().unwrap_err().contains("missing"));
        // who cannot unpack a question gets it plainly at once, and from then on; nothing packed counts from there
        let t = ask();
        let mut no = a(0, 0, true);
        no["err"] = json!("not a batch");
        answer(&mut s, &mut |id| {
            no["id"] = json!(id);
            vec![(peer(no.clone()), b"")]
        });
        answer(&mut s, &mut |id| vec![(peer(a(id, 0, true)), br#"[{"r":"ef"}]"#)]);
        assert_eq!(t.join().unwrap(), Ok(vec![json!({"r": "ef"})]));
        let t = ask();
        answer(&mut s, &mut |id| vec![(z(id, 0, true), small)]);
        assert!(t.join().unwrap().unwrap_err().contains("not asked for"));
        let t = ask();
        answer(&mut s, &mut |_| vec![(json!({"op": "down", "peer": "aa"}), b"")]);
        assert!(t.join().unwrap().unwrap_err().contains("went away"));
        assert!(m.sharers("main").is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_packed_answer_never_grows_beyond_the_limit() {
        let b = vec![b'a'; 100_000];
        assert_eq!(unpack(&pack(&b), b.len()), Ok(b.clone()));
        assert_eq!(unpack(&pack(&b), b.len() - 1), Err("answer too large".into()));
        assert!(unpack(b"[1]", 100).unwrap_err().contains("broken"));
    }
}
