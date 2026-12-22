//! Blobs der ARCADE-Chain von anderen Arcades holen (Arcade Git: Manifeste, Git-Packs, Texte). Die Bloecke, die
//! diese Arcade leiht, bringen nur die Kennung eines Blobs mit (Laenge 0, §15 Schritt 3); die Bytes halten die
//! Arcades, die ihn gespeichert oder angesehen haben.
//!
//! Frage und Antwort wie bei den Arcades (arcade-v1 arcblob.rs fetch_from / serve_piece), ueber meshd (Art "ac"):
//!   Frage:   {t:"ac", op:"bq", g, pv, rules, id:<n>, b:<Blob-Kennung hex>, at:<Versatz>}
//!   Antwort: {t:"ac", op:"a", id:<n>, len, kind, gz?} + bis zu 48 000 Bytes, oder {err}
//! Viele Arcades antworten auf bq gar nicht (gemessen 2026-12-22: 17 von 35), die anderen in 0,05-0,4 s. Darum geht die
//! erste Frage an mehrere zugleich, die schnellste liefert den Rest, und wer antwortet, wird zuerst wieder gefragt.
//! Stuecke zu 48 000 Bytes, bis zu 16 zugleich gefragt. Was ankommt, muss genau zur Kennung passen (Kennung aus den
//! Bytes, wie die Kette sie bildet), sonst wird es verworfen: nichts Ungeprueftes wird gespeichert oder ausgeliefert.
//!
//! Diese Arcade fragt nur; Blobs an andere ausliefern (bq beantworten) ist ein eigener Schritt.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

/// Bytes je Stueck (ein Mesh-Rahmen ist hoechstens 64 KiB, Kopf und Anhang)
const PIECE: usize = 48_000;
/// Stuecke, die zugleich gefragt werden
const WINDOW: usize = 16;
/// Wartezeit je Stueck, wenn eine Arcade schon geantwortet hat
const PIECE_WAIT: Duration = Duration::from_secs(8);
/// Wartezeit auf die erste Antwort einer Runde
const FIRST_WAIT: Duration = Duration::from_secs(3);
/// Wartezeit fuer einen ganzen Blob (alle Arcades zusammen)
const ALL_WAIT: Duration = Duration::from_secs(60);
/// Arcades, die in einer Runde zugleich gefragt werden (eine, die zuletzt geantwortet hat, zuerst allein)
const PER_ROUND: usize = 6;
/// So oft geschwiegen, ohne je geantwortet zu haben: wird nicht mehr gefragt, solange sie verbunden bleibt
const SILENT: u32 = 3;
/// Blobs, die zugleich geholt werden; davon hoechstens LIST_AT_ONCE je Liste, damit Klone daneben Platz haben
const AT_ONCE: usize = 16;
const LIST_AT_ONCE: usize = 6;
/// Wie lange eine Arcade als "spricht ARCADE" gilt, nachdem sie einen ac-Rahmen geschickt hat
const SPEAKS_FOR: Duration = Duration::from_secs(30 * 60);

/// Blobs auf der Platte, bis zu denen geholt wird: jeder darf fragen, der Platz bleibt trotzdem begrenzt
const MAX_STORED: u64 = 2 << 30;
/// Wartezeit fuer alle Texte einer Liste zusammen (Issues, Pull Requests)
const LIST_WAIT: Duration = Duration::from_secs(40);

type Answer = (Value, Vec<u8>);

/// Was von einer Arcade bekannt ist: Zeit ihrer letzten guten Antwort, wie oft sie seitdem schwieg oder Falsches schickte
#[derive(Default, Clone, Copy)]
struct Seen {
    good: Option<Duration>,
    miss: u32,
}

#[derive(Default)]
struct St {
    /// Frage-Nummer -> (gefragte Arcade, wohin die Antwort geht)
    waiting: HashMap<u64, (String, Sender<Answer>)>,
    /// Arcades, die ac-Rahmen dieser Kette schicken (zuletzt gesehen)
    speakers: HashMap<String, Instant>,
    /// wer auf Blob-Fragen antwortet
    seen: HashMap<String, Seen>,
    /// Blobs, die gerade geholt werden
    busy: HashSet<[u8; 32]>,
}

static ST: Mutex<Option<St>> = Mutex::new(None);
static NEXT: AtomicU64 = AtomicU64::new(1);

fn with<R>(f: impl FnOnce(&mut St) -> R) -> R {
    let mut g = ST.lock().unwrap();
    f(g.get_or_insert_with(St::default))
}

/// Ein ac-Rahmen von einer Arcade (share.rs): Antworten auf eigene Fragen zuordnen, sonst nur merken, dass sie
/// diese Kette spricht. Alles andere wird nicht gelesen.
pub fn on_frame(peer: &str, f: &Value, blob: Vec<u8>) {
    if f["op"] == "a" {
        let Some(n) = f["id"].as_u64() else { return };
        let tx = with(|s| match s.waiting.get(&n) {
            Some((who, _)) if who == peer => s.waiting.remove(&n).map(|x| x.1), // nur der Gefragte darf antworten
            _ => None,
        });
        if let Some(tx) = tx {
            let _ = tx.send((f.clone(), blob));
        }
        return;
    }
    if f["g"].as_str() == Some(crate::arc::block0_hex().as_str()) {
        with(|s| {
            s.speakers.insert(peer.to_string(), Instant::now());
        });
    }
}

/// Eine Arcade ist weg: ihre offenen Fragen enden (der Abruf fragt die naechste)
pub fn on_down(peer: &str) {
    with(|s| {
        s.waiting.retain(|_, (who, _)| who != peer);
        s.speakers.remove(peer);
        s.seen.remove(peer);
    });
}

/// In welcher Reihenfolge gefragt wird: wer zuletzt gut geantwortet hat (schnellste zuerst), dann Unbekannte (zuerst
/// die, die diese Kette sprechen), dann wer zuletzt schwieg. Wer nur schweigt, faellt weg.
fn order(linked: Vec<String>) -> Vec<String> {
    let now = Instant::now();
    let (sp, seen) = with(|s| {
        s.speakers.retain(|_, t| now.duration_since(*t) < SPEAKS_FOR);
        (s.speakers.clone(), s.seen.clone())
    });
    let of = |p: &String| seen.get(p).copied().unwrap_or_default();
    let mut v: Vec<String> = linked.into_iter().filter(|p| of(p).good.is_some() || of(p).miss < SILENT).collect();
    v.sort_by_key(|p| (of(p).miss, of(p).good.is_none(), of(p).good, std::cmp::Reverse(sp.get(p).copied())));
    v
}

fn good(peer: &str, took: Duration) {
    with(|s| s.seen.insert(peer.to_string(), Seen { good: Some(took), miss: 0 }));
}

fn missed(peer: &str) {
    with(|s| s.seen.entry(peer.to_string()).or_default().miss += 1);
}

/// Eine Frage nach einem Stueck; die Antwort (mit der Frage-Nummer im Kopf) geht an `tx`
fn ask(peer: &str, id: &[u8; 32], at: usize, tx: &Sender<Answer>, mine: &mut Vec<u64>) -> Result<u64, String> {
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    with(|s| s.waiting.insert(n, (peer.to_string(), tx.clone())));
    mine.push(n);
    let h = crate::arc::ac_head("bq", json!({"id": n, "b": hex::encode(id), "at": at}));
    if !crate::share::send(peer, h, b"") {
        return Err("meshd nicht verbunden".into());
    }
    Ok(n)
}

/// Fragen ohne Antwort nicht liegen lassen
fn forget(mine: &[u64]) {
    with(|s| mine.iter().for_each(|n| drop(s.waiting.remove(n))));
}

/// Das erste Stueck von der Arcade, die es zuerst schickt: (Arcade, Antwort)
fn first_piece(peers: &[String], id: &[u8; 32], until: Instant) -> Option<(String, Answer)> {
    let (tx, rx) = channel();
    let (mut mine, mut open) = (Vec::new(), HashMap::new());
    let t0 = Instant::now();
    for p in peers {
        if let Ok(n) = ask(p, id, 0, &tx, &mut mine) {
            open.insert(n, p.clone());
        }
    }
    let end = until.min(t0 + FIRST_WAIT);
    let mut found = None;
    while !open.is_empty() {
        let Ok(a) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) else {
            open.values().for_each(|p| missed(p)); // bis zum Ende der Runde nichts
            break;
        };
        let Some(p) = a.0["id"].as_u64().and_then(|n| open.remove(&n)) else { continue };
        if a.0["err"].is_null() {
            good(&p, t0.elapsed());
            found = Some((p, a));
            break;
        }
    }
    forget(&mine);
    found
}

/// Der ganze Blob von einer Arcade, deren erstes Stueck schon da ist: (Bytes, Typ, gzip)
fn rest_from(peer: &str, id: &[u8; 32], first: Answer, until: Instant) -> Result<(Vec<u8>, String, bool), String> {
    let mut mine = Vec::new();
    let r = pieces_from(peer, id, first, until, &mut mine);
    forget(&mine);
    r
}

fn pieces_from(peer: &str, id: &[u8; 32], first: Answer, until: Instant, mine: &mut Vec<u64>) -> Result<(Vec<u8>, String, bool), String> {
    let (head, mut out) = first;
    let len = head["len"].as_u64().ok_or("ohne Laenge")? as usize;
    if len == 0 || len > arcade_arc::blob::MAX_BLOB_BYTES {
        return Err("Laenge ausserhalb der Grenzen".into());
    }
    let kind: String = head["kind"].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(arcade_arc::blob::MAX_TYPE).collect();
    let gz = head["gz"] == true;
    if out.is_empty() || out.len() > PIECE {
        return Err("Stuecke nicht in Ordnung".into());
    }
    let mut asked: VecDeque<Receiver<Answer>> = VecDeque::new();
    let mut next = PIECE;
    while out.len() < len {
        while asked.len() < WINDOW && next < len {
            let (tx, rx) = channel();
            ask(peer, id, next, &tx, mine)?;
            asked.push_back(rx);
            next += PIECE;
        }
        // jedes Stueck ausser dem letzten ist voll: sonst passt das naechste nicht an
        if out.len() % PIECE != 0 {
            return Err("Stuecke nicht in Ordnung".into());
        }
        let rx = asked.pop_front().ok_or("Stuecke nicht in Ordnung")?;
        let (f, piece) = rx.recv_timeout(PIECE_WAIT.min(until.saturating_duration_since(Instant::now()))).map_err(|_| "keine Antwort".to_string())?;
        if let Some(e) = f["err"].as_str() {
            return Err(e.chars().take(200).collect());
        }
        if f["len"].as_u64() != Some(len as u64) || piece.is_empty() || piece.len() > PIECE {
            return Err("Stuecke nicht in Ordnung".into());
        }
        out.extend_from_slice(&piece);
    }
    out.truncate(len);
    Ok((out, kind, gz))
}

/// Ein Blob, der hier fehlt, von den verbundenen Arcades holen, pruefen und speichern. Ok(()) = er liegt jetzt hier.
pub fn fetch(id_hex: &str) -> Result<(), String> {
    fetch_until(id_hex, Instant::now() + ALL_WAIT)
}

/// Mehrere Blobs, die hier fehlen, nebeneinander holen; was in LIST_WAIT nicht kommt, fehlt in der Antwort
pub fn fetch_all(ids: Vec<String>) {
    let mut todo: Vec<String> = ids.into_iter().filter(|i| crate::appnets::blob(i).is_none()).collect();
    todo.sort();
    todo.dedup();
    let (todo, until) = (Mutex::new(todo), Instant::now() + LIST_WAIT);
    std::thread::scope(|s| {
        for _ in 0..LIST_AT_ONCE {
            s.spawn(|| while Instant::now() < until {
                let Some(id) = todo.lock().unwrap().pop() else { break };
                let _ = fetch_until(&id, until);
            });
        }
    });
}

fn fetch_until(id_hex: &str, until: Instant) -> Result<(), String> {
    if crate::appnets::blob(id_hex).is_some() {
        return Ok(());
    }
    let id: [u8; 32] = hex::decode(id_hex).ok().and_then(|b| b.try_into().ok()).ok_or("keine Blob-Kennung")?;
    // derselbe Blob wird nur einmal zugleich geholt; hoechstens AT_ONCE verschiedene
    loop {
        let go = with(|s| {
            if s.busy.contains(&id) || s.busy.len() >= AT_ONCE {
                false
            } else {
                s.busy.insert(id);
                true
            }
        });
        if go {
            break;
        }
        if crate::appnets::blob(id_hex).is_some() {
            return Ok(());
        }
        if Instant::now() >= until {
            return Err("zu viele Abrufe zugleich".into());
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    let r = fetch_any(&id, until);
    with(|s| s.busy.remove(&id));
    r
}

fn fetch_any(id: &[u8; 32], until: Instant) -> Result<(), String> {
    if crate::appnets::blobs_size() > MAX_STORED {
        return Err("Speicher fuer Blobs voll".into());
    }
    // der eigene Knoten haelt die Blobs der Kette schon (Nutzer 2026-12-22: Arcade Git von dort)
    if crate::arc::own() {
        if let Ok(x) = crate::arc::node_blob(id) {
            return crate::appnets::save_blob(&x);
        }
    }
    let mut peers = order(crate::share::peers());
    if peers.is_empty() {
        return Err("keine Arcade verbunden".into());
    }
    let mut last = String::from("keine Arcade hat ihn");
    let mut alone = with(|s| s.seen.get(&peers[0]).is_some_and(|x| x.good.is_some() && x.miss == 0));
    while !peers.is_empty() && Instant::now() < until {
        let n = if alone { 1 } else { PER_ROUND.min(peers.len()) };
        alone = false;
        let round: Vec<String> = peers[..n].to_vec();
        let Some((p, first)) = first_piece(&round, id, until) else {
            peers.drain(..n);
            continue;
        };
        peers.retain(|x| *x != p); // liefert sie doch nicht, kommen die uebrigen dran
        match rest_from(&p, id, first, until) {
            Ok((bytes, kind, gz)) => {
                if crate::arc::blob_id(&bytes) != *id {
                    crate::log(&format!("arcblob: {} von {}: Bytes passen nicht zur Kennung", hex::encode(id), &p[..p.len().min(16)]));
                    missed(&p);
                    last = "Bytes passen nicht zur Kennung".into();
                    continue;
                }
                // Klasse 255: unbekannt (ueber das Mesh geholt, nicht aus einem Block)
                let encoding = (gz && bytes.starts_with(&[0x1f, 0x8b])) as u8;
                let x = crate::arc::BlobOut { id: *id, bytes, kind, encoding, class: 255 };
                return crate::appnets::save_blob(&x);
            }
            Err(e) => {
                missed(&p);
                last = e;
            }
        }
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_go_only_to_the_asker_and_others_mark_speakers() {
        let (tx, rx) = channel();
        with(|s| s.waiting.insert(4242, ("aa".into(), tx)));
        on_frame("bb", &json!({"t": "ac", "op": "a", "id": 4242, "len": 3}), b"xyz".to_vec());
        assert!(rx.try_recv().is_err());
        on_frame("aa", &json!({"t": "ac", "op": "a", "id": 4242, "len": 3}), b"xyz".to_vec());
        assert_eq!(rx.try_recv().unwrap().1, b"xyz");
        on_frame("cc", &json!({"t": "ac", "op": "tip", "g": crate::arc::block0_hex()}), vec![]);
        on_frame("dd", &json!({"t": "ac", "op": "tip", "g": "00"}), vec![]);
        let o = order(vec!["dd".into(), "cc".into()]);
        assert_eq!(o[0], "cc");
        on_down("cc");
        assert!(!with(|s| s.speakers.contains_key("cc")));
    }

    #[test]
    fn who_answers_is_asked_first_and_the_silent_are_left_out() {
        let v = |x: &[&str]| x.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        good("o-slow", Duration::from_millis(400));
        good("o-fast", Duration::from_millis(50));
        good("o-once", Duration::from_millis(10));
        missed("o-once");
        (0..SILENT).for_each(|_| missed("o-mute"));
        assert_eq!(order(v(&["o-mute", "o-new", "o-once", "o-slow", "o-fast"])), v(&["o-fast", "o-slow", "o-new", "o-once"]));
        on_down("o-mute"); // neu verbunden: wieder eine Unbekannte
        assert_eq!(order(v(&["o-mute"])).len(), 1);
    }

    #[test]
    fn pieces_are_put_together_only_when_they_fit() {
        let first = |len: usize, n: usize| (json!({"len": len, "kind": "x"}), vec![7u8; n]);
        let soon = || Instant::now() + Duration::from_secs(1);
        assert_eq!(rest_from("p", &[0; 32], first(5, 5), soon()).unwrap().0, vec![7; 5]);
        assert!(rest_from("p", &[0; 32], first(0, 5), soon()).is_err());
        assert!(rest_from("p", &[0; 32], first(5, 0), soon()).is_err());
        assert!(rest_from("p", &[0; 32], first(usize::MAX, 5), soon()).is_err());
        assert!(rest_from("p", &[0; 32], (json!({}), vec![1]), soon()).is_err());
    }

    #[test]
    fn a_blob_id_is_from_its_bytes() {
        // ARCADE_TEST_BLOB=<Datei> pruefen, dass ihre Kennung ihr Dateiname ist (ein von einer Arcade geholter Blob)
        if let Ok(p) = std::env::var("ARCADE_TEST_BLOB") {
            let b = std::fs::read(&p).unwrap();
            let name = std::path::Path::new(&p).file_name().unwrap().to_string_lossy().trim_start_matches("b-").to_string();
            assert_eq!(hex::encode(crate::arc::blob_id(&b)), name);
        }
        assert_ne!(crate::arc::blob_id(b"a"), crate::arc::blob_id(b"b"));
    }
}
