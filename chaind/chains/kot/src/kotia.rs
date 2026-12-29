//! Kotia's own block rules (Kotia Core v2.4 / v1.0 network, Blackcoin kernel v3), taken over from chaind-old's
//! kotia.rs: proof of work and proof of stake mixed from the start, only proof of stake after block 1,000,000. Which
//! kind a block is shows only in its body (a coinstake as transaction 1), never in the header alone, so the core
//! cannot check it: a proof-of-work block is checked against its target here, a staked one by its kernel and its
//! block signature, and both kinds by their own difficulty. The stake modifier is carried block by block from genesis.
//! The kernel math is Martin Seeger's port (arcade_chain::kotia_pos).
//!
//! Split in two (unlike chaind-old): `step` moves the state on (modifier, last blocks of each kind) and is done for
//! EVERY block, also the history under the height at which the chain went Live; `check` is the rules, done from Live
//! on (as the scripts: the history's proof is trusted, as with assume-valid).

use crate::switch;
use crate::values::{HRP, NETWORK, POS_LIMIT_BITS, Q_VERSION, RETARGET};
use arcade_chain::kotia_pos::{self, check_kernel, next_modifier, STAKE_TIMESTAMP_MASK};
use arcade_chain::params::{BlockRules, ChainParams, PqAddresses, ValueRules, KOTIA_BLOCK_RULES, KOTIA_VALUE_RULES, SCRIPT_P2SH, SCRIPT_TAPROOT, SCRIPT_WITNESS};
use arcade_chain::{Block, Format, Hash256};
use bitcoinconsensus::{VERIFY_KOTIA_CHECKPQ, VERIFY_KOTIA_P2MR};
use k256::ecdsa::signature::hazmat::PrehashVerifier;
use k256::ecdsa::{Signature, VerifyingKey};

/// nProtocolV2Time / nProtocolV3Time of Kotia mainnet
pub const V2_TIME: u32 = 1_635_954_625;
pub const V3_TIME: u32 = 1_635_954_626;
pub use crate::values::{LAST_POW_BLOCK, SCRYPT_REACTIVATION_TIME, STAKE_MIN_DEPTH};
/// From the reactivation a proof-of-work block carries this version bit and a staked one does not
/// (SCRYPT_POW_VERSION_BIT, bad-proof-type).
pub const SCRYPT_POW_VERSION_BIT: i32 = 1 << 27;

/// IsScryptReactivationEnabled for the block at `height` whose parent has median time past `prev_mtp`.
pub fn scrypt_reactivated(height: u32, prev_mtp: u32) -> bool {
    height > LAST_POW_BLOCK && prev_mtp >= SCRYPT_REACTIVATION_TIME
}
/// FutureDrift: a coinbase may be at most 15 s younger than its block
const FUTURE_DRIFT: u32 = 15;

/// Script flags of a Kotia block (Kotia Core 28 GetBlockScriptFlags): P2SH, DERSIG, Kotia's DERKEY, LOW_S and the rule of
/// the Q addresses, and from protocol v3 CHECKLOCKTIMEVERIFY and NULLDUMMY. Kotia's DERKEY is bit 10, the bit of
/// CHECKSEQUENCEVERIFY: both hold in every block (the opcode only; BIP68's relative lock times are not on). Our verifier
/// has DERKEY as bit 29. From the height the stakers decide on (`switch.rs`) SegWit, Taproot and `qkot1z...`.
pub fn script_flags(block_time: u32, height: u32) -> u32 {
    // whoever runs scripts with these flags needs the check of the Q signatures; without it the verifier refuses them all
    let _ = crate::mldsa::ready();
    let mut f = 1 | (1 << 2) | (1 << 3) | (1 << 10) | (1 << 29) | VERIFY_KOTIA_CHECKPQ;
    if block_time >= V3_TIME {
        f |= (1 << 9) | (1 << 4);
    }
    if switch::on(height) {
        f |= SCRIPT_WITNESS | SCRIPT_TAPROOT | VERIFY_KOTIA_P2MR;
    }
    f
}

/// The parameters the node runs Kotia with: those of the library, and what it leaves to whoever can verify signatures. A
/// block is stored only with its own signature, and the mempool runs the scripts, with today's flags. Blocks and
/// transactions may have witnesses here, and the new addresses are known. The library's own `KOTIA_MAIN` knows nothing of
/// both: MoonBrix and the wallet of the box, which offer what they find there, stay as they are.
pub static PARAMS: ChainParams = ChainParams {
    format: Format { segwit: true, ..Format::POS_TIMED },
    bech32_hrp: Some(HRP.0),
    pq_addresses: Some(PqAddresses { version: Q_VERSION, hrp: HRP.1 }),
    block_rules: Some(BlockRules { block_check: Some(block_check), script_flags: |h| script_flags(V3_TIME, h), scripts: true, ..KOTIA_BLOCK_RULES }),
    ..NETWORK
};

/// The coin and block rules Kotia's nodes check on every block (CheckBlock, ContextualCheckBlock, ConnectBlock), for
/// `consensus::check`: those of the params, except that a block may spend a reward of any age (only the pool and the
/// wallet wait for the 20 blocks, a block's inputs are not asked) and that the signature operations of P2SH inputs
/// count, 100 for each input from a Q address, and with SegWit those of the witnesses. The scripts sign the
/// transaction's time and go through `consensus::tx_scripts` with [`script_flags`].
pub fn rules() -> ChainParams {
    let mut p = PARAMS.clone();
    p.value_rules = Some(ValueRules { maturity: |_| 0, ..KOTIA_VALUE_RULES });
    p.block_rules = Some(BlockRules {
        script_flags: |h| SCRIPT_P2SH | VERIFY_KOTIA_CHECKPQ | if switch::on(h) { SCRIPT_WITNESS } else { 0 },
        ..KOTIA_BLOCK_RULES
    });
    p
}

/// What a block needs besides before it is stored: no witness before SegWit is on (nobody committed to it, so somebody
/// has put it there: another copy may be fine), and its signature.
fn block_check(b: &Block) -> Result<(), String> {
    if !switch::on(b.coinbase_height().unwrap_or(0)) && b.txs.iter().any(|t| t.has_witness()) {
        return Err("witness data before SegWit is on (unexpected-witness)".into());
    }
    block_signature(b)
}

/// A public key as secp256k1 reads it: the hybrid form (06 or 07, then both halves) is an uncompressed key whose first
/// byte must say whether Y is odd.
fn verifying_key(key: &[u8]) -> Option<VerifyingKey> {
    if key.len() == 65 && matches!(key[0], 6 | 7) {
        if key[64] & 1 != key[0] & 1 {
            return None;
        }
        let mut plain = key.to_vec();
        plain[0] = 4;
        return VerifyingKey::from_sec1_bytes(&plain).ok();
    }
    VerifyingKey::from_sec1_bytes(key).ok()
}

/// A block's signature (CheckBlockSignature, IsCanonicalBlockSignature): none on a proof-of-work block; on a staked one
/// the staker's over the block's id, by the key in the coinstake's output 1, in DER with a low S. The block ends with it.
fn block_signature(b: &Block) -> Result<(), String> {
    let sig = b.sig.as_deref().unwrap_or(&[]);
    if !b.extra.is_empty() {
        return Err(format!("{} bytes after the block signature (bad-block-signature)", b.extra.len()));
    }
    if !b.is_proof_of_stake() {
        return if sig.is_empty() { Ok(()) } else { Err("proof-of-work block with a block signature (bad-block-signature)".into()) };
    }
    let out1 = b.txs[1].outputs.get(1).ok_or("coinstake has no output 1 (bad-block-signature)")?;
    let key = kotia_pos::block_signing_key(&out1.script_pubkey).ok_or("no block signing key in coinstake output 1 (bad-block-signature)")?;
    let vk = verifying_key(key).ok_or("bad block signing key (bad-block-signature)")?;
    let s = Signature::from_der(sig).map_err(|_| "block signature not DER (bad-block-signature)")?;
    if s.normalize_s().is_some() {
        return Err("block signature with a high S (bad-block-signature)".into());
    }
    vk.verify_prehash(&b.id.0, &s).map_err(|_| "bad proof-of-stake block signature (bad-block-signature)".into())
}

/// All outputs of a block together are at most the coins it spends and the reward of its kind.
pub fn no_more_than_the_reward(b: &Block, spent: u128, height: u32) -> Result<(), String> {
    let made: u128 = b.txs.iter().flat_map(|t| &t.outputs).map(|o| o.value as u128).sum();
    let reward = if b.is_proof_of_stake() { kotia_pos::STAKE_SUBSIDY } else { (KOTIA_VALUE_RULES.subsidy)(height, &b.header.prev) };
    if made > spent + reward as u128 {
        return Err(format!("the block makes {made}, but spends {spent} and may add {reward} (bad-blk-amount)"));
    }
    Ok(())
}

/// A block as the difficulty rule remembers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    pub bits: u32,
    pub time: u32,
}

/// The bits the next block of a kind must carry, after the last two of that kind (CalculateNextTargetRequired).
pub fn bits_after(last: Seen, before: Seen) -> u32 {
    if RETARGET { kotia_pos::next_bits(last.bits, last.time, before.time) } else { last.bits }
}

/// What the next block needs from the chain before it: the stake modifier after the tip, and the last two blocks of
/// each kind (for the next difficulty of that kind).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PosState {
    pub modifier: Hash256,
    pub pos: [Option<Seen>; 2],
    pub pow: [Option<Seen>; 2],
}

/// The coin a coinstake's first input spends (the kernel): its value, the height and time of its transaction.
pub struct Kernel {
    pub value: u64,
    pub height: u32,
    pub tx_time: u32,
}

impl PosState {
    /// The state on top of genesis.
    pub fn genesis() -> PosState {
        PosState { modifier: Hash256::ZERO, pos: [None, None], pow: [None, None] }
    }

    /// Read back on top of `tip`: `at(h)` gives the modifier after block h, its kind (true: staked) and its bits and
    /// time; walks down until two blocks of each kind are found (or genesis).
    pub fn load(tip: u32, at: impl Fn(u32) -> Option<(Hash256, bool, Seen)>) -> Option<PosState> {
        if tip == 0 {
            return Some(PosState::genesis());
        }
        let (modifier, _, _) = at(tip)?;
        let mut s = PosState { modifier, pos: [None, None], pow: [None, None] };
        let mut h = tip;
        while h > 0 && (s.pos[1].is_none() || s.pow[1].is_none()) {
            let (_, is_pos, seen) = at(h)?;
            let slot = if is_pos { &mut s.pos } else { &mut s.pow };
            if slot[0].is_none() {
                slot[0] = Some(seen);
            } else if slot[1].is_none() {
                slot[1] = Some(seen);
            }
            h -= 1;
        }
        Some(s)
    }

    /// The bits a block of this kind must carry (GetNextTargetRequired; genesis counts as the block of either kind
    /// that is found when there is none).
    pub fn expected_bits(&self, is_pos: bool) -> u32 {
        let (limit, last) = if is_pos { (POS_LIMIT_BITS, self.pos) } else { (NETWORK.pow_limit_bits, self.pow) };
        let [Some(a), Some(b)] = last else { return limit };
        bits_after(a, b)
    }

    /// Kotia's rules for block `b` at `height` on top of this state (before its coins move; `kernel` for a staked
    /// block; `reactivated`: [`scrypt_reactivated`] for this block). Does not change the state.
    pub fn check(&self, p: &ChainParams, b: &Block, height: u32, kernel: Option<Kernel>, reactivated: bool) -> Result<(), String> {
        let is_pos = b.is_proof_of_stake();
        let time = b.header.time;
        // which kinds may come (ContextualCheckBlock: bad-pow-height, bad-proof-type)
        if !is_pos && height > LAST_POW_BLOCK && !reactivated {
            return Err(format!("proof-of-work block at height {height} (bad-pow-height)"));
        }
        let marked_pow = b.header.version & SCRYPT_POW_VERSION_BIT != 0;
        if reactivated && marked_pow == is_pos {
            return Err(format!("version {:08x} does not match the {} block (bad-proof-type)", b.header.version, if is_pos { "staked" } else { "proof-of-work" }));
        }
        // after its parent, which is the last block of one kind (ContextualCheckBlockHeader)
        if [self.pos[0], self.pow[0]].into_iter().flatten().any(|last| time <= last.time) {
            return Err("block's timestamp is too early (time-too-old)".into());
        }
        // time stamps (CheckBlock)
        if let Some(cbt) = b.txs[0].time {
            if time > cbt.saturating_add(FUTURE_DRIFT) {
                return Err("coinbase timestamp is too early (bad-cb-time)".into());
            }
        }
        for t in &b.txs {
            if t.time.is_some_and(|tt| tt > time) {
                return Err(format!("tx {}: block timestamp earlier than transaction timestamp (bad-tx-time)", t.txid.to_hex()));
            }
        }
        if is_pos {
            let cst = b.txs[1].time.unwrap_or(0);
            let ok = if time >= V2_TIME { time == cst && cst & STAKE_TIMESTAMP_MASK == 0 } else { time == cst };
            if !ok {
                return Err("coinstake timestamp violation (bad-cs-time)".into());
            }
            let cb = &b.txs[0];
            if cb.outputs.len() != 1 || cb.outputs[0].value != 0 || !cb.outputs[0].script_pubkey.is_empty() {
                return Err("coinbase output not empty for proof-of-stake block (bad-cb-not-empty)".into());
            }
        }
        // a coinstake is transaction 1 or none, in either kind of block
        if b.txs.iter().skip(2).any(|t| t.is_coinstake()) {
            return Err("a coinstake after transaction 1 (bad-cs-multiple)".into());
        }
        // only the coinbase and the coinstake have empty outputs (CheckTransaction)
        if let Some(t) = b.txs.iter().find(|t| !t.is_coinbase() && !t.is_coinstake() && t.outputs.iter().any(|o| o.is_empty())) {
            return Err(format!("tx {}: an empty output (bad-txns-vout-empty)", t.txid.to_hex()));
        }
        // the header's time on a block its header calls staked (ContextualCheckBlockHeader: above the last PoW height,
        // and once reactivated only without the PoW bit)
        let header_pos = height > LAST_POW_BLOCK && (!reactivated || !marked_pow);
        if header_pos && time & STAKE_TIMESTAMP_MASK != 0 && time >= V2_TIME {
            return Err("incorrect pos block timestamp (bad-pos-time)".into());
        }
        // the work of a proof-of-work block meets its target; then the block signature
        if !is_pos {
            if height > LAST_POW_BLOCK {
                // the params know no algorithm above the last PoW height: Scrypt, as before it (CheckProofOfWork)
                let ph = arcade_chain::pow::try_pow_hash(arcade_chain::pow::PowAlgo::Scrypt, &b.header.encode()).ok_or("no Scrypt hash (high-hash)")?;
                if !arcade_chain::pow::meets_target(&ph, b.header.bits) {
                    return Err("proof of work failed (high-hash)".into());
                }
            } else {
                arcade_chain::params::check_block_work(p, b, height).map_err(|e| e.to_string())?;
            }
        }
        block_signature(b)?;
        // difficulty (ConnectBlock: bad-diffbits)
        let want = self.expected_bits(is_pos);
        if b.header.bits != want {
            return Err(format!("incorrect difficulty: bits {:08x}, expected {:08x} (bad-diffbits)", b.header.bits, want));
        }
        // the kernel (CheckProofOfStake, protocol v3)
        if is_pos && time >= V3_TIME {
            let k = kernel.ok_or("kernel input unavailable (bad-cs-kernel)")?;
            if height < k.height + STAKE_MIN_DEPTH {
                return Err(format!("stake prevout is not mature: {} confirmations (bad-cs-kernel)", height - k.height));
            }
            let inp = &b.txs[1].inputs[0];
            if !check_kernel(&self.modifier, b.header.bits, k.tx_time, &inp.prevout.txid, inp.prevout.vout, k.value, b.txs[1].time.unwrap_or(0)) {
                return Err("check kernel failed on coinstake (bad-cs-proofhash)".into());
            }
        }
        Ok(())
    }

    /// Move on past block `b`: the modifier after it, and it as the last of its kind. Returns whether it is staked.
    pub fn step(&mut self, b: &Block) -> bool {
        let is_pos = b.is_proof_of_stake();
        let kernel_id = if is_pos { b.txs[1].inputs[0].prevout.txid } else { b.id };
        self.modifier = next_modifier(&self.modifier, &kernel_id);
        let seen = Seen { bits: b.header.bits, time: b.header.time };
        let slot = if is_pos { &mut self.pos } else { &mut self.pow };
        slot[1] = slot[0];
        slot[0] = Some(seen);
        is_pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use arcade_chain::params::KOTIA_MAIN;

    #[test]
    fn script_flags_follow_protocol_v3_and_the_start_of_segwit() {
        // in every block: P2SH, DERSIG, LOW_S, CHECKSEQUENCEVERIFY, DERKEY, and the rule of the Q addresses
        let always = 1 | (1 << 2) | (1 << 3) | (1 << 10) | (1 << 29) | VERIFY_KOTIA_CHECKPQ;
        let v3 = (1 << 9) | (1 << 4);
        for h in [1, LAST_POW_BLOCK, u32::MAX - 1] {
            assert_eq!((script_flags(V3_TIME - 1, h), script_flags(V3_TIME, h)), (always, always | v3));
        }
        switch::tests::with_start(1_581_000, || {
            assert_eq!(script_flags(V3_TIME, 1_580_999), always | v3);
            assert_eq!(script_flags(V3_TIME, 1_581_000), always | v3 | SCRIPT_WITNESS | SCRIPT_TAPROOT | VERIFY_KOTIA_P2MR);
        });
    }

    /// What the node adds to the library's parameters, and that those stay as they are for the wallet and the others
    #[test]
    fn only_the_node_knows_of_segwit() {
        assert!(PARAMS.format.segwit && !KOTIA_MAIN.format.segwit);
        assert!(KOTIA_MAIN.bech32_hrp.is_none() && KOTIA_MAIN.pq_addresses.is_none(), "MoonBrix and the wallet ask for it");
        assert_eq!((PARAMS.magic, PARAMS.p2p_port, PARAMS.genesis_hash()), (KOTIA_MAIN.magic, KOTIA_MAIN.p2p_port, KOTIA_MAIN.genesis_hash()));
        for (h, _) in KOTIA_MAIN.checkpoints {
            assert_eq!(PARAMS.checkpoint_at(*h), KOTIA_MAIN.checkpoint_at(*h));
        }
        assert_eq!(PARAMS.last_checkpoint(u32::MAX), Some(1_567_000));
        assert_eq!(POS_LIMIT_BITS, arcade_chain::pow::bits_from_target(kotia_pos::pos_limit()));
    }

    #[test]
    fn load_walks_back_to_two_of_each_kind() {
        // heights 1..=6: kinds pow, pos, pow, pos, pos, pow
        let kinds = [false, true, false, true, true, false];
        let at = |h: u32| -> Option<(Hash256, bool, Seen)> {
            let k = *kinds.get(h as usize - 1)?;
            Some((Hash256([h as u8; 32]), k, Seen { bits: h, time: h * 10 }))
        };
        let s = PosState::load(6, at).unwrap();
        assert_eq!(s.modifier, Hash256([6; 32]));
        assert_eq!(s.pow, [Some(Seen { bits: 6, time: 60 }), Some(Seen { bits: 3, time: 30 })]);
        assert_eq!(s.pos, [Some(Seen { bits: 5, time: 50 }), Some(Seen { bits: 4, time: 40 })]);
        assert_eq!(PosState::load(0, at).unwrap(), PosState::genesis());
    }

    use arcade_chain::hash::{merkle_root, sha256d};
    use arcade_chain::Header;

    const H: u32 = LAST_POW_BLOCK + 551_000;
    /// a time after the reactivation, on the stake mask
    const T: u32 = SCRYPT_REACTIVATION_TIME + 3_600 - (SCRYPT_REACTIVATION_TIME + 3_600) % 16;

    /// A proof-of-work block (coinbase only, no signature); with `easy` its nonce is searched until Scrypt meets
    /// `bits`.
    fn pow_block(version: i32, time: u32, bits: u32, easy: bool) -> Block {
        let cb = crate::stake::coinbase(H, time, None).0;
        let mut header = Header { version, prev: Hash256([7; 32]), merkle_root: merkle_root(&[sha256d(&cb)]), time, bits, nonce: 0 };
        while easy && !arcade_chain::pow::meets_target(&arcade_chain::pow::try_pow_hash(arcade_chain::pow::PowAlgo::Scrypt, &header.encode()).unwrap(), bits) {
            header.nonce += 1;
        }
        let mut raw = header.encode().to_vec();
        raw.push(1);
        raw.extend_from_slice(&cb);
        raw.push(0);
        Block::parse_with(&raw, &KOTIA_MAIN.format).unwrap()
    }

    /// A signed staked block on a made-up coin.
    fn pos_block(version: i32) -> Block {
        let sk = k256::ecdsa::SigningKey::from_slice(&[0x11; 32]).unwrap();
        let pk = sk.verifying_key().to_encoded_point(true).as_bytes().to_vec();
        let script = crate::wallet::p2pk(&pk);
        let bits = PosState::genesis().expected_bits(true);
        let b = crate::stake::build(&KOTIA_MAIN, version, Hash256([7; 32]), H, T, bits, &Hash256([9; 32]), 0, 1_000_000_000_000, &script, Some((&sk, &pk)), &[], 0).unwrap();
        Block::parse_with(&b.raw, &KOTIA_MAIN.format).unwrap()
    }

    fn why(r: Result<(), String>) -> String {
        r.unwrap_err()
    }

    #[test]
    fn a_block_is_stored_only_with_its_own_signature() {
        use k256::ecdsa::{signature::hazmat::PrehashSigner, SigningKey};
        let store = |b: &Block, sig: &[u8], after: &[u8]| {
            let raw = Block { sig: Some(sig.to_vec()), extra: after.to_vec(), ..b.clone() }.encode();
            chaind_core::sync::check_raw(&PARAMS, b.id, &raw)
        };
        let b = pos_block(0x2000_0000);
        let sig = b.sig.clone().unwrap();
        store(&b, &sig, &[]).unwrap();
        // by another key; the other S; not DER: a zero before R, a byte too many, a byte too few; none at all
        let s = Signature::from_der(&sig).unwrap();
        let theirs: Signature = SigningKey::from_slice(&[0x22; 32]).unwrap().sign_prehash(&b.id.0).unwrap();
        let theirs = theirs.normalize_s().unwrap_or(theirs).to_der().as_bytes().to_vec();
        let high = Signature::from_scalars(s.r().to_bytes(), (-*s.s()).to_bytes()).unwrap().to_der().as_bytes().to_vec();
        let padded = [&[0x30, sig[1] + 1, 0x02, sig[3] + 1, 0][..], &sig[4..]].concat();
        let long = [&sig[..], &[0]].concat();
        for other in [&theirs[..], &high, &padded, &long, &sig[..sig.len() - 1], &[]] {
            assert!(why(store(&b, other, &[])).contains("bad-block-signature"), "{other:02x?}");
        }
        // something after the block: Block::check_uncovered already refuses it
        assert!(why(store(&b, &sig, &[0])).contains("bytes after"));
        // a proof-of-work block has none
        let w = pow_block(0x2800_0000, T, 0x1e0f_ffff, false);
        store(&w, &[], &[]).unwrap();
        assert!(why(store(&w, &sig, &[])).contains("bad-block-signature"));
        assert!(why(store(&w, &[], &[0])).contains("bytes after"));
    }

    #[test]
    fn a_block_is_later_than_its_parent() {
        let b = pos_block(0x2000_0000);
        let after = |pos: u32, pow: u32| {
            let mut s = PosState::genesis();
            s.pos[0] = Some(Seen { bits: 0x1e0f_ffff, time: pos });
            s.pow[0] = Some(Seen { bits: 0x1e0f_ffff, time: pow });
            why(s.check(&KOTIA_MAIN, &b, H, None, true))
        };
        for (pos, pow) in [(T, T - 16), (T - 16, T), (T + 16, T - 16), (T - 16, T + 1)] {
            assert!(after(pos, pow).contains("time-too-old"), "{pos} {pow}");
        }
        // a second later is enough: on to the kernel, which is missing here
        assert!(after(T - 1, T - 1).contains("bad-cs-kernel"));
    }

    #[test]
    fn scrypt_comes_back_by_the_parents_median_time_above_the_last_pow_height() {
        assert!(!scrypt_reactivated(LAST_POW_BLOCK, SCRYPT_REACTIVATION_TIME + 1_000));
        assert!(!scrypt_reactivated(LAST_POW_BLOCK + 1, SCRYPT_REACTIVATION_TIME - 1));
        assert!(scrypt_reactivated(LAST_POW_BLOCK + 1, SCRYPT_REACTIVATION_TIME));
        assert!(scrypt_reactivated(H, SCRYPT_REACTIVATION_TIME + 1));
    }

    #[test]
    fn proof_of_work_above_the_last_pow_height_only_after_the_reactivation() {
        let s = PosState::genesis();
        let b = pow_block(0x2800_0000, T, 0x1e0f_ffff, false);
        assert!(why(s.check(&KOTIA_MAIN, &b, H, None, false)).contains("bad-pow-height"));
        // reactivated: on to the work, which nonce 0 does not meet at the limit
        assert!(why(s.check(&KOTIA_MAIN, &b, H, None, true)).contains("high-hash"));
    }

    #[test]
    fn after_the_reactivation_bit_27_marks_proof_of_work_and_never_a_stake() {
        let s = PosState::genesis();
        let b = pow_block(0x2000_0000, T, 0x1e0f_ffff, false);
        assert!(why(s.check(&KOTIA_MAIN, &b, H, None, true)).contains("bad-proof-type"));
        let p = pos_block(0x2800_0000);
        assert!(why(s.check(&KOTIA_MAIN, &p, H, None, true)).contains("bad-proof-type"));
        // without the bit the stake passes type, times and signature and only lacks its kernel here
        let p = pos_block(0x2000_0000);
        assert!(why(s.check(&KOTIA_MAIN, &p, H, None, true)).contains("bad-cs-kernel"));
        // before the reactivation the bit says nothing (the stake goes as far)
        let p = pos_block(0x2800_0000);
        assert!(why(s.check(&KOTIA_MAIN, &p, H, None, false)).contains("bad-cs-kernel"));
    }

    #[test]
    fn a_proof_of_work_block_needs_no_stake_mask_but_its_scrypt_and_its_own_difficulty() {
        let s = PosState::genesis();
        // easy bits so the nonce is found: time off the mask, Scrypt met, no signature; then the PoW difficulty
        let b = pow_block(0x2800_0000, T + 3, 0x207f_ffff, true);
        let e = why(s.check(&KOTIA_MAIN, &b, H, None, true));
        assert!(e.contains("bad-diffbits") && e.contains("expected 1e0fffff"), "{e}");
    }

    #[test]
    fn the_pow_difficulty_goes_on_from_the_last_two_pow_blocks() {
        let mut s = PosState::genesis();
        s.pow = [Some(Seen { bits: 0x1d0f_ffff, time: 1_000_120 }), Some(Seen { bits: 0x1d0f_ffff, time: 1_000_000 })];
        s.pos = [Some(Seen { bits: 0x1c00_ffff, time: 2_000_000 }), Some(Seen { bits: 0x1c00_ffff, time: 1_999_000 })];
        assert_eq!(s.expected_bits(false), kotia_pos::next_bits(0x1d0f_ffff, 1_000_120, 1_000_000));
        // a PoW block moves only the PoW slots
        let b = pow_block(0x2800_0000, T, 0x1d0f_ffff, false);
        let before = s.pos;
        assert!(!s.step(&b));
        assert_eq!(s.pos, before);
        assert_eq!(s.pow[0], Some(Seen { bits: 0x1d0f_ffff, time: T }));
    }
}
