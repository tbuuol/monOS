//! The cases of Kotia Core 28 for its addresses and script rules (src/test/p2mr_tests.cpp, kotia_tests.cpp,
//! key_io_tests.cpp; MIT) with its own test data, which was made by an implementation that shares no code with it.
//! Everything goes the way of a transaction in a block: `consensus::tx_scripts` with the flags of its height.

use crate::kotia::{self, script_flags, PARAMS};
use crate::{mldsa, pool, switch};
use arcade_chain::encode::write_varint;
use arcade_chain::hash::{hash160, sha256, sha256d};
use arcade_chain::sigops::{height_push, is_kotia_q};
use arcade_chain::{Block, Hash256, Header, OutPoint, Tx, TxIn, TxOut};
use chaind_core::addr::{address_of, script_of};
use chaind_core::consensus::{self, Spent};
use k256::ecdsa::signature::hazmat::PrehashSigner;
use k256::elliptic_curve::ops::Reduce;
use k256::elliptic_curve::point::AffineCoordinates;
use k256::{ecdsa, schnorr, ProjectivePoint, Scalar, U256};
use serde_json::Value;

/// the first block with SegWit, Taproot and P2MR, and the last one without
pub const ON: u32 = 1_581_000;
const BEFORE: u32 = ON - 1;
const TIME: u32 = 1_700_000_016;
const COIN: u64 = 100_000_000;
/// the leaf version of a P2MR script, and the control block of a tree that is this script alone
const LEAF: u8 = 0xc0;
const ALONE: u8 = 0xc1;

const OP_1: u8 = 0x51;
const OP_2: u8 = 0x52;
const OP_VERIFY: u8 = 0x69;
const OP_DROP: u8 = 0x75;
const OP_2DUP: u8 = 0x6e;
const OP_NOT: u8 = 0x91;
const OP_NUMEQUAL: u8 = 0x9c;
const OP_CODESEPARATOR: u8 = 0xab;
const OP_CHECKSIG: u8 = 0xac;
const OP_CHECKSIGVERIFY: u8 = 0xad;
const OP_CHECKSIGADD: u8 = 0xba;

const ANYONE_CAN_PAY: u8 = 0x80;

/// Runs `f` in a world where the new kinds start with block ON.
pub fn started<R>(f: impl FnOnce() -> R) -> R {
    switch::tests::with_start(ON, f)
}

fn hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

/// A push as Core's `CScript() << vector` writes it.
pub fn push(data: &[u8]) -> Vec<u8> {
    let n = data.len();
    let head = match n {
        0..=0x4b => vec![n as u8],
        0x4c..=0xff => vec![0x4c, n as u8],
        _ => [&[0x4d][..], &(n as u16).to_le_bytes()].concat(),
    };
    [&head[..], data].concat()
}

/// Bytes with their number in front, as in a transaction.
fn sized(data: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    write_varint(&mut o, data.len() as u64);
    o.extend(data);
    o
}

fn tagged(tag: &str, data: &[u8]) -> [u8; 32] {
    let t = sha256(tag.as_bytes());
    sha256(&[&t[..], &t, data].concat())
}

pub fn leaf_hash(script: &[u8], version: u8) -> [u8; 32] {
    tagged("TapLeaf", &[&[version][..], &sized(script)].concat())
}

fn branch(a: [u8; 32], b: [u8; 32]) -> [u8; 32] {
    let (left, right) = if a <= b { (a, b) } else { (b, a) };
    tagged("TapBranch", &[left, right].concat())
}

/// The output that pays to this tree: witness version 2.
pub fn pay_to(root: [u8; 32]) -> Vec<u8> {
    [&[OP_2, 32][..], &root].concat()
}

/// Making keys and signatures with OpenSSL, as Kotia Core's pqkey.cpp does. The program itself only checks them.
mod openssl {
    use std::ffi::{c_char, c_int, c_uint, c_void};
    use std::ptr::{null, null_mut};

    #[repr(C)]
    struct Param {
        key: *const c_char,
        data_type: c_uint,
        data: *mut c_void,
        data_size: usize,
        return_size: usize,
    }
    const OCTET_STRING: c_uint = 5;

    extern "C" {
        fn EVP_PKEY_CTX_new_from_name(lib: *mut c_void, name: *const c_char, query: *const c_char) -> *mut c_void;
        fn EVP_PKEY_CTX_free(ctx: *mut c_void);
        fn EVP_PKEY_keygen_init(ctx: *mut c_void) -> c_int;
        fn EVP_PKEY_CTX_set_params(ctx: *mut c_void, params: *const Param) -> c_int;
        fn EVP_PKEY_generate(ctx: *mut c_void, key: *mut *mut c_void) -> c_int;
        fn EVP_PKEY_get_octet_string_param(key: *const c_void, name: *const c_char, buf: *mut u8, max: usize, len: *mut usize) -> c_int;
        fn EVP_PKEY_free(key: *mut c_void);
        fn EVP_MD_CTX_new() -> *mut c_void;
        fn EVP_MD_CTX_free(ctx: *mut c_void);
        fn EVP_DigestSignInit(ctx: *mut c_void, pctx: *mut *mut c_void, md: *const c_void, engine: *mut c_void, key: *mut c_void) -> c_int;
        fn EVP_DigestSign(ctx: *mut c_void, sig: *mut u8, len: *mut usize, data: *const u8, n: usize) -> c_int;
    }

    pub struct Secret(*mut c_void);

    impl Secret {
        pub fn from_seed(seed: &[u8; 32]) -> Secret {
            let mut key = null_mut();
            let params = [
                Param { key: c"seed".as_ptr(), data_type: OCTET_STRING, data: seed.as_ptr() as *mut c_void, data_size: seed.len(), return_size: usize::MAX },
                Param { key: null(), data_type: 0, data: null_mut(), data_size: 0, return_size: 0 },
            ];
            unsafe {
                let ctx = EVP_PKEY_CTX_new_from_name(null_mut(), c"ML-DSA-44".as_ptr(), null());
                assert!(!ctx.is_null());
                assert!(EVP_PKEY_keygen_init(ctx) > 0 && EVP_PKEY_CTX_set_params(ctx, params.as_ptr()) > 0 && EVP_PKEY_generate(ctx, &mut key) > 0);
                EVP_PKEY_CTX_free(ctx);
            }
            Secret(key)
        }

        pub fn public(&self) -> Vec<u8> {
            let (mut buf, mut n) = (vec![0; super::mldsa::KEY_SIZE], 0);
            assert!(unsafe { EVP_PKEY_get_octet_string_param(self.0, c"pub".as_ptr(), buf.as_mut_ptr(), buf.len(), &mut n) } > 0);
            assert_eq!(n, buf.len());
            buf
        }

        pub fn sign(&self, hash: &[u8; 32]) -> Vec<u8> {
            let mut buf = vec![0; super::mldsa::SIGNATURE_SIZE];
            let mut n = buf.len();
            unsafe {
                let ctx = EVP_MD_CTX_new();
                assert!(EVP_DigestSignInit(ctx, null_mut(), null(), null_mut(), self.0) > 0);
                assert!(EVP_DigestSign(ctx, buf.as_mut_ptr(), &mut n, hash.as_ptr(), hash.len()) > 0);
                EVP_MD_CTX_free(ctx);
            }
            assert_eq!(n, buf.len());
            buf
        }
    }

    impl Drop for Secret {
        fn drop(&mut self) {
            unsafe { EVP_PKEY_free(self.0) }
        }
    }
}

/// An ML-DSA-44 key of the tests; its seed counts up from `first`, as in Kotia Core's.
pub struct Key {
    secret: openssl::Secret,
    pub public: Vec<u8>,
}

impl Key {
    pub fn new(first: u8) -> Key {
        mldsa::ready().unwrap();
        let secret = openssl::Secret::from_seed(&std::array::from_fn(|i| first + i as u8));
        let public = secret.public();
        Key { secret, public }
    }

    /// As it stands in a P2MR script.
    pub fn in_script(&self) -> Vec<u8> {
        [&[0x44][..], &sha256(&self.public)].concat()
    }

    /// The script of a `qkot1z...` address: this key alone.
    pub fn script(&self) -> Vec<u8> {
        [&push(&self.in_script())[..], &[OP_CHECKSIG]].concat()
    }

    /// The output script of its Q address.
    pub fn q_script(&self) -> Vec<u8> {
        [&push(&hash160(&self.public))[..], &[0xb3]].concat()
    }

    /// The input script for a coin of its Q address: the key and the signature in pieces of 520 bytes.
    pub fn q_input(&self, hash: &[u8; 32]) -> Vec<u8> {
        self.q_parts(hash).iter().flat_map(|p| push(p)).collect()
    }

    fn q_parts(&self, hash: &[u8; 32]) -> Vec<Vec<u8>> {
        [&self.public, &self.secret.sign(hash)].iter().flat_map(|d| d.chunks(520)).map(|p| p.to_vec()).collect()
    }
}

/// What a signature for a script of a tree covers besides the transaction.
#[derive(Clone)]
pub struct Options {
    hash_type: u8,
    annex: Option<Vec<u8>>,
    code_separator: u32,
}

impl Default for Options {
    fn default() -> Options {
        Options { hash_type: 0, annex: None, code_separator: u32::MAX }
    }
}

/// A transaction and the coins it spends.
#[derive(Clone)]
pub struct Spend {
    pub tx: Tx,
    pub coins: Vec<(u64, Vec<u8>)>,
}

fn input(id: u8, vout: u32) -> TxIn {
    TxIn { prevout: OutPoint { txid: Hash256([id; 32]), vout }, script_sig: vec![], sequence: u32::MAX, witness: vec![] }
}

fn output(o: &TxOut) -> Vec<u8> {
    [&o.value.to_le_bytes()[..], &sized(&o.script_pubkey)].concat()
}

fn outpoint(i: &TxIn) -> Vec<u8> {
    [&i.prevout.txid.0[..], &i.prevout.vout.to_le_bytes()].concat()
}

/// A transaction of Kotia as its bytes (Kotia Core 28 SerializeTransaction): the marker comes behind the time.
pub fn encode(t: &Tx) -> Vec<u8> {
    let mut o = t.version.to_le_bytes().to_vec();
    o.extend(t.time.unwrap().to_le_bytes());
    let witness = t.inputs.iter().any(|i| !i.witness.is_empty());
    if witness {
        o.extend([0, 1]);
    }
    write_varint(&mut o, t.inputs.len() as u64);
    for i in &t.inputs {
        o.extend(outpoint(i));
        o.extend(sized(&i.script_sig));
        o.extend(i.sequence.to_le_bytes());
    }
    write_varint(&mut o, t.outputs.len() as u64);
    t.outputs.iter().for_each(|x| o.extend(output(x)));
    if witness {
        for i in &t.inputs {
            write_varint(&mut o, i.witness.len() as u64);
            i.witness.iter().for_each(|x| o.extend(sized(x)));
        }
    }
    o.extend(t.lock_time.to_le_bytes());
    o
}

impl Spend {
    /// One with two inputs. The first one is the subject of the tests, the second one anybody could spend.
    fn of(script: Vec<u8>) -> Spend {
        let out = |value, op| TxOut { value, script_pubkey: vec![op] };
        Spend {
            tx: Tx {
                version: 2,
                time: Some(TIME),
                inputs: vec![input(7, 0), input(8, 1)],
                outputs: vec![out(4 * COIN, OP_1), out(3 * COIN, OP_2)],
                lock_time: 0,
                txid: Hash256::ZERO,
                raw: vec![],
                hogex: false,
            },
            coins: vec![(5 * COIN, script), (3 * COIN, vec![OP_1])],
        }
    }

    fn stack(&mut self) -> &mut Vec<Vec<u8>> {
        &mut self.tx.inputs[0].witness
    }

    /// The same as the node reads it from its bytes.
    pub fn read(&self) -> Tx {
        let t = Tx::parse_with(&encode(&self.tx), &PARAMS.format).unwrap();
        assert_eq!((&t.inputs, &t.outputs), (&self.tx.inputs, &self.tx.outputs));
        t
    }

    /// The first input whose script says no in the block at `height`. Any other error is a mistake of the test.
    fn refused_at(&self, height: u32) -> Option<usize> {
        let tx = self.read();
        let spent: Vec<Spent> = self.coins.iter().map(|(value, script)| Spent { value: *value, script, height: 1, coinbase: false, pegout: false }).collect();
        let e = consensus::tx_scripts(&PARAMS, &tx, &spent, height, script_flags(tx.time.unwrap(), height)).err()?;
        let (i, why) = e.why.strip_prefix("input ").and_then(|x| x.split_once(": ")).unwrap_or_else(|| panic!("{}", e.why));
        assert!(why.starts_with("script check failed (ERR_SCRIPT)"), "{}", e.why);
        Some(i.parse().unwrap())
    }

    /// Does the script of the first input say yes once the new kinds are on?
    fn ok(&self) -> bool {
        self.ok_at(ON)
    }

    fn ok_at(&self, height: u32) -> bool {
        self.refused_at(height).inspect(|i| assert_eq!(*i, 0, "the other input")).is_none()
    }

    /// The same with one thing changed.
    fn with(&self, change: impl FnOnce(&mut Spend)) -> Spend {
        let mut s = self.clone();
        change(&mut s);
        s
    }

    /// What is signed for input `i` (doc/p2mr.md; for Taproot BIP 341 and 342 with the time behind the version). `leaf`:
    /// the script it is for, None: the key itself.
    fn message(&self, i: usize, leaf: Option<&[u8; 32]>, o: &Options) -> Vec<u8> {
        let (t, only_this, kind) = (&self.tx, o.hash_type & ANYONE_CAN_PAY != 0, o.hash_type & 3);
        let all = |f: &dyn Fn(usize) -> Vec<u8>| sha256(&(0..t.inputs.len()).flat_map(f).collect::<Vec<u8>>());
        let amount = |n: usize| self.coins[n].0.to_le_bytes().to_vec();
        let script = |n: usize| sized(&self.coins[n].1);
        let sequence = |n: usize| t.inputs[n].sequence.to_le_bytes().to_vec();
        let place = |n: usize| outpoint(&t.inputs[n]);
        let mut m = vec![o.hash_type];
        m.extend(t.version.to_le_bytes());
        m.extend(t.time.unwrap().to_le_bytes());
        m.extend(t.lock_time.to_le_bytes());
        if !only_this {
            m.extend([all(&place), all(&amount), all(&script), all(&sequence)].concat());
        }
        if kind < 2 {
            m.extend(sha256(&t.outputs.iter().flat_map(output).collect::<Vec<u8>>()));
        }
        m.push(2 * leaf.is_some() as u8 + o.annex.is_some() as u8);
        if only_this {
            m.extend([place(i), amount(i), script(i), sequence(i)].concat());
        } else {
            m.extend((i as u32).to_le_bytes());
        }
        if let Some(a) = &o.annex {
            m.extend(sha256(&sized(a)));
        }
        if kind == 3 {
            m.extend(sha256(&output(&t.outputs[i])));
        }
        if let Some(leaf) = leaf {
            m.extend(leaf);
            m.push(0);
            m.extend(o.code_separator.to_le_bytes());
        }
        m
    }

    fn p2mr_hash(&self, i: usize, script: &[u8], o: &Options) -> [u8; 32] {
        tagged("KotiaP2MRSighash", &[&[0][..], &self.message(i, Some(&leaf_hash(script, LEAF)), o)].concat())
    }

    /// The signature for a script of a P2MR tree as it stands in the witness: with its key, and with its hash type if it
    /// has one.
    pub fn p2mr_sign(&self, i: usize, key: &Key, script: &[u8], o: &Options) -> Vec<u8> {
        let kind = Some(o.hash_type).filter(|x| *x != 0);
        [&key.public[..], &key.secret.sign(&self.p2mr_hash(i, script, o))].concat().into_iter().chain(kind).collect()
    }

    fn sign(&self, key: &Key, script: &[u8]) -> Vec<u8> {
        self.p2mr_sign(0, key, script, &Options::default())
    }

    /// The hash of the first kind (SIGHASH_ALL), for a `K...` and a `Q...` address.
    pub fn plain_hash(&self, i: usize, script_code: &[u8]) -> [u8; 32] {
        let mut t = self.tx.clone();
        for (n, x) in t.inputs.iter_mut().enumerate() {
            x.witness.clear();
            x.script_sig = if n == i { script_code.to_vec() } else { vec![] };
        }
        sha256d(&[&encode(&t)[..], &1u32.to_le_bytes()].concat()).0
    }

    /// The hash of witness version 0 (BIP 143, SIGHASH_ALL). `time`: false leaves the time out, as Bitcoin has it.
    pub fn v0_hash(&self, i: usize, script_code: &[u8], time: bool) -> [u8; 32] {
        let t = &self.tx;
        let all = |f: &dyn Fn(&TxIn) -> Vec<u8>| sha256d(&t.inputs.iter().flat_map(f).collect::<Vec<u8>>()).0;
        let mut m = t.version.to_le_bytes().to_vec();
        if time {
            m.extend(t.time.unwrap().to_le_bytes());
        }
        m.extend(all(&outpoint));
        m.extend(all(&|x| x.sequence.to_le_bytes().to_vec()));
        m.extend(outpoint(&t.inputs[i]));
        m.extend(sized(script_code));
        m.extend(self.coins[i].0.to_le_bytes());
        m.extend(t.inputs[i].sequence.to_le_bytes());
        m.extend(sha256d(&t.outputs.iter().flat_map(output).collect::<Vec<u8>>()).0);
        m.extend(t.lock_time.to_le_bytes());
        m.extend(1u32.to_le_bytes());
        sha256d(&m).0
    }

    /// The hash of witness version 1 for a key (`leaf` None) or a script.
    pub fn v1_hash(&self, i: usize, leaf: Option<&[u8; 32]>, tag: &str) -> [u8; 32] {
        tagged(tag, &[&[0][..], &self.message(i, leaf, &Options::default())].concat())
    }
}

/// Does a script with these elements on the stack say yes? It is the only one of its tree.
fn run(script: &[u8], stack: &[Vec<u8>]) -> bool {
    let mut s = Spend::of(pay_to(leaf_hash(script, LEAF)));
    *s.stack() = [stack, &[script.to_vec(), vec![ALONE]]].concat();
    s.ok()
}

// ---- the keys that are not new ----

pub fn ecdsa_key() -> (ecdsa::SigningKey, Vec<u8>) {
    let sk = ecdsa::SigningKey::from_slice(&[1; 32]).unwrap();
    let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
    (sk, pk)
}

/// DER with a low S, and SIGHASH_ALL
pub fn ecdsa_sign(sk: &ecdsa::SigningKey, hash: &[u8; 32]) -> Vec<u8> {
    let s: ecdsa::Signature = sk.sign_prehash(hash).unwrap();
    [s.normalize_s().unwrap_or(s).to_der().as_bytes(), &[1]].concat()
}

/// The Schnorr key of Kotia Core's tests (32 times 01), and its public one as BIP 340 writes it
pub fn schnorr_key() -> (schnorr::SigningKey, [u8; 32]) {
    let sk = schnorr::SigningKey::from_bytes(&[1; 32]).unwrap();
    let pk = sk.verifying_key().to_bytes().into();
    (sk, pk)
}

pub fn schnorr_sign(sk: &schnorr::SigningKey, hash: &[u8; 32]) -> Vec<u8> {
    sk.sign_raw(hash, &[0; 32]).unwrap().to_bytes().to_vec()
}

#[test]
fn the_vectors_of_kotia_core() {
    let v: Value = serde_json::from_str(include_str!("../testdata/p2mr_vectors.json")).unwrap();
    let s = |x: &Value| x.as_str().unwrap().to_string();
    let bytes = |x: &Value| hex(x.as_str().unwrap());

    let keys = v["keys"].as_array().unwrap();
    for k in keys {
        let key = Key::new(bytes(&k["seed"])[0]);
        assert_eq!((&key.public, key.in_script()), (&bytes(&k["publicKey"]), bytes(&k["inScript"])));
    }

    let trees = v["trees"].as_array().unwrap();
    for t in trees {
        let root = bytes(&t["merkleRoot"]);
        let script = bytes(&t["scriptPubKey"]);
        assert_eq!(script, pay_to(root.clone().try_into().unwrap()));
        let main = s(&t["addresses"]["main"]);
        assert_eq!(address_of(&PARAMS, &script), Some(("witness_v2_p2mr", main.clone())));
        assert_eq!(script_of(&PARAMS, &main), Some(script));
        for other in ["test", "regtest"] {
            assert_eq!(script_of(&PARAMS, &s(&t["addresses"][other])), None, "an address of another network");
        }
        for leaf in t["leaves"].as_array().unwrap() {
            let hash = leaf_hash(&bytes(&leaf["script"]), leaf["leafVersion"].as_u64().unwrap() as u8);
            assert_eq!(hash.to_vec(), bytes(&leaf["leafHash"]));
            let control = bytes(&leaf["controlBlock"]);
            assert_eq!(control[1..].chunks(32).fold(hash, |h, n| branch(h, n.try_into().unwrap())).to_vec(), root);
        }
    }

    let txs = v["transactions"].as_array().unwrap();
    assert_eq!((keys.len(), trees.len(), txs.len()), (3, 3, 4));
    started(|| {
        for t in txs {
            let what = s(&t["comment"]);
            let raw = bytes(&t["tx"]);
            let tx = Tx::parse_with(&raw, &PARAMS.format).unwrap();
            assert_eq!(encode(&tx), raw, "{what}");
            let coins = t["spentCoins"].as_array().unwrap().iter().map(|c| (c["amount"].as_u64().unwrap(), bytes(&c["scriptPubKey"]))).collect();
            let mut spend = Spend { tx, coins };
            for (i, x) in t["inputs"].as_array().unwrap().iter().enumerate() {
                let leaf = &trees[x["tree"].as_u64().unwrap() as usize]["leaves"][x["leaf"].as_u64().unwrap() as usize];
                let o = Options {
                    hash_type: x["hashType"].as_u64().unwrap() as u8,
                    annex: x["annex"].as_str().map(hex),
                    code_separator: x["codeSeparator"].as_u64().unwrap() as u32,
                };
                let script = bytes(&leaf["script"]);
                assert_eq!(spend.message(i, Some(&leaf_hash(&script, LEAF)), &o), bytes(&x["message"]), "{what}, input {i}");
                assert_eq!(spend.p2mr_hash(i, &script, &o).to_vec(), bytes(&x["signatureHash"]), "{what}, input {i}");
            }
            assert_eq!(spend.refused_at(ON), None, "{what}");
            assert_eq!(spend.refused_at(BEFORE), None, "{what}: until then anybody could take these coins");
            // every part of the witness counts
            for i in 0..spend.tx.inputs.len() {
                for n in 0..spend.tx.inputs[i].witness.len() {
                    let at = spend.tx.inputs[i].witness[n].len() / 2;
                    if spend.tx.inputs[i].witness[n].is_empty() {
                        continue;
                    }
                    spend.tx.inputs[i].witness[n][at] ^= 1;
                    assert_eq!(spend.refused_at(ON), Some(i), "{what}, input {i}, element {n}");
                    spend.tx.inputs[i].witness[n][at] ^= 1;
                }
            }
        }
    });
}

#[test]
fn addresses_are_those_of_kotia_core() {
    let list = |s: &str| serde_json::from_str::<Vec<Value>>(s).unwrap();
    let turned = |a: &str| a.chars().map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect::<String>();
    let mut kinds = std::collections::BTreeMap::new();
    for e in list(include_str!("../testdata/key_io_valid.json")) {
        let (a, is) = (e[0].as_str().unwrap(), &e[2]);
        let script = hex(e[1].as_str().unwrap());
        if is["isPrivkey"] == true {
            assert_eq!(script_of(&PARAMS, a), None, "a key is no address");
        } else if is["chain"] == "main" {
            assert_eq!(script_of(&PARAMS, a).as_ref(), Some(&script), "{a}");
            let (kind, back) = address_of(&PARAMS, &script).unwrap();
            assert_eq!(back, a);
            *kinds.entry(kind).or_insert(0) += 1;
            // the kinds in small letters may be written in capitals too
            assert_eq!(script_of(&PARAMS, &turned(a)), (is["tryCaseFlip"] == true).then_some(script), "{a}");
        } else if !is_kotia_q(&script) {
            assert_eq!(script_of(&PARAMS, a), None, "{a}: of another network");
        }
    }
    let known = ["pqkeyhash", "pubkeyhash", "scripthash", "witness_v0_keyhash", "witness_v0_scripthash", "witness_v1_taproot", "witness_v2_p2mr"];
    assert_eq!(kinds.keys().copied().collect::<Vec<_>>(), known);
    let wrong = list(include_str!("../testdata/key_io_invalid.json"));
    assert!(wrong.len() > 50);
    for e in wrong {
        assert_eq!(script_of(&PARAMS, e[0].as_str().unwrap()), None, "{e}");
    }
}

#[test]
fn a_script_with_one_key() {
    started(|| {
        let key = Key::new(1);
        let script = key.script();
        assert_eq!(script.len(), 35);
        let to = pay_to(leaf_hash(&script, LEAF));
        let mut good = Spend::of(to.clone());
        *good.stack() = vec![good.sign(&key, &script), script.clone(), vec![ALONE]];
        assert!(good.ok());

        // the signature covers the whole transaction with its time, and all coins it spends; nothing in the witness can
        // be another way
        type Change = (&'static str, Box<dyn Fn(&mut Spend)>);
        fn change(what: &'static str, f: impl Fn(&mut Spend) + 'static) -> Change {
            (what, Box::new(f))
        }
        let other = Key::new(2);
        let theirs = good.sign(&other, &script);
        let changes = [
            change("time", |s| s.tx.time = Some(TIME + 1)),
            change("version", |s| s.tx.version += 1),
            change("lock time", |s| s.tx.lock_time += 1),
            change("amount of an output", |s| s.tx.outputs[1].value -= 1),
            change("an output less", |s| drop(s.tx.outputs.pop())),
            change("another coin", |s| s.tx.inputs[1].prevout.vout += 1),
            change("sequence", |s| s.tx.inputs[1].sequence -= 1),
            change("amount of the coin", |s| s.coins[0].0 += 1),
            change("amount of the other coin", |s| s.coins[1].0 += 1),
            change("script of the other coin", |s| s.coins[1].1.push(OP_2)),
            // key and signature
            change("first byte of the key", |s| s.stack()[0][0] ^= 1),
            change("last byte of the key", |s| s.stack()[0][mldsa::KEY_SIZE - 1] ^= 1),
            change("first byte of the signature", |s| s.stack()[0][mldsa::KEY_SIZE] ^= 1),
            change("last byte of the signature", |s| *s.stack()[0].last_mut().unwrap() ^= 1),
            change("a byte less", |s| { s.stack()[0].pop(); }),
            change("64 bytes", |s| s.stack()[0].truncate(64)),
            change("hash type 0 spelled out", |s| s.stack()[0].push(0)),
            change("hash type 4", |s| s.stack()[0].push(4)),
            change("another hash type", |s| s.stack()[0].push(1)),
            change("longer than any signature", |s| s.stack()[0].resize(3734, 0)),
            change("no signature", |s| s.stack()[0].clear()),
            change("a signature of another key", move |s| s.stack()[0] = theirs.clone()),
            // script and control block
            change("no witness", |s| s.stack().clear()),
            change("one element", |s| s.stack().truncate(1)),
            change("nothing to check", |s| drop(s.stack().remove(0))),
            change("an element more", |s| s.stack().insert(0, vec![1])),
            change("another script", |s| *s.stack()[1].last_mut().unwrap() ^= 1),
            change("control block without the lowest bit", |s| s.stack()[2][0] = 0xc0),
            change("another leaf version", |s| s.stack()[2][0] = 0xc3),
            change("no control block", |s| s.stack()[2].clear()),
            change("control block of 2 bytes", |s| s.stack()[2].resize(2, 0)),
            change("control block of another tree", |s| s.stack()[2].resize(33, 0)),
            change("something in the input script", |s| s.tx.inputs[0].script_sig.push(OP_1)),
        ];
        for (what, f) in changes {
            assert!(!good.with(f).ok(), "{what}");
        }

        // until the start anybody can take what is paid there
        let anyone = Spend::of(to.clone());
        assert!(anyone.ok_at(BEFORE) && !anyone.ok());
        // the rule is not for P2SH, as with Taproot
        let mut wrapped = Spend::of([&[0xa9, 20][..], &hash160(&to), &[0x87]].concat());
        wrapped.tx.inputs[0].script_sig = push(&to);
        assert!(wrapped.ok());
        // and the pool takes neither: the first one never, the second one not as a coin
        let coin = |s: &Spend| chaind_core::mempool::Coin { value: 1, script: s.coins[0].1.clone(), height: 1, coinbase: false, pegout: false };
        let only = |s: &Spend, h| {
            let s = s.with(|s| s.tx.inputs.truncate(1)).with(|s| s.tx.outputs[1].script_pubkey = to.clone());
            pool::rule(&s.read(), &[coin(&s)], h).is_ok()
        };
        assert!(only(&good, ON) && !only(&good, BEFORE) && !only(&anyone, BEFORE) && !only(&wrapped, ON));
    });
}

#[test]
fn hash_types_say_what_is_signed() {
    started(|| {
        let key = Key::new(1);
        let script = key.script();
        let good = |hash_type: u8| {
            let mut s = Spend::of(pay_to(leaf_hash(&script, LEAF)));
            *s.stack() = vec![s.p2mr_sign(0, &key, &script, &Options { hash_type, ..Options::default() }), script.clone(), vec![ALONE]];
            assert!(s.ok(), "{hash_type:02x}");
            s
        };
        let (all, none, single) = (1, 2, 3);
        for kind in [all, none, single] {
            for only_this in [0, ANYONE_CAN_PAY] {
                let s = good(kind | only_this);
                let what = kind | only_this;
                // the time in every case
                assert!(!s.with(|s| s.tx.time = Some(TIME + 1)).ok(), "{what:02x}");
                assert!(!s.with(|s| s.coins[0].0 += 1).ok(), "{what:02x}");
                assert_eq!(s.with(|s| s.tx.outputs[0].value += 1).ok(), kind == none, "{what:02x}");
                assert_eq!(s.with(|s| s.tx.outputs[1].value += 1).ok(), kind != all, "{what:02x}");
                assert_eq!(s.with(|s| s.coins[1].0 += 1).ok(), only_this != 0, "{what:02x}");
                assert!(!s.with(|s| *s.stack()[0].last_mut().unwrap() ^= ANYONE_CAN_PAY).ok(), "{what:02x}");
            }
        }
        // the input has no output of its own
        assert!(!good(single).with(|s| s.tx.outputs.clear()).ok());
    });
}

#[test]
fn annex_and_code_separator_are_signed() {
    started(|| {
        let key = Key::new(1);
        let script = key.script();
        let annex = vec![0x50, 1, 2, 3];
        let mut s = Spend::of(pay_to(leaf_hash(&script, LEAF)));
        let sig = s.p2mr_sign(0, &key, &script, &Options { annex: Some(annex.clone()), ..Options::default() });
        *s.stack() = vec![sig, script.clone(), vec![ALONE], annex.clone()];
        assert!(s.ok());
        s.stack()[3][3] = 4;
        assert!(!s.ok());
        s.stack().pop();
        assert!(!s.ok());
        // one element that starts with 50 is no annex, and the control block is missing
        for stack in [vec![annex.clone()], vec![vec![ALONE], annex]] {
            *s.stack() = stack;
            assert!(!s.ok());
        }

        let separated = [&[OP_CODESEPARATOR][..], &script].concat();
        let mut s = Spend::of(pay_to(leaf_hash(&separated, LEAF)));
        let sig = s.p2mr_sign(0, &key, &separated, &Options { code_separator: 0, ..Options::default() });
        *s.stack() = vec![sig, separated.clone(), vec![ALONE]];
        assert!(s.ok());
        s.stack()[0] = s.sign(&key, &separated);
        assert!(!s.ok());
    });
}

#[test]
fn a_tree_of_scripts() {
    started(|| {
        let keys = [Key::new(1), Key::new(2), Key::new(3)];
        let (schnorr, schnorr_public) = schnorr_key();
        let k = |n: usize| push(&keys[n].in_script());
        // two of three; a key of the other kind with one of the new kind; one
        let two = [&k(0)[..], &[OP_CHECKSIG], &k(1), &[OP_CHECKSIGADD], &k(2), &[OP_CHECKSIGADD, OP_2, OP_NUMEQUAL]].concat();
        let both = [&push(&schnorr_public)[..], &[OP_CHECKSIGVERIFY], &k(0), &[OP_CHECKSIG]].concat();
        let one = keys[2].script();
        let leaf = |s: &[u8]| leaf_hash(s, LEAF);

        // ((two, both), one)
        let inner = branch(leaf(&two), leaf(&both));
        let control = |path: &[[u8; 32]]| [&[ALONE][..], &path.concat()].concat();
        let (for_two, for_both, for_one) = (control(&[leaf(&both), leaf(&one)]), control(&[leaf(&two), leaf(&one)]), control(&[inner]));
        let mut s = Spend::of(pay_to(branch(leaf(&one), inner)));

        // the last key is on top of the stack; an empty element stands for the signature that is missing
        for missing in 0..3 {
            let mut stack: Vec<Vec<u8>> = (0..3).rev().map(|i| if i == missing { vec![] } else { s.sign(&keys[i], &two) }).collect();
            stack.extend([two.clone(), for_two.clone()]);
            *s.stack() = stack;
            assert!(s.ok(), "without key {missing}");
            s.stack()[(4 - missing) % 3].clear();
            assert!(!s.ok(), "one is not enough");
        }
        let mut stack: Vec<Vec<u8>> = (0..3).rev().map(|i| s.sign(&keys[i], &two)).collect();
        stack.extend([two.clone(), for_two]);
        *s.stack() = stack;
        assert!(!s.ok(), "three are not two");
        s.stack().swap(0, 1);
        assert!(!s.ok(), "keys in another order");

        let theirs = schnorr_sign(&schnorr, &s.p2mr_hash(0, &both, &Options::default()));
        *s.stack() = vec![s.sign(&keys[0], &both), theirs, both.clone(), for_both.clone()];
        assert!(s.ok());
        assert!(!s.with(|s| s.tx.time = Some(TIME + 1)).ok());
        let for_another_script = s.sign(&keys[0], &two);
        assert!(!s.with(|s| s.stack()[0] = for_another_script).ok());

        *s.stack() = vec![s.sign(&keys[2], &one), one.clone(), for_one.clone()];
        assert!(s.ok());
        assert!(!s.with(|s| s.stack()[2] = for_both).ok());
        assert!(!s.with(|s| { s.stack()[2].pop(); }).ok());

        // it can be 128 levels deep
        let (mut path, mut node) = (Vec::new(), leaf(&one));
        for level in 1..=129u8 {
            let mut other = [0; 32];
            other[0] = level;
            path.push(other);
            node = branch(node, other);
            if level >= 127 {
                let mut deep = Spend::of(pay_to(node));
                *deep.stack() = vec![deep.sign(&keys[2], &one), one.clone(), control(&path)];
                assert_eq!(deep.ok(), level <= 128, "{level} levels");
            }
        }

        // leaves of another version are for later rules
        let anything = vec![0x6a];
        let mut later = Spend::of(pay_to(leaf_hash(&anything, 0xc2)));
        *later.stack() = vec![anything.clone(), vec![0xc3]];
        assert!(later.ok());
        assert!(!run(&anything, &[]), "with the version of today it is a script like any other");
    });
}

#[test]
fn keys_of_other_kinds() {
    started(|| {
        let key = Key::new(1);
        let big = vec![1; mldsa::KEY_SIZE + mldsa::SIGNATURE_SIZE];
        let check = |k: &[u8], sig: &[u8]| run(&[&push(k)[..], &[OP_CHECKSIG]].concat(), &[sig.to_vec()]);
        // a key that no rule knows yet takes every signature but an empty one, as in BIP 342
        for n in [1, 31, 34, 520] {
            assert!(check(&vec![0x44; n], &big) && !check(&vec![0x44; n], &[]), "{n} bytes");
        }
        for first in [0x02, 0x03, 0x43, 0x45] {
            let mut other = key.in_script();
            other[0] = first;
            assert!(check(&other, &big), "{first:02x}");
        }
        assert!(!check(&[], &big));
        assert!(!check(&key.in_script(), &big));
        assert!(!check(&[1; 32], &big), "a Schnorr key takes 64 bytes");
    });
}

#[test]
fn big_elements_are_moved_but_not_copied() {
    const MOST: usize = 3733;
    let (big, just_big, small) = (vec![1; MOST], vec![1; 521], vec![1; 520]);
    let then_drop = |script: &[u8], n: usize| [script, &vec![OP_DROP; n], &[OP_1]].concat();
    started(|| {
        assert!(!run(&[OP_DROP, OP_1], &[vec![1; MOST + 1]]));
        // a script can ask for their size, compare them and put them away: OP_SIZE <3733> OP_EQUAL OP_NIP
        assert!(run(&[0x82, 2, 0x95, 0x0e, 0x87, 0x77], &[big.clone()]));
        assert!(run(&[0x87], &[big.clone(), big.clone()]));
        assert!(run(&[0x6b, OP_1], &[big.clone()]));
        // (script, elements before, elements after): DROP 2DROP NIP SWAP ROT 2SWAP 2ROT, 2 ROLL, TOALTSTACK FROMALTSTACK
        let moves: [(&[u8], usize, usize); 9] = [(&[OP_DROP], 1, 0), (&[0x6d], 2, 0), (&[0x77], 2, 1), (&[0x7c], 2, 2), (&[0x7b], 3, 3), (&[0x72], 4, 4), (&[0x71], 6, 6), (&[OP_2, 0x7a], 3, 3), (&[0x6b, 0x6c], 1, 1)];
        for (script, before, after) in moves {
            assert!(run(&then_drop(script, after), &vec![big.clone(); before]), "{script:02x?}");
        }
        // but not copy them: their own bytes in the witness pay for all the work with them.
        // (script, elements, which of them it copies): DUP IFDUP 2DUP 3DUP OVER 2OVER TUCK, 1 PICK
        let copies: [(&[u8], usize, &[usize]); 8] = [(&[0x76], 1, &[0]), (&[0x73], 1, &[0]), (&[OP_2DUP], 2, &[0, 1]), (&[0x6f], 3, &[0, 1, 2]), (&[0x78], 2, &[0]), (&[0x70], 4, &[0, 1]), (&[0x7d], 2, &[1]), (&[OP_1, 0x79], 3, &[1])];
        for (script, n, copied) in copies {
            for at in 0..n {
                for e in [&small, &just_big, &big] {
                    let mut stack = vec![vec![1]; n];
                    stack[at] = e.clone();
                    let fine = !copied.contains(&at) || e.len() == 520;
                    assert_eq!(run(&then_drop(script, n + copied.len()), &stack), fine, "{script:02x?}, element {at}, {} bytes", e.len());
                }
            }
        }
        // and it must not make a node work on all their bytes: RIPEMD160 SHA1 SHA256 HASH160 HASH256, VERIFY
        for op in [0xa6, 0xa7, 0xa8, 0xa9, 0xaa] {
            let script = [op, OP_DROP, OP_1];
            assert!(!run(&script, &[big.clone()]) && !run(&script, &[just_big.clone()]) && run(&script, &[small.clone()]), "{op:02x}");
        }
        assert!(!run(&[OP_VERIFY, OP_1], &[just_big.clone()]) && run(&[OP_VERIFY, OP_1], &[small.clone()]));
        // IF and NOTIF take one byte at most, NOT a number
        assert!(!run(&[0x63, OP_1, 0x67, OP_1, 0x68], &[big.clone()]) && !run(&[0x64, OP_1, 0x67, OP_1, 0x68], &[big.clone()]));
        assert!(!run(&[OP_NOT], &[big.clone()]));
        // a script can not push more than 520 bytes itself
        assert!(!run(&[&push(&just_big)[..], &[OP_DROP, OP_1]].concat(), &[]) && run(&[&push(&small)[..], &[OP_DROP, OP_1]].concat(), &[]));
        // the other opcodes that Tapscript changed: no CHECKMULTISIG, and CAT is one of those that say yes at once
        assert!(!run(&[0, 0, 0, 0xae], &[]) && run(&[0x7e, 0x6a], &[]));

        // everywhere else 520 bytes are the limit
        let script = vec![OP_DROP, OP_1];
        let mut v0 = Spend::of([&[0, 32][..], &sha256(&script)].concat());
        *v0.stack() = vec![small, script];
        assert!(v0.ok());
        v0.stack()[0] = just_big;
        assert!(!v0.ok());
    });
}

#[test]
fn signature_checks_have_a_budget() {
    started(|| {
        let key = Key::new(1);
        let k = push(&key.in_script());
        let check = |script: &[u8]| {
            let mut s = Spend::of(pay_to(leaf_hash(script, LEAF)));
            *s.stack() = vec![s.sign(&key, script), script.to_vec(), vec![ALONE]];
            s.ok()
        };
        // the bytes of a signature pay for its check, and what is left of them for others, here with a key of an unknown
        // kind: each one costs 50 and its two opcodes bring 2; 3808 bytes + 50 - 2000 = 1858 for 48 each
        assert!(check(&key.script()));
        let with_others = |n: usize| {
            let mut s = [&k[..], &[OP_CHECKSIGVERIFY, OP_1], &push(&[0x45; 33])].concat();
            (1..n).for_each(|_| s.extend([OP_2DUP, OP_CHECKSIGVERIFY]));
            s.push(OP_CHECKSIG);
            s
        };
        assert!(check(&with_others(1858 / 48)));
        assert!(!check(&with_others(1858 / 48 + 1)));
        // more bytes pay for more
        assert!(check(&[&push(&[1; 20])[..], &[OP_DROP], &with_others(1858 / 48 + 1)].concat()));
        // a check without a signature is free
        let many = [&[0][..], &k, &[OP_CHECKSIG, OP_DROP]].concat().repeat(200);
        assert!(run(&[&many[..], &[OP_1]].concat(), &[]));
    });
}

/// The rule of the Q addresses holds in every block, before the start of the others as after it.
#[test]
fn a_coin_of_a_q_address() {
    let (key, other) = (Key::new(1), Key::new(2));
    let q = key.q_script();
    assert!(q.len() == 22 && is_kotia_q(&q));
    let one_input = |script: Vec<u8>| Spend::of(script).with(|s| {
        s.tx.inputs.truncate(1);
        s.coins.truncate(1);
    });
    let mut good = one_input(q.clone());
    let hash = good.plain_hash(0, &q);
    let parts = key.q_parts(&hash);
    let join = |parts: &[Vec<u8>]| parts.iter().flat_map(|p| push(p)).collect::<Vec<u8>>();
    good.tx.inputs[0].script_sig = join(&parts);
    assert_eq!((parts.len(), good.tx.inputs[0].script_sig.len()), (8, 3756));
    assert!(pool::is_q_input(&good.tx.inputs[0].script_sig));
    started(|| {
        for h in [1, BEFORE, ON] {
            assert!(good.ok_at(h), "{h}");
            // the signature is about the whole transaction, with its time
            assert!(!good.with(|s| s.tx.time = Some(TIME + 1)).ok_at(h));
            assert!(!good.with(|s| s.tx.outputs[0].value -= 1).ok_at(h));
            assert!(!good.with(|s| {
                s.tx.inputs.push(input(8, 0));
                s.coins.push((COIN, vec![OP_1]));
            }).ok_at(h));
            let with = |script_sig: Vec<u8>| good.with(|s| s.tx.inputs[0].script_sig = script_sig).ok_at(h);
            // taken apart and put together again in many wrong ways
            for i in 0..parts.len() {
                let mut wrong = parts.clone();
                let at = wrong[i].len() / 2;
                wrong[i][at] ^= 1;
                assert!(!with(join(&wrong)), "piece {i} changed");
                wrong = parts.clone();
                wrong[i].pop();
                assert!(!with(join(&wrong)), "piece {i} a byte shorter");
                wrong = parts.clone();
                wrong.remove(i);
                assert!(!with(join(&wrong)), "piece {i} missing");
                wrong = parts.clone();
                wrong.insert(i, vec![]);
                assert!(!with(join(&wrong)), "an empty one before piece {i}");
            }
            assert!(!with(vec![]));
            // the key of somebody else
            assert!(!with(other.q_input(&hash)));
        }
        // the signature is about the whole script, also about what comes behind the check
        let longer = [&q[..], &[OP_NOT, OP_NOT]].concat();
        let mut s = one_input(longer.clone());
        s.tx.inputs[0].script_sig = key.q_input(&s.plain_hash(0, &longer));
        assert!(s.ok_at(1));
        s.tx.inputs[0].script_sig = key.q_input(&s.plain_hash(0, &q));
        assert!(!s.ok_at(1));
    });
}

/// Two rules that hold since the first block, although Bitcoin or Blackcoin do not have them.
#[test]
fn script_rules_since_the_first_block() {
    let (sk, _) = ecdsa_key();
    let full = sk.verifying_key().to_encoded_point(false).as_bytes().to_vec();
    let mut hybrid = full.clone();
    hybrid[0] = 6 + (full[64] & 1);
    for (key, fine) in [(full, true), (hybrid, false)] {
        let script = [&push(&key)[..], &[OP_CHECKSIG]].concat();
        let mut s = Spend::of(script.clone());
        s.tx.inputs[0].script_sig = push(&ecdsa_sign(&sk, &s.plain_hash(0, &script)));
        assert_eq!(s.ok_at(1), fine, "key with {:02x} in front", key[0]);
    }
    // OP_CHECKSEQUENCEVERIFY compares with the sequence of the input
    for n in [10, 11] {
        let s = Spend::of(vec![1, n, 0xb2]).with(|s| s.tx.inputs[0].sequence = 10);
        assert_eq!(s.ok_at(1), n == 10);
    }
}

/// The coins of the addresses SegWit and Taproot brought: signed with the time, as everything on Kotia, and with nothing
/// that would be a signature on Bitcoin.
#[test]
fn segwit_and_taproot_sign_the_time_too() {
    let (sk, pk) = ecdsa_key();
    let p2pkh = |h: &[u8]| [&[0x76, 0xa9, 20][..], h, &[0x88, 0xac]].concat();
    let id = hash160(&pk);
    let program = [&[0, 20][..], &id].concat();
    let witness_script = [&push(&pk)[..], &[OP_CHECKSIG]].concat();
    // (output script, input script, what is signed instead of the script, what follows the signature)
    let kinds = [
        (program.clone(), vec![], p2pkh(&id), pk.clone()),
        ([&[0, 32][..], &sha256(&witness_script)].concat(), vec![], witness_script.clone(), witness_script),
        ([&[0xa9, 20][..], &hash160(&program), &[0x87]].concat(), push(&program), p2pkh(&id), pk.clone()),
    ];
    started(|| {
        for (n, (script, script_sig, code, last)) in kinds.iter().enumerate() {
            let mut s = Spend::of(script.clone());
            s.tx.inputs[0].script_sig = script_sig.clone();
            assert!(s.ok_at(BEFORE) && !s.ok(), "{n}: anybody could take it until the start");
            *s.stack() = vec![ecdsa_sign(&sk, &s.v0_hash(0, code, true)), last.clone()];
            assert!(s.ok(), "{n}");
            assert!(!s.with(|s| s.tx.time = Some(TIME + 1)).ok(), "{n}: time");
            assert!(!s.with(|s| s.coins[0].0 += 1).ok(), "{n}: amount");
            assert!(!s.with(|s| s.tx.outputs[1].value -= 1).ok(), "{n}: output");
            s.stack()[0] = ecdsa_sign(&sk, &s.v0_hash(0, code, false));
            assert!(!s.ok(), "{n}: Bitcoin's hash");
        }

        // Taproot: the key itself
        let (sk, pk) = schnorr_key();
        let mut s = Spend::of([&[OP_1, 32][..], &pk].concat());
        assert!(s.ok_at(BEFORE) && !s.ok());
        *s.stack() = vec![schnorr_sign(&sk, &s.v1_hash(0, None, "KotiaTapSighash"))];
        assert!(s.ok());
        assert!(!s.with(|s| s.tx.time = Some(TIME + 1)).ok());
        assert!(!s.with(|s| s.coins[1].0 += 1).ok());
        *s.stack() = vec![schnorr_sign(&sk, &s.v1_hash(0, None, "TapSighash"))];
        assert!(!s.ok(), "Bitcoin's tag");

        // and a script under it: one with a Schnorr key, one with an ML-DSA key, which no Taproot script knows
        let key = Key::new(1);
        let (with_schnorr, with_mldsa) = ([&push(&pk)[..], &[OP_CHECKSIG]].concat(), key.script());
        for (script, known) in [(with_schnorr, true), (with_mldsa, false)] {
            let leaf = leaf_hash(&script, LEAF);
            let tweak = <Scalar as Reduce<U256>>::reduce_bytes(&tagged("TapTweak", &[pk, leaf].concat()).into());
            let point = (ProjectivePoint::GENERATOR * (*sk.as_nonzero_scalar().as_ref() + tweak)).to_affine();
            let odd: bool = point.y_is_odd().into();
            let mut s = Spend::of([&[OP_1, 32][..], &point.x()].concat());
            *s.stack() = vec![vec![1; 64], script.clone(), [&[LEAF | odd as u8][..], &pk].concat()];
            assert_eq!(s.ok(), !known);
            s.stack()[0] = schnorr_sign(&sk, &s.v1_hash(0, Some(&leaf), "KotiaTapSighash"));
            assert!(s.ok());
            assert_eq!(s.with(|s| s.tx.time = Some(TIME + 1)).ok(), !known);
            s.stack()[0] = schnorr_sign(&sk, &s.v1_hash(0, Some(&leaf), "TapSighash"));
            assert_eq!(s.ok(), !known);
        }
    });
}

/// 200 of these coins in a block, and nothing else with a signature.
#[test]
fn q_coins_count_as_a_hundred_signature_checks() {
    let q = Key::new(1).q_script();
    let coin = Spent { value: COIN, script: &q, height: 1, coinbase: false, pegout: false };
    let pay = |inputs: u32, to: &[u8], n: u8| {
        let s = Spend::of(vec![]).with(|s| {
            s.tx.inputs = (0..inputs).map(|i| input(n, i)).collect();
            s.tx.outputs = vec![TxOut { value: COIN, script_pubkey: to.to_vec() }];
        });
        Tx::parse_with(&encode(&s.tx), &PARAMS.format).unwrap()
    };
    let check = |txs: &[Tx]| {
        let cb = Spend::of(vec![]).with(|s| {
            s.tx.inputs = vec![TxIn { prevout: OutPoint { txid: Hash256::ZERO, vout: u32::MAX }, script_sig: [&height_push(ON)[..], &[0]].concat(), ..input(0, 0) }];
            s.tx.outputs = vec![TxOut { value: 0, script_pubkey: vec![OP_1] }];
        });
        let header = Header { version: 0x2800_0000, prev: Hash256::ZERO, merkle_root: Hash256::ZERO, time: TIME, bits: 0x1e0f_ffff, nonce: 0 };
        let all = [&[Tx::parse_with(&encode(&cb.tx), &PARAMS.format).unwrap()][..], txs].concat();
        let spent: Vec<Vec<Spent>> = all.iter().map(|t| if t.is_coinbase() { vec![] } else { vec![coin; t.inputs.len()] }).collect();
        let block = Block { id: Hash256::ZERO, header, auxpow: None, txs: all, sig: Some(vec![]), extra: vec![] };
        consensus::check(&kotia::rules(), &block, ON, &spent, None, &|_| None).map_err(|e| e.why)
    };
    check(&[pay(200, &[OP_1], 1)]).unwrap();
    check(&[pay(100, &[OP_1], 1), pay(100, &[OP_1], 2)]).unwrap();
    for too_many in [vec![pay(201, &[OP_1], 1)], vec![pay(100, &[OP_1], 1), pay(101, &[OP_1], 2)], vec![pay(200, &[OP_1, OP_CHECKSIG], 1)]] {
        assert!(check(&too_many).unwrap_err().contains("bad-blk-sigops"));
    }
}
