//! Tasten, wie sie die Linux-Konsole im Rohmodus liefert

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Taste {
    Zeichen(char),
    Auf,
    Ab,
    Links,
    Rechts,
    Enter,
    Esc,
    Rueck,
    BildAuf,
    BildAb,
    Pos1,
    Ende,
}

pub fn lies(b: &[u8]) -> Vec<Taste> {
    let mut aus = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            0x1b => match b.get(i + 1) {
                Some(b'[') if b.get(i + 2) == Some(&b'[') => i += 4, // F1..F5
                Some(b'[') | Some(b'O') => {
                    let mut e = i + 2;
                    while e < b.len() && !(0x40..=0x7e).contains(&b[e]) {
                        e += 1;
                    }
                    let t = match (b.get(e), &b[(i + 2).min(e)..e.min(b.len())]) {
                        (Some(b'A'), _) => Some(Taste::Auf),
                        (Some(b'B'), _) => Some(Taste::Ab),
                        (Some(b'C'), _) => Some(Taste::Rechts),
                        (Some(b'D'), _) => Some(Taste::Links),
                        (Some(b'H'), _) | (Some(b'~'), b"1") => Some(Taste::Pos1),
                        (Some(b'F'), _) | (Some(b'~'), b"4") => Some(Taste::Ende),
                        (Some(b'M'), b"") => Some(Taste::Enter),
                        (Some(b'~'), b"5") => Some(Taste::BildAuf),
                        (Some(b'~'), b"6") => Some(Taste::BildAb),
                        _ => None,
                    };
                    aus.extend(t);
                    i = e + 1;
                }
                // Alt + Taste: nichts
                Some(n) if *n != 0x1b => i += 2,
                _ => {
                    aus.push(Taste::Esc);
                    i += 1;
                }
            },
            b'\r' | b'\n' => {
                aus.push(Taste::Enter);
                i += 1;
            }
            0x7f | 0x08 => {
                aus.push(Taste::Rueck);
                i += 1;
            }
            0..=0x1f => i += 1,
            _ => {
                let n = match c {
                    0..=0x7f => 1,
                    0xc0..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                if let Some(z) = b.get(i..i + n).and_then(|t| std::str::from_utf8(t).ok()).and_then(|s| s.chars().next()) {
                    aus.push(Taste::Zeichen(z));
                }
                i += n;
            }
        }
    }
    aus
}

#[cfg(test)]
mod tests {
    use super::*;
    use Taste::*;

    #[test]
    fn folgen_der_konsole() {
        assert_eq!(lies(b"\x1b[A\x1b[B\x1b[C\x1b[D\r\x7f"), vec![Auf, Ab, Rechts, Links, Enter, Rueck]);
        assert_eq!(lies(b"\x1b[1~\x1b[4~\x1b[5~\x1b[6~\x1b[3~"), vec![Pos1, Ende, BildAuf, BildAb]);
        assert_eq!(lies(b"\x1b"), vec![Esc]);
        assert_eq!(lies(b"\x1b[[A1"), vec![Zeichen('1')]);
        assert_eq!(lies("ä€x".as_bytes()), vec![Zeichen('ä'), Zeichen('€'), Zeichen('x')]);
        assert_eq!(lies(b"\x1b2"), vec![], "Alt+2");
        assert_eq!(lies(b"\x03\x1a"), vec![], "Strg-Tasten");
        for n in 0..6 {
            lies(&b"\x1b[1;5\xc3"[..n]);
        }
    }
}
