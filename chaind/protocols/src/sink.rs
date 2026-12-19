//! The BlockSink: after the Ordinals sink in the same write transaction, with the same lag; its own done height and
//! its own catch-up (fresh table, reset, or a sink attached to an indexed chain).
//!
//! Way B (user 2026-12-15): the moves of a block are worked out here (chaind_ord::index::flow, as ord-metaprotocols),
//! from the block, the amounts of the coins it spends and an occupancy of every inscription kept in this table
//! (`O`, an output's entry goes when it is spent). Ord keeps no movement log any more (it was 145 GB on ltcmain);
//! with Ord's log switched on (tests, the cross-check) every block is compared with it.

use crate::engine::{log_of, process_block, Extra};
use crate::prog::{evm_height, BlockInfo, Prog};
use crate::store::{key_occupied, Db, DONE, R};

/// Marks a table that keeps its own occupancy (way B); a table without it is from before
const OCCUPANCY: &[u8] = b"occupancy-v1";
use crate::Config;
use arcade_chain::Block;
use chaind_core::mempool::Coin;
use chaind_core::sink::{BlockSink, BlockSource};
use chaind_ord::index::OrdSink;
use chaind_core::kv::{Env, RoTxn, RwTxn};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// Blocks per catch-up step (one write transaction each)
pub const CHUNK: u32 = 1000;
/// Blocks per step with the EVM: its commit comes before the table's, so after a crash in between it is at most this
/// far ahead, within what it can take back (brc20-prog MAX_REORG_HISTORY_SIZE = 10)
pub const PROG_CHUNK: u32 = 10;

pub struct ProtocolsSink {
  cfg: Config,
  ord: Arc<OrdSink>,
  table: &'static str,
  db: OnceLock<(Env, Db)>,
  /// BRC2.0's EVM (Bitcoin; set once at the start)
  prog: OnceLock<Arc<dyn Prog>>,
  /// a dormant sink does nothing (tests: attach a fresh sink to an indexed chain)
  active: AtomicBool,
  /// the coins a block spends (amounts), when the caller does not hand them in: the coin index's amount log
  spent: OnceLock<SpentOf>,
}

/// The coins block `h` spends, per transaction (`[i]` = the inputs of tx i; the coinbase's empty)
pub type SpentOf = Box<dyn Fn(&Block, u32) -> R<Vec<Vec<Coin>>> + Send + Sync>;

/// The occupancy in the protocols' table (flow.rs reads and writes it in the block's write transaction)
struct Occ<'a, 'b, 't> {
  db: &'a Db,
  w: &'a mut RwTxn<'b>,
  _t: std::marker::PhantomData<&'t ()>,
}

impl chaind_ord::index::flow::Occupancy for Occ<'_, '_, '_> {
  fn take(&mut self, o: &chaind_ord::index::entry::OutPoint) -> R<Vec<u8>> {
    let k = key_occupied(&o.txid, o.vout);
    match self.db.get(self.w, &k)? {
      Some(v) => {
        self.db.del(self.w, &k)?;
        Ok(v)
      }
      None => Ok(Vec::new()),
    }
  }

  fn put(&mut self, o: &chaind_ord::index::entry::OutPoint, entry: &[u8]) -> R<()> {
    self.db.put(self.w, &key_occupied(&o.txid, o.vout), entry)
  }
}

impl ProtocolsSink {
  /// Register it AFTER `ord` (its movement log of a block must be written first)
  pub fn new(cfg: Config, ord: Arc<OrdSink>) -> ProtocolsSink {
    ProtocolsSink { cfg, ord, table: "protocols", db: OnceLock::new(), prog: OnceLock::new(), active: AtomicBool::new(true), spent: OnceLock::new() }
  }

  /// Where the amounts of the spent coins come from when a block is processed without them (the catch-up, ordrun's
  /// protocol thread): the coin index's amount log. Once, before the first block.
  pub fn set_spent(&self, f: SpentOf) {
    let _ = self.spent.set(f);
  }

  /// Ord in parts (user 2026-12-13): only plugin `p`, in a table of its own (`protocols-<name>`, the chain's name of
  /// it: Plugin::table), with its own done height and catch-up, so each protocol is switched on by itself and builds
  /// by itself
  pub fn with_plugin(mut self, p: crate::store::Plugin) -> ProtocolsSink {
    self.cfg.only = Some(p);
    self.table = p.table(self.cfg.chain);
    self
  }

  /// Another table name (tests run two of them side by side)
  pub fn with_table(mut self, table: &'static str) -> ProtocolsSink {
    self.table = table;
    self
  }

  /// Start dormant: nothing is processed until `activate`
  pub fn dormant(self) -> ProtocolsSink {
    self.active.store(false, Ordering::SeqCst);
    self
  }

  pub fn activate(&self) {
    self.active.store(true, Ordering::SeqCst);
  }

  pub fn config(&self) -> &Config {
    &self.cfg
  }

  /// BRC2.0 (Bitcoin): the EVM the protocols drive; before the first block
  pub fn set_prog(&self, p: Arc<dyn Prog>) {
    let _ = self.prog.set(p);
  }

  pub fn prog(&self) -> Option<&Arc<dyn Prog>> {
    self.prog.get()
  }

  /// The EVM back to the state after block `done` (drops blocks of the RAM layer, or of a write that never reached
  /// the disk); before blocks above `done` are run again. Nothing without an EVM.
  pub fn prog_rewind(&self, done: Option<u32>) -> R<()> {
    let Some(p) = self.prog.get() else { return Ok(()) };
    // nothing processed yet: the engine's genesis and the blocks below the start (OPI mines them empty)
    let want = done.map_or(u64::from(self.cfg.start), evm_height);
    let mut latest = p.latest()?;
    if latest > want {
      // the RAM layer's blocks were never committed (up to Ord's LAG, more than the EVM's reorg history of 10):
      // dropped; what is still above is a commit the table never got (a crash in between, at most PROG_CHUNK)
      p.discard()?;
      latest = p.latest()?;
    }
    if latest > want {
      p.reorg(want)?;
    } else if latest < want {
      return Err(format!(
        "protocols: the EVM is at block {latest}, the protocols need {want}; delete brc20prog and reset the protocols to rebuild both"
      ));
    }
    Ok(())
  }

  /// At the start (before any block): a fresh EVM (deleted brc20prog) next to a filled table cannot match it; the
  /// table is cleared and replays from the movement log with the EVM. True when it was cleared.
  pub fn prog_fresh_check(&self, w: &mut RwTxn) -> R<bool> {
    let Some(p) = self.prog.get() else { return Ok(false) };
    if p.latest()? != 0 || self.stored_done(w)?.is_none() {
      return Ok(false);
    }
    let (_, db) = self.db()?;
    db.clear(w)?;
    db.put(w, OCCUPANCY, &[1])?;
    Ok(true)
  }

  /// Blocks per write transaction (with the EVM: PROG_CHUNK)
  pub fn chunk(&self) -> u32 {
    if self.prog.get().is_some() {
      PROG_CHUNK
    } else {
      CHUNK
    }
  }

  /// The EVM to the table's done height as `r` sees it (before blocks above it run: a piece, a new RAM layer)
  pub fn prog_to_table(&self, r: &RoTxn) -> R<()> {
    if self.prog.get().is_none() || !self.active.load(Ordering::SeqCst) {
      return Ok(());
    }
    self.prog_rewind(self.stored_done(r)?)
  }

  /// Write the EVM's state (before the protocols' write transaction is committed: after a crash in between the EVM is
  /// ahead and `prog_rewind` takes it back)
  /// The Bitcoin block the EVM has run up to, its RAM blocks included (None: no EVM, or only its genesis)
  pub fn prog_done(&self) -> R<Option<u32>> {
    match self.prog.get() {
      Some(p) => Ok(crate::prog::bitcoin_height(p.latest()?)),
      None => Ok(None),
    }
  }

  pub fn prog_commit(&self) -> R<()> {
    match self.prog.get() {
      Some(p) => p.commit(),
      None => Ok(()),
    }
  }

  /// Time and hash of block `h` for the EVM (block 0: the genesis block, chaind keeps blocks from 1)
  fn info(&self, h: u32, block: Option<&Block>) -> R<BlockInfo> {
    let owned;
    let b = match block {
      Some(b) => b,
      None if h == 0 => {
        owned = chaind_ord::sat::with_coin(self.ord.coin(), chaind_ord::index::updater::genesis_block);
        &owned
      }
      None => return Err(format!("protocols: block {h} needed for the EVM")),
    };
    let id = if h == 0 { b.header.hash() } else { b.id };
    let time = u64::from(b.header.time);
    if time == 0 {
      return Err(format!("protocols: block {h} has time 0 (OPI stops there)"));
    }
    Ok(BlockInfo { height: h, time, hash: chaind_ord::inscriptions::inscription_id::txid_hex(&id.0) })
  }

  pub fn ord(&self) -> &Arc<OrdSink> {
    &self.ord
  }

  pub fn db(&self) -> R<&(Env, Db)> {
    self.db.get().ok_or_else(|| "protocols: table not open".to_string())
  }

  /// Read with the table and a read transaction
  pub fn read<T>(&self, f: impl FnOnce(&RoTxn, &Db) -> R<T>) -> R<T> {
    let (_, db) = self.db()?;
    // the same picture as Ord's queries: disk + Ord's RAM layer (the protocols' rows of those blocks are in it too)
    let r = self.ord.read_txn()?;
    f(&r, db)
  }

  /// The last block processed; None = nothing yet (fresh table)
  pub fn stored_done(&self, r: &RoTxn) -> R<Option<u32>> {
    let (_, db) = self.db()?;
    Ok(db.get(r, DONE)?.and_then(|v| v.as_slice().try_into().ok()).map(u32::from_be_bytes))
  }

  /// The tip the queries answer for: the last processed block, if it is at or above the start height
  pub fn tip(&self) -> R<Option<u32>> {
    self.read(|r, _| Ok(self.stored_done(r)?.filter(|&d| d >= self.cfg.start)))
  }

  /// The protocols' RAM layer (user 2026-12-15: up to the tip, as Ord): over Ord's RAM layer `base`, the blocks above
  /// this table's disk up to Ord's top, entered with the same code as on disk (pending_work, reading Ord through the
  /// base) into a writer on `lane` that is never committed. Only this table's changes go into it. With BRC2.0 the EVM
  /// runs these blocks too, never committed (the next disk step or layer takes it back to the table first). Returns
  /// the top it reached and the layer; None: nothing to do (dormant, not opened).
  pub fn build_layer(&self, lane: usize, base: &chaind_core::kv::Layer, blocks: &dyn BlockSource) -> R<Option<(u32, chaind_core::kv::Layer)>> {
    if !self.active.load(Ordering::SeqCst) {
      return Ok(None);
    }
    let (env, db) = self.db()?;
    let mut w = env.write_txn_lane_over(lane, base).map_err(|e| e.to_string())?;
    while self.pending_work(&mut w, blocks, 0)? {}
    let Some(top) = self.stored_done(&w)? else { return Ok(None) };
    let layer = w.into_layer_only(&[db.table()]).map_err(|e| e.to_string())?;
    Ok(Some((top, layer)))
  }

  /// Drop the whole table (not ord's); the next catch-up replays from the start height
  pub fn reset(&self) -> R<()> {
    let (env, db) = self.db()?;
    let mut w = env.write_txn().map_err(|e| e.to_string())?;
    db.clear(&mut w)?;
    db.put(&mut w, OCCUPANCY, &[1])?;
    w.commit().map_err(|e| e.to_string())
  }

  fn set_done(&self, w: &mut RwTxn, h: u32) -> R<()> {
    let (_, db) = self.db()?;
    db.put(w, DONE, &h.to_be_bytes())
  }

  fn ord_done(&self, r: &RoTxn) -> R<u32> {
    self.ord.done(r)
  }

  /// One block: its moves (flow.rs, with this table's occupancy), then the protocols. `spent`: the coins the block
  /// spends, if the caller has them (the index pass); else from `set_spent`
  fn process(&self, w: &mut RwTxn, h: u32, block: Option<&Block>, blocks: Option<&dyn BlockSource>, spent: Option<&[Vec<Coin>]>) -> R<()> {
    crate::with_chain(self.cfg.chain, || self.process_(w, h, block, blocks, spent))
  }

  /// The moves of block `h` (way B): from Ord's first inscription height on; with Ord's log switched on, compared
  fn moves(&self, w: &mut RwTxn, h: u32, b: &Block, spent: Option<&[Vec<Coin>]>) -> R<Vec<chaind_ord::index::entry::Move>> {
    let heights = self.ord.heights();
    if h == 0 || h < heights.first_inscription {
      return Ok(Vec::new());
    }
    let (_, db) = self.db()?;
    let (_, ord) = self.ord.db()?;
    let owned;
    let spent = match spent {
      Some(s) if s.len() == b.txs.len() => s,
      _ => {
        let f = self.spent.get().ok_or_else(|| format!("protocols: block {h}: no amounts of the spent coins"))?;
        owned = f(b, h)?;
        &owned[..]
      }
    };
    let moves = {
      let r: &RwTxn = w;
      let seq_of = |id: &chaind_ord::inscriptions::InscriptionId| -> R<Option<u32>> {
        let v = ord.get(r, &chaind_ord::index::entry::key::id(id))?;
        v.map(|v| v.as_slice().try_into().map(u32::from_be_bytes).map_err(|_| "protocols: sequence number unreadable".to_string())).transpose()
      };
      // the ids are looked up before the occupancy changes: collect them first, Ord's table does not change here
      let mut ids = std::collections::HashMap::new();
      for tx in b.txs.iter().skip(1) {
        let witnesses: Vec<&[Vec<u8>]> = tx.inputs.iter().map(|i| i.witness.as_slice()).collect();
        let n = chaind_ord::inscriptions::ParsedEnvelope::from_witnesses(&witnesses).len() as u32;
        for index in 0..n {
          let id = chaind_ord::inscriptions::InscriptionId { txid: tx.txid.0, index };
          if let Some(seq) = seq_of(&id)? {
            ids.insert(id, seq);
          }
        }
      }
      let lookup = move |id: &chaind_ord::inscriptions::InscriptionId| -> R<Option<u32>> { Ok(ids.get(id).copied()) };
      let mut occ = Occ { db, w: &mut *w, _t: std::marker::PhantomData };
      chaind_ord::index::flow::block_moves(b, h, heights, spent, &lookup, &mut occ)?
    };
    if self.ord.move_log() {
      let logged = log_of(ord, w, h)?;
      if !chaind_ord::index::flow::same_moves(&logged, &moves) {
        return Err(format!("protocols: block {h}: the moves worked out differ from Ord's log: Ord {logged:?}, worked out {moves:?}"));
      }
    }
    Ok(moves)
  }

  fn process_(&self, w: &mut RwTxn, h: u32, block: Option<&Block>, blocks: Option<&dyn BlockSource>, spent: Option<&[Vec<Coin>]>) -> R<()> {
    let (_, db) = self.db()?;
    let (_, ord) = self.ord.db()?;
    if h >= self.cfg.start {
      let prog = self.prog.get().map(|p| p.as_ref());
      let owned;
      // every block from the first inscription on (its spends move inscriptions), and for the EVM every block; never
      // block 0: chaind keeps only the genesis header (sync.rs), its coinbase is unspendable and holds nothing
      // (2026-12-15: tBTC, start 0, stood at "block 0 not readable")
      let needed = h > 0 && (h >= self.ord.heights().first_inscription || prog.is_some());
      let block = match (block, needed) {
        (_, false) => None,
        (Some(b), true) => Some(b),
        (None, true) => {
          owned = blocks.and_then(|s| s.block(h)).ok_or_else(|| format!("protocols: block {h} not readable"))?;
          Some(&owned)
        }
      };
      let moves = match block {
        Some(b) => self.moves(w, h, b, spent)?,
        None => Vec::new(),
      };
      let info = match prog {
        Some(_) => Some(self.info(h, block)?),
        None => None,
      };
      // ord's parents (Bitcoin): blocks LAG deep are settled (cached by Ord); nearer ones are read as they are now
      let ord_sink = &self.ord;
      let txid_at = move |ph: u32, pos: u32| -> R<String> {
        let t = if ph + ord_sink.lag() > h { ord_sink.txid_fresh(ph, pos)? } else { ord_sink.txid_at(ph, pos)? };
        Ok(chaind_ord::inscriptions::inscription_id::txid_hex(&t))
      };
      let extra = Extra { prog, info, txid_at: Some(&txid_at) };
      process_block(db, ord, w, &self.cfg, block, h, &moves, &extra)?;
    }
    self.set_done(w, h)
  }
}

impl BlockSink for ProtocolsSink {
  fn name(&self) -> &'static str {
    self.table
  }

  fn open(&self, env: &Env, w: &mut RwTxn) -> R<()> {
    let db = Db::open(env, w, self.table)?;
    // way B (2026-12-15): a table from before has blocks but no occupancy of its own; it cannot go on from there
    match (db.get(w, DONE)?.is_some(), db.has(w, OCCUPANCY)?) {
      (false, _) => db.put(w, OCCUPANCY, &[1])?,
      (true, true) => {}
      (true, false) => {
        return Err(format!(
          "{}: the table is from before the protocols kept their own occupancy (2026-12-15); reset it (and delete brc20prog with BRC2.0) to rebuild",
          self.table
        ))
      }
    }
    let _ = self.db.set((env.clone(), db));
    Ok(())
  }

  fn connect(&self, w: &mut RwTxn, block: &Block, height: u32, spent: &[Vec<Coin>]) -> R<()> {
    if !self.active.load(Ordering::SeqCst) {
      return Ok(());
    }
    match self.stored_done(w)? {
      Some(d) if height <= d => Ok(()),
      Some(d) if height == d + 1 => self.process(w, height, Some(block), None, Some(spent)),
      // fresh: blocks below the start need nothing
      None if height < self.cfg.start => self.set_done(w, height),
      None if height == self.cfg.start => self.process(w, height, Some(block), None, Some(spent)),
      // a gap (fresh table after a reset, a sink attached late): the catch-up (pending_work) processes it from the
      // movement log before the index takes new blocks
      _ => Ok(()),
    }
  }

  fn disconnect(&self, _w: &mut RwTxn, height: u32) -> R<()> {
    if !self.active.load(Ordering::SeqCst) {
      return Ok(());
    }
    Err(format!("protocols: block {height} should be taken back; there is no undo (reset and replay instead)"))
  }

  fn pending_work(&self, w: &mut RwTxn, blocks: &dyn BlockSource, _indexed: u32) -> R<bool> {
    if !self.active.load(Ordering::SeqCst) {
      return Ok(false);
    }
    let target = self.ord_done(w)?;
    let stored = self.stored_done(w)?;
    // the next block to process; start 0 (Bitcoin testnet4): block 0 itself
    let mut next = match stored {
      Some(d) => d + 1,
      None if self.cfg.start == 0 => 0,
      None => {
        // fresh: nothing below the start height
        let d = target.min(self.cfg.start - 1);
        self.set_done(w, d)?;
        d + 1
      }
    };
    if self.cfg.start > 0 && next < self.cfg.start && next <= target {
      let d = target.min(self.cfg.start - 1);
      self.set_done(w, d)?;
      next = d + 1;
    }
    if next > target {
      return Ok(false);
    }
    // the EVM to where the table is (a layer of Ord's may have run blocks above it)
    self.prog_rewind(stored)?;
    let end = target.min(next.saturating_add(self.chunk() - 1));
    for h in next..=end {
      self.process(w, h, None, Some(blocks), None)?;
    }
    Ok(end < target)
  }

  fn lag(&self) -> u32 {
    self.ord.lag()
  }

  fn done(&self, r: &RoTxn) -> R<u32> {
    // fresh or dormant: as far as ord (the catch-up does the rest), so the index does not feed it every block again
    if !self.active.load(Ordering::SeqCst) {
      return self.ord_done(r);
    }
    match self.stored_done(r)? {
      Some(d) => Ok(d),
      None => self.ord_done(r),
    }
  }

  fn catches_up(&self) -> bool {
    true
  }
}
