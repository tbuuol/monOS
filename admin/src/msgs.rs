//! Class B / Class C auf ARCADE (wie dogecoin-arcade / arcade-v1): AnyData-Kopf, Marker, Verschleierung, Absender aus
//! dem ersten Input. Gebraucht vom Inschriften- und App-Index (insc.rs, appnets.rs: tARC, tPEP), vom ARCADE-Ledger
//! (bis S5), von Omni (Class B) und den ARCADE-Sendungen (arcpay.rs).
//!
//! Der arcm-Messenger ist seit MoonBrix S4 weg (Nachrichten: MoonBrix-Befehl 22 auf Kotia, nur im Browser ver- und
//! entschluesselt).
use super::txread::Tx;
use super::*;

const MARKER_SEED: &[u8] = b"DogecoinArcade Class B marker v1"; // config.py MARKER_SEED
const ANYDATA_HEAD: [u8; 4] = [0, 0, 0, 0xc8];
const ARCM: &[u8] = b"arcm";
const PACKET: usize = 31; // 1 Folgenummer + 30 Daten
const MAX_PACKETS: usize = 255;
/// jede Class-B-Ausgabe (Marker und jedes Multisig) traegt 0.01, wie arcade-v1 tx.rs CLASS_B_OUTPUT
const CLASS_B_OUTPUT: u64 = 1_000_000;

fn marker_script() -> Vec<u8> {
    let mut s = vec![0x76, 0xa9, 0x14];
    s.extend_from_slice(&hash160(MARKER_SEED));
    s.extend_from_slice(&[0x88, 0xac]);
    s
}

/// Letzter Push eines scriptSig (bei P2PKH der Pubkey, bei P2SH das Redeem-Script)
fn last_push(sig: &[u8]) -> Option<&[u8]> {
    let (mut p, mut last) = (0usize, None);
    while p < sig.len() {
        let op = sig[p];
        p += 1;
        let n = match op {
            1..=75 => op as usize,
            0x4c => { let n = *sig.get(p)? as usize; p += 1; n }
            0x4d => { let n = u16::from_le_bytes(sig.get(p..p + 2)?.try_into().ok()?) as usize; p += 2; n }
            0 | 0x4f | 0x51..=0x60 => { last = Some(&sig[p..p]); continue; }
            _ => return None,
        };
        last = Some(sig.get(p..p + n)?);
        p += n;
    }
    last
}

/// Versionsbytes der Adressen einer Chain (P2PKH, P2SH); die Verschleierung von Class B haengt an der Adresse als Text
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ver {
    pub pkh: u8,
    pub p2sh: u8,
}

/// ARCADE (home.rs arcade): die Kette, deren Class B/C diese Datei liest und baut
pub fn home_ver() -> Ver {
    Ver { pkh: crate::home::arcade().pkh, p2sh: crate::home::arcade().p2sh }
}

/// Absender wie die Arcades: Adresse des ersten Inputs
fn sender_on(tx: &Tx, v: &Ver) -> Option<String> {
    let i = tx.ins.first()?;
    if i.prev.0 == [0; 32] {
        return None;
    }
    let push = last_push(i.sig)?;
    Some(if push.len() == 33 || push.len() == 65 { b58check(v.pkh, &hash160(push)) } else { b58check(v.p2sh, &hash160(push)) })
}

/// Pubkeys eines Multisig-Outputs (OP_m <pk>... OP_n OP_CHECKMULTISIG)
pub(crate) fn multisig_keys(spk: &[u8]) -> Option<Vec<&[u8]>> {
    if spk.len() < 37 || !(0x51..=0x53).contains(&spk[0]) || *spk.last()? != 0xae {
        return None;
    }
    let (mut p, mut keys) = (1usize, Vec::new());
    while p < spk.len() - 2 {
        let n = spk[p] as usize;
        if n != 33 && n != 65 {
            return None;
        }
        keys.push(spk.get(p + 1..p + 1 + n)?);
        p += 1 + n;
    }
    Some(keys)
}

/// encoding.py prepare_obfuscated_hashes: SHA256(Adresse), dann SHA256(HEX GROSS des vorigen)
pub(crate) fn obfuscation(seed: &str, count: usize) -> Vec<[u8; 32]> {
    let mut out = Vec::with_capacity(count);
    let mut input = seed.as_bytes().to_vec();
    for _ in 0..count {
        let d = sha256(&input);
        out.push(d);
        input = hex::encode_upper(d).into_bytes();
    }
    out
}

pub(crate) fn decode_class_b(from: &str, outs: &[(u64, &[u8])]) -> Option<Vec<u8>> {
    let mut packets: Vec<&[u8]> = Vec::new();
    for (_, spk) in outs {
        if let Some(keys) = multisig_keys(spk) {
            packets.extend(keys.into_iter().skip(1));
        }
    }
    if packets.is_empty() || packets.len() > MAX_PACKETS {
        return None;
    }
    let hashes = obfuscation(from, packets.len());
    let mut data = Vec::with_capacity(packets.len() * 30);
    for (i, k) in packets.iter().enumerate() {
        let x: Vec<u8> = k.get(1..1 + PACKET)?.iter().zip(&hashes[i][..PACKET]).map(|(a, b)| a ^ b).collect();
        if x[0] as usize != i + 1 {
            return None;
        }
        data.extend_from_slice(&x[1..]);
    }
    Some(data)
}

/// Der Class-B-Marker der Arcades (fuer andere Leser der AnyData-Nutzlasten, appindex.rs)
pub fn marker() -> Vec<u8> {
    marker_script()
}

/// Die AnyData-Nutzlast einer Transaktion (Class C "arcd" oder Class B mit Marker), mit Absender, was immer sie
/// traegt (arcm, INSC ...); bei Class B mit dem Polster am Ende
pub fn anydata(tx: &Tx, marker: &[u8]) -> Option<(String, Vec<u8>)> {
    anydata_on(tx, marker, &home_ver())
}

/// Wie `anydata`, mit den Adressen der Chain `v`
pub fn anydata_on(tx: &Tx, marker: &[u8], v: &Ver) -> Option<(String, Vec<u8>)> {
    let mut payload = None;
    for (_, spk) in &tx.outs {
        if let Some(d) = op_return_data(spk) {
            if let Some(rest) = d.strip_prefix(MARKER) {
                payload = Some(rest.to_vec());
                break;
            }
        }
    }
    let from = sender_on(tx, v)?;
    if payload.is_none() && tx.outs.iter().any(|(_, s)| *s == marker) {
        payload = decode_class_b(&from, &tx.outs);
    }
    let data = payload?.strip_prefix(&ANYDATA_HEAD)?.to_vec();
    Some((from, data))
}

// ------------------------------------------------------------------ Senden: Class B / Class C bauen

/// Gueltiger komprimierter Punkt aus 31 verschleierten Bytes (encoding.py _make_fake_pubkey)
pub(crate) fn fake_pubkey(obf: &[u8]) -> Option<Vec<u8>> {
    let mut r = [0u8; 1];
    getrandom::getrandom(&mut r).ok();
    for off in 0..=255u8 {
        let mut k = vec![0x02];
        k.extend_from_slice(obf);
        k.push(r[0].wrapping_add(off));
        if k256::PublicKey::from_sec1_bytes(&k).is_ok() {
            return Some(k);
        }
    }
    None
}

/// Outputs einer Class-B-Nutzlast von `from` (Adresse, Pubkey): Marker + Multisig, je die Staubgrenze der Heimat
/// (der Messenger schreibt kein Class B mehr; trade.rs schreibt so die Buendel, wie die Arcades)
pub fn class_b_outputs(from: &str, pubkey: &[u8], arcm: &[u8]) -> Result<Vec<(u64, String)>, String> {
    let mut payload = ANYDATA_HEAD.to_vec();
    payload.extend_from_slice(arcm);
    if payload.len().div_ceil(30) > MAX_PACKETS {
        return Err(format!("message too long ({} bytes, at most {})", arcm.len(), MAX_PACKETS * 30 - 4));
    }
    class_b_payload(from, pubkey, &payload)
}

/// Class-B-Ausgaben einer ganzen Nutzlast (AnyData-Kopf schon vorn), wie v1 tx.rs arcade_outputs im Class-B-Zweig:
/// Marker, dann 1-aus-3-Multisig (`pubkey` zuerst, zwei verschleierte Datenschluessel), je 0.01; hoechstens
/// 255 * 30 Bytes (v1 CLASS_B_MAX). `from` = Absender-Adresse auf der Chain (Schluessel der Verschleierung).
pub fn class_b_payload(from: &str, pubkey: &[u8], payload: &[u8]) -> Result<Vec<(u64, String)>, String> {
    let n = payload.len().div_ceil(30);
    if n > MAX_PACKETS {
        return Err(format!("too long for one ARCADE transaction ({} bytes, at most {})", payload.len(), MAX_PACKETS * 30));
    }
    if pubkey.len() != 33 {
        return Err("the account's public key is missing".into());
    }
    let hashes = obfuscation(from, n);
    let mut fakes = Vec::new();
    for i in 0..n {
        let mut plain = vec![(i + 1) as u8];
        plain.extend_from_slice(&payload[i * 30..((i + 1) * 30).min(payload.len())]);
        plain.resize(PACKET, 0);
        let obf: Vec<u8> = plain.iter().zip(&hashes[i][..PACKET]).map(|(a, b)| a ^ b).collect();
        fakes.push(fake_pubkey(&obf).ok_or("no valid point")?);
    }
    let mut outs = vec![(CLASS_B_OUTPUT, hex::encode(marker_script()))];
    for pair in fakes.chunks(2) {
        let mut s = vec![0x51, 33];
        s.extend_from_slice(pubkey);
        for k in pair {
            s.push(33);
            s.extend_from_slice(k);
        }
        s.push(0x51 + pair.len() as u8);
        s.push(0xae);
        outs.push((CLASS_B_OUTPUT, hex::encode(s)));
    }
    Ok(outs)
}


/// Eine arcm-Nutzlast als AnyData (fuer Class C auf ARCADE)
pub fn anydata_bytes(p: &[u8]) -> Vec<u8> {
    [&ANYDATA_HEAD[..], p].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn class_b_roundtrip() {
        let from = "nfqSKD76CiBuoAMZNkUBuiHYSaPxG2KidZ";
        let pk = k256::SecretKey::from_slice(&[7u8; 32]).unwrap().public_key();
        let pkb = k256::elliptic_curve::sec1::ToEncodedPoint::to_encoded_point(&pk, true).as_bytes().to_vec();
        let msg: Vec<u8> = b"arcm\x01\x01\x00\x05hello, this is a message that spans several packets of thirty bytes".to_vec();
        let outs = class_b_outputs(from, &pkb, &msg).unwrap();
        let scripts: Vec<Vec<u8>> = outs.iter().map(|o| hex::decode(&o.1).unwrap()).collect();
        let pairs: Vec<(u64, &[u8])> = scripts.iter().map(|s| (CLASS_B_OUTPUT, s.as_slice())).collect();
        let data = decode_class_b(from, &pairs).unwrap();
        assert_eq!(&data[..4], &ANYDATA_HEAD);
        assert_eq!(&data[4..4 + msg.len()], &msg[..]);
        assert!(data[4 + msg.len()..].iter().all(|b| *b == 0));
        assert_eq!(obfuscation(from, 2)[1], sha256(hex::encode_upper(sha256(from.as_bytes())).as_bytes()));
    }

    /// Ankuendigung, wie arcpay.rs sie auf ARCADE schreibt ("arcd" + Nutzlast im OP_RETURN), mit dem @name lesbar
    #[test]
    fn announce_on_arcade_readable() {
        for tag in ["ab", "tbuuol", "zzmsgtest1", "abcdefghijkl"] {
            let s = crate::arcwrite::op_return(&[MARKER, &announce_data(&[9u8; 32], &[1u8; 20], Some(tag), 1024)].concat());
            let d = op_return_data(&s).expect("OP_RETURN lesbar");
            let p = d.strip_prefix(MARKER).unwrap().strip_prefix(&ANYDATA_HEAD).unwrap();
            let (key, addr, _) = announcement(p).expect("Ankuendigung lesbar");
            assert_eq!(key, hex::encode([9u8; 32]));
            assert_eq!(addr, Some(crate::b58check(crate::home::arcade().pkh, &[1u8; 20])));
            assert!(p.ends_with(tag.as_bytes()));
        }
    }
}

/// Die Adresse, die ein Input (laut scriptSig) ausgibt: P2PKH aus dem Pubkey, sonst P2SH aus dem letzten Push
pub fn input_addr(i: &super::txread::TxIn) -> Option<String> {
    input_addr_on(i, &home_ver())
}

pub fn input_addr_on(i: &super::txread::TxIn, v: &Ver) -> Option<String> {
    if i.prev.0 == [0; 32] {
        return None;
    }
    let push = last_push(i.sig)?;
    Some(if push.len() == 33 || push.len() == 65 { b58check(v.pkh, &hash160(push)) } else { b58check(v.p2sh, &hash160(push)) })
}

/// Hat die Transaktion eine Class-C-Nutzlast ("arcd" im OP_RETURN)?
pub fn is_class_c(tx: &Tx) -> bool {
    tx.outs.iter().any(|(_, s)| op_return_data(s).is_some_and(|d| d.starts_with(MARKER)))
}

/// Class B mit einem anderen Absender als dem ersten Input entschluesseln (bei Class B ist der Absender der mit der
/// groessten Summe; der Schluessel der Verschleierung ist seine Adresse): AnyData-Nutzlast oder None
pub fn class_b_from(tx: &Tx, marker: &[u8], from: &str) -> Option<Vec<u8>> {
    if !tx.outs.iter().any(|(_, s)| *s == marker) {
        return None;
    }
    Some(decode_class_b(from, &tx.outs)?.strip_prefix(&ANYDATA_HEAD)?.to_vec())
}
