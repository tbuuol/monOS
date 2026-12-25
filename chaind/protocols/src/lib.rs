//! LTC-20, .ltc names and .litemap on Litecoin mainnet inside chaind's index, as a BlockSink next to the Ordinals
//! sink. Clean-room implementation of the functional specification /state/log/meta-spec-2026-12-07.md: the state is
//! derived from the moves of a block's inscriptions (worked out from the block and the amounts it spends), Ord's
//! inscription entries and the raw blocks (envelopes for content, output scripts for owners). It is the current state
//! only (user 2026-12-24): no history of moves, balances or events.
//!
//! Layout: `engine` maps the movement log of a block to the reference's events (spec 1.2, 1.3, 2), `ltc20`, `names`,
//! `maps` are the three protocols (spec 3, 4, 5), `place` owner and place from Ord's tables, `state` the hashes (spec 7), `rpc` the JSON-RPC methods (spec 6),
//! `sink` the BlockSink with its own catch-up.

pub mod addr;
pub mod amount;
pub mod brc20;
pub mod engine;
pub mod hash;
pub mod json;
pub mod ltc20;
pub mod maps;
pub mod names;
pub mod opi_sns;
pub mod place;
pub mod prog;
pub mod rpc;
pub mod sink;
pub mod state;
pub mod store;
pub mod unicode;
mod unicode_tables;

pub use sink::ProtocolsSink;

/// The heights of the protocols on a chain
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
  /// replay floor: the first block replayed (state is empty below it)
  pub start: u32,
  /// jubilee height (only used for the D1 case: cursed before, vindicated from here on)
  pub jubilee: u32,
  /// network label in the hashed state context ("main") and in reports ("Mainnet")
  pub network: &'static str,
  pub network_report: &'static str,
  /// Litecoin or Bitcoin rules
  pub chain: Chain,
  /// Ord in parts (user 2026-12-13): each protocol switched on by itself, with its own table and catch-up; None = all
  pub only: Option<crate::store::Plugin>,
}

impl Config {
  /// Does this sink run plugin `p`?
  pub fn has(&self, p: crate::store::Plugin) -> bool {
    self.only.is_none_or(|o| o == p)
  }
}

/// Litecoin mainnet (spec: replay floor 2 424 429, jubilee 2 608 704)
pub const LTC_MAINNET: Config = Config { start: 2_424_429, jubilee: 2_608_704, network: "main", network_report: "Mainnet", chain: Chain::Litecoin, only: None };
/// Litecoin testnet (user 2026-12-11, test bed): ord-litecoin's first inscription and jubilee heights of Chain::Testnet
pub const LTC_TESTNET: Config = Config { start: 2_669_127, jubilee: 3_096_576, network: "test", network_report: "Testnet", chain: Chain::Litecoin, only: None };

/// The chain the protocols run on: Litecoin (LTC-20, .ltc, .litemap; spec /state/log/meta-spec-2026-12-07.md) or
/// Bitcoin (BRC-20, SNS, Bitmap; OPI rules, /state/log/brc20-spec-2026-12-11.md)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chain {
  Litecoin,
  Bitcoin,
}

thread_local! {
  static CHAIN: std::cell::Cell<Chain> = const { std::cell::Cell::new(Chain::Litecoin) };
}

/// The chain of this thread (set by the sink's entry points and the RPC calls; without: Litecoin)
pub fn chain() -> Chain {
  CHAIN.with(|c| c.get())
}

/// Run `f` with `c` as this thread's chain
pub fn with_chain<T>(c: Chain, f: impl FnOnce() -> T) -> T {
  struct Back(Chain);
  impl Drop for Back {
    fn drop(&mut self) {
      CHAIN.with(|x| x.set(self.0));
    }
  }
  let _back = Back(CHAIN.with(|x| x.replace(c)));
  f()
}

thread_local! {
  /// Litecoin testnet (2026-12-20): only the addresses differ (tltc1…, versions 111 / 58), the rules are Litecoin's
  static LTC_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Is this thread on Litecoin testnet? (addresses only, see addr.rs)
pub fn ltc_testnet() -> bool {
  chain() == Chain::Litecoin && LTC_TEST.with(|c| c.get())
}

/// Run `f` with the chain of `cfg` as this thread's chain, and its network for the addresses (Litecoin "test")
pub fn with_config<T>(cfg: &Config, f: impl FnOnce() -> T) -> T {
  struct Back(bool);
  impl Drop for Back {
    fn drop(&mut self) {
      LTC_TEST.with(|x| x.set(self.0));
    }
  }
  let _back = Back(LTC_TEST.with(|x| x.replace(cfg.chain == Chain::Litecoin && cfg.network == "test")));
  with_chain(cfg.chain, f)
}

impl Chain {
  /// The token protocol tag
  pub fn tag(self) -> &'static str {
    match self {
      Chain::Litecoin => "ltc-20",
      Chain::Bitcoin => "brc-20",
    }
  }

  /// The chain name in reports and hashed contexts
  pub fn name(self) -> &'static str {
    match self {
      Chain::Litecoin => "litecoin",
      Chain::Bitcoin => "bitcoin",
    }
  }
}

/// Bitcoin testnet4 (user 2026-12-11): BRC-20, SNS and Bitmap from block 0 (OPI: every height of testnet4 is 0; ord's
/// jubilee of testnet4 is 0)
pub const BTC_TESTNET4: Config = Config { start: 0, jubilee: 0, network: "testnet4", network_report: "Testnet4", chain: Chain::Bitcoin, only: None };
