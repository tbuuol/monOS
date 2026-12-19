//! Die Heimat-Chain dieser Arcade: Kotia (KOT) ueber den eigenen Knoten (chaind kotia, Freigabe-Port), seit
//! MoonBrix S4 (Plan /state/log/moonbrix-s4-plan-2026-12-19.md, Nutzer 2026-12-19: "Kotia wird Heimat fuer alles").
//! Konto, Zahlungen zwischen Konten, TLD/IP-Namen, Nachrichten, Wallet-Beweise und Tausch-Angebote leben dort
//! (MoonBrix, chaind-moonbrix); es gibt keinen Heimat-Schalter.
//!
//! Ein Schluessel = eine Person: Konten, Namen und Zustimmungen haengen am hash160 des Konto-Schluessels. Dieselben
//! 12 Woerter haben auf Kotia (46), auf ARCADE (0x53, fruehere Heimat) und auf Pepecoin (113, alte Konten) dieselbe
//! Schluessel-Kennung; `norm` macht aus jeder solchen P2PKH/P2SH-Adresse die Kotia-Form.


use crate::{b58check, dsha};

/// Praefix von "signmessage", wie arcade-v1 es nutzt (handlegate.rs, sitesvc.rs, Realtime-Nachweis): eine
/// Protokoll-Konstante von v1, keine Heimat (Plan D1). Ohne sie brechen Nachweise in Raeumen und der Besitz-Nachweis.
pub const V1_SIGN_MAGIC: &str = "Pepecoin Signed Message:\n";

/// Adress-Versionen frueherer Heimat-Ketten, unter denen Konten noch gespeichert sein koennen (derselbe Schluessel):
/// ARCADE 0x53/0x55 (wird unten aus den ARCADE-Parametern genommen), Pepecoin Testnet 113/196
fn other_pkh() -> [u8; 2] {
    [crate::arc::params().p2pkh_version, 113]
}
fn other_p2sh() -> [u8; 2] {
    [crate::arc::params().p2sh_version, 196]
}

#[derive(Debug)]
pub struct Home {
    /// Netz-Kuerzel wie in wallets.rs/appnets.rs
    pub net: &'static str,
    pub name: &'static str,
    pub unit: &'static str,
    pub pkh: u8,
    pub p2sh: u8,
    pub sig_magic: &'static str,
    /// Gebuehr je kB und Staubgrenze (kleinste Einheit) wie wallets.rs fee_policy "kot" (chaind kotia
    /// min_fee_per_kb 10000 = 10 sat/vByte, Nutzer 2026-12-01; Staub 0,01 KOT)
    pub fee_per_kb: u64,
    pub dust: u64,
}

pub fn home() -> &'static Home {
    static H: Home = Home {
        net: "kot",
        name: "Kotia",
        unit: "KOT",
        pkh: 46,
        p2sh: 45,
        sig_magic: V1_SIGN_MAGIC,
        fee_per_kb: 10_000,
        dust: 1_000_000,
    };
    &H
}

/// ARCADE (tARC): nicht mehr die Heimat, aber die Kette, deren Transaktionen der eigene Ledger (arcgit.rs), der
/// Inschriften-Index und die Class-B/C-Kodierung (msgs.rs) bis S5 noch lesen und bauen. Wer ARCADE-Bytes liest oder
/// schreibt, nimmt diese Werte, nie `home()`.
pub fn arcade() -> &'static Home {
    static A: std::sync::OnceLock<Home> = std::sync::OnceLock::new();
    A.get_or_init(|| {
        let p = crate::arc::params();
        Home {
            net: crate::arc::NET,
            name: "ARCADE",
            unit: "tARC",
            pkh: p.p2pkh_version,
            p2sh: p.p2sh_version,
            sig_magic: V1_SIGN_MAGIC,
            fee_per_kb: 2 * arcade_arc::params::MIN_FEE_PER_KB,
            dust: arcade_arc::params::DUST,
        }
    })
}

/// (Version, hash160) einer Base58-Adresse (Pruefsumme geprueft), auf welcher Chain auch immer
pub fn decode(addr: &str) -> Option<(u8, [u8; 20])> {
    let a = bs58::decode(addr.trim()).into_vec().ok()?;
    if a.len() != 25 || dsha(&a[..21])[..4] != a[21..] {
        return None;
    }
    let mut h = [0u8; 20];
    h.copy_from_slice(&a[1..21]);
    Some((a[0], h))
}

/// Die P2PKH-Kennung (hash160) einer Adresse, wenn sie P2PKH auf Kotia oder einer der anderen bekannten Chains ist:
/// ein Schluessel, eine Person
pub fn key_hash(addr: &str) -> Option<[u8; 20]> {
    let (v, h) = decode(addr)?;
    (v == home().pkh || other_pkh().contains(&v)).then_some(h)
}

/// Gehoeren zwei Adressen (gleich auf welcher bekannten Chain) demselben Schluessel?
pub fn same_key(a: &str, b: &str) -> bool {
    key_hash(a).is_some() && key_hash(a) == key_hash(b)
}

/// Die Kotia-Adresse (P2PKH) zu einem hash160
pub fn address(h: &[u8; 20]) -> String {
    b58check(home().pkh, h)
}

/// Dieselbe Adresse in Kotia-Form (P2PKH bleibt P2PKH, P2SH bleibt P2SH); Unbekanntes bleibt, wie es ist
pub fn norm(addr: &str) -> String {
    let Some((v, h)) = decode(addr) else { return addr.to_string() };
    if v == home().pkh || other_pkh().contains(&v) {
        b58check(home().pkh, &h)
    } else if v == home().p2sh || other_p2sh().contains(&v) {
        b58check(home().p2sh, &h)
    } else {
        addr.to_string()
    }
}

/// Die Kotia-Adresse (P2PKH) desselben Schluessels
pub fn home_address(addr: &str) -> Option<String> {
    Some(address(&key_hash(addr)?))
}

/// Das Ausgabe-Skript (hex) einer Kotia-Adresse: P2PKH oder P2SH. Adressen anderer Netze: None (dorthin wird von
/// hier nicht gezahlt).
pub fn script_of(addr: &str) -> Option<String> {
    let (v, h) = decode(addr)?;
    if v == home().pkh {
        Some(format!("76a914{}88ac", hex::encode(h)))
    } else if v == home().p2sh {
        Some(format!("a914{}87", hex::encode(h)))
    } else {
        None
    }
}

/// Stand der Heimat fuer die Seiten
/// Wie `describe`, fuer ARCADE: die Form, in der das Admin-Panel den Betreiber rechnet (der Admin bleibt auf ARCADE)
pub fn describe_arcade() -> serde_json::Value {
    let h = arcade();
    serde_json::json!({"net": h.net, "name": h.name, "unit": h.unit, "mainnet": false, "pkh": h.pkh, "p2sh": h.p2sh, "sig_magic": h.sig_magic})
}

pub fn describe() -> serde_json::Value {
    let h = home();
    serde_json::json!({"net": h.net, "name": h.name, "unit": h.unit, "mainnet": true, "pkh": h.pkh, "p2sh": h.p2sh, "sig_magic": h.sig_magic})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_key_on_every_chain_and_kotia_is_home() {
        let h = [7u8; 20];
        let arc = b58check(crate::arc::params().p2pkh_version, &h);
        let pep = b58check(113, &h);
        let kot = b58check(46, &h);
        assert!(kot.starts_with('K'));
        for a in [&pep, &kot, &arc] {
            assert_eq!(key_hash(a), Some(h));
            assert_eq!(norm(a), kot);
        }
        assert_eq!(home().net, "kot");
        assert_eq!(home().unit, "KOT");
        assert_eq!(home_address(&arc).as_deref(), Some(kot.as_str()));
        assert_eq!(script_of(&kot).as_deref(), Some(format!("76a914{}88ac", "07".repeat(20)).as_str()));
        assert_eq!(script_of(&arc), None);
        // P2SH anderer Chains -> Kotia-P2SH
        assert_eq!(norm(&b58check(196, &h)), b58check(45, &h));
        assert_eq!(norm(&b58check(crate::arc::params().p2sh_version, &h)), b58check(45, &h));
        // Bitcoin-Mainnet-Adresse: keine bekannte Chain
        assert_eq!(key_hash(&b58check(0, &h)), None);
        assert_eq!(norm("kaputt"), "kaputt");
    }
}
