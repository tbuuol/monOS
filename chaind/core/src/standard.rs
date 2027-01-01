//! What a chain's own nodes ask of a transaction before they pass it on, besides the rules a block has to keep: Bitcoin
//! Core 32 (policy/policy.cpp, policy/truc_policy.cpp) and Litecoin Core 24 (the same file, based on Bitcoin Core 24, and
//! mweb/mweb_policy.cpp). Until 2027-01-01 none of it was asked here, so the mempool could take what nobody else relays.
//! The values are the chain's own (`ChainModule::policy`); a chain that names none is asked nothing of this.

use crate::mempool::Coin;
use arcade_chain::sigops::{get_op, is_p2sh, last_push, sig_op_count, witness_program};
use arcade_chain::Tx;

/// What a chain's nodes ask for (None in the module: nothing but the block's rules, as before)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    /// IsStandardTx, the inputs' and the witness' standardness: the nodes of a test network may leave them out (Litecoin's)
    pub standard: bool,
    /// TX_MAX_STANDARD_VERSION
    pub max_version: i32,
    /// MIN_STANDARD_TX_NONWITNESS_SIZE
    pub min_size: usize,
    /// DUST_RELAY_TX_FEE, for 1000 bytes
    pub dust_per_kb: u64,
    /// MAX_TX_LEGACY_SIGOPS: signature operations outside the witness, where they are run (BIP54)
    pub legacy_sigops: Option<u32>,
    /// Pay-to-anchor is known: its outputs may be spent
    pub anchor: bool,
    /// Transactions of version 3 wait in pairs at most (TRUC, BIP431)
    pub truc: bool,
    /// A transaction that pays more takes the place of those that spend the same coins, with at least so much more for its
    /// own 1000 vbytes (DEFAULT_INCREMENTAL_RELAY_FEE). None: the first one stays.
    pub replace: Option<u64>,
    /// Groups of transactions that hang together instead of chains of 25: (how many, their vbytes) at most
    pub cluster: Option<(usize, u64)>,
    /// MWEB outputs nobody may spend (Litecoin, GetFrozenMWEBOutputIDs)
    pub frozen: &'static [[u8; 32]],
}

/// MAX_OP_RETURN_RELAY: the scripts of all data outputs together
pub const MAX_DATA: usize = 100_000;
/// MAX_STANDARD_TX_SIGOPS_COST (a fifth of a block's)
pub const MAX_SIGOPS_COST: u64 = 16_000;
const MAX_SCRIPTSIG: usize = 1_650;
const MAX_P2SH_SIGOPS: u32 = 15;
/// MWEB::MAX_PEGOUT_OP_RETURN_RELAY
const MAX_PEGOUT_DATA: usize = 83;

/// STANDARD_SCRIPT_VERIFY_FLAGS without those a block has too, as Core's interpreter numbers them: STRICTENC, LOW_S,
/// MINIMALDATA, DISCOURAGE_UPGRADABLE_NOPS, CLEANSTACK, DISCOURAGE_UPGRADABLE_WITNESS_PROGRAM, MINIMALIF, NULLFAIL,
/// WITNESS_PUBKEYTYPE, CONST_SCRIPTCODE, DISCOURAGE_UPGRADABLE_TAPROOT_VERSION, DISCOURAGE_OP_SUCCESS,
/// DISCOURAGE_UPGRADABLE_PUBKEYTYPE. Bitcoin Core 32 and Litecoin Core 24 have the same.
pub const SCRIPT_FLAGS: u32 = 1 << 1 | 1 << 3 | 1 << 6 | 1 << 7 | 1 << 8 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 15 | 1 << 16 | 1 << 18 | 1 << 19 | 1 << 20;

/// What an output script is (script/solver.cpp)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    PubKey,
    PubKeyHash,
    ScriptHash,
    /// so many signatures of so many keys
    Multisig(u8, u8),
    Data,
    WitnessV0,
    Taproot,
    Anchor,
    /// a witness program nothing is known about yet
    WitnessUnknown,
    Other,
}

/// CPubKey::ValidSize
fn key(d: &[u8]) -> bool {
    matches!((d.first(), d.len()), (Some(2 | 3), 33) | (Some(4 | 6 | 7), 65))
}

/// GetScriptNumber for the numbers of a multisig script: OP_1 to OP_16, or 17 to 20 pushed as the one byte they are
fn number(op: u8, data: &[u8]) -> Option<u8> {
    match op {
        0x51..=0x60 => Some(op - 0x50),
        1 if (17..=20).contains(&data[0]) => Some(data[0]),
        _ => None,
    }
}

fn multisig(s: &[u8]) -> Option<(u8, u8)> {
    if s.last() != Some(&0xae) {
        return None;
    }
    let mut pc = 0;
    let (op, data) = get_op(s, &mut pc)?;
    let m = number(op, data)?;
    let mut keys = 0u32;
    let (op, data) = loop {
        let (op, data) = get_op(s, &mut pc)?;
        if !key(data) {
            break (op, data);
        }
        keys += 1;
    };
    let n = number(op, data)?;
    (n >= m && u32::from(n) == keys && pc + 1 == s.len()).then_some((m, n))
}

/// CScript::IsPushOnly
pub fn push_only(s: &[u8]) -> bool {
    let mut pc = 0;
    while pc < s.len() {
        match get_op(s, &mut pc) {
            Some((op, _)) if op <= 0x60 => {}
            _ => return false,
        }
    }
    true
}

pub fn kind(s: &[u8]) -> Kind {
    if is_p2sh(s) {
        return Kind::ScriptHash;
    }
    if let Some((v, p)) = witness_program(s) {
        return match (v, p.len()) {
            (0, 20 | 32) => Kind::WitnessV0,
            (0, _) => Kind::Other,
            (1, 32) => Kind::Taproot,
            (1, 2) if p == [0x4e, 0x73] => Kind::Anchor,
            _ => Kind::WitnessUnknown,
        };
    }
    if s.first() == Some(&0x6a) && push_only(&s[1..]) {
        return Kind::Data;
    }
    if matches!(s.len(), 35 | 67) && s[0] as usize + 2 == s.len() && s[s.len() - 1] == 0xac && key(&s[1..s.len() - 1]) {
        return Kind::PubKey;
    }
    if s.len() == 25 && s[..3] == [0x76, 0xa9, 20] && s[23..] == [0x88, 0xac] {
        return Kind::PubKeyHash;
    }
    multisig(s).map_or(Kind::Other, |(m, n)| Kind::Multisig(m, n))
}

/// IsStandard: may such an output be made? Multisig scripts up to 3 keys.
fn may_be_paid(s: &[u8]) -> Result<Kind, String> {
    match kind(s) {
        Kind::Other => Err("scriptpubkey".into()),
        Kind::Multisig(_, n) if n > 3 => Err("scriptpubkey".into()),
        k => Ok(k),
    }
}

/// GetDustThreshold: an output worth less costs more to spend than it is worth
pub fn dust(script: &[u8], per_kb: u64) -> u64 {
    // IsUnspendable: OP_RETURN first, or longer than a script may be
    if script.first() == Some(&0x6a) || script.len() > 10_000 {
        return 0;
    }
    let len = script.len();
    let out = 8 + if len < 0xfd { 1 } else { 3 } + len;
    let spend = if witness_program(script).is_some() { 67 } else { 148 };
    ((out + spend) as u64 * per_kb).div_ceil(1000)
}

/// IsStandardTx without the weight (the mempool asks for that on every chain). `pegouts`: what an MWEB part pays out.
pub fn outputs_and_form(p: &Policy, tx: &Tx, pegouts: &[(u64, Vec<u8>)]) -> Result<(), String> {
    if tx.version < 1 || tx.version > p.max_version {
        return Err("version".into());
    }
    for i in &tx.inputs {
        if i.script_sig.len() > MAX_SCRIPTSIG {
            return Err("scriptsig-size".into());
        }
        if !push_only(&i.script_sig) {
            return Err("scriptsig-not-pushonly".into());
        }
    }
    let (mut left, mut datas, mut pegout_data) = (MAX_DATA, 0, false);
    for o in &tx.outputs {
        if may_be_paid(&o.script_pubkey)? == Kind::Data {
            left = left.checked_sub(o.script_pubkey.len()).ok_or("datacarrier")?;
            datas += 1;
        } else if o.value < dust(&o.script_pubkey, p.dust_per_kb) {
            // (Bitcoin Core 32 takes one such output if the transaction pays no fee at all, in a package with the one that
            // spends it; packages are not taken here)
            return Err("dust".into());
        }
    }
    for (value, script) in pegouts {
        if may_be_paid(script)? == Kind::Data {
            if script.len() > MAX_PEGOUT_DATA {
                return Err("scriptpubkey".into());
            }
            datas += 1;
            pegout_data = true;
        } else if *value < dust(script, p.dust_per_kb) {
            return Err("dust".into());
        }
    }
    if pegout_data && datas > 1 {
        return Err("multi-op-return".into());
    }
    Ok(())
}

/// The last thing a script of pushes leaves on the stack (EvalScript of a scriptSig); None: nothing, or it does not run
fn redeem(script_sig: &[u8]) -> Option<&[u8]> {
    let mut pc = 0;
    while pc < script_sig.len() {
        let (op, data) = get_op(script_sig, &mut pc)?;
        // OP_RESERVED does not run, and nothing on the stack is longer than 520 bytes
        if op == 0x50 || data.len() > 520 {
            return None;
        }
    }
    if script_sig.is_empty() { None } else { last_push(script_sig) }
}

/// ValidateInputsStandardness (Litecoin: AreInputsStandard) and IsWitnessStandard
pub fn inputs(p: &Policy, tx: &Tx, spent: &[Coin]) -> Result<(), String> {
    const INPUTS: &str = "bad-txns-nonstandard-inputs";
    const WITNESS: &str = "bad-witness-nonstandard";
    if let Some(max) = p.legacy_sigops {
        let n: u64 = tx.inputs.iter().zip(spent).map(|(i, c)| {
            let own = if is_p2sh(&c.script) { arcade_chain::sigops::p2sh_sig_op_count(&i.script_sig) } else { sig_op_count(&c.script, true) };
            u64::from(sig_op_count(&i.script_sig, true)) + u64::from(own)
        }).sum();
        if n > u64::from(max) {
            return Err(format!("{INPUTS}, non-witness sigops exceed bip54 limit"));
        }
    }
    for (n, (i, c)) in tx.inputs.iter().zip(spent).enumerate() {
        match kind(&c.script) {
            Kind::Other => return Err(format!("{INPUTS}, input {n} script unknown")),
            Kind::WitnessUnknown => return Err(format!("{INPUTS}, input {n} witness program is undefined")),
            Kind::Anchor if !p.anchor => return Err(format!("{INPUTS}, input {n} witness program is undefined")),
            Kind::ScriptHash => {
                let r = redeem(&i.script_sig).ok_or_else(|| format!("{INPUTS}, input {n} P2SH redeemscript missing"))?;
                if sig_op_count(r, true) > MAX_P2SH_SIGOPS {
                    return Err(format!("{INPUTS}, p2sh redeemscript sigops exceed limit (input {n})"));
                }
            }
            _ => {}
        }
    }
    for (i, c) in tx.inputs.iter().zip(spent) {
        let w = &i.witness;
        let Some(last) = w.last() else { continue };
        if kind(&c.script) == Kind::Anchor {
            return Err(WITNESS.into());
        }
        let p2sh = is_p2sh(&c.script);
        let script = if p2sh { redeem(&i.script_sig).ok_or(WITNESS)? } else { &c.script[..] };
        let (v, prog) = witness_program(script).ok_or(WITNESS)?;
        let items = match (v, prog.len()) {
            (0, 32) => {
                if w.len() - 1 > 100 || last.len() > 3_600 {
                    return Err(WITNESS.into());
                }
                &w[..w.len() - 1]
            }
            (1, 32) if !p2sh && w.len() >= 2 => {
                // an annex, or an empty control block
                if last.is_empty() || last[0] == 0x50 {
                    return Err(WITNESS.into());
                }
                if last[0] & 0xfe == 0xc0 { &w[..w.len() - 2] } else { &[] }
            }
            _ => &[],
        };
        if items.iter().any(|x| x.len() > 80) {
            return Err(WITNESS.into());
        }
    }
    Ok(())
}

// ---- the order in which what hangs together would be mined ----

/// Fees and size (weight) of transactions that go into a block together
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub fee: u64,
    pub size: u64,
}

impl Chunk {
    /// Its rate against another's, exact
    pub fn rate(&self, o: &Chunk) -> std::cmp::Ordering {
        (u128::from(self.fee) * u128::from(o.size)).cmp(&(u128::from(o.fee) * u128::from(self.size)))
    }
}

/// One group of transactions, `parents[i]`: what i builds on in it. In the order they would be mined, cut into chunks: each
/// pays less than the one before it. Like a block template before Core 31: again and again the transaction goes next that
/// pays best together with all it still needs. (Core 31 searches for the best order; in groups that branch a lot its first
/// chunks may pay a little more.)
pub fn chunks(txs: &[Chunk], parents: &[Vec<usize>]) -> Vec<(Chunk, Vec<usize>)> {
    let mut left: Vec<bool> = vec![true; txs.len()];
    let mut out: Vec<(Chunk, Vec<usize>)> = Vec::new();
    for _ in 0..txs.len() {
        let mut best: Option<(Chunk, Vec<usize>)> = None;
        for i in (0..txs.len()).filter(|i| left[*i]) {
            let (mut set, mut sum) = (vec![i], txs[i]);
            let mut at = 0;
            while at < set.len() {
                for &q in &parents[set[at]] {
                    if left[q] && !set.contains(&q) {
                        set.push(q);
                        sum = Chunk { fee: sum.fee + txs[q].fee, size: sum.size + txs[q].size };
                    }
                }
                at += 1;
            }
            if best.as_ref().is_none_or(|b| sum.rate(&b.0).is_gt()) {
                best = Some((sum, set));
            }
        }
        let Some(mut next) = best else { break };
        for i in &next.1 {
            left[*i] = false;
        }
        // what pays at least as well as the one before it is mined with it
        while let Some(before) = out.last() {
            if next.0.rate(&before.0).is_lt() {
                break;
            }
            let (c, mut ids) = out.pop().unwrap();
            ids.append(&mut next.1);
            next = (Chunk { fee: c.fee + next.0.fee, size: c.size + next.0.size }, ids);
        }
        out.push(next);
    }
    out
}

/// CompareChunks: is `new` better for whoever mines than `old`, at no size worse and at one better? Both as [`chunks`]
/// gives them, of several groups too.
pub fn improves(old: &[Chunk], new: &[Chunk]) -> bool {
    let line = |c: &[Chunk]| {
        let mut c = c.to_vec();
        c.sort_by(|a, b| b.rate(a));
        let mut at = Chunk { fee: 0, size: 0 };
        let mut points = vec![at];
        for x in c {
            at = Chunk { fee: at.fee + x.fee, size: at.size + x.size };
            points.push(at);
        }
        points
    };
    // what a miner gets for the first `size`, as a fraction; past its end a line stays flat
    let value = |l: &[Chunk], size: u64| -> (i128, i128) {
        match l.windows(2).find(|w| size <= w[1].size && w[1].size > w[0].size) {
            Some(w) => {
                let (run, rise) = (i128::from(w[1].size - w[0].size), i128::from(w[1].fee) - i128::from(w[0].fee));
                (i128::from(w[0].fee) * run + rise * i128::from(size - w[0].size), run)
            }
            None => (i128::from(l.last().map_or(0, |p| p.fee)), 1),
        }
    };
    let (old, new) = (line(old), line(new));
    let mut better = false;
    for size in old.iter().chain(&new).map(|p| p.size) {
        let (a, b) = (value(&old, size), value(&new, size));
        match (b.0 * a.1).cmp(&(a.0 * b.1)) {
            std::cmp::Ordering::Less => return false,
            std::cmp::Ordering::Greater => better = true,
            std::cmp::Ordering::Equal => {}
        }
    }
    better
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::{Hash256, OutPoint, TxIn, TxOut};

    const BTC: Policy = Policy { standard: true, max_version: 3, min_size: 65, dust_per_kb: 3_000, legacy_sigops: Some(2_500), anchor: true, truc: true, replace: Some(100), cluster: Some((64, 101_000)), frozen: &[] };
    const LTC: Policy = Policy { max_version: 2, min_size: 82, dust_per_kb: 30_000, legacy_sigops: None, anchor: false, truc: false, replace: None, cluster: None, ..BTC };

    fn wpkh() -> Vec<u8> {
        [&[0, 20][..], &[7; 20]].concat()
    }

    fn tx(version: i32, sigs: Vec<(Vec<u8>, Vec<Vec<u8>>)>, outs: Vec<(u64, Vec<u8>)>) -> Tx {
        Tx {
            version,
            time: None,
            inputs: sigs.into_iter().map(|(script_sig, witness)| TxIn { prevout: OutPoint { txid: Hash256([1; 32]), vout: 0 }, script_sig, sequence: u32::MAX, witness }).collect(),
            outputs: outs.into_iter().map(|(value, script_pubkey)| TxOut { value, script_pubkey }).collect(),
            lock_time: 0,
            txid: Hash256::ZERO,
            raw: vec![],
            hogex: false,
        }
    }

    fn coin(script: Vec<u8>) -> Coin {
        Coin { value: 1, height: 1, coinbase: false, pegout: false, script }
    }

    fn multi(m: u8, n: u8) -> Vec<u8> {
        let num = |x: u8| if x > 16 { vec![1, x] } else { vec![0x50 + x] };
        [num(m), (0..n).flat_map(|k| [&[33, 2][..], &[k; 32]].concat()).collect(), num(n), vec![0xae]].concat()
    }

    #[test]
    fn what_an_output_is() {
        let k33 = [&[33, 3][..], &[9; 32], &[0xac]].concat();
        for (s, want) in [
            (k33.clone(), Kind::PubKey),
            ([&[33, 5][..], &[9; 32], &[0xac]].concat(), Kind::Other),
            ([&[65, 4][..], &[9; 64], &[0xac]].concat(), Kind::PubKey),
            ([&[0x76, 0xa9, 20][..], &[1; 20], &[0x88, 0xac]].concat(), Kind::PubKeyHash),
            ([&[0xa9, 20][..], &[1; 20], &[0x87]].concat(), Kind::ScriptHash),
            (wpkh(), Kind::WitnessV0),
            ([&[0, 32][..], &[7; 32]].concat(), Kind::WitnessV0),
            ([&[0, 21][..], &[7; 21]].concat(), Kind::Other),
            ([&[0x51, 32][..], &[7; 32]].concat(), Kind::Taproot),
            (vec![0x51, 2, 0x4e, 0x73], Kind::Anchor),
            (vec![0x51, 2, 0x4e, 0x74], Kind::WitnessUnknown),
            // an MWEB peg-in: witness version 9
            ([&[0x59, 32][..], &[7; 32]].concat(), Kind::WitnessUnknown),
            (vec![0x6a], Kind::Data),
            (vec![0x6a, 2, 1, 2, 0x51], Kind::Data),
            (vec![0x6a, 2, 1], Kind::Other),
            (vec![0x6a, 0xac], Kind::Other),
            (multi(1, 3), Kind::Multisig(1, 3)),
            (multi(2, 17), Kind::Multisig(2, 17)),
            (multi(3, 2), Kind::Other),
            (vec![0x51], Kind::Other),
            (vec![], Kind::Other),
        ] {
            assert_eq!(kind(&s), want, "{s:02x?}");
        }
    }

    /// The numbers of Core's own tests (transaction_tests.cpp, test_IsStandard): 546 and 294 on Bitcoin, ten times as much
    /// on Litecoin
    #[test]
    fn dust_is_what_core_says() {
        let pkh = [&[0x76, 0xa9, 20][..], &[1; 20], &[0x88, 0xac]].concat();
        assert_eq!((dust(&pkh, 3_000), dust(&wpkh(), 3_000)), (546, 294));
        assert_eq!((dust(&pkh, 30_000), dust(&wpkh(), 30_000)), (5_460, 2_940));
        assert_eq!(dust(&[&[0x51, 32][..], &[7; 32]].concat(), 3_000), 330);
        assert_eq!(dust(&[0x51, 2, 0x4e, 0x73], 3_000), 240);
        assert_eq!(dust(&[0x6a, 1, 1], 3_000), 0);
    }

    #[test]
    fn a_transaction_nobody_relays_is_named() {
        let ok = || vec![(vec![1, 5], vec![])];
        let pay = || (1_000, wpkh());
        let why = |p: &Policy, t: &Tx| outputs_and_form(p, t, &[]).err().unwrap_or_default();
        assert_eq!(why(&BTC, &tx(2, ok(), vec![pay()])), "");
        assert_eq!((why(&BTC, &tx(3, ok(), vec![pay()])), why(&LTC, &tx(3, ok(), vec![(9_000, wpkh())]))), (String::new(), "version".into()));
        assert_eq!((why(&BTC, &tx(0, ok(), vec![pay()])), why(&BTC, &tx(4, ok(), vec![pay()]))), ("version".into(), "version".into()));
        let big = [&[0x4d, 0x72, 0x06][..], &[1; 1_650]].concat();
        assert_eq!(why(&BTC, &tx(2, vec![(big[3..].to_vec(), vec![])], vec![pay()])), "");
        assert_eq!(why(&BTC, &tx(2, vec![(big, vec![])], vec![pay()])), "scriptsig-size");
        assert_eq!(why(&BTC, &tx(2, vec![(vec![0xac], vec![])], vec![pay()])), "scriptsig-not-pushonly");
        assert_eq!(why(&BTC, &tx(2, ok(), vec![(1_000, vec![0x51])])), "scriptpubkey");
        assert_eq!((why(&BTC, &tx(2, ok(), vec![(9_000, multi(1, 3))])), why(&BTC, &tx(2, ok(), vec![(9_000, multi(1, 4))]))), (String::new(), "scriptpubkey".into()));
        assert_eq!((why(&BTC, &tx(2, ok(), vec![(294, wpkh())])), why(&BTC, &tx(2, ok(), vec![(293, wpkh())]))), (String::new(), "dust".into()));
        assert_eq!((why(&LTC, &tx(2, ok(), vec![(2_940, wpkh())])), why(&LTC, &tx(2, ok(), vec![(2_939, wpkh())]))), (String::new(), "dust".into()));
        // data: several outputs, 100,000 bytes of script together
        let data = |n: usize| (0, [&[0x6a, 0x4e][..], &(n as u32).to_le_bytes(), &vec![1; n]].concat());
        assert_eq!(why(&BTC, &tx(2, ok(), vec![data(60_000), data(39_988)])), "");
        assert_eq!(why(&BTC, &tx(2, ok(), vec![data(60_000), data(39_989)])), "datacarrier");
    }

    /// MWEB peg-outs (Litecoin Core 24, policy.cpp check_output)
    #[test]
    fn a_pegout_keeps_to_the_old_data_limit() {
        let none = tx(2, vec![], vec![]);
        let why = |outs: &[(u64, Vec<u8>)], t: &Tx| outputs_and_form(&LTC, t, outs).err().unwrap_or_default();
        assert_eq!((why(&[(2_940, wpkh())], &none), why(&[(2_939, wpkh())], &none), why(&[(9_000, vec![0x51])], &none)), (String::new(), "dust".into(), "scriptpubkey".into()));
        let data = |n: usize| (0, [&[0x6a, 0x4c, n as u8][..], &vec![1; n]].concat());
        assert_eq!((why(&[data(80)], &none), why(&[data(81)], &none), why(&[data(10), data(10)], &none)), (String::new(), "scriptpubkey".into(), "multi-op-return".into()));
        let own = tx(2, vec![], vec![data(200)]);
        assert_eq!((why(&[], &own), why(&[data(10)], &own)), (String::new(), "multi-op-return".into()));
    }

    #[test]
    fn what_is_spent_and_how() {
        let why = |p: &Policy, sig: Vec<u8>, wit: Vec<Vec<u8>>, script: Vec<u8>| inputs(p, &tx(2, vec![(sig, wit)], vec![]), &[coin(script)]).err().unwrap_or_default();
        let sh = || [&[0xa9, 20][..], &[1; 20], &[0x87]].concat();
        let (wsh, tr) = ([&[0, 32][..], &[7; 32]].concat(), [&[0x51, 32][..], &[7; 32]].concat());
        assert_eq!(why(&BTC, vec![], vec![vec![1; 71], vec![2; 33]], wpkh()), "");
        assert!(why(&BTC, vec![], vec![], vec![0x51]).contains("script unknown"));
        assert!(why(&BTC, vec![], vec![], vec![0x52, 2, 1, 1]).contains("undefined"));
        let anchor = vec![0x51, 2, 0x4e, 0x73];
        assert_eq!((why(&BTC, vec![], vec![], anchor.clone()), why(&LTC, vec![], vec![], anchor.clone()).contains("undefined")), (String::new(), true));
        assert_eq!(why(&BTC, vec![], vec![vec![1]], anchor), "bad-witness-nonstandard");
        // P2SH: its script has to be there, with 15 signature operations at most
        assert!(why(&BTC, vec![], vec![], sh()).contains("missing"));
        assert_eq!((why(&BTC, [&[15][..], &[0xac; 15]].concat(), vec![], sh()), why(&BTC, [&[16][..], &[0xac; 16]].concat(), vec![], sh()).contains("exceed limit")), (String::new(), true));
        // P2WSH: 100 items of 80 bytes, a script of 3,600
        let w = |n: usize, item: usize, script: usize| [vec![vec![1; item]; n], vec![vec![1; script]]].concat();
        assert_eq!(why(&BTC, vec![], w(100, 80, 3_600), wsh.clone()), "");
        for bad in [w(101, 80, 3_600), w(100, 81, 3_600), w(100, 80, 3_601)] {
            assert_eq!(why(&BTC, vec![], bad, wsh.clone()), "bad-witness-nonstandard");
        }
        // the same in P2SH
        assert_eq!(why(&BTC, [&[34][..], &wsh].concat(), w(1, 81, 9), sh()), "bad-witness-nonstandard");
        // Taproot: one signature; a script of any size (an inscription) with items up to 80 bytes; no annex
        let cb = [&[0xc1][..], &[3; 32]].concat();
        assert_eq!(why(&BTC, vec![], vec![vec![1; 64]], tr.clone()), "");
        assert_eq!(why(&BTC, vec![], vec![vec![1; 64], vec![9; 300_000], cb.clone()], tr.clone()), "");
        assert_eq!(why(&BTC, vec![], vec![vec![1; 81], vec![9; 30], cb], tr.clone()), "bad-witness-nonstandard");
        assert_eq!(why(&BTC, vec![], vec![vec![1; 64], vec![0x50, 1]], tr), "bad-witness-nonstandard");
        // a witness where none belongs
        assert_eq!(why(&BTC, vec![], vec![vec![1]], multi(1, 1)), "bad-witness-nonstandard");
    }

    /// BIP54: what the spent script runs counts, a bare multisig its keys
    #[test]
    fn legacy_sigops_are_counted_where_they_run() {
        let many = |n: usize| (tx(2, vec![(vec![], vec![]); n], vec![]), vec![coin(multi(1, 20)); n]);
        let (t, c) = many(125);
        inputs(&BTC, &t, &c).unwrap();
        let (t, c) = many(126);
        assert!(inputs(&BTC, &t, &c).unwrap_err().contains("bip54"));
        inputs(&LTC, &t, &c).unwrap();
    }

    fn c(fee: u64, size: u64) -> Chunk {
        Chunk { fee, size }
    }

    #[test]
    fn a_child_that_pays_brings_its_parent_along() {
        // alone; a child pays for its parent; a child that pays less comes after it
        assert_eq!(chunks(&[c(5, 10)], &[vec![]]), [(c(5, 10), vec![0])]);
        assert_eq!(chunks(&[c(1, 10), c(30, 10)], &[vec![], vec![0]]).iter().map(|x| x.0).collect::<Vec<_>>(), [c(31, 20)]);
        assert_eq!(chunks(&[c(30, 10), c(1, 10)], &[vec![], vec![0]]).iter().map(|x| x.0).collect::<Vec<_>>(), [c(30, 10), c(1, 10)]);
        // one parent, two children: the better one goes with it, the other after them
        let got = chunks(&[c(1, 10), c(9, 10), c(50, 10)], &[vec![], vec![0], vec![0]]);
        assert_eq!(got.iter().map(|x| x.0).collect::<Vec<_>>(), [c(51, 20), c(9, 10)]);
        assert_eq!(got[1].1, [1]);
        // every one is in exactly one chunk, and each chunk pays less than the one before
        let txs: Vec<Chunk> = (0..40u64).map(|i| c(1 + i * 7919 % 97, 10 + i * 31 % 50)).collect();
        let parents: Vec<Vec<usize>> = (0..40usize).map(|i| if i < 3 { vec![] } else { vec![i / 2, i - 3] }).collect();
        let got = chunks(&txs, &parents);
        let mut ids: Vec<usize> = got.iter().flat_map(|x| x.1.clone()).collect();
        for (at, i) in ids.iter().enumerate() {
            assert!(parents[*i].iter().all(|p| ids[..at].contains(p)) || got.iter().any(|x| x.1.contains(i) && parents[*i].iter().all(|p| x.1.contains(p) || ids[..at].contains(p))), "{i} before its parents");
        }
        ids.sort_unstable();
        assert_eq!(ids, (0..40).collect::<Vec<_>>());
        assert!(got.windows(2).all(|w| w[1].0.rate(&w[0].0).is_lt()));
    }

    #[test]
    fn a_better_line_is_better_everywhere() {
        assert!(improves(&[c(10, 10)], &[c(11, 10)]));
        assert!(!improves(&[c(10, 10)], &[c(10, 10)]), "the same is no better");
        assert!(improves(&[c(10, 10)], &[c(10, 9)]), "the same fee for less");
        // more fee in all, but a lower rate at the start
        assert!(!improves(&[c(10, 10)], &[c(15, 30)]));
        // one replaces two: of them the small one paid well
        assert!(!improves(&[c(50, 10), c(1, 100)], &[c(60, 100)]));
        assert!(improves(&[c(5, 10), c(1, 100)], &[c(60, 100)]));
        // the order they are given in says nothing; a tail stays flat
        assert!(improves(&[c(1, 10), c(20, 10)], &[c(30, 10)]));
        assert!(!improves(&[], &[]) && improves(&[], &[c(1, 1)]));
    }
}
