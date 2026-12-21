//! MWEB-Transaktionen lesen und pruefen wie Litecoin Core (litecoin-24 src/libmw), fuer den Mempool von chaind
//! (Nutzer 2026-12-21, Plan /state/log/mweb-senden-plan-2026-12-21.md). Krypto aus secp256k1-zkp von Litecoin
//! (secp256k1-zkp/, umbenannt auf mwzkp_*, siehe build.rs). Regeln:
//!   TxBody::ValidateStructure  Gewicht <= 200.000, Eingaenge <= 50.000, sortiert, keine Doppelten
//!   TxBody::ValidateCrypto     alle Schnorr-Signaturen (Kernel, Eingaenge, Ausgaenge), alle Bulletproofs
//!   KernelSumValidator         Summe Ausgaenge - Eingaenge (+/- Versorgungsaenderung) = Summe Excess + offset·G
//!   StealthSumValidator        Summe Ks + Summe Ki - Summe Ko = Summe E' + stealth_offset·G
//!   mweb_policy                Standard: Gewicht <= 4.000, Eingaenge <= 1.000, nur Standard-Merkmale
//!   policy/feerate             Mindestgebuehr: 100 sat je Gewicht (BASE_MWEB_FEE)

use std::collections::HashSet;
use std::sync::Once;

mod ffi {
    extern "C" {
        pub fn mwz_init() -> i32;
        pub fn mwz_pubkey_valid(p: *const u8) -> i32;
        pub fn mwz_commit(out: *mut u8, blind: *const u8, v: u64) -> i32;
        pub fn mwz_commit_to_pubkey(out: *mut u8, c: *const u8) -> i32;
        pub fn mwz_commit_sum(out: *mut u8, pos: *const u8, npos: usize, neg: *const u8, nneg: usize) -> i32;
        pub fn mwz_pub_mul_add(out: *mut u8, p: *const u8, k: *const u8, q: *const u8) -> i32;
        pub fn mwz_pub_sum(out: *mut u8, keys: *const u8, n: usize) -> i32;
        pub fn mwz_pub_from_secret(out: *mut u8, k: *const u8) -> i32;
        pub fn mwz_verify_sig(sig: *const u8, msg: *const u8, p: *const u8) -> i32;
        pub fn mwz_verify_proof(proof: *const u8, len: usize, c: *const u8, extra: *const u8, elen: usize) -> i32;
    }
}

static INIT: Once = Once::new();
fn init() {
    INIT.call_once(|| assert!(unsafe { ffi::mwz_init() } == 1, "secp256k1-zkp init"));
}

pub type Key = [u8; 33];
pub type Id = [u8; 32];

pub const PROOF: usize = 675;
pub const MAX_STANDARD_WEIGHT: u64 = 4_000;
pub const MAX_STANDARD_INPUTS: usize = 1_000;
pub const BASE_MWEB_FEE: u64 = 100;
const MAX_NUM_INPUTS: usize = 50_000;
const MAX_BLOCK_WEIGHT: u64 = 200_000;

#[derive(Clone, Debug)]
pub struct Input {
    pub features: u8,
    pub output_id: Id,
    pub commit: Key,
    pub ko: Key,
    pub ki: Option<Key>,
    pub extra: Vec<u8>,
    pub sig: [u8; 64],
}

#[derive(Clone, Debug)]
pub struct Output {
    pub id: Id,
    pub commit: Key,
    pub ks: Key,
    pub ko: Key,
    /// serialisierte OutputMessage (features | [Ke | tag | masked value | masked nonce] | [extra])
    pub msg: Vec<u8>,
    pub standard: bool,
    pub extra_len: usize,
    pub proof: Vec<u8>,
    pub sig: [u8; 64],
}

#[derive(Clone, Debug)]
pub struct Kernel {
    pub id: Id,
    pub features: u8,
    pub fee: u64,
    pub pegin: Option<u64>,
    pub pegouts: Vec<(u64, Vec<u8>)>,
    pub lock: Option<u64>,
    pub stealth: Option<Key>,
    pub extra: Vec<u8>,
    pub excess: Key,
    pub sig: [u8; 64],
    /// Signierte Nachricht: BLAKE3(features || excess || Rumpf)
    sigmsg: Id,
}

impl Kernel {
    /// GetSupplyChange: pegin - fee - pegouts (None bei Ueberlauf)
    pub fn supply_change(&self) -> Option<i128> {
        let po: i128 = self.pegouts.iter().map(|p| p.0 as i128).sum();
        Some(self.pegin.unwrap_or(0) as i128 - self.fee as i128 - po)
    }
}

#[derive(Clone, Debug)]
pub struct MwTx {
    pub kernel_offset: Id,
    pub stealth_offset: Id,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    pub kernels: Vec<Kernel>,
}

// ---------------------------------------------------------------- lesen
struct R<'a> {
    b: &'a [u8],
    o: usize,
}
impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.o + n > self.b.len() {
            return Err("MWEB part too short".into());
        }
        let x = &self.b[self.o..self.o + n];
        self.o += n;
        Ok(x)
    }
    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], String> {
        Ok(self.take(N)?.try_into().unwrap())
    }
    /// CompactSize
    fn count(&mut self) -> Result<usize, String> {
        let b = self.u8()?;
        let n = match b {
            0xfd => u16::from_le_bytes(self.arr()?) as u64,
            0xfe => u32::from_le_bytes(self.arr()?) as u64,
            0xff => u64::from_le_bytes(self.arr()?),
            _ => b as u64,
        };
        if n > 0x0200_0000 {
            return Err("count too large".into());
        }
        Ok(n as usize)
    }
    /// VARINT (serialize.h ReadVarInt)
    fn varint(&mut self) -> Result<u64, String> {
        let mut n: u64 = 0;
        loop {
            let b = self.u8()?;
            if n > (u64::MAX >> 7) {
                return Err("varint too large".into());
            }
            n = (n << 7) | (b & 0x7f) as u64;
            if b & 0x80 != 0 {
                n = n.checked_add(1).ok_or("varint too large")?;
            } else {
                return Ok(n);
            }
        }
    }
    fn vec(&mut self) -> Result<Vec<u8>, String> {
        let n = self.count()?;
        Ok(self.take(n)?.to_vec())
    }
}

fn h(parts: &[&[u8]]) -> Id {
    let mut x = blake3::Hasher::new();
    for p in parts {
        x.update(p);
    }
    *x.finalize().as_bytes()
}

const N: [u8; 32] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xfe, 0xba, 0xae, 0xdc, 0xe6,
    0xaf, 0x48, 0xa0, 0x3b, 0xbf, 0xd2, 0x5e, 0x8c, 0xd0, 0x36, 0x41, 0x41,
];
/// SecretKey::FromHash (Hashed.h / SecretKey.h)
fn scalar(mut x: Id) -> Id {
    let mut n: u32 = 0;
    while x == [0; 32] || x >= N {
        x = h(&[b"MWEB hash-to-scalar", &x, &n.to_le_bytes()]);
        n += 1;
    }
    x
}

fn put_varint(o: &mut Vec<u8>, mut v: u64) {
    let mut t = Vec::new();
    loop {
        t.push((v & 0x7f) as u8 | if t.is_empty() { 0 } else { 0x80 });
        if v <= 0x7f {
            break;
        }
        v = (v >> 7) - 1;
    }
    t.reverse();
    o.extend_from_slice(&t);
}
fn put_count(o: &mut Vec<u8>, n: usize) {
    if n < 0xfd {
        o.push(n as u8);
    } else if n <= 0xffff {
        o.push(0xfd);
        o.extend_from_slice(&(n as u16).to_le_bytes());
    } else {
        o.push(0xfe);
        o.extend_from_slice(&(n as u32).to_le_bytes());
    }
}

/// Liest eine mw::Transaction (kernel_offset | stealth_offset | Eingaenge | Ausgaenge | Kernel)
pub fn parse(b: &[u8]) -> Result<MwTx, String> {
    let mut r = R { b, o: 0 };
    let kernel_offset = r.arr()?;
    let stealth_offset = r.arr()?;
    let mut inputs = Vec::new();
    for _ in 0..r.count()? {
        let features = r.u8()?;
        let output_id = r.arr()?;
        let commit = r.arr()?;
        let ko = r.arr()?;
        let ki = if features & 1 != 0 { Some(r.arr()?) } else { None };
        let extra = if features & 2 != 0 { r.vec()? } else { Vec::new() };
        let sig = r.arr()?;
        inputs.push(Input { features, output_id, commit, ko, ki, extra, sig });
    }
    let mut outputs = Vec::new();
    for _ in 0..r.count()? {
        let commit: Key = r.arr()?;
        let ks: Key = r.arr()?;
        let ko: Key = r.arr()?;
        let ms = r.o;
        let f = r.u8()?;
        if f & 1 != 0 {
            r.take(33 + 1 + 8 + 16)?;
        }
        let extra_len = if f & 2 != 0 { r.vec()?.len() } else { 0 };
        let msg = b[ms..r.o].to_vec();
        let proof = r.take(PROOF)?.to_vec();
        let sig = r.arr()?;
        let id = h(&[&commit, &ks, &ko, &h(&[&msg]), &h(&[&proof]), &sig]);
        outputs.push(Output { id, commit, ks, ko, standard: f == 1, extra_len, msg, proof, sig });
    }
    let mut kernels = Vec::new();
    for _ in 0..r.count()? {
        let ks = r.o;
        let features = r.u8()?;
        let fee = if features & 0x01 != 0 { r.varint()? } else { 0 };
        let pegin = if features & 0x02 != 0 { Some(r.varint()?) } else { None };
        let mut pegouts = Vec::new();
        if features & 0x04 != 0 {
            for _ in 0..r.count()? {
                let v = r.varint()?;
                pegouts.push((v, r.vec()?));
            }
        }
        let lock = if features & 0x08 != 0 { Some(r.varint()?) } else { None };
        let stealth = if features & 0x10 != 0 { Some(r.arr()?) } else { None };
        let extra = if features & 0x20 != 0 { r.vec()? } else { Vec::new() };
        if features & 0xc0 != 0 {
            return Err("kernel: unknown features".into());
        }
        let body_end = r.o;
        let excess: Key = r.arr()?;
        let sig = r.arr()?;
        let id = h(&[&b[ks..r.o]]);
        // Kernel::GetSignatureMessage: features || excess || [fee] [pegin] [pegouts] [lock] [stealth] [extra]
        let sigmsg = h(&[&[features], &excess, &b[ks + 1..body_end]]);
        kernels.push(Kernel { id, features, fee, pegin, pegouts, lock, stealth, extra, excess, sig, sigmsg });
    }
    if r.o != b.len() {
        return Err("bytes after the MWEB part".into());
    }
    Ok(MwTx { kernel_offset, stealth_offset, inputs, outputs, kernels })
}

/// Liest den MWEB-Teil am Ende einer Transaktion: 01 || mw::Transaction (Wrapped Optional)
pub fn parse_wrapped(b: &[u8]) -> Result<MwTx, String> {
    match b.first() {
        Some(1) => parse(&b[1..]),
        _ => Err("no MWEB transaction".into()),
    }
}

fn ceil42(n: usize) -> u64 {
    n.div_ceil(42) as u64
}

impl MwTx {
    /// Weight::Calculate
    pub fn weight(&self) -> u64 {
        let i: u64 = self.inputs.iter().map(|x| ceil42(x.extra.len())).sum();
        let k: u64 = self
            .kernels
            .iter()
            .map(|k| {
                (if k.stealth.is_some() { 3 } else { 2 })
                    + k.pegouts.iter().map(|p| ceil42(p.1.len())).sum::<u64>()
                    + ceil42(k.extra.len())
            })
            .sum();
        let o: u64 = self.outputs.iter().map(|x| (if x.msg[0] & 1 != 0 { 18 } else { 17 }) + ceil42(x.extra_len)).sum();
        i + k + o
    }
    /// Summe der Kernel-Gebuehren (mw::Transaction::GetFee)
    pub fn fee(&self) -> Option<u64> {
        self.kernels.iter().try_fold(0u64, |s, k| s.checked_add(k.fee))
    }
    pub fn kernel_ids(&self) -> Vec<Id> {
        self.kernels.iter().map(|k| k.id).collect()
    }
    pub fn output_ids(&self) -> Vec<Id> {
        self.outputs.iter().map(|o| o.id).collect()
    }
    /// ausgegebene Ausgaenge (Input::GetOutputID)
    pub fn spent_ids(&self) -> Vec<Id> {
        self.inputs.iter().map(|i| i.output_id).collect()
    }
    /// (Kernel-ID, Betrag) aller Peg-ins
    pub fn pegins(&self) -> Vec<(Id, u64)> {
        self.kernels.iter().filter_map(|k| k.pegin.map(|v| (k.id, v))).collect()
    }
    pub fn pegouts(&self) -> Vec<(u64, Vec<u8>)> {
        self.kernels.iter().flat_map(|k| k.pegouts.iter().cloned()).collect()
    }

    /// mweb_policy CheckWeight + IsStandard (nur Standard-Merkmale) + Mindestgebuehr nach Gewicht
    pub fn standard(&self) -> Result<(), String> {
        if self.inputs.len() > MAX_STANDARD_INPUTS {
            return Err("mweb-txn-too-many-inputs".into());
        }
        if self.weight() > MAX_STANDARD_WEIGHT {
            return Err("mweb-txn-oversize".into());
        }
        if self.inputs.iter().any(|i| i.features >= 2)
            || self.outputs.iter().any(|o| !o.standard)
            || self.kernels.iter().any(|k| k.features >= 0x20 || (k.features & 0x04 != 0 && k.pegouts.is_empty()))
        {
            return Err("non-standard-mweb-tx".into());
        }
        Ok(())
    }

    /// Transaction::Validate (Aufbau, Signaturen, Range-Proofs, Kernel- und Stealth-Summen)
    pub fn validate(&self) -> Result<(), String> {
        self.check_body()?;
        self.check_sums()
    }

    /// TxBody::Validate: Aufbau, Signaturen, Range-Proofs (gilt auch fuer den Rumpf eines Erweiterungsblocks)
    pub fn check_body(&self) -> Result<(), String> {
        init();
        // Aufbau
        if self.inputs.len() > MAX_NUM_INPUTS || self.weight() > MAX_BLOCK_WEIGHT {
            return Err("weight".into());
        }
        if self.kernels.is_empty() {
            return Err("no kernel".into());
        }
        let ins: Vec<Id> = self.spent_ids();
        let outs: Vec<Id> = self.output_ids();
        if !ins.windows(2).all(|w| w[0] <= w[1]) || !outs.windows(2).all(|w| w[0] <= w[1]) || !self.kernels_sorted() {
            return Err("not sorted".into());
        }
        let dup = |v: &[Id]| v.iter().collect::<HashSet<_>>().len() != v.len();
        if dup(&ins) || dup(&outs) || dup(&self.kernel_ids()) {
            return Err("duplicates".into());
        }
        let valid = |k: &Key| unsafe { ffi::mwz_pubkey_valid(k.as_ptr()) } == 1;
        // Signaturen
        for k in &self.kernels {
            if k.supply_change().is_none() {
                return Err("kernel amounts".into());
            }
            let mut pex = [0u8; 33];
            if unsafe { ffi::mwz_commit_to_pubkey(pex.as_mut_ptr(), k.excess.as_ptr()) } != 1 {
                return Err("kernel excess".into());
            }
            let pk = match &k.stealth {
                Some(se) => {
                    let t = scalar(h(&[&pex, se]));
                    mul_add(&pex, &t, Some(se))?
                }
                None => pex,
            };
            if !sig_ok(&k.sig, &k.sigmsg, &pk) {
                return Err("kernel signature".into());
            }
        }
        for i in &self.inputs {
            let pk = match &i.ki {
                Some(ki) => {
                    let t = scalar(h(&[ki, &i.ko]));
                    mul_add(&i.ko, &t, Some(ki))?
                }
                None => i.ko,
            };
            // Input::BuildSignedMsg: BLAKE3(features || output_id [|| Ki] [|| extra]) – bei Stealth nur features || id
            let mut m = vec![i.features];
            m.extend_from_slice(&i.output_id);
            if i.features & 2 != 0 {
                return Err("input extra data is not supported".into());
            }
            if !sig_ok(&i.sig, &h(&[&m]), &pk) {
                return Err("input signature".into());
            }
        }
        for o in &self.outputs {
            if !valid(&o.ko) || (o.msg[0] & 1 != 0 && !valid(o.msg[1..34].try_into().unwrap())) {
                return Err("output keys".into());
            }
            let m = h(&[&o.commit, &o.ks, &o.ko, &h(&[&o.msg]), &h(&[&o.proof])]);
            if !sig_ok(&o.sig, &m, &o.ks) {
                return Err("output signature".into());
            }
            if unsafe { ffi::mwz_verify_proof(o.proof.as_ptr(), o.proof.len(), o.commit.as_ptr(), o.msg.as_ptr(), o.msg.len()) } != 1 {
                return Err("range proof".into());
            }
        }
        Ok(())
    }

    /// KernelSumValidator::ValidateForTx + StealthSumValidator::Validate
    pub fn check_sums(&self) -> Result<(), String> {
        init();
        // Kernel-Summe
        let supply: i128 = self.kernels.iter().map(|k| k.supply_change().unwrap()).sum();
        let mut pos: Vec<Key> = self.outputs.iter().map(|o| o.commit).collect();
        let mut neg: Vec<Key> = self.inputs.iter().map(|i| i.commit).collect();
        if supply != 0 {
            let v = u64::try_from(supply.unsigned_abs()).map_err(|_| "supply change too large")?;
            let c = commit(&[0; 32], v)?;
            if supply < 0 {
                pos.push(c)
            } else {
                neg.push(c)
            }
        }
        let mut rhs: Vec<Key> = self.kernels.iter().map(|k| k.excess).collect();
        if self.kernel_offset != [0; 32] {
            rhs.push(commit(&self.kernel_offset, 0)?);
        }
        if commit_sum(&pos, &neg)? != commit_sum(&rhs, &[])? {
            return Err("kernel sums".into());
        }
        // Stealth-Summe: Ks + Ki == E' + Ko + offset·G
        let mut l: Vec<Key> = self.outputs.iter().map(|o| o.ks).collect();
        l.extend(self.inputs.iter().filter_map(|i| i.ki));
        let mut r: Vec<Key> = self.kernels.iter().filter_map(|k| k.stealth).collect();
        r.extend(self.inputs.iter().filter(|i| i.ki.is_some()).map(|i| i.ko));
        if self.stealth_offset != [0; 32] {
            let mut g = [0u8; 33];
            if unsafe { ffi::mwz_pub_from_secret(g.as_mut_ptr(), self.stealth_offset.as_ptr()) } != 1 {
                return Err("stealth offset".into());
            }
            r.push(g);
        }
        if l.is_empty() && r.is_empty() {
            return Ok(());
        }
        if pub_sum(&l)? != pub_sum(&r)? {
            return Err("stealth sums".into());
        }
        Ok(())
    }

    /// KernelSort: zuerst nach Versorgungsaenderung absteigend, dann nach Hash (= Kernel-ID)
    fn kernels_sorted(&self) -> bool {
        self.kernels.windows(2).all(|w| {
            let (a, b) = (w[0].supply_change().unwrap_or(0), w[1].supply_change().unwrap_or(0));
            a > b || (a == b && w[0].id <= w[1].id)
        })
    }

    /// wieder serialisieren (zum Pruefen des Lesens)
    pub fn kernel_bytes(k: &Kernel) -> Vec<u8> {
        let mut o = vec![k.features];
        if k.features & 1 != 0 {
            put_varint(&mut o, k.fee);
        }
        if let Some(p) = k.pegin {
            put_varint(&mut o, p);
        }
        if k.features & 4 != 0 {
            put_count(&mut o, k.pegouts.len());
            for (v, s) in &k.pegouts {
                put_varint(&mut o, *v);
                put_count(&mut o, s.len());
                o.extend_from_slice(s);
            }
        }
        if let Some(l) = k.lock {
            put_varint(&mut o, l);
        }
        if let Some(s) = &k.stealth {
            o.extend_from_slice(s);
        }
        if k.features & 0x20 != 0 {
            put_count(&mut o, k.extra.len());
            o.extend_from_slice(&k.extra);
        }
        o.extend_from_slice(&k.excess);
        o.extend_from_slice(&k.sig);
        o
    }
}

/// Mindestgebuehr fuer das MWEB-Gewicht (GetMWEBAdmissionFee bei 1 sat/vByte = 100 sat je Gewicht)
pub fn admission_fee(weight: u64) -> u64 {
    weight.saturating_mul(BASE_MWEB_FEE)
}

fn sig_ok(sig: &[u8; 64], msg: &Id, pk: &Key) -> bool {
    unsafe { ffi::mwz_verify_sig(sig.as_ptr(), msg.as_ptr(), pk.as_ptr()) == 1 }
}
fn mul_add(p: &Key, k: &Id, q: Option<&Key>) -> Result<Key, String> {
    let mut o = [0u8; 33];
    let qp = q.map_or(std::ptr::null(), |q| q.as_ptr());
    if unsafe { ffi::mwz_pub_mul_add(o.as_mut_ptr(), p.as_ptr(), k.as_ptr(), qp) } != 1 {
        return Err("bad public key".into());
    }
    Ok(o)
}
fn commit(blind: &Id, v: u64) -> Result<Key, String> {
    init();
    let mut o = [0u8; 33];
    if unsafe { ffi::mwz_commit(o.as_mut_ptr(), blind.as_ptr(), v) } != 1 {
        return Err("commitment".into());
    }
    Ok(o)
}
fn commit_sum(pos: &[Key], neg: &[Key]) -> Result<Key, String> {
    let mut o = [0u8; 33];
    if unsafe { ffi::mwz_commit_sum(o.as_mut_ptr(), pos.as_ptr() as *const u8, pos.len(), neg.as_ptr() as *const u8, neg.len()) } != 1 {
        return Err("commitment sum".into());
    }
    Ok(o)
}
fn pub_sum(k: &[Key]) -> Result<Key, String> {
    let mut o = [0u8; 33];
    if unsafe { ffi::mwz_pub_sum(o.as_mut_ptr(), k.as_ptr() as *const u8, k.len()) } != 1 {
        return Err("key sum".into());
    }
    Ok(o)
}

/// Skript eines Peg-in-Ausgangs: OP_9 PUSH32 <kernel_id> -> kernel_id (CScript::IsMWEBPegin)
pub fn pegin_kernel(script: &[u8]) -> Option<Id> {
    (script.len() == 34 && script[0] == 0x59 && script[1] == 0x20).then(|| script[2..].try_into().unwrap())
}

#[cfg(test)]
mod tests;

/// Eine Transaktion mit MWEB-Teil, aufgeteilt (primitives/transaction.h SerializeTransaction: Flag 0x08 = MWEB-Teil
/// nach den Witnesses, vor der Sperrzeit).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    /// dieselbe Transaktion ohne MWEB-Teil (Flag 0x08 weg; ohne Witness auch ohne Marker): so steht sie im Block, ihre
    /// txid ist die der Transaktion (ausser bei einer reinen MWEB-Transaktion)
    pub canonical: Vec<u8>,
    /// die mw::Transaction (ohne das 01 davor)
    pub mweb: Vec<u8>,
    /// reine MWEB-Transaktion (keine normalen Ein- und Ausgaenge): txid = BLAKE3(mweb)
    pub only: bool,
}

/// MWEB-Teil abtrennen. Ok(None): keiner (auch das 00 der HogEx).
pub fn split(raw: &[u8]) -> Result<Option<Split>, String> {
    if raw.len() < 10 || raw[4] != 0 || raw[5] == 0 || raw[5] & 8 == 0 {
        return Ok(None);
    }
    let flags = raw[5];
    if flags & !9 != 0 {
        return Err("unknown transaction flags".into());
    }
    let mut r = R { b: raw, o: 6 };
    let nin = r.count()?;
    for _ in 0..nin {
        r.take(36)?;
        r.vec()?;
        r.take(4)?;
    }
    let nout = r.count()?;
    for _ in 0..nout {
        r.take(8)?;
        r.vec()?;
    }
    let after_out = r.o;
    if flags & 1 != 0 {
        for _ in 0..nin {
            for _ in 0..r.count()? {
                r.vec()?;
            }
        }
    }
    let wend = r.o;
    let rest = &raw[wend..];
    if rest.len() < 5 {
        return Err("MWEB part too short".into());
    }
    match rest[0] {
        0 => return Ok(None),
        1 => {}
        _ => return Err("bad MWEB part".into()),
    }
    let mweb = rest[1..rest.len() - 4].to_vec();
    let mut canonical = raw[..4].to_vec();
    if flags & 1 != 0 {
        canonical.extend_from_slice(&[0, flags & !8]);
        canonical.extend_from_slice(&raw[6..wend]);
    } else {
        canonical.extend_from_slice(&raw[6..after_out]);
    }
    canonical.extend_from_slice(&rest[rest.len() - 4..]);
    Ok(Some(Split { canonical, mweb, only: nin == 0 && nout == 0 }))
}

/// txid einer reinen MWEB-Transaktion (CTransaction::ComputeHash: mw::Transaction::GetHash = BLAKE3 der Bytes)
pub fn mweb_txid(mweb: &[u8]) -> Id {
    h(&[mweb])
}

/// Gewicht wie GetTransactionWeight fuer den normalen Teil: Peg-out-Ausgaenge zaehlen als CTxOut x 4, je Peg-in 164
pub fn extra_weight(t: &MwTx, only: bool) -> u64 {
    let po: u64 = t.pegouts().iter().map(|(_, s)| 4 * (8 + compact_len(s.len()) + s.len()) as u64).sum();
    if only {
        po
    } else {
        po + 164 * t.pegins().len() as u64
    }
}
fn compact_len(n: usize) -> usize {
    if n < 0xfd {
        1
    } else if n <= 0xffff {
        3
    } else {
        5
    }
}
