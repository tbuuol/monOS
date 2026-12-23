//! ord index (Pepinals, Doginals and other scriptSig "wonky ord" inscriptions), built in the
//! same commit as each block, as the existing arcades' ord_rules.py / doginal_index.py
//! (docs/compat/ORD.md). Content is not copied: each inscription keeps the txids of its pieces
//! and the bytes are rebuilt from the stored chain on request.
//!
//! Tables (add-on, undo-logged with each block; C = chain number):
//!   ord.v1.insc     C|iid             -> JSON {n, h, p, ct, proto, size, pieces, txs, delegate?, parent?, re?, burned?}
//!   ord.v1.num      C|number u64      -> iid
//!   ord.v1.pending  C|txid            -> JSON {ct, left, size, pieces, origin, txs, body}
//!   ord.v1.at       C|iid             -> txid|vout u32|off u64, or b'P'|pack id|rel u64 in a pack
//!   ord.v1.loc      C|txid|vout|off|iid -> (); a pack's anchor at off u64::MAX (ordpack.rs)
//!   ord.v1.pack, ord.v1.member: packs, a coin's move recorded once (ordpack.rs)
//!   ord.v1.block    C|height          -> line sha256 | moves sha256 | genesis pieces u32
//!     line = sha256(block hash hex + "\n" + per genesis piece "<txid>i0:0:<ctype hex>\n"), as dx;
//!     chunk hash = sha256(the 100 line hex strings concatenated), chunks of 100 from ord_start
//!   ord.v1.state    C|"next"          -> next number u64
//!   ord.v1.types    by content type (ordtypes.rs; derived, not in index copies)
//! iid = genesis txid (internal byte order) | n u32 (always 0 here); shown as "<txid>i0".

use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, OutPoint, Tx};
use arcade_chaindb::undo::Logged;
use arcade_chaindb::{BlockCtx, Bulk, ChainDb, Indexer, Prevout, SparseCtx};
use arcade_store::{KeyBuf, Result, TableDef};
use arcade_store::key::{be_u32, be_u64};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use crate::ordpack::{at_packed, member_key, member_of, member_prefix, pack_key, parse_at, Pack, ANCHOR_OFF, MEMBER, PACK, PACK_MIN};

pub const INSC: &str = "ord.v1.insc";
pub const NUM: &str = "ord.v1.num";
pub const PENDING: &str = "ord.v1.pending";
pub const AT: &str = "ord.v1.at";

/// Member rows read at a time when a pack splits (crate::ordpack): about 0.5 MB a page.
const MEMBER_PAGE: usize = 4_096;
pub const LOC: &str = "ord.v1.loc";
pub const BLOCK: &str = "ord.v1.block";
pub const STATE: &str = "ord.v1.state";
/// Every inscription id -> its number (all groups, also on Shared storage).
pub const IDS: &str = "ord.v1.ids";
/// Body pieces of unfinished multi-transaction inscriptions: C|origin txid|piece u32 -> bytes
/// (kept apart from the pending record so a long inscription isn't rewritten for every piece).
pub const PENDING_BODY: &str = "ord.v1.pending_body";
/// Txids of an unfinished inscription's later pieces: C|origin|piece u32 -> txid (32). Kept
/// apart so the pending record stays small (rewriting a growing txid list for every piece of
/// a long inscription was quadratic).
pub const PENDING_TXS: &str = "ord.v1.pending_txs";
pub const TABLES: &[&str] = &[INSC, NUM, PENDING, AT, LOC, BLOCK, STATE, IDS, PENDING_BODY, PENDING_TXS, PACK, MEMBER];
/// Tables each arcade derives from the others itself (index copies leave them out).
pub const DERIVED: &[&str] = &[crate::ordtypes::TYPES, crate::ordsha::SHA, crate::maps::BY_IID];
pub const GROUPS: u64 = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dialect {
    Pepecoin,
    Dogecoin,
    /// Bitcoin-kind ord (Bitcoin's ord; Litecoin's ord-litecoin): envelopes in Taproot witnesses (ordwit.rs).
    Ord,
}

/// First block the ord index reads on a chain, or None where scriptSig ord does not apply.
pub fn ord_start(p: &ChainParams) -> Option<u32> {
    Some(match p.net {
        "main" => 186_920,
        "test" => 34_237,
        "doge" => 4_600_000,
        // DigiByte: its first inscription (#0, 45e635bc…) is in block 20,670,958, every block before it read by this
        // index (2026-11-13, the JB20B's ord index from block 0); starting there keeps the numbers and spares a rebuild
        // ~20.7 million blocks.
        "dgb" => 20_670_958,
        // DigiByte testnet (testnet26): from a recent height, before any inscription the arcades know of there; the names
        // index and names' sites ride on it (2026-12-06: on-chain test sites for the Browse tab).
        "dgbtest" => 750_000,
        // Dogecoin testnet: from a recent height (its history is mostly empty min-difficulty blocks); launches, names
        // and test sites read from here (2026-12-08). The same as its params' index_start.
        "dogetest" => 68_100_000,
        "flop" => 18_295,
        "wjk" => 1,
        // Shibacoin: its first inscription (Doginals style) is in block 11,839 (tx 92901dab…), every block before it
        // checked (2026-11-12; github.com/dpaydrc20/wonky-ord-shibacoin indexes it).
        "shic" => 11_839,
        // ord-litecoin's first inscription heights (src/chain.rs).
        "ltc" => 2_424_429,
        "ltctest" => 2_669_127,
        // Bitcoin: ord's own first inscription height (src/chain.rs `first_inscription_height`, mainnet), the block of
        // inscription #0 (6fb976ab…i0).
        "btc" => 767_430,
        // Bitcoin testnet4: ord inscribes there from genesis (src/chain.rs, first_inscription_height 0); read from a recent
        // height like the other test chains (2026-12-08), the same as its params' index_start.
        "btctest" => 160_000,
        // Bellscoin: Nintondo's ord (the Doginals kind) from its first inscription, 22,470 (the Legacy arcade's index
        // and nintondo.io's agree on it).
        "bel" => 22_470,
        // Luckycoin: the first Doginals-kind envelope on the chain (no official indexer gives a height; found by a
        // scan of the whole chain, 2026-10-22): 88,554.
        "lky" => 88_554,
        // Junkcoin ("Junkinals"): Taproot ord envelopes, as junk-inscriber (github.com/nodecattel/junk-inscriber)
        // writes them, so none before Taproot's activation at 1,155,000.
        "jkc" => 1_155_000,
        // Tests (ord-litecoin's and ord's regtests; a DigiByte-shaped chain read from its genesis).
        "ltcreg" | "btcreg" | "dgbreg" => 0,
        // A Dogecoin-shaped test chain with DRC-20 (tests/tokens_long.rs).
        "dogereg" => 0,
        _ => return None,
    })
}

/// Where ord (and ord-litecoin) stop cursing inscriptions (src/chain.rs `jubilee_height`).
pub fn jubilee(p: &ChainParams) -> u32 {
    match p.net {
        "ltc" => 2_608_704,
        "ltctest" => 3_096_576,
        "btc" => 824_544,
        "btctest" => 0,
        // Junkcoin's inscriptions began long after ord's jubilee (Taproot came to it in 2026): none is cursed.
        "jkc" => 0,
        "ltcreg" | "btcreg" => 110,
        _ => u32::MAX,
    }
}

/// The coinbase's subsidy as the Ord-kind index places sats in it. Junkcoin's schedule isn't Litecoin's: a reward table
/// by height with deterministic draws (Junkcoin Core's GetBlockSubsidy, arcade_chain::altcoins::junkcoin_subsidy), the
/// same whatever the block's transactions and fees are.
fn reward_of(p: &ChainParams, height: u32) -> u64 {
    if p.net == "jkc" {
        return arcade_chain::altcoins::junkcoin_subsidy(height);
    }
    subsidy(p, height)
}

/// A Bitcoin-kind chain's block subsidy (what a block's coinbase may claim before fees): 50 coins, halved every
/// 840,000 blocks on Litecoin, every 210,000 on Bitcoin (150 on Bitcoin's regtest, as ord's tests run it).
fn subsidy(p: &ChainParams, height: u32) -> u64 {
    let every = match p.net {
        "btc" | "btctest" => 210_000,
        "btcreg" => 150,
        _ => 840_000,
    };
    let halvings = height / every;
    if halvings >= 64 { 0 } else { (50 * 100_000_000u64) >> halvings }
}

pub fn dialect(p: &ChainParams) -> Dialect {
    match p.net {
        "main" | "test" => Dialect::Pepecoin,
        "ltc" | "ltctest" | "ltcreg" | "btc" | "btctest" | "btcreg" | "jkc" => Dialect::Ord,
        _ => Dialect::Dogecoin,
    }
}

// ---------------- envelope ----------------

/// All pushes of a script, or None if it holds any other opcode or a short push.
pub fn push_datas(s: &[u8], d: Dialect) -> Option<Vec<Vec<u8>>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let op = s[i];
        i += 1;
        let n = match op {
            0 => {
                out.push(Vec::new());
                continue;
            }
            81..=96 => {
                out.push(vec![op - 80]);
                continue;
            }
            1..=75 => op as usize,
            76 => {
                let n = *s.get(i)? as usize;
                i += 1;
                n
            }
            77 => {
                let b = s.get(i..i + 2)?;
                i += 2;
                match d {
                    Dialect::Pepecoin | Dialect::Ord => u16::from_le_bytes([b[0], b[1]]) as usize,
                    Dialect::Dogecoin => b[1] as usize * 256 + 0x4d, // the wonky-ord quirk, kept
                }
            }
            78 => {
                let b = s.get(i..i + 4)?;
                i += 4;
                match d {
                    Dialect::Pepecoin | Dialect::Ord => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize,
                    Dialect::Dogecoin => (b[3] as usize) << 24 | (b[2] as usize) << 16 | (b[1] as usize) << 8 | b[0] as usize,
                }
            }
            _ => return None,
        };
        let data = s.get(i..i.checked_add(n)?)?;
        i += n;
        out.push(data.to_vec());
    }
    Some(out)
}

pub fn push_number(b: &[u8]) -> Option<u64> {
    if b.len() > 8 {
        return None;
    }
    let mut x = [0u8; 8];
    x[..b.len()].copy_from_slice(b);
    Some(u64::from_le_bytes(x))
}

#[derive(Debug, Default, Clone)]
pub struct Read {
    /// Pieces still missing after this script (0 = complete).
    pub left: u64,
    pub body: Vec<u8>,
    /// (key, value) trailer tags, only from the script where the countdown ended.
    pub tags: Vec<(Vec<u8>, Vec<u8>)>,
}

/// Count down from `expected` reading (number, data) pairs at `i`.
fn countdown(p: &[Vec<u8>], mut i: usize, mut expected: u64, d: Dialect) -> Read {
    let mut r = Read::default();
    loop {
        if i + 1 >= p.len() || push_number(&p[i]) != Some(expected) {
            r.left = expected + 1;
            return r;
        }
        r.body.extend_from_slice(&p[i + 1]);
        i += 2;
        if expected == 0 {
            break;
        }
        expected -= 1;
    }
    r.left = 0;
    r.tags = trailer(&p[i..], d);
    r
}

fn trailer(t: &[Vec<u8>], d: Dialect) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    match d {
        Dialect::Pepecoin | Dialect::Ord => {
            let mut j = 0;
            while j + 1 < t.len() {
                if std::str::from_utf8(&t[j]).is_ok() {
                    out.push((t[j].clone(), t[j + 1].clone()));
                }
                j += 2;
            }
        }
        Dialect::Dogecoin => {
            let mut j = 0;
            while j + 1 < t.len() && t[j].len() == 1 {
                out.push((t[j].clone(), t[j + 1].clone()));
                j += 2;
            }
        }
    }
    out
}

/// A genesis script: "ord", N, content type, then the countdown. Returns (N, ctype, read).
pub fn start(s: &[u8], d: Dialect) -> Option<(u64, Vec<u8>, Read)> {
    let p = push_datas(s, d)?;
    if p.len() < 3 || p[0] != b"ord" {
        return None;
    }
    let n = push_number(&p[1])?;
    let ct = p[2].clone();
    if n == 0 {
        if d != Dialect::Pepecoin {
            return None;
        }
        return Some((0, ct, Read { left: 0, body: Vec::new(), tags: trailer(&p[3..], d) }));
    }
    if p.len() < 5 || push_number(&p[3]) != Some(n - 1) {
        return None;
    }
    Some((n, ct, countdown(&p, 3, n - 1, d)))
}

/// The content type of a genesis piece (for the dx block line).
pub fn genesis_ctype(s: &[u8], d: Dialect) -> Option<Vec<u8>> {
    let p = push_datas(s, d)?;
    if p.len() < 3 || p[0] != b"ord" {
        return None;
    }
    let n = push_number(&p[1])?;
    if n == 0 && d != Dialect::Pepecoin {
        return None;
    }
    Some(p[2].clone())
}

/// A block's ord fingerprint line and its genesis count, as `connect` writes them in `ord.v1.block`. They follow from
/// the block alone (every envelope, whatever its fate), so a journal fetched from another arcade can be checked
/// block by block against our own blocks (docs/INDEXINIT.md §3.4).
pub fn block_line_of(p: &ChainParams, block: &arcade_chain::Block) -> ([u8; 32], u32) {
    let d = dialect(p);
    let mut lines = String::new();
    for tx in block.txs.iter().filter(|t| !t.is_coinbase()) {
        if d == Dialect::Ord {
            for (n, e) in crate::ordwit::envelopes(tx).iter().enumerate() {
                let ct = e.content_type.clone().unwrap_or_default();
                lines.push_str(&format!("{}i{n}:{}:{}\n", tx.txid.to_hex(), e.input, hex::encode(ct)));
            }
        } else if let Some(ct) = tx.inputs.first().and_then(|i| genesis_ctype(&i.script_sig, d)) {
            lines.push_str(&format!("{}i0:0:{}\n", tx.txid.to_hex(), hex::encode(ct)));
        }
    }
    let line: [u8; 32] = Sha256::digest(format!("{}\n{lines}", block.header.hash().to_hex()).as_bytes()).into();
    (line, lines.lines().count() as u32)
}

/// A continuation script: its first push must be `left - 1`.
pub fn more(s: &[u8], left: u64, d: Dialect) -> Option<Read> {
    let p = push_datas(s, d)?;
    if left == 0 || p.len() < 2 || push_number(&p[0]) != Some(left - 1) {
        return None;
    }
    Some(countdown(&p, 0, left - 1, d))
}

/// proto = "p" of a JSON object body (first 32 characters).
pub fn protocol_of(body: &[u8]) -> Option<String> {
    let t = body.trim_ascii_start();
    if t.first() != Some(&b'{') || body.len() > 65_536 {
        return None;
    }
    let v: Value = serde_json::from_slice(body).ok()?;
    let p = v.get("p")?.as_str()?;
    if p.is_empty() {
        return None;
    }
    Some(p.chars().take(32).collect())
}

/// "<64 hex>i<n>" from a 36-byte tag value (32 display bytes + u32 LE).
fn id_from_tag(v: &[u8]) -> Option<String> {
    if v.len() != 36 {
        return None;
    }
    let mut t = v[..32].to_vec();
    t.reverse();
    Some(format!("{}i{}", hex::encode(t), u32::from_le_bytes(v[32..36].try_into().ok()?)))
}

// ---------------- ids and keys ----------------

pub fn iid_bytes(txid: &Hash256, n: u32) -> [u8; 36] {
    let mut b = [0u8; 36];
    b[..32].copy_from_slice(&txid.0);
    b[32..].copy_from_slice(&n.to_be_bytes());
    b
}

pub fn iid_str(b: &[u8]) -> String {
    let mut h = [0u8; 32];
    h.copy_from_slice(&b[..32]);
    format!("{}i{}", Hash256(h).to_hex(), be_u32(&b, 32))
}

pub fn parse_iid(s: &str) -> Option<[u8; 36]> {
    let (t, n) = s.split_once('i')?;
    Some(iid_bytes(&Hash256::from_hex(t).ok()?, n.parse().ok()?))
}

fn k(c: u16, b: &[u8]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(b).done()
}

fn loc_prefix(c: u16, txid: &Hash256, vout: u32) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(&txid.0).u32(vout).done()
}

fn loc_key(c: u16, txid: &Hash256, vout: u32, off: u64, iid: &[u8]) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(&txid.0).u32(vout).u64(off).bytes(iid).done()
}

fn at_val(txid: &Hash256, vout: u32, off: u64) -> Vec<u8> {
    let mut v = txid.0.to_vec();
    v.extend_from_slice(&vout.to_be_bytes());
    v.extend_from_slice(&off.to_be_bytes());
    v
}

// ---------------- indexer ----------------

/// What a new inscription hands to the indexes riding on ord (names, maps, tokens).
pub struct Born<'a> {
    pub params: &'a ChainParams,
    pub iid: &'a [u8; 36],
    pub number: u64,
    pub height: u32,
    pub ctype: &'a str,
    pub body: &'a [u8],
    pub pieces: u32,
    /// The reveal (completing) transaction.
    pub txid: &'a Hash256,
    /// Holder of the output it landed in; None when it went to the fee.
    pub landed: Option<String>,
    pub reinscription: bool,
}

/// An existing inscription moving in a transaction.
pub struct Moved<'a> {
    pub params: &'a ChainParams,
    pub iid: &'a [u8; 36],
    /// The transaction whose output it sat in.
    pub from_txid: &'a Hash256,
    pub txid: &'a Hash256,
    /// Holder of the output it moved to; None when it went to the fee.
    pub to: Option<String>,
}

/// Rides on the ord index, in the same commit: births in number order, moves as they happen.
pub trait OrdHook: Send + Sync {
    fn name(&self) -> &'static str;
    fn tables(&self) -> Vec<TableDef>;
    fn born(&self, l: &Logged, c: u16, b: &Born) -> Result<()>;
    fn moved(&self, _l: &Logged, _c: u16, _m: &Moved) -> Result<()> {
        Ok(())
    }
}

pub const RIDERS: &[&str] = &["names", "maps", "tokens"];

pub struct OrdIndexer {
    pub hooks: Vec<Box<dyn OrdHook>>,
    /// Shared storage: keep full records only for numbers in these groups (number % 64).
    pub groups: Option<Vec<u8>>,
    /// The height packs start at (crate::ordpack), in place of the chain's scheduled one ([`crate::ordpack::packs_from`]):
    /// tests and measurements only.
    pub packs_from: Option<u32>,
    /// Member rows read at a time when a pack splits ([`MEMBER_PAGE`]); tests set it small to split across pages.
    pub member_page: usize,
}

impl OrdIndexer {
    /// The ord index with the chosen riders ("names", "maps", "tokens").
    pub fn new(riders: &[&str]) -> OrdIndexer {
        let mut hooks: Vec<Box<dyn OrdHook>> = Vec::new();
        for r in riders {
            match *r {
                "names" => hooks.push(Box::new(crate::names::NamesHook)),
                "maps" => hooks.push(Box::new(crate::maps::MapsHook)),
                "tokens" => hooks.push(Box::new(crate::tokens::TokensHook { groups: None })),
                _ => {}
            }
        }
        OrdIndexer { hooks, groups: None, packs_from: None, member_page: MEMBER_PAGE }
    }

    /// Shared storage: ord records for `ord_groups` and token ticks in `tok_groups` only
    /// (None = all). The location map is always whole.
    pub fn shared(riders: &[&str], ord_groups: Option<Vec<u8>>, tok_groups: Option<Vec<u8>>) -> OrdIndexer {
        let mut ix = OrdIndexer::new(riders);
        ix.groups = ord_groups;
        if let Some(g) = tok_groups {
            for h in ix.hooks.iter_mut() {
                if h.name() == "tokens" {
                    *h = Box::new(crate::tokens::TokensHook { groups: Some(g.clone()) });
                }
            }
        }
        ix
    }

    /// Whether the block at `height` records packs (crate::ordpack). Bitcoin-kind ord never does yet.
    /// The block packs start at marks the index as recording them (crate::ordpack::MARKER), in its own journal.
    fn mark_packs(&self, l: &Logged, p: &ChainParams, height: u32) -> Result<()> {
        if dialect(p) != Dialect::Ord && self.packs_from.or_else(|| crate::ordpack::packs_from(p)) == Some(height) {
            l.put(STATE, &k(p.chain_no, crate::ordpack::MARKER), &height.to_be_bytes())?;
        }
        Ok(())
    }

    fn packs_at(&self, p: &ChainParams, height: u32) -> bool {
        dialect(p) != Dialect::Ord && self.packs_from.or_else(|| crate::ordpack::packs_from(p)).is_some_and(|h| height >= h)
    }

    fn keeps(&self, number: u64) -> bool {
        self.groups.as_ref().is_none_or(|g| g.contains(&((number % GROUPS) as u8)))
    }
    pub fn tables_named(&self) -> Vec<String> {
        self.tables().into_iter().map(|t| t.name.to_string()).collect()
    }
}

/// Holder address of an output (the script's hex when it has no address form).
pub fn holder(p: &ChainParams, script: &[u8]) -> String {
    crate::address::address_of(script, p).unwrap_or_else(|| hex::encode(script))
}

struct Pending {
    ct: Vec<u8>,
    left: u64,
    size: u64,
    pieces: u32,
    origin: Hash256,
    txs: Vec<String>,
    body: Vec<u8>,
}

fn get_pending(l: &Logged, c: u16, txid: &Hash256) -> Result<Option<Pending>> {
    Ok(l.get(PENDING, &k(c, &txid.0))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()).map(|v| Pending {
        ct: hex::decode(v["ct"].as_str().unwrap_or("")).unwrap_or_default(),
        left: v["left"].as_u64().unwrap_or(0),
        size: v["size"].as_u64().unwrap_or(0),
        pieces: v["pieces"].as_u64().unwrap_or(0) as u32,
        origin: Hash256::from_hex(v["origin"].as_str().unwrap_or("")).unwrap_or(Hash256([0; 32])),
        txs: v["txs"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default(),
        // Older records carried the body inline; new ones keep it in PENDING_BODY.
        body: hex::decode(v["body"].as_str().unwrap_or("")).unwrap_or_default(),
    }))
}

fn body_key(c: u16, origin: &Hash256, piece: u32) -> Vec<u8> {
    KeyBuf::new().u16(c).bytes(&origin.0).u32(piece).done()
}

/// Whether an inscription's body bytes are worth keeping while its pieces arrive: what reads
/// bodies (protocol_of, names, maps, tokens) only looks at text/JSON content or at bodies of
/// at most 64 KiB. Other big bodies (images, video, ...) are served from the chain itself, so
/// copying them into the database (and its undo records) only costs writes.
fn keep_body(ct: &[u8], size: u64) -> bool {
    if size <= 65_536 {
        return true;
    }
    let t = String::from_utf8_lossy(ct).to_ascii_lowercase();
    t.contains("text/plain") || t.contains("application/json")
}

/// Drop the stored pieces of an inscription whose body is not kept.
fn drop_body(l: &Logged, c: u16, origin: &Hash256) -> Result<()> {
    let pre = KeyBuf::new().u16(c).bytes(&origin.0).done();
    for (k, _) in l.scan(PENDING_BODY, &pre)? {
        l.del(PENDING_BODY, &k)?;
    }
    Ok(())
}

/// Note a later piece's txid.
fn put_tx(l: &Logged, c: u16, origin: &Hash256, piece: u32, txid: &Hash256) -> Result<()> {
    l.put(PENDING_TXS, &body_key(c, origin, piece), &txid.0)
}

/// Every piece's txid in order (the ones kept in the pending record first), and drop the
/// stored ones.
fn take_txs(l: &Logged, c: u16, p: &Pending) -> Result<Vec<String>> {
    let mut txs = p.txs.clone();
    let pre = KeyBuf::new().u16(c).bytes(&p.origin.0).done();
    for (k, v) in l.scan(PENDING_TXS, &pre)? {
        if v.len() == 32 {
            txs.push(Hash256(v[..].try_into().unwrap()).to_hex());
        }
        l.del(PENDING_TXS, &k)?;
    }
    Ok(txs)
}

/// Keep one piece's body bytes of an unfinished inscription.
fn put_piece(l: &Logged, c: u16, origin: &Hash256, piece: u32, bytes: &[u8]) -> Result<()> {
    l.put(PENDING_BODY, &body_key(c, origin, piece), bytes)
}

/// The whole body so far (inline part first, then the stored pieces), and drop the pieces.
fn take_body(l: &Logged, c: u16, p: &Pending) -> Result<Vec<u8>> {
    let mut body = p.body.clone();
    let pre = KeyBuf::new().u16(c).bytes(&p.origin.0).done();
    for (k, v) in l.scan(PENDING_BODY, &pre)? {
        body.extend_from_slice(&v);
        l.del(PENDING_BODY, &k)?;
    }
    Ok(body)
}

fn put_pending(l: &Logged, c: u16, txid: &Hash256, p: &Pending) -> Result<()> {
    let v = json!({"ct": hex::encode(&p.ct), "left": p.left, "size": p.size, "pieces": p.pieces,
                   "origin": p.origin.to_hex(), "txs": p.txs, "body": hex::encode(&p.body)});
    // p.body is only ever the inline part from older records; new pieces go to PENDING_BODY.
    l.put(PENDING, &k(c, &txid.0), v.to_string().as_bytes())
}

/// A completed inscription waiting for its location in this tx.
struct Complete {
    p: Pending,
    tags: Vec<(Vec<u8>, Vec<u8>)>,
    single: bool,
}

/// An inscription moving in one transaction (ord-litecoin's `Flotsam`): where it is in the transaction's input value,
/// and whether it is new.
struct Flot {
    offset: u64,
    iid: [u8; 36],
    new: Option<NewIns>,
    /// Where an old one came from (for the riders).
    from: Option<Hash256>,
    /// It went to the fee (and lands in the coinbase): for the riders it went nowhere, as ord20-indexer has it (an
    /// LTC-20 transfer sent as fee goes back to its sender).
    fee: bool,
}

struct NewIns {
    env: crate::ordwit::Envelope,
    /// Its envelope number in the transaction.
    e: u32,
    txid: Hash256,
    pos: usize,
    cursed: bool,
    vindicated: bool,
    reinscription: bool,
    unbound: bool,
    parents: Vec<[u8; 36]>,
}

impl OrdIndexer {
    /// A block of a Bitcoin-kind ord chain (Bitcoin, Litecoin), as ord's (and ord-litecoin's) inscription updater reads it
    /// (src/index/updater/inscription_updater.rs): every envelope of every input is an inscription, `<txid>i<n>`; it
    /// sits at the first unit of its input's value, or at its pointer when that is inside the outputs; inscriptions
    /// that go to the fee go to the block's coinbase, which ord reads last, so they are numbered last. Before the
    /// jubilee a cursed one is numbered -1, -2, ...; after, it is "vindicated" and numbered as any other.
    fn connect_ord(&self, l: &Logged, p: &ChainParams, height: u32, hash: &Hash256, block_txs: &[Tx], prevouts: &[Vec<Prevout>]) -> Result<()> {
        let c = p.chain_no;
        let jubilant = height >= jubilee(p);
        let mut blessed = l.get(STATE, &k(c, b"next"))?.map(|v| be_u64(&v, 0)).unwrap_or(0);
        let mut cursed_n = l.get(STATE, &k(c, b"cursed"))?.map(|v| be_u64(&v, 0)).unwrap_or(0);
        let start = (blessed, cursed_n);
        let mut types = crate::ordtypes::trim(l, c, blessed)?;
        let mut typed = false;
        let mut lines = String::new();
        let mut moves = String::new();
        // The coinbase's own value space: the subsidy first, then each transaction's fee in turn; inscriptions that
        // go to a fee wait here (ord's `self.flotsam`) for the coinbase, read after every other transaction.
        let mut reward = reward_of(p, height);
        let mut to_coinbase: Vec<Flot> = Vec::new();
        for (pos, tx) in block_txs.iter().enumerate() {
            if tx.is_coinbase() {
                continue;
            }
            let txid = tx.txid;
            let envs = crate::ordwit::envelopes(tx);
            for (n, e) in envs.iter().enumerate() {
                let ct = e.content_type.clone().unwrap_or_default();
                lines.push_str(&format!("{}i{n}:{}:{}\n", txid.to_hex(), e.input, hex::encode(ct)));
            }
            let total_out: u64 = tx.outputs.iter().map(|o| o.value).sum();
            let mut floating: Vec<Flot> = Vec::new();
            let mut inscribed: std::collections::BTreeMap<u64, ([u8; 36], u32)> = std::collections::BTreeMap::new();
            let mut total_in = 0u64;
            let mut counter = 0u32;
            let mut envs_iter = envs.into_iter().peekable();
            for (j, input) in tx.inputs.iter().enumerate() {
                // Inscriptions the input carries.
                let mut carried: Vec<(u64, [u8; 36])> = Vec::new();
                for (key, _) in l.scan(LOC, &loc_prefix(c, &input.prevout.txid, input.prevout.vout))? {
                    let kn = key.len();
                    let off = u64::from_be_bytes(key[kn - 44..kn - 36].try_into().unwrap());
                    let mut iid = [0u8; 36];
                    iid.copy_from_slice(&key[kn - 36..]);
                    l.del(LOC, &key)?;
                    carried.push((off, iid));
                }
                for (off, iid) in carried {
                    let offset = total_in + off;
                    floating.push(Flot { offset, iid, new: None, from: Some(input.prevout.txid), fee: false });
                    inscribed.entry(offset).or_insert((iid, 0)).1 += 1;
                }
                let offset = total_in;
                let in_value = prevouts[pos].get(j).map(|x| x.value).unwrap_or(0);
                total_in += in_value;
                // The envelopes in this input.
                while envs_iter.peek().is_some_and(|e| e.input == j as u32) {
                    let env = envs_iter.next().unwrap();
                    let iid = iid_bytes(&txid, counter);
                    let curse = env.unrecognized_even_field
                        || env.duplicate_field
                        || env.incomplete_field
                        || env.input != 0
                        || env.offset != 0
                        || env.pointer.is_some()
                        || env.pushnum
                        || env.stutter
                        || match inscribed.get(&offset) {
                            Some((_, count)) if *count > 1 => true,
                            Some((first, _)) => {
                                // A reinscription is cursed unless the first inscription there was cursed or vindicated.
                                let row = l.get(INSC, &k(c, first))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok());
                                !row.is_some_and(|r| r["n"].as_i64().is_some_and(|n| n < 0) || r["vindicated"] == true)
                            }
                            None => false,
                        };
                    let to = env.pointer().filter(|&ptr| ptr < total_out).unwrap_or(offset);
                    let parents = env
                        .parents
                        .iter()
                        .filter_map(|v| crate::ordwit::id_value(v))
                        .map(|(t, i)| iid_bytes(&t, i))
                        .collect();
                    floating.push(Flot {
                        offset: to,
                        iid,
                        from: None,
                        fee: false,
                        new: Some(NewIns {
                            reinscription: inscribed.contains_key(&to),
                            unbound: in_value == 0 || env.unrecognized_even_field,
                            cursed: curse && !jubilant,
                            vindicated: curse && jubilant,
                            env,
                            e: counter,
                            txid,
                            pos,
                            parents,
                        }),
                    });
                    inscribed.entry(to).or_insert((iid, 0)).1 += 1;
                    counter += 1;
                }
            }
            // A parent counts only once, and only when it is in this transaction.
            let here: Vec<[u8; 36]> = floating.iter().map(|f| f.iid).collect();
            for f in floating.iter_mut() {
                if let Some(n) = f.new.as_mut() {
                    let mut seen = Vec::new();
                    n.parents.retain(|pid| here.contains(pid) && !seen.contains(pid) && { seen.push(*pid); true });
                }
            }
            floating.sort_by_key(|f| f.offset);
            let mut out_start = 0u64;
            let mut rest = floating.into_iter().peekable();
            for (vout, o) in tx.outputs.iter().enumerate() {
                let end = out_start + o.value;
                while rest.peek().is_some_and(|f| f.offset < end) {
                    let f = rest.next().unwrap();
                    let off = f.offset - out_start;
                    let burned = o.script_pubkey.first() == Some(&0x6a);
                    self.land(l, p, height, f, Some((&txid, vout as u32, off, &o.script_pubkey)), burned, &mut blessed, &mut cursed_n, &mut moves, &mut types, &mut typed)?;
                }
                out_start = end;
            }
            // To the fee: into the coinbase's value space, after what came before.
            for f in rest {
                to_coinbase.push(Flot { offset: reward + f.offset - out_start, fee: true, ..f });
            }
            reward += total_in.saturating_sub(out_start);
        }
        // The coinbase, last: what went to fees lands in its outputs, or is lost past them.
        if let Some(cb) = block_txs.first().filter(|t| t.is_coinbase()) {
            let cbid = cb.txid;
            let mut out_start = 0u64;
            let mut rest = to_coinbase.into_iter().peekable();
            for (vout, o) in cb.outputs.iter().enumerate() {
                let end = out_start + o.value;
                while rest.peek().is_some_and(|f| f.offset < end) {
                    let f = rest.next().unwrap();
                    let off = f.offset - out_start;
                    let burned = o.script_pubkey.first() == Some(&0x6a);
                    self.land(l, p, height, f, Some((&cbid, vout as u32, off, &o.script_pubkey)), burned, &mut blessed, &mut cursed_n, &mut moves, &mut types, &mut typed)?;
                }
                out_start = end;
            }
            for f in rest {
                self.land(l, p, height, f, None, false, &mut blessed, &mut cursed_n, &mut moves, &mut types, &mut typed)?;
            }
        }
        if (blessed, cursed_n) != start {
            l.put(STATE, &k(c, b"next"), &blessed.to_be_bytes())?;
            l.put(STATE, &k(c, b"cursed"), &cursed_n.to_be_bytes())?;
        }
        if let (true, Some(m)) = (typed, &types) {
            crate::ordtypes::save(l, c, m)?;
        }
        let line: [u8; 32] = Sha256::digest(format!("{}\n{lines}", hash.to_hex()).as_bytes()).into();
        let mv: [u8; 32] = Sha256::digest(moves.as_bytes()).into();
        let mut v = line.to_vec();
        v.extend_from_slice(&mv);
        v.extend_from_slice(&(lines.lines().count() as u32).to_be_bytes());
        l.put(BLOCK, &KeyBuf::new().u16(c).u32(height).done(), &v)?;
        Ok(())
    }

    /// One inscription lands (or is lost: `at` None): an old one moves, a new one gets its number and row.
    #[allow(clippy::too_many_arguments)]
    fn land(
        &self,
        l: &Logged,
        p: &ChainParams,
        height: u32,
        f: Flot,
        at: Option<(&Hash256, u32, u64, &[u8])>,
        burned: bool,
        blessed: &mut u64,
        cursed_n: &mut u64,
        moves: &mut String,
        types: &mut Option<crate::ordtypes::Meta>,
        typed: &mut bool,
    ) -> Result<()> {
        let c = p.chain_no;
        let iid = f.iid;
        let s = iid_str(&iid);
        let Some(n) = f.new else {
            // An old one moves.
            match at {
                Some((txid, vout, off, script)) => {
                    l.put(LOC, &loc_key(c, txid, vout, off, &iid), &[])?;
                    l.put(AT, &k(c, &iid), &at_val(txid, vout, off))?;
                    moves.push_str(&format!("M {s} {}:{vout}:{off}\n", txid.to_hex()));
                    if burned {
                        if let Some(mut row) = l.get(INSC, &k(c, &iid))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()) {
                            row["burned"] = json!(height);
                            l.put(INSC, &k(c, &iid), row.to_string().as_bytes())?;
                        }
                    }
                    if let (false, Some(ft)) = (self.hooks.is_empty(), f.from) {
                        let who = (!f.fee).then(|| holder(p, script));
                        for h in &self.hooks {
                            h.moved(l, c, &Moved { params: p, iid: &iid, from_txid: &ft, txid, to: who.clone() })?;
                        }
                    }
                }
                None => {
                    l.del(AT, &k(c, &iid))?;
                    moves.push_str(&format!("X {s}\n"));
                    if let Some(mut row) = l.get(INSC, &k(c, &iid))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()) {
                        row["lost"] = json!(height);
                        l.put(INSC, &k(c, &iid), row.to_string().as_bytes())?;
                    }
                    if let Some(ft) = f.from {
                        for h in &self.hooks {
                            h.moved(l, c, &Moved { params: p, iid: &iid, from_txid: &ft, txid: &ft, to: None })?;
                        }
                    }
                }
            }
            return Ok(());
        };
        // A new one: its number (cursed: -1, -2, ...), its place unless unbound, its row.
        let number: i64 = if n.cursed {
            *cursed_n += 1;
            -(*cursed_n as i64)
        } else {
            *blessed += 1;
            *blessed as i64 - 1
        };
        let ct = String::from_utf8_lossy(n.env.content_type.as_deref().unwrap_or_default()).into_owned();
        let body = n.env.body.clone().unwrap_or_default();
        let mut row = json!({"n": number, "h": height, "p": n.pos, "ct": ct, "size": body.len(), "pieces": 1,
                             "txs": [n.txid.to_hex()], "e": n.e});
        if let Some(pr) = protocol_of(&body) {
            row["proto"] = json!(pr);
        }
        if let Some(mp) = n.env.metaprotocol.as_ref() {
            row["metaprotocol"] = json!(String::from_utf8_lossy(mp));
        }
        if let Some(ce) = n.env.content_encoding.as_ref() {
            row["encoding"] = json!(String::from_utf8_lossy(ce));
        }
        if let Some((t, i)) = n.env.delegate.as_deref().and_then(crate::ordwit::id_value) {
            row["delegate"] = json!(iid_str(&iid_bytes(&t, i)));
        }
        if let Some(pid) = n.parents.first() {
            row["parent"] = json!(iid_str(pid));
        }
        if n.reinscription {
            row["re"] = json!(1);
        }
        if n.cursed {
            row["cursed"] = json!(true);
        }
        if n.vindicated {
            row["vindicated"] = json!(true);
        }
        let mut landed = None;
        if n.unbound {
            row["unbound"] = json!(true);
            moves.push_str(&format!("U {s}\n"));
        } else {
            match at {
                Some((txid, vout, off, script)) => {
                    l.put(LOC, &loc_key(c, txid, vout, off, &iid), &[])?;
                    l.put(AT, &k(c, &iid), &at_val(txid, vout, off))?;
                    moves.push_str(&format!("B {s} {}:{vout}:{off}\n", txid.to_hex()));
                    landed = Some(holder(p, script));
                    if burned {
                        row["burned"] = json!(height);
                    }
                }
                None => {
                    row["lost"] = json!(height);
                    moves.push_str(&format!("X {s}\n"));
                }
            }
        }
        // IDS holds the number (a cursed one as its two's complement); NUM lists the blessed by number.
        l.put(IDS, &k(c, &iid), &(number as u64).to_be_bytes())?;
        let kept = self.keeps(number.unsigned_abs());
        if kept {
            l.put(INSC, &k(c, &iid), row.to_string().as_bytes())?;
            if number >= 0 {
                l.put(NUM, &KeyBuf::new().u16(c).u64(number as u64).done(), &iid)?;
                if let Some(m) = types.as_mut() {
                    crate::ordtypes::add(l, c, m, number as u64, &ct)?;
                    *typed = true;
                }
                crate::ordsha::add(l, c, number as u64, &iid, &body)?;
            }
        }
        // The riders (tokens, names) count blessed inscriptions after #0 only, as ord20-indexer does (`number > 0`).
        if number > 0 {
            for h in &self.hooks {
                h.born(l, c, &Born { params: p, iid: &iid, number: number as u64, height: height, ctype: &ct, body: &body,
                                     pieces: 1, txid: &n.txid, landed: landed.clone(), reinscription: n.reinscription })?;
            }
        }
        Ok(())
    }
}

impl Indexer for OrdIndexer {
    fn name(&self) -> &'static str {
        "ord.v1"
    }
    /// Its own tables are journaled (docs/ARCADECHAIN.md §2.2), and each rider's apart; the
    /// derived tables are each arcade's own.
    fn journals(&self) -> Vec<(u8, Vec<&'static str>)> {
        let mut v = vec![(arcade_chaindb::journal::ORD, TABLES.to_vec())];
        for h in &self.hooks {
            if let Some(f) = arcade_chaindb::journal::rider_family(h.name()) {
                v.push((f, h.tables().iter().map(|t| t.name).collect()));
            }
        }
        v
    }
    fn tables(&self) -> Vec<TableDef> {
        let mut t: Vec<TableDef> = TABLES.iter().chain(DERIVED).map(|n| TableDef::plain(n)).collect();
        for h in &self.hooks {
            t.extend(h.tables());
        }
        t
    }
    fn start_height(&self, p: &ChainParams) -> u32 {
        ord_start(p).unwrap_or(u32::MAX)
    }
    fn connect(&self, ctx: &BlockCtx) -> Result<()> {
        let hash = ctx.block.header.hash();
        if dialect(ctx.params) == Dialect::Ord {
            return self.connect_ord(ctx.l, ctx.params, ctx.height, &hash, &ctx.block.txs, ctx.prevouts);
        }
        self.mark_packs(ctx.l, ctx.params, ctx.height)?;
        let mut f = self.begin(ctx.l, ctx.params.chain_no)?;
        for (pos, tx) in ctx.block.txs.iter().enumerate() {
            if tx.is_coinbase() {
                continue;
            }
            let value = |j: usize| Ok(ctx.prevouts[pos].get(j).map(|x| x.value).unwrap_or(0));
            self.connect_tx(&mut f, ctx.l, ctx.params, ctx.height, pos, tx, &value)?;
        }
        self.end(f, ctx.l, ctx.params.chain_no, ctx.height, &hash)
    }
    fn bulk(&self) -> Option<&dyn Bulk> {
        Some(self)
    }
}

/// A block's move lines (`M`, `B`, `X`, `P`, `F`), of which only the hash is kept (`ord.v1.block`): each line goes
/// into the hash as it is made. As one string, a block that sent a coin of millions to the fee held a line each.
struct Moves {
    hash: Sha256,
    any: bool,
}

impl Moves {
    fn new() -> Moves {
        Moves { hash: Sha256::new(), any: false }
    }
    fn push(&mut self, line: &str) {
        self.hash.update(line.as_bytes());
        self.any |= !line.is_empty();
    }
}

/// The members leaving one split pack (all of them when the pack goes to the fee whole), a page at a time in member
/// order, which is their order in the transaction. Each page's rows are taken out of `ord.v1.member` as it is read.
struct Leavers {
    prefix: Vec<u8>,
    /// A member's place in the transaction's value is `shift + rel`.
    shift: i128,
    /// The output that keeps the pack: its members stay.
    stay: Option<usize>,
    /// The pack's coin before this transaction: where every one of them comes from.
    from: Hash256,
    after: Option<Vec<u8>>,
    more: bool,
    page: std::collections::VecDeque<(u64, [u8; 36])>,
}

impl Leavers {
    fn new(prefix: Vec<u8>, shift: i128, stay: Option<usize>, from: Hash256) -> Leavers {
        Leavers { prefix, shift, stay, from, after: None, more: true, page: std::collections::VecDeque::new() }
    }

    /// The next leaver: (its place in the transaction's value, its id). `ends`: where each output ends.
    fn next(&mut self, l: &Logged, ends: &[u64], page: usize) -> Result<Option<(u64, [u8; 36])>> {
        while self.page.is_empty() && self.more {
            let (rows, next) = l.scan_page(MEMBER, &self.prefix, self.after.as_deref(), page)?;
            for (key, _) in &rows {
                let Some((rel, iid)) = member_of(key) else { continue };
                let pos = (self.shift + rel as i128).max(0) as u64;
                let o = ends.iter().position(|end| pos < *end);
                if o.is_none() || o != self.stay {
                    l.del(MEMBER, key)?;
                    self.page.push_back((pos, iid));
                }
            }
            match next {
                Some(n) => self.after = Some(n),
                None => self.more = false,
            }
        }
        Ok(self.page.pop_front())
    }
}

/// A scriptSig-ord block being folded in: what its transactions add up to.
struct Frame {
    lines: String,
    moves: Moves,
    births: u32,
    next: u64,
    /// The type rows (once built on this chain): the block's new inscriptions are added.
    types: Option<crate::ordtypes::Meta>,
    typed: bool,
}

impl OrdIndexer {
    fn begin(&self, l: &Logged, c: u16) -> Result<Frame> {
        let next = l.get(STATE, &k(c, b"next"))?.map(|v| be_u64(&v, 0)).unwrap_or(0);
        Ok(Frame { lines: String::new(), moves: Moves::new(), births: 0, next, types: crate::ordtypes::trim(l, c, next)?, typed: false })
    }

    /// One transaction (never the coinbase) of a scriptSig-ord block, at position `pos`. `value(j)`: the value of the
    /// coin its input `j` spends. The walk and the bulk build both come through here: a transaction that neither
    /// carries an envelope piece on input 0 ([`scriptsig_candidate`]) nor spends a coin with rows in `ord.v1.loc`
    /// changes nothing, so the bulk build leaves those out.
    #[allow(clippy::too_many_arguments)]
    fn connect_tx(&self, f: &mut Frame, l: &Logged, p: &ChainParams, height: u32, pos: usize, tx: &Tx, value: &dyn Fn(usize) -> Result<u64>) -> Result<()> {
        let c = p.chain_no;
        let d = dialect(p);
        let txid = tx.txid;
        let in0 = &tx.inputs[0];
        // Fingerprint: every genesis piece ("ord", count, ctype on input 0), whatever its fate.
        if let Some(ct) = genesis_ctype(&in0.script_sig, d) {
            f.lines.push_str(&format!("{}i0:0:{}\n", txid.to_hex(), hex::encode(ct)));
        }
        // 1. Envelope: continue a pending chain, or start a new one.
        let mut done: Option<Complete> = None;
        if let Some(mut pend) = get_pending(l, c, &in0.prevout.txid)? {
            if let Some(r) = more(&in0.script_sig, pend.left, d) {
                let kept = keep_body(&pend.ct, pend.size);
                pend.size += r.body.len() as u64;
                if keep_body(&pend.ct, pend.size) {
                    put_piece(l, c, &pend.origin, pend.pieces, &r.body)?;
                } else if kept {
                    drop_body(l, c, &pend.origin)?;
                }
                put_tx(l, c, &pend.origin, pend.pieces, &txid)?;
                pend.pieces += 1;
                pend.left = r.left;
                l.del(PENDING, &k(c, &in0.prevout.txid.0))?;
                if r.left == 0 {
                    pend.body = if keep_body(&pend.ct, pend.size) { take_body(l, c, &pend)? } else { Vec::new() };
                    pend.txs = take_txs(l, c, &pend)?;
                    done = Some(Complete { p: pend, tags: r.tags, single: false });
                } else {
                    put_pending(l, c, &txid, &pend)?;
                }
            }
        } else if let Some((_, ct, r)) = start(&in0.script_sig, d) {
            let mut pend = Pending {
                ct,
                left: r.left,
                size: r.body.len() as u64,
                pieces: 1,
                origin: txid,
                txs: vec![txid.to_hex()],
                body: Vec::new(),
            };
            if r.left == 0 {
                pend.body = r.body;
                done = Some(Complete { p: pend, tags: r.tags, single: true });
            } else {
                if keep_body(&pend.ct, pend.size) {
                    put_piece(l, c, &txid, 0, &r.body)?;
                }
                put_pending(l, c, &txid, &pend)?;
            }
        }
        // A completed inscription is new unless its id is already indexed.
        let mut birth: Option<([u8; 36], Complete)> = None;
        if let Some(cm) = done {
            let iid = iid_bytes(&cm.p.origin, 0);
            if l.get(IDS, &k(c, &iid))?.is_none() {
                birth = Some((iid, cm));
            }
        }

        // 2. Locations: inscriptions carried by the inputs, then the birth (offset 0, last).
        let packing = self.packs_at(p, height);
        let mut carried: Vec<(u64, [u8; 36])> = Vec::new();
        // Where each carried inscription came from, by id (the first input carrying it). A map, not a list searched
        // per inscription: a sweep of an output holding hundreds of thousands of inscriptions made that search
        // quadratic, and the JB20B's Dogecoin sat on one block for hours (2026-11-17, block 6461721 on).
        let mut from: std::collections::HashMap<[u8; 36], Hash256> = std::collections::HashMap::new();
        // (input, offset in it, id) of each; an input's place in the transaction's value is the sum of the inputs
        // before it, so input values are asked for only up to the last input that carries something (the bulk build
        // looks each one up; most moves carry on input 0 and need none).
        let mut found: Vec<(usize, u64, [u8; 36])> = Vec::new();
        // The packs the inputs carry (crate::ordpack): (input, pack id, its row).
        let mut packs_in: Vec<(usize, [u8; 36], Pack)> = Vec::new();
        for (j, input) in tx.inputs.iter().enumerate() {
            for (key, _) in l.scan(LOC, &loc_prefix(c, &input.prevout.txid, input.prevout.vout))? {
                let n = key.len();
                let off = u64::from_be_bytes(key[n - 44..n - 36].try_into().unwrap());
                let mut iid = [0u8; 36];
                iid.copy_from_slice(&key[n - 36..]);
                l.del(LOC, &key)?;
                if off == ANCHOR_OFF {
                    if let Some(pk) = l.get(PACK, &pack_key(c, &iid))?.and_then(|v| Pack::decode(&v)) {
                        packs_in.push((j, iid, pk));
                    }
                    continue;
                }
                found.push((j, off, iid));
                from.entry(iid).or_insert(input.prevout.txid);
            }
        }
        // Each carrying input's place in the transaction's value.
        let mut ib: Vec<u64> = vec![0];
        if let Some(last) = found.iter().map(|x| x.0).chain(packs_in.iter().map(|x| x.0)).max() {
            for j in 0..last {
                ib.push(ib[j] + value(j)?);
            }
        }
        for (j, off, iid) in found {
            carried.push((ib[j] + off, iid));
        }
        let mut ends = Vec::with_capacity(tx.outputs.len());
        let mut e = 0u64;
        for o in &tx.outputs {
            e += o.value;
            ends.push(e);
        }
        // Parents (pepecoin, single-tx envelopes): indexed and carried here -> output 1, offset 0. A parent in a pack
        // leaves it here (its member row goes) and is placed as a loose one.
        let mut parents: Vec<[u8; 36]> = Vec::new();
        if let Some((_, cm)) = &birth {
            if d == Dialect::Pepecoin && cm.single {
                for (key, v) in &cm.tags {
                    if key.as_slice() == b"parent" {
                        if let Some(pid) = id_from_tag(v).and_then(|s| parse_iid(&s)) {
                            if parents.contains(&pid) || l.get(IDS, &k(c, &pid))?.is_none() {
                                continue;
                            }
                            if carried.iter().any(|x| x.1 == pid) {
                                parents.push(pid);
                            } else if let Some(crate::ordpack::At::Packed { id, rel }) = l.get(AT, &k(c, &pid))?.as_deref().and_then(parse_at) {
                                if let Some((j, _, pk)) = packs_in.iter_mut().find(|x| x.1 == id) {
                                    l.del(MEMBER, &member_key(c, &id, rel, &pid))?;
                                    pk.count = pk.count.saturating_sub(1);
                                    carried.push((ib[*j] + pk.offset(rel), pid));
                                    from.insert(pid, pk.txid);
                                    parents.push(pid);
                                }
                            }
                        }
                    }
                }
            }
        }
        // A new inscription at the transaction's first unit is a reinscription when one is carried there.
        let mut at_zero = carried.iter().any(|x| x.0 == 0);
        // The packs: a pack whose span lands in one output moves as one row; a split one gives up the members that
        // don't land with most of them, and those are placed below as loose ones.
        let place = |pos: u64| ends.iter().position(|end| pos < *end);
        // The members leaving each split pack, read a page at a time when they are placed below: a coin of millions
        // sent to the fee whole never has its members in memory at once (second review of #91, point 3).
        let mut leavers: Vec<Leavers> = Vec::new();
        // What the leavers bring each output: (lowest offset, highest, count), for the packs that form below.
        let mut leaving: std::collections::BTreeMap<u32, (u64, u64, u64)> = std::collections::BTreeMap::new();
        for (j, id, mut pk) in packs_in {
            if pk.count == 0 {
                l.del(PACK, &pack_key(c, &id))?;
                continue;
            }
            let shift = ib[j] as i128 + pk.base as i128;
            // A member at the transaction's first unit: one whose `rel` is exactly `-shift`. Whichever input carries
            // the pack: behind inputs of no value a later input starts at the first unit too, and the
            // per-inscription index marks the reinscription there (second review of #91, point 2: this asked for
            // input 0 only).
            if birth.is_some() && !at_zero && shift <= 0 && (-shift) as u64 >= pk.lo && (-shift) as u64 <= pk.hi {
                let pre = KeyBuf::new().u16(c).bytes(&id).u64((-shift) as u64).done();
                at_zero = any_row(l, MEMBER, &pre)?;
            }
            let (lo, hi) = ((shift + pk.lo as i128).max(0) as u64, (shift + pk.hi as i128).max(0) as u64);
            let pre = member_prefix(c, &id);
            let keep = match (place(lo), place(hi)) {
                (Some(a), Some(b)) if a == b => Some(a),
                // The whole span is past the last output: every member goes to the fee, and there is nothing to
                // count first.
                (None, None) => {
                    leavers.push(Leavers::new(pre, shift, None, pk.txid));
                    None
                }
                _ => {
                    // Read a page of members at a time (review of #91, point 6). Here they are counted: how many
                    // land in each output, and the first and last of them (members are read in `rel` order, which
                    // is their order in the transaction). The ones that leave are read again when they are placed.
                    // Output -> (count, lowest rel, highest rel).
                    let mut per: std::collections::BTreeMap<usize, (u64, u64, u64)> = std::collections::BTreeMap::new();
                    let mut after: Option<Vec<u8>> = None;
                    loop {
                        let (rows, next) = l.scan_page(MEMBER, &pre, after.as_deref(), self.member_page)?;
                        for (key, _) in &rows {
                            if let Some((rel, _)) = member_of(key) {
                                if let Some(o) = place((shift + rel as i128).max(0) as u64) {
                                    let s = per.entry(o).or_insert((0, u64::MAX, 0));
                                    s.0 += 1;
                                    s.1 = s.1.min(rel);
                                    s.2 = s.2.max(rel);
                                }
                            }
                        }
                        match next {
                            Some(n) => after = Some(n),
                            None => break,
                        }
                    }
                    // The output with the most members keeps the pack (the first such, by output order).
                    let stay = per.iter().max_by(|a, b| a.1 .0.cmp(&b.1 .0).then(b.0.cmp(a.0))).map(|(o, _)| *o);
                    (pk.lo, pk.hi, pk.count) = (u64::MAX, 0, 0);
                    for (o, (count, first, last)) in per {
                        if Some(o) == stay {
                            (pk.lo, pk.hi, pk.count) = (first, last, count);
                            continue;
                        }
                        let start = if o == 0 { 0 } else { ends[o - 1] };
                        let off = |rel: u64| (shift + rel as i128).max(0) as u64 - start;
                        let s = leaving.entry(o as u32).or_insert((u64::MAX, 0, 0));
                        s.0 = s.0.min(off(first));
                        s.1 = s.1.max(off(last));
                        s.2 += count;
                    }
                    leavers.push(Leavers::new(pre, shift, stay, pk.txid));
                    stay
                }
            };
            match keep {
                Some(vout) => {
                    let start = if vout == 0 { 0 } else { ends[vout - 1] };
                    pk.base = (shift - start as i128) as i64;
                    pk.txid = txid;
                    pk.vout = vout as u32;
                    l.put(PACK, &pack_key(c, &id), &pk.encode())?;
                    l.put(LOC, &loc_key(c, &txid, vout as u32, ANCHOR_OFF, &id), &[])?;
                    f.moves.push(&format!("P {} {}:{vout}:{} {} {}\n", iid_str(&id), txid.to_hex(), pk.base, pk.lo, pk.hi));
                }
                None => l.del(PACK, &pack_key(c, &id))?,
            }
        }
        // Everything to place, in the order of its place in the transaction; among equals the loose ones the inputs
        // carried (in input order), then each split pack's leavers (the packs in input order, a pack's members in
        // theirs), the birth last. That is the order one stable sort of them all gave before the leavers were read
        // a page at a time; the moves' hash and the riders see them in it.
        carried.sort_by_key(|x| x.0); // stable: input order kept
        let bid = birth.as_ref().map(|b| b.0);
        let dest_of = |pp: u64, iid: &[u8; 36]| -> Option<(u32, u64)> {
            if parents.contains(iid) && tx.outputs.len() > 1 {
                Some((1u32, 0u64))
            } else {
                ends.iter().position(|end| pp < *end).map(|kk| (kk as u32, pp - if kk == 0 { 0 } else { ends[kk - 1] }))
            }
        };
        // New packs: an output that gets at least PACK_MIN carried inscriptions (not the birth, not a parent) packs
        // them, its lowest offset as the base. Output -> (lowest offset, highest, count). A pack's leavers are
        // never the birth or a parent (a parent left its pack above and is among the loose ones).
        let mut forming: std::collections::BTreeMap<u32, (u64, u64, u64)> = std::collections::BTreeMap::new();
        if packing {
            for (pp, iid) in &carried {
                if let (Some((vout, off)), false) = (dest_of(*pp, iid), parents.contains(iid)) {
                    let s = forming.entry(vout).or_insert((u64::MAX, 0, 0));
                    s.0 = s.0.min(off);
                    s.1 = s.1.max(off);
                    s.2 += 1;
                }
            }
            for (vout, (lo, hi, count)) in leaving {
                let s = forming.entry(vout).or_insert((u64::MAX, 0, 0));
                s.0 = s.0.min(lo);
                s.1 = s.1.max(hi);
                s.2 += count;
            }
            forming.retain(|_, s| s.2 >= PACK_MIN as u64);
        }
        // The sources, merged by place: 0 the loose ones, 1.. each pack's leavers, the birth after them all. Each
        // has at most its next one in the heap.
        let birth_src = leavers.len() + 1;
        let mut heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, usize, [u8; 36])>> = std::collections::BinaryHeap::new();
        let mut next_loose = 0usize;
        if let Some((pp, iid)) = carried.first() {
            heap.push(std::cmp::Reverse((*pp, 0, *iid)));
        }
        for (n, lv) in leavers.iter_mut().enumerate() {
            if let Some((pp, iid)) = lv.next(l, &ends, self.member_page)? {
                heap.push(std::cmp::Reverse((pp, n + 1, iid)));
            }
        }
        if let Some(iid) = bid {
            heap.push(std::cmp::Reverse((0, birth_src, iid)));
        }
        let mut landed: Option<String> = None;
        while let Some(std::cmp::Reverse((pp, src, iid))) = heap.pop() {
            let iid = &iid;
            // Where it came from: a loose one's own coin, a leaver's pack's coin (one for the whole pack, not a
            // row each).
            let ft: Option<Hash256> = if src == 0 {
                next_loose += 1;
                if let Some((pp, iid)) = carried.get(next_loose) {
                    heap.push(std::cmp::Reverse((*pp, 0, *iid)));
                }
                from.get(iid).copied()
            } else if src < birth_src {
                if let Some((pp, iid)) = leavers[src - 1].next(l, &ends, self.member_page)? {
                    heap.push(std::cmp::Reverse((pp, src, iid)));
                }
                Some(leavers[src - 1].from)
            } else {
                None
            };
            let is_birth = src == birth_src;
            let s = iid_str(iid);
            match dest_of(pp, iid) {
                Some((vout, off)) => {
                    match forming.get(&vout).filter(|_| !is_birth && !parents.contains(iid)) {
                        Some((base, _, _)) => {
                            let id = iid_bytes(&txid, vout);
                            l.put(MEMBER, &member_key(c, &id, off - base, iid), &[])?;
                            l.put(AT, &k(c, iid), &at_packed(&id, off - base))?;
                        }
                        None => {
                            l.put(LOC, &loc_key(c, &txid, vout, off, iid), &[])?;
                            l.put(AT, &k(c, iid), &at_val(&txid, vout, off))?;
                        }
                    }
                    f.moves.push(&format!("{} {s} {}:{vout}:{off}\n", if is_birth { "B" } else { "M" }, txid.to_hex()));
                    if !self.hooks.is_empty() {
                        let who = holder(p, &tx.outputs[vout as usize].script_pubkey);
                        if is_birth {
                            landed = Some(who);
                        } else if let Some(ft) = &ft {
                            for h in &self.hooks {
                                h.moved(l, c, &Moved { params: p, iid, from_txid: ft, txid: &txid, to: Some(who.clone()) })?;
                            }
                        }
                    }
                }
                None => {
                    l.del(AT, &k(c, iid))?;
                    if !is_birth {
                        if let Some(mut row) = l.get(INSC, &k(c, iid))?.and_then(|v| serde_json::from_slice::<Value>(&v).ok()) {
                            row["burned"] = json!(height);
                            l.put(INSC, &k(c, iid), row.to_string().as_bytes())?;
                        }
                    }
                    f.moves.push(&format!("X {s}\n"));
                    if !is_birth {
                        if let Some(ft) = &ft {
                            for h in &self.hooks {
                                h.moved(l, c, &Moved { params: p, iid, from_txid: ft, txid: &txid, to: None })?;
                            }
                        }
                    }
                }
            }
        }
        for (vout, (base, top, count)) in forming {
            let id = iid_bytes(&txid, vout);
            let pk = Pack { txid, vout, base: base as i64, lo: 0, hi: top - base, count };
            l.put(PACK, &pack_key(c, &id), &pk.encode())?;
            l.put(LOC, &loc_key(c, &txid, vout, ANCHOR_OFF, &id), &[])?;
            f.moves.push(&format!("F {} {}:{vout}:{base} {count}\n", iid_str(&id), txid.to_hex()));
        }

        // 3. The new inscription's row.
        if let Some((iid, cm)) = birth {
            let number = f.next;
            f.next += 1;
            f.births += 1;
            let ct = String::from_utf8_lossy(&cm.p.ct).into_owned();
            let mut row = json!({"n": number, "h": height, "p": pos, "ct": ct, "size": cm.p.size,
                                 "pieces": cm.p.pieces, "txs": cm.p.txs});
            if let Some(pr) = protocol_of(&cm.p.body) {
                row["proto"] = json!(pr);
            }
            let dkey: &[u8] = if d == Dialect::Pepecoin { b"delegate" } else { b"\x0b" };
            if let Some(dl) = cm.tags.iter().find(|t| t.0 == dkey).and_then(|t| id_from_tag(&t.1)) {
                row["delegate"] = json!(dl);
            }
            if let Some(pid) = parents.first() {
                row["parent"] = json!(iid_str(pid));
            }
            if at_zero {
                row["re"] = json!(1);
            }
            // The new one is at the transaction's first unit: it lands unless the outputs hold nothing.
            if e == 0 {
                row["burned"] = json!(height);
            }
            l.put(IDS, &k(c, &iid), &number.to_be_bytes())?;
            if self.keeps(number) {
                l.put(INSC, &k(c, &iid), row.to_string().as_bytes())?;
                l.put(NUM, &KeyBuf::new().u16(c).u64(number).done(), &iid)?;
                if let Some(m) = f.types.as_mut() {
                    crate::ordtypes::add(l, c, m, number, &ct)?;
                    f.typed = true;
                }
                crate::ordsha::add(l, c, number, &iid, &cm.p.body)?;
            }
            for h in &self.hooks {
                h.born(l, c, &Born { params: p, iid: &iid, number, height: height, ctype: &ct, body: &cm.p.body,
                                     pieces: cm.p.pieces, txid: &txid, landed: landed.clone(), reinscription: row.get("re").is_some() })?;
            }
        }
        Ok(())
    }

    fn end(&self, f: Frame, l: &Logged, c: u16, height: u32, hash: &Hash256) -> Result<()> {
        let Frame { lines, moves, births, next, types, typed } = f;
        if births > 0 || !lines.is_empty() || moves.any {
            l.put(STATE, &k(c, b"next"), &next.to_be_bytes())?;
        }
        if let (true, Some(m)) = (typed, &types) {
            crate::ordtypes::save(l, c, m)?;
        }
        // Fingerprint inputs for this block (dx).
        let line: [u8; 32] = Sha256::digest(format!("{}\n{lines}", hash.to_hex()).as_bytes()).into();
        let mv: [u8; 32] = moves.hash.finalize().into();
        let mut v = line.to_vec();
        v.extend_from_slice(&mv);
        v.extend_from_slice(&(lines.lines().count() as u32).to_be_bytes());
        l.put(BLOCK, &KeyBuf::new().u16(c).u32(height).done(), &v)?;
        Ok(())
    }
}

/// Whether any row is under `prefix`, without reading them all (many inscriptions can share one place in a pack).
/// A page of a bulk build's overlay can be empty and not the last (rows it deleted), so pages are read until one
/// holds a row or the prefix ends.
fn any_row(l: &Logged, table: &str, prefix: &[u8]) -> Result<bool> {
    let mut after: Option<Vec<u8>> = None;
    loop {
        let (rows, next) = l.scan_page(table, prefix, after.as_deref(), 16)?;
        if !rows.is_empty() {
            return Ok(true);
        }
        match next {
            Some(n) => after = Some(n),
            None => return Ok(false),
        }
    }
}

/// Whether a transaction's input 0 can be an envelope piece of a scriptSig-ord chain: a genesis piece ("ord", count,
/// content type, ...) or a later piece (its first push is the countdown number, at most 8 bytes). Wider than what
/// [`start`], [`genesis_ctype`] and [`more`] accept, never narrower.
pub fn scriptsig_candidate(tx: &Tx, d: Dialect) -> bool {
    let Some(in0) = tx.inputs.first() else { return false };
    match push_datas(&in0.script_sig, d) {
        Some(p) => (p.len() >= 3 && p[0] == b"ord") || (p.len() >= 2 && p[0].len() <= 8),
        None => false,
    }
}

/// The bulk build (arcade_chaindb::ixbulk, docs/INDEXINIT.md §2.2): the same per-transaction code as the walk, over
/// only the transactions that matter.
impl Bulk for OrdIndexer {
    fn candidate(&self, p: &ChainParams, tx: &Tx) -> bool {
        match dialect(p) {
            Dialect::Ord => !crate::ordwit::envelopes(tx).is_empty(),
            d => scriptsig_candidate(tx, d),
        }
    }
    fn live_table(&self) -> &'static str {
        LOC
    }
    /// A spend that carries an inscription moves it: its place (`AT`) is rewritten.
    fn warm_keys(&self, c: u16, live_key: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
        match live_key.len().checked_sub(36) {
            // A pack's anchor: the spend reads the pack's row (and its members only when it splits).
            Some(n) if n >= 8 && be_u64(live_key, n - 8) == ANCHOR_OFF => vec![(PACK, k(c, &live_key[n..]))],
            Some(n) => vec![(AT, k(c, &live_key[n..]))],
            None => Vec::new(),
        }
    }
    /// scriptSig ord reads a transaction's id, the coins it spends, its outputs and input 0's script (`connect_tx`),
    /// and a transaction that is no candidate has no envelope piece there (`start`, `more` and `genesis_ctype` say no
    /// to an empty script as they do to its real one). Bitcoin-kind ord reads whole blocks with their prevouts.
    fn slim(&self, p: &ChainParams) -> bool {
        dialect(p) != Dialect::Ord
    }
    /// Bitcoin-kind ord places inscriptions by every input's value (`connect_ord` reads nothing else of a prevout).
    fn whole_values(&self, p: &ChainParams) -> bool {
        dialect(p) == Dialect::Ord
    }
    fn connect_sparse(&self, ctx: &SparseCtx) -> Result<()> {
        let p = ctx.params;
        if dialect(p) == Dialect::Ord {
            // Bitcoin-kind ord places inscriptions by every input's value and sends what goes to a fee to the
            // coinbase: once anything in a block matters, the whole block is read as the walk reads it. A block
            // nothing matters in is the walk's code over no transactions (its block line and nothing else).
            if ctx.txs.is_empty() {
                return self.connect_ord(ctx.l, p, ctx.height, &ctx.hash, &[], &[]);
            }
            // Only the spent values: `connect_ord` reads no prevout's script.
            let (blk, values) = (ctx.values)()?;
            let prevouts: Vec<Vec<Prevout>> = values.into_iter().map(|v| v.into_iter().map(|value| Prevout { value, script: Vec::new() }).collect()).collect();
            return self.connect_ord(ctx.l, p, ctx.height, &ctx.hash, &blk.txs, &prevouts);
        }
        self.mark_packs(ctx.l, p, ctx.height)?;
        let mut f = self.begin(ctx.l, p.chain_no)?;
        for (pos, tx) in ctx.txs {
            if tx.is_coinbase() {
                continue;
            }
            let value = |j: usize| (ctx.value)(&tx.inputs[j].prevout);
            self.connect_tx(&mut f, ctx.l, p, ctx.height, *pos as usize, tx, &value)?;
        }
        self.end(f, ctx.l, p.chain_no, ctx.height, &ctx.hash)
    }
}

// ---------------- reads ----------------
//
// The settled rows of `ord.v1.num`, `.ids`, `.insc` and `.block` may also be in index files
// (docs/INDEXFILES.md §9): these readers go through ChainDb::ord_read, which asks the table
// first and the files only where a table was trimmed of its settled rows.

/// iid bytes for "<txid>i<n>", "<txid>" (i0) or an inscription number.
pub fn resolve(db: &ChainDb, c: u16, id: &str) -> Option<[u8; 36]> {
    if let Some(b) = parse_iid(id) {
        return Some(b);
    }
    if id.len() == 64 {
        return Some(iid_bytes(&Hash256::from_hex(id).ok()?, 0));
    }
    let n: u64 = id.parse().ok()?;
    let v = db.ord_read(c, |o| o.num(n)).ok()??;
    v.as_slice().try_into().ok()
}

/// Inscription details with its current location and holder.
pub fn inscription(db: &ChainDb, p: &ChainParams, id: &str) -> Option<Value> {
    let c = p.chain_no;
    let iid = resolve(db, c, id)?;
    let mut v: Value = serde_json::from_slice(&db.ord_read(c, |o| o.insc(&iid)).ok()??).ok()?;
    v["id"] = json!(iid_str(&iid));
    // A packed member's place is its pack's coin and the pack's base plus its offset in the pack (crate::ordpack),
    // read through [`place_of`] as every other reader does.
    if let Some((op, off)) = db.store(c).read(|r| place_of(r, c, &iid)).ok().flatten() {
        v["at"] = json!(format!("{}:{}:{off}", op.txid.to_hex(), op.vout));
        if let Ok(Some(coin)) = db.coin(p, &op) {
            v["owner"] = json!(crate::address::address_of(&coin.script, p));
        }
    }
    Some(v)
}

/// The inscription's bytes, rebuilt from its piece transactions (a delegate's when it has one
/// and no body of its own).
pub fn content(db: &ChainDb, p: &ChainParams, id: &str) -> std::result::Result<(String, Vec<u8>), String> {
    content_depth(db, p, id, 0)
}

fn content_depth(db: &ChainDb, p: &ChainParams, id: &str, depth: u32) -> std::result::Result<(String, Vec<u8>), String> {
    let meta = inscription(db, p, id).ok_or("no such inscription")?;
    let local = |h: &Hash256| db.tx_raw(p, h).ok().flatten().and_then(|(raw, _)| Tx::parse_with(&raw, &p.format).ok());
    let body = body_of(p, &meta, &local)?;
    if body.is_empty() && depth < 4 {
        if let Some(dl) = meta["delegate"].as_str() {
            return content_depth(db, p, dl, depth + 1);
        }
    }
    Ok((meta["ct"].as_str().unwrap_or("").to_string(), body))
}

/// An inscription's bytes from its record's piece txids, reading each tx with `get_tx`
/// (local, or fetched from another arcade on Shared storage).
pub fn body_of(p: &ChainParams, meta: &Value, get_tx: &dyn Fn(&Hash256) -> Option<Tx>) -> std::result::Result<Vec<u8>, String> {
    let d = dialect(p);
    if d == Dialect::Ord {
        // One transaction; the inscription is its envelope number `e`.
        let t = meta["txs"].get(0).and_then(|t| t.as_str()).ok_or("no transaction")?;
        let tx = get_tx(&Hash256::from_hex(t).map_err(|e| e.to_string())?).ok_or("the inscription's transaction is not available")?;
        let e = meta["e"].as_u64().unwrap_or(0) as usize;
        return crate::ordwit::envelopes(&tx).get(e).map(|x| x.body.clone().unwrap_or_default()).ok_or_else(|| "no such envelope".into());
    }
    let mut body = Vec::new();
    let mut left = 0u64;
    let txs = meta["txs"].as_array().cloned().unwrap_or_default();
    // A record copied from an old arcade knows only its first piece's txid until the
    // background pass finds the others (docs/INDEXBOOT.md §3.1).
    if (txs.len() as u64) < meta["pieces"].as_u64().unwrap_or(1) {
        return Err("this inscription's later pieces are not located yet (copied index)".into());
    }
    for (i, t) in txs.iter().enumerate() {
        let h = Hash256::from_hex(t.as_str().unwrap_or("")).map_err(|e| e.to_string())?;
        let tx = get_tx(&h).ok_or("piece transaction not available")?;
        let s = &tx.inputs.first().ok_or("no inputs")?.script_sig;
        let r = if i == 0 { start(s, d).map(|x| x.2) } else { more(s, left, d) }.ok_or("piece unreadable")?;
        body.extend_from_slice(&r.body);
        left = r.left;
    }
    Ok(body)
}

/// What an inscription's own transactions say it is, read as the index reads them.
#[derive(Debug, Clone, PartialEq)]
pub struct FromTxs {
    pub ctype: String,
    pub body: Vec<u8>,
    /// The inscription it borrows its content from, when it names one.
    pub delegate: Option<String>,
}

/// An inscription read from its transactions alone. `txs` are its pieces' txids in order as a
/// record names them (another arcade's word), and `get_tx` gives each one already checked against
/// its txid. The first must be the id's own transaction (an id is the txid of its first piece and
/// the envelope's place in it), each later piece must spend the piece before it (how the index
/// links them), and the countdown must end with the last: whatever the record says, the bytes and
/// the content type are then the chain's.
pub fn read_from_txs(p: &ChainParams, id: &str, txs: &[Hash256], get_tx: &dyn Fn(&Hash256) -> Option<Tx>) -> std::result::Result<FromTxs, String> {
    let iid = parse_iid(id).ok_or("not an inscription id")?;
    let mut t = [0u8; 32];
    t.copy_from_slice(&iid[..32]);
    let (txid, n) = (Hash256(t), be_u32(&iid, 32));
    if txs.first() != Some(&txid) {
        return Err("the record's first transaction is not the inscription's own".into());
    }
    let fetch = |h: &Hash256| get_tx(h).filter(|x| x.txid == *h).ok_or_else(|| "the inscription's transactions are not available".to_string());
    let first = fetch(&txid)?;
    let d = dialect(p);
    if d == Dialect::Ord {
        if txs.len() != 1 {
            return Err("an inscription here is one transaction".into());
        }
        let e = crate::ordwit::envelopes(&first).into_iter().nth(n as usize).ok_or("no such envelope")?;
        let delegate = e.delegate.as_deref().and_then(crate::ordwit::id_value).map(|(t, i)| iid_str(&iid_bytes(&t, i)));
        return Ok(FromTxs { ctype: String::from_utf8_lossy(e.content_type.as_deref().unwrap_or_default()).into_owned(), body: e.body.unwrap_or_default(), delegate });
    }
    if n != 0 {
        return Err("an inscription here is its first piece's i0".into());
    }
    let (_, ct, r) = start(&first.inputs.first().ok_or("no inputs")?.script_sig, d).ok_or("the first piece does not start an inscription")?;
    let (mut body, mut left, mut tags, mut prev) = (r.body, r.left, r.tags, txid);
    for h in &txs[1..] {
        if left == 0 {
            return Err("the record names more pieces than the inscription has".into());
        }
        let tx = fetch(h)?;
        let in0 = tx.inputs.first().ok_or("no inputs")?;
        if in0.prevout.txid != prev {
            return Err("a piece does not spend the piece before it".into());
        }
        let r = more(&in0.script_sig, left, d).ok_or("piece unreadable")?;
        body.extend_from_slice(&r.body);
        (left, tags, prev) = (r.left, r.tags, *h);
    }
    if left != 0 {
        return Err("the inscription's pieces are not all there".into());
    }
    let dkey: &[u8] = if d == Dialect::Pepecoin { b"delegate" } else { b"\x0b" };
    let delegate = tags.iter().find(|t| t.0 == dkey).and_then(|t| id_from_tag(&t.1));
    Ok(FromTxs { ctype: String::from_utf8_lossy(&ct).into_owned(), body, delegate })
}

/// dx chunk hash and births of chunk `n` (None until all 100 blocks are indexed).
pub fn chunk(db: &ChainDb, p: &ChainParams, n: u32) -> Option<(String, u32)> {
    let base = ord_start(p)? + n * 100;
    let mut cat = String::with_capacity(6400);
    let mut births = 0;
    let lines = db.ord_read(p.chain_no, |o| (base..base + 100).map(|h| o.block(h)).collect::<Result<Vec<_>>>()).ok()?;
    for v in lines {
        let v = v?;
        cat.push_str(&hex::encode(&v[..32]));
        births += u32::from_be_bytes(v.get(64..68)?.try_into().ok()?);
    }
    Some((hex::encode(Sha256::digest(cat.as_bytes())), births))
}

/// Block `height`'s ord line (line sha256 | moves sha256 | genesis pieces u32), when the ord
/// index has read it.
pub fn block_line(db: &ChainDb, c: u16, height: u32) -> Option<Vec<u8>> {
    db.ord_read(c, |o| o.block(height)).ok()?.filter(|v| v.len() >= 68)
}

/// An inscription's number, whether or not its record is held here.
pub fn number_of(db: &ChainDb, c: u16, iid: &[u8; 36]) -> Option<u64> {
    let v = db.ord_read(c, |o| o.ids(iid)).ok()??;
    Some(u64::from_be_bytes(v.get(..8)?.try_into().ok()?))
}

/// (number, content type) of inscriptions numbered lo..hi kept here, in one snapshot (a
/// Shared-storage arcade skips the groups it doesn't keep).
pub fn content_types(db: &ChainDb, c: u16, lo: u64, hi: u64) -> Vec<(u64, String)> {
    if hi <= lo {
        return Vec::new();
    }
    let mut out = Vec::new();
    db.ord_read(c, |o| {
        let rows = o.nums_after((lo > 0).then(|| lo - 1), (hi - lo) as usize)?;
        for (n, iid) in rows {
            if n >= hi {
                break;
            }
            if let Some(v) = o.insc(&iid)? {
                let ct = serde_json::from_slice::<Value>(&v).ok().and_then(|v| v["ct"].as_str().map(String::from)).unwrap_or_default();
                out.push((n, ct));
            }
        }
        Ok(())
    })
    .ok();
    out
}

pub fn count(db: &ChainDb, c: u16) -> u64 {
    db.store(c)
        .read(|r| r.get(STATE, &k(c, b"next")))
        .ok()
        .flatten()
        .map(|v| be_u64(&v, 0))
        .unwrap_or(0)
}

/// The inscriptions on one coin with their offsets in it, packs unfolded (crate::ordpack), by offset and, at one
/// offset, by id: the order of the per-inscription rows (`ord.v1.loc` is keyed offset, then id), whether an
/// inscription is loose or in a pack. With `limit`, the first that many in that order.
pub fn coin_rows(r: &arcade_store::ReadTxn, c: u16, op: &OutPoint, limit: Option<usize>) -> Result<Vec<(u64, [u8; 36])>> {
    let pre = loc_prefix(c, &op.txid, op.vout);
    let rows = match limit {
        Some(n) => r.scan_prefix_limit(LOC, &pre, n)?,
        None => r.scan_prefix(LOC, &pre)?,
    };
    // A limited scan that took all it was allowed may have stopped short of the coin's anchor rows.
    let cut = limit.is_some_and(|n| rows.len() >= n);
    let mut out = Vec::new();
    let mut packs = Vec::new();
    for (key, _) in rows {
        let n = key.len();
        if n < 44 {
            continue;
        }
        let iid: [u8; 36] = key[n - 36..].try_into().unwrap();
        match be_u64(&key, n - 44) {
            ANCHOR_OFF => packs.push(iid),
            off => out.push((off, iid)),
        }
    }
    // A coin with packs has its anchor rows last (the highest offset): a limited scan that stopped short of any of
    // them asks for them all on their own. (It asked only when the loose rows alone filled the limit: 48 loose rows
    // and 5 packs read at a limit of 50 gave two packs' members and never the other three's; second review of #91.)
    if cut {
        let mut anchors = pre.clone();
        anchors.extend_from_slice(&ANCHOR_OFF.to_be_bytes());
        packs = r.scan_prefix(LOC, &anchors)?.into_iter().filter_map(|(key, _)| key[key.len() - 36..].try_into().ok()).collect();
    }
    for id in packs {
        let Some(pk) = r.get(PACK, &pack_key(c, &id))?.and_then(|v| Pack::decode(&v)) else { continue };
        let members = match limit {
            Some(n) => r.scan_prefix_limit(MEMBER, &member_prefix(c, &id), n)?,
            None => r.scan_prefix(MEMBER, &member_prefix(c, &id))?,
        };
        out.extend(members.iter().filter_map(|(key, _)| member_of(key)).map(|(rel, iid)| (pk.offset(rel), iid)));
    }
    out.sort();
    if let Some(n) = limit {
        out.truncate(n);
    }
    Ok(out)
}

/// The inscriptions on one coin (ids), from the index's locations.
pub fn on_coin(db: &ChainDb, p: &ChainParams, op: &arcade_chain::OutPoint) -> Vec<String> {
    let c = p.chain_no;
    db.store(c).read(|r| coin_rows(r, c, op, None)).unwrap_or_default().into_iter().map(|(_, iid)| iid_str(&iid)).collect()
}

/// The inscriptions on an output with where each sits in it: (id, offset, number).
pub fn on_coin_at(db: &ChainDb, p: &ChainParams, op: &arcade_chain::OutPoint) -> Vec<(String, u64, Option<u64>)> {
    let c = p.chain_no;
    db.store(c)
        .read(|r| coin_rows(r, c, op, None))
        .unwrap_or_default()
        .into_iter()
        .map(|(off, iid)| (iid_str(&iid), off, number_of(db, c, &iid)))
        .collect()
}

/// Where an inscription is now: (its coin, its offset in the coin).
pub fn location(db: &ChainDb, p: &ChainParams, id: &str) -> Option<(arcade_chain::OutPoint, u64)> {
    let c = p.chain_no;
    let iid = resolve(db, c, id)?;
    db.store(c).read(|r| place_of(r, c, &iid)).ok()?
}

/// Whether this arcade's ord rows up to height `last` are in the form the chain's schedule says
/// (crate::ordpack::PACKS_FROM): always below the pack height; from it, only when the index recorded packs from
/// that very height ([`crate::ordpack::MARKER`]). An index an older release carried past the height holds
/// per-inscription rows there; it answers right, but its journals from the height differ from every packed
/// one, so it must not seal, offer or judge ord segments there until its ord index is rebuilt from the height.
pub fn packed_rows_ok(db: &ChainDb, p: &ChainParams, last: u64) -> bool {
    let Some(h) = crate::ordpack::packs_from(p) else { return true };
    if last < h as u64 || dialect(p) == Dialect::Ord {
        return true;
    }
    let c = p.chain_no;
    db.store(c).read(|r| r.get(STATE, &k(c, crate::ordpack::MARKER))).ok().flatten().is_some_and(|v| v.len() == 4 && be_u32(&v, 0) == h)
}

/// Where inscription `iid` is now, loose or packed: (its coin, its offset in the coin). The one reader of
/// `ord.v1.at` outside the indexer: a packed member's row is not a place by itself (crate::ordpack).
pub fn place_of(r: &arcade_store::ReadTxn, c: u16, iid: &[u8; 36]) -> Result<Option<(OutPoint, u64)>> {
    Ok(match r.get(AT, &k(c, iid))?.as_deref().and_then(parse_at) {
        Some(crate::ordpack::At::Loose { txid, vout, off }) => Some((OutPoint { txid, vout }, off)),
        Some(crate::ordpack::At::Packed { id, rel }) => {
            r.get(PACK, &pack_key(c, &id))?.and_then(|v| Pack::decode(&v)).map(|pk| (OutPoint { txid: pk.txid, vout: pk.vout }, pk.offset(rel)))
        }
        None => None,
    })
}

/// Whether an output carries an inscription, or a piece of an unfinished one (the next piece
/// spends an output of that transaction), as far as the ord index has read.
pub fn carries(db: &ChainDb, p: &ChainParams, op: &OutPoint) -> Result<bool> {
    let c = p.chain_no;
    db.store(c).read(|r| Ok(!r.scan_prefix_limit(LOC, &loc_prefix(c, &op.txid, op.vout), 1)?.is_empty() || r.get(PENDING, &k(c, &op.txid.0))?.is_some()))
}

/// Inscriptions held at an address's outputs: for each unspent output of the script, its loc rows (packs unfolded).
pub fn held_by(db: &ChainDb, p: &ChainParams, script: &[u8]) -> Result<Vec<String>> {
    let c = p.chain_no;
    let mut out = Vec::new();
    for (op, _, _) in db.coins_for_script(p, script)? {
        for (_, iid) in db.store(c).read(|r| coin_rows(r, c, &op, None))? {
            out.push(iid_str(&iid));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn push(v: &[u8]) -> Vec<u8> {
        let mut s = vec![v.len() as u8];
        s.extend_from_slice(v);
        s
    }

    #[test]
    fn single_and_multi() {
        // ord, 1, "text/plain", 0, "hi", sig, redeem
        let mut s = push(b"ord");
        s.push(0x51);
        s.extend(push(b"text/plain"));
        s.push(0);
        s.extend(push(b"hi"));
        s.extend(push(&[0x30; 71]));
        s.extend(push(&[0x21; 40]));
        let (n, ct, r) = start(&s, Dialect::Pepecoin).unwrap();
        assert_eq!((n, ct.as_slice(), r.left, r.body.as_slice()), (1, &b"text/plain"[..], 0, &b"hi"[..]));
        // ord, 3, ct, 2, "a", 1, "b", sig, redeem -> partial, left 1; then 0, "c" completes
        let mut s = push(b"ord");
        s.push(0x53);
        s.extend(push(b"x"));
        s.push(0x52);
        s.extend(push(b"a"));
        s.push(0x51);
        s.extend(push(b"b"));
        s.extend(push(&[0x30; 71]));
        let (_, _, r) = start(&s, Dialect::Dogecoin).unwrap();
        assert_eq!((r.left, r.body.as_slice()), (1, &b"ab"[..]));
        let mut m = vec![0u8];
        m.extend(push(b"c"));
        m.extend(push(&[0x30; 71]));
        let r2 = more(&m, 1, Dialect::Dogecoin).unwrap();
        assert_eq!((r2.left, r2.body.as_slice()), (0, &b"c"[..]));
    }

    fn piece(txid: u8, spends: u8, script_sig: Vec<u8>, witness: Vec<Vec<u8>>) -> Tx {
        Tx {
            version: 1,
            time: None,
            inputs: vec![arcade_chain::TxIn { prevout: OutPoint { txid: Hash256([spends; 32]), vout: 0 }, script_sig, sequence: u32::MAX, witness }],
            outputs: Vec::new(),
            lock_time: 0,
            txid: Hash256([txid; 32]),
            raw: Vec::new(),
            hogex: false,
        }
    }

    #[test]
    fn read_from_its_own_transactions() {
        let doge = &arcade_chain::params::DOGECOIN_MAIN;
        // Two pieces: "ord", 2, "text/plain", 1, "ab", sig; then the next spends it: 0, "c", sig.
        let mut s = push(b"ord");
        s.push(0x52);
        s.extend(push(b"text/plain"));
        s.push(0x51);
        s.extend(push(b"ab"));
        s.extend(push(&[0x30; 71]));
        let mut m = vec![0u8];
        m.extend(push(b"c"));
        m.extend(push(&[0x30; 71]));
        let (a, b) = (piece(1, 9, s.clone(), vec![]), piece(2, 1, m.clone(), vec![]));
        let txs = vec![a.clone(), b.clone(), piece(3, 7, m.clone(), vec![])];
        let get = |h: &Hash256| txs.iter().find(|t| t.txid == *h).cloned();
        let (ha, hb, hc) = (Hash256([1; 32]), Hash256([2; 32]), Hash256([3; 32]));
        let id = format!("{}i0", ha.to_hex());
        let got = read_from_txs(doge, &id, &[ha, hb], &get).unwrap();
        assert_eq!((got.ctype.as_str(), got.body.as_slice(), got.delegate), ("text/plain", &b"abc"[..], None));
        // The record's word changes nothing it can't prove: another first transaction, a piece that
        // doesn't spend the one before, a piece missing, one too many, another envelope number.
        assert!(read_from_txs(doge, &format!("{}i0", hb.to_hex()), &[ha, hb], &get).unwrap_err().contains("not the inscription's own"));
        assert!(read_from_txs(doge, &id, &[ha, hc], &get).unwrap_err().contains("does not spend"));
        assert!(read_from_txs(doge, &id, &[ha], &get).unwrap_err().contains("not all there"));
        assert!(read_from_txs(doge, &id, &[ha, hb, hb], &get).unwrap_err().contains("more pieces"));
        assert!(read_from_txs(doge, &format!("{}i1", ha.to_hex()), &[ha, hb], &get).is_err());
        // A transaction handed over under another txid is not taken.
        let wrong = |h: &Hash256| get(h).map(|mut t| { t.txid = Hash256([8; 32]); t });
        assert!(read_from_txs(doge, &id, &[ha, hb], &wrong).is_err());

        // Ord (witness envelopes): the type and body of envelope n of the id's transaction.
        let ltc = &arcade_chain::params::LITECOIN_MAIN;
        let mut env = vec![0x00, 0x63];
        env.extend(push(b"ord"));
        env.extend(push(&[1]));
        env.extend(push(b"image/png"));
        env.push(0x00);
        env.extend(push(b"PNG!"));
        env.push(0x68);
        let t = piece(4, 9, vec![], vec![env, vec![0xc0; 33]]);
        let getl = |h: &Hash256| (*h == t.txid).then(|| t.clone());
        let got = read_from_txs(ltc, &format!("{}i0", t.txid.to_hex()), &[t.txid], &getl).unwrap();
        assert_eq!((got.ctype.as_str(), got.body.as_slice()), ("image/png", &b"PNG!"[..]));
        assert!(read_from_txs(ltc, &format!("{}i1", t.txid.to_hex()), &[t.txid], &getl).unwrap_err().contains("no such envelope"));
    }

    /// A coin's rows read the same whether its inscriptions are loose or in packs: in offset order, by id at one
    /// offset, and at any limit the first that many (second review of #91: ties came loose-first, and a limit that
    /// cut the scan among the anchors lost the packs behind it).
    #[test]
    fn a_coin_with_packs_reads_as_the_same_coin_of_loose_rows() {
        let dir = tempfile::tempdir().unwrap();
        let db = ChainDb::open(dir.path().join("chain.mdbx")).unwrap();
        let c = arcade_chain::params::DIGIBYTE_MAIN.chain_no;
        db.add_indexer(c, std::sync::Arc::new(OrdIndexer::new(&[]))).unwrap();
        let (packed, plain) = (OutPoint { txid: Hash256([1; 32]), vout: 2 }, OutPoint { txid: Hash256([2; 32]), vout: 0 });
        // 48 loose ones at 0, 10, 20, ... and five packs of three: one member at a loose one's offset with a lower
        // or a higher id than it, one between two loose ones, one behind them all.
        let loose: Vec<(u64, [u8; 36])> = (0..48u8).map(|i| (i as u64 * 10, [100 + i; 36])).collect();
        let packs: Vec<Vec<(u64, [u8; 36])>> = (0..5u8)
            .map(|n| vec![(n as u64 * 10, [if n % 2 == 0 { n } else { 200 + n }; 36]), (n as u64 * 10 + 5, [50 + n; 36]), (1_000 + n as u64, [60 + n; 36])])
            .collect();
        db.store(c)
            .write(|w| {
                for (off, iid) in loose.iter().chain(packs.iter().flatten()) {
                    w.put(LOC, &loc_key(c, &plain.txid, plain.vout, *off, iid), &[])?;
                }
                for (off, iid) in &loose {
                    w.put(LOC, &loc_key(c, &packed.txid, packed.vout, *off, iid), &[])?;
                }
                for (n, members) in packs.iter().enumerate() {
                    let id = [240 + n as u8; 36];
                    // A base below zero, as a pack's is once its first members have left.
                    let pk = Pack { txid: packed.txid, vout: packed.vout, base: -(n as i64), lo: 0, hi: 2_000, count: 3 };
                    w.put(PACK, &pack_key(c, &id), &pk.encode())?;
                    w.put(LOC, &loc_key(c, &packed.txid, packed.vout, ANCHOR_OFF, &id), &[])?;
                    for (off, iid) in members {
                        w.put(MEMBER, &member_key(c, &id, off + n as u64, iid), &[])?;
                    }
                }
                Ok(())
            })
            .unwrap();
        let rows = |op: &OutPoint, limit: Option<usize>| db.store(c).read(|r| coin_rows(r, c, op, limit)).unwrap();
        let all = rows(&plain, None);
        assert_eq!(all.len(), 63);
        assert!(all.windows(2).all(|w| w[0] < w[1]), "by offset, then id");
        assert_eq!(rows(&packed, None), all);
        for n in 0..=70usize {
            assert_eq!(rows(&plain, Some(n)), all[..n.min(63)], "per inscription, limit {n}");
            assert_eq!(rows(&packed, Some(n)), all[..n.min(63)], "packed, limit {n}");
        }
    }

    #[test]
    fn index_files_know_these_tables() {
        use arcade_chaindb::ixord;
        assert_eq!([ixord::INSC, ixord::NUM, ixord::IDS, ixord::BLOCK, ixord::INDEXER], [INSC, NUM, IDS, BLOCK, "ord.v1"]);
    }

    #[test]
    fn proto() {
        assert_eq!(protocol_of(br#" {"p":"prc-20","op":"mint"}"#).as_deref(), Some("prc-20"));
        assert_eq!(protocol_of(b"hello"), None);
    }
}
