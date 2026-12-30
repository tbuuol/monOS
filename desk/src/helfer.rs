//! Der Helfer: laeuft als root, sammelt was die Anzeige zeigt und schaltet, aber NUR was hier in der festen Liste
//! steht. Von der Anzeige kommt nie ein Befehl oder Pfad, nur ein Schluessel, der hier nachgeschlagen wird. Die PIN prueft
//! er selbst. `Welt` ist der Ordner, unter dem alle Pfade liegen ("/" im Betrieb, in Tests ein Probe-Ordner).

use crate::gitter::Stufe;
use crate::pin::{schreibe, Pin};
use crate::sprache::{self, komma, t, tausender};
use crate::tf;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub struct Welt {
    pub wurzel: PathBuf,
}

impl Welt {
    pub fn p(&self, pfad: &str) -> PathBuf {
        self.wurzel.join(pfad.trim_start_matches('/'))
    }
    fn echt(&self) -> bool {
        self.wurzel == Path::new("/")
    }
    fn lies(&self, pfad: &str) -> String {
        std::fs::read_to_string(self.p(pfad)).unwrap_or_default()
    }

    /// Namen aller laufenden Programme (in der Probe: die Dateien in laeuft/)
    fn programme(&self) -> HashSet<String> {
        if !self.echt() {
            return std::fs::read_dir(self.p("laeuft")).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        }
        std::fs::read_dir("/proc")
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_str().is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit())))
            .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
            .map(|c| c.trim_end().to_string())
            .collect()
    }
    fn laeuft(&self, name: &str) -> bool {
        self.programme().contains(name)
    }

    /// Ein Systemprogramm mit festen Argumenten in sauberer Umgebung; gibt (gut, Ausgabe) zurueck
    fn ruf(&self, prog: &str, args: &[&str]) -> (bool, String) {
        let mut c = Command::new(self.p(prog));
        c.args(args).env_clear().envs([("USER", "root"), ("HOME", "/"), ("SHELL", "/bin/sh"), ("TERM", "vt102"), ("PATH", "/sbin:/usr/sbin:/bin:/usr/bin")]);
        c.current_dir("/").stdin(Stdio::null()).stderr(Stdio::null());
        if !self.echt() {
            c.env("WELT", &self.wurzel);
        }
        // eigene Sitzung: ein Dienst, der hier gestartet wird, haengt nicht am Desktop
        unsafe {
            c.pre_exec(|| {
                libc::setsid();
                Ok(())
            })
        };
        // Ausgabe in eine Datei statt in eine Roehre: ein Dienst, der sie erbt, haelt uns so nicht auf
        static NR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let aus = self.p(&format!("/run/desk-ausgabe.{}", NR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)));
        let Ok(f) = std::fs::File::create(&aus) else { return (false, "kein Platz unter /run".into()) };
        let gut = c.stdout(f).status().is_ok_and(|s| s.success());
        let t: Vec<u8> = std::fs::File::open(&aus).map(|f| f.take(65536)).and_then(|mut f| { let mut v = vec![]; f.read_to_end(&mut v).map(|_| v) }).unwrap_or_default();
        let _ = std::fs::remove_file(&aus);
        (gut, String::from_utf8_lossy(&t).into_owned())
    }

    /// Eine Zeile ins Audit-Log, wie audit() in common.sh
    fn audit(&self, was: &str) {
        use std::os::unix::fs::OpenOptionsExt;
        let up = self.lies("/proc/uptime");
        let z = json!({"t": zeit_iso(jetzt()), "uptime": up.split('.').next().and_then(|x| x.parse::<u64>().ok()).unwrap_or(0), "slot": self.slot(), "who": "desk", "action": "desk", "detail": was});
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).create(true).mode(0o640).open(self.p("/state/log/audit.log")) {
            let _ = writeln!(f, "{z}");
        }
    }

    fn slot(&self) -> String {
        self.lies("/proc/cmdline").split_whitespace().find_map(|w| w.strip_prefix("monos.slot=").map(String::from)).unwrap_or_default()
    }
}

pub fn jetzt() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// (Jahr, Monat, Tag, Stunde, Minute, Sekunde) in UTC
pub fn datum(t: u64) -> (i64, u32, u32, u32, u32, u32) {
    let z = (t / 86400) as i64 + 719468;
    let era = z / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let s = (t % 86400) as u32;
    (yoe + era * 400 + (m <= 2) as i64, m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32, s / 3600, s / 60 % 60, s % 60)
}

fn zeit_iso(t: u64) -> String {
    let (j, m, d, h, mi, s) = datum(t);
    format!("{j:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

/// Was als Dienst geschaltet werden darf
struct Dienst {
    key: &'static str,
    name: &'static str,
    /// (init-Skript, Ordner unter /state mit der Datei `disabled`, Programm)
    teile: &'static [(&'static str, &'static str, &'static str)],
    warn: &'static str,
    /// nur Anzeige
    fest: bool,
}

const DIENSTE: &[Dienst] = &[
    Dienst { key: "web", name: "Webseite", teile: &[("S71web", "web", "caddy")], warn: "Die Arcade-Seite, das Spiel im Browser und die Admin-Seite sind dann nicht erreichbar.", fest: false },
    Dienst { key: "admin", name: "Admin", teile: &[("S67admin", "arcade", "monos-admin")], warn: "Wallet, Nachrichten und Faucet gehen dann nicht. Laufende Tausche bewacht dann niemand.", fest: false },
    Dienst { key: "mesh", name: "Mesh", teile: &[("S60meshd", "mesh", "meshd")], warn: "Andere Arcades sehen diese Box dann nicht, geliehene Ketten fehlen.", fest: false },
    Dienst { key: "arcnode", name: "ARCADE-Knoten", teile: &[("S62arcnode", "arcnode", "arcnode")], warn: "Namen und Coins auf ARCADE gehen dann nicht.", fest: false },
    Dienst { key: "ledger", name: "Ledger", teile: &[("S65arcledger", "arcledger", "arcledger")], warn: "Namen, Apps und Tausch auf ARCADE gehen dann nicht.", fest: false },
    Dienst { key: "faucet", name: "Faucet", teile: &[("S66kotfaucet", "kotfaucet", "kotfaucet")], warn: "", fest: false },
    Dienst {
        key: "explorer",
        name: "Explorer",
        teile: &[("S66omniexplorer", "omniexplorer", "omniexplorer"), ("S66ordexplorer", "ordexplorer", "ordexplorer"), ("S66mbexplorer", "mbexplorer", "mbexplorer")],
        warn: "",
        fest: false,
    },
    Dienst { key: "lentd", name: "Geliehene Ketten", teile: &[("S66lentd", "lentd", "lentd")], warn: "Pepecoin, Dogecoin und DigiByte gehen dann nicht.", fest: false },
    Dienst { key: "lwq", name: "LiteWorldsQuest", teile: &[("S68lwq", "lwq", "lwq-house")], warn: "Wer gerade spielt, fliegt raus.", fest: false },
    Dienst { key: "chaind", name: "Ketten-Programm", teile: &[("S64chaind", "chaind-ng", "chaind")], warn: "", fest: true },
    Dienst { key: "kotsign", name: "Kotia-Signierer", teile: &[("S63kotsign", "kotsign", "kotsign")], warn: "", fest: true },
];

const KETTEN: &str = "/state/chaind-ng/chains.list";
const MARKE: &str = "#desk-aus# ";
const MINER_AN: &str = "/state/arcade/miner.on";
const BOOT_ID: &str = "/proc/sys/kernel/random/boot_id";

fn kettenname(key: &str) -> &str {
    match key {
        "kotia" => "Kotia",
        "ltcmain" => "Litecoin",
        "btcmain" => "Bitcoin",
        "ltctest" => "Litecoin Testnet",
        "btctest" => "Bitcoin Testnet",
        "peptest" => "Pepecoin Testnet",
        "pepmain" => "Pepecoin",
        k => ANDERE.iter().find(|a| a.0 == k).map_or(k, |a| a.2),
    }
}

/// (Name, an) je Kette aus chains.list; aus sind nur die Zeilen, die der Desktop selbst ausgeschaltet hat
fn ketten(text: &str) -> Vec<(String, bool)> {
    let mut aus: Vec<(String, bool)> = vec![];
    for z in text.lines() {
        let (rest, an) = match z.strip_prefix(MARKE) {
            Some(r) => (r, false),
            None => (z, true),
        };
        let rest = rest.split('#').next().unwrap_or("");
        if let Some((n, _)) = rest.split_once('=') {
            let n = n.trim().to_string();
            if !n.is_empty() && !aus.iter().any(|(x, _)| *x == n) {
                aus.push((n, an));
            }
        }
    }
    aus
}

/// chains.list mit dieser Kette an oder aus; alles andere bleibt Zeichen fuer Zeichen
fn kette_schalten(text: &str, key: &str, an: bool) -> Option<String> {
    let mut getan = false;
    let mut aus = String::new();
    for z in text.split_inclusive('\n') {
        let (rest, war_an) = match z.strip_prefix(MARKE) {
            Some(r) => (r, false),
            None => (z, true),
        };
        let name = rest.split('#').next().unwrap_or("").split_once('=').map(|(n, _)| n.trim());
        if name == Some(key) && !getan && war_an != an {
            getan = true;
            if !an {
                aus.push_str(MARKE);
            }
            aus.push_str(rest);
        } else {
            aus.push_str(z);
        }
    }
    getan.then_some(aus)
}

/// Ketten ausserhalb von chains.list: Schluessel (das @ kommt in chains.list nie vor), Netz im Mesh, Name. ARCADE hat hier
/// einen eigenen Knoten (arcnode), die anderen gibt es nur geliehen (borrow.rs WANTED).
const ANDERE: [(&str, &str, &str); 4] = [("@arctest", "arctest", "ARCADE"), ("@main", "main", "Pepecoin"), ("@doge", "doge", "Dogecoin"), ("@dgb", "dgb", "DigiByte")];
const LEIHEN: &str = "/state/arcade/borrow.json";
/// Die Bitte an monos-admin (share.rs desk_loop), er schaltet das Leihen
const BITTE: &str = "/run/monos/desk-borrow";
const ARCNODE: &str = "127.0.0.1:47710";

/// Welche dieser Ketten es auf dieser Box gibt
fn andere(w: &Welt) -> Vec<(&'static str, &'static str, &'static str)> {
    let admin = w.p("/etc/init.d/S67admin").exists() && w.p("/state/arcade").is_dir();
    ANDERE.into_iter().filter(|(_, n, _)| admin || *n == "arctest" && arcnode_da(w)).collect()
}

fn arcnode_da(w: &Welt) -> bool {
    w.p("/etc/init.d/S62arcnode").exists() && w.p("/state/arcnode/start").exists()
}

fn geliehen(w: &Welt, netz: &str) -> bool {
    serde_json::from_str::<Value>(&w.lies(LEIHEN)).is_ok_and(|v| v[netz] == true)
}

/// Was bei einer Kette geht, in der Reihenfolge der Auswahl
fn wahl(w: &Welt, key: &str) -> Vec<&'static str> {
    match key {
        "@arctest" if arcnode_da(w) => vec!["aus", "lokal", "geliehen"],
        k if k.starts_with('@') => vec!["aus", "geliehen"],
        _ => vec!["aus", "lokal"],
    }
}

/// Was fuer eine Kette ausserhalb von chains.list eingestellt ist
fn eingestellt(w: &Welt, netz: &str) -> &'static str {
    if netz == "arctest" && arcnode_da(w) && !w.p("/state/arcnode/disabled").exists() {
        "lokal"
    } else if geliehen(w, netz) {
        "geliehen"
    } else {
        "aus"
    }
}

/// Worauf man vor dem Umstellen achten muss
fn warnung(key: &str, nach: &str) -> String {
    let mut z = vec![];
    match (key, nach) {
        ("kotia", "aus") => z.push(t("Das Staking steht dann, und Namen und Nachrichten auf Kotia gehen nicht.")),
        ("@arctest", "aus") => z.push(t("Namen und Coins auf ARCADE gehen dann nicht.")),
        ("@arctest", "geliehen") => z.push(t("Coins gehen weiter. Namen, Token, Nachrichten und Tausch auf ARCADE bleiben stehen, bis der eigene Knoten wieder läuft.")),
        _ => {}
    }
    if nach == "aus" {
        z.push(t("Das Wallet für diese Kette geht dann nicht. Laufende Tausche mit ihr bewacht niemand."));
    }
    z.join(" ")
}

/// Eine kurze Anfrage an einen Dienst dieser Box, die Antwort als JSON
fn frage(addr: &str, kopf: &str, inhalt: &str) -> Option<Value> {
    let a: SocketAddr = addr.parse().ok()?;
    if !a.ip().is_loopback() {
        return None;
    }
    let mut s = TcpStream::connect_timeout(&a, Duration::from_millis(800)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    s.set_write_timeout(Some(Duration::from_secs(3))).ok()?;
    write!(s, "{kopf} HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{inhalt}", inhalt.len()).ok()?;
    let mut t = vec![];
    let _ = s.take(262144).read_to_end(&mut t);
    let t = String::from_utf8_lossy(&t);
    serde_json::from_str(t.split_once("\r\n\r\n")?.1.trim()).ok()
}

/// getblockchaininfo ueber den Lese-Port; nur auf dieser Box
fn knoten(addr: &str) -> Option<Value> {
    let v = frage(addr, "POST /", r#"{"method":"getblockchaininfo","params":[],"id":1}"#)?;
    v["result"].is_object().then(|| v["result"].clone())
}

/// Eine geliehene Kette: der Stand von lentd (Hoehe, Prozent), bei ARCADE der des Admins (Koepfe)
fn leihtext(r: Option<&Value>, netz: &str, dienst: bool) -> (String, bool) {
    let r = match r {
        Some(r) if r.is_object() => r,
        _ if dienst => return (t("geliehen · startet …").into(), false),
        _ => return (t("geliehen, aber der Dienst dafür steht").into(), false),
    };
    if netz == "arctest" {
        return match r["headers"].as_u64() {
            Some(h) if r["error"].is_null() => (tf!("geliehen · {0}", tausender(h)), true),
            _ => (t("geliehen · wartet auf andere Arcades").into(), false),
        };
    }
    let (h, ziel) = (r["height"].as_u64().unwrap_or(0), r["top"].as_u64().unwrap_or(0));
    if ziel > h + 30 {
        return (tf!("geliehen · holt Blöcke · {0} % · {1}", komma((h as f64 / ziel as f64 * 1000.0).floor() / 10.0), tausender(h)), false);
    }
    // ein paar Bloecke zurueck und kurz uneinig ist der Alltag; ohne Hoehe oder ohne Teiler nicht
    if h == 0 || r["state"] == "off" || r["state"] == "waiting" && r["sharers"].as_u64() == Some(0) {
        return (t("geliehen · wartet auf andere Arcades").into(), false);
    }
    (tf!("geliehen · {0}", tausender(h)), true)
}

fn kettentext(r: Option<&Value>) -> (String, bool) {
    let Some(r) = r else { return (t("lokal · startet …").into(), false) };
    let c = &r["chaind"];
    let h = r["blocks"].as_u64().unwrap_or(0);
    let ziel = [&r["headers"], &c["headers"], &c["network_height"]].iter().filter_map(|x| x.as_u64()).max().unwrap_or(h);
    if ziel > h + 3 {
        return (tf!("lokal · holt Blöcke · {0} % · {1}", komma((h as f64 / ziel as f64 * 1000.0).floor() / 10.0), tausender(h)), false);
    }
    (tf!("lokal · {0}", tausender(h)), true)
}

/// Das Ende eines Protokolls, hoechstens 400 Zeilen, ohne Steuerzeichen
fn ende(p: &Path, nur: impl Fn(&str) -> bool) -> Vec<String> {
    let mut t = vec![];
    if let Ok(mut f) = std::fs::File::open(p) {
        let n = f.metadata().map_or(0, |m| m.len());
        let _ = f.seek(SeekFrom::Start(n.saturating_sub(400_000)));
        let _ = f.take(400_000).read_to_end(&mut t);
        if n > 400_000 {
            let ab = t.iter().position(|c| *c == b'\n').map_or(0, |i| i + 1);
            t.drain(..ab);
        }
    }
    let t = String::from_utf8_lossy(&t);
    let mut z: Vec<String> = t.lines().rev().filter(|z| nur(z)).take(400).map(|z| z.chars().map(|c| if c.is_control() { ' ' } else { c }).take(600).collect()).collect();
    z.reverse();
    z
}

/// Mesh schreibt JSON je Zeile: Uhrzeit und Ereignis nach vorn
fn mesh_zeile(z: String) -> String {
    let Ok(Value::Object(mut m)) = serde_json::from_str::<Value>(&z) else { return z };
    let t = m.remove("t").and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
    let ev = m.remove("ev").and_then(|t| t.as_str().map(String::from)).unwrap_or_default();
    m.remove("lvl");
    let rest: Vec<String> = m.iter().map(|(k, v)| format!("{k}={}", v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect();
    format!("{} {ev} {}", t.get(11..19).unwrap_or(&t), rest.join(" "))
}

fn protokoll(w: &Welt, was: &str) -> Option<Vec<String>> {
    let admin = |z: &str| z.contains(" admin: ");
    Some(match was {
        "ketten" => ende(&w.p("/state/chaind-ng/chaind.log"), |_| true),
        "admin" => ende(&w.p("/tmp/messages"), admin),
        "mesh" => ende(&w.p("/state/mesh/debug.log"), |_| true).into_iter().map(mesh_zeile).collect(),
        "system" => ende(&w.p("/tmp/messages"), |z| !admin(z)),
        _ => return None,
    })
}

/// Was der Sammler und der Arbeiter der Anzeige sagen wollen
#[derive(Default)]
struct Tafel {
    ketten: HashMap<String, Value>,
    slots: Value,
    ssh: String,
    netz: Vec<Value>,
    netz_kurz: String,
    wlan_da: bool,
    wlan_pending: bool,
    /// die Sprache hat gewechselt: der Sammler sieht gleich wieder nach
    frisch: bool,
    /// Schluessel ("dienst:web", "kette:kotia") -> was gerade geschieht
    arbeit: HashMap<String, String>,
    system: Option<String>,
    meldung: String,
    meldung_nr: u64,
}

type Geteilt = Arc<Mutex<Tafel>>;

fn melde(g: &Geteilt, t: String) {
    let mut g = g.lock().unwrap();
    g.meldung = t;
    g.meldung_nr += 1;
}

fn netz(w: &Welt, ssh: &str) -> (Vec<Value>, String, bool) {
    let z = |n: &str, t: String, ok: bool| json!({"name": n, "text": t, "ok": ok});
    let (mut aus, mut ip, mut wlan_da) = (vec![], String::new(), false);
    let adressen = if w.echt() { w.ruf("/sbin/ip", &["-o", "addr", "show", "scope", "global"]).1 } else { w.lies("/probe/ip") };
    let mut karten: Vec<_> = std::fs::read_dir(w.p("/sys/class/net")).into_iter().flatten().flatten().filter(|e| e.path().join("device").exists()).map(|e| (e.path(), e.file_name().to_string_lossy().into_owned())).collect();
    karten.sort();
    for (p, n) in karten {
        let wlan = p.join("phy80211").exists();
        wlan_da |= wlan;
        let an = std::fs::read_to_string(p.join("carrier")).is_ok_and(|c| c.trim() == "1");
        let mut text = if an { t("verbunden") } else { t("nicht verbunden") }.to_string();
        if wlan && an {
            let st = w.ruf("/usr/sbin/wpa_cli", &["-p", "/run/wpa_supplicant", "-i", &n, "status"]).1;
            if let Some(s) = st.lines().find_map(|l| l.strip_prefix("ssid=")) {
                text = tf!("verbunden mit {0}", s);
            }
        } else if an {
            if let Some(s) = std::fs::read_to_string(p.join("speed")).ok().and_then(|s| s.trim().parse::<i64>().ok()).filter(|s| *s > 0) {
                text = tf!("verbunden · {0}", format!("{s} Mbit/s"));
            }
        }
        aus.push(z(&if wlan { tf!("WLAN {0}", n) } else { tf!("Kabel {0}", n) }, text, an));
        for l in adressen.lines() {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() > 3 && f[1] == n {
                let a = f[3].split('/').next().unwrap_or("");
                if f[2] == "inet" && ip.is_empty() {
                    ip = a.into();
                }
                aus.push(z(if f[2] == "inet" { t("Adresse") } else { t("Adresse IPv6") }, a.into(), true));
            }
        }
    }
    let r = if w.echt() { w.ruf("/sbin/ip", &["-4", "route", "show", "default"]).1 } else { w.lies("/probe/route") };
    let router = r.split_whitespace().nth(2).unwrap_or("");
    aus.push(z(t("Router"), if router.is_empty() { t("keiner").into() } else { router.into() }, !router.is_empty()));
    if !ip.is_empty() {
        aus.push(z(t("Monitor im Browser"), format!("http://{ip}/"), true));
        aus.push(z("SSH", format!("ssh root@{ip}"), true));
    }
    if !ssh.is_empty() {
        aus.push(z(t("SSH-Fingerabdruck"), ssh.into(), true));
    }
    let kurz = if ip.is_empty() { t("nicht verbunden").into() } else { tf!("verbunden · {0}", ip) };
    (aus, kurz, wlan_da)
}

fn sammler(w: Welt, g: Geteilt) {
    let mut n = 0u64;
    let mut frisch = false;
    loop {
        // Knoten: chaind schreibt selbst nicht, wo er zu lesen ist; monos-admin fuehrt die Liste (Name, Modul, Adresse)
        let liste = w.lies("/run/monos/chaind-share");
        let (mut k, mut leih) = (HashMap::new(), None);
        for l in liste.lines() {
            let f: Vec<&str> = l.split('\t').collect();
            if let (Some(name), Some(addr)) = (f.first(), f.get(2)) {
                if let Some(r) = knoten(addr) {
                    k.insert(name.to_string(), r);
                }
            }
        }
        for (key, netz, _) in andere(&w) {
            let r = match (eingestellt(&w, netz), netz) {
                ("lokal", _) => knoten(ARCNODE),
                ("geliehen", "arctest") => frage("127.0.0.1:8090", "GET /admin/api/status", "").map(|v| v["arcade"].clone()),
                ("geliehen", _) => {
                    leih = leih.or_else(|| frage("127.0.0.1:47730", "GET /status", ""));
                    leih.as_ref().map(|v| v[netz].clone())
                }
                _ => None,
            };
            if let Some(r) = r {
                k.insert(key.to_string(), r);
            }
        }
        g.lock().unwrap().ketten = k;
        if n % 3 == 0 || frisch {
            let ssh = g.lock().unwrap().ssh.clone();
            let (a, b, c) = netz(&w, &ssh);
            let mut t = g.lock().unwrap();
            (t.netz, t.netz_kurz, t.wlan_da) = (a, b, c);
        }
        if n % 12 == 0 && g.lock().unwrap().ssh.is_empty() {
            let t = w.ruf("/usr/bin/dropbearkey", &["-y", "-f", "/etc/dropbear/dropbear_ed25519_host_key"]).1;
            if let Some(f) = t.lines().find_map(|l| l.strip_prefix("Fingerprint: ")) {
                g.lock().unwrap().ssh = f.trim().into();
            }
        }
        // die Slots stehen auf der Startpartition: selten nachsehen
        if n % 120 == 0 {
            if let Ok(v) = serde_json::from_str::<Value>(w.ruf("/usr/sbin/monos-update", &["status"]).1.trim()) {
                g.lock().unwrap().slots = v;
            }
        }
        n += 1;
        let bis = Instant::now() + Duration::from_secs(5);
        frisch = false;
        while !frisch && Instant::now() < bis {
            std::thread::sleep(Duration::from_millis(100));
            frisch = std::mem::take(&mut g.lock().unwrap().frisch);
        }
    }
}

fn platz(p: &Path) -> Option<(f64, u64)> {
    let c = std::ffi::CString::new(p.to_str()?).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 || s.f_blocks == 0 {
        return None;
    }
    let (alle, frei, da) = (s.f_blocks as f64, s.f_bfree as f64, s.f_bavail as f64);
    Some(((alle - frei) / (alle - frei + da).max(1.0) * 100.0, (da * s.f_frsize as f64 / 1e9) as u64))
}

fn stand(w: &Welt, g: &Geteilt, pin: bool) -> Value {
    let g = g.lock().unwrap();
    let up: u64 = w.lies("/proc/uptime").split('.').next().and_then(|x| x.parse().ok()).unwrap_or(0);
    let mut knoten_da = false;
    let da_sind = w.programme();
    let kt: Vec<Value> = ketten(&w.lies(KETTEN))
        .into_iter()
        .map(|(k, soll)| {
            let r = g.ketten.get(&k);
            knoten_da |= k == "kotia" && soll && r.is_some();
            let (text, ok) = if soll { kettentext(r) } else { (t("aus").into(), false) };
            (k, if soll { "lokal" } else { "aus" }, text, ok)
        })
        .chain(andere(w).into_iter().map(|(k, netz, _)| {
            let (ist, r) = (eingestellt(w, netz), g.ketten.get(k));
            let (text, ok) = match ist {
                "lokal" => kettentext(r),
                "geliehen" => leihtext(r, netz, da_sind.contains(if netz == "arctest" { "monos-admin" } else { "lentd" })),
                _ => (t("aus").into(), false),
            };
            (k.to_string(), ist, text, ok)
        }))
        .map(|(k, ist, mut text, mut ok)| {
            let arbeit = g.arbeit.get(&format!("kette:{k}"));
            if let Some(a) = arbeit {
                (text, ok) = (a.clone(), false);
            }
            let wahl: Vec<Value> = wahl(w, &k).iter().map(|x| json!({"nach": x, "warn": warnung(&k, x)})).collect();
            json!({"key": k, "name": kettenname(&k), "ist": ist, "wahl": wahl, "soll": ist != "aus", "ok": ok, "text": text, "arbeitet": arbeit.is_some()})
        })
        .collect();
    let mut dn: Vec<Value> = vec![];
    for d in DIENSTE {
        let da: Vec<_> = d.teile.iter().filter(|(skript, ordner, _)| w.p(&format!("/etc/init.d/{skript}")).exists() && w.p(&format!("/state/{ordner}")).is_dir()).collect();
        if da.is_empty() {
            continue;
        }
        let an = da.iter().filter(|(_, _, prog)| da_sind.contains(*prog)).count();
        let soll = da.iter().any(|(_, o, _)| !w.p(&format!("/state/{o}/disabled")).exists());
        let arbeit = g.arbeit.get(&format!("dienst:{}", d.key));
        let (text, ok) = match arbeit {
            Some(a) => (a.clone(), false),
            None if an == da.len() => (if d.fest { t("läuft · nur Anzeige") } else { t("läuft") }.into(), true),
            None if an > 0 => (tf!("{0} von {1} laufen", an, da.len()), false),
            None if soll => (t("steht, sollte laufen").into(), false),
            // ist ARCADE geliehen, soll der eigene Knoten aus sein
            None => (t("aus").into(), d.key == "arcnode" && geliehen(w, "arctest")),
        };
        dn.push(json!({"key": d.key, "name": t(d.name), "an": an > 0, "soll": soll, "ok": ok, "text": text, "fest": d.fest, "warn_aus": if d.warn.is_empty() { "" } else { t(d.warn) }, "arbeitet": arbeit.is_some()}));
    }
    if w.p("/etc/init.d/S69mergemine").exists() && w.p("/state/arcade").is_dir() {
        let boot = w.lies(BOOT_ID);
        let an = !boot.trim().is_empty() && w.lies(MINER_AN).trim() == boot.trim();
        let m: Value = serde_json::from_str(&w.lies("/state/web/monitor/miner.json")).unwrap_or(Value::Null);
        let frisch = m["t"].as_u64().is_some_and(|x| x + 30 >= jetzt());
        let laeuft = frisch && m["running"] == true;
        let text = match (an, laeuft) {
            (true, true) => t("läuft"),
            (true, false) if frisch => t("startet …"),
            (true, false) => t("an, aber der Wächter antwortet nicht"),
            (false, true) => t("hält an …"),
            (false, false) => t("aus"),
        };
        // aus ist beim Miner der Normalfall, kein Fehler
        dn.push(json!({"key": "miner", "name": t("Miner"), "an": an, "soll": an, "ok": an == laeuft, "text": text, "warn_an": t("Er läuft bis zum Ausschalten oder bis zum nächsten Neustart.")}));
    }
    let stake = w.p("/state/kotsign/keys").exists().then(|| {
        let aus = w.p("/state/ssd/chaind/kotia/stake-off").exists();
        if aus { "aus" } else if knoten_da && da_sind.contains("kotsign") { "an" } else { "steht" }
    });
    let mut platten = vec![];
    for (name, p) in [(t("Speicher").to_string(), w.p("/state"))].into_iter().chain({
        let mut v: Vec<_> = std::fs::read_dir(w.p("/media")).into_iter().flatten().flatten().map(|e| (tf!("Platte {0}", e.file_name().to_string_lossy()), e.path())).collect();
        v.sort();
        v
    }) {
        if let Some((voll, frei)) = platz(&p) {
            platten.push(json!({"name": name, "text": tf!("{0} % belegt · {1} GB frei", format!("{voll:.0}"), tausender(frei)), "ok": voll < 90.0}));
        }
    }
    let mem = w.lies("/proc/meminfo");
    let kb = |k: &str| mem.lines().find_map(|l| l.strip_prefix(k)).and_then(|l| l.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0) / 1048576.0;
    let (alle, frei) = (kb("MemTotal:"), kb("MemAvailable:"));
    let mesh: Option<u64> = da_sind.contains("meshd").then(|| serde_json::from_str::<Value>(&w.lies("/run/meshd.json")).ok().and_then(|v| v["links"].as_array().map(|a| a.len() as u64)).unwrap_or(0));
    let version = w.lies("/etc/monos-release").lines().find_map(|l| l.strip_prefix("VERSION=").map(String::from)).unwrap_or_default();
    let slot = w.slot();
    let andere = if slot == "A" { "B" } else { "A" };
    let av = g.slots["slots"][andere]["version"].as_str().filter(|v| !v.is_empty());
    let wartet = g.slots["try_slot"].as_str() == Some(andere);
    let einst = einstellungen(w);
    let offen = w.lies("/state/config/.pending").trim().parse::<u64>().ok().filter(|_| g.wlan_pending).map(|e| e.saturating_sub(up));
    let seit = match up {
        0..=7199 => tf!("{0} Minuten", up / 60),
        7200..=172_799 => tf!("{0} Stunden", up / 3600),
        _ => tf!("{0} Tagen", up / 86400),
    };
    json!({
        "op": "stand", "host": w.lies("/proc/sys/kernel/hostname").trim(), "version": version, "slot": slot,
        "alt": if wartet { None } else { av }, "wartet": if wartet { av } else { None },
        "netz": g.netz, "netz_kurz": g.netz_kurz, "wlan_da": g.wlan_da, "wlan_offen": offen, "mesh": mesh, "ketten": kt, "dienste": dn, "stake": stake,
        "platten": platten, "ram": tf!("{0} von {1} GB", komma(alle - frei), komma(alle)), "seit": seit,
        "ram_nur": w.p("/run/state.json").exists() && !w.lies("/run/state.json").contains("\"persistent\""), "stick": !w.p("/state/installed.json").exists(),
        "pin": pin, "schrift": einst.schrift, "tastatur": einst.tastatur, "sprache": einst.sprache, "system": g.system, "meldung": g.meldung, "meldung_nr": g.meldung_nr,
    })
}

pub struct Einst {
    pub schrift: String,
    pub tastatur: String,
    pub sprache: String,
}

/// Ab Werk: Englisch, Tastatur wie der Kernel (US)
pub fn einstellungen(w: &Welt) -> Einst {
    let c = w.lies("/state/desk/conf");
    let g = |k: &str| c.lines().find_map(|l| l.strip_prefix(k)).unwrap_or("").trim().to_string();
    Einst { schrift: Stufe::lies(&g("schrift=")).name().into(), tastatur: if g("tastatur=") == "de" { "de" } else { "us" }.into(), sprache: sprache::gueltig(&g("sprache=")).into() }
}

pub fn tastatur(w: &Welt) {
    if w.echt() {
        if let Ok(f) = std::fs::File::open(format!("/usr/share/monos/tasten/{}.bmap", einstellungen(w).tastatur)) {
            let _ = Command::new("/sbin/loadkmap").env_clear().stdin(f).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

/// Ein Auftrag, der dauern kann; der Arbeiter macht einen nach dem anderen
enum Arbeit {
    Dienst(&'static Dienst, bool),
    /// Schluessel, "aus" | "lokal" | "geliehen"
    Kette(String, &'static str),
    Miner(bool),
    Wlan(String, String),
    WlanOk,
    System(&'static str),
}

/// Alle Teile eines Dienstes an oder aus, auch fuer die naechsten Starts; sonst die Worte, was nicht ging
fn dienst_schalten(w: &Welt, d: &Dienst, an: bool) -> Result<(), String> {
    let mut fehler = Ok(());
    for (skript, ordner, prog) in d.teile {
        let (sk, dis) = (format!("/etc/init.d/{skript}"), w.p(&format!("/state/{ordner}/disabled")));
        if !w.p(&sk).exists() || !dis.parent().is_some_and(|p| p.is_dir()) {
            continue;
        }
        let r = if an {
            match std::fs::remove_file(&dis) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                _ => Ok(()),
            }
        } else {
            std::fs::write(&dis, "aus am Bildschirm der Box (monos-desk)\n").map_err(|e| e.to_string())
        };
        if let Err(e) = r {
            fehler = Err(e);
            continue;
        }
        if an != w.laeuft(prog) {
            w.ruf(&sk, &[if an { "start" } else { "stop" }]);
        }
        let bis = Instant::now() + Duration::from_secs(if w.echt() { 20 } else { 2 });
        while w.laeuft(prog) != an && Instant::now() < bis {
            std::thread::sleep(Duration::from_millis(200));
        }
        if w.laeuft(prog) != an {
            fehler = Err(if an { tf!("{0} startet nicht", prog) } else { tf!("{0} hält nicht an", prog) });
        }
    }
    fehler
}

/// Das Leihen eines Netzes schaltet monos-admin (ihm gehoert chains.json): Bitte hinlegen, warten, bis borrow.json es zeigt
fn leihen(w: &Welt, netz: &str, an: bool) -> Result<(), String> {
    if geliehen(w, netz) == an {
        return Ok(());
    }
    if !w.laeuft("monos-admin") {
        return Err(t("Dafür muss der Admin laufen (Bereich Dienste).").into());
    }
    let p = w.p(BITTE);
    schreibe(&p, &json!({netz: an}).to_string(), 0o644).map_err(|e| e.to_string())?;
    let bis = Instant::now() + Duration::from_secs(if w.echt() { 15 } else { 3 });
    while geliehen(w, netz) != an && Instant::now() < bis {
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&p);
    if geliehen(w, netz) == an { Ok(()) } else { Err(t("Der Admin antwortet nicht.").into()) }
}

/// Eine Kette ausserhalb von chains.list umstellen. Zuerst das Leihen: geht das nicht, bleibt alles, wie es war.
fn andere_schalten(w: &Welt, key: &str, nach: &str) -> Result<(), String> {
    let netz = key.trim_start_matches('@');
    if nach != "lokal" {
        leihen(w, netz, nach == "geliehen")?;
    }
    if netz == "arctest" && arcnode_da(w) {
        let d = DIENSTE.iter().find(|d| d.key == "arcnode").ok_or(t("unbekannt"))?;
        dienst_schalten(w, d, nach == "lokal")?;
    }
    if nach == "lokal" {
        leihen(w, netz, false)?;
    }
    Ok(())
}

fn arbeiter(w: Welt, g: Geteilt, rx: mpsc::Receiver<Arbeit>) {
    // fuers Audit-Log, das bleibt deutsch
    let wort = |an: bool| if an { "eingeschaltet" } else { "ausgeschaltet" };
    let ist = |name: &str, an: bool| if an { tf!("{0} ist eingeschaltet.", name) } else { tf!("{0} ist ausgeschaltet.", name) };
    for a in rx {
        match a {
            Arbeit::Dienst(d, an) => {
                let r = dienst_schalten(&w, d, an);
                w.audit(&format!("{} {}", d.key, wort(an)));
                g.lock().unwrap().arbeit.remove(&format!("dienst:{}", d.key));
                melde(&g, match r {
                    Ok(()) => ist(t(d.name), an),
                    Err(f) => format!("{}: {f}", t(d.name)),
                });
            }
            Arbeit::Kette(k, nach) => {
                let r = if k.starts_with('@') {
                    andere_schalten(&w, &k, nach)
                } else {
                    let p = w.p(KETTEN);
                    let alt = w.lies(KETTEN);
                    let r = match kette_schalten(&alt, &k, nach == "lokal") {
                        None => Err(t("war schon so").to_string()),
                        Some(neu) => {
                            let mode = std::fs::metadata(&p).map_or(0o644, |m| std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o777);
                            schreibe(&w.p(&format!("{KETTEN}.desk-bak")), &alt, mode).and_then(|_| schreibe(&p, &neu, mode)).map_err(|e| e.to_string())
                        }
                    };
                    // chaind sieht alle paar Sekunden nach seiner Liste
                    std::thread::sleep(Duration::from_secs(if w.echt() { 4 } else { 0 }));
                    r
                };
                w.audit(&format!("kette {} {nach}{}", k.trim_start_matches('@'), if r.is_err() { " ging nicht" } else { "" }));
                {
                    let mut g = g.lock().unwrap();
                    g.arbeit.remove(&format!("kette:{k}"));
                    g.ketten.remove(&k);
                    g.frisch = true;
                }
                melde(&g, match r {
                    Ok(()) if nach == "lokal" => tf!("{0} läuft jetzt lokal.", kettenname(&k)),
                    Ok(()) if nach == "geliehen" => tf!("{0} ist jetzt geliehen.", kettenname(&k)),
                    Ok(()) => ist(kettenname(&k), false),
                    Err(e) => format!("{}: {e}", kettenname(&k)),
                });
            }
            Arbeit::Miner(an) => {
                // wie miner.rs im Admin: die Datei gilt nur fuer diesen Systemstart. Sie gehoert dem Admin (1001).
                let p = w.p(MINER_AN);
                let r = if an {
                    let b = w.lies(BOOT_ID);
                    if b.trim().is_empty() {
                        Err("boot_id nicht lesbar".to_string())
                    } else {
                        schreibe(&p, &format!("{}\n", b.trim()), 0o644).map_err(|e| e.to_string()).map(|_| {
                            if let Ok(m) = std::fs::metadata(w.p("/state/arcade")) {
                                use std::os::unix::fs::MetadataExt;
                                let _ = std::os::unix::fs::chown(&p, Some(m.uid()), Some(m.gid()));
                            }
                        })
                    }
                } else {
                    match std::fs::remove_file(&p) {
                        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
                        _ => Ok(()),
                    }
                };
                w.audit(&format!("miner {}", wort(an)));
                melde(&g, r.map_or_else(|e| format!("{}: {e}", t("Miner")), |_| ist(t("Miner"), an)));
            }
            Arbeit::Wlan(name, pw) => {
                let (gut, grund) = w.ruf("/usr/sbin/monos-config", &["set", &format!("wifi.ssid={name}"), &format!("wifi.psk={pw}")]);
                w.audit("wlan geaendert");
                g.lock().unwrap().wlan_pending = gut;
                melde(&g, if gut { t("WLAN eingetragen. Geht es, dann bitte „WLAN behalten“ wählen, sonst nimmt die Box es zurück.").into() } else { tf!("WLAN nicht eingetragen. {0}", grund.trim()) });
            }
            Arbeit::WlanOk => {
                let (gut, _) = w.ruf("/usr/sbin/monos-config", &["confirm"]);
                g.lock().unwrap().wlan_pending = false;
                melde(&g, if gut { t("WLAN bleibt.").into() } else { t("Das ging nicht. Bitte noch einmal einrichten.").into() });
            }
            Arbeit::System(was) => {
                w.audit(was);
                if was == "zurueck" && !w.ruf("/usr/sbin/monos-update", &["rollback"]).0 {
                    g.lock().unwrap().system = None;
                    melde(&g, t("Das vorherige OS ließ sich nicht nehmen. Es bleibt alles, wie es ist.").into());
                    continue;
                }
                let (gut, _) = w.ruf("/usr/lib/monos/desk-aus", &[if was == "aus" { "poweroff" } else { "reboot" }]);
                if !gut || !w.echt() {
                    g.lock().unwrap().system = None;
                    melde(&g, t("Das ging nicht. Bitte per SSH nachsehen.").into());
                }
            }
        }
    }
}

struct Helfer {
    w: Welt,
    g: Geteilt,
    pin: Pin,
    tx: mpsc::Sender<Arbeit>,
}

impl Helfer {
    /// Ein Auftrag der Anzeige -> Antwort
    fn auftrag(&mut self, v: &Value) -> Value {
        let mut a = json!({"op": "antwort", "zu": v});
        // die PIN nie zuruecksenden
        if v["op"] == "pin" || v["op"] == "pin_neu" {
            a["zu"] = json!({"op": v["op"]});
        } else if v["was"] == "wlan" {
            a["zu"] = json!({"op": "tu", "was": "wlan"});
        }
        let r = match v["op"].as_str().unwrap_or("") {
            "pin" => self.pin.pruefe(v["pin"].as_str().unwrap_or("")).map(|_| None),
            "einst" => self.einst(v).map(|_| None),
            // ab hier nur mit offener PIN
            "protokoll" | "tu" | "pin_neu" if self.pin.gesperrt() => {
                // ein offenes Protokoll, das sich von selbst nachlaedt, fragt nicht mitten im Lesen
                if v["still"] != true {
                    // das WLAN-Passwort bleibt in der Anzeige: von vorn
                    if v["was"] == "wlan" {
                        a["fehler"] = t("Die PIN ist wieder zu. Bitte noch einmal.").into();
                    } else if v["op"] == "pin_neu" {
                        a["fehler"] = t("Bitte noch einmal von vorn.").into();
                    } else {
                        a["pin"] = true.into();
                    }
                }
                return a;
            }
            "protokoll" => protokoll(&self.w, v["was"].as_str().unwrap_or("")).map(|z| Some(json!(z))).ok_or(t("unbekannt").into()),
            "pin_neu" => {
                let r = self.pin.setze(v["pin"].as_str().unwrap_or(""));
                if let Ok(m) = r {
                    self.w.audit(if v["pin"] == "" { "pin entfernt" } else { "pin gesetzt" });
                    a["meldung"] = m.into();
                }
                r.map(|_| None)
            }
            "tu" => self.tu(v).map(|_| None),
            _ => Err(t("unbekannt").into()),
        };
        match r {
            Ok(z) => {
                a["ok"] = true.into();
                if let Some(z) = z {
                    a["zeilen"] = z;
                }
            }
            Err(e) => a["fehler"] = e.into(),
        }
        a
    }

    fn einst(&self, v: &Value) -> Result<(), String> {
        let mut e = einstellungen(&self.w);
        if let Some(x) = v["schrift"].as_str() {
            e.schrift = Stufe::lies(x).name().into();
        }
        if let Some(x) = v["tastatur"].as_str() {
            e.tastatur = if x == "de" { "de" } else { "us" }.into();
        }
        if let Some(x) = v["sprache"].as_str() {
            e.sprache = sprache::gueltig(x).into();
        }
        schreibe(&self.w.p("/state/desk/conf"), &format!("sprache={}\nschrift={}\ntastatur={}\n", e.sprache, e.schrift, e.tastatur), 0o600).map_err(|e| tf!("Nicht gespeichert: {0}", e))?;
        if sprache::aktuell() != e.sprache {
            sprache::setze(&e.sprache);
            self.g.lock().unwrap().frisch = true;
        }
        tastatur(&self.w);
        Ok(())
    }

    fn tu(&mut self, v: &Value) -> Result<(), String> {
        let key = v["key"].as_str().unwrap_or("");
        let an = v["an"] == true;
        let text = if an { t("wird eingeschaltet …") } else { t("wird ausgeschaltet …") };
        let mut g = self.g.lock().unwrap();
        if g.system.is_some() {
            return Err(t("Die Box fährt gerade herunter.").into());
        }
        let a = match v["was"].as_str().unwrap_or("") {
            "dienst" if key == "miner" => Arbeit::Miner(an),
            "dienst" => {
                let d = DIENSTE.iter().find(|d| d.key == key && !d.fest).ok_or(t("unbekannt"))?;
                if g.arbeit.insert(format!("dienst:{key}"), text.into()).is_some() {
                    return Err(t("Das läuft schon.").into());
                }
                Arbeit::Dienst(d, an)
            }
            "kette" => {
                let gibt = if key.starts_with('@') { andere(&self.w).iter().any(|a| a.0 == key) } else { ketten(&self.w.lies(KETTEN)).iter().any(|(k, _)| k == key) };
                let nach = wahl(&self.w, key).into_iter().find(|x| v["nach"] == *x).filter(|_| gibt).ok_or(t("unbekannt"))?;
                if g.arbeit.insert(format!("kette:{key}"), t("wird umgestellt …").into()).is_some() {
                    return Err(t("Das läuft schon.").into());
                }
                Arbeit::Kette(key.into(), nach)
            }
            "wlan" => {
                let (n, p) = (v["name"].as_str().unwrap_or(""), v["wort"].as_str().unwrap_or(""));
                if n.is_empty() || n.len() > 32 || p.len() > 63 || n.chars().chain(p.chars()).any(|c| c.is_control()) {
                    return Err(t("Name oder Passwort passt nicht.").into());
                }
                Arbeit::Wlan(n.into(), p.into())
            }
            "wlan_ok" => Arbeit::WlanOk,
            w @ ("neustart" | "aus" | "zurueck") => {
                g.system = Some(if w == "aus" { t("Die Box schaltet sich aus. Die Dienste werden sauber beendet, das kann einige Minuten dauern.") } else { t("Die Box startet neu. Die Dienste werden sauber beendet, das kann einige Minuten dauern.") }.into());
                Arbeit::System(match w {
                    "aus" => "aus",
                    "zurueck" => "zurueck",
                    _ => "neustart",
                })
            }
            _ => return Err(t("unbekannt").into()),
        };
        self.tx.send(a).map_err(|_| t("Der Helfer antwortet nicht.").to_string())
    }
}

/// Laeuft, bis die Anzeige weg ist oder `halt` wahr wird
pub fn helfer(w: Welt, s: UnixStream, halt: impl Fn() -> bool) {
    let _ = std::fs::create_dir_all(w.p("/state/desk"));
    let _ = std::fs::set_permissions(w.p("/state/desk"), std::os::unix::fs::PermissionsExt::from_mode(0o700));
    let g: Geteilt = Default::default();
    let (tx, rx) = mpsc::channel();
    {
        let (w, g) = (w.clone(), g.clone());
        std::thread::spawn(move || sammler(w, g));
    }
    {
        let (w, g) = (w.clone(), g.clone());
        std::thread::spawn(move || arbeiter(w, g, rx));
    }
    let mut h = Helfer { pin: Pin::neu(w.p("/state/desk/pin")), w, g, tx };
    let _ = s.set_read_timeout(Some(Duration::from_millis(300)));
    let mut aus = s.try_clone().expect("Socket");
    let mut ein = BufReader::new(s);
    let (mut zeile, mut zuletzt, mut nr) = (vec![], None::<Instant>, u64::MAX);
    loop {
        if halt() {
            return;
        }
        let neue_nr = h.g.lock().unwrap().meldung_nr;
        if zuletzt.is_none_or(|t| t.elapsed() >= Duration::from_secs(2)) || nr != neue_nr {
            (zuletzt, nr) = (Some(Instant::now()), neue_nr);
            if writeln!(aus, "{}", stand(&h.w, &h.g, h.pin.gesetzt())).is_err() {
                return;
            }
        }
        match ein.read_until(b'\n', &mut zeile) {
            Ok(0) => return,
            Ok(_) if zeile.last() == Some(&b'\n') && zeile.len() < 4096 => {
                if let Ok(v) = serde_json::from_slice::<Value>(&zeile) {
                    let a = h.auftrag(&v);
                    if writeln!(aus, "{a}").is_err() {
                        return;
                    }
                    zuletzt = None; // gleich den neuen Stand hinterher
                }
                zeile.clear();
            }
            Ok(_) => zeile.clear(),
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted) => {}
            Err(_) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kettenliste_schalten_laesst_den_rest() {
        let t = "# name = module\nkotia = kot   # wieder an\nltcmain = ltc\n#alt = x\n";
        assert_eq!(ketten(t), vec![("kotia".into(), true), ("ltcmain".into(), true)]);
        let a = kette_schalten(t, "ltcmain", false).unwrap();
        assert_eq!(a, "# name = module\nkotia = kot   # wieder an\n#desk-aus# ltcmain = ltc\n#alt = x\n");
        assert_eq!(ketten(&a), vec![("kotia".into(), true), ("ltcmain".into(), false)]);
        assert_eq!(kette_schalten(&a, "ltcmain", true).unwrap(), t);
        assert!(kette_schalten(t, "ltcmain", true).is_none());
        assert!(kette_schalten(t, "gibtsnicht", false).is_none());
        assert!(kette_schalten(t, "alt", true).is_none(), "von Hand auskommentiert bleibt aus");
    }

    #[test]
    fn zahlen_und_zeit() {
        assert_eq!((tausender(5), tausender(1000), tausender(1568706)), ("5".into(), "1.000".into(), "1.568.706".into()));
        assert_eq!(zeit_iso(1798651347), "2026-12-30T17:22:27Z");
        assert_eq!(zeit_iso(951782400), "2000-02-29T00:00:00Z");
        let r = json!({"blocks": 500, "headers": 1000});
        assert_eq!(kettentext(Some(&r)), ("lokal · holt Blöcke · 50,0 % · 500".into(), false));
        assert_eq!(kettentext(Some(&json!({"blocks": 999, "headers": 1000}))).1, true);
    }

    #[test]
    fn sprache_umschalten() {
        let (w, mut h, _rx) = probe();
        std::fs::remove_file(w.p("/state/desk/conf")).unwrap();
        let e = einstellungen(&w);
        assert_eq!((e.sprache.as_str(), e.tastatur.as_str(), e.schrift.as_str()), ("en", "us", "normal"), "ab Werk");
        assert_eq!(h.auftrag(&json!({"op": "einst", "tastatur": "de"}))["ok"], true);
        for (x, web, aus) in [("ru", "Сайт", "работает"), ("zh", "网站", "运行中"), ("../x", "Website", "running"), ("de", "Webseite", "läuft")] {
            h.auftrag(&json!({"op": "einst", "sprache": x}));
            let s = stand(&w, &h.g, false);
            assert_eq!((&s["dienste"][0]["name"], &s["dienste"][0]["text"], &s["tastatur"]), (&json!(web), &json!(aus), &json!("de")));
            assert!(std::mem::take(&mut h.g.lock().unwrap().frisch));
        }
        for d in DIENSTE {
            t(d.name);
            assert!(d.warn.is_empty() || !t(d.warn).is_empty());
        }
        std::fs::remove_dir_all(&w.wurzel).unwrap();
    }

    fn probe() -> (Welt, Helfer, mpsc::Receiver<Arbeit>) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!("desk-welt-{}-{}", std::process::id(), N.fetch_add(1, std::sync::atomic::Ordering::SeqCst)));
        for o in ["etc/init.d", "state/desk", "state/web", "state/log", "state/chaind-ng", "state/arcade", "laeuft", "run", "proc/sys/kernel/random"] {
            std::fs::create_dir_all(d.join(o)).unwrap();
        }
        let w = Welt { wurzel: d };
        std::fs::write(w.p(KETTEN), "kotia = kot\nltcmain = ltc\n").unwrap();
        std::fs::write(w.p(BOOT_ID), "boot-1\n").unwrap();
        std::fs::write(w.p("/state/desk/conf"), "sprache=de\n").unwrap();
        let sk = w.p("/etc/init.d/S71web");
        std::fs::write(&sk, "#!/bin/sh\nD=$(dirname $0)/../..\ncase $1 in start) touch $D/laeuft/caddy;; stop) rm -f $D/laeuft/caddy;; esac\n").unwrap();
        std::fs::set_permissions(&sk, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(w.p("laeuft/caddy"), "").unwrap();
        let (tx, rx) = mpsc::channel();
        (w.clone(), Helfer { pin: Pin::neu(w.p("/state/desk/pin")), w, g: Default::default(), tx }, rx)
    }

    #[test]
    fn nur_die_feste_liste() {
        let (w, mut h, rx) = probe();
        for v in [
            json!({"op": "tu", "was": "dienst", "key": "chaind", "an": false}),
            json!({"op": "tu", "was": "dienst", "key": "kotsign", "an": false}),
            json!({"op": "tu", "was": "dienst", "key": "../../tmp/x", "an": true}),
            json!({"op": "tu", "was": "kette", "key": "boese\nneu = x", "nach": "aus"}),
            json!({"op": "tu", "was": "sh", "key": "ls"}),
            json!({"op": "tu", "was": "kette", "key": "kotia", "nach": "geliehen"}),
            json!({"op": "tu", "was": "kette", "key": "kotia", "an": false}),
            json!({"op": "tu", "was": "kette", "key": "@doge", "nach": "aus"}),
            json!({"op": "tu", "was": "kette", "key": "@kot", "nach": "geliehen"}),
            json!({"op": "protokoll", "was": "/etc/shadow"}),
            json!({"op": "tu", "was": "wlan", "name": "a\nb", "wort": ""}),
            json!({"op": "sonst"}),
            json!([1]),
        ] {
            assert!(h.auftrag(&v)["fehler"].is_string(), "{v}");
        }
        assert!(rx.try_recv().is_err());
        std::fs::remove_dir_all(&w.wurzel).unwrap();
    }

    #[test]
    fn schalten_mit_und_ohne_pin() {
        let (w, mut h, rx) = probe();
        let web = json!({"op": "tu", "was": "dienst", "key": "web", "an": false});
        assert_eq!(h.auftrag(&web)["ok"], true);
        assert!(stand(&w, &h.g, false)["dienste"][0]["text"].as_str().unwrap().contains("wird ausgeschaltet"));
        assert!(h.auftrag(&web)["fehler"].is_string(), "nicht zweimal zugleich");
        assert_eq!(h.auftrag(&json!({"op": "pin_neu", "pin": "4711"}))["ok"], true);
        for v in [json!({"op": "tu", "was": "kette", "key": "kotia", "nach": "aus"}), json!({"op": "protokoll", "was": "mesh"})] {
            let a = h.auftrag(&v);
            assert!(a["pin"] == true && a["zu"] == v);
        }
        assert!(h.auftrag(&json!({"op": "pin_neu", "pin": ""}))["fehler"].is_string(), "entfernen nur mit PIN");
        assert_eq!(h.auftrag(&json!({"op": "einst", "schrift": "gross"}))["ok"], true, "Schrift ohne PIN");
        let a = h.auftrag(&json!({"op": "pin", "pin": "0815"}));
        assert!(a["fehler"].is_string() && !a.to_string().contains("0815"));
        assert_eq!(h.auftrag(&json!({"op": "pin", "pin": "4711"}))["ok"], true);
        assert_eq!(h.auftrag(&json!({"op": "tu", "was": "kette", "key": "ltcmain", "nach": "aus"}))["ok"], true);
        assert_eq!(h.auftrag(&json!({"op": "tu", "was": "dienst", "key": "miner", "an": true}))["ok"], true);
        // jetzt arbeitet der Arbeiter alles ab
        let g = h.g.clone();
        drop(h);
        arbeiter(w.clone(), g.clone(), rx);
        assert!(!w.p("laeuft/caddy").exists() && w.p("/state/web/disabled").exists());
        assert!(w.lies(KETTEN).contains("#desk-aus# ltcmain = ltc"));
        assert_eq!(w.lies(MINER_AN), "boot-1\n");
        assert_eq!(w.lies("/state/log/audit.log").lines().count(), 4);
        let s = stand(&w, &g, true);
        assert_eq!(s["dienste"][0]["text"], "aus");
        assert_eq!(s["ketten"][1]["text"], "aus");
        // und wieder an
        let (tx, rx) = mpsc::channel();
        tx.send(Arbeit::Dienst(&DIENSTE[0], true)).unwrap();
        tx.send(Arbeit::Kette("ltcmain".into(), "lokal")).unwrap();
        tx.send(Arbeit::Miner(false)).unwrap();
        drop(tx);
        arbeiter(w.clone(), g.clone(), rx);
        assert!(w.p("laeuft/caddy").exists() && !w.p("/state/web/disabled").exists() && !w.p(MINER_AN).exists());
        assert_eq!(w.lies(KETTEN), "kotia = kot\nltcmain = ltc\n");
        std::fs::remove_dir_all(&w.wurzel).unwrap();
    }

    /// Aus, lokal, geliehen: nur was geht, der Admin (hier ein Faden) schaltet das Leihen, scheitert er, bleibt alles
    #[test]
    fn geliehen_lokal_aus() {
        let (w, h, _rx) = probe();
        drop(h);
        for o in ["state/arcnode", "run/monos"] {
            std::fs::create_dir_all(w.p(o)).unwrap();
        }
        std::fs::write(w.p("/etc/init.d/S67admin"), "").unwrap();
        std::fs::write(w.p("/state/arcnode/start"), "").unwrap();
        let sk = w.p("/etc/init.d/S62arcnode");
        std::fs::write(&sk, "#!/bin/sh\nD=$(dirname $0)/../..\ncase $1 in start) touch $D/laeuft/arcnode;; stop) rm -f $D/laeuft/arcnode;; esac\n").unwrap();
        std::fs::set_permissions(&sk, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::fs::write(w.p("/laeuft/arcnode"), "").unwrap();
        std::fs::write(w.p(LEIHEN), r#"{"doge":true,"main":true,"dgb":false,"arctest":false}"#).unwrap();
        let g: Geteilt = Default::default();
        g.lock().unwrap().ketten.insert("@doge".into(), json!({"height": 6520338, "top": 6520340, "state": "waiting", "sharers": 4}));
        let ist = |i: usize| {
            let s = stand(&w, &g, false);
            let k = &s["ketten"][i];
            (k["name"].as_str().unwrap().to_string(), k["ist"].as_str().unwrap().to_string(), k["wahl"].as_array().unwrap().len(), k["text"].as_str().unwrap().to_string())
        };
        assert_eq!(ist(0), ("Kotia".into(), "lokal".into(), 2, "lokal · startet …".into()));
        assert_eq!(ist(2), ("ARCADE".into(), "lokal".into(), 3, "lokal · startet …".into()));
        assert_eq!(ist(3), ("Pepecoin".into(), "geliehen".into(), 2, "geliehen, aber der Dienst dafür steht".into()));
        assert_eq!(ist(4), ("Dogecoin".into(), "geliehen".into(), 2, "geliehen · 6.520.338".into()));
        assert_eq!(ist(5).1, "aus");
        // ohne Admin: nichts geschieht, auch der Knoten laeuft weiter
        assert!(andere_schalten(&w, "@arctest", "geliehen").is_err());
        assert!(w.laeuft("arcnode") && eingestellt(&w, "arctest") == "lokal" && !w.p(BITTE).exists());
        std::fs::write(w.p("/laeuft/monos-admin"), "").unwrap();
        assert!(andere_schalten(&w, "@doge", "aus").is_err(), "er antwortet nicht");
        assert!(!w.p(BITTE).exists() && geliehen(&w, "doge"));
        // jetzt antwortet er
        let halt = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let admin = {
            let (w, halt) = (w.clone(), halt.clone());
            std::thread::spawn(move || while !halt.load(std::sync::atomic::Ordering::Relaxed) {
                if let Ok(Value::Object(b)) = serde_json::from_str::<Value>(&w.lies(BITTE)) {
                    let mut v: Value = serde_json::from_str(&w.lies(LEIHEN)).unwrap();
                    b.into_iter().for_each(|(n, x)| v[n] = x);
                    schreibe(&w.p(LEIHEN), &v.to_string(), 0o644).unwrap();
                }
                std::thread::sleep(Duration::from_millis(20));
            })
        };
        assert_eq!(andere_schalten(&w, "@doge", "aus"), Ok(()));
        assert_eq!(ist(4), ("Dogecoin".into(), "aus".into(), 2, "aus".into()));
        for (nach, knoten, leiht) in [("geliehen", false, true), ("lokal", true, false), ("aus", false, false), ("geliehen", false, true), ("aus", false, false), ("lokal", true, false)] {
            assert_eq!(andere_schalten(&w, "@arctest", nach), Ok(()));
            let s = stand(&w, &g, false);
            assert_eq!(s["dienste"].as_array().unwrap().iter().find(|d| d["key"] == "arcnode").unwrap()["ok"], nach != "aus", "geliehen ist keine Stoerung");
            assert_eq!((w.laeuft("arcnode"), geliehen(&w, "arctest"), eingestellt(&w, "arctest"), w.p("/state/arcnode/disabled").exists()), (knoten, leiht, nach, !knoten), "{nach}");
        }
        halt.store(true, std::sync::atomic::Ordering::Relaxed);
        admin.join().unwrap();
        assert!(!w.p(BITTE).exists());
        assert_eq!(leihtext(Some(&json!({"headers": 26020, "error": null})), "arctest", true), ("geliehen · 26.020".into(), true));
        assert!(!leihtext(Some(&json!({"headers": 26020, "error": "no linked arcade"})), "arctest", true).1);
        assert_eq!(leihtext(Some(&json!({"height": 50, "top": 100})), "doge", true).0, "geliehen · holt Blöcke · 50,0 % · 50");
        std::fs::remove_dir_all(&w.wurzel).unwrap();
    }

    #[test]
    fn protokoll_ende_ohne_steuerzeichen() {
        let (w, _h, _rx) = probe();
        let mut t: String = (0..9000).map(|i| format!("Zeile {i} mit etwas Text, damit es ueber die Grenze geht\n")).collect();
        t.push_str("boese \u{1b}[2J Ende\n");
        std::fs::write(w.p("/state/chaind-ng/chaind.log"), t).unwrap();
        let z = protokoll(&w, "ketten").unwrap();
        assert_eq!((z.len(), z.last().unwrap().as_str()), (400, "boese  [2J Ende"));
        assert_eq!(mesh_zeile(r#"{"t":"2026-12-30T17:00:01Z","ev":"link","lvl":"debug","n":3}"#.into()), "17:00:01 link n=3");
        std::fs::remove_dir_all(&w.wurzel).unwrap();
    }
}
