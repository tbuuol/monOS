//! The numbers of Kotia's network. The live program has those of the main network and no others. With the cargo feature
//! `regtest` the module is built for the test chain of Kotia Core 28 instead, so that both programs can run against each
//! other on one machine: `-regtest -testlowdifficulty`, and `-vbparams=newaddresses:0:9223372036854775807` to let the
//! blocks decide there too.

use crate::switch::Vote;
use arcade_chain::params::{ChainParams, KOTIA_MAIN};

pub use network::*;

/// The Base58 version byte of `Q...` addresses, on every network
pub const Q_VERSION: u8 = 58;

#[cfg(not(feature = "regtest"))]
mod network {
    use super::*;

    pub const LAST_POW_BLOCK: u32 = 1_000_000;
    /// Kotia 1.1.0 (powpos2027): Scrypt proof of work is back above LAST_POW_BLOCK once the median time past of the
    /// parent reaches this (nScryptReactivationTime, 2027-01-01 00:01:00 UTC); proof of work and stake then mix again.
    pub const SCRYPT_REACTIVATION_TIME: u32 = 1_798_761_660;
    /// The last two mined blocks before that. Only a body says what a block up to LAST_POW_BLOCK is, and the first mined
    /// one after the pause goes on with their difficulty. All of this lies under a checkpoint.
    pub const LAST_MINED: [u32; 2] = [999_999, 999_997];
    /// a staked coin must be this deep
    pub const STAKE_MIN_DEPTH: u32 = 20;
    /// no block is taken that lies this many or more below the end of our chain (nMaxReorganizationDepth)
    pub const MAX_REORG: u32 = 500;
    /// the difficulty follows the last two blocks of a kind
    pub const RETARGET: bool = true;
    /// the easiest difficulty of a staked block (posLimit)
    pub const POS_LIMIT_BITS: u32 = 0x1e0f_ffff;
    /// SegWit, Taproot and the `qkot1z...` addresses: at every height that 1,000 divides the last 1,000 staked blocks
    /// are counted, from 2027-01-01 00:00:00 UTC on
    pub const VOTE: Vote = Vote { bit: 3, start_time: 1_798_761_600, window: 1_000, need: 750, wait: 10 };
    /// the first part of the addresses of witness version 0 and 1, and of version 2
    pub const HRP: (&str, &str) = ("kot", "qkot");

    pub static NETWORK: ChainParams = ChainParams {
        // the two that Kotia Core 28 asks
        dns_seeds: &["node1.kotia.cash", "liteworlds.quest"],
        // those of the library, and the block Kotia Core 28.4.0 has its least chain work from; its hash comes from our own
        // chain, every block of which was checked in full (getblockhash, 2026-12-29, tip 1,568,045)
        checkpoints: &[
            (0, "000008e4586479cd9dc5832b262414a60f152381e371cf7940ffe9f5aa4b80a0"),
            (1_000_000, "2599277da8818db0c4b4c8425890932928f7bb9563b2d494099cbf3621ae757b"),
            (1_236_675, "e04666535550d4ba3c02db04f1ebe0ee0180646598e0d73d0a5d3cbafc8dbb65"),
            (1_530_000, "9b1e60d7f896e9a12c45942a4179f453593e5ba765f2ac86a568cde35ba96c54"),
            (1_560_000, "0d9034e4a298800457fc4f96e2a1dacabbb01836ea044985190237a4bd82bbf2"),
            (1_567_000, "88a44637c0001bbeb541abe85f56963331b4798df71ea49af0e59cc42d6d462e"),
        ],
        ..KOTIA_MAIN
    };
}

/// Kotia Core 28 `-regtest -testlowdifficulty` (CRegTestParams), where nothing is worth anything.
#[cfg(feature = "regtest")]
mod network {
    use super::*;
    use arcade_chain::params::{ValueRules, KOTIA_VALUE_RULES};
    use arcade_chain::pow::{PowAlgo, PowRule};

    pub const LAST_POW_BLOCK: u32 = 1_000;
    /// never
    pub const SCRYPT_REACTIVATION_TIME: u32 = u32::MAX;
    pub const LAST_MINED: [u32; 2] = [1_000, 999];
    pub const STAKE_MIN_DEPTH: u32 = 10;
    pub const MAX_REORG: u32 = 50;
    pub const RETARGET: bool = false;
    pub const POS_LIMIT_BITS: u32 = 0x207f_ffff;
    pub const VOTE: Vote = Vote { bit: 3, start_time: 0, window: 144, need: 108, wait: 1 };
    pub const HRP: (&str, &str) = ("kotrt", "qkotrt");

    pub static NETWORK: ChainParams = ChainParams {
        magic: [0x3d, 0xb5, 0x80, 0x06],
        p2p_port: 35714,
        genesis: "0000f268e5ae1e5cc6f2faba70d88d0382e26d438439a61c2f9668daddbc2edf",
        genesis_header: "01000000000000000000000000000000000000000000000000000000000000000000000013154d160a2cca0221b412d99a34545d9ab4c457c81b8d1c1ca526be311c70f0c0af8261ffff001f65260100",
        pow: PowRule::PowThenStake { algo: PowAlgo::Scrypt, last_pow_height: LAST_POW_BLOCK },
        pow_limit_bits: 0x207f_ffff,
        p2pkh_version: 66,
        p2sh_version: 65,
        wif_version: 193,
        dns_seeds: &[],
        fixed_peers: &[],
        checkpoints: &[(0, "0000f268e5ae1e5cc6f2faba70d88d0382e26d438439a61c2f9668daddbc2edf")],
        coinbase_maturity: 10,
        value_rules: Some(ValueRules { maturity: |_| 10, ..KOTIA_VALUE_RULES }),
        index_start: 0,
        ..KOTIA_MAIN
    };
}
