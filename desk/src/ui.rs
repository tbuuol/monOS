//! Was auf dem Schirm steht und was die Tasten tun. Reine Logik ohne Geraete: Tasten und Antworten des Helfers rein,
//! Auftraege (`raus`) und ein Gitter raus. Schalten kann nur der Helfer (helfer.rs), hier wird nur gefragt.

use crate::gitter::{breite, zb, Gitter, Stufe};
use crate::sprache::{self, t};
use crate::taste::Taste;
use crate::tf;
use serde_json::{json, Value};
use std::cell::Cell;

const GRUND: u32 = 0x041c28;
const LEISTE: u32 = 0x07293a;
const LINIE: u32 = 0x1a6a85;
const TEXT: u32 = 0xcdeef8;
const LEISE: u32 = 0x8fc3d4;
const HELL: u32 = 0x7fe6ff;
const WAHL: u32 = 0x124a5e;
const WEISS: u32 = 0xffffff;
const ORANGE: u32 = 0xffb454;
const DUNKEL: u32 = 0x2b1700;

const BEREICHE: [&str; 6] = ["Übersicht", "Ketten", "Dienste", "Netz", "Protokoll", "System"];

#[derive(Clone, PartialEq, Debug)]
enum Tat {
    Nichts,
    /// Rueckfrage, dann dieser Auftrag
    Frage(Vec<String>, Value),
    /// Kette: aus, lokal, geliehen (die Zeile des Helfers)
    Wahl(Value),
    /// Auftrag ohne Rueckfrage (nur Ansicht: Schriftgroesse, Tastatur)
    Sofort(Value),
    Protokoll(&'static str, &'static str),
    Pin,
    Wlan,
}

struct Zeile {
    name: String,
    wert: String,
    gut: bool,
    tat: Tat,
}

fn zeile(name: &str, wert: &str) -> Zeile {
    Zeile { name: name.into(), wert: wert.into(), gut: true, tat: Tat::Nichts }
}

#[derive(Clone, PartialEq, Debug)]
enum PinWeg {
    /// PIN pruefen, danach diesen Auftrag noch einmal schicken
    Pruefen(Value),
    Neu,
    NochMal(String),
}

enum Fenster {
    Frage(Vec<String>, Value),
    Pin { weg: PinWeg, eingabe: String, hinweis: String },
    PinWahl(usize),
    /// die Kette (Zeile des Helfers), gewaehlte Stelle
    Wahl(Value, usize),
    Wlan { name: Option<String>, eingabe: String, hinweis: String },
    Protokoll { was: &'static str, titel: &'static str, zeilen: Vec<String>, hoch: usize },
    Hilfe,
}

pub struct App {
    stand: Value,
    bereich: usize,
    reihe: usize,
    im_nav: bool,
    fenster: Option<Fenster>,
    meldung: String,
    meldung_nr: u64,
    /// Auftraege an den Helfer
    pub raus: Vec<Value>,
    /// wie weit das Protokoll hoechstens zurueckgeht (merkt sich das letzte Malen)
    hoechstens: Cell<usize>,
    seite: Cell<usize>,
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// Text in Zeilen von hoechstens `b` Zellen, moeglichst an Leerzeichen; Chinesisch bricht ueberall, nur nicht vor einem Satzzeichen
fn umbruch(t: &str, b: usize) -> Vec<String> {
    let b = b.max(2);
    let mut aus = vec![];
    let mut z = String::new();
    let mut n = 0;
    for wort in t.split(' ') {
        let w = breite(wort);
        // ein Wort aus doppelt breiten Zeichen faengt in der angefangenen Zeile an
        if n >= b || n > 0 && n + 1 + w > b && wort.chars().next().is_none_or(|c| zb(c) == 1) {
            aus.push(std::mem::take(&mut z));
            n = 0;
        } else if n > 0 {
            z.push(' ');
            n += 1;
        }
        for c in wort.chars() {
            if n + zb(c) > b {
                let mit = if "。，、？！：）”".contains(c) && z.chars().count() > 1 { z.pop() } else { None };
                aus.push(std::mem::take(&mut z));
                z.extend(mit);
                n = breite(&z);
            }
            z.push(c);
            n += zb(c);
        }
    }
    aus.push(z);
    aus
}

/// 20261230.1659-f69ce0b+swapfaucet -> swapfaucet vom 30.12.2026
fn version(v: &str) -> String {
    match v.split_once('+') {
        Some((d, n)) if d.len() > 8 && d.is_ascii() && d[..8].bytes().all(|c| c.is_ascii_digit()) => {
            let z = |x: &str| x.parse::<u32>().unwrap_or(0);
            tf!("{0} vom {1}", n, sprache::tag(Some(z(&d[..4]) as i64), z(&d[4..6]), z(&d[6..8])))
        }
        _ => v.into(),
    }
}

impl App {
    pub fn neu() -> App {
        App {
            stand: Value::Null,
            bereich: 0,
            reihe: 0,
            im_nav: true,
            fenster: None,
            meldung: String::new(),
            meldung_nr: 0,
            raus: vec![],
            hoechstens: Cell::new(0),
            seite: Cell::new(10),
        }
    }

    pub fn stufe(&self) -> Stufe {
        Stufe::lies(s(&self.stand, "schrift"))
    }

    fn zeilen(&self) -> Vec<Zeile> {
        let v = &self.stand;
        let mut z = vec![];
        let leer = vec![];
        let liste = |k: &str| v[k].as_array().unwrap_or(&leer).clone();
        match self.bereich {
            0 => {
                z.push(zeile(t("Netz"), s(v, "netz_kurz")));
                z.push(match v["mesh"].as_u64() {
                    Some(1) => zeile(t("Mesh"), t("1 Verbindung")),
                    Some(n) => Zeile { gut: n > 0, ..zeile(t("Mesh"), &tf!("{0} Verbindungen", n)) },
                    None => Zeile { gut: false, ..zeile(t("Mesh"), t("aus")) },
                });
                let k = liste("ketten");
                let zahl = |f: &str| k.iter().filter(|x| x[f] == true).count();
                let (an, soll, alle) = (zahl("ok"), zahl("soll"), k.len());
                let wert = if alle == 0 { t("keine").into() } else { tf!("{0} von {1} laufen", an, alle) };
                z.push(Zeile { gut: an >= soll, ..zeile(t("Ketten"), &wert) });
                match v["stake"].as_str() {
                    Some("an") => z.push(zeile(t("Kotia-Staking"), t("an"))),
                    Some(x) => z.push(Zeile { gut: false, ..zeile(t("Kotia-Staking"), if x == "aus" { t("aus") } else { t("steht") }) }),
                    None => {}
                }
                let schlecht: Vec<_> = liste("dienste").iter().filter(|d| d["ok"] != true).map(|d| s(d, "name").to_string()).collect();
                z.push(match schlecht.len() {
                    0 => zeile(t("Dienste"), t("alle laufen")),
                    _ => Zeile { gut: false, ..zeile(t("Dienste"), &tf!("steht: {0}", schlecht.join(", "))) },
                });
                for p in liste("platten") {
                    z.push(Zeile { gut: p["ok"] == true, ..zeile(s(&p, "name"), s(&p, "text")) });
                }
                z.push(zeile(t("Arbeitsspeicher"), s(v, "ram")));
                z.push(zeile(t("OS"), &format!("{} · Slot {}", version(s(v, "version")), s(v, "slot"))));
                z.push(zeile(t("Läuft seit"), s(v, "seit")));
                if v["ram_nur"] == true {
                    z.push(Zeile { gut: false, ..zeile(t("Daten"), t("nur im RAM, nach dem Neustart weg")) });
                }
                if v["stick"] == true {
                    z.push(Zeile { gut: false, ..zeile(t("Vom Stick"), t("installieren per SSH: monos-install list")) });
                }
            }
            1 => {
                for k in liste("ketten") {
                    let tat = if k["arbeitet"] == true { Tat::Nichts } else { Tat::Wahl(json!({"key": k["key"], "name": k["name"], "ist": k["ist"], "wahl": k["wahl"]})) };
                    // aus ist gewollt, kein Fehler
                    z.push(Zeile { name: s(&k, "name").into(), wert: s(&k, "text").into(), gut: k["ok"] == true || k["soll"] != true && k["arbeitet"] != true, tat });
                }
                if z.is_empty() {
                    z.push(zeile(t("Nichts eingerichtet"), ""));
                }
            }
            2 => {
                for d in liste("dienste") {
                    let an = d["an"] == true;
                    let name = s(&d, "name");
                    let mut f = vec![if an { tf!("{0} ausschalten?", name) } else { tf!("{0} einschalten?", name) }];
                    let warn = s(&d, if an { "warn_aus" } else { "warn_an" });
                    if !warn.is_empty() {
                        f.push(warn.into());
                    }
                    let fest = d["fest"] == true || d["arbeitet"] == true;
                    z.push(Zeile {
                        name: name.into(),
                        wert: s(&d, "text").into(),
                        gut: d["ok"] == true,
                        tat: if fest { Tat::Nichts } else { Tat::Frage(f, json!({"op": "tu", "was": "dienst", "key": d["key"], "an": !an})) },
                    });
                }
                if z.is_empty() {
                    z.push(zeile(t("Nichts eingerichtet"), ""));
                }
            }
            3 => {
                for n in liste("netz") {
                    z.push(Zeile { gut: n["ok"] == true, ..zeile(s(&n, "name"), s(&n, "text")) });
                }
                if v["wlan_da"] == true {
                    if let Some(rest) = v["wlan_offen"].as_u64() {
                        z.push(Zeile {
                            name: t("WLAN behalten").into(),
                            wert: tf!("noch {0} Sekunden, dann zurück", rest),
                            gut: false,
                            tat: Tat::Frage(vec![t("Neues WLAN behalten?").into()], json!({"op": "tu", "was": "wlan_ok"})),
                        });
                    } else {
                        z.push(Zeile { tat: Tat::Wlan, ..zeile(t("WLAN"), t("einrichten …")) });
                    }
                }
            }
            4 => {
                for (was, titel) in [("ketten", "Ketten"), ("admin", "Admin"), ("mesh", "Mesh"), ("system", "System")] {
                    z.push(Zeile { tat: Tat::Protokoll(was, titel), ..zeile(t(titel), t("letzte Meldungen lesen")) });
                }
            }
            _ => {
                z.push(zeile(t("Version"), &version(s(v, "version"))));
                let weg = t("Seite, Spiel und Ketten sind einige Minuten weg. Der Miner ist danach aus.");
                if let Some(w) = v["wartet"].as_str() {
                    z.push(Zeile { gut: false, ..zeile(t("Update wartet"), &tf!("{0}, kommt beim Neustart", version(w))) });
                }
                if let Some(a) = v["alt"].as_str().map(version) {
                    z.push(Zeile {
                        tat: Tat::Frage(vec![t("Vorheriges OS nehmen und neu starten?").into(), format!("{a}. {weg}")], json!({"op": "tu", "was": "zurueck"})),
                        ..zeile(t("Vorheriges OS"), &a)
                    });
                }
                let (sprache, naechste) = sprache::name_und_naechste();
                z.push(Zeile { tat: Tat::Sofort(json!({"op": "einst", "sprache": naechste})), ..zeile(t("Sprache"), sprache) });
                let st = self.stufe();
                z.push(Zeile {
                    tat: Tat::Sofort(json!({"op": "einst", "schrift": st.naechste().name()})),
                    ..zeile(t("Schriftgröße"), match st {
                        Stufe::Klein => t("klein"),
                        Stufe::Normal => t("normal"),
                        Stufe::Gross => t("groß"),
                    })
                });
                let de = s(v, "tastatur") != "us";
                z.push(Zeile { tat: Tat::Sofort(json!({"op": "einst", "tastatur": if de { "us" } else { "de" }})), ..zeile(t("Tastatur"), if de { t("deutsch") } else { t("englisch") }) });
                z.push(Zeile { tat: Tat::Pin, ..zeile(t("PIN"), if v["pin"] == true { t("an") } else { t("aus, jeder hier kann schalten") }) });
                z.push(Zeile { tat: Tat::Frage(vec![t("Box neu starten?").into(), weg.into()], json!({"op": "tu", "was": "neustart"})), ..zeile(t("Neu starten"), "") });
                let aus = t("Danach geht sie nur noch am Gerät selbst wieder an.");
                z.push(Zeile { tat: Tat::Frage(vec![t("Box ausschalten?").into(), aus.into()], json!({"op": "tu", "was": "aus"})), ..zeile(t("Ausschalten"), "") });
            }
        }
        z
    }

    /// Eine Nachricht des Helfers
    pub fn antwort(&mut self, v: Value) {
        if v["op"] == "stand" {
            if let Some(x) = v["sprache"].as_str() {
                sprache::setze(x);
            }
            let nr = v["meldung_nr"].as_u64().unwrap_or(0);
            if nr != self.meldung_nr {
                self.meldung_nr = nr;
                self.meldung = s(&v, "meldung").into();
            }
            self.stand = v;
            self.reihe = self.reihe.min(self.zeilen().len().saturating_sub(1));
            return;
        }
        let zu = v["zu"].clone();
        if v["pin"] == true {
            // gesperrt: PIN holen, danach denselben Auftrag noch einmal
            self.fenster = Some(Fenster::Pin { weg: PinWeg::Pruefen(zu), eingabe: String::new(), hinweis: String::new() });
        } else if zu["op"] == "pin" {
            if let Some(Fenster::Pin { weg: PinWeg::Pruefen(ziel), eingabe, hinweis }) = &mut self.fenster {
                if v["ok"] == true {
                    let ziel = ziel.clone();
                    self.fenster = None;
                    if ziel["op"] == "pin_wahl" {
                        self.fenster = Some(Fenster::PinWahl(0));
                    } else {
                        self.raus.push(ziel);
                    }
                } else {
                    eingabe.clear();
                    *hinweis = s(&v, "fehler").into();
                }
            }
        } else if let Some(f) = v["fehler"].as_str() {
            self.meldung = f.into();
        } else if zu["op"] == "protokoll" {
            let neu: Vec<String> = v["zeilen"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let (was, titel) = match s(&zu, "was") {
                "ketten" => ("ketten", "Ketten"),
                "admin" => ("admin", "Admin"),
                "mesh" => ("mesh", "Mesh"),
                _ => ("system", "System"),
            };
            match &mut self.fenster {
                Some(Fenster::Protokoll { was: w, zeilen, .. }) if *w == was => *zeilen = neu,
                None => self.fenster = Some(Fenster::Protokoll { was, titel, zeilen: neu, hoch: 0 }),
                _ => {}
            }
        } else if let Some(m) = v["meldung"].as_str() {
            self.meldung = m.into();
        }
    }

    /// Alle paar Sekunden: ein offenes Protokoll am Ende nachladen (wer zurueckblaettert, liest in Ruhe)
    pub fn takt(&mut self) {
        if let Some(Fenster::Protokoll { was, hoch: 0, .. }) = &self.fenster {
            self.raus.push(json!({"op": "protokoll", "was": was, "still": true}));
        }
    }

    pub fn taste(&mut self, t: Taste) {
        if self.stand["system"].is_string() {
            return; // die Box faehrt gerade herunter
        }
        self.meldung.clear();
        match self.fenster.take() {
            None => self.taste_haupt(t),
            Some(f) => self.fenster = self.taste_fenster(f, t),
        }
    }

    fn taste_haupt(&mut self, t: Taste) {
        let n = self.zeilen().len();
        match t {
            Taste::Zeichen(c @ '1'..='6') => (self.bereich, self.reihe, self.im_nav) = (c as usize - '1' as usize, 0, true),
            Taste::Zeichen('?') => self.fenster = Some(Fenster::Hilfe),
            Taste::Auf | Taste::Ab if self.im_nav => {
                let d = if t == Taste::Ab { 1 } else { BEREICHE.len() - 1 };
                (self.bereich, self.reihe) = ((self.bereich + d) % BEREICHE.len(), 0);
            }
            Taste::Auf if n > 0 => self.reihe = (self.reihe + n - 1) % n,
            Taste::Ab if n > 0 => self.reihe = (self.reihe + 1) % n,
            Taste::Pos1 | Taste::BildAuf => self.reihe = 0,
            Taste::Ende | Taste::BildAb => self.reihe = n.saturating_sub(1),
            Taste::Links | Taste::Esc => self.im_nav = true,
            Taste::Rechts => self.im_nav = false,
            Taste::Enter if self.im_nav => self.im_nav = false,
            Taste::Enter => {
                let Some(z) = self.zeilen().into_iter().nth(self.reihe) else { return };
                match z.tat {
                    Tat::Nichts => {}
                    Tat::Frage(f, a) => self.fenster = Some(Fenster::Frage(f, a)),
                    Tat::Wahl(k) => {
                        // der Zeiger steht auf dem, was ist: ein zweites Enter aendert nichts
                        let r = k["wahl"].as_array().and_then(|w| w.iter().position(|x| x["nach"] == k["ist"])).unwrap_or(0);
                        self.fenster = Some(Fenster::Wahl(k, r));
                    }
                    Tat::Sofort(a) => self.raus.push(a),
                    Tat::Protokoll(was, _) => self.raus.push(json!({"op": "protokoll", "was": was})),
                    Tat::Pin if self.stand["pin"] == true => {
                        let weg = PinWeg::Pruefen(json!({"op": "pin_wahl"}));
                        self.fenster = Some(Fenster::Pin { weg, eingabe: String::new(), hinweis: String::new() });
                    }
                    Tat::Pin => self.fenster = Some(Fenster::Pin { weg: PinWeg::Neu, eingabe: String::new(), hinweis: String::new() }),
                    Tat::Wlan => self.fenster = Some(Fenster::Wlan { name: None, eingabe: String::new(), hinweis: String::new() }),
                }
            }
            _ => {}
        }
    }

    fn taste_fenster(&mut self, mut f: Fenster, t: Taste) -> Option<Fenster> {
        if t == Taste::Esc {
            return None;
        }
        match &mut f {
            Fenster::Frage(_, a) => {
                if t == Taste::Enter {
                    self.raus.push(a.clone());
                    return None;
                }
            }
            Fenster::Pin { weg, eingabe, hinweis } => match t {
                Taste::Zeichen(c) if c.is_ascii_digit() && eingabe.len() < 12 => {
                    hinweis.clear();
                    eingabe.push(c);
                }
                Taste::Rueck => {
                    eingabe.pop();
                }
                Taste::Enter if !eingabe.is_empty() => {
                    let e = std::mem::take(eingabe);
                    match weg {
                        PinWeg::Pruefen(_) => self.raus.push(json!({"op": "pin", "pin": e})),
                        PinWeg::Neu if e.len() < 4 => *hinweis = sprache::t("Mindestens 4 Ziffern.").into(),
                        PinWeg::Neu => *weg = PinWeg::NochMal(e),
                        PinWeg::NochMal(erst) if *erst == e => {
                            self.raus.push(json!({"op": "pin_neu", "pin": e}));
                            return None;
                        }
                        PinWeg::NochMal(_) => {
                            *hinweis = sprache::t("Die beiden waren verschieden. Bitte von vorn.").into();
                            *weg = PinWeg::Neu;
                        }
                    }
                }
                _ => {}
            },
            Fenster::PinWahl(r) => match t {
                Taste::Auf | Taste::Ab => *r = 1 - *r,
                Taste::Enter if *r == 0 => return Some(Fenster::Pin { weg: PinWeg::Neu, eingabe: String::new(), hinweis: String::new() }),
                Taste::Enter => {
                    self.raus.push(json!({"op": "pin_neu", "pin": ""}));
                    return None;
                }
                _ => {}
            },
            Fenster::Wahl(k, r) => {
                let n = k["wahl"].as_array().map_or(0, |w| w.len()).max(1);
                match t {
                    Taste::Auf => *r = (*r + n - 1) % n,
                    Taste::Ab => *r = (*r + 1) % n,
                    Taste::Links => return None,
                    Taste::Enter => {
                        let nach = &k["wahl"][*r]["nach"];
                        if nach.is_string() && *nach != k["ist"] {
                            self.raus.push(json!({"op": "tu", "was": "kette", "key": k["key"], "nach": nach}));
                        }
                        return None;
                    }
                    _ => {}
                }
            }
            Fenster::Wlan { name, eingabe, hinweis } => match t {
                Taste::Zeichen(c) if !c.is_control() && eingabe.len() + c.len_utf8() <= if name.is_some() { 63 } else { 32 } => {
                    hinweis.clear();
                    eingabe.push(c);
                }
                Taste::Rueck => {
                    eingabe.pop();
                }
                Taste::Enter => match name {
                    None if eingabe.is_empty() => *hinweis = sprache::t("Bitte den Namen des WLANs eingeben.").into(),
                    None => *name = Some(std::mem::take(eingabe)),
                    Some(_) if !eingabe.is_empty() && eingabe.len() < 8 => *hinweis = sprache::t("Mindestens 8 Zeichen, oder leer für ein offenes Netz.").into(),
                    Some(n) => {
                        self.raus.push(json!({"op": "tu", "was": "wlan", "name": n, "wort": eingabe}));
                        return None;
                    }
                },
                _ => {}
            },
            Fenster::Protokoll { hoch, .. } => {
                let (max, seite) = (self.hoechstens.get(), self.seite.get().saturating_sub(1).max(1));
                *hoch = match t {
                    Taste::Auf => *hoch + 1,
                    Taste::Ab => hoch.saturating_sub(1),
                    Taste::BildAuf => *hoch + seite,
                    Taste::BildAb => hoch.saturating_sub(seite),
                    Taste::Pos1 => max,
                    Taste::Ende => 0,
                    Taste::Links => return None,
                    _ => *hoch,
                }
                .min(max);
            }
            Fenster::Hilfe => return None,
        }
        Some(f)
    }

    /// Alles auf ein Gitter dieser Groesse
    pub fn male(&self, b: usize, h: usize, uhr: &str) -> Gitter {
        let mut g = Gitter::neu(b, h, TEXT, GRUND);
        if h < 6 || b < 12 {
            return g;
        }
        g.flaeche(0, 0, b, TEXT, LEISTE);
        let w = breite(uhr);
        g.text(1, 0, b.saturating_sub(w + 2), &format!("monOS · {}", s(&self.stand, "host")), WEISS);
        g.text(b.saturating_sub(w + 1), 0, b, uhr, LEISE);
        g.flaeche(0, h - 1, b, TEXT, LEISTE);
        if let Some(x) = self.stand["system"].as_str() {
            for (i, z) in umbruch(x, b - 4).iter().enumerate() {
                g.text(2, h / 3 + i, b - 1, z, WEISS);
            }
            return g;
        }
        if self.stand.is_null() {
            g.text(2, h / 3, b, t("Einen Moment …"), LEISE);
            return g;
        }
        // Fragen und Meldungen stehen unten ueber der Tastenzeile
        let (unten, farbe) = self.unten(b);
        let y0 = h - 1 - unten.len().min(h - 4);
        for (i, z) in unten.iter().take(h - 4).enumerate() {
            g.flaeche(0, y0 + i, b, farbe.1, farbe.0);
            g.text(1, y0 + i, b - 1, z, farbe.1);
        }
        // passt nicht alles, faellt das Bekannteste vorn weg
        let mut tasten = self.tasten();
        while breite(tasten) + 2 > b {
            let Some((_, r)) = tasten.split_once("   ") else { break };
            tasten = r;
        }
        g.text(1, h - 1, b - 1, tasten, LEISE);

        let (mut x, mut y) = (1, 2);
        match &self.fenster {
            Some(Fenster::Protokoll { titel, zeilen, hoch, .. }) => {
                g.text(1, 1, b - 1, &tf!("Protokoll: {0}", t(titel)), HELL);
                let alle: Vec<String> = zeilen.iter().flat_map(|z| umbruch(z, b - 2)).collect();
                let platz = y0.saturating_sub(2).max(1);
                self.seite.set(platz);
                self.hoechstens.set(alle.len().saturating_sub(platz));
                let bis = alle.len() - (*hoch).min(self.hoechstens.get());
                for (i, z) in alle[bis.saturating_sub(platz)..bis].iter().enumerate() {
                    g.text(1, 2 + i, b - 1, z, TEXT);
                }
                if alle.is_empty() {
                    g.text(1, 2, b - 1, t("Keine Meldungen."), LEISE);
                }
                return g;
            }
            Some(Fenster::Hilfe) => {
                let hilfe = [
                    t("1 bis 6: Bereich wechseln"),
                    t("↑ ↓: wählen"),
                    t("→ oder Enter: Bereich öffnen"),
                    t("Enter: ändern, danach kommt eine Rückfrage"),
                    t("← oder Esc: zurück"),
                    t("Bild auf, Bild ab: im Protokoll blättern"),
                    "",
                    t("Nach 10 Minuten geht der Bildschirm aus. Die nächste Taste weckt ihn nur auf."),
                    t("PIN vergessen: per SSH die Datei /state/desk/pin löschen."),
                ];
                g.text(1, 1, b - 1, t("Hilfe"), HELL);
                for z in hilfe.iter().flat_map(|z| umbruch(z, b - 2)) {
                    if y < y0 {
                        g.text(1, y, b - 1, &z, TEXT);
                    }
                    y += 1;
                }
                return g;
            }
            _ => {}
        }
        let punkt = |i: usize| format!("{} {}", i + 1, t(BEREICHE[i]));
        if b >= 60 {
            for (i, zy) in (0..BEREICHE.len()).zip(y..y0) {
                if i == self.bereich {
                    let f = if self.im_nav { (GRUND, HELL) } else { (WEISS, WAHL) };
                    g.flaeche(0, zy, 15, f.0, f.1);
                    g.text(1, zy, 15, &punkt(i), f.0);
                } else {
                    g.text(1, zy, 15, &punkt(i), TEXT);
                }
            }
            for zy in 1..y0 {
                g.text(15, zy, 16, "│", LINIE);
            }
            x = 17;
        } else {
            // schmal: die Bereiche oben, so viele je Zeile wie passen
            let (mut nx, mut ny) = (0, 1);
            for i in 0..BEREICHE.len() {
                let p = punkt(i);
                let w = breite(&p) + 2;
                if nx + w > b {
                    (nx, ny) = (0, ny + 1);
                }
                let mut f = TEXT;
                if i == self.bereich {
                    let (v, h) = if self.im_nav { (GRUND, HELL) } else { (WEISS, WAHL) };
                    g.flaeche(nx, ny, nx + w, v, h);
                    f = v;
                }
                g.text(nx + 1, ny, b, &p, f);
                nx += w;
            }
            g.text(0, ny + 1, b, &"─".repeat(b), LINIE);
            y = ny + 2;
        }
        let z = self.zeilen();
        let platz = y0.saturating_sub(y).max(1);
        // die gewaehlte Zeile bleibt in der Mitte, wenn nicht alles passt
        let ab = self.reihe.saturating_sub(platz / 2).min(z.len().saturating_sub(platz));
        let breit = (z.iter().map(|z| breite(&z.name)).max().unwrap_or(0) + 2).min((b - x) / 2);
        for (i, z) in z.iter().enumerate().skip(ab).take(platz) {
            let zy = y + i - ab;
            if zy >= y0 {
                break;
            }
            let hell = !self.im_nav && i == self.reihe;
            if hell {
                g.flaeche(x - 1, zy, b, WEISS, WAHL);
            }
            g.text(x, zy, x + breit - 1, &z.name, if hell { WEISS } else { TEXT });
            g.text(x + breit, zy, b - 1, &z.wert, if !z.gut { ORANGE } else if hell { WEISS } else { LEISE });
        }
        if ab > 0 {
            g.text(b - 1, y, b, "↑", HELL);
        }
        if ab + platz < z.len() {
            g.text(b - 1, y0 - 1, b, "↓", HELL);
        }
        g
    }

    fn unten(&self, b: usize) -> (Vec<String>, (u32, u32)) {
        let orange = (ORANGE, DUNKEL);
        let um = |l: &[String]| l.iter().filter(|z| !z.is_empty()).flat_map(|z| umbruch(z, b - 2)).collect::<Vec<_>>();
        let punkte = |e: &str| format!("{}_", "*".repeat(e.chars().count()));
        match &self.fenster {
            Some(Fenster::Frage(f, _)) => (um(f), orange),
            Some(Fenster::Pin { weg, eingabe, hinweis }) => {
                let e = punkte(eingabe);
                let frage = match weg {
                    PinWeg::Pruefen(_) => tf!("PIN: {0}", e),
                    PinWeg::Neu => tf!("Neue PIN, 4 bis 12 Ziffern: {0}", e),
                    PinWeg::NochMal(_) => tf!("Noch einmal zur Sicherheit: {0}", e),
                };
                (um(&[hinweis.clone(), frage]), orange)
            }
            Some(Fenster::PinWahl(r)) => {
                let m = |i: usize| if *r == i { "→ " } else { "  " };
                (vec![format!("{}{}", m(0), t("PIN ändern")), format!("{}{}", m(1), t("PIN entfernen"))], orange)
            }
            Some(Fenster::Wahl(k, r)) => {
                let mut z = vec![format!("{}:", s(k, "name"))];
                for (i, x) in k["wahl"].as_array().into_iter().flatten().enumerate() {
                    let wort = match s(x, "nach") {
                        "lokal" => t("lokal, eigener Knoten"),
                        "geliehen" => t("geliehen, von anderen Arcades"),
                        _ => t("aus"),
                    };
                    z.push(format!("{}{}", if i == *r { "→ " } else { "  " }, if x["nach"] == k["ist"] { tf!("{0} (jetzt)", wort) } else { wort.into() }));
                }
                let x = &k["wahl"][*r];
                if x["nach"] != k["ist"] {
                    z.extend(um(&[s(x, "warn").into()]));
                }
                (z, orange)
            }
            Some(Fenster::Wlan { name, eingabe, hinweis }) => {
                let frage = match name {
                    None => tf!("Name des WLANs: {0}", format!("{eingabe}_")),
                    Some(n) => tf!("Passwort für „{0}“ (leer = offenes Netz): {1}", n, punkte(eingabe)),
                };
                (um(&[hinweis.clone(), frage]), orange)
            }
            _ if !self.meldung.is_empty() => (um(&[self.meldung.clone()]), (WAHL, WEISS)),
            _ => (vec![], orange),
        }
    }

    fn tasten(&self) -> &'static str {
        match &self.fenster {
            Some(Fenster::Frage(..)) => t("Enter Ja   Esc Nein"),
            Some(Fenster::Pin { .. }) | Some(Fenster::Wlan { .. }) => t("Enter weiter   Esc abbrechen"),
            Some(Fenster::PinWahl(_) | Fenster::Wahl(..)) => t("↑↓ wählen   Enter nehmen   Esc zurück"),
            Some(Fenster::Protokoll { .. }) => t("↑↓ blättern   Ende neueste   Esc zurück"),
            Some(Fenster::Hilfe) => t("Esc zurück"),
            None if self.im_nav => t("1-6 Bereich   → öffnen   ? Hilfe"),
            None if self.zeilen().get(self.reihe).is_some_and(|z| z.tat != Tat::Nichts) => t("↑↓ wählen   Enter ändern   ← zurück"),
            None => t("↑↓ wählen   ← zurück   ? Hilfe"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn stand() -> Value {
        json!({
            "op": "stand", "host": "monos", "version": "20261230.1659-f69ce0b+test", "slot": "A", "pin": false, "schrift": "normal", "tastatur": "de",
            "netz_kurz": "192.168.1.2", "mesh": 9, "stake": "an", "ram": "3,1 von 23,0 GB", "seit": "2 Stunden", "alt": "20261229.2113-f69ce0b+alt",
            "platten": [{"name": "Speicher", "text": "28 % belegt", "ok": true}],
            "netz": [{"name": "Kabel", "text": "verbunden", "ok": true}],
            "ketten": [{"key": "kotia", "name": "Kotia", "ist": "lokal", "soll": true, "ok": true, "text": "lokal · 1.568.706", "wahl": [{"nach": "aus", "warn": "Das Staking steht dann."}, {"nach": "lokal", "warn": ""}]},
                       {"key": "ltcmain", "name": "Litecoin", "ist": "aus", "soll": false, "ok": false, "text": "aus", "wahl": [{"nach": "aus", "warn": ""}, {"nach": "lokal", "warn": ""}]},
                       {"key": "@arctest", "name": "ARCADE", "ist": "lokal", "soll": true, "ok": true, "text": "lokal · 26.020", "wahl": [{"nach": "aus", "warn": "Namen gehen nicht."}, {"nach": "lokal", "warn": ""}, {"nach": "geliehen", "warn": "Namen bleiben stehen."}]}],
            "dienste": [{"key": "web", "name": "Webseite", "an": true, "soll": true, "ok": true, "text": "läuft"},
                        {"key": "chaind", "name": "Ketten-Programm", "an": true, "soll": true, "ok": true, "fest": true, "text": "läuft"}],
        })
    }

    fn app() -> App {
        let mut a = App::neu();
        a.antwort(stand());
        a
    }

    fn tippe(a: &mut App, t: &str) {
        for c in t.chars() {
            a.taste(match c {
                '>' => Taste::Rechts,
                '<' => Taste::Links,
                'v' => Taste::Ab,
                '^' => Taste::Auf,
                '\n' => Taste::Enter,
                '!' => Taste::Esc,
                c => Taste::Zeichen(c),
            });
        }
    }

    #[test]
    fn schalten_nur_nach_rueckfrage() {
        let mut a = app();
        let bild = |a: &App| a.male(80, 24, "").als_text();
        tippe(&mut a, "3>\n");
        assert!(a.raus.is_empty() && bild(&a).contains("Webseite ausschalten?") && bild(&a).contains("Enter Ja"), "{}", bild(&a));
        tippe(&mut a, "!");
        assert!(a.raus.is_empty() && a.fenster.is_none());
        tippe(&mut a, "\n\n");
        assert_eq!(a.raus.pop(), Some(json!({"op": "tu", "was": "dienst", "key": "web", "an": false})));
        // Ketten: die Auswahl steht auf dem, was ist, zweimal Enter aendert nichts
        tippe(&mut a, "2>\n");
        let t = bild(&a);
        assert!(t.contains("→ lokal, eigener Knoten (jetzt)") && t.contains("  aus") && !t.contains("Staking steht") && !t.contains("geliehen"), "{t}");
        tippe(&mut a, "\n");
        assert!(a.raus.is_empty() && a.fenster.is_none());
        tippe(&mut a, "\n^");
        assert!(bild(&a).contains("→ aus") && bild(&a).contains("Das Staking steht dann."), "{}", bild(&a));
        tippe(&mut a, "!v\nv\n");
        assert_eq!(a.raus.pop(), Some(json!({"op": "tu", "was": "kette", "key": "ltcmain", "nach": "lokal"})));
        tippe(&mut a, "v\nv");
        assert!(bild(&a).contains("→ geliehen, von anderen Arcades") && bild(&a).contains("Namen bleiben stehen."), "{}", bild(&a));
        tippe(&mut a, "\n");
        assert_eq!(a.raus.pop(), Some(json!({"op": "tu", "was": "kette", "key": "@arctest", "nach": "geliehen"})));
        tippe(&mut a, "3>v\n\n");
        assert!(a.raus.is_empty(), "feste Dienste sind nur Anzeige");
    }

    #[test]
    fn gesperrt_fragt_nach_der_pin_und_schickt_noch_einmal() {
        let mut a = app();
        tippe(&mut a, "3>\n\n");
        let auftrag = a.raus.pop().unwrap();
        a.antwort(json!({"op": "antwort", "zu": auftrag, "pin": true}));
        tippe(&mut a, "12x34");
        let t = a.male(80, 24, "").als_text();
        assert!(t.contains("PIN: ****_") && !t.contains("1234"), "{t}");
        tippe(&mut a, "\n");
        assert_eq!(a.raus.pop().unwrap(), json!({"op": "pin", "pin": "1234"}));
        a.antwort(json!({"op": "antwort", "zu": {"op": "pin"}, "fehler": "Falsche PIN."}));
        assert!(a.male(80, 24, "").als_text().contains("Falsche PIN."));
        assert!(a.raus.is_empty());
        tippe(&mut a, "1235\n");
        a.raus.clear();
        a.antwort(json!({"op": "antwort", "zu": {"op": "pin"}, "ok": true}));
        assert_eq!(a.raus, vec![auftrag]);
        assert!(a.fenster.is_none());
    }

    #[test]
    fn pin_setzen_zweimal_gleich() {
        let mut a = app();
        a.bereich = 5;
        a.im_nav = false;
        a.reihe = a.zeilen().iter().position(|z| z.name == "PIN").unwrap();
        tippe(&mut a, "\n123\n");
        assert!(a.male(80, 24, "").als_text().contains("Mindestens 4"));
        tippe(&mut a, "1234\n9999\n");
        assert!(a.raus.is_empty() && a.male(80, 24, "").als_text().contains("verschieden"));
        tippe(&mut a, "1234\n1234\n");
        assert_eq!(a.raus, vec![json!({"op": "pin_neu", "pin": "1234"})]);
    }

    #[test]
    fn protokoll_blaettert() {
        let mut a = app();
        let z: Vec<String> = (0..100).map(|i| format!("Zeile {i}")).collect();
        a.antwort(json!({"op": "antwort", "zu": {"op": "protokoll", "was": "mesh"}, "ok": true, "zeilen": z}));
        let t = a.male(80, 24, "").als_text();
        assert!(t.contains("Zeile 99") && !t.contains("Zeile 20"));
        a.takt();
        assert_eq!(a.raus.len(), 1);
        a.taste(Taste::Pos1);
        assert!(a.male(80, 24, "").als_text().contains("Zeile 0\n"));
        a.raus.clear();
        a.takt();
        assert!(a.raus.is_empty(), "wer zurueckblaettert, liest in Ruhe");
        a.taste(Taste::Esc);
        assert!(a.fenster.is_none());
    }

    #[test]
    fn jede_groesse_und_jede_taste_ohne_absturz() {
        let tasten = [Taste::Auf, Taste::Ab, Taste::Links, Taste::Rechts, Taste::Enter, Taste::Esc, Taste::Rueck, Taste::BildAuf, Taste::BildAb, Taste::Pos1, Taste::Ende, Taste::Zeichen('1'), Taste::Zeichen('6'), Taste::Zeichen('?'), Taste::Zeichen('ü'), Taste::Zeichen('4')];
        let mut a = app();
        let mut r = 7u32;
        for i in 0..20000 {
            r = r.wrapping_mul(1664525).wrapping_add(1013904223);
            a.taste(tasten[(r >> 20) as usize % tasten.len()]);
            if i % 7 == 0 {
                a.male(1 + (r >> 8) as usize % 200, 1 + (r >> 4) as usize % 70, "30.12. 18:14 UTC");
            }
            if i % 50 == 0 {
                for x in std::mem::take(&mut a.raus) {
                    a.antwort(match r >> 28 & 3 {
                        0 => json!({"op": "antwort", "zu": x, "pin": true}),
                        1 => json!({"op": "antwort", "zu": x, "fehler": "nein"}),
                        2 => json!({"op": "antwort", "zu": x, "ok": true, "zeilen": ["a", "b"]}),
                        _ => stand(),
                    });
                }
            }
        }
        a.antwort(json!({"op": "stand"}));
        for b in 0..6 {
            a.bereich = b;
            a.male(80, 24, "");
        }
    }

    /// Jede Sprache auf dem kleinsten Gitter (gross: 34 x 18) und dem ueblichen: Namen und Bereiche ganz, nichts deutsch
    #[test]
    fn jede_sprache_passt() {
        for (k, _) in sprache::SPRACHEN {
            let mut v = stand();
            v["sprache"] = json!(k);
            let mut a = App::neu();
            a.antwort(v);
            for (b, h) in [(34, 18), (44, 24), (58, 32), (106, 24)] {
                for x in ['1', '2', '3', '4', '5', '6'] {
                    tippe(&mut a, &format!("{x}>"));
                    let g = a.male(b, h, &sprache::tag(None, 12, 30)).als_text();
                    for n in BEREICHE {
                        assert!(g.contains(t(n)), "{k} {b}: {n}\n{g}");
                    }
                    for z in a.zeilen() {
                        assert!(b < 44 || g.contains(&z.name), "{k} {b}: {}\n{g}", z.name);
                    }
                    assert!(g.lines().last().unwrap().chars().count() > 5 && !g.lines().last().unwrap().contains('…'), "{g}");
                }
                tippe(&mut a, "?");
                let g = a.male(b, h, "").als_text();
                assert!(b < 44 || g.contains("/state/desk/pin"), "{k} {b}\n{g}");
                tippe(&mut a, "!");
            }
        }
        // Enter auf "Sprache" nimmt die naechste
        let mut a = app();
        sprache::setze("zh");
        (a.bereich, a.im_nav) = (5, false);
        a.reihe = a.zeilen().iter().position(|z| z.name == t("Sprache")).unwrap();
        tippe(&mut a, "\n");
        assert_eq!(a.raus, vec![json!({"op": "einst", "sprache": "en"})]);
    }

    #[test]
    fn version_lesbar() {
        assert_eq!(version("20261230.1659-f69ce0b+swapfaucet"), "swapfaucet vom 30.12.2026");
        for v in ["", "1.0", "+x", "ä2345678901+x"] {
            assert_eq!(version(v), v);
        }
    }

    #[test]
    fn umbruch_verliert_nichts() {
        for b in 2..40 {
            for t in ["Das ist ein Satz mitEinemSehrLangenWortDarin und Ende", "钱包、消息和水龙头将无法使用。进行中的兑换将无人看守。", "Pepecoin、Dogecoin 和 DigiByte 将无法使用。"] {
                let u = umbruch(t, b);
                assert!(u.iter().all(|z| breite(z) <= b.max(4)), "{b} {u:?}");
                assert_eq!(u.concat().replace(' ', ""), t.replace(' ', ""));
                assert!(b < 6 || !u.iter().any(|z| z.starts_with(['。', '、'])), "{b} {u:?}");
            }
        }
    }
}
