//! Where the inscriptions of a block go, worked out without Ord's tables (user 2026-12-15, way B: "wie
//! ord-metaprotocols"): the protocols follow every inscription themselves, with an occupancy of their own (which
//! inscriptions lie on which output, at which offset), and get the same list of moves the inscription updater makes,
//! in its order (`InscriptionUpdater::index_inscriptions` + `update_inscription_location`). Nothing of it is kept as
//! history: an output's entry goes when the output is spent.
//!
//! What it needs: the block, the amounts of the coins it spends (the coin index's amount log), the sequence number of a
//! new inscription (Ord's id table, written for good) and the occupancy. Numbers, curses, parents stay Ord's.
//! The location of a sat only depends on amounts (inputs in order, outputs cumulative, the rest into the coinbase after
//! the subsidy and the fees of the earlier transactions, past its outputs lost), so the other inscriptions do not
//! matter for it.

use super::entry::{Move, MoveKind, OutPoint, VOUT_NULL, VOUT_UNBOUND};
use super::updater::{parse_inscriptions, push_inscription, Heights};
use crate::inscriptions::{InscriptionId, ParsedEnvelope};
use crate::Height;
use arcade_chain::Block;
use chaind_core::mempool::Coin;

type R<T> = Result<T, String>;

/// The protocols' occupancy: the inscriptions on an output, in Ord's UTXO-entry format (seq u32 LE, offset varint)
pub trait Occupancy {
  /// The entry of an output, removed (it is being spent); empty when nothing lies on it
  fn take(&mut self, o: &OutPoint) -> R<Vec<u8>>;
  /// The entry of a new output (only called with inscriptions on it)
  fn put(&mut self, o: &OutPoint, entry: &[u8]) -> R<()>;
}

#[derive(Clone, Copy)]
enum Origin {
  New { seq: u32, unbound: bool },
  Old { seq: u32 },
}

#[derive(Clone, Copy)]
struct Flotsam {
  offset: u64,
  origin: Origin,
}

/// The moves of block `height`, in Ord's order; the occupancy is brought to the state after the block.
/// `spent[i]`: the coins tx `i` spends (amounts; the coinbase's list empty). `seq_of`: the sequence number Ord gave a
/// new inscription. Special landings: `VOUT_NULL` (lost to the miner) and `VOUT_UNBOUND` carry offset 0 here (Ord
/// counts them up; nothing reads it).
pub fn block_moves(
  block: &Block,
  height: u32,
  heights: Heights,
  spent: &[Vec<Coin>],
  seq_of: &dyn Fn(&InscriptionId) -> R<Option<u32>>,
  occ: &mut dyn Occupancy,
) -> R<Vec<Move>> {
  crate::sat::with_coin(heights.coin, || block_moves_(block, height, heights, spent, seq_of, occ))
}

fn block_moves_(
  block: &Block,
  height: u32,
  heights: Heights,
  spent: &[Vec<Coin>],
  seq_of: &dyn Fn(&InscriptionId) -> R<Option<u32>>,
  occ: &mut dyn Occupancy,
) -> R<Vec<Move>> {
  let mut moves = Vec::new();
  if height < heights.first_inscription {
    return Ok(moves);
  }
  let subsidy = Height(height).subsidy();
  // what went to fees so far: lands in the coinbase after the subsidy (Ord's `reward`)
  let mut reward = subsidy;
  let mut pending: Vec<Flotsam> = Vec::new();

  // as Ord: every transaction but the coinbase in order, the coinbase last; MWEB's HogEx is not in Ord
  for (pos, tx) in block.txs.iter().enumerate().skip(1).chain(block.txs.iter().enumerate().take(1)) {
    if tx.hogex {
      continue;
    }
    let pos = u32::try_from(pos).unwrap();
    let txid = tx.txid.0;
    let coinbase = pos == 0;
    let total_output_value: u64 = tx.outputs.iter().map(|o| o.value).sum();
    let mut floating: Vec<Flotsam> = Vec::new();
    let mut total_input_value = 0u64;

    let witnesses: Vec<&[Vec<u8>]> = tx.inputs.iter().map(|i| i.witness.as_slice()).collect();
    let envelopes = ParsedEnvelope::from_witnesses(&witnesses);
    let mut envelopes = envelopes.into_iter().peekable();
    let mut id_counter = 0u32;

    for (input_index, txin) in tx.inputs.iter().enumerate() {
      if txin.prevout.is_null() {
        total_input_value += subsidy;
        continue;
      }
      let coins = spent.get(pos as usize).ok_or_else(|| format!("flow: block {height}: no coins for tx {pos}"))?;
      let value = coins.get(input_index).ok_or_else(|| format!("flow: block {height}: tx {pos} input {input_index} has no amount"))?.value;

      let outpoint = OutPoint { txid: txin.prevout.txid.0, vout: txin.prevout.vout };
      let entry = occ.take(&outpoint)?;
      let mut transferred = parse_inscriptions(&entry)?;
      transferred.sort_by_key(|(seq, _)| *seq);
      for (seq, off) in transferred {
        floating.push(Flotsam { offset: total_input_value + off, origin: Origin::Old { seq } });
      }

      let offset = total_input_value;
      total_input_value += value;

      while let Some(inscription) = envelopes.peek() {
        if inscription.input != u32::try_from(input_index).unwrap() {
          break;
        }
        let id = InscriptionId { txid, index: id_counter };
        let seq = seq_of(&id)?.ok_or_else(|| format!("flow: block {height}: Ord has no inscription {id}"))?;
        let at = inscription.payload.pointer().filter(|&p| p < total_output_value).unwrap_or(offset);
        // Ord: unbound when the input carries nothing or an unrecognized even field (its curse is the same field)
        let unbound = value == 0 || inscription.payload.unrecognized_even_field;
        floating.push(Flotsam { offset: at, origin: Origin::New { seq, unbound } });
        envelopes.next();
        id_counter += 1;
      }
    }

    if coinbase {
      floating.append(&mut pending);
    }
    // stable, as Ord's sort_by_key
    floating.sort_by_key(|f| f.offset);
    let mut inscriptions = floating.into_iter().peekable();

    let mut entries: Vec<Vec<u8>> = vec![Vec::new(); tx.outputs.len()];
    let mut output_value = 0u64;
    for (vout, txout) in tx.outputs.iter().enumerate() {
      let end = output_value + txout.value;
      while let Some(f) = inscriptions.peek().copied() {
        if f.offset >= end {
          break;
        }
        inscriptions.next();
        let offset = f.offset - output_value;
        match f.origin {
          Origin::New { seq, unbound: true } => moves.push(Move { seq, pos, kind: MoveKind::Created, vout: VOUT_UNBOUND, offset: 0 }),
          Origin::New { seq, unbound: false } => {
            moves.push(Move { seq, pos, kind: MoveKind::Created, vout: vout as u32, offset });
            push_inscription(&mut entries[vout], seq, offset);
          }
          Origin::Old { seq } => {
            moves.push(Move { seq, pos, kind: MoveKind::Moved, vout: vout as u32, offset });
            push_inscription(&mut entries[vout], seq, offset);
          }
        }
      }
      output_value = end;
    }
    for (vout, e) in entries.iter().enumerate() {
      if !e.is_empty() {
        occ.put(&OutPoint { txid, vout: vout as u32 }, e)?;
      }
    }

    if coinbase {
      // past the coinbase's outputs: lost (an unbound new one stays unbound)
      for f in inscriptions {
        let m = match f.origin {
          Origin::New { seq, unbound: true } => Move { seq, pos, kind: MoveKind::Created, vout: VOUT_UNBOUND, offset: 0 },
          Origin::New { seq, unbound: false } => Move { seq, pos, kind: MoveKind::Created, vout: VOUT_NULL, offset: 0 },
          Origin::Old { seq } => Move { seq, pos, kind: MoveKind::Moved, vout: VOUT_NULL, offset: 0 },
        };
        moves.push(m);
      }
    } else {
      // spent as fee: an old one gets its entry here, where it lands follows with the coinbase
      let rest: Vec<Flotsam> = inscriptions.collect();
      for f in &rest {
        if let Origin::Old { seq } = f.origin {
          moves.push(Move { seq, pos, kind: MoveKind::Fee, vout: VOUT_NULL, offset: 0 });
        }
      }
      pending.extend(rest.into_iter().map(|f| Flotsam { offset: reward + f.offset - output_value, ..f }));
      reward += total_input_value - output_value;
    }
  }
  Ok(moves)
}

/// Two move lists the same, as the protocols read them (the offsets of special landings are Ord's counters)
pub fn same_moves(a: &[Move], b: &[Move]) -> bool {
  a.len() == b.len()
    && a.iter().zip(b).all(|(x, y)| {
      let special = x.vout == VOUT_NULL || x.vout == VOUT_UNBOUND;
      x.seq == y.seq && x.pos == y.pos && x.kind == y.kind && x.vout == y.vout && (special || x.offset == y.offset)
    })
}
