//! Atomic Swaps mit HTLC und Secret (Plan /state/log/swap-plan-2026-12-08.md, v3; Nutzer 2026-12-08).
//!
//! Zwei Orderbuecher (Plan /state/log/swap-plan-2026-12-30.md; Nutzer: "Orderbook auf Kotia oder tARC, je nachdem ueber welchen
//! Layer der User grad aktiv ist"). Angebot, Annahme und Rueckzug stehen auf der Chain der Ebene, in der man ist:
//!   "kot"      MoonBrix-Befehle 24, 25, 26 (der Browser kodiert sie, /api/mbtx baut), gelesen aus chaind kotia (mb_swaps)
//!   "arctest"  AnyData "SWAP" auf ARCADE (hier gebaut, der Browser vergleicht Byte fuer Byte), gelesen aus arcledger (/swaps)
//! Die Zeilen haben dieselbe Form, dazu "book"; Fristen ("exp") sind Hoehen der Chain dieses Orderbuchs.
//!
//! Dass die angebotenen Coins jemandem gehoeren, beweist sein Browser nur dieser Box (`Own`, swapown.json), auf keiner Chain.
//! Sobald jemand gesperrt hat, haelt die Box eine Abschrift der Zeile ("row" in swaps.json): bis zum Ende braucht der Swap
//! das Orderbuch dann nicht mehr.
//!
//! Ablauf: A (Maker) stellt ein Angebot (Befehl 24). B (Taker) nimmt an, nachdem eine Push-Probe A
//! erreicht hat: B erzeugt das Secret S (H = SHA256(S)), sperrt m Coins y im HTLC_B (Empfaenger A, Refund B, lange
//! Frist T_B = 2d + 2 h) und schreibt die Zustimmung (Befehl 25) mit der Sperre. A sperrt dann n Coins x im HTLC_A
//! (Empfaenger B, Refund A, kurze Frist T_A = d) und signiert vorab sein Abholen von HTLC_B (ohne S) und seinen Refund.
//! B holt HTLC_A mit S ab; die Box liest S und sendet A's vorab signiertes Abholen. Refunds sendet die Box nach Ablauf.
//! Wer zuerst sperrt, haelt das Secret - sonst koennte der Secret-Halter abholen, ohne selbst zu sperren.
//!
//! Die Box haelt nie einen Schluessel: sie baut Transaktionen, der Browser signiert (SIGHASH_ALL ueber Ausgaben), die
//! Box prueft jede Signatur und setzt nur das Secret ein. Ketten seit 2026-12-30 alle eigenen: tARC, tLTC, tBTC, tPEP und echt LTC,
//! BTC, KOT, dazu PEP (geliehen); Test-Coins nur gegen Test-Coins, echte nur gegen echte. Auf Kotia und Pepecoin liest chainwatch.rs
//! die Bloecke selbst. Nur Spieler derselben Arcade, hoechstens ein offenes Angebot je Person, ueber beide Orderbuecher.
//!
//! HTLC (alle Ketten gleich): IF SIZE 32 EQUALVERIFY SHA256 <H> EQUALVERIFY <Empfaenger> ELSE <T> CLTV DROP <Refund>
//! ENDIF CHECKSIG. ARCADE, Pepecoin und Kotia als P2SH (kein SegWit), Litecoin und Bitcoin als P2WSH. T ist eine Blockhoehe
//! (ARCADE kennt nur Hoehen-Sperren).

use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use crate::App;

// ------------------------------------------------------------------ Ketten, Fristen

#[derive(Clone, Copy)]
pub struct Ch {
    pub id: u8,
    pub net: &'static str,
    /// Sekunden je Block (Ziel); auf Kotia und ARCADE misst `ch` sie nach (PACES)
    pub spacing: u64,
    /// Bestaetigungen, bevor die Gegenseite handeln darf
    pub confs: u64,
}

pub const CHAINS: [Ch; 8] = [
    Ch { id: 1, net: "arctest", spacing: ARC_SPACING, confs: 3 },
    Ch { id: 2, net: "ltctest", spacing: 150, confs: 3 },
    Ch { id: 3, net: "btctest", spacing: 600, confs: 2 },
    // echte Coins: mehr Bestaetigungen. Kotia: 140 s gemessen (letzte 5000 Bloecke, 2026-12-09)
    Ch { id: 4, net: "main", spacing: 60, confs: 10 },
    Ch { id: 5, net: "kot", spacing: KOT_SPACING, confs: 10 },
    // seit 2026-12-30 alle eigenen Ketten; dieselben Kennzahlen in MoonBrix (rules.rs swap_chain)
    Ch { id: 6, net: "ltc", spacing: 150, confs: 6 },
    Ch { id: 7, net: "btc", spacing: 600, confs: 3 },
    Ch { id: 8, net: "test", spacing: 60, confs: 10 },
];

/// Die Orderbuecher, nach der Chain, auf der sie stehen
pub const BOOKS: [&str; 2] = ["kot", crate::arc::NET];

fn book_name(book: &str) -> &'static str {
    if book == crate::arc::NET { "ARCADE" } else { "Kotia" }
}

/// Das Orderbuch einer Zeile (vor dem 2026-12-30 gab es nur das auf Kotia)
fn book_of(row: &Value) -> &'static str {
    if row["book"] == crate::arc::NET { crate::arc::NET } else { "kot" }
}

/// Die Kette mit den Sekunden je Block, mit denen ihre Fristen gerade rechnen
fn paced(c: &Ch) -> Ch {
    Ch { spacing: pace_of(c.net).unwrap_or(c.spacing), ..*c }
}

pub fn ch(net: &str) -> Option<Ch> {
    CHAINS.iter().find(|c| c.net == net).map(paced)
}

pub fn ch_id(id: u8) -> Option<Ch> {
    CHAINS.iter().find(|c| c.id == id).map(paced)
}

/// Mindestfrist d_min des Makers und Frist d des Takers (Stunden)
pub const D_MIN: u16 = 2;
pub const D_MAX: u16 = 48;
/// Sekunden je Kotia-Block, solange nur gestaket wird; mit dieser Zahl rechnet auch MoonBrix (chaind-moonbrix
/// KOTIA.spacing), wie lange ein Angebot hoechstens gilt
pub const KOT_SPACING: u64 = 140;
/// Sekunden je Block der ARCADE-Chain (Ziel)
pub const ARC_SPACING: u64 = 150;
/// Sekunden je Block fuer die Fristen auf Kotia und ARCADE: der Abstand der letzten PACE_BLOCKS Bloecke (Nutzer 2026-12-26). Ab 1.1.2027
/// kommen geschuerfte Bloecke zu den gestakten, dann ist eine Frist aus gleich vielen Bloecken womoeglich doppelt so
/// schnell um.
static PACES: [(&str, u64, AtomicU64); 2] = [("kot", KOT_SPACING, AtomicU64::new(KOT_SPACING)), (crate::arc::NET, ARC_SPACING, AtomicU64::new(ARC_SPACING))];
const PACE_BLOCKS: u64 = 100;

/// Der gemessene Takt von Kotia oder ARCADE
fn pace_of(net: &str) -> Option<u64> {
    PACES.iter().find(|p| p.0 == net).map(|p| p.2.load(Ordering::Relaxed))
}

/// Der Abstand aus den Zeiten des ersten und des letzten Blocks, hoechstens das Ziel: nach einem Stillstand (28. bis
/// 30.11.2026: zweimal ein Tag) waere eine Frist sonst nach wenigen Bloecken um. So hat sie nie weniger als bisher.
fn pace(first: u64, last: u64, most: u64) -> u64 {
    (last.saturating_sub(first) / PACE_BLOCKS).clamp(1, most)
}

/// `pace` auf der Hoehe h
fn pace_at(net: &str, most: u64, h: u64) -> Option<u64> {
    let time = |h: u64| rpc(net, "getblockheader", json!([rpc(net, "getblockhash", json!([h])).ok()?])).ok()?["time"].as_u64();
    Some(pace(time(h.checked_sub(PACE_BLOCKS)?)?, time(h)?, most))
}

/// ein Angebot gilt hoechstens 7 Tage (in Bloecken des Orderbuchs mit Aufschlag, wie MoonBrix und arcledger swaps.rs es pruefen)
fn valid_max(book: &str) -> u32 {
    7 * 86_400 / if book == crate::arc::NET { ARC_SPACING } else { KOT_SPACING } as u32 + 100
}
/// A muss so bald nach der Annahme sperren
pub const LOCK_A_WITHIN: u64 = 2 * 3600;
/// erreichbar: letztes Lebenszeichen hoechstens so alt (Nutzer: 3 h)
pub const REACH: u64 = 3 * 3600;
/// "online jetzt": Tab hat sich so kurz vorher gemeldet
pub const ONLINE: u64 = 90;
/// B darf nur abholen, wenn bis T_A noch so viel Zeit ist
pub const REDEEM_MARGIN: u64 = 3600;

/// Bloecke fuer `secs` Sekunden, mit 25 % Aufschlag
pub fn blocks_for(c: Ch, secs: u64) -> u64 {
    (secs * 5 / 4).div_ceil(c.spacing)
}
pub fn t_b_secs(d: u16) -> u64 {
    (2 * d as u64 + 2) * 3600
}
pub fn t_a_secs(d: u16) -> u64 {
    d as u64 * 3600
}
/// Abstand zwischen dem Ende von T_A und T_B: max(4 h, d/2)
pub fn margin(d: u16) -> u64 {
    (4 * 3600).max(d as u64 * 1800)
}
/// Darf A sperren? Bis T_B muss mindestens die Dauer von T_A plus Abstand bleiben.
pub fn a_may_lock(cy: Ch, cx: Ch, t_b: u64, height_y: u64, d: u16) -> bool {
    let rem = t_b.saturating_sub(height_y) * cy.spacing;
    rem >= blocks_for(cx, t_a_secs(d)) * cx.spacing + margin(d)
}

// ------------------------------------------------------------------ Skript, Adressen

fn push(s: &mut Vec<u8>, d: &[u8]) {
    match d.len() {
        0 => s.push(0),
        1..=75 => {
            s.push(d.len() as u8);
            s.extend_from_slice(d);
        }
        76..=255 => {
            s.extend_from_slice(&[0x4c, d.len() as u8]);
            s.extend_from_slice(d);
        }
        _ => {
            s.push(0x4d);
            s.extend_from_slice(&(d.len() as u16).to_le_bytes());
            s.extend_from_slice(d);
        }
    }
}

fn scriptnum(n: u32) -> Vec<u8> {
    let mut v = Vec::new();
    let mut x = n as u64;
    while x > 0 {
        v.push((x & 0xff) as u8);
        x >>= 8;
    }
    if v.last().is_some_and(|b| b & 0x80 != 0) {
        v.push(0);
    }
    v
}

/// Das HTLC-Skript
pub fn htlc_script(h: &[u8; 32], recv: &[u8], refund: &[u8], lock: u32) -> Vec<u8> {
    let mut s = vec![0x63, 0x82, 0x01, 0x20, 0x88, 0xa8];
    push(&mut s, h);
    s.push(0x88);
    push(&mut s, recv);
    s.push(0x67);
    if (1..=16).contains(&lock) {
        s.push(0x50 + lock as u8);
    } else {
        push(&mut s, &scriptnum(lock));
    }
    s.extend_from_slice(&[0xb1, 0x75]);
    push(&mut s, refund);
    s.extend_from_slice(&[0x68, 0xac]);
    s
}

pub fn segwit(net: &str) -> bool {
    matches!(net, "ltctest" | "btctest" | "ltc" | "btc")
}

/// Echte Coins (kein Testnet)
pub fn real(net: &str) -> bool {
    matches!(net, "main" | "kot" | "ltc" | "btc")
}

/// Kotia: jede Transaktion traegt eine Zeit, auch im Signatur-Hash
fn timed(net: &str) -> bool {
    crate::wallets::params(net).is_some_and(|p| p.format.tx_time)
}

// ------------------------------------------------------------------ Die zwei Orderbuecher

/// Wer fragt: sein Konto (Kotia-Form; daran haengen Push und Lebenszeichen) und seine Adresse auf ARCADE. `arc` fehlt nur einer
/// Anmeldung von vor dem 2026-12-22
struct Me {
    acct: String,
    arc: Option<String>,
}

impl Me {
    /// Unter welcher Adresse er in diesem Orderbuch steht
    fn at(&self, book: &str) -> &str {
        if book == crate::arc::NET { self.arc.as_deref().unwrap_or("-") } else { &self.acct }
    }
}

/// Was beide Orderbuecher gerade sagen, dazu die Abschriften der laufenden Swaps
#[derive(Default)]
struct Books {
    rows: Vec<Value>,
    /// bis wohin jedes gelesen ist (daran misst man seine Fristen); fehlt es, schweigt es
    heights: HashMap<&'static str, u64>,
    /// dasselbe, als es zuletzt antwortete
    last: HashMap<&'static str, u64>,
    errs: HashMap<&'static str, String>,
}

impl Books {
    fn height(&self, book: &str) -> u64 {
        self.heights.get(book).or(self.last.get(book)).copied().unwrap_or(0)
    }

    /// Bietet derselbe Anbieter frueher schon etwas an? Es gilt eines je Person, das aeltere (auf Kotia sorgt MoonBrix dafuer)
    fn second(&self, g: &St, row: &Value) -> bool {
        let acct = maker_acct(g, row);
        acct.is_some() && self.rows.iter().any(|r| {
            r["state"] == "open" && r["id"] != row["id"] && r["exp"].as_u64().unwrap_or(0) > self.height(book_of(r)) && maker_acct(g, r) == acct
                && (r["time"].as_u64(), r["id"].as_str()) < (row["time"].as_u64(), row["id"].as_str())
        })
    }
}

/// Die Zeilen von Kotia (mb_swaps: id, maker, x, n, y, m, dmin, pub, exp, state, take ...) und bis wohin MoonBrix gelesen hat
fn kot_rows() -> Result<(Vec<Value>, u64), String> {
    let plain = |e: String| crate::wallets::plain(crate::mbx::NET, &e);
    let v = crate::mbx::call("mb_swaps", json!([])).map_err(plain)?;
    let h = crate::mbx::call("mb_status", json!([])).map_err(plain)?["height"].as_u64().ok_or("Kotia's node names no height right now")?;
    Ok((v.as_array().cloned().unwrap_or_default(), h))
}

/// Die Zeilen von ARCADE: nur die dieser Anbieter, und zu jeder Sperre, die diese Box kennt, ob ihre Annahme schon da ist
fn arc_rows(by: &[String], locked: &[(String, Value)]) -> Result<(Vec<Value>, u64), String> {
    let takes: Vec<Value> = locked.iter().map(|(id, rec)| json!([id, rec["locks"]["b"]["txid"], rec["b"]["taker"]])).collect();
    let mut v = crate::ledger::swaps(&json!({"by": by, "takes": takes}))?;
    let h = v["height"].as_u64().ok_or("the order book on ARCADE is still being read")?;
    let mut rows = match v["rows"].take() { Value::Array(a) => a, _ => Vec::new() };
    for ((id, rec), take) in locked.iter().zip(v["takes"].as_array().into_iter().flatten()) {
        if let Some(r) = rows.iter_mut().find(|r| r["id"] == id.as_str()).filter(|_| same_take(rec, take)) {
            r["state"] = json!("taken");
            r["take"] = take.clone();
        }
    }
    Ok((rows, h))
}

/// Nennt die Annahme genau die Sperre, die durch diese Box ging? Eine andere zaehlt nicht: niemand haette etwas gesperrt
fn same_take(rec: &Value, take: &Value) -> bool {
    let (b, l) = (&rec["b"], &rec["locks"]["b"]);
    !take.is_null() && take["taker"] == b["taker"] && take["H"] == b["h"] && take["pub"] == b["pub"] && take["d"] == b["d"]
        && take["lock"] == l["txid"] && take["vout"] == l["vout"] && take["T"] == l["t"]
}

/// Beide Orderbuecher lesen. Schweigt eines, gehen das andere und die laufenden Swaps weiter
fn books(me: Option<&Me>) -> Books {
    let (local, own) = {
        let g = st();
        (g.local.clone(), g.own.clone())
    };
    let mut b = Books::default();
    let mut add = |book: &'static str, r: Result<(Vec<Value>, u64), String>| match r {
        Ok((mut rows, h)) => {
            rows.iter_mut().for_each(|r| r["book"] = json!(book));
            b.rows.extend(rows);
            b.heights.insert(book, h);
        }
        Err(e) => {
            b.errs.insert(book, e);
        }
    };
    add("kot", kot_rows());
    let on_arc = |r: &Value| r["row"]["book"] == crate::arc::NET;
    let makers = own.values().filter(|o| o["book"] == crate::arc::NET).map(|o| &o["maker"]).chain(local.values().filter(|r| on_arc(r)).map(|r| &r["row"]["maker"]));
    let by: std::collections::BTreeSet<String> = makers.filter_map(|m| m.as_str().map(String::from)).chain(me.and_then(|m| m.arc.clone())).collect();
    let locked: Vec<(String, Value)> = local.iter().filter(|(_, r)| on_arc(r) && r["row"]["state"] != "taken" && !r["locks"]["b"].is_null()).map(|(k, r)| (k.clone(), r.clone())).collect();
    add(crate::arc::NET, arc_rows(&by.into_iter().collect::<Vec<_>>(), &locked));
    {
        let mut g = st();
        g.read_to.extend(b.heights.iter().map(|(k, h)| (*k, *h)));
        b.last = g.read_to.clone();
    }
    keep_rows(&mut b.rows, &local);
    b
}

/// Die Abschriften: was angenommen ist, bleibt, wie es war; was erst gesperrt ist, zeigt sie nur, solange das Orderbuch schweigt.
/// Eine Annahme, die gerade in einen Block kam, wird hier abgeschrieben
fn keep_rows(rows: &mut Vec<Value>, local: &serde_json::Map<String, Value>) {
    let mut new = Vec::new();
    for (id, rec) in local {
        let kept = &rec["row"];
        let at = rows.iter().position(|r| r["id"] == id.as_str());
        match at {
            Some(i) if kept["state"] == "taken" => rows[i] = kept.clone(),
            None if !kept.is_null() => rows.push(kept.clone()),
            Some(i) if rows[i]["state"] == "taken" && !rec["b"].is_null() && rows[i]["take"]["taker"] == rec["b"]["taker"] => new.push((id, rows[i].clone())),
            _ => {}
        }
    }
    if !new.is_empty() {
        let mut g = st();
        for (id, row) in new {
            if let Some(r) = g.local.get_mut(id) {
                r["row"] = row;
            }
        }
        save_local(&g);
    }
}

/// Schweigt das Orderbuch, steht der Name da, den die Adresse beim Annehmen trug (`names`, beim Sperren gemerkt)
fn name_in(rec: &Value, book: &str, addr: &str) -> Option<String> {
    the_name(book, addr).or_else(|| rec["names"][addr].as_str().map(String::from))
}
/// Der Name, unter dem man in diesem Orderbuch steht: auf Kotia die IP (names.rs), auf ARCADE der @name
fn the_name(book: &str, addr: &str) -> Option<String> {
    if book == crate::arc::NET { crate::arclayer::tag_at(addr).map(|t| format!("@{t}")) } else { crate::names::name_of(addr) }
}

/// Das Konto hinter dem Anbieter einer Zeile; None: sein Angebot ging nicht durch diese Box
fn maker_acct(g: &St, row: &Value) -> Option<String> {
    if book_of(row) == "kot" {
        return row["maker"].as_str().map(String::from);
    }
    let rec = g.local.get(row["id"].as_str().unwrap_or(""));
    rec.and_then(|r| r["maker_acct"].as_str()).map(String::from).or_else(|| own_of(g, row).and_then(|o| o["acct"].as_str().map(String::from)))
}

/// Das Konto hinter dem, der annimmt
fn taker_acct(row: &Value, rec: &Value) -> Option<String> {
    let kot = if book_of(row) == "kot" { row["take"]["taker"].as_str().or(rec["b"]["taker"].as_str()) } else { None };
    rec["b"]["acct"].as_str().or(kot).map(String::from)
}

// ------------------------------------------------------------------ Wem die angebotenen Coins gehoeren

/// Was der Browser mit dem Schluessel der Adresse unterschreibt, auf der die Coins liegen: es gilt nur hier und nur fuer dieses Angebot
fn proof_text(host: &str, net: &str, address: &str, book: &str, pubk: &str, exp: u64) -> String {
    format!("monos-swap\n{host}\n{net}\n{address}\n{book}\n{pubk}\n{exp}")
}

/// Gehoert `address` auf `net` dem Schluessel `h`? Legacy, Native SegWit und Nested SegWit
fn owned_by(net: &str, address: &str, h: &[u8; 20]) -> bool {
    let Some(s) = crate::wallets::params(net).and_then(|p| crate::wallets::script_to(p, address).ok()) else { return false };
    let native = [&[0x00, 0x14][..], h].concat();
    let nested = [&[0xa9, 0x14][..], &crate::hash160(&native), &[0x87]].concat();
    s == crate::p2pkh_script(h) || segwit(net) && (s == hex::encode(&native) || s == hex::encode(nested))
}

/// Der Nachweis zu einer Zeile: derselbe Tausch-Schluessel, derselbe Anbieter
fn own_of<'a>(g: &'a St, row: &Value) -> Option<&'a Value> {
    g.own.get(row["pub"].as_str()?).filter(|o| o["maker"] == row["maker"] && o["book"] == book_of(row))
}

/// So viele Nachweise je Konto und insgesamt (Konten sind gratis)
const OWN_EACH: usize = 5;
const OWN_ALL: usize = 5_000;

/// Einen Nachweis merken; die aeltesten desselben Kontos fallen weg
fn keep_own(g: &mut St, pubk: String, o: Value) {
    g.own.insert(pubk, o.clone());
    let at = |o: &Value| o["at"].as_u64().unwrap_or(0);
    let drop_old = |g: &mut St, most: usize, of: &dyn Fn(&Value) -> bool| {
        let mut l: Vec<(u64, String)> = g.own.iter().filter(|x| of(x.1)).map(|x| (at(x.1), x.0.clone())).collect();
        l.sort_by_key(|x| std::cmp::Reverse(x.0));
        l.into_iter().skip(most).for_each(|x| {
            g.own.remove(&x.1);
        });
    };
    drop_old(g, OWN_EACH, &|x| x["acct"] == o["acct"]);
    drop_old(g, OWN_ALL, &|_| true);
}

/// Ist das Angebot zu diesem Nachweis vorbei? `rows`, `h`: das Orderbuch, wenn es gerade antwortet
fn own_over(pubk: &str, o: &Value, rows: &[Value], h: Option<u64>, t: u64) -> bool {
    let row = rows.iter().find(|r| r["pub"] == pubk && r["maker"] == o["maker"]);
    match (row, h) {
        (Some(r), Some(h)) => r["state"] != "open" || r["exp"].as_u64().unwrap_or(0) <= h,
        // nie auf der Chain angekommen
        (None, Some(_)) => t > o["at"].as_u64().unwrap_or(0) + 2 * 86_400,
        _ => t > o["until"].as_u64().unwrap_or(0),
    }
}

/// Ist die Kette hier offen? Geliehene nur, solange der Betreiber sie leiht
fn open(net: &str) -> bool {
    crate::wallets::own_port(net).is_some() || crate::wallets::borrow_on(net)
}

/// Die Ketten, auf denen hier gerade neue Swaps beginnen (Nutzer 2026-12-29). KOT hat einen eigenen Schalter (Reiter Apps,
/// "swaps-kot"). Laufende Swaps und das Schreiben ins Orderbuch haengen nicht daran.
fn trading() -> Vec<&'static str> {
    let on: Vec<&'static str> = CHAINS.iter().map(|c| c.net).filter(|n| open(n) && (*n != "kot" || crate::apps::builtin_on("swaps-kot"))).collect();
    paired(&on)
}

/// Echte Coins tauscht man gegen echte und Test-Coins gegen Test-Coins: eine Kette zaehlt nur, wenn es eine zweite ihrer Art gibt
fn paired(on: &[&'static str]) -> Vec<&'static str> {
    on.iter().copied().filter(|n| on.iter().any(|o| o != n && real(o) == real(n))).collect()
}

/// Beide Seiten eines Angebots tauschbar? Sonst der Satz, welche fehlt
fn both_trade(x: &str, y: &str) -> Result<(), (u16, String)> {
    if real(x) != real(y) {
        return Err((400, "coins of a test network are swapped for coins of a test network only, real coins for real coins only".into()));
    }
    let on = trading();
    match [x, y].into_iter().find(|n| !on.contains(n)) {
        Some(n) => Err((409, format!("{} is not open for swaps on this arcade right now", unit(n)))),
        None => Ok(()),
    }
}

/// Das Ausgabe-Skript eines HTLC: P2SH (ARCADE) bzw. P2WSH
pub fn out_script(net: &str, script: &[u8]) -> Vec<u8> {
    if segwit(net) {
        [vec![0x00, 0x20], crate::sha256(script).to_vec()].concat()
    } else {
        [vec![0xa9, 0x14], crate::hash160(script).to_vec(), vec![0x87]].concat()
    }
}

const BECH: &[u8] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";

pub fn bech32_encode(hrp: &str, ver: u8, prog: &[u8]) -> String {
    let mut d = vec![ver];
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in prog {
        acc = ((acc << 8) | *b as u32) & 0xffff;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            d.push(((acc >> bits) & 31) as u8);
        }
    }
    if bits > 0 {
        d.push(((acc << (5 - bits)) & 31) as u8);
    }
    let mut v: Vec<u8> = hrp.bytes().map(|c| c >> 5).collect();
    v.push(0);
    v.extend(hrp.bytes().map(|c| c & 31));
    v.extend(&d);
    v.extend([0u8; 6]);
    let pm = crate::wallets::polymod(&v) ^ if ver == 0 { 1 } else { 0x2bc8_30a3 };
    for i in 0..6 {
        d.push(((pm >> (5 * (5 - i))) & 31) as u8);
    }
    format!("{hrp}1{}", d.iter().map(|x| BECH[*x as usize] as char).collect::<String>())
}

/// Die Adresse eines HTLC auf der Kette
pub fn htlc_address(net: &str, script: &[u8]) -> Option<String> {
    let p = crate::wallets::params(net)?;
    if segwit(net) {
        Some(bech32_encode(p.bech32_hrp?, 0, &crate::sha256(script)))
    } else {
        Some(crate::b58check(p.p2sh_version, &crate::hash160(script)))
    }
}

// ------------------------------------------------------------------ Regeln eines Angebots

fn pubkey_ok(p: &[u8]) -> bool {
    p.len() == 33 && (p[0] == 2 || p[0] == 3) && k256::PublicKey::from_sec1_bytes(p).is_ok()
}

/// Regeln fuer ein Angebot, wie MoonBrix und arcledger sie pruefen: die Ketten, Betraege, Fristen (Hoehen des Orderbuchs, das bei `h` steht)
#[allow(clippy::too_many_arguments)]
pub fn offer_ok(book: &str, x: u8, n: u64, y: u8, m: u64, dmin: u16, pubk: &[u8], exp: u32, h: u32) -> bool {
    ch_id(x).is_some() && ch_id(y).is_some() && x != y && n > 0 && m > 0 && (D_MIN..=D_MAX).contains(&dmin) && pubkey_ok(pubk) && exp > h && exp <= h + valid_max(book)
}

/// Ein Eintrag im Orderbuch auf ARCADE (arcledger swaps.rs), als Ausgabe. `parts`: die Felder hinter "SWAP" 1 und der Art
fn arc_out(kind: u8, parts: &[&[u8]]) -> (u64, String) {
    (0, crate::op_return_script(&[crate::MARKER, &[0, 0, 0, 0xc8], b"SWAP\x01", &[kind], &parts.concat()].concat()))
}

/// Diesen Eintrag bauen, vom ARCADE-Konto bezahlt; gesendet wird er wie jeder andere ueber /api/arc/send. `rate`: der Satz des Nutzers
fn arc_write(app: &App, me: &Me, out: (u64, String), label: &str, rate: &Value) -> Result<Value, (u16, String)> {
    let addr = me.arc.as_deref().ok_or((409, "reload the page and sign in again: the Arcade layer needs your tARC address".to_string()))?;
    if crate::ledger::look::late(crate::arc::NET).is_some() {
        return Err((503, "The ARCADE node of this arcade is still starting, please try again in a few minutes.".into()));
    }
    crate::arcpay::at_rate(crate::arc::NET, rate, || crate::arcpay::fund_outputs(app, addr, vec![out], label))
}

pub fn take_ok(d: u16, dmin: u16, pubk: &[u8]) -> bool {
    d >= dmin && d <= D_MAX && pubkey_ok(pubk)
}

// ------------------------------------------------------------------ Transaktionen: Signatur-Hash, Zusammenbau

fn varint(n: usize) -> Vec<u8> {
    crate::varint(n)
}

fn txid_le(display: &str) -> Result<Vec<u8>, String> {
    let mut b = hex::decode(display).map_err(|_| "txid is not hex".to_string())?;
    if b.len() != 32 {
        return Err("txid has the wrong length".into());
    }
    b.reverse();
    Ok(b)
}

fn outputs_bytes(tx: &Value) -> Result<Vec<u8>, String> {
    let outs = tx["outputs"].as_array().ok_or("no outputs")?;
    let mut o = varint(outs.len());
    for x in outs {
        let s = hex::decode(x["script"].as_str().unwrap_or("")).map_err(|_| "output script is not hex")?;
        o.extend_from_slice(&x["value"].as_u64().ok_or("output value")?.to_le_bytes());
        o.extend(varint(s.len()));
        o.extend_from_slice(&s);
    }
    Ok(o)
}

/// Die eine Eingabe der Ausgabe-Transaktion: (txid LE, vout, Betrag, sequence)
fn input0(tx: &Value) -> Result<(Vec<u8>, u32, u64, u32), String> {
    let ins = tx["inputs"].as_array().ok_or("no inputs")?;
    if ins.len() != 1 {
        return Err("a swap spend has exactly one input".into());
    }
    let i = &ins[0];
    Ok((txid_le(i["txid"].as_str().unwrap_or(""))?, i["vout"].as_u64().ok_or("vout")? as u32, i["amount"].as_u64().ok_or("amount")?, i["sequence"].as_u64().unwrap_or(0xffff_ffff) as u32))
}

fn legacy_ser(tx: &Value, script_sig: &[u8]) -> Result<Vec<u8>, String> {
    let (t, v, _, seq) = input0(tx)?;
    let mut o = (tx["version"].as_u64().unwrap_or(1) as u32).to_le_bytes().to_vec();
    if let Some(t) = tx["time"].as_u64() {
        o.extend_from_slice(&(t as u32).to_le_bytes());
    }
    o.extend(varint(1));
    o.extend_from_slice(&t);
    o.extend_from_slice(&v.to_le_bytes());
    o.extend(varint(script_sig.len()));
    o.extend_from_slice(script_sig);
    o.extend_from_slice(&seq.to_le_bytes());
    o.extend(outputs_bytes(tx)?);
    o.extend_from_slice(&(tx["locktime"].as_u64().unwrap_or(0) as u32).to_le_bytes());
    Ok(o)
}

/// Signatur-Hash (SIGHASH_ALL) der einen Eingabe: Legacy (P2SH, scriptCode = HTLC-Skript) bzw. BIP143 (P2WSH)
pub fn sighash(tx: &Value, script: &[u8], seg: bool) -> Result<[u8; 32], String> {
    if !seg {
        let mut pre = legacy_ser(tx, script)?;
        pre.extend_from_slice(&1u32.to_le_bytes());
        return Ok(crate::dsha(&pre));
    }
    let (t, v, amount, seq) = input0(tx)?;
    let op = [t, v.to_le_bytes().to_vec()].concat();
    let outs = outputs_bytes(tx)?;
    let mut pre = (tx["version"].as_u64().unwrap_or(2) as u32).to_le_bytes().to_vec();
    pre.extend_from_slice(&crate::dsha(&op));
    pre.extend_from_slice(&crate::dsha(&seq.to_le_bytes()));
    pre.extend_from_slice(&op);
    pre.extend(varint(script.len()));
    pre.extend_from_slice(script);
    pre.extend_from_slice(&amount.to_le_bytes());
    pre.extend_from_slice(&seq.to_le_bytes());
    pre.extend_from_slice(&crate::dsha(&outs[varint(tx["outputs"].as_array().map_or(0, |a| a.len())).len()..]));
    pre.extend_from_slice(&(tx["locktime"].as_u64().unwrap_or(0) as u32).to_le_bytes());
    pre.extend_from_slice(&1u32.to_le_bytes());
    Ok(crate::dsha(&pre))
}

/// Pruefen: `sig` (DER + 0x01) ist eine gueltige Low-S-Signatur von `pubk` ueber `h`
pub fn sig_ok(h: &[u8; 32], sig: &[u8], pubk: &[u8]) -> bool {
    use k256::ecdsa::signature::hazmat::PrehashVerifier;
    let Some((&1, der)) = sig.split_last() else { return false };
    let Ok(s) = k256::ecdsa::Signature::from_der(der) else { return false };
    if s.normalize_s().is_some() {
        return false; // hohes S: nicht standard
    }
    let Ok(vk) = k256::ecdsa::VerifyingKey::from_sec1_bytes(pubk) else { return false };
    vk.verify_prehash(h, &s).is_ok()
}

/// Die fertige Ausgabe-Transaktion: Abholen (mit S) bzw. Refund (ohne S); hex
pub fn assemble(tx: &Value, script: &[u8], sig: &[u8], secret: Option<&[u8]>, seg: bool) -> Result<String, String> {
    if !seg {
        let mut ss = Vec::new();
        push(&mut ss, sig);
        match secret {
            Some(s) => {
                push(&mut ss, s);
                ss.push(0x51); // OP_1
            }
            None => ss.push(0x00),
        }
        push(&mut ss, script);
        return Ok(hex::encode(legacy_ser(tx, &ss)?));
    }
    let (t, v, _, seq) = input0(tx)?;
    let mut o = (tx["version"].as_u64().unwrap_or(2) as u32).to_le_bytes().to_vec();
    o.extend_from_slice(&[0x00, 0x01]);
    o.extend(varint(1));
    o.extend_from_slice(&t);
    o.extend_from_slice(&v.to_le_bytes());
    o.push(0); // leeres scriptSig
    o.extend_from_slice(&seq.to_le_bytes());
    o.extend(outputs_bytes(tx)?);
    let items: Vec<&[u8]> = match secret {
        Some(s) => vec![sig, s, &[1u8][..], script],
        None => vec![sig, &[][..], script],
    };
    o.extend(varint(items.len()));
    for it in items {
        o.extend(varint(it.len()));
        o.extend_from_slice(it);
    }
    o.extend_from_slice(&(tx["locktime"].as_u64().unwrap_or(0) as u32).to_le_bytes());
    Ok(hex::encode(o))
}

/// Das Secret aus einer Abhol-Transaktion lesen: das 32-Byte-Element, dessen SHA256 = H ist
pub fn find_secret(raw: &[u8], net: &str, h: &[u8; 32]) -> Option<[u8; 32]> {
    let p = crate::wallets::params(net)?;
    let t = arcade_chain::Tx::parse_with(raw, &p.format).ok()?;
    for i in &t.inputs {
        let mut items: Vec<Vec<u8>> = i.witness.clone();
        // scriptSig: die Pushes auslesen
        let s = &i.script_sig;
        let mut pos = 0;
        while pos < s.len() {
            let op = s[pos] as usize;
            pos += 1;
            let len = match op {
                1..=75 => op,
                0x4c => {
                    let l = *s.get(pos)? as usize;
                    pos += 1;
                    l
                }
                0x4d => {
                    let l = u16::from_le_bytes(s.get(pos..pos + 2)?.try_into().ok()?) as usize;
                    pos += 2;
                    l
                }
                _ => continue,
            };
            items.push(s.get(pos..pos + len)?.to_vec());
            pos += len;
        }
        for it in items {
            if it.len() == 32 && crate::sha256(&it) == *h {
                return it.try_into().ok();
            }
        }
    }
    None
}

/// Gebuehrensatz der Swaps (je 1000 vByte). Pepecoin: 0.01 PEP/kB, die empfohlene Gebuehr der Dogecoin-Familie - mit
/// der Mindestgebuehr fuers Weiterleiten (0.001) kann eine Transaktion liegen bleiben, und hier laeuft eine Frist.
/// Bitcoin Testnet bleibt hier bei 1 sat/vByte (die Senkung auf 0.1 am 2026-12-12 gilt nur fuers Senden; Swaps haben Fristen).
/// Litecoin und Bitcoin: der Vorschlag fuer den naechsten Block, mindestens 1 und 2 sat/vByte; was vorab signiert wird, zahlt davon
/// das Dreifache (spend_fee), denn es geht vielleicht erst Tage spaeter hinaus. Sagt der Mempool nichts: 10 sat/vByte
pub fn rate(net: &str) -> u64 {
    let next = |least: f64| (crate::wallets::fee_hint(net)["suggest"].as_f64().unwrap_or(10.0).max(least) * 1000.0).ceil() as u64;
    match net {
        "main" | "test" => 1_000_000,
        "btctest" => 1_000,
        "ltc" => next(1.0),
        "btc" => next(2.0),
        _ => crate::wallets::fee_policy(net).0,
    }
}

/// Gebuehr einer Ausgabe-Transaktion: 3 x Satz (Plan S4), geschaetzte Groesse
pub fn spend_fee(net: &str) -> u64 {
    let per_kb = rate(net);
    let size: u64 = if segwit(net) { 170 } else { 380 };
    3 * (size * per_kb).div_ceil(1000)
}

pub fn dust(net: &str) -> u64 {
    crate::wallets::fee_policy(net).1
}

/// Die Ausgabe-Transaktion eines HTLC (unsigniert): an `to_script`, Refund mit nLockTime = T
pub fn spend_tx(net: &str, lock: &Value, to_script: &str, refund: bool) -> Result<Value, String> {
    let value = lock["value"].as_u64().ok_or("lock value")?;
    // steigt der Satz nach der Einigung stark, bleibt der groesste Teil trotzdem beim Empfaenger
    let fee = spend_fee(net).min(value / 4);
    let out = value.checked_sub(fee).filter(|v| *v >= dust(net)).ok_or("the locked amount does not cover the fee")?;
    let mut tx = json!({
        "version": if segwit(net) { 2 } else { 1 },
        "locktime": if refund { lock["t"].as_u64().unwrap_or(0) } else { 0 },
        "inputs": [{"txid": lock["txid"], "vout": lock["vout"], "amount": value, "sequence": 0xffff_fffeu32, "script": lock["script"]}],
        "outputs": [{"value": out, "script": to_script}],
        "fee": fee, "chain": net, "seg": segwit(net),
    });
    if timed(net) {
        // nie vor der Sperre (Kotia: eine Ausgabe darf nicht aelter sein als ihr Eingang)
        tx["time"] = json!(now().max(lock["at"].as_u64().unwrap_or(0)));
    }
    Ok(tx)
}

// ------------------------------------------------------------------ Ketten fragen

fn rpc(net: &str, method: &str, params: Value) -> Result<Value, String> {
    let port = crate::wallets::own_port(net).ok_or("no own node for this chain")?;
    crate::wallets::share_rpc(port, method, params)
}

pub fn height(net: &str) -> Result<u64, String> {
    if crate::chainwatch::follows(net) {
        return crate::chainwatch::height(net);
    }
    rpc(net, "getblockcount", json!([]))?.as_u64().ok_or_else(|| "no height".to_string())
}

/// Ein Coin: (txid, vout, Wert, Bestaetigungen); ARCADE: nur bestaetigte, im Mempool ausgegebene fehlen
fn coins(net: &str, addr: &str) -> Result<Vec<(String, u32, u64, u64)>, String> {
    let r = if net == crate::arc::NET { crate::arc::ask("getaddresscoins", json!([addr]))? } else { rpc(net, "getaddresscoins", json!([addr]))? };
    Ok(r["coins"].as_array().cloned().unwrap_or_default().iter().filter(|c| c["spent_in_mempool"].is_null()).filter_map(|c| {
        Some((c["txid"].as_str()?.to_string(), c["vout"].as_u64()? as u32, c["value"].as_u64().or_else(|| c["sats"].as_u64())?, c["confirmations"].as_u64().unwrap_or(0)))
    }).collect())
}

/// Wer eine Ausgabe ausgab: (txid, Hoehe)
fn spender(net: &str, txid: &str, vout: u32) -> Result<Option<(String, Option<u64>)>, String> {
    let r = rpc(net, "getspender", json!([txid, vout]))?;
    Ok(r["txid"].as_str().map(|t| (t.to_string(), r["height"].as_u64())))
}

fn rawtx(net: &str, txid: &str, h: Option<u64>) -> Result<Vec<u8>, String> {
    if crate::chainwatch::follows(net) {
        return crate::chainwatch::spender_raw(net, txid).ok_or_else(|| "no transaction".to_string());
    }
    // arcnode nimmt an zweiter Stelle keine Hoehe
    let r = rpc(net, "getrawtransaction", if net == crate::arc::NET { json!([txid]) } else { json!([txid, h]) })?;
    let s = r.as_str().or_else(|| r["hex"].as_str()).ok_or("no transaction")?;
    hex::decode(s).map_err(|_| "transaction is not hex".to_string())
}

fn broadcast(net: &str, hexs: &str) -> Result<String, String> {
    let Some(port) = crate::wallets::own_port(net) else { return crate::borrow::send_all(net, hexs) };
    crate::wallets::send_own(port, hexs)?;
    txid_of(net, hexs)
}

/// Die Nummer einer signierten Transaktion, aus ihren eigenen Bytes
pub(crate) fn txid_of(net: &str, hexs: &str) -> Result<String, String> {
    let p = crate::wallets::params(net).ok_or("unknown chain")?;
    let raw = hex::decode(hexs).map_err(|_| "not a transaction")?;
    Ok(arcade_chain::Tx::parse_with(&raw, &p.format).map_err(|_| "transaction unreadable")?.txid.to_hex())
}

fn watch(net: &str, addr: &str) {
    if crate::chainwatch::follows(net) || net == crate::arc::NET {
        return; // schon vor dem Senden angemeldet (locksend); arcnode kennt jeden, der etwas ausgab
    }
    if let Err(e) = rpc(net, "watchaddress", json!([addr])) {
        crate::log(&format!("Swap: watchaddress {net} nicht moeglich ({e}) - der Waechter liest Coins und eigene Sendungen"));
    }
}

// ------------------------------------------------------------------ Zustand der Box

#[derive(Default)]
struct St {
    /// je Angebot (txid) der lokale Stand: Sperren, vorab signierte Transaktionen, Secret, gesendet, Benachrichtigt
    /// (dazu die Abschrift der Zeile "row" und das Konto des Anbieters "maker_acct")
    local: serde_json::Map<String, Value>,
    /// Nachweise (Own): Tausch-Schluessel -> {acct, book, maker, net, address, until, at}
    own: serde_json::Map<String, Value>,
    /// Bau einer Sperre: Zahlungs-Angebot -> {offer, side, net, script, t, value, address, h, d, pub}
    pend_lock: HashMap<String, Value>,
    /// bis wohin jedes Orderbuch zuletzt gelesen war
    read_to: HashMap<&'static str, u64>,
    /// gebaute Ausgabe-Transaktionen: (Angebot, Art) -> {tx, script, pub, seg, net, lock}
    pend_spend: HashMap<(String, String), Value>,
    /// Lebenszeichen je ARCADE-Adresse (Sekunden)
    seen: HashMap<String, u64>,
    /// Proben: id -> {offer, by, maker, at, acked}
    probes: HashMap<String, Value>,
    /// Push-Abos je ARCADE-Adresse
    push: serde_json::Map<String, Value>,
    /// letzte Beobachtung der Sperren je Angebot (Waechter)
    obs: HashMap<String, Value>,
    loaded: bool,
}

fn st() -> std::sync::MutexGuard<'static, St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    let mut g = S.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if !g.loaded && crate::appnets::state_ready() {
        g.loaded = true;
        let rd = |n: &str| std::fs::read_to_string(crate::appnets::state_path(n)).ok().and_then(|s| serde_json::from_str::<Value>(&s).ok()).and_then(|v| v.as_object().cloned()).unwrap_or_default();
        g.local = rd("swaps.json");
        g.own = rd("swapown.json");
        g.push = rd("push.json");
        // A-07: alte Abos an andere Ziele als die Push-Dienste der Browser fallen beim Laden weg
        for list in g.push.values_mut() {
            if let Some(a) = list.as_array_mut() {
                a.retain(|s| s["endpoint"].as_str().is_some_and(push_host_ok));
            }
        }
    }
    g
}

fn save_file(name: &str, v: &serde_json::Map<String, Value>) {
    if !crate::appnets::state_ready() {
        return;
    }
    let p = crate::appnets::state_path(name);
    let tmp = p.with_extension("new");
    if std::fs::write(&tmp, Value::Object(v.clone()).to_string()).is_ok() {
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn save_local(g: &St) {
    save_file("swaps.json", &g.local);
}

fn save_own(g: &St) {
    save_file("swapown.json", &g.own);
}

fn now() -> u64 {
    crate::now()
}

fn rnd() -> String {
    let mut b = [0u8; 12];
    getrandom::getrandom(&mut b).ok();
    hex::encode(b)
}

/// Lebenszeichen eines angemeldeten Kontos (jede Anfrage der Seite)
pub fn seen(addr: &str) {
    if let Some(a) = crate::home::home_address(addr) {
        let mut g = st();
        g.seen.insert(a, now());
        // A-05: Konten sind gratis; ueber 50 000 Eintraege bleibt nur, wer in den letzten 7 Tagen kam
        if g.seen.len() > 50_000 {
            let t = now();
            g.seen.retain(|_, s| t.saturating_sub(*s) < 7 * 86400);
        }
    }
}

fn last_seen(g: &St, addr: &str) -> u64 {
    g.seen.get(addr).copied().unwrap_or(0)
}

fn has_push(g: &St, addr: &str) -> bool {
    g.push.get(addr).and_then(|v| v.as_array()).is_some_and(|a| !a.is_empty())
}

// ------------------------------------------------------------------ Web Push

fn vapid() -> Option<&'static crate::webpush::Vapid> {
    static V: OnceLock<Option<crate::webpush::Vapid>> = OnceLock::new();
    V.get_or_init(|| match crate::webpush::Vapid::load_or_create(&crate::appnets::state_path("vapid.json")) {
        Ok(v) => Some(v),
        Err(e) => {
            crate::log(&format!("Swap: VAPID-Schluessel nicht moeglich: {e}"));
            None
        }
    })
    .as_ref()
}

fn subject() -> String {
    static S: OnceLock<String> = OnceLock::new();
    S.get_or_init(|| format!("https://{}", std::env::var("ADMIN_PUBLIC_HOST").unwrap_or_else(|_| "liteworlds.quest".into()))).clone()
}

/// Eine Benachrichtigung an alle Geraete einer ARCADE-Adresse; Anzahl angenommener. Ein Klick darauf oeffnet genau diesen Swap.
/// `until`: bis wann etwas zu tun ist (Unixzeit); die Uhrzeit setzt erst der Browser ein, in seiner Zeitzone (sw.js)
fn notify(addr: &str, kind: &str, title: &str, body: &str, offer: &str, until: Option<u64>, ttl: u32) -> (usize, String) {
    let Some(v) = vapid() else { return (0, String::new()) };
    let subs = st().push.get(addr).and_then(|x| x.as_array().cloned()).unwrap_or_default();
    let id = rnd();
    {
        // vor dem Senden eintragen: die Quittung des Service Workers kann schneller sein als die letzte Zustellung
        let mut g = st();
        let t = now();
        g.probes.retain(|_, p| t.saturating_sub(p["at"].as_u64().unwrap_or(0)) <= 86_400);
        g.probes.insert(id.clone(), json!({"maker": addr, "kind": kind, "offer": offer, "at": t, "acked": Value::Null}));
    }
    let payload = json!({"t": kind, "id": id, "title": title, "body": body, "offer": offer, "until": until, "url": format!("/#swap/{offer}")}).to_string();
    let mut ok = 0;
    let mut gone = Vec::new();
    for s in &subs {
        let sub = crate::webpush::Subscription {
            endpoint: s["endpoint"].as_str().unwrap_or("").to_string(),
            p256dh: s["p256dh"].as_str().unwrap_or("").to_string(),
            auth: s["auth"].as_str().unwrap_or("").to_string(),
        };
        match crate::webpush::send(v, &sub, payload.as_bytes(), ttl, &subject()) {
            Ok(c) if (200..300).contains(&c) => ok += 1,
            Ok(404) | Ok(410) => gone.push(sub.endpoint.clone()),
            Ok(c) => crate::log(&format!("Swap: Push abgelehnt ({c})")),
            Err(e) => crate::log(&format!("Swap: Push nicht gesendet: {e}")),
        }
    }
    if !gone.is_empty() {
        let mut g = st();
        if let Some(a) = g.push.get_mut(addr).and_then(|x| x.as_array_mut()) {
            a.retain(|s| !gone.iter().any(|e| s["endpoint"].as_str() == Some(e.as_str())));
        }
        let p = g.push.clone();
        drop(g);
        save_file("push.json", &p);
    }
    (ok, id)
}

const MAX_PUSH_ACCOUNTS: usize = 2000;

/// Die Push-Dienste der Browser (Firefox, Chrome/Brave/Edge ueber FCM, Windows, Safari). Nur der Host zaehlt, genau
/// oder als Unterdomain; ohne Port, ohne Benutzer-Teil.
fn push_host_ok(ep: &str) -> bool {
    let Some(rest) = ep.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase();
    if host.contains(['@', ':', '[']) || host.is_empty() {
        return false;
    }
    const EXACT: [&str; 3] = ["fcm.googleapis.com", "android.googleapis.com", "web.push.apple.com"];
    const SUFFIX: [&str; 3] = [".push.services.mozilla.com", ".notify.windows.com", ".push.apple.com"];
    EXACT.contains(&host.as_str()) || SUFFIX.iter().any(|s| host.ends_with(s) && host.len() > s.len())
}

/// Push-Abo eintragen (Browser: PushSubscription.toJSON())
pub fn subscribe(account: &str, b: &Value) -> Result<Value, (u16, String)> {
    let me = crate::home::home_address(account).ok_or((400, "no Kotia address".to_string()))?;
    let ep = b["endpoint"].as_str().unwrap_or("");
    let (p, a) = (b["keys"]["p256dh"].as_str().or(b["p256dh"].as_str()).unwrap_or(""), b["keys"]["auth"].as_str().or(b["auth"].as_str()).unwrap_or(""));
    if !ep.starts_with("https://") || ep.len() > 1000 || p.is_empty() || a.is_empty() || p.len() > 200 || a.len() > 100 {
        return Err((400, "that is not a push subscription".into()));
    }
    // Sicherheits-Fix 2026-12-21 (A-07): die Box schickt nur an bekannte Push-Dienste, nie an frei gewaehlte Ziele
    // (Fritzbox, LAN, eigene Ports)
    if !push_host_ok(ep) {
        return Err((400, "push only through the browser's own push service".into()));
    }
    let mut g = st();
    // A-05: Abos fuer hoechstens MAX_PUSH_ACCOUNTS Konten; voll -> das am laengsten nicht gesehene Konto faellt raus
    if !g.push.contains_key(&me) && g.push.len() >= MAX_PUSH_ACCOUNTS {
        if let Some(old) = g.push.keys().min_by_key(|k| g.seen.get(*k).copied().unwrap_or(0)).cloned() {
            g.push.remove(&old);
        }
    }
    let list = g.push.entry(me.clone()).or_insert_with(|| json!([]));
    let arr = list.as_array_mut().unwrap();
    arr.retain(|s| s["endpoint"].as_str() != Some(ep));
    arr.push(json!({"endpoint": ep, "p256dh": p, "auth": a, "at": now()}));
    while arr.len() > 5 {
        arr.remove(0);
    }
    g.seen.insert(me, now());
    let snap = g.push.clone();
    drop(g);
    save_file("push.json", &snap);
    Ok(json!({"ok": true}))
}

pub fn unsubscribe(account: &str, b: &Value) -> Result<Value, (u16, String)> {
    let me = crate::home::home_address(account).ok_or((400, "no Kotia address".to_string()))?;
    let ep = b["endpoint"].as_str().unwrap_or("");
    let mut g = st();
    if let Some(a) = g.push.get_mut(&me).and_then(|x| x.as_array_mut()) {
        a.retain(|s| s["endpoint"].as_str() != Some(ep));
    }
    let snap = g.push.clone();
    drop(g);
    save_file("push.json", &snap);
    Ok(json!({"ok": true}))
}

/// Der Service Worker meldet: Push angekommen (ohne Anmeldung; die id ist zufaellig und kurzlebig)
pub fn ack(b: &Value) -> Value {
    let id = b["id"].as_str().unwrap_or("");
    let mut g = st();
    let mut who = None;
    if let Some(p) = g.probes.get_mut(id) {
        p["acked"] = json!(now());
        who = p["maker"].as_str().map(String::from);
    }
    if let Some(addr) = who {
        if g.push.contains_key(&addr) {
            g.seen.insert(addr, now());
        }
    }
    json!({"ok": true})
}

pub fn vapid_public() -> Option<String> {
    vapid().map(|v| v.public_b64url())
}

// ------------------------------------------------------------------ Ansicht

fn unit(net: &str) -> String {
    crate::wallets::chain_params()["chains"].as_array().and_then(|a| a.iter().find(|c| c["chain"] == net).and_then(|c| c["unit"].as_str().map(String::from))).unwrap_or_else(|| net.to_string())
}

fn chain_name(net: &str) -> &'static str {
    match net {
        "arctest" => "ARCADE Testnet",
        "ltctest" => "Litecoin Testnet",
        "btctest" => "Bitcoin Testnet",
        "main" => "Pepecoin",
        "kot" => "Kotia",
        "ltc" => "Litecoin",
        "btc" => "Bitcoin",
        "test" => "Pepecoin Testnet",
        _ => "?",
    }
}

fn fmt(s: u64) -> String {
    crate::fmt_pep(s)
}

/// Bis wann (Unixzeit) der Maker sperren muss: LOCK_A_WITHIN nach der Annahme, und solange danach noch genug Abstand zum Ende von
/// Sperre b bleibt (`a_may_lock`). `left`: Bloecke bis dahin
fn lock_until(cy: Ch, cx: Ch, left: u64, d: u16, taken: u64, now: u64) -> u64 {
    let need = blocks_for(cx, t_a_secs(d)) * cx.spacing + margin(d);
    (taken + LOCK_A_WITHIN).min(now + (left * cy.spacing).saturating_sub(need))
}

/// Was der Maker tun kann, solange nur Sperre b steht. Deren Ende zaehlt in Bloecken: kommen viele auf einmal, ist seine Zeit vorbei, auch
/// ehe b sicher ist (`time`: `a_may_lock`; `sure`: b hat genug Bestaetigungen)
fn maker_turn(waited: u64, time: bool, sure: bool) -> &'static str {
    if waited > LOCK_A_WITHIN || !time {
        "too_late"
    } else if sure {
        "lock"
    } else {
        "wait_b"
    }
}

fn row_net(row: &Value, k: &str) -> &'static str {
    ch_id(row[k].as_u64().unwrap_or(0) as u8).map_or("?", |c| c.net)
}

/// Was ein Swap gerade ist, aus Orderbuch, lokalem Stand und Beobachtung. `me`: eine Adresse in diesem Orderbuch, `arc_h`: wo es steht
fn describe(g: &St, row: &Value, me: &str, arc_h: u64) -> Value {
    let book = book_of(row);
    let id = row["id"].as_str().unwrap_or("").to_string();
    let maker = row["maker"].as_str().unwrap_or("");
    let take = &row["take"];
    let taker = take["taker"].as_str().unwrap_or("");
    let loc = g.local.get(&id).cloned().unwrap_or(Value::Null);
    let obs = g.obs.get(&id).cloned().unwrap_or(Value::Null);
    let role = if maker == me { "maker" } else if taker == me || loc["b"]["taker"].as_str() == Some(me) { "taker" } else { "viewer" };
    let (x, y) = (row_net(row, "x"), row_net(row, "y"));
    let (n, m) = (row["n"].as_u64().unwrap_or(0), row["m"].as_u64().unwrap_or(0));
    let t_now = now();
    let side = |s: &str| -> Value {
        let l = &loc["locks"][s];
        if l.is_null() {
            return Value::Null;
        }
        let o = &obs[s];
        let net = l["net"].as_str().unwrap_or("");
        let c = ch(net);
        let h = obs["h"][net].as_u64().unwrap_or(0);
        let t = l["t"].as_u64().unwrap_or(0);
        let (left, need) = (c.map_or(0, |c| t.saturating_sub(h) * c.spacing), c.map_or(0, |c| c.confs));
        json!({"chain": net, "name": chain_name(net), "unit": unit(net), "address": l["address"], "value": l["value"], "amount": fmt(l["value"].as_u64().unwrap_or(0)),
               "txid": l["txid"], "vout": l["vout"], "t": t, "height": h, "blocks_left": t.saturating_sub(h),
               "secs_left": left, "until": t_now + left, "wait_secs": need.saturating_sub(o["confs"].as_u64().unwrap_or(0)) * c.map_or(0, |c| c.spacing),
               "confs": o["confs"], "state": o["state"].as_str().unwrap_or("pending"), "spent_by": o["spent_by"], "spent_height": o["spent_height"],
               "need_confs": need, "unsure": l["unsure"] == true})
    };
    let (a, b) = (side("a"), side("b"));
    let state = row["state"].as_str().unwrap_or("open");
    let secret = loc["secret"].as_str().is_some();
    let locked = |v: &Value| !v.is_null() && matches!(v["state"].as_str(), Some("pending") | Some("locked"));
    let refunded = |v: &Value| v["state"] == "refunded";
    let step = if state == "open" && loc["b"].is_null() {
        1
    } else if a.is_null() {
        2
    } else if !secret {
        3
    } else if locked(&b) {
        4
    } else {
        5
    };
    let exp = row["exp"].as_u64().unwrap_or(0);
    let mut next = Value::Null;
    if role == "maker" && state == "open" && exp > arc_h {
        next = json!("cancel");
    }
    if role == "maker" && state == "taken" && a.is_null() && b["state"] == "locked" {
        let time = ch(y).zip(ch(x)).is_some_and(|(cy, cx)| a_may_lock(cy, cx, b["t"].as_u64().unwrap_or(0), b["height"].as_u64().unwrap_or(u64::MAX), take["d"].as_u64().unwrap_or(0) as u16));
        let sure = b["confs"].as_u64().unwrap_or(0) >= b["need_confs"].as_u64().unwrap_or(99);
        next = json!(maker_turn(now().saturating_sub(row["take"]["t"].as_u64().unwrap_or(0)), time, sure));
    }
    if role == "taker" && !a.is_null() && !secret && a["state"] == "locked" {
        let ok = a["confs"].as_u64().unwrap_or(0) >= a["need_confs"].as_u64().unwrap_or(99) && a["secs_left"].as_u64().unwrap_or(0) >= REDEEM_MARGIN;
        next = if ok { json!("redeem") } else if a["secs_left"].as_u64().unwrap_or(0) < REDEEM_MARGIN { json!("too_late") } else { json!("wait_a") };
    }
    // B hat gesperrt, die Annahme steht aber noch nicht im Orderbuch (Tab geschlossen o. ae.): nachholen
    if role == "taker" && state == "open" && !b.is_null() && exp > arc_h {
        next = json!("take");
    }
    // wer dran ist, auch wenn die Seite davor noch etwas nachzuholen hat: danach richten sich die Meldungen (`news`)
    let turn = next.clone();
    // fehlt eine vorab signierte Transaktion zu einer eigenen Sperre, ist sie nachzuholen
    let pre = &loc["pre"];
    if role == "maker" && !a.is_null() && (pre["refund_a"].is_null() || (!b.is_null() && pre["redeem_a"].is_null())) && !secret {
        next = json!("presign");
    }
    if role == "taker" && !b.is_null() && pre["refund_b"].is_null() {
        next = json!("presign");
    }
    // beim Senden schwieg der Knoten: ob die eigene Sperre hinausging, stellt der Waechter fest (`settled`)
    if (role == "maker" && a["unsure"] == true) || (role == "taker" && b["unsure"] == true) {
        next = json!("unsure");
    }
    let done = refunded(&a) || refunded(&b) || (secret && !locked(&b) && !locked(&a));
    // bis wann der Maker sperren und der Taker abholen muss
    let lock_by = (state == "taken" && a.is_null() && !b.is_null()).then(|| ch(y).zip(ch(x))).flatten().map(|(cy, cx)| {
        lock_until(cy, cx, b["blocks_left"].as_u64().unwrap_or(0), take["d"].as_u64().unwrap_or(0) as u16, take["t"].as_u64().unwrap_or(0), t_now)
    });
    let collect_by = (locked(&a) && !secret).then(|| (t_now + a["secs_left"].as_u64().unwrap_or(0)).saturating_sub(REDEEM_MARGIN));
    let other = if role == "maker" { taker } else { maker };
    let (give, get) = if role == "taker" { ((y, m), (x, n)) } else { ((x, n), (y, m)) };
    let leg = |(net, v): (&str, u64)| json!({"chain": net, "name": chain_name(net), "unit": unit(net), "value": v, "amount": fmt(v)});
    json!({
        "id": id, "book": book, "role": role, "state": state, "step": step, "next": next, "turn": turn, "done": done,
        "with": name_in(&loc, book, other).unwrap_or_else(|| other.to_string()),
        "maker_tag": name_in(&loc, book, maker), "give": leg(give), "get": leg(get), "x": x, "y": y, "n": n, "m": m,
        "pub_maker": row["pub"], "pub_taker": take["pub"].as_str().or(loc["b"]["pub"].as_str()), "H": take["H"].as_str().or(loc["b"]["h"].as_str()),
        "dmin": row["dmin"], "d": take["d"], "locked_d": loc["b"]["d"], "exp": exp, "exp_secs": exp.saturating_sub(arc_h) * pace_of(book).unwrap_or(KOT_SPACING),
        "locks": {"a": a, "b": b}, "secret_known": secret, "sent": loc["sent"], "presigned": {"refund_a": !pre["refund_a"].is_null(), "refund_b": !pre["refund_b"].is_null(), "redeem_a": !pre["redeem_a"].is_null()},
        "active": locked(&a) || locked(&b), "refunded": refunded(&a) || refunded(&b), "lock_by": lock_by, "collect_by": collect_by,
        "began": loc["locks"]["b"]["at"].as_u64().or(loc["locks"]["a"]["at"].as_u64()), "ended": loc["ended"], "at": row["time"],
    })
}

/// Schweigt ein Orderbuch, steht das dabei ("books"): eine leere Liste hiesse, es gaebe keine Angebote
fn overview(who: &Me, host: &str) -> Value {
    let bk = books(Some(who));
    let on = trading();
    // Fragen an die Knoten nie unter der Sperre
    let fees: HashMap<&str, (u64, u64)> = CHAINS.iter().filter(|c| open(c.net)).map(|c| (c.net, (rate(c.net), spend_fee(c.net)))).collect();
    let g = st();
    let t = now();
    let mut offers = Vec::new();
    let mut mine = Vec::new();
    let mut open_mine = Value::Null;
    for row in &bk.rows {
        let book = book_of(row);
        let (me, arc_h) = (who.at(book), bk.height(book));
        let id = row["id"].as_str().unwrap_or("");
        let maker = row["maker"].as_str().unwrap_or("");
        let involved = maker == me || row["take"]["taker"].as_str() == Some(me) || g.local.get(id).is_some_and(|l| l["b"]["taker"].as_str() == Some(me));
        if involved {
            mine.push(describe(&g, row, me, arc_h));
        }
        let open = row["state"] == "open" && row["exp"].as_u64().unwrap_or(0) > arc_h && !g.local.get(id).is_some_and(|l| !l["b"].is_null());
        if open && maker == me {
            open_mine = json!(book);
        }
        // aus einer Abschrift allein bietet niemand etwas an
        if open && bk.heights.contains_key(book) {
            let (x, y) = (row_net(row, "x"), row_net(row, "y"));
            // angeboten wird nur, wovon diese Box weiss, wem die Coins gehoeren
            let proven = own_of(&g, row).is_some_and(|o| o["net"] == x);
            let acct = maker_acct(&g, row).unwrap_or_default();
            if maker != me && (!proven || !on.contains(&x) || !on.contains(&y) || bk.second(&g, row)) {
                continue;
            }
            let seen = last_seen(&g, &acct);
            let reachable = has_push(&g, &acct) && t.saturating_sub(seen) <= REACH;
            if !reachable && maker != me {
                continue;
            }
            let (n, m) = (row["n"].as_u64().unwrap_or(0), row["m"].as_u64().unwrap_or(0));
            offers.push(json!({"id": id, "book": book, "maker": the_name(book, maker).unwrap_or_default(), "mine": maker == me, "proven": proven, "pub": row["pub"],
                "give": {"chain": x, "name": chain_name(x), "unit": unit(x), "value": n, "amount": fmt(n)},
                "get": {"chain": y, "name": chain_name(y), "unit": unit(y), "value": m, "amount": fmt(m)},
                "dmin": row["dmin"], "exp_secs": row["exp"].as_u64().unwrap_or(0).saturating_sub(arc_h) * pace_of(book).unwrap_or(KOT_SPACING),
                "online": t.saturating_sub(seen) <= ONLINE, "reachable": reachable, "seen_secs": t.saturating_sub(seen)}));
        }
    }
    mine.sort_by_key(|s| std::cmp::Reverse((s["active"] == true, s["done"] == false)));
    let chains: Vec<Value> = CHAINS.iter().filter(|c| open(c.net)).map(paced).map(|c| json!({"chain": c.net, "real": real(c.net), "trade": on.contains(&c.net), "borrowed": crate::wallets::own_port(c.net).is_none(), "timed": timed(c.net), "rate": fees.get(c.net).map_or(1.0, |f| f.0 as f64 / 1000.0), "id": c.id, "name": chain_name(c.net), "unit": unit(c.net), "spacing": c.spacing, "confs": c.confs,
        "height": g.obs.get("_h").and_then(|h| h[c.net].as_u64()), "fee": fees.get(c.net).map(|f| f.1), "dust": dust(c.net)})).collect();
    let books: serde_json::Map<String, Value> = BOOKS.iter().map(|b| (b.to_string(), json!({"name": book_name(b), "height": bk.heights.get(b), "spacing": pace_of(b), "error": bk.errs.get(b), "blocks_max": valid_max(b)}))).collect();
    json!({
        "enabled": enabled(), "chains": chains, "vapid": drop_then(g, vapid_public), "books": books, "site": host,
        "offers": offers, "mine": mine, "open_offer": open_mine,
        "push": has_push(&st(), &who.acct), "limits": {"dmin": D_MIN, "dmax": D_MAX, "valid_hours_max": 7 * 24, "reach_secs": REACH, "lock_within": LOCK_A_WITHIN},
    })
}

fn drop_then<T>(g: std::sync::MutexGuard<'_, St>, f: impl FnOnce() -> T) -> T {
    drop(g);
    f()
}

/// Admin-Schalter "Atomic Swaps" (Reiter Apps, apps.json "swaps"), Vorgabe an (Nutzer: Testnet live)
pub fn enabled() -> bool {
    crate::apps::builtin_on("swaps")
}

// ------------------------------------------------------------------ API (angemeldet)

fn hex32(v: &Value, k: &str) -> Result<[u8; 32], (u16, String)> {
    hex::decode(v[k].as_str().unwrap_or("")).ok().and_then(|b| b.try_into().ok()).ok_or((400, format!("{k} must be 32 bytes hex")))
}

fn hex33(v: &Value, k: &str) -> Result<[u8; 33], (u16, String)> {
    let b: [u8; 33] = hex::decode(v[k].as_str().unwrap_or("")).ok().and_then(|b| b.try_into().ok()).ok_or((400, format!("{k} must be a compressed public key")))?;
    if !pubkey_ok(&b) {
        return Err((400, format!("{k} is not a valid public key")));
    }
    Ok(b)
}

fn amount(v: &Value) -> Option<u64> {
    crate::sendreq::parse_amount(v).filter(|n| *n > 0)
}

fn bad<T>(c: u16, e: impl Into<String>) -> Result<T, (u16, String)> {
    Err((c, e.into()))
}

/// Was auf der Adresse liegt, deren Besitz der Anbieter nachgewiesen hat. Ein Fehler ist kein leeres Konto
fn funds(app: &App, net: &str, address: &str) -> Result<u64, String> {
    if !open(net) {
        return Err(format!("{} is not open on this arcade right now", chain_name(net)));
    }
    let l = crate::wallets::coins_on(app, net, address).map_err(|e| format!("the coins on {} cannot be read right now ({e})", chain_name(net)))?;
    Ok(l.iter().filter(|c| !crate::wallets::blocked(c)).map(|c| c["sats"].as_u64().unwrap_or(0)).sum())
}

/// Eine Zeile, frisch aus den Orderbuechern; ist der Swap angenommen, aus der Abschrift, ohne eines zu fragen
fn row_of(me: &Me, id: &str) -> Result<Value, (u16, String)> {
    if let Some(r) = st().local.get(id).map(|r| r["row"].clone()).filter(|r| r["state"] == "taken") {
        return Ok(r);
    }
    let b = books(Some(me));
    b.rows.into_iter().find(|r| r["id"] == id).ok_or_else(|| match BOOKS.iter().find_map(|k| b.errs.get(k)) {
        Some(e) => (503, e.clone()),
        None => (404, "this swap offer is not in the order book (yet)".to_string()),
    })
}

/// Das Zahlungs-Angebot fuer eine Sperre: von `from` (wallets::pay_offer; auf Kotia das Konto selbst), auf ARCADE vom Konto dort,
/// mit dem Satz des Nutzers (arcpay.rs baut die Gebuehr gleich mit)
#[allow(clippy::too_many_arguments)]
fn lock_offer(app: &App, account: &str, who: &Me, net: &str, from: &str, address: &str, script_out: &[u8], value: u64, b: &Value) -> Result<Value, (u16, String)> {
    let fee = b["fee"].as_u64().unwrap_or(0);
    if net == crate::arc::NET {
        let mut v = arc_write(app, who, (value, hex::encode(script_out)), "#Swap lock", &b["rate"])?;
        v["kind"] = json!("legacy");
        return Ok(v);
    }
    crate::wallets::pay_offer(app, account, net, from, &[], address, value, false, fee, None).map_err(|e| (400, e))
}

/// `account`: das Konto (Kotia), `arc`: dieselbe Person auf ARCADE, `host`: der Name dieser Seite (im Nachweis)
#[allow(clippy::too_many_arguments)]
pub fn api(app: &App, account: &str, arc: Option<String>, host: &str, method: &str, op: &str, query: &str, b: &Value) -> Result<Value, (u16, String)> {
    let me = Me { acct: crate::home::home_address(account).ok_or((400, "no Kotia address".to_string()))?, arc };
    if method == "GET" && op.is_empty() {
        return Ok(overview(&me, host));
    }
    if method == "GET" && op == "probe" {
        let id = query.split('&').find_map(|x| x.strip_prefix("id=")).unwrap_or("");
        let g = st();
        let p = g.probes.get(id).cloned().unwrap_or(Value::Null);
        return Ok(json!({"acked": !p["acked"].is_null(), "online": p["online"]}));
    }
    if method == "POST" && op == "push" {
        return subscribe(account, b);
    }
    if method == "POST" && op == "unpush" {
        return unsubscribe(account, b);
    }
    if !enabled() {
        return bad(409, "atomic swaps are switched off on this arcade");
    }
    match (method, op) {
        ("POST", "offer") => {
            let book = *BOOKS.iter().find(|k| b["book"] == **k).ok_or((400, "the order book is kot or arctest".to_string()))?;
            named(book, &me)?;
            if !has_push(&st(), &me.acct) {
                return bad(409, "turn on notifications first: a swap needs you to be reachable");
            }
            let bk = books(Some(&me));
            if let Some(e) = bk.errs.get(book) {
                return bad(503, e.clone());
            }
            let arc_h = bk.height(book) as u32;
            // eines je Person, in welchem Orderbuch auch immer: dieselben Coins stuenden sonst zweimal da
            if let Some(r) = bk.rows.iter().find(|r| r["maker"] == me.at(book_of(r)) && r["state"] == "open" && r["exp"].as_u64().unwrap_or(0) > bk.height(book_of(r))) {
                return bad(409, format!("you already have an open swap offer on {} (one at a time for now): withdraw it first", book_name(book_of(r))));
            }
            // schweigt das andere, sagt es der eigene Nachweis
            if let Some(o) = st().own.values().find(|o| o["acct"] == me.acct.as_str() && o["book"].as_str().is_some_and(|k| bk.errs.contains_key(k)) && o["until"].as_u64().unwrap_or(0) > now()) {
                return bad(503, format!("the order book on {} does not answer right now, and you may still have an offer there: please try again in a few minutes", book_name(o["book"].as_str().unwrap_or(""))));
            }
            let (x, y) = (ch(b["give"]["chain"].as_str().unwrap_or("")).ok_or((400, "the chain you give is not open for swaps".to_string()))?, ch(b["get"]["chain"].as_str().unwrap_or("")).ok_or((400, "the chain you get is not open for swaps".to_string()))?);
            both_trade(x.net, y.net)?;
            let (n, m) = (amount(&b["give"]["amount"]).ok_or((400, "the amount you give is unreadable".to_string()))?, amount(&b["get"]["amount"]).ok_or((400, "the amount you get is unreadable".to_string()))?);
            for (c, v) in [(x, n), (y, m)] {
                height(c.net).map_err(|e| (503, format!("{}: {e}", chain_name(c.net))))?;
                let least = spend_fee(c.net) + 2 * dust(c.net);
                if v < least {
                    return bad(400, format!("at least {} {} on {}", fmt(least), unit(c.net), chain_name(c.net)));
                }
            }
            let dmin = b["dmin"].as_u64().unwrap_or(6) as u16;
            let pubk = hex33(b, "pub")?;
            // der Browser nennt exp (sein Swap-Schluessel haengt daran: aus den Woertern wiederherstellbar)
            let exp = b["exp"].as_u64().and_then(|e| u32::try_from(e).ok()).ok_or((400, "exp is missing".to_string()))?;
            if !offer_ok(book, x.id, n, y.id, m, dmin, &pubk, exp, arc_h) {
                return bad(400, format!("the offer breaks a rule (two different chains, minimum time {D_MIN}-{D_MAX} h, at most 7 days)"));
            }
            // dass die Coins ihm gehoeren: die Adresse, unter der er ohnehin im Orderbuch steht, oder eine, mit deren Schluessel er unterschreibt
            let (address, key) = (b["from"].as_str().unwrap_or("").trim().to_string(), hex::encode(pubk));
            if !(x.net == book && address == me.at(book)) {
                let text = proof_text(host, x.net, &address, book, &key, exp.into());
                if !crate::signer(b["sig"].as_str().unwrap_or(""), &text).is_some_and(|h| owned_by(x.net, &address, &h)) {
                    return bad(400, format!("the signature does not show that this {} address is yours - reload the page and try again", unit(x.net)));
                }
            }
            let have = funds(app, x.net, &address).map_err(|e| (409, e))?;
            if have < n + spend_fee(x.net) {
                return bad(409, format!("you hold {} {} on {} on one address - not enough to lock {}", fmt(have), unit(x.net), chain_name(x.net), fmt(n)));
            }
            let mut out = if book == crate::arc::NET {
                let o = arc_out(1, &[&[x.id], &n.to_be_bytes(), &[y.id], &m.to_be_bytes(), &dmin.to_be_bytes(), &pubk, &exp.to_be_bytes()]);
                arc_write(app, &me, o, "#Swap offer", &b["rate"])?
            } else {
                // der Browser kodiert Befehl 24 selbst und laesst ihn ueber /api/mbtx bauen
                json!({"cmd": {"op": 24, "x": x.id, "n": n, "y": y.id, "m": m, "dmin": dmin, "key": key, "exp": exp}})
            };
            out["book"] = json!(book);
            let mut g = st();
            let until = now() + u64::from(exp - arc_h) * 2 * KOT_SPACING.max(ARC_SPACING) + 86_400;
            keep_own(&mut g, key, json!({"acct": me.acct, "book": book, "maker": me.at(book), "net": x.net, "address": address, "until": until, "at": now()}));
            save_own(&g);
            Ok(out)
        }
        ("POST", "cancel") => {
            let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
            let row = row_of(&me, &id)?;
            let book = book_of(&row);
            if row["maker"] != me.at(book) || row["state"] != "open" {
                return bad(409, "only your own open offer can be withdrawn");
            }
            let raw = hex32(&json!({"o": id}), "o")?;
            if book == crate::arc::NET {
                return arc_write(app, &me, arc_out(3, &[&raw]), "#Swap withdrawal", &b["rate"]);
            }
            Ok(json!({"cmd": {"op": 26, "offer": id}}))
        }
        ("POST", "probe") => {
            let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
            let row = row_of(&me, &id)?;
            let maker = maker_acct(&st(), &row).ok_or((409, "this offer was not made on this arcade".to_string()))?;
            if maker == me.acct || row["state"] != "open" {
                return bad(409, "this offer cannot be taken");
            }
            both_trade(row_net(&row, "x"), row_net(&row, "y"))?;
            let online = now().saturating_sub(last_seen(&st(), &maker)) <= ONLINE;
            let (sent, pid) = notify(&maker, "probe", "Swap request", "Someone wants to take your swap offer. Open the Arcade to follow it.", &id, None, 0);
            if let Some(p) = st().probes.get_mut(&pid) {
                p["by"] = json!(me.acct);
                p["online"] = json!(online);
            }
            Ok(json!({"id": pid, "sent": sent, "online": online}))
        }
        ("POST", "lock") => lock(app, account, &me, b),
        ("POST", "locksend") => locksend(app, account, &me, b),
        ("POST", "take") => {
            let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
            let row = row_of(&me, &id)?;
            let book = book_of(&row);
            let loc = st().local.get(&id).cloned().unwrap_or(Value::Null);
            let l = &loc["locks"]["b"];
            if loc["b"]["taker"].as_str() != Some(me.at(book)) || l.is_null() {
                return bad(409, "lock your side first");
            }
            if row["state"] != "open" {
                return bad(409, "the offer is no longer open - your lock is refunded after its time");
            }
            if l["unsure"] == true {
                return bad(409, NOT_SURE);
            }
            let (raw, h, key, lock) = (hex32(&json!({"o": id}), "o")?, hex32(&loc["b"], "h")?, hex33(&loc["b"], "pub")?, hex32(l, "txid")?);
            let (d, vout, t) = (loc["b"]["d"].as_u64().unwrap_or(0), l["vout"].as_u64().unwrap_or(0), l["t"].as_u64().unwrap_or(0));
            if book == crate::arc::NET {
                let o = arc_out(2, &[&raw, &h, &(d as u16).to_be_bytes(), &key, &lock, &(vout as u32).to_be_bytes(), &(t as u32).to_be_bytes()]);
                return arc_write(app, &me, o, "#Swap acceptance", &b["rate"]);
            }
            Ok(json!({"cmd": {"op": 25, "offer": id, "h": hex::encode(h), "d": d, "key": hex::encode(key), "lock": hex::encode(lock), "vout": vout, "t": t}}))
        }
        ("POST", "spendtx") => spendtx(&me, b),
        ("POST", "sign") => sign(&me, b),
        _ => bad(404, "unknown swap call"),
    }
}

/// Anbieten und Annehmen brauchen einen Namen in dem Orderbuch, in dem es steht: die andere Seite sieht ihn
fn named(book: &str, me: &Me) -> Result<(), (u16, String)> {
    if book == crate::arc::NET && me.arc.is_none() {
        return bad(409, "reload the page and sign in again: the Arcade layer needs your tARC address");
    }
    match the_name(book, me.at(book)) {
        Some(_) => Ok(()),
        None if book == crate::arc::NET => bad(403, "a swap needs an @name: claim one first"),
        None => bad(403, "a swap needs a name (MoonBrix on Kotia): claim one first"),
    }
}

const NOT_SURE: &str = "it is not sure yet whether your lock went out - please wait a moment";

/// Eine Sperre bauen (side "b": Taker beim Annehmen; side "a": Maker nach der Annahme)
fn lock(app: &App, account: &str, who: &Me, b: &Value) -> Result<Value, (u16, String)> {
    let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
    let row = row_of(who, &id)?;
    let book = book_of(&row);
    let me = who.at(book);
    let seller = maker_acct(&st(), &row).ok_or((409, "this offer was not made on this arcade".to_string()))?;
    let side = b["side"].as_str().unwrap_or("");
    // je Seite eine Sperre: eine zweite wuerde die erste aus dem Gedaechtnis der Box draengen, und mit ihr den Weg zurueck
    if let Some(l) = st().local.get(&id).filter(|l| side != "b" || l["b"]["taker"].as_str() == Some(me)).map(|l| &l["locks"][side]).filter(|l| !l.is_null()) {
        return bad(409, if l["unsure"] == true { NOT_SURE } else { "your side is already locked" });
    }
    let (x, y) = (ch(row_net(&row, "x")).ok_or((400, "chain".to_string()))?, ch(row_net(&row, "y")).ok_or((400, "chain".to_string()))?);
    let maker = row["maker"].as_str().unwrap_or("").to_string();
    let maker_pub = hex::decode(row["pub"].as_str().unwrap_or("")).unwrap_or_default();
    let from = b["from"].as_str().unwrap_or("");
    let (net, value, script, t, extra) = match side {
        "b" => {
            named(book, who)?;
            if maker == me {
                return bad(409, "you cannot take your own offer");
            }
            let arc_h = if book == crate::arc::NET {
                crate::ledger::look::height(book).filter(|_| crate::ledger::look::late(book).is_none()).ok_or((503, "The ARCADE node of this arcade is not ready right now, please try again in a few minutes.".to_string()))?.into()
            } else {
                kot_rows().map_err(|e| (503, e))?.1
            };
            if row["state"] != "open" || row["exp"].as_u64().unwrap_or(0) <= arc_h {
                return bad(409, "this offer is no longer open");
            }
            both_trade(x.net, y.net)?;
            if st().local.get(&id).is_some_and(|l| !l["b"].is_null() && l["b"]["taker"].as_str() != Some(me)) {
                return bad(409, "someone else is taking this offer right now");
            }
            // die Probe: A hat geantwortet (oder war gerade online), hoechstens 10 Minuten her
            let probed = st().probes.values().any(|p| p["offer"] == id.as_str() && p["by"] == who.acct.as_str() && now().saturating_sub(p["at"].as_u64().unwrap_or(0)) <= 600 && (!p["acked"].is_null() || p["online"] == true));
            if !probed {
                return bad(409, "the maker did not answer - they are not reachable right now");
            }
            if !has_push(&st(), &who.acct) {
                return bad(409, "turn on notifications first: a swap needs you to be reachable");
            }
            let from = own_of(&st(), &row).filter(|o| o["net"] == x.net).and_then(|o| o["address"].as_str().map(String::from)).ok_or((409, "this arcade does not know whose coins are offered here - the maker has to post the offer again".to_string()))?;
            let have = funds(app, x.net, &from).map_err(|e| (409, e))?;
            if have < row["n"].as_u64().unwrap_or(0) + spend_fee(x.net) {
                return bad(409, "the maker does not hold enough coins for this offer right now");
            }
            let d = b["d"].as_u64().unwrap_or(0) as u16;
            if !take_ok(d, row["dmin"].as_u64().unwrap_or(99) as u16, &hex33(b, "pub")?) {
                return bad(400, format!("the time must be between the maker's minimum ({} h) and {D_MAX} h", row["dmin"]));
            }
            let h = hex32(b, "h")?;
            // beide Ketten muessen gerade lesbar sein, bevor jemand sperrt
            height(x.net).map_err(|e| (503, format!("{}: {e}", chain_name(x.net))))?;
            let hy = height(y.net).map_err(|e| (503, e))?;
            let t = (hy + blocks_for(y, t_b_secs(d))) as u32;
            let script = htlc_script(&h, &maker_pub, &hex33(b, "pub")?, t);
            (y.net, row["m"].as_u64().unwrap_or(0), script, t, json!({"h": hex::encode(h), "d": d, "pub": b["pub"], "taker": me, "acct": who.acct}))
        }
        "a" => {
            if maker != me {
                return bad(403, "only the maker locks this side");
            }
            if row["state"] != "taken" {
                return bad(409, "the offer is not taken yet");
            }
            let take = &row["take"];
            if now().saturating_sub(take["t"].as_u64().unwrap_or(0)) > LOCK_A_WITHIN {
                return bad(409, "more than 2 hours since the offer was taken - the swap has lapsed, the taker's coins go back to them");
            }
            let ob = st().obs.get(&id).cloned().unwrap_or(Value::Null);
            if ob["b"]["state"] != "locked" || ob["b"]["confs"].as_u64().unwrap_or(0) < y.confs {
                return bad(409, format!("the taker's lock needs {} confirmations on {} first", y.confs, chain_name(y.net)));
            }
            let d = take["d"].as_u64().unwrap_or(0) as u16;
            let hy = height(y.net).map_err(|e| (503, e))?;
            if !a_may_lock(y, x, take["T"].as_u64().unwrap_or(0), hy, d) {
                return bad(409, "too late: the taker's lock would end too soon after yours - the swap lapses");
            }
            let h: [u8; 32] = hex::decode(take["H"].as_str().unwrap_or("")).ok().and_then(|v| v.try_into().ok()).ok_or((500, "H".to_string()))?;
            let taker_pub = hex::decode(take["pub"].as_str().unwrap_or("")).unwrap_or_default();
            let hx = height(x.net).map_err(|e| (503, e))?;
            let t = (hx + blocks_for(x, t_a_secs(d))) as u32;
            let script = htlc_script(&h, &taker_pub, &maker_pub, t);
            (x.net, row["n"].as_u64().unwrap_or(0), script, t, Value::Null)
        }
        _ => return bad(400, "side is a or b"),
    };
    let address = htlc_address(net, &script).ok_or((500, "no address".to_string()))?;
    let so = out_script(net, &script);
    let v = lock_offer(app, account, who, net, from, &address, &so, value, b)?;
    let pid = v["offer"].as_str().unwrap_or("").to_string();
    let names: serde_json::Map<String, Value> = [row["maker"].as_str(), extra["taker"].as_str()].into_iter().flatten().filter_map(|a| Some((a.to_string(), json!(the_name(book_of(&row), a)?)))).collect();
    st().pend_lock.insert(pid, json!({"offer": id, "side": side, "net": net, "script": hex::encode(&script), "out": hex::encode(&so), "t": t, "value": value, "address": address, "extra": extra, "row": row, "maker_acct": seller, "names": names}));
    let mut v = v;
    v["lock"] = json!({"chain": net, "address": address, "script": hex::encode(&script), "t": t, "value": value});
    Ok(v)
}

/// Sendet diese Anfrage auf eine geliehene Kette? (public.rs waits_for_others)
pub fn sends_lent(app: &App, path: &str, b: &Value) -> bool {
    let id = b["offer"].as_str().unwrap_or("");
    if path.ends_with("/locksend") {
        return crate::wallets::offer_is_lent(app, id);
    }
    let kind = b["kind"].as_str().unwrap_or("");
    kind == "redeem_b" && st().pend_spend.get(&(id.to_ascii_lowercase(), kind.to_string())).and_then(|p| p["net"].as_str().map(String::from))
        .is_some_and(|n| crate::wallets::own_port(&n).is_none())
}

/// Die signierte Sperre senden und merken
fn locksend(app: &App, account: &str, who: &Me, b: &Value) -> Result<Value, (u16, String)> {
    let pid = b["offer"].as_str().unwrap_or("").to_string();
    let p = st().pend_lock.get(&pid).cloned().ok_or((404, "lock offer unknown (build it again)".to_string()))?;
    let net = p["net"].as_str().unwrap_or("").to_string();
    let tx = app.offers.lock().unwrap().get(&pid).map(|o| o.1.clone()).ok_or((404, "lock offer unknown (build it again)".to_string()))?;
    let vout = tx["outputs"].as_array().and_then(|a| a.iter().position(|o| o["script"] == p["out"])).ok_or((500, "the lock output is missing".to_string()))? as u32;
    let txid = txid_of(&net, b["hex"].as_str().unwrap_or("")).map_err(|e| (400, e))?;
    if crate::chainwatch::follows(&net) {
        crate::chainwatch::watch(&net, p["out"].as_str().unwrap_or("")).map_err(|e| (503, format!("nothing sent: {e}")))?;
    }
    // schweigt der Knoten dabei, weiss niemand, ob die Sperre hinausging. Gemerkt wird sie trotzdem: ohne diesen Eintrag koennte die
    // Seite die Rueckzahlung nie unterschreiben (Website-Plan 2026-12-26, PB2)
    let body = json!({"offer": pid, "hex": b["hex"]});
    let sent = if net == crate::arc::NET {
        crate::send_offer(app, who.at(&net), &body).map(|_| ()).map_err(|e| e.1)
    } else {
        crate::wallets::pay_send(app, account, &body).map(|_| ())
    };
    if let Err(e) = sent.as_ref().map_err(Clone::clone) {
        if !crate::wallets::unsure(&e) {
            return bad(400, e);
        }
    }
    let id = p["offer"].as_str().unwrap_or("").to_string();
    let side = p["side"].as_str().unwrap_or("").to_string();
    let lockv = json!({"net": net, "txid": txid, "vout": vout, "value": p["value"], "script": p["script"], "t": p["t"], "address": p["address"], "at": now(), "by": who.acct, "unsure": sent.is_err()});
    {
        let mut g = st();
        g.pend_lock.remove(&pid);
        let rec = g.local.entry(id.clone()).or_insert_with(|| json!({"locks": {}, "pre": {}, "sent": {}, "pushed": {}}));
        rec["locks"][&side] = lockv.clone();
        // ab jetzt ist Geld gesperrt: die Zeile bleibt hier, auch wenn das Orderbuch schweigt
        if rec["row"]["state"] != "taken" {
            rec["row"] = p["row"].clone();
        }
        rec["maker_acct"] = p["maker_acct"].clone();
        if rec["names"].is_null() {
            rec["names"] = p["names"].clone();
        }
        if side == "b" {
            rec["b"] = p["extra"].clone();
        }
        save_local(&g);
    }
    watch(&net, p["address"].as_str().unwrap_or(""));
    if let Err(e) = sent {
        crate::log(&format!("Swap {}: Sperre {side} auf {net} ungewiss ({e}): {txid}", &id[..12.min(id.len())]));
        return bad(400, e);
    }
    crate::log(&format!("Swap {}: Sperre {side} auf {net} gesendet: {txid}", &id[..12.min(id.len())]));
    Ok(json!({"txid": txid, "vout": vout, "lock": lockv}))
}

/// Welche Sperre und welcher Schluessel zu einer Ausgabe gehoeren
fn spend_plan(row: &Value, loc: &Value, me: &str, kind: &str) -> Result<(String, Value, Vec<u8>, bool), (u16, String)> {
    let maker = row["maker"].as_str().unwrap_or("");
    let take = &row["take"];
    let taker = take["taker"].as_str().or(loc["b"]["taker"].as_str()).unwrap_or("");
    let maker_pub = hex::decode(row["pub"].as_str().unwrap_or("")).unwrap_or_default();
    let taker_pub = hex::decode(take["pub"].as_str().or(loc["b"]["pub"].as_str()).unwrap_or("")).unwrap_or_default();
    // (Sperre, Schluessel, Refund?)
    let (side, pubk, refund) = match kind {
        "refund_a" if me == maker => ("a", maker_pub, true),
        "redeem_a" if me == maker => ("b", maker_pub, false), // A holt HTLC_B ab (vorab, ohne S)
        "refund_b" if me == taker => ("b", taker_pub, true),
        "redeem_b" if me == taker => ("a", taker_pub, false), // B holt HTLC_A ab (mit S)
        _ => return bad(403, "not your step"),
    };
    let l = loc["locks"][side].clone();
    if l.is_null() {
        return bad(409, "that lock does not exist yet");
    }
    Ok((side.to_string(), l, pubk, refund))
}

/// Eine Ausgabe-Transaktion zum Signieren bauen: {tx} (der Browser rechnet den Signatur-Hash selbst)
fn spendtx(me: &Me, b: &Value) -> Result<Value, (u16, String)> {
    let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
    let kind = b["kind"].as_str().unwrap_or("").to_string();
    let row = row_of(me, &id).or_else(|e| if kind == "refund_b" { Ok(json!({"id": id})) } else { Err(e) })?;
    let loc = st().local.get(&id).cloned().unwrap_or(Value::Null);
    let (_, l, pubk, refund) = spend_plan(&row, &loc, me.at(book_of(&row)), &kind)?;
    let net = l["net"].as_str().unwrap_or("").to_string();
    let p = crate::wallets::params(&net).ok_or((400, "chain".to_string()))?;
    let to = b["to"].as_str().unwrap_or("");
    let to_script = crate::wallets::script_to(p, to).map_err(|e| (400, e))?;
    if kind == "redeem_b" {
        let o = st().obs.get(&id).cloned().unwrap_or(Value::Null);
        let c = ch(&net).ok_or((400, "chain".to_string()))?;
        if o["a"]["state"] != "locked" || o["a"]["confs"].as_u64().unwrap_or(0) < c.confs {
            return bad(409, format!("the maker's lock needs {} confirmations first", c.confs));
        }
        let left = l["t"].as_u64().unwrap_or(0).saturating_sub(o["h"][&net].as_u64().unwrap_or(u64::MAX)) * c.spacing;
        if left < REDEEM_MARGIN {
            return bad(409, "too late to collect safely: the maker's lock ends within the hour - both sides get refunded");
        }
    }
    let tx = spend_tx(&net, &l, &to_script, refund).map_err(|e| (400, e))?;
    st().pend_spend.insert((id.clone(), kind.clone()), json!({"tx": tx, "script": l["script"], "pub": hex::encode(&pubk), "net": net}));
    Ok(json!({"tx": tx, "kind": kind, "lock": l}))
}

/// Die Signatur des Browsers pruefen und merken (vorab) bzw. sofort senden (B holt ab, mit S)
fn sign(me: &Me, b: &Value) -> Result<Value, (u16, String)> {
    let id = b["offer"].as_str().unwrap_or("").to_ascii_lowercase();
    let kind = b["kind"].as_str().unwrap_or("").to_string();
    let p = st().pend_spend.get(&(id.clone(), kind.clone())).cloned().ok_or((404, "build the transaction first".to_string()))?;
    let net = p["net"].as_str().unwrap_or("").to_string();
    let script = hex::decode(p["script"].as_str().unwrap_or("")).unwrap_or_default();
    let pubk = hex::decode(p["pub"].as_str().unwrap_or("")).unwrap_or_default();
    let sig = hex::decode(b["sig"].as_str().unwrap_or("")).map_err(|_| (400, "sig is not hex".to_string()))?;
    let h = sighash(&p["tx"], &script, segwit(&net)).map_err(|e| (400, e))?;
    if !sig_ok(&h, &sig, &pubk) {
        return bad(400, "the signature does not check - nothing stored");
    }
    if kind != "redeem_b" {
        let mut g = st();
        let rec = g.local.entry(id.clone()).or_insert_with(|| json!({"locks": {}, "pre": {}, "sent": {}, "pushed": {}}));
        rec["pre"][&kind] = json!({"tx": p["tx"], "sig": hex::encode(&sig), "script": p["script"], "net": net});
        g.pend_spend.remove(&(id.clone(), kind.clone()));
        save_local(&g);
        return Ok(json!({"ok": true, "stored": kind}));
    }
    // B holt ab: S pruefen, senden, Secret merken, dann sofort A's vorab signiertes Abholen
    let row = row_of(me, &id)?;
    let hh: [u8; 32] = hex::decode(row["take"]["H"].as_str().unwrap_or("")).ok().and_then(|v| v.try_into().ok()).ok_or((500, "H".to_string()))?;
    let s = hex::decode(b["secret"].as_str().unwrap_or("")).map_err(|_| (400, "secret is not hex".to_string()))?;
    if s.len() != 32 || crate::sha256(&s) != hh {
        return bad(400, "that secret does not match this swap");
    }
    let raw = assemble(&p["tx"], &script, &sig, Some(&s), segwit(&net)).map_err(|e| (400, e))?;
    let txid = broadcast(&net, &raw).map_err(|e| (502, crate::wallets::refused("the node", e)))?;
    {
        let mut g = st();
        let rec = g.local.entry(id.clone()).or_insert_with(|| json!({"locks": {}, "pre": {}, "sent": {}, "pushed": {}}));
        rec["secret"] = json!(hex::encode(&s));
        rec["sent"]["redeem_b"] = json!(txid);
        g.pend_spend.remove(&(id.clone(), kind));
        save_local(&g);
    }
    crate::log(&format!("Swap {}: B holt ab ({net}): {txid}", &id[..12]));
    finish_maker(&id);
    Ok(json!({"ok": true, "txid": txid}))
}

/// A's vorab signiertes Abholen von HTLC_B mit dem Secret senden (einmal; der Waechter wiederholt bei Fehlern)
fn finish_maker(id: &str) -> Option<String> {
    let (pre, secret) = {
        let g = st();
        let r = g.local.get(id)?;
        if !r["sent"]["redeem_a"].is_null() {
            return None;
        }
        (r["pre"]["redeem_a"].clone(), hex::decode(r["secret"].as_str()?).ok()?)
    };
    if pre.is_null() {
        return None;
    }
    let net = pre["net"].as_str()?.to_string();
    let script = hex::decode(pre["script"].as_str()?).ok()?;
    let sig = hex::decode(pre["sig"].as_str()?).ok()?;
    let raw = assemble(&pre["tx"], &script, &sig, Some(&secret), segwit(&net)).ok()?;
    match broadcast(&net, &raw) {
        Ok(txid) => {
            let mut g = st();
            if let Some(r) = g.local.get_mut(id) {
                r["sent"]["redeem_a"] = json!(txid);
            }
            save_local(&g);
            crate::log(&format!("Swap {}: A's Abholen gesendet ({net}): {txid}", &id[..12]));
            Some(txid)
        }
        Err(e) => {
            crate::log(&format!("Swap {}: A's Abholen abgelehnt: {e}", &id[..12]));
            None
        }
    }
}

// ------------------------------------------------------------------ Waechter

/// Eine Sperre beobachten: {state: pending|locked|redeemed|refunded|spent, confs, spent_by}
fn observe(l: &Value, prev: &Value) -> Value {
    let net = l["net"].as_str().unwrap_or("");
    let (txid, vout) = (l["txid"].as_str().unwrap_or(""), l["vout"].as_u64().unwrap_or(0) as u32);
    let addr = l["address"].as_str().unwrap_or("");
    if crate::chainwatch::follows(net) {
        use crate::chainwatch::Seen;
        let script = hex::encode(out_script(net, &hex::decode(l["script"].as_str().unwrap_or("")).unwrap_or_default()));
        return match crate::chainwatch::look(net, &script, txid, vout, l["value"].as_u64().unwrap_or(0)) {
            None => prev.clone(),
            Some(Seen::Pending) => json!({"state": "pending", "confs": 0}),
            Some(Seen::Locked { confs }) => json!({"state": "locked", "confs": confs}),
            Some(Seen::Spent { by, height }) => json!({"state": "spent", "spent_by": by, "spent_height": height, "confs": prev["confs"]}),
        };
    }
    match coins(net, addr) {
        Ok(cs) => {
            if let Some(c) = cs.iter().find(|c| c.0 == txid && c.1 == vout) {
                return json!({"state": "locked", "confs": c.3});
            }
        }
        Err(_) => return prev.clone(),
    }
    match spender(net, txid, vout) {
        Ok(Some((t, h))) => json!({"state": "spent", "spent_by": t, "spent_height": h, "confs": prev["confs"]}),
        // nicht (mehr) unter den Coins und kein bekannter Spender: noch unbestaetigt (ARCADE zeigt nur Bestaetigte)
        // oder ausgegeben, ohne dass der Knoten es sagen kann
        _ if prev["state"] == "locked" => json!({"state": "spent", "confs": prev["confs"]}),
        _ => json!({"state": "pending", "confs": 0}),
    }
}

/// so tief vergraben gilt das Ausgeben einer Sperre als endgueltig (weniger als chainwatch KEEP)
const FINAL: u64 = 100;

/// Ausgegeben: Abholen (Secret) oder Refund? Nur was diese Box selbst gesendet hat, sonst bleibt es "spent"
fn name_spend(rec: &Value, ob: &mut Value) {
    if ob["state"] != "spent" {
        return;
    }
    let Some(by) = ob["spent_by"].as_str().map(str::to_string) else { return };
    let sent = |k: &str| rec["sent"][k].as_str() == Some(by.as_str());
    if sent("refund_a") || sent("refund_b") {
        ob["state"] = json!("refunded");
    } else if sent("redeem_a") || sent("redeem_b") {
        ob["state"] = json!("redeemed");
    }
}

/// Der Waechter hat die Adresse vergessen: die Sperre ist laengst ausgegeben, und zwar durch die Transaktion, die diese
/// Box dafuer gesendet hat (A holt Sperre b ab, B Sperre a). Ohne eine solche: unbekannt, nichts behaupten.
fn forgotten_end(rec: &Value, side: &str) -> Option<Value> {
    let (redeem, refund) = if side == "a" { ("redeem_b", "refund_a") } else { ("redeem_a", "refund_b") };
    [(redeem, "redeemed"), (refund, "refunded")].iter().find_map(|(k, state)| rec["sent"][*k].as_str().map(|t| json!({"state": state, "spent_by": t})))
}

/// Darf eine ausgegebene Sperre als abgeschlossen gelten? Aus dem Abholen von Sperre a kommt das Secret, mit dem A
/// Sperre b abholt: erst wenn es gespeichert ist (oder a an A zurueckging).
fn secret_safe(rec: &Value, side: &str, ob: &Value) -> bool {
    side != "a" || rec["secret"].is_string() || ob["state"] == "refunded"
}

/// Die Ausgabe-Skripte (hex) aller Sperren auf `net`, deren Ende noch nicht gemerkt ist
fn open_scripts(local: &serde_json::Map<String, Value>, net: &str) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for rec in local.values() {
        for side in ["a", "b"] {
            let l = &rec["locks"][side];
            if l["net"] == net && rec["end"][side].is_null() {
                out.insert(hex::encode(out_script(net, &hex::decode(l["script"].as_str().unwrap_or("")).unwrap_or_default())));
            }
        }
    }
    out
}

/// Fuer den Block-Waechter: was er noch nicht vergessen darf
pub fn unfinished(net: &str) -> std::collections::BTreeSet<String> {
    open_scripts(&st().local, net)
}

/// Ist das Ausgeben tief genug vergraben, um es fuer immer zu merken?
fn is_final(ob: &Value, height: Option<u64>) -> bool {
    matches!(ob["state"].as_str(), Some("spent") | Some("redeemed") | Some("refunded"))
        && ob["spent_by"].is_string()
        && ob["spent_height"].as_u64().zip(height).is_some_and(|(s, h)| h >= s + FINAL)
}

/// Eine Sperre, bei deren Senden der Knoten schwieg. Some(true): sie ist zu sehen. Some(false): sie ging nie hinaus (der eigene
/// Knoten antwortet wieder und kennt sie auch nach zehn Minuten nicht, oder ihre Frist ist um und niemand sah sie). `known`: die
/// Antwort von waiting::state, None ohne Antwort
fn settled(seen: bool, known: Option<&Value>, age: u64, height: Option<u64>, t: u64) -> Option<bool> {
    if seen || known.is_some_and(|k| k["known"] == true) {
        return Some(true);
    }
    (known?["sure"] == true && age > 600 || height.is_some_and(|h| h >= t)).then_some(false)
}

fn tick() {
    let bk = books(None);
    drop_own(&bk);
    let rows = &bk.rows;
    let (local, prev_obs) = {
        let g = st();
        (g.local.clone(), g.obs.clone())
    };
    let mut heights = json!({});
    for c in &CHAINS {
        if let Ok(h) = height(c.net) {
            heights[c.net] = json!(h);
        }
    }
    for (net, most, now) in &PACES {
        if prev_obs.get("_h").is_none_or(|h| h[*net] != heights[*net]) {
            if let Some(p) = heights[*net].as_u64().and_then(|h| pace_at(net, *most, h)) {
                now.store(p, Ordering::Relaxed);
            }
        }
    }
    let mut new_obs: HashMap<String, Value> = HashMap::new();
    new_obs.insert("_h".into(), heights.clone());
    for (id, rec) in &local {
        let row = rows.iter().find(|r| r["id"].as_str() == Some(id.as_str())).cloned().unwrap_or(Value::Null);
        let prev = prev_obs.get(id).cloned().unwrap_or(Value::Null);
        let mut o = json!({"h": heights});
        for side in ["a", "b"] {
            let l = &rec["locks"][side];
            if !l.is_null() {
                // einmal endgueltig ausgegeben bleibt es dabei, auch wenn der Waechter die Sperre spaeter vergisst
                if !rec["end"][side].is_null() {
                    o[side] = rec["end"][side].clone();
                    continue;
                }
                let net = l["net"].as_str().unwrap_or("");
                let mut ob = observe(l, &prev[side]);
                if l["unsure"] == true {
                    let seen = matches!(ob["state"].as_str(), Some("locked") | Some("spent"));
                    let known = if seen { None } else { crate::waiting::state(net, l["txid"].as_str().unwrap_or("")).ok() };
                    let age = now().saturating_sub(l["at"].as_u64().unwrap_or(0));
                    if let Some(out) = settled(seen, known.as_ref(), age, heights[net].as_u64(), l["t"].as_u64().unwrap_or(u64::MAX)) {
                        let mut g = st();
                        if let Some(r) = g.local.get_mut(id) {
                            if out {
                                r["locks"][side]["unsure"] = json!(false);
                            } else {
                                r["locks"][side] = Value::Null;
                                if side == "b" {
                                    r["b"] = Value::Null;
                                }
                            }
                        }
                        save_local(&g);
                        drop(g);
                        crate::log(&format!("Swap {}: Sperre {side} ({net}) {}", &id[..12], if out { "ist draussen" } else { "ging nie hinaus, vergessen" }));
                        if !out {
                            continue;
                        }
                    }
                }
                name_spend(rec, &mut ob);
                let mut end = is_final(&ob, heights[net].as_u64()) && secret_safe(rec, side, &ob);
                if ob["state"] == "pending" && crate::chainwatch::follows(net) {
                    let script = hex::encode(out_script(net, &hex::decode(l["script"].as_str().unwrap_or("")).unwrap_or_default()));
                    if let Some(e) = forgotten_end(rec, side).filter(|_| crate::chainwatch::forgot(net, &script)) {
                        ob = e;
                        end = true;
                    }
                }
                if end {
                    let mut g = st();
                    if let Some(r) = g.local.get_mut(id) {
                        r["end"][side] = ob.clone();
                    }
                    save_local(&g);
                    crate::log(&format!("Swap {}: Sperre {side} ({net}) endgueltig {}", &id[..12], ob["state"].as_str().unwrap_or("")));
                }
                o[side] = ob;
            }
        }
        // das Secret aus B's Abholen (wenn B es nicht ueber diese Box gesendet hat)
        if rec["secret"].is_null() && o["a"]["state"] == "spent" {
            if let (Some(t), Some(hh)) = (o["a"]["spent_by"].as_str(), row["take"]["H"].as_str().and_then(|h| hex::decode(h).ok()).and_then(|v| <[u8; 32]>::try_from(v).ok())) {
                let net = rec["locks"]["a"]["net"].as_str().unwrap_or("");
                if let Ok(raw) = rawtx(net, t, o["a"]["spent_height"].as_u64()) {
                    if let Some(s) = find_secret(&raw, net, &hh) {
                        let mut g = st();
                        if let Some(r) = g.local.get_mut(id) {
                            r["secret"] = json!(hex::encode(s));
                        }
                        save_local(&g);
                        crate::log(&format!("Swap {}: Secret aus der Kette gelesen", &id[..12]));
                    }
                }
            }
        }
        new_obs.insert(id.clone(), o.clone());
        // A's Abholen, sobald das Secret da ist (solange HTLC_B gesperrt ist)
        if o["b"]["state"] == "locked" || o["b"]["state"] == "pending" {
            let has_secret = st().local.get(id).is_some_and(|r| !r["secret"].is_null() && r["sent"]["redeem_a"].is_null());
            if has_secret {
                finish_maker(id);
            }
        }
        // Refunds nach Ablauf der Frist
        for (side, kind) in [("a", "refund_a"), ("b", "refund_b")] {
            let l = &rec["locks"][side];
            if l.is_null() || o[side]["state"] != "locked" || !rec["sent"][kind].is_null() || rec["pre"][kind].is_null() {
                continue;
            }
            let net = l["net"].as_str().unwrap_or("");
            if heights[net].as_u64().unwrap_or(0) < l["t"].as_u64().unwrap_or(u64::MAX) {
                continue;
            }
            let pre = &rec["pre"][kind];
            let (Ok(script), Ok(sig)) = (hex::decode(pre["script"].as_str().unwrap_or("")), hex::decode(pre["sig"].as_str().unwrap_or(""))) else { continue };
            let Ok(raw) = assemble(&pre["tx"], &script, &sig, None, segwit(net)) else { continue };
            match broadcast(net, &raw) {
                Ok(txid) => {
                    let mut g = st();
                    if let Some(r) = g.local.get_mut(id) {
                        r["sent"][kind] = json!(txid);
                    }
                    save_local(&g);
                    crate::log(&format!("Swap {}: Refund {side} gesendet ({net}): {txid}", &id[..12]));
                    let who = if side == "a" { maker_acct(&st(), &row) } else { taker_acct(&row, rec) };
                    if let Some(w) = who {
                        notify(&w, "refund", "Swap refunded", "Your locked coins went back to you.", id, None, 3600);
                    }
                }
                Err(e) => crate::log(&format!("Swap {}: Refund {side} abgelehnt: {e}", &id[..12])),
            }
        }
    }
    st().obs = new_obs;
    tell(&bk, &local);
}

/// Nachweise zu Angeboten, die vorbei sind: weg damit
fn drop_own(bk: &Books) {
    let t = now();
    let mut g = st();
    let n = g.own.len();
    g.own.retain(|k, o| {
        let book = if o["book"] == crate::arc::NET { crate::arc::NET } else { "kot" };
        !own_over(k, o, &bk.rows, bk.heights.get(book).copied(), t)
    });
    if g.own.len() != n {
        save_own(&g);
    }
}

/// so lange vor dem Ende einer Frist erinnert die Box, wenn die erste Meldung laenger als REMIND_AFTER her ist
const REMIND_LOCK: u64 = 45 * 60;
const REMIND_COLLECT: u64 = 3600;
const REMIND_AFTER: u64 = 900;

/// Eine Meldung: unter `key` merkt sich der Swap, dass sie draussen ist
#[derive(Debug, PartialEq)]
struct News {
    key: &'static str,
    kind: &'static str,
    title: &'static str,
    body: &'static str,
    until: Option<u64>,
}

/// Was einer Seite gerade zu sagen ist, aus ihrer Ansicht des Swaps (`describe`): erst wenn der Knopf auf der Seite wirklich geht
/// (E16). Ohne Betraege, Adressen und Namen (Swap-Plan 2026-12-08)
fn news(s: &Value, pushed: &Value, t: u64) -> Option<News> {
    // vor 2026-12-29 stand dort true statt der Zeit
    let told = |k: &str| pushed[k].as_u64().or((pushed[k] == true).then_some(0));
    let turn = |key: &'static str, again: &'static str, kind: &'static str, by: &Value, ahead: u64, first: (&'static str, &'static str), then: &'static str| {
        let until = by.as_u64()?;
        match told(key) {
            None => Some(News { key, kind, title: first.0, body: first.1, until: Some(until) }),
            Some(at) if told(again).is_none() && t >= at + REMIND_AFTER && until > t && until - t <= ahead => {
                Some(News { key: again, kind, title: "Swap: time is running out", body: then, until: Some(until) })
            }
            _ => None,
        }
    };
    let maker = s["role"] == "maker";
    match s["turn"].as_str() {
        Some("lock") if maker => turn("taken", "remind_a", "taken", &s["lock_by"], REMIND_LOCK,
            ("Lock your side of the swap", "Your swap offer was taken and the other side is locked. It is your turn."),
            "Lock your side soon. After that the swap is off and the coins go back."),
        Some("redeem") if !maker => turn("alocked", "remind_b", "collect", &s["collect_by"], REMIND_COLLECT,
            ("Collect your swap", "The other side has locked. Collect your coins now."),
            "Collect your coins soon. After that the swap is off and the coins go back."),
        _ => {
            // fertig, sobald die Coins dieser Seite in einem Block stehen: beim Maker aus Sperre b, beim Taker aus Sperre a
            let (key, side) = if maker { ("done_a", "b") } else { ("done_b", "a") };
            let there = !s["locks"][side]["spent_height"].is_null();
            (s["done"] == true && s["refunded"] != true && there && told(key).is_none())
                .then_some(News { key, kind: "done", title: "Swap finished", body: "Your coins have arrived.", until: None })
        }
    }
}

/// Alle Sperren dieses Swaps sind endgueltig ausgegeben: dazu gibt es nichts mehr zu sagen
fn over(rec: &Value) -> bool {
    ["a", "b"].iter().all(|s| rec["locks"][s].is_null() || !rec["end"][s].is_null())
}

/// Nach jedem Blick des Waechters: wer etwas wissen muss, bekommt genau eine Meldung dazu. `before`: der Stand vor diesem Blick
fn tell(bk: &Books, before: &serde_json::Map<String, Value>) {
    let alive: Vec<&Value> = bk.rows.iter().filter(|r| r["id"].as_str().and_then(|id| before.get(id)).is_some_and(|rec| !over(rec))).collect();
    if alive.is_empty() {
        return;
    }
    let t = now();
    let mut out: Vec<(String, String, News)> = Vec::new();
    {
        let mut g = st();
        let mut ended = Vec::new();
        for row in alive {
            let id = row["id"].as_str().unwrap_or("");
            let rec = g.local.get(id).cloned().unwrap_or(Value::Null);
            let pushed = rec["pushed"].clone();
            let sides = [(row["maker"].as_str(), maker_acct(&g, row)), (row["take"]["taker"].as_str(), taker_acct(row, &rec))];
            for (who, acct) in sides.into_iter().filter_map(|(w, a)| Some((w?, a?))) {
                let s = describe(&g, row, who, bk.height(book_of(row)));
                if s["done"] == true && s["ended"].is_null() {
                    ended.push(id.to_string());
                }
                if let Some(n) = news(&s, &pushed, t) {
                    out.push((id.to_string(), acct, n));
                }
            }
        }
        // erst merken, dann senden: lieber einmal keine Meldung als dieselbe immer wieder
        for id in &ended {
            if let Some(r) = g.local.get_mut(id) {
                r["ended"] = json!(t);
            }
        }
        for (id, _, n) in &out {
            if let Some(r) = g.local.get_mut(id) {
                r["pushed"][n.key] = json!(t);
            }
        }
        if !ended.is_empty() || !out.is_empty() {
            save_local(&g);
        }
    }
    for (id, who, n) in out {
        let ttl = n.until.map_or(86_400, |u| u.saturating_sub(t)).clamp(60, 86_400) as u32;
        notify(&who, n.kind, n.title, n.body, &id, n.until, ttl);
    }
}

/// Der Waechter: alle 20 Sekunden
pub fn run() {
    loop {
        if enabled() {
            tick();
        }
        std::thread::sleep(std::time::Duration::from_secs(20));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use k256::ecdsa::SigningKey;

    fn key(n: u8) -> (SigningKey, Vec<u8>) {
        let sk = SigningKey::from_slice(&[n; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        (sk, pk)
    }

    fn sign_h(sk: &SigningKey, h: &[u8; 32]) -> Vec<u8> {
        let (sig, _) = sk.sign_prehash_recoverable(h).unwrap();
        let sig = sig.normalize_s().unwrap_or(sig);
        let mut v = sig.to_der().as_bytes().to_vec();
        v.push(1);
        v
    }

    /// Dieselben Werte rechnet der Browser (web/arcade/swap.js, mit node --jitless nachgerechnet 2026-12-08):
    /// Skript, Ausgabe-Skripte und beide Signatur-Hashes muessen Byte fuer Byte gleich sein
    #[test]
    fn browser_computes_the_same() {
        let pk = |n: u8| key(n).1;
        let s = htlc_script(&[1; 32], &pk(1), &pk(2), 13_100);
        assert_eq!(hex::encode(&pk(1)), "031b84c5567b126440995d3ed5aaba0565d71e1834604819ff9c17f5e9d5dd078f");
        assert_eq!(hex::encode(&s), "6382012088a82001010101010101010101010101010101010101010101010101010101010101018821031b84c5567b126440995d3ed5aaba0565d71e1834604819ff9c17f5e9d5dd078f67022c33b17521024d4b6cd1361032ca9bd2aeb9d900aa4d45d9ead80ac9423374c451a7254d076668ac");
        assert_eq!(hex::encode(out_script("arctest", &s)), "a914df218be0a3383796adaf46ccdef01d80406c6c0f87");
        assert_eq!(hex::encode(out_script("ltctest", &s)), "0020ff5ec5a32e4807b895620c37360a25333dc5f7120084dc3afa71fbe4e088b3f1");
        let tx = |seg: bool| json!({"version": if seg { 2 } else { 1 }, "locktime": 13_100, "inputs": [{"txid": "03".repeat(32), "vout": 1, "amount": 10_000_000u64, "sequence": 0xffff_fffeu32, "script": hex::encode(&s)}],
            "outputs": [{"value": 9_990_000u64, "script": format!("0014{}", "11".repeat(20))}]});
        assert_eq!(hex::encode(sighash(&tx(false), &s, false).unwrap()), "daedb620ba18b55c761aae2e443ac30e400cc42c4f7ee52f28205329de82e735");
        assert_eq!(hex::encode(sighash(&tx(true), &s, true).unwrap()), "de107eefd0b3ff9d59e91231f74aaa13e8caa56a25d6910ef015f38f0f557151");
        // Kotia: die Zeit steht nach der Version, auch im Signatur-Hash (Browser 2026-12-09)
        let mut kt = tx(false);
        kt["time"] = json!(1_796_000_000u64);
        assert_eq!(hex::encode(sighash(&kt, &s, false).unwrap()), "e86c367802c14c14e1ea5b69bc50269268e21f1a1ac66bab1210baa8ad88a4e7");
        // und die Signatur des Browsers (noble, Schluessel 2 x 32) nimmt die Box an
        let sig = hex::decode("304402203944d2b057673c8d9d0ff0c65c3327ccddd1c35fefc39645102c5dc1df9450e70220465500593f58abe3b5931329e62e204488eccf902745ac40a2072bf3d0b9fc7401").unwrap();
        assert!(sig_ok(&sighash(&tx(true), &s, true).unwrap(), &sig, &pk(2)));
    }
    #[test]
    fn offer_rules() {
        let (_, pk) = key(3);
        for book in BOOKS {
            assert!(offer_ok(book, 5, 1, 2, 1, 6, &pk, 101, 100) && offer_ok(book, 1, 1, 8, 1, 6, &pk, 101, 100));
            assert!(!offer_ok(book, 9, 1, 2, 1, 6, &pk, 101, 100)); // unbekannte Kette
            assert!(!offer_ok(book, 5, 1, 5, 1, 6, &pk, 101, 100)); // dieselbe Kette
            assert!(!offer_ok(book, 5, 1, 2, 1, 1, &pk, 101, 100)); // Frist zu kurz
            assert!(offer_ok(book, 5, 1, 2, 1, 6, &pk, 100 + valid_max(book), 100) && !offer_ok(book, 5, 1, 2, 1, 6, &pk, 101 + valid_max(book), 100));
        }
        // wie MoonBrix (Kotia, 140 s) und arcledger swaps.rs VALID_MAX (150 s)
        assert_eq!([valid_max("kot"), valid_max("arctest")], [7 * 86_400 / 140 + 100, 4132]);
        assert!(take_ok(6, 6, &pk) && !take_ok(5, 6, &pk) && !take_ok(49, 6, &pk));
    }

    #[test]
    fn a_finished_swap_stays_finished() {
        let rec = json!({"sent": {"redeem_a": "aa", "redeem_b": "bb"}});
        let mut ob = json!({"state": "spent", "spent_by": "aa", "spent_height": 1000, "confs": 3});
        name_spend(&rec, &mut ob);
        assert_eq!(ob["state"], "redeemed");
        assert!(!is_final(&ob, None) && !is_final(&ob, Some(1099)) && is_final(&ob, Some(1100)));
        // im Mempool ausgegeben oder noch gesperrt: nie endgueltig
        assert!(!is_final(&json!({"state": "spent", "spent_by": "aa", "spent_height": null}), Some(9999)));
        assert!(!is_final(&json!({"state": "locked", "confs": 500}), Some(9999)));
        // vergessen: jede Sperre mit der Transaktion, die sie ausgab; ohne eigene Sendung keine Behauptung
        assert_eq!(forgotten_end(&rec, "b").unwrap(), json!({"state": "redeemed", "spent_by": "aa"}));
        assert_eq!(forgotten_end(&rec, "a").unwrap(), json!({"state": "redeemed", "spent_by": "bb"}));
        assert_eq!(forgotten_end(&json!({"sent": {"refund_b": "cc"}}), "b").unwrap()["state"], "refunded");
        assert!(forgotten_end(&json!({"sent": {"refund_b": "cc"}}), "a").is_none());
        assert!(forgotten_end(&json!({"sent": {}}), "b").is_none());
        // ein Stand ohne "end" (vor dieser Fassung) nimmt es auf
        let mut old = rec.clone();
        old["end"]["b"] = ob;
        assert_eq!(old["end"]["b"]["state"], "redeemed");
        assert!(old["end"]["a"].is_null());
    }

    /// Der Knoten schwieg beim Senden der Sperre: gemerkt bleibt sie, bis feststeht, was daraus wurde
    #[test]
    fn a_lock_nobody_answered_for_is_kept_until_it_is_clear() {
        let (yes, no, lent) = (json!({"known": true, "sure": true}), json!({"known": false, "sure": true}), json!({"known": false, "sure": false}));
        assert_eq!(settled(true, None, 0, None, 100), Some(true), "in a block or waiting on its address");
        assert_eq!(settled(false, Some(&yes), 0, Some(50), 100), Some(true));
        assert_eq!(settled(false, Some(&no), 600, Some(50), 100), None, "the node may still have it in its queue");
        assert_eq!(settled(false, Some(&no), 601, Some(50), 100), Some(false));
        assert_eq!(settled(false, Some(&lent), 9999, Some(99), 100), None, "a borrowed chain cannot say no");
        assert_eq!(settled(false, Some(&lent), 9999, Some(100), 100), Some(false));
        assert_eq!(settled(false, None, 9999, Some(100), 100), None, "no answer is never a no");
    }

    #[test]
    fn a_lock_is_held_until_the_secret_is_stored() {
        let spent = json!({"state": "spent", "spent_by": "bb", "spent_height": 1});
        assert!(!secret_safe(&json!({}), "a", &spent));
        assert!(secret_safe(&json!({"secret": "07"}), "a", &spent));
        assert!(secret_safe(&json!({}), "a", &json!({"state": "refunded"})));
        assert!(secret_safe(&json!({}), "b", &spent));
        let script = htlc_script(&[1; 32], &key(1).1, &key(2).1, 1_600_000);
        let out = hex::encode(out_script("main", &script));
        let mut local = serde_json::Map::new();
        local.insert("x".into(), json!({"locks": {"a": {"net": "main", "script": hex::encode(&script)}}}));
        assert!(open_scripts(&local, "main").contains(&out));
        assert!(open_scripts(&local, "kot").is_empty());
        local["x"]["end"]["a"] = spent;
        assert!(open_scripts(&local, "main").is_empty());
    }

    #[test]
    fn timing_rules() {
        let (a, l, b) = (ch("kot").unwrap(), ch("ltctest").unwrap(), ch("btctest").unwrap());
        assert_eq!(ch("arctest").map(|c| (c.id, c.confs)), Some((1, 3)));
        assert_eq!(blocks_for(a, 3600), 33); // 3600 s / 140 s mit Aufschlag
        assert_eq!(blocks_for(b, 3600), 8);
        // frisch angenommen: d = 6 -> T_B = 14 h * 1.25; A darf sperren
        let t_b = 1000 + blocks_for(l, t_b_secs(6));
        assert!(a_may_lock(l, a, t_b, 1000, 6));
        // 7 Stunden spaeter nicht mehr (17.5 h - 7 h < 7.5 h + 4 h)
        assert!(!a_may_lock(l, a, t_b, 1000 + 7 * 24, 6));
        assert!(a_may_lock(l, b, 1000 + blocks_for(l, t_b_secs(2)), 1000, 2));
    }

    #[test]
    fn deadlines_on_kotia_follow_its_last_blocks() {
        let t = 1_800_000_000;
        assert_eq!(pace(t, t + 100 * 70, KOT_SPACING), 70);
        assert_eq!(pace(t, t + 100 * 139 + 99, KOT_SPACING), 139); // lieber ein Block mehr
        // langsamer als bisher (ein Stillstand von zwei Tagen): wie bisher
        assert_eq!(pace(t, t + 2 * 86_400, KOT_SPACING), KOT_SPACING);
        assert_eq!(pace(t, t - 5, KOT_SPACING), 1);
        // doppelt so schnell: doppelt so viele Bloecke fuer dieselbe Zeit
        let (k, l) = (ch("kot").unwrap(), ch("ltctest").unwrap());
        let fast = Ch { spacing: 70, ..k };
        assert_eq!((blocks_for(k, t_a_secs(6)), blocks_for(fast, t_a_secs(6))), (193, 386));
        // eine KOT-Sperre aus der Zeit davor endet jetzt zu frueh: A sperrt nicht mehr dagegen, gegen eine neue schon
        assert!(a_may_lock(k, l, 1000 + blocks_for(k, t_b_secs(6)), 1000, 6));
        assert!(!a_may_lock(fast, l, 1000 + blocks_for(k, t_b_secs(6)), 1000, 6));
        assert!(a_may_lock(fast, l, 1000 + blocks_for(fast, t_b_secs(6)), 1000, 6));
    }

    /// Echte Coins nur gegen echte: PEP wartet mit KOT, und ohne geliehenes PEP tauscht auch KOT nicht
    #[test]
    fn coins_are_swapped_for_their_own_kind() {
        assert_eq!(paired(&["ltctest", "btctest", "main"]), ["ltctest", "btctest"]);
        assert_eq!(paired(&["ltctest", "btctest", "main", "kot"]), ["ltctest", "btctest", "main", "kot"]);
        assert_eq!(paired(&["ltctest", "btctest", "kot"]), ["ltctest", "btctest"]);
        assert!(paired(&["ltctest", "kot"]).is_empty() && paired(&[]).is_empty());
        // jede Kette gehoert zu genau einer Gruppe
        assert_eq!(CHAINS.iter().filter(|c| real(c.net)).map(|c| c.net).collect::<Vec<_>>(), ["main", "kot", "ltc", "btc"]);
        assert_eq!(CHAINS.iter().filter(|c| !real(c.net)).map(|c| c.net).collect::<Vec<_>>(), ["arctest", "ltctest", "btctest", "test"]);
        assert_eq!(CHAINS.iter().map(|c| c.id).collect::<std::collections::BTreeSet<_>>().len(), CHAINS.len());
        assert_eq!(both_trade("ltc", "ltctest").unwrap_err().0, 400);
        assert_eq!(both_trade("arctest", "kot").unwrap_err().0, 400);
    }

    /// Der Nachweis gilt fuer Legacy, Native und Nested SegWit desselben Schluessels, und nur fuer dieses eine Angebot
    #[test]
    fn the_coins_of_an_offer_are_shown_to_be_ones_own() {
        let (sk, pk) = key(41);
        let h = crate::hash160(&pk);
        let text = proof_text("arcade.example", "ltctest", "tltc1x", "arctest", &hex::encode(&pk), 26_000);
        assert_eq!(text, format!("monos-swap\narcade.example\nltctest\ntltc1x\narctest\n{}\n26000", hex::encode(&pk)));
        let magic = crate::sig_magic();
        let mut m = crate::varint(magic.len());
        m.extend(magic.as_bytes());
        m.extend(crate::varint(text.len()));
        m.extend(text.as_bytes());
        let (sig, rec) = sk.sign_prehash_recoverable(&crate::dsha(&m)).unwrap();
        let mut raw = vec![31 + rec.to_byte()];
        raw.extend(sig.to_bytes());
        let sig = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, raw);
        assert_eq!(crate::signer(&sig, &text), Some(h));
        assert_ne!(crate::signer(&sig, &text.replace("26000", "26001")), Some(h));
        assert!(crate::signer("zz", &text).is_none());
        let native = [&[0x00, 0x14][..], &h].concat();
        for (net, hrp) in [("ltctest", "tltc"), ("btctest", "tb")] {
            let p = crate::wallets::params(net).unwrap();
            assert!(owned_by(net, &crate::b58check(p.p2pkh_version, &h), &h));
            assert!(owned_by(net, &bech32_encode(hrp, 0, &h), &h));
            assert!(owned_by(net, &crate::b58check(p.p2sh_version, &crate::hash160(&native)), &h));
            assert!(!owned_by(net, &bech32_encode(hrp, 0, &[7; 20]), &h));
        }
        let p = crate::wallets::params("test").unwrap();
        assert!(owned_by("test", &crate::b58check(p.p2pkh_version, &h), &h));
        assert!(!owned_by("test", &crate::b58check(p.p2sh_version, &crate::hash160(&native)), &h), "no SegWit there");
        assert!(!owned_by("test", "", &h));
    }

    /// Ein Nachweis bleibt, solange sein Angebot offen ist; wenige je Konto
    #[test]
    fn a_proof_ends_with_its_offer() {
        let o = json!({"acct": "K1", "book": "arctest", "maker": "a1", "net": "ltctest", "address": "x", "until": 5_000, "at": 1_000});
        let row = |state: &str, exp: u64| vec![json!({"pub": "02aa", "maker": "a1", "state": state, "exp": exp})];
        assert!(!own_over("02aa", &o, &row("open", 50), Some(49), 9_999_999));
        assert!(own_over("02aa", &o, &row("open", 50), Some(50), 0) && own_over("02aa", &o, &row("taken", 50), Some(10), 0));
        // nie gesendet: nach zwei Tagen weg; schweigt das Orderbuch, bleibt er bis zu seinem Ende
        assert!(!own_over("02aa", &o, &[], Some(10), 1_000 + 2 * 86_400) && own_over("02aa", &o, &[], Some(10), 1_001 + 2 * 86_400));
        assert!(!own_over("02aa", &o, &[], None, 5_000) && own_over("02aa", &o, &[], None, 5_001));
        let mut g = St::default();
        for i in 0..8u64 {
            keep_own(&mut g, format!("k{i}"), json!({"acct": "K1", "at": i}));
        }
        keep_own(&mut g, "other".into(), json!({"acct": "K2", "at": 0}));
        assert_eq!(g.own.keys().map(String::as_str).collect::<std::collections::BTreeSet<_>>(), ["k3", "k4", "k5", "k6", "k7", "other"].into());
        // eine fremde Zeile mit demselben Schluessel ist nicht gemeint
        g.own.insert("02aa".into(), o);
        assert!(own_of(&g, &json!({"pub": "02aa", "maker": "a1", "book": "arctest"})).is_some());
        assert!(own_of(&g, &json!({"pub": "02aa", "maker": "a2", "book": "arctest"})).is_none() && own_of(&g, &json!({"pub": "02aa", "maker": "a1"})).is_none());
    }

    /// Auf ARCADE zaehlt eine Annahme nur mit der Sperre, die durch diese Box ging
    #[test]
    fn an_acceptance_counts_with_its_lock_only() {
        let rec = json!({"b": {"taker": "a2", "h": "11", "pub": "03", "d": 6}, "locks": {"b": {"txid": "ff", "vout": 1, "t": 77}}});
        let take = json!({"taker": "a2", "H": "11", "pub": "03", "d": 6, "lock": "ff", "vout": 1, "T": 77, "t": 5});
        assert!(same_take(&rec, &take) && !same_take(&rec, &Value::Null));
        for (k, v) in [("taker", json!("a3")), ("H", json!("12")), ("pub", json!("02")), ("d", json!(7)), ("lock", json!("fe")), ("vout", json!(0)), ("T", json!(78))] {
            let mut t = take.clone();
            t[k] = v;
            assert!(!same_take(&rec, &t), "{k}");
        }
    }

    /// Schweigt das Orderbuch, gehen die laufenden Swaps mit ihrer Abschrift weiter
    #[test]
    fn a_running_swap_does_not_need_its_order_book() {
        let mut local = serde_json::Map::new();
        local.insert("t".into(), json!({"b": {"taker": "a2"}, "row": {"id": "t", "state": "taken", "book": "arctest", "take": {"taker": "a2"}}}));
        local.insert("l".into(), json!({"b": {"taker": "a2"}, "row": {"id": "l", "state": "open", "book": "arctest"}}));
        local.insert("old".into(), json!({"locks": {}}));
        let mut rows = Vec::new();
        keep_rows(&mut rows, &local);
        assert_eq!(rows.iter().map(|r| (r["id"].as_str().unwrap(), r["state"].as_str().unwrap())).collect::<std::collections::BTreeSet<_>>(), [("l", "open"), ("t", "taken")].into());
        // antwortet es, gilt fuer Angenommenes die Abschrift, fuer das andere das Orderbuch
        let mut rows = vec![json!({"id": "t", "state": "cancelled"}), json!({"id": "l", "state": "cancelled"})];
        keep_rows(&mut rows, &local);
        assert_eq!((rows.len(), &rows[0]["state"], &rows[1]["state"]), (2, &json!("taken"), &json!("cancelled")));
    }

    #[test]
    fn one_offer_per_person_the_older_one() {
        let mut g = St::default();
        g.own.insert("p1".into(), json!({"acct": "K1", "book": "arctest", "maker": "a1", "net": "ltctest"}));
        let kot = json!({"id": "1", "book": "kot", "maker": "K1", "state": "open", "exp": 100, "time": 10, "pub": "p0"});
        let arc = json!({"id": "2", "book": "arctest", "maker": "a1", "state": "open", "exp": 100, "time": 20, "pub": "p1"});
        let mut b = Books { rows: vec![kot.clone(), arc.clone()], heights: [("kot", 50), ("arctest", 50)].into(), ..Default::default() };
        assert!(b.second(&g, &arc) && !b.second(&g, &kot));
        b.rows[0]["state"] = json!("cancelled");
        assert!(!b.second(&g, &arc));
    }

    /// Was ins Orderbuch auf ARCADE geht, liest arcledger (swaps.rs parse): die Felder und ihre Laengen
    #[test]
    fn records_for_the_order_book_on_arcade() {
        let (v, s) = arc_out(3, &[&[0xab; 32]]);
        assert_eq!((v, s), (0, format!("6a2e61726364000000c8{}0103{}", hex::encode("SWAP"), "ab".repeat(32))));
        let (_, s) = arc_out(1, &[&[2], &5u64.to_be_bytes(), &[3], &6u64.to_be_bytes(), &6u16.to_be_bytes(), &[2; 33], &9u32.to_be_bytes()]);
        assert_eq!(s.len() / 2, 2 + 8 + 63);
    }

    #[test]
    fn the_maker_has_two_hours_unless_the_other_lock_ends_sooner() {
        let (l, b) = (ch("ltctest").unwrap(), ch("btctest").unwrap());
        let (t, full) = (1_800_000_000, blocks_for(l, t_b_secs(6)));
        assert_eq!(lock_until(l, b, full, 6, t, t + 600), t + LOCK_A_WITHIN);
        // auf den Block genau dort, wo auch a_may_lock nein sagt
        let last = (0..=full).rev().take_while(|left| a_may_lock(l, b, *left, 0, 6)).last().unwrap();
        assert_eq!(lock_until(l, b, last, 6, t, t), t);
        assert_eq!(lock_until(l, b, last + 4, 6, t, t), t + 600);
        assert_eq!(lock_until(l, b, 0, 6, t, t), t);
        // neun Bloecke auf einmal (Bitcoin-Testnetz, 2026-12-29): acht Bestaetigungen, und die Zeit reicht nicht mehr
        let (n, t_b) = (blocks_for(b, t_b_secs(2)), 1000 + blocks_for(b, t_b_secs(2)));
        assert_eq!((n, a_may_lock(b, l, t_b, 1001, 2), a_may_lock(b, l, t_b, 1010, 2)), (45, true, false));
        assert_eq!([maker_turn(60, true, false), maker_turn(60, true, true), maker_turn(60, false, true), maker_turn(60, false, false)], ["wait_b", "lock", "too_late", "too_late"]);
        assert_eq!((maker_turn(LOCK_A_WITHIN, true, true), maker_turn(LOCK_A_WITHIN + 1, true, true)), ("lock", "too_late"));
    }

    /// Jede Meldung einmal, zur richtigen Seite, und erst, wenn auf der Seite der Knopf da ist
    #[test]
    fn notices_come_when_there_is_something_to_do() {
        let t = 1_800_000_000u64;
        let s = |role: &str, next: &str, by: u64| json!({"role": role, "turn": next, "lock_by": by, "collect_by": by, "done": false, "refunded": false, "locks": {"a": {}, "b": {}}});
        let none = json!({});
        // die Annahme ist da, die Bestaetigungen fehlen noch: keine Meldung
        assert_eq!(news(&s("maker", "wait_b", t + 7000), &none, t), None);
        let n = news(&s("maker", "lock", t + 7000), &none, t).unwrap();
        assert_eq!((n.key, n.kind, n.until), ("taken", "taken", Some(t + 7000)));
        assert_eq!(news(&s("taker", "lock", t + 7000), &none, t), None);
        assert_eq!(news(&s("taker", "redeem", t + 9000), &none, t).unwrap().key, "alocked");
        assert_eq!(news(&s("maker", "redeem", t + 9000), &none, t), None);
        // erinnern: einmal, kurz vor dem Ende, aber nicht gleich hinter der ersten Meldung her
        let told = json!({"taken": t - 1000});
        assert_eq!(news(&s("maker", "lock", t + REMIND_LOCK + 1), &told, t), None);
        assert_eq!(news(&s("maker", "lock", t + REMIND_LOCK), &told, t).unwrap().key, "remind_a");
        assert_eq!(news(&s("maker", "lock", t + 60), &json!({"taken": t - 100}), t), None);
        assert_eq!(news(&s("maker", "lock", t + 60), &json!({"taken": t - 1000, "remind_a": t - 50}), t), None);
        assert_eq!(news(&s("maker", "lock", t - 1), &told, t), None);
        assert_eq!(news(&s("taker", "redeem", t + 1800), &json!({"alocked": true}), t).unwrap().key, "remind_b", "a mark from before had no time");
        // fertig: jede Seite, wenn ihre Coins im Block stehen
        let mut d = s("maker", "", t);
        d["turn"] = Value::Null;
        d["done"] = json!(true);
        assert_eq!(news(&d, &none, t), None);
        d["locks"]["b"]["spent_height"] = json!(5);
        assert_eq!(news(&d, &none, t).unwrap().key, "done_a");
        assert_eq!(news(&d, &json!({"done_a": t}), t), None);
        d["role"] = json!("taker");
        assert_eq!(news(&d, &none, t), None);
        d["locks"]["a"]["spent_height"] = json!(6);
        assert_eq!(news(&d, &none, t).unwrap().key, "done_b");
        d["refunded"] = json!(true);
        assert_eq!(news(&d, &none, t), None);
        for n in [news(&s("maker", "lock", t + 7000), &none, t), news(&s("maker", "lock", t + 60), &told, t), news(&s("taker", "redeem", t + 60), &none, t)].into_iter().flatten() {
            assert!(!n.title.contains(|c: char| c.is_ascii_digit()) && !n.body.contains(|c: char| c.is_ascii_digit() || c == '@'), "{n:?}");
        }
        // laengst fertig: nichts mehr
        assert!(over(&json!({"locks": {"b": {}}, "end": {"b": {}}})) && !over(&json!({"locks": {"a": {}, "b": {}}, "end": {"b": {}}})));
    }

    #[test]
    fn addresses() {
        let s = htlc_script(&[1; 32], &key(1).1, &key(2).1, 13_100);
        assert_eq!(s.len(), 6 + 33 + 1 + 34 + 1 + 3 + 2 + 34 + 2);
        let a = htlc_address("ltctest", &s).unwrap();
        assert!(a.starts_with("tltc1q") && a.len() == 64, "{a}");
        // die Adresse liest sich wieder als P2WSH dieses Skripts
        let p = crate::wallets::params("ltctest").unwrap();
        assert_eq!(crate::wallets::script_to(p, &a).unwrap(), hex::encode(out_script("ltctest", &s)));
        let b = htlc_address("btctest", &s).unwrap();
        assert!(b.starts_with("tb1q"), "{b}");
        assert_eq!(scriptnum(128), vec![0x80, 0]);
        assert_eq!(scriptnum(13_100), vec![0x2c, 0x33]);
    }

    /// Pepecoin und Kotia (P2SH): Abholen und Refund laufen durch Bitcoin Cores Skript-Pruefung mit den Regeln der Kette;
    /// Kotia mit der Zeit im Signatur-Hash
    #[test]
    fn pepecoin_and_kotia_spends_verify() {
        let (sk_r, pk_r) = key(31);
        let (sk_f, pk_f) = key(32);
        let secret = [5u8; 32];
        let h = crate::sha256(&secret);
        let script = htlc_script(&h, &pk_r, &pk_f, 1_600_000);
        let to = crate::p2pkh_script(&crate::hash160(&pk_r));
        // P2SH, DERSIG, CLTV; Kotia dazu LOW_S und NULLDUMMY (chains/kot/src/kotia.rs script_flags)
        for (net, flags) in [("main", 1u32 | 1 << 2 | 1 << 9), ("kot", 1 | 1 << 2 | 1 << 3 | 1 << 4 | 1 << 9 | 1 << 29)] {
            let lock = json!({"txid": hex::encode([4u8; 32]), "vout": 1, "value": 500_000_000u64, "script": hex::encode(&script), "t": 1_600_000, "at": 1_796_000_000u64});
            let coin = out_script(net, &script);
            assert_eq!(coin.len(), 23);
            let p = crate::wallets::params(net).unwrap();
            assert_eq!(crate::wallets::script_to(p, &htlc_address(net, &script).unwrap()).unwrap(), hex::encode(&coin));
            let check = |tx: &Value, sig: &[u8], s: Option<&[u8]>| -> bool {
                let raw = hex::decode(assemble(tx, &script, sig, s, segwit(net)).unwrap()).unwrap();
                let t = arcade_chain::Tx::parse_with(&raw, &p.format).unwrap();
                assert_eq!(t.time.is_some(), net == "kot");
                match t.time {
                    Some(time) => {
                        let mut plain = t.clone();
                        plain.time = None;
                        bitcoinconsensus::verify_with_flags_and_tx_time(&coin, 500_000_000, &plain.encode_legacy(), 0, flags, time).is_ok()
                    }
                    None => bitcoinconsensus::verify_with_flags(&coin, 500_000_000, &raw, None, 0, flags).is_ok(),
                }
            };
            let tx = spend_tx(net, &lock, &to, false).unwrap();
            assert_eq!(tx["version"], 1);
            let sig = sign_h(&sk_r, &sighash(&tx, &script, false).unwrap());
            assert!(check(&tx, &sig, Some(&secret)), "{net}: collect");
            assert!(!check(&tx, &sig, Some(&[8u8; 32])), "{net}: wrong secret");
            let rtx = spend_tx(net, &lock, &to, true).unwrap();
            let rs = sign_h(&sk_f, &sighash(&rtx, &script, false).unwrap());
            assert!(check(&rtx, &rs, None), "{net}: refund");
            let mut early = rtx.clone();
            early["locktime"] = json!(1_599_999);
            let es = sign_h(&sk_f, &sighash(&early, &script, false).unwrap());
            assert!(!check(&early, &es, None), "{net}: refund too early");
            let wrong = sign_h(&sk_r, &sighash(&rtx, &script, false).unwrap());
            assert!(!check(&rtx, &wrong, None), "{net}: refund with the other key");
            let raw = hex::decode(assemble(&tx, &script, &sig, Some(&secret), false).unwrap()).unwrap();
            assert!(raw.len() <= 380, "{net}: {} bytes, the fee counts 380", raw.len());
            assert_eq!(find_secret(&raw, net, &h), Some(secret));
        }
    }

    /// tLTC/tBTC: Abholen und Refund laufen durch die Skript-Pruefung von Bitcoin Core (libbitcoinconsensus, P2WSH, BIP143)
    #[test]
    fn segwit_spends_verify() {
        let (sk_r, pk_r) = key(21);
        let (sk_f, pk_f) = key(22);
        let secret = [7u8; 32];
        let h = crate::sha256(&secret);
        let script = htlc_script(&h, &pk_r, &pk_f, 3_000_000);
        let lock = json!({"txid": hex::encode([4u8; 32]), "vout": 1, "value": 50_000u64, "script": hex::encode(&script), "t": 3_000_000});
        let to = format!("0014{}", hex::encode(crate::hash160(&pk_r)));
        let coin = out_script("ltctest", &script);
        let check = |tx: &Value, sig: &[u8], s: Option<&[u8]>| -> bool {
            let raw = hex::decode(assemble(tx, &script, sig, s, true).unwrap()).unwrap();
            bitcoinconsensus::verify_with_flags(&coin, 50_000, &raw, None, 0, bitcoinconsensus::VERIFY_ALL_PRE_TAPROOT).is_ok()
        };
        let tx = spend_tx("ltctest", &lock, &to, false).unwrap();
        let sig = sign_h(&sk_r, &sighash(&tx, &script, true).unwrap());
        assert!(check(&tx, &sig, Some(&secret)));
        assert!(!check(&tx, &sig, Some(&[8u8; 32])));
        let rtx = spend_tx("ltctest", &lock, &to, true).unwrap();
        let rs = sign_h(&sk_f, &sighash(&rtx, &script, true).unwrap());
        assert!(check(&rtx, &rs, None));
        let raw = hex::decode(assemble(&tx, &script, &sig, Some(&secret), true).unwrap()).unwrap();
        assert_eq!(find_secret(&raw, "ltctest", &h), Some(secret));
    }

    /// A-07: nur die Push-Dienste der Browser, keine LAN-Ziele, keine Tricks mit Benutzer-Teil oder Port
    #[test]
    fn push_goes_only_to_browser_push_services() {
        assert!(push_host_ok("https://updates.push.services.mozilla.com/wpush/v2/abc"));
        assert!(push_host_ok("https://fcm.googleapis.com/fcm/send/abc"));
        assert!(push_host_ok("https://web.push.apple.com/QAB"));
        assert!(push_host_ok("https://wns2-db5p.notify.windows.com/w/?token=x"));
        assert!(!push_host_ok("https://192.168.178.1/"));
        assert!(!push_host_ok("https://fcm.googleapis.com.evil.example/"));
        assert!(!push_host_ok("https://fcm.googleapis.com@192.168.178.1/"));
        assert!(!push_host_ok("https://fcm.googleapis.com:8443/"));
        assert!(!push_host_ok("https://push.services.mozilla.com/"));
        assert!(!push_host_ok("http://fcm.googleapis.com/"));
    }
}
