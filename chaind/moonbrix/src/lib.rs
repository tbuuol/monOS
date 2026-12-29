//! MoonBrix inside chaind (spec /state/log/moonbrix-spec.md, plan /state/log/moonbrix-kotia-plan-2026-12-18.md):
//! tbuuol's protocol (github.com/tbuuol/MoonBrix) in a compact form. TLDs with white- or blacklists, IPs in them (with
//! names, which replace the @names), inscriptions of any size, folders and files, properties, encrypted messages,
//! wallet proofs, swap offers, NFTs and a DEX. Commands stand in OP_RETURN outputs or, on chains with Taproot, in a Taproot
//! envelope (which goes first).
//!
//! Its own module, as Omni and Ord: its own database (`<chain dir>/moonbrix.rocks`) and thread. It reads the raw blocks
//! itself (only transactions carrying the marker are parsed further) and finds senders through the chain's txindex.
//!
//! Layout: `wire` field types, `cmd` the commands, `extract` where a command stands in a transaction, `store` the
//! state with its undo, `rules` what a command does (`nft` and `dex` their part of it), `run` blocks in and out, `rpc` the read methods.

pub mod cmd;
pub mod dex;
pub mod extract;
pub mod hook;
pub mod nft;
pub mod rpc;
pub mod rules;
pub mod run;
pub mod store;
#[cfg(test)]
mod tests;
pub mod wire;

/// The chains MoonBrix runs on (user 2026-12-18: Bitcoin, Litecoin, Bitcoin Testnet4, Litecoin Testnet4, Kotia)
#[derive(Debug)]
pub struct Net {
    /// the chain's name in the activation text "MoonBrix on <name> activated"
    pub name: &'static str,
    /// arcade_chain params key
    pub key: &'static str,
    pub params: &'static arcade_chain::params::ChainParams,
    /// the activation also points at the first one ("Mono was here", Kotia)
    pub mono_ref: bool,
    /// seconds per block (target; Kotia as measured): how many blocks a swap offer may live (7 days)
    pub spacing: u32,
    /// blocks the prices of a TLD hold (about a year), then a TLD is free until the protocol owner sets them again (user 2026-12-25)
    pub price_blocks: u32,
    /// data bytes in one OP_RETURN and OP_RETURNs in one transaction when this box builds a command; reading knows no limit.
    /// Kotia as its nodes relay it (user 2026-12-19). Bitcoin 420 (user 2026-12-25): Core relays 100,000 vB from v30 on, 83
    /// before; a Taproot envelope is cheaper from 288 bytes on, but takes two transactions. Litecoin Core: 83, one of them
    pub op_return: (usize, usize),
}

/// "Mono was here": MoonBrix's first activation on Kotia (block 1,236,675)
pub const MONO_TXID: &str = "21a47040f5b7410a93d76c6c877da8725678c50c434344d22b5d1357ec88fd2f";
pub const MONO_HEIGHT: u32 = 1_236_675;
/// what its OP_RETURN starts with: 15 zero bytes, then this text
pub const MONO_TEXT: &[u8] = b"Mono was here";

pub static KOTIA: Net = Net { name: "Kotia", key: "kot", params: &arcade_chain::params::KOTIA_MAIN, mono_ref: true, spacing: 140, price_blocks: 210_240, op_return: (15_000, 6) };
pub static BITCOIN: Net = Net { name: "Bitcoin", key: "btc", params: &arcade_chain::params::BITCOIN_MAIN, mono_ref: false, spacing: 600, price_blocks: 52_560, op_return: (420, 1) };
pub static LITECOIN: Net = Net { name: "Litecoin", key: "ltc", params: &arcade_chain::params::LITECOIN_MAIN, mono_ref: false, spacing: 150, price_blocks: 210_240, op_return: (80, 1) };
pub static BITCOIN_TEST4: Net = Net { name: "Bitcoin Testnet4", key: "btctest", params: &arcade_chain::params::BITCOIN_TEST4, mono_ref: false, spacing: 600, price_blocks: 52_560, op_return: (420, 1) };
pub static LITECOIN_TEST4: Net = Net { name: "Litecoin Testnet4", key: "ltctest", params: &arcade_chain::params::LITECOIN_TEST, mono_ref: false, spacing: 150, price_blocks: 210_240, op_return: (80, 1) };
/// Only for the private regtest of the tests (chaind's btcregtest is never a real network)
pub static BITCOIN_REGTEST: Net = Net { name: "Bitcoin Regtest", key: "btcregtest", params: &arcade_chain::params::BITCOIN_REGTEST, mono_ref: false, spacing: 600, price_blocks: 52_560, op_return: (420, 1) };

/// The params of a coin key in a wallet proof: the chains of arcade_chain, and those MoonBrix itself runs on (Bitcoin
/// Testnet4 and the regtest of the tests are left out of arcade_chain's list)
pub fn coin_params(key: &str) -> Option<&'static arcade_chain::params::ChainParams> {
    arcade_chain::params::by_key(key).or_else(|| net_of(&key.to_ascii_lowercase()).map(|n| n.params))
}

/// The net of a chain's params key, if MoonBrix runs there
pub fn net_of(key: &str) -> Option<&'static Net> {
    [&KOTIA, &BITCOIN, &LITECOIN, &BITCOIN_TEST4, &LITECOIN_TEST4, &BITCOIN_REGTEST].into_iter().find(|n| n.key == key)
}

impl Net {
    pub fn activation_text(&self) -> String {
        format!("MoonBrix on {} activated", self.name)
    }

    pub fn params(&self) -> &'static arcade_chain::params::ChainParams {
        self.params
    }
}
