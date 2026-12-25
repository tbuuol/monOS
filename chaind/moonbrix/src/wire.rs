//! The field types of a MoonBrix payload (spec /state/log/moonbrix-spec.md §3): reading strictly (shortest numbers,
//! valid UTF-8, nothing cut short) and writing the same bytes back.

/// `addr` (spec §3, user 2026-12-25): the address a command means, as its kind (one byte) and its hash. The same bytes
/// on every chain; the chain says which kinds it has.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Addr {
    /// 0
    P2pkh([u8; 20]),
    /// 1
    P2sh([u8; 20]),
    /// 2
    P2wpkh([u8; 20]),
    /// 3
    P2wsh([u8; 32]),
    /// 4
    P2tr([u8; 32]),
}

impl Addr {
    /// The output script that pays this address
    pub fn script(&self) -> Vec<u8> {
        match self {
            Addr::P2pkh(h) => [&[0x76, 0xa9, 20][..], h, &[0x88, 0xac]].concat(),
            Addr::P2sh(h) => [&[0xa9, 20][..], h, &[0x87]].concat(),
            Addr::P2wpkh(h) => [&[0x00, 20][..], h].concat(),
            Addr::P2wsh(h) => [&[0x00, 32][..], h].concat(),
            Addr::P2tr(h) => [&[0x51, 32][..], h].concat(),
        }
    }
}

/// Reads fields from a payload, front to back
pub struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

pub type R<T> = Result<T, &'static str>;

impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Rd<'a> {
        Rd { b, at: 0 }
    }

    pub fn done(&self) -> bool {
        self.at == self.b.len()
    }

    /// Nothing may follow
    pub fn end(&self) -> R<()> {
        if self.done() { Ok(()) } else { Err("bytes after the last field") }
    }

    pub fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n).ok_or("field too long")?).ok_or("payload cut short")?;
        self.at += n;
        Ok(s)
    }

    /// The rest of the payload (`bytes`)
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.b[self.at..];
        self.at = self.b.len();
        s
    }

    pub fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }

    /// LEB128, shortest form, below 2^64
    pub fn var(&mut self) -> R<u64> {
        let mut v: u64 = 0;
        for i in 0..10 {
            let byte = self.u8()?;
            let part = (byte & 0x7f) as u64;
            if i == 9 && (byte & 0x7e) != 0 {
                return Err("number of 2^64 or more");
            }
            v |= part << (7 * i);
            if byte & 0x80 == 0 {
                if i > 0 && byte == 0 {
                    return Err("number not in its shortest form");
                }
                return Ok(v);
            }
        }
        Err("number of 2^64 or more")
    }

    pub fn str(&mut self) -> R<String> {
        let n = usize::try_from(self.var()?).map_err(|_| "text too long")?;
        std::str::from_utf8(self.take(n)?).map(str::to_string).map_err(|_| "text is not UTF-8")
    }

    pub fn arr<const N: usize>(&mut self) -> R<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("N bytes"))
    }

    pub fn addr(&mut self) -> R<Addr> {
        Ok(match self.u8()? {
            0 => Addr::P2pkh(self.arr()?),
            1 => Addr::P2sh(self.arr()?),
            2 => Addr::P2wpkh(self.arr()?),
            3 => Addr::P2wsh(self.arr()?),
            4 => Addr::P2tr(self.arr()?),
            _ => return Err("unknown kind of address"),
        })
    }
}

/// Writes fields
#[derive(Default)]
pub struct Wr(pub Vec<u8>);

impl Wr {
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }

    pub fn var(&mut self, mut v: u64) -> &mut Self {
        loop {
            let byte = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                self.0.push(byte);
                return self;
            }
            self.0.push(byte | 0x80);
        }
    }

    pub fn str(&mut self, s: &str) -> &mut Self {
        self.var(s.len() as u64);
        self.0.extend_from_slice(s.as_bytes());
        self
    }

    pub fn raw(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }

    pub fn addr(&mut self, a: &Addr) -> &mut Self {
        match a {
            Addr::P2pkh(h) => self.u8(0).raw(h),
            Addr::P2sh(h) => self.u8(1).raw(h),
            Addr::P2wpkh(h) => self.u8(2).raw(h),
            Addr::P2wsh(h) => self.u8(3).raw(h),
            Addr::P2tr(h) => self.u8(4).raw(h),
        }
    }
}

/// `ip` as text: 19.55.66.132
pub fn ip_text(ip: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", ip[0], ip[1], ip[2], ip[3])
}

pub fn ip_parse(s: &str) -> Option<[u8; 4]> {
    let v: Vec<u8> = s.split('.').map(|x| x.parse::<u8>().ok()).collect::<Option<_>>()?;
    v.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_round_trip_and_are_strict() {
        for (kind, a) in [Addr::P2pkh([1; 20]), Addr::P2sh([2; 20]), Addr::P2wpkh([3; 20]), Addr::P2wsh([4; 32]), Addr::P2tr([5; 32])].into_iter().enumerate() {
            let mut w = Wr::default();
            w.addr(&a);
            assert_eq!(w.0[0] as usize, kind);
            let mut r = Rd::new(&w.0);
            assert_eq!(r.addr().unwrap(), a);
            assert!(r.done());
            assert!(Rd::new(&w.0[..w.0.len() - 1]).addr().is_err(), "cut short");
        }
        assert!(Rd::new(&[&[5][..], &[0; 32]].concat()).addr().is_err(), "no such kind");
        assert!(Rd::new(&[]).addr().is_err());
    }

    #[test]
    fn var_round_trips_and_is_strict() {
        for v in [0u64, 1, 127, 128, 300, 16_383, 16_384, u32::MAX as u64, u64::MAX] {
            let mut w = Wr::default();
            w.var(v);
            let mut r = Rd::new(&w.0);
            assert_eq!(r.var().unwrap(), v);
            assert!(r.done());
        }
        // 0..127 is one byte: the command numbers of today
        assert_eq!(Wr::default().var(26).0, vec![26]);
        assert_eq!(Wr::default().var(128).0, vec![0x80, 0x01]);
        // not the shortest form
        assert!(Rd::new(&[0x80, 0x00]).var().is_err());
        // 2^64
        assert!(Rd::new(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x02]).var().is_err());
        // cut short
        assert!(Rd::new(&[0x80]).var().is_err());
    }

    #[test]
    fn str_needs_utf8_and_its_length() {
        let mut w = Wr::default();
        w.str("mono");
        assert_eq!(Rd::new(&w.0).str().unwrap(), "mono");
        assert!(Rd::new(&[3, b'a', b'b']).str().is_err());
        assert!(Rd::new(&[1, 0xff]).str().is_err());
    }

    #[test]
    fn ips_as_text() {
        assert_eq!(ip_text([19, 55, 66, 132]), "19.55.66.132");
        assert_eq!(ip_parse("19.55.66.132"), Some([19, 55, 66, 132]));
        assert_eq!(ip_parse("1.2.3"), None);
        assert_eq!(ip_parse("1.2.3.256"), None);
    }
}
