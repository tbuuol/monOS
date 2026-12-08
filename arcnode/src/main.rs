//! arcnode: der eigene ARCADE-Knoten von ArcadeOS (Plan /state/log/arcade-knoten-plan-2026-12-08.md, Stufe 1).
//!
//! Ein eigenstaendiges Programm (nicht in chaind, eigene Nutzer-ID): folgt ARCADE Testnet (arctest) ueber das Mesh wie
//! ein arcade-v1-Knoten, prueft jeden Block voll nach den Regeln aus arcade-arc (dieselben wie v1), speichert Bloecke
//! und Blobs auf der NVMe, fuehrt Index und Mempool, gibt Transaktionen weiter, beantwortet die Fragen anderer Arcades
//! und warnt vor angekuendigten, unbekannten Regel-Versionen. Schreibt keine Bloecke (Stufe 2).
//!
//! Umgebung:
//!   ARCNODE_DIR     Daten (Standard /state/arcnode/data)
//!   ARCNODE_RPC     voller lokaler Port (Standard 127.0.0.1:47710)
//!   ARCNODE_SHARE   Share-Port, nur Lesen + Weitergeben (Standard 127.0.0.1:47711)
//!   ARCNODE_MESHD   meshd ext.sock (Standard /run/meshd/ext.sock)
//!   ARCNODE_NICE    Prioritaet aller Faeden ausser dem Seed-Helfer (Standard 10; der Seed-Helfer behaelt die des
//!                   Startskripts, nice 5; Plan arcnode-seed-helfer E1)
//! Log auf stderr (das Startskript leitet es nach /state/arcnode/arcnode.log).

mod blobs;
mod index;
mod mesh;
mod node;
mod rpc;
mod seed;
mod settings;
mod store;

fn env(k: &str, d: &str) -> String {
    std::env::var(k).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| d.to_string())
}

/// Nur Adressen auf dem eigenen Geraet
fn local_only(addr: &str) -> String {
    if addr.starts_with("127.0.0.1:") || addr.starts_with("[::1]:") {
        addr.to_string()
    } else {
        eprintln!("arcnode: {addr} isn't local: only 127.0.0.1 is served");
        std::process::exit(2);
    }
}

/// Diesen Faden auf nice `to` (nur senken, nie heben; Faeden, die er danach startet, erben es)
fn lower_rest(to: i32) {
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        *libc::__errno_location() = 0;
        let now = libc::getpriority(libc::PRIO_PROCESS, tid);
        if now < to && libc::setpriority(libc::PRIO_PROCESS, tid, to) != 0 {
            eprintln!("arcnode: couldn't set nice {to} for the node's threads");
        }
    }
}

fn main() {
    let dir = env("ARCNODE_DIR", "/state/arcnode/data");
    let rpc = local_only(&env("ARCNODE_RPC", "127.0.0.1:47710"));
    let share = local_only(&env("ARCNODE_SHARE", "127.0.0.1:47711"));
    let sock = env("ARCNODE_MESHD", "/run/meshd/ext.sock");
    // Der Seed-Helfer zuerst: er behaelt die Prioritaet des Startskripts; danach dieser Faden (und damit jeder, den er
    // startet) auf ARCNODE_NICE. Ohne Recht dazu kann ein Faden seine Prioritaet nur senken, nicht heben.
    seed::init(std::path::Path::new(&dir));
    std::thread::Builder::new().name("seed".into()).spawn(seed::run).expect("seed thread");
    lower_rest(env("ARCNODE_NICE", "10").parse().unwrap_or(10));
    let d = settings::def();
    eprintln!("arcnode {} starting: {} block 0 {}, rules known up to {}, data {dir}", env!("CARGO_PKG_VERSION"), settings::NET, d.zero_hex, arcade_arc::params::RULES_KNOWN);
    if let Err(e) = node::start(std::path::Path::new(&dir)) {
        eprintln!("arcnode: {e}");
        std::process::exit(1);
    }
    std::thread::spawn(move || rpc::serve(share, true));
    std::thread::spawn(move || mesh::run(sock));
    rpc::serve(rpc, false);
}
