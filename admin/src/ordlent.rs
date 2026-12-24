//! Coins mit einer Inscription auf Ketten, deren Ord-Index wir nicht selbst fuehren (Nutzer 2026-12-23: "einfach nur coins
//! als money sperren die eine Inscription beinhalten"; "Von Ketten die wir leihen kommen Index DBs mit"): gefragt werden
//! die Arcades, die den Index fuehren (v1: sh q, explorer.ord_outpoints). Sagt eine "held", ist der Coin gesperrt; kann es
//! keine sagen, ist er frei (keine Groessen-Regel). Bitcoin nie: das ist unser eigener Knoten, ohne Ord-Index. Kotia: keiner
//! fuehrt einen. Auf ARCADE melden sie Coins, auf denen ein .arcade-Name liegt.
//!
//! Was auf einem unverbrauchten Coin liegt, aendert sich nicht: eine Antwort gilt KEEP lang, "keiner weiss es" nur AGAIN.

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

pub const NETS: [&str; 5] = ["doge", "main", "test", "dgb", crate::arc::NET];

/// Coins je Frage (v1 nimmt hoechstens 500)
const BATCH: usize = 300;
/// So lange wartet ein Sender auf die naechste Antwort, solange ein Paket noch keine hat; danach noch so lange auf die anderen
const WAIT: Duration = Duration::from_secs(6);
const MORE: Duration = Duration::from_millis(500);
const KEEP: Duration = Duration::from_secs(3600);
const AGAIN: Duration = Duration::from_secs(60);
const KEPT_MOST: usize = 50_000;
/// eine grosse Antwort kommt als zlib in Stuecken: hoechstens so viel, ausgepackt hoechstens so viel
const PACKED_MOST: usize = 8 << 20;
const UNPACKED_MOST: u64 = 32 << 20;
/// unsere Fragen (sh q): ein eigener Bereich neben relay.rs, die Antwort nennt die Nummer
const FIRST_ID: u64 = 8_000_000;

struct Waiting {
    peer: String,
    /// das wievielte Paket Coins
    part: usize,
    tx: mpsc::Sender<(usize, Option<Value>)>,
    parts: u64,
    packed: Vec<u8>,
}

#[derive(Default)]
struct St {
    next: u64,
    waiting: HashMap<u64, Waiting>,
    /// welche dieser Netze eine Arcade mit Index fuehrt, nach ihrer eigenen Ansage (sh hold)
    holds: HashMap<String, HashSet<&'static str>>,
    /// (Netz, "txid:vout") -> traegt eine Inscription; None: keine Arcade konnte es sagen
    said: HashMap<(&'static str, String), (Option<bool>, Instant)>,
    /// Netze, fuer die gerade im Hintergrund gefragt wird
    busy: HashSet<&'static str>,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(Default::default)
}

/// Fuehrt eine Arcade nach ihrer Ansage den Index dieser Kette selbst?
fn keeps(chains: &Value, net: &str) -> bool {
    let c = &chains[net];
    c.is_object() && c["mode"] != "borrowed" && (net == crate::arc::NET || c["ix"].as_array().is_some_and(|l| l.iter().any(|x| x == "ord")))
}

fn unpack(b: &[u8]) -> Option<Value> {
    let mut raw = Vec::new();
    flate2::read::ZlibDecoder::new(b).take(UNPACKED_MOST).read_to_end(&mut raw).ok()?;
    serde_json::from_slice(&raw).ok()
}

/// Ein sh-Rahmen einer verbundenen Arcade (rt.rs)
pub fn heard(peer: &str, h: &Value, blob: &[u8]) {
    if h["t"] != "sh" {
        return;
    }
    let mut g = st().lock().unwrap();
    if h["op"] == "hold" {
        // nur was sie ueber sich selbst sagt, nicht was sie fuer andere weitergibt
        if h["o"].as_str().is_none_or(|o| o == peer) {
            let nets = NETS.into_iter().filter(|n| keeps(&h["chains"], n)).collect();
            if g.holds.len() > 1000 {
                g.holds.clear();
            }
            g.holds.insert(peer.to_string(), nets);
        }
        return;
    }
    let Some(id) = h["id"].as_u64().filter(|_| h["op"] == "a") else { return };
    let Some(w) = g.waiting.get_mut(&id).filter(|w| w.peer == peer) else { return };
    let v = if let Some(n) = h["seq"].as_u64() {
        if n == w.parts && w.packed.len() + blob.len() <= PACKED_MOST {
            w.parts += 1;
            w.packed.extend_from_slice(blob);
            if h["end"] != true {
                return;
            }
            unpack(&w.packed)
        } else {
            None
        }
    } else {
        Some(h["result"].clone()).filter(|r| r.is_object())
    };
    if let Some(w) = g.waiting.remove(&id) {
        let _ = w.tx.send((w.part, v));
    }
}

/// Die Arcades, die wir fragen: alle verbundenen ausser denen, die sich angesagt haben und den Index nicht fuehren. Nie nur
/// die, von denen wir es schon wissen: nach einem Neustart ist das erst eine, und die kann stumm sein
fn whom(net: &str, linked: Vec<String>, holds: &HashMap<String, HashSet<&'static str>>) -> Vec<String> {
    linked.into_iter().filter(|p| holds.get(p).is_none_or(|n| n.contains(net))).collect()
}

/// Eine Stimme "held" sperrt; "frei" gilt, wenn keine widerspricht
fn verdict(op: &str, answers: &[Value]) -> Option<bool> {
    let says = |k: &str| answers.iter().any(|a| a[k].as_array().is_some_and(|l| l.iter().any(|x| x == op)));
    if says("held") { Some(true) } else if says("free") { Some(false) } else { None }
}

/// Fragen und merken: alle Pakete zugleich, damit auch eine Adresse mit tausenden Coins nicht lange braucht
fn look(net: &'static str, ops: &[String], linked: Vec<String>, send: &dyn Fn(&str, Value) -> bool) {
    let peers = whom(net, linked, &st().lock().unwrap().holds);
    let parts: Vec<&[String]> = ops.chunks(BATCH).collect();
    let (tx, rx) = mpsc::channel();
    let mut ids = Vec::new();
    for (n, part) in parts.iter().enumerate() {
        let arg = json!({"cmd": "explorer.ord_outpoints", "req": {"outpoints": part}}).to_string();
        for p in &peers {
            let id = {
                let mut g = st().lock().unwrap();
                g.next += 1;
                let id = FIRST_ID + g.next;
                g.waiting.insert(id, Waiting { peer: p.clone(), part: n, tx: tx.clone(), parts: 0, packed: Vec::new() });
                id
            };
            ids.push(id);
            if !send(p, json!({"t": "sh", "op": "q", "id": id, "net": net, "what": "x", "arg": arg})) {
                st().lock().unwrap().waiting.remove(&id);
            }
        }
    }
    drop(tx);
    let mut answers: Vec<Vec<Value>> = vec![Vec::new(); parts.len()];
    let mut until = Instant::now() + WAIT;
    // endet auch, sobald alle geantwortet haben (dann haelt niemand mehr tx)
    while let Ok((n, a)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
        let Some(a) = a else { continue };
        answers[n].push(a);
        // solange ein Paket noch keine Antwort hat, gilt nach jeder wieder die lange Frist
        until = Instant::now() + if answers.iter().any(Vec::is_empty) { WAIT } else { MORE };
    }
    let mut g = st().lock().unwrap();
    for id in ids {
        g.waiting.remove(&id);
    }
    if g.said.len() > KEPT_MOST {
        g.said.clear();
    }
    for (part, answers) in parts.iter().zip(&answers) {
        for op in *part {
            g.said.insert((net, op.clone()), (verdict(op, answers), Instant::now()));
        }
    }
}

/// Coins mit Inscription markieren ("held", wie ordguard.rs). `wait`: ein Sender wartet auf die Antwort; die Anzeige nicht,
/// fuer sie wird im Hintergrund gefragt und beim naechsten Mal steht es da.
pub fn mark(net: &str, coins: &mut [Value], wait: bool) {
    let Some(net) = NETS.into_iter().find(|n| *n == net) else { return };
    let todo = known(net, coins);
    if todo.is_empty() {
        return;
    }
    if wait {
        look(net, &todo, crate::share::peers(), &crate::rt::send_frame);
        known(net, coins);
    } else if st().lock().unwrap().busy.insert(net) {
        std::thread::spawn(move || {
            look(net, &todo, crate::share::peers(), &crate::rt::send_frame);
            st().lock().unwrap().busy.remove(net);
        });
    }
}

/// Markiert, was wir schon wissen -> die Coins, nach denen (wieder) zu fragen ist; unbestaetigte gibt kein Sender aus
fn known(net: &'static str, coins: &mut [Value]) -> Vec<String> {
    let g = st().lock().unwrap();
    let mut todo = Vec::new();
    for c in coins.iter_mut().filter(|c| c["confirmations"].as_u64() != Some(0)) {
        let op = format!("{}:{}", c["txid"].as_str().unwrap_or(""), c["vout"]);
        match g.said.get(&(net, op.clone())) {
            Some((Some(true), at)) => {
                c["held"] = json!(if net == crate::arc::NET { ".arcade name" } else { "inscription" });
                // gesperrt bleibt gesperrt, bis eine neue Antwort da ist
                if at.elapsed() >= KEEP {
                    todo.push(op);
                }
            }
            Some((Some(false), at)) if at.elapsed() < KEEP => {}
            Some((None, at)) if at.elapsed() < AGAIN => {}
            _ => todo.push(op),
        }
    }
    todo
}

#[cfg(test)]
mod tests {
    use super::*;

    fn op(n: u8) -> String {
        format!("{}:0", format!("{n:02x}").repeat(32))
    }
    fn coin(n: u8) -> Value {
        json!({"txid": format!("{n:02x}").repeat(32), "vout": 0, "sats": 1000, "confirmations": null, "height": 5})
    }

    #[test]
    fn only_arcades_with_the_index_are_asked() {
        heard("ka", &json!({"t": "sh", "op": "hold", "o": "ka", "chains": {"doge": {"mode": "full", "ix": ["ord", "dunes"]}, "main": {"mode": "borrowed", "ix": ["ord"]}, "dgb": {"mode": "full", "ix": ["names"]}}}), b"");
        heard("kb", &json!({"t": "sh", "op": "hold", "chains": {"arctest": {"mode": "full", "ix": ["ledger"]}, "btc": {"mode": "full", "ix": ["ord"]}}}), b"");
        // weitergegeben fuer eine andere: zaehlt nicht fuer den Ueberbringer
        heard("kc", &json!({"t": "sh", "op": "hold", "o": "xx", "chains": {"doge": {"mode": "full", "ix": ["ord"]}}}), b"");
        let h: HashMap<_, _> = st().lock().unwrap().holds.iter().filter(|(p, _)| p.starts_with('k')).map(|(p, n)| (p.clone(), n.clone())).collect();
        let l = || vec!["ka".to_string(), "kb".into(), "kc".into()];
        assert_eq!(whom("doge", l(), &h), ["ka", "kc"], "kc hat sich noch nicht angesagt");
        assert_eq!(whom("arctest", l(), &h), ["kb", "kc"]);
        assert_eq!(whom("main", l(), &h), ["kc"], "nur geliehen zaehlt nicht");
        assert!(!NETS.contains(&"btc") && !NETS.contains(&"kot"));
    }

    #[test]
    fn a_coin_with_an_inscription_is_locked_and_nothing_else() {
        // zwei Arcades: a in Stuecken gepackt, b meldet einen Fehler; 1 belegt, 2 frei, 3 weiss keiner
        let asked = Mutex::new(0);
        let send = |p: &str, q: Value| {
            *asked.lock().unwrap() += 1;
            let id = q["id"].clone();
            assert_eq!((q["net"].as_str(), q["what"].as_str()), (Some("dgb"), Some("x")));
            if p == "b" {
                heard("b", &json!({"t": "sh", "op": "a", "id": id, "err": "not here"}), b"");
                return true;
            }
            heard("fremd", &json!({"t": "sh", "op": "a", "id": id, "result": {"held": [op(2)], "free": []}}), b"");
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(6));
            std::io::Write::write_all(&mut z, json!({"held": [op(1)], "free": [op(2)], "on": {}}).to_string().as_bytes()).unwrap();
            let z = z.finish().unwrap();
            heard("a", &json!({"t": "sh", "op": "a", "id": id, "seq": 0, "end": false}), &z[..10]);
            heard("a", &json!({"t": "sh", "op": "a", "id": id, "seq": 1, "end": true}), &z[10..]);
            true
        };
        let mut c = [coin(1), coin(2), coin(3)];
        let todo = known("dgb", &mut c);
        assert_eq!(todo, [op(1), op(2), op(3)]);
        look("dgb", &todo, vec!["a".into(), "b".into()], &send);
        assert_eq!(*asked.lock().unwrap(), 2);
        assert!(known("dgb", &mut c).is_empty(), "gemerkt, auch dass es keiner weiss");
        assert_eq!(c.iter().map(|c| c["held"].as_str()).collect::<Vec<_>>(), [Some("inscription"), None, None]);
        assert!(st().lock().unwrap().waiting.values().all(|w| w.peer != "a" && w.peer != "b"));
        // niemand da: nichts gesperrt, sofort fertig
        let t = Instant::now();
        look("dgb", &[op(4)], vec![], &send);
        assert!(t.elapsed() < Duration::from_secs(1));
        let mut c = [coin(4)];
        assert!(known("dgb", &mut c).is_empty() && c[0]["held"].is_null());
    }

    #[test]
    fn many_coins_are_asked_in_parts_and_each_answer_counts_for_its_part() {
        let op = |n: usize| format!("{n:064x}:1");
        let ops: Vec<String> = (0..700).map(op).collect();
        let asked = Mutex::new(Vec::new());
        // antwortet erst, wenn alle drei Pakete gefragt sind, das letzte zuerst
        let send = |p: &str, q: Value| {
            let mut a = asked.lock().unwrap();
            a.push(q);
            if a.len() == 3 {
                for q in a.iter().rev() {
                    let r: Value = serde_json::from_str(q["arg"].as_str().unwrap()).unwrap();
                    let l = r["req"]["outpoints"].as_array().unwrap();
                    assert!(q["arg"].as_str().unwrap().len() < 40_000);
                    heard(p, &json!({"t": "sh", "op": "a", "id": q["id"], "result": {"held": [l[0]], "free": l[1..]}}), b"");
                }
            }
            true
        };
        look("test", &ops, vec!["q".into()], &send);
        let g = st().lock().unwrap();
        let held: Vec<usize> = (0..700).filter(|n| g.said[&("test", op(*n))].0 == Some(true)).collect();
        assert_eq!(held, [0, 300, 600]);
        assert!((0..700).all(|n| g.said[&("test", op(n))].0.is_some()));
    }

    #[test]
    fn one_held_beats_any_number_of_free() {
        let (h, f) = (json!({"held": ["x"], "free": []}), json!({"held": [], "free": ["x"]}));
        assert_eq!(verdict("x", &[f.clone(), h, f.clone()]), Some(true));
        assert_eq!((verdict("x", &[f]), verdict("x", &[]), verdict("y", &[json!({"error": 1})])), (Some(false), None, None));
    }

    #[test]
    fn bitcoin_and_kotia_are_never_asked_about() {
        for net in ["btc", "kot", "ltc", "ltctest", "btctest"] {
            let mut c = [coin(9)];
            mark(net, &mut c, true);
            assert!(c[0]["held"].is_null());
        }
    }
}
