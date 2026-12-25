//! Where an inscription is and whose it is: from Ord's tables (its entry, its current place) and the raw blocks those
//! point to. The protocols keep only the sequence number (user 2026-12-24: genesis and current place, once).

use crate::addr::{hex, is_boundary, is_unspendable};
use crate::names::Registration;
use crate::store::{seq_of, Insc, Loc, R};
use arcade_chain::Block;
use chaind_core::kv::RoTxn;
use chaind_ord::index::entry::{key as ordkey, unbound_outpoint, InscriptionEntry, Loc as OrdLoc};
use chaind_ord::index::store::Store as OrdStore;
use chaind_ord::inscriptions::inscription_id::txid_hex;
use chaind_ord::Charm;
use std::collections::HashMap;
use std::ops::Bound;

/// Up to this many ids are read from their blocks, more by one walk through Ord's id table
const BY_BLOCK: usize = 1000;

pub struct Places<'a> {
  r: &'a RoTxn<'a>,
  ord: &'a OrdStore,
  get: &'a dyn Fn(u32) -> Option<Block>,
  cache: HashMap<u32, Block>,
}

impl<'a> Places<'a> {
  pub fn new(r: &'a RoTxn<'a>, ord: &'a OrdStore, get: &'a dyn Fn(u32) -> Option<Block>) -> Self {
    Places { r, ord, get, cache: HashMap::new() }
  }

  fn block(&mut self, h: u32) -> R<&Block> {
    if !self.cache.contains_key(&h) {
      if self.cache.len() >= 16 {
        self.cache.clear();
      }
      let b = (self.get)(h).ok_or_else(|| format!("protocols: block {h} not readable"))?;
      self.cache.insert(h, b);
    }
    Ok(&self.cache[&h])
  }

  pub fn entry(&self, seq: u32) -> R<InscriptionEntry> {
    let v = self.ord.get(self.r, &ordkey::entry(seq))?.ok_or_else(|| format!("protocols: inscription {seq} missing"))?;
    InscriptionEntry::load(&v).ok_or_else(|| format!("protocols: inscription {seq} unreadable"))
  }

  pub fn id(&mut self, seq: u32) -> R<String> {
    let e = self.entry(seq)?;
    let b = self.block(e.height)?;
    let tx = b.txs.get(e.tx as usize).ok_or("protocols: reveal tx missing")?;
    Ok(format!("{}i{}", txid_hex(&tx.txid.0), e.index))
  }

  /// The ids of many inscriptions
  pub fn ids(&mut self, seqs: &[u32]) -> R<HashMap<u32, String>> {
    let mut out = HashMap::with_capacity(seqs.len());
    if seqs.len() <= BY_BLOCK {
      let mut s = seqs.to_vec();
      s.sort_unstable();
      for seq in s {
        out.insert(seq, self.id(seq)?);
      }
      return Ok(out);
    }
    let want: std::collections::HashSet<u32> = seqs.iter().copied().collect();
    self.ord.visit(self.r, b"I", Bound::Excluded(b"J"), false, &mut |k, v| {
      let seq = seq_of(v)?;
      if want.contains(&seq) && k.len() == 37 {
        let txid = k[1..33].try_into().unwrap();
        out.insert(seq, format!("{}i{}", txid_hex(&txid), crate::store::u32_at(k, 33)));
      }
      Ok(true)
    })?;
    if out.len() != want.len() {
      return Err("protocols: inscription ids missing".into());
    }
    Ok(out)
  }

  /// Identity and current place
  pub fn insc(&mut self, seq: u32) -> R<Insc> {
    let id = self.id(seq)?;
    let e = self.entry(seq)?;
    let v = self.ord.get(self.r, &ordkey::satpoint(seq))?.ok_or_else(|| format!("protocols: place of inscription {seq} missing"))?;
    let (loc, owner) = match OrdLoc::load(&v).ok_or_else(|| format!("protocols: place of inscription {seq} unreadable"))? {
      OrdLoc::Special(s) if s.outpoint == unbound_outpoint() => (Loc::Unbound, None),
      OrdLoc::Special(_) => (Loc::Lost, None),
      OrdLoc::At { height, pos, vout, offset } => {
        let tx = self.block(height)?.txs.get(pos as usize).ok_or("protocols: transaction of a place missing")?;
        let script = &tx.outputs.get(vout as usize).ok_or("protocols: output of a place missing")?.script_pubkey;
        if is_unspendable(script) {
          (Loc::Burned, None)
        } else if is_boundary(script) {
          (Loc::Untrackable, None)
        } else {
          (Loc::Output { txid: txid_hex(&tx.txid.0), vout, offset }, Some(hex(script)))
        }
      }
    };
    Ok(Insc {
      id,
      seq,
      number: e.inscription_number,
      height: e.height,
      tx: e.tx,
      index: e.index,
      vindicated: Charm::Vindicated.is_set(e.charms),
      owner,
      loc,
    })
  }

  /// Registrations as the queries show them, from (name, claimed height, sequence number), in the order given
  pub fn registrations(&mut self, list: Vec<(String, Option<u32>, u32)>) -> R<Vec<Registration>> {
    let ids = self.ids(&list.iter().map(|x| x.2).collect::<Vec<_>>())?;
    list
      .into_iter()
      .map(|(name, claimed_height, seq)| {
        let e = self.entry(seq)?;
        Ok(Registration { name, claimed_height, seq, id: ids[&seq].clone(), number: e.inscription_number, height: e.height })
      })
      .collect()
  }
}
