//! Bitcoin Core's compact encodings, as its databases use them (serialize.h VARINT, compressor.cpp CompressAmount):
//! the txindex keys (user 2026-12-13: "txindex auf core standard mit 5 bytes") and the coin index's amount log.

/// Core's VARINT (MSB base-128, each continuation one less): 1 byte up to 127, 2 up to 16511, 3 up to 2113663
pub fn put_varint(out: &mut Vec<u8>, mut n: u64) {
    let mut tmp = [0u8; 10];
    let mut len = 0;
    loop {
        tmp[len] = (n & 0x7f) as u8 | if len > 0 { 0x80 } else { 0 };
        if n <= 0x7f {
            break;
        }
        n = (n >> 7) - 1;
        len += 1;
    }
    for i in (0..=len).rev() {
        out.push(tmp[i]);
    }
}

/// Read a VARINT at `*at`; None when the bytes end inside it or it overflows
pub fn get_varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut n: u64 = 0;
    loop {
        let x = *b.get(*at)?;
        *at += 1;
        if n > (u64::MAX >> 7) {
            return None;
        }
        n = (n << 7) | (x & 0x7f) as u64;
        if x & 0x80 != 0 {
            n = n.checked_add(1)?;
        } else {
            return Some(n);
        }
    }
}

/// Core's CompressAmount: round amounts (most of them) become small numbers
pub fn compress_amount(mut n: u64) -> u64 {
    if n == 0 {
        return 0;
    }
    let mut e = 0;
    while n % 10 == 0 && e < 9 {
        n /= 10;
        e += 1;
    }
    if e < 9 {
        let d = n % 10;
        n /= 10;
        1 + (n * 9 + d - 1) * 10 + e
    } else {
        1 + (n - 1) * 10 + 9
    }
}

/// Core's DecompressAmount
pub fn decompress_amount(mut x: u64) -> u64 {
    if x == 0 {
        return 0;
    }
    x -= 1;
    let mut e = x % 10;
    x /= 10;
    let mut n = if e < 9 {
        let d = (x % 9) + 1;
        x /= 9;
        x * 10 + d
    } else {
        x + 1
    };
    while e > 0 {
        n *= 10;
        e -= 1;
    }
    n
}

/// Amounts as the coin index's log keeps them: VARINT(CompressAmount) each
pub fn put_amounts(values: impl IntoIterator<Item = u64>) -> Vec<u8> {
    let mut v = Vec::new();
    for x in values {
        put_varint(&mut v, compress_amount(x));
    }
    v
}

/// The amounts of a log entry; None when it is damaged
pub fn get_amounts(b: &[u8]) -> Option<Vec<u64>> {
    let (mut at, mut out) = (0, Vec::new());
    while at < b.len() {
        out.push(decompress_amount(get_varint(b, &mut at)?));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varint_as_core() {
        // Core's serialize tests: 0 -> 00, 127 -> 7f, 128 -> 8000, 255 -> 807f, 16511 -> ff7f, 16512 -> 808000
        for (n, want) in [(0u64, &[0u8][..]), (127, &[0x7f]), (128, &[0x80, 0]), (255, &[0x80, 0x7f]), (16511, &[0xff, 0x7f]), (16512, &[0x80, 0x80, 0])] {
            let mut v = Vec::new();
            put_varint(&mut v, n);
            assert_eq!(v, want, "{n}");
            assert_eq!(get_varint(&v, &mut 0), Some(n));
        }
        for n in [1u64, 1 << 20, 3_000_000, u32::MAX as u64, u64::MAX] {
            let mut v = Vec::new();
            put_varint(&mut v, n);
            assert_eq!(get_varint(&v, &mut 0), Some(n));
        }
        assert_eq!(get_varint(&[0x80], &mut 0), None);
    }

    #[test]
    fn amounts_as_core() {
        // compressor_tests.cpp: CompressAmount(0)=0, (1)=1, (100000000)=9, (5000000000)=50, (2100000000000000)=21000000
        for (n, c) in [(0u64, 0u64), (1, 1), (100_000_000, 9), (5_000_000_000, 50), (2_100_000_000_000_000, 21_000_000)] {
            assert_eq!(compress_amount(n), c);
            assert_eq!(decompress_amount(c), n);
        }
        for n in [7u64, 10, 123_456_789, 8_400_000_000_000_000, 999_999_999_999] {
            assert_eq!(decompress_amount(compress_amount(n)), n);
        }
        let v = vec![0u64, 1, 100_000_000, 12345, 5_000_000_000];
        assert_eq!(get_amounts(&put_amounts(v.clone())), Some(v));
    }
}
