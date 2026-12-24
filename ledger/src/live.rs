//! Was nicht im Ledger steht und trotzdem gefragt wird: wartende Transaktionen, Blockzeiten, in welchem Block eine
//! Transaktion steht, unverbrauchte Ausgaben (alles vom eigenen Knoten) - und die Liste der Inschriften im RAM, damit
//! nicht jede Anfrage einer App Tausende Zeilen liest.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use arcade_chain::tx::OutPoint;
use arcade_chain::{Hash256, Tx};
use arcade_ledger::engine;
use arcade_ledger::extract::{class_b_marker, detect_class, extract, ArcadeTx, Prevout};
use serde_json::{json, Value};

use crate::sync::Led;

/// So lange gilt der gelesene Mempool
const POOL_FRESH: Duration = Duration::from_secs(3);
const POOL_MOST: usize = 5_000;
/// gemerkte Zeiten und Fundstellen
const KNOWN_MOST: usize = 200_000;

/// So viele wartende Nachrichten je Antwort (die neuesten)
const MSGS_MOST: usize = 500;

/// Die arcm-Bytes einer privaten Nachricht, die in einer Transaktion steht
fn single(payload: &[u8]) -> Option<&[u8]> {
    let a = arcade_ledger::messages::arcm_of(payload)?;
    (arcade_msg::envelope::Header::parse(a)?.0.kind == arcade_msg::envelope::SINGLE).then_some(a)
}

struct Waiting {
    tx: Tx,
    /// None: noch nicht zu lesen (eine ausgegebene Transaktion fehlt); Some(None): keine der Arcade
    ours: Option<Option<ArcadeTx>>,
}

#[derive(Default)]
struct Pool {
    at: Option<Instant>,
    order: Vec<[u8; 32]>,
    txs: HashMap<[u8; 32], Waiting>,
}

/// Ein Wert, der zu einem obersten Block gehoert
type AtTip<T> = Mutex<Option<(Hash256, Arc<T>)>>;

#[derive(Default)]
pub struct Live {
    pool: Mutex<Pool>,
    times: Mutex<HashMap<[u8; 32], u32>>,
    places: Mutex<HashMap<[u8; 32], (u32, Hash256)>>,
    insc: AtTip<Vec<Value>>,
    items: AtTip<Vec<Value>>,
    traded: AtTip<crate::market::Traded>,
}

impl Led {
    fn at_tip<T>(&self, slot: &AtTip<T>, make: impl FnOnce() -> T) -> Arc<T> {
        let tip = self.db.height().ok().flatten().and_then(|h| self.db.hash_at(0, h).ok().flatten()).unwrap_or(Hash256::ZERO);
        let mut g = slot.lock().unwrap();
        if let Some((_, v)) = g.as_ref().filter(|(t, _)| *t == tip) {
            return v.clone();
        }
        let v = Arc::new(make());
        *g = Some((tip, v.clone()));
        v
    }

    fn table(&self, t: &str) -> Vec<Value> {
        let rows = self.db.store(0).read(|r| r.scan_prefix(t, &self.c().to_be_bytes())).unwrap_or_default();
        rows.into_iter().filter_map(|(_, v)| serde_json::from_slice(&v).ok()).collect()
    }

    pub fn c(&self) -> u16 {
        self.chain.params.chain_no
    }

    /// Alle Inschriften, neueste zuerst
    pub fn inscriptions(&self) -> Arc<Vec<Value>> {
        self.at_tip(&self.live.insc, || {
            let mut v = self.table(engine::INSCRIPTION);
            v.sort_by_key(|i| std::cmp::Reverse(i["number"].as_u64()));
            v
        })
    }

    /// Alle Zeilen der Sammlungen: {txid, creator, collection, edition, name}
    pub fn collection_items(&self) -> Arc<Vec<Value>> {
        self.at_tip(&self.live.items, || self.table(engine::COLLECTION))
    }

    /// Alle Abschluesse des Markts (sie stehen in den Zeilen der Bloecke: fast eine Sekunde zu lesen)
    pub fn traded(&self) -> Arc<crate::market::Traded> {
        self.at_tip(&self.live.traded, || crate::market::Traded::read(self))
    }

    pub fn inscription(&self, key: &str) -> Option<Value> {
        arcade_ledger::content::inscription(&self.db, self.c(), key.trim().trim_start_matches('#').to_lowercase().as_str())
    }

    /// Den Mempool des Knotens nachlesen, wenn er aelter als POOL_FRESH ist; ist der Knoten weg, gilt er als leer
    fn with_pool<T>(&self, f: impl FnOnce(&Pool) -> T) -> T {
        let mut p = self.live.pool.lock().unwrap();
        if p.at.is_none_or(|t| t.elapsed() > POOL_FRESH) {
            if self.read_pool(&mut p).is_err() {
                *p = Pool::default();
            }
            p.at = Some(Instant::now());
        }
        f(&p)
    }

    fn read_pool(&self, p: &mut Pool) -> Result<(), String> {
        let mut ids = self.node.waiting()?;
        ids.truncate(POOL_MOST);
        let there: HashSet<[u8; 32]> = ids.iter().map(|i| i.0).collect();
        p.txs.retain(|k, _| there.contains(k));
        let params = self.chain.params;
        let new: Vec<Hash256> = ids.iter().filter(|i| !p.txs.contains_key(&i.0)).copied().collect();
        let marker = class_b_marker(params);
        for (id, got) in new.iter().zip(self.node.txs(&new)?) {
            let Some(tx) = got.and_then(|(raw, _)| Tx::parse_with(&raw, &params.format).ok()) else { continue };
            let ours = detect_class(&tx, &marker, params).is_none().then_some(None);
            p.txs.insert(id.0, Waiting { tx, ours });
        }
        p.order = ids.iter().map(|i| i.0).filter(|i| p.txs.contains_key(i)).collect();
        for id in p.order.clone() {
            if p.txs[&id].ours.is_some() {
                continue;
            }
            let tx = p.txs[&id].tx.clone();
            // was wartet, steht hier; der Rest beim Knoten
            let ask: Vec<Hash256> = tx.inputs.iter().map(|i| i.prevout.txid).filter(|t| !p.txs.contains_key(&t.0)).collect();
            let mut have: HashMap<[u8; 32], Tx> = HashMap::new();
            for (t, got) in ask.iter().zip(self.node.txs(&ask)?) {
                if let Some(x) = got.and_then(|(raw, _)| Tx::parse_with(&raw, &params.format).ok()) {
                    have.insert(t.0, x);
                }
            }
            let prev: Option<Vec<Prevout>> = tx.inputs.iter().map(|i| {
                let from = p.txs.get(&i.prevout.txid.0).map(|w| &w.tx).or_else(|| have.get(&i.prevout.txid.0))?;
                from.outputs.get(i.prevout.vout as usize).map(|o| Prevout { value: o.value, script: o.script_pubkey.clone() })
            }).collect();
            if let Some(prev) = prev {
                p.txs.get_mut(&id).unwrap().ours = Some(extract(&tx, &prev, params).and_then(|r| r.ok()));
            }
        }
        Ok(())
    }

    /// Die wartenden Transaktionen der Arcade: (txid, gelesen)
    pub fn waiting(&self) -> Vec<(Hash256, ArcadeTx)> {
        self.with_pool(|p| p.order.iter().filter_map(|i| Some((Hash256(*i), p.txs[i].ours.clone()??))).collect())
    }

    /// Private Nachrichten im Mempool (Nutzer 2026-12-24), wie arcade-v1 msgsvc.rs nur die aus EINER Transaktion: die
    /// Teile einer langen kommen mit den Bloecken. {txid, from, payload} wie die Zeilen von msg.v1.cand, neueste zuletzt
    pub fn waiting_messages(&self) -> Vec<Value> {
        let mut v: Vec<Value> = self.waiting().iter().filter_map(|(id, atx)| {
            Some(json!({"txid": id.to_hex(), "from": atx.sender, "payload": hex::encode(single(&atx.payload)?)}))
        }).collect();
        v.drain(..v.len().saturating_sub(MSGS_MOST));
        v
    }

    pub fn is_waiting(&self, id: &Hash256) -> bool {
        self.with_pool(|p| p.txs.contains_key(&id.0))
    }

    /// Je Ausgabe: (in einem Block und dort unverbraucht, von einer wartenden Transaktion ausgegeben)
    pub fn coins(&self, outs: &[OutPoint]) -> Result<Vec<(bool, bool)>, String> {
        let there = self.node.unspent(outs)?;
        let spent: HashSet<([u8; 32], u32)> = self.with_pool(|p| p.txs.values().flat_map(|w| w.tx.inputs.iter().map(|i| (i.prevout.txid.0, i.prevout.vout))).collect());
        Ok(outs.iter().zip(there).map(|(o, t)| (t, spent.contains(&(o.txid.0, o.vout)))).collect())
    }

    /// Die Zeiten der Bloecke auf diesen Hoehen, in einer Frage an den Knoten (er braucht je Frage rund 100 ms, egal wie
    /// viel darin steht); gemerkt
    pub fn times(&self, hs: &[u32]) -> Vec<Option<u32>> {
        let ids: Vec<Option<Hash256>> = hs.iter().map(|h| self.db.hash_at(0, *h).ok().flatten()).collect();
        let mut need: Vec<Hash256> = {
            let m = self.live.times.lock().unwrap();
            ids.iter().flatten().filter(|i| !m.contains_key(&i.0)).copied().collect()
        };
        need.sort_unstable_by_key(|i| i.0);
        need.dedup();
        let got = if need.is_empty() { vec![] } else { self.node.times(&need).unwrap_or_default() };
        let mut m = self.live.times.lock().unwrap();
        let out = |m: &HashMap<[u8; 32], u32>| ids.iter().map(|i| m.get(&i.as_ref()?.0).copied()).collect();
        if m.len() + need.len() > KNOWN_MOST {
            m.clear();
        }
        m.extend(need.iter().map(|i| i.0).zip(got));
        out(&m)
    }

    pub fn time_at(&self, h: u32) -> Option<u32> {
        self.times(&[h])[0]
    }

    pub fn tip_time(&self) -> u64 {
        self.db.height().ok().flatten().and_then(|h| self.time_at(h)).unwrap_or(0) as u64
    }

    /// In welchem Block jede Transaktion steht; None: wartet oder unbekannt. Gemerkt, solange dort noch derselbe Block ist
    pub fn places(&self, ids: &[Hash256]) -> Result<Vec<Option<u32>>, String> {
        let at = |h: u32| self.db.hash_at(0, h).ok().flatten();
        let mut out: Vec<Option<u32>> = {
            let m = self.live.places.lock().unwrap();
            ids.iter().map(|i| m.get(&i.0).copied()).collect::<Vec<_>>()
        }.into_iter().map(|p| p.filter(|(h, b)| at(*h) == Some(*b)).map(|p| p.0)).collect();
        let need: Vec<usize> = (0..ids.len()).filter(|i| out[*i].is_none()).collect();
        if need.is_empty() {
            return Ok(out);
        }
        let ask: Vec<Hash256> = need.iter().map(|i| ids[*i]).collect();
        let got = self.node.heights(&self.chain, &ask)?;
        let mut m = self.live.places.lock().unwrap();
        if m.len() + need.len() > KNOWN_MOST {
            m.clear();
        }
        for (i, h) in need.into_iter().zip(got) {
            out[i] = h;
            if let Some((h, b)) = h.and_then(|h| Some((h, at(h)?))) {
                m.insert(ids[i].0, (h, b));
            }
        }
        Ok(out)
    }

    pub fn place(&self, id: &Hash256) -> Result<Option<u32>, String> {
        Ok(self.places(&[*id])?[0])
    }
}

#[cfg(test)]
mod tests {
    use super::single;

    #[test]
    fn only_messages_of_one_transaction_wait_in_sight() {
        let any = |arcm: &[u8]| [&[0, 0, 0, 200][..], b"arcm", arcm].concat();
        assert!(single(&any(&[1, 1, 0, 2, 9, 9])).is_some_and(|a| a == [&b"arcm"[..], &[1, 1, 0, 2, 9, 9]].concat()));
        for other in [2u8, 3, 4, 6] {
            assert!(single(&any(&[1, other, 0, 2, 9, 9, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])).is_none(), "{other}");
        }
        assert!(single(b"").is_none() && single(&[0, 0, 0, 0, b'a', b'r', b'c', b'm', 1, 1, 0, 0]).is_none());
    }
}
