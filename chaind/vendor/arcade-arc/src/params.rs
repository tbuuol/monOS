//! The numbers every arcade must agree on (docs/ARCADECHAIN.md §5–§9). Changing one is a rule
//! upgrade. Values the document marks *(proposed)* are still Martin's to change before genesis.

/// 1 ARCADE in its smallest unit (8 decimal places).
pub const COIN: u64 = 100_000_000;
/// Minted by every block, forever.
pub const BLOCK_REWARD: u64 = 50 * COIN;
/// Target seconds between blocks.
pub const BLOCK_SECONDS: u64 = 150;
/// Blocks in an epoch: one pot, one draw seed, one difficulty.
pub const EPOCH_BLOCKS: u64 = 100;
/// The writers of this many blocks at the start of an epoch feed the next draw seed.
pub const DRAW_SEED_BLOCKS: u64 = 80;
/// The draw seed's proof of time is as long as this many recent blocks took.
pub const DRAW_SEED_TIME_BLOCKS: u64 = 15;
/// Difficulty changes by at most this factor per epoch.
pub const RETARGET_CLAMP: u64 = 4;
/// A block's time may be this far ahead of the node's clock.
pub const MAX_FUTURE_SECONDS: u64 = 120;

/// Blocks in an audit period (2 days) while the storage section has room (§9).
pub const AUDIT_PERIOD_BLOCKS: u64 = 1_152;
/// A challenge takes its seed from the block this many after the block holding the commit.
pub const CHALLENGE_DELAY: u64 = 10;
/// Blocks an arcade has to post an audit commit, an opening or a registration proof.
pub const ANSWER_WINDOW: u64 = 20;
/// Leaves opened by an audit.
pub const AUDIT_OPENINGS: usize = 4;
/// Replicas of each owner audited in an audit period, drawn by bytes (§5.2: sampled audits, Martin 2026-11-12).
pub const AUDIT_SAMPLE: usize = 4;
/// Leaves proved by a registration.
pub const REGISTRATION_LEAVES: usize = 16;
/// Audits in a row a replica may fail before it is removed.
pub const MAX_MISSED_AUDITS: u32 = 3;
/// Blocks after a first passed audit before a replica counts for the writer draw (below rules version 4; see
/// [`draw_weight_wait`]).
pub const DRAW_WEIGHT_WAIT: u64 = 200;
/// An arcade never leaves its chain for one that splits off further back than this.
pub const REORG_LIMIT: u64 = 100;
/// Blocks before the exchange treats a payment as final.
pub const FINAL_AFTER: u64 = 60;
/// Blocks before a coinbase output can be spent.
pub const COINBASE_MATURITY: u64 = 100;

/// Most bytes of coin transactions in a block.
pub const MAX_TX_BYTES: usize = 1_000_000;
/// Most bytes of storage items in a block (§14.19 4: 4 MB, so audits, registrations, verdicts and payouts of 100,000
/// arcades take about a quarter of it; was 1 MB).
pub const MAX_STORAGE_BYTES: usize = 4_000_000;
/// Per-block limits by item kind (§9).
pub const MAX_REGISTRATION_PROOFS: usize = 8;
pub const MAX_VERDICTS: usize = 1_000;
pub const MAX_REGISTRATION_COMMITS: usize = 200;
pub const MAX_CATALOG_ITEMS: usize = 64;
/// Most bytes of leaves a reveal demand may name.
pub const MAX_REVEAL_BYTES: usize = 64 * 1024;
/// Blocks a reveal demand or a transaction challenge waits for its answer.
pub const REVEAL_WINDOW: u64 = 100;

/// Raw bytes in a full segment (Martin 2026-11-12: 16 MiB, so an arcade keeping only a small chain earns from
/// most of it; was 1 GiB).
pub const SEGMENT_BYTES: u64 = 16 << 20;
/// Heights in one range of a source chain.
pub const RANGE: u64 = 10_000;

/// Fee floor and dust, per kB and per output.
pub const MIN_FEE_PER_KB: u64 = COIN / 1_000;
pub const DUST: u64 = COIN / 1_000;
/// Released amounts under this wait in an owed balance.
pub const MIN_PAYOUT: u64 = COIN / 100;

/// Serving checks (§5.4, §14.19 2): checks each owner gets per audit period, about, each on one of its replicas
/// drawn by bytes.
pub const SERVE_CHECKS: u64 = 6;
/// Blocks after its seed's block in which a verdict may be posted.
pub const VERDICT_WINDOW: u64 = 20;
/// An owner's pay is held back at its release with at least this many verdicts since its
/// last release, most of them "not served".
pub const HOLD_VERDICTS: u32 = 5;
/// Held back this many releases in a row, the held pay goes back to the pot.
pub const HOLD_FORFEIT: u32 = 3;
/// What a checker asks for: about this many bytes of plain blocks, answered within this time.
pub const SERVE_PIECE_BYTES: u64 = 8 << 20;
pub const SERVE_SECONDS: u64 = 60;

/// One of the two ARCADE networks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Net {
    /// V1.0's key and net name.
    pub key: &'static str,
    /// Store chain number.
    pub chain_no: u16,
    pub p2pkh_version: u8,
    pub p2sh_version: u8,
    pub wif_version: u8,
    /// Mixed into every hash and signature, so nothing made for one network is valid on the other.
    pub tag: &'static [u8],
    /// Mixed into a segment's place ([`crate::block::slot`]), the mask every sealed leaf is made from, and nothing
    /// else. The same on the testnet and mainnet ([`SEAL_TAG`]), so a sealed copy made on the testnet is a replica on
    /// mainnet as it stands: no arcade seals again for mainnet's genesis list. Catalog entries, segment ids, commits,
    /// proofs, openings and signatures all stay under `tag`, so nothing made on one network counts as an act on the other.
    pub seal_tag: &'static [u8],
    /// Block 0's time (seconds since 1970, UTC). `None` until the testnet's date is set.
    pub genesis_time: Option<u64>,
    /// The listed chains (§2.3), by V1.0's keys: only their segments can be in the catalog. Consensus reads them at a
    /// height, through [`Net::listed_at`].
    pub listed: &'static [&'static str],
    /// The chains listed from rules version 4 on ([`rules_v4`], ARCADE issue #6), on top of `listed`.
    pub listed_v4: &'static [&'static str],
    /// Target seconds between blocks, as the difficulty follows the clock: [`BLOCK_SECONDS`]. Only a local
    /// test chain (`--arc-local` settings, `block_seconds`) sets less, so its tests see many epochs and audit
    /// periods in minutes.
    pub block_seconds: u64,
    /// The rules versions and the heights they start at, in order (§14.21): a block carries the version its height
    /// calls for. A rule change ships in a release ahead of its height; an arcade without it stops at that height and
    /// says to update.
    pub rules: &'static [(u32, u64)],
    /// Blocks in an audit period: [`AUDIT_PERIOD_BLOCKS`]; only a local test chain (`audit_period`) sets fewer.
    pub audit_period: u64,
    /// Seconds after which a block may travel without the bytes of its blobs (§15 step 3: full nodes may drop old
    /// blobs' plain copies): [`BLOB_WINDOW`]; only a local test chain (`blob_window`) sets less.
    pub blob_window: u64,
    /// Seconds a Temporary blob is kept: [`BLOB_TEMPORARY`]; only a local test chain (`blob_temporary`) sets less. From
    /// rules version 6 consensus counts it in blocks (crate::blob::temporary_blocks): an upgrade of a Temporary blob past
    /// its time is refused.
    pub blob_temporary: u64,
    /// Audit periods without a holder before a listing may be replaced (rules version 10): [`ORPHAN_PERIODS`]; only a
    /// local test chain (`orphan_periods`) sets another.
    pub orphan_periods: u64,
}

/// 30 days.
pub const BLOB_WINDOW: u64 = 30 * 24 * 3600;
/// 90 days.
pub const BLOB_TEMPORARY: u64 = 90 * 24 * 3600;

/// The newest rules version this arcade knows. Version 2 (time keepers, §6.2): a block's proof of time may come in
/// up to [`MAX_POT_RUNS`] runs one after another. Version 3 (blobs, §15 step 1): blob records and a block's blob section.
/// Version 4 (Martin 2026-11-16, ARCADE issues #6, #10, #11, #14, #20): see [`rules_v4`]. Version 5 (fog storage): see
/// [`rules_v5`]. Version 6 (Martin 2026-11-19): see [`rules_v6`]. Version 7 (OP_SIZE): see [`rules_v7`]. Version 8 (work stamps): see
/// [`rules_v8`]. Version 9 (ord packs): see [`rules_v9`]. Version 10 (arc roots: canonical roots for merge-mined blocks,
/// orphan listings replaced, docs/ARC-ROOTS.md; and the dunes family listed, [`RULES_DUNES`]): see [`rules_v10`].
/// Version 11 (an audit pick of a superseded replica goes with it): see [`rules_v11`]. Version 12 (ord packs on every
/// chain): see [`rules_v12`]. Version 14 (HDPlay's journals listed): see [`RULES_HDPLAY`]. 13 names no rules: a proposal had
/// the number when 14 was scheduled, and takes a later one.
pub const RULES_KNOWN: u32 = 14;

/// The testnet height rules version 6 starts at (CONSENSUS: set in the release that ships it, ahead of the tip; this is
/// a placeholder until then). [`TESTNET`]'s schedule reads it.
pub const RULES_V6_HEIGHT: u64 = 2_725;

/// The testnet height rules version 7 starts at (CONSENSUS): about 25 blocks past the tip when v0.1.164 was published
/// (Martin, 2026-11-22: "20 to 30 blocks ahead"; most arcades update within 10 minutes). Never at a height ending 80
/// to 99, next to an epoch's end. [`TESTNET`]'s schedule reads it; nothing else names the number.
pub const RULES_V7_HEIGHT: u64 = 4_247;

/// The testnet height rules version 9 (ord packs, [`rules_v9`]) starts at (CONSENSUS): set ahead of the tip, which was
/// about 12,500 on 2026-12-06. The release that ships it must be out well before this height: an arcade that doesn't
/// know version 9 stops at this block, and one that knows it refuses a catalog entry for packed ord rows until this
/// block, as every older arcade does (before this height was set, version 9 was scheduled nowhere, so a release
/// with the rule alone would have refused such entries forever while older arcades took them: a split; second review
/// of #91). Not next to an epoch's end. [`TESTNET`]'s schedule reads it; nothing else names the number. Version 8 (work
/// stamps) stays unscheduled on the testnet: 9 does not bring it ([`rules_v8`]). Mainnet's schedule is left as it
/// is: it has no version 9, so mainnet lists no packed ord rows (a Dogecoin ord segment from the pack height is
/// refused there at every height) until a release schedules it.
pub const RULES_V9_HEIGHT: u64 = 13_000;

/// The testnet height rules version 10 (arc roots and the dunes family, [`rules_v10`], [`dunes_listed`]) starts at
/// (CONSENSUS, Martin 2026-12-10): set ahead of the tip. The release that ships it must be out well before this height:
/// an arcade that doesn't know version 10 (before v0.1.221) stops at this block; one that knows it but has no height
/// for it (v0.1.221, v0.1.222) refuses this block's rules version (chain::ChainError::RulesVersion) and doesn't follow
/// the chain past it either. Not next to an epoch's end. [`TESTNET`]'s schedule reads it; nothing else names the
/// number. Mainnet's schedule is left as it is: no version 10.
pub const RULES_V10_HEIGHT: u64 = 15_000;

/// The testnet height rules version 11 ([`rules_v11`]) starts at (CONSENSUS, Martin 2026-12-12: set ahead of the tip
/// in the release that ships it). An arcade that doesn't know version 11 (before v0.1.227) stops at this block. Not
/// next to an epoch's end. [`TESTNET`]'s schedule reads it; nothing else names the number. Mainnet: no version 11.
pub const RULES_V11_HEIGHT: u64 = 16_700;

/// The testnet height rules version 12 (ord packs on every chain, [`rules_v12`]) starts at (CONSENSUS): set ahead of
/// the tip: first 25,000, moved to 24,000 on 2026-12-26 (Martin; the tip was 23,686), in v0.1.246. The release that ships it must be out well
/// before this height: an arcade that doesn't know version 12 stops at this block. Not next to an epoch's end.
/// [`TESTNET`]'s schedule reads it; nothing else names the number. Mainnet: not scheduled here (a mainnet that starts
/// at a later version starts at 12).
pub const RULES_V12_HEIGHT: u64 = 24_000;

/// The testnet height rules version 14 (HDPlay's journals listed, [`RULES_HDPLAY`]) starts at (CONSENSUS): with version 12
/// (Martin 2026-12-26), so a block from here says version 14. An arcade that knows only version 12 (v0.1.244, v0.1.245)
/// stops at this block as an older one does. HDPlay itself starts on Dogecoin about then (arcade_ledger::hdplay::DOGE_FROM).
pub const RULES_V14_HEIGHT: u64 = RULES_V12_HEIGHT;

/// Whether rules version 4 applies to the block at `height` (testnet only so far; the height is set in the release
/// that ships it, about a day ahead): Shibacoin, Bellscoin, Luckycoin and Junkcoin listed and the
/// dogefeed journal family paid (#6; collections stays unpaid: its index isn't built the same on every arcade); a repository push names the manifest it was based on (#10); draw weight from a
/// replica's first passed audit (#11); index catalog entries confirmed by a tenth of the draw weight (#14); the draw
/// seed's proof of time in up to [`MAX_POT_RUNS`] runs (#20).
pub fn rules_v4(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 4
}

/// Whether rules version 5 applies to the block at `height` (Martin 2026-11-18, docs/FOGSTORE.md: data spreads by demand,
/// "fog of war"): a block is valid with its blobs' records only, whatever its age, since no arcade has to keep every blob's
/// bytes; and a blob pays for the copies its class keeps (crate::blob::class_fee_per_kb) instead of the flat rate. Not
/// scheduled on the testnet until a release names its height.
pub fn rules_v5(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 5
}

/// Whether rules version 6 applies to the block at `height` (Martin 2026-11-19, docs/FOGSTORE.md): the Permanent copy
/// floor is 3 (crate::blob::FLOORS; its price stays version 5's 7 copies), and a transaction may upgrade a Temporary blob
/// to Permanent by paying the difference (crate::blob::upgrade_script, crate::blob::check_upgrade). Before it an upgrade
/// output is only an OP_RETURN's data, as it always was.
pub fn rules_v6(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 6
}

/// Whether rules version 7 applies to the block at `height` (2026-11-22): the script takes `OP_SIZE` (Bitcoin's: the
/// byte length of the top item pushed as a number, the item left; crate::script). It lets a swap's maker lock ARCADE
/// so that only a 32-byte secret claims it, as on every other chain, so an ARCADE leg can be paired with DigiDollars.
/// Before it `OP_SIZE` is an unknown opcode: a script holding it is invalid, even in a branch that isn't run.
pub fn rules_v7(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 7
}

/// Whether rules version 8 applies to the block at `height` (work stamps, §14.27): blocks may carry stamps of Scrypt,
/// SHA-256d and RandomX work on the branch's recent blocks, and each lane's pot, [`STAMP_LANE_REWARD`] a block minted on
/// top of the 50, is shared by its stamps every epoch. Stamps don't touch the draw, the proof of time or fork choice.
/// Mainnet: from [`MAINNET_V8_HEIGHT`], about ten years after genesis (a time capsule, §14.27). The testnet: when a
/// release names its height. Only a network's own entry for 8 switches it on, never a later version. A local test chain sets it in its settings.
pub fn rules_v8(net: &Net, height: u64) -> bool {
    // Only where a network schedules version 8 itself: unlike the others, a later version doesn't switch it on (so
    // version 9, ord packs, can start on the testnet without work stamps).
    net.rules.iter().any(|(v, from)| *v == 8 && height >= *from)
}

/// Whether rules version 9 applies to the block at `height` (ord packs, arcade_ledger::ordpack): ord segments of a
/// chain from the height its ord index records packs at (`arcade_chain::params::ORD_PACKS_FROM`) are listed from here
/// only. Their rows are in a form releases before this one can't read (they would take a pack's anchor row for an
/// inscription), and a release that doesn't know version 9 stops at its first block, so none of them ever takes such
/// a segment. It does not switch on version 8 (work stamps: [`rules_v8`] needs 8 in the schedule itself). The testnet:
/// from [`RULES_V9_HEIGHT`]. Mainnet: from block 0.
pub fn rules_v9(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 9
}

/// Whether rules version 10 applies to the block at `height` (arc roots, docs/ARC-ROOTS.md): a merge-mined chain's
/// blocks segments offered from here have a canonical root (each block's AuxPoW left out, crate::segment::canonical_unit),
/// a raw-form one of those with no registered replica may be superseded by its canonical form, and a listing no one
/// but its poster has held for [`Net::orphan_periods`] audit periods may be replaced (crate::catalog). The catalog takes
/// the dunes family from it too ([`dunes_listed`]). The testnet: from [`RULES_V10_HEIGHT`]. Mainnet: from block 0.
pub fn rules_v10(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 10
}

/// Whether rules version 11 applies to the block at `height`: when a listing is superseded by its canonical form
/// (rules version 10), the audit picks of the replicas that go with it go too (crate::registry), instead of staying
/// to be missed and costing their owner the whole period at its turn (the_wizard, testnet block 15,796). Replicas
/// removed by a fraud proof or an unanswered reveal demand keep their picks. The testnet: from [`RULES_V11_HEIGHT`].
/// Mainnet: from block 0.
pub fn rules_v11(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 11
}

/// Whether rules version 12 applies to the block at `height` (ord packs on every chain, arcade_ledger::ordpack): ord
/// segments of the chains `arcade_chain::params::ORD_PACKS_FROM` lists with Dogecoin (Litecoin, Bitcoin, Junkcoin,
/// Pepecoin, DigiByte, the others and their testnets), from their pack heights, are listed from here
/// (`arcade_chain::params::ord_packs_rules`). Before it an arcade with packs offers none (`segment::ord_rows_wait`), but
/// the catalog still takes the entry of a release that knows no packs there, as that release does; from here such a
/// listing gives way to one offered since. The testnet: from [`RULES_V12_HEIGHT`]. Mainnet: not scheduled.
pub fn rules_v12(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= 12
}

/// Audit periods a listing must go without a registered replica (other than its poster's) before another entry for
/// its heights may replace it (rules version 10, docs/ARC-ROOTS.md): more than [`MAX_MISSED_AUDITS`] (a holder that
/// stopped answering is gone for certain), and an owner registers a batch each period, so a holder that wants to
/// come back has had several chances. About 8 days at [`AUDIT_PERIOD_BLOCKS`].
pub const ORPHAN_PERIODS: u64 = 4;
/// Distinct keys with draw weight that must back the replacement of an orphan listing.
pub const ORPHAN_MIN_BACKERS: usize = 2;

/// The rules version from which the catalog takes the dunes index's journals (docs/DUNES.md, dunes:
/// segment::FAMILY_DUNES): version 10, with arc roots (Martin 2026-12-10: one version for both). Before it an arcade
/// seals its dunes journals and keeps them, unlisted. (It was 10, then 11 while arc roots were unscheduled; neither
/// was scheduled anywhere, so the moves changed no network.)
pub const RULES_DUNES: u32 = 10;

/// Whether the catalog takes dunes segments at `height` ([`RULES_DUNES`]): the testnet from [`RULES_V10_HEIGHT`],
/// mainnet not yet.
pub fn dunes_listed(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= RULES_DUNES
}

/// The rules version from which the catalog takes HDPlay's journals (docs/HDPLAY.md, segment::FAMILY_HDPLAY): the
/// testnet from [`RULES_V14_HEIGHT`], mainnet not yet.
pub const RULES_HDPLAY: u32 = 14;

/// Whether the catalog takes HDPlay segments at `height` ([`RULES_HDPLAY`]): only where a network schedules it.
pub fn hdplay_listed(net: &Net, height: u64) -> bool {
    net.rules_at(height) >= RULES_HDPLAY
}

/// The mainnet height rules version 8 starts at (CONSENSUS): ten years of 150-second blocks after genesis (10 ×
/// 210,384, rounded down to an epoch's start), so about 2037-01-01. Mining and its 5 ARCADE a block switch on there for
/// everyone at once; it is told to the mesh with the rest of the schedule, so every arcade knows it from the start.
pub const MAINNET_V8_HEIGHT: u64 = 2_103_800;

/// Minted for each lane's pot by every block from rules version 8, on top of [`BLOCK_REWARD`]: 5 ARCADE a block for
/// the three lanes together (the last unit of each third is not minted), about 1.05 million a year.
pub const STAMP_LANE_REWARD: u64 = 5 * COIN / 3;
/// Stamps a lane is set to take in an epoch: about 2 a block.
pub const STAMPS_PER_EPOCH: u64 = 200;
/// Most stamps of one lane in one block, so a burst of work can't fill blocks; a lane can at most quadruple its
/// count against [`STAMPS_PER_EPOCH`].
pub const MAX_STAMPS_PER_LANE: usize = 8;
/// A stamp's block (its `prev`) must be one of this many blocks before the one that carries it.
pub const STAMP_WINDOW: u64 = 6;
/// A lane's target changes by at most this factor an epoch.
pub const STAMP_RETARGET_CLAMP: u64 = 4;

/// The first height where [`rules_v4`] holds, if any (a network's rules versions rise with height).
pub fn rules_v4_from(net: &Net) -> Option<u64> {
    net.rules.iter().find(|(v, _)| *v >= 4).map(|(_, h)| *h)
}

/// The most runs a block's proof of time may come in from rules version 2 (a time keeper serving the 8 lowest
/// candidates of a height; the 8th candidate's proof is 8 runs).
pub const MAX_POT_RUNS: usize = 8;

/// The block writer's own share of each block's 50 from rules version 2 (Martin 2026-11-14: 1 to the writer, 49 to the
/// storage pot, fees still into the pot): a withheld or lost block costs its writer something.
pub const WRITER_REWARD: u64 = COIN;

/// What the writer of the block at `height` is paid in its own coinbase.
pub fn writer_reward(net: &Net, height: u64) -> u64 {
    if net.rules_at(height) >= 2 {
        WRITER_REWARD
    } else {
        0
    }
}

/// The most runs a block at `height` may carry in its proof of time.
pub fn pot_runs(net: &Net, height: u64) -> usize {
    if net.rules_at(height) >= 2 {
        MAX_POT_RUNS
    } else {
        1
    }
}

/// The most runs the proof of time behind the draw seed of the epoch the block at `height` starts may come in: up to
/// [`MAX_POT_RUNS`] from rules version 4 (#20: made in saved pieces, so a restart carries on instead of starting
/// over), one run before.
pub fn seed_runs(net: &Net, height: u64) -> usize {
    if rules_v4(net, height) {
        MAX_POT_RUNS
    } else {
        1
    }
}

/// Blocks after its first passed audit, in the block at `height`, before a replica counts for the writer draw: none
/// from rules version 4 (#11, testnet only: it counts from the next block), [`DRAW_WEIGHT_WAIT`] before. Mainnet's
/// schedule has no version 4, so mainnet keeps the 200-block wait and with it §6.3's guarantee (REORG_LIMIT <
/// DRAW_WEIGHT_WAIT: nothing registered on a secret branch counts for the draw before the branch is too old to take).
/// The testnet gives that guarantee up on purpose (Martin 2026-11-16). Rules versions add up, so mainnet's version 8
/// (§14.27) brings version 4 with it: mainnet keeps the wait whatever version it is on.
pub fn draw_weight_wait(net: &Net, height: u64) -> u64 {
    if rules_v4(net, height) && net.tag != MAINNET.tag {
        0
    } else {
        DRAW_WEIGHT_WAIT
    }
}

/// The ARCADE mesh protocol this arcade speaks, and the oldest it takes ARCADE frames from (§14.21).
pub const PROTOCOL: u32 = 1;
pub const MIN_PROTOCOL: u32 = 1;

impl Net {
    /// The rules version a block at `height` carries: the highest one scheduled at or below it. Versions never go
    /// down, so an entry for 8 after a higher version (mainnet's work stamps, a time capsule after version 11 from
    /// block 0) only switches work stamps on ([`rules_v8`]); for a schedule that rises it is its last entry, as before.
    pub fn rules_at(&self, height: u64) -> u32 {
        self.rules.iter().filter(|(_, from)| *from <= height).map(|(v, _)| *v).max().unwrap_or(1)
    }

    /// The listed chains (§2.3) for the block at `height`: `listed`, and `listed_v4` where [`rules_v4`] holds. A catalog
    /// entry is judged at its block's height; views ask for the next block's.
    pub fn listed_at(&self, height: u64) -> impl Iterator<Item = &'static str> + '_ {
        let more: &'static [&'static str] = if rules_v4(self, height) { self.listed_v4 } else { &[] };
        self.listed.iter().chain(more).copied()
    }

    /// Whether `chain` (V1.0's key) is listed for the block at `height`.
    pub fn is_listed_at(&self, chain: &str, height: u64) -> bool {
        self.listed_at(height).any(|c| c == chain)
    }
}

/// The seal domain the testnet and mainnet share ([`Net::seal_tag`]): the testnet's own tag, so every replica already
/// sealed on the testnet keeps its mask.
pub const SEAL_TAG: &[u8] = b"ARCADE/arctest";

pub const MAINNET: Net = Net {
    key: "arc",
    chain_no: 1000,
    p2pkh_version: 0x17,
    p2sh_version: 0x1c,
    wif_version: 0x97,
    tag: b"ARCADE/arc",
    seal_tag: SEAL_TAG,
    // 2027-01-01 00:00:00 UTC.
    genesis_time: Some(1_798_761_600),
    listed: &["arc", "pep", "peptest", "doge", "dgb", "flop", "wjk", "kot", "ltc", "btc"],
    // Mainnet's list is unchanged by rules version 4 (#6 lists Shibacoin, Bellscoin, Luckycoin and Junkcoin on the
    // testnet only, and mainnet has no version 4 height).
    listed_v4: &[],
    block_seconds: BLOCK_SECONDS,
    // Every version the testnet runs, from block 0 (SadFrog 2026-12-20: "add all rules from testnets versions onto
    // mainnet from block 0"): time keepers (2), blobs (3), #6/#10/#11/#14/#20 (4, with mainnet's draw weight wait kept,
    // [`draw_weight_wait`]), fog storage (5), the Permanent floor and upgrades (6), OP_SIZE (7), ord packs (9), arc roots
    // and dunes (10), a superseded replica's picks (11). Version 8 (work stamps) stays a time capsule from
    // [`MAINNET_V8_HEIGHT`], about ten years in (§14.27): it switches stamps on there and the version stays 11
    // ([`Net::rules_at`]).
    rules: &[(11, 0), (8, MAINNET_V8_HEIGHT)],
    audit_period: AUDIT_PERIOD_BLOCKS,
    blob_window: BLOB_WINDOW,
    blob_temporary: BLOB_TEMPORARY,
    orphan_periods: ORPHAN_PERIODS,
};

pub const TESTNET: Net = Net {
    key: "arctest",
    chain_no: 1001,
    p2pkh_version: 0x53,
    p2sh_version: 0x57,
    wif_version: 0xd3,
    tag: b"ARCADE/arctest",
    seal_tag: SEAL_TAG,
    genesis_time: None,
    // The main network's, and the other test chains: small, so cheap to try things on.
    listed: &["arctest", "pep", "peptest", "doge", "dgb", "dgbtest", "flop", "wjk", "kot", "ltc", "ltctest", "btc"],
    // Rules version 4 (#6): Shibacoin, Bellscoin, Luckycoin and Junkcoin, from its height.
    listed_v4: &["shic", "bel", "lky", "jkc"],
    block_seconds: BLOCK_SECONDS,
    // Restarted 2026-11-15 (Martin: "restart + carry ledger"): version 3 (blobs, the tenth with its challenge window, on
    // top of version 2's time keepers and writer's share) from block 0. The chain before ran 1 from 0 and 2 from 1,065.
    // Version 4 from block 1,000 (Martin 2026-11-16, ARCADE issues #6, #10, #11, #14, #20; released in v0.1.106).
    // Version 5 (fog storage) from 2,150 (v0.1.133). Version 6 (Permanent floor 3, Temporary-to-Permanent upgrades)
    // from [`RULES_V6_HEIGHT`] (2,725). Version 7 (OP_SIZE) from [`RULES_V7_HEIGHT`].
    // Version 8 (work stamps) is not scheduled, and is not to be (the owner's decision, 2026-12-06): only an entry
    // `(8, height)` here would start it (§14.27, [`rules_v8`]). An entry with no real height would be told to the mesh,
    // and older arcades would read it as an update to make.
    // Version 9 (ord packs in the catalog) from [`RULES_V9_HEIGHT`]: the schedule goes from 7 straight to 9. Version 10
    // (arc roots and the dunes family) from [`RULES_V10_HEIGHT`]. Version 11 (a superseded replica's audit picks go
    // with it) from [`RULES_V11_HEIGHT`]. Version 12 (ord packs on every chain) and 14 (HDPlay listed) from [`RULES_V14_HEIGHT`], as one entry: two versions can't start at one height, and a block there says 14.
    rules: &[(3, 0), (4, 1_000), (5, 2_150), (6, RULES_V6_HEIGHT), (7, RULES_V7_HEIGHT), (9, RULES_V9_HEIGHT), (10, RULES_V10_HEIGHT), (11, RULES_V11_HEIGHT), (14, RULES_V14_HEIGHT)],
    audit_period: AUDIT_PERIOD_BLOCKS,
    blob_window: BLOB_WINDOW,
    blob_temporary: BLOB_TEMPORARY,
    orphan_periods: ORPHAN_PERIODS,
};

/// The first height of the epoch `height` is in.
pub fn epoch_start(height: u64) -> u64 {
    height - height % EPOCH_BLOCKS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_numbers_fit_together() {
        assert_eq!(BLOCK_REWARD * EPOCH_BLOCKS, 5_000 * COIN);
        assert_eq!(AUDIT_PERIOD_BLOCKS * BLOCK_SECONDS, 2 * 86_400);
        // Nothing registered on a secret branch can count before the branch is too old (§6.3). Mainnet has no rules
        // version 4, so this holds there at every height; the testnet drops the wait from version 4 (#11).
        assert!(REORG_LIMIT < DRAW_WEIGHT_WAIT);
        assert!((0..3_000_000).step_by(997).all(|h| REORG_LIMIT < draw_weight_wait(&MAINNET, h)));
        // Work stamps on mainnet: about ten years after genesis, at an epoch's start, never before.
        assert!(!rules_v8(&MAINNET, MAINNET_V8_HEIGHT - 1) && rules_v8(&MAINNET, MAINNET_V8_HEIGHT));
        assert_eq!(MAINNET_V8_HEIGHT % EPOCH_BLOCKS, 0);
        let years = (MAINNET_V8_HEIGHT * BLOCK_SECONDS) as f64 / (365.25 * 86_400.0);
        assert!((9.99..10.0).contains(&years), "{years}");
        let v4 = Net { rules: &[(3, 0), (4, 500)], ..TESTNET };
        assert_eq!((draw_weight_wait(&v4, 499), draw_weight_wait(&v4, 500)), (DRAW_WEIGHT_WAIT, 0));
        // The draw seed's proof of time ends before the epoch it is for begins (§6.1).
        assert!(DRAW_SEED_BLOCKS + DRAW_SEED_TIME_BLOCKS < EPOCH_BLOCKS);
        assert_eq!(epoch_start(0), 0);
        assert_eq!(epoch_start(199), 100);
        assert_eq!(epoch_start(200), 200);
    }

    #[test]
    fn a_block_carries_the_rules_version_of_its_height() {
        let net = Net { rules: &[(1, 0), (2, 5_000), (3, 9_000)], ..TESTNET };
        assert_eq!((net.rules_at(0), net.rules_at(4_999), net.rules_at(5_000), net.rules_at(10_000)), (1, 1, 2, 3));
        assert_eq!(rules_v4_from(&net), None);
        let v4 = Net { rules: &[(3, 0), (4, 700)], ..TESTNET };
        assert_eq!(rules_v4_from(&v4), Some(700));
        assert!(!rules_v4(&v4, 699) && rules_v4(&v4, 700) && rules_v4(&v4, 10_000));
        // Version 6 on the testnet from its constant, after version 5.
        assert_eq!(TESTNET.rules_at(RULES_V6_HEIGHT - 1), 5);
        assert!(!rules_v6(&TESTNET, RULES_V6_HEIGHT - 1) && rules_v6(&TESTNET, RULES_V6_HEIGHT));
        // Mainnet: every version up to 11 from block 0, work stamps only from version 8's own height (§14.27), and the
        // version never drops back to 8 there.
        assert!(rules_v6(&MAINNET, 0) && rules_v11(&MAINNET, 0) && !rules_v8(&MAINNET, MAINNET_V8_HEIGHT - 1) && rules_v8(&MAINNET, MAINNET_V8_HEIGHT));
        assert_eq!((MAINNET.rules_at(0), MAINNET.rules_at(MAINNET_V8_HEIGHT), MAINNET.rules_at(u64::MAX)), (11, 11, 11));
        // Version 7 after version 6, at a height not next to an epoch's end.
        assert!(RULES_V6_HEIGHT < RULES_V7_HEIGHT && !(80..100).contains(&(RULES_V7_HEIGHT % 100)));
        assert_eq!(TESTNET.rules_at(RULES_V7_HEIGHT - 1), 6);
        assert!(!rules_v7(&TESTNET, RULES_V7_HEIGHT - 1) && rules_v7(&TESTNET, RULES_V7_HEIGHT));
        assert!(rules_v7(&MAINNET, 0));
        // Version 9 (ord packs) doesn't switch on version 8 (work stamps): only a schedule's own 8 does.
        let v9 = Net { rules: &[(3, 0), (4, 1_000), (7, 2_000), (9, 3_000)], ..TESTNET };
        assert!(rules_v9(&v9, 3_000) && !rules_v8(&v9, 3_000) && !rules_v8(&v9, 1_000_000));
        let v8_9 = Net { rules: &[(3, 0), (8, 2_000), (9, 3_000)], ..TESTNET };
        assert!(rules_v8(&v8_9, 2_000) && rules_v8(&v8_9, 3_000) && !rules_v9(&v8_9, 2_999));
        // The testnet's own schedule: 9 from its constant, straight after 7, and never 8 (work stamps are not
        // scheduled there); the versions before keep their heights.
        assert_eq!(TESTNET.rules, &[(3, 0), (4, 1_000), (5, 2_150), (6, 2_725), (7, 4_247), (9, 13_000), (10, 15_000), (11, RULES_V11_HEIGHT), (14, RULES_V14_HEIGHT)]);
        // Version 12 (ord packs on every chain) after 11, at a height not next to an epoch's end.
        assert!(RULES_V11_HEIGHT < RULES_V12_HEIGHT && !(80..100).contains(&(RULES_V12_HEIGHT % 100)));
        assert_eq!((TESTNET.rules_at(RULES_V12_HEIGHT - 1), TESTNET.rules_at(RULES_V12_HEIGHT)), (11, 14));
        assert!(!hdplay_listed(&TESTNET, RULES_V14_HEIGHT - 1) && hdplay_listed(&TESTNET, RULES_V14_HEIGHT) && !hdplay_listed(&MAINNET, u64::MAX));
        assert!(!rules_v12(&TESTNET, RULES_V12_HEIGHT - 1) && rules_v12(&TESTNET, RULES_V12_HEIGHT) && !rules_v12(&MAINNET, u64::MAX));
        assert_eq!(RULES_V9_HEIGHT, 13_000);
        assert!(RULES_V7_HEIGHT < RULES_V9_HEIGHT && !(80..100).contains(&(RULES_V9_HEIGHT % 100)));
        assert_eq!((TESTNET.rules_at(RULES_V9_HEIGHT - 1), TESTNET.rules_at(RULES_V9_HEIGHT), TESTNET.rules_at(RULES_V10_HEIGHT - 1)), (7, 9, 9));
        assert!(!rules_v9(&TESTNET, RULES_V9_HEIGHT - 1) && rules_v9(&TESTNET, RULES_V9_HEIGHT) && rules_v9(&TESTNET, u64::MAX));
        // Version 10 (arc roots, the dunes family) from its constant, straight after 9; not next to an epoch's end.
        assert_eq!(RULES_V10_HEIGHT, 15_000);
        assert!(RULES_V9_HEIGHT < RULES_V10_HEIGHT && !(80..100).contains(&(RULES_V10_HEIGHT % 100)));
        assert_eq!((TESTNET.rules_at(RULES_V10_HEIGHT - 1), TESTNET.rules_at(RULES_V10_HEIGHT), TESTNET.rules_at(RULES_V10_HEIGHT + 1), TESTNET.rules_at(RULES_V11_HEIGHT - 1)), (9, 10, 10, 10));
        // Version 11 (a superseded replica's picks go with it) from its constant, straight after 10; not next to an
        // epoch's end; never on mainnet.
        assert!(RULES_V10_HEIGHT < RULES_V11_HEIGHT && !(80..100).contains(&(RULES_V11_HEIGHT % 100)));
        assert_eq!((TESTNET.rules_at(RULES_V11_HEIGHT), TESTNET.rules_at(RULES_V12_HEIGHT - 1), TESTNET.rules_at(u64::MAX)), (11, 11, 14));
        assert!(!rules_v11(&TESTNET, RULES_V11_HEIGHT - 1) && rules_v11(&TESTNET, RULES_V11_HEIGHT) && rules_v10(&TESTNET, RULES_V11_HEIGHT));
        assert!([0, RULES_V11_HEIGHT, MAINNET_V8_HEIGHT, u64::MAX].iter().all(|h| rules_v11(&MAINNET, *h)));
        assert!(!rules_v10(&TESTNET, RULES_V10_HEIGHT - 1) && rules_v10(&TESTNET, RULES_V10_HEIGHT) && rules_v10(&TESTNET, u64::MAX));
        assert!(!dunes_listed(&TESTNET, RULES_V10_HEIGHT - 1) && dunes_listed(&TESTNET, RULES_V10_HEIGHT) && dunes_listed(&TESTNET, u64::MAX));
        assert!(rules_v9(&TESTNET, RULES_V10_HEIGHT) && rules_v9(&TESTNET, RULES_V10_HEIGHT - 1));
        assert!((0..2_000_000u64).step_by(7).chain([RULES_V9_HEIGHT - 1, RULES_V9_HEIGHT, RULES_V9_HEIGHT + 1, RULES_V10_HEIGHT - 1, RULES_V10_HEIGHT, RULES_V10_HEIGHT + 1, RULES_V11_HEIGHT, MAINNET_V8_HEIGHT, u64::MAX]).all(|h| !rules_v8(&TESTNET, h)));
        for (v, from) in [(3u32, 0u64), (4, 1_000), (5, 2_150), (6, RULES_V6_HEIGHT), (7, RULES_V7_HEIGHT)] {
            assert_eq!(TESTNET.rules_at(from), v);
            assert!(from == 0 || TESTNET.rules_at(from - 1) == v - 1);
        }
        assert!(rules_v4(&TESTNET, 1_000) && !rules_v4(&TESTNET, 999) && rules_v5(&TESTNET, 2_150) && !rules_v5(&TESTNET, 2_149));
        assert!([rules_v4, rules_v5, rules_v6, rules_v7].iter().all(|f| f(&TESTNET, RULES_V9_HEIGHT) && f(&TESTNET, RULES_V9_HEIGHT - 1)));
        // Mainnet's schedule: the testnet's versions from block 0, work stamps from their own height only.
        assert_eq!(MAINNET.rules, &[(11, 0), (8, MAINNET_V8_HEIGHT)]);
        assert!([0, RULES_V9_HEIGHT, MAINNET_V8_HEIGHT, u64::MAX].iter().all(|h| rules_v9(&MAINNET, *h)));
        assert!([0, RULES_V10_HEIGHT, MAINNET_V8_HEIGHT, u64::MAX].iter().all(|h| rules_v10(&MAINNET, *h) && dunes_listed(&MAINNET, *h)));
        assert_eq!(rules_v4_from(&MAINNET), Some(0));
        // Mainnet keeps the 200-block draw weight wait whatever its version (§6.3).
        assert_eq!(draw_weight_wait(&MAINNET, 0), DRAW_WEIGHT_WAIT);
        // Every version scheduled on the real networks is one this arcade knows; the testnet's rise, and mainnet's
        // only entry out of order is work stamps' time capsule.
        for n in [MAINNET, TESTNET] {
            assert!(n.rules.iter().all(|(v, _)| *v <= RULES_KNOWN));
            let rising: Vec<_> = n.rules.iter().filter(|(v, _)| *v != 8 || n.key == "arctest").collect();
            assert!(rising.windows(2).all(|w| w[0].0 < w[1].0 && w[0].1 < w[1].1));
        }
    }

    #[test]
    fn shibacoin_bellscoin_luckycoin_and_junkcoin_are_listed_from_rules_version_4_on_the_testnet() {
        let four = ["shic", "bel", "lky", "jkc"];
        let v4 = Net { rules: &[(3, 0), (4, 700)], ..TESTNET };
        for c in four {
            assert!(!v4.is_listed_at(c, 0) && !v4.is_listed_at(c, 699), "{c} below the v4 height");
            assert!(v4.is_listed_at(c, 700) && v4.is_listed_at(c, 10_000), "{c} from the v4 height");
        }
        assert_eq!(v4.listed_at(699).collect::<Vec<_>>(), TESTNET.listed);
        assert_eq!(v4.listed_at(700).count(), TESTNET.listed.len() + 4);
        // The chains listed before stay listed at every height.
        assert!(TESTNET.listed.iter().all(|c| v4.is_listed_at(c, 0) && v4.is_listed_at(c, 700)));
        // Mainnet's list doesn't change, even at a version 4 height.
        let main4 = Net { rules: &[(2, 0), (4, 700)], ..MAINNET };
        for c in four {
            assert!(!MAINNET.is_listed_at(c, u64::MAX) && !main4.is_listed_at(c, 700) && !main4.is_listed_at(c, u64::MAX));
        }
        assert_eq!(main4.listed_at(700).collect::<Vec<_>>(), MAINNET.listed);
    }

    #[test]
    fn genesis_is_new_years_day_2027() {
        // Days from 1970-01-01 to 2027-01-01: 57 years, 14 of them leap years (1972..=2024).
        let days = 57 * 365 + 14;
        assert_eq!(MAINNET.genesis_time, Some(days * 86_400));
    }
}
