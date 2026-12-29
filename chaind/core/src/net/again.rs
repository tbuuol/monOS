//! A block once more, from another peer: a module found that the copy on disk is not whole. A block's hash does not cover
//! everything in it (Litecoin: not the MWEB part), so a peer can give a changed copy under the right hash while the others
//! have the right one (Litecoin Core: BLOCK_MUTATED, another peer is asked). It is asked for over the lasting connections,
//! one after the other; the first copy that passes takes the place of the one on disk.

use super::*;
use arcade_chain::Block;

/// Peers asked in one go
const PEERS: usize = 8;
/// The longest one peer is waited for
#[cfg(not(test))]
const WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
const WAIT: Duration = Duration::from_secs(2);
/// Blocks whose giver is remembered
const GAVE: usize = 64;

/// What came from the one connection asked: the block, or that it has none
type Came = Option<Vec<u8>>;

#[derive(Default)]
pub(super) struct Again {
    /// one request at a time
    one: Mutex<()>,
    /// the block asked for, the connection, its answer
    asked: Mutex<Option<(Hash256, u64, Option<Came>)>>,
    came: Condvar,
    /// the last blocks that came over these connections, and over which
    gave: Mutex<VecDeque<(Hash256, u64)>>,
    /// where the next round starts among the peers
    turn: AtomicU64,
}

impl Again {
    /// Connection `conn` gave this block, the way every new block comes
    pub(super) fn note(&self, id: Hash256, conn: u64) {
        let mut g = self.gave.lock().unwrap();
        g.push_back((id, conn));
        if g.len() > GAVE {
            g.pop_front();
        }
    }

    fn giver(&self, id: &Hash256) -> Option<u64> {
        self.gave.lock().unwrap().iter().rev().find(|x| x.0 == *id).map(|x| x.1)
    }

    /// A block (or a notfound) from a connection: true if it is the answer waited for here
    pub(super) fn answer(&self, conn: u64, id: &Hash256, raw: Option<&[u8]>) -> bool {
        let mut a = self.asked.lock().unwrap();
        match a.as_mut() {
            Some((i, c, came)) if i == id && *c == conn && came.is_none() => {
                *came = Some(raw.map(|r| r.to_vec()));
                self.came.notify_all();
                true
            }
            _ => false,
        }
    }
}

impl Net {
    /// See the top of the file. `good` is the module's own check of a copy. Err: why the copy on disk stays.
    pub fn block_again(&self, height: u32, id: Hash256, good: &dyn Fn(&Block) -> Result<(), String>) -> Result<(), String> {
        let chain = self.chain().ok_or("chain stopped")?;
        let _one = self.again.one.lock().unwrap();
        let giver = self.again.giver(&id);
        let mut peers: Vec<Arc<Conn>> = self.conns().into_iter().filter(|c| chain.serves_blocks(c.services()) && Some(c.id) != giver).collect();
        let n = peers.len().max(1);
        peers.rotate_left(self.again.turn.fetch_add(1, Ordering::Relaxed) as usize % n);
        // ours before those that came to us, and one that keeps all blocks (NODE_NETWORK) before one that does not
        peers.sort_by_key(|c| (c.kind == Kind::Inbound, c.services() & 1 == 0));
        let mut wrong: Vec<Arc<Conn>> = Vec::new();
        let mut silent = 0;
        for c in peers.into_iter().take(PEERS) {
            if self.stopping() {
                return Err("chain stopped".into());
            }
            if chain.store.id_at(height) != Some(id) {
                return Err("the block is not on the best chain any more".into());
            }
            let Some(raw) = self.ask_once(&chain, &c, id) else {
                silent += 1;
                continue;
            };
            let read = |raw: &[u8]| Block::parse_with(raw, &chain.params.format).map_err(|e| e.to_string());
            if let Err(e) = crate::sync::check_raw(chain.params, id, &raw).and_then(|_| read(&raw)).and_then(|b| good(&b)) {
                self.log(&format!("block {height} {} once more, from peer {} ({}): not whole: {e}", id.to_hex(), c.addr, c.kind.name()));
                wrong.push(c);
                continue;
            }
            // the txindex points into the block: the transactions must lie where they lay (what differs is behind them)
            let starts = |raw: &[u8]| read(raw).and_then(|b| crate::txindex::tx_offsets(&b, raw.len()));
            let old = chain.store.block(height).ok_or("the copy on disk cannot be read")?;
            if starts(&old)? != starts(&raw)? {
                return Err("the copy on disk has other bytes before its last transaction: the txindex would point beside them".into());
            }
            chain.store.replace_block(height, &id, &raw)?;
            // there is a right copy, so who gave another one gave a wrong one. Before that nobody is blamed: the fault
            // could be ours
            let giver = giver.and_then(|g| self.conns().into_iter().find(|x| x.id == g));
            for w in wrong.iter().chain(&giver) {
                self.log(&format!("peer {} ({}) gave a changed copy of block {height}: closed", w.addr, w.kind.name()));
                w.bad.store(true, Ordering::SeqCst);
                w.close();
            }
            self.log(&format!("block {height} {} once more, from peer {} ({}): whole, in place of the copy on disk", id.to_hex(), c.addr, c.kind.name()));
            return Ok(());
        }
        Err(match (wrong.len(), silent) {
            (0, 0) => "no other peer to ask for it".into(),
            (w, s) => format!("{} other peers asked: {w} gave no better copy, {s} gave none", w + s),
        })
    }

    /// Ask one connection for the block and wait for it. None: it has none, said nothing in time, or is gone.
    fn ask_once(&self, chain: &Chain, c: &Arc<Conn>, id: Hash256) -> Option<Vec<u8>> {
        *self.again.asked.lock().unwrap() = Some((id, c.id, None));
        let end = Instant::now() + WAIT;
        let sent = c.post(&Arc::new(encode_message(self.magic, "getdata", &inv_payload(chain.params.format.of_peer(c.services()).block_inv(), &[id]))));
        let mut a = self.again.asked.lock().unwrap();
        while sent && a.as_ref().is_some_and(|x| x.2.is_none()) && Instant::now() < end && !c.is_closed() && !self.stopping() {
            a = self.again.came.wait_timeout(a, Duration::from_millis(200)).unwrap().0;
        }
        a.take().and_then(|x| x.2).flatten()
    }
}
