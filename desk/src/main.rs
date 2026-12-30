//! monos-desk: der schlichte Desktop am Bildschirm der Box (Nutzer 2026-12-30), alles mit der Tastatur.
//!
//! Zwei Prozesse: der erste oeffnet als root Bildschirm und Tastatur und bleibt als Helfer (helfer.rs) zurueck, der zweite
//! gibt root ab und zeichnet (ui.rs, gitter.rs, schirm.rs). Verbunden sind sie nur ueber ein geerbtes Socket.
//! Rueckgabe: 0 beendet, 1 abgestuerzt, 3 kein Bildschirm (desk-supervise zeigt dann die alte Statusseite).
//!
//!   monos-desk                     am Bildschirm (tty1)
//!   monos-desk --pruefe            welche Bildschirme da sind, ohne etwas umzuschalten
//!   monos-desk --text              den Bildschirm zurueck in den Textmodus (nach einem harten Ende)
//!   monos-desk --probe WELT TTY 1600x900:DATEI.ppm [...]     Pruefstand: Probe-Ordner statt /, Bild in Dateien

mod gitter;
mod helfer;
mod pin;
mod schirm;
mod sprache;
mod taste;
mod ui;

use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Der Benutzer der Anzeige: keine Datei gehoert ihm
const UID: u32 = 1037;
const DUNKEL_NACH: Duration = Duration::from_secs(600);
static HALT: AtomicBool = AtomicBool::new(false);

extern "C" fn halt(_: i32) {
    HALT.store(true, Ordering::SeqCst);
}

fn tty_auf(p: &str) -> std::io::Result<RawFd> {
    let c = std::ffi::CString::new(p).unwrap();
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
    if fd < 0 { Err(std::io::Error::last_os_error()) } else { Ok(fd) }
}

/// Konsole auf Grafik und rohe Tasten (an) oder zurueck auf Text
fn konsole(fd: RawFd, an: bool) {
    unsafe {
        let mut t: libc::termios = std::mem::zeroed();
        if libc::tcgetattr(fd, &mut t) == 0 {
            if an {
                libc::cfmakeraw(&mut t);
            } else {
                t.c_iflag |= libc::ICRNL | libc::IXON;
                t.c_oflag |= libc::OPOST | libc::ONLCR;
                t.c_lflag |= libc::ISIG | libc::ICANON | libc::ECHO | libc::ECHOE | libc::ECHOK | libc::IEXTEN;
            }
            libc::tcsetattr(fd, libc::TCSAFLUSH, &t);
        }
        if an {
            libc::ioctl(fd, 0x5606 as _, 1); // VT_ACTIVATE 1: tty1 nach vorn
            libc::ioctl(fd, 0x4B45 as _, 3); // KDSKBMODE K_UNICODE
        }
        libc::ioctl(fd, 0x4B3A as _, an as libc::c_int); // KDSETMODE: Grafik oder Text
        libc::ioctl(fd, if an { 0x560B } else { 0x560C } as _, 1); // kein Wechsel auf andere Konsolen (Alt+F2 ...)
    }
    if !an {
        let t = b"\x1b[2J\x1b[H";
        unsafe { libc::write(fd, t.as_ptr() as *const _, t.len()) };
    }
}

fn uhr() -> String {
    let (_, m, d, h, mi, _) = helfer::datum(helfer::jetzt());
    format!("{} {h:02}:{mi:02} UTC", sprache::tag(None, m, d))
}

struct Ausgang {
    s: schirm::Schirm,
    bild: gitter::Bild,
}

fn ausgaenge(v: Vec<schirm::Schirm>) -> Vec<Ausgang> {
    v.into_iter().map(|s| Ausgang { bild: gitter::Bild::neu(s.b, s.h), s }).collect()
}

fn anzeige(tty: RawFd, sock: UnixStream, geraete: Option<schirm::Geraete>, dateien: Vec<schirm::Schirm>) -> ! {
    let mut app = ui::App::neu();
    let mut schrift = gitter::Schrift::neu();
    let mut aus = ausgaenge(match &geraete {
        Some(g) => g.schirme(true),
        None => dateien,
    });
    let mut stecker = schirm::stecker();
    let (mut letzte, mut geguckt, mut takt) = (Instant::now(), Instant::now(), Instant::now());
    let (mut dunkel, mut enter) = (false, None::<Instant>);
    let mut puffer: Vec<u8> = vec![];
    let mut sock = sock;
    loop {
        if !dunkel {
            for a in &mut aus {
                let m = gitter::masse(a.s.b, a.s.h, app.stufe());
                let g = app.male(m.spalten, m.zeilen, &uhr());
                if let Some((von, bis)) = a.bild.male(&g, &m, &mut schrift, 0) {
                    a.s.zeige(&a.bild.punkte, von, bis);
                }
            }
        }
        let mut p = [libc::pollfd { fd: tty, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: sock.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        unsafe { libc::poll(p.as_mut_ptr(), 2, 1000) };
        let mut b = [0u8; 65536];
        if p[1].revents != 0 {
            let n = unsafe { libc::read(sock.as_raw_fd(), b.as_mut_ptr() as *mut _, b.len()) };
            if n <= 0 {
                std::process::exit(0); // der Helfer ist weg
            }
            puffer.extend(&b[..n as usize]);
            while let Some(i) = puffer.iter().position(|c| *c == b'\n') {
                let z: Vec<u8> = puffer.drain(..=i).collect();
                if let Ok(v) = serde_json::from_slice(&z) {
                    app.antwort(v);
                }
            }
        }
        if p[0].revents != 0 {
            let n = unsafe { libc::read(tty, b.as_mut_ptr() as *mut _, 256) };
            if n <= 0 {
                std::process::exit(1);
            }
            letzte = Instant::now();
            if dunkel {
                // wecken, mehr nicht
                dunkel = false;
                for a in &mut aus {
                    a.bild = gitter::Bild::neu(a.s.b, a.s.h);
                    let _ = a.s.an(true);
                }
                continue;
            }
            // ohne Bildschirm wird nicht blind geschaltet
            for t in taste::lies(&b[..n as usize]).into_iter().filter(|_| !aus.is_empty()) {
                // eine gehaltene Enter-Taste beantwortet nicht ihre eigene Rueckfrage
                if t == taste::Taste::Enter {
                    let halten = enter.is_some_and(|e| e.elapsed() < Duration::from_millis(350));
                    enter = Some(Instant::now());
                    if halten {
                        continue;
                    }
                }
                app.taste(t);
            }
        }
        if takt.elapsed() >= Duration::from_secs(3) {
            takt = Instant::now();
            if !dunkel {
                app.takt();
            }
        }
        for v in std::mem::take(&mut app.raus) {
            if writeln!(sock, "{v}").is_err() {
                std::process::exit(0);
            }
        }
        if !dunkel && letzte.elapsed() >= DUNKEL_NACH {
            dunkel = true;
            for a in &mut aus {
                let _ = a.s.an(false);
            }
        }
        if let Some(g) = geraete.as_ref().filter(|_| geguckt.elapsed() >= Duration::from_secs(2)) {
            geguckt = Instant::now();
            let neu = schirm::stecker();
            if neu != stecker {
                stecker = neu;
                aus.clear();
                aus = ausgaenge(g.schirme(true));
                (dunkel, letzte) = (false, Instant::now());
            }
        }
    }
}

fn rechte_ab() {
    unsafe {
        let gut = libc::setgroups(0, std::ptr::null()) == 0 && libc::setgid(UID) == 0 && libc::setuid(UID) == 0 && libc::setuid(0) != 0;
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0);
        if !gut {
            eprintln!("monos-desk: root nicht abgegeben");
            libc::_exit(1);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize| args.get(i).map(|s| s.as_str()).unwrap_or("");
    if unsafe { libc::geteuid() } != 0 {
        eprintln!("monos-desk braucht root");
        std::process::exit(2);
    }
    let (welt, tty, geraete, dateien) = match arg(0) {
        "" => {
            let g = schirm::Geraete::oeffne();
            if g.leer() {
                eprintln!("monos-desk: kein Bildschirm");
                std::process::exit(3);
            }
            ("/", "/dev/tty1", Some(g), vec![])
        }
        "--pruefe" => {
            let g = schirm::Geraete::oeffne();
            for s in g.schirme(false) {
                for st in [gitter::Stufe::Klein, gitter::Stufe::Normal, gitter::Stufe::Gross] {
                    println!("{} {}: {:?}", s.name, st.name(), gitter::masse(s.b, s.h, st));
                }
            }
            std::process::exit(if g.leer() { 3 } else { 0 });
        }
        "--text" => {
            if let Ok(fd) = tty_auf("/dev/tty1") {
                konsole(fd, false);
            }
            return;
        }
        "--probe" if args.len() >= 4 && arg(1) != "/" => {
            let d = args[3..].iter().filter_map(|a| {
                let (m, p) = a.split_once(':')?;
                let (b, h) = m.split_once('x')?;
                Some(schirm::Schirm::datei(b.parse().ok()?, h.parse().ok()?, p))
            });
            (arg(1), arg(2), None, d.collect())
        }
        _ => {
            eprintln!("Aufruf: monos-desk [--pruefe | --text | --probe WELT TTY BxH:DATEI ...]");
            std::process::exit(2);
        }
    };
    let echt = welt == "/";
    let fd = match tty_auf(tty) {
        Ok(fd) => fd,
        Err(e) => {
            eprintln!("monos-desk: {tty}: {e}");
            std::process::exit(3);
        }
    };
    let w = helfer::Welt { wurzel: welt.into() };
    helfer::tastatur(&w);
    sprache::setze(&helfer::einstellungen(&w).sprache); // vor dem Teilen: gilt fuer beide
    let (a, b) = UnixStream::pair().expect("Socket");
    if echt {
        konsole(fd, true);
    }
    // noch kein zweiter Faden: fork ist hier sicher
    let kind = unsafe { libc::fork() };
    if kind < 0 {
        if echt {
            konsole(fd, false);
        }
        std::process::exit(1);
    }
    if kind == 0 {
        drop(a);
        unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
        rechte_ab();
        anzeige(fd, b, geraete, dateien);
    }
    drop(b);
    if let Some(g) = &geraete {
        g.schliesse(); // der Bildschirm gehoert jetzt der Anzeige; stirbt sie, zeigt der Kernel wieder Text
    }
    unsafe {
        let mut s: libc::sigaction = std::mem::zeroed();
        s.sa_sigaction = halt as *const () as usize;
        libc::sigaction(libc::SIGTERM, &s, std::ptr::null_mut());
        libc::sigaction(libc::SIGINT, &s, std::ptr::null_mut());
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let a = unsafe { UnixStream::from_raw_fd(std::os::fd::IntoRawFd::into_raw_fd(a)) };
    helfer::helfer(w, a, || HALT.load(Ordering::SeqCst));
    let mut st = 0;
    unsafe {
        libc::kill(kind, libc::SIGKILL);
        libc::waitpid(kind, &mut st, 0);
    }
    if echt {
        konsole(fd, false);
    }
    std::process::exit(if HALT.load(Ordering::SeqCst) { 0 } else { 1 });
}
