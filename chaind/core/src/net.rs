//! The connections of a chain to its network, as Bitcoin and Litecoin Core keep them (plan 2026-12-09,
//! /state/log/chaind-net-core-plan-2026-12-09.md, user: "bau chaind endlich solide"):
//!
//! - ONE lasting connection per peer for transactions, block announcements, blocks made here, addresses and pings. Before,
//!   every sent transaction and staked block went out over short extra connections of its own.
//! - The SYNC is not in here (user 2026-12-09): headers and blocks are fetched by sync.rs over its own connections, with
//!   its own peer book and the chain.conf values (per_peer, downloaders, batch), as before. A block announced here wakes
//!   the header thread; since 2026-12-11 (user, plan /state/log/header-relay-plan-2026-12-11.md) in Live its headers are
//!   also taken from here (sendheaders, getheaders over this connection) and, when only a few blocks are new, their
//!   blocks are fetched over the same connection (Core). The header thread and the downloaders stay as the fallback, and
//!   Init is theirs alone. In the first sync (stage init) no outbound connection is opened here.
//! - outbound: `outbound` (8) full-relay connections and `block_relay` (2) block-relay-only ones (Core's protection
//!   against being cut off: they carry no transactions and no addresses), at most one per address and per network group
//!   (/16, IPv6 /32). One that ends is replaced by ONE new connection; an address is tried again only 10 min after its
//!   last attempt (peers.rs, Core's rule).
//! - inbound (listen.rs takes them, with its limits): equal peers once the handshake is done. They hear of our blocks
//!   and transactions, and may fetch them (user 2026-12-09, E1: signed transactions
//!   from the mempool may go out on the listen port; nothing that comes in can move coins).
//! - transactions: every one the mempool takes (ours from the RPC, or one a peer sent) is announced (inv) to every
//!   peer that relays transactions and does not know it yet; getdata is answered with the witness when the flag asks
//!   for it, without it otherwise. Transactions of others are asked for with the witness flag on SegWit chains.
//! - what goes to several peers (announcements, a block made here, pings) is put into each peer's queue and written by
//!   its own thread: a peer that takes nothing holds up neither the others nor the answer to sendrawtransaction
//!   (2026-12-25: one did, for 67 s).
//! - pings every 2 min; a peer silent for 20 min, or whose pong does not come within 20 min, is closed (Core).
//!
//! The checks stay where they were: headers (sync.rs), blocks (sync.rs check_raw + module), transactions (mempool.rs).

use crate::log::log;
use crate::mempool::{CoinSource, Mempool};
use crate::module::Stage;
use crate::peers::{Lease, PeerBook};
use crate::sync::{Chain, Relayed};
use arcade_chain::encode::write_varint;
use arcade_chain::format::{MSG_MWEB_FLAG, MSG_WITNESS_FLAG, NODE_WITNESS};
use arcade_chain::hash::sha256d;
use arcade_chain::p2p::{encode_message, parse_addr, parse_version, PeerVersion, MSG_BLOCK, MSG_TX};
use arcade_chain::Hash256;
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

mod again;

/// Core: MAX_OUTBOUND_FULL_RELAY_CONNECTIONS, MAX_BLOCK_RELAY_ONLY_CONNECTIONS
pub const OUTBOUND: usize = 8;
pub const BLOCK_RELAY: usize = 2;
/// Core: PING_INTERVAL, TIMEOUT_INTERVAL
const PING_EVERY: Duration = Duration::from_secs(120);
const SILENT: Duration = Duration::from_secs(20 * 60);
/// connecting out: the TCP connect and the handshake each
const CONNECT: Duration = Duration::from_secs(5);
const HANDSHAKE: Duration = Duration::from_secs(30);
#[cfg(not(test))]
const WRITE: Duration = Duration::from_secs(60);
#[cfg(test)]
mod feature_tests {
    use super::feature;

    #[test]
    fn a_feature_is_told_between_version_and_verack() {
        let msg = |id: usize, data: usize| {
            let len = |n: usize| if n < 253 { vec![n as u8] } else { [&[253][..], &(n as u16).to_le_bytes()].concat() };
            [len(id), vec![b'x'; id], len(data), vec![1; data]].concat()
        };
        for (id, data) in [(4, 0), (80, 512), (20, 252), (20, 253)] {
            feature(&msg(id, data), Some(70017), false).unwrap();
        }
        for (id, data) in [(0, 0), (3, 0), (81, 0), (10, 513)] {
            assert!(feature(&msg(id, data), Some(70017), false).is_err(), "{id} {data}");
        }
        let good = msg(8, 3);
        assert!(feature(&good[..good.len() - 1], Some(70017), false).is_err());
        assert!(feature(&[&good[..], &[0]].concat(), Some(70017), false).is_err());
        assert!(feature(&good, Some(70016), false).is_err() && feature(&good, None, false).is_err() && feature(&good, Some(70017), true).is_err());
        assert!(feature(&[], Some(70017), false).is_err() && feature(&[8], Some(70017), false).is_err());
    }
}

#[cfg(test)]
const WRITE: Duration = Duration::from_secs(4);
/// at most this many outbound connection attempts at a time
const CONNECTING: usize = 3;
/// messages: blocks may be big, everything else is small (Core: MAX_PROTOCOL_MESSAGE_LENGTH 4,000,000)
const MAX_SMALL: usize = 4_000_000;
const MAX_BIG: usize = arcade_chain::p2p::MAX_MESSAGE;
/// transaction ids remembered per peer (what it knows from us or told us)
const KNOWN_MAX: usize = 50_000;
/// transactions asked for and not yet come, per peer
const ASKED_MAX: usize = 5_000;
/// items in one inv/getdata
const MAX_INV: usize = 50_000;
/// Bytes that may wait for a peer that takes nothing; more is left out for it
const QUEUE_MAX: usize = 8_000_000;
/// Peers that must have seen us at the same address before we announce it (one alone could be wrong or lie).
const SEEN_MIN: u32 = 2;
/// Blocks the index may be behind the headers and the mempool still takes transactions.
const MAX_LAG: u32 = 6;
/// NODE_BLOOM: the peer serves bloom filters, and with them the `mempool` request (BIP111).
const NODE_BLOOM: u64 = 1 << 2;
/// A block asked for over a lasting connection (plan 2026-12-11) that has not come in this long goes back to the
/// downloaders (20 s since 2026-12-26: on Bitcoin testnet every eighth block was announced by a node that never gave it, and
/// 60 s went by before another one was asked)
#[cfg(not(test))]
const RELAY_BLOCK_WAIT: Duration = Duration::from_secs(20);
#[cfg(test)]
const RELAY_BLOCK_WAIT: Duration = Duration::from_secs(2);
/// Headers in a row from one peer that do not connect: up to this many we ask it with our locator, then they only
/// wake the header thread (Core: MAX_UNCONNECTING_HEADERS 10)
const MAX_UNCONNECTING: u32 = 8;
/// At most one getheaders for a block inv per connection in this time
const HDR_ASK_GAP: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// outbound, blocks and transactions
    Full,
    /// outbound, blocks only (Core's block-relay-only)
    BlockOnly,
    Inbound,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Full => "outbound-full-relay",
            Kind::BlockOnly => "block-relay-only",
            Kind::Inbound => "inbound",
        }
    }
}

/// A bounded set of ids (oldest out first).
#[derive(Default)]
struct Known {
    set: HashSet<Hash256>,
    order: VecDeque<Hash256>,
}

impl Known {
    fn insert(&mut self, id: Hash256) -> bool {
        if !self.set.insert(id) {
            return false;
        }
        self.order.push_back(id);
        while self.order.len() > KNOWN_MAX {
            if let Some(o) = self.order.pop_front() {
                self.set.remove(&o);
            }
        }
        true
    }
    #[cfg(test)]
    fn contains(&self, id: &Hash256) -> bool {
        self.set.contains(id)
    }
}

/// `feature` (BIP434, Bitcoin Core 32 net_processing.cpp): an optional feature the peer knows, by name, with data of its
/// own. We know none and ask for none. It comes after the version and before the verack, from a peer with protocol 70017;
/// any other time, or not well formed, ends the connection, as Core does.
fn feature(p: &[u8], version: Option<i32>, acked: bool) -> Result<(), String> {
    if acked || version.is_none_or(|v| v < 70017) {
        return Err("feature at the wrong time".into());
    }
    // the name (4 to 80 characters), then the data (up to 512 bytes); both lengths fit a CompactSize of one or three bytes
    let part = |b: &[u8]| -> Option<(usize, usize)> {
        match *b.first()? {
            n @ 0..=252 => Some((1, n as usize)),
            253 => Some((3, u16::from_le_bytes(b.get(1..3)?.try_into().ok()?) as usize)).filter(|x| x.1 >= 253),
            _ => None,
        }
    };
    let ok = part(p).and_then(|(a, n)| {
        let rest = p.get(a + n..)?;
        let (b, m) = part(rest)?;
        Some((4..=80).contains(&n) && m <= 512 && rest.len() == b + m)
    });
    if ok == Some(true) { Ok(()) } else { Err("bad feature".into()) }
}

/// One connected peer, inbound or outbound, after the handshake.
pub struct Conn {
    pub id: u64,
    pub addr: SocketAddr,
    pub kind: Kind,
    pub version: PeerVersion,
    /// the peer wants transactions announced (its version's relay flag), and this is no block-relay-only connection
    pub relay_txs: bool,
    pub since: Instant,
    /// a kept peer (chain.conf keep_peer=, user 2026-12-16): we never close it; no idle, pong or write timeout, a
    /// wrong message is skipped. Only the peer itself, or TCP finding it gone (keepalive), ends the connection.
    pub keep: bool,
    w: Mutex<TcpStream>,
    /// messages waiting for the writer thread, and their bytes (`post`)
    queue: Mutex<(VecDeque<Arc<Vec<u8>>>, usize)>,
    queued: Condvar,
    /// a second handle to the socket, for close(): it must not wait for a writer that holds `w`
    sh: TcpStream,
    magic: [u8; 4],
    closed: AtomicBool,
    /// the peer sent something wrong: it rests (peers.rs)
    bad: AtomicBool,
    /// its verack is there (an incoming peer's comes after we have taken it in)
    acked: AtomicBool,
    lease: Mutex<Option<Lease>>,
    known: Mutex<Known>,
    asked: Mutex<HashSet<Hash256>>,
    last_recv: Mutex<Instant>,
    ping: Mutex<Option<(u64, Instant)>>,
    last_ping: Mutex<Instant>,
    pub ping_ms: AtomicU64,
    pub bytes_in: AtomicU64,
    pub bytes_out: AtomicU64,
    /// our last getheaders over this connection, and its headers in a row that did not connect
    hdr_asked: Mutex<Option<Instant>>,
    unconnecting: AtomicU32,
    /// new blocks asked for over this connection: id -> (height, since when)
    blocks: Mutex<HashMap<Hash256, (u32, Instant)>>,
}

impl Conn {
    /// Write a message and wait until the peer has taken it: only for the thread that reads this connection (answers).
    fn send(&self, cmd: &str, payload: &[u8]) -> bool {
        self.write(&encode_message(self.magic, cmd, payload))
    }

    /// Put a message (`encode_message`) into the peer's queue, without waiting for the peer: for every other thread.
    /// false: closed, or too much is waiting for it already.
    fn post(&self, m: &Arc<Vec<u8>>) -> bool {
        let mut q = self.queue.lock().unwrap();
        if self.is_closed() || (!q.0.is_empty() && q.1 + m.len() > QUEUE_MAX) {
            return false;
        }
        q.0.push_back(m.clone());
        q.1 += m.len();
        self.queued.notify_one();
        true
    }

    /// The writer thread: writes the queue out until the connection ends.
    fn write_queue(&self) {
        loop {
            let m = {
                let mut q = self.queue.lock().unwrap();
                loop {
                    if self.is_closed() {
                        return;
                    }
                    if let Some(m) = q.0.pop_front() {
                        q.1 -= m.len();
                        break m;
                    }
                    q = self.queued.wait(q).unwrap();
                }
            };
            self.write(&m);
        }
    }

    fn write(&self, m: &[u8]) -> bool {
        if self.is_closed() {
            return false;
        }
        let ok = self.w.lock().unwrap().write_all(m).is_ok();
        if ok {
            self.bytes_out.fetch_add(m.len() as u64, Ordering::Relaxed);
        } else {
            self.close();
        }
        ok
    }

    /// Close the connection (its reader ends and takes it out of the table).
    pub fn close(&self) {
        {
            // under the queue's lock, so that the writer cannot miss it between its look and its wait
            let _q = self.queue.lock().unwrap();
            self.closed.store(true, Ordering::SeqCst);
            self.queued.notify_all();
        }
        let _ = self.sh.shutdown(Shutdown::Both);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn services(&self) -> u64 {
        self.version.services
    }
}

/// What the chain's mempool needs to check transactions: set once the module gives its coins.
struct TxSide {
    mempool: Arc<Mutex<Mempool>>,
    coins: Arc<dyn CoinSource>,
}

pub struct Net {
    chain: Weak<Chain>,
    name: String,
    magic: [u8; 4],
    conns: Mutex<Vec<Arc<Conn>>>,
    next_id: AtomicU64,
    /// outbound attempts under way (until the handshake is done or failed): they count as connections
    pending: Mutex<Vec<(SocketAddr, Kind)>>,
    /// the addresses for these connections: a book of its own, so they never take a place (per_peer) or a turn from
    /// the sync's connections; it starts with the sync's addresses and takes in new ones from there
    book: Arc<PeerBook>,
    txs: Mutex<Option<TxSide>>,
    pub outbound: usize,
    pub block_relay: usize,
    /// our own address for others: the port we listen on, and per public IPv4 address how many peers saw us there
    advertise: Mutex<Option<u16>>,
    seen_as: Mutex<HashMap<Ipv4Addr, u32>>,
    said: Mutex<Option<(Ipv4Addr, u16)>>,
    /// own transactions (from the RPC): announced to / fetched by how many peers (for the log)
    own: Mutex<HashMap<Hash256, (usize, usize)>>,
    stopping: AtomicBool,
    /// new headers and blocks over these connections since the last log line (at most one a minute)
    relayed: Mutex<(Instant, u32, u32)>,
    /// blocks asked for once more (net/again.rs)
    again: again::Again,
}

impl Net {
    pub fn new(chain: Weak<Chain>, name: &str, magic: [u8; 4], sync_book: &PeerBook, outbound: usize, block_relay: usize) -> Arc<Net> {
        Arc::new(Net {
            chain,
            name: name.to_string(),
            magic,
            conns: Mutex::new(Vec::new()),
            next_id: AtomicU64::new(1),
            pending: Mutex::new(Vec::new()),
            book: PeerBook::new(sync_book.addrs(), 1, sync_book.max, sync_book.pause),
            txs: Mutex::new(None),
            outbound,
            block_relay,
            advertise: Mutex::new(None),
            seen_as: Mutex::new(HashMap::new()),
            said: Mutex::new(None),
            own: Mutex::new(HashMap::new()),
            stopping: AtomicBool::new(false),
            relayed: Mutex::new((Instant::now(), 0, 0)),
            again: again::Again::default(),
        })
    }

    fn chain(&self) -> Option<Arc<Chain>> {
        self.chain.upgrade()
    }

    fn log(&self, s: &str) {
        log(&self.name, s);
    }

    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst) || self.chain().is_none_or(|c| c.progress.stop.load(Ordering::Relaxed))
    }

    /// The chain takes transactions from now on (its module gives the coins to check them against).
    pub fn set_txs(&self, mempool: Arc<Mutex<Mempool>>, coins: Arc<dyn CoinSource>) {
        *self.txs.lock().unwrap() = Some(TxSide { mempool, coins });
    }

    pub fn takes_txs(&self) -> bool {
        self.txs.lock().unwrap().is_some()
    }

    /// The chain listens on `port` (listen=): from now on our address goes to every full-relay peer after the handshake.
    pub fn advertise_port(&self, port: u16) {
        *self.advertise.lock().unwrap() = Some(port);
    }

    pub fn conns(&self) -> Vec<Arc<Conn>> {
        self.conns.lock().unwrap().iter().filter(|c| !c.is_closed()).cloned().collect()
    }

    /// (full-relay outbound, block-relay-only, inbound) connected now
    pub fn counts(&self) -> (usize, usize, usize) {
        let cs = self.conns();
        let n = |k: Kind| cs.iter().filter(|c| c.kind == k).count();
        (n(Kind::Full), n(Kind::BlockOnly), n(Kind::Inbound))
    }

    /// The chain stops: every connection is closed now, so the readers end at once.
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        for c in self.conns.lock().unwrap().iter() {
            c.close();
        }
    }

    // ---- transactions ----

    /// Whether unconfirmed transactions can be checked now: the chain is Live and its index at most a few blocks behind.
    pub fn ready(&self) -> Result<(), String> {
        let c = self.chain().ok_or("chain stopped")?;
        if c.stage() == Stage::Init {
            return Err("the chain is still in its first sync (stage init)".into());
        }
        let g = self.txs.lock().unwrap();
        let t = g.as_ref().ok_or("this chain takes no transactions")?;
        let (at, htip) = (t.coins.height(), c.htip());
        if at + MAX_LAG < htip {
            return Err(format!("the index is at block {at}, the headers at {htip}: still catching up"));
        }
        Ok(())
    }

    fn accept(&self, raw: &[u8]) -> Result<Hash256, String> {
        let c = self.chain().ok_or("chain stopped")?;
        let g = self.txs.lock().unwrap();
        let t = g.as_ref().ok_or("this chain takes no transactions")?;
        let r = t.mempool.lock().unwrap().accept(c.params, raw, &*t.coins);
        r
    }

    fn coins_height(&self) -> u32 {
        self.txs.lock().unwrap().as_ref().map_or(0, |t| t.coins.height())
    }

    fn set_aside(&self, id: Hash256, raw: &[u8], from: u64, at: u32) {
        if let Some(t) = self.txs.lock().unwrap().as_ref() {
            t.mempool.lock().unwrap().set_aside(id, raw, from, at);
        }
    }

    /// After a new block: the transactions set aside are checked again; what the mempool takes now is announced, once,
    /// as any other from a peer.
    fn recheck_waiting(&self) {
        if self.ready().is_err() {
            return;
        }
        let Some(c) = self.chain() else { return };
        let (taken, at) = {
            let g = self.txs.lock().unwrap();
            let Some(t) = g.as_ref() else { return };
            let taken = t.mempool.lock().unwrap().recheck(c.params, &*t.coins);
            (taken, t.coins.height())
        };
        for (id, from) in &taken {
            self.announce_tx(*id, Some(*from));
        }
        if !taken.is_empty() {
            self.log(&format!("mempool: {} transactions that waited for block {at} taken", taken.len()));
        }
    }

    fn mempool_raw(&self, id: &Hash256, kind: u32) -> Option<Vec<u8>> {
        let g = self.txs.lock().unwrap();
        let t = g.as_ref()?;
        let mp = t.mempool.lock().unwrap();
        mp.txs.get(id).map(|m| match &m.mweb {
            // Litecoin MWEB: asked without the MWEB flag, as Core answers then (SERIALIZE_NO_MWEB): without the MWEB part
            Some(_) if kind & MSG_MWEB_FLAG == 0 => match chaind_mwebzkp::split(&m.tx.raw).ok().flatten() {
                Some(s) if kind & MSG_WITNESS_FLAG != 0 => s.canonical,
                _ => m.tx.encode_legacy(),
            },
            _ => tx_for_getdata(kind, &m.tx),
        })
    }

    /// A mempool transaction with an MWEB part (Litecoin): announced only to peers with NODE_MWEB
    fn is_mweb_tx(&self, id: &Hash256) -> bool {
        let g = self.txs.lock().unwrap();
        g.as_ref().is_some_and(|t| t.mempool.lock().unwrap().txs.get(id).is_some_and(|m| m.mweb.is_some()))
    }

    /// Waiting here already: in the mempool, on its way back into it, or set aside until the next block.
    fn mempool_has(&self, id: &Hash256) -> bool {
        let g = self.txs.lock().unwrap();
        g.as_ref().is_some_and(|t| {
            let mp = t.mempool.lock().unwrap();
            mp.txs.contains_key(id) || mp.comes(id) || mp.is_waiting(id)
        })
    }

    /// A transaction from us (RPC): checked, taken, announced to every peer that relays transactions. One already
    /// waiting here is announced again to the peers that have not heard of it. Ok(txid) or why not.
    pub fn submit(&self, raw: &[u8]) -> Result<Hash256, String> {
        self.ready()?;
        let c = self.chain().ok_or("chain stopped")?;
        let id = match self.accept(raw) {
            Ok(id) => id,
            Err(e) if e == "txn-already-in-mempool" => crate::mempool::decode(c.params, raw)?.tx.txid,
            Err(e) => return Err(e),
        };
        {
            let mut own = self.own.lock().unwrap();
            if own.len() > 1000 {
                own.clear();
            }
            own.entry(id).or_insert((0, 0));
        }
        let n = self.announce_tx(id, None);
        if let Some(e) = self.own.lock().unwrap().get_mut(&id) {
            e.0 += n;
        }
        let (full, _, inbound) = self.counts();
        self.log(&format!("tx {} taken, announced to {n} peers ({full} outbound full-relay, {inbound} inbound connected)", id.to_hex()));
        Ok(id)
    }

    /// Announce a transaction (inv) to every peer that relays transactions and does not know it yet, except `from`.
    /// Returns to how many it went.
    fn announce_tx(&self, id: Hash256, from: Option<u64>) -> usize {
        let mweb = self.is_mweb_tx(&id);
        let mut p = Vec::new();
        write_varint(&mut p, 1);
        p.extend_from_slice(&MSG_TX.to_le_bytes());
        p.extend_from_slice(&id.0);
        let m = Arc::new(encode_message(self.magic, "inv", &p));
        let mut n = 0;
        for c in self.conns() {
            if Some(c.id) == from || !c.relay_txs || (mweb && c.services() & NODE_MWEB == 0) {
                continue;
            }
            if !c.known.lock().unwrap().insert(id) {
                continue;
            }
            if c.post(&m) {
                n += 1;
            }
        }
        n
    }

    /// For listen.rs and our peers: do we want this announced transaction? Only while transactions can be checked and
    /// only one not waiting here already.
    fn wants_tx(&self, id: &Hash256) -> bool {
        self.ready().is_ok() && !self.mempool_has(id)
    }

    // ---- blocks made here ----

    /// A block made here (a staker's), out to the network: checked first (it parses and matches its header), then sent
    /// as `block` to every connected peer (Core takes an unasked block). Ok(peers it went to).
    pub fn send_block(&self, raw: &[u8]) -> Result<usize, String> {
        let c = self.chain().ok_or("chain stopped")?;
        let params = c.params;
        let header = arcade_chain::Header::parse(raw.get(..80).ok_or("too short for a block")?.try_into().unwrap());
        let id = params.block_id(&header);
        crate::sync::check_raw(params, id, raw)?;
        let m = Arc::new(encode_message(self.magic, "block", raw));
        // (Kotia: a node from before SegWit gets it as it reads it)
        let plain = crate::listen::without_witness(&params.format, raw).map(|raw| Arc::new(encode_message(self.magic, "block", &raw)));
        let n = self.conns().iter().filter(|p| p.post(plain.as_ref().filter(|_| p.services() & NODE_WITNESS == 0).unwrap_or(&m))).count();
        self.log(&format!("block {} sent to {n} peers", id.to_hex()));
        Ok(n)
    }

    // ---- connections ----

    /// Start the threads: outbound connections and the keeper (pings, silent peers, block announcements).
    pub fn spawn(self: &Arc<Self>) -> Vec<JoinHandle<()>> {
        let (a, b) = (self.clone(), self.clone());
        vec![
            std::thread::Builder::new().name(format!("{}-net", self.name)).spawn(move || a.outbound_thread()).expect("thread"),
            std::thread::Builder::new().name(format!("{}-keep", self.name)).spawn(move || b.keeper_thread()).expect("thread"),
        ]
    }

    /// Keeps `outbound` full-relay and `block_relay` block-relay-only connections: when one is missing, ONE new one
    /// (at most CONNECTING attempts at a time), to an address the book gives (good ones first, an address tried in the
    /// last 10 min only when no other is free), never twice to one address or into one network group.
    fn outbound_thread(self: Arc<Self>) {
        let mut start = 0usize;
        while !self.stopping() {
            std::thread::sleep(Duration::from_millis(500));
            let Some(chain) = self.chain() else { return };
            // as the relay before: in the first sync (stage init) no connection of ours, the sync has the peers to itself
            if chain.stage() == Stage::Init {
                continue;
            }
            self.book.add(chain.book().addrs());
            // pending before conns: an attempt that comes up in between is counted twice, never missed
            let pending = self.pending.lock().unwrap().clone();
            let (full, block, _) = self.counts();
            let trying = |k: Kind| pending.iter().filter(|p| p.1 == k).count();
            let (full, block) = (full + trying(Kind::Full), block + trying(Kind::BlockOnly));
            let kind = if full < self.outbound {
                Kind::Full
            } else if block < self.block_relay {
                Kind::BlockOnly
            } else {
                continue;
            };
            if pending.len() >= CONNECTING {
                continue;
            }
            let Some(lease) = self.book.take(start) else {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            start += 1;
            let addr = lease.addr().to_string();
            let Ok(sa) = addr.to_socket_addrs().map(|mut a| a.next()) else { continue };
            let Some(sa) = sa else { continue };
            // never twice to one address, never two outbound into one network group (Core)
            let taken = self.conns().iter().any(|c| c.addr == sa || (c.kind != Kind::Inbound && group(&c.addr.ip()) == group(&sa.ip())))
                || pending.iter().any(|p| group(&p.0.ip()) == group(&sa.ip()));
            if taken {
                continue; // the lease goes back unused
            }
            self.pending.lock().unwrap().push((sa, kind));
            let me = self.clone();
            std::thread::spawn(move || {
                let r = me.connect_out(sa, lease, kind);
                me.not_pending(&sa); // failed before it came up
                if let Err(e) = r {
                    if !me.stopping() {
                        me.log(&format!("peer {addr}: {e}"));
                    }
                }
            });
        }
    }

    fn not_pending(&self, sa: &SocketAddr) {
        self.pending.lock().unwrap().retain(|p| p.0 != *sa);
    }

    /// Connect to `sa`, shake hands and, if it is a usable peer, run the connection in this thread until it ends.
    fn connect_out(self: &Arc<Self>, sa: SocketAddr, mut lease: Lease, kind: Kind) -> Result<(), String> {
        let chain = self.chain().ok_or("chain stopped")?;
        let params = chain.params;
        let mut s = match TcpStream::connect_timeout(&sa, CONNECT) {
            Ok(s) => s,
            Err(e) => {
                lease.failed();
                return Err(format!("io: {e}"));
            }
        };
        s.set_read_timeout(Some(HANDSHAKE)).ok();
        s.set_write_timeout(Some(WRITE)).ok();
        s.set_nodelay(true).ok();
        let relay = kind == Kind::Full;
        let ver = arcade_chain::p2p::version_payload_with(params, Some(sa), chain.stored() as i32, relay, crate::listen::services(params));
        let hs = (|| -> Result<(PeerVersion, Vec<u8>), String> {
            s.write_all(&encode_message(self.magic, "version", &ver)).map_err(|e| format!("io: {e}"))?;
            let (mut v, mut ack) = (None, false);
            while v.is_none() || !ack {
                let (cmd, p) = read_msg(&mut s, self.magic, MAX_SMALL)?;
                match cmd.as_str() {
                    "version" => {
                        let pv = parse_version(&p).map_err(|e| e.to_string())?;
                        s.write_all(&encode_message(self.magic, "verack", &[])).map_err(|e| format!("io: {e}"))?;
                        v = Some((pv, p));
                    }
                    "verack" => ack = true,
                    "feature" if params.says_features() => feature(&p, v.as_ref().map(|v: &(PeerVersion, Vec<u8>)| v.0.version), false)?,
                    _ => {}
                }
            }
            Ok(v.unwrap())
        })();
        let (pv, vraw) = match hs {
            Ok(x) => x,
            Err(e) => {
                lease.failed();
                return Err(e);
            }
        };
        if pv.is_self() {
            // this node itself, reached through its own public address (2026-12-04): never again
            self.book.forget(lease.addr());
            chain.book().forget(lease.addr());
            return Err("this node itself (its own address): forgotten".into());
        }
        // Kotia: as soon as it is certain from when on its blocks have witnesses, our few places go to nodes that have them
        // (Kotia Core: GetDesirableServiceFlags). It rests and stays in the book: it may be updated one day.
        if chain.soon_useless(pv.services) {
            lease.bad();
            return Err(format!("no witnesses (services {:#x}): no place for it any more", pv.services));
        }
        // a chain with MWEB: a node without it cannot give us its new blocks (the downloaders leave it too, sync.rs), so it
        // gets none of our few places (Litecoin Core: HasAllDesirableServiceFlags). It may still connect to us.
        if !chain.serves_blocks(pv.services) {
            self.book.forget(lease.addr());
            chain.book().forget(lease.addr());
            return Err(format!("no MWEB (services {:#x}): out of the book", pv.services));
        }
        lease.connected();
        chain.note_peer_height(pv.start_height);
        let us = if kind == Kind::Full { self.our_address(&vraw) } else { None };
        let c = self.adopt(s, sa, kind, pv, relay_flag(&vraw), Some(lease), false)?;
        self.not_pending(&sa); // in the table now
        // after the handshake (Core): more addresses, our own address, the peer's mempool
        if kind == Kind::Full {
            if chain.book().want_discovery() {
                c.send("getaddr", &[]);
            }
            if let Some((ip, port)) = us {
                // our own address never becomes a peer (2026-12-04): peers pass it on, and it would come back by addr
                self.book.forget(&format!("{ip}:{port}"));
                chain.book().forget(&format!("{ip}:{port}"));
                c.send("addr", &addr_payload(ip, port, crate::listen::services(params)));
                let mut said = self.said.lock().unwrap();
                if *said != Some((ip, port)) {
                    *said = Some((ip, port));
                    self.log(&format!("own address {ip}:{port} (seen so by the peers) goes to every full-relay peer from now on"));
                }
            }
            // only from a peer that offers bloom filters: Core disconnects at once anyone who asks without (2026-11-30)
            if self.ready().is_ok() && c.services() & NODE_BLOOM != 0 {
                c.send("mempool", &[]);
            }
        }
        self.read_loop(&c, s_reader(&c)?);
        Ok(())
    }

    /// An incoming peer after listen.rs's handshake: an equal peer from now on. Runs in the caller's thread until the
    /// connection ends.
    pub fn run_inbound(self: &Arc<Self>, s: TcpStream, addr: SocketAddr, pv: PeerVersion, vraw: &[u8], keep: bool) -> Result<(), String> {
        let c = self.adopt(s, addr, Kind::Inbound, pv, relay_flag(vraw), None, keep)?;
        let r = s_reader(&c)?;
        self.read_loop(&c, r);
        Ok(())
    }

    fn adopt(&self, s: TcpStream, addr: SocketAddr, kind: Kind, pv: PeerVersion, relay: bool, lease: Option<Lease>, keep: bool) -> Result<Arc<Conn>, String> {
        s.set_write_timeout(if keep { None } else { Some(WRITE) }).ok();
        s.set_read_timeout(if keep { None } else { Some(SILENT) }).ok();
        let sh = s.try_clone().map_err(|e| e.to_string())?;
        let now = Instant::now();
        let c = Arc::new(Conn {
            id: self.next_id.fetch_add(1, Ordering::SeqCst),
            addr,
            kind,
            relay_txs: relay && kind != Kind::BlockOnly,
            version: pv,
            since: now,
            keep,
            w: Mutex::new(s),
            sh,
            queue: Mutex::new((VecDeque::new(), 0)),
            queued: Condvar::new(),
            magic: self.magic,
            closed: AtomicBool::new(false),
            bad: AtomicBool::new(false),
            acked: AtomicBool::new(kind != Kind::Inbound),
            lease: Mutex::new(lease),
            known: Mutex::new(Known::default()),
            asked: Mutex::new(HashSet::new()),
            last_recv: Mutex::new(now),
            ping: Mutex::new(None),
            last_ping: Mutex::new(now),
            ping_ms: AtomicU64::new(u64::MAX),
            bytes_in: AtomicU64::new(0),
            bytes_out: AtomicU64::new(0),
            hdr_asked: Mutex::new(None),
            unconnecting: AtomicU32::new(0),
            blocks: Mutex::new(HashMap::new()),
        });
        let w = c.clone();
        std::thread::Builder::new().name(format!("{}-out", self.name)).spawn(move || w.write_queue()).map_err(|e| e.to_string())?;
        self.conns.lock().unwrap().push(c.clone());
        if self.stopping() {
            c.close();
        }
        // BIP130 (Core, after the handshake): new blocks announced to us as headers, not as inv
        c.send("sendheaders", &[]);
        Ok(c)
    }

    /// Read the peer's messages until the connection ends; then it leaves the table and its lease tells the book how it ended.
    fn read_loop(&self, c: &Arc<Conn>, mut r: TcpStream) {
        let end = loop {
            if self.stopping() || c.is_closed() {
                break String::new();
            }
            match read_msg(&mut r, self.magic, MAX_BIG) {
                Ok((cmd, p)) => {
                    *c.last_recv.lock().unwrap() = Instant::now();
                    c.bytes_in.fetch_add(24 + p.len() as u64, Ordering::Relaxed);
                    let res = self.on_message(c, &cmd, &p);
                    if let (Err(e), true) = (&res, c.keep) {
                        // a kept peer is not closed for it: the message is skipped
                        self.log(&format!("kept peer {} ({}): {e}, message skipped", c.addr, c.kind.name()));
                        continue;
                    }
                    if let Err(e) = res {
                        c.bad.store(true, Ordering::SeqCst);
                        break e;
                    }
                }
                Err(e) => break e,
            }
        };
        c.close();
        self.conns.lock().unwrap().retain(|x| x.id != c.id);
        // the blocks still asked for over it go to the downloaders
        let left: Vec<(u32, Hash256)> = c.blocks.lock().unwrap().drain().map(|(id, (h, _))| (h, id)).collect();
        if !left.is_empty() {
            if let Some(chain) = self.chain() {
                chain.requeue(left);
            }
        }
        let bad = c.bad.load(Ordering::SeqCst);
        if let Some(mut l) = c.lease.lock().unwrap().take() {
            if bad {
                l.bad();
            } else {
                l.failed();
            }
        }
        if !end.is_empty() && bad && !self.stopping() {
            self.log(&format!("peer {} ({}): {end}, closed", c.addr, c.kind.name()));
        }
    }

    fn on_message(&self, c: &Arc<Conn>, cmd: &str, p: &[u8]) -> Result<(), String> {
        let Some(chain) = self.chain() else { return Err("chain stopped".into()) };
        match cmd {
            "ping" => {
                c.send("pong", p);
            }
            "pong" => {
                let mut g = c.ping.lock().unwrap();
                if let Some((nonce, t)) = *g {
                    if p.len() >= 8 && u64::from_le_bytes(p[..8].try_into().unwrap()) == nonce {
                        c.ping_ms.store(t.elapsed().as_millis() as u64, Ordering::Relaxed);
                        *g = None;
                    }
                }
            }
            "getheaders" | "getblocks" | "getaddr" => {
                if cmd == "getaddr" && c.kind != Kind::Inbound {
                    return Ok(()); // Core answers getaddr only from inbound peers
                }
                for (cmd, out) in crate::listen::answer(&chain, cmd, p, chain.stored())? {
                    c.send(cmd, &out);
                }
            }
            "getdata" => {
                let items = crate::listen::parse_inv(p);
                let mut rest = Vec::new();
                for (kind, id) in items {
                    if is_tx_request(kind) && c.kind != Kind::BlockOnly {
                        match self.mempool_raw(&id, kind) {
                            Some(raw) => {
                                c.known.lock().unwrap().insert(id);
                                if c.send("tx", &raw) {
                                    let mut own = self.own.lock().unwrap();
                                    if let Some(e) = own.get_mut(&id) {
                                        e.1 += 1;
                                        if e.1 <= 3 {
                                            self.log(&format!("tx {} fetched by peer {} ({}), {} of {} so far", id.to_hex(), c.addr, c.kind.name(), e.1, e.0.max(e.1)));
                                        }
                                    }
                                }
                            }
                            None => rest.push((kind, id)),
                        }
                    } else {
                        rest.push((kind, id));
                    }
                }
                if !rest.is_empty() {
                    for (cmd, out) in crate::listen::answer(&chain, "getdata", &inv_payload_kinds(&rest), chain.stored())? {
                        c.send(cmd, &out);
                    }
                }
            }
            "inv" => {
                let mut want = Vec::new();
                for (kind, id) in crate::listen::parse_inv(p) {
                    if kind & 0xffff == MSG_BLOCK {
                        if !chain.serves_blocks(c.services()) {
                            continue; // see "headers"
                        }
                        chain.hint_block();
                        // a block we do not know: its headers over this connection (Core)
                        if chain.store.height_of(&id).is_none() {
                            self.ask_headers(&chain, c, false);
                        }
                    } else if kind & 0xffff == MSG_TX && c.kind != Kind::BlockOnly {
                        c.known.lock().unwrap().insert(id);
                        let mut asked = c.asked.lock().unwrap();
                        if asked.len() + want.len() < ASKED_MAX && !asked.contains(&id) && self.wants_tx(&id) {
                            asked.insert(id);
                            want.push(id);
                        }
                    }
                }
                if !want.is_empty() {
                    // with the witness on SegWit chains: without it a SegWit transaction fails the script check
                    let mut kind = if chain.params.format.of_peer(c.services()).segwit { MSG_TX | MSG_WITNESS_FLAG } else { MSG_TX };
                    // Litecoin: with the MWEB part from a peer that has it (GetFetchFlags), else a peg-in comes without it
                    if chain.params.format.mweb && c.services() & NODE_MWEB != 0 {
                        kind |= MSG_MWEB_FLAG;
                    }
                    c.send("getdata", &inv_payload(kind, &want));
                }
            }
            "tx" => {
                if c.kind == Kind::BlockOnly || p.is_empty() {
                    return Ok(());
                }
                let Ok(crate::mempool::Decoded { tx, .. }) = crate::mempool::decode(chain.params, p) else { return Ok(()) };
                // only one we asked for (its id computed from the bytes, not taken from the peer)
                if !c.asked.lock().unwrap().remove(&tx.txid) {
                    return Ok(());
                }
                c.known.lock().unwrap().insert(tx.txid);
                let at = self.coins_height();
                match self.accept(p) {
                    // Core relays what its mempool takes
                    Ok(_) => {
                        self.announce_tx(tx.txid, Some(c.id));
                    }
                    // perhaps a coin of a block we do not have yet: checked again after the next one (keeper_thread)
                    Err(e) if e == crate::mempool::MISSING => self.set_aside(tx.txid, p, c.id, at),
                    Err(_) => {}
                }
            }
            "notfound" => {
                let items = crate::listen::parse_inv(p);
                let mut asked = c.asked.lock().unwrap();
                for (_, h) in &items {
                    asked.remove(h);
                }
                drop(asked);
                for (_, id) in items.iter().filter(|(k, _)| k & 0xffff == MSG_BLOCK) {
                    self.again.answer(c.id, id, None);
                }
                // a new block it cannot give after all: to the downloaders
                let gone: Vec<(u32, Hash256)> = {
                    let mut b = c.blocks.lock().unwrap();
                    items.iter().filter(|(k, _)| k & 0xffff == MSG_BLOCK).filter_map(|(_, id)| b.remove(id).map(|(h, _)| (h, *id))).collect()
                };
                if !gone.is_empty() {
                    chain.requeue(gone);
                }
            }
            // new headers (since 2026-12-11 taken from here in Live, plan /state/log/header-relay-plan-2026-12-11.md);
            // the header thread is woken as before and stays the fallback
            "headers" => {
                // Litecoin: a node without MWEB tells of a block it cannot give us. Taken from it, the header sent a
                // downloader to any other node, which often did not have the block yet and said nothing for a minute (every
                // seventh block, 2026-12-26). It counts for nothing, not even as a hint: the first node that has the block
                // whole brings header and block over one connection.
                if !chain.serves_blocks(c.services()) {
                    return Ok(());
                }
                chain.hint_block();
                let entries = arcade_chain::p2p::parse_headers(p, &chain.params.format).map_err(|e| format!("headers that do not parse: {e}"))?;
                let last = entries.last().map(|e| chain.params.block_id(&e.header));
                match chain.headers_from_peer(entries) {
                    Relayed::Applied { tip, full } => {
                        c.unconnecting.store(0, Ordering::SeqCst);
                        self.note_relayed(&chain, c, 1, 0, tip);
                        if full {
                            // a whole answer: the next ones from its last header at once
                            if let Some(last) = last {
                                self.send_getheaders(&chain, c, &[last, chain.params.genesis_hash()]);
                            }
                        }
                        self.fetch_new_blocks(&chain, c);
                    }
                    Relayed::NotConnected => {
                        // we are further behind than the announcement: our locator over this connection, a few times
                        if c.unconnecting.fetch_add(1, Ordering::SeqCst) < MAX_UNCONNECTING {
                            self.ask_headers(&chain, c, true);
                        }
                    }
                    Relayed::Ignored => {}
                    Relayed::Bad(e) => return Err(format!("bad headers: {e}")),
                }
            }
            "block" => {
                let Some(id) = chain.raw_block_id(p) else { return Ok(()) };
                let again = self.again.answer(c.id, &id, Some(p));
                let asked = c.blocks.lock().unwrap().remove(&id);
                match asked {
                    Some((h, _)) => {
                        self.again.note(id, c.id);
                        chain.block_from_peer(h, id, p.to_vec()).map_err(|e| format!("block {h}: {e}"))?;
                        self.note_relayed(&chain, c, 0, 1, h);
                    }
                    None if again => {}
                    // not asked for here: the header thread looks, as before
                    None => chain.hint_block(),
                }
            }
            "addr" => {
                if c.kind == Kind::BlockOnly {
                    return Ok(()); // block-relay-only: no addresses (Core)
                }
                let added = chain.book().add(crate::peers::usable(&parse_addr(p), chain.params.p2p_port));
                if added > 0 {
                    self.log(&format!("peers: {added} new from {} ({} known)", c.addr, chain.book().stats().known));
                }
            }
            "verack" => c.acked.store(true, Ordering::Relaxed),
            "feature" if chain.params.says_features() => feature(p, Some(c.version.version), c.acked.load(Ordering::Relaxed))?,
            // sendheaders, sendcmpct, feefilter, wtxidrelay, sendaddrv2, mempool, reject, ...: nothing to do
            _ => {}
        }
        Ok(())
    }

    /// getheaders with our locator over this connection (Live only); `now` false: at most one per HDR_ASK_GAP
    fn ask_headers(&self, chain: &Chain, c: &Conn, now: bool) {
        if !chain.is_live() {
            return;
        }
        {
            let mut t = c.hdr_asked.lock().unwrap();
            if !now && t.is_some_and(|t| t.elapsed() < HDR_ASK_GAP) {
                return;
            }
            *t = Some(Instant::now());
        }
        self.send_getheaders(chain, c, &chain.locator());
    }

    fn send_getheaders(&self, chain: &Chain, c: &Conn, locator: &[Hash256]) {
        let version = c.version.version.min(chain.params.protocol_version);
        c.send("getheaders", &arcade_chain::p2p::getheaders_payload(version, locator, Hash256::ZERO));
    }

    /// After new headers from this connection: their blocks over it too, when they are only a few (sync.rs relay_task)
    fn fetch_new_blocks(&self, chain: &Chain, c: &Conn) {
        let t = chain.relay_task(chain.serves_blocks(c.services()));
        if t.is_empty() {
            return;
        }
        let now = Instant::now();
        {
            let mut b = c.blocks.lock().unwrap();
            for (h, id) in &t {
                b.insert(*id, (*h, now));
            }
        }
        let ids: Vec<Hash256> = t.iter().map(|x| x.1).collect();
        // a connection that broke here gives them back when its reader ends (read_loop)
        c.send("getdata", &inv_payload(chain.params.format.of_peer(c.services()).block_inv(), &ids));
    }

    /// Counted for the log: one line a minute at most
    fn note_relayed(&self, chain: &Chain, c: &Conn, headers: u32, blocks: u32, height: u32) {
        let mut r = self.relayed.lock().unwrap();
        r.1 += headers;
        r.2 += blocks;
        if r.0.elapsed() >= Duration::from_secs(60) {
            self.log(&format!("over the lasting connections since the last line: {} header announcements, {} blocks (last: height {height} from {} ({}); on disk {})", r.1, r.2, c.addr, c.kind.name(), chain.stored()));
            *r = (Instant::now(), 0, 0);
        }
    }

    /// Pings, silent peers, and new blocks of ours announced to every peer.
    fn keeper_thread(self: Arc<Self>) {
        let mut last_tip = self.chain().map(|c| c.stored()).unwrap_or(0);
        let mut said = Instant::now();
        let mut nonce = arcade_chain::p2p::node_nonce();
        while !self.stopping() {
            std::thread::sleep(Duration::from_millis(500));
            let Some(chain) = self.chain() else { return };
            let now = Instant::now();
            for c in self.conns() {
                // new blocks asked for over it that did not come in time: to the downloaders
                let late: Vec<(u32, Hash256)> = {
                    let mut b = c.blocks.lock().unwrap();
                    let late: Vec<Hash256> = b.iter().filter(|(_, (_, t))| t.elapsed() >= RELAY_BLOCK_WAIT).map(|(id, _)| *id).collect();
                    late.into_iter().filter_map(|id| b.remove(&id).map(|(h, _)| (h, id))).collect()
                };
                if !late.is_empty() {
                    self.log(&format!("peer {} ({}): {} new block(s) not given in {} s, to the downloaders", c.addr, c.kind.name(), late.len(), RELAY_BLOCK_WAIT.as_secs()));
                    chain.requeue(late);
                }
                // a kept peer is never closed for silence or a missing pong (it is still pinged)
                if !c.keep && now.duration_since(*c.last_recv.lock().unwrap()) >= SILENT {
                    self.log(&format!("peer {} ({}) silent for {} min: closed", c.addr, c.kind.name(), SILENT.as_secs() / 60));
                    c.close();
                    continue;
                }
                let pending = *c.ping.lock().unwrap();
                if let Some((_, t)) = pending {
                    if !c.keep && t.elapsed() >= SILENT {
                        self.log(&format!("peer {} ({}) gave no pong in {} min: closed", c.addr, c.kind.name(), SILENT.as_secs() / 60));
                        c.close();
                    }
                    continue;
                }
                let due = c.last_ping.lock().unwrap().elapsed() >= PING_EVERY || c.ping_ms.load(Ordering::Relaxed) == u64::MAX && c.since.elapsed() >= Duration::from_secs(2);
                if due {
                    nonce = nonce.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1;
                    *c.ping.lock().unwrap() = Some((nonce, Instant::now()));
                    *c.last_ping.lock().unwrap() = Instant::now();
                    c.post(&Arc::new(encode_message(self.magic, "ping", &nonce.to_le_bytes())));
                }
            }
            self.recheck_waiting();
            // a synced tip that moved on: every peer hears of the new blocks (at most the last 10)
            let tip = chain.stored();
            if tip != last_tip && tip + 6 >= chain.htip() {
                let from = if tip > last_tip { (last_tip + 1).max(tip.saturating_sub(9)) } else { tip };
                let ids: Vec<Hash256> = (from..=tip).filter_map(|h| chain.store.id_at(h)).collect();
                let m = Arc::new(encode_message(self.magic, "inv", &inv_payload(MSG_BLOCK, &ids)));
                for c in self.conns() {
                    c.post(&m);
                }
            }
            last_tip = tip;
            if said.elapsed() >= Duration::from_secs(1800) {
                said = Instant::now();
                let (f, b, i) = self.counts();
                self.log(&format!("connections: {f} outbound full-relay, {b} block-relay-only, {i} inbound"));
            }
        }
    }

    /// Note where a peer saw us; Some(address) once at least SEEN_MIN peers saw us at the most seen one.
    fn our_address(&self, version: &[u8]) -> Option<(Ipv4Addr, u16)> {
        let port = (*self.advertise.lock().unwrap())?;
        let mut seen = self.seen_as.lock().unwrap();
        if let Some(ip) = seen_ipv4(version) {
            let n = seen.entry(ip).or_insert(0);
            *n = n.saturating_add(1);
            if seen.len() > 16 {
                // a new address (the provider changed it): the old ones fade
                let low = seen.values().copied().min().unwrap_or(0);
                seen.retain(|_, n| *n > low);
            }
        }
        let (ip, n) = seen.iter().max_by_key(|(_, n)| **n).map(|(ip, n)| (*ip, *n))?;
        (n >= SEEN_MIN).then_some((ip, port))
    }
}

/// The reading half of a connection.
fn s_reader(c: &Conn) -> Result<TcpStream, String> {
    c.w.lock().unwrap().try_clone().map_err(|e| e.to_string())
}

/// Read one message: command and payload; at most `max` bytes of payload.
fn read_msg(s: &mut TcpStream, magic: [u8; 4], max: usize) -> Result<(String, Vec<u8>), String> {
    let mut head = [0u8; 24];
    s.read_exact(&mut head).map_err(|e| format!("io: {e}"))?;
    if head[..4] != magic {
        return Err("wrong network magic".into());
    }
    let end = head[4..16].iter().position(|&b| b == 0).unwrap_or(12);
    let cmd = String::from_utf8_lossy(&head[4..4 + end]).into_owned();
    let len = u32::from_le_bytes(head[16..20].try_into().unwrap()) as usize;
    let limit = if cmd == "block" || cmd == "headers" { max } else { max.min(MAX_SMALL) };
    if len > limit {
        return Err(format!("{cmd}: {len} bytes, too large"));
    }
    let mut p = vec![0u8; len];
    s.read_exact(&mut p).map_err(|e| format!("io: {e}"))?;
    if sha256d(&p).0[..4] != head[20..24] {
        return Err(format!("bad checksum on {cmd}"));
    }
    Ok((cmd, p))
}

/// The relay flag at the end of a version message (BIP37; absent = true).
pub fn relay_flag(v: &[u8]) -> bool {
    // version 4, services 8, time 8, addr_recv 26, addr_from 26, nonce 8, user agent (varint + bytes), height 4, relay 1
    let mut i = 80;
    let Some(&f) = v.get(i) else { return true };
    let (n, w) = match f {
        0xfd => (v.get(i + 1..i + 3).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize), 3),
        0xfe => (v.get(i + 1..i + 5).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize), 5),
        0xff => return true,
        x => (Some(x as usize), 1),
    };
    let Some(n) = n else { return true };
    i += w + n + 4;
    v.get(i).is_none_or(|b| *b != 0)
}

/// The network group of an address: /16 for IPv4, /32 for IPv6 (Core's simple form).
fn group(ip: &IpAddr) -> Vec<u8> {
    match ip {
        IpAddr::V4(a) => a.octets()[..2].to_vec(),
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => v4.octets()[..2].to_vec(),
            None => a.octets()[..4].to_vec(),
        },
    }
}

/// The address the peer saw our connection come from: addr_recv of its version (version 4, services 8, time 8, then
/// services 8, an IPv6 or IPv4-mapped address 16, port 2). Only a public IPv4 address counts: the Fritzbox forwards the
/// listen ports on IPv4; a private, local or IPv6 one is never announced.
fn seen_ipv4(version: &[u8]) -> Option<Ipv4Addr> {
    let b: [u8; 16] = version.get(28..44)?.try_into().ok()?;
    let v4 = std::net::Ipv6Addr::from(b).to_ipv4_mapped()?;
    let public = !(v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || v4.is_broadcast()
        || v4.is_documentation() || v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]) || v4.octets()[0] >= 224);
    public.then_some(v4)
}

/// An `addr` message with one entry: now, the services we offer to incoming peers, the address and port.
fn addr_payload(ip: Ipv4Addr, port: u16, services: u64) -> Vec<u8> {
    let mut p = vec![1u8];
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) as u32;
    p.extend_from_slice(&now.to_le_bytes());
    p.extend_from_slice(&services.to_le_bytes());
    p.extend_from_slice(&ip.to_ipv6_mapped().octets());
    p.extend_from_slice(&port.to_be_bytes());
    p
}

fn inv_payload(kind: u32, ids: &[Hash256]) -> Vec<u8> {
    let mut p = Vec::new();
    write_varint(&mut p, ids.len().min(MAX_INV) as u64);
    for id in ids.iter().take(MAX_INV) {
        p.extend_from_slice(&kind.to_le_bytes());
        p.extend_from_slice(&id.0);
    }
    p
}

fn inv_payload_kinds(items: &[(u32, Hash256)]) -> Vec<u8> {
    let mut p = Vec::new();
    write_varint(&mut p, items.len() as u64);
    for (k, id) in items {
        p.extend_from_slice(&k.to_le_bytes());
        p.extend_from_slice(&id.0);
    }
    p
}

/// Litecoin's service bit for a node with MWEB (protocol.h NODE_MWEB)
const NODE_MWEB: u64 = 1 << 24;

/// A getdata entry asking for a transaction: MSG_TX, also with the witness (1<<30) or MWEB (1<<29) flag. Our version
/// says NODE_WITNESS, so Litecoin/Bitcoin Core always ask with MSG_WITNESS_TX (2026-12-09).
fn is_tx_request(kind: u32) -> bool {
    kind & 0xffff == MSG_TX
}

/// The bytes to answer a transaction request with, as Core does: with witness when the witness flag is set,
/// otherwise without it.
fn tx_for_getdata(kind: u32, tx: &arcade_chain::Tx) -> Vec<u8> {
    if kind & MSG_WITNESS_FLAG != 0 {
        tx.raw.clone()
    } else {
        tx.encode_legacy()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use arcade_chain::format::MSG_MWEB_FLAG;

    fn hex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }
    // tLTC transactions of the swap test 2026-12-08: dc063e04 spends a native P2WPKH coin (witness),
    // a1f34e1b spends a legacy P2PKH coin (no witness)
    const NATIVE: &str = include_str!("testdata/tltc-dc063e04.hex");
    const LEGACY: &str = include_str!("testdata/tltc-a1f34e1b.hex");

    #[test]
    fn transaction_requests_with_and_without_flags_are_answered() {
        assert!(is_tx_request(MSG_TX));
        assert!(is_tx_request(MSG_TX | MSG_WITNESS_FLAG));
        assert!(is_tx_request(MSG_TX | MSG_WITNESS_FLAG | MSG_MWEB_FLAG));
        assert!(!is_tx_request(MSG_BLOCK));
        assert!(!is_tx_request(MSG_BLOCK | MSG_WITNESS_FLAG));
    }

    #[test]
    fn a_witness_transaction_goes_out_with_witness_only_when_asked() {
        let raw = hex(NATIVE.trim());
        let tx = arcade_chain::Tx::parse(&raw).unwrap();
        assert!(tx.has_witness());
        assert_eq!(tx_for_getdata(MSG_TX | MSG_WITNESS_FLAG, &tx), raw);
        assert_eq!(tx_for_getdata(MSG_TX | MSG_WITNESS_FLAG | MSG_MWEB_FLAG, &tx), raw);
        let plain = tx_for_getdata(MSG_TX, &tx);
        assert!(plain.len() < raw.len());
        let back = arcade_chain::Tx::parse(&plain).unwrap();
        assert!(!back.has_witness());
        assert_eq!(back.txid, tx.txid);
    }

    #[test]
    fn a_legacy_transaction_is_the_same_either_way() {
        let raw = hex(LEGACY.trim());
        let tx = arcade_chain::Tx::parse(&raw).unwrap();
        assert!(!tx.has_witness());
        assert_eq!(tx_for_getdata(MSG_TX, &tx), raw);
        assert_eq!(tx_for_getdata(MSG_TX | MSG_WITNESS_FLAG, &tx), raw);
    }

    #[test]
    fn our_address_needs_two_peers_and_a_public_ipv4() {
        let ver = |ip: [u8; 4]| {
            let mut v = vec![0u8; 28];
            v.extend(Ipv4Addr::from(ip).to_ipv6_mapped().octets());
            v.extend(19335u16.to_be_bytes());
            v
        };
        assert_eq!(seen_ipv4(&ver([203, 0, 114, 9])), Some(Ipv4Addr::new(203, 0, 114, 9)));
        assert_eq!(seen_ipv4(&ver([192, 168, 178, 24])), None);
        assert_eq!(seen_ipv4(&ver([100, 64, 1, 1])), None); // carrier-grade NAT
        assert_eq!(seen_ipv4(&[0u8; 30]), None);
    }

    #[test]
    fn the_relay_flag_is_read_from_the_version() {
        let p = &arcade_chain::params::LITECOIN_TEST;
        assert!(relay_flag(&arcade_chain::p2p::version_payload(p, None, 5, true)));
        assert!(!relay_flag(&arcade_chain::p2p::version_payload(p, None, 5, false)));
        // without the byte (old peers): true
        let mut v = arcade_chain::p2p::version_payload(p, None, 5, false);
        v.pop();
        assert!(relay_flag(&v));
    }

    #[test]
    fn network_groups_are_slash_16() {
        let g = |s: &str| group(&s.parse().unwrap());
        assert_eq!(g("1.2.3.4"), g("1.2.200.9"));
        assert_ne!(g("1.2.3.4"), g("1.3.3.4"));
        assert_eq!(g("::ffff:1.2.3.4"), g("1.2.9.9"));
    }

    #[test]
    fn known_ids_stay_bounded() {
        let mut k = Known::default();
        for i in 0..(KNOWN_MAX + 10) as u32 {
            let mut b = [0u8; 32];
            b[..4].copy_from_slice(&i.to_le_bytes());
            assert!(k.insert(Hash256(b)));
        }
        assert_eq!(k.set.len(), KNOWN_MAX);
        assert!(!k.contains(&Hash256([0; 32])));
    }

    // ---- with peers in this process: a "Core node" is a TcpListener that speaks the protocol ----

    use crate::config::ChainConf;
    use crate::mempool::{outkey, Coin, OutKey};
    use crate::module::Progress;
    use crate::ram::Pool;
    use crate::slot::InitSlot;

    const P: &arcade_chain::params::ChainParams = &arcade_chain::params::LITECOIN_REGTEST;
    /// what Litecoin Core 0.21 says: NETWORK, WITNESS, NETWORK_LIMITED, MWEB
    const CORE_SERVICES: u64 = 1 | 8 | 1024 | (1 << 24);

    /// Coins for the mempool: anyone-can-spend (OP_TRUE), so no signature is needed and the script check still runs.
    struct Coins(HashMap<OutKey, Coin>);
    impl CoinSource for Coins {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            1000
        }
    }

    fn spend(from: Hash256, value: u64) -> Vec<u8> {
        let mut v = 2i32.to_le_bytes().to_vec();
        v.push(1);
        v.extend(from.0);
        v.extend(0u32.to_le_bytes());
        v.push(0);
        v.extend(0xffff_fffeu32.to_le_bytes());
        v.push(1);
        v.extend(value.to_le_bytes());
        v.push(1);
        v.push(0x51);
        v.extend(0u32.to_le_bytes());
        v
    }

    /// A chain (Litecoin regtest parameters) in stage Live whose mempool takes the anyone-can-spend coins [1;32]:0 and
    /// [2;32]:0, with this conf; the connections' threads run, nothing else.
    fn chain(n: &str, conf: &str) -> (Arc<Chain>, Arc<Mutex<Mempool>>, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("chaind-net-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let progress = Arc::new(Progress::default());
        let pool = Arc::new(Pool::new(64 << 20));
        let c = Chain::open("t", P, &d, &ChainConf::parse(conf), pool.clone(), Arc::new(InitSlot::new()), progress.clone()).unwrap();
        // Live (the state the chain opened with says Init)
        progress.live.store(true, Ordering::SeqCst);
        let mut m = HashMap::new();
        for b in [1u8, 2] {
            m.insert(outkey(&Hash256([b; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] });
        }
        let mp = Arc::new(Mutex::new(Mempool::new("t", pool, crate::mempool::TEST_MIN_FEE_PER_KB)));
        c.net.set_txs(mp.clone(), Arc::new(Coins(m)));
        (c, mp, d)
    }

    /// A version of another node (not ours: the nonce differs).
    fn their_version(relay: bool, services: u64) -> Vec<u8> {
        let mut v = arcade_chain::p2p::version_payload_with(P, None, 100, relay, services);
        v[72..80].copy_from_slice(&(arcade_chain::p2p::node_nonce() ^ 0x55).to_le_bytes());
        v
    }

    fn listener() -> (std::net::TcpListener, String) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.set_nonblocking(true).unwrap();
        let a = l.local_addr().unwrap().to_string();
        (l, a)
    }

    fn accept_within(l: &std::net::TcpListener, d: Duration) -> Option<TcpStream> {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if let Ok((s, _)) = l.accept() {
                s.set_nonblocking(false).unwrap();
                s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
                return Some(s);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        None
    }

    /// The node's side of a handshake with our outbound connection.
    fn shake(s: &mut TcpStream, relay: bool) -> PeerVersion {
        shake_as(s, relay, CORE_SERVICES)
    }

    fn shake_as(s: &mut TcpStream, relay: bool, services: u64) -> PeerVersion {
        let (cmd, ours) = read_msg(s, P.magic, MAX_SMALL).unwrap();
        assert_eq!(cmd, "version");
        s.write_all(&encode_message(P.magic, "version", &their_version(relay, services))).unwrap();
        s.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        loop {
            let (cmd, _) = read_msg(s, P.magic, MAX_SMALL).unwrap();
            if cmd == "verack" {
                break;
            }
        }
        parse_version(&ours).unwrap()
    }

    /// Read until a message with this command comes; its payload.
    fn wait_for(s: &mut TcpStream, cmd: &str) -> Vec<u8> {
        loop {
            let (c, p) = read_msg(s, P.magic, MAX_BIG).unwrap();
            if c == cmd {
                return p;
            }
        }
    }

    fn until(d: Duration, f: impl Fn() -> bool) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        f()
    }

    #[test]
    fn one_lasting_connection_carries_our_transaction_to_the_peer() {
        let (l, a) = listener();
        let (c, _mp, d) = chain("tx", &format!("peers={a}\noutbound=1\nblock_relay=0\n"));
        let hs = c.net.spawn();
        let mut s = accept_within(&l, Duration::from_secs(5)).expect("our node connects");
        let ours = shake(&mut s, true);
        // we say what we serve and that we want transactions
        assert_eq!(ours.services, crate::listen::services(P));
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 0)));
        let raw = spend(Hash256([1; 32]), 9_000_000);
        let id = c.net.submit(&raw).unwrap();
        // the node hears of it (inv) and fetches it as Core does, with the witness flag
        let inv = wait_for(&mut s, "inv");
        assert_eq!(crate::listen::parse_inv(&inv), vec![(MSG_TX, id)]);
        s.write_all(&encode_message(P.magic, "getdata", &inv_payload(MSG_TX | MSG_WITNESS_FLAG, &[id]))).unwrap();
        assert_eq!(wait_for(&mut s, "tx"), raw);
        // and it stays ONE connection: no new one comes while it lives
        assert!(accept_within(&l, Duration::from_secs(2)).is_none());
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A peer that takes nothing any more (2026-12-25: one held up the answer to sendrawtransaction for 67 s, and all peers
    /// after it): the answer and the other peers do not wait for it, neither for a transaction nor for a block
    #[test]
    fn a_hanging_peer_holds_up_neither_the_answer_nor_the_others() {
        let ((la, a), (lb, b)) = (listener(), listener());
        let (c, _mp, d) = chain("hang", &format!("peers={a}\noutbound=2\nblock_relay=0\n"));
        let hs = c.net.spawn();
        let mut hung = accept_within(&la, Duration::from_secs(5)).expect("our node connects");
        shake(&mut hung, true);
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 0)));
        // the second one comes in after it, so it stands behind it in every round
        let port = lb.local_addr().unwrap().port();
        drop(lb);
        let lh = crate::listen::start(c.clone(), &format!("127.0.0.1:{port}"), vec![]).unwrap();
        let mut good = TcpStream::connect(&b).unwrap();
        good.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        good.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES))).unwrap();
        wait_for(&mut good, "verack");
        good.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 1)));
        // the first one reads nothing and its buffers are full
        let conn = c.net.conns()[0].clone();
        conn.sh.set_nonblocking(true).unwrap();
        let mut full = 0;
        while full < 5 {
            let took = [65536, 1].iter().any(|n| (&conn.sh).write(&vec![0u8; *n]).is_ok());
            full = if took { 0 } else { full + 1 };
            if !took {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        conn.sh.set_nonblocking(false).unwrap();
        let t = Instant::now();
        let id = c.net.submit(&spend(Hash256([1; 32]), 9_000_000)).unwrap();
        assert!(t.elapsed() < Duration::from_secs(1), "the answer waited {:?}", t.elapsed());
        assert_eq!(crate::listen::parse_inv(&wait_for(&mut good, "inv")), vec![(MSG_TX, id)]);
        assert!(t.elapsed() < Duration::from_secs(2), "the other peer waited {:?}", t.elapsed());
        // it is closed once the write has taken too long, and the next transaction goes out as before
        assert!(until(WRITE * 3, || conn.is_closed()));
        let id = c.net.submit(&spend(Hash256([2; 32]), 9_000_000)).unwrap();
        assert_eq!(crate::listen::parse_inv(&wait_for(&mut good, "inv")), vec![(MSG_TX, id)]);
        c.net.shutdown();
        drop(lh);
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_peer_that_evicts_us_is_replaced_by_one_other_connection_not_a_loop() {
        let (la, a) = listener();
        let (lb, b) = listener();
        let (c, _mp, d) = chain("evict", &format!("peers={a},{b}\noutbound=1\nblock_relay=0\n"));
        let hs = c.net.spawn();
        let (first, other) = {
            // the book's order decides which comes first
            let end = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(s) = accept_within(&la, Duration::from_millis(50)) {
                    break ((s, &la), &lb);
                }
                if let Some(s) = accept_within(&lb, Duration::from_millis(50)) {
                    break ((s, &lb), &la);
                }
                assert!(Instant::now() < end, "no connection");
            }
        };
        let (mut s, first_l) = first;
        shake(&mut s, true);
        assert!(until(Duration::from_secs(5), || c.net.counts().0 == 1));
        // evicted (the node's slots are full)
        drop(s);
        // ONE replacement, at the other address (the first was tried less than 10 min ago)
        let mut s2 = accept_within(other, Duration::from_secs(5)).expect("a replacement");
        shake(&mut s2, true);
        assert!(until(Duration::from_secs(5), || c.net.counts().0 == 1));
        assert!(accept_within(first_l, Duration::from_millis(1500)).is_none(), "the evicting node is not asked again at once");
        assert!(accept_within(other, Duration::from_millis(500)).is_none(), "no second connection to one peer");
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_transaction_from_one_peer_is_fetched_with_witness_checked_and_relayed_to_an_inbound_peer() {
        let (l, a) = listener();
        let (c, mp, d) = chain("relay", &format!("peers={a}\noutbound=1\nblock_relay=0\n"));
        let hs = c.net.spawn();
        let port = 41000 + (std::process::id() % 20000) as u16;
        let lh = crate::listen::start(c.clone(), &format!("127.0.0.1:{port}"), Vec::new()).unwrap();
        // the outbound peer
        let mut out = accept_within(&l, Duration::from_secs(5)).unwrap();
        shake(&mut out, true);
        // an inbound peer (a Core node connecting to us)
        let mut inb = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        inb.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        inb.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES))).unwrap();
        wait_for(&mut inb, "verack");
        inb.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 1)));
        // the outbound peer tells of a transaction: we ask for it with the witness flag (a SegWit chain), and as it says
        // NODE_MWEB on a chain with MWEB, with the MWEB flag too (Litecoin GetFetchFlags; a peg-in comes whole)
        let raw = spend(Hash256([2; 32]), 9_000_000);
        let id = arcade_chain::Tx::parse(&raw).unwrap().txid;
        out.write_all(&encode_message(P.magic, "inv", &inv_payload(MSG_TX, &[id]))).unwrap();
        let gd = wait_for(&mut out, "getdata");
        assert!(P.format.mweb && CORE_SERVICES & NODE_MWEB != 0);
        assert_eq!(crate::listen::parse_inv(&gd), vec![(MSG_TX | MSG_WITNESS_FLAG | MSG_MWEB_FLAG, id)]);
        out.write_all(&encode_message(P.magic, "tx", &raw)).unwrap();
        // checked into the mempool, and on to the inbound peer (not back to the one it came from)
        assert!(until(Duration::from_secs(5), || mp.lock().unwrap().txs.contains_key(&id)));
        let inv = wait_for(&mut inb, "inv");
        assert_eq!(crate::listen::parse_inv(&inv), vec![(MSG_TX, id)]);
        // fetched without the witness flag: the bytes without witness (here the same, it has none)
        inb.write_all(&encode_message(P.magic, "getdata", &inv_payload(MSG_TX, &[id]))).unwrap();
        assert_eq!(wait_for(&mut inb, "tx"), raw);
        // a transaction nobody asked for is not taken
        let unasked = spend(Hash256([1; 32]), 8_000_000);
        out.write_all(&encode_message(P.magic, "tx", &unasked)).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(mp.lock().unwrap().txs.len(), 1);
        c.progress.stop.store(true, Ordering::SeqCst);
        c.net.shutdown();
        for h in hs.into_iter().chain(lh) {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// keep_peer (user 2026-12-16): the kept IP is taken past the limits (here PER_IP = 4 from 127.0.0.1) and a wrong
    /// message does not close it; another peer is closed for the same message. Since 2026-12-21 (B-09) a kept IP has
    /// one connection: each new one replaces the one before.
    #[test]
    fn a_kept_peer_has_its_own_place_and_is_never_closed_by_us() {
        let open = |port: u16| {
            let mut s = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            s.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES))).unwrap();
            wait_for(&mut s, "verack");
            s.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
            s
        };
        // headers that do not parse (5 announced, none there): a wrong message that closes an ordinary peer
        let bad_headers = vec![5u8];
        let ping = |s: &mut TcpStream, n: u64| {
            s.write_all(&encode_message(P.magic, "ping", &n.to_le_bytes())).unwrap();
            wait_for(s, "pong") == n.to_le_bytes()
        };

        // kept: 6 connections one after the other from one address, each taken, each replacing the one before
        // (B-09: one at a time), and a wrong message only skipped
        let (c, _mp, d) = chain("keep", "");
        let port = 41000 + (std::process::id() % 20000) as u16 + 7;
        let lh = crate::listen::start(c.clone(), &format!("127.0.0.1:{port}"), crate::listen::parse_keep("127.0.0.1").unwrap()).unwrap();
        let mut ss: Vec<TcpStream> = (0..6).map(|_| open(port)).collect();
        assert!(until(Duration::from_secs(5), || c.net.counts().2 == 1), "one kept connection: the newest");
        ss[0].set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let closed = |s: &mut TcpStream| {
            let mut b = [0u8; 4096];
            loop {
                match s.read(&mut b) {
                    Ok(0) => return true,
                    Ok(_) => continue,
                    Err(e) => return !matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut),
                }
            }
        };
        assert!(closed(&mut ss[0]), "the first one was closed by the newer ones");
        let last = ss.len() - 1;
        ss[last].write_all(&encode_message(P.magic, "headers", &bad_headers)).unwrap();
        assert!(ping(&mut ss[last], 41), "the kept peer still answers after a wrong message");
        // (the one before may still be on its way out)
        assert!(until(Duration::from_secs(5), || c.net.counts().2 == 1));
        c.progress.stop.store(true, Ordering::SeqCst);
        c.net.shutdown();
        for h in lh {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);

        // not kept: the 5th from the same address is turned away, and the same wrong message closes it
        let (c, _mp, d) = chain("nokeep", "");
        let port = port + 1;
        let lh = crate::listen::start(c.clone(), &format!("127.0.0.1:{port}"), Vec::new()).unwrap();
        let mut ss: Vec<TcpStream> = (0..4).map(|_| open(port)).collect();
        assert!(until(Duration::from_secs(5), || c.net.counts().2 == 4));
        let mut fifth = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        fifth.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let _ = fifth.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES)));
        let mut b = [0u8; 1];
        assert!(matches!(fifth.read(&mut b), Ok(0) | Err(_)), "the 5th is turned away");
        ss[0].write_all(&encode_message(P.magic, "headers", &bad_headers)).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts().2 == 3), "an ordinary peer is closed for it");
        c.progress.stop.store(true, Ordering::SeqCst);
        c.net.shutdown();
        for h in lh {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn all_eight_and_two_connections_come_up_and_no_more() {
        // 14 nodes in 14 network groups (127.x/16)
        let ls: Vec<std::net::TcpListener> = (1..=14)
            .map(|i| {
                let l = std::net::TcpListener::bind(format!("127.{i}.0.1:0")).unwrap();
                l.set_nonblocking(true).unwrap();
                l
            })
            .collect();
        let peers = ls.iter().map(|l| l.local_addr().unwrap().to_string()).collect::<Vec<_>>().join(",");
        let (c, _mp, d) = chain("all", &format!("peers={peers}\nper_peer=1\n"));
        let hs = c.net.spawn();
        let mut up = Vec::new();
        let end = Instant::now() + Duration::from_secs(20);
        while Instant::now() < end && c.net.counts() != (OUTBOUND, BLOCK_RELAY, 0) {
            for l in &ls {
                if let Some(mut s) = accept_within(l, Duration::from_millis(25)) {
                    shake(&mut s, true);
                    up.push(s);
                }
            }
        }
        assert_eq!(c.net.counts(), (OUTBOUND, BLOCK_RELAY, 0));
        std::thread::sleep(Duration::from_secs(2));
        assert!(ls.iter().all(|l| l.accept().is_err()), "no connection beyond 8 + 2");
        // the sync's book is untouched: every peer still has its place (per_peer=1) for the sync
        assert_eq!(c.book().stats().connected, 0);
        let leases: Vec<_> = (0..14).map(|i| c.book().take(i).expect("free for the sync")).collect();
        drop(leases);
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_outbound_connection_in_the_first_sync() {
        let (l, a) = listener();
        let (c, _mp, d) = chain("init", &format!("peers={a}\n"));
        c.progress.live.store(false, Ordering::SeqCst);
        let hs = c.net.spawn();
        assert!(accept_within(&l, Duration::from_secs(2)).is_none());
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_block_relay_only_connection_carries_no_transactions_and_no_addresses() {
        let (la, a) = listener();
        let (c, _mp, d) = chain("blockonly", &format!("peers={a}\noutbound=0\nblock_relay=1\n"));
        let hs = c.net.spawn();
        let mut s = accept_within(&la, Duration::from_secs(5)).unwrap();
        let ours = shake(&mut s, true);
        assert!(until(Duration::from_secs(5), || c.net.counts() == (0, 1, 0)));
        let _ = ours;
        // our version said relay 0; our transactions do not go there
        let conn = c.net.conns().pop().unwrap();
        assert!(!conn.relay_txs);
        c.net.submit(&spend(Hash256([1; 32]), 9_000_000)).unwrap();
        s.set_read_timeout(Some(Duration::from_millis(800))).unwrap();
        let mut got = Vec::new();
        while let Ok((cmd, _)) = read_msg(&mut s, P.magic, MAX_BIG) {
            got.push(cmd);
        }
        assert!(!got.iter().any(|c| c == "inv" || c == "getaddr" || c == "addr" || c == "mempool"), "{got:?}");
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// What the last stop left is checked again and waits here as before. But nobody is told of it (user: no automatic
    /// resending), and nobody is asked for it; who asks us gets it
    #[test]
    fn what_comes_back_after_a_start_is_not_announced() {
        let (l, a) = listener();
        let (c, mp, d) = chain("back", &format!("peers={a}\noutbound=1\nblock_relay=0\n"));
        let coins = Coins(HashMap::from([(outkey(&Hash256([1; 32]), 0), Coin { value: 10_000_000, height: 10, coinbase: false, pegout: false, script: vec![0x51] })]));
        let mut before = Mempool::new("t", Arc::new(Pool::new(1 << 20)), crate::mempool::TEST_MIN_FEE_PER_KB);
        let id = before.accept(P, &spend(Hash256([1; 32]), 9_000_000), &coins).unwrap();
        let file = d.join("mempool.dat");
        before.save(&file).unwrap();
        assert_eq!(mp.lock().unwrap().load(P, &file).unwrap(), 1);
        let hs = c.net.spawn();
        let mut s = accept_within(&l, Duration::from_secs(5)).unwrap();
        shake(&mut s, true);
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 0)));
        s.write_all(&encode_message(P.magic, "inv", &inv_payload(MSG_TX, &[id]))).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(mp.lock().unwrap().bring_back(P, &coins, Instant::now() + Duration::from_secs(9)), (false, Some((1, 1, 0))));
        s.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
        while let Ok((cmd, _)) = read_msg(&mut s, P.magic, MAX_BIG) {
            assert!(cmd != "inv" && cmd != "getdata", "{cmd}");
        }
        assert!(mp.lock().unwrap().txs.contains_key(&id));
        s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        s.write_all(&encode_message(P.magic, "getdata", &inv_payload(MSG_TX, &[id]))).unwrap();
        assert_eq!(wait_for(&mut s, "tx"), spend(Hash256([1; 32]), 9_000_000));
        c.net.shutdown();
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Coins that come with a block later on.
    struct Later(Mutex<(HashMap<OutKey, Coin>, u32)>);
    impl CoinSource for Later {
        fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
            self.0.lock().unwrap().0.get(&outkey(txid, vout)).cloned()
        }
        fn height(&self) -> u32 {
            self.0.lock().unwrap().1
        }
    }

    #[test]
    fn a_peers_transaction_that_is_ahead_of_our_index_is_taken_with_the_block_and_announced_once() {
        let (l, a) = listener();
        let (c, mp, d) = chain("wait", &format!("peers={a}\noutbound=1\nblock_relay=0\n"));
        let coins = Arc::new(Later(Mutex::new((HashMap::new(), 1000))));
        c.net.set_txs(mp.clone(), coins.clone());
        let hs = c.net.spawn();
        let port = 21000 + (std::process::id() % 20000) as u16;
        let lh = crate::listen::start(c.clone(), &format!("127.0.0.1:{port}"), Vec::new()).unwrap();
        let mut out = accept_within(&l, Duration::from_secs(5)).unwrap();
        shake(&mut out, true);
        let mut inb = TcpStream::connect(format!("127.0.0.1:{port}")).unwrap();
        inb.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        inb.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES))).unwrap();
        wait_for(&mut inb, "verack");
        inb.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 1)));
        let raw = spend(Hash256([3; 32]), 9_000_000);
        let id = arcade_chain::Tx::parse(&raw).unwrap().txid;
        out.write_all(&encode_message(P.magic, "inv", &inv_payload(MSG_TX, &[id]))).unwrap();
        wait_for(&mut out, "getdata");
        out.write_all(&encode_message(P.magic, "tx", &raw)).unwrap();
        assert!(until(Duration::from_secs(5), || mp.lock().unwrap().is_waiting(&id)));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(mp.lock().unwrap().txs.is_empty(), "no block yet");
        // one we send ourselves is not set aside: the caller hears why
        assert_eq!(c.net.submit(&spend(Hash256([4; 32]), 9_000_000)).unwrap_err(), crate::mempool::MISSING);
        // the block with its coin is indexed
        {
            let mut g = coins.0.lock().unwrap();
            g.0.insert(outkey(&Hash256([3; 32]), 0), Coin { value: 10_000_000, height: 1001, coinbase: false, pegout: false, script: vec![0x51] });
            g.1 = 1001;
        }
        assert!(until(Duration::from_secs(5), || mp.lock().unwrap().txs.contains_key(&id)));
        assert_eq!(crate::listen::parse_inv(&wait_for(&mut inb, "inv")), vec![(MSG_TX, id)]);
        // announced once
        inb.set_read_timeout(Some(Duration::from_millis(1500))).unwrap();
        while let Ok((cmd, _)) = read_msg(&mut inb, P.magic, MAX_BIG) {
            assert_ne!(cmd, "inv");
        }
        c.progress.stop.store(true, Ordering::SeqCst);
        c.net.shutdown();
        for h in hs.into_iter().chain(lh) {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    // ---- new headers and blocks over the lasting connections (plan /state/log/header-relay-plan-2026-12-11.md) ----

    use arcade_chain::p2p::HeaderEntry;
    use arcade_chain::Header;

    /// A block on `parent` with only a coinbase, mined for regtest (`good` false: a nonce that MISSES the target)
    fn block_on(parent: &Header, salt: u8, good: bool) -> (Hash256, Header, Vec<u8>) {
        let mut cb = 1i32.to_le_bytes().to_vec();
        cb.push(1);
        cb.extend([0u8; 32]);
        cb.extend(0xffff_ffffu32.to_le_bytes());
        cb.extend([3, 1, 1, salt]); // scriptSig: height 1, and the salt
        cb.extend(0xffff_ffffu32.to_le_bytes());
        cb.push(1);
        cb.extend(0u64.to_le_bytes());
        cb.extend([1, 0x51]);
        cb.extend(0u32.to_le_bytes());
        let mut h = Header { version: 0x2000_0000, prev: P.block_id(parent), merkle_root: sha256d(&cb), time: parent.time + 60, bits: 0x207f_ffff, nonce: 0 };
        loop {
            let id = P.block_id(&h);
            if crate::sync::pow_ok(P, &id, &HeaderEntry { header: h, auxpow: None }).is_ok() == good {
                let mut raw = h.encode().to_vec();
                raw.push(1);
                raw.extend(&cb);
                return (id, h, raw);
            }
            h.nonce += 1;
        }
    }

    fn headers_msg(hs: &[Header]) -> Vec<u8> {
        let mut p = Vec::new();
        write_varint(&mut p, hs.len() as u64);
        for h in hs {
            p.extend(h.encode());
            p.push(0);
        }
        p
    }

    /// A Live chain with one outbound connection to a node of ours, and only the writer running; the node's stream
    fn relay_setup(n: &str) -> (Arc<Chain>, std::path::PathBuf, Vec<JoinHandle<()>>, TcpStream) {
        let (l, a) = listener();
        let (c, _mp, d) = chain(n, &format!("peers={a}\noutbound=1\nblock_relay=0\n"));
        let mut hs = c.net.spawn();
        hs.push(c.spawn_writer_only());
        let mut s = accept_within(&l, Duration::from_secs(5)).expect("our node connects");
        shake(&mut s, true);
        // BIP130: we ask to hear of new blocks as headers
        wait_for(&mut s, "sendheaders");
        (c, d, hs, s)
    }

    fn relay_end(c: Arc<Chain>, d: std::path::PathBuf, hs: Vec<JoinHandle<()>>) {
        c.net.shutdown();
        c.progress.stop.store(true, Ordering::SeqCst);
        for h in hs {
            h.join().unwrap();
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    fn genesis(c: &Chain) -> Header {
        c.store.header(0).unwrap().1
    }

    #[test]
    fn a_new_header_and_its_block_come_over_the_lasting_connection() {
        let (c, d, hs, mut s) = relay_setup("relay-block");
        let (id, h, raw) = block_on(&genesis(&c), 1, true);
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        // the header is ours at once; its block is asked for over this same connection, with its MWEB data
        assert!(until(Duration::from_secs(5), || c.htip() == 1));
        let gd = wait_for(&mut s, "getdata");
        assert_eq!(crate::listen::parse_inv(&gd), vec![(P.format.block_inv(), id)]);
        s.write_all(&encode_message(P.magic, "block", &raw)).unwrap();
        assert!(until(Duration::from_secs(5), || c.stored() == 1), "the block is on disk");
        assert!(c.queued().is_empty());
        relay_end(c, d, hs);
    }

    #[test]
    fn an_inv_of_an_unknown_block_asks_for_headers_over_that_connection() {
        let (c, d, hs, mut s) = relay_setup("relay-inv");
        let (id, h, _) = block_on(&genesis(&c), 2, true);
        s.write_all(&encode_message(P.magic, "inv", &inv_payload(MSG_BLOCK, &[id]))).unwrap();
        let gh = wait_for(&mut s, "getheaders");
        let (loc, _) = crate::listen::parse_locator(&gh).unwrap();
        assert_eq!(loc.first(), Some(&P.genesis_hash()));
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        assert!(until(Duration::from_secs(5), || c.htip() == 1));
        relay_end(c, d, hs);
    }

    #[test]
    fn headers_that_do_not_connect_are_asked_for_with_our_locator() {
        let (c, d, hs, mut s) = relay_setup("relay-gap");
        let (_, h1, _) = block_on(&genesis(&c), 3, true);
        let (_, h2, _) = block_on(&h1, 3, true);
        // only the second: its parent is unknown here
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h2]))).unwrap();
        wait_for(&mut s, "getheaders");
        assert_eq!(c.htip(), 0);
        // the answer to our locator: both, and both are ours
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h1, h2]))).unwrap();
        assert!(until(Duration::from_secs(5), || c.htip() == 2));
        relay_end(c, d, hs);
    }

    #[test]
    fn a_header_that_misses_its_proof_of_work_closes_the_connection() {
        let (c, d, hs, mut s) = relay_setup("relay-bad");
        let (_, h, _) = block_on(&genesis(&c), 4, false);
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (0, 0, 0)), "closed");
        assert_eq!(c.htip(), 0);
        relay_end(c, d, hs);
    }

    #[test]
    fn a_new_block_that_does_not_come_goes_to_the_downloaders() {
        let (c, d, hs, mut s) = relay_setup("relay-late");
        let (_, h, _) = block_on(&genesis(&c), 5, true);
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        wait_for(&mut s, "getdata");
        // the node never sends it: after RELAY_BLOCK_WAIT the height waits for the downloaders
        assert!(until(RELAY_BLOCK_WAIT + Duration::from_secs(3), || c.queued() == vec![1]));
        assert_eq!(c.stored(), 0);
        relay_end(c, d, hs);
    }

    #[test]
    fn a_wrong_block_closes_the_connection_and_its_height_is_asked_again() {
        let (c, d, hs, mut s) = relay_setup("relay-wrong");
        let (_, h, mut raw) = block_on(&genesis(&c), 6, true);
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        wait_for(&mut s, "getdata");
        // same header, another coinbase: the merkle root does not match
        let n = raw.len();
        raw[n - 10] ^= 1;
        s.write_all(&encode_message(P.magic, "block", &raw)).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (0, 0, 0)), "closed");
        assert!(until(Duration::from_secs(5), || c.queued() == vec![1]));
        assert_eq!(c.stored(), 0);
        relay_end(c, d, hs);
    }

    // ---- a block once more, from another peer (net/again.rs) ----

    /// The chain listens; how a node connects to it
    fn door(c: &Arc<Chain>) -> (String, Vec<JoinHandle<()>>) {
        let (l, a) = listener();
        drop(l);
        (a.clone(), crate::listen::start(c.clone(), &a, vec![]).unwrap())
    }

    /// A node that comes to us and answers every request for a block with `copy` (None: notfound; Some(empty): it says
    /// nothing). How often it was asked.
    fn node_with(at: &str, copy: Option<Vec<u8>>) -> Arc<AtomicU64> {
        let mut s = TcpStream::connect(at).unwrap();
        s.write_all(&encode_message(P.magic, "version", &their_version(true, CORE_SERVICES))).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        wait_for(&mut s, "verack");
        s.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        let n = Arc::new(AtomicU64::new(0));
        let asked = n.clone();
        std::thread::spawn(move || {
            while let Ok((cmd, p)) = read_msg(&mut s, P.magic, MAX_BIG) {
                if cmd != "getdata" {
                    continue;
                }
                asked.fetch_add(1, Ordering::SeqCst);
                let (cmd, p) = match &copy {
                    Some(raw) if raw.is_empty() => continue,
                    Some(raw) => ("block", raw.clone()),
                    None => ("notfound", p),
                };
                if s.write_all(&encode_message(P.magic, cmd, &p)).is_err() {
                    return;
                }
            }
        });
        n
    }

    #[test]
    fn a_changed_copy_of_a_block_is_replaced_by_another_peers_and_its_giver_closed() {
        let (c, d, mut hs, mut s) = relay_setup("again");
        let (id, h, raw) = block_on(&genesis(&c), 1, true);
        let with = |x: &[u8]| [&raw[..], x].concat();
        // the first node gives a copy with something behind the transactions: the hash is right all the same
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        wait_for(&mut s, "getdata");
        s.write_all(&encode_message(P.magic, "block", &with(&[1, 2, 3]))).unwrap();
        assert!(until(Duration::from_secs(5), || c.stored() == 1));
        assert_eq!(c.store.block(1).unwrap(), with(&[1, 2, 3]));
        let good = |b: &arcade_chain::Block| if b.extra.is_empty() { Ok(()) } else { Err("changed".to_string()) };
        // who gave it is not asked again, and there is nobody else
        assert_eq!(c.net.block_again(1, id, &good).unwrap_err(), "no other peer to ask for it");
        let (at, lh) = door(&c);
        hs.extend(lh);
        let others = [node_with(&at, Some(with(&[9]))), node_with(&at, None), node_with(&at, Some(vec![]))];
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 3)));
        assert_eq!(c.net.block_again(1, id, &good).unwrap_err(), "3 other peers asked: 1 gave no better copy, 2 gave none");
        assert!(others.iter().all(|n| n.load(Ordering::SeqCst) == 1));
        // nobody is blamed while nobody has a better one, and the copy stays
        assert_eq!(c.net.counts(), (1, 0, 3));
        assert_eq!(c.store.block(1).unwrap(), with(&[1, 2, 3]));
        // one with the whole block comes
        let right = node_with(&at, Some(raw.clone()));
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 4)));
        c.net.block_again(1, id, &good).unwrap();
        assert_eq!(right.load(Ordering::SeqCst), 1);
        assert_eq!(c.store.block(1).unwrap(), raw);
        assert_eq!((c.stored(), c.htip()), (1, 1));
        assert!(until(Duration::from_secs(5), || c.net.counts().0 == 0), "the giver of the changed copy is closed");
        // a block that is not on the best chain (any more): nobody is asked
        let (other, _, _) = block_on(&genesis(&c), 2, true);
        assert!(c.net.block_again(1, other, &good).unwrap_err().contains("not on the best chain"));
        assert_eq!(right.load(Ordering::SeqCst), 1);
        relay_end(c, d, hs);
    }

    /// A copy without any witness beside one with it: the second transaction lies elsewhere in the block, and the txindex
    /// points to where it lay. Such a copy is not replaced behind the txindex's back.
    #[test]
    fn a_copy_whose_transactions_lie_elsewhere_is_not_replaced() {
        let (c, d, mut hs, mut s) = relay_setup("again-moved");
        let tx = |script: &[u8], from: [u8; 32], outs: &[(u64, Vec<u8>)], wit: Option<&[u8]>| {
            let mut o = 1i32.to_le_bytes().to_vec();
            if wit.is_some() {
                o.extend([0, 1]);
            }
            o.push(1);
            o.extend(from);
            o.extend(if from == [0; 32] { u32::MAX } else { 0 }.to_le_bytes());
            o.push(script.len() as u8);
            o.extend(script);
            o.extend(u32::MAX.to_le_bytes());
            o.push(outs.len() as u8);
            for (v, s) in outs {
                o.extend(v.to_le_bytes());
                o.push(s.len() as u8);
                o.extend(s);
            }
            if let Some(w) = wit {
                o.extend([1, w.len() as u8]);
                o.extend(w);
            }
            o.extend(0u32.to_le_bytes());
            o
        };
        let spend = |wit| tx(&[], [7; 32], &[(1, vec![0x51])], wit);
        let root = sha256d(&[&[0u8; 32][..], &sha256d(&spend(Some(&[5; 9]))).0].concat());
        let commit = sha256d(&[&root.0[..], &[0; 32]].concat());
        let outs = [(0, vec![0x51]), (0, [&[0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed][..], &commit.0].concat())];
        let coinbase = |wit| tx(&[1, 1, 7], [0; 32], &outs, wit);
        let parent = genesis(&c);
        let ids = [sha256d(&coinbase(None)).0, sha256d(&spend(None)).0].concat();
        let mut h = Header { version: 0x2000_0000, prev: P.block_id(&parent), merkle_root: sha256d(&ids), time: parent.time + 60, bits: 0x207f_ffff, nonce: 0 };
        while crate::sync::pow_ok(P, &P.block_id(&h), &HeaderEntry { header: h, auxpow: None }).is_err() {
            h.nonce += 1;
        }
        let block = |a: Vec<u8>, b: Vec<u8>| [&h.encode()[..], &[2], &a, &b].concat();
        let (whole, bare) = (block(coinbase(Some(&[0; 32])), spend(Some(&[5; 9]))), block(coinbase(None), spend(None)));
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        wait_for(&mut s, "getdata");
        // since 2026-12-27 a copy without its witnesses is not taken when it comes; one from before may be on disk
        assert!(crate::sync::check_raw(P, P.block_id(&h), &bare).is_err());
        s.write_all(&encode_message(P.magic, "block", &whole)).unwrap();
        assert!(until(Duration::from_secs(5), || c.stored() == 1));
        c.store.put_block(1, &bare).unwrap();
        let (at, lh) = door(&c);
        hs.extend(lh);
        node_with(&at, Some(whole));
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 1)));
        let e = c.net.block_again(1, P.block_id(&h), &|b| b.txs[0].has_witness().then_some(()).ok_or("no witness".into())).unwrap_err();
        assert!(e.contains("txindex"), "{e}");
        assert_eq!(c.store.block(1).unwrap(), bare);
        relay_end(c, d, hs);
    }

    /// Litecoin Core before 0.21: NETWORK, WITNESS, NETWORK_LIMITED, no MWEB
    const OLD_SERVICES: u64 = 1 | 8 | 1024;

    /// A Litecoin node as all threads of the chain meet it (headers, downloads, the lasting connection). It has the block
    /// from `has` on; asked for a block it does not have it says nothing, as Core does.
    #[derive(Default)]
    struct Node {
        has: AtomicBool,
        headers_asked: AtomicU64,
        blocks_asked: AtomicU64,
        /// the lasting connection, to announce over
        lasting: Mutex<Option<TcpStream>>,
    }

    fn node(l: std::net::TcpListener, h: Header, raw: Vec<u8>) -> Arc<Node> {
        let node = Arc::new(Node::default());
        let n = node.clone();
        std::thread::spawn(move || {
            while let Some(mut s) = accept_within(&l, Duration::from_secs(20)) {
                let (n, raw) = (n.clone(), raw.clone());
                std::thread::spawn(move || {
                    let mut version = arcade_chain::p2p::version_payload_with(P, None, 0, true, CORE_SERVICES);
                    version[72..80].copy_from_slice(&(arcade_chain::p2p::node_nonce() ^ 0x77).to_le_bytes());
                    while let Ok((cmd, p)) = read_msg(&mut s, P.magic, MAX_BIG) {
                        let has = n.has.load(Ordering::SeqCst);
                        let answers = match cmd.as_str() {
                            "version" => vec![("version", version.clone()), ("verack", Vec::new())],
                            "ping" => vec![("pong", p)],
                            "sendheaders" => {
                                *n.lasting.lock().unwrap() = Some(s.try_clone().unwrap());
                                continue;
                            }
                            "getheaders" => {
                                n.headers_asked.fetch_add(1, Ordering::SeqCst);
                                let new = has && crate::listen::parse_locator(&p).unwrap().0.first() != Some(&P.block_id(&h));
                                vec![("headers", headers_msg(if new { std::slice::from_ref(&h) } else { &[] }))]
                            }
                            "getdata" => {
                                n.blocks_asked.fetch_add(1, Ordering::SeqCst);
                                if !has {
                                    continue;
                                }
                                vec![("block", raw.clone())]
                            }
                            _ => continue,
                        };
                        for (cmd, p) in answers {
                            if s.write_all(&encode_message(P.magic, cmd, &p)).is_err() {
                                return;
                            }
                        }
                    }
                });
            }
        });
        node
    }

    /// As on Litecoin main (2026-12-26, every seventh block over 30 s late): an old node tells of a new block first, the
    /// others do not have it yet. Nothing may start from that; the block comes with the first node that has it whole.
    #[test]
    fn a_node_that_cannot_give_the_new_block_starts_nothing() {
        let (l, a) = listener();
        let (c, _mp, d) = chain("old-first", &format!("peers={a}\nper_peer=8\noutbound=1\nblock_relay=0\n"));
        let (id, h, raw) = block_on(&genesis(&c), 8, true);
        let node = node(l, h, raw);
        let mut hs = c.net.spawn();
        hs.extend(c.spawn());
        let (lb, b) = listener();
        drop(lb);
        hs.extend(crate::listen::start(c.clone(), &b, Vec::new()).unwrap());
        // the header thread has asked once and waits for the next block, the lasting connection is there
        assert!(until(Duration::from_secs(5), || node.headers_asked.load(Ordering::SeqCst) == 1 && node.lasting.lock().unwrap().is_some()));
        let mut old = TcpStream::connect(&b).unwrap();
        old.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        old.write_all(&encode_message(P.magic, "version", &their_version(true, OLD_SERVICES))).unwrap();
        wait_for(&mut old, "verack");
        old.write_all(&encode_message(P.magic, "verack", &[])).unwrap();
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 1)));
        old.write_all(&encode_message(P.magic, "inv", &inv_payload(MSG_BLOCK, &[id]))).unwrap();
        old.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        // it is asked for nothing, nobody else is, and it stays connected
        old.set_read_timeout(Some(Duration::from_millis(2500))).unwrap();
        while let Ok((cmd, _)) = read_msg(&mut old, P.magic, MAX_BIG) {
            assert!(cmd != "getheaders" && cmd != "getdata", "{cmd} to the old node");
        }
        assert_eq!((c.htip(), node.headers_asked.load(Ordering::SeqCst), node.blocks_asked.load(Ordering::SeqCst)), (0, 1, 0));
        assert_eq!(c.net.counts(), (1, 0, 1));
        // the other node has the block now and says so
        node.has.store(true, Ordering::SeqCst);
        node.lasting.lock().unwrap().as_mut().unwrap().write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        assert!(until(Duration::from_secs(3), || c.stored() == 1), "header and block over its connection, at once");
        assert_eq!(node.blocks_asked.load(Ordering::SeqCst), 1);
        relay_end(c, d, hs);
    }

    /// The few outbound places are for nodes that can give us new blocks
    #[test]
    fn an_old_node_gets_no_outbound_place() {
        let ((lo, old), (lg, good)) = (listener(), listener());
        let (c, _mp, d) = chain("old-out", &format!("peers={old},{good}\noutbound=1\nblock_relay=0\n"));
        let hs = c.net.spawn();
        let mut s = accept_within(&lo, Duration::from_secs(5)).expect("the first one in the book");
        shake_as(&mut s, true, OLD_SERVICES);
        let mut s2 = accept_within(&lg, Duration::from_secs(5)).expect("the other one instead");
        shake(&mut s2, true);
        assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 0)));
        assert_eq!(c.book().addrs(), vec![good], "out of the sync's book too");
        assert!(accept_within(&lo, Duration::from_millis(1500)).is_none(), "and not asked again");
        // on a chain without MWEB every node can
        let k = Chain::open("k", &arcade_chain::params::KOTIA_MAIN, &d.join("k"), &ChainConf::parse(""), Arc::new(Pool::new(1 << 20)), Arc::new(InitSlot::new()), Arc::new(Progress::default())).unwrap();
        assert!(k.serves_blocks(5) && !c.serves_blocks(5));
        relay_end(c, d, hs);
    }

    /// Kotia: as soon as it is certain from when on its blocks have witnesses, our few places go to nodes that have them.
    /// The others rest and stay in the book: they may be updated.
    #[test]
    fn a_node_without_witnesses_gets_no_place_once_the_start_is_certain() {
        let without = CORE_SERVICES & !NODE_WITNESS;
        for (n, from) in [("witness-open", u32::MAX), ("witness-certain", 5_000)] {
            let ((lo, old), (lg, good)) = (listener(), listener());
            let (c, _mp, d) = chain(n, &format!("peers={old},{good}\noutbound=1\nblock_relay=0\n"));
            c.set_header_rules(crate::sync::tests::Own::new(from));
            assert!(c.serves_blocks(without), "it has the next blocks");
            let hs = c.net.spawn();
            let mut s = accept_within(&lo, Duration::from_secs(5)).expect("the first one in the book");
            shake_as(&mut s, true, without);
            let other = accept_within(&lg, Duration::from_secs(5));
            assert_eq!(other.is_some(), from == 5_000);
            let other = other.map(|mut s| {
                shake(&mut s, true);
                s
            });
            assert!(until(Duration::from_secs(5), || c.net.counts() == (1, 0, 0)));
            assert_eq!(c.book().addrs().len(), 2);
            relay_end(c, d, hs);
            drop(other);
        }
    }

    /// Kotia with SegWit: a node from before it is asked for a block without the witness flag, and gets ours as it reads
    /// them. One that has witnesses is asked for them, and gets them.
    #[test]
    fn kotia_nodes_with_and_without_witnesses_side_by_side() {
        use crate::listen::tests::{kotia_block, KOTIA};
        let d = std::env::temp_dir().join(format!("chaind-net-kotia-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let progress = Arc::new(Progress::default());
        let c = Chain::open("kotia", &KOTIA, &d, &ChainConf::parse("outbound=0\nblock_relay=0\n"), Arc::new(Pool::new(64 << 20)), Arc::new(InitSlot::new()), progress.clone()).unwrap();
        progress.live.store(true, Ordering::SeqCst);
        let (l, a) = listener();
        drop(l);
        let mut hs = crate::listen::start(c.clone(), &a, Vec::new()).unwrap();
        hs.push(c.spawn_writer_only());
        let send = |s: &mut TcpStream, cmd: &str, p: &[u8]| s.write_all(&encode_message(KOTIA.magic, cmd, p)).unwrap();
        let next = |s: &mut TcpStream, cmd: &str| loop {
            let (got, p) = read_msg(s, KOTIA.magic, MAX_BIG).unwrap();
            if got == cmd {
                return p;
            }
        };
        let open = |services: u64| {
            let mut s = TcpStream::connect(&a).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
            let mut v = arcade_chain::p2p::version_payload_with(&KOTIA, None, 0, true, services);
            v[72..80].copy_from_slice(&(arcade_chain::p2p::node_nonce() ^ 0x55).to_le_bytes());
            send(&mut s, "version", &v);
            next(&mut s, "verack");
            send(&mut s, "verack", &[]);
            s
        };
        // (in a header of Kotia the number of transactions is followed by an empty signature)
        let one = |h: &Header| [&headers_msg(std::slice::from_ref(h))[..], &[0]].concat();
        let (mut old, mut new) = (open(1), open(1 | NODE_WITNESS));
        assert!(until(Duration::from_secs(5), || c.net.counts().2 == 2));
        let (id1, h1, _, plain1) = kotia_block(&genesis(&c));
        send(&mut old, "headers", &one(&h1));
        assert_eq!(crate::listen::parse_inv(&next(&mut old, "getdata")), vec![(MSG_BLOCK, id1)]);
        send(&mut old, "block", &plain1);
        assert!(until(Duration::from_secs(5), || c.stored() == 1));
        let (id2, h2, whole2, _) = kotia_block(&h1);
        send(&mut new, "headers", &one(&h2));
        assert_eq!(crate::listen::parse_inv(&next(&mut new, "getdata")), vec![(MSG_BLOCK | MSG_WITNESS_FLAG, id2)]);
        send(&mut new, "block", &whole2);
        assert!(until(Duration::from_secs(5), || c.stored() == 2));
        assert_eq!((c.store.block(1), c.store.block(2)), (Some(plain1), Some(whole2)));
        // one made here
        let (_, _, whole3, plain3) = kotia_block(&h2);
        assert_eq!(c.net.send_block(&whole3).unwrap(), 2);
        assert_eq!((next(&mut old, "block"), next(&mut new, "block")), (plain3, whole3));
        relay_end(c, d, hs);
    }

    #[test]
    fn in_init_announced_headers_are_left_to_the_header_thread() {
        let (c, d, hs, mut s) = relay_setup("relay-init");
        c.progress.live.store(false, Ordering::SeqCst);
        let (_, h, _) = block_on(&genesis(&c), 7, true);
        s.write_all(&encode_message(P.magic, "headers", &headers_msg(&[h]))).unwrap();
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(c.htip(), 0);
        assert_eq!(c.net.counts(), (1, 0, 0), "not closed: only not taken");
        relay_end(c, d, hs);
    }
}
