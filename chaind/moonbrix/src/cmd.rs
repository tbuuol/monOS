//! The commands (spec §4–§11): one per transaction, numbered 0..=36 without gaps, the number a `var` right after the
//! marker "MB". `parse` is strict: a field cut short, a byte too many or a bad number rejects the command.

use crate::wire::{Addr, Rd, Wr, R};

/// The marker every payload starts with
pub const MARKER: [u8; 2] = *b"MB";

/// A transaction id as written in a payload: in the order it is shown (reversed against the hash's own bytes)
pub type Id = [u8; 32];

pub fn id_of(h: &arcade_chain::Hash256) -> Id {
    let mut v = h.0;
    v.reverse();
    v
}

pub fn hash_of(id: &Id) -> arcade_chain::Hash256 {
    let mut v = *id;
    v.reverse();
    arcade_chain::Hash256(v)
}

pub fn id_hex(id: &Id) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

/// A price table: (from this many characters on, price in the coin's smallest unit)
pub type Prices = Vec<(u8, u64)>;

/// One wallet proof: coin key (`ltc`, `btc` ...), address, 65-byte recoverable signature
pub type Proof = (String, String, [u8; 65]);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Cmd {
    /// 0: text "MoonBrix on <chain> activated", genesis hash (block 0, in the order shown), fee address, prices; on
    /// Kotia the reference to "Mono was here"; then an optional message
    Activate { text: String, genesis: Id, fee_addr: String, prices: Prices, mono: Option<Id>, message: String },
    /// 1
    SetFees { fee_addr: String, prices: Prices },
    /// 2..=8. `to`: the address the command means, always its last field (user 2026-12-25: in the data, so that every
    /// command is a transaction to oneself; outputs never name a target)
    TldClaim { tld: String, mode: u8, message: String },
    TldGive { tld: String, to: Addr },
    ListMode { tld: String, mode: u8 },
    ListAdd { tld: String, to: Addr },
    ListRemove { tld: String, to: Addr },
    ListClear { tld: String },
    IpLimit { tld: String, limit: u64 },
    /// 9..=12
    IpClaim { tld: String, ip: [u8; 4] },
    IpGive { tld: String, ip: [u8; 4], to: Addr },
    IpName { tld: String, ip: [u8; 4], name: String },
    MsgKey { tld: String, ip: [u8; 4], key: [u8; 33] },
    /// 13..=15
    Inscribe { mime: String, name: String, data: Vec<u8> },
    Part { data: Vec<u8> },
    /// head: (type, name, SHA-256 of the whole file) on the head only
    Meta { next: Id, parts: Vec<Id>, head: Option<(String, String, [u8; 32])> },
    /// 16..=18
    Folder { tld: String, ip: [u8; 4], path: String },
    File { tld: String, ip: [u8; 4], path: String, id: Id },
    FileDelete { tld: String, ip: [u8; 4], path: String },
    /// 19..=21; supply only for a fixed kind (0, 2)
    PropCreate { tld: String, ip: [u8; 4], kind: u8, name: String, ticker: String, supply: Option<u64> },
    TokenSend { ticker: String, amount: u64, to: Addr },
    Mint { ticker: String, amount: u64 },
    /// 22
    Message { tld: String, ip: [u8; 4], cipher: Vec<u8> },
    /// 23
    Wallets { set: u64, proofs: Vec<Proof> },
    /// 24..=26 (fields as the ARCADE ledger's swap records)
    SwapOffer { x: u8, n: u64, y: u8, m: u64, dmin: u8, key: [u8; 33], exp: u64 },
    SwapTake { offer: Id, h: [u8; 32], d: u8, key: [u8; 33], lock: Id, vout: u64, t: u64 },
    SwapCancel { offer: Id },
    /// 27: an app on an IP (user 2026-12-19): name, description, version, genre, players, play page, cover, icon
    /// (32 zero bytes = none), rights bits (APP_RIGHTS)
    App { tld: String, ip: [u8; 4], name: String, about: String, version: String, genre: String, players: String, play: Id, cover: Id, icon: Id, rights: u64 },
    /// 28..=30 (user 2026-12-25): one NFT with its grant text; ids `from`..=`last` to an address; a text of one NFT
    /// (field 1 issuer, 2 holder)
    NftMint { ticker: String, grant: String },
    NftSend { ticker: String, from: u64, last: u64, to: Addr },
    NftData { ticker: String, id: u64, field: u8, text: String },
    /// 31..=34, the DEX: price for all of it in the coin's smallest unit, window = blocks to pay in; `replaces` 32 zero
    /// bytes = a new offer
    Sell { replaces: Id, ticker: String, what: What, price: u64, window: u8 },
    SellCancel { offer: Id },
    Accept { offer: Id, amount: u64 },
    Pay { accept: Id },
    /// 35, 36: a folder with all in it; a file or folder to another path of the same IP
    FolderDelete { tld: String, ip: [u8; 4], path: String },
    Move { tld: String, ip: [u8; 4], path: String, to: String },
}

/// What an offer sells: `u8` 0 and an amount, or 1 and the first and last id
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    Amount(u64),
    Nfts(u64, u64),
}

/// The rights an app asks for (bits of App.rights), as the arcade's app window asks for them
pub const APP_RIGHTS: [(u64, &str); 7] = [(1, "wallet"), (2, "multiplayer"), (4, "media"), (8, "pictures"), (16, "notify"), (32, "contacts"), (64, "groups")];

/// A wallets record holds at most this many proofs
pub const MAX_PROOFS: usize = 7;

impl Cmd {
    pub fn op(&self) -> u64 {
        use Cmd::*;
        match self {
            Activate { .. } => 0,
            SetFees { .. } => 1,
            TldClaim { .. } => 2,
            TldGive { .. } => 3,
            ListMode { .. } => 4,
            ListAdd { .. } => 5,
            ListRemove { .. } => 6,
            ListClear { .. } => 7,
            IpLimit { .. } => 8,
            IpClaim { .. } => 9,
            IpGive { .. } => 10,
            IpName { .. } => 11,
            MsgKey { .. } => 12,
            Inscribe { .. } => 13,
            Part { .. } => 14,
            Meta { .. } => 15,
            Folder { .. } => 16,
            File { .. } => 17,
            FileDelete { .. } => 18,
            PropCreate { .. } => 19,
            TokenSend { .. } => 20,
            Mint { .. } => 21,
            Message { .. } => 22,
            Wallets { .. } => 23,
            SwapOffer { .. } => 24,
            SwapTake { .. } => 25,
            SwapCancel { .. } => 26,
            App { .. } => 27,
            NftMint { .. } => 28,
            NftSend { .. } => 29,
            NftData { .. } => 30,
            Sell { .. } => 31,
            SellCancel { .. } => 32,
            Accept { .. } => 33,
            Pay { .. } => 34,
            FolderDelete { .. } => 35,
            Move { .. } => 36,
        }
    }

    /// A payload (with the marker) as a command. `mono_ref`: the chain's activation carries the reference to the
    /// first activation (Kotia).
    pub fn parse(payload: &[u8], mono_ref: bool) -> R<Cmd> {
        if payload.get(..2) != Some(&MARKER[..]) {
            return Err("no MoonBrix marker");
        }
        let mut r = Rd::new(&payload[2..]);
        let op = r.var()?;
        let ip = |r: &mut Rd| r.arr::<4>();
        let c = match op {
            0 => {
                let text = r.str()?;
                let genesis = r.arr()?;
                let fee_addr = r.str()?;
                let prices = prices(&mut r)?;
                let mono = if mono_ref { Some(r.arr()?) } else { None };
                let message = std::str::from_utf8(r.rest()).map_err(|_| "message is not UTF-8")?.to_string();
                return Ok(Cmd::Activate { text, genesis, fee_addr, prices, mono, message });
            }
            1 => Cmd::SetFees { fee_addr: r.str()?, prices: prices(&mut r)? },
            2 => Cmd::TldClaim { tld: r.str()?, mode: r.u8()?, message: r.str()? },
            3 => Cmd::TldGive { tld: r.str()?, to: r.addr()? },
            4 => Cmd::ListMode { tld: r.str()?, mode: r.u8()? },
            5 => Cmd::ListAdd { tld: r.str()?, to: r.addr()? },
            6 => Cmd::ListRemove { tld: r.str()?, to: r.addr()? },
            7 => Cmd::ListClear { tld: r.str()? },
            8 => Cmd::IpLimit { tld: r.str()?, limit: r.var()? },
            9 => Cmd::IpClaim { tld: r.str()?, ip: ip(&mut r)? },
            10 => Cmd::IpGive { tld: r.str()?, ip: ip(&mut r)?, to: r.addr()? },
            11 => Cmd::IpName { tld: r.str()?, ip: ip(&mut r)?, name: r.str()? },
            12 => Cmd::MsgKey { tld: r.str()?, ip: ip(&mut r)?, key: r.arr()? },
            13 => {
                let (mime, name) = (r.str()?, r.str()?);
                return Ok(Cmd::Inscribe { mime, name, data: r.rest().to_vec() });
            }
            14 => return Ok(Cmd::Part { data: r.rest().to_vec() }),
            15 => {
                let head = match r.u8()? {
                    0 => false,
                    1 => true,
                    _ => return Err("head is 0 or 1"),
                };
                let next = r.arr()?;
                let n = r.var()?;
                let mut parts = Vec::new();
                for _ in 0..n {
                    parts.push(r.arr()?);
                }
                let head = if head { Some((r.str()?, r.str()?, r.arr()?)) } else { None };
                Cmd::Meta { next, parts, head }
            }
            16 => Cmd::Folder { tld: r.str()?, ip: ip(&mut r)?, path: r.str()? },
            17 => Cmd::File { tld: r.str()?, ip: ip(&mut r)?, path: r.str()?, id: r.arr()? },
            18 => Cmd::FileDelete { tld: r.str()?, ip: ip(&mut r)?, path: r.str()? },
            19 => {
                let (tld, ip, kind, name, ticker) = (r.str()?, ip(&mut r)?, r.u8()?, r.str()?, r.str()?);
                if kind > 4 {
                    return Err("property kind is 0 to 4");
                }
                let supply = if kind == 0 || kind == 2 { Some(r.var()?) } else { None };
                Cmd::PropCreate { tld, ip, kind, name, ticker, supply }
            }
            20 => Cmd::TokenSend { ticker: r.str()?, amount: r.var()?, to: r.addr()? },
            21 => Cmd::Mint { ticker: r.str()?, amount: r.var()? },
            22 => {
                let (tld, ip) = (r.str()?, ip(&mut r)?);
                return Ok(Cmd::Message { tld, ip, cipher: r.rest().to_vec() });
            }
            23 => {
                let set = r.var()?;
                let mut proofs = Vec::new();
                while !r.done() {
                    if proofs.len() == MAX_PROOFS {
                        return Err("at most 7 wallet proofs");
                    }
                    let n = r.u8()? as usize;
                    let coin = std::str::from_utf8(r.take(n)?).map_err(|_| "coin is not text")?.to_string();
                    let n = r.u8()? as usize;
                    let addr = std::str::from_utf8(r.take(n)?).map_err(|_| "address is not text")?.to_string();
                    proofs.push((coin, addr, r.arr()?));
                }
                Cmd::Wallets { set, proofs }
            }
            24 => Cmd::SwapOffer { x: r.u8()?, n: r.var()?, y: r.u8()?, m: r.var()?, dmin: r.u8()?, key: r.arr()?, exp: r.var()? },
            25 => Cmd::SwapTake { offer: r.arr()?, h: r.arr()?, d: r.u8()?, key: r.arr()?, lock: r.arr()?, vout: r.var()?, t: r.var()? },
            26 => Cmd::SwapCancel { offer: r.arr()? },
            27 => Cmd::App {
                tld: r.str()?, ip: ip(&mut r)?, name: r.str()?, about: r.str()?, version: r.str()?, genre: r.str()?, players: r.str()?,
                play: r.arr()?, cover: r.arr()?, icon: r.arr()?, rights: r.var()?,
            },
            28 => Cmd::NftMint { ticker: r.str()?, grant: r.str()? },
            29 => Cmd::NftSend { ticker: r.str()?, from: r.var()?, last: r.var()?, to: r.addr()? },
            30 => Cmd::NftData { ticker: r.str()?, id: r.var()?, field: r.u8()?, text: r.str()? },
            31 => {
                let (replaces, ticker) = (r.arr()?, r.str()?);
                let what = match r.u8()? {
                    0 => What::Amount(r.var()?),
                    1 => What::Nfts(r.var()?, r.var()?),
                    _ => return Err("an offer sells an amount (0) or NFTs (1)"),
                };
                Cmd::Sell { replaces, ticker, what, price: r.var()?, window: r.u8()? }
            }
            32 => Cmd::SellCancel { offer: r.arr()? },
            33 => Cmd::Accept { offer: r.arr()?, amount: r.var()? },
            34 => Cmd::Pay { accept: r.arr()? },
            35 => Cmd::FolderDelete { tld: r.str()?, ip: ip(&mut r)?, path: r.str()? },
            36 => Cmd::Move { tld: r.str()?, ip: ip(&mut r)?, path: r.str()?, to: r.str()? },
            _ => return Err("unknown command"),
        };
        r.end()?;
        Ok(c)
    }

    /// The payload, marker included
    pub fn encode(&self) -> Vec<u8> {
        use Cmd::*;
        let mut w = Wr::default();
        w.raw(&MARKER).var(self.op());
        match self {
            Activate { text, genesis, fee_addr, prices, mono, message } => {
                w.str(text).raw(genesis).str(fee_addr);
                put_prices(&mut w, prices);
                if let Some(m) = mono {
                    w.raw(m);
                }
                w.raw(message.as_bytes());
            }
            SetFees { fee_addr, prices } => {
                w.str(fee_addr);
                put_prices(&mut w, prices);
            }
            TldClaim { tld, mode, message } => {
                w.str(tld).u8(*mode).str(message);
            }
            TldGive { tld, to } | ListAdd { tld, to } | ListRemove { tld, to } => {
                w.str(tld).addr(to);
            }
            ListClear { tld } => {
                w.str(tld);
            }
            ListMode { tld, mode } => {
                w.str(tld).u8(*mode);
            }
            IpLimit { tld, limit } => {
                w.str(tld).var(*limit);
            }
            IpClaim { tld, ip } => {
                w.str(tld).raw(ip);
            }
            IpGive { tld, ip, to } => {
                w.str(tld).raw(ip).addr(to);
            }
            IpName { tld, ip, name } => {
                w.str(tld).raw(ip).str(name);
            }
            MsgKey { tld, ip, key } => {
                w.str(tld).raw(ip).raw(key);
            }
            Inscribe { mime, name, data } => {
                w.str(mime).str(name).raw(data);
            }
            Part { data } => {
                w.raw(data);
            }
            Meta { next, parts, head } => {
                w.u8(head.is_some() as u8).raw(next).var(parts.len() as u64);
                for p in parts {
                    w.raw(p);
                }
                if let Some((mime, name, sha)) = head {
                    w.str(mime).str(name).raw(sha);
                }
            }
            Folder { tld, ip, path } | FileDelete { tld, ip, path } | FolderDelete { tld, ip, path } => {
                w.str(tld).raw(ip).str(path);
            }
            File { tld, ip, path, id } => {
                w.str(tld).raw(ip).str(path).raw(id);
            }
            PropCreate { tld, ip, kind, name, ticker, supply } => {
                w.str(tld).raw(ip).u8(*kind).str(name).str(ticker);
                if let Some(s) = supply {
                    w.var(*s);
                }
            }
            TokenSend { ticker, amount, to } => {
                w.str(ticker).var(*amount).addr(to);
            }
            Mint { ticker, amount } => {
                w.str(ticker).var(*amount);
            }
            Message { tld, ip, cipher } => {
                w.str(tld).raw(ip).raw(cipher);
            }
            Wallets { set, proofs } => {
                w.var(*set);
                for (coin, addr, sig) in proofs {
                    w.u8(coin.len() as u8).raw(coin.as_bytes()).u8(addr.len() as u8).raw(addr.as_bytes()).raw(sig);
                }
            }
            SwapOffer { x, n, y, m, dmin, key, exp } => {
                w.u8(*x).var(*n).u8(*y).var(*m).u8(*dmin).raw(key).var(*exp);
            }
            SwapTake { offer, h, d, key, lock, vout, t } => {
                w.raw(offer).raw(h).u8(*d).raw(key).raw(lock).var(*vout).var(*t);
            }
            SwapCancel { offer } | SellCancel { offer } => {
                w.raw(offer);
            }
            NftMint { ticker, grant } => {
                w.str(ticker).str(grant);
            }
            NftSend { ticker, from, last, to } => {
                w.str(ticker).var(*from).var(*last).addr(to);
            }
            NftData { ticker, id, field, text } => {
                w.str(ticker).var(*id).u8(*field).str(text);
            }
            Sell { replaces, ticker, what, price, window } => {
                w.raw(replaces).str(ticker);
                match what {
                    What::Amount(a) => w.u8(0).var(*a),
                    What::Nfts(from, last) => w.u8(1).var(*from).var(*last),
                };
                w.var(*price).u8(*window);
            }
            Accept { offer, amount } => {
                w.raw(offer).var(*amount);
            }
            Pay { accept } => {
                w.raw(accept);
            }
            Move { tld, ip, path, to } => {
                w.str(tld).raw(ip).str(path).str(to);
            }
            App { tld, ip, name, about, version, genre, players, play, cover, icon, rights } => {
                w.str(tld).raw(ip).str(name).str(about).str(version).str(genre).str(players).raw(play).raw(cover).raw(icon).var(*rights);
            }
        }
        w.0
    }
}

fn prices(r: &mut Rd) -> R<Prices> {
    let n = r.var()?;
    if n > 255 {
        return Err("too many prices");
    }
    let mut v = Vec::new();
    for _ in 0..n {
        v.push((r.u8()?, r.var()?));
    }
    Ok(v)
}

fn put_prices(w: &mut Wr, p: &Prices) {
    w.var(p.len() as u64);
    for (len, price) in p {
        w.u8(*len).var(*price);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<Cmd> {
        use Cmd::*;
        let t = || "moon".to_string();
        vec![
            Activate { text: "MoonBrix on Kotia activated".into(), genesis: [1; 32], fee_addr: "Kabc".into(), prices: vec![(1, 10), (7, 1)], mono: Some([2; 32]), message: "hi".into() },
            SetFees { fee_addr: "Kxyz".into(), prices: vec![(1, 5)] },
            TldClaim { tld: t(), mode: 1, message: "first".into() },
            TldGive { tld: t(), to: Addr::P2pkh([1; 20]) },
            ListMode { tld: t(), mode: 0 },
            ListAdd { tld: t(), to: Addr::P2sh([2; 20]) },
            ListRemove { tld: t(), to: Addr::P2wpkh([3; 20]) },
            ListClear { tld: t() },
            IpLimit { tld: t(), limit: 3 },
            IpClaim { tld: t(), ip: [1, 2, 3, 4] },
            IpGive { tld: t(), ip: [1, 2, 3, 4], to: Addr::P2wsh([4; 32]) },
            IpName { tld: t(), ip: [1, 2, 3, 4], name: "mono".into() },
            MsgKey { tld: t(), ip: [1, 2, 3, 4], key: [2; 33] },
            Inscribe { mime: "text/plain".into(), name: "a.txt".into(), data: b"hello".to_vec() },
            Part { data: vec![9; 100] },
            Meta { next: [0; 32], parts: vec![[3; 32], [4; 32]], head: None },
            Meta { next: [5; 32], parts: vec![[3; 32]], head: Some(("image/png".into(), "x.png".into(), [6; 32])) },
            Folder { tld: t(), ip: [1, 2, 3, 4], path: "a/b".into() },
            File { tld: t(), ip: [1, 2, 3, 4], path: "a/b/c".into(), id: [7; 32] },
            FileDelete { tld: t(), ip: [1, 2, 3, 4], path: "a/b/c".into() },
            PropCreate { tld: t(), ip: [1, 2, 3, 4], kind: 0, name: "Moon".into(), ticker: "MBX".into(), supply: Some(21_000_000) },
            PropCreate { tld: t(), ip: [1, 2, 3, 4], kind: 1, name: "Mono".into(), ticker: "MONO".into(), supply: None },
            TokenSend { ticker: "MBX".into(), amount: 5, to: Addr::P2tr([5; 32]) },
            Mint { ticker: "MONO".into(), amount: 7 },
            Message { tld: t(), ip: [1, 2, 3, 4], cipher: vec![8; 60] },
            Wallets { set: 2, proofs: vec![("ltc".into(), "ltc1qxyz".into(), [9; 65])] },
            SwapOffer { x: 2, n: 1000, y: 5, m: 2000, dmin: 4, key: [2; 33], exp: 500 },
            SwapTake { offer: [1; 32], h: [2; 32], d: 6, key: [3; 33], lock: [4; 32], vout: 1, t: 77 },
            SwapCancel { offer: [1; 32] },
            App { tld: t(), ip: [1, 2, 3, 4], name: "Moon Run".into(), about: "a game".into(), version: "1.0".into(), genre: "arcade".into(),
                players: "1-4".into(), play: [2; 32], cover: [0; 32], icon: [3; 32], rights: 1 | 2 },
            NftMint { ticker: "ART".into(), grant: "abc".into() },
            NftSend { ticker: "ART".into(), from: 1, last: 300, to: Addr::P2wpkh([6; 20]) },
            NftData { ticker: "ART".into(), id: 7, field: 2, text: "mine".into() },
            Sell { replaces: [0; 32], ticker: "MBX".into(), what: What::Amount(1000), price: 5000, window: 42 },
            Sell { replaces: [1; 32], ticker: "ART".into(), what: What::Nfts(1, 10), price: 5000, window: 255 },
            SellCancel { offer: [1; 32] },
            Accept { offer: [1; 32], amount: 200 },
            Pay { accept: [2; 32] },
            FolderDelete { tld: t(), ip: [1, 2, 3, 4], path: "a/b".into() },
            Move { tld: t(), ip: [1, 2, 3, 4], path: "a/b".into(), to: "c".into() },
        ]
    }

    #[test]
    fn every_command_round_trips_and_numbers_have_no_gaps() {
        let mut ops = Vec::new();
        for c in all() {
            let p = c.encode();
            assert_eq!(&p[..2], b"MB");
            let mono = matches!(c, Cmd::Activate { mono: Some(_), .. });
            assert_eq!(Cmd::parse(&p, mono).unwrap(), c, "{c:?}");
            ops.push(c.op());
        }
        ops.dedup();
        assert_eq!(ops, (0..=36).collect::<Vec<u64>>());
    }

    #[test]
    fn strict_parsing() {
        let p = Cmd::TldGive { tld: "moon".into(), to: Addr::P2pkh([1; 20]) }.encode();
        // a byte too many, a byte too few
        assert!(Cmd::parse(&[p.clone(), vec![0]].concat(), false).is_err());
        assert!(Cmd::parse(&p[..p.len() - 1], false).is_err());
        // the form before 2026-12-25 (no address in the data) is no command
        assert!(Cmd::parse(b"MB\x03\x04moon", false).is_err());
        assert!(Cmd::parse(b"MB\x0a\x04moon\x01\x02\x03\x04", false).is_err());
        assert!(Cmd::parse(b"MB\x14\x03MBX\x05", false).is_err());
        // other marker, unknown command
        assert!(Cmd::parse(b"MC\x03\x04moon", false).is_err());
        assert_eq!(Cmd::parse(b"MB\x25", false), Err("unknown command"));
        // property kinds
        assert!(Cmd::parse(&Wr::default().raw(b"MB").var(19).str("t").raw(&[1, 2, 3, 4]).u8(5).str("n").str("TIC").0, false).is_err());
    }

    /// The page writes the same bytes (admin/web/arcade/moonbrix.js `encode`)
    #[test]
    fn commands_with_an_address_as_bytes() {
        let hex = |c: Cmd| c.encode().iter().map(|b| format!("{b:02x}")).collect::<String>();
        let t = || "moon".to_string();
        assert_eq!(hex(Cmd::TldGive { tld: t(), to: Addr::P2pkh([1; 20]) }), format!("4d4203046d6f6f6e00{}", "01".repeat(20)));
        assert_eq!(hex(Cmd::ListAdd { tld: t(), to: Addr::P2sh([2; 20]) }), format!("4d4205046d6f6f6e01{}", "02".repeat(20)));
        assert_eq!(hex(Cmd::ListRemove { tld: t(), to: Addr::P2wpkh([3; 20]) }), format!("4d4206046d6f6f6e02{}", "03".repeat(20)));
        assert_eq!(hex(Cmd::IpGive { tld: t(), ip: [1, 2, 3, 4], to: Addr::P2wsh([4; 32]) }), format!("4d420a046d6f6f6e0102030403{}", "04".repeat(32)));
        assert_eq!(hex(Cmd::TokenSend { ticker: "MBX".into(), amount: 300, to: Addr::P2tr([5; 32]) }), format!("4d4214034d4258ac0204{}", "05".repeat(32)));
        // the DEX and the NFTs
        assert_eq!(hex(Cmd::NftMint { ticker: "ART".into(), grant: "ab".into() }), "4d421c03415254026162");
        assert_eq!(hex(Cmd::NftSend { ticker: "ART".into(), from: 1, last: 300, to: Addr::P2pkh([1; 20]) }), format!("4d421d0341525401ac0200{}", "01".repeat(20)));
        assert_eq!(hex(Cmd::NftData { ticker: "ART".into(), id: 7, field: 2, text: "x".into() }), "4d421e0341525407020178");
        assert_eq!(hex(Cmd::Sell { replaces: [0; 32], ticker: "MBX".into(), what: What::Amount(300), price: 5, window: 42 }), format!("4d421f{}034d425800ac02052a", "00".repeat(32)));
        assert_eq!(hex(Cmd::Sell { replaces: [1; 32], ticker: "ART".into(), what: What::Nfts(1, 10), price: 5, window: 42 }), format!("4d421f{}0341525401010a052a", "01".repeat(32)));
        assert_eq!(hex(Cmd::Accept { offer: [1; 32], amount: 300 }), format!("4d4221{}ac02", "01".repeat(32)));
        assert_eq!(hex(Cmd::Pay { accept: [2; 32] }), format!("4d4222{}", "02".repeat(32)));
        assert_eq!(hex(Cmd::Move { tld: t(), ip: [1, 2, 3, 4], path: "a".into(), to: "b".into() }), "4d4224046d6f6f6e0102030401610162");
        assert!(Cmd::Sell { replaces: [1; 32], ticker: "ABCDE".into(), what: What::Nfts(u64::MAX, u64::MAX), price: u64::MAX, window: 255 }.encode().len() <= 80);
        // the longest one fits an OP_RETURN of 80 bytes
        assert_eq!(Cmd::IpGive { tld: "a".repeat(32), ip: [1, 2, 3, 4], to: Addr::P2tr([5; 32]) }.encode().len(), 73);
    }

    #[test]
    fn a_command_number_is_one_byte_today() {
        let p = Cmd::SwapCancel { offer: [0; 32] }.encode();
        assert_eq!(&p[..3], &[b'M', b'B', 26]);
        assert_eq!(p.len(), 3 + 32);
    }
}
