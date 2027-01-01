//! A Core-compatible JSON-RPC subset over HTTP on localhost, one endpoint per chain, with Core's cookie
//! authentication (`__cookie__:<random>` in the chain's cookie file). What every chain answers the same way (blocks,
//! headers, where the chain stands) is here; a module answers its own methods (its index) first.
//!
//! The share port (`rpc_share` in the chain's conf) is 127.0.0.1 only, without cookie, and answers only reads and the
//! passing on of transactions somebody already signed (sendrawtransaction): the
//! calls in `SHARED` and those the module lists as shared. It is checked here, in the node, so a service that passes
//! the share port on cannot reach anything else even by mistake.

use crate::log::log;
use crate::module::{ChainRpc, RpcError, Stage};
use crate::ram::Pool;
use crate::slot::InitSlot;
use crate::sync::Chain;
use arcade_chain::params::MEDIAN_TIME_SPAN;
use arcade_chain::{Block, Hash256};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

/// What the share port answers of the core's methods: reads of the chain only.
pub const SHARED: &[&str] = &[
    "getblockchaininfo", "getblockcount", "getbestblockhash", "getblockhash", "getblockheader", "getblock", "getnetworkinfo", "getchainstage",
    "sendrawtransaction", "getrawmempool", "getmempoolinfo", "getmempoolentry", "getconnectioncount",
    // user 2026-12-21: "Mach gettxout und getdifficulty in chaind verfuegbar" (both read only)
    "gettxout", "getdifficulty",
];

/// Security fix 2026-12-21 (B-06): methods that change what the node keeps for somebody (the swap watch set). On the
/// share port only the admin service may call them: chaind looks up which uid opened the connection (/proc/net/tcp). It
/// looks only when somebody calls one of them, once per connection: reading the long table costs more than most answers
/// (2026-12-26).
/// The client still waits for its answer then; the entry of a socket already closed belongs to uid 0, so it is refused.
pub const ADMIN_ONLY: &[&str] = &["watchaddress", "unwatchaddress"];
/// uid of monos-admin (the service that registers swap addresses)
const ADMIN_UID: u32 = 1001;
/// B-06: limits of a request before anything is answered: one line, the number of header lines, the body,
/// connections at once per endpoint
const MAX_LINE: u64 = 16 * 1024;
const MAX_HEADERS: usize = 64;
const MAX_BODY: usize = 8 << 20;
const MAX_CONNS: usize = 64;

/// Which uid opened the local TCP connection `peer` -> `local` (both 127.0.0.1): the client's socket in /proc/net/tcp
fn local_peer_uid(peer: std::net::SocketAddr, local: std::net::SocketAddr) -> Option<u32> {
    fn hex(a: std::net::SocketAddr) -> Option<String> {
        match a.ip() {
            std::net::IpAddr::V4(ip) => Some(format!("{:08X}:{:04X}", u32::from_le_bytes(ip.octets()), a.port())),
            _ => None,
        }
    }
    let (p, l) = (hex(peer)?, hex(local)?);
    let t = std::fs::read_to_string("/proc/net/tcp").ok()?;
    uid_in(&t, &p, &l)
}

/// The uid column of the line whose local address is `p` and remote address is `l`
fn uid_in(table: &str, p: &str, l: &str) -> Option<u32> {
    table.lines().skip(1).find_map(|line| {
        let f: Vec<&str> = line.split_whitespace().collect();
        (f.len() > 7 && f[1] == p && f[2] == l).then(|| f[7].parse().ok()).flatten()
    })
}

/// One line of at most MAX_LINE bytes (None: the line is too long)
fn read_line_limited(r: &mut impl BufRead, line: &mut String) -> std::io::Result<Option<usize>> {
    let n = r.by_ref().take(MAX_LINE).read_line(line)?;
    Ok(if n as u64 == MAX_LINE && !line.ends_with('\n') { None } else { Some(n) })
}

pub struct RpcCtx {
    pub chain: Arc<Chain>,
    pub module: Option<Arc<dyn ChainRpc>>,
    pub slot: Arc<InitSlot>,
    pub pool: Arc<Pool>,
    pub mempool: Arc<std::sync::Mutex<crate::mempool::Mempool>>,
    /// None: the module gives no coins, the chain takes no transactions; else the chain's connections (net.rs)
    pub relay: Option<Arc<crate::net::Net>>,
    /// the module's confirmed coins (its coin index), for gettxout; None: the module gives none
    pub coins: Option<Arc<dyn crate::mempool::CoinSource>>,
    /// the module's transaction index, for gettxout's "version"; None: none (then the coin's block is read)
    pub txindex: Option<Arc<crate::txindex::TxIndex>>,
}

type R = Result<Value, RpcError>;

fn err<T>(code: i64, m: impl Into<String>) -> Result<T, RpcError> {
    Err((code, m.into()))
}

pub fn b64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            o.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    o
}

/// A new cookie (`__cookie__:<64 hex>`), written to `path` readable by this user only. Returns the cookie.
pub fn write_cookie(path: &Path) -> Result<String, String> {
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("/dev/urandom: {e}"))?;
    let cookie = format!("__cookie__:{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>());
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, &cookie).map_err(|e| format!("{}: {e}", tmp.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(cookie)
}

/// Wait until somebody connects, at most `ms`: then the loop looks again whether the chain stops. (Before 2026-12-26 it
/// slept 100 ms between two looks, and every call of the site waited for that.)
fn wait_for_client(l: &TcpListener, ms: i32) {
    use std::os::fd::AsRawFd;
    let mut p = libc::pollfd { fd: l.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    // SAFETY: one pollfd on the stack, for a listener that outlives the call
    if unsafe { libc::poll(&mut p, 1, ms) } < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Start an endpoint: bound now (so a busy port is an error the caller sees), served by a thread that ends when the
/// chain stops. `cookie`: Some = the cookie port, None = the share port (127.0.0.1 only).
pub fn start(ctx: Arc<RpcCtx>, bind: &str, cookie: Option<String>) -> Result<JoinHandle<()>, String> {
    if cookie.is_none() && !bind.starts_with("127.0.0.1:") {
        return Err(format!("share port {bind}: only on 127.0.0.1"));
    }
    let l = TcpListener::bind(bind).map_err(|e| format!("rpc {bind}: {e}"))?;
    l.set_nonblocking(true).map_err(|e| e.to_string())?;
    let auth = cookie.map(|c| format!("Basic {}", b64(c.as_bytes())));
    let name = ctx.chain.name.clone();
    let open = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    log(&name, &format!("rpc on {bind}{}", if auth.is_none() { " (share port: chain reads only)" } else { "" }));
    std::thread::Builder::new()
        .name(format!("{name}-rpc"))
        .spawn(move || {
            while !ctx.chain.progress.stop.load(std::sync::atomic::Ordering::Relaxed) {
                match l.accept() {
                    Ok((s, peer)) => {
                        use std::sync::atomic::Ordering::SeqCst;
                        // B-06: at most MAX_CONNS connections at once; more are closed right away
                        if open.fetch_add(1, SeqCst) >= MAX_CONNS {
                            open.fetch_sub(1, SeqCst);
                            drop(s);
                            continue;
                        }
                        let (ctx, auth, mine) = (ctx.clone(), auth.clone(), open.clone());
                        let spawned = std::thread::Builder::new().name(format!("{name}-rpc-c")).spawn(move || {
                            let _ = s.set_nonblocking(false);
                            let _ = s.set_nodelay(true);
                            let _ = s.set_read_timeout(Some(Duration::from_secs(60)));
                            let (at, known) = (s.local_addr().ok(), std::cell::OnceCell::new());
                            let admin = || *known.get_or_init(|| auth.is_some() || at.and_then(|l| local_peer_uid(peer, l)) == Some(ADMIN_UID));
                            let _ = handle(&ctx, s, auth.as_deref(), &admin);
                            mine.fetch_sub(1, SeqCst);
                        });
                        if spawned.is_err() {
                            open.fetch_sub(1, SeqCst);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => wait_for_client(&l, 200),
                    Err(e) => {
                        log(&name, &format!("rpc accept: {e}"));
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }
            }
        })
        .map_err(|e| e.to_string())
}

/// `admin`: is this the cookie port, or the share port opened by the admin service (may call ADMIN_ONLY)?
fn handle(ctx: &RpcCtx, s: TcpStream, auth: Option<&str>, admin: &dyn Fn() -> bool) -> std::io::Result<()> {
    let share = auth.is_none();
    let mut r = BufReader::new(s.try_clone()?);
    let mut w = s;
    loop {
        let mut line = String::new();
        match read_line_limited(&mut r, &mut line)? {
            Some(0) => return Ok(()),
            Some(_) => {}
            None => return Ok(()),
        }
        let (mut len, mut ok) = (0usize, share);
        let mut close = line.contains("HTTP/1.0");
        let mut headers = 0usize;
        loop {
            let mut h = String::new();
            headers += 1;
            if headers > MAX_HEADERS {
                return Ok(());
            }
            match read_line_limited(&mut r, &mut h)? {
                Some(0) | None => return Ok(()),
                Some(_) => {}
            }
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            let (k, v) = h.split_once(':').unwrap_or((h, ""));
            match k.to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse().unwrap_or(0),
                "authorization" => ok = share || Some(v.trim()) == auth,
                "connection" => close = v.trim().eq_ignore_ascii_case("close"),
                _ => {}
            }
        }
        // B-06: no cookie, or a body over the limit: answered (and closed) before the body is read
        if !ok || len > MAX_BODY {
            let code = if ok { 400 } else { 401 };
            let reason = if ok { "Bad Request" } else { "Unauthorized" };
            w.write_all(format!("HTTP/1.1 {code} {reason}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes())?;
            return Ok(());
        }
        let mut body = vec![0u8; len];
        r.read_exact(&mut body)?;
        let (code, out) = {
            match serde_json::from_slice::<Value>(&body) {
                Ok(Value::Array(calls)) => (200, Value::Array(calls.iter().take(1000).map(|c| one(ctx, c, share, admin)).collect()).to_string()),
                Ok(c) => {
                    let v = one(ctx, &c, share, admin);
                    (if v["error"].is_null() { 200 } else { 500 }, v.to_string())
                }
                Err(_) => (400, json!({"result": null, "error": {"code": -32700, "message": "Parse error"}, "id": null}).to_string()),
            }
        };
        let reason = match code {
            200 => "OK",
            401 => "Unauthorized",
            400 => "Bad Request",
            _ => "Internal Server Error",
        };
        // head and answer in one write: many small ones wait for each other on an open connection
        let mut msg = format!("HTTP/1.1 {code} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n{}\r\n", out.len(), if close { "Connection: close\r\n" } else { "" });
        msg.push_str(&out);
        w.write_all(msg.as_bytes())?;
        if close {
            return Ok(());
        }
    }
}

fn one(ctx: &RpcCtx, c: &Value, share: bool, admin: &dyn Fn() -> bool) -> Value {
    let id = c["id"].clone();
    let p = c["params"].as_array().cloned().unwrap_or_default();
    let m = c["method"].as_str().unwrap_or("");
    if share && ADMIN_ONLY.contains(&m) && !admin() {
        return json!({"result": null, "error": {"code": -32601, "message": format!("on the share port only the admin service may call {m}")}, "id": id});
    }
    match call(ctx, m, &p, share) {
        Ok(v) => json!({"result": v, "error": null, "id": id}),
        Err((code, message)) => json!({"result": null, "error": {"code": code, "message": message}, "id": id}),
    }
}

/// One call: the module first (its own methods), then the core's; on the share port only what is shared.
pub fn call(ctx: &RpcCtx, m: &str, p: &[Value], share: bool) -> R {
    if share {
        let module_shared = ctx.module.as_ref().map(|r| r.shared()).unwrap_or(&[]);
        if !SHARED.contains(&m) && !module_shared.contains(&m) {
            return err(-32601, format!("a shared node does not answer {m}"));
        }
    }
    if let Some(r) = ctx.module.as_ref().and_then(|r| r.call(m, p)) {
        return r;
    }
    core_call(ctx, m, p)
}

/// Core's "chain" name from the chain key: what Core-speaking clients expect.
fn core_chain(key: &str) -> &'static str {
    if key.ends_with("regtest") {
        "regtest"
    } else if key.contains("test") {
        "test"
    } else {
        "main"
    }
}

/// Core's difficulty: how much harder than the easiest target of Bitcoin's form (0x1d00ffff) the bits are.
pub fn difficulty(bits: u32) -> f64 {
    let (mut shift, mut d) = ((bits >> 24) & 0xff, 0x0000_ffff as f64 / (bits & 0x00ff_ffff).max(1) as f64);
    while shift < 29 {
        d *= 256.0;
        shift += 1;
    }
    while shift > 29 {
        d /= 256.0;
        shift -= 1;
    }
    d
}

fn hash_param(v: Option<&Value>) -> Result<Hash256, RpcError> {
    v.and_then(|v| v.as_str()).and_then(|s| Hash256::from_hex(s).ok()).ok_or((-8, "parameter 1 must be a block hash (64 hex digits)".to_string()))
}

/// verbose / verbosity as Core takes it: a bool or a number
fn verbosity(v: Option<&Value>, default: u64) -> u64 {
    match v {
        Some(Value::Bool(b)) => *b as u64,
        Some(Value::Number(n)) => n.as_u64().unwrap_or(default),
        _ => default,
    }
}

fn median_time(c: &Chain, h: u32) -> u32 {
    let mut t: Vec<u32> = (0..MEDIAN_TIME_SPAN as u32).take_while(|i| *i <= h).filter_map(|i| c.store.header(h - i).map(|x| x.1.time)).collect();
    t.sort_unstable();
    t.get(t.len() / 2).copied().unwrap_or(0)
}

fn header_json(c: &Chain, h: u32) -> R {
    let (id, hd) = c.store.header(h).ok_or((-5, "Block not found".to_string()))?;
    let (htip, stored) = (c.htip(), c.stored());
    let mut j = json!({
        "hash": id.to_hex(), "confirmations": if h <= stored { (stored - h + 1) as i64 } else { 0 }, "height": h,
        "version": hd.version, "versionHex": format!("{:08x}", hd.version), "merkleroot": hd.merkle_root.to_hex(), "time": hd.time,
        "mediantime": median_time(c, h), "nonce": hd.nonce, "bits": format!("{:08x}", hd.bits), "difficulty": difficulty(hd.bits),
    });
    if h > 0 {
        j["previousblockhash"] = json!(hd.prev.to_hex());
    }
    if h < htip {
        if let Some(n) = c.store.id_at(h + 1) {
            j["nextblockhash"] = json!(n.to_hex());
        }
    }
    Ok(j)
}

/// The height of a block id on the best chain, at most `top`.
fn height_on_chain(c: &Chain, id: &Hash256, top: u32) -> Result<u32, RpcError> {
    match c.store.height_of(id) {
        Some(h) if h <= top => Ok(h),
        _ => err(-5, "Block not found"),
    }
}

/// An output script as Core shows it (hex, type, the address)
fn spk_json(p: &arcade_chain::params::ChainParams, script: &[u8]) -> Value {
    let mut spk = json!({"asm": crate::script_asm::asm(script, false), "hex": script.iter().map(|x| format!("{x:02x}")).collect::<String>()});
    if let Some((kind, a)) = crate::addr::address_of(p, script) {
        spk["type"] = json!(kind);
        spk["address"] = json!(a);
        spk["addresses"] = json!([a]);
        spk["reqSigs"] = json!(1);
    } else if let Some(key) = p2pk_key(script) {
        // as Kotia Core (Bitcoin Core 0.13 family): a pay-to-pubkey script shows as "pubkey" with the P2PKH address of
        // its key (only shown here: the indexes keep address_of, which gives P2PK no address)
        let a = crate::addr::base58check_encode(p.p2pkh_version, &arcade_chain::hash::hash160(key));
        spk["type"] = json!("pubkey");
        spk["address"] = json!(a);
        spk["addresses"] = json!([a]);
        spk["reqSigs"] = json!(1);
    } else if script.first() == Some(&0x6a) {
        spk["type"] = json!("nulldata");
    } else {
        spk["type"] = json!("nonstandard");
    }
    spk
}

/// The key of a pay-to-pubkey script (<33 or 65 byte key> OP_CHECKSIG)
fn p2pk_key(s: &[u8]) -> Option<&[u8]> {
    match s {
        [33, k @ .., 0xac] if k.len() == 33 && (k[0] == 2 || k[0] == 3) => Some(k),
        [65, k @ .., 0xac] if k.len() == 65 && k[0] == 4 => Some(k),
        _ => None,
    }
}

/// Core's gettxout: an unspent output, from the module's coin index and (include_mempool, default true) the mempool.
/// null when it is spent (with the mempool: also when a mempool transaction spends it) or unknown. Confirmations and
/// bestblock count from the block the coin index is at.
fn gettxout(ctx: &RpcCtx, p: &[Value]) -> R {
    let coins = ctx.coins.as_ref().ok_or((-1, "this chain has no coin index".to_string()))?;
    let txid = hash_param(p.first())?;
    let n = p.get(1).and_then(|v| v.as_u64()).filter(|n| *n <= u32::MAX as u64).ok_or((-8, "parameter 2 must be the output number".to_string()))? as u32;
    let mempool = p.get(2).map_or(true, |v| v.as_bool().unwrap_or(true));
    let k = crate::mempool::outkey(&txid, n);
    let (coin, at, pool_version) = {
        let mp = ctx.mempool.lock().unwrap();
        if mempool && mp.spends(&k).is_some() {
            return Ok(Value::Null);
        }
        let at = coins.height();
        match coins.coin(&txid, n) {
            Some(c) => (c, at, None),
            None => match mempool.then(|| mp.coin(&k)).flatten() {
                Some(c) => (c, at, mp.txs.get(&txid).map(|t| t.tx.version)),
                None => return Ok(Value::Null),
            },
        }
    };
    // "version": the transaction's (as Kotia Core / Core 0.13): from the mempool, else where the txindex says, else from
    // the coin's block
    let version = pool_version.or_else(|| tx_version(ctx, &txid, coin.height));
    let confirmations = if coin.height == u32::MAX { 0 } else { at.saturating_sub(coin.height) + 1 };
    let mut o = json!({"bestblock": ctx.chain.store.id_at(at).map(|h| h.to_hex()), "confirmations": confirmations,
        "value": coin.value as f64 / 1e8, "scriptPubKey": spk_json(ctx.chain.params, &coin.script), "version": version, "coinbase": coin.coinbase});
    // a chain with staking (Kotia): the index marks coinbase and coinstake outputs alike (both mature); as Kotia Core,
    // two fields: a coinbase is the block's first transaction, a coinstake its second
    if ctx.chain.params.value_rules.is_some_and(|v| v.stake_reward.is_some()) {
        let stake = coin.coinbase && coin.height != u32::MAX && !first_tx_is(ctx, coin.height, &txid);
        o["coinbase"] = json!(coin.coinbase && !stake);
        o["coinstake"] = json!(stake);
    }
    Ok(o)
}

/// The version of a confirmed transaction: where the txindex says, else from its block (`height`)
fn tx_version(ctx: &RpcCtx, txid: &Hash256, height: u32) -> Option<i32> {
    let c = &ctx.chain;
    if let Some(tx) = &ctx.txindex {
        let read = |h: u32, off: u32| if h > c.stored() { None } else { c.store.block_from(h, off) };
        if let Ok(Some((_, _, t))) = tx.find(txid, &read, &c.params.format) {
            return Some(t.version);
        }
    }
    if height == u32::MAX || height > c.stored() {
        return None;
    }
    let b = Block::parse_with(&c.store.block(height)?, &c.params.format).ok()?;
    b.txs.into_iter().find(|t| t.txid == *txid).map(|t| t.version)
}

/// Whether `txid` is the first transaction (the coinbase) of the block at `height`
fn first_tx_is(ctx: &RpcCtx, height: u32, txid: &Hash256) -> bool {
    ctx.chain.store.block(height).and_then(|raw| Block::parse_with(&raw, &ctx.chain.params.format).ok()).and_then(|b| b.txs.first().map(|t| t.txid == *txid)).unwrap_or(true)
}

/// A transaction as Core's decoderawtransaction shows it (the fields the box's services read; as chaind-old's tx_json).
pub fn tx_json(p: &arcade_chain::params::ChainParams, t: &arcade_chain::Tx) -> Value {
    let h = |b: &[u8]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let vin: Vec<Value> = t
        .inputs
        .iter()
        .map(|i| {
            if t.is_coinbase() {
                json!({"coinbase": h(&i.script_sig), "sequence": i.sequence})
            } else {
                json!({"txid": i.prevout.txid.to_hex(), "vout": i.prevout.vout, "scriptSig": {"asm": crate::script_asm::asm(&i.script_sig, true), "hex": h(&i.script_sig)}, "sequence": i.sequence})
            }
        })
        .collect();
    let vout: Vec<Value> = t
        .outputs
        .iter()
        .enumerate()
        .map(|(n, o)| json!({"value": o.value as f64 / 1e8, "n": n, "scriptPubKey": spk_json(p, &o.script_pubkey)}))
        .collect();
    let mut j = json!({"txid": t.txid.to_hex(), "hash": t.txid.to_hex(), "version": t.version, "size": t.raw.len(),
        "locktime": t.lock_time, "vin": vin, "vout": vout, "hex": h(&t.raw)});
    if let Some(time) = t.time {
        j["time"] = json!(time);
    }
    j
}

fn core_call(ctx: &RpcCtx, m: &str, p: &[Value]) -> R {
    let c = &ctx.chain;
    let (htip, stored) = (c.htip(), c.stored());
    match m {
        "getblockcount" => Ok(json!(stored)),
        "getbestblockhash" => Ok(json!(c.store.id_at(stored).map(|h| h.to_hex()))),
        "getblockhash" => {
            let h = p.first().and_then(|v| v.as_u64()).ok_or((-8, "parameter 1 must be a height".to_string()))?;
            if h > stored as u64 {
                return err(-8, "Block height out of range");
            }
            Ok(json!(c.store.id_at(h as u32).map(|x| x.to_hex())))
        }
        "getblockheader" => {
            let id = hash_param(p.first())?;
            let h = height_on_chain(c, &id, htip)?;
            if verbosity(p.get(1), 1) == 0 {
                let hd = c.store.header(h).ok_or((-5, "Block not found".to_string()))?.1;
                return Ok(json!(hd.encode().iter().map(|x| format!("{x:02x}")).collect::<String>()));
            }
            header_json(c, h)
        }
        "getblock" => {
            let id = hash_param(p.first())?;
            let h = height_on_chain(c, &id, htip)?;
            if h > stored {
                return err(-1, "Block not available (not on disk yet)");
            }
            let raw = c.store.block(h).ok_or((-1, "Block not available".to_string()))?;
            match verbosity(p.get(1), 1) {
                0 => Ok(json!(raw.iter().map(|x| format!("{x:02x}")).collect::<String>())),
                _ => {
                    let b = Block::parse_with(&raw, &c.params.format).map_err(|e| (-22, e.to_string()))?;
                    let mut j = header_json(c, h)?;
                    j["size"] = json!(raw.len());
                    j["nTx"] = json!(b.txs.len());
                    j["tx"] = json!(b.txs.iter().map(|t| t.txid.to_hex()).collect::<Vec<_>>());
                    Ok(j)
                }
            }
        }
        "getblockchaininfo" => {
            // headers: as far as the network is while ours are still coming, so that blocks / headers is the progress
            let net = c.network_height();
            let headers = net.unwrap_or(htip).max(htip);
            let (best, hd) = c.store.header(stored).ok_or((-1, "no tip".to_string()))?;
            Ok(json!({
                "chain": core_chain(c.params.key), "blocks": stored, "headers": headers, "bestblockhash": best.to_hex(),
                "difficulty": difficulty(hd.bits), "time": hd.time, "mediantime": median_time(c, stored),
                "verificationprogress": if headers > 0 { stored as f64 / headers as f64 } else { 0.0 },
                "initialblockdownload": c.stage() == Stage::Init, "pruned": false, "warnings": "",
                "chaind": stage_json(ctx),
            }))
        }
        "getchainstage" => Ok(stage_json(ctx)),
        "getdifficulty" => Ok(json!(difficulty(c.store.header(stored).ok_or((-1, "no tip".to_string()))?.1.bits))),
        "gettxout" => gettxout(ctx, p),
        "sendrawtransaction" => {
            let relay = ctx.relay.as_ref().ok_or((-1, "this chain takes no transactions".to_string()))?;
            let hex = p.first().and_then(|v| v.as_str()).ok_or((-8, "parameter 1 must be the transaction in hex".to_string()))?;
            let raw = unhex(hex).ok_or((-22, "TX decode failed".to_string()))?;
            relay.submit(&raw).map(|id| json!(id.to_hex())).map_err(|e| (-26, e))
        }
        "decoderawtransaction" => {
            let hex = p.first().and_then(|v| v.as_str()).ok_or((-8, "parameter 1 must be the transaction in hex".to_string()))?;
            let raw = unhex(hex).ok_or((-22, "TX decode failed".to_string()))?;
            let t = arcade_chain::Tx::parse_with(&raw, &c.params.format).map_err(|_| (-22, "TX decode failed".to_string()))?;
            Ok(tx_json(c.params, &t))
        }
        "getrawmempool" => {
            let mp = ctx.mempool.lock().unwrap();
            if verbosity(p.first(), 0) == 0 {
                return Ok(json!(mp.order.iter().map(|t| t.to_hex()).collect::<Vec<_>>()));
            }
            Ok(serde_json::Value::Object(mp.order.iter().map(|t| (t.to_hex(), entry_json(&mp.txs[t]))).collect()))
        }
        "getmempoolinfo" => {
            let mp = ctx.mempool.lock().unwrap();
            Ok(json!({"loaded": mp.loaded(), "size": mp.txs.len(), "bytes": mp.bytes, "usage": mp.usage, "maxmempool": mp.max_usage,
                "minrelaytxfee": mp.min_fee_per_kb as f64 / 1e8, "mempoolminfee": mp.min_fee_now() as f64 / 1e8,
                "relay_peers": ctx.relay.as_ref().map_or(0, |r| r.conns().iter().filter(|c| c.relay_txs).count())}))
        }
        "getmempoolentry" => {
            let id = hash_param(p.first())?;
            let mp = ctx.mempool.lock().unwrap();
            mp.txs.get(&id).map(entry_json).ok_or((-5, "Transaction not in mempool".to_string()))
        }
        "getconnectioncount" => Ok(json!(c.net.conns().len())),
        // as Core: one entry per connection (not on the share port: peer addresses)
        "getpeerinfo" => Ok(json!(c
            .net
            .conns()
            .iter()
            .map(|p| json!({
                "id": p.id, "addr": p.addr.to_string(), "inbound": p.kind == crate::net::Kind::Inbound, "connection_type": p.kind.name(),
                "services": format!("{:016x}", p.version.services), "relaytxes": p.relay_txs, "version": p.version.version,
                "subver": p.version.user_agent, "startingheight": p.version.start_height,
                "conntime_s": p.since.elapsed().as_secs(), "bytessent": p.bytes_out.load(std::sync::atomic::Ordering::Relaxed),
                "bytesrecv": p.bytes_in.load(std::sync::atomic::Ordering::Relaxed),
                "pingtime_ms": match p.ping_ms.load(std::sync::atomic::Ordering::Relaxed) { u64::MAX => serde_json::Value::Null, ms => json!(ms) },
            }))
            .collect::<Vec<_>>())),
        "getnetworkinfo" => Ok(json!({
            "version": version_number(env!("CARGO_PKG_VERSION")), "subversion": c.params.user_agent(), "protocolversion": c.params.protocol_version,
            "localservices": "0000000000000000", "networkactive": true, "relayfee": 0.001, "warnings": "",
        })),
        "uptime" => Ok(json!(crate::log::uptime() as u64)),
        _ => err(-32601, "Method not found"),
    }
}

/// The version as one number, as Core writes it: 1.2.1 is 1020100
fn version_number(v: &str) -> u64 {
    v.split('.').filter_map(|x| x.parse::<u64>().ok()).zip([1_000_000, 10_000, 100]).map(|(x, m)| x * m).sum()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn entry_json(t: &crate::mempool::MemTx) -> Value {
    json!({"size": t.tx.raw.len(), "vsize": t.vsize, "fee": t.fee as f64 / 1e8, "fees": {"base": t.fee as f64 / 1e8}, "time": t.time})
}

/// Where the chain stands, chaind's own view: stage, headers, blocks on disk, index, network, slot, memory.
fn stage_json(ctx: &RpcCtx) -> Value {
    let c = &ctx.chain;
    let p = c.book().stats();
    let indexes: serde_json::Map<String, Value> = c
        .progress
        .indexes
        .lock()
        .unwrap()
        .iter()
        .map(|(n, s)| (n.clone(), json!({"height": s.height, "lag": s.lag, "error": s.error})))
        .collect();
    json!({
        "indexes": indexes,
        "stage": c.stage().name(), "init_phase": c.init_phase_name(), "headers": c.htip(), "blocks_on_disk": c.stored(),
        "indexed": c.progress.indexed.load(std::sync::atomic::Ordering::SeqCst), "network_height": c.network_height(),
        // with what the index holds in memory, not written yet (never below `indexed`)
        "indexed_ram": c.progress.indexed_ram.load(std::sync::atomic::Ordering::SeqCst).max(c.progress.indexed.load(std::sync::atomic::Ordering::SeqCst)),
        "init_slot": ctx.slot.holder(), "memory_mb": ctx.pool.used_by(&c.name) >> 20, "pool_mb": ctx.pool.total() >> 20,
        "peers": {"known": p.known, "connected": p.connected, "resting": p.paused, "connects": p.connects, "drops": p.drops},
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_version_as_a_number() {
        assert_eq!((super::version_number("0.2.0"), super::version_number("1.2.1"), super::version_number("2.0.0")), (20_000, 1_020_100, 2_000_000));
    }

    /// `vsize` is what the fee counts, not the bytes on the wire (`size`): a fee per vbyte comes out right (user 2026-12-26)
    #[test]
    fn a_waiting_transaction_says_both_its_sizes() {
        let raw = [&[2u8, 0, 0, 0, 1][..], &[7; 32], &[0; 4], &[0], &[0xff; 4], &[1], &5u64.to_le_bytes(), &[1, 0x51], &[0; 4]].concat();
        let tx = arcade_chain::Tx::parse(&raw).unwrap();
        let v = entry_json(&crate::mempool::MemTx { tx, fee: 141, vsize: 40, cost: 0, weight: 160, time: 9, mweb: None, memory: 0 });
        assert_eq!((v["size"].as_u64(), v["vsize"].as_u64(), v["time"].as_u64()), (Some(raw.len() as u64), Some(40), Some(9)));
        assert_eq!(v["fees"]["base"], v["fee"]);
    }

    /// B-06: the uid of a local client socket is read from its /proc/net/tcp line
    #[test]
    fn uid_of_a_local_client_from_proc_net_tcp() {
        let t = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n\
   0: 0100007F:2382 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1014        0 1 1 0 100 0 0 10 0\n\
   1: 0100007F:D431 0100007F:2382 01 00000000:00000000 00:00000000 00000000  1001        0 2 1 0 20 4 30 10 -1\n\
   2: 0100007F:D432 0100007F:2382 01 00000000:00000000 00:00000000 00000000  1002        0 3 1 0 20 4 30 10 -1\n";
        let peer: std::net::SocketAddr = "127.0.0.1:54321".parse().unwrap();
        let local: std::net::SocketAddr = "127.0.0.1:9090".parse().unwrap();
        assert_eq!(format!("{:04X}", 54321), "D431");
        assert_eq!(format!("{:04X}", 9090), "2382");
        let hex = |a: std::net::SocketAddr| match a.ip() {
            std::net::IpAddr::V4(ip) => format!("{:08X}:{:04X}", u32::from_le_bytes(ip.octets()), a.port()),
            _ => unreachable!(),
        };
        assert_eq!(uid_in(t, &hex(peer), &hex(local)), Some(1001));
        assert_eq!(uid_in(t, "0100007F:D432", "0100007F:2382"), Some(1002));
        assert_eq!(uid_in(t, "0100007F:D433", "0100007F:2382"), None);
    }

    /// B-06: a line over MAX_LINE is refused, a normal one read
    #[test]
    fn long_lines_are_refused() {
        let mut s = String::new();
        assert_eq!(read_line_limited(&mut std::io::Cursor::new(b"GET / HTTP/1.1\r\n".to_vec()), &mut s).unwrap(), Some(16));
        let long = vec![b'a'; MAX_LINE as usize + 10];
        let mut s = String::new();
        assert_eq!(read_line_limited(&mut std::io::Cursor::new(long), &mut s).unwrap(), None);
    }

    #[test]
    fn base64_as_http_basic_wants_it() {
        assert_eq!(b64(b"__cookie__:ab"), "X19jb29raWVfXzphYg==");
        assert_eq!(b64(b"abc"), "YWJj");
    }

    #[test]
    fn pay_to_pubkey_shows_as_kotia_core_shows_it() {
        let p = &arcade_chain::params::KOTIA_MAIN;
        let mut key = vec![2u8];
        key.extend([0x42; 32]);
        let mut script = vec![33];
        script.extend(&key);
        script.push(0xac);
        assert_eq!(p2pk_key(&script), Some(&key[..]));
        let spk = spk_json(p, &script);
        assert_eq!(spk["type"], json!("pubkey"));
        let a = crate::addr::base58check_encode(p.p2pkh_version, &arcade_chain::hash::hash160(&key));
        assert_eq!(spk["addresses"], json!([a]));
        assert!(a.starts_with('K'), "{a}");
        // not a key: stays nonstandard
        script[1] = 7;
        assert_eq!(spk_json(p, &script)["type"], json!("nonstandard"));
        assert_eq!(p2pk_key(&[65, 4, 0xac]), None);
    }

    #[test]
    fn difficulty_of_the_easiest_bitcoin_target_is_one() {
        assert!((difficulty(0x1d00ffff) - 1.0).abs() < 1e-9);
        assert!(difficulty(0x1b0404cb) > 16_000.0);
    }

    #[test]
    fn chain_names_as_core_has_them() {
        assert_eq!(core_chain("ltctest"), "test");
        assert_eq!(core_chain("ltcmain"), "main");
        assert_eq!(core_chain("ltcregtest"), "regtest");
    }

    #[test]
    fn cookie_file_is_private() {
        let d = std::env::temp_dir().join(format!("chaind-cookie-{}", std::process::id()));
        let f = d.join(".cookie");
        let c = write_cookie(&f).unwrap();
        assert!(c.starts_with("__cookie__:") && c.len() == 11 + 64);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), c);
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod http_tests {
    use super::*;
    use crate::config::ChainConf;
    use crate::module::Progress;
    use arcade_chain::p2p::HeaderEntry;
    use arcade_chain::Header;

    /// A regtest chain with `n` mined headers (no network: no DNS seeds), its blocks counted as on disk up to `stored`.
    fn chain(n: u32) -> (Arc<Chain>, std::path::PathBuf) {
        let d = std::env::temp_dir().join(format!("chaind-rpc-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = &arcade_chain::params::LITECOIN_REGTEST;
        let c = Chain::open("t", p, &d, &ChainConf::default(), Arc::new(Pool::new(64 << 20)), Arc::new(InitSlot::new()), Arc::new(Progress::default())).unwrap();
        let mut parent = c.store.header(0).unwrap().1;
        let mut batch = Vec::new();
        for _ in 0..n {
            let mut h = Header { version: 0x2000_0000, prev: p.block_id(&parent), merkle_root: Hash256([1; 32]), time: parent.time + 60, bits: 0x207f_ffff, nonce: 0 };
            loop {
                let e = HeaderEntry { header: h, auxpow: None };
                let id = p.block_id(&h);
                if crate::sync::pow_ok(p, &id, &e).is_ok() {
                    batch.push((id, e));
                    break;
                }
                h.nonce += 1;
            }
            parent = h;
        }
        c.apply_headers(batch).unwrap();
        (c, d)
    }

    fn free_port() -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().to_string()
    }

    fn ask(addr: &str, cookie: Option<&str>, body: &str) -> (u16, Value) {
        let mut s = TcpStream::connect(addr).unwrap();
        let auth = cookie.map(|c| format!("Authorization: Basic {}\r\n", b64(c.as_bytes()))).unwrap_or_default();
        write!(s, "POST / HTTP/1.1\r\nHost: x\r\n{auth}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let code: u16 = resp[9..12].parse().unwrap();
        let at = resp.find("\r\n\r\n").unwrap() + 4;
        (code, serde_json::from_str(&resp[at..]).unwrap_or(Value::Null))
    }

    #[test]
    fn cookie_port_share_port_and_block_methods() {
        let (c, d) = chain(3);
        let pool = Arc::new(Pool::new(64 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(crate::mempool::Mempool::new("t", pool.clone(), crate::mempool::TEST_MIN_FEE_PER_KB)));
        let ctx = Arc::new(RpcCtx { chain: c.clone(), module: None, slot: Arc::new(InitSlot::new()), pool, mempool, relay: None, coins: None, txindex: None });
        let cookie = write_cookie(&d.join(".cookie")).unwrap();
        let (a1, a2) = (free_port(), free_port());
        let h1 = start(ctx.clone(), &a1, Some(cookie.clone())).unwrap();
        let h2 = start(ctx.clone(), &a2, None).unwrap();
        assert!(start(ctx.clone(), "0.0.0.0:1", None).is_err()); // a share port elsewhere than 127.0.0.1 is refused

        // without the cookie: 401; with it: answers
        assert_eq!(ask(&a1, None, r#"{"method":"getblockcount","params":[],"id":1}"#).0, 401);
        assert_eq!(ask(&a1, Some("__cookie__:wrong"), r#"{"method":"getblockcount","params":[],"id":1}"#).0, 401);
        let (code, v) = ask(&a1, Some(&cookie), r#"{"method":"getblockcount","params":[],"id":7}"#);
        assert_eq!((code, v["result"].clone(), v["id"].clone()), (200, json!(0), json!(7))); // no blocks on disk yet

        // headers are there: a header by hash, with its height and the next one
        let id2 = c.store.id_at(2).unwrap().to_hex();
        let (_, v) = ask(&a1, Some(&cookie), &format!(r#"{{"method":"getblockheader","params":["{id2}"],"id":1}}"#));
        assert_eq!(v["result"]["height"], json!(2));
        assert_eq!(v["result"]["nextblockhash"], json!(c.store.id_at(3).unwrap().to_hex()));
        // a block not on disk is an error, not an empty answer
        let (code, v) = ask(&a1, Some(&cookie), &format!(r#"{{"method":"getblock","params":["{id2}"],"id":1}}"#));
        assert_eq!(code, 500);
        assert!(v["error"]["message"].as_str().unwrap().contains("not on disk"));

        // getblockchaininfo: Init (nothing on disk), headers 3
        let (_, v) = ask(&a1, Some(&cookie), r#"{"method":"getblockchaininfo","params":[],"id":1}"#);
        assert_eq!(v["result"]["chain"], json!("regtest"));
        assert_eq!(v["result"]["headers"], json!(3));
        assert_eq!(v["result"]["initialblockdownload"], json!(true));
        assert_eq!(v["result"]["chaind"]["stage"], json!("init"));
        // indexed_ram: what the index holds in memory, never below what is written
        assert_eq!((v["result"]["chaind"]["indexed"].clone(), v["result"]["chaind"]["indexed_ram"].clone()), (json!(0), json!(0)));
        c.progress.indexed_ram.store(2, std::sync::atomic::Ordering::SeqCst);
        let (_, v) = ask(&a1, Some(&cookie), r#"{"method":"getblockchaininfo","params":[],"id":1}"#);
        assert_eq!((v["result"]["chaind"]["indexed"].clone(), v["result"]["chaind"]["indexed_ram"].clone()), (json!(0), json!(2)));
        c.progress.indexed.store(3, std::sync::atomic::Ordering::SeqCst);
        let (_, v) = ask(&a1, Some(&cookie), r#"{"method":"getblockchaininfo","params":[],"id":1}"#);
        assert_eq!(v["result"]["chaind"]["indexed_ram"], json!(3));
        c.progress.indexed.store(0, std::sync::atomic::Ordering::SeqCst);
        c.progress.indexed_ram.store(0, std::sync::atomic::Ordering::SeqCst);

        // the share port: no cookie needed, reads only
        let (code, v) = ask(&a2, None, r#"{"method":"getblockcount","params":[],"id":1}"#);
        assert_eq!((code, v["result"].clone()), (200, json!(0)));
        let (code, v) = ask(&a2, None, r#"{"method":"uptime","params":[],"id":1}"#);
        assert_eq!(code, 500);
        assert!(v["error"]["message"].as_str().unwrap().contains("shared node"));
        // B-06: the swap watch set is not for every local uid (this test does not run as the admin's uid)
        let (code, v) = ask(&a2, None, r#"{"method":"unwatchaddress","params":["x"],"id":1}"#);
        assert_eq!(code, 500);
        assert!(v["error"]["message"].as_str().unwrap().contains("only the admin service"));
        // B-06: a header line over the limit closes the connection without an answer
        {
            use std::io::{Read, Write};
            let mut s = std::net::TcpStream::connect(&a2).unwrap();
            let _ = s.write_all(format!("POST / HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(MAX_LINE as usize)).as_bytes());
            let mut got = Vec::new();
            let _ = s.read_to_end(&mut got);
            assert!(got.is_empty());
        }

        // a batch, and an unknown method
        let (_, v) = ask(&a1, Some(&cookie), r#"[{"method":"getblockcount","params":[],"id":1},{"method":"nope","params":[],"id":2}]"#);
        assert_eq!(v[0]["result"], json!(0));
        assert_eq!(v[1]["error"]["code"], json!(-32601));

        // the endpoints end with the chain
        c.progress.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        h1.join().unwrap();
        h2.join().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// User 2026-12-26 (load times of the site): a call costs its work, not a pause of the endpoint. Before, every new
    /// connection waited for the 100 ms sleep of the accepting loop, and an answer on an open connection 40 ms for the
    /// reader's delayed ACK (it went out in many small writes).
    #[test]
    fn answers_come_without_a_pause() {
        let (c, d) = chain(4);
        let pool = Arc::new(Pool::new(64 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(crate::mempool::Mempool::new("t", pool.clone(), crate::mempool::TEST_MIN_FEE_PER_KB)));
        let ctx = Arc::new(RpcCtx { chain: c.clone(), module: None, slot: Arc::new(InitSlot::new()), pool, mempool, relay: None, coins: None, txindex: None });
        let a = free_port();
        let h = start(ctx, &a, None).unwrap();
        let body = r#"{"method":"getblockcount","params":[],"id":1}"#;

        // the median, so that a busy machine does not fail it
        let median = |mut v: Vec<Duration>| {
            v.sort();
            v[v.len() / 2]
        };
        // new connections, one after another: around 100 ms each with the old loop
        let mut fresh = Vec::new();
        for _ in 0..21 {
            let t = std::time::Instant::now();
            assert_eq!(ask(&a, None, body).0, 200);
            fresh.push(t.elapsed());
        }

        // calls on one open connection: 44 ms each with the old writes
        let s = TcpStream::connect(&a).unwrap();
        s.set_nodelay(true).unwrap();
        let (mut r, mut w) = (BufReader::new(s.try_clone().unwrap()), s);
        let mut open = Vec::new();
        for _ in 0..21 {
            let t = std::time::Instant::now();
            w.write_all(format!("POST / HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes()).unwrap();
            let mut len = 0;
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    len = n.trim().parse().unwrap();
                }
            }
            let mut b = vec![0u8; len];
            r.read_exact(&mut b).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&b).unwrap()["result"], json!(0));
            open.push(t.elapsed());
        }
        let (fresh, open) = (median(fresh), median(open));
        assert!(fresh < Duration::from_millis(30), "a new connection took {fresh:?}");
        assert!(open < Duration::from_millis(30), "a call on an open connection took {open:?}");

        // and it still ends with the chain, also while a client keeps its connection
        c.progress.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        let t = std::time::Instant::now();
        h.join().unwrap();
        assert!(t.elapsed() < Duration::from_secs(2));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Who opened the connection is looked up for the methods that need it and for nothing else
    #[test]
    fn the_caller_is_looked_up_only_when_it_matters() {
        let (c, d) = chain(1);
        let pool = Arc::new(Pool::new(64 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(crate::mempool::Mempool::new("t", pool.clone(), crate::mempool::TEST_MIN_FEE_PER_KB)));
        let ctx = RpcCtx { chain: c, module: None, slot: Arc::new(InitSlot::new()), pool, mempool, relay: None, coins: None, txindex: None };
        let looked = std::cell::Cell::new(0);
        let (yes, no) = (|| { looked.set(looked.get() + 1); true }, || { looked.set(looked.get() + 1); false });
        let refused = |v: &Value| v["error"]["message"].as_str().is_some_and(|m| m.contains("only the admin service"));

        assert_eq!(one(&ctx, &json!({"method": "getblockcount", "id": 1}), true, &no)["result"], json!(0));
        assert!(!refused(&one(&ctx, &json!({"method": "watchaddress", "params": ["x"], "id": 1}), false, &no)), "the cookie port");
        assert_eq!(looked.get(), 0);
        for m in ADMIN_ONLY {
            assert!(refused(&one(&ctx, &json!({"method": m, "params": ["x"], "id": 1}), true, &no)), "{m}");
            assert!(!refused(&one(&ctx, &json!({"method": m, "params": ["x"], "id": 1}), true, &yes)), "{m}");
        }
        assert_eq!(looked.get(), 2 * ADMIN_ONLY.len());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn gettxout_and_getdifficulty() {
        use crate::mempool::{Coin, CoinSource};
        struct Fake;
        impl CoinSource for Fake {
            fn coin(&self, txid: &Hash256, vout: u32) -> Option<Coin> {
                // P2PKH to hash160 0x11.. at height 2
                let mut script = vec![0x76, 0xa9, 0x14];
                script.extend([0x11; 20]);
                script.extend([0x88, 0xac]);
                (txid.0 == [7; 32] && vout == 1).then(|| Coin { value: 150_000_000, height: 2, coinbase: true, pegout: false, script })
            }
            fn height(&self) -> u32 {
                3
            }
        }
        let (c, _d) = chain(3);
        let pool = Arc::new(Pool::new(64 << 20));
        let mempool = Arc::new(std::sync::Mutex::new(crate::mempool::Mempool::new("t", pool.clone(), crate::mempool::TEST_MIN_FEE_PER_KB)));
        let mut ctx = RpcCtx { chain: c.clone(), module: None, slot: Arc::new(InitSlot::new()), pool, mempool, relay: None, coins: None, txindex: None };
        let id = json!("07".repeat(32));
        assert_eq!(call(&ctx, "gettxout", &[id.clone(), json!(1)], true).unwrap_err().0, -1, "no coin index: an error, not null");
        ctx.coins = Some(Arc::new(Fake));
        let o = call(&ctx, "gettxout", &[id.clone(), json!(1)], true).unwrap();
        assert_eq!(o["confirmations"], json!(2));
        assert_eq!(o["value"], json!(1.5));
        assert_eq!(o["coinbase"], json!(true));
        assert_eq!(o["scriptPubKey"]["type"], json!("pubkeyhash"));
        assert_eq!(o["scriptPubKey"]["asm"], json!(format!("OP_DUP OP_HASH160 {} OP_EQUALVERIFY OP_CHECKSIG", "11".repeat(20))));
        assert!(o.as_object().unwrap().contains_key("version"), "version: null here, the test chain keeps no blocks");
        assert_eq!(o["bestblock"], json!(c.store.id_at(3).map(|h| h.to_hex())));
        assert_eq!(call(&ctx, "gettxout", &[id.clone(), json!(0)], true).unwrap(), Value::Null, "unknown output");
        assert_eq!(call(&ctx, "gettxout", &[json!("08".repeat(32)), json!(1), json!(false)], true).unwrap(), Value::Null);
        assert!(call(&ctx, "gettxout", &[json!("zz"), json!(1)], true).is_err());
        let d = call(&ctx, "getdifficulty", &[], true).unwrap();
        assert!(d.as_f64().unwrap() > 0.0);
        // on the share port, as everything in SHARED
        assert!(SHARED.contains(&"gettxout") && SHARED.contains(&"getdifficulty"));
    }
}
