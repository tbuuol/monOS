//! Der Bildschirm als Gitter aus Zeichen, und wie daraus Punkte werden. Die Schriftgroesse kommt aus der echten
//! Aufloesung: so gross, dass die verlangten Zeilen und Spalten gerade noch passen (normal 24 Zeilen, 44 Spalten).

use std::collections::HashMap;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Zelle {
    pub z: char,
    /// 0: ganzes Zeichen; 1, 2: linke, rechte Haelfte eines doppelt breiten (Chinesisch)
    pub teil: u8,
    pub vorn: u32,
    pub hinten: u32,
}

/// Zellen je Zeichen: chinesische nehmen zwei
pub fn zb(c: char) -> usize {
    if matches!(c as u32, 0x1100..=0x115f | 0x2e80..=0xa4cf | 0xac00..=0xd7a3 | 0xf900..=0xfaff | 0xfe30..=0xfe4f | 0xff00..=0xff60 | 0xffe0..=0xffe6 | 0x20000..=0x3fffd) { 2 } else { 1 }
}

pub fn breite(s: &str) -> usize {
    s.chars().map(zb).sum()
}

#[derive(Clone, PartialEq)]
pub struct Gitter {
    pub b: usize,
    pub h: usize,
    pub zellen: Vec<Zelle>,
}

impl Gitter {
    pub fn neu(b: usize, h: usize, vorn: u32, hinten: u32) -> Gitter {
        Gitter { b, h, zellen: vec![Zelle { z: ' ', teil: 0, vorn, hinten }; b * h] }
    }

    /// Text ab (x, y), rechts bei `bis` abgeschnitten (mit … wenn etwas fehlt)
    pub fn text(&mut self, x: usize, y: usize, bis: usize, s: &str, vorn: u32) {
        let bis = bis.min(self.b);
        if y >= self.h || x >= bis {
            return;
        }
        let platz = bis - x;
        let zu_lang = breite(s) > platz;
        let mut i = 0;
        for c in s.chars() {
            let voll = zu_lang && i + zb(c) + 1 > platz;
            let c = if voll { '…' } else if c.is_control() { ' ' } else { c };
            for t in 0..zb(c) {
                let z = &mut self.zellen[y * self.b + x + i + t];
                (z.z, z.vorn) = (c, vorn);
                z.teil = if zb(c) == 2 { t as u8 + 1 } else { 0 };
            }
            i += zb(c);
            if voll || i >= platz {
                break;
            }
        }
    }

    pub fn flaeche(&mut self, x: usize, y: usize, bis: usize, vorn: u32, hinten: u32) {
        if y < self.h {
            for i in x..bis.min(self.b) {
                self.zellen[y * self.b + i] = Zelle { z: ' ', teil: 0, vorn, hinten };
            }
        }
    }

    /// Als reiner Text (Tests)
    #[cfg(test)]
    pub fn als_text(&self) -> String {
        self.zellen.chunks(self.b).map(|r| r.iter().filter(|z| z.teil != 2).map(|z| z.z).collect::<String>().trim_end().to_string()).collect::<Vec<_>>().join("\n")
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Stufe {
    Klein,
    Normal,
    Gross,
}

impl Stufe {
    pub fn lies(s: &str) -> Stufe {
        match s {
            "klein" => Stufe::Klein,
            "gross" => Stufe::Gross,
            _ => Stufe::Normal,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Stufe::Klein => "klein",
            Stufe::Normal => "normal",
            Stufe::Gross => "gross",
        }
    }
    pub fn naechste(self) -> Stufe {
        match self {
            Stufe::Klein => Stufe::Normal,
            Stufe::Normal => Stufe::Gross,
            Stufe::Gross => Stufe::Klein,
        }
    }
    /// (Zeilen, Spalten), die mindestens passen muessen
    fn soll(self) -> (usize, usize) {
        match self {
            Stufe::Klein => (32, 58),
            Stufe::Normal => (24, 44),
            Stufe::Gross => (18, 34),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Masse {
    pub px: usize,
    pub zb: usize,
    pub zh: usize,
    pub spalten: usize,
    pub zeilen: usize,
}

/// Share Tech Mono: jedes Zeichen ist 0,54 der Schriftgroesse breit
fn zelle(px: usize) -> (usize, usize) {
    ((px * 54).div_ceil(100), (px * 14).div_ceil(10))
}

pub fn masse(b: usize, h: usize, stufe: Stufe) -> Masse {
    let (zeilen, spalten) = stufe.soll();
    let mut px = 8;
    while px < 600 {
        let (zb, zh) = zelle(px + 1);
        if b / zb < spalten || h / zh < zeilen {
            break;
        }
        px += 1;
    }
    let (zb, zh) = zelle(px);
    Masse { px, zb, zh, spalten: (b / zb).max(1), zeilen: (h / zh).max(1) }
}

pub struct Schrift {
    /// je Schrift, wie gross sie neben der ersten wirkt: Latein, Kyrillisch (Iosevka ist etwas hoeher), Chinesisch
    f: [(fontdue::Font, f32); 3],
    fertig: HashMap<(char, u8, usize), Vec<u8>>,
}

impl Schrift {
    pub fn neu() -> Schrift {
        let lade = |b: &[u8], g: f32| (fontdue::Font::from_bytes(b, fontdue::FontSettings::default()).expect("Schrift"), g);
        let f = [
            lade(include_bytes!("../schrift/ShareTechMono.ttf"), 1.0),
            lade(include_bytes!("../schrift/Kyrillisch.ttf"), 0.96),
            lade(include_bytes!("../schrift/Chinesisch.otf"), 0.96),
        ];
        Schrift { f, fertig: HashMap::new() }
    }

    fn welche(&self, c: char) -> Option<usize> {
        self.f.iter().position(|(f, _)| f.lookup_glyph_index(c) != 0)
    }

    #[cfg(test)]
    pub fn kennt(&self, c: char) -> bool {
        matches!(c, '←' | '→' | '↑' | '↓') || self.welche(c).is_some()
    }

    /// Deckung (0..255) je Punkt der Zelle
    fn bild(&mut self, c: char, teil: u8, m: &Masse) -> &[u8] {
        if self.fertig.len() > 4000 {
            self.fertig.clear();
        }
        let (nr, da) = self.welche(c).map_or((0, false), |n| (n, true));
        let (f, gross) = &self.f[nr];
        self.fertig.entry((c, teil, m.px)).or_insert_with(|| {
            if let Some(b) = selbst(c, m) {
                return b;
            }
            let c = if da { c } else { '?' };
            let (g, p) = f.rasterize(c, m.px as f32 * gross);
            // fremde Schriften sind anders breit: in die Mitte ihrer Zelle(n)
            let ganz = if da && teil > 0 { 2 * m.zb } else { m.zb } as i32;
            let mitte = if nr == 0 { 0 } else { ((ganz as f32 - g.advance_width) / 2.0).round() as i32 };
            let links = if da && teil == 2 { m.zb as i32 } else { 0 };
            let mut b = vec![0u8; m.zb * m.zh];
            // Grundlinie: Oberlaenge 0,885 und Unterlaenge 0,242, der Rest der Zeile halb oben, halb unten
            let px = m.px as f32;
            let grund = ((m.zh as f32 - 1.127 * px) / 2.0 + 0.885 * px).round() as i32;
            for y in 0..g.height {
                for x in 0..g.width {
                    let zx = x as i32 + g.xmin + mitte - links;
                    let zy = grund - g.ymin - g.height as i32 + y as i32;
                    if zx >= 0 && zy >= 0 && (zx as usize) < m.zb && (zy as usize) < m.zh {
                        b[zy as usize * m.zb + zx as usize] = p[y * g.width + x];
                    }
                }
            }
            b
        })
    }
}

/// Linien und Pfeile fehlen in der Schrift
fn selbst(c: char, m: &Masse) -> Option<Vec<u8>> {
    let (b, h) = (m.zb as f32, m.zh as f32);
    let d = (m.px as f32 / 12.0).max(1.0);
    let mitte = (b / 2.0, h / 2.0);
    let im: Box<dyn Fn(f32, f32) -> bool> = match c {
        '│' => Box::new(move |x, _| (x - mitte.0).abs() <= d / 2.0),
        '─' => Box::new(move |_, y| (y - mitte.1).abs() <= d / 2.0),
        '←' | '→' | '↑' | '↓' => {
            let l = b * 0.44; // halbe Laenge
            let k = b * 0.32; // Kopf
            Box::new(move |x, y| {
                let (x, y) = (x - mitte.0, y - mitte.1);
                let (a, q) = match c {
                    '→' => (x, y),
                    '←' => (-x, y),
                    '↓' => (y, x),
                    _ => (-y, x),
                };
                let kopf = a <= l && a >= l - k && q.abs() <= (l - a) * 0.95;
                kopf || (a >= -l && a <= l - k && q.abs() <= d / 2.0)
            })
        }
        _ => return None,
    };
    // 4 x 4 Proben je Punkt, damit die Kanten weich sind
    let mut aus = vec![0u8; m.zb * m.zh];
    for y in 0..m.zh {
        for x in 0..m.zb {
            let n = (0..16).filter(|i| im(x as f32 + (i % 4) as f32 * 0.25 + 0.125, y as f32 + (i / 4) as f32 * 0.25 + 0.125)).count();
            aus[y * m.zb + x] = (n * 255 / 16) as u8;
        }
    }
    Some(aus)
}

fn misch(v: u32, h: u32, a: u32) -> u32 {
    let k = |s: u32| (((v >> s) & 255) * a + ((h >> s) & 255) * (255 - a) + 127) / 255;
    k(16) << 16 | k(8) << 8 | k(0)
}

/// Ein Bildschirm als Punkte (0x00RRGGBB); gemalt wird nur, was sich geaendert hat
pub struct Bild {
    pub b: usize,
    pub h: usize,
    pub punkte: Vec<u32>,
    alt: Option<(Masse, Gitter)>,
}

impl Bild {
    pub fn neu(b: usize, h: usize) -> Bild {
        Bild { b, h, punkte: vec![0; b * h], alt: None }
    }

    /// Gibt den Bereich geaenderter Punktzeilen zurueck
    pub fn male(&mut self, g: &Gitter, m: &Masse, s: &mut Schrift, rand: u32) -> Option<(usize, usize)> {
        let gleich = self.alt.as_ref().is_some_and(|(am, ag)| am == m && ag.b == g.b && ag.h == g.h);
        let (ox, oy) = ((self.b - (g.b * m.zb).min(self.b)) / 2, (self.h - (g.h * m.zh).min(self.h)) / 2);
        let mut von_bis: Option<(usize, usize)> = None;
        if !gleich {
            self.punkte.fill(rand);
            von_bis = Some((0, self.h));
        }
        for zy in 0..g.h {
            // Der Rand (was nicht in ganze Zellen passt) hat links, rechts, oben und unten die Farbe der Zelle daneben
            let enden = |g: &Gitter| (g.zellen[zy * g.b].hinten, g.zellen[(zy + 1) * g.b - 1].hinten);
            let (l, r) = enden(g);
            if !gleich || enden(&self.alt.as_ref().unwrap().1) != (l, r) {
                let von = if zy == 0 { 0 } else { oy + zy * m.zh };
                let bis = if zy + 1 == g.h { self.h } else { (oy + (zy + 1) * m.zh).min(self.h) };
                for y in von..bis {
                    let z = &mut self.punkte[y * self.b..][..self.b];
                    if y < oy || y >= oy + g.h * m.zh {
                        z.fill(l);
                    } else {
                        z[..ox].fill(l);
                        z[(ox + g.b * m.zb).min(self.b)..].fill(r);
                    }
                }
                let (a, e) = von_bis.unwrap_or((von, bis));
                von_bis = Some((a.min(von), e.max(bis)));
            }
            for zx in 0..g.b {
                let z = g.zellen[zy * g.b + zx];
                if gleich && self.alt.as_ref().unwrap().1.zellen[zy * g.b + zx] == z {
                    continue;
                }
                let (x0, y0) = (ox + zx * m.zb, oy + zy * m.zh);
                if x0 + m.zb > self.b || y0 + m.zh > self.h {
                    continue;
                }
                if z.z == ' ' {
                    for y in 0..m.zh {
                        self.punkte[(y0 + y) * self.b + x0..][..m.zb].fill(z.hinten);
                    }
                } else {
                    let bild = s.bild(z.z, z.teil, m);
                    for y in 0..m.zh {
                        let ziel = &mut self.punkte[(y0 + y) * self.b + x0..][..m.zb];
                        for (p, a) in ziel.iter_mut().zip(&bild[y * m.zb..]) {
                            *p = match a {
                                0 => z.hinten,
                                255 => z.vorn,
                                a => misch(z.vorn, z.hinten, *a as u32),
                            };
                        }
                    }
                }
                let (a, e) = von_bis.unwrap_or((y0, y0 + m.zh));
                von_bis = Some((a.min(y0), e.max(y0 + m.zh)));
            }
        }
        self.alt = Some((*m, g.clone()));
        von_bis
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schrift_passt_auf_jeden_bildschirm() {
        for (b, h) in [(640, 480), (800, 600), (1024, 768), (1366, 768), (1600, 900), (1920, 1080), (3440, 1440), (3840, 2160), (7680, 4320), (1080, 1920), (480, 800), (720, 720)] {
            for s in [Stufe::Klein, Stufe::Normal, Stufe::Gross] {
                let m = masse(b, h, s);
                let (z, sp) = s.soll();
                assert!(m.zeilen >= z && m.spalten >= sp || m.px == 8, "{b}x{h} {s:?} {m:?}");
                assert!(m.spalten * m.zb <= b && m.zeilen * m.zh <= h);
                // groesser ginge nicht
                let (zb, zh) = zelle(m.px + 1);
                assert!(b / zb < sp || h / zh < z);
            }
        }
        assert_eq!(masse(3840, 2160, Stufe::Normal).zeilen, 24);
    }

    #[test]
    fn nur_geaendertes_wird_gemalt() {
        let mut s = Schrift::neu();
        let m = masse(1024, 768, Stufe::Normal);
        let mut g = Gitter::neu(m.spalten, m.zeilen, 0xffffff, 0);
        let mut b = Bild::neu(1024, 768);
        assert_eq!(b.male(&g, &m, &mut s, 0), Some((0, 768)));
        assert_eq!(b.male(&g, &m, &mut s, 0), None);
        g.text(3, 5, 99, "Ä→", 0xffffff);
        let (a, e) = b.male(&g, &m, &mut s, 0).unwrap();
        assert_eq!(e - a, m.zh);
        assert!(b.punkte.iter().any(|p| *p == 0xffffff));
    }

    /// Nach jedem Wechsel dasselbe Bild wie frisch gemalt, auch am Rand
    #[test]
    fn kein_rest_am_rand() {
        let mut s = Schrift::neu();
        let m = masse(1601, 911, Stufe::Normal);
        let mut b = Bild::neu(1601, 911);
        for i in 0..40usize {
            let mut g = Gitter::neu(m.spalten, m.zeilen, 0xffffff, 0x10);
            g.flaeche(0, i * 7 % m.zeilen, m.spalten - i % 2, 1, 0x2000 + i as u32);
            g.text(i, i * 5 % m.zeilen, 99, "Text", 0xffffff);
            b.male(&g, &m, &mut s, 0);
            let mut frisch = Bild::neu(1601, 911);
            frisch.male(&g, &m, &mut s, 0);
            assert!(b.punkte == frisch.punkte, "{i}");
        }
    }

    #[test]
    fn abschneiden() {
        let mut g = Gitter::neu(8, 2, 1, 0);
        g.text(1, 0, 6, "abcdefgh", 1);
        g.text(0, 1, 8, "a\u{1b}[b", 1);
        assert_eq!(g.als_text(), " abcd…\na [b");
        let mut g = Gitter::neu(8, 4, 1, 0);
        g.text(0, 0, 8, "链链链链", 1);
        g.text(0, 1, 7, "链链链链", 1);
        g.text(0, 2, 6, "链链链链", 1);
        g.text(1, 3, 2, "链", 1);
        assert_eq!(g.als_text(), "链链链链\n链链链…\n链链…\n …");
        assert_eq!((g.zellen[0].teil, g.zellen[1].teil), (1, 2));
    }
}
