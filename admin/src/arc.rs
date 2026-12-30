//! ARCADE Testnet (arctest, ArcadeCoin): vom eigenen Knoten (arcnode; Nutzer 2026-12-22: tARC wieder selbst), sonst, wenn
//! er hier nicht laeuft und das Leihen an ist, geliehen, wie arcade-v1 es leiht (crates/arcaded/src/arcborrow.rs,
//! docs/ARCADECHAIN.md §14.14). Wer gefragt wird, entscheidet `call`; den Koepfen folgt dieser Dienst in beiden Faellen
//! selbst (die Kennungen je Hoehe bleiben so dieselben, wenn die Quelle wechselt).
//!
//! Die Kette hat keine Arbeit, an der man einen Block pruefen koennte: wer schreibt, entscheidet ein Los (VRF) ueber
//! gepruefte Speicher, dazu ein Zeitbeweis (Chias Klassengruppen-VDF). Diese Regeln brauchen die Koepfe davor, also folgt
//! dieser Dienst jedem Kopf selbst ab Block 0 (arcade_arc::light, die Regeln aus arcade-v1 crates/arcade-arc) und nimmt
//! einen Block nur, wenn seine Kennung die ist, die diese Koepfe seiner Hoehe geben.
//!
//! Je Kopf geprueft: Verkettung, Hoehe, Regel-Version, Zeit, Schwierigkeit, Unterschrift des Schreibers, sein Los (VRF),
//! der Zeitbeweis (VDF). Wie v1: unter dem Pruefpunkt der Version (arctest.json "checkpoints") die Zeitbeweise nur auf
//! ihre Form, dort muss dann genau der Block der Version stehen; darueber alles. Das Gewicht des Schreibers (wie viel
//! Speicher hinter seinem Los steht) ist das Wort des Teilers, wie bei v1 (writer_weight = UNKNOWN_WEIGHT).
//! Je Block (check_block): Kennung = gefragt = die der gefolgten Koepfe an seiner Hoehe, dann Block::check (Coinbase,
//! Transaktions-Wurzel, Groessen, Speicherteil).
//!
//! Auf der Platte (ADMIN_STATE/arctest/): ids.bin (32 Bytes Kennung je Hoehe ab 0) und window.bin (die neuesten
//! Eintraege, die die Regeln zum Weitermachen brauchen; je 4 Bytes Laenge + Entry::encode).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use arcade_arc::block::{Block, Header, TimeProof};
use arcade_arc::chain::{Entry, Genesis};
use arcade_arc::light::{Headers, Source, UNKNOWN_WEIGHT};
use arcade_arc::merkle::Hash;
use arcade_arc::params::{Net, TESTNET};
use arcade_arc::time::{ChiaVdf, TimeProofs};
use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, Reader};
use serde_json::{json, Value};

/// Der Name im Mesh
pub const NET: &str = "arctest";
/// So viele Koepfe gibt ein Teiler auf einmal (arcade-v1 arcsvc LENT_HEADERS)
pub const LENT_HEADERS: u64 = 500;
const EVERY: Duration = Duration::from_secs(30);
/// arcnode: voller Port (nur fuer diesen Dienst: status, Coins einer Adresse, Blobs) und Share-Port (Lesen + Weitergeben)
const NODE: &str = "127.0.0.1:47710";
pub const NODE_SHARE: &str = "127.0.0.1:47711";

/// Die Kette, wie arcade-v1 sie eingebaut hat (crates/arcaded/arctest.json, Stand 2026-11-30)
const SETTINGS: &str = include_str!("arctest.json");

struct Def {
    net: Net,
    genesis: Genesis,
    zero: Hash256,
    checkpoints: Vec<(u64, Hash256)>,
    params: &'static ChainParams,
}

fn hash32(v: &Value) -> Result<Hash, String> {
    hex::decode(v.as_str().ok_or("missing")?).ok().and_then(|b| b.try_into().ok()).ok_or_else(|| "not 64 hex".to_string())
}

fn parse_settings(text: &str) -> Result<Def, String> {
    let v: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let net = TESTNET;
    if v["net"] != net.key {
        return Err("arctest.json: wrong net".into());
    }
    let g = &v["genesis"];
    let opt = |k: &str| -> Result<Option<Hash>, String> { if g[k].is_string() { hash32(&g[k]).map(Some) } else { Ok(None) } };
    let genesis = Genesis {
        time: g["time"].as_u64().ok_or("genesis.time")?,
        closed_list: hash32(&g["closed_list"])?,
        final_list: hash32(&g["final_list"])?,
        beacon_1: hash32(&g["beacon_1"])?,
        beacon_2: hash32(&g["beacon_2"])?,
        difficulty: g["difficulty"].as_str().and_then(|d| d.parse().ok()).filter(|d| *d >= 1).ok_or("genesis.difficulty")?,
        code: opt("code")?,
        ledger: opt("ledger")?,
    };
    let mut checkpoints = Vec::new();
    for c in v["checkpoints"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        let h = c[0].as_u64().ok_or("checkpoint height")?;
        let id = Hash256::from_hex(c[1].as_str().ok_or("checkpoint id")?).map_err(|e| e.to_string())?;
        checkpoints.push((h, id));
    }
    let zero = genesis.id(&net);
    let params = arcade_arc::store::chain_params(&net, &zero);
    Ok(Def { net, genesis, zero, checkpoints, params })
}

fn def() -> &'static Def {
    static D: OnceLock<Def> = OnceLock::new();
    D.get_or_init(|| parse_settings(SETTINGS).expect("eingebaute arctest.json"))
}

/// Die Regeln fuer den Speicher-Teil (Adressen, Format) der Kette: fuer borrow.rs und wallets.rs
pub fn params() -> &'static ChainParams {
    def().params
}

// ------------------------------------------------------------------ Zeitbeweis

thread_local! {
    /// Gesetzt, solange Koepfe unter dem Pruefpunkt der Version genommen werden (wie v1 TrustStored)
    static UNDER_CHECKPOINT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct UnderCheckpoint;

impl UnderCheckpoint {
    fn hold() -> UnderCheckpoint {
        UNDER_CHECKPOINT.with(|t| t.set(true));
        UnderCheckpoint
    }
}

impl Drop for UnderCheckpoint {
    fn drop(&mut self) {
        UNDER_CHECKPOINT.with(|t| t.set(false));
    }
}

/// Chias VDF; unter dem Pruefpunkt der Version nur die Form (die Laeufe ergeben die verlangten Schritte)
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock;

impl TimeProofs for Clock {
    fn verify(&self, challenge: &Hash, steps: u64, proof: &TimeProof) -> bool {
        if UNDER_CHECKPOINT.with(|t| t.get()) {
            return true;
        }
        ChiaVdf.verify(challenge, steps, proof)
    }
    fn verify_pot(&self, challenge: &Hash, steps: u64, proof: &TimeProof, most: usize) -> bool {
        if UNDER_CHECKPOINT.with(|t| t.get()) {
            return arcade_arc::time::segments(proof, steps, most).is_some();
        }
        ChiaVdf.verify_pot(challenge, steps, proof, most)
    }
    fn takes_time(&self) -> bool {
        true
    }
}

// ------------------------------------------------------------------ Koepfe folgen

struct St {
    dir: PathBuf,
    light: Option<Headers<Clock>>,
    /// zuletzt: (Hoehe des Teilers, Fehler, wann)
    their: u64,
    error: Option<String>,
    at: u64,
    checked: u64,
}

fn st() -> &'static Mutex<St> {
    static S: OnceLock<Mutex<St>> = OnceLock::new();
    S.get_or_init(|| {
        let dir = PathBuf::from(std::env::var("ADMIN_STATE").unwrap_or_else(|_| "/state/arcade".into())).join(NET);
        Mutex::new(St { dir, light: None, their: 0, error: None, at: 0, checked: 0 })
    })
}

fn ids_path(dir: &Path) -> PathBuf {
    dir.join("ids.bin")
}

fn window_path(dir: &Path) -> PathBuf {
    dir.join("window.bin")
}

fn read_window(dir: &Path) -> Option<Vec<Entry>> {
    let b = std::fs::read(window_path(dir)).ok()?;
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let n = u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?) as usize;
        out.push(Entry::decode(b.get(i + 4..i + 4 + n)?)?);
        i += 4 + n;
    }
    Some(out)
}

pub(crate) fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("new");
    let mut f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(data).and_then(|_| f.sync_all()).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// Die Koepfe, wie dieser Dienst sie zuletzt geprueft hatte, sonst Block 0
fn load(dir: &Path) -> Headers<Clock> {
    let d = def();
    let ids_len = std::fs::metadata(ids_path(dir)).map(|m| m.len()).unwrap_or(0);
    if let Some(l) = read_window(dir).filter(|e| !e.is_empty()).and_then(|e| Headers::resume(d.net, &d.genesis, Clock, e)) {
        // die Kennungen muessen bis zur Spitze reichen, sonst von vorn
        if ids_len == (l.tip().height + 1) * 32 {
            return l;
        }
    }
    let l = Headers::new(d.net, &d.genesis, Clock);
    let _ = std::fs::create_dir_all(dir);
    let _ = write_atomic(&ids_path(dir), &l.tip().id.0);
    let _ = write_window(dir, &l);
    l
}

fn write_window(dir: &Path, l: &Headers<Clock>) -> Result<(), String> {
    let mut b = Vec::new();
    for e in l.entries() {
        let x = e.encode();
        b.extend_from_slice(&(x.len() as u32).to_le_bytes());
        b.extend_from_slice(&x);
    }
    write_atomic(&window_path(dir), &b)
}

/// Was eine Runde geaendert hat: Kennungen ab `from` neu, dazu das Fenster
fn keep(dir: &Path, l: &Headers<Clock>, from: u64, ids: &[Hash256]) -> Result<(), String> {
    let p = ids_path(dir);
    let f = std::fs::OpenOptions::new().write(true).open(&p).map_err(|e| format!("{}: {e}", p.display()))?;
    f.set_len(from * 32).map_err(|e| e.to_string())?;
    drop(f);
    let mut f = std::fs::OpenOptions::new().append(true).open(&p).map_err(|e| e.to_string())?;
    let mut b = Vec::with_capacity(ids.len() * 32);
    for id in ids {
        b.extend_from_slice(&id.0);
    }
    f.write_all(&b).and_then(|_| f.sync_all()).map_err(|e| e.to_string())?;
    write_window(dir, l)
}

/// Ein Teiler, ueber borrow.rs gefragt
struct Lender;

fn answer(a: &Value) -> Result<&Value, String> {
    if let Some(e) = a.get("e") {
        // [Kennzahl, Text] vom Knoten: der Text genuegt; "lender" nur, wenn wirklich ein Teiler antwortete
        let t = e[1].as_str().or_else(|| e.as_str()).map_or_else(|| e.to_string(), str::to_string);
        return Err(if own() { t } else { format!("lender: {t}") });
    }
    a.get("r").ok_or_else(|| "no answer".to_string())
}

fn header(hex_text: &Value) -> Result<Header, String> {
    let raw = hex::decode(hex_text.as_str().ok_or("bad header")?).map_err(|e| e.to_string())?;
    let mut r = Reader::new(&raw);
    let h = Header::decode(&mut r).map_err(|e| e.to_string())?;
    if !r.is_empty() {
        return Err("bad header".into());
    }
    Ok(h)
}

impl Source for Lender {
    fn headers(&self, from: u64) -> Result<Vec<Header>, String> {
        let a = call(&[("arcade_headers".into(), json!([from, LENT_HEADERS]))])?;
        let list = answer(a.first().ok_or("no answer")?)?.as_array().ok_or("bad headers")?;
        if list.len() as u64 > LENT_HEADERS {
            return Err("more headers than asked for".into());
        }
        list.iter().map(header).collect()
    }
    fn id_at(&self, height: u64) -> Result<Hash256, String> {
        let a = call(&[("getblockhash".into(), json!([height]))])?;
        Hash256::from_hex(answer(a.first().ok_or("no answer")?)?.as_str().ok_or("bad block id")?).map_err(|e| e.to_string())
    }
}

/// Die Koepfe des Teilers nur bis `to` (der Pruefpunkt der Version)
struct UpTo<'a>(&'a dyn Source, u64);

impl Source for UpTo<'_> {
    fn headers(&self, from: u64) -> Result<Vec<Header>, String> {
        let mut v = self.0.headers(from)?;
        v.retain(|h| h.height <= self.1);
        Ok(v)
    }
    fn id_at(&self, height: u64) -> Result<Hash256, String> {
        self.0.id_at(height)
    }
}

/// Eine Runde: den Koepfen einer Quelle folgen, die sagt, sie sei bei `their`. Gibt (Spitze, mehr da?).
fn sync_with(source: &dyn Source, their: u64, now: u64) -> Result<(u64, bool), String> {
    // Gefolgt wird auf einer Kopie, ohne die Sperre: die Pruefung der Zeitbeweise dauert, und check_block (Wallet)
    // soll derweil auf dem bisherigen Zweig weiter antworten. Es folgt nur dieser eine Faden (run).
    let (dir, mut copy) = {
        let mut g = st().lock().unwrap();
        let dir = g.dir.clone();
        if g.light.is_none() {
            g.light = Some(load(&dir));
        }
        (dir, g.light.clone().expect("geladen"))
    };
    let light = &mut copy;
    let was_tip = light.tip().height;
    let d = def();
    let weight = |_: &[u8; 32]| UNKNOWN_WEIGHT;
    let cp = d.checkpoints.iter().max_by_key(|c| c.0).copied().filter(|(h, _)| was_tip < *h);
    let round = match cp {
        Some((ch, _)) => {
            let _u = UnderCheckpoint::hold();
            light.follow(&UpTo(source, ch), their.min(ch), &weight, now).map_err(|e| e.to_string())?
        }
        None => light.follow(source, their, &weight, now).map_err(|e| e.to_string())?,
    };
    if let Some((ch, id)) = cp {
        if light.tip().height >= ch && light.at(ch).map(|x| x.id) != Some(id) {
            st().lock().unwrap().light = None;
            let _ = std::fs::remove_file(ids_path(&dir));
            let _ = std::fs::remove_file(window_path(&dir));
            return Err(format!("the lender's headers don't hold the release checkpoint at block {ch}"));
        }
    }
    let mut g = st().lock().unwrap();
    let kept = if round.ids.is_empty() { Ok(()) } else { keep(&dir, &copy, round.from, &round.ids) };
    if let Err(e) = kept {
        g.light = None; // was auf der Platte steht, zaehlt: neu lesen
        return Err(e);
    }
    g.checked += round.ids.len() as u64;
    let tip = copy.tip().height;
    g.light = Some(copy);
    Ok((tip, round.more || tip < their))
}

/// Block 0 dieser Kette (ein Teiler nennt ihn im Angebot als "g"; eine lokale Test-Chain hat einen anderen)
pub fn block0_hex() -> String {
    def().zero.to_hex()
}

/// Die Kennung des Blocks an `height` auf dem gefolgten Zweig
pub fn id_at(height: u64) -> Option<Hash256> {
    let mut g = st().lock().unwrap();
    // Nach einem Neustart ist der Zweig erst mit der ersten Runde des Folgers geladen; bis dahin lehnte check_block jeden
    // Block ab und die Wallet zaehlte die Muenzen nicht (User 2026-12-02): den gespeicherten Zweig hier laden
    if g.light.is_none() {
        let dir = g.dir.clone();
        g.light = Some(load(&dir));
    }
    if let Some(e) = g.light.as_ref().and_then(|l| l.at(height)) {
        return Some(e.id);
    }
    let tip = g.light.as_ref()?.tip().height;
    if height > tip {
        return None;
    }
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(ids_path(&g.dir)).ok()?;
    f.seek(SeekFrom::Start(height * 32)).ok()?;
    let mut b = [0u8; 32];
    f.read_exact(&mut b).ok()?;
    Some(Hash256(b))
}

/// Ein roher Block eines Teilers, geprueft: er ist der gefragte, die gefolgten Koepfe haben ihn an seiner Hoehe, und
/// was in ihm steht, ist, was sein Kopf unterschreibt. Gibt die Hoehe.
pub fn check_block(raw: &[u8], want: &Hash256) -> Result<u64, String> {
    let b = Block::decode(raw).map_err(|e| format!("block {want}: {e}"))?;
    if b.id() != *want {
        return Err(format!("block {want}: the lender sent another block"));
    }
    let h = b.header.height;
    if id_at(h) != Some(*want) {
        return Err(format!("block {want}: not the block at {h} on the branch followed here"));
    }
    b.check(&def().net).map_err(|e| format!("block {want}: {e}"))?;
    Ok(h)
}

/// Ein (schon geprueft) roher Block in der Form der anderen Ketten: Kopf mit Vorgaenger und Zeit, die
/// Transaktionen wie sie sind (arcade_arc::store::stored_block)
pub fn stored(raw: &[u8]) -> Result<arcade_chain::Block, String> {
    Block::decode(raw).map(|b| arcade_arc::store::stored_block(&b)).map_err(|e| e.to_string())
}

/// Hoehe und Zeit eines rohen ARCADE-Blocks (Explorer)
pub fn height_time(raw: &[u8]) -> Result<(u32, u64), String> {
    let b = Block::decode(raw).map_err(|e| e.to_string())?;
    Ok((b.header.height as u32, arcade_arc::store::stored_block(&b).header.time as u64))
}

/// Ein Blob, den ein Block mitbringt (arcade_arc::blob): Kennung, Bytes wie gespeichert, und was sein Eintrag in der
/// Transaktion sagt (Typ, Kodierung 0 roh / 1 gzip, Klasse 0 dauerhaft / 1 Release / 2 befristet / 3 Boost)
pub struct BlobOut {
    pub id: [u8; 32],
    pub bytes: Vec<u8>,
    pub kind: String,
    pub encoding: u8,
    pub class: u8,
}

/// Wie `stored`, dazu die Blobs des Blocks, deren Bytes er mitbringt (Kennung aus den Bytes, wie die Kette sie bildet)
pub fn stored_with_blobs(raw: &[u8]) -> Result<(arcade_chain::Block, Vec<BlobOut>), String> {
    let b = Block::decode(raw).map_err(|e| e.to_string())?.with_blob_ids(&def().net);
    let mut records = std::collections::HashMap::new();
    for t in &b.txs {
        for o in &t.outputs {
            if let Some(r) = arcade_arc::blob::Record::parse(&o.script_pubkey) {
                records.insert(r.id(&def().net), r);
            }
        }
    }
    let blobs = b.blob_ids.iter().zip(&b.blobs).filter(|(_, bytes)| !bytes.is_empty()).map(|(id, bytes)| {
        let r = records.get(id);
        BlobOut { id: *id, bytes: bytes.clone(), kind: r.map(|r| r.kind.clone()).unwrap_or_default(),
            encoding: r.map(|r| r.encoding as u8).unwrap_or(0), class: r.map(|r| r.class as u8).unwrap_or(0) }
    }).collect();
    Ok((arcade_arc::store::stored_block(&b), blobs))
}

/// Die Kennung eines Blobs aus seinen Bytes (so wie gespeichert, gzip oder nicht), wie die Kette sie bildet
pub fn blob_id(bytes: &[u8]) -> Hash {
    arcade_arc::blob::id_of_bytes(&def().net, bytes)
}

/// Kopf einer "ac"-Frage an andere Arcades (wie arcade-v1 keeper_frame fuer eine nur geliehene Kette):
/// Block 0, Protokoll, Regelversionen dieser Kette
pub fn ac_head(op: &str, mut head: Value) -> Value {
    head["t"] = json!("ac");
    head["op"] = json!(op);
    head["g"] = json!(def().zero.to_hex());
    head["pv"] = json!(arcade_arc::params::PROTOCOL);
    head["rules"] = json!(def().net.rules.iter().map(|(v, h)| [*v as u64, *h]).collect::<Vec<_>>());
    head
}

/// Fuer die Admin-Oberflaeche und /api/wallets
pub fn status() -> Value {
    let g = st().lock().unwrap();
    json!({
        "net": NET,
        "own": own(),
        "block0": def().zero.to_hex(),
        "headers": g.light.as_ref().map(|l| l.tip().height),
        "lender_height": g.their,
        "checked_here": g.checked,
        "error": g.error,
        "at": g.at,
        "checkpoint": def().checkpoints.iter().max_by_key(|c| c.0).map(|c| c.0),
    })
}

fn round_once() -> Result<(), String> {
    let a = call(&[("getblockcount".into(), json!([]))])?;
    let their = answer(a.first().ok_or("no answer")?)?.as_u64().ok_or("bad height")?;
    st().lock().unwrap().their = their;
    loop {
        let (tip, more) = sync_with(&Lender, their, crate::now())?;
        if !more || tip >= their {
            return Ok(());
        }
    }
}

/// Alle EVERY, solange arcnode hier laeuft oder der Betreiber arctest leiht: den Koepfen folgen
pub fn run() {
    let mut last_err: Option<String> = None;
    loop {
        if own() || crate::borrow::is_on(NET) {
            let r = round_once();
            let mut g = st().lock().unwrap();
            g.at = crate::now();
            g.error = r.as_ref().err().cloned();
            let tip = g.light.as_ref().map(|l| l.tip().height);
            drop(g);
            match r {
                Err(e) if last_err.as_deref() != Some(e.as_str()) => {
                    crate::log(&format!("arctest: Koepfe: {e}"));
                    last_err = Some(e);
                }
                Ok(()) if last_err.is_some() => {
                    crate::log(&format!("arctest: Koepfe wieder in Ordnung, Spitze {tip:?}"));
                    last_err = None;
                }
                _ => {}
            }
        }
        std::thread::sleep(EVERY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_built_in_settings_read_and_give_block_0() {
        let d = def();
        assert_eq!(d.net.key, "arctest");
        assert_eq!(d.genesis.time, 1794719880);
        assert!(d.checkpoints.iter().any(|c| c.0 == 7700));
        assert_eq!(d.params.p2pkh_version, 0x53);
        assert_eq!(d.params.chain_no, 1001);
        // Block 0 ist, was die Einstellungen sagen: der Zweig beginnt dort
        let l = Headers::new(d.net, &d.genesis, Clock);
        assert_eq!(l.tip().height, 0);
        assert_eq!(l.tip().id, d.zero);
    }

    #[test]
    fn the_window_and_ids_go_to_disk_and_come_back() {
        let dir = std::env::temp_dir().join(format!("arc-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let l = load(&dir);
        assert_eq!(std::fs::metadata(ids_path(&dir)).unwrap().len(), 32);
        let back = read_window(&dir).unwrap();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, l.tip().id);
        let again = load(&dir);
        assert_eq!(again.tip().id, l.tip().id);
        // kaputte Kennungen-Datei: von vorn
        std::fs::write(ids_path(&dir), b"kurz").unwrap();
        assert_eq!(load(&dir).tip().height, 0);
        assert_eq!(std::fs::metadata(ids_path(&dir)).unwrap().len(), 32);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Eine Quelle, die keine Koepfe hat: nichts aendert sich
    struct Empty;
    impl Source for Empty {
        fn headers(&self, _: u64) -> Result<Vec<Header>, String> {
            Ok(Vec::new())
        }
        fn id_at(&self, _: u64) -> Result<Hash256, String> {
            Err("none".into())
        }
    }

    #[test]
    fn after_a_restart_the_stored_branch_answers_before_the_first_follow_round() {
        // nur dieser Test beruehrt den Zustand st(): sein Verzeichnis kommt aus ADMIN_STATE
        let dir = std::env::temp_dir().join(format!("arc-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::env::set_var("ADMIN_STATE", &dir);
        // nichts geladen, kein Folger gelaufen (wie nach einem Neustart): Block 0 ist trotzdem bekannt
        assert!(st().lock().unwrap().light.is_none());
        let zero = id_at(0);
        assert_eq!(zero, Some(Headers::new(def().net, &def().genesis, Clock).tip().id));
        assert!(st().lock().unwrap().light.is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_own_nodes_answers_read_like_chainds() {
        assert_eq!(stage_of(&json!({"stage": "synchron", "height": 9, "net_height": 9})), Ok(()));
        assert_eq!(stage_of(&json!({"stage": "live", "height": 8, "net_height": 9})), Err((8, 9)));
        assert_eq!(stage_of(&json!({"stage": "init", "height": 8, "net_height": 3})), Err((8, 8)));
        let c = |t: &str, by: Value| json!({"address": "a", "txid": t, "vout": 1, "value": 5, "height": 7, "confirmations": 3, "coinbase": true, "script": "76", "spent_in_mempool": by});
        assert_eq!(coins_of(&json!({"height": 9, "coins": [c("aa", Value::Null), c("bb", json!("cc"))]}), true),
            vec![json!({"txid": "aa", "vout": 1, "sats": 5, "confirmations": 3, "height": 7, "coinbase": true})]);
        // ohne den Mempool: auch der dort ausgegebene, nicht der wartende
        let mut young = c("dd", Value::Null);
        young["confirmations"] = json!(0);
        let r = coins_of(&json!({"height": 9, "coins": [c("aa", Value::Null), c("bb", json!("cc")), young]}), false);
        assert_eq!(r.iter().map(|c| c["txid"].as_str().unwrap()).collect::<Vec<_>>(), ["aa", "bb"]);
    }

    #[test]
    fn a_block_not_on_the_followed_branch_is_refused() {
        // ohne gefolgte Koepfe gibt es keine Kennung ueber 0
        assert!(check_block(b"\x00\x01", &Hash256([7; 32])).is_err());
        let _ = Empty.headers(1);
    }
}

/// Laeuft ARCADE hier selbst (arcnode)?
pub fn own() -> bool {
    crate::wallets::own_port(NET).is_some()
}

/// Aufrufe [(method, params)] an den eigenen Knoten (er hat jeden Block voll geprueft), sonst an die Teiler (borrow.rs
/// prueft jede Antwort gegen die gefolgten Koepfe): je Aufruf {"r": ...} oder {"e": [code, message]}, in Reihenfolge
/// (Wallet, App-Index, Explorer fragen so)
pub fn call(calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    if own() {
        return node(calls);
    }
    crate::borrow::call(NET, calls).map(|(_, a)| a)
}

/// Ueber share::ask_node (HTTP/1.0), nicht wallets::share_batch: arcnode (tiny_http) schickt HTTP/1.1-Antworten ab 32 KiB
/// in Stuecken (chunked), ein groesserer Block kaeme dort nicht an
fn node(calls: &[(String, Value)]) -> Result<Vec<Value>, String> {
    crate::share::ask_node(NODE, calls).map_err(|e| crate::wallets::silent(NODE, &e))
}

fn node_one(method: &str, params: Value) -> Result<Value, String> {
    let a = node(&[(method.to_string(), params)])?;
    let a = a.first().ok_or("no answer")?;
    match a.get("r") {
        Some(r) => Ok(r.clone()),
        None => Err(a["e"][1].as_str().unwrap_or("error").to_string()),
    }
}

/// Der eigene Knoten wie wallets::own_stage: Ok(()) an der Spitze, sonst (Hoehe, Hoehe im Netz)
pub fn node_stage() -> Result<Result<(), (u64, u64)>, String> {
    Ok(stage_of(&node_one("status", json!([]))?))
}

fn stage_of(s: &Value) -> Result<(), (u64, u64)> {
    let h = s["height"].as_u64().unwrap_or(0);
    if s["stage"] == "synchron" { Ok(()) } else { Err((h, s["net_height"].as_u64().unwrap_or(h).max(h))) }
}

/// Die Coins einer Adresse am eigenen Knoten, in der Form von chainds getaddresscoins
pub fn node_coins(address: &str) -> Result<Vec<Value>, String> {
    Ok(coins_of(&node_one("getaddresscoins", json!([[address]]))?, true))
}

/// Der eigene Knoten fuer waiting.rs, gefragt und beantwortet wie chaind: `getaddresscoins [adresse, false]` ist der Stand
/// ohne den Mempool
pub fn ask(method: &str, q: Value) -> Result<Value, String> {
    if method != "getaddresscoins" {
        return node_one(method, q);
    }
    Ok(json!({"coins": coins_of(&node_one(method, json!([[q[0]]]))?, q[1] != false)}))
}

/// `with_pool`: ohne die Coins, die eine wartende Transaktion schon ausgibt, und mit denen, die sie bringt; sonst wie im
/// letzten Block
fn coins_of(r: &Value, with_pool: bool) -> Vec<Value> {
    r["coins"].as_array().into_iter().flatten().filter(|c| if with_pool { c["spent_in_mempool"].is_null() } else { c["confirmations"] != 0 })
        .map(|c| json!({"txid": c["txid"], "vout": c["vout"], "sats": c["value"], "confirmations": c["confirmations"], "height": c["height"], "coinbase": c["coinbase"]}))
        .collect()
}

/// Ein Blob vom eigenen Knoten, wenn er dort liegt: Bytes, geprueft an der Kennung
pub fn node_blob(id: &Hash) -> Result<BlobOut, String> {
    let r = node_one("getblob", json!([hex::encode(id), false]))?;
    let bytes = r["hex"].as_str().and_then(|s| hex::decode(s).ok()).ok_or("blob is not hex")?;
    if blob_id(&bytes) != *id {
        return Err("the bytes are not this blob's".into());
    }
    Ok(BlobOut { id: *id, bytes, kind: r["kind"].as_str().unwrap_or("").to_string(), encoding: (r["gz"] == true) as u8,
        class: r["class"].as_u64().and_then(|c| u8::try_from(c).ok()).unwrap_or(255) })
}

/// Die Kette, deren Blob-Regeln gelten (repoask.rs)
pub fn net() -> Net {
    def().net
}

/// Die Spitze des eigenen Knotens
pub fn node_height() -> Result<u64, String> {
    node_one("status", json!([]))?["height"].as_u64().ok_or("the ARCADE node gives no height".into())
}

/// In welchem Block dieser Blob steht; None: in keinem (oder der Knoten kennt ihn nicht)
pub fn blob_height(id: &str) -> Option<u64> {
    node_one("getblob", json!([id, false])).ok()?["height"].as_u64()
}

/// Einen Blob vor seiner Transaktion beim eigenen Knoten hinterlegen; er geht mit ihr an die anderen Arcades
pub fn put_blob(bytes: &[u8]) -> Result<(), String> {
    let id = node_one("putblob", json!([hex::encode(bytes)]))?;
    if id.as_str() == Some(hex::encode(blob_id(bytes)).as_str()) { Ok(()) } else { Err("the node names another blob".into()) }
}

/// Ein Aufruf: das Ergebnis oder der Fehler als Text
pub fn one(method: &str, params: Value) -> Result<Value, String> {
    let a = call(&[(method.to_string(), params)])?;
    answer(a.first().ok_or("no answer")?).cloned()
}

/// Eine signierte Transaktion an den eigenen Knoten oder die Teiler (sie pruefen sie und geben sie weiter)
pub(crate) fn broadcast(hexs: &str) -> Result<String, String> {
    one("sendrawtransaction", json!([hexs])).map(|r| r.as_str().unwrap_or("").to_string())
}

/// Bestaetigungen einer gesendeten Transaktion, 0 = im Mempool: der eigene Knoten weiss es genau (TX-Index); geliehen ist
/// nur bekannt, ob sie noch wartet. None = unbekannt
pub fn confirmations(txid: &str) -> Option<u64> {
    if own() {
        return node_one("gettxheight", json!([txid])).ok()?["confirmations"].as_u64();
    }
    if one("getrawmempool", json!([])).ok()?.as_array()?.iter().any(|t| t.as_str() == Some(txid)) {
        return Some(0);
    }
    None
}
