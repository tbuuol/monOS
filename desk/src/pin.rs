//! Die PIN (freiwillig, Nutzer 2026-12-30): nur als gesalzener scrypt-Wert in /state/desk/pin (root, 0600).
//! Ohne diese Datei wird nicht gefragt. Vergessen: Datei per SSH loeschen.

use crate::sprache::t;
use crate::tf;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const OFFEN: Duration = Duration::from_secs(300);
const PAUSE: Duration = Duration::from_secs(60);
const VERSUCHE: u32 = 5;

pub struct Pin {
    datei: PathBuf,
    offen_bis: Option<Instant>,
    falsch: u32,
    pause_bis: Option<Instant>,
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len() / 2).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()).collect()
}

fn rechne(pin: &str, salz: &[u8]) -> [u8; 32] {
    let mut aus = [0u8; 32];
    let p = scrypt::Params::new(14, 8, 1, 32).expect("scrypt");
    scrypt::scrypt(pin.as_bytes(), salz, &p, &mut aus).expect("scrypt");
    aus
}

/// Datei ersetzen: erst fertig schreiben, dann umbenennen
pub fn schreibe(p: &Path, inhalt: &str, rechte: u32) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let neu = p.with_extension("neu");
    let _ = std::fs::remove_file(&neu);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(rechte).open(&neu)?;
    f.set_permissions(std::fs::Permissions::from_mode(rechte))?;
    f.write_all(inhalt.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&neu, p)
}

impl Pin {
    pub fn neu(datei: PathBuf) -> Pin {
        Pin { datei, offen_bis: None, falsch: 0, pause_bis: None }
    }

    /// Alles ausser "gibt es nicht" zaehlt als gesetzt: eine kaputte Datei sperrt, sie oeffnet nicht
    pub fn gesetzt(&self) -> bool {
        !matches!(std::fs::symlink_metadata(&self.datei), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    }

    pub fn gesperrt(&self) -> bool {
        self.gesetzt() && !self.offen_bis.is_some_and(|t| Instant::now() < t)
    }

    fn stimmt(&self, pin: &str) -> bool {
        let Ok(d) = std::fs::read_to_string(&self.datei) else { return false };
        let mut t = d.trim().split('$');
        let (Some("scrypt"), Some(salz), Some(soll)) = (t.next(), t.next().and_then(unhex), t.next().and_then(unhex)) else { return false };
        let ist = rechne(pin, &salz);
        soll.len() == 32 && ist.iter().zip(&soll).fold(0u8, |a, (x, y)| a | (x ^ y)) == 0
    }

    pub fn pruefe(&mut self, pin: &str) -> Result<(), String> {
        if let Some(t) = self.pause_bis {
            let r = t.saturating_duration_since(Instant::now()).as_secs();
            if r > 0 || Instant::now() < t {
                return Err(tf!("Zu viele falsche Versuche. Bitte {0} Sekunden warten.", r + 1));
            }
            (self.pause_bis, self.falsch) = (None, 0);
        }
        if pin.len() <= 12 && self.stimmt(pin) {
            (self.falsch, self.offen_bis) = (0, Some(Instant::now() + OFFEN));
            return Ok(());
        }
        self.falsch += 1;
        if self.falsch >= VERSUCHE {
            self.pause_bis = Some(Instant::now() + PAUSE);
            return Err(t("Fünfmal falsch. Bitte eine Minute warten.").into());
        }
        Err(match VERSUCHE - self.falsch {
            1 => t("Falsche PIN, noch ein Versuch.").into(),
            n => tf!("Falsche PIN, noch {0} Versuche.", n),
        })
    }

    /// Setzen oder (leer) entfernen. Der Aufrufer hat `gesperrt` schon geprueft.
    pub fn setze(&mut self, pin: &str) -> Result<&'static str, String> {
        if pin.is_empty() {
            return match std::fs::remove_file(&self.datei) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(tf!("PIN nicht entfernt: {0}", e)),
                _ => Ok(t("PIN entfernt. Jetzt kann jeder an der Tastatur schalten.")),
            };
        }
        if !(4..=12).contains(&pin.len()) || !pin.bytes().all(|c| c.is_ascii_digit()) {
            return Err(t("Die PIN braucht 4 bis 12 Ziffern.").into());
        }
        let mut salz = [0u8; 16];
        std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut salz)).map_err(|e| e.to_string())?;
        schreibe(&self.datei, &format!("scrypt${}${}\n", hex(&salz), hex(&rechne(pin, &salz))), 0o600).map_err(|e| tf!("PIN nicht gespeichert: {0}", e))?;
        self.offen_bis = None;
        Ok(t("PIN gesetzt. Sie wird ab jetzt vor dem Schalten gefragt."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setzen_pruefen_sperren() {
        let d = std::env::temp_dir().join(format!("desk-pin-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut p = Pin::neu(d.join("pin"));
        assert!(!p.gesetzt() && !p.gesperrt());
        for x in ["123", "1234567890123", "12a4", " 1234"] {
            assert!(p.setze(x).is_err());
        }
        p.setze("4711").unwrap();
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(d.join("pin")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!std::fs::read_to_string(d.join("pin")).unwrap().contains("4711"));
        assert!(p.gesperrt());
        for i in 0..4 {
            assert!(p.pruefe("0000").unwrap_err().contains("noch"), "{i}");
        }
        assert!(p.pruefe("0000").unwrap_err().contains("Minute"));
        assert!(p.pruefe("4711").is_err(), "in der Pause hilft auch die richtige nicht");
        p.pause_bis = Some(Instant::now() - Duration::from_secs(1));
        p.pruefe("4711").unwrap();
        assert!(!p.gesperrt());
        p.offen_bis = Some(Instant::now() - Duration::from_secs(1));
        assert!(p.gesperrt(), "nach fuenf Minuten wieder zu");
        std::fs::write(d.join("pin"), "kaputt").unwrap();
        assert!(p.gesperrt() && p.pruefe("4711").is_err());
        p.setze("").unwrap();
        assert!(!p.gesetzt());
        std::fs::remove_dir_all(&d).unwrap();
    }
}
