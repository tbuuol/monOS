//! What a command does (spec §4–§11). `apply` takes one command of one transaction: Ok = applied whole, Err(reason)
//! = rejected, nothing changed (the caller writes the reason into the event log).
//!
//! Keys of the state (store.rs `key`, parts joined by a 0 byte):
//!   G                      the activation: owner, fee address, prices
//!   T tld                  a TLD: owner, list mode (0 white, 1 black), list, IP limit, message
//!   L tld addr             IPs this address claimed in a TLD it does not own (u64)
//!   I tld ip               an IP: owner, name, message key
//!   N tld name             IP of a name
//!   O addr tld ip          IPs an address owns
//!   F tld ip path          a folder {"dir":1} or a file {"file": id}
//!   D id                   an inscription (single, or the head of a big file)
//!   C id                   the content of a single inscription
//!   P id                   a part: sender length, sender, data
//!   M id                   a list of parts (not the head)
//!   R ticker / Q name      a property / its name
//!   B ticker addr          a balance (u64)
//!   X tld ip h txid        a message
//!   V addr h txid          a message this address sent: where it lies, whose the IP was, the key it was for (rows since 2026-12-31;
//!                          only for reading, no rule asks them)
//!   K addr                 the public key an address last showed
//!   W addr                 an address's wallet proofs
//!   S id / Y addr          a swap offer / an address's open offer
//!   E h n                  the event log of block h
//!   small letters          NFTs (nft.rs) and the DEX (dex.rs); `B` is the free balance, `b` offered, `c` reserved

use crate::cmd::{hash_of, id_hex, Cmd, Id, Prices, Proof};
use crate::store::{key, St};
use crate::{dex, nft};
use crate::wire::{ip_text, Addr};
use crate::Net;
use serde_json::{json, Value};

pub type Rej = Result<(), String>;

pub fn no(why: &str) -> Rej {
    Err(why.to_string())
}

/// What a command needs to know about its transaction
pub struct Ctx<'c> {
    pub net: &'static Net,
    pub h: u32,
    /// the transaction's place in its block (with h: since when an owner holds an IP)
    pub pos: u32,
    pub time: u32,
    pub txid: Id,
    /// the sender's address (spec §2.3)
    pub sender: String,
    /// the outputs: (address, if it pays one; value)
    pub outs: Vec<(Option<String>, u64)>,
    /// Kotia: whether "Mono was here" stands where it should (asked only by an activation)
    pub mono_ok: &'c dyn Fn() -> bool,
    /// what a command came to (an NFT's id, what was reserved), for its line in the event log
    pub note: std::cell::RefCell<Value>,
}

impl Ctx<'_> {
    /// The address a command means (its field `to`), as this chain writes it: one the chain has, and not the sender's own.
    /// The outputs never count here (user 2026-12-25).
    pub fn target(&self, to: &Addr) -> Result<String, String> {
        let (_, a) = chaind_core::addr::address_of(self.net.params(), &to.script()).ok_or("the chain has no such address")?;
        if a == self.sender {
            return Err("the target is the sender".into());
        }
        Ok(a)
    }

    pub fn note(&self, v: Value) {
        *self.note.borrow_mut() = v;
    }

    /// What the transaction pays to `addr`
    pub fn paid(&self, addr: &str) -> u64 {
        self.outs.iter().filter(|(a, _)| a.as_deref() == Some(addr)).fold(0u64, |s, (_, v)| s.saturating_add(*v))
    }
}

/// Whether MoonBrix is active on this chain (its activation is in the state)
pub fn active(st: &St) -> Result<bool, String> {
    st.has(b"G")
}

/// One command. Err(reason): rejected.
pub fn apply(st: &mut St, c: &Ctx, cmd: &Cmd) -> Result<Rej, String> {
    // reads and writes of the store can fail (the disk): that is Err of the outer Result and stops the reader
    Ok(match cmd {
        Cmd::Activate { text, genesis, fee_addr, prices, mono, message } => activate(st, c, text, genesis, fee_addr, prices, mono.as_ref(), message)?,
        Cmd::SetFees { fee_addr, prices } => set_fees(st, c, fee_addr, prices)?,
        Cmd::TldClaim { tld, mode, message } => tld_claim(st, c, tld, *mode, message)?,
        Cmd::TldGive { tld, to } => tld_give(st, c, tld, to)?,
        Cmd::ListMode { tld, mode } => with_tld(st, c, tld, |t, _| {
            if *mode > 1 {
                return no("list mode is 0 (white) or 1 (black)");
            }
            t["mode"] = json!(mode);
            Ok(())
        })?,
        Cmd::ListAdd { tld, to } => {
            let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
            with_tld(st, c, tld, |t, _| {
                let list = t["list"].as_array_mut().expect("list");
                if list.iter().any(|a| a == to.as_str()) {
                    return no("already on the list");
                }
                list.push(json!(to));
                Ok(())
            })?
        }
        Cmd::ListRemove { tld, to } => {
            let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
            with_tld(st, c, tld, |t, _| {
                let list = t["list"].as_array_mut().expect("list");
                let n = list.len();
                list.retain(|a| a != to.as_str());
                if list.len() == n { no("not on the list") } else { Ok(()) }
            })?
        }
        Cmd::ListClear { tld } => with_tld(st, c, tld, |t, _| {
            t["list"] = json!([]);
            Ok(())
        })?,
        Cmd::IpLimit { tld, limit } => with_tld(st, c, tld, |t, _| {
            t["limit"] = json!(limit);
            Ok(())
        })?,
        Cmd::IpClaim { tld, ip } => ip_claim(st, c, tld, *ip)?,
        Cmd::IpGive { tld, ip, to } => ip_give(st, c, tld, *ip, to)?,
        Cmd::IpName { tld, ip, name } => ip_name(st, c, tld, *ip, name)?,
        Cmd::MsgKey { tld, ip, key: k } => {
            if !key_ok(k) {
                return Ok(no("not a public key"));
            }
            with_ip(st, c, tld, *ip, |i| {
                i["key"] = json!(hex(k));
                Ok(())
            })?
        }
        Cmd::Inscribe { mime, name, data } => inscribe(st, c, mime, name, data)?,
        Cmd::Part { data } => {
            let mut v = vec![c.sender.len() as u8];
            v.extend_from_slice(c.sender.as_bytes());
            v.extend_from_slice(data);
            st.put(&key(b'P', &[&c.txid]), &v)?;
            Ok(())
        }
        Cmd::Meta { next, parts, head } => meta(st, c, next, parts, head.as_ref())?,
        Cmd::Folder { tld, ip, path } => folder(st, c, tld, *ip, path)?,
        Cmd::File { tld, ip, path, id } => file(st, c, tld, *ip, path, id)?,
        Cmd::FileDelete { tld, ip, path } => file_delete(st, c, tld, *ip, path)?,
        Cmd::PropCreate { tld, ip, kind, name, ticker, supply } => prop_create(st, c, tld, *ip, *kind, name, ticker, *supply)?,
        Cmd::TokenSend { ticker, amount, to } => token_send(st, c, ticker, *amount, to)?,
        Cmd::Mint { ticker, amount } => mint(st, c, ticker, *amount)?,
        Cmd::Message { tld, ip, cipher } => message(st, c, tld, *ip, cipher)?,
        Cmd::Wallets { set, proofs } => wallets(st, c, *set, proofs)?,
        Cmd::SwapOffer { x, n, y, m, dmin, key: k, exp } => swap_offer(st, c, *x, *n, *y, *m, *dmin, k, *exp)?,
        Cmd::SwapTake { offer, h, d, key: k, lock, vout, t } => swap_take(st, c, offer, h, *d, k, lock, *vout, *t)?,
        Cmd::SwapCancel { offer } => swap_cancel(st, c, offer)?,
        Cmd::App { tld, ip, name, about, version, genre, players, play, cover, icon, rights } => {
            app(st, c, tld, *ip, &AppText { name, about, version, genre, players }, play, cover, icon, *rights)?
        }
        Cmd::NftMint { ticker, grant } => nft::mint(st, c, ticker, grant)?,
        Cmd::NftSend { ticker, from, last, to } => nft::send(st, c, ticker, *from, *last, to)?,
        Cmd::NftData { ticker, id, field, text } => nft::data(st, c, ticker, *id, *field, text)?,
        Cmd::Sell { replaces, ticker, what, price, window } => dex::sell(st, c, replaces, ticker, what, *price, *window)?,
        Cmd::SellCancel { offer } => dex::cancel(st, c, offer)?,
        Cmd::Accept { offer, amount } => dex::accept(st, c, offer, *amount)?,
        Cmd::Pay { accept } => dex::pay(st, c, accept)?,
        Cmd::FolderDelete { tld, ip, path } => folder_delete(st, c, tld, *ip, path)?,
        Cmd::Move { tld, ip, path, to } => move_path(st, c, tld, *ip, path, to)?,
    })
}

pub type Out = Result<Rej, String>;

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn key_ok(k: &[u8; 33]) -> bool {
    (k[0] == 2 || k[0] == 3) && k256::PublicKey::from_sec1_bytes(k).is_ok()
}

// ------------------------------------------------------------------ names

/// A TLD name: 1–32 of a–z 0–9 -, not starting or ending with -; capitals count as small letters
pub fn tld_name(s: &str) -> Option<String> {
    let t = s.to_ascii_lowercase();
    let ok = (1..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && !t.starts_with('-') && !t.ends_with('-');
    ok.then_some(t)
}

/// An IP name: 1–32 of a–z 0–9 - _, capitals as small letters
pub fn ip_name_ok(s: &str) -> Option<String> {
    let t = s.to_ascii_lowercase();
    let ok = (1..=32).contains(&t.len()) && t.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_');
    ok.then_some(t)
}

/// A path in an IP: parts of 1–64 bytes of text without '/' or control characters, at most 255 bytes
fn path_ok(p: &str) -> bool {
    p.len() <= 255 && !p.is_empty() && p.split('/').all(|x| !x.is_empty() && x.len() <= 64 && !x.chars().any(char::is_control))
}

fn text_ok(s: &str, most: usize) -> bool {
    s.len() <= most && !s.chars().any(char::is_control)
}

// ------------------------------------------------------------------ activation, fees

fn prices_ok(p: &Prices) -> bool {
    !p.is_empty() && p.iter().all(|(l, _)| *l >= 1) && p.windows(2).all(|w| w[0].0 < w[1].0)
}

fn addr_ok(c: &Ctx, a: &str) -> bool {
    chaind_core::addr::script_of(c.net.params(), a).is_some()
}

fn prices_json(p: &Prices) -> Value {
    json!(p.iter().map(|(l, v)| json!([l, v])).collect::<Vec<_>>())
}

#[allow(clippy::too_many_arguments)]
fn activate(st: &mut St, c: &Ctx, text: &str, genesis: &Id, fee_addr: &str, prices: &Prices, mono: Option<&Id>, message: &str) -> Out {
    if active(st)? {
        return Ok(no("MoonBrix is already activated on this chain"));
    }
    if text != c.net.activation_text() {
        return Ok(no("not this chain's activation text"));
    }
    if hash_of(genesis) != c.net.params().genesis_hash() {
        return Ok(no("not this chain's genesis block"));
    }
    if !addr_ok(c, fee_addr) {
        return Ok(no("fee address is not an address of this chain"));
    }
    if !prices_ok(prices) {
        return Ok(no("prices: at least one, lengths from 1 and rising"));
    }
    if c.net.mono_ref {
        let want = arcade_chain::Hash256::from_hex(crate::MONO_TXID).expect("hex");
        if mono.map(hash_of) != Some(want) || !(c.mono_ok)() {
            return Ok(no("the activation must point at \"Mono was here\""));
        }
    }
    if !text_ok(message, 10_000) {
        return Ok(no("message holds control characters"));
    }
    st.jput(b"G", &json!({"owner": c.sender, "fee": fee_addr, "prices": prices_json(prices), "since": c.h, "until": c.h + c.net.price_blocks, "h": c.h, "txid": id_hex(&c.txid),
        "message": message, "mono": mono.map(id_hex)}))?;
    Ok(Ok(()))
}

fn set_fees(st: &mut St, c: &Ctx, fee_addr: &str, prices: &Prices) -> Out {
    let Some(mut g) = st.jget(b"G")? else { return Ok(no("not active")) };
    if g["owner"] != c.sender.as_str() {
        return Ok(no("only the protocol owner sets the fees"));
    }
    if !addr_ok(c, fee_addr) {
        return Ok(no("fee address is not an address of this chain"));
    }
    if !prices_ok(prices) {
        return Ok(no("prices: at least one, lengths from 1 and rising"));
    }
    g["fee"] = json!(fee_addr);
    g["prices"] = prices_json(prices);
    g["since"] = json!(c.h);
    g["until"] = json!(c.h + c.net.price_blocks);
    st.jput(b"G", &g)?;
    Ok(Ok(()))
}

/// The price of a TLD of `len` characters in block `h`: the entry with the largest length <= len. The prices hold up to and
/// including block `until`; if the protocol owner has not set them again by then, every TLD is free (user 2026-12-25).
fn price(g: &Value, len: usize, h: u32) -> Option<u64> {
    if g["until"].as_u64().is_some_and(|u| u64::from(h) > u) {
        return Some(0);
    }
    g["prices"].as_array()?.iter().filter_map(|e| Some((e[0].as_u64()?, e[1].as_u64()?))).filter(|(l, _)| *l as usize <= len).max_by_key(|(l, _)| *l).map(|(_, p)| p)
}

// ------------------------------------------------------------------ TLDs

fn tld_claim(st: &mut St, c: &Ctx, tld: &str, mode: u8, message: &str) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("TLD name: 1-32 of a-z 0-9 -")) };
    if mode > 1 {
        return Ok(no("list mode is 0 (white) or 1 (black)"));
    }
    if !text_ok(message, 1000) {
        return Ok(no("message holds control characters"));
    }
    let k = key(b'T', &[t.as_bytes()]);
    if st.has(&k)? {
        return Ok(no("TLD is taken"));
    }
    let g = st.jget(b"G")?.unwrap_or_default();
    let Some(p) = price(&g, t.len(), c.h) else { return Ok(no("no price for a TLD of this length")) };
    let fee = g["fee"].as_str().unwrap_or_default();
    if c.paid(fee) < p {
        return Ok(no("fee not paid"));
    }
    st.jput(&k, &json!({"owner": c.sender, "mode": mode, "list": [], "limit": 1, "message": message, "h": c.h, "txid": id_hex(&c.txid)}))?;
    Ok(Ok(()))
}

fn tld_give(st: &mut St, c: &Ctx, tld: &str, to: &Addr) -> Out {
    let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
    with_tld(st, c, tld, |t, _| {
        t["owner"] = json!(to);
        Ok(())
    })
}

/// Change a TLD the sender owns
fn with_tld(st: &mut St, c: &Ctx, tld: &str, f: impl FnOnce(&mut Value, &str) -> Rej) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let k = key(b'T', &[t.as_bytes()]);
    let Some(mut v) = st.jget(&k)? else { return Ok(no("no such TLD")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the TLD"));
    }
    if let Err(why) = f(&mut v, &t) {
        return Ok(Err(why));
    }
    st.jput(&k, &v)?;
    Ok(Ok(()))
}

// ------------------------------------------------------------------ IPs

fn ip_key(t: &str, ip: [u8; 4]) -> Vec<u8> {
    key(b'I', &[t.as_bytes(), &ip])
}

fn own_key(addr: &str, t: &str, ip: [u8; 4]) -> Vec<u8> {
    key(b'O', &[addr.as_bytes(), t.as_bytes(), &ip])
}

fn ip_claim(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4]) -> Out {
    if ip == [0; 4] || ip == [255; 4] {
        return Ok(no("0.0.0.0 and 255.255.255.255 cannot be claimed"));
    }
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let Some(tv) = st.jget(&key(b'T', &[t.as_bytes()]))? else { return Ok(no("no such TLD")) };
    let ik = ip_key(&t, ip);
    if st.has(&ik)? {
        return Ok(no("IP is taken"));
    }
    if tv["owner"] != c.sender.as_str() {
        let listed = tv["list"].as_array().is_some_and(|l| l.iter().any(|a| a == c.sender.as_str()));
        let allowed = if tv["mode"] == 0 { listed } else { !listed };
        if !allowed {
            return Ok(no("the TLD's list does not allow this address"));
        }
        let lk = key(b'L', &[t.as_bytes(), c.sender.as_bytes()]);
        let n = st.u64get(&lk)?;
        if n >= tv["limit"].as_u64().unwrap_or(0) {
            return Ok(no("the TLD's IP limit for this address is reached"));
        }
        st.u64put(&lk, n + 1)?;
    }
    st.jput(&ik, &json!({"owner": c.sender, "name": "", "key": null, "h": c.h, "txid": id_hex(&c.txid), "since": [c.h, c.pos]}))?;
    st.put(&own_key(&c.sender, &t, ip), &[])?;
    Ok(Ok(()))
}

/// Change an IP the sender owns
fn with_ip(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], f: impl FnOnce(&mut Value) -> Rej) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let k = ip_key(&t, ip);
    let Some(mut v) = st.jget(&k)? else { return Ok(no("no such IP")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the IP"));
    }
    if let Err(why) = f(&mut v) {
        return Ok(Err(why));
    }
    st.jput(&k, &v)?;
    Ok(Ok(()))
}

fn ip_give(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], to: &Addr) -> Out {
    let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let r = with_ip(st, c, tld, ip, |v| {
        v["owner"] = json!(to);
        // held since this command (the shown name of an address is its IP held the longest, user 2026-12-19)
        v["since"] = json!([c.h, c.pos]);
        // the old owner's message key must not read the new owner's messages
        v["key"] = Value::Null;
        Ok(())
    })?;
    if r.is_ok() {
        st.del(&own_key(&c.sender, &t, ip))?;
        st.put(&own_key(&to, &t, ip), &[])?;
    }
    Ok(r)
}

fn ip_name(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], name: &str) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let new = if name.is_empty() {
        None
    } else {
        match ip_name_ok(name) {
            Some(n) => Some(n),
            None => return Ok(no("IP name: 1-32 of a-z 0-9 - _")),
        }
    };
    if let Some(n) = &new {
        if let Some(at) = st.get(&key(b'N', &[t.as_bytes(), n.as_bytes()]))? {
            if at != ip {
                return Ok(no("the name is taken in this TLD"));
            }
        }
    }
    let mut old = String::new();
    let r = with_ip(st, c, tld, ip, |v| {
        old = v["name"].as_str().unwrap_or_default().to_string();
        v["name"] = json!(new.clone().unwrap_or_default());
        Ok(())
    })?;
    if r.is_ok() {
        if !old.is_empty() {
            st.del(&key(b'N', &[t.as_bytes(), old.as_bytes()]))?;
        }
        if let Some(n) = new {
            st.put(&key(b'N', &[t.as_bytes(), n.as_bytes()]), &ip)?;
        }
    }
    Ok(r)
}

/// Whether an address owns at least one IP
fn owns_an_ip(st: &St, addr: &str) -> Result<bool, String> {
    let mut pre = vec![b'O'];
    pre.extend_from_slice(addr.as_bytes());
    pre.push(0);
    Ok(!st.scan(&pre)?.is_empty())
}

// ------------------------------------------------------------------ inscriptions, files

fn inscribe(st: &mut St, c: &Ctx, mime: &str, name: &str, data: &[u8]) -> Out {
    if !text_ok(mime, 255) || !text_ok(name, 255) {
        return Ok(no("type and name: at most 255 bytes of text"));
    }
    use sha2::{Digest, Sha256};
    let sha: [u8; 32] = Sha256::digest(data).into();
    st.jput(&key(b'D', &[&c.txid]), &json!({"mime": mime, "name": name, "size": data.len(), "sha": hex(&sha), "sender": c.sender,
        "h": c.h, "kind": "single"}))?;
    st.put(&key(b'C', &[&c.txid]), data)?;
    Ok(Ok(()))
}

/// A part's sender and data
pub fn part_of(v: &[u8]) -> Option<(&str, &[u8])> {
    let n = *v.first()? as usize;
    Some((std::str::from_utf8(v.get(1..1 + n)?).ok()?, &v[1 + n..]))
}

fn meta(st: &mut St, c: &Ctx, next: &Id, parts: &[Id], head: Option<&(String, String, [u8; 32])>) -> Out {
    let parts_hex: Vec<String> = parts.iter().map(id_hex).collect();
    let Some((mime, name, sha)) = head else {
        st.jput(&key(b'M', &[&c.txid]), &json!({"sender": c.sender, "next": id_hex(next), "parts": parts_hex, "h": c.h}))?;
        return Ok(Ok(()));
    };
    if !text_ok(mime, 255) || !text_ok(name, 255) {
        return Ok(no("type and name: at most 255 bytes of text"));
    }
    // the whole file: the head's parts, then each list over next, all from the sender
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    let mut size: u64 = 0;
    let mut lists = 0u32;
    let mut todo: Vec<Id> = parts.to_vec();
    let mut nxt = *next;
    let mut seen = std::collections::HashSet::new();
    loop {
        for p in &todo {
            let Some(v) = st.get(&key(b'P', &[p]))? else { return Ok(no("a part is missing")) };
            let Some((who, data)) = part_of(&v) else { return Ok(no("a part is unreadable")) };
            if who != c.sender {
                return Ok(no("a part is from another sender"));
            }
            hasher.update(data);
            size += data.len() as u64;
        }
        if nxt == [0; 32] {
            break;
        }
        if !seen.insert(nxt) {
            return Ok(no("the lists go round in a circle"));
        }
        let Some(l) = st.jget(&key(b'M', &[&nxt]))? else { return Ok(no("a list is missing")) };
        if l["sender"] != c.sender.as_str() {
            return Ok(no("a list is from another sender"));
        }
        lists += 1;
        todo = l["parts"].as_array().map(|a| a.iter().filter_map(|x| id_from_hex(x.as_str()?)).collect()).unwrap_or_default();
        nxt = l["next"].as_str().and_then(id_from_hex).unwrap_or([0; 32]);
    }
    let got: [u8; 32] = hasher.finalize().into();
    if got != *sha {
        return Ok(no("the file's SHA-256 does not match"));
    }
    st.jput(&key(b'D', &[&c.txid]), &json!({"mime": mime, "name": name, "size": size, "sha": hex(sha), "sender": c.sender, "h": c.h,
        "kind": "file", "parts": parts_hex, "next": id_hex(next), "lists": lists + 1}))?;
    Ok(Ok(()))
}

pub fn id_from_hex(s: &str) -> Option<Id> {
    if s.len() != 64 {
        return None;
    }
    let mut v = [0u8; 32];
    for (i, b) in v.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(v)
}

fn file_key(t: &str, ip: [u8; 4], path: &str) -> Vec<u8> {
    key(b'F', &[t.as_bytes(), &ip, path.as_bytes()])
}

/// The IP must be the sender's, the path good, its folder there and the path itself free
fn place(st: &St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str) -> Result<Result<String, String>, String> {
    let Some(t) = tld_name(tld) else { return Ok(Err("no such TLD".into())) };
    let Some(v) = st.jget(&ip_key(&t, ip))? else { return Ok(Err("no such IP".into())) };
    if v["owner"] != c.sender.as_str() {
        return Ok(Err("the sender does not own the IP".into()));
    }
    if !path_ok(path) {
        return Ok(Err("path: parts of 1-64 bytes, no '/' at the ends".into()));
    }
    if let Some((parent, _)) = path.rsplit_once('/') {
        if st.jget(&file_key(&t, ip, parent))?.is_none_or(|p| p["dir"] != 1) {
            return Ok(Err("the folder does not exist".into()));
        }
    }
    if st.has(&file_key(&t, ip, path))? {
        return Ok(Err("the path is taken".into()));
    }
    Ok(Ok(t))
}

fn folder(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str) -> Out {
    let t = match place(st, c, tld, ip, path)? {
        Ok(t) => t,
        Err(why) => return Ok(Err(why)),
    };
    st.jput(&file_key(&t, ip, path), &json!({"dir": 1}))?;
    Ok(Ok(()))
}

fn file(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str, id: &Id) -> Out {
    let t = match place(st, c, tld, ip, path)? {
        Ok(t) => t,
        Err(why) => return Ok(Err(why)),
    };
    // a pointer only: the inscription may be anyone's
    if !st.has(&key(b'D', &[id]))? {
        return Ok(no("no such inscription"));
    }
    st.jput(&file_key(&t, ip, path), &json!({"file": id_hex(id)}))?;
    Ok(Ok(()))
}

fn file_delete(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let Some(v) = st.jget(&ip_key(&t, ip))? else { return Ok(no("no such IP")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the IP"));
    }
    let k = file_key(&t, ip, path);
    if st.jget(&k)?.is_none_or(|f| f["file"].is_null()) {
        return Ok(no("no such file"));
    }
    st.del(&k)?;
    Ok(Ok(()))
}

/// 35: a folder with everything in it (pointers only, the inscriptions stay)
fn folder_delete(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let Some(v) = st.jget(&ip_key(&t, ip))? else { return Ok(no("no such IP")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the IP"));
    }
    let k = file_key(&t, ip, path);
    if st.jget(&k)?.is_none_or(|f| f["dir"] != 1) {
        return Ok(no("no such folder"));
    }
    for (x, _) in st.scan(&file_key(&t, ip, &format!("{path}/")))? {
        st.del(&x)?;
    }
    st.del(&k)?;
    Ok(Ok(()))
}

/// 36: a file or a folder with everything in it to a free path of the same IP (renames too)
fn move_path(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], path: &str, to: &str) -> Out {
    let t = match place(st, c, tld, ip, to)? {
        Ok(t) => t,
        Err(why) => return Ok(Err(why)),
    };
    let k = file_key(&t, ip, path);
    let Some(what) = st.get(&k)? else { return Ok(no("no such file or folder")) };
    let inside = format!("{path}/");
    if to.starts_with(&inside) {
        return Ok(no("a folder cannot go into itself"));
    }
    let from = file_key(&t, ip, &inside);
    let rows = st.scan(&from)?;
    // the longest path below it must still be one
    if rows.iter().any(|(x, _)| to.len() + 1 + (x.len() - from.len()) > 255) {
        return Ok(no("a path in the folder would be longer than 255 bytes"));
    }
    st.del(&k)?;
    st.put(&file_key(&t, ip, to), &what)?;
    let new = file_key(&t, ip, &format!("{to}/"));
    for (x, v) in rows {
        st.del(&x)?;
        st.put(&[&new, &x[from.len()..]].concat(), &v)?;
    }
    Ok(Ok(()))
}

// ------------------------------------------------------------------ properties

#[allow(clippy::too_many_arguments)]
fn prop_create(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], kind: u8, name: &str, ticker: &str, supply: Option<u64>) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let Some(v) = st.jget(&ip_key(&t, ip))? else { return Ok(no("no such IP")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the IP"));
    }
    let tic = ticker.to_ascii_uppercase();
    if !(3..=5).contains(&tic.len()) || !tic.bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit()) {
        return Ok(no("ticker: 3-5 of A-Z 0-9"));
    }
    if name.is_empty() || !text_ok(name, 64) {
        return Ok(no("name: 1-64 bytes of text"));
    }
    let nk = key(b'Q', &[name.to_lowercase().as_bytes()]);
    let rk = key(b'R', &[tic.as_bytes()]);
    if st.has(&rk)? || st.has(&nk)? {
        return Ok(no("name or ticker is taken"));
    }
    let s = supply.unwrap_or(0);
    if supply.is_some() && s == 0 {
        return Ok(no("a fixed supply is more than 0"));
    }
    // the property belongs to the IP (user 2026-12-19): whoever owns the IP manages it; the creator is only noted
    st.jput(&rk, &json!({"ticker": tic, "name": name, "kind": kind, "creator": c.sender, "tld": t, "ip": ip_text(ip), "supply": s,
        "h": c.h, "txid": id_hex(&c.txid)}))?;
    st.put(&nk, tic.as_bytes())?;
    st.put(&key(b'U', &[t.as_bytes(), &ip, tic.as_bytes()]), &[])?;
    if s > 0 {
        st.u64put(&key(b'B', &[tic.as_bytes(), c.sender.as_bytes()]), s)?;
    }
    Ok(Ok(()))
}

fn token_send(st: &mut St, c: &Ctx, ticker: &str, amount: u64, to: &Addr) -> Out {
    let to = match c.target(to) { Ok(a) => a, Err(why) => return Ok(Err(why)) };
    let tic = ticker.to_ascii_uppercase();
    if !st.has(&key(b'R', &[tic.as_bytes()]))? {
        return Ok(no("no such property"));
    }
    if amount == 0 {
        return Ok(no("amount is 0"));
    }
    let fk = key(b'B', &[tic.as_bytes(), c.sender.as_bytes()]);
    let tk = key(b'B', &[tic.as_bytes(), to.as_bytes()]);
    let have = st.u64get(&fk)?;
    if have < amount {
        return Ok(no("balance too low"));
    }
    let theirs = st.u64get(&tk)?;
    let Some(sum) = theirs.checked_add(amount) else { return Ok(no("balance would overflow")) };
    st.u64put(&fk, have - amount)?;
    st.u64put(&tk, sum)?;
    Ok(Ok(()))
}

fn mint(st: &mut St, c: &Ctx, ticker: &str, amount: u64) -> Out {
    let tic = ticker.to_ascii_uppercase();
    let rk = key(b'R', &[tic.as_bytes()]);
    let Some(mut p) = st.jget(&rk)? else { return Ok(no("no such property")) };
    if !holds_ip_of(st, &p, &c.sender)? {
        return Ok(no("only the owner of the property's IP mints"));
    }
    if !(p["kind"] == 1 || p["kind"] == 3) {
        return Ok(no("only a managed property is minted"));
    }
    if amount == 0 {
        return Ok(no("amount is 0"));
    }
    let Some(supply) = p["supply"].as_u64().unwrap_or(0).checked_add(amount) else { return Ok(no("supply would overflow")) };
    let bk = key(b'B', &[tic.as_bytes(), c.sender.as_bytes()]);
    let Some(b) = st.u64get(&bk)?.checked_add(amount) else { return Ok(no("balance would overflow")) };
    p["supply"] = json!(supply);
    st.jput(&rk, &p)?;
    st.u64put(&bk, b)?;
    Ok(Ok(()))
}

/// Does `addr` own the IP a record names ("tld", "ip" as text)?
pub fn holds_ip_of(st: &St, rec: &Value, addr: &str) -> Result<bool, String> {
    let (Some(t), Some(ip)) = (rec["tld"].as_str(), rec["ip"].as_str().and_then(crate::wire::ip_parse)) else { return Ok(false) };
    Ok(st.jget(&ip_key(t, ip))?.is_some_and(|v| v["owner"] == addr))
}

// ------------------------------------------------------------------ apps (27)

pub struct AppText<'a> {
    pub name: &'a str,
    pub about: &'a str,
    pub version: &'a str,
    pub genre: &'a str,
    pub players: &'a str,
}

/// An app on an IP (user 2026-12-19): the sender owns the IP; the play page is an inscription of the sender; cover and
/// icon (if any) are images. The same name on the same IP again replaces the app (no old versions are kept).
#[allow(clippy::too_many_arguments)]
fn app(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], x: &AppText, play: &Id, cover: &Id, icon: &Id, rights: u64) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    let Some(v) = st.jget(&ip_key(&t, ip))? else { return Ok(no("no such IP")) };
    if v["owner"] != c.sender.as_str() {
        return Ok(no("the sender does not own the IP"));
    }
    if x.name.trim().is_empty() || !text_ok(x.name, 60) || !text_ok(x.about, 280) || !text_ok(x.version, 20) || !text_ok(x.genre, 24) || !text_ok(x.players, 20) {
        return Ok(no("app texts: name 1-60, description 280, version 20, genre 24, players 20 bytes"));
    }
    let all: u64 = crate::cmd::APP_RIGHTS.iter().map(|r| r.0).sum();
    if rights & !all != 0 {
        return Ok(no("unknown app right"));
    }
    match st.jget(&key(b'D', &[play]))? {
        Some(p) if p["sender"] == c.sender.as_str() => {}
        Some(_) => return Ok(no("the play page is another sender's inscription")),
        None => return Ok(no("no such play page")),
    }
    for (what, id) in [("cover", cover), ("icon", icon)] {
        if *id == [0; 32] {
            continue;
        }
        let Some(d) = st.jget(&key(b'D', &[id]))? else { return Ok(Err(format!("no such {what}"))) };
        if !d["mime"].as_str().is_some_and(|m| m.to_ascii_lowercase().starts_with("image/")) {
            return Ok(Err(format!("the {what} is not an image")));
        }
    }
    let shown = |id: &Id| if *id == [0; 32] { Value::Null } else { json!(id_hex(id)) };
    let list: Vec<&str> = crate::cmd::APP_RIGHTS.iter().filter(|r| rights & r.0 != 0).map(|r| r.1).collect();
    st.jput(&key(b'A', &[t.as_bytes(), &ip, x.name.trim().to_lowercase().as_bytes()]), &json!({
        "tld": t, "ip": ip_text(ip), "name": x.name.trim(), "about": x.about, "version": x.version, "genre": x.genre, "players": x.players,
        "play": id_hex(play), "cover": shown(cover), "icon": shown(icon), "rights": list, "sender": c.sender, "h": c.h, "txid": id_hex(&c.txid)}))?;
    Ok(Ok(()))
}

// ------------------------------------------------------------------ messages, wallet proofs

fn message(st: &mut St, c: &Ctx, tld: &str, ip: [u8; 4], cipher: &[u8]) -> Out {
    let Some(t) = tld_name(tld) else { return Ok(no("no such TLD")) };
    if !st.has(&ip_key(&t, ip))? {
        return Ok(no("no such IP"));
    }
    if cipher.is_empty() {
        return Ok(no("empty message"));
    }
    let k = key(b'X', &[t.as_bytes(), &ip, &c.h.to_be_bytes(), &c.txid]);
    st.jput(&k, &json!({"from": c.sender, "txid": id_hex(&c.txid), "h": c.h, "time": c.time, "cipher": hex(cipher)}))?;
    // for the sender: on another device their page finds it again and opens it (moonbrix.js openOwn)
    let i = st.jget(&ip_key(&t, ip))?.unwrap_or_default();
    let owner = i["owner"].as_str().unwrap_or_default();
    let to = match i["key"].as_str() {
        Some(k) => Some(k.to_string()),
        None => st.get(&key(b'K', &[owner.as_bytes()]))?.map(|k| hex(&k)),
    };
    st.jput(&key(b'V', &[c.sender.as_bytes(), &c.h.to_be_bytes(), &c.txid]), &json!({"tld": t, "ip": ip_text(ip), "to": owner, "key": to}))?;
    Ok(Ok(()))
}

/// The signmessage magic of MoonBrix wallet proofs (user 2026-12-18)
pub const WALLET_MAGIC: &str = "MoonBrix Signed Message:\n";

pub fn proof_message(owner: &str, coin: &str, address: &str) -> String {
    format!("{owner} {coin} {address}")
}

pub fn proof_digest(message: &str) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut m = Vec::new();
    for b in [WALLET_MAGIC.as_bytes(), message.as_bytes()] {
        let mut w = crate::wire::Wr::default();
        // Core's CompactSize; both below 253 bytes in practice, longer ones in its 3-byte form
        if b.len() < 253 {
            w.u8(b.len() as u8);
        } else {
            w.u8(253).raw(&(b.len() as u16).to_le_bytes());
        }
        m.extend(w.0);
        m.extend_from_slice(b);
    }
    Sha256::digest(Sha256::digest(&m)).into()
}

/// The key behind a 65-byte signature (header 27..34) and whether it is the compressed one
pub fn recover(digest: &[u8; 32], sig: &[u8; 65]) -> Option<(Vec<u8>, bool)> {
    use k256::ecdsa::{RecoveryId, Signature, VerifyingKey};
    if !(27..=34).contains(&sig[0]) {
        return None;
    }
    let compressed = sig[0] >= 31;
    let mut rec = (sig[0] - 27) & 3;
    let mut s = Signature::from_slice(&sig[1..]).ok()?;
    if let Some(n) = s.normalize_s() {
        s = n;
        rec ^= 1;
    }
    let vk = VerifyingKey::recover_from_prehash(digest, &s, RecoveryId::from_byte(rec)?).ok()?;
    Some((vk.to_encoded_point(compressed).as_bytes().to_vec(), compressed))
}

/// A proof is good: its coin is known and the key its signature gives pays to its address there (P2PKH, P2WPKH or
/// P2SH-P2WPKH)
pub fn proof_ok(owner: &str, p: &Proof) -> bool {
    let (coin, address, sig) = p;
    let Some(params) = crate::coin_params(coin) else { return false };
    let Some(want) = chaind_core::addr::script_of(params, address) else { return false };
    let Some((pk, compressed)) = recover(&proof_digest(&proof_message(owner, coin, address)), sig) else { return false };
    let h = arcade_chain::hash::hash160(&pk);
    let mut ok = want == [&[0x76, 0xa9, 20][..], &h, &[0x88, 0xac]].concat();
    if compressed {
        let wpkh = [&[0x00, 20][..], &h].concat();
        let nested = arcade_chain::hash::hash160(&wpkh);
        ok = ok || want == wpkh || want == [&[0xa9, 20][..], &nested, &[0x87]].concat();
    }
    ok
}

fn wallets(st: &mut St, c: &Ctx, set: u64, proofs: &[Proof]) -> Out {
    let k = key(b'W', &[c.sender.as_bytes()]);
    let old = st.jget(&k)?.and_then(|v| v["set"].as_u64());
    if old.is_some_and(|o| set <= o) {
        return Ok(no("the set number must rise"));
    }
    if let Some(i) = proofs.iter().position(|p| !proof_ok(&c.sender, p)) {
        return Ok(Err(format!("wallet proof {} does not hold", i + 1)));
    }
    let list: Vec<Value> = proofs.iter().map(|(coin, a, _)| json!([coin, a])).collect();
    st.jput(&k, &json!({"set": set, "proofs": list, "h": c.h}))?;
    Ok(Ok(()))
}

// ------------------------------------------------------------------ swap offers (as the ARCADE ledger's)

/// Chains a swap names (ids as the admin's swaps.rs)
pub fn swap_chain(id: u8) -> Option<&'static str> {
    match id {
        1 => Some("arctest"),
        2 => Some("ltctest"),
        3 => Some("btctest"),
        4 => Some("pep"),
        5 => Some("kot"),
        6 => Some("ltc"),
        7 => Some("btc"),
        8 => Some("peptest"),
        _ => None,
    }
}

/// Lock times a maker and a taker give (hours)
pub const D_MIN: u8 = 2;
pub const D_MAX: u8 = 48;

#[allow(clippy::too_many_arguments)]
fn swap_offer(st: &mut St, c: &Ctx, x: u8, n: u64, y: u8, m: u64, dmin: u8, k: &[u8; 33], exp: u64) -> Out {
    if !owns_an_ip(st, &c.sender)? {
        return Ok(no("a swap offer needs an IP"));
    }
    let valid_max = (7 * 86_400 / c.net.spacing as u64) + 100;
    let ok = swap_chain(x).is_some() && swap_chain(y).is_some() && x != y && n > 0 && m > 0 && (D_MIN..=D_MAX).contains(&dmin) && key_ok(k)
        && exp > c.h as u64 && exp <= c.h as u64 + valid_max;
    if !ok {
        return Ok(no("swap offer out of bounds"));
    }
    let yk = key(b'Y', &[c.sender.as_bytes()]);
    if let Some(open) = st.get(&yk)? {
        if let Some(o) = st.jget(&key(b'S', &[&open]))? {
            if o["state"] == "open" && o["exp"].as_u64().unwrap_or(0) > c.h as u64 {
                return Ok(no("one open swap offer per maker"));
            }
        }
    }
    st.jput(&key(b'S', &[&c.txid]), &json!({"id": id_hex(&c.txid), "maker": c.sender, "x": x, "n": n, "y": y, "m": m, "dmin": dmin,
        "pub": hex(k), "exp": exp, "state": "open", "h": c.h, "time": c.time}))?;
    st.put(&yk, &c.txid)?;
    Ok(Ok(()))
}

#[allow(clippy::too_many_arguments)]
fn swap_take(st: &mut St, c: &Ctx, offer: &Id, h: &[u8; 32], d: u8, k: &[u8; 33], lock: &Id, vout: u64, t: u64) -> Out {
    let sk = key(b'S', &[offer]);
    let Some(mut o) = st.jget(&sk)? else { return Ok(no("no such swap offer")) };
    if o["state"] != "open" || o["exp"].as_u64().unwrap_or(0) < c.h as u64 {
        return Ok(no("swap offer not open"));
    }
    if o["maker"] == c.sender.as_str() {
        return Ok(no("the maker cannot take their own offer"));
    }
    if !owns_an_ip(st, &c.sender)? {
        return Ok(no("taking a swap offer needs an IP"));
    }
    if !(d >= o["dmin"].as_u64().unwrap_or(u64::MAX) as u8 && d <= D_MAX && key_ok(k)) {
        return Ok(no("swap take out of bounds"));
    }
    o["state"] = json!("taken");
    o["take"] = json!({"taker": c.sender, "H": hex(h), "d": d, "pub": hex(k), "lock": id_hex(lock), "vout": vout, "T": t, "t": c.time,
        "h": c.h, "txid": id_hex(&c.txid)});
    st.jput(&sk, &o)?;
    let maker = o["maker"].as_str().unwrap_or_default().to_string();
    st.del(&key(b'Y', &[maker.as_bytes()]))?;
    Ok(Ok(()))
}

fn swap_cancel(st: &mut St, c: &Ctx, offer: &Id) -> Out {
    let sk = key(b'S', &[offer]);
    let Some(mut o) = st.jget(&sk)? else { return Ok(no("no such swap offer")) };
    if o["maker"] != c.sender.as_str() || o["state"] != "open" {
        return Ok(no("only the maker can withdraw an open offer"));
    }
    o["state"] = json!("cancelled");
    o["cancel"] = json!({"h": c.h, "txid": id_hex(&c.txid)});
    st.jput(&sk, &o)?;
    st.del(&key(b'Y', &[c.sender.as_bytes()]))?;
    Ok(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swap_names_the_chains_of_the_admin() {
        let all: Vec<_> = (0..=9).map(swap_chain).collect();
        assert_eq!(all, [None, Some("arctest"), Some("ltctest"), Some("btctest"), Some("pep"), Some("kot"), Some("ltc"), Some("btc"), Some("peptest"), None]);
    }

    #[test]
    fn a_target_is_an_address_of_the_chain_and_not_the_sender() {
        let all = [Addr::P2pkh([1; 20]), Addr::P2sh([2; 20]), Addr::P2wpkh([3; 20]), Addr::P2wsh([4; 32]), Addr::P2tr([5; 32])];
        for (net, has) in [("kot", 2), ("ltc", 5), ("ltctest", 5), ("btc", 5), ("btctest", 5)] {
            let net = crate::net_of(net).unwrap();
            let text = |a: &Addr| chaind_core::addr::address_of(net.params(), &a.script()).map(|x| x.1);
            let ctx = |sender: &str| Ctx { net, h: 1, pos: 0, time: 0, txid: [0; 32], sender: sender.into(), outs: vec![], mono_ok: &|| false, note: Default::default() };
            for (i, a) in all.iter().enumerate() {
                let got = ctx("someone").target(a);
                if i < has {
                    let t = text(a).unwrap();
                    assert_eq!(chaind_core::addr::script_of(net.params(), &t).unwrap(), a.script());
                    assert_eq!(got.unwrap(), t);
                    assert_eq!(ctx(&t).target(a).unwrap_err(), "the target is the sender");
                } else {
                    assert_eq!(got.unwrap_err(), "the chain has no such address");
                }
            }
        }
    }
}
