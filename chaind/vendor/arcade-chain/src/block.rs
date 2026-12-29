//! Blocks: header, optional AuxPoW, transactions, and any trailing extension bytes.

use crate::auxpow::AuxPow;
use crate::encode::{write_varint, DecodeError, Reader};
use crate::format::Format;
use crate::hash::{merkle_root, sha256d, Hash256};
use crate::header::Header;
use crate::tx::Tx;

#[derive(Clone, Debug)]
pub struct Block {
    /// Block id (sha256d of the header, or scrypt on old Kotia headers).
    pub id: Hash256,
    pub header: Header,
    pub auxpow: Option<AuxPow>,
    pub txs: Vec<Tx>,
    /// Block signature (PoS chains); None where the format has none.
    pub sig: Option<Vec<u8>>,
    /// Bytes after the last transaction (e.g. Litecoin MWEB). Empty for most chains.
    pub extra: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum BlockError {
    #[error("decode: {0}")]
    Decode(#[from] DecodeError),
    #[error("block has no transactions")]
    Empty,
    #[error("first transaction is not a coinbase")]
    NoCoinbase,
    #[error("merkle root mismatch: header {header}, computed {computed}")]
    MerkleMismatch { header: Hash256, computed: Hash256 },
    #[error("witness data in a block without a witness commitment (unexpected-witness)")]
    UnexpectedWitness,
    #[error("the coinbase witness is not one 32-byte nonce (bad-witness-nonce-size)")]
    WitnessNonce,
    #[error("witness data does not match the block's witness commitment (bad-witness-merkle-match)")]
    WitnessMismatch,
    #[error("transactions repeated to give the same merkle root (bad-txns-duplicate, CVE-2012-2459)")]
    Mutated,
    #[error("more than one coinbase (bad-cb-multiple)")]
    MultipleCoinbase,
    #[error("coinbase script is too short or too long (bad-cb-length)")]
    CoinbaseLength,
    #[error("transaction {0} has no inputs (bad-txns-vin-empty)")]
    NoInputs(Hash256),
    #[error("transaction {0} has no outputs (bad-txns-vout-empty)")]
    NoOutputs(Hash256),
    #[error("transaction {0} spends a null outpoint (bad-txns-prevout-null)")]
    NullPrevout(Hash256),
    #[error("transaction {0} spends the same coin twice (bad-txns-inputs-duplicate)")]
    DuplicateInput(Hash256),
    /// this copy lost or gained something its hash does not cover ([`Block::check_uncovered`])
    #[error("{0}")]
    NotWhole(&'static str),
    /// what the chain asks of a block besides (`BlockRules::block_check`)
    #[error("{0}")]
    Chain(String),
}

impl BlockError {
    /// The block itself breaks the chain's rules (its body is the one its header commits to):
    /// it and every block built on it can never be the chain. The other errors say this copy
    /// is damaged or made up (it doesn't parse, or doesn't match its header): another copy of
    /// the same block may be fine.
    pub fn breaks_rules(&self) -> bool {
        matches!(
            self,
            BlockError::NoCoinbase
                | BlockError::MultipleCoinbase
                | BlockError::CoinbaseLength
                | BlockError::NoInputs(_)
                | BlockError::NoOutputs(_)
                | BlockError::NullPrevout(_)
                | BlockError::DuplicateInput(_)
        )
    }
}

/// Core's BlockMerkleRoot `mutated` flag: two equal hashes paired at any level of the tree,
/// which lets transactions be repeated without changing the root.
fn merkle_mutated(ids: &[Hash256]) -> bool {
    let mut level = ids.to_vec();
    while level.len() > 1 {
        if level.chunks(2).any(|p| p.len() == 2 && p[0] == p[1]) {
            return true;
        }
        if level.len() % 2 == 1 {
            level.push(*level.last().unwrap());
        }
        level = level.chunks(2).map(|p| {
            let mut b = p[0].0.to_vec();
            b.extend_from_slice(&p[1].0);
            sha256d(&b)
        }).collect();
    }
    false
}

/// The start of a witness commitment output: OP_RETURN, push 36, then 0xaa21a9ed (BIP141).
const WITNESS_COMMITMENT: [u8; 6] = [0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed];

impl Block {
    /// Parse with Bitcoin/Dogecoin layout (AuxPoW when the header says so).
    pub fn parse(bytes: &[u8]) -> Result<Block, BlockError> {
        Self::parse_with(bytes, &Format { auxpow: true, ..Format::BITCOIN })
    }

    pub fn parse_with(bytes: &[u8], fmt: &Format) -> Result<Block, BlockError> {
        let mut r = Reader::new(bytes);
        let header = Header::decode(&mut r)?;
        let auxpow = if fmt.has_auxpow(&header) { Some(AuxPow::decode(&mut r)?) } else { None };
        let n = r.len()?;
        let mut txs = Vec::with_capacity(n.min(100_000));
        for _ in 0..n {
            txs.push(Tx::decode_with(&mut r, fmt)?);
        }
        let sig = if fmt.block_sig { Some(r.var_bytes()?.to_vec()) } else { None };
        let extra = r.bytes(r.remaining())?.to_vec();
        Ok(Block { id: fmt.block_id(&header), header, auxpow, txs, sig, extra })
    }

    pub fn hash(&self) -> Hash256 {
        self.id
    }

    /// Proof of stake: the second transaction is a coinstake (Kotia).
    pub fn is_proof_of_stake(&self) -> bool {
        self.txs.get(1).map(|t| t.is_coinstake()).unwrap_or(false)
    }

    pub fn computed_merkle_root(&self) -> Hash256 {
        let ids: Vec<Hash256> = self.txs.iter().map(|t| t.txid).collect();
        merkle_root(&ids)
    }

    /// The checks every stored block must pass, in Core's order (CheckBlock and
    /// CheckTransaction): first that this is the block its header commits to (merkle root, no
    /// repeated transactions, witness commitment), then the rules no block may break whatever
    /// chain it is on. PoW is checked by the header chain; coin values when it is connected.
    pub fn check(&self) -> Result<(), BlockError> {
        self.check_with(100)
    }

    /// [`Block::check`] with a chain's own coinbase-script limit (`ChainParams::coinbase_script_max`).
    pub fn check_with(&self, max_cb: usize) -> Result<(), BlockError> {
        if self.txs.is_empty() {
            return Err(BlockError::Empty);
        }
        let ids: Vec<Hash256> = self.txs.iter().map(|t| t.txid).collect();
        let computed = merkle_root(&ids);
        if computed != self.header.merkle_root {
            return Err(BlockError::MerkleMismatch { header: self.header.merkle_root, computed });
        }
        if merkle_mutated(&ids) {
            return Err(BlockError::Mutated);
        }
        self.check_witness()?;
        if !self.txs[0].is_coinbase() {
            return Err(BlockError::NoCoinbase);
        }
        for (i, t) in self.txs.iter().enumerate() {
            if i > 0 && t.is_coinbase() {
                return Err(BlockError::MultipleCoinbase);
            }
            // Litecoin's HogEx is checked by its own rules (the first one spends nothing).
            if t.inputs.is_empty() && !t.hogex {
                return Err(BlockError::NoInputs(t.txid));
            }
            if t.outputs.is_empty() {
                return Err(BlockError::NoOutputs(t.txid));
            }
            if i == 0 {
                if !(2..=max_cb).contains(&t.inputs[0].script_sig.len()) {
                    return Err(BlockError::CoinbaseLength);
                }
            } else {
                let mut seen = std::collections::HashSet::with_capacity(t.inputs.len());
                for inp in &t.inputs {
                    if inp.prevout.is_null() {
                        return Err(BlockError::NullPrevout(t.txid));
                    }
                    if !seen.insert(inp.prevout) {
                        return Err(BlockError::DuplicateInput(t.txid));
                    }
                }
            }
        }
        Ok(())
    }

    /// Witness data is not covered by txids, so the merkle root doesn't hold it: a block whose
    /// transactions carry witnesses must commit to them in its coinbase (BIP141), and the
    /// commitment must match. As Core checks it once SegWit is active; on chains where it never
    /// is, Core refuses any witness data at all, which this is weaker than but never stricter.
    /// (Chains whose format has no SegWit can't carry witness data: such a block doesn't parse.)
    /// A block that fails this is a damaged copy of its header's block, not a bad block.
    pub fn check_witness(&self) -> Result<(), BlockError> {
        if !self.txs.iter().any(|t| t.has_witness()) {
            return Ok(());
        }
        self.check_witness_commitment()
    }

    /// The 32 bytes a block commits to its witnesses with, None when it has none (BIP141): in an output of the
    /// coinbase, the last one that looks like it, as in Core's GetWitnessCommitmentIndex. A staked block of Kotia has
    /// it in another place: its coinbase has exactly one output, an empty one, so there it is a push of 36 bytes at the
    /// end of the coinbase script (Kotia Core 28 GetWitnessCommitment).
    pub fn witness_commitment(&self) -> Option<&[u8]> {
        let cb = self.txs.first()?;
        if cb.time.is_some() && self.is_proof_of_stake() {
            let script = &cb.inputs.first()?.script_sig;
            return script[script.len().checked_sub(37)?..].strip_prefix(&WITNESS_COMMITMENT[1..]);
        }
        let out = cb.outputs.iter().rev().find(|o| o.script_pubkey.len() >= 38 && o.script_pubkey.starts_with(&WITNESS_COMMITMENT))?;
        Some(&out.script_pubkey[6..38])
    }

    /// What the block has to commit to its witnesses with, given the 32 bytes in the witness of its coinbase.
    pub fn commitment_for(&self, nonce: &[u8]) -> Hash256 {
        let leaves: Vec<Hash256> = self
            .txs
            .iter()
            .enumerate()
            .map(|(i, t)| if i == 0 { Hash256::ZERO } else if t.has_witness() { sha256d(&t.raw) } else { t.txid })
            .collect();
        let mut buf = merkle_root(&leaves).0.to_vec();
        buf.extend_from_slice(nonce);
        sha256d(&buf)
    }

    /// Core's witness rules once SegWit is active (ContextualCheckBlock): a commitment, where the
    /// block has one, must match even in a block without witness data; without one, no
    /// transaction may carry a witness.
    pub fn check_witness_commitment(&self) -> Result<(), BlockError> {
        let Some(commit) = self.witness_commitment() else {
            return if self.txs.iter().any(|t| t.has_witness()) { Err(BlockError::UnexpectedWitness) } else { Ok(()) };
        };
        let nonce = match self.txs[0].inputs.first().map(|i| i.witness.as_slice()) {
            Some([n]) if n.len() == 32 => n,
            _ => return Err(BlockError::WitnessNonce),
        };
        if self.commitment_for(nonce).0[..] != *commit {
            return Err(BlockError::WitnessMismatch);
        }
        Ok(())
    }

    /// The height the coinbase script starts with (BIP34); None: it starts with no number. The block hash covers it, and
    /// from the chain's BIP34 height on it is the block's height; older coinbases may start with any number.
    pub fn coinbase_height(&self) -> Option<u32> {
        let s = &self.txs.first()?.inputs.first()?.script_sig;
        match *s.first()? {
            n @ 1..=4 => {
                let b = s.get(1..1 + n as usize)?;
                if b[b.len() - 1] & 0x80 != 0 {
                    return None; // a negative number
                }
                Some(b.iter().rev().fold(0u32, |x, y| x << 8 | *y as u32))
            }
            0 => Some(0),
            op @ 0x51..=0x60 => Some(op as u32 - 0x50), // OP_1 to OP_16
            _ => None,
        }
    }

    /// What a peer can take from a block or add to it without changing its hash: the hash covers the transactions without
    /// their witnesses and without Litecoin's HogEx marker, and nothing that follows them. Litecoin Core looks at the
    /// same when a block arrives (IsBlockMutated). A block that fails is a wrong copy: another one may be fine.
    /// - `segwit`: SegWit is on at this height, so the witnesses must be the ones the coinbase commits to, also when
    ///   the copy has none at all
    /// - `mweb`: from this height on every block ends with the HogEx (known by its first output, which the hash covers),
    ///   that one alone carries the marker, and the extension block follows it. Everywhere else there is no marker,
    ///   and nothing after the transactions. None: not known on this chain, nothing is looked at.
    pub fn check_uncovered(&self, segwit: bool, mweb: Option<u32>) -> Result<(), BlockError> {
        if segwit {
            self.check_witness_commitment()?;
        }
        let Some(from) = mweb else { return Ok(()) };
        let Some((last, before)) = self.txs.split_last() else { return Err(BlockError::Empty) };
        let hogaddr = last.outputs.first().is_some_and(|o| o.script_pubkey.len() == 34 && o.script_pubkey.starts_with(&[0x58, 0x20]));
        // both: a coinbase from before BIP34 may start with any number
        let on = hogaddr && self.coinbase_height().is_some_and(|h| h >= from);
        if before.iter().any(|t| t.hogex) {
            return Err(BlockError::NotWhole(if on { "a HogEx marker in the wrong place (bad-hogex-position)" } else { "a HogEx marker where there is no MWEB (unexpected-mweb-data)" }));
        }
        match (on, last.hogex, self.extra.first()) {
            (true, false, _) => Err(BlockError::NotWhole("the HogEx is not marked (hogex-missing)")),
            (true, true, Some(1)) => Ok(()),
            (true, true, _) => Err(BlockError::NotWhole("the MWEB part is missing (mweb-missing)")),
            (false, false, None) => Ok(()),
            (false, true, _) => Err(BlockError::NotWhole("a HogEx marker where there is no MWEB (unexpected-mweb-data)")),
            (false, false, _) => Err(BlockError::NotWhole("bytes after the last transaction where there is no MWEB (unexpected-mweb-data)")),
        }
    }

    /// The wire bytes for a peer that did not ask for witnesses (MSG_BLOCK), as Core sends them: every transaction
    /// without its witness. Header, txids and merkle root are unchanged.
    pub fn encode_without_witness(&self) -> Vec<u8> {
        self.encode_txs(|t| t.raw_without_witness())
    }

    /// Rebuild the exact wire bytes from parts (header, auxpow, txs, extra).
    pub fn encode(&self) -> Vec<u8> {
        self.encode_txs(|t| (&t.raw[..]).into())
    }

    fn encode_txs<'a>(&'a self, bytes: impl Fn(&'a Tx) -> std::borrow::Cow<'a, [u8]>) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(&self.header.encode());
        if let Some(a) = &self.auxpow {
            o.extend_from_slice(&a.raw);
        }
        write_varint(&mut o, self.txs.len() as u64);
        for t in &self.txs {
            o.extend_from_slice(&bytes(t));
        }
        if let Some(sig) = &self.sig {
            write_varint(&mut o, sig.len() as u64);
            o.extend_from_slice(sig);
        }
        o.extend_from_slice(&self.extra);
        o
    }

    /// The wire bytes for a peer that did not ask for MWEB data, as Litecoin Core sends them
    /// (SERIALIZE_NO_MWEB): the HogEx as a plain transaction, no extension block after the
    /// transactions. Header, txids and merkle root are unchanged; without MWEB this is `encode()`.
    pub fn encode_without_mweb(&self, fmt: &Format) -> Vec<u8> {
        let mut o = Vec::new();
        o.extend_from_slice(&self.header.encode());
        if let Some(a) = &self.auxpow {
            o.extend_from_slice(&a.raw);
        }
        write_varint(&mut o, self.txs.len() as u64);
        for t in &self.txs {
            o.extend_from_slice(&t.raw_without_mweb(fmt));
        }
        if let Some(sig) = &self.sig {
            write_varint(&mut o, sig.len() as u64);
            o.extend_from_slice(sig);
        }
        if !fmt.mweb {
            o.extend_from_slice(&self.extra);
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Litecoin testnet4 block 2,215,584 (7e35fabe…), the first with MWEB: 5 txs, the last a HogEx,
    /// then 2,103 bytes of extension block. Without MWEB it is 1,209 bytes (2026-12-03).
    #[test]
    fn mweb_block_without_mweb() {
        let raw = hex::decode(include_str!("../testdata/ltctest-2215584.hex").trim()).unwrap();
        let fmt = Format::LITECOIN;
        let b = Block::parse_with(&raw, &fmt).unwrap();
        assert_eq!(raw.len(), 3315);
        assert_eq!(b.extra.len(), 2103);
        assert!(b.txs[4].hogex && b.txs[..4].iter().all(|t| !t.hogex));
        assert_eq!(b.encode(), raw, "stored bytes unchanged");

        let plain = b.encode_without_mweb(&fmt);
        assert_eq!(plain.len(), 1209);
        // a reader without MWEB (Bitcoin layout) takes it: same id, same txids, merkle root holds, nothing after
        let p = Block::parse_with(&plain, &Format::BITCOIN).unwrap();
        assert_eq!(p.id, b.id);
        assert!(p.extra.is_empty());
        assert_eq!(p.txs.iter().map(|t| t.txid).collect::<Vec<_>>(), b.txs.iter().map(|t| t.txid).collect::<Vec<_>>());
        assert_eq!(p.computed_merkle_root(), p.header.merkle_root);
        // HogEx: no witness, so plain legacy bytes; the other four as stored
        assert_eq!(p.txs[4].raw, b.txs[4].encode_legacy());
        for i in 0..4 {
            assert_eq!(p.txs[i].raw, b.txs[i].raw);
        }
        assert_eq!(p.encode(), plain);
    }

    #[test]
    fn without_mweb_is_encode_for_other_blocks() {
        let raw = hex::decode(BTC_GENESIS_BLOCK).unwrap();
        let b = Block::parse(&raw).unwrap();
        assert_eq!(b.encode_without_mweb(&Format::LITECOIN), raw);
        assert_eq!(b.encode_without_mweb(&Format::BITCOIN), raw);
    }

    const BTC_GENESIS_BLOCK: &str = concat!(
        "0100000000000000000000000000000000000000000000000000000000000000000000003ba3edfd7a7b12b27ac72c3e67768f617fc81bc3888a51323a9fb8aa4b1e5e4a29ab5f49ffff001d1dac2b7c",
        "01",
        "01000000010000000000000000000000000000000000000000000000000000000000000000ffffffff4d04ffff001d0104455468652054696d65732030332f4a616e2f32303039204368616e63656c6c6f72206f6e206272696e6b206f66207365636f6e64206261696c6f757420666f722062616e6b73ffffffff0100f2052a01000000434104678afdb0fe5548271967f1a67130b7105cd6a828e03909a67962e0ea1f61deb649f6bc3f4cef38c4f35504e51ec112de5c384df7ba0b8d578a4c702b6bf11d5fac00000000"
    );

    #[test]
    fn genesis_block_parses_checks_and_roundtrips() {
        let raw = hex::decode(BTC_GENESIS_BLOCK).unwrap();
        let b = Block::parse(&raw).unwrap();
        b.check().unwrap();
        assert!(b.auxpow.is_none());
        assert!(b.extra.is_empty());
        assert_eq!(b.encode(), raw);
    }

    /// Kotia genesis, rebuilt by the Arcade v1.0 session from upstream CreateGenesisBlock.
    #[test]
    fn kotia_genesis_block() {
        let header = "01000000000000000000000000000000000000000000000000000000000000000000000013154d160a2cca0221b412d99a34545d9ab4c457c81b8d1c1ca526be311c70f0c0af8261ffff0f1e030f0000";
        let coinbase = "01000000c0af8261010000000000000000000000000000000000000000000000000000000000000000ffffffff1500012a116f6d6e69612076696e63697420616d6f72ffffffff0100000000000000000000000000";
        let raw = hex::decode(format!("{header}01{coinbase}00")).unwrap();
        let b = Block::parse_with(&raw, &Format::POS_TIMED).unwrap();
        b.check().unwrap();
        assert_eq!(
            b.hash().to_hex(),
            "000008e4586479cd9dc5832b262414a60f152381e371cf7940ffe9f5aa4b80a0",
            "version-1 Kotia blocks are identified by scrypt"
        );
        assert_eq!(
            b.header.merkle_root.to_hex(),
            "f0701c31be26a51c1c8d1bc857c4b49a5d54349ad912b42102ca2c0a164d1513"
        );
        assert_eq!(b.sig.as_deref(), Some(&[][..]));
        assert!(!b.is_proof_of_stake());
        assert_eq!(b.encode(), raw);
    }

    /// BIP141: witness data must match the coinbase's commitment; swapping it (which leaves
    /// every txid and the block hash as they were) is caught.
    #[test]
    fn witness_commitment() {
        use crate::encode::write_varint;
        use crate::hash::sha256d;
        // A segwit spend with `wit` as its one witness item.
        let spend = |wit: &[u8]| {
            let mut o = Vec::new();
            o.extend_from_slice(&2i32.to_le_bytes());
            o.extend_from_slice(&[0, 1]);
            write_varint(&mut o, 1);
            o.extend_from_slice(&[9; 32]);
            o.extend_from_slice(&0u32.to_le_bytes());
            write_varint(&mut o, 0);
            o.extend_from_slice(&u32::MAX.to_le_bytes());
            write_varint(&mut o, 1);
            o.extend_from_slice(&1u64.to_le_bytes());
            write_varint(&mut o, 1);
            o.push(0x51);
            write_varint(&mut o, 1);
            write_varint(&mut o, wit.len() as u64);
            o.extend_from_slice(wit);
            o.extend_from_slice(&0u32.to_le_bytes());
            Tx::parse(&o).unwrap()
        };
        // A coinbase with a 32-byte witness nonce and (if given) a commitment output.
        let coinbase = |commit: Option<[u8; 32]>| {
            let mut o = Vec::new();
            o.extend_from_slice(&1i32.to_le_bytes());
            o.extend_from_slice(&[0, 1]);
            write_varint(&mut o, 1);
            o.extend_from_slice(&[0; 32]);
            o.extend_from_slice(&u32::MAX.to_le_bytes());
            write_varint(&mut o, 2);
            o.extend_from_slice(&[1, 1]);
            o.extend_from_slice(&u32::MAX.to_le_bytes());
            write_varint(&mut o, if commit.is_some() { 2 } else { 1 });
            o.extend_from_slice(&50u64.to_le_bytes());
            write_varint(&mut o, 1);
            o.push(0x51);
            if let Some(c) = commit {
                o.extend_from_slice(&0u64.to_le_bytes());
                write_varint(&mut o, 38);
                o.extend_from_slice(&WITNESS_COMMITMENT);
                o.extend_from_slice(&c);
            }
            write_varint(&mut o, 1);
            write_varint(&mut o, 32);
            o.extend_from_slice(&[0; 32]);
            o.extend_from_slice(&0u32.to_le_bytes());
            Tx::parse(&o).unwrap()
        };
        let make = |cb: Tx, sp: Tx| {
            let header = Header { version: 1, prev: Hash256::ZERO, merkle_root: merkle_root(&[cb.txid, sp.txid]), time: 1, bits: 0x207fffff, nonce: 0 };
            let mut raw = header.encode().to_vec();
            write_varint(&mut raw, 2);
            raw.extend_from_slice(&cb.raw);
            raw.extend_from_slice(&sp.raw);
            Block::parse(&raw).unwrap()
        };
        let real = spend(b"real inscription");
        let mut buf = merkle_root(&[Hash256::ZERO, sha256d(&real.raw)]).0.to_vec();
        buf.extend_from_slice(&[0; 32]);
        let commit = sha256d(&buf).0;

        let good = make(coinbase(Some(commit)), real.clone());
        good.check().unwrap();
        let forged = make(coinbase(Some(commit)), spend(b"FAKE inscription"));
        assert_eq!(forged.hash(), good.hash(), "same txids, same block hash");
        assert!(matches!(forged.check(), Err(BlockError::WitnessMismatch)));
        let bare = make(coinbase(None), real);
        assert!(matches!(bare.check(), Err(BlockError::UnexpectedWitness)));
    }

    /// Kotia Core 28's `witness_commitment_of_a_staked_block` with its block, 1,515,664: the coinbase of a staked block has
    /// one output, an empty one, so the commitment is the end of its script.
    #[test]
    fn witness_commitment_of_a_staked_kotia_block() {
        use crate::tx::TxOut;
        const KOTIA: Format = Format { segwit: true, ..Format::POS_TIMED };
        let raw = hex::decode(include_str!("../testdata/kotia-1515664.hex").trim()).unwrap();
        let before = Block::parse_with(&raw, &KOTIA).unwrap();
        before.check().unwrap();
        assert!(before.is_proof_of_stake() && before.witness_commitment().is_none());
        assert_eq!((before.encode(), before.encode_without_witness()), (raw.clone(), raw));

        // a transaction with something changed, read back from its bytes
        let changed = |t: &Tx, change: &dyn Fn(&mut Tx)| {
            let mut t = t.clone();
            change(&mut t);
            let mut o = t.encode_legacy();
            if t.has_witness() {
                let lock_time = o.split_off(o.len() - 4);
                o.splice(8..8, [0, 1]);
                for i in &t.inputs {
                    write_varint(&mut o, i.witness.len() as u64);
                    for item in &i.witness {
                        write_varint(&mut o, item.len() as u64);
                        o.extend(item);
                    }
                }
                o.extend(lock_time);
            }
            Tx::parse_with(&o, &KOTIA).unwrap()
        };
        // the block with these transactions, its merkle root the right one
        let block = |txs: &[Tx]| {
            let mut b = before.clone();
            b.header.merkle_root = merkle_root(&txs.iter().map(|t| t.txid).collect::<Vec<_>>());
            b.txs = txs.to_vec();
            Block::parse_with(&b.encode(), &KOTIA).unwrap()
        };
        let (coinbase, coinstake) = (&before.txs[0], &before.txs[1]);
        // the coinbase that commits to the witnesses of this coinstake (it counts as zero there itself)
        let committed = |coinstake: &Tx| {
            let commitment = block(&[coinbase.clone(), coinstake.clone()]).commitment_for(&[0; 32]);
            let push = [&WITNESS_COMMITMENT[1..], &commitment.0].concat();
            let cb = changed(coinbase, &|t| {
                t.inputs[0].script_sig.extend(&push);
                t.inputs[0].witness = vec![vec![0; 32]];
            });
            (block(&[cb, coinstake.clone()]), push)
        };
        let (good, push) = committed(coinstake);
        good.check().unwrap();
        assert_eq!((push.len(), good.witness_commitment()), (37, Some(&push[5..])));
        assert_eq!(good.txs[0].outputs, coinbase.outputs);
        assert!(good.txs[0].inputs[0].script_sig.len() <= 100);

        // every witness counts, also that of the coinstake: the block's id is the same, it is another copy
        let other = changed(coinstake, &|t| t.inputs[0].witness = vec![vec![1]]);
        let b = block(&[good.txs[0].clone(), other.clone()]);
        assert_eq!(b.id, good.id);
        assert!(matches!(b.check(), Err(BlockError::WitnessMismatch)));
        let (with_other, _) = committed(&other);
        with_other.check().unwrap();
        assert_ne!(with_other.witness_commitment(), good.witness_commitment());
        // the coinbase's own witness: one item of 32 bytes
        for w in [vec![], vec![vec![0; 31]], vec![vec![0; 32]; 2]] {
            let cb = changed(&good.txs[0], &|t| t.inputs[0].witness = w.clone());
            assert!(matches!(block(&[cb, coinstake.clone()]).check_witness_commitment(), Err(BlockError::WitnessNonce)));
        }

        // only the last 37 bytes of the script are looked at
        let script = |s: &[u8]| block(&[changed(&good.txs[0], &|t| t.inputs[0].script_sig = s.to_vec()), coinstake.clone()]);
        let whole = &good.txs[0].inputs[0].script_sig;
        assert_eq!(script(&push).witness_commitment(), good.witness_commitment());
        for s in [&push[1..], &[&whole[..], &[0]].concat(), &whole[..whole.len() - 1], &whole[whole.len() - 32..]] {
            let b = script(s);
            assert!(b.witness_commitment().is_none());
            assert!(matches!(b.check(), Err(BlockError::UnexpectedWitness)));
        }
        // an output does not count in a staked block, and the script does not in a mined one
        let out = TxOut { value: 0, script_pubkey: [&[0x6a], &push[..]].concat() };
        let cb = changed(&good.txs[0], &|t| {
            t.inputs[0].script_sig = push[1..].to_vec();
            t.outputs.push(out.clone());
        });
        assert!(block(&[cb.clone(), coinstake.clone()]).witness_commitment().is_none());
        assert_eq!(block(&[cb]).witness_commitment(), good.witness_commitment());
        assert!(block(&[good.txs[0].clone()]).witness_commitment().is_none());

        // for a node from before SegWit: the same block without them, which it reads as ever
        let plain = with_other.encode_without_witness();
        let b = Block::parse_with(&plain, &Format::POS_TIMED).unwrap();
        let ids = |b: &Block| b.txs.iter().map(|t| t.txid).collect::<Vec<_>>();
        assert_eq!((b.id, ids(&b), &b.sig, b.encode()), (with_other.id, ids(&with_other), &with_other.sig, plain.clone()));
        // gone: 36 bytes of the coinbase, and of the coinstake the marker, an item of one byte and a count for each input
        assert_eq!(with_other.encode().len() - plain.len(), 36 + 2 + 2 + coinstake.inputs.len());
    }

    /// CheckBlock / CheckTransaction rules, and the mutated-merkle check (CVE-2012-2459).
    #[test]
    fn structural_rules_and_mutation() {
        use crate::encode::write_varint;
        // A tx: inputs (txid byte, vout; 0xff.. = null), coinbase script, outputs.
        let mk = |ins: &[([u8; 32], u32)], script: &[u8], outs: usize| {
            let mut o = 1i32.to_le_bytes().to_vec();
            write_varint(&mut o, ins.len() as u64);
            for (t, v) in ins {
                o.extend_from_slice(t);
                o.extend_from_slice(&v.to_le_bytes());
                write_varint(&mut o, script.len() as u64);
                o.extend_from_slice(script);
                o.extend_from_slice(&u32::MAX.to_le_bytes());
            }
            write_varint(&mut o, outs as u64);
            for _ in 0..outs {
                o.extend_from_slice(&1u64.to_le_bytes());
                write_varint(&mut o, 1);
                o.push(0x51);
            }
            o.extend_from_slice(&0u32.to_le_bytes());
            Tx::parse(&o).unwrap()
        };
        let cb = |s: &[u8]| mk(&[([0; 32], u32::MAX)], s, 1);
        let make = |txs: &[Tx], root_of: &[Tx]| {
            let header = Header { version: 1, prev: Hash256::ZERO, merkle_root: merkle_root(&root_of.iter().map(|t| t.txid).collect::<Vec<_>>()), time: 1, bits: 0x207fffff, nonce: 0 };
            let mut raw = header.encode().to_vec();
            write_varint(&mut raw, txs.len() as u64);
            for t in txs {
                raw.extend_from_slice(&t.raw);
            }
            Block::parse(&raw).unwrap()
        };
        let one = |txs: &[Tx]| make(txs, txs).check();
        let spend = mk(&[([5; 32], 0)], &[], 1);
        assert!(one(&[cb(b"ok"), spend.clone()]).is_ok());
        let e = one(&[cb(b"ok"), cb(b"two")]).unwrap_err();
        assert!(matches!(e, BlockError::MultipleCoinbase) && e.breaks_rules());
        assert!(matches!(one(&[cb(b"x")]), Err(BlockError::CoinbaseLength)));
        assert!(matches!(one(&[cb(&[7; 101])]), Err(BlockError::CoinbaseLength)));
        assert!(matches!(one(&[cb(b"ok"), mk(&[([5; 32], 0), ([5; 32], 0)], &[], 1)]), Err(BlockError::DuplicateInput(_))));
        assert!(matches!(one(&[cb(b"ok"), mk(&[([5; 32], 0), ([0; 32], u32::MAX)], &[], 1)]), Err(BlockError::NullPrevout(_))));
        assert!(matches!(one(&[cb(b"ok"), mk(&[([5; 32], 0)], &[], 0)]), Err(BlockError::NoOutputs(_))));
        assert!(matches!(one(&[spend.clone()]), Err(BlockError::NoCoinbase)));
        // [cb, a, b] and [cb, a, b, b] share a merkle root: the second is a damaged copy.
        let (a, b) = (mk(&[([5; 32], 0)], &[], 1), mk(&[([6; 32], 0)], &[], 1));
        let real = [cb(b"ok"), a.clone(), b.clone()];
        assert!(make(&real, &real).check().is_ok());
        let e = make(&[cb(b"ok"), a, b.clone(), b], &real).check().unwrap_err();
        assert!(matches!(e, BlockError::Mutated) && !e.breaks_rules());
    }

    /// Litecoin testnet4 block 2,215,584 passes as it is; every copy that lost or gained something its hash does not
    /// cover (all of them keep the hash) is told apart.
    #[test]
    fn a_copy_changed_where_the_hash_does_not_look_is_refused() {
        use crate::params::{check_block_body, LITECOIN_TEST};
        let raw = hex::decode(include_str!("../testdata/ltctest-2215584.hex").trim()).unwrap();
        let fmt = Format::LITECOIN;
        let real = Block::parse_with(&raw, &fmt).unwrap();
        assert_eq!(real.coinbase_height(), Some(2_215_584));
        check_block_body(&LITECOIN_TEST, &real).unwrap();
        let copy = |txs: &[Vec<u8>], extra: &[u8]| {
            let mut o = real.header.encode().to_vec();
            write_varint(&mut o, txs.len() as u64);
            o.extend(txs.iter().flatten());
            o.extend_from_slice(extra);
            Block::parse_with(&o, &fmt).unwrap()
        };
        let why = |b: Block| {
            assert_eq!(b.hash(), real.hash());
            assert_eq!(b.computed_merkle_root(), real.header.merkle_root);
            let e = check_block_body(&LITECOIN_TEST, &b).unwrap_err();
            assert!(!e.breaks_rules(), "another copy may be fine");
            e.to_string()
        };
        let txs: Vec<Vec<u8>> = real.txs.iter().map(|t| t.raw.clone()).collect();
        assert_eq!(copy(&txs, &real.extra).encode(), raw);
        // the extension block gone, or only its "there is none" byte
        assert!(why(copy(&txs, &[])).contains("mweb-missing"));
        assert!(why(copy(&txs, &[0])).contains("mweb-missing"));
        // the HogEx without its marker, as a node without MWEB gives the block
        let mut t = txs.clone();
        t[4] = real.txs[4].raw_without_mweb(&fmt).into_owned();
        assert!(why(copy(&t, &[])).contains("hogex-missing"));
        assert!(why(copy(&t, &real.extra)).contains("hogex-missing"));
        // the marker on another transaction as well
        let i = (1..4).find(|i| !real.txs[*i].has_witness()).map(|i| (i, true)).unwrap_or((1, false));
        let r = real.txs[i.0].encode_legacy();
        let mut t = txs.clone();
        t[i.0] = [&r[..4], &[0, 8], &r[4..r.len() - 4], &[0], &r[r.len() - 4..]].concat();
        let b = copy(&t, &real.extra);
        assert!(b.txs[i.0].hogex);
        assert!(b.check_uncovered(false, Some(2_215_584)).unwrap_err().to_string().contains("bad-hogex-position"));
        // not one witness, the coinbase's nonce neither: before 2026-12-27 this copy passed
        let mut t: Vec<Vec<u8>> = real.txs.iter().map(|t| t.encode_legacy()).collect();
        t[4] = txs[4].clone();
        let b = copy(&t, &real.extra);
        assert!(!b.txs.iter().any(|t| t.has_witness()));
        b.check().unwrap();
        assert!(why(b).contains("bad-witness-nonce-size"));
    }

    /// Before MWEB and on every other chain: no marker, and nothing after the transactions. The height comes from the
    /// coinbase; one from before BIP34 that happens to start with a high number is no MWEB block.
    #[test]
    fn where_there_is_no_mweb_nothing_of_it_may_be_there() {
        const FROM: u32 = 2_265_984;
        let tx = |script_sig: &[u8], to: &[u8], hogex: bool, null: bool| Tx {
            version: 2,
            time: None,
            inputs: vec![crate::tx::TxIn { prevout: crate::tx::OutPoint { txid: Hash256([if null { 0 } else { 7 }; 32]), vout: if null { u32::MAX } else { 0 } }, script_sig: script_sig.to_vec(), sequence: 0, witness: vec![] }],
            outputs: vec![crate::tx::TxOut { value: 1, script_pubkey: to.to_vec() }],
            lock_time: 0,
            txid: Hash256([9; 32]),
            raw: vec![],
            hogex,
        };
        let hogaddr = [&[0x58, 0x20][..], &[3; 32]].concat();
        let block = |h: u32, to: &[u8], hogex: bool, extra: &[u8]| Block {
            id: Hash256::ZERO,
            header: Header { version: 2, prev: Hash256::ZERO, merkle_root: Hash256::ZERO, time: 1, bits: 0x207fffff, nonce: 0 },
            auxpow: None,
            txs: vec![tx(&crate::sigops::height_push(h), &[0x51], false, true), tx(&[], to, hogex, false)],
            sig: None,
            extra: extra.to_vec(),
        };
        let is = |b: Block, from: Option<u32>| b.check_uncovered(false, from).map_err(|e| e.to_string());
        for from in [Some(FROM), Some(u32::MAX)] {
            let h = if from == Some(FROM) { FROM - 1 } else { 5_000_000 };
            assert!(is(block(h, &hogaddr, false, &[]), from).is_ok());
            assert!(is(block(h, &[0x51], false, &[]), from).is_ok());
            assert!(is(block(h, &hogaddr, true, &[]), from).unwrap_err().contains("unexpected-mweb-data"));
            assert!(is(block(h, &hogaddr, false, &[1, 2, 3]), from).unwrap_err().contains("unexpected-mweb-data"));
            assert!(is(block(h, &hogaddr, true, &[1, 2, 3]), from).unwrap_err().contains("unexpected-mweb-data"));
        }
        assert!(is(block(FROM, &hogaddr, true, &[1, 2, 3]), Some(FROM)).is_ok());
        assert!(is(block(FROM, &hogaddr, true, &[]), Some(FROM)).unwrap_err().contains("mweb-missing"));
        // an old coinbase that reads as a height after the start: its last transaction is no HogEx
        assert!(is(block(3_000_000, &[0x51], false, &[]), Some(FROM)).is_ok());
        assert!(is(block(3_000_000, &[0x51], false, &[1]), Some(FROM)).is_err());
        // a chain whose start is not known: not looked at
        assert!(is(block(3_000_000, &hogaddr, true, &[]), None).is_ok());
        // the height in a coinbase as Core writes it, and what is none
        let at = |s: &[u8]| Block { txs: vec![tx(s, &[0x51], false, true)], ..block(1, &[], false, &[]) }.coinbase_height();
        for h in [1, 16, 17, 127, 128, 255, 256, 32_767, 32_768, 65_535, 65_536, 2_215_584, 8_388_607, 8_388_608, 16_777_216] {
            assert_eq!(at(&crate::sigops::height_push(h)), Some(h));
        }
        for s in [&[][..], &[3, 1, 2], &[1, 0x81], &[4, 1, 2, 3, 0x90], &[5, 1, 2, 3, 4, 5], &[0x4d, 1, 0, 9]] {
            assert_eq!(at(s), None, "{s:?}");
        }
    }

    #[test]
    fn tampered_tx_fails_merkle() {
        let mut raw = hex::decode(BTC_GENESIS_BLOCK).unwrap();
        let last = raw.len() - 10;
        raw[last] ^= 1;
        let b = Block::parse(&raw).unwrap();
        assert!(matches!(b.check(), Err(BlockError::MerkleMismatch { .. })));
    }
}
