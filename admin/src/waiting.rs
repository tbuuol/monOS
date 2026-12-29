//! Eigene Transaktionen, die noch auf ihren Block warten (Website-Plan 2026-12-26, Paket 2).
//!
//! * Eine Reservierung wird nie zweimal bezahlt (LW1): ist die Zahlung schon unterwegs, sagt das der Mempool unseres
//!   eigenen Knotens. Die Seite fragt danach (/api/paying), und jedes Angebot fuer eine Zahlung sieht selbst noch einmal nach
//!   (omni.rs dexpay, mbx.rs offer, ord.rs mb_offer). So gilt es auf jedem Geraet und nach jedem Neuladen.
//! * Eine zweite Aktion vor dem naechsten Block (D4): reicht das bestaetigte Geld nicht, zaehlt auch das Wechselgeld der
//!   eigenen wartenden Transaktionen. Fremde Eingaenge zaehlen nie mit: die kann ihr Absender noch zuruecknehmen.
//! * Reihen (Paket 6): ein Vorhaben aus mehreren Transaktionen steht mit einer Bestaetigung in einem Block (`Row`).
//!
//! Gefragt wird nur der eigene Knoten der Kette; gemerkt wird nur im Speicher, welche Reihen diese Box selbst gebaut hat (`sent`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Mutex;

use arcade_chain::params::ChainParams;
use arcade_chain::Tx;
use serde_json::{json, Value};

/// Ein Aufruf am Lese-Port der Kette
pub type Ask<'a> = &'a dyn Fn(&str, Value) -> Result<Value, String>;

/// Ein Ausgang: (txid, Nummer)
type Out = (String, u32);

/// So viele wartende Transaktionen einer Adresse sehen wir hoechstens nach
const MOST: usize = 200;
/// So weit gehen wir in einer Reihe eigener wartender Transaktionen zurueck (mehr nimmt kein Mempool an)
const DEEP: usize = 25;

/// So viel darf unbestaetigt aneinander haengen (D7). Die Knoten im Kotia-Netz nehmen 25 Transaktionen und zusammen 101.000 Bytes
/// an, Vorfahren wie Nachfahren und jeweils mit der neuen; Litecoin, Bitcoin und Pepecoin dasselbe in vByte. Unser eigener Knoten
/// zaehlt nur die 25: was die Bytes ueberschreitet, stuende allein bei ihm. Die letzten 1.000 bleiben frei fuer eine kleine
/// Transaktion, die wir nicht sehen (eine, die ihr Geld ganz an andere gab)
pub const ROW_TXS: usize = 25;
pub const ROW_SIZE: u64 = 100_000;
/// So viele vByte kostet ein Eingang hoechstens (Legacy; SegWit weniger, Kotias Quantum Q mehr: wallets.rs PQ_IN)
pub const IN_SIZE: u64 = 150;

/// Was unbestaetigt zusammenhaengt: txid -> Groesse in vByte
pub type Pile = BTreeMap<String, u64>;

/// Passen dazu noch `n` Transaktionen mit zusammen `size` vByte? Haengt nichts daran, gilt nur die Grenze fuer eine einzelne
pub fn fits(pile: &Pile, n: usize, size: u64) -> bool {
    pile.is_empty() || (pile.len() + n <= ROW_TXS && pile.values().sum::<u64>() + size <= ROW_SIZE)
}

/// Der Platz fuer die naechste Zahlung: so viele Transaktionen, so viele vByte, und was schon daran haengt
pub struct Room<'a> {
    pub n: usize,
    pub size: u64,
    pub pile: &'a mut Pile,
}

fn coins(ask: Ask, address: &str, with_mempool: bool) -> Result<Vec<Value>, String> {
    let r = ask("getaddresscoins", if with_mempool { json!([address]) } else { json!([address, false]) })?;
    r["coins"].as_array().or_else(|| r.as_array()).cloned().ok_or_else(|| "the index did not answer".to_string())
}

fn out_of(c: &Value) -> Option<Out> {
    Some((c["txid"].as_str()?.to_ascii_lowercase(), c["vout"].as_u64()?.try_into().ok()?))
}

fn young(c: &Value) -> bool {
    c["confirmations"].as_u64() == Some(0)
}

/// Transaktionen aus dem Mempool, jede nur einmal geholt
struct Pool<'a> {
    ask: Ask<'a>,
    p: &'a ChainParams,
    seen: HashMap<String, Option<Tx>>,
}

impl Pool<'_> {
    /// Die wartende Transaktion `txid`; None: sie wartet nicht (mehr) oder ist unbekannt
    fn get(&mut self, txid: &str) -> Option<&Tx> {
        if !self.seen.contains_key(txid) {
            let t = (self.ask)("getrawtransaction", json!([txid, 1])).ok().filter(|r| r["height"].is_null())
                .and_then(|r| hex::decode(r["hex"].as_str()?).ok()).and_then(|raw| Tx::parse_with(&raw, &self.p.format).ok())
                .filter(|t| t.txid.to_hex() == txid);
            self.seen.insert(txid.to_string(), t);
        }
        self.seen.get(txid)?.as_ref()
    }
}

fn ins(t: &Tx) -> Vec<Out> {
    t.inputs.iter().map(|i| (i.prevout.txid.to_hex(), i.prevout.vout)).collect()
}

fn count_len(n: usize) -> usize {
    crate::ord::varint(n as u64).len()
}

/// Die Groesse, wie ein Mempool sie zaehlt (vByte): die Unterschriften im Witness kosten ein Viertel
fn vsize(t: &Tx) -> u64 {
    let base = 8 + if t.time.is_some() { 4 } else { 0 } + count_len(t.inputs.len()) + count_len(t.outputs.len())
        + t.inputs.iter().map(|i| 40 + count_len(i.script_sig.len()) + i.script_sig.len()).sum::<usize>()
        + t.outputs.iter().map(|o| 8 + count_len(o.script_pubkey.len()) + o.script_pubkey.len()).sum::<usize>();
    (3 * base.min(t.raw.len()) + t.raw.len()).div_ceil(4) as u64
}

/// Die wartenden Transaktionen, die der Mempool uns schon gezeigt hat, und wer wen ausgibt
struct Web {
    size: HashMap<String, u64>,
    next: HashMap<String, Vec<String>>,
}

impl Web {
    fn of(pool: &Pool) -> Web {
        let size: HashMap<String, u64> = pool.seen.iter().filter_map(|(id, t)| Some((id.clone(), vsize(t.as_ref()?)))).collect();
        let mut next: HashMap<String, Vec<String>> = HashMap::new();
        for (id, t) in pool.seen.iter().filter_map(|(id, t)| Some((id, t.as_ref()?))) {
            for (from, _) in ins(t).into_iter().filter(|i| size.contains_key(&i.0)) {
                next.entry(id.clone()).or_default().push(from.clone());
                next.entry(from).or_default().push(id.clone());
            }
        }
        Web { size, next }
    }

    /// Alles, was mit `txid` unbestaetigt zusammenhaengt, samt ihr selbst
    fn pile(&self, txid: &str) -> Pile {
        let (mut out, mut todo) = (Pile::new(), vec![txid.to_string()]);
        while let Some(t) = todo.pop() {
            let Some(n) = self.size.get(&t).filter(|_| !out.contains_key(&t)) else { continue };
            out.insert(t.clone(), *n);
            todo.extend(self.next.get(&t).into_iter().flatten().cloned());
        }
        out
    }
}

/// Die wartenden Transaktionen, die Coins von `from` ausgeben und an `to` zahlen
pub fn from_to(ask: Ask, p: &ChainParams, from: &str, to: &str) -> Result<Vec<Tx>, String> {
    // was auf `from` lag, bevor der Mempool es ausgab. Fehlt davon nichts, wartet auch nichts: die Coins des Empfaengers
    // (das koennen sehr viele sein) sind dann gar nicht zu holen
    let had: HashSet<Out> = coins(ask, from, false)?.iter().filter_map(out_of).collect();
    let now: HashSet<Out> = coins(ask, from, true)?.iter().filter_map(out_of).collect();
    if had.iter().all(|o| now.contains(o)) {
        return Ok(Vec::new());
    }
    let mut ids: Vec<String> = Vec::new();
    for c in coins(ask, to, true)?.iter().filter(|c| young(c)) {
        if let Some((t, _)) = out_of(c).filter(|(t, _)| !ids.contains(t)) {
            ids.push(t);
        }
    }
    ids.truncate(MOST);
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let own = hex::decode(crate::wallets::script_to(p, from)?).unwrap_or_default();
    let mut pool = Pool { ask, p, seen: HashMap::new() };
    let mut list = Vec::new();
    for id in ids {
        let Some(t) = pool.get(&id).cloned() else { continue };
        // ... oder Wechselgeld, das selbst noch wartet
        if ins(&t).iter().any(|i| had.contains(i) || pool.get(&i.0).and_then(|x| x.outputs.get(i.1 as usize)).is_some_and(|o| o.script_pubkey == own)) {
            list.push(t);
        }
    }
    Ok(list)
}

/// Das Wechselgeld eigener wartender Transaktionen auf `from`, das ein Befehl ausgeben darf: jeder Eingang war ein eigener,
/// freier Coin (oder wieder solches Wechselgeld). `more`: weitere eigene Adressen dieser Kette, von denen eine Zahlung auch genommen
/// haben kann (Paket 5). `mark` setzt "held" an Coins mit Inscription oder Runes (ordguard.rs). Die groessten zuerst; mit `room` nur so
/// viele, dass alles zusammen mit der neuen Zahlung unter der Grenze bleibt (D7)
pub fn change(ask: Ask, p: &ChainParams, from: &str, more: &[&str], mark: &dyn Fn(&mut Vec<Value>), room: Option<Room>) -> Result<Vec<Value>, String> {
    let mut list: Vec<Value> = coins(ask, from, true)?.into_iter().filter(young).collect();
    if list.is_empty() {
        return Ok(list);
    }
    list.truncate(MOST);
    let mut mine = Mine::default();
    for a in std::iter::once(&from).chain(more) {
        let mut had = coins(ask, a, false)?;
        mark(&mut had);
        mine.free.extend(had.iter().filter(|c| c["held"].is_null()).filter_map(out_of));
        mine.had.extend(had.iter().filter_map(out_of));
        mine.scripts.push(hex::decode(crate::wallets::script_to(p, a)?).unwrap_or_default());
    }
    let mut pool = Pool { ask, p, seen: HashMap::new() };
    list.retain(|c| out_of(c).is_some_and(|o| ours(&mut pool, &o.0, &mut mine, 0) && mine.free.contains(&o)));
    list.sort_by_key(|c| std::cmp::Reverse(c["sats"].as_u64().unwrap_or(0)));
    let Some(Room { n, mut size, pile }) = room else { return Ok(list) };
    let web = Web::of(&pool);
    let each = if mine.scripts.first().is_some_and(|s| crate::wallets::kind_of(s) == Some("pq")) { crate::wallets::PQ_IN } else { IN_SIZE };
    list.retain(|c| {
        let mut all = pile.clone();
        all.extend(web.pile(c["txid"].as_str().unwrap_or("")));
        let ok = fits(&all, n, size + each);
        if ok {
            *pile = all;
            size += each;
        }
        ok
    });
    Ok(list)
}

/// Die eigenen Adressen: ihre Skripte, was bestaetigt darauf liegt, und was davon und vom eigenen Wechselgeld frei ist
#[derive(Default)]
struct Mine {
    scripts: Vec<Vec<u8>>,
    had: HashSet<Out>,
    free: HashSet<Out>,
}

/// Gibt `txid` nur freie eigene Coins aus? Dann ist auch frei, was sie an eigene Adressen zurueckgibt. Hat diese Box sie gebaut (`sent`), darf
/// ein Eingang auch der Umschlag eines eigenen wartenden Taproot-Schritts sein oder ein eigener Coin, auf dem etwas liegt (die Inschrift, die
/// verschickt wird): wo danach eine Inschrift liegt, ist dann bekannt, und dieser Ausgang bleibt gesperrt
fn ours(pool: &mut Pool, txid: &str, mine: &mut Mine, depth: usize) -> bool {
    let Some(t) = pool.get(txid).cloned() else { return false };
    let built = SENT.lock().unwrap().get(txid).cloned();
    let all = !t.inputs.is_empty() && ins(&t).iter().all(|i| {
        mine.free.contains(i) || (built.is_some() && mine.had.contains(i))
            || (depth < DEEP && ours(pool, &i.0, mine, depth + 1) && (built.is_some() || mine.free.contains(i)))
    });
    if all {
        let held = built.unwrap_or_default();
        let back: Vec<Out> = t.outputs.iter().enumerate().filter(|(n, o)| mine.scripts.contains(&o.script_pubkey) && !held.contains(&(*n as u64)))
            .map(|(n, _)| (txid.to_string(), n as u32)).collect();
        mine.free.extend(back);
    }
    all
}

/// Transaktionen einer Reihe, die diese Box aus eigenen Coins ihres Kontos gebaut hat und die hinausgingen: txid -> die Ausgaenge, auf denen eine
/// Inschrift liegt. Der Mempool allein verraet beides nicht: der Umschlag eines Taproot-Schritts gehoert zu keiner Adresse, und den Index gibt
/// es erst mit dem Block. Nur im Speicher: nach einem Neustart wartet solches Wechselgeld wie bisher auf den Block
static SENT: Mutex<BTreeMap<String, Vec<u64>>> = Mutex::new(BTreeMap::new());
const SENT_MAX: usize = 5_000;

/// Dieses Angebot ging als `txid` hinaus (ord.rs). Nur Angebote, die in eine Reihe koennen, sagen alles ueber ihre Ausgaenge (`note_size`):
/// Runen gehoeren nicht dazu
pub fn sent(tx: &Value, txid: &str) {
    if !tx["vsize"].is_u64() {
        return;
    }
    let held = tx["held"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
    let mut all = SENT.lock().unwrap();
    if all.len() >= SENT_MAX {
        all.clear();
    }
    all.insert(txid.to_ascii_lowercase(), held);
}

// ------------------------------------------------------------------ Reihen (Website-Plan 2026-12-26, Paket 6)
//
// Bild, Sammlung und NFT; eine Datei und ihr Eintrag; eine Inschrift und ihr Versand: ein Vorhaben ist eine Reihe von Transaktionen,
// die zusammen in einem Block stehen sollen. Jede gibt einen Ausgang der vorigen aus und steht dort deshalb zwingend nach ihr. Der
// Browser laesst erst alle bauen, zeigt eine Karte mit der Summe und sendet sie danach hintereinander. Damit die Box die naechste
// bauen kann, nennt er ihr die eigenen Angebote davor (`after`): unterschrieben, aber noch nicht gesendet. Bricht das Senden mittendrin
// ab, geht es hinter der letzten weiter, die hinausging (`parent`).

/// So beginnt die Absage eines Schritts, der erst nach dem naechsten Block geht; `later` macht daraus eine Antwort
pub const LATER: &str = "later: ";
const FULL: &str = "This is too much for one block: at most 25 transactions with 100,000 bytes together may wait in a row.";
const NO_CHANGE: &str = "The step before leaves nothing on your address that this one could go on with.";

/// {"later": Grund} statt eines Fehlers: der Schritt geht nach dem naechsten Block. Nur fuer eine Seite, die nach Reihen fragt
/// ("after"); eine aeltere, noch offene bekommt den Grund als Absage
pub fn later(b: &Value, r: Result<Value, String>) -> Result<Value, String> {
    match r {
        Err(e) if e.starts_with(LATER) && b["after"].is_array() => Ok(json!({"later": e[LATER.len()..]})),
        Err(e) if e.starts_with(LATER) => Err(format!("{} It goes out after the next block: please try again then.", &e[LATER.len()..])),
        r => r,
    }
}

/// Ein Ausgang einer Transaktion der Reihe
struct Pays {
    sats: u64,
    script: String,
    /// darauf liegt eine Inschrift, oder er ist schon weiter ausgegeben: kein Geld
    held: bool,
}

struct Link {
    txid: String,
    spends: Vec<Out>,
    pays: Vec<Pays>,
}

/// Was vor der naechsten Transaktion eines Vorhabens steht
#[derive(Default)]
pub struct Row {
    links: Vec<Link>,
    /// was mit der letzten zusammenhaengt, samt ihr selbst
    pile: Pile,
    /// die naechste muss nicht nach diesen stehen: passt sie nicht mehr dazu, nimmt sie andere Coins und steht daneben
    loose: bool,
}

/// Die gewaehlten Coins einer Transaktion, ihre Gebuehr und ihr Wechselgeld
pub struct Picked {
    pub inputs: Vec<Value>,
    pub fee: u64,
    pub change: u64,
}

pub enum Choice {
    /// damit geht es; und was unbestaetigt daran haengt (ohne sie selbst)
    Go(Picked, Pile),
    /// das Geld reicht nicht: diese Coins waren es
    Short(Vec<Value>),
}

/// Was `choose` ueber die naechste Transaktion wissen muss
pub struct Need<'a> {
    /// ihre ersten Eingaenge stehen fest (die Inschrift, die verschickt wird)
    pub fixed: Vec<Value>,
    /// so viele Transaktionen werden es (ein Umschlag: zwei)
    pub n: usize,
    /// ihre Groesse in vByte mit so vielen Eingaengen
    pub size: &'a dyn Fn(usize) -> u64,
    /// nimmt aus diesen Coins (in dieser Reihenfolge, die ersten so vielen immer), was sie braucht; None: es reicht nicht
    pub pick: &'a dyn Fn(usize, &[Value]) -> Option<Picked>,
    /// eigenes Wechselgeld, das noch wartet, als Eingaenge; gefragt nur, wenn es sonst nicht reicht
    pub change: &'a dyn Fn(Room) -> Result<Vec<Value>, String>,
}

fn is_txid(t: &str) -> bool {
    t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Row {
    /// Aus der Frage der Seite: "after": [{"offer", "txid"}] in der Reihenfolge des Vorhabens, "loose": true. Es zaehlen nur Angebote
    /// dieser Box fuer dasselbe Konto auf derselben Kette
    pub fn of(app: &crate::App, account: &str, net: &str, b: &Value) -> Result<Row, String> {
        Row::read(&|id| app.offers.lock().unwrap().get(id).map(|o| (o.1.clone(), o.2.clone())), account, net, b)
    }

    fn read(offer: &dyn Fn(&str) -> Option<(Value, String)>, account: &str, net: &str, b: &Value) -> Result<Row, String> {
        let mut row = Row { loose: b["loose"] == true, ..Row::default() };
        let list = b["after"].as_array().map_or(&[][..], |l| l);
        if list.len() > 2 * ROW_TXS {
            return Err("after: too many offers".into());
        }
        for x in list {
            let (tx, owner) = offer(x["offer"].as_str().unwrap_or("")).ok_or("offer unknown (build it again)")?;
            if owner != account || tx["chain"].as_str() != Some(net) {
                return Err("after: an offer of another account or chain".into());
            }
            row.push(&tx, x["txid"].as_str())?;
        }
        Ok(row)
    }

    /// Noch ein Angebot in die Reihe. Seine Nummer: mit SegWit steht sie vor der Unterschrift fest; auf Kotia haengt sie an ihr,
    /// dort nennt sie der Browser (eine falsche nimmt nur das Netz nicht an)
    pub fn push(&mut self, tx: &Value, named: Option<&str>) -> Result<(), String> {
        let named = named.filter(|t| is_txid(t)).map(str::to_ascii_lowercase);
        let txid = if tx["kind"] == "legacy" { named.ok_or("after: the txid is missing")? } else {
            let t = crate::ord::txid_of(tx)?;
            if named.is_some_and(|n| n != t) {
                return Err("after: this is not the txid of that offer".into());
            }
            t
        };
        let size = tx["vsize"].as_u64().ok_or("after: this offer cannot be part of a row")?;
        let held: Vec<u64> = tx["held"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
        let pays = tx["outputs"].as_array().into_iter().flatten().enumerate()
            .map(|(n, o)| Pays { sats: o["value"].as_u64().unwrap_or(0), script: o["script"].as_str().unwrap_or("").to_string(), held: held.contains(&(n as u64)) }).collect();
        self.pile = serde_json::from_value(tx["pile"].clone()).unwrap_or_default();
        self.pile.insert(txid.clone(), size);
        self.links.push(Link { txid, spends: tx["inputs"].as_array().into_iter().flatten().filter_map(out_of).collect(), pays });
        Ok(())
    }

    /// Die eigene Transaktion `txid` ging schon hinaus: die naechste steht nach ihr. Steht sie im Block, ist die Reihenfolge klar
    pub fn waits_on(&mut self, ask: Ask, p: &ChainParams, from: &str, txid: &str) -> Result<(), String> {
        if !is_txid(txid) {
            return Ok(());
        }
        let txid = txid.to_ascii_lowercase();
        let there = coins(ask, from, true)?;
        let of = |c: &&Value| c["txid"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(&txid));
        match ask("getrawtransaction", json!([txid, 1])) {
            Ok(r) if !r["height"].is_null() => return Ok(()),
            Err(_) if there.iter().filter(of).any(|c| !young(c)) => return Ok(()),
            Err(_) => return Err("The first transaction is not in the mempool (yet): its change cannot be spent.".into()),
            Ok(_) => {}
        }
        let mut pool = Pool { ask, p, seen: HashMap::new() };
        let t = pool.get(&txid).cloned().ok_or("The first transaction cannot be read right now.")?;
        let others = there.iter().filter(|c| young(c)).filter_map(|c| c["txid"].as_str().map(str::to_ascii_lowercase)).take(MOST).collect();
        self.pile = around(pool, &txid, others);
        // hat sie etwas eingeschrieben, liegt die Inschrift auf ihrem Ausgang: der Index kennt sie erst mit dem Block
        let inscribed = t.raw.windows(6).any(|w| w == b"\x00\x63\x03ord");
        let free: HashSet<u64> = there.iter().filter(|c| !inscribed && of(c)).filter_map(|c| c["vout"].as_u64()).collect();
        let pays = t.outputs.iter().enumerate().map(|(n, o)| Pays { sats: o.value, script: hex::encode(&o.script_pubkey), held: !free.contains(&(n as u64)) }).collect();
        self.links.push(Link { txid, spends: ins(&t), pays });
        Ok(())
    }

    pub fn is_empty(&self) -> bool {
        self.links.is_empty()
    }

    /// Steht die wartende Transaktion `txid` zwingend nach der letzten der Reihe (oder ist das gleich)?
    pub fn before(&self, ask: Ask, p: &ChainParams, txid: &str) -> bool {
        let Some(last) = self.links.last().filter(|_| !self.loose) else { return true };
        let mut pool = Pool { ask, p, seen: HashMap::new() };
        let mut todo = vec![txid.to_ascii_lowercase()];
        while let Some(id) = todo.pop() {
            if id == last.txid {
                return true;
            }
            if pool.seen.len() < MOST {
                let up = pool.get(&id).map(ins).unwrap_or_default();
                todo.extend(up.into_iter().map(|i| i.0).filter(|i| !pool.seen.contains_key(i)));
            }
        }
        false
    }

    fn spent(&self, c: &Value) -> bool {
        out_of(c).is_some_and(|o| self.links.iter().any(|l| l.spends.contains(&o)))
    }

    /// Eine Inschrift, die in der Reihe entsteht: so viele sat liegen in ihrem Ausgang `vout` an `mine`, solange er noch da ist
    pub fn inscribed(&self, txid: &str, vout: u32, mine: &str) -> Option<u64> {
        let o = self.links.iter().find(|l| l.txid == txid)?.pays.get(vout as usize)?;
        (o.held && o.script == mine && !self.links.iter().any(|l| l.spends.contains(&(txid.to_string(), vout)))).then_some(o.sats)
    }

    /// Was die Reihe an `mine` zurueckgibt und noch frei ist, als Coins: (das groesste der letzten Transaktion, alles andere)
    fn own(&self, mine: &str) -> (Option<Value>, Vec<Value>) {
        let mut all: Vec<(usize, Value)> = Vec::new();
        for (at, l) in self.links.iter().enumerate().filter(|(_, l)| self.pile.contains_key(&l.txid)) {
            for (n, o) in l.pays.iter().enumerate().filter(|(_, o)| !o.held && o.script == mine) {
                let c = json!({"txid": l.txid, "vout": n, "amount": o.sats, "script": mine});
                if !self.spent(&c) {
                    all.push((at, c));
                }
            }
        }
        // die letzte zuerst, darin das groesste
        all.sort_by_key(|(at, c)| (std::cmp::Reverse(*at), std::cmp::Reverse(c["amount"].as_u64().unwrap_or(0))));
        let first = (all.first().map(|x| x.0) == self.links.len().checked_sub(1) && !all.is_empty()).then(|| all.remove(0).1);
        (first, all.into_iter().map(|x| x.1).collect())
    }

    /// Die Coins der naechsten Transaktion waehlen. `free`: die bestaetigten freien Coins als Eingaenge, die groessten zuerst. Zuerst ein
    /// Ausgang der letzten der Reihe, dann das bestaetigte Geld, dann was die Reihe sonst zurueckgab, zuletzt eigenes Wechselgeld, das
    /// noch wartet. Err(later: …): erst nach dem naechsten Block
    pub fn choose(&self, mine: &str, free: Vec<Value>, need: &Need) -> Result<Choice, String> {
        let free: Vec<Value> = free.into_iter().filter(|c| !self.spent(c)).collect();
        let (first, rest) = self.own(mine);
        // hinter der ganzen Reihe steht sie nur, wenn die Reihe selbst zusammenhaengt
        let whole = self.links.iter().all(|l| self.pile.contains_key(&l.txid));
        // die Inschrift, die sie verschickt, stammt aus der letzten: auch das haelt die Reihenfolge
        let tied = need.fixed.iter().filter_map(out_of).any(|o| self.links.last().is_some_and(|l| l.txid == o.0));
        let behind = first.is_some() || tied;
        let why = if whole && !behind { NO_CHANGE } else { FULL };
        let mut short = None;
        if self.links.is_empty() || ((whole || self.loose) && behind) {
            let (mut fixed, mut coins, mut pile) = (need.fixed.len(), need.fixed.clone(), self.pile.clone());
            if let Some(c) = first {
                fixed += 1;
                coins.push(c);
            }
            coins.extend(free.iter().cloned());
            coins.extend(rest);
            let mut got = (need.pick)(fixed, &coins);
            if got.is_none() {
                let more = (need.change)(Room { n: need.n, size: (need.size)(coins.len()), pile: &mut pile })?;
                coins.extend(more.into_iter().filter(|c| !self.spent(c)).filter(|c| !coins.iter().any(|k| out_of(k) == out_of(c))).collect::<Vec<_>>());
                got = (need.pick)(fixed, &coins);
            }
            match got {
                Some(x) if fits(&pile, need.n, (need.size)(x.inputs.len())) => return Ok(Choice::Go(x, pile)),
                Some(_) => {}
                None => short = Some(coins),
            }
        }
        if self.loose && !self.links.is_empty() && !tied {
            // daneben: eine eigene Reihe aus anderem bestaetigtem Geld
            let coins = [need.fixed.clone(), free].concat();
            if let Some(x) = (need.pick)(need.fixed.len(), &coins) {
                return Ok(Choice::Go(x, Pile::new()));
            }
        }
        match short {
            Some(coins) => Ok(Choice::Short(coins)),
            None => Err(format!("{LATER}{why}")),
        }
    }
}

/// Alles, was mit der wartenden `txid` zusammenhaengt, samt ihr selbst: ihre Vorfahren und die von `others`
fn around(mut pool: Pool, txid: &str, others: Vec<String>) -> Pile {
    let mut todo = others;
    todo.push(txid.to_string());
    while let Some(id) = todo.pop() {
        if pool.seen.len() < 2 * MOST {
            let up = pool.get(&id).map(ins).unwrap_or_default();
            todo.extend(up.into_iter().map(|i| i.0).filter(|i| !pool.seen.contains_key(i)));
        }
    }
    Web::of(&pool).pile(txid)
}

/// Was unbestaetigt an der eigenen Transaktion `txid` haengt, samt ihr selbst; leer, wenn sie im Block steht
pub fn pile_of(ask: Ask, p: &ChainParams, txid: &str) -> Pile {
    around(Pool { ask, p, seen: HashMap::new() }, txid, Vec::new())
}

/// Einem Angebot anheften, was die naechste der Reihe von ihm wissen muss: seine Groesse und was unbestaetigt daran haengt
pub fn note_size(tx: &mut Value, size: u64, pile: &Pile) {
    tx["vsize"] = json!(size);
    if !pile.is_empty() {
        tx["pile"] = json!(pile);
    }
}

/// Ist genau dieser MoonBrix-Befehl mit seiner Zahlung an `to` schon unterwegs? (die Transaktion)
pub fn same_command(ask: Ask, p: &ChainParams, from: &str, to: &str, payload: &[u8]) -> Result<Option<Tx>, String> {
    let is = |t: &Tx| t.outputs.iter().any(|o| o.script_pubkey.first() == Some(&0x6a) && o.script_pubkey.ends_with(payload));
    Ok(from_to(ask, p, from, to)?.into_iter().find(is))
}

/// Was ein zweiter Versuch zu hoeren bekommt
pub fn already(txid: &str) -> String {
    format!("This is already paid and waits for its block (transaction {txid}). Nothing was sent again.")
}

/// Was auf die eigene Adresse noch wartet, fuer eine Absage aus Geldmangel; leer, wenn nichts wartet. `counted`: eigenes
/// Wechselgeld, das schon mitgezaehlt wurde
pub fn note(coins: &[Value], counted: &[Value], unit: &str) -> String {
    let had: HashSet<Out> = counted.iter().filter_map(out_of).collect();
    let n: u64 = coins.iter().filter(|c| young(c) && !out_of(c).is_some_and(|o| had.contains(&o))).map(|c| c["sats"].as_u64().unwrap_or(0)).sum();
    if n == 0 { String::new() } else { format!(" {} {unit} on this address wait for the next block; you can use them after it.", crate::nice(n)) }
}

/// POST /api/paying: {"chain", "from", "to", "payload"?} -> {"txid", "sats"}, wenn diese Zahlung schon wartet, sonst {}.
/// Mit "payload" ein MoonBrix-Befehl (hex), ohne die Zahlung einer Omnilayer-Reservierung (Kaeufer an Verkaeufer).
pub fn api(b: &Value) -> Result<Value, String> {
    let s = |k: &str| b[k].as_str().unwrap_or("").trim().to_string();
    let (net, from, to) = (s("chain"), s("from"), s("to"));
    let port = crate::wallets::own_port(&net).ok_or("this chain is not an own node here")?;
    let p = crate::wallets::params(&net).ok_or("unknown chain")?;
    let ask = |m: &str, q: Value| crate::wallets::share_rpc(port, m, q);
    if b["payload"].is_string() {
        let payload = hex::decode(s("payload")).map_err(|_| "payload: hex")?;
        if payload.get(..2) != Some(b"MB".as_slice()) {
            return Err("payload: not a MoonBrix command".into());
        }
        let want = crate::wallets::script_to(p, &to)?;
        return Ok(same_command(&ask, p, &from, &to, &payload)?.map_or(json!({}), |t| {
            json!({"txid": t.txid.to_hex(), "sats": t.outputs.iter().filter(|o| hex::encode(&o.script_pubkey) == want).map(|o| o.value).sum::<u64>()})
        }));
    }
    let (sats, txid) = crate::omni::paying(&net, &ask, p, &from, &to)?;
    Ok(txid.map_or(json!({}), |t| json!({"txid": t, "sats": sats})))
}

/// GET /api/txstate?chain=&txid=: kennt diese Arcade die Transaktion? {"known", "height", "sure"}; ohne Hoehe wartet sie.
/// Damit sieht die Seite nach, ob eine Zahlung hinausging, wenn beim Senden die Verbindung abriss (Website-Plan 2026-12-26,
/// PB2). "sure" = false: geliehene Kette, dort kennt sie vielleicht nur ein anderer. Gesendet wird hier nie etwas.
pub fn state(net: &str, txid: &str) -> Result<Value, String> {
    crate::wallets::params(net).ok_or("unknown chain")?;
    let h = arcade_chain::Hash256::from_hex(txid).map_err(|_| "txid: 64 hex characters".to_string())?;
    let id = h.to_hex();
    let Some(port) = crate::wallets::own_port(net) else {
        let height = crate::lent::tx_height(net, &id);
        return Ok(json!({"known": height.is_some() || crate::lent::from_here(net, &id) || crate::borrow::pool_tx(net, &h).is_some(), "height": height, "sure": false}));
    };
    // arcnode gibt nur mit `true` mehr als das Rohe; bei chaind ist der zweite Wert eine Blockhoehe
    let q = if net == crate::arc::NET { json!([id, true]) } else { json!([id]) };
    let tip = || crate::wallets::share_quick(port, "getblockcount", json!([])).ok()?.as_u64();
    told(crate::wallets::share_quick(port, "getrawtransaction", q), &tip).map_err(|e| crate::wallets::plain(net, &e))
}

/// So viele Transaktionen beantwortet `states` auf einmal
const MANY: usize = 50;

/// POST /api/txstate: der Stand mehrerer eigener Transaktionen (Activity der Seite). {"states": [{chain, txid, known, height,
/// sure} oder {chain, txid, error}], "tips": {Kette: Hoehe}}; die Ketten nebeneinander: eine, die haengt, haelt keine auf
pub fn states(list: &Value) -> Value {
    let mut by: Vec<(String, Vec<String>)> = Vec::new();
    for x in list.as_array().into_iter().flatten().take(MANY) {
        let (Some(net), Some(id)) = (x[0].as_str(), x[1].as_str()) else { continue };
        match by.iter_mut().find(|b| b.0 == net) {
            Some(b) => b.1.push(id.to_string()),
            None => by.push((net.to_string(), vec![id.to_string()])),
        }
    }
    let got: Vec<(String, Vec<Value>, Option<u64>)> = std::thread::scope(|s| {
        let all: Vec<_> = by.into_iter().map(|(net, ids)| s.spawn(move || {
            let l = ids.iter().map(|id| {
                let mut v = known(&net, id).unwrap_or_else(|e| json!({"error": e}));
                (v["chain"], v["txid"]) = (json!(net), json!(id));
                v
            }).collect();
            let tip = match crate::wallets::own_port(&net) {
                Some(port) if net != crate::arc::NET => crate::wallets::share_quick(port, "getblockcount", json!([])).ok().and_then(|h| h.as_u64()),
                Some(_) => crate::arc::node_height().ok(),
                None => crate::lent::height(&net).map(u64::from),
            };
            (net, l, tip)
        })).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    let mut tips = json!({});
    for (net, _, tip) in &got {
        tips[net] = json!(tip);
    }
    json!({"states": got.into_iter().flat_map(|g| g.1).collect::<Vec<_>>(), "tips": tips})
}

/// `state` fuer eine Liste. Geliehen fragt es zuerst den Index nach einem Ausgang, der noch da ist (meist das Wechselgeld):
/// das kostet keinen Block von einem Teiler
fn known(net: &str, txid: &str) -> Result<Value, String> {
    if crate::wallets::own_port(net).is_none() {
        if let (Some(tip), Some(n)) = (crate::lent::height(net), crate::lent::confirmations(net, txid)) {
            return Ok(json!({"known": true, "height": (u64::from(tip) + 1).saturating_sub(n), "sure": true}));
        }
        // sie wartet noch: dafuer genuegt, was Teiler melden und was von hier hinausging
        let h = arcade_chain::Hash256::from_hex(txid).map_err(|_| "txid: 64 hex characters".to_string())?;
        if crate::borrow::pool_tx(net, &h).is_some() {
            return Ok(json!({"known": true, "height": null, "sure": false}));
        }
    }
    state(net, txid)
}

/// Die Antwort des eigenen Knotens: nur "No such ..." heisst unbekannt, jeder andere Fehler heisst "weiss ich gerade nicht".
/// Bei chaind ist es erst sicher, wenn sein TX-Index bis zum neuesten Block reicht: davor kann sie schon in einem Block stehen
fn told(r: Result<Value, String>, tip: &dyn Fn() -> Option<u64>) -> Result<Value, String> {
    match r {
        Ok(v) => Ok(json!({"known": true, "height": v["height"].as_u64(), "sure": true})),
        Err(e) if e.starts_with("No such") => {
            let read = e.split("the txindex is at block ").nth(1).and_then(|s| s.trim_end_matches(')').parse::<u64>().ok());
            let sure = match read {
                Some(n) => tip().is_some_and(|t| n >= t),
                None => !e.contains("needs its block height"),
            };
            Ok(json!({"known": false, "height": null, "sure": sure}))
        }
        Err(e) => Err(e),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Eine Transaktion (roh, hex) und ihre txid: Eingaenge (txid, Nummer), Ausgaenge (sat, Skript)
    pub fn tx(net: &str, spends: &[(&str, u32)], pays: &[(u64, Vec<u8>)]) -> (String, String) {
        let p = crate::wallets::params(net).unwrap();
        let mut v = 1u32.to_le_bytes().to_vec();
        if p.format.tx_time {
            v.extend(1_800_000_000u32.to_le_bytes());
        }
        v.push(spends.len() as u8);
        for (t, n) in spends {
            v.extend(arcade_chain::Hash256::from_hex(t).unwrap().0);
            v.extend(n.to_le_bytes());
            v.extend([0, 255, 255, 255, 255]);
        }
        v.push(pays.len() as u8);
        for (sats, s) in pays {
            v.extend(sats.to_le_bytes());
            v.extend(crate::ord::varint(s.len() as u64));
            v.extend(s);
        }
        v.extend([0; 4]);
        let t = Tx::parse_with(&v, &p.format).unwrap();
        (t.txid.to_hex(), hex::encode(v))
    }

    pub fn addr(n: u8) -> (String, Vec<u8>) {
        let p = crate::wallets::params("ltctest").unwrap();
        let a = crate::b58check(p.p2pkh_version, &[n; 20]);
        let s = hex::decode(crate::wallets::script_to(p, &a).unwrap()).unwrap();
        (a, s)
    }

    /// Ein Knoten mit diesen Coins im Index und diesen wartenden Transaktionen
    pub fn node(index: Vec<(String, String, u32, u64)>, pool: Vec<(String, String)>) -> impl Fn(&str, Value) -> Result<Value, String> {
        let p = crate::wallets::params("ltctest").unwrap();
        move |m: &str, q: Value| {
            let txs: Vec<Tx> = pool.iter().map(|(_, h)| Tx::parse_with(&hex::decode(h).unwrap(), &p.format).unwrap()).collect();
            let gone: HashSet<Out> = txs.iter().flat_map(ins).collect();
            match m {
                "getaddresscoins" => {
                    let (a, with) = (q[0].as_str().unwrap(), q[1] != false);
                    let own = hex::decode(crate::wallets::script_to(p, a).unwrap()).unwrap();
                    let mut l: Vec<Value> = index.iter().filter(|c| c.0 == a && !(with && gone.contains(&(c.1.clone(), c.2))))
                        .map(|c| json!({"txid": c.1, "vout": c.2, "sats": c.3, "confirmations": 5, "height": 9})).collect();
                    for t in txs.iter().filter(|_| with) {
                        for (n, o) in t.outputs.iter().enumerate().filter(|(n, o)| o.script_pubkey == own && !gone.contains(&(t.txid.to_hex(), *n as u32))) {
                            l.push(json!({"txid": t.txid.to_hex(), "vout": n, "sats": o.value, "confirmations": 0, "height": null}));
                        }
                    }
                    Ok(json!({"height": 10, "coins": l}))
                }
                "getrawtransaction" => pool.iter().find(|x| q[0] == x.0.as_str()).map(|x| json!({"hex": x.1, "height": null})).ok_or("No such mempool transaction".into()),
                _ => Err(format!("{m}?")),
            }
        }
    }

    #[test]
    fn a_waiting_payment_is_found_and_only_that_one() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (seller, theirs), (_, other)) = (addr(1), addr(2), addr(3));
        let c = "aa".repeat(32);
        let pay = [vec![0x6a, 5], b"MB\x22xy".to_vec()].concat();
        let index = vec![(me.clone(), c.clone(), 0, 900), (addr(3).0, "bb".repeat(32), 1, 900)];
        let quiet = node(index.clone(), vec![]);
        assert!(from_to(&quiet, p, &me, &seller).unwrap().is_empty());
        // meine Zahlung und eine fremde an denselben Verkaeufer
        let a = tx("ltctest", &[(&c, 0)], &[(0, pay.clone()), (500, theirs.clone()), (300, mine.clone())]);
        let b = tx("ltctest", &[(&"bb".repeat(32), 1)], &[(0, [vec![0x6a, 5], b"MB\x22zz".to_vec()].concat()), (500, theirs.clone()), (300, other)]);
        let busy = node(index.clone(), vec![b.clone(), a.clone()]);
        let l = from_to(&busy, p, &me, &seller).unwrap();
        assert_eq!(l.iter().map(|t| t.txid.to_hex()).collect::<Vec<_>>(), [a.0.clone()]);
        assert_eq!(same_command(&busy, p, &me, &seller, b"MB\x22xy").unwrap().unwrap().txid.to_hex(), a.0);
        assert!(same_command(&busy, p, &me, &seller, b"MB\x22zz").unwrap().is_none(), "somebody else's");
        // bezahlt aus Wechselgeld, das selbst noch wartet
        let d = tx("ltctest", &[(&a.0, 2)], &[(200, theirs)]);
        let row = node(index, vec![a.clone(), d.clone()]);
        assert_eq!(from_to(&row, p, &me, &seller).unwrap().len(), 2);
    }

    #[test]
    fn only_no_such_means_unknown() {
        let told = |r| super::told(r, &|| Some(5));
        assert_eq!(told(Ok(json!({"hex": "", "height": null}))).unwrap(), json!({"known": true, "height": null, "sure": true}));
        assert_eq!(told(Ok(json!({"hex": "", "height": 7}))).unwrap()["height"], 7);
        assert!(told(Err(crate::wallets::SILENT.into())).is_err() && told(Err("the index is still being built".into())).is_err());
        // chaind: sicher unbekannt erst, wenn sein TX-Index den neuesten Block kennt
        let no = |s: &str| json!({"known": false, "height": null, "sure": s == "sure"});
        let at = |n: u32| Err(format!("No such mempool or blockchain transaction ab (the txindex is at block {n})"));
        assert_eq!((told(at(5)).unwrap(), told(at(4)).unwrap()), (no("sure"), no("")));
        assert_eq!(super::told(at(5), &|| None).unwrap(), no(""));
        // ohne TX-Index weiss chaind es nie, arcnode ("No such transaction") immer
        assert_eq!(told(Err("No such mempool transaction ab (a confirmed one needs its block height)".into())).unwrap(), no(""));
        assert_eq!(told(Err("No such transaction".into())).unwrap(), no("sure"));
    }

    #[test]
    fn own_change_may_go_on_foreign_money_and_inscriptions_not() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (_, theirs)) = (addr(1), addr(2));
        let (c, held, foreign) = ("aa".repeat(32), "cc".repeat(32), "bb".repeat(32));
        let (second, both) = (addr(3).0, "dd".repeat(32));
        let index = vec![(me.clone(), c.clone(), 0, 900), (me.clone(), held.clone(), 0, 100), (addr(2).0, foreign.clone(), 1, 900), (second.clone(), both.clone(), 0, 300)];
        let mark = |l: &mut Vec<Value>| l.iter_mut().filter(|x| x["txid"] == "cc".repeat(32).as_str()).for_each(|x| x["held"] = json!("inscription"));
        let a = tx("ltctest", &[(&c, 0)], &[(100, theirs.clone()), (700, mine.clone())]);
        let b = tx("ltctest", &[(&a.0, 1)], &[(100, theirs.clone()), (500, mine.clone())]);
        let gift = tx("ltctest", &[(&foreign, 1)], &[(60, mine.clone())]);
        let moved = tx("ltctest", &[(&held, 0)], &[(50, theirs.clone()), (40, mine.clone())]);
        let ask = node(index.clone(), vec![a, b.clone(), gift, moved]);
        let told = |l: &[Value]| l.iter().map(|x| (x["txid"].as_str().unwrap().to_string(), x["sats"].as_u64().unwrap())).collect::<Vec<_>>();
        let l = change(&ask, p, &me, &[], &mark, None).unwrap();
        assert_eq!(told(&l), [(b.0, 500)]);
        // aus zwei eigenen Adressen bezahlt: eigenes Wechselgeld nur, wenn beide genannt sind
        let mix = tx("ltctest", &[(&c, 0), (&both, 0)], &[(1_000, theirs), (190, mine)]);
        let ask2 = node(index, vec![mix.clone()]);
        assert!(change(&ask2, p, &me, &[], &mark, None).unwrap().is_empty());
        assert_eq!(told(&change(&ask2, p, &me, &[&second], &mark, None).unwrap()), [(mix.0, 190)]);
        let all = coins(&ask, &me, true).unwrap();
        assert_eq!(note(&all, &[], "tLTC"), " 0.000006 tLTC on this address wait for the next block; you can use them after it.");
        assert_eq!(note(&all, &l, "tLTC"), " 0.000001 tLTC on this address wait for the next block; you can use them after it.", "the change counted already");
        assert_eq!(note(&[], &[], "tLTC"), "");
    }

    /// Hinter einem Taproot-Schritt dieser Box (und hinter einer verschickten Inschrift) geht es mit dem Wechselgeld gleich weiter; der Ausgang
    /// mit der Inschrift bleibt gesperrt, und fremdes Geld zaehlt nie
    #[test]
    fn change_behind_an_own_taproot_step_counts() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (_, theirs)) = (addr(41), addr(42));
        let (c, d, held, foreign) = ("a1".repeat(32), "a2".repeat(32), "a3".repeat(32), "a4".repeat(32));
        let index = vec![(me.clone(), c.clone(), 0, 900), (me.clone(), d.clone(), 0, 800), (me.clone(), held.clone(), 0, 100), (addr(42).0, foreign.clone(), 1, 900)];
        let mark = |l: &mut Vec<Value>| l.iter_mut().filter(|x| x["txid"] == "a3".repeat(32).as_str()).for_each(|x| x["held"] = json!("inscription"));
        let envelope = [vec![0x51, 0x20], vec![9; 32]].concat();
        let commit = tx("ltctest", &[(&c, 0)], &[(300, envelope), (500, mine.clone())]);
        let reveal = tx("ltctest", &[(&commit.0, 0)], &[(60, mine.clone()), (200, mine.clone())]);
        let next = tx("ltctest", &[(&reveal.0, 1)], &[(0, vec![0x6a, 1, 1]), (150, mine.clone())]);
        let moved = tx("ltctest", &[(&held, 0), (&d, 0)], &[(100, theirs), (700, mine.clone())]);
        let gift = tx("ltctest", &[(&foreign, 1)], &[(80, mine)]);
        let ask = node(index, vec![commit.clone(), reveal.clone(), next.clone(), moved.clone(), gift.clone()]);
        let free = || change(&ask, p, &me, &[], &mark, None).unwrap().iter().map(|x| (x["txid"].as_str().unwrap().to_string(), x["sats"].as_u64().unwrap())).collect::<Vec<_>>();
        assert_eq!(free(), [(commit.0.clone(), 500)], "nobody knows who built the rest");
        sent(&json!({"held": []}), &moved.0);
        assert_eq!(free().len(), 1, "an offer that does not tell its size does not count (runes)");
        sent(&json!({"vsize": 200, "held": [0]}), &reveal.0);
        assert_eq!(free(), [(commit.0.clone(), 500), (next.0.clone(), 150)]);
        sent(&json!({"vsize": 200, "held": [0]}), &moved.0);
        sent(&json!({"vsize": 200}), &gift.0);
        assert_eq!(free(), [(moved.0, 700), (commit.0, 500), (next.0, 150)], "never the money of somebody else");
    }

    /// D7: was zusammen warten darf, sind 25 Transaktionen und 100.000 vByte; das Wechselgeld, das darueber hinausginge, bleibt liegen
    #[test]
    fn a_row_keeps_to_the_limits_of_all_nodes() {
        let pile = |n: usize, size: u64| (0..n).map(|i| (format!("{i:064x}"), size)).collect::<Pile>();
        assert!(fits(&Pile::new(), 2, 100_150), "one big transaction and its commit, as always");
        assert!(fits(&pile(24, 100), 1, 100) && !fits(&pile(24, 100), 2, 100) && !fits(&pile(25, 100), 1, 100));
        assert!(fits(&pile(1, 60_000), 1, 40_000) && !fits(&pile(1, 60_000), 1, 40_001));
        // zwei eigene wartende Zahlungen, die nicht zusammenhaengen: 60.000 und 30.000 Bytes
        let p = crate::wallets::params("ltctest").unwrap();
        let (me, mine) = addr(1);
        let (c, d) = ("aa".repeat(32), "bb".repeat(32));
        let index = vec![(me.clone(), c.clone(), 0, 900), (me.clone(), d.clone(), 0, 800)];
        let big = tx("ltctest", &[(&c, 0)], &[(0, vec![0x6a; 60_000]), (700, mine.clone())]);
        let small = tx("ltctest", &[(&d, 0)], &[(0, vec![0x6a; 30_000]), (600, mine.clone())]);
        let ask = node(index, vec![big.clone(), small.clone()]);
        let left = |size: u64| {
            let mut pile = Pile::new();
            let l = change(&ask, p, &me, &[], &|_| {}, Some(Room { n: 1, size, pile: &mut pile })).unwrap();
            (l.iter().map(|x| x["sats"].as_u64().unwrap()).collect::<Vec<_>>(), pile.len())
        };
        assert_eq!(left(1_000), (vec![700, 600], 2));
        assert_eq!(left(20_000), (vec![700], 1), "the biggest first, the other one no longer fits");
        assert_eq!(left(50_000), (vec![600], 1));
        assert_eq!(left(80_000), (vec![], 0));
        // die Groesse, wie ein Mempool sie zaehlt: ohne Witness die Bytes selbst, mit ihm nur ein Viertel davon
        let t = Tx::parse_with(&hex::decode(&big.1).unwrap(), &p.format).unwrap();
        assert_eq!(vsize(&t), t.raw.len() as u64);
        let mut raw = hex::decode(tx("ltctest", &[(&c, 0)], &[(700, mine)]).1).unwrap();
        let base = raw.len() as u64;
        raw.splice(4..4, [0, 1]);
        let end = raw.len() - 4;
        raw.splice(end..end, [vec![2, 72], vec![7; 72], vec![33], vec![7; 33]].concat());
        let t = Tx::parse_with(&raw, &p.format).unwrap();
        assert_eq!(vsize(&t), (4 * base + 2 + 108).div_ceil(4));
    }

    fn picks(need: u64) -> impl Fn(usize, &[Value]) -> Option<Picked> {
        move |fixed, l| {
            let (mut inputs, mut sum) = (Vec::new(), 0);
            for c in l {
                if inputs.len() >= fixed && !inputs.is_empty() && sum >= need {
                    break;
                }
                sum += c["amount"].as_u64().unwrap();
                inputs.push(c.clone());
            }
            (sum >= need).then(|| Picked { inputs, fee: 0, change: sum - need })
        }
    }

    /// Ein Vorhaben: jede Transaktion gibt etwas der vorigen aus, ein Coin mit Inschrift bleibt liegen, und was nicht in einen Block
    /// passt, kommt spaeter
    #[test]
    fn an_undertaking_stands_in_one_block_in_its_order() {
        let mine = "0014".to_string() + &"07".repeat(20);
        let (c, d) = ("aa".repeat(32), "bb".repeat(32));
        let coin = |t: &str, sats: u64| json!({"txid": t, "vout": 0, "amount": sats, "script": mine});
        let offer = |ins: &[Value], outs: &[(u64, &str)], size: u64, pile: Value, held: Value| json!({"version": 2, "locktime": 0, "inputs": ins, "chain": "ltctest", "kind": "native",
            "outputs": outs.iter().map(|(v, s)| json!({"value": v, "script": s})).collect::<Vec<_>>(), "vsize": size, "pile": pile, "held": held});
        let id = |t: &Value| crate::ord::txid_of(t).unwrap();
        let none = |_: Room| Ok(Vec::new());
        let ask = |row: &Row, free: Vec<Value>, fixed: Vec<Value>, need: u64, size: u64| {
            row.choose(&mine, free, &Need { fixed, n: 1, size: &|_| size, pick: &picks(need), change: &none }).map(|c| match c {
                Choice::Go(x, pile) => (x.inputs.iter().map(|i| (i["txid"].as_str().unwrap().to_string(), i["vout"].as_u64().unwrap())).collect::<Vec<_>>(), pile.len()),
                Choice::Short(_) => (Vec::new(), 99),
            })
        };
        // allein: nur das bestaetigte Geld
        assert_eq!(ask(&Row::default(), vec![coin(&c, 900), coin(&d, 100)], vec![], 950, 200).unwrap(), (vec![(c.clone(), 0), (d.clone(), 0)], 0));
        assert_eq!(ask(&Row::default(), vec![coin(&c, 900)], vec![], 950, 200).unwrap().1, 99, "not enough");
        // die zweite nimmt zuerst das Wechselgeld der ersten und nie, was diese schon ausgibt
        let a = offer(&[coin(&c, 900)], &[(0, "6a"), (500, &mine), (300, &mine)], 200, Value::Null, Value::Null);
        let mut row = Row::default();
        row.push(&a, None).unwrap();
        assert_eq!(ask(&row, vec![coin(&c, 900), coin(&d, 100)], vec![], 400, 200).unwrap(), (vec![(id(&a), 1)], 1));
        assert_eq!(ask(&row, vec![coin(&c, 900), coin(&d, 100)], vec![], 700, 200).unwrap(), (vec![(id(&a), 1), (d.clone(), 0), (id(&a), 2)], 1));
        assert!(row.push(&a, Some(&c)).is_err(), "SegWit: the txid is known before signing");
        // ein Umschlag: auf dem Ausgang des Reveals liegt die Inschrift. Wer nur Geld braucht, stuende nicht sicher danach
        let commit = offer(&[json!({"txid": id(&a), "vout": 1, "amount": 500})], &[(200, "5120"), (250, &mine)], 200, json!({id(&a): 200}), Value::Null);
        let reveal = offer(&[json!({"txid": id(&commit), "vout": 0, "amount": 200})], &[(150, &mine)], 5_000, json!({id(&a): 200, id(&commit): 200}), json!([0]));
        row.push(&commit, None).unwrap();
        row.push(&reveal, None).unwrap();
        let later = |r: Result<(Vec<(String, u64)>, usize), String>| r.unwrap_err();
        assert_eq!(later(ask(&row, vec![coin(&d, 900)], vec![], 100, 200)), format!("{LATER}{NO_CHANGE}"));
        assert_eq!(row.inscribed(&id(&reveal), 0, &mine), Some(150));
        // wer die Inschrift selbst verschickt, schon; sein Geld kommt aus der Reihe
        let made = json!({"txid": id(&reveal), "vout": 0, "amount": 150, "script": mine});
        assert_eq!(ask(&row, vec![], vec![made.clone()], 300, 200).unwrap(), (vec![(id(&reveal), 0), (id(&commit), 1)], 3));
        assert_eq!(row.inscribed(&id(&commit), 1, &mine), None, "money, no inscription");
        // zu gross fuer denselben Block
        assert_eq!(later(ask(&row, vec![], vec![made], 300, 94_601)), format!("{LATER}{FULL}"));
        // unabhaengige Dateien duerfen daneben stehen, mit einem anderen Coin; danach haengt die Reihe nicht mehr zusammen
        let big = offer(&[coin(&c, 900)], &[(800, &mine)], 90_000, Value::Null, Value::Null);
        let mut files = Row { loose: true, ..Row::default() };
        files.push(&big, None).unwrap();
        assert_eq!(ask(&files, vec![coin(&c, 900), coin(&d, 700)], vec![], 100, 5_000).unwrap(), (vec![(id(&big), 0)], 1));
        assert_eq!(ask(&files, vec![coin(&c, 900), coin(&d, 700)], vec![], 100, 20_000).unwrap(), (vec![(d.clone(), 0)], 0));
        assert_eq!(later(ask(&files, vec![coin(&c, 900)], vec![], 100, 20_000)), format!("{LATER}{FULL}"), "no other coin");
        let beside = offer(&[coin(&d, 700)], &[(600, &mine)], 20_000, Value::Null, Value::Null);
        files.push(&beside, None).unwrap();
        files.loose = false;
        assert_eq!(later(ask(&files, vec![], vec![], 100, 200)), format!("{LATER}{FULL}"));
    }

    /// Nur eigene Angebote derselben Kette bilden eine Reihe; und eine Absage mit "later" versteht nur, wer nach Reihen fragt
    #[test]
    fn a_row_takes_only_own_offers() {
        let mine = "0014".to_string() + &"07".repeat(20);
        let native = json!({"version": 2, "locktime": 0, "inputs": [{"txid": "aa".repeat(32), "vout": 0}], "outputs": [{"value": 5, "script": mine}], "chain": "ltctest", "kind": "native", "vsize": 200});
        let kotia = json!({"inputs": [], "outputs": [], "chain": "kot", "kind": "legacy", "vsize": 200});
        let plain = json!({"inputs": [], "outputs": [], "chain": "kot", "kind": "legacy"});
        let get = |id: &str| match id { "1" => Some((native.clone(), "me".to_string())), "2" => Some((kotia.clone(), "me".to_string())), "3" => Some((plain.clone(), "me".to_string())), _ => None };
        let read = |who: &str, net: &str, list: Value| Row::read(&get, who, net, &json!({"after": list})).map(|r| r.links.len());
        assert_eq!(read("me", "ltctest", json!([{"offer": "1"}])), Ok(1));
        assert_eq!(read("me", "ltctest", json!([])), Ok(0));
        assert!(read("you", "ltctest", json!([{"offer": "1"}])).is_err() && read("me", "ltc", json!([{"offer": "1"}])).is_err() && read("me", "ltctest", json!([{"offer": "9"}])).is_err());
        assert!(read("me", "kot", json!([{"offer": "2"}])).is_err(), "Kotia: only the browser knows the txid");
        assert_eq!(read("me", "kot", json!([{"offer": "2", "txid": "ab".repeat(32)}])), Ok(1));
        assert!(read("me", "kot", json!([{"offer": "3", "txid": "ab".repeat(32)}])).is_err(), "an ordinary payment");
        let no = || Err(format!("{LATER}{FULL}"));
        assert_eq!(later(&json!({"after": []}), no()), Ok(json!({"later": FULL})));
        assert!(later(&json!({}), no()).unwrap_err().starts_with(FULL));
        assert_eq!(later(&json!({"after": []}), Err("x".into())), Err("x".to_string()));
    }

    /// Nach einem Abbruch geht es hinter der letzten weiter, die hinausging: nur mit dem, was von ihr noch da ist
    #[test]
    fn a_row_goes_on_behind_what_is_out() {
        let p = crate::wallets::params("ltctest").unwrap();
        let ((me, mine), (_, theirs)) = (addr(1), addr(2));
        let c = "aa".repeat(32);
        let index = vec![(me.clone(), c.clone(), 0, 900)];
        let a = tx("ltctest", &[(&c, 0)], &[(100, theirs.clone()), (500, mine.clone()), (200, mine.clone())]);
        let b = tx("ltctest", &[(&a.0, 1)], &[(450, theirs)]);
        let hexs = hex::encode(&mine);
        let after = |pool: Vec<(String, String)>, t: &str| {
            let ask = node(index.clone(), pool);
            let mut row = Row::default();
            row.waits_on(&ask, p, &me, t).map(|_| (row.own(&hexs).0.map(|x| x["amount"].as_u64().unwrap()), row.pile.len(), row.before(&ask, p, &b.0)))
        };
        assert_eq!(after(vec![a.clone()], &a.0).unwrap(), (Some(500), 1, false));
        assert_eq!(after(vec![a.clone(), b.clone()], &a.0).unwrap(), (Some(200), 1, true), "the other output is spent already");
        assert_eq!(after(vec![], &"cc".repeat(32)).unwrap_err(), "The first transaction is not in the mempool (yet): its change cannot be spent.");
        // steht sie im Block, ist nichts zu tun
        let mined = |m: &str, q: Value| if m == "getrawtransaction" { Ok(json!({"hex": "", "height": 7})) } else { node(index.clone(), vec![])(m, q) };
        let mut row = Row::default();
        row.waits_on(&mined, p, &me, &a.0).unwrap();
        assert!(row.is_empty());
    }
}
