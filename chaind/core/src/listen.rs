//! Incoming peers, for every chain the same (plan stage E, 2026-11-30; taken over from chaind-old's listen.rs, which
//! Kotia needed: other Kotia nodes download the chain from the box). This file takes the connection and shakes hands
//! (limits below); from then on the peer is an equal one of the chain's connections (net.rs, 2026-12-09, as Core):
//!
//! - answered (here, `answer`, for every connection): getheaders (headers), getblocks (inv of block ids), getdata
//!   for blocks (the block as stored; anything else: notfound), getaddr (the peers our book knows).
//! - new blocks and the transactions of the mempool are announced to it (inv), and it may fetch them (user 2026-12-09,
//!   E1: signed transactions may go out here; before only block data went out).
//! - transactions it announces are asked for and taken ONLY through the very same mempool check as any other (coins
//!   there and unspent, signatures, fee, size); headers and blocks it gives are checked as any peer's.
//! - no RPC, no wallet, no keys here: this part of the core does not see them (a module's wallet lives behind the
//!   RPC on 127.0.0.1 with its cookie). Moving coins needs a signature with a key, and no message of this port leads
//!   to one.
//!
//! Served is what is on disk in order (`stored`): headers and blocks above it are not the chain yet.
//! Limits: at most MAX_IN incoming peers and PER_IP per address, a version within HANDSHAKE, at most MAX_GETDATA items
//! per getdata; message sizes, write and idle timeouts as every connection's (net.rs). Any breach closes the connection. Listening only when the chain's conf says `listen=` (e.g. "[::]:46174"; several
//! comma-separated). When the chain stops, the listener ends and every incoming connection is closed.

use crate::log::log;
use crate::sync::Chain;
use arcade_chain::encode::write_varint;
use arcade_chain::format::{MSG_WITNESS_FLAG, NODE_WITNESS};
use arcade_chain::hash::sha256d;
use arcade_chain::p2p::{encode_message, parse_version, MSG_BLOCK};
use arcade_chain::Hash256;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_IN: usize = 48;
const PER_IP: usize = 4;
const HANDSHAKE: Duration = Duration::from_secs(30);
const WRITE: Duration = Duration::from_secs(60);
const MAX_PAYLOAD: usize = 128 * 1024;
const MAX_GETDATA: usize = 500;
/// Security fix 2026-12-20 (B-02): the blocks of one getdata answer together at most this many bytes; what is over
/// it is answered notfound (the peer asks again or elsewhere). Before, 500 times the same 1 MB block was 500 MB
const GETDATA_BYTES: usize = 32 << 20;
const MAX_HEADERS: u32 = 2000;
const MAX_INV: u32 = 500;
const NODE_NETWORK: u64 = 1;
/// Litecoin's MWEB bit (protocol.h)
const NODE_MWEB: u64 = 1 << 24;

/// The services we offer an incoming peer: the chain (NODE_NETWORK) and, where the chain has them, its blocks with
/// witness and MWEB data, as they are stored (2026-12-01: Bitcoin and Litecoin Core connect out only to a peer that says
/// so; without the bits they leave at once, and an announced address of ours would be no use).
pub fn services(p: &arcade_chain::params::ChainParams) -> u64 {
    NODE_NETWORK | if p.format.segwit { NODE_WITNESS } else { 0 } | if p.format.mweb { NODE_MWEB } else { 0 }
}
/// what an incoming peer may ask; larger messages of other kinds are skipped up to SKIP_MAX
const REQUESTS: [&str; 6] = ["version", "ping", "getheaders", "getblocks", "getdata", "getaddr"];
const SKIP_MAX: usize = 4 * 1024 * 1024;

struct In {
    id: u64,
    ip: IpAddr,
    keep: bool,
    /// a kept peer's socket (a second handle): a newer connection from the same IP closes it (B-09)
    stream: Option<TcpStream>,
}

#[derive(Default)]
pub struct Listen {
    peers: Mutex<Vec<In>>,
    next: AtomicU64,
    /// connections taken / turned away (for the log)
    taken: AtomicU64,
    refused: AtomicU64,
    /// kept peers (chain.conf keep_peer=<ip[,ip]>, user 2026-12-16: "fester Platz für die eine IP, und den nie
    /// trennen"): always taken, outside MAX_IN and PER_IP, and never closed by us (net.rs Conn::keep)
    keep: Vec<IpAddr>,
}

/// The kept peers of a chain.conf value "ip[,ip]" (keep_peer=); an entry that is no IP is an error.
pub fn parse_keep(v: &str) -> Result<Vec<IpAddr>, String> {
    v.split(',').map(str::trim).filter(|s| !s.is_empty())
        .map(|s| s.parse::<IpAddr>().map(canonical).map_err(|_| format!("keep_peer={s}: not an IP address")))
        .collect()
}

/// Start listening on `binds` for `chain`: an accepting thread per address. The handles end when the chain stops.
pub fn start(chain: Arc<Chain>, binds: &str, keep: Vec<IpAddr>) -> Result<Vec<JoinHandle<()>>, String> {
    for ip in &keep {
        log(&chain.name, &format!("kept peer {ip}: own place beside the {MAX_IN} incoming ones, never closed by us"));
    }
    let l = Arc::new(Listen { keep, ..Listen::default() });
    let mut hs = Vec::new();
    for b in binds.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let a: SocketAddr = b.parse().map_err(|_| format!("listen={b}: not an address with port"))?;
        // "[::]:port" takes IPv4 and IPv6 (Linux dual stack); "0.0.0.0:port" IPv4 only
        let listener = TcpListener::bind(a).map_err(|e| format!("listen {b}: {e}"))?;
        // not blocking: the thread looks at the chain's stop flag between connections
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let takes = if chain.net.takes_txs() { "blocks and checked transactions both ways" } else { "block data only, nothing taken in" };
        log(&chain.name, &format!("listen on {b} (incoming peers: {takes})"));
        let (c, l2) = (chain.clone(), l.clone());
        hs.push(std::thread::Builder::new().name(format!("{}-listen", chain.name)).spawn(move || accept(c, l2, listener)).map_err(|e| e.to_string())?);
    }
    Ok(hs)
}

fn stopping(c: &Chain) -> bool {
    c.progress.stop.load(Ordering::Relaxed)
}

fn accept(c: Arc<Chain>, l: Arc<Listen>, listener: TcpListener) {
    while !stopping(&c) {
        let (s, addr) = match listener.accept() {
            Ok(x) => x,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
            Err(_) => {
                std::thread::sleep(Duration::from_millis(200));
                continue;
            }
        };
        let _ = s.set_nonblocking(false);
        let ip = canonical(addr.ip());
        let keep = l.keep.contains(&ip);
        if !keep {
            // the limits count only the others: a kept peer has its own place
            let ps = l.peers.lock().unwrap();
            // security fix 2026-12-20 (B-02): a connection counts from here on, not only after its handshake (before, any
            // number of half-open ones each had a thread and a file descriptor); IPv6 per /64
            if ps.iter().filter(|p| !p.keep).count() >= MAX_IN || ps.iter().filter(|p| !p.keep && same_group(p.ip, ip)).count() >= PER_IP {
                l.refused.fetch_add(1, Ordering::Relaxed);
                continue; // dropped: closes it
            }
        }
        let id = l.next.fetch_add(1, Ordering::Relaxed);
        let mut ps = l.peers.lock().unwrap();
        if keep {
            // security fix 2026-12-21 (B-09): a kept IP has at most one connection; a new one replaces the old
            // (still no time limits on it: user 2026-12-16)
            for p in ps.iter().filter(|p| p.keep && p.ip == ip) {
                if let Some(old) = &p.stream {
                    let _ = old.shutdown(std::net::Shutdown::Both);
                }
            }
        }
        ps.push(In { id, ip, keep, stream: if keep { s.try_clone().ok() } else { None } });
        drop(ps);
        let (c, l) = (c.clone(), l.clone());
        std::thread::spawn(move || {
            let r = serve(&c, &l, s, addr, ip, id, keep);
            l.peers.lock().unwrap().retain(|p| p.id != id);
            if keep {
                let why = match r { Ok(()) => "connection ended".to_string(), Err(e) => e };
                log(&c.name, &format!("kept peer {addr}: {why}"));
            }
        });
    }
    // the chain stops: its connections close (also the incoming ones, whose threads then end at once)
    c.net.shutdown();
}

fn canonical(ip: IpAddr) -> IpAddr {
    match ip {
        IpAddr::V6(v6) => v6.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

/// Reads from `s` until `until` at the latest (security fix 2026-12-20, B-02): the version must come within HANDSHAKE
/// in all, not within HANDSHAKE per read (one byte every 29 s held a connection for ever)
struct ByDeadline<'a> {
    s: &'a mut TcpStream,
    until: Instant,
}

impl Read for ByDeadline<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "no version in time"));
        }
        self.s.set_read_timeout(Some(left))?;
        self.s.read(buf)
    }
}

/// Same address, or for IPv6 the same /64 (one host has many addresses there)
fn same_group(a: IpAddr, b: IpAddr) -> bool {
    match (a, b) {
        (IpAddr::V6(x), IpAddr::V6(y)) => x.segments()[..4] == y.segments()[..4],
        _ => a == b,
    }
}

fn read(s: &mut TcpStream, magic: [u8; 4], until: Instant) -> Result<(String, Vec<u8>), String> {
    let mut s = ByDeadline { s, until };
    let mut head = [0u8; 24];
    s.read_exact(&mut head).map_err(|e| e.to_string())?;
    if head[..4] != magic {
        return Err("bad magic".into());
    }
    let end = head[4..16].iter().position(|&b| b == 0).unwrap_or(12);
    let cmd = String::from_utf8_lossy(&head[4..4 + end]).into_owned();
    let len = u32::from_le_bytes(head[16..20].try_into().unwrap()) as usize;
    if len > MAX_PAYLOAD {
        // requests are small; a big message of a kind we ignore anyway (inv, addr, tx, block) is skipped unread
        if REQUESTS.contains(&cmd.as_str()) || len > SKIP_MAX {
            return Err(format!("{cmd}: {len} bytes, too large"));
        }
        let n = std::io::copy(&mut (&mut s).take(len as u64), &mut std::io::sink()).map_err(|e| e.to_string())?;
        if n as usize != len {
            return Err("closed".into());
        }
        return Ok((cmd, Vec::new()));
    }
    let mut p = vec![0u8; len];
    s.read_exact(&mut p).map_err(|e| e.to_string())?;
    if sha256d(&p).0[..4] != head[20..24] {
        return Err("bad checksum".into());
    }
    Ok((cmd, p))
}

fn send(w: &Arc<Mutex<TcpStream>>, magic: [u8; 4], cmd: &str, payload: &[u8]) -> Result<(), String> {
    w.lock().unwrap().write_all(&encode_message(magic, cmd, payload)).map_err(|e| e.to_string())
}

fn net_addr(out: &mut Vec<u8>, addr: Option<SocketAddr>, services: u64) {
    out.extend_from_slice(&services.to_le_bytes());
    let (ip, port) = match addr {
        Some(SocketAddr::V4(a)) => (a.ip().to_ipv6_mapped().octets(), a.port()),
        Some(SocketAddr::V6(a)) => (a.ip().octets(), a.port()),
        None => ([0u8; 16], 0),
    };
    out.extend_from_slice(&ip);
    out.extend_from_slice(&port.to_be_bytes());
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Our version for an incoming peer: we serve the chain (NODE_NETWORK); its transactions we want (relay 1) only when
/// the chain runs a relay that checks them.
fn version(c: &Chain, peer: SocketAddr, txs: bool) -> Vec<u8> {
    let p = c.params;
    let mut v = Vec::new();
    v.extend_from_slice(&p.protocol_version.to_le_bytes());
    v.extend_from_slice(&services(p).to_le_bytes());
    v.extend_from_slice(&(now() as i64).to_le_bytes());
    net_addr(&mut v, Some(peer), 0);
    net_addr(&mut v, None, services(p));
    // this node's nonce (the same as in its outgoing versions): if the "peer" is this node itself, it sees it (2026-12-04)
    v.extend_from_slice(&arcade_chain::p2p::node_nonce().to_le_bytes());
    let ua = p.user_agent().as_bytes();
    write_varint(&mut v, ua.len() as u64);
    v.extend_from_slice(ua);
    v.extend_from_slice(&(c.stored() as i32).to_le_bytes());
    v.push(txs as u8);
    v
}

struct Rd<'a> {
    b: &'a [u8],
    i: usize,
}

impl Rd<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let x = self.b.get(self.i..self.i + n)?;
        self.i += n;
        Some(x)
    }
    fn varint(&mut self) -> Option<u64> {
        let f = *self.take(1)?.first()?;
        Some(match f {
            0xfd => u16::from_le_bytes(self.take(2)?.try_into().ok()?) as u64,
            0xfe => u32::from_le_bytes(self.take(4)?.try_into().ok()?) as u64,
            0xff => u64::from_le_bytes(self.take(8)?.try_into().ok()?),
            x => x as u64,
        })
    }
    fn hash(&mut self) -> Option<Hash256> {
        Some(Hash256(self.take(32)?.try_into().ok()?))
    }
}

/// getheaders / getblocks: (locator, stop)
pub(crate) fn parse_locator(p: &[u8]) -> Option<(Vec<Hash256>, Hash256)> {
    let mut r = Rd { b: p, i: 0 };
    r.take(4)?;
    let n = r.varint()?;
    if n > 101 {
        return None;
    }
    let mut v = Vec::with_capacity(n as usize);
    for _ in 0..n {
        v.push(r.hash()?);
    }
    Some((v, r.hash()?))
}

/// The height of a block id on our chain, at most `tip`.
/// A block of an MWEB chain asked for without the MWEB flag (MSG_MWEB_FLAG, 1 << 29) goes out as Litecoin Core sends
/// it then (SERIALIZE_NO_MWEB): the HogEx as a plain transaction, no extension block. A peer without MWEB (OmniLite
/// 0.18, 2026-12-03) can't read the stored form and lets the request run out. Stored as it is; unreadable stays as it is.
fn without_mweb_unless_asked(fmt: &arcade_chain::format::Format, kind: u32, raw: Vec<u8>) -> Vec<u8> {
    if !fmt.mweb || kind & arcade_chain::format::MSG_MWEB_FLAG != 0 {
        return raw;
    }
    match arcade_chain::Block::parse_with(&raw, fmt) {
        Ok(b) if !b.extra.is_empty() || b.txs.iter().any(|t| t.hogex) => b.encode_without_mweb(fmt),
        _ => raw,
    }
}

/// A Kotia block for a node that does not ask for witnesses, one from before SegWit: without them, as Kotia Core sends it
/// then. None: it has none, or it is a block of another chain (those go out as they are stored, as before).
pub(crate) fn without_witness(fmt: &arcade_chain::format::Format, raw: &[u8]) -> Option<Vec<u8>> {
    if !(fmt.tx_time && fmt.segwit) {
        return None;
    }
    let b = arcade_chain::Block::parse_with(raw, fmt).ok()?;
    b.txs.iter().any(|t| t.has_witness()).then(|| b.encode_without_witness())
}

fn on_chain(c: &Chain, id: &Hash256, tip: u32) -> Option<u32> {
    c.store.height_of(id).filter(|&h| h <= tip && c.store.id_at(h) == Some(*id))
}

/// The height after the first locator entry on our chain (0 = from genesis on).
fn fork_point(c: &Chain, loc: &[Hash256], tip: u32) -> u32 {
    loc.iter().find_map(|h| on_chain(c, h, tip)).map_or(0, |h| h + 1)
}

/// The items of an inv/notfound: (kind, id); at most MAX_GETDATA, a malformed rest is dropped.
pub(crate) fn parse_inv(p: &[u8]) -> Vec<(u32, Hash256)> {
    let mut r = Rd { b: p, i: 0 };
    let n = r.varint().unwrap_or(0).min(MAX_GETDATA as u64);
    let mut v = Vec::new();
    for _ in 0..n {
        let (Some(k), Some(h)) = (r.take(4).map(|k| u32::from_le_bytes(k.try_into().unwrap())), r.hash()) else { break };
        v.push((k, h));
    }
    v
}

fn inv(ids: &[Hash256]) -> Vec<u8> {
    let mut p = Vec::new();
    write_varint(&mut p, ids.len() as u64);
    for id in ids {
        p.extend_from_slice(&MSG_BLOCK.to_le_bytes());
        p.extend_from_slice(&id.0);
    }
    p
}

/// What stands between a header and its transactions: the AuxPoW of a merge-mined block (`block` reads it raw), nothing
/// else. None: the block can't be read, the header can't be told.
fn auxpow_bytes(fmt: &arcade_chain::format::Format, h: &arcade_chain::Header, block: impl FnOnce() -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    if !fmt.has_auxpow(h) {
        return Some(Vec::new());
    }
    arcade_chain::Block::parse_with(&block()?, fmt).ok()?.auxpow.map(|a| a.raw)
}

/// The answer to getheaders: up to MAX_HEADERS headers after the fork point (or just `stop` with no locator, Core's
/// rule), each with a tx count of 0 and, on chains whose blocks carry a signature, an empty one. A merge-mined header goes
/// out with its AuxPoW, as Dogecoin and Pepecoin Core write it (2026-12-22); it is read from the block on disk.
fn headers_answer(c: &Chain, loc: &[Hash256], stop: &Hash256, tip: u32) -> Vec<u8> {
    let from = if loc.is_empty() { on_chain(c, stop, tip).unwrap_or(tip + 1) } else { fork_point(c, loc, tip) };
    let mut body = Vec::new();
    let mut n = 0u64;
    let mut h = from;
    while h <= tip && n < MAX_HEADERS as u64 {
        let Some((hid, hd)) = c.store.header(h) else { break };
        let Some(aux) = auxpow_bytes(&c.params.format, &hd, || c.store.block(h)) else { break };
        body.extend_from_slice(&hd.encode());
        body.extend_from_slice(&aux);
        body.push(0); // tx count
        if c.params.format.block_sig {
            body.push(0); // block signature (not in headers)
        }
        n += 1;
        if hid == *stop {
            break;
        }
        h += 1;
    }
    let mut out = Vec::new();
    write_varint(&mut out, n);
    out.extend(body);
    out
}

/// A peer's request for our chain, answered as an incoming peer's (getheaders: headers, getblocks: inv, getdata: the
/// blocks as stored or notfound, getaddr: the peers of our book): the messages to send back. The same for our outbound
/// connections, which announce NODE_NETWORK (`services`) and so must serve as well. `tip`: what is on disk in order.
pub(crate) fn answer(c: &Chain, cmd: &str, p: &[u8], tip: u32) -> Result<Vec<(&'static str, Vec<u8>)>, String> {
    let mut msgs = Vec::new();
    match cmd {
        "getheaders" => {
            let (loc, stop) = parse_locator(p).ok_or("bad getheaders")?;
            msgs.push(("headers", headers_answer(c, &loc, &stop, tip)));
        }
        "getblocks" => {
            let (loc, stop) = parse_locator(p).ok_or("bad getblocks")?;
            let mut ids = Vec::new();
            let mut h = fork_point(c, &loc, tip);
            while h <= tip && (ids.len() as u32) < MAX_INV {
                let Some(bid) = c.store.id_at(h) else { break };
                ids.push(bid);
                if bid == stop {
                    break;
                }
                h += 1;
            }
            if !ids.is_empty() {
                msgs.push(("inv", inv(&ids)));
            }
        }
        "getdata" => {
            let mut r = Rd { b: p, i: 0 };
            let n = r.varint().ok_or("bad getdata")?;
            if n as usize > MAX_GETDATA {
                return Err(format!("getdata of {n} items"));
            }
            let mut missing = Vec::new();
            // security fix 2026-12-20 (B-02): each block once, and all together at most GETDATA_BYTES
            let mut seen = std::collections::HashSet::new();
            let mut bytes = 0usize;
            for _ in 0..n {
                let kind = u32::from_le_bytes(r.take(4).ok_or("bad getdata")?.try_into().unwrap());
                let h = r.hash().ok_or("bad getdata")?;
                // blocks only (MSG_BLOCK), and only those of our chain on disk
                if !seen.insert((kind, h)) {
                    continue;
                }
                if bytes >= GETDATA_BYTES {
                    missing.push((kind, h));
                    continue;
                }
                let height = (kind & 0xffff == MSG_BLOCK).then(|| on_chain(c, &h, tip)).flatten();
                let raw = height.and_then(|height| c.store.block(height)).map(|r| without_mweb_unless_asked(&c.params.format, kind, r));
                // (a block below the start of SegWit has no witness: it need not be read for that)
                let plain = kind & MSG_WITNESS_FLAG == 0 && height.is_some_and(|height| !c.has_witnesses(0, height));
                match raw.map(|r| plain.then(|| without_witness(&c.params.format, &r)).flatten().unwrap_or(r)) {
                    Some(raw) => {
                        bytes += raw.len();
                        msgs.push(("block", raw));
                    }
                    None => missing.push((kind, h)),
                }
            }
            if !missing.is_empty() {
                let mut out = Vec::new();
                write_varint(&mut out, missing.len() as u64);
                for (k, h) in missing {
                    out.extend_from_slice(&k.to_le_bytes());
                    out.extend_from_slice(&h.0);
                }
                msgs.push(("notfound", out));
            }
        }
        "getaddr" => {
            let ps: Vec<SocketAddr> = c.book().addrs().iter().filter_map(|a| a.parse().ok()).collect();
            let mut out = Vec::new();
            write_varint(&mut out, ps.len() as u64);
            for a in ps {
                out.extend_from_slice(&(now() as u32).to_le_bytes());
                net_addr(&mut out, Some(a), NODE_NETWORK);
            }
            msgs.push(("addr", out));
        }
        _ => {}
    }
    Ok(msgs)
}

fn serve(c: &Arc<Chain>, l: &Listen, mut s: TcpStream, addr: SocketAddr, _ip: IpAddr, _id: u64, keep: bool) -> Result<(), String> {
    let magic = c.params.magic;
    s.set_read_timeout(Some(HANDSHAKE)).ok();
    s.set_write_timeout(Some(WRITE)).ok();
    s.set_nodelay(true).ok();
    // the peer speaks first: its version
    let (cmd, p) = read(&mut s, magic, Instant::now() + HANDSHAKE)?;
    if cmd != "version" {
        return Err("no version".into());
    }
    let pv = parse_version(&p).map_err(|e| e.to_string())?;
    // what it tells of its height counts for the network's height; not from this node itself (2026-12-04)
    if !pv.is_self() {
        c.note_peer_height(pv.start_height);
    }
    let w = Arc::new(Mutex::new(s.try_clone().map_err(|e| e.to_string())?));
    send(&w, magic, "version", &version(c, addr, c.net.takes_txs()))?;
    send(&w, magic, "verack", &[])?;
    let n = l.taken.fetch_add(1, Ordering::Relaxed) + 1;
    if keep || n <= 20 || n % 100 == 0 {
        log(&c.name, &format!("incoming peer {addr} ({}, height {}); {} connected, {} so far, {} turned away",
            pv.user_agent.chars().filter(|ch| !ch.is_control()).take(40).collect::<String>(), pv.start_height,
            l.peers.lock().unwrap().len(), n, l.refused.load(Ordering::Relaxed)));
    }
    if keep {
        // a PC that is gone without a word (power off, cable) is noticed by TCP within ~2 min; nothing else ends it
        keepalive(&s);
    }
    // from now on an equal peer of the chain (net.rs): it reads, answers and relays until the connection ends
    c.net.run_inbound(s, addr, pv, &p, keep)
}

/// TCP keepalive on a kept peer's socket: probes after 60 s without traffic, every 10 s, 6 unanswered = gone.
fn keepalive(s: &TcpStream) {
    use std::os::fd::AsRawFd;
    let fd = s.as_raw_fd();
    let set = |level: libc::c_int, opt: libc::c_int, v: libc::c_int| unsafe {
        libc::setsockopt(fd, level, opt, &v as *const libc::c_int as *const libc::c_void, std::mem::size_of::<libc::c_int>() as libc::socklen_t);
    };
    set(libc::SOL_SOCKET, libc::SO_KEEPALIVE, 1);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPIDLE, 60);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPINTVL, 10);
    set(libc::IPPROTO_TCP, libc::TCP_KEEPCNT, 6);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use arcade_chain::format::Format;
    use arcade_chain::p2p::MSG_TX;
    use arcade_chain::params::{ChainParams, KOTIA_MAIN};
    use arcade_chain::Header;

    /// Kotia as its node has it: transactions may have witnesses
    pub(crate) static KOTIA: ChainParams = ChainParams { format: Format { segwit: true, ..Format::POS_TIMED }, ..KOTIA_MAIN };

    /// A mined Kotia block on this one, nothing in it but the coinbase, which commits to its witnesses. With its own
    /// witness, and as a node from before SegWit reads it.
    pub(crate) fn kotia_block(prev: &Header) -> (Hash256, Header, Vec<u8>, Vec<u8>) {
        let time = prev.time + 64;
        let coinbase = |witness: bool| {
            let mut t = 1i32.to_le_bytes().to_vec();
            t.extend(time.to_le_bytes());
            if witness {
                t.extend([0, 1]);
            }
            t.push(1);
            t.extend([0; 32]);
            t.extend(u32::MAX.to_le_bytes());
            t.extend([2, 1, 7]);
            t.extend(u32::MAX.to_le_bytes());
            t.push(1);
            t.extend(0u64.to_le_bytes());
            t.extend([38, 0x6a, 0x24, 0xaa, 0x21, 0xa9, 0xed]);
            t.extend(sha256d(&[0; 64]).0); // the coinbase counts as zero there, and its witness is zero as well
            if witness {
                t.extend([1, 32]);
                t.extend([0; 32]);
            }
            t.extend(0u32.to_le_bytes());
            t
        };
        let h = Header { version: 0x2000_0000, prev: KOTIA.block_id(prev), merkle_root: sha256d(&coinbase(false)), time, bits: KOTIA.pow_limit_bits, nonce: 0 };
        // the last byte: no signature
        let block = |witness| [&h.encode()[..], &[1], &coinbase(witness), &[0]].concat();
        (KOTIA.block_id(&h), h, block(true), block(false))
    }

    #[test]
    fn kotia_witnesses_only_when_asked() {
        use crate::config::ChainConf;
        use crate::module::Progress;
        use crate::ram::Pool;
        use crate::slot::InitSlot;
        let (id, h, whole, plain) = kotia_block(&KOTIA.genesis_header().unwrap());
        assert_eq!(whole.len(), plain.len() + 36);
        let fmt = &KOTIA.format;
        assert_eq!(without_witness(fmt, &whole).as_ref(), Some(&plain));
        assert!(without_witness(fmt, &plain).is_none(), "it has none");
        assert!(without_witness(fmt, &whole[..100]).is_none(), "nothing that can be read");
        // the other chains, and Kotia without SegWit, never change what they send
        let ltc = include_str!("../../vendor/arcade-chain/testdata/ltctest-2215584.hex").trim();
        let ltc: Vec<u8> = (0..ltc.len()).step_by(2).map(|i| u8::from_str_radix(&ltc[i..i + 2], 16).unwrap()).collect();
        assert!(without_witness(&Format::LITECOIN, &ltc).is_none() && without_witness(&KOTIA_MAIN.format, &plain).is_none());

        let d = std::env::temp_dir().join(format!("chaind-listen-w-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let c = Chain::open("t", &KOTIA, &d, &ChainConf::default(), Arc::new(Pool::new(16 << 20)), Arc::new(InitSlot::new()), Arc::new(Progress::default())).unwrap();
        c.store.put_header(1, &id, &h).unwrap();
        c.store.index_id(&id, 1);
        c.store.put_block(1, &whole).unwrap();
        let ask = |kind: u32| answer(&c, "getdata", &[&[1][..], &kind.to_le_bytes(), &id.0].concat(), 1).unwrap();
        // no rules that say from when on there are witnesses, or later than this block: as it is stored
        assert_eq!(ask(MSG_BLOCK), [("block", whole.clone())]);
        let own = crate::sync::tests::Own::new(2);
        c.set_header_rules(own.clone());
        assert_eq!(ask(MSG_BLOCK), [("block", whole.clone())]);
        own.witness_from.store(1, Ordering::SeqCst);
        assert_eq!(ask(MSG_BLOCK), [("block", plain)]);
        assert_eq!(ask(MSG_BLOCK | MSG_WITNESS_FLAG), [("block", whole)]);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// tLTC 2,215,584 (first MWEB block): without the MWEB flag 1,209 bytes, with it the stored 3,315; a chain
    /// without MWEB and a block without MWEB data as stored.
    #[test]
    fn mweb_only_when_asked() {
        use arcade_chain::format::MSG_MWEB_FLAG;
        let h = include_str!("../../vendor/arcade-chain/testdata/ltctest-2215584.hex").trim();
        let raw: Vec<u8> = (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect();
        let ltc = Format::LITECOIN;
        let plain = without_mweb_unless_asked(&ltc, MSG_BLOCK | MSG_WITNESS_FLAG, raw.clone());
        assert_eq!(plain.len(), 1209);
        assert_eq!(without_mweb_unless_asked(&ltc, MSG_BLOCK, raw.clone()), plain);
        assert_eq!(without_mweb_unless_asked(&ltc, MSG_BLOCK | MSG_WITNESS_FLAG | MSG_MWEB_FLAG, raw.clone()), raw);
        assert_eq!(without_mweb_unless_asked(&Format::BITCOIN, MSG_BLOCK | MSG_WITNESS_FLAG, raw.clone()), raw);
        assert_eq!(without_mweb_unless_asked(&ltc, MSG_BLOCK, plain.clone()), plain, "a block without MWEB data stays");
        assert_eq!(without_mweb_unless_asked(&ltc, MSG_BLOCK, vec![1, 2, 3]), vec![1, 2, 3], "unreadable stays");
    }

    #[test]
    fn locator_parses_and_refuses_too_long() {
        let mut p = 70015u32.to_le_bytes().to_vec();
        p.push(2);
        p.extend([1u8; 32]);
        p.extend([2u8; 32]);
        p.extend([0u8; 32]);
        let (loc, stop) = parse_locator(&p).unwrap();
        assert_eq!(loc, vec![Hash256([1; 32]), Hash256([2; 32])]);
        assert_eq!(stop, Hash256::ZERO);
        let mut long = 70015u32.to_le_bytes().to_vec();
        long.push(102);
        assert!(parse_locator(&long).is_none());
    }


    #[test]
    fn a_merge_mined_header_goes_out_with_its_auxpow() {
        use arcade_chain::params::{LITECOIN_TEST, PEPECOIN_TEST};
        let hex = include_str!("../../../admin/src/testdata/peptest-1570000.hex").trim();
        let raw: Vec<u8> = (0..hex.len() / 2).map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap()).collect();
        let fmt = &PEPECOIN_TEST.format;
        let b = arcade_chain::Block::parse_with(&raw, fmt).unwrap();
        let aux = auxpow_bytes(fmt, &b.header, || Some(raw.clone())).unwrap();
        assert_eq!(aux, b.auxpow.as_ref().unwrap().raw);
        assert_eq!(raw[80..80 + aux.len()], aux[..]);
        // what a peer reads from it: one header, its AuxPoW whole
        let mut p = vec![1u8];
        p.extend(b.header.encode());
        p.extend(&aux);
        p.push(0);
        let got = arcade_chain::p2p::parse_headers(&p, fmt).unwrap();
        assert_eq!((got.len(), got[0].header, got[0].auxpow.as_ref().map(|a| a.raw.clone())), (1, b.header, Some(aux)));
        // the block is not on disk: not told; a chain without AuxPoW never reads the block
        assert!(auxpow_bytes(fmt, &b.header, || None).is_none());
        assert_eq!(auxpow_bytes(&LITECOIN_TEST.format, &b.header, || panic!("read")), Some(Vec::new()));
    }

    #[test]
    fn a_peer_shakes_hands_gets_headers_and_the_listener_ends_with_the_chain() {
        use crate::config::ChainConf;
        use crate::module::Progress;
        use crate::ram::Pool;
        use crate::slot::InitSlot;
        let d = std::env::temp_dir().join(format!("chaind-listen-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = &arcade_chain::params::LITECOIN_TEST;
        let progress = Arc::new(Progress::default());
        let chain = Chain::open("t", p, &d, &ChainConf::default(), Arc::new(Pool::new(16 << 20)), Arc::new(InitSlot::new()), progress.clone()).unwrap();
        let port = 40000 + (std::process::id() % 20000) as u16;
        let hs = start(chain.clone(), &format!("127.0.0.1:{port}"), Vec::new()).unwrap();
        let mut peer = arcade_chain::p2p::Peer::connect_with(p, &format!("127.0.0.1:{port}"), Duration::from_secs(5), false).unwrap();
        assert_eq!(peer.version.services & NODE_NETWORK, NODE_NETWORK);
        // the listener speaks with this node's nonce: a connection to it from the same process is "this node itself"
        assert!(peer.version.is_self());
        // from genesis on: nothing above it on disk, an empty headers answer (not a hang)
        peer.send_getheaders(&[p.genesis_hash()]).unwrap();
        assert!(peer.recv_headers().unwrap().is_empty());
        // a block that is not ours: notfound, the connection stays
        let mut gd = vec![1u8];
        gd.extend(MSG_BLOCK.to_le_bytes());
        gd.extend([7u8; 32]);
        peer.send("getdata", &gd).unwrap();
        peer.send_getheaders(&[p.genesis_hash()]).unwrap();
        assert!(peer.recv_headers().unwrap().is_empty());
        // the chain stops: the listener and the announcer end, the connection is closed
        progress.stop.store(true, Ordering::SeqCst);
        let t0 = std::time::Instant::now();
        for h in hs {
            h.join().unwrap();
        }
        assert!(t0.elapsed() < Duration::from_secs(3));
        assert!(peer.recv_headers().is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
    #[test]
    fn inv_items_parse_and_stay_bounded() {
        let mut p = vec![2u8];
        p.extend(MSG_TX.to_le_bytes());
        p.extend([3u8; 32]);
        p.extend(MSG_BLOCK.to_le_bytes());
        p.extend([4u8; 32]);
        assert_eq!(parse_inv(&p), vec![(MSG_TX, Hash256([3; 32])), (MSG_BLOCK, Hash256([4; 32]))]);
        // claims 3, carries 1 and a half: the whole one only
        let mut short = vec![3u8];
        short.extend(MSG_TX.to_le_bytes());
        short.extend([5u8; 32]);
        short.extend([0u8; 10]);
        assert_eq!(parse_inv(&short), vec![(MSG_TX, Hash256([5; 32]))]);
        assert!(parse_inv(&[]).is_empty());
    }

    #[test]
    fn version_says_relay_only_with_a_relay() {
        use crate::config::ChainConf;
        use crate::module::Progress;
        use crate::ram::Pool;
        use crate::slot::InitSlot;
        let d = std::env::temp_dir().join(format!("chaind-listen-v-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = &arcade_chain::params::LITECOIN_TEST;
        let chain = Chain::open("t", p, &d, &ChainConf::default(), Arc::new(Pool::new(16 << 20)), Arc::new(InitSlot::new()), Arc::new(Progress::default())).unwrap();
        let a: SocketAddr = "192.0.2.1:19335".parse().unwrap();
        assert_eq!(*version(&chain, a, false).last().unwrap(), 0);
        assert_eq!(*version(&chain, a, true).last().unwrap(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn mapped_v4_counts_as_v4() {
        let a: IpAddr = "::ffff:192.0.2.1".parse().unwrap();
        assert_eq!(canonical(a), "192.0.2.1".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn ipv6_counts_per_64() {
        let a: IpAddr = "2001:db8:1:2::1".parse().unwrap();
        let b: IpAddr = "2001:db8:1:2:ffff::9".parse().unwrap();
        let c: IpAddr = "2001:db8:1:3::1".parse().unwrap();
        assert!(same_group(a, b));
        assert!(!same_group(a, c));
        let v4: IpAddr = "192.0.2.1".parse().unwrap();
        assert!(same_group(v4, v4));
        assert!(!same_group(v4, "192.0.2.2".parse().unwrap()));
    }
}
