//! MoonBrix inside chaind (spec /state/log/moonbrix-spec.md, plan /state/log/moonbrix-kotia-plan-2026-12-18.md):
//! tbuuol's protocol (github.com/tbuuol/MoonBrix) in a compact form. TLDs with white- or blacklists, IPs in them (with
//! names, which replace the @names), inscriptions of any size, folders and files, properties, encrypted messages,
//! wallet proofs and swap offers. Commands stand in OP_RETURN outputs or, on chains with Taproot, in a Taproot
//! envelope (which goes first).
//!
//! Its own module, as Omni and Ord: its own database (`<chain dir>/moonbrix.rocks`) and thread. It reads the raw blocks
//! itself (only transactions carrying the marker are parsed further) and finds senders through the chain's txindex.
//!
//! Layout: `wire` field types, `cmd` the commands, `extract` where a command stands in a transaction, `store` the
//! state with its undo, `rules` what a command does, `run` blocks in and out, `rpc` the read methods.

pub mod cmd;
pub mod extract;
pub mod rpc;
pub mod rules;
pub mod run;
pub mod store;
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
    /// the first block searched for the activation: none can stand before the protocol was written (2026-12-18)
    pub floor: u32,
    /// seconds per block (target; Kotia as measured): how many blocks a swap offer may live (7 days)
    pub spacing: u32,
}

/// "Mono was here": MoonBrix's first activation on Kotia (block 1,236,675)
pub const MONO_TXID: &str = "21a47040f5b7410a93d76c6c877da8725678c50c434344d22b5d1357ec88fd2f";
pub const MONO_HEIGHT: u32 = 1_236_675;
/// what its OP_RETURN starts with: 15 zero bytes, then this text
pub const MONO_TEXT: &[u8] = b"Mono was here";

pub static KOTIA: Net = Net { name: "Kotia", key: "kot", params: &arcade_chain::params::KOTIA_MAIN, mono_ref: true, floor: 1_561_000, spacing: 140 };
pub static BITCOIN: Net = Net { name: "Bitcoin", key: "btc", params: &arcade_chain::params::BITCOIN_MAIN, mono_ref: false, floor: 950_000, spacing: 600 };
pub static LITECOIN: Net = Net { name: "Litecoin", key: "ltc", params: &arcade_chain::params::LITECOIN_MAIN, mono_ref: false, floor: 3_232_000, spacing: 150 };
pub static BITCOIN_TEST4: Net = Net { name: "Bitcoin Testnet4", key: "btctest", params: &arcade_chain::params::BITCOIN_TEST4, mono_ref: false, floor: 167_000, spacing: 600 };
pub static LITECOIN_TEST4: Net = Net { name: "Litecoin Testnet4", key: "ltctest", params: &arcade_chain::params::LITECOIN_TEST, mono_ref: false, floor: 5_158_000, spacing: 150 };
/// Only for the private regtest of the tests (chaind's btcregtest is never a real network)
pub static BITCOIN_REGTEST: Net = Net { name: "Bitcoin Regtest", key: "btcregtest", params: &arcade_chain::params::BITCOIN_REGTEST, mono_ref: false, floor: 0, spacing: 600 };

/// The params of a coin key in a wallet proof (the chains of arcade_chain, and the regtest of the tests)
pub fn coin_params(key: &str) -> Option<&'static arcade_chain::params::ChainParams> {
    arcade_chain::params::by_key(key).or_else(|| (key == "btcregtest").then_some(&arcade_chain::params::BITCOIN_REGTEST))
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
