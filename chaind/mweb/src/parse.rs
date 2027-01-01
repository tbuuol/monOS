//! The MWEB extension block, as Litecoin Core writes it after a block's transactions (primitives/block.h: only when the
//! last transaction is the HogEx; mweb_models.h: `WrapOptionalPtr`, one byte 0/1, then mw::Block).
//!
//! Layout from libmw (litecoin-24, include/mw/models):
//! - Block = Header, TxBody
//! - Header = VARINT height, output root 32, kernel root 32, leafset root 32, kernel offset 32, stealth offset 32,
//!   VARINT output MMR size, VARINT kernel MMR size
//! - TxBody = vector<Input>, vector<Output>, vector<Kernel> (CompactSize counts)
//! - Input = features u8, output id 32, commitment 33, output pubkey 33, [input pubkey 33 if bit 1],
//!   [extra data vector if bit 2], signature 64
//! - Output = commitment 33, sender pubkey 33, receiver pubkey Ko 33, OutputMessage, range proof 675 (raw), signature 64
//! - OutputMessage = features u8, [Ke 33, view tag u8, masked value u64 LE, masked nonce 16 if bit 1],
//!   [extra data vector if bit 2]
//! - Kernel = features u8, [VARINT fee if 0x01], [VARINT peg-in if 0x02], [vector<PegOutCoin> if 0x04],
//!   [VARINT lock height if 0x08], [stealth excess 33 if 0x10], [extra data vector if 0x20], excess 33, signature 64
//! - PegOutCoin = VARINT amount, script (CompactSize + bytes)
//!
//! Hashes (libmw Hasher.h): BLAKE3 of the serialized bytes. Output id (Output.h ComputeHash) = BLAKE3(commitment,
//! sender pubkey, Ko, BLAKE3(message), BLAKE3(range proof), signature). Kernel id = BLAKE3(kernel). Header hash =
//! BLAKE3(header): the canonical block names it in the first output of its HogEx. The header's output and leafset root
//! need the outputs before this block (mmr.rs); its kernel root needs only the block and is checked here.

/// Bytes of a range proof (crypto/RangeProof.h)
pub const PROOF: usize = 675;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Output {
    /// what inputs name when they spend it
    pub id: [u8; 32],
    pub commitment: [u8; 33],
    pub sender: [u8; 33],
    /// receiver's one-time key Ko
    pub ko: [u8; 33],
    /// None: an output without the standard fields (nothing a wallet can scan)
    pub std: Option<Std>,
}

/// The standard fields of an output message: what a wallet needs to find its outputs
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Std {
    /// key exchange pubkey Ke
    pub ke: [u8; 33],
    pub view_tag: u8,
    pub masked_value: u64,
    pub masked_nonce: [u8; 16],
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Input {
    /// the output it spends
    pub output_id: [u8; 32],
    /// what it says that output is: its commitment and its output key
    pub coin: ([u8; 33], [u8; 33]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kernel {
    pub id: [u8; 32],
    pub features: u8,
    pub fee: u64,
    pub pegin: u64,
    /// (amount, script) paid out to the canonical chain
    pub pegouts: Vec<(u64, Vec<u8>)>,
    pub lock_height: Option<u32>,
    /// it says it has extra data, and there is none
    pub empty_extra: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MwBlock {
    /// the header's hash
    pub hash: [u8; 32],
    pub height: u64,
    pub output_root: [u8; 32],
    pub leafset_root: [u8; 32],
    /// how many outputs there are after this block, on the whole chain
    pub output_mmr: u64,
    pub inputs: Vec<Input>,
    pub outputs: Vec<Output>,
    pub kernels: Vec<Kernel>,
}

pub fn hash(parts: &[&[u8]]) -> [u8; 32] {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(p);
    }
    *h.finalize().as_bytes()
}

struct R<'a> {
    b: &'a [u8],
    i: usize,
}

type E = String;

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], E> {
        let s = self.b.get(self.i..self.i.checked_add(n).ok_or("length")?).ok_or_else(|| format!("MWEB: ends at {} (wanted {n} more)", self.i))?;
        self.i += n;
        Ok(s)
    }
    fn arr<const N: usize>(&mut self) -> Result<[u8; N], E> {
        Ok(self.take(N)?.try_into().expect("length"))
    }
    fn u8(&mut self) -> Result<u8, E> {
        Ok(self.take(1)?[0])
    }
    fn u64le(&mut self) -> Result<u64, E> {
        Ok(u64::from_le_bytes(self.arr()?))
    }
    /// Bitcoin's VARINT (serialize.h: MSB base-128, each continuation adds one)
    fn varint(&mut self) -> Result<u64, E> {
        let mut n: u64 = 0;
        for _ in 0..10 {
            let c = self.u8()?;
            n = n.checked_mul(128).ok_or("MWEB: VARINT too large")? | u64::from(c & 0x7f);
            if c & 0x80 == 0 {
                return Ok(n);
            }
            n = n.checked_add(1).ok_or("MWEB: VARINT too large")?;
        }
        Err("MWEB: VARINT too long".into())
    }
    /// CompactSize (vector lengths)
    fn compact(&mut self) -> Result<u64, E> {
        Ok(match self.u8()? {
            n @ 0..=0xfc => u64::from(n),
            0xfd => u64::from(u16::from_le_bytes(self.arr()?)),
            0xfe => u64::from(u32::from_le_bytes(self.arr()?)),
            _ => u64::from_le_bytes(self.arr()?),
        })
    }
    fn bytes(&mut self) -> Result<&'a [u8], E> {
        let n = self.compact()?;
        if n > 0x0200_0000 {
            return Err("MWEB: vector too large".into());
        }
        self.take(n as usize)
    }
    /// a count, at most as many items as bytes are left (each item has at least `min` bytes)
    fn count(&mut self, min: usize) -> Result<usize, E> {
        let n = self.compact()?;
        if n as usize > (self.b.len() - self.i) / min {
            return Err("MWEB: more items than bytes".into());
        }
        Ok(n as usize)
    }
}

fn input(r: &mut R) -> Result<Input, E> {
    let f = r.u8()?;
    let output_id = r.arr::<32>()?;
    let coin = (r.arr::<33>()?, r.arr::<33>()?); // commitment, output pubkey
    if f & 0x01 != 0 {
        r.take(33)?; // input pubkey
    }
    if f & 0x02 != 0 {
        r.bytes()?; // extra data
    }
    r.take(64)?; // signature
    Ok(Input { output_id, coin })
}

fn output(r: &mut R) -> Result<Output, E> {
    let commitment = r.arr::<33>()?;
    let sender = r.arr::<33>()?;
    let ko = r.arr::<33>()?;
    let m0 = r.i;
    let f = r.u8()?;
    let std = if f & 0x01 != 0 {
        Some(Std { ke: r.arr()?, view_tag: r.u8()?, masked_value: r.u64le()?, masked_nonce: r.arr()? })
    } else {
        None
    };
    if f & 0x02 != 0 {
        r.bytes()?;
    }
    let msg = &r.b[m0..r.i];
    let proof = r.take(PROOF)?;
    let sig = r.take(64)?;
    let id = hash(&[&commitment, &sender, &ko, &hash(&[msg]), &hash(&[proof]), sig]);
    Ok(Output { id, commitment, sender, ko, std })
}

/// A kernel, and its bytes as Core hashes them: an empty list (peg-outs, extra data) is not written there at all, though
/// its feature bit is set and its count 0 stands in the block (Kernel.h Serialize; real blocks may have it)
fn kernel(r: &mut R) -> Result<(Kernel, Vec<u8>), E> {
    let k0 = r.i;
    let mut empty = Vec::new();
    let features = r.u8()?;
    let fee = if features & 0x01 != 0 { r.varint()? } else { 0 };
    let pegin = if features & 0x02 != 0 { r.varint()? } else { 0 };
    let mut pegouts = Vec::new();
    if features & 0x04 != 0 {
        let at = r.i;
        for _ in 0..r.count(2)? {
            let amount = r.varint()?;
            pegouts.push((amount, r.bytes()?.to_vec()));
        }
        if pegouts.is_empty() {
            empty.push(at..r.i);
        }
    }
    let lock_height = if features & 0x08 != 0 { Some(r.varint()? as u32) } else { None };
    if features & 0x10 != 0 {
        r.take(33)?;
    }
    let mut empty_extra = false;
    if features & 0x20 != 0 {
        let at = r.i;
        if r.bytes()?.is_empty() {
            empty_extra = true;
            empty.push(at..r.i);
        }
    }
    r.take(33 + 64)?; // excess, signature
    let raw: Vec<u8> = (k0..r.i).filter(|i| !empty.iter().any(|x| x.contains(i))).map(|i| r.b[i]).collect();
    Ok((Kernel { id: hash(&[&raw]), features, fee, pegin, pegouts, lock_height, empty_extra }, raw))
}

/// The bytes after a block's transactions (`Block::extra`). Ok(None): no extension block there. Its kernels are the
/// ones its header names (kernel root), the rest is the caller's to check (run.rs `whole`).
pub fn parse(extra: &[u8]) -> Result<Option<MwBlock>, E> {
    let mut r = R { b: extra, i: 0 };
    if extra.is_empty() || r.u8()? == 0 {
        return Ok(None);
    }
    let h0 = r.i;
    let height = r.varint()?;
    let output_root = r.arr()?;
    let kernel_root = r.arr::<32>()?;
    let leafset_root = r.arr()?;
    r.take(32 * 2)?; // kernel offset, stealth offset
    let output_mmr = r.varint()?;
    let kernel_mmr = r.varint()?;
    let head = hash(&[&extra[h0..r.i]]);
    let mut inputs = Vec::new();
    for _ in 0..r.count(1 + 32 + 33 + 33 + 64)? {
        inputs.push(input(&mut r)?);
    }
    let mut outputs = Vec::new();
    for _ in 0..r.count(33 * 3 + 1 + PROOF + 64)? {
        outputs.push(output(&mut r)?);
    }
    let mut kernels = Vec::new();
    let mut tree = crate::mmr::Mmr::default();
    for _ in 0..r.count(1 + 33 + 64)? {
        let (k, raw) = kernel(&mut r)?;
        tree.add(&raw);
        kernels.push(k);
    }
    if r.i != extra.len() {
        return Err(format!("MWEB: {} bytes left after the extension block", extra.len() - r.i));
    }
    if tree.leaves() != kernel_mmr || tree.root() != kernel_root {
        return Err("MWEB: its kernels are not the ones its header names (bad-blk-mweb)".into());
    }
    Ok(Some(MwBlock { hash: head, height, output_root, leafset_root, output_mmr, inputs, outputs, kernels }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Block, Format};

    /// libmw test/tests/models/tx/Test_Output.cpp "Deserialize": a serialized output and its id
    #[test]
    fn output_id_as_libmw() {
        let raw = hex::decode(include_str!("../testdata/libmw-output.hex").trim()).unwrap();
        let mut r = R { b: &raw, i: 0 };
        let o = output(&mut r).unwrap();
        assert_eq!(r.i, raw.len());
        assert_eq!(hex::encode(o.id), "328b4e83b3e72d85e480bf15b880d73f1dbe88942460220a27b387ffaad8deee");
    }

    #[test]
    fn varint_as_bitcoin() {
        for (b, n) in [(&[0x00][..], 0u64), (&[0x7f], 0x7f), (&[0x80, 0x00], 0x80), (&[0xa3, 0x34], 0x1234), (&[0x82, 0xfe, 0x7f], 0xffff), (&[0xc7, 0xe7, 0x56], 0x12_3456)] {
            assert_eq!(R { b, i: 0 }.varint().unwrap(), n);
        }
    }

    /// testnet4 block 2,215,584, the first with MWEB: the extension block in full, and each peg-in of the block is a
    /// kernel of it (the peg-in output's witness program v9 is the kernel id)
    #[test]
    fn first_mweb_block() {
        let raw = hex::decode(include_str!("../../vendor/arcade-chain/testdata/ltctest-2215584.hex").trim()).unwrap();
        let b = Block::parse_with(&raw, &Format::LITECOIN).unwrap();
        let m = parse(&b.extra).unwrap().expect("extension block");
        assert_eq!(m.height, 2_215_584);
        let pegins: Vec<[u8; 32]> = b.txs.iter().filter(|t| !t.hogex).flat_map(|t| t.outputs.iter()).filter_map(|o| {
            let s = &o.script_pubkey;
            (s.len() == 34 && s[0] == 0x59 && s[1] == 0x20).then(|| s[2..].try_into().unwrap())
        }).collect();
        assert!(!pegins.is_empty(), "the first MWEB block has peg-ins");
        for p in &pegins {
            let k = m.kernels.iter().find(|k| &k.id == p).expect("the peg-in's kernel");
            assert!(k.pegin > 0);
        }
        assert!(!m.outputs.is_empty());
        assert!(m.outputs.iter().all(|o| o.std.is_some()));
        // the HogEx names this very header, and nothing was there before: its roots are those of its own outputs
        assert_eq!(b.txs.last().unwrap().outputs[0].script_pubkey[2..], m.hash);
        let mut st = crate::mmr::State::default();
        assert!(!st.is_after(&m));
        let n = st.next(&m).unwrap();
        st.take(n);
        assert!(st.is_after(&m));
        assert_eq!(st.outputs.leaves(), m.output_mmr);
        assert_eq!(st.unspent(), m.outputs.len());
    }

    /// Kernel.h: a feature bit whose list is empty. The count 0 stands in the block, not in what is hashed.
    #[test]
    fn an_empty_list_of_a_kernel_is_not_hashed() {
        let tail = [5u8; 33 + 64];
        let raw = [&[0x01 | 0x04 | 0x20, 7][..], &[0], &[0], &tail].concat();
        let mut r = R { b: &raw, i: 0 };
        let (k, h) = kernel(&mut r).unwrap();
        assert_eq!(r.i, raw.len());
        assert_eq!(h, [&[0x01 | 0x04 | 0x20, 7][..], &tail].concat());
        assert_eq!((k.id, k.fee, k.pegouts.len()), (hash(&[&h]), 7, 0));
        // lists with something in them, and the lists not asked for
        let raw = [&[0x04 | 0x20][..], &[1, 9, 2, 0x51, 0x52], &[1, 3], &tail].concat();
        let (k, h) = kernel(&mut R { b: &raw, i: 0 }).unwrap();
        assert_eq!((h, k.pegouts), (raw, vec![(9, vec![0x51, 0x52])]));
        let raw = [&[0][..], &tail].concat();
        assert_eq!(kernel(&mut R { b: &raw, i: 0 }).unwrap().1, raw);
    }

    #[test]
    fn nothing_and_garbage() {
        assert_eq!(parse(&[]).unwrap(), None);
        assert_eq!(parse(&[0]).unwrap(), None);
        assert!(parse(&[1, 5]).is_err());
    }
}
