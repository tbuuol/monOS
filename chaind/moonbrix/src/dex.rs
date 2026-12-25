//! The DEX (user 2026-12-25): tokens and NFTs against the chain's coin in three steps as OmniLite's (dex.cpp): offer,
//! accept, pay. Without an Exodus address and without locked coins: the payment itself is a command that names the
//! acceptance it pays, so an address can have any number of offers. Only the payment pays someone else.
//!
//! Three balances of a token, as OmniLite: A free (`B ticker addr`, rules.rs), B offered (`b ticker addr`), C reserved
//! by a buyer (`c ticker addr`). B and C stay the seller's and cannot move. NFTs carry the same as the state of their
//! range (nft.rs).
//!
//! A payment is whole or nothing: less than the price of the acceptance moves nothing. An acceptance not paid until the
//! end of block `until` goes back to its offer, or to the seller when the offer is gone.
//!
//! Keys: `o id` an offer; `q ticker id` and `s seller id` offers of a ticker and of a seller; `a id` an acceptance;
//! `u offer buyer` the buyer's open one; `v addr id` acceptances of an address (buyer or seller); `z until id` what ends
//! with a block. What is finished is deleted.

use crate::cmd::{id_hex, Id, What};
use crate::nft;
use crate::rules::{id_from_hex, no, Ctx, Out};
use crate::store::{key, R, St};
use serde_json::{json, Value};

const NONE: Id = [0; 32];

pub fn a_key(tic: &str, addr: &str) -> Vec<u8> {
    key(b'B', &[tic.as_bytes(), addr.as_bytes()])
}
pub fn b_key(tic: &str, addr: &str) -> Vec<u8> {
    key(b'b', &[tic.as_bytes(), addr.as_bytes()])
}
pub fn c_key(tic: &str, addr: &str) -> Vec<u8> {
    key(b'c', &[tic.as_bytes(), addr.as_bytes()])
}
pub fn offer_key(id: &Id) -> Vec<u8> {
    key(b'o', &[id])
}
pub fn accept_key(id: &Id) -> Vec<u8> {
    key(b'a', &[id])
}

fn shift(st: &mut St, from: &[u8], to: &[u8], n: u64) -> R<()> {
    let have = st.u64get(from)?;
    let left = have.checked_sub(n).ok_or("moonbrix: a DEX balance is too low")?;
    st.u64put(from, left)?;
    let sum = st.u64get(to)?.checked_add(n).ok_or("moonbrix: a balance overflows")?;
    st.u64put(to, sum)
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default()
}
fn n(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or(0)
}
fn is_nft(v: &Value) -> bool {
    v["from"].is_u64()
}

/// The state of a range in an offer / in an acceptance
fn offered(id: &str) -> String {
    format!("o{id}")
}
fn reserved(id: &str) -> String {
    format!("a{id}")
}

/// 31. `replaces`: an open offer of the sender that this one takes the place of (zeros: none)
pub fn sell(st: &mut St, c: &Ctx, replaces: &Id, ticker: &str, what: &What, price: u64, window: u8) -> Out {
    if price == 0 || window == 0 {
        return Ok(no("the price and the time to pay are more than 0"));
    }
    let tic = ticker.to_ascii_uppercase();
    let Some(p) = st.jget(&key(b'R', &[tic.as_bytes()]))? else { return Ok(no("no such property")) };
    if (p["kind"].as_u64() == Some(nft::KIND)) != matches!(what, What::Nfts(..)) {
        return Ok(no("an amount for a token, a range of ids for NFTs"));
    }
    let mark = st.mark();
    if *replaces != NONE {
        if let Err(why) = cancel(st, c, replaces)? {
            return Ok(Err(why));
        }
    }
    let id = id_hex(&c.txid);
    let mut o = json!({"id": id, "seller": c.sender, "ticker": tic, "price": price, "window": window, "h": c.h, "open": 0});
    let ok = match what {
        What::Amount(a) => {
            let free = *a > 0 && st.u64get(&a_key(&tic, &c.sender))? >= *a;
            if free {
                shift(st, &a_key(&tic, &c.sender), &b_key(&tic, &c.sender), *a)?;
                o["amount"] = json!(a);
                o["left"] = json!(a);
            }
            free
        }
        What::Nfts(from, to) => {
            let free = nft::holds(st, &tic, *from, *to, &c.sender, "")?;
            if free {
                nft::give(st, &tic, *from, *to, &c.sender, &offered(&id))?;
                o["from"] = json!(from);
                o["to"] = json!(to);
                o["amount"] = json!(to - from + 1);
                o["left"] = o["amount"].clone();
            }
            free
        }
    };
    if !ok {
        // whole or not at all: an offer it would have replaced stands again
        st.back_to(mark)?;
        return Ok(no("the sender does not have that much free"));
    }
    st.jput(&offer_key(&c.txid), &o)?;
    st.put(&key(b'q', &[tic.as_bytes(), &c.txid]), &[])?;
    st.put(&key(b's', &[c.sender.as_bytes(), &c.txid]), &[])?;
    Ok(Ok(()))
}

fn offer_gone(st: &mut St, id: &Id, o: &Value) -> R<()> {
    st.del(&offer_key(id))?;
    st.del(&key(b'q', &[s(o, "ticker").as_bytes(), id]))?;
    st.del(&key(b's', &[s(o, "seller").as_bytes(), id]))
}

/// 32: what no buyer has reserved goes back to the seller; open acceptances can still be paid
pub fn cancel(st: &mut St, c: &Ctx, id: &Id) -> Out {
    let Some(o) = st.jget(&offer_key(id))? else { return Ok(no("no such offer")) };
    if s(&o, "seller") != c.sender {
        return Ok(no("only the seller takes an offer back"));
    }
    if n(&o, "left") > 0 {
        let (tic, seller) = (s(&o, "ticker"), s(&o, "seller"));
        if is_nft(&o) {
            nft::give(st, tic, n(&o, "from"), n(&o, "to"), seller, "")?;
        } else {
            shift(st, &b_key(tic, seller), &a_key(tic, seller), n(&o, "left"))?;
        }
    }
    offer_gone(st, id, &o)?;
    Ok(Ok(()))
}

/// 33: reserves `amount` (or what is left) for the sender; NFTs only as the whole range
pub fn accept(st: &mut St, c: &Ctx, id: &Id, amount: u64) -> Out {
    let Some(mut o) = st.jget(&offer_key(id))? else { return Ok(no("no such offer")) };
    let (tic, seller) = (s(&o, "ticker").to_string(), s(&o, "seller").to_string());
    if seller == c.sender {
        return Ok(no("the seller cannot accept their own offer"));
    }
    let uk = key(b'u', &[id, c.sender.as_bytes()]);
    if st.has(&uk)? {
        return Ok(no("this buyer has an open acceptance of the offer"));
    }
    if amount == 0 {
        return Ok(no("amount is 0"));
    }
    let left = n(&o, "left");
    if left == 0 {
        return Ok(no("everything of the offer is reserved"));
    }
    let nfts = is_nft(&o);
    if nfts && amount != n(&o, "amount") {
        return Ok(no("a range of NFTs is bought whole"));
    }
    let got = amount.min(left);
    let of = n(&o, "amount") as u128;
    // rounded up, never more than the whole price
    let price = (got as u128 * n(&o, "price") as u128).div_ceil(of) as u64;
    let until = c.h.checked_add(n(&o, "window") as u32).ok_or("moonbrix: height")?;
    let aid = id_hex(&c.txid);
    let mut a = json!({"id": aid, "offer": id_hex(id), "seller": seller, "buyer": c.sender, "ticker": tic, "amount": got, "price": price, "h": c.h, "until": until});
    if nfts {
        a["from"] = o["from"].clone();
        a["to"] = o["to"].clone();
        nft::give(st, &tic, n(&o, "from"), n(&o, "to"), &seller, &reserved(&aid))?;
    } else {
        shift(st, &b_key(&tic, &seller), &c_key(&tic, &seller), got)?;
    }
    o["left"] = json!(left - got);
    o["open"] = json!(n(&o, "open") + 1);
    st.jput(&offer_key(id), &o)?;
    st.jput(&accept_key(&c.txid), &a)?;
    st.put(&uk, &c.txid)?;
    for who in [&seller, &c.sender] {
        st.put(&key(b'v', &[who.as_bytes(), &c.txid]), &[])?;
    }
    st.put(&key(b'z', &[&until.to_be_bytes(), &c.txid]), &[])?;
    c.note(json!({"ticker": tic, "amount": got.to_string(), "price": price.to_string(), "until": until}));
    Ok(Ok(()))
}

fn accept_gone(st: &mut St, id: &Id, a: &Value) -> R<()> {
    let offer = id_from_hex(s(a, "offer")).ok_or("moonbrix: acceptance unreadable")?;
    st.del(&accept_key(id))?;
    st.del(&key(b'u', &[&offer, s(a, "buyer").as_bytes()]))?;
    for who in [s(a, "seller"), s(a, "buyer")] {
        st.del(&key(b'v', &[who.as_bytes(), id]))?;
    }
    st.del(&key(b'z', &[&(n(a, "until") as u32).to_be_bytes(), id]))
}

/// 34: the transaction pays the seller at least the price of the acceptance: all of it is the buyer's
pub fn pay(st: &mut St, c: &Ctx, id: &Id) -> Out {
    let Some(a) = st.jget(&accept_key(id))? else { return Ok(no("no such open acceptance (or its time is over)")) };
    if s(&a, "buyer") != c.sender {
        return Ok(no("only the buyer pays the acceptance"));
    }
    let (tic, seller) = (s(&a, "ticker"), s(&a, "seller"));
    if c.paid(seller) < n(&a, "price") {
        return Ok(no("the seller is paid less than the price"));
    }
    if is_nft(&a) {
        nft::give(st, tic, n(&a, "from"), n(&a, "to"), &c.sender, "")?;
    } else {
        shift(st, &c_key(tic, seller), &a_key(tic, &c.sender), n(&a, "amount"))?;
    }
    accept_gone(st, id, &a)?;
    let offer = id_from_hex(s(&a, "offer")).ok_or("moonbrix: acceptance unreadable")?;
    if let Some(mut o) = st.jget(&offer_key(&offer))? {
        o["open"] = json!(n(&o, "open").saturating_sub(1));
        if n(&o, "open") == 0 && n(&o, "left") == 0 {
            offer_gone(st, &offer, &o)?;
        } else {
            st.jput(&offer_key(&offer), &o)?;
        }
    }
    let mut note = json!({"ticker": tic, "seller": seller, "amount": n(&a, "amount").to_string(), "price": n(&a, "price").to_string()});
    if is_nft(&a) {
        note["from"] = a["from"].clone();
        note["to"] = a["to"].clone();
    }
    c.note(note);
    Ok(Ok(()))
}

/// What ends with block `h`
pub fn ending(h: u32) -> Vec<u8> {
    let mut k = key(b'z', &[&h.to_be_bytes()]);
    k.push(0);
    k
}

/// The end of block `h`: acceptances not paid by now
pub fn expire(st: &mut St, h: u32) -> R<()> {
    let pre = ending(h);
    for (k, _) in st.scan(&pre)? {
        let id: Id = k.get(pre.len()..).and_then(|x| x.try_into().ok()).ok_or("moonbrix: key unreadable")?;
        let a = st.jget(&accept_key(&id))?.ok_or("moonbrix: an acceptance is gone")?;
        let (tic, seller, amount) = (s(&a, "ticker"), s(&a, "seller"), n(&a, "amount"));
        let offer = id_from_hex(s(&a, "offer")).ok_or("moonbrix: acceptance unreadable")?;
        let o = st.jget(&offer_key(&offer))?;
        if is_nft(&a) {
            let state = if o.is_some() { offered(s(&a, "offer")) } else { String::new() };
            nft::give(st, tic, n(&a, "from"), n(&a, "to"), seller, &state)?;
        } else {
            let to = if o.is_some() { b_key(tic, seller) } else { a_key(tic, seller) };
            shift(st, &c_key(tic, seller), &to, amount)?;
        }
        if let Some(mut o) = o {
            o["left"] = json!(n(&o, "left") + amount);
            o["open"] = json!(n(&o, "open").saturating_sub(1));
            st.jput(&offer_key(&offer), &o)?;
        }
        accept_gone(st, &id, &a)?;
    }
    Ok(())
}
