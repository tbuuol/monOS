//! Seed-Helfer (Plan /state/log/arcnode-seed-helfer-plan-2026-12-08.md): der Zeitbeweis hinter dem Draw-Seed der
//! naechsten Epoche (arcade-arc chain::seed_task, docs/ARCADECHAIN.md §6.1/§14.4). Der erste Block jeder Epoche muss
//! ihn tragen; solange ihn kein Schreiber hat, steht die Kette (arctest 2026-12-08 bei 13199).
//!
//! Wie arcade-v1 (crates/arcaded/src/arcsvc.rs warm_seed/on_seed/share_seed/tick_seed, Protokoll, eigener Code):
//!   sp {c: Challenge (hex), steps, ol: Laenge der Ausgabe} + Ausgabe ‖ Beweis
//! - Empfangen: nur fuer den Seed, den unser Kopf will; voll geprueft (chain::seed_proof_holds), dann gemerkt und
//!   einmal je Link weitergereicht. Wer einen falschen schickt, wird fuer diesen Seed nicht mehr geprueft.
//! - Selbst rechnen (Schalter, Vorgabe an): ab dem 80. Block der Epoche, sobald synchron, in Stuecken (wie v1
//!   prove_in_pieces_until, hoechstens params::seed_runs Laeufe), gespeichert unter <data>/seed-pieces, damit ein
//!   Neustart weitermacht. Abbruch zwischen zwei Stuecken, sobald der Kopf einen anderen Seed will, ein fremder
//!   Beweis kam oder der Schalter aus ist. Fertig: an alle Links.
//! - Der Rechen-Faden wird in main() ZUERST gestartet und behaelt die Prioritaet des Startskripts (nice 5); alle
//!   anderen Faeden laufen danach mit nice 10 (main::lower_rest).
//! Gibt kein Schreibrecht: der Beweis macht den Epochenblock nur fuer die Schreiber moeglich.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use arcade_arc::block::{TimeProof, MAX_TIME_BYTES};
use arcade_arc::merkle::Hash;
use arcade_arc::params;
use arcade_arc::time::{join, ChiaVdf, Segment, TimeProofs, SEGMENT_BYTES};
use serde_json::{json, Value};

use crate::blobs::short;
use crate::node;
use crate::settings::{def, Clock};

/// (Challenge, Schritte)
pub type Task = (Hash, u64);

/// Schritte je Stueck hoechstens (wie v1 POT_PIECE); bei langen Beweisen groesser, damit es hoechstens seed_runs werden
const PIECE: u64 = 30_000_000;
/// Laengster Lauf, den der Prover macht (wie v1 RUN_MOST: sein Speicher waechst mit dem Lauf)
const RUN_MOST: u64 = 250_000_000;
/// Stuecke anderer Beweise, an die so lange nichts kam, werden geloescht (wie v1 PIECES_STALE)
const PIECES_STALE: Duration = Duration::from_secs(2 * 3_600);
/// Wie oft der Rechen-Faden nachsieht
const LOOK: Duration = Duration::from_secs(2);

struct Job {
    task: Task,
    /// der Beweis, sobald er da ist (eigener oder geprueft von einer Arcade)
    proof: Option<TimeProof>,
    /// "own" oder die Kurz-Kennung der Arcade, von der er kam
    source: String,
    /// Hoehe des Epochenblocks, der ihn tragen muss
    epoch_block: u64,
    started: Instant,
    /// eigene Schritte bisher (auch aus gespeicherten Stuecken)
    done: u64,
    /// eigene Rechenzeit der Stuecke dieses Laufs (fuer die Restzeit)
    spent: Duration,
    spent_steps: u64,
    took_s: Option<u64>,
}

struct Out {
    task: Task,
    head: Value,
    blob: Vec<u8>,
    told: HashSet<String>,
}

static JOB: Mutex<Option<Job>> = Mutex::new(None);
static OUT: Mutex<Option<Out>> = Mutex::new(None);
static BAD: Mutex<Option<(Task, HashSet<String>)>> = Mutex::new(None);
static DIR: OnceLock<PathBuf> = OnceLock::new();
/// Ein frueherer Lauf, nur fuers Log/Status: (Epochenblock, Quelle, Sekunden)
static LAST: Mutex<Option<(u64, String, Option<u64>)>> = Mutex::new(None);

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Der Datenordner (fuer Schalter und Stuecke); vor dem Rechen-Faden gesetzt
pub fn init(data: &Path) {
    let _ = DIR.set(data.to_path_buf());
}

fn dir() -> PathBuf {
    DIR.get().cloned().unwrap_or_else(|| PathBuf::from("/state/arcnode/data"))
}

// ------------------------------------------------------------------ Schalter

fn switch_file() -> PathBuf {
    dir().join("seed-helper")
}

/// Selbst rechnen an? Vorgabe an (Nutzer 2026-12-08); "off" in <data>/seed-helper schaltet ab.
pub fn enabled() -> bool {
    std::fs::read_to_string(switch_file()).map(|s| s.trim() != "off").unwrap_or(true)
}

pub fn set_enabled(on: bool) -> Result<(), String> {
    let f = switch_file();
    let tmp = f.with_extension("new");
    std::fs::write(&tmp, if on { "on\n" } else { "off\n" }).and_then(|_| std::fs::rename(&tmp, &f)).map_err(|e| format!("{}: {e}", f.display()))?;
    eprintln!("arcnode: seed helper (own draw seed proofs) switched {}", if on { "on" } else { "off" });
    Ok(())
}

// ------------------------------------------------------------------ Rahmen

/// Kopf und Blob eines sp-Rahmens (ohne die ac-Felder, die mesh::send dazutut)
pub fn frame(task: Task, proof: &TimeProof) -> (Value, Vec<u8>) {
    (json!({"c": hex::encode(task.0), "steps": task.1, "ol": proof.output.len()}), [&proof.output[..], &proof.proof[..]].concat())
}

/// Was ein sp-Rahmen traegt (noch nicht geprueft)
pub fn read(head: &Value, blob: &[u8]) -> Option<(Task, TimeProof)> {
    let c: Hash = hex::decode(head["c"].as_str()?).ok()?.try_into().ok()?;
    let (steps, ol) = (head["steps"].as_u64()?, head["ol"].as_u64()? as usize);
    if ol > blob.len() || blob.len() > MAX_TIME_BYTES * 2 {
        return None;
    }
    Some(((c, steps), TimeProof { output: blob[..ol].to_vec(), proof: blob[ol..].to_vec() }))
}

/// Der Seed, den unser Kopf will, und die Hoehe des Blocks, der ihn traegt
fn wanted_now() -> Option<(Task, u64)> {
    let st = node::st();
    let tip = st.chain.tip();
    let task = st.chain.draw_seed_task(&tip.id)?;
    Some((task, params::epoch_start(tip.height) + params::EPOCH_BLOCKS))
}

/// Gilt der Beweis fuer diese Aufgabe (die Regeln der Kette, wie v1 on_seed)?
fn holds(task: Task, epoch_block: u64, proof: &TimeProof) -> bool {
    arcade_arc::chain::seed_proof_holds(&def().net, &Clock, &task.0, task.1, proof, epoch_block)
}

/// Ein sp-Rahmen einer Arcade (Ketten-Faden)
pub fn on_frame(peer: &str, head: &Value, blob: &[u8]) {
    let Some((task, proof)) = read(head, blob) else { return };
    if lock(&JOB).as_ref().is_some_and(|j| j.task == task && j.proof.is_some()) {
        return;
    }
    if lock(&BAD).as_ref().is_some_and(|b| b.0 == task && b.1.contains(peer)) {
        return;
    }
    // zuerst und allein: will unser Kopf diesen Seed? (sonst kostet der Rahmen keine Pruefung)
    let Some((want, epoch_block)) = wanted_now() else { return };
    if want != task {
        return;
    }
    if !holds(task, epoch_block, &proof) {
        let mut bad = lock(&BAD);
        match bad.as_mut() {
            Some(b) if b.0 == task => {
                b.1.insert(peer.to_string());
            }
            _ => *bad = Some((task, HashSet::from([peer.to_string()]))),
        }
        eprintln!("arcnode: a draw seed proof from {} does not hold: not checked from it again for this seed", short(peer));
        return;
    }
    if !adopt(task, epoch_block, &proof, short(peer).to_string()) {
        return;
    }
    eprintln!("arcnode: the draw seed's proof of time ({} steps, block {epoch_block}) came from {}: checked, taken, passed on", task.1, short(peer));
    share(task, &proof, Some(peer));
}

/// Einen geprueften Beweis uebernehmen, wenn noch keiner da ist: true, wenn genommen. Ein eigener Lauf haelt am
/// naechsten Stueck an.
fn adopt(task: Task, epoch_block: u64, proof: &TimeProof, source: String) -> bool {
    let mut job = lock(&JOB);
    match job.as_mut() {
        Some(j) if j.task == task && j.proof.is_some() => false,
        Some(j) if j.task == task => {
            j.proof = Some(proof.clone());
            j.source = source;
            true
        }
        _ => {
            *job = Some(Job { task, proof: Some(proof.clone()), source, epoch_block, started: Instant::now(), done: 0, spent: Duration::ZERO, spent_steps: 0, took_s: None });
            true
        }
    }
}

/// An jede verbundene Arcade einmal (die, von der er kam, hat ihn schon), solange der Kopf diesen Seed will
fn share(task: Task, proof: &TimeProof, from: Option<&str>) {
    let (head, blob) = frame(task, proof);
    *lock(&OUT) = Some(Out { task, head, blob, told: from.map(str::to_string).into_iter().collect() });
}

/// Je verbundene Arcade, jeden Takt (mesh::tick): der geteilte Beweis, wenn sie ihn noch nicht hat
pub fn tick(peer: &str) {
    let msg = {
        let mut out = lock(&OUT);
        let Some(o) = out.as_mut() else { return };
        let still = lock(&JOB).as_ref().is_some_and(|j| j.task == o.task && j.proof.is_some());
        if !still || o.told.contains(peer) {
            return;
        }
        o.told.insert(peer.to_string());
        (o.head.clone(), o.blob.clone())
    };
    // noch der Seed des Kopfes? (sonst nicht mehr senden)
    let task = lock(&OUT).as_ref().map(|o| o.task);
    if wanted_now().map(|w| w.0) != task {
        return;
    }
    crate::mesh::send(peer, "sp", msg.0, &msg.1);
}

// ------------------------------------------------------------------ selbst rechnen

/// Der Rechen-Faden (eigener Faden, laeuft immer; rechnet nur, wenn der Schalter an und der Knoten synchron ist)
pub fn run() {
    loop {
        std::thread::sleep(LOOK);
        if !node::started() || !enabled() {
            continue;
        }
        let Some((task, epoch_block)) = wanted_now() else { continue };
        let height = node::st().chain.tip().height;
        // waehrend des Aufholens laeuft der Kopf durch alte Epochen: nur synchron rechnen (wie v1 caught_up)
        if !crate::mesh::caught_up(height) {
            continue;
        }
        {
            let mut job = lock(&JOB);
            if job.as_ref().is_some_and(|j| j.task == task) {
                continue;
            }
            if let Some(j) = job.take() {
                *lock(&LAST) = Some((j.epoch_block, j.source, j.took_s));
            }
            *job = Some(Job { task, proof: None, source: "own".into(), epoch_block, started: Instant::now(), done: 0, spent: Duration::ZERO, spent_steps: 0, took_s: None });
        }
        let most = params::seed_runs(&def().net, epoch_block);
        eprintln!("arcnode: making the draw seed's proof of time for block {epoch_block}: {} steps (in up to {most} runs)", task.1);
        let t0 = Instant::now();
        let still = || enabled() && lock(&JOB).as_ref().is_some_and(|j| j.task == task && j.proof.is_none()) && wanted_now().map(|w| w.0) == Some(task);
        let proof = prove_in_pieces(&dir().join("seed-pieces"), &task.0, task.1, most, PIECE, &|| !still());
        let Some(proof) = proof else {
            let came = lock(&JOB).as_ref().filter(|j| j.task == task).and_then(|j| j.proof.as_ref().map(|_| j.source.clone()));
            match came {
                Some(src) => eprintln!("arcnode: stopped the draw seed's proof after {:.0} s: {src}'s came first", t0.elapsed().as_secs_f64()),
                None => eprintln!("arcnode: stopped the draw seed's proof after {:.0} s (no longer wanted, or switched off)", t0.elapsed().as_secs_f64()),
            }
            continue;
        };
        // vor dem Teilen selbst geprueft (Millisekunden), wie jeder Empfaenger es tut
        if !holds(task, epoch_block, &proof) {
            eprintln!("arcnode: OUR draw seed proof for block {epoch_block} does not hold: not shared");
            let _ = std::fs::remove_dir_all(dir().join("seed-pieces"));
            continue;
        }
        let secs = t0.elapsed().as_secs();
        if let Some(j) = lock(&JOB).as_mut().filter(|j| j.task == task) {
            j.took_s = Some(secs);
        }
        if adopt(task, epoch_block, &proof, "own".into()) {
            eprintln!("arcnode: the draw seed's proof of time ({} steps, block {epoch_block}) took {secs} s: shared with linked arcades", task.1);
            share(task, &proof, None);
        }
    }
}

fn note_piece(steps: u64, took: Duration, done: u64) {
    if let Some(j) = lock(&JOB).as_mut() {
        j.spent += took;
        j.spent_steps += steps;
        j.done = done;
    }
}

fn note_done(done: u64) {
    if let Some(j) = lock(&JOB).as_mut() {
        j.done = done;
    }
}

/// Wie v1 prove_in_pieces_until: der Beweis in Stuecken (hoechstens `most` Laeufe, keines kleiner als `piece`), nach
/// jedem Stueck gespeichert; ein Neustart macht mit den gespeicherten weiter. None: abgebrochen (`stop`) oder zu lang.
pub fn prove_in_pieces(dir: &Path, challenge: &Hash, steps: u64, most: usize, piece: u64, stop: &dyn Fn() -> bool) -> Option<TimeProof> {
    let longest = if most <= 1 || steps <= piece { steps } else { piece.max(steps.div_ceil(most as u64)) };
    if longest > RUN_MOST {
        eprintln!("arcnode: a draw seed proof of {steps} steps isn't made here: its runs of {longest} steps are past {RUN_MOST} (the prover's memory grows with a run)");
        return None;
    }
    if most <= 1 || steps <= piece {
        if stop() {
            return None;
        }
        let t = Instant::now();
        let p = ChiaVdf.prove(challenge, steps);
        note_piece(steps, t.elapsed(), steps);
        return p;
    }
    let _ = std::fs::create_dir_all(dir);
    let name = format!("{}-{steps}", hex::encode(challenge));
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let stale = e.metadata().and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age > PIECES_STALE));
            if stale && e.file_name().to_str().is_some_and(|n| !n.starts_with(&name)) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let file = dir.join(&name);
    let piece = piece.max(steps.div_ceil(most as u64));
    let mut runs: Vec<Segment> = std::fs::read(&file)
        .ok()
        .filter(|b| !b.is_empty() && b.len() % SEGMENT_BYTES == 0)
        .map(|b| b.chunks_exact(SEGMENT_BYTES).map(|c| Segment { steps: u64::from_le_bytes(c[..8].try_into().expect("8 bytes")), output: c[8..108].to_vec(), proof: c[108..].to_vec() }).collect())
        .unwrap_or_default();
    let done: u64 = runs.iter().map(|r| r.steps).sum();
    if !runs.is_empty() && done == steps && runs.len() <= most && runs.iter().all(|r| r.steps > 0) && ChiaVdf.verify_pot(challenge, steps, &join(&runs), most) {
        eprintln!("arcnode: the draw seed proof ({steps} steps) was finished before the restart: taken as it is");
        note_done(steps);
        return Some(join(&runs));
    }
    let fits = !runs.is_empty() && runs.len() < most && done < steps && runs.iter().all(|r| r.steps > 0);
    if !runs.is_empty() && !(fits && ChiaVdf.verify_pot(challenge, done, &join(&runs), most)) {
        eprintln!("arcnode: saved pieces of the draw seed proof don't check: starting it over");
        runs.clear();
    } else if !runs.is_empty() {
        eprintln!("arcnode: carrying on the draw seed proof from {done} of {steps} steps ({} pieces saved)", runs.len());
    }
    let mut done: u64 = runs.iter().map(|r| r.steps).sum();
    note_done(done);
    while done < steps {
        if stop() {
            return None;
        }
        // das letzte Stueck, das die Grenze erlaubt, nimmt den Rest
        let n = if runs.len() + 1 >= most { steps - done } else { (steps - done).min(piece) };
        let from = runs.last().map(|r| r.output.clone()).unwrap_or_else(|| ChiaVdf::start().to_vec());
        let t = Instant::now();
        runs.push(ChiaVdf.run(challenge, &from, n)?);
        done += n;
        note_piece(n, t.elapsed(), done);
        let mut raw = Vec::with_capacity(runs.len() * SEGMENT_BYTES);
        for r in &runs {
            raw.extend_from_slice(&r.steps.to_le_bytes());
            raw.extend_from_slice(&r.output);
            raw.extend_from_slice(&r.proof);
        }
        let tmp = dir.join(format!("{name}.new"));
        if std::fs::write(&tmp, &raw).is_ok() {
            let _ = std::fs::rename(&tmp, &file);
        }
    }
    Some(join(&runs))
}

// ------------------------------------------------------------------ Status

/// Fuer status.seed (nimmt nur die eigenen Sperren: darf unter node::st() gerufen werden)
pub fn status() -> Value {
    let job = lock(&JOB);
    let last = lock(&LAST).clone();
    let cur = job.as_ref().map(|j| {
        let rate = if j.spent.as_secs_f64() > 0.0 { j.spent_steps as f64 / j.spent.as_secs_f64() } else { 0.0 };
        let left = j.task.1.saturating_sub(j.done);
        json!({
            "epoch_block": j.epoch_block, "steps": j.task.1, "done_steps": j.done,
            "state": if j.proof.is_some() { "done" } else { "running" },
            "source": j.source, "running_s": j.started.elapsed().as_secs(), "took_s": j.took_s,
            "steps_per_s": rate.round(), "eta_s": (j.proof.is_none() && rate > 0.0).then(|| (left as f64 / rate).round()),
        })
    });
    json!({"enabled": enabled(), "job": cur, "last": last.map(|(b, s, t)| json!({"epoch_block": b, "source": s, "took_s": t}))})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_frame_comes_back_as_sent_and_bad_ones_do_not_read() {
        let task = ([7u8; 32], 123_456);
        let proof = TimeProof { output: vec![1; 100], proof: vec![2; 100] };
        let (h, b) = frame(task, &proof);
        assert_eq!(read(&h, &b), Some((task, proof)));
        // Ausgabe laenger als der Blob
        assert!(read(&json!({"c": hex::encode([7u8; 32]), "steps": 1, "ol": 300}), &[0; 200]).is_none());
        // zu gross
        assert!(read(&json!({"c": hex::encode([7u8; 32]), "steps": 1, "ol": 1}), &vec![0; MAX_TIME_BYTES * 2 + 1]).is_none());
        // Challenge nicht 32 Bytes
        assert!(read(&json!({"c": "abcd", "steps": 1, "ol": 1}), &[0; 4]).is_none());
    }

    #[test]
    fn pieces_give_the_proof_one_run_gives_and_a_restart_carries_on() {
        let dir = std::env::temp_dir().join(format!("arcnode-seed-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let c = [9u8; 32];
        let (steps, most) = (3_000u64, 8usize);
        // abgebrochen nach dem ersten Stueck
        let calls = std::cell::Cell::new(0);
        let stop = || {
            calls.set(calls.get() + 1);
            calls.get() > 1
        };
        assert!(prove_in_pieces(&dir, &c, steps, most, 1_000, &stop).is_none());
        // weiter ab dem gespeicherten Stueck
        let p = prove_in_pieces(&dir, &c, steps, most, 1_000, &|| false).expect("proof");
        assert!(ChiaVdf.verify_pot(&c, steps, &p, most));
        let one = ChiaVdf.prove(&c, steps).unwrap();
        assert_eq!(p.output, one.output, "cut runs end where one run ends");
        assert!(!ChiaVdf.verify_pot(&c, steps + 1, &p, most));
        // fertig gespeichert: wird so genommen, ohne neu zu rechnen
        let again = prove_in_pieces(&dir, &c, steps, most, 1_000, &|| false).unwrap();
        assert_eq!(again, p);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_switch_is_on_unless_said_off() {
        let dir = std::env::temp_dir().join(format!("arcnode-seed-switch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        init(&dir);
        if DIR.get() == Some(&dir) {
            assert!(enabled());
            set_enabled(false).unwrap();
            assert!(!enabled());
            set_enabled(true).unwrap();
            assert!(enabled());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Mit echten Bloecken (ARCNODE_TEST_DATA = Kopie eines Datenordners mit blocks.log; nur von Hand:
/// `cargo test -- --ignored seed_of_the_real_chain`): die Seed-Aufgabe jeder Epoche aus unserer Kette, und der
/// Seed-Beweis im ersten Block jeder Epoche haelt dafuer (voll geprueft, Chias VDF); ein veraenderter nicht.
#[cfg(test)]
mod real {
    use super::*;
    use arcade_arc::chain::Chain;

    #[test]
    #[ignore]
    fn seed_of_the_real_chain() {
        let Ok(dir) = std::env::var("ARCNODE_TEST_DATA") else { return };
        let d = def();
        let (_store, blocks) = crate::store::Store::open(Path::new(&dir), &d.zero).unwrap();
        let mut chain = Chain::new(d.net, &d.genesis, Clock, crate::settings::registry().unwrap(), &d.checkpoints);
        {
            let _t = crate::settings::Trust::hold();
            arcade_arc::log::replay(&mut chain, blocks);
        }
        let top = chain.tip().height;
        let mut checked = 0;
        for e in (13_000..=top).step_by(params::EPOCH_BLOCKS as usize) {
            let (Some(before), Some(id)) = (chain.id_at(e - 1), chain.id_at(e)) else { continue };
            let task = chain.draw_seed_task(&before).expect("block e-1 wants the seed");
            let proof = chain.block(&id).unwrap().header.draw_seed.clone().expect("the epoch's first block carries it");
            assert!(holds(task, e, &proof), "seed proof of block {e} holds for our task ({} steps)", task.1);
            let mut bad = proof.clone();
            bad.output[5] ^= 1;
            assert!(!holds(task, e, &bad), "a changed one doesn't");
            eprintln!("block {e}: seed task {} steps, proof holds", task.1);
            checked += 1;
        }
        assert!(checked >= 2);
        if let Some(t) = chain.draw_seed_task(&chain.tip().id) {
            eprintln!("tip {top}: wants the seed for block {}: {} steps, challenge {}", params::epoch_start(top) + params::EPOCH_BLOCKS, t.1, hex::encode(t.0));
        }
    }
}
