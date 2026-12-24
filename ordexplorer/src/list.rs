//! Je Kette die sichtbaren Inschriften (ord: nicht "hidden", also Bilder, Video, Ton, 3D, HTML ...), mit Art, Nummer und
//! Block. chaind liefert sie rueckwaerts in Stuecken (ord_media). Das Neue wird bei jedem Block gelesen, das Alte in Ruhe
//! im Hintergrund; bis dahin fehlt am Ende der Liste etwas (`filling`).
//!
//! Auf der Platte liegt ein Protokoll, eine Zeile je Schritt: "+ ..." eine Inschrift, "- <n>" alles ab Sequenznummer n
//! faellt weg (Reorg), "o <n>" das Alte ist ab n gelesen (0 = fertig). Beim Start wird es gelesen und aufgeraeumt.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::node::{Node, NodeErr};

const PAUSE: Duration = Duration::from_secs(10);
/// so viele Bloecke werden bei jedem neuen Block noch einmal angesehen (Reorg)
const AGAIN: u32 = 60;

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub seq: u32,
    pub number: i32,
    pub h: u32,
    pub time: u32,
    pub txid: [u8; 32],
    pub index: u32,
    /// Nummer in State::types
    pub ty: u16,
}

fn unhex(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

impl Row {
    pub fn id(&self) -> String {
        let mut s: String = self.txid.iter().map(|b| format!("{b:02x}")).collect();
        s.push_str(&format!("i{}", self.index));
        s
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Image,
    Video,
    Audio,
    Model,
    Html,
    Text,
    Other,
}

impl Kind {
    pub fn of(content_type: &str) -> Kind {
        let t = content_type.trim().to_ascii_lowercase();
        let base = t.split(';').next().unwrap_or("").trim();
        match base {
            "text/html" | "application/xhtml+xml" => Kind::Html,
            "application/json" | "application/yaml" | "application/x-javascript" | "application/javascript" | "application/pgp-signature" => Kind::Text,
            _ => match base.split('/').next().unwrap_or("") {
                "image" => Kind::Image,
                "video" => Kind::Video,
                "audio" => Kind::Audio,
                "model" => Kind::Model,
                "text" => Kind::Text,
                _ => Kind::Other,
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Image => "image",
            Kind::Video => "video",
            Kind::Audio => "audio",
            Kind::Model => "3d",
            Kind::Html => "html",
            Kind::Text => "text",
            Kind::Other => "other",
        }
    }
}

#[derive(Default)]
pub struct State {
    /// neueste vorn; das Alte kommt hinten dazu
    rows: VecDeque<Row>,
    pub types: Vec<(String, &'static str)>,
    /// das Alte ist ab hier gelesen; None = noch gar nichts, 0 = alles
    pub old: Option<u32>,
    pub tip: u32,
    /// zaehlt mit, sobald sich etwas aendert (merken der Antworten)
    pub gen: u64,
    /// zaehlt Reorgs (gemerkte Inschriften)
    pub cuts: u64,
    pub problem: Option<String>,
    /// (Hoehe, neueste Sequenznummer damals), aufsteigend
    marks: Vec<(u32, u32)>,
}

impl State {
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    /// neueste zuerst
    pub fn rows(&self) -> impl DoubleEndedIterator<Item = &Row> {
        self.rows.iter()
    }

    pub fn type_of(&self, r: &Row) -> &str {
        &self.types[r.ty as usize].0
    }

    pub fn kind_of(&self, r: &Row) -> &'static str {
        self.types[r.ty as usize].1
    }

    fn type_no(&mut self, t: &str) -> u16 {
        let t: String = t.chars().filter(|c| !c.is_control()).take(80).collect();
        if let Some(i) = self.types.iter().position(|x| x.0 == t) {
            return i as u16;
        }
        // jeder kann beliebige Typen erfinden: irgendwann ist Schluss
        if self.types.len() >= 5_000 {
            return self.type_no("application/octet-stream");
        }
        let kind = Kind::of(&t).name();
        self.types.push((t, kind));
        self.types.len() as u16 - 1
    }

    fn from_json(&mut self, v: &Value) -> Option<Row> {
        let (t, i) = v["id"].as_str()?.split_once('i')?;
        Some(Row { seq: v["sequence"].as_u64()? as u32, number: v["number"].as_i64()? as i32, h: v["height"].as_u64()? as u32, time: v["timestamp"].as_u64()? as u32,
            txid: unhex(t)?, index: i.parse().ok()?, ty: self.type_no(v["type"].as_str().unwrap_or("")) })
    }

    fn line(&self, r: &Row) -> String {
        format!("+ {} {} {} {} {} {}\n", r.seq, r.number, r.h, r.time, r.id(), self.type_of(r))
    }

    /// Eine Zeile des Protokolls; false = unlesbar
    fn take_line(&mut self, line: &str) -> bool {
        let row = |s: &mut State, rest: &str| -> Option<()> {
            let mut w = rest.splitn(6, ' ');
            let mut num = || w.next()?.parse::<i64>().ok();
            let (seq, number, h, time) = (num()? as u32, num()? as i32, num()? as u32, num()? as u32);
            let (t, i) = w.next()?.split_once('i')?;
            let r = Row { seq, number, h, time, txid: unhex(t)?, index: i.parse().ok()?, ty: s.type_no(w.next().unwrap_or("")) };
            // Reihenfolge im Protokoll: Neues aufsteigend, Altes absteigend
            if s.rows.front().is_none_or(|f| f.seq < seq) {
                s.rows.push_front(r);
            } else if s.rows.back().is_some_and(|b| b.seq > seq) {
                s.rows.push_back(r);
            } else {
                return None;
            }
            Some(())
        };
        match line.split_at_checked(2) {
            Some(("+ ", rest)) => row(self, rest).is_some(),
            Some(("- ", n)) => n.parse().map(|n| self.cut(n)).is_ok(),
            Some(("o ", n)) => n.parse().map(|n| self.old = Some(n)).is_ok(),
            _ => false,
        }
    }

    /// Alles ab dieser Sequenznummer weg
    fn cut(&mut self, seq: u32) {
        while self.rows.front().is_some_and(|r| r.seq >= seq) {
            self.rows.pop_front();
        }
    }

    /// Der neu gelesene Anfang (neueste zuerst, alles ab `from`): die Zeilen fuers Protokoll, "" = nichts Neues
    fn renew(&mut self, from: u32, fresh: Vec<Row>) -> String {
        let known = self.rows.iter().take_while(|r| r.seq >= from).count();
        let same = known <= fresh.len() && self.rows.iter().take(known).eq(fresh[fresh.len() - known..].iter());
        let mut out = String::new();
        let new = if same {
            fresh.len() - known
        } else {
            out.push_str(&format!("- {from}\n"));
            self.cut(from);
            self.cuts += 1;
            fresh.len()
        };
        for r in fresh.into_iter().take(new).rev() {
            out.push_str(&self.line(&r));
            self.rows.push_front(r);
        }
        out
    }
}

pub struct List {
    pub id: &'static str,
    pub name: &'static str,
    /// Anfang der Methoden fuer Token, Namen, Karten
    pub protocols: [&'static str; 3],
    pub node: Node,
    log: PathBuf,
    st: RwLock<State>,
}

fn told(e: NodeErr) -> String {
    e.1
}

impl List {
    pub fn open(dir: &Path, id: &'static str, name: &'static str, protocols: [&'static str; 3], node: Node) -> Result<List, String> {
        let l = List { id, name, protocols, node, log: dir.join(format!("{id}.list")), st: RwLock::default() };
        let have = std::fs::read(&l.log).unwrap_or_default();
        let have = String::from_utf8_lossy(&have);
        let mut st = State::default();
        let good = have.lines().take_while(|x| st.take_line(x)).count();
        // ohne "o" weiss niemand, wo es weitergeht
        if st.old.is_none() {
            st = State::default();
        }
        st.cuts = 0;
        if !have.is_empty() && (good < have.lines().count() || have.contains("\n- ") || !have.ends_with('\n') || have.matches("\no ").count() > 1) {
            l.tidy(&st)?;
        }
        *l.st.write().unwrap() = st;
        Ok(l)
    }

    /// Das Protokoll ohne Umwege neu schreiben
    fn tidy(&self, st: &State) -> Result<(), String> {
        let e = |x: std::io::Error| format!("{}: {x}", self.log.display());
        let tmp = self.log.with_extension("tmp");
        let mut f = std::io::BufWriter::new(std::fs::File::create(&tmp).map_err(e)?);
        for r in st.rows() {
            f.write_all(st.line(r).as_bytes()).map_err(e)?;
        }
        if let Some(o) = st.old {
            writeln!(f, "o {o}").map_err(e)?;
        }
        f.into_inner().map_err(|x| x.to_string())?.sync_all().map_err(e)?;
        std::fs::rename(&tmp, &self.log).map_err(e)
    }

    fn write(&self, lines: &str) -> Result<(), String> {
        if lines.is_empty() {
            return Ok(());
        }
        let e = |x: std::io::Error| format!("{}: {x}", self.log.display());
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&self.log).map_err(e)?;
        f.write_all(lines.as_bytes()).map_err(e)
    }

    pub fn read(&self) -> RwLockReadGuard<'_, State> {
        self.st.read().unwrap()
    }

    pub fn run(&self) {
        let mut last = String::new();
        loop {
            let r = self.fresh().and_then(|_| self.older());
            match r {
                Ok(more) => {
                    last.clear();
                    self.st.write().unwrap().problem = None;
                    if more {
                        continue;
                    }
                }
                Err(e) => {
                    if e != last {
                        eprintln!("{}: {e}", self.id);
                    }
                    self.st.write().unwrap().problem = Some(e.clone());
                    last = e;
                }
            }
            std::thread::sleep(PAUSE);
        }
    }

    fn media(&self, before: Option<u32>) -> Result<(Vec<Row>, Option<u32>, Option<u32>), String> {
        let v = self.node.one("ord_media", json!([before])).map_err(told)?;
        let mut st = self.st.write().unwrap();
        let rows = v["rows"].as_array().ok_or("ord_media: no rows")?.iter().map(|x| st.from_json(x).ok_or("ord_media: a row is unreadable")).collect::<Result<Vec<_>, _>>()?;
        Ok((rows, v["next"].as_u64().map(|n| n as u32), v["newest"].as_u64().map(|n| n as u32)))
    }

    /// Bei einem neuen Block: alles, was seit AGAIN Bloecken kam, noch einmal lesen und vergleichen
    fn fresh(&self) -> Result<(), String> {
        let tip = self.node.one("ord_status", json!([])).map_err(told)?["height"].as_u64().ok_or("ord_status: no height")? as u32;
        let from = {
            let st = self.read();
            if st.tip == tip && !st.marks.is_empty() {
                return Ok(());
            }
            // die neueste Marke, die tief genug liegt; nach dem Start die letzte bekannte Inschrift, die tief genug liegt
            let mark = st.marks.iter().rev().find(|m| m.0 + AGAIN <= tip).map(|m| m.1 + 1);
            let known = || st.rows().find(|r| r.h + AGAIN <= tip).map(|r| r.seq + 1);
            mark.or_else(known).unwrap_or(0).max(st.old.unwrap_or(0))
        };
        let first = self.read().old.is_none();
        let (mut all, mut before, mut newest) = (Vec::new(), None, None);
        loop {
            let (rows, next, top) = self.media(before)?;
            if before.is_none() {
                newest = top;
            }
            all.extend(rows.into_iter().filter(|r| r.seq >= from));
            // beim allerersten Mal reicht ein Stueck, der Rest ist "das Alte"
            match next {
                Some(n) if first => {
                    before = Some(n);
                    break;
                }
                Some(n) if n > from => before = Some(n),
                _ => {
                    before = None;
                    break;
                }
            }
        }
        let mut st = self.st.write().unwrap();
        let mut lines = st.renew(if first { 0 } else { from }, all);
        if first {
            st.old = Some(before.unwrap_or(0));
            lines.push_str(&format!("o {}\n", st.old.unwrap()));
        }
        self.write(&lines)?;
        st.tip = tip;
        st.gen += 1;
        st.marks.retain(|m| m.0 < tip && m.0 + 3 * AGAIN > tip);
        if let Some(n) = newest {
            st.marks.push((tip, n));
        }
        Ok(())
    }

    /// Ein Stueck vom Alten; danach so lange Pause, wie es gedauert hat. true = es gibt noch mehr
    fn older(&self) -> Result<bool, String> {
        let Some(at) = self.read().old.filter(|o| *o > 0) else { return Ok(false) };
        let t = Instant::now();
        let (rows, next, _) = self.media(Some(at))?;
        {
            let mut st = self.st.write().unwrap();
            let mut lines: String = rows.iter().map(|r| st.line(r)).collect();
            st.rows.extend(rows);
            st.old = Some(next.unwrap_or(0));
            st.gen += 1;
            lines.push_str(&format!("o {}\n", next.unwrap_or(0)));
            self.write(&lines)?;
            if next.is_none() {
                eprintln!("{}: complete, {} visible inscriptions", self.id, st.len());
            }
        }
        std::thread::sleep(t.elapsed().min(Duration::from_secs(5)));
        Ok(next.is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(seq: u32, h: u32) -> Row {
        Row { seq, number: seq as i32 - 5, h, time: 7, txid: [seq as u8; 32], index: 1, ty: 0 }
    }

    fn state(seqs: &[u32]) -> State {
        let mut st = State::default();
        st.type_no("image/png");
        st.rows = seqs.iter().map(|s| row(*s, *s)).collect();
        st.old = Some(3);
        st
    }

    #[test]
    fn only_what_changed_is_written_and_reads_back_the_same() {
        let mut st = state(&[30, 20, 10]);
        let mut log: String = st.rows().map(|r| st.line(r)).collect::<String>() + "o 3\n";
        assert_eq!(st.renew(20, vec![row(30, 30), row(20, 20)]), "");
        let a = st.renew(20, vec![row(40, 40), row(35, 35), row(30, 30), row(20, 20)]);
        assert_eq!((a.lines().count(), st.cuts), (2, 0));
        log += &a;
        // ein Reorg: 30 ist jetzt eine andere
        let b = st.renew(20, vec![row(41, 41), row(30, 31), row(20, 20)]);
        assert!(b.starts_with("- 20\n") && st.cuts == 1);
        log += &b;
        let mut again = State::default();
        assert!(log.lines().all(|l| again.take_line(l)));
        assert_eq!(again.rows, st.rows);
        assert_eq!(again.rows().map(|r| r.seq).collect::<Vec<_>>(), [41, 30, 20, 10]);
        assert_eq!((again.old, again.type_of(&again.rows[0])), (Some(3), "image/png"));
        assert!(!again.take_line("+ 50 x"));
    }

    #[test]
    fn kinds() {
        for (t, k) in [("image/svg+xml", "image"), ("TEXT/HTML;charset=utf-8", "html"), ("text/plain", "text"), ("model/gltf-binary", "3d"), ("audio/ogg;codecs=opus", "audio"), ("video/mp4", "video"), ("application/pdf", "other"), ("", "other")] {
            assert_eq!(Kind::of(t).name(), k, "{t}");
        }
    }
}
