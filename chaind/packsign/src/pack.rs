//! A pack: the one transaction that inscribes five cards as children of the main script. Everything here is built from
//! scratch out of a few values, never taken over from a request.
//!
//!   input 0   the parent's coin (P2WPKH, key of this service)      output 0      the parent back, same value and script
//!   input 1   the buyer's payment (Taproot, script path)           outputs 1..5  one card each, to the buyer
//!                                                                  output 6      the price, to the payout address
//!
//! The buyer signs input 1 with SIGHASH_ALL|ANYONECANPAY: all outputs are fixed by it, the parent's coin is not. So the
//! buyer signs once, before it is known which coin the parent will lie on when the payment has its block.

use arcade_chain::hash::{hash160, sha256, sha256d};
use arcade_chain::{Hash256, OutPoint, Tx, TxIn, TxOut};
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::ecdsa::{Signature, SigningKey};
use k256::elliptic_curve::sec1::{FromEncodedPoint, ToEncodedPoint};
use k256::elliptic_curve::PrimeField;

pub const CARDS: usize = 5;
/// on every card
pub const POSTAGE: u64 = 10_000;
/// The approved file (user 2026-12-31), byte for byte; `main` checks its SHA-256 at every start
pub const MINT: &str = include_str!("../mint.html");
pub const MINT_SHA256: &str = "6789b336db4b7e683582e1cf7fb9e3dccb7b071a1c184c0f9595dc1bc0b46700";
/// SIGHASH_ALL | SIGHASH_ANYONECANPAY
pub const BUYER_SIGHASH: u8 = 0x81;
/// not replaceable (BIP125): a pack that falls out takes all later ones with it
const SEQUENCE: u32 = u32::MAX;

fn varint(n: usize) -> Vec<u8> {
    match n {
        0..=0xfc => vec![n as u8],
        0xfd..=0xffff => [&[0xfd][..], &(n as u16).to_le_bytes()].concat(),
        _ => [&[0xfe][..], &(n as u32).to_le_bytes()].concat(),
    }
}

fn with_len(b: &[u8]) -> Vec<u8> {
    [&varint(b.len())[..], b].concat()
}

/// at most 520 bytes
fn push(d: &[u8]) -> Vec<u8> {
    let head = match d.len() {
        0..=75 => vec![d.len() as u8],
        76..=255 => vec![0x4c, d.len() as u8],
        n => [&[0x4d][..], &(n as u16).to_le_bytes()].concat(),
    };
    [&head[..], d].concat()
}

fn tagged(tag: &str, msg: &[u8]) -> [u8; 32] {
    let t = sha256(tag.as_bytes());
    sha256(&[&t[..], &t, msg].concat())
}

/// little endian without zeros at the end (ord: pointer, index of a parent)
fn trimmed(mut b: Vec<u8>) -> Vec<u8> {
    while b.last() == Some(&0) {
        b.pop();
    }
    b
}

/// The main script's inscription: `<txid>i<n>`
#[derive(Clone, Debug, PartialEq)]
pub struct Parent {
    pub id: String,
    tag: Vec<u8>,
}

impl Parent {
    pub fn new(id: &str) -> Result<Parent, String> {
        let bad = || format!("{id}: not an inscription id");
        let (t, n) = id.split_once('i').ok_or_else(bad)?;
        let n: u32 = n.parse().ok().filter(|x: &u32| x.to_string() == n).ok_or_else(bad)?;
        if t.len() != 64 || t.bytes().any(|c| c.is_ascii_uppercase()) {
            return Err(bad());
        }
        let txid = Hash256::from_hex(t).map_err(|_| bad())?;
        // ord cuts zeros off the index only, never off the txid
        Ok(Parent { id: id.into(), tag: [&txid.0[..], &trimmed(n.to_le_bytes().to_vec())].concat() })
    }

    pub fn txid(&self) -> &str {
        &self.id[..64]
    }

    pub fn vout(&self) -> u32 {
        self.id[65..].parse().unwrap_or(0)
    }
}

/// The parent's coin as it lies now
#[derive(Clone, Debug, PartialEq)]
pub struct Coin {
    pub op: OutPoint,
    pub value: u64,
}

/// What the buyer decides, and the price
#[derive(Clone, Debug)]
pub struct Wish {
    /// x-only key that signs input 1
    pub x: [u8; 32],
    /// where the cards go
    pub to: Vec<u8>,
    pub price: u64,
}

pub struct Pack {
    /// the script with the five envelopes
    pub script: Vec<u8>,
    pub control: Vec<u8>,
    /// scriptPubKey of the payment
    pub pay_to: Vec<u8>,
    pub outputs: Vec<TxOut>,
}

/// P2WPKH script of a compressed key
pub fn own_script(key: &SigningKey) -> Vec<u8> {
    [&[0, 20][..], &hash160(key.verifying_key().to_encoded_point(true).as_bytes())].concat()
}

impl Pack {
    /// `own`: the script the parent lies on, `value`: what lies there, `payout`: where the price goes
    pub fn new(parent: &Parent, own: &[u8], value: u64, payout: &[u8], w: &Wish) -> Result<Pack, String> {
        let html = MINT.replace("PARENT_ID", &parent.id);
        let mut script = [&push(&w.x)[..], &[0xac]].concat();
        for k in 0..CARDS {
            script.extend([0x00, 0x63]);
            script.extend(push(b"ord"));
            script.extend([1, 1]);
            script.extend(push(b"text/html;charset=utf-8"));
            // the first card lies on the payment's first litoshi, which is output 1 already
            if k > 0 {
                script.extend([1, 2]);
                script.extend(push(&trimmed((value + k as u64 * POSTAGE).to_le_bytes().to_vec())));
            }
            script.extend([1, 3]);
            script.extend(push(&parent.tag));
            script.push(0);
            for c in html.as_bytes().chunks(520) {
                script.extend(push(c));
            }
            script.push(0x68);
        }
        let (q, parity) = tweak(&w.x, &leaf(&script))?;
        let out = |value: u64, s: &[u8]| TxOut { value, script_pubkey: s.to_vec() };
        let mut outputs = vec![out(value, own)];
        outputs.extend((0..CARDS).map(|_| out(POSTAGE, &w.to)));
        if w.price > 0 {
            outputs.push(out(w.price, payout));
        }
        Ok(Pack { control: [&[0xc0 | parity][..], &w.x].concat(), pay_to: [&[0x51, 0x20][..], &q].concat(), script, outputs })
    }

    /// What the payment must hold besides the pack's fee
    pub fn needs(&self) -> u64 {
        self.outputs[1..].iter().map(|o| o.value).sum()
    }

    /// The whole transaction; without a parent signature its place is empty
    fn tx(&self, coin: &Coin, payment: &Hash256, buyer: &[u8], parent_witness: Vec<Vec<u8>>) -> Tx {
        let input = |prevout: OutPoint, witness| TxIn { prevout, script_sig: Vec::new(), sequence: SEQUENCE, witness };
        Tx {
            version: 2, time: None, lock_time: 0, txid: Hash256::ZERO, raw: Vec::new(), hogex: false, outputs: self.outputs.clone(),
            inputs: vec![input(coin.op, parent_witness), input(OutPoint { txid: *payment, vout: 0 }, vec![buyer.to_vec(), self.script.clone(), self.control.clone()])],
        }
    }

    /// Virtual size, with the longest signatures there are
    pub fn vsize(&self) -> u64 {
        let coin = Coin { op: OutPoint { txid: Hash256::ZERO, vout: 0 }, value: 0 };
        let t = self.tx(&coin, &Hash256::ZERO, &[0; 65], vec![vec![0; 72], vec![0; 33]]);
        (t.encode_legacy().len() as u64 * 3 + encode(&t).len() as u64).div_ceil(4)
    }

    /// What the buyer signs (BIP341, script path, ANYONECANPAY): the payment and all outputs
    #[cfg(test)]
    pub fn buyer_hash(&self, payment: &Hash256, value: u64) -> [u8; 32] {
        let outs: Vec<u8> = self.outputs.iter().flat_map(|o| [&o.value.to_le_bytes()[..], &with_len(&o.script_pubkey)].concat()).collect();
        tagged("TapSighash", &[&[0, BUYER_SIGHASH][..], &2i32.to_le_bytes(), &0u32.to_le_bytes(), &sha256(&outs), &[2], &payment.0, &0u32.to_le_bytes(),
            &value.to_le_bytes(), &with_len(&self.pay_to), &SEQUENCE.to_le_bytes(), &leaf(&self.script), &[0], &u32::MAX.to_le_bytes()].concat())
    }

    /// Is this the buyer's signature for exactly this pack? Asked of Bitcoin Core's own script check.
    pub fn buyer_signed(&self, own: &[u8], coin: &Coin, payment: &Hash256, value: u64, sig: &[u8]) -> bool {
        sig.len() == 65 && sig[64] == BUYER_SIGHASH && self.check(&self.tx(coin, payment, sig, Vec::new()), own, coin.value, value, &[1]).is_ok()
    }

    fn check(&self, t: &Tx, own: &[u8], parent: u64, value: u64, inputs: &[usize]) -> Result<(), String> {
        let raw = encode(t);
        let spent = [(own, parent), (&self.pay_to[..], value)];
        let all = spent.map(|(s, v)| bitcoinconsensus::Utxo { script_pubkey: s.as_ptr(), script_pubkey_len: s.len() as u32, value: v as i64 });
        let flags = bitcoinconsensus::VERIFY_ALL_PRE_TAPROOT | bitcoinconsensus::VERIFY_TAPROOT;
        inputs.iter().try_for_each(|i| bitcoinconsensus::verify_with_flags(spent[*i].0, spent[*i].1, &raw, Some(&all), *i, flags).map_err(|e| format!("input {i}: {e:?}")))
    }

    /// The finished pack: signs the parent's coin and checks both inputs. Returns txid and bytes.
    pub fn sign(&self, key: &SigningKey, coin: &Coin, payment: &Hash256, value: u64, buyer: &[u8]) -> Result<(Hash256, Vec<u8>), String> {
        let own = own_script(key);
        let back = &self.outputs[0];
        if back.script_pubkey != own || back.value != coin.value {
            return Err("the parent would not come back whole".into());
        }
        if self.outputs.len() < 1 + CARDS || self.needs() > value {
            return Err("the payment is too small".into());
        }
        let mut t = self.tx(coin, payment, buyer, Vec::new());
        let sig: Signature = key.sign_prehash(&parent_hash(&t, &own, coin.value)).map_err(|e| e.to_string())?;
        let sig = sig.normalize_s().unwrap_or(sig);
        t.inputs[0].witness = vec![[sig.to_der().as_bytes(), &[1]].concat(), key.verifying_key().to_encoded_point(true).as_bytes().to_vec()];
        self.check(&t, &own, coin.value, value, &[0, 1])?;
        Ok((sha256d(&t.encode_legacy()), encode(&t)))
    }
}

fn leaf(script: &[u8]) -> [u8; 32] {
    tagged("TapLeaf", &[&[0xc0][..], &with_len(script)].concat())
}

/// Q = lift_x(x) + hashTapTweak(x || root)·G (BIP341)
fn tweak(x: &[u8; 32], root: &[u8; 32]) -> Result<([u8; 32], u8), String> {
    let e = k256::EncodedPoint::from_bytes([&[2][..], x].concat()).map_err(|_| "not a key")?;
    let p: Option<k256::AffinePoint> = k256::AffinePoint::from_encoded_point(&e).into();
    let t: Option<k256::Scalar> = k256::Scalar::from_repr(tagged("TapTweak", &[&x[..], root].concat()).into()).into();
    let q = k256::ProjectivePoint::from(p.ok_or("not a key on the curve")?) + k256::ProjectivePoint::GENERATOR * t.ok_or("tweak out of range")?;
    let q = q.to_affine().to_encoded_point(true);
    let b = q.as_bytes();
    Ok((b.get(1..33).and_then(|v| v.try_into().ok()).ok_or("no point")?, b[0] & 1))
}

/// BIP143, SIGHASH_ALL, input 0 (P2WPKH)
fn parent_hash(t: &Tx, own: &[u8], value: u64) -> [u8; 32] {
    let point = |i: &TxIn| [&i.prevout.txid.0[..], &i.prevout.vout.to_le_bytes()].concat();
    let points: Vec<u8> = t.inputs.iter().flat_map(point).collect();
    let sequences: Vec<u8> = t.inputs.iter().flat_map(|i| i.sequence.to_le_bytes()).collect();
    let outs: Vec<u8> = t.outputs.iter().flat_map(|o| [&o.value.to_le_bytes()[..], &with_len(&o.script_pubkey)].concat()).collect();
    let code = [&[0x19, 0x76, 0xa9, 0x14][..], &own[2..], &[0x88, 0xac]].concat();
    sha256d(&[&t.version.to_le_bytes()[..], &sha256d(&points).0, &sha256d(&sequences).0, &point(&t.inputs[0]), &code, &value.to_le_bytes(),
        &t.inputs[0].sequence.to_le_bytes(), &sha256d(&outs).0, &t.lock_time.to_le_bytes(), &1u32.to_le_bytes()].concat()).0
}

/// With witness (BIP144)
pub fn encode(t: &Tx) -> Vec<u8> {
    let base = t.encode_legacy();
    let end = base.len() - 4;
    let mut o = [&base[..4], &[0, 1], &base[4..end]].concat();
    for i in &t.inputs {
        o.extend(varint(i.witness.len()));
        i.witness.iter().for_each(|w| o.extend(with_len(w)));
    }
    o.extend(&base[end..]);
    o
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use arcade_chain::hash::sha256;

    pub const ID: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeffi0";
    pub fn key(n: u8) -> SigningKey {
        SigningKey::from_slice(&[n; 32]).unwrap()
    }
    pub fn buyer() -> k256::schnorr::SigningKey {
        k256::schnorr::SigningKey::from_bytes(&[7; 32]).unwrap()
    }
    pub fn wish(price: u64) -> Wish {
        Wish { x: buyer().verifying_key().to_bytes().into(), to: own_script(&key(9)), price }
    }
    pub fn sign_as_buyer(p: &Pack, payment: &Hash256, value: u64) -> Vec<u8> {
        let s = buyer().sign_prehash_with_aux_rand(&p.buyer_hash(payment, value), &[0; 32]).unwrap();
        [&s.to_bytes()[..], &[BUYER_SIGHASH]].concat()
    }
    pub fn coin(n: u8) -> Coin {
        Coin { op: OutPoint { txid: Hash256([n; 32]), vout: 0 }, value: 10_000 }
    }
    fn made(price: u64) -> Pack {
        Pack::new(&Parent::new(ID).unwrap(), &own_script(&key(3)), 10_000, &own_script(&key(5)), &wish(price)).unwrap()
    }

    #[test]
    fn the_mint_file_is_the_approved_one() {
        assert_eq!(Hash256(sha256(MINT.as_bytes())).0.iter().map(|b| format!("{b:02x}")).collect::<String>(), MINT_SHA256);
    }

    #[test]
    fn a_pack_is_signed_and_holds_on_any_parent_coin() {
        let (p, pay) = (made(1_000_000), Hash256([1; 32]));
        let value = p.needs() + 2_000;
        let sig = sign_as_buyer(&p, &pay, value);
        // the buyer signed once; the parent's coin moves on with every pack
        for n in [2, 40] {
            assert!(p.buyer_signed(&own_script(&key(3)), &coin(n), &pay, value, &sig));
            let (id, raw) = p.sign(&key(3), &coin(n), &pay, value, &sig).unwrap();
            let t = Tx::parse(&raw).unwrap();
            assert_eq!((t.txid, t.inputs[0].prevout, t.outputs.len()), (id, coin(n).op, 7));
            assert_eq!(t.outputs[0], TxOut { value: 10_000, script_pubkey: own_script(&key(3)) });
            assert!(t.outputs[1..6].iter().all(|o| o.value == POSTAGE && o.script_pubkey == own_script(&key(9))));
            assert_eq!(t.outputs[6], TxOut { value: 1_000_000, script_pubkey: own_script(&key(5)) });
            assert!(p.vsize() - (t.encode_legacy().len() as u64 * 3 + raw.len() as u64).div_ceil(4) <= 1);
        }
        assert_eq!(made(0).outputs.len(), 6);
    }

    #[test]
    fn every_change_breaks_the_buyers_signature() {
        let (p, pay, own) = (made(1_000_000), Hash256([1; 32]), own_script(&key(3)));
        let value = p.needs() + 2_000;
        let sig = sign_as_buyer(&p, &pay, value);
        let ok = |p: &Pack, pay: &Hash256, v: u64, s: &[u8]| p.buyer_signed(&own, &coin(2), pay, v, s);
        assert!(ok(&p, &pay, value, &sig));
        assert!(!ok(&made(999_999), &pay, value, &sig));
        assert!(!ok(&p, &Hash256([8; 32]), value, &sig));
        assert!(!ok(&p, &pay, value + 1, &sig));
        assert!(!ok(&p, &pay, value, &sig[..64]));
        let mut plain = sig.clone();
        plain[64] = 1;
        assert!(!ok(&p, &pay, value, &plain));
        // a wrong key for the parent, too little money
        assert!(p.sign(&key(4), &coin(2), &pay, value, &sig).is_err());
        assert!(p.sign(&key(3), &coin(2), &pay, p.needs() - 1, &sig).is_err());
    }

    #[test]
    fn the_five_envelopes_point_to_their_own_outputs() {
        let p = made(0);
        let find = |what: &[u8]| p.script.windows(what.len()).filter(|w| *w == what).count();
        assert_eq!(find(b"\x00\x63\x03ord\x01\x01"), CARDS);
        assert_eq!(find(MINT.replace("PARENT_ID", ID).as_bytes()), CARDS);
        for k in 1..CARDS as u64 {
            let at = (10_000 + k * POSTAGE).to_le_bytes();
            assert_eq!(find(&[&[1, 2, 2][..], &at[..2]].concat()), 1, "card {k}");
        }
        // the parent as ord reads it: txid in internal order, index 0 cut off
        let tag = Parent::new(ID).unwrap().tag;
        assert_eq!((tag.len(), tag[0], tag[31]), (32, 0xff, 0x00));
        for bad in ["", "i0", &ID[1..], &format!("{}i00", &ID[..64]), &ID.to_uppercase()] {
            assert!(Parent::new(bad).is_err(), "{bad}");
        }
    }
}
