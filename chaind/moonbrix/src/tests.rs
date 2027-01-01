//! The rules on a database of their own: every command of the properties, NFTs, DEX and folders, taken and rejected,
//! and blocks taken back.

use crate::cmd::{id_hex, Cmd, Id, What};
use crate::rules::{self, Ctx};
use crate::run::{step, Chain, Lookup};
use crate::store::{St, Store};
use crate::wire::Addr;
use crate::{dex, extract, Net};
use arcade_chain::{Hash256, OutPoint, Tx, TxIn, TxOut};
use serde_json::{json, Value};
use std::cell::RefCell;

struct T {
    net: &'static Net,
    dir: std::path::PathBuf,
    s: Store,
    h: u32,
    n: u32,
}

impl Drop for T {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn who(n: u8) -> Addr {
    Addr::P2pkh([n; 20])
}

fn a(n: u8) -> String {
    chaind_core::addr::address_of(crate::KOTIA.params(), &who(n).script()).unwrap().1
}

const ART: &str = "ART";

impl T {
    fn new(name: &str) -> T {
        let dir = std::env::temp_dir().join(format!("mb-rules-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Store::open(&dir).unwrap();
        let mut w = s.env.write_txn().unwrap();
        let mut st = St::new(&s, &mut w, 1);
        // active, one TLD without a list
        st.jput(b"G", &json!({"owner": a(9), "fee": a(9), "prices": [[1, 0]], "h": 1, "since": 1, "until": 1 + crate::KOTIA.price_blocks})).unwrap();
        s.set_done(&mut w, 1, [1; 32]).unwrap();
        w.commit().unwrap();
        let mut t = T { net: &crate::KOTIA, dir, s, h: 1, n: 0 };
        t.ok(9, Cmd::TldClaim { tld: "moon".into(), mode: 1, message: "".into() });
        for n in 1..=3u8 {
            t.ok(n, Cmd::IpClaim { tld: "moon".into(), ip: [1, 0, 0, n] });
        }
        t
    }

    /// A block with one command (and the end of the block): its id, what became of it, its note
    fn cmd(&mut self, from: u8, c: Cmd, pay: Vec<(u8, u64)>) -> (Id, Result<(), String>, Value) {
        self.n += 1;
        let mut id = [0u8; 32];
        id[..4].copy_from_slice(&self.n.to_be_bytes());
        id[31] = 0xee;
        self.h += 1;
        // through its bytes, as from a block
        let c = Cmd::parse(&c.encode(), true).unwrap();
        let mut w = self.s.env.write_txn().unwrap();
        let mut st = St::new(&self.s, &mut w, self.h);
        let outs = pay.iter().map(|(n, v)| (Some(a(*n)), *v)).collect();
        let ctx = Ctx { net: self.net, h: self.h, pos: 0, time: 0, txid: id, sender: a(from), outs, mono_ok: &|| false, note: RefCell::default() };
        let before = st.mark();
        let r = rules::apply(&mut st, &ctx, &c).unwrap();
        if r.is_err() {
            assert_eq!(st.mark(), before, "a rejected command wrote something: {c:?}");
        }
        dex::expire(&mut st, self.h).unwrap();
        self.s.set_done(&mut w, self.h, [self.h as u8; 32]).unwrap();
        w.commit().unwrap();
        self.sums();
        (id, r, ctx.note.into_inner())
    }

    fn ok(&mut self, from: u8, c: Cmd) -> Id {
        let (id, r, _) = self.cmd(from, c.clone(), vec![]);
        r.unwrap_or_else(|e| panic!("{c:?}: {e}"));
        id
    }

    fn no(&mut self, from: u8, c: Cmd) -> String {
        let old = self.all();
        let (_, r, _) = self.cmd(from, c.clone(), vec![]);
        let e = r.expect_err(&format!("{c:?} was taken"));
        assert!(old == self.all(), "a rejected command changed something: {c:?}");
        e
    }

    /// Blocks without a command
    fn blocks(&mut self, n: u32) {
        for _ in 0..n {
            self.h += 1;
            let mut w = self.s.env.write_txn().unwrap();
            dex::expire(&mut St::new(&self.s, &mut w, self.h), self.h).unwrap();
            self.s.set_done(&mut w, self.h, [self.h as u8; 32]).unwrap();
            w.commit().unwrap();
        }
        self.sums();
    }

    fn back(&mut self, n: u32) {
        for _ in 0..n {
            let mut w = self.s.env.write_txn().unwrap();
            self.s.take_back(&mut w, self.h).unwrap();
            w.commit().unwrap();
            self.h -= 1;
        }
    }

    fn all(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        let r = self.s.env.read_txn().unwrap();
        let v = self.s.t.iter(&r).unwrap().map(|x| x.unwrap()).collect();
        v
    }

    fn rpc(&self, m: &str, p: Value) -> Value {
        crate::rpc::call(&self.s, m, p.as_array().unwrap()).unwrap().unwrap()
    }

    /// [free, offered, reserved]
    fn bal(&self, n: u8, tic: &str) -> [u64; 3] {
        let v = self.rpc("mb_balances", json!([a(n)]));
        let row = v.as_array().unwrap().iter().find(|x| x["ticker"] == tic).cloned().unwrap_or_default();
        ["free", "offered", "reserved"].map(|k| row[k].as_str().map_or(0, |x| x.parse().unwrap()))
    }

    /// Nothing is made or lost: what all hold is each property's supply
    fn sums(&self) {
        for p in self.rpc("mb_properties", json!([])).as_array().unwrap() {
            let held: u64 = self.rpc("mb_holders", json!([p["ticker"]])).as_array().unwrap().iter()
                .flat_map(|x| ["free", "offered", "reserved"].map(|k| x[k].as_str().unwrap().parse::<u64>().unwrap())).sum();
            assert_eq!(held, p["supply"].as_u64().unwrap(), "{p}");
            assert_eq!(p["total"], p["supply"].to_string());
        }
    }

    fn nfts(&self, n: u8) -> Vec<(u64, u64, String)> {
        self.rpc("mb_nfts", json!([a(n)])).as_array().unwrap().iter().map(|x| (x["from"].as_u64().unwrap(), x["to"].as_u64().unwrap(), x["state"].as_str().unwrap().to_string())).collect()
    }

    fn token(&mut self) {
        self.ok(1, Cmd::PropCreate { tld: "moon".into(), ip: [1, 0, 0, 1], kind: 2, name: "Coin".into(), ticker: "COI".into(), supply: Some(1000) });
    }

    /// The property ART of address 1 with `n` NFTs
    fn art(&mut self, n: u64) {
        self.ok(1, Cmd::PropCreate { tld: "moon".into(), ip: [1, 0, 0, 1], kind: 4, name: "Art".into(), ticker: ART.into(), supply: None });
        for i in 1..=n {
            self.ok(1, Cmd::NftMint { ticker: "art".into(), grant: format!("g{i}") });
        }
    }
}

fn sell(amount: u64, price: u64, window: u8) -> Cmd {
    Cmd::Sell { replaces: [0; 32], ticker: "COI".into(), what: What::Amount(amount), price, window }
}

fn sell_nfts(from: u64, to: u64, price: u64, window: u8) -> Cmd {
    Cmd::Sell { replaces: [0; 32], ticker: ART.into(), what: What::Nfts(from, to), price, window }
}

fn send(from: u64, last: u64, to: u8) -> Cmd {
    Cmd::NftSend { ticker: ART.into(), from, last, to: who(to) }
}

#[test]
fn the_prices_end_after_a_year_unless_the_owner_sets_them_again() {
    let year = crate::KOTIA.price_blocks;
    let mut t = T::new("year");
    let fees = |p: Vec<(u8, u64)>| Cmd::SetFees { fee_addr: a(8), prices: p };
    let tld = |s: &str| Cmd::TldClaim { tld: s.into(), mode: 1, message: "".into() };
    let until = |t: &T| t.rpc("mb_status", json!([]))["activation"]["until"].as_u64().unwrap() as u32;
    t.ok(9, fees(vec![(2, 500), (5, 70)]));
    assert_eq!(until(&t), t.h + year);
    // while they hold: only for the price, at the fee address, and no length without a price
    assert_eq!(t.no(1, tld("aa")), "fee not paid");
    assert_eq!(t.no(1, tld("a")), "no price for a TLD of this length");
    assert!(t.cmd(1, tld("bb"), vec![(9, 500)]).1.is_err());
    assert!(t.cmd(1, tld("bb"), vec![(8, 500)]).1.is_ok());
    // nobody else renews, a rejected try changes nothing
    let end = until(&t);
    assert_eq!(t.no(1, fees(vec![(1, 0)])), "only the protocol owner sets the fees");
    assert_eq!(until(&t), end);

    // the last block they hold in, then the first free one: any length
    t.h = end - 2;
    t.blocks(1);
    assert_eq!(t.no(1, tld("aa")), "fee not paid");
    assert_eq!(t.h, end);
    t.ok(1, tld("aa"));
    t.ok(2, tld("a"));
    // what was claimed before stays as it is
    assert_eq!(t.rpc("mb_tld", json!(["bb"]))["owner"], a(1));

    // renewed late: counts from its own block, the price is back; taken back with its block it is gone again
    t.ok(9, fees(vec![(1, 900)]));
    assert_eq!(until(&t), t.h + year);
    assert_eq!(t.no(3, tld("cc")), "fee not paid");
    t.back(2);
    assert_eq!(until(&t), end);
    t.ok(3, tld("cc"));

    // renewed early: a new year from there, nothing is added on top of the old one
    t.ok(9, fees(vec![(1, 900)]));
    let first = until(&t);
    t.blocks(3);
    t.ok(9, fees(vec![(1, 900)]));
    assert_eq!(until(&t), first + 4);
}

#[test]
fn a_year_of_prices_is_about_a_year() {
    for n in [&crate::KOTIA, &crate::BITCOIN, &crate::LITECOIN, &crate::BITCOIN_TEST4, &crate::LITECOIN_TEST4] {
        let days = u64::from(n.price_blocks) * u64::from(n.spacing) / 86_400;
        assert!((335..=366).contains(&days), "{}: {days} days", n.name);
    }
}

#[test]
fn units_are_the_same_everywhere() {
    let mut t = T::new("units");
    t.token();
    let p = t.rpc("mb_property", json!(["coi"]));
    assert_eq!((&p["decimals"], &p["total"], &p["supply"]), (&json!(8), &json!("1000"), &json!(1000)));
    t.ok(1, Cmd::TokenSend { ticker: "COI".into(), amount: 1, to: who(2) });
    assert_eq!((t.bal(1, "COI"), t.bal(2, "COI")), ([999, 0, 0], [1, 0, 0]));
    t.ok(2, Cmd::PropCreate { tld: "moon".into(), ip: [1, 0, 0, 2], kind: 1, name: "Whole".into(), ticker: "WHO".into(), supply: None });
    t.ok(2, Cmd::Mint { ticker: "WHO".into(), amount: 5 });
    assert_eq!(t.rpc("mb_property", json!(["WHO"]))["decimals"], 0);
    // a ticker is one of the chain, whatever the TLD
    t.ok(9, Cmd::TldClaim { tld: "sun".into(), mode: 1, message: "".into() });
    t.ok(3, Cmd::IpClaim { tld: "sun".into(), ip: [1, 0, 0, 1] });
    assert_eq!(t.no(3, Cmd::PropCreate { tld: "sun".into(), ip: [1, 0, 0, 1], kind: 0, name: "Other".into(), ticker: "coi".into(), supply: Some(1) }), "name or ticker is taken");
    // a page after another
    let two = t.rpc("mb_properties", json!([null, 1]));
    assert_eq!((two.as_array().unwrap().len(), &two[0]["ticker"]), (1, &json!("COI")));
    assert_eq!(t.rpc("mb_properties", json!(["COI", 5]))[0]["ticker"], "WHO");
    let h = t.rpc("mb_holders", json!(["COI", null, 1]));
    assert_eq!(h.as_array().unwrap().len(), 1);
    let next = t.rpc("mb_holders", json!(["COI", h[0]["address"], 5]));
    assert_eq!(next.as_array().unwrap().len(), 1);
    assert_ne!(next[0]["address"], h[0]["address"]);
}

#[test]
fn nfts_are_minted_one_by_one_and_sent_as_ranges() {
    let mut t = T::new("nfts");
    t.art(10);
    assert_eq!(t.nfts(1), [(1, 10, "free".into())]);
    assert!(t.no(2, Cmd::NftMint { ticker: ART.into(), grant: "".into() }).contains("owner of the property"));
    assert!(t.no(1, Cmd::NftMint { ticker: ART.into(), grant: "x".repeat(256) }).contains("255"));
    assert!(t.no(1, Cmd::NftMint { ticker: "NOP".into(), grant: "".into() }).contains("no such property"));
    assert!(t.no(1, Cmd::Mint { ticker: ART.into(), amount: 5 }).contains("managed"));
    assert!(t.no(1, Cmd::TokenSend { ticker: ART.into(), amount: 1, to: who(2) }).contains("balance"));
    // out of the middle, and back together
    let whole = t.all();
    t.ok(1, send(4, 6, 2));
    assert_eq!(t.nfts(1), [(1, 3, "free".into()), (7, 10, "free".into())]);
    assert_eq!(t.nfts(2), [(4, 6, "free".into())]);
    assert_eq!(t.bal(1, ART), [7, 0, 0]);
    // one missing breaks the range, nothing moves
    for (s, e) in [(1, 10), (3, 4), (4, 4), (0, 1), (7, 11), (3, 2), (u64::MAX, u64::MAX)] {
        t.no(1, send(s, e, 3));
    }
    assert!(t.no(1, send(1, 1, 1)).contains("the sender"));
    t.ok(2, send(5, 5, 3));
    assert_eq!(t.nfts(2), [(4, 4, "free".into()), (6, 6, "free".into())]);
    t.ok(3, send(5, 5, 2));
    assert_eq!(t.nfts(2), [(4, 6, "free".into())]);
    t.ok(2, send(4, 6, 1));
    assert!(whole == t.all(), "all together again");
    // the next id goes on after the highest, also when the last one is elsewhere
    t.ok(1, send(10, 10, 2));
    t.ok(1, Cmd::NftMint { ticker: ART.into(), grant: "g11".into() });
    assert_eq!(t.nfts(1), [(1, 9, "free".into()), (11, 11, "free".into())]);
    // the property goes with its IP: its new owner mints
    t.ok(1, Cmd::IpGive { tld: "moon".into(), ip: [1, 0, 0, 1], to: who(2) });
    assert!(t.no(1, Cmd::NftMint { ticker: ART.into(), grant: "".into() }).contains("owner"));
    t.ok(2, Cmd::NftMint { ticker: ART.into(), grant: "".into() });
    assert_eq!(t.nfts(2), [(10, 10, "free".into()), (12, 12, "free".into())]);
    // pages of ranges
    assert_eq!(t.rpc("mb_nfts", json!([a(2), "ART", null, 1])).as_array().unwrap().len(), 1);
    assert_eq!(t.rpc("mb_nfts", json!([a(2), "ART", ["ART", 10], 5]))[0]["from"], 12);
    assert_eq!(t.rpc("mb_nfts", json!([a(2), null, ["ART", 10], 5]))[0]["from"], 12);
}

#[test]
fn the_three_texts_of_an_nft() {
    let mut t = T::new("texts");
    t.art(2);
    t.ok(1, send(2, 2, 2));
    let set = |id, field, text: &str| Cmd::NftData { ticker: ART.into(), id, field, text: text.into() };
    t.ok(1, set(2, 1, "from the issuer"));
    t.ok(2, set(2, 2, "mine\n{free}"));
    assert!(t.no(2, set(2, 1, "x")).contains("issuer"));
    assert!(t.no(1, set(2, 2, "x")).contains("holds the NFT"));
    assert!(t.no(1, set(3, 1, "x")).contains("no such NFT"));
    assert!(t.no(1, set(1, 0, "x")).contains("field"));
    assert!(t.no(1, set(1, 1, &"x".repeat(256))).contains("255"));
    let v = t.rpc("mb_nft", json!(["art", 2]));
    assert_eq!(v["data"], json!({"grant": "g2", "issuer": "from the issuer", "holder": "mine\n{free}"}));
    assert_eq!((&v["holder"], &v["state"]), (&json!(a(2)), &json!("free")));
    // sending changes no text; the next holder writes theirs
    t.ok(2, send(2, 2, 3));
    assert_eq!(t.rpc("mb_nft", json!([ART, 2]))["data"], v["data"]);
    t.no(2, set(2, 2, "x"));
    t.ok(3, set(2, 2, ""));
    assert_eq!(t.rpc("mb_nft", json!([ART, 2]))["data"]["holder"], "");
    assert_eq!(t.rpc("mb_nft", json!([ART, 3])), Value::Null);
    // offered: frozen
    t.ok(3, sell_nfts(2, 2, 5, 5));
    assert!(t.no(3, set(2, 2, "x")).contains("free"));
}

#[test]
fn the_dex_with_tokens() {
    let mut t = T::new("dex");
    t.token();
    // two offers of the same token at once
    let o1 = t.ok(1, sell(300, 100, 50));
    let o2 = t.ok(1, sell(400, 1000, 50));
    assert_eq!(t.bal(1, "COI"), [300, 700, 0]);
    // what is offered does not move and is not offered again
    assert!(t.no(1, Cmd::TokenSend { ticker: "COI".into(), amount: 301, to: who(2) }).contains("balance"));
    assert!(t.no(1, sell(301, 1, 5)).contains("free"));
    for bad in [sell(0, 1, 5), sell(1, 0, 5), sell(1, 1, 0)] {
        t.no(1, bad);
    }
    t.no(2, sell(1, 1, 5));
    t.no(1, Cmd::Sell { replaces: [0; 32], ticker: "COI".into(), what: What::Nfts(1, 1), price: 1, window: 1 });
    assert!(t.no(1, Cmd::Accept { offer: o1, amount: 1 }).contains("own offer"));
    assert!(t.no(2, Cmd::Accept { offer: [7; 32], amount: 1 }).contains("no such offer"));
    t.no(2, Cmd::Accept { offer: o1, amount: 0 });
    // a part: its price rounded up (100 * 100 / 300 = 33.3)
    let (a1, r, note) = t.cmd(2, Cmd::Accept { offer: o1, amount: 100 }, vec![]);
    r.unwrap();
    assert_eq!((&note["price"], &note["amount"], &note["until"]), (&json!("34"), &json!("100"), &json!(t.h + 50)));
    assert_eq!(t.bal(1, "COI"), [300, 600, 100]);
    assert!(t.no(2, Cmd::Accept { offer: o1, amount: 1 }).contains("open acceptance"));
    // a third buyer gets what is left of it
    let (a3, _, note) = t.cmd(3, Cmd::Accept { offer: o1, amount: 999 }, vec![]);
    assert_eq!((&note["price"], &note["amount"]), (&json!("67"), &json!("200")));
    // too little, to someone else, or by someone else: nothing moves
    for (from, pay) in [(2, vec![(1, 33)]), (2, vec![(3, 34)]), (2, vec![]), (3, vec![(1, 34)])] {
        let old = t.all();
        assert!(t.cmd(from, Cmd::Pay { accept: a1 }, pay).1.is_err());
        assert!(old == t.all());
    }
    let (_, r, note) = t.cmd(2, Cmd::Pay { accept: a1 }, vec![(1, 20), (1, 14), (2, 500)]);
    r.unwrap();
    assert_eq!((&note["amount"], &note["price"]), (&json!("100"), &json!("34")));
    assert_eq!((t.bal(1, "COI"), t.bal(2, "COI")), ([300, 400, 200], [100, 0, 0]));
    assert!(t.cmd(2, Cmd::Pay { accept: a1 }, vec![(1, 34)]).1.is_err(), "once only");
    // the last one paid: the offer is gone, the other still there
    t.cmd(3, Cmd::Pay { accept: a3 }, vec![(1, 100)]).1.unwrap();
    assert_eq!(t.rpc("mb_offer", json!([id_hex(&o1)])), Value::Null);
    let open = t.rpc("mb_offers", json!(["coi"]));
    assert_eq!((open.as_array().unwrap().len(), &open[0]["id"], &open[0]["left"], &open[0]["decimals"]), (1, &json!(id_hex(&o2)), &json!("400"), &json!(8)));
    assert_eq!(t.rpc("mb_offers", json!([])), open);
    // back to the seller
    assert!(t.no(2, Cmd::SellCancel { offer: o2 }).contains("seller"));
    t.ok(1, Cmd::SellCancel { offer: o2 });
    assert_eq!((t.bal(1, "COI"), t.bal(3, "COI")), ([700, 0, 0], [200, 0, 0]));
    assert!(t.no(1, Cmd::SellCancel { offer: o2 }).contains("no such offer"));
    assert!(t.all().iter().all(|(k, _)| !b"oqsauvzbc".contains(&k[0])), "nothing of what is finished stays");
}

#[test]
fn an_acceptance_ends_with_its_last_block() {
    let mut t = T::new("ends");
    t.token();
    let o = t.ok(1, sell(300, 300, 3));
    let old = t.all();
    let acc = t.ok(2, Cmd::Accept { offer: o, amount: 100 });
    // in the last block it can still be paid
    t.blocks(2);
    assert_eq!(t.bal(1, "COI"), [700, 200, 100]);
    t.cmd(2, Cmd::Pay { accept: acc }, vec![(1, 100)]).1.unwrap();
    t.back(4);
    assert!(old == t.all());
    // after it not: back in the offer
    let acc = t.ok(2, Cmd::Accept { offer: o, amount: 100 });
    t.blocks(3);
    assert!(old == t.all(), "as if never accepted");
    assert!(t.cmd(2, Cmd::Pay { accept: acc }, vec![(1, 100)]).1.unwrap_err().contains("time is over"));
    // the offer taken back meanwhile: can still be paid, else to the seller
    let acc = t.ok(2, Cmd::Accept { offer: o, amount: 100 });
    t.ok(1, Cmd::SellCancel { offer: o });
    assert_eq!(t.bal(1, "COI"), [900, 0, 100]);
    let old = t.all();
    t.cmd(2, Cmd::Pay { accept: acc }, vec![(1, 100)]).1.unwrap();
    assert_eq!((t.bal(1, "COI"), t.bal(2, "COI")), ([900, 0, 0], [100, 0, 0]));
    t.back(1);
    assert!(old == t.all());
    t.blocks(2);
    assert_eq!((t.bal(1, "COI"), t.bal(2, "COI")), ([1000, 0, 0], [0, 0, 0]));
    // blocks taken back: also the end of the acceptance
    t.back(1);
    assert_eq!(t.bal(1, "COI"), [900, 0, 100]);
}

#[test]
fn an_offer_replaces_another_whole_or_not_at_all() {
    let mut t = T::new("replace");
    t.token();
    let o = t.ok(1, sell(800, 300, 3));
    let new = |amount, replaces| Cmd::Sell { replaces, ticker: "COI".into(), what: What::Amount(amount), price: 5, window: 3 };
    // more than there is: the old one stands (`no` compares everything)
    t.no(1, new(1001, o));
    t.no(1, new(500, [9; 32]));
    t.no(2, new(1, o));
    t.ok(2, Cmd::Accept { offer: o, amount: 100 });
    t.no(1, new(901, o));
    let o2 = t.ok(1, new(900, o));
    assert_eq!(t.bal(1, "COI"), [0, 900, 100]);
    // the old acceptance goes to the seller, not into the new offer
    t.blocks(3);
    assert_eq!(t.bal(1, "COI"), [100, 900, 0]);
    assert_eq!(t.rpc("mb_offer", json!([id_hex(&o2)]))["left"], "900");
}

#[test]
fn the_dex_with_nfts() {
    let mut t = T::new("dexnft");
    t.art(10);
    t.no(1, sell_nfts(5, 11, 100, 3));
    t.no(1, sell_nfts(0, 1, 100, 3));
    t.no(1, Cmd::Sell { replaces: [0; 32], ticker: ART.into(), what: What::Amount(1), price: 1, window: 1 });
    let o = t.ok(1, sell_nfts(3, 6, 100, 3));
    let single = t.ok(1, sell_nfts(7, 7, 10, 3));
    assert_eq!(t.nfts(1), [(1, 2, "free".into()), (3, 6, "offered".into()), (7, 7, "offered".into()), (8, 10, "free".into())]);
    // offered ones cannot be sent, nor a range over them
    for (s, e) in [(3, 6), (4, 4), (1, 3), (1, 10)] {
        t.no(1, send(s, e, 2));
    }
    t.no(1, sell_nfts(6, 8, 1, 3));
    // whole only
    assert!(t.no(2, Cmd::Accept { offer: o, amount: 1 }).contains("whole"));
    let old = t.all();
    let acc = t.ok(2, Cmd::Accept { offer: o, amount: 4 });
    assert_eq!(t.bal(1, ART), [5, 1, 4]);
    assert!(t.no(3, Cmd::Accept { offer: o, amount: 4 }).contains("reserved"));
    let v = t.rpc("mb_nft", json!([ART, 4]));
    assert_eq!((&v["holder"], &v["state"], &v["in"]), (&json!(a(1)), &json!("reserved"), &json!(id_hex(&acc))));
    // not paid: offered again
    t.blocks(3);
    assert!(old == t.all());
    let acc = t.ok(2, Cmd::Accept { offer: o, amount: 4 });
    assert!(t.cmd(2, Cmd::Pay { accept: acc }, vec![(1, 99)]).1.is_err());
    t.cmd(2, Cmd::Pay { accept: acc }, vec![(1, 100)]).1.unwrap();
    assert_eq!(t.nfts(2), [(3, 6, "free".into())]);
    assert_eq!(t.rpc("mb_offer", json!([id_hex(&o)])), Value::Null);
    t.ok(2, send(3, 6, 3));
    t.ok(1, Cmd::SellCancel { offer: single });
    assert_eq!(t.nfts(1), [(1, 2, "free".into()), (7, 10, "free".into())]);
    // an acceptance whose offer is taken back meanwhile
    let o = t.ok(1, sell_nfts(1, 2, 100, 2));
    t.ok(2, Cmd::Accept { offer: o, amount: 2 });
    t.ok(1, Cmd::SellCancel { offer: o });
    assert_eq!(t.bal(1, ART), [4, 0, 2]);
    t.blocks(1);
    assert_eq!(t.bal(1, ART), [6, 0, 0]);
}

#[test]
fn prices_do_not_overflow() {
    let mut t = T::new("big");
    t.ok(1, Cmd::PropCreate { tld: "moon".into(), ip: [1, 0, 0, 1], kind: 3, name: "Big".into(), ticker: "COI".into(), supply: None });
    t.ok(1, Cmd::Mint { ticker: "COI".into(), amount: u64::MAX });
    assert!(t.no(1, Cmd::Mint { ticker: "COI".into(), amount: 1 }).contains("overflow"));
    let o = t.ok(1, sell(u64::MAX, u64::MAX, 255));
    let (_, r, note) = t.cmd(2, Cmd::Accept { offer: o, amount: u64::MAX - 1 }, vec![]);
    r.unwrap();
    assert_eq!(note["price"], (u64::MAX - 1).to_string());
    // an amount in text: exact
    assert_eq!(t.rpc("mb_offers", json!(["COI"]))[0]["amount"], u64::MAX.to_string());
    // a price below 1 rounds up to 1
    let mut t = T::new("small");
    t.token();
    let o = t.ok(1, sell(1000, 1, 1));
    assert_eq!(t.cmd(2, Cmd::Accept { offer: o, amount: 1 }, vec![]).2["price"], "1");
}

#[test]
fn folders_go_and_move() {
    let mut t = T::new("folders");
    let ip = [1, 0, 0, 1];
    let tld = || "moon".to_string();
    let dir = |p: &str| Cmd::Folder { tld: tld(), ip, path: p.into() };
    let mv = |p: &str, to: &str| Cmd::Move { tld: tld(), ip, path: p.into(), to: to.into() };
    let del = |p: &str| Cmd::FolderDelete { tld: tld(), ip, path: p.into() };
    let paths = |t: &T| t.rpc("mb_files", json!(["moon", "1.0.0.1"])).as_array().unwrap().iter().map(|x| x["path"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    let id = t.ok(1, Cmd::Inscribe { mime: "text/plain".into(), name: "a".into(), data: b"x".to_vec() });
    for p in ["a", "a/b", "ab", "c"] {
        t.ok(1, dir(p));
    }
    t.ok(1, Cmd::File { tld: tld(), ip, path: "a/b/f".into(), id });
    t.no(2, mv("a", "d"));
    t.no(1, mv("a", "c"));
    t.no(1, mv("a", "a"));
    t.no(1, mv("a", "x/y"));
    t.no(1, mv("nope", "d"));
    t.no(1, mv("a", "a/b/z"));
    t.no(1, mv("a/b/f", "a//f"));
    t.ok(1, mv("a", "c/new"));
    assert_eq!(paths(&t), ["ab", "c", "c/new", "c/new/b", "c/new/b/f"]);
    // a file alone, renamed
    t.ok(1, mv("c/new/b/f", "c/new/b/g"));
    // too long below
    let long = "x".repeat(60);
    t.ok(1, dir(&long));
    let l2 = format!("{long}/{long}");
    t.ok(1, dir(&l2));
    let l3 = format!("{l2}/{long}");
    t.ok(1, dir(&l3));
    let l4 = format!("{l3}/{}", "y".repeat(64));
    t.ok(1, dir(&l4));
    assert!(t.no(1, mv("c", &format!("{l4}/{}", "z".repeat(5)))).contains("255"));
    t.no(1, del("c/new/b/g"));
    t.no(1, del("nope"));
    t.no(2, del("c"));
    let old = t.all();
    t.ok(1, del("c"));
    assert!(!paths(&t).iter().any(|p| p == "c" || p.starts_with("c/")));
    assert!(paths(&t).contains(&"ab".to_string()), "a name that only starts the same stays");
    assert_eq!(t.rpc("mb_inscription", json!([id_hex(&id)]))["size"], 1);
    t.back(1);
    assert!(old == t.all());
}

/// A long run of random commands: nothing is made or lost, a rejected one changes nothing, and taking every block back
/// ends where it began
#[test]
fn random_trades_keep_the_sums_and_go_back() {
    let (mut taken, mut paid) = (0, 0);
    for seed in 1..=20 {
        let (a, b) = random_trades(seed);
        taken += a;
        paid += b;
    }
    assert!(taken > 300 && paid > 100, "{taken} taken, {paid} paid");
}

fn random_trades(seed: u64) -> (u32, u32) {
    let mut t = T::new(&format!("random{seed}"));
    t.token();
    t.art(12);
    for n in 2..=3 {
        t.ok(1, Cmd::TokenSend { ticker: "COI".into(), amount: 200, to: who(n) });
    }
    let start = (t.h, t.all());
    let mut x = 88172645463325252u64 ^ (seed * 0x9e3779b97f4a7c15);
    let mut rnd = |n: u64| {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x % n
    };
    let (mut offers, mut accepts): (Vec<Id>, Vec<(Id, u8, Value)>) = (vec![], vec![]);
    let (mut taken, mut paid) = (0, 0);
    for _ in 0..290 {
        let from = 1 + rnd(3) as u8;
        let some = |v: &[Id], r: u64| v.get(r as usize % v.len().max(1)).copied().unwrap_or([5; 32]);
        let pick = rnd(1 << 20);
        let (c, pay) = match rnd(12) {
            0 | 1 => (sell(1 + rnd(150), 1 + rnd(1000), 1 + rnd(6) as u8), vec![]),
            2 => (Cmd::Sell { replaces: some(&offers, pick), ticker: "COI".into(), what: What::Amount(1 + rnd(150)), price: 7, window: 2 }, vec![]),
            3 => { let s = 1 + rnd(12); (sell_nfts(s, (s + rnd(3)).min(12), 1 + rnd(99), 1 + rnd(6) as u8), vec![]) }
            4 => { let s = 1 + rnd(12); (send(s, (s + rnd(3)).min(12), 1 + rnd(3) as u8), vec![]) }
            5 => (Cmd::SellCancel { offer: some(&offers, pick) }, vec![]),
            6 | 7 => {
                let o = some(&offers, pick);
                let n = t.rpc("mb_offer", json!([id_hex(&o)]))["amount"].as_str().map_or(1, |x| x.parse::<u64>().unwrap());
                (Cmd::Accept { offer: o, amount: if rnd(2) == 0 { n } else { 1 + rnd(n) } }, vec![])
            }
            _ => match accepts.iter().rev().nth(pick as usize % 3) {
                Some((id, _, note)) => (Cmd::Pay { accept: *id }, (1..=3).map(|n| (n, note["price"].as_str().unwrap().parse().unwrap())).collect()),
                None => continue,
            },
        };
        let from = match (&c, accepts.iter().find(|a| matches!(&c, Cmd::Pay { accept } if *accept == a.0))) { (_, Some(a)) => a.1, _ => from };
        let old = t.all();
        let (id, r, note) = t.cmd(from, c.clone(), pay);
        match (&c, r.is_ok()) {
            (Cmd::Sell { .. }, true) => offers.push(id),
            (Cmd::Accept { .. }, true) => { accepts.push((id, from, note)); taken += 1 }
            (Cmd::Pay { .. }, true) => paid += 1,
            (_, false) if t.all().len() == old.len() => {}
            _ => {}
        }
    }
    while t.h > start.0 {
        t.back(1);
    }
    assert!(start.1 == t.all());
    (taken, paid)
}

// ------------------------------------------------------------------ wallet proofs

/// Every chain the wallet page links an address on (the ids of the admin; app.js proofChains takes at most seven of
/// them): its proof holds, for this owner, this chain and this address only
#[test]
fn a_wallet_proof_holds_on_every_chain_the_page_links() {
    let sk = k256::ecdsa::SigningKey::from_bytes(&[7; 32].into()).unwrap();
    let h = arcade_chain::hash::hash160(sk.verifying_key().to_encoded_point(true).as_bytes());
    let proof = |owner: &str, coin: &str, address: &str| -> crate::cmd::Proof {
        let (s, r) = sk.sign_prehash_recoverable(&rules::proof_digest(&rules::proof_message(owner, coin, address))).unwrap();
        let mut sig = [31 + r.to_byte(); 65];
        sig[1..].copy_from_slice(&s.to_bytes());
        (coin.into(), address.into(), sig)
    };
    let pages = ["ltc", "btc", "doge", "main", "dgb", "ltctest", "btctest", "test"];
    let mut own = Vec::new();
    for coin in pages {
        let p = crate::coin_params(coin).unwrap_or_else(|| panic!("{coin}: no such chain"));
        let wpkh = [&[0x00, 20][..], &h].concat();
        let mut scripts = vec![[&[0x76, 0xa9, 20][..], &h, &[0x88, 0xac]].concat()];
        if p.bech32_hrp.is_some() {
            scripts.push([&[0xa9, 20][..], &arcade_chain::hash::hash160(&wpkh), &[0x87]].concat());
            scripts.push(wpkh);
        }
        for s in &scripts {
            let ad = chaind_core::addr::address_of(p, s).unwrap().1;
            let good = proof(&a(1), coin, &ad);
            assert!(rules::proof_ok(&a(1), &good), "{coin} {ad}");
            assert!(!rules::proof_ok(&a(2), &good), "{coin} {ad}: another owner");
            for other in pages.iter().filter(|o| **o != coin) {
                assert!(!rules::proof_ok(&a(1), &(other.to_string(), ad.clone(), good.2)), "{coin} {ad} as {other}");
            }
            assert!(!rules::proof_ok(&a(1), &(coin.into(), chaind_core::addr::address_of(p, &who(9).script()).unwrap().1, good.2)), "{coin}: another address");
        }
        // the page links SegWit where the chain has it, else Legacy
        own.push(proof(&a(1), coin, &chaind_core::addr::address_of(p, scripts.last().unwrap()).unwrap().1));
    }

    // a whole record as "Link now" sends it: seven chains at once
    let mut t = T::new("links");
    let first = own[..7].to_vec();
    t.ok(1, Cmd::Wallets { set: 5, proofs: first.clone() });
    let w = t.rpc("mb_wallets", json!([a(1)]));
    assert_eq!((&w["set"], &w["proofs"]), (&json!(5), &json!(first.iter().map(|(c, x, _)| json!([c, x])).collect::<Vec<_>>())));
    assert_eq!(t.rpc("mb_owner", json!([a(1)]))["wallets"], w);
    // one that does not hold refuses the record, and the old one stays; the number has to rise
    let mut bad = own[1..].to_vec();
    bad[5].2[40] ^= 1;
    assert_eq!(t.no(1, Cmd::Wallets { set: 6, proofs: bad }), "wallet proof 6 does not hold");
    assert_eq!(t.no(1, Cmd::Wallets { set: 5, proofs: own[1..].to_vec() }), "the set number must rise");
    t.ok(1, Cmd::Wallets { set: 6, proofs: own[1..].to_vec() });
    assert_eq!(t.rpc("mb_wallets", json!([a(1)]))["proofs"].as_array().unwrap().last().unwrap()[0], "test");
}

// ------------------------------------------------------------------ whole blocks, a reorg, new rules

struct Fake {
    blocks: Vec<arcade_chain::Block>,
    raw: Vec<Vec<u8>>,
    known: Vec<Tx>,
}

impl Lookup for Fake {
    fn find(&self, txid: &Hash256) -> Result<Option<(u32, Tx)>, String> {
        Ok(self.known.iter().find(|t| t.txid == *txid).map(|t| (1, t.clone())))
    }
}

impl Chain for Fake {
    fn stopping(&self) -> bool { false }
    fn indexed(&self) -> u32 { self.raw.len() as u32 }
    fn block(&self, h: u32) -> Option<Vec<u8>> { self.raw.get(h as usize - 1).cloned() }
    fn id_at(&self, h: u32) -> Option<Hash256> { self.blocks.get(h as usize - 1).map(|b| b.id) }
    fn format(&self) -> &arcade_chain::Format { &crate::BITCOIN_REGTEST.params().format }
    fn say(&self, _: &str) {}
    fn wait(&self, _: std::time::Duration) {}
    fn status(&self, _: u32, _: Option<String>) {}
}

fn raw_tx(inputs: &[(Hash256, u32)], outs: &[(Vec<u8>, u64)]) -> Vec<u8> {
    let mut b = 1u32.to_le_bytes().to_vec();
    b.push(inputs.len() as u8);
    for (id, v) in inputs {
        b.extend(id.0);
        b.extend(v.to_le_bytes());
        b.push(0);
        b.extend([0xff; 4]);
    }
    b.push(outs.len() as u8);
    for (s, v) in outs {
        b.extend(v.to_le_bytes());
        assert!(s.len() < 253);
        b.push(s.len() as u8);
        b.extend(s);
    }
    b.extend([0; 4]);
    b
}

impl Fake {
    fn add(&mut self, salt: u32, txs: Vec<Vec<u8>>) {
        let coinbase = raw_tx(&[(Hash256([0; 32]), u32::MAX)], &[(salt.to_le_bytes().to_vec(), self.raw.len() as u64)]);
        let mut b = vec![0u8; 80];
        b[4..8].copy_from_slice(&(self.raw.len() as u32).to_le_bytes());
        b[8..12].copy_from_slice(&salt.to_le_bytes());
        b.push(1 + txs.len() as u8);
        for t in std::iter::once(coinbase).chain(txs) {
            b.extend(t);
        }
        let block = arcade_chain::Block::parse_with(&b, self.format()).unwrap();
        self.raw.push(b);
        self.blocks.push(block);
    }
}

#[test]
fn blocks_without_commands_end_acceptances_and_new_rules_read_again() {
    let net = &crate::BITCOIN_REGTEST;
    let addr = |n: u8| chaind_core::addr::address_of(net.params(), &who(n).script()).unwrap().1;
    // coins of 1 and 2 to send from
    let coin = |n: u8| Tx { version: 1, time: None, lock_time: 0, txid: Hash256([n; 32]), raw: vec![], hogex: false,
        inputs: vec![TxIn { prevout: OutPoint { txid: Hash256([0; 32]), vout: 0 }, script_sig: vec![], sequence: 0, witness: vec![] }],
        outputs: vec![TxOut { value: 1000, script_pubkey: who(n).script() }] };
    let tx = |n: u8, c: Cmd, pay: &[(u8, u64)]| {
        let mut outs: Vec<(Vec<u8>, u64)> = extract::op_returns(&c.encode(), 200, 1).unwrap().into_iter().map(|s| (s, 0)).collect();
        outs.extend(pay.iter().map(|(n, v)| (who(*n).script(), *v)));
        raw_tx(&[(Hash256([n; 32]), 0)], &outs)
    };
    let mut f = Fake { blocks: vec![], raw: vec![], known: vec![coin(1), coin(2)] };
    f.add(0, vec![]);
    f.add(0, vec![tx(1, Cmd::Activate { text: net.activation_text(), genesis: crate::cmd::id_of(&net.params().genesis_hash()), fee_addr: addr(1), prices: vec![(1, 0)], mono: None, message: "".into() }, &[])]);
    let ip = [1, 0, 0, 1];
    f.add(0, vec![tx(1, Cmd::TldClaim { tld: "moon".into(), mode: 1, message: "".into() }, &[]), tx(1, Cmd::IpClaim { tld: "moon".into(), ip }, &[]),
        tx(1, Cmd::PropCreate { tld: "moon".into(), ip, kind: 0, name: "Coin".into(), ticker: "COI".into(), supply: Some(10) }, &[]), tx(1, sell(10, 50, 2), &[])]);
    let offer = crate::cmd::id_of(&f.blocks[2].txs[4].txid);
    f.add(0, vec![tx(2, Cmd::Accept { offer, amount: 4 }, &[])]);
    let acc = crate::cmd::id_of(&f.blocks[3].txs[1].txid);

    let dir = std::env::temp_dir().join(format!("mb-steps-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let s = Store::open(&dir).unwrap();
    let all = |s: &Store| { let r = s.env.read_txn().unwrap(); let v: Vec<_> = s.t.iter(&r).unwrap().map(|x| x.unwrap()).collect(); v };
    let bal = |s: &Store, n: u8| crate::rpc::call(s, "mb_balances", &[json!(addr(n))]).unwrap().unwrap();
    let go = |s: &Store, f: &Fake| while step(s, net, f).unwrap() {};
    go(&s, &f);
    let b = bal(&s, 1);
    assert_eq!((&b[0]["free"], &b[0]["offered"], &b[0]["reserved"]), (&json!("0"), &json!("6"), &json!("4")), "{b}");
    let ev = crate::rpc::call(&s, "mb_events", &[json!(4)]).unwrap().unwrap();
    assert_eq!((&ev[0]["ok"], &ev[0]["note"]["price"], &ev[0]["note"]["until"]), (&json!(true), &json!("20"), &json!(6)), "{ev}");
    let old = all(&s);

    // two blocks without a command: the acceptance ends with the second
    f.add(0, vec![]);
    go(&s, &f);
    assert_eq!(bal(&s, 1)[0]["reserved"], "4");
    f.add(0, vec![]);
    go(&s, &f);
    assert_eq!((&bal(&s, 1)[0]["offered"], &bal(&s, 1)[0]["reserved"]), (&json!("10"), &json!("0")));
    // a reorg: in the other last block it was paid
    f.raw.truncate(4);
    f.blocks.truncate(4);
    f.add(1, vec![]);
    f.add(1, vec![tx(2, Cmd::Pay { accept: acc }, &[(1, 20)])]);
    go(&s, &f);
    assert_eq!((&bal(&s, 2)[0]["free"], &bal(&s, 1)[0]["offered"]), (&json!("4"), &json!("6")));
    let new = all(&s);

    // a database of older rules reads again from the activation on, and ends the same
    let mut w = s.env.write_txn().unwrap();
    s.meta.delete(&mut w, b"rules").unwrap();
    s.t.put(&mut w, b"Bwrong\0x", &[0; 8]).unwrap();
    w.commit().unwrap();
    go(&s, &f);
    assert!(new == all(&s));
    assert_eq!(s.done(&s.env.read_txn().unwrap()).unwrap().0, 6);
    // and can still go back
    f.raw.truncate(4);
    f.blocks.truncate(4);
    f.add(2, vec![]);
    go(&s, &f);
    let r = s.env.read_txn().unwrap();
    assert_eq!(s.done(&r).unwrap().0, 5);
    drop(r);
    assert!(old == all(&s));
    drop(s);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_sender_finds_what_they_sent() {
    let mut t = T::new("sent");
    let say = |ip: u8, x: u8| Cmd::Message { tld: "moon".into(), ip: [1, 0, 0, ip], cipher: vec![x; 60] };
    let first = t.ok(1, say(2, 7));
    let key = "02".to_string() + &"79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798";
    t.ok(2, Cmd::MsgKey { tld: "moon".into(), ip: [1, 0, 0, 2], key: std::array::from_fn(|i| u8::from_str_radix(&key[2 * i..2 * i + 2], 16).unwrap()) });
    let second = t.ok(1, say(2, 8));
    let h = t.h;
    t.ok(3, say(2, 9));
    let l = t.rpc("mb_sent", json!([a(1)]));
    let ids: Vec<_> = l.as_array().unwrap().iter().map(|x| x["txid"].as_str().unwrap().to_string()).collect();
    assert_eq!(ids, [crate::cmd::id_hex(&second), crate::cmd::id_hex(&first)]);
    assert_eq!((&l[0]["to"], &l[0]["key"], &l[0]["ip"], &l[0]["h"]), (&json!(a(2)), &json!(key), &json!("1.0.0.2"), &json!(h)));
    assert_eq!((&l[0]["cipher"], &l[1]["key"]), (&json!("08".repeat(60)), &Value::Null));
    assert_eq!(t.rpc("mb_sent", json!([a(1), h])).as_array().unwrap().len(), 1);
    assert_eq!(t.rpc("mb_sent", json!([a(2)])), json!([]));
    // the block of the second one goes: so does the row
    t.back(2);
    assert_eq!(t.rpc("mb_sent", json!([a(1)])).as_array().unwrap().len(), 1);
    assert!(t.no(1, say(77, 1)).contains("no such IP"));
}
