//! Bildschirme: DRM/KMS (jeder angeschlossene in seiner eigenen Aufloesung), sonst /dev/fb0, in Tests eine Datei.
//! Die Geraete oeffnet main.rs als root, danach laeuft das hier ohne Rechte weiter.

use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;

fn oeffne(p: &str, f: i32) -> io::Result<RawFd> {
    let c = CString::new(p).unwrap();
    let fd = unsafe { libc::open(c.as_ptr(), f | libc::O_CLOEXEC) };
    if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(fd) }
}

fn ruf<T>(fd: RawFd, nr: u32, t: &mut T) -> io::Result<()> {
    loop {
        if unsafe { libc::ioctl(fd, nr as _, t as *mut T) } >= 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if !matches!(e.raw_os_error(), Some(libc::EINTR) | Some(libc::EAGAIN)) {
            return Err(e);
        }
    }
}

const fn drm(nr: u32, n: usize) -> u32 {
    3 << 30 | (n as u32) << 16 | 0x64 << 8 | nr
}
fn drm_ruf<T>(fd: RawFd, nr: u32, t: &mut T) -> io::Result<()> {
    ruf(fd, drm(nr, std::mem::size_of::<T>()), t)
}

#[repr(C)]
#[derive(Default)]
struct Res {
    fb: u64,
    crtc: u64,
    conn: u64,
    enc: u64,
    n_fb: u32,
    n_crtc: u32,
    n_conn: u32,
    n_enc: u32,
    masse: [u32; 4],
}
#[repr(C)]
#[derive(Default, Clone, Copy)]
struct Modus {
    clock: u32,
    hdisplay: u16,
    h: [u16; 4],
    vdisplay: u16,
    v: [u16; 4],
    vrefresh: u32,
    flags: u32,
    typ: u32,
    name: [u8; 32],
}
#[repr(C)]
#[derive(Default)]
struct Crtc {
    conns: u64,
    n_conn: u32,
    id: u32,
    fb: u32,
    x: u32,
    y: u32,
    gamma: u32,
    gueltig: u32,
    modus: Modus,
}
#[repr(C)]
#[derive(Default)]
struct Enc {
    id: u32,
    typ: u32,
    crtc: u32,
    crtcs: u32,
    klone: u32,
}
#[repr(C)]
#[derive(Default)]
struct Conn {
    encs: u64,
    modi: u64,
    props: u64,
    werte: u64,
    n_modi: u32,
    n_props: u32,
    n_encs: u32,
    enc: u32,
    id: u32,
    typ: u32,
    typ_nr: u32,
    da: u32,
    mm_b: u32,
    mm_h: u32,
    subpixel: u32,
    pad: u32,
}
#[repr(C)]
#[derive(Default)]
struct Fb {
    id: u32,
    b: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
    tiefe: u32,
    griff: u32,
}
#[repr(C)]
#[derive(Default)]
struct Dumm {
    h: u32,
    b: u32,
    bpp: u32,
    flags: u32,
    griff: u32,
    pitch: u32,
    groesse: u64,
}
#[repr(C)]
#[derive(Default)]
struct Karte {
    griff: u32,
    pad: u32,
    wo: u64,
}
#[repr(C)]
#[derive(Default)]
struct Dreck {
    fb: u32,
    flags: u32,
    farbe: u32,
    n: u32,
    clips: u64,
}

const _: () = {
    assert!(std::mem::size_of::<Res>() == 64);
    assert!(std::mem::size_of::<Modus>() == 68);
    assert!(std::mem::size_of::<Crtc>() == 104);
    assert!(std::mem::size_of::<Enc>() == 20);
    assert!(std::mem::size_of::<Conn>() == 80);
    assert!(std::mem::size_of::<Fb>() == 28);
    assert!(std::mem::size_of::<Dumm>() == 32);
    assert!(std::mem::size_of::<Karte>() == 16);
    assert!(std::mem::size_of::<Dreck>() == 24);
};

struct Speicher {
    p: *mut u8,
    n: usize,
}
impl Speicher {
    fn karte(fd: RawFd, n: usize, wo: u64) -> io::Result<Speicher> {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), n, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, wo as _) };
        if p == libc::MAP_FAILED { Err(io::Error::last_os_error()) } else { Ok(Speicher { p: p as *mut u8, n }) }
    }
    fn zeile(&mut self, ab: usize, punkte: &[u32]) {
        if ab + punkte.len() * 4 <= self.n {
            unsafe { std::ptr::copy_nonoverlapping(punkte.as_ptr() as *const u8, self.p.add(ab), punkte.len() * 4) }
        }
    }
}
impl Drop for Speicher {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.p as *mut _, self.n) };
    }
}

enum Art {
    Drm { fd: RawFd, conn: u32, crtc: u32, modus: Modus, fb: u32, griff: u32 },
    Fb { fd: RawFd },
    Datei { pfad: String },
}

pub struct Schirm {
    pub name: String,
    pub b: usize,
    pub h: usize,
    pitch: usize,
    speicher: Option<Speicher>,
    art: Art,
}

impl Schirm {
    pub fn datei(b: usize, h: usize, pfad: &str) -> Schirm {
        Schirm { name: pfad.into(), b, h, pitch: b * 4, speicher: None, art: Art::Datei { pfad: pfad.into() } }
    }

    /// Punktzeilen von..bis auf den Schirm bringen
    pub fn zeige(&mut self, punkte: &[u32], von: usize, bis: usize) {
        if let Art::Datei { pfad } = &self.art {
            // PPM, erst fertig schreiben, dann umbenennen
            let mut d = format!("P6\n{} {}\n255\n", self.b, self.h).into_bytes();
            d.extend(punkte.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            let neu = format!("{pfad}.neu");
            let _ = std::fs::write(&neu, d).and_then(|_| std::fs::rename(&neu, pfad));
            return;
        }
        let Some(s) = &mut self.speicher else { return };
        for y in von..bis.min(self.h) {
            s.zeile(y * self.pitch, &punkte[y * self.b..][..self.b]);
        }
        if let Art::Drm { fd, fb, .. } = self.art {
            let _ = drm_ruf(fd, 0xb1, &mut Dreck { fb, ..Default::default() }); // nur manche Treiber brauchen das
        }
    }

    /// Bildschirm an (mit diesem Bild) oder aus (kein Signal, er geht schlafen)
    pub fn an(&mut self, an: bool) -> io::Result<()> {
        match &self.art {
            Art::Drm { fd, conn, crtc, modus, fb, .. } => {
                let c = [*conn];
                let mut k = Crtc { id: *crtc, ..Default::default() };
                if an {
                    (k.conns, k.n_conn, k.fb, k.gueltig, k.modus) = (c.as_ptr() as u64, 1, *fb, 1, *modus);
                }
                drm_ruf(*fd, 0xa2, &mut k)
            }
            Art::Fb { fd } => {
                let r = unsafe { libc::ioctl(*fd, 0x4611 as _, if an { 0 } else { 4 }) };
                if r < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
            }
            Art::Datei { .. } => Ok(()),
        }
    }
}

impl Drop for Schirm {
    fn drop(&mut self) {
        self.speicher = None;
        if let Art::Drm { fd, fb, griff, .. } = &mut self.art {
            let _ = drm_ruf(*fd, 0xaf, fb);
            let _ = drm_ruf(*fd, 0xb4, griff);
        }
    }
}

fn conn_lies(fd: RawFd, id: u32) -> io::Result<(Conn, Vec<Modus>, Vec<u32>)> {
    // Ein Bildschirm kann zwischen den beiden Aufrufen wechseln: dann noch einmal
    for _ in 0..4 {
        let mut c = Conn { id, ..Default::default() };
        drm_ruf(fd, 0xa7, &mut c)?;
        let (nm, ne) = (c.n_modi, c.n_encs);
        let mut modi = vec![Modus::default(); nm as usize];
        let mut encs = vec![0u32; ne as usize];
        let mut c = Conn { id, n_modi: nm, n_encs: ne, modi: modi.as_mut_ptr() as u64, encs: encs.as_mut_ptr() as u64, ..Default::default() };
        if nm == 0 {
            // Null Modi hiesse "neu suchen": ein Platz, damit der Kernel nur antwortet
            modi = vec![Modus::default(); 1];
            (c.n_modi, c.modi) = (1, modi.as_mut_ptr() as u64);
        }
        drm_ruf(fd, 0xa7, &mut c)?;
        if c.n_modi <= nm && c.n_encs <= ne {
            modi.truncate(c.n_modi as usize);
            encs.truncate(c.n_encs as usize);
            return Ok((c, modi, encs));
        }
    }
    Err(io::Error::other("Bildschirm wechselt gerade"))
}

pub struct Geraete {
    drm: Vec<RawFd>,
    fb: Option<RawFd>,
}

impl Geraete {
    /// Als root oeffnen: alle Grafikkarten mit Ausgaengen, sonst den einfachen Bildspeicher
    pub fn oeffne() -> Geraete {
        let mut drm = vec![];
        for i in 0..8 {
            let Ok(fd) = oeffne(&format!("/dev/dri/card{i}"), libc::O_RDWR) else { continue };
            let mut r = Res::default();
            if drm_ruf(fd, 0xa0, &mut r).is_ok() && r.n_conn > 0 && r.n_crtc > 0 {
                drm.push(fd);
            } else {
                unsafe { libc::close(fd) };
            }
        }
        let fb = if drm.is_empty() { oeffne("/dev/fb0", libc::O_RDWR).ok() } else { None };
        Geraete { drm, fb }
    }

    pub fn leer(&self) -> bool {
        self.drm.is_empty() && self.fb.is_none()
    }

    pub fn schliesse(&self) {
        for fd in self.drm.iter().chain(&self.fb) {
            unsafe { libc::close(*fd) };
        }
    }

    /// Alle Bildschirme, die gerade da sind. `zeigen` = false: nur nachsehen und Speicher anlegen, nichts umschalten.
    pub fn schirme(&self, zeigen: bool) -> Vec<Schirm> {
        let mut aus = vec![];
        for fd in &self.drm {
            if let Err(e) = karte(*fd, zeigen, &mut aus) {
                eprintln!("monos-desk: Grafikkarte: {e}");
            }
        }
        if let Some(fd) = self.fb {
            match einfach(fd) {
                Ok(s) => aus.push(s),
                Err(e) => eprintln!("monos-desk: /dev/fb0: {e}"),
            }
        }
        aus
    }
}

fn karte(fd: RawFd, zeigen: bool, aus: &mut Vec<Schirm>) -> io::Result<()> {
    let mut r = Res::default();
    drm_ruf(fd, 0xa0, &mut r)?;
    let (mut crtcs, mut conns) = (vec![0u32; r.n_crtc as usize], vec![0u32; r.n_conn as usize]);
    let mut r = Res { crtc: crtcs.as_mut_ptr() as u64, conn: conns.as_mut_ptr() as u64, n_crtc: r.n_crtc, n_conn: r.n_conn, ..Default::default() };
    drm_ruf(fd, 0xa0, &mut r)?;
    let mut belegt = 0u32;
    for id in conns {
        let Ok((c, mut modi, encs)) = conn_lies(fd, id) else { continue };
        modi.retain(|m| m.flags & 16 == 0 && m.hdisplay > 0 && m.vdisplay > 0); // keine Halbbilder
        if c.da != 1 || modi.is_empty() {
            continue;
        }
        let mut geht = 0u32;
        for e in encs {
            let mut e = Enc { id: e, ..Default::default() };
            if drm_ruf(fd, 0xa6, &mut e).is_ok() {
                geht |= e.crtcs;
            }
        }
        let Some(i) = (0..crtcs.len().min(32)).find(|i| geht >> i & 1 == 1 && belegt >> i & 1 == 0) else { continue };
        // die eigene Aufloesung des Bildschirms zuerst (Bit 3 = bevorzugt), sonst der Reihe nach
        modi.sort_by_key(|m| m.typ & 8 == 0);
        for m in modi {
            match drm_schirm(fd, id, crtcs[i], m) {
                Ok(mut s) => {
                    if zeigen {
                        if let Err(e) = s.an(true) {
                            eprintln!("monos-desk: {} geht nicht: {e}", s.name);
                            continue;
                        }
                    }
                    belegt |= 1 << i;
                    aus.push(s);
                    break;
                }
                Err(e) => eprintln!("monos-desk: {}x{}: {e}", m.hdisplay, m.vdisplay),
            }
        }
    }
    Ok(())
}

fn drm_schirm(fd: RawFd, conn: u32, crtc: u32, modus: Modus) -> io::Result<Schirm> {
    let (b, h) = (modus.hdisplay as u32, modus.vdisplay as u32);
    let mut d = Dumm { b, h, bpp: 32, ..Default::default() };
    drm_ruf(fd, 0xb2, &mut d)?;
    let weg = |e: io::Error| {
        let _ = drm_ruf(fd, 0xb4, &mut { d.griff });
        e
    };
    let mut f = Fb { b, h, pitch: d.pitch, bpp: 32, tiefe: 24, griff: d.griff, ..Default::default() };
    drm_ruf(fd, 0xae, &mut f).map_err(weg)?;
    let mut k = Karte { griff: d.griff, ..Default::default() };
    let sp = drm_ruf(fd, 0xb3, &mut k).and_then(|_| Speicher::karte(fd, d.groesse as usize, k.wo));
    let sp = sp.map_err(|e| {
        let _ = drm_ruf(fd, 0xaf, &mut f.id);
        weg(e)
    })?;
    Ok(Schirm {
        name: format!("Ausgang {conn}: {b}x{h}"),
        b: b as usize,
        h: h as usize,
        pitch: d.pitch as usize,
        speicher: Some(sp),
        art: Art::Drm { fd, conn, crtc, modus, fb: f.id, griff: d.griff },
    })
}

fn einfach(fd: RawFd) -> io::Result<Schirm> {
    let mut v = [0u32; 40];
    ruf(fd, 0x4600, &mut v)?;
    let mut f = [0u64; 10];
    ruf(fd, 0x4602, &mut f)?;
    let roh = unsafe { std::slice::from_raw_parts(f.as_ptr() as *const u8, 80) };
    let n = u32::from_le_bytes(roh[24..28].try_into().unwrap()) as usize;
    let pitch = u32::from_le_bytes(roh[48..52].try_into().unwrap()) as usize;
    let (b, h) = (v[0] as usize, v[1] as usize);
    if v[6] != 32 || v[8] != 16 || b == 0 || h == 0 || pitch < b * 4 || n < pitch * h {
        return Err(io::Error::other(format!("Format nicht unterstuetzt ({b}x{h}, {} Bit)", v[6])));
    }
    Ok(Schirm { name: format!("fb0: {b}x{h}"), b, h, pitch, speicher: Some(Speicher::karte(fd, n, 0)?), art: Art::Fb { fd } })
}

/// Woran man merkt, dass ein Bildschirm an- oder abgesteckt wurde
pub fn stecker() -> String {
    let mut namen: Vec<_> = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.join("status").exists()).collect();
    namen.sort();
    namen.iter().map(|p| ["status", "modes"].map(|f| std::fs::read_to_string(p.join(f)).unwrap_or_default()).concat()).collect::<Vec<_>>().join(";")
}
