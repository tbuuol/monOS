//! The queue: takes paid orders and sends one pack after the other, each on the parent's coin the one before gave back.
//!
//! A pack follows its payment at once, so both may get the same block (user 2027-01-01), while fewer than LINKED packs wait
//! for one and the payment is final (`quick`); any other pack waits for the block of its payment. Takes a buyer the payment
//! away all the same, their pack and those behind it can never come: `mend` puts them back and they are signed anew.
//!
//! Every request carries the time, a salt used once and an HMAC-SHA256 over its text (key: a file only this service and the
//! web service can read). Whoever takes over the web service has that key too, so a request decides nothing that matters:
//! payout address, lowest price, number of packs and the content of the cards are fixed here.
//!
//! What is stored: orders and the parent's coin (state.json), always before a signature leaves this process.

use crate::pack::{own_script, Coin, Pack, Parent, Wish};
use arcade_chain::hash::sha256;
use arcade_chain::params::ChainParams;
use arcade_chain::{Hash256, OutPoint, Tx};
use k256::ecdsa::SigningKey;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// a request older (or newer) than this is refused (seconds)
const FRESH: u64 = 60;
/// Packs without a block at once (user 2027-01-01). Core takes 25 linked transactions: a pack and its payment are two
const LINKED: usize = 10;
/// A payment with a lower sequence says it may be replaced (BIP125)
const FINAL: u32 = 0xffff_fffe;
/// so long a pack must be seen to be impossible before those behind it are signed anew (seconds)
const SURE: u64 = 30;
/// blocks on top of a pack until it is left alone
const DEEP: u64 = 6;
/// a payment no one has seen for so long is given up (seconds)
const LOST: u64 = 86_400;
/// a pack's fee, litoshi per virtual byte
const RATE: std::ops::RangeInclusive<u64> = 1..=1_000;

pub fn hexs(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

/// HMAC-SHA256 (RFC 2104), keys up to 64 bytes
pub fn hmac(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    k[..key.len()].copy_from_slice(key);
    let pad = |x: u8| k.iter().map(|b| b ^ x).collect::<Vec<u8>>();
    sha256(&[&pad(0x5c)[..], &sha256(&[&pad(0x36)[..], msg].concat())].concat())
}

/// What the HMAC covers; the web service builds the same text (admin packs.rs). `body`: the request itself as JSON text
pub fn signed_text(time: u64, salt: &str, body: &str) -> String {
    format!("packsign 1\n{time}\n{salt}\n{body}")
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

#[derive(Debug)]
pub enum SendErr {
    /// the node said no: it is nowhere
    Refused(String),
    /// no answer: it may be out
    Unknown(String),
}

/// Where a transaction is
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Place {
    Block,
    Waiting,
    Nowhere,
}

/// What is asked of the node (the tests put their own here)
pub trait Net: Send + Sync {
    /// an unspent output, the mempool included: (value, script, confirmations)
    fn output(&self, op: &OutPoint) -> Result<Option<(u64, Vec<u8>, u64)>, String>;
    /// what an output holds that no block has spent, whatever waits in the mempool
    fn in_chain(&self, op: &OutPoint) -> Result<Option<u64>, String>;
    fn place(&self, txid: &Hash256) -> Result<Place, String>;
    fn send(&self, raw: &[u8]) -> Result<(), SendErr>;
}

/// What only root sets (sale.json)
pub struct Sale {
    pub chain: String,
    pub parent: Parent,
    pub payout: Vec<u8>,
    pub min_price: u64,
    pub packs: u64,
}

pub struct Desk {
    p: &'static ChainParams,
    sale: Sale,
    key: SigningKey,
    own: Vec<u8>,
    web_key: Vec<u8>,
    file: PathBuf,
    net: Box<dyn Net>,
    st: Mutex<State>,
}

struct State {
    /// {"parent": {txid, vout, value}, "orders": [..]}, as in the file. An order: {id (txid of the payment), who, x, to, price,
    /// value, sig, payment (hex), at, seen, state, error} and, once sent: {pack (txid), raw, from (the parent's coin before), number, block}
    v: Value,
    salts: HashMap<String, u64>,
    /// writing failed: nothing is signed any more
    broken: bool,
    /// the pack that seems impossible, and since when
    doubt: Option<(Hash256, u64)>,
}

/// Back into the queue: paid, and no pack made yet
fn put_back(o: &mut Value) {
    if let Some(m) = o.as_object_mut() {
        for k in ["pack", "raw", "from", "number", "block"] {
            m.remove(k);
        }
        m.insert("state".into(), json!("paid"));
    }
}

/// Written whole, then renamed
fn write_file(path: &Path, text: &str) -> Result<(), String> {
    let tmp = path.with_extension("new");
    let _ = std::fs::remove_file(&tmp);
    let e = |x: std::io::Error| format!("{}: {x}", path.display());
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp).map_err(e)?;
    f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map_err(e)?;
    std::fs::rename(&tmp, path).map_err(e)
}

fn coin_json(c: &Coin) -> Value {
    json!({"txid": c.op.txid.to_hex(), "vout": c.op.vout, "value": c.value})
}

fn coin_of(v: &Value) -> Result<Coin, String> {
    let bad = "state.json: damaged coin";
    Ok(Coin {
        op: OutPoint { txid: Hash256::from_hex(v["txid"].as_str().ok_or(bad)?).map_err(|_| bad)?, vout: v["vout"].as_u64().ok_or(bad)? as u32 },
        value: v["value"].as_u64().ok_or(bad)?,
    })
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

fn id_of(v: &Value, k: &str) -> Result<Hash256, String> {
    Hash256::from_hex(text(v, k)).map_err(|_| format!("{k}: not a transaction id"))
}

/// Takes part in the count and holds its account: paid, or sent and not in a block yet
fn open(o: &Value) -> bool {
    o["state"] == "paid" || o["state"] == "sent" && o["block"].is_null()
}

impl Desk {
    pub fn new(p: &'static ChainParams, sale: Sale, key: SigningKey, web_key: Vec<u8>, file: PathBuf, net: Box<dyn Net>) -> Result<Desk, String> {
        if !(32..=64).contains(&web_key.len()) {
            return Err("the web key must have 32 to 64 bytes".into());
        }
        let own = own_script(&key);
        let v = match std::fs::read_to_string(&file) {
            // a damaged file must not start the count again
            Ok(s) => serde_json::from_str(&s).map_err(|e| format!("{}: {e}", file.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let op = OutPoint { txid: Hash256::from_hex(sale.parent.txid()).map_err(|_| "parent id")?, vout: sale.parent.vout() };
                let (value, script, _) = net.output(&op)?.ok_or("the main script is not on the output that inscribed it: state.json is missing")?;
                if script != own {
                    return Err("the main script does not lie on this service's address".into());
                }
                let v = json!({"collection": sale.parent.id, "parent": coin_json(&Coin { op, value }), "orders": []});
                write_file(&file, &v.to_string())?;
                v
            }
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        if v["collection"] != sale.parent.id.as_str() || !v["orders"].is_array() {
            return Err(format!("{} belongs to another collection", file.display()));
        }
        coin_of(&v["parent"])?;
        Ok(Desk { p, sale, key, own, web_key, file, net, st: Mutex::new(State { v, salts: HashMap::new(), broken: false, doubt: None }) })
    }

    fn save(&self, st: &mut State) -> Result<(), String> {
        write_file(&self.file, &st.v.to_string()).inspect_err(|e| {
            st.broken = true;
            eprintln!("packsign: {e}: nothing is signed until the next start");
        })
    }

    fn pack(&self, value: u64, w: &Wish) -> Result<Pack, String> {
        Pack::new(&self.sale.parent, &self.own, value, &self.sale.payout, w)
    }

    /// `kept`: from an order taken earlier, whose price was right then
    fn wish(&self, v: &Value, kept: bool) -> Result<Wish, String> {
        let x = unhex(text(v, "x")).and_then(|b| b.try_into().ok()).ok_or("x: 32 bytes hex")?;
        let to = chaind_core::addr::script_of(self.p, text(v, "to")).filter(|s| s.len() == 22 && s[..2] == [0, 20] && *s != self.own);
        let price = v["price"].as_u64().filter(|p| (kept || *p >= self.sale.min_price) && *p < 1 << 50).ok_or("this price is below the lowest one")?;
        // an output below that is not relayed
        if price != 0 && price < 1_000 {
            return Err("this price is too small to be paid".into());
        }
        Ok(Wish { x, to: to.ok_or("the cards go to a Native SegWit address only")?, price })
    }

    fn orders<'a>(&self, st: &'a State) -> impl Iterator<Item = &'a Value> {
        st.v["orders"].as_array().into_iter().flatten()
    }

    /// (sold and in the queue, all there are)
    fn count(&self, st: &State) -> (u64, u64) {
        let n = st.v["orders"].as_array().map_or(0, |l| l.iter().filter(|o| o["state"] != "lost").count());
        (n as u64, self.sale.packs)
    }

    fn may_order(&self, st: &State, who: &str) -> Result<(), (&'static str, String)> {
        let (n, all) = self.count(st);
        if n >= all {
            return Err(("soldout", "all packs are sold".into()));
        }
        if who.is_empty() || who.len() > 100 {
            return Err(("refused", "no account".into()));
        }
        if st.v["orders"].as_array().is_some_and(|l| l.iter().any(|o| o["who"] == who && open(o))) {
            return Err(("open", "the last pack of this account waits for its block".into()));
        }
        Ok(())
    }

    /// One request -> the answer; errors as {code, error}
    pub fn answer(&self, req: &Value, now: u64) -> Value {
        let fail = |c: &str, m: String| json!({"code": c, "error": m});
        let mut guard = self.st.lock().unwrap_or_else(|e| e.into_inner());
        let st = &mut *guard;
        let (time, salt, body) = (req["time"].as_u64().unwrap_or(0), text(req, "salt"), text(req, "body"));
        if !same(&unhex(text(req, "mac")).unwrap_or_default(), &hmac(&self.web_key, signed_text(time, salt, body).as_bytes())) {
            return fail("refused", "wrong signature".into());
        }
        st.salts.retain(|_, at| now <= *at + 2 * FRESH);
        if time.abs_diff(now) > FRESH || salt.len() < 32 || st.salts.insert(salt.into(), time).is_some() {
            return fail("refused", "too old, or used before".into());
        }
        let Ok(b) = serde_json::from_str::<Value>(body) else { return fail("refused", "not JSON".into()) };
        let r = match text(&b, "op") {
            "info" => Ok(self.info(st)),
            "quote" => self.quote(st, &b),
            "order" => self.order(st, &b, now),
            "resend" => self.resend(st).map_err(|e| ("chain", e)),
            _ => Err(("refused", "unknown op".into())),
        };
        r.unwrap_or_else(|(c, m)| fail(c, m))
    }

    fn info(&self, st: &State) -> Value {
        let (sold, all) = self.count(st);
        let orders: Vec<Value> = st.v["orders"].as_array().into_iter().flatten()
            .map(|o| ["id", "who", "to", "price", "at", "seen", "state", "error", "pack", "number", "block"].iter().map(|k| (k.to_string(), o[*k].clone())).collect()).collect();
        json!({"chain": self.sale.chain, "parent": self.sale.parent.id, "sold": sold, "packs": all, "min_price": self.sale.min_price, "orders": orders, "broken": st.broken,
            "address": chaind_core::addr::address_of(self.p, &self.own).map(|a| a.1), "payout": chaind_core::addr::address_of(self.p, &self.sale.payout).map(|a| a.1)})
    }

    /// {who, x, to, price, rate} -> all the browser needs to build the same pack itself
    fn quote(&self, st: &State, b: &Value) -> Result<Value, (&'static str, String)> {
        self.may_order(st, text(b, "who"))?;
        let no = |e: String| ("refused", e);
        let rate = b["rate"].as_u64().filter(|r| RATE.contains(r)).ok_or_else(|| no("no such fee rate".into()))?;
        let (parent, w) = (coin_of(&st.v["parent"]).map_err(no)?, self.wish(b, false).map_err(no)?);
        let p = self.pack(parent.value, &w).map_err(no)?;
        let fee = p.vsize() * rate;
        Ok(json!({"parent": self.sale.parent.id, "script": hexs(&p.script), "control": hexs(&p.control), "pay_to": hexs(&p.pay_to), "value": p.needs() + fee, "fee": fee, "vsize": p.vsize(),
            // may this pack go out together with its payment? (the page says when it comes)
            "room": self.orders(st).filter(|o| open(o)).count() < LINKED,
            "outputs": p.outputs.iter().map(|o| json!({"value": o.value, "script": hexs(&o.script_pubkey)})).collect::<Vec<_>>()}))
    }

    /// {who, x, to, price, payment (the signed payment, hex), sig (of the pack, hex)}: keeps the order, then hands the payment over
    fn order(&self, st: &mut State, b: &Value, now: u64) -> Result<Value, (&'static str, String)> {
        let no = |e: String| ("refused", e);
        if st.broken {
            return Err(("chain", "the signing service cannot write its state".into()));
        }
        let raw = unhex(text(b, "payment")).ok_or_else(|| no("payment: not hex".into()))?;
        let pay = Tx::parse_with(&raw, &self.p.format).map_err(|e| no(e.to_string()))?;
        let id = pay.txid.to_hex();
        // the same order again (no answer the first time)
        if let Some(o) = st.v["orders"].as_array().into_iter().flatten().find(|o| o["id"] == id.as_str()) {
            return if o["who"] == b["who"] { Ok(json!({"id": id, "state": o["state"]})) } else { Err(no("this payment belongs to another order".into())) };
        }
        self.may_order(st, text(b, "who"))?;
        let (parent, w) = (coin_of(&st.v["parent"]).map_err(no)?, self.wish(b, false).map_err(no)?);
        let p = self.pack(parent.value, &w).map_err(no)?;
        let sig = unhex(text(b, "sig")).ok_or_else(|| no("sig: not hex".into()))?;
        let out = pay.outputs.first().filter(|o| o.script_pubkey == p.pay_to).ok_or_else(|| no("the payment does not pay for this pack".into()))?;
        if !out.value.checked_sub(p.needs()).is_some_and(|fee| (p.vsize() * RATE.start()..=p.vsize() * RATE.end()).contains(&fee)) {
            return Err(no("the payment has a wrong amount".into()));
        }
        if !p.buyer_signed(&self.own, &parent, &pay.txid, out.value, &sig) {
            return Err(no("the pack is not signed as it must be".into()));
        }
        let o = json!({"id": id, "who": b["who"], "x": b["x"], "to": b["to"], "price": w.price, "value": out.value, "sig": b["sig"], "payment": b["payment"], "at": now, "seen": false, "state": "paid"});
        st.v["orders"].as_array_mut().ok_or_else(|| no("state".into()))?.push(o);
        self.save(st).map_err(|e| ("chain", e))?;
        match self.net.send(&raw) {
            Ok(()) => {}
            Err(SendErr::Refused(e)) => {
                st.v["orders"].as_array_mut().map(Vec::pop);
                self.save(st).map_err(|e| ("chain", e))?;
                return Err(("payment", e));
            }
            // it may be out: the order stays
            Err(SendErr::Unknown(e)) => eprintln!("packsign: no answer to payment {id}: {e}"),
        }
        eprintln!("packsign: order {id}");
        Ok(json!({"id": id, "state": "paid"}))
    }

    /// Every few seconds: which packs have their block, which payments; then the next packs
    pub fn tick(&self, now: u64) {
        let mut guard = self.st.lock().unwrap_or_else(|e| e.into_inner());
        if guard.broken {
            return;
        }
        if let Err(e) = self.turn(&mut guard, now) {
            eprintln!("packsign: {e}");
        }
    }

    fn turn(&self, st: &mut State, now: u64) -> Result<(), String> {
        let before = st.v.to_string();
        let n = st.v["orders"].as_array().map_or(0, Vec::len);
        for i in 0..n {
            let o = &mut st.v["orders"][i];
            if o["state"] != "sent" {
                continue;
            }
            let pack = id_of(o, "pack")?;
            let done = match self.depth(&pack)? {
                // a reorg took its block
                Some(0) => { o["block"] = Value::Null; false }
                Some(d) => { o["block"] = json!(true); d > DEEP }
                // all its cards moved on already, or it fell out (`mend`)
                None if o["block"].is_null() => { if self.net.place(&pack)? == Place::Block { o["block"] = json!(true); } false }
                None => now > o["at"].as_u64().unwrap_or(now) + LOST,
            };
            if done {
                o["state"] = json!("done");
                for k in ["raw", "payment", "sig", "from"] {
                    o.as_object_mut().map(|m| m.remove(k));
                }
            }
        }
        self.mend(st, now)?;
        let mut waiting = self.orders(st).filter(|o| o["state"] == "sent" && o["block"].is_null()).count();
        // gone while a pack before it is missing: nothing can follow until `mend` or `resend` has put that right
        let there = self.net.output(&coin_of(&st.v["parent"])?.op)?.is_some();
        for i in 0..n {
            if st.v["orders"][i]["state"] != "paid" {
                continue;
            }
            let o = st.v["orders"][i].clone();
            let pay = id_of(&o, "id")?;
            match self.net.output(&OutPoint { txid: pay, vout: 0 })? {
                Some((_, _, blocks)) => {
                    if blocks > 0 {
                        st.v["orders"][i]["seen"] = json!(true);
                    }
                    if waiting < LINKED && (blocks > 0 || self.quick(&o)?) {
                        if !there {
                            st.v["orders"][i]["error"] = json!("a pack before it is missing");
                        } else if self.send_pack(st, i)? {
                            waiting += 1;
                        }
                    }
                }
                // taken back by the buyer (also while this service was off), or never arrived
                None => {
                    let old = o["seen"] == true || now > o["at"].as_u64().unwrap_or(0) + LOST;
                    if self.net.place(&pay)? != Place::Waiting && (old || self.inputs_gone(&o)?) {
                        eprintln!("packsign: order {} given up: its payment is gone", text(&o, "id"));
                        st.v["orders"][i]["state"] = json!("lost");
                    }
                }
            }
        }
        if st.v.to_string() != before {
            self.save(st)?;
        }
        Ok(())
    }

    fn payment(&self, o: &Value) -> Result<Tx, String> {
        Tx::parse_with(&unhex(text(o, "payment")).ok_or("payment")?, &self.p.format).map_err(|e| e.to_string())
    }

    /// May the pack go out before its payment has a block? Only if no node replaces the payment, every coin it spends has a
    /// block itself (so at most two transactions wait for each pack), and its fee is one that nodes pass on.
    fn quick(&self, o: &Value) -> Result<bool, String> {
        let t = self.payment(o)?;
        let mut fee = 0u64;
        for i in &t.inputs {
            match self.net.in_chain(&i.prevout)? {
                Some(v) if i.sequence >= FINAL => fee += v,
                _ => return Ok(false),
            }
        }
        let size = (t.encode_legacy().len() as u64 * 3 + t.raw.len() as u64).div_ceil(4);
        Ok(fee.checked_sub(t.outputs.iter().map(|o| o.value).sum()).is_some_and(|f| f >= size))
    }

    /// Can this payment never pay for its pack again? A block spent one of its coins another way, or what it paid in.
    fn payment_gone(&self, o: &Value) -> Result<bool, String> {
        let pay = id_of(o, "id")?;
        if self.net.in_chain(&OutPoint { txid: pay, vout: 0 })?.is_some() {
            return Ok(false);
        }
        // the coins first: gets the payment its block right now, it is found below
        let mut spent = false;
        for i in &self.payment(o)?.inputs {
            spent |= self.net.in_chain(&i.prevout)?.is_none();
        }
        Ok(match self.net.place(&pay)? {
            Place::Waiting => false,
            Place::Block => true,
            Place::Nowhere => spent,
        })
    }

    /// The first pack that can never have a block takes all behind it along. They go back into the queue: the payment of the
    /// first is gone (`turn` gives it up), the others are signed anew on the parent's last good coin; the buyers' signatures
    /// hold on any. A pack that is only missing (the node started again) stays as it is: that is for `resend`, by hand.
    fn mend(&self, st: &mut State, now: u64) -> Result<(), String> {
        let sent = self.without_block(st);
        for (n, i) in sent.iter().enumerate() {
            let o = &st.v["orders"][*i];
            let pack = id_of(o, "pack")?;
            if self.net.place(&pack)? != Place::Nowhere || self.depth(&pack)?.is_some() {
                continue;
            }
            let from = coin_of(&o["from"])?;
            // had the pack a block, the parent's coin before it would be spent
            if self.net.output(&from.op)?.is_none() || !self.payment_gone(o)? {
                break;
            }
            let since = st.doubt.filter(|d| d.0 == pack).map_or(now, |d| d.1);
            if now < since + SURE {
                st.doubt = Some((pack, since));
                return Ok(());
            }
            eprintln!("packsign: pack {} can never have a block: {} behind it are signed anew", pack.to_hex(), sent.len() - n - 1);
            for i in &sent[n..] {
                put_back(&mut st.v["orders"][*i]);
            }
            st.v["parent"] = coin_json(&from);
            st.doubt = None;
            return self.save(st);
        }
        st.doubt = None;
        Ok(())
    }

    /// The orders whose packs are out and have no block, in the order of the packs
    fn without_block(&self, st: &State) -> Vec<usize> {
        let l = st.v["orders"].as_array().map_or(&[][..], Vec::as_slice);
        let mut sent: Vec<usize> = (0..l.len()).filter(|i| l[*i]["state"] == "sent" && l[*i]["block"].is_null()).collect();
        sent.sort_by_key(|i| l[*i]["number"].as_u64());
        sent
    }

    /// Is a coin the payment spends no longer there? With the payment itself nowhere to be seen it was spent on, or never comes
    fn inputs_gone(&self, o: &Value) -> Result<bool, String> {
        for i in &self.payment(o)?.inputs {
            if self.net.output(&i.prevout)?.is_none() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Blocks on a pack: Some(0) = in the mempool, None = no output of it is left (or it is nowhere)
    fn depth(&self, pack: &Hash256) -> Result<Option<u64>, String> {
        for vout in 0..=crate::pack::CARDS as u32 {
            if let Some((_, _, d)) = self.net.output(&OutPoint { txid: *pack, vout })? {
                return Ok(Some(d));
            }
        }
        Ok((self.net.place(pack)? == Place::Waiting).then_some(0))
    }

    /// Signs and sends the pack of order `i`. The state is on disk before the bytes leave.
    fn send_pack(&self, st: &mut State, i: usize) -> Result<bool, String> {
        let o = st.v["orders"][i].clone();
        let from = coin_of(&st.v["parent"])?;
        let p = self.pack(from.value, &self.wish(&o, true)?)?;
        let (id, raw) = p.sign(&self.key, &from, &id_of(&o, "id")?, o["value"].as_u64().ok_or("value")?, &unhex(text(&o, "sig")).ok_or("sig")?)
            .map_err(|e| format!("order {}: {e}", text(&o, "id")))?;
        // the number is only for the page; which cards it holds, the chain decides
        let number = st.v["orders"].as_array().map_or(0, |l| l.iter().filter(|o| o["pack"].is_string()).count()) + 1;
        let old = st.v.clone();
        st.v["parent"] = coin_json(&Coin { op: OutPoint { txid: id, vout: 0 }, value: from.value });
        let mut new = o.clone();
        (new["state"], new["pack"], new["raw"], new["from"], new["number"], new["block"]) = (json!("sent"), json!(id.to_hex()), json!(hexs(&raw)), coin_json(&from), json!(number), Value::Null);
        new.as_object_mut().map(|m| m.remove("error"));
        st.v["orders"][i] = new;
        self.save(st)?;
        match self.net.send(&raw) {
            Ok(()) => eprintln!("packsign: pack {number} sent: {}", id.to_hex()),
            Err(SendErr::Unknown(e)) => eprintln!("packsign: no answer to pack {}: {e}", id.to_hex()),
            Err(SendErr::Refused(e)) => {
                eprintln!("packsign: the node refused pack {}: {e}", id.to_hex());
                st.v = old;
                st.v["orders"][i]["error"] = json!(e);
                self.save(st)?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// By hand only (no automatic resending): hands every pack without a block over again, in their order. From the first one
    /// the node refuses on, the packs go back into the queue and are signed anew on the parent's last good coin.
    fn resend(&self, st: &mut State) -> Result<Value, String> {
        let l = st.v["orders"].as_array().cloned().unwrap_or_default();
        let sent = self.without_block(st);
        let (mut again, mut back) = (0, 0);
        for (n, i) in sent.iter().enumerate() {
            let o = &l[*i];
            if self.depth(&id_of(o, "pack")?)?.is_some() {
                continue;
            }
            // its payment may have fallen out as well
            if let Some(raw) = unhex(text(o, "payment")) {
                let _ = self.net.send(&raw);
            }
            match self.net.send(&unhex(text(o, "raw")).ok_or("raw")?) {
                Ok(()) => again += 1,
                Err(SendErr::Unknown(e)) => return Err(format!("the node does not answer: {e}")),
                Err(SendErr::Refused(e)) => {
                    eprintln!("packsign: pack {} cannot be sent again: {e}", text(o, "pack"));
                    let from = coin_of(&o["from"])?;
                    // only on a coin that is really there
                    if self.net.output(&from.op)?.is_none() {
                        return Err(format!("the parent's coin before pack {} is not there: {e}", o["number"]));
                    }
                    for i in &sent[n..] {
                        put_back(&mut st.v["orders"][*i]);
                        back += 1;
                    }
                    st.v["parent"] = coin_json(&from);
                    self.save(st)?;
                    break;
                }
            }
        }
        Ok(json!({"again": again, "back": back}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::tests::{key, sign_as_buyer, wish, ID};
    use arcade_chain::params::LITECOIN_TEST;
    use arcade_chain::{TxIn, TxOut};
    use std::sync::Arc;

    const T: u64 = 1_798_700_000;

    /// A chain in memory: what no block has spent, with its confirmations, the transactions in blocks, the mempool in order
    #[derive(Default)]
    struct Chain {
        outs: HashMap<(Hash256, u32), (u64, Vec<u8>, u64)>,
        mined: Vec<Hash256>,
        pool: Vec<Tx>,
        refuse: bool,
    }
    impl Chain {
        fn output(&self, op: &OutPoint) -> Option<(u64, Vec<u8>, u64)> {
            if self.pool.iter().any(|t| t.inputs.iter().any(|i| i.prevout == *op)) {
                return None;
            }
            self.outs.get(&(op.txid, op.vout)).cloned()
                .or_else(|| self.pool.iter().find(|t| t.txid == op.txid)?.outputs.get(op.vout as usize).map(|o| (o.value, o.script_pubkey.clone(), 0)))
        }
    }
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Chain>>);
    impl Fake {
        fn block(&self) {
            let mut c = self.0.lock().unwrap();
            for t in std::mem::take(&mut c.pool) {
                t.inputs.iter().for_each(|i| { c.outs.remove(&(i.prevout.txid, i.prevout.vout)); });
                t.outputs.iter().enumerate().for_each(|(n, o)| { c.outs.insert((t.txid, n as u32), (o.value, o.script_pubkey.clone(), 0)); });
                c.mined.push(t.txid);
            }
            c.outs.values_mut().for_each(|o| o.2 += 1);
        }
        /// a block holds another transaction that spends this coin: all that was built on it is void
        fn spent_elsewhere(&self, coin: Hash256) {
            let mut c = self.0.lock().unwrap();
            c.outs.remove(&(coin, 0));
            let mut void = vec![coin];
            c.pool.retain(|t| {
                let bad = t.inputs.iter().any(|i| void.contains(&i.prevout.txid));
                if bad { void.push(t.txid); }
                !bad
            });
        }
        fn pool(&self) -> Vec<Tx> { self.0.lock().unwrap().pool.clone() }
    }
    impl Net for Fake {
        fn output(&self, op: &OutPoint) -> Result<Option<(u64, Vec<u8>, u64)>, String> {
            Ok(self.0.lock().unwrap().output(op))
        }
        fn in_chain(&self, op: &OutPoint) -> Result<Option<u64>, String> {
            Ok(self.0.lock().unwrap().outs.get(&(op.txid, op.vout)).map(|o| o.0))
        }
        fn place(&self, t: &Hash256) -> Result<Place, String> {
            let c = self.0.lock().unwrap();
            Ok(if c.mined.contains(t) { Place::Block } else if c.pool.iter().any(|x| x.txid == *t) { Place::Waiting } else { Place::Nowhere })
        }
        fn send(&self, raw: &[u8]) -> Result<(), SendErr> {
            let t = Tx::parse(raw).map_err(|e| SendErr::Refused(e.to_string()))?;
            let mut c = self.0.lock().unwrap();
            if c.refuse || t.inputs.iter().any(|i| c.output(&i.prevout).is_none()) {
                return Err(SendErr::Refused("missing inputs".into()));
            }
            c.pool.push(t);
            Ok(())
        }
    }

    struct Stand { net: Fake, desk: Desk, dir: PathBuf, salt: std::cell::Cell<u64> }
    impl Drop for Stand {
        fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
    }
    fn open_desk(net: &Fake, dir: &Path, packs: u64) -> Result<Desk, String> {
        let sale = Sale { chain: "ltctest".into(), parent: Parent::new(ID)?, payout: own_script(&key(5)), min_price: 500_000, packs };
        Desk::new(&LITECOIN_TEST, sale, key(3), vec![1; 32], dir.join("state.json"), Box::new(net.clone()))
    }
    fn stand(name: &str, packs: u64) -> Stand {
        let dir = std::env::temp_dir().join(format!("packsign-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let net = Fake::default();
        net.0.lock().unwrap().outs.insert((Hash256::from_hex(&ID[..64]).unwrap(), 0), (10_000, own_script(&key(3)), 5));
        let desk = open_desk(&net, &dir, packs).unwrap();
        Stand { net, desk, dir, salt: Default::default() }
    }
    impl Stand {
        fn ask(&self, body: Value) -> Value {
            self.salt.set(self.salt.get() + 1);
            let (salt, body) = (format!("{:032}", self.salt.get()), body.to_string());
            self.desk.answer(&json!({"time": T, "salt": salt, "mac": hexs(&hmac(&[1; 32], signed_text(T, &salt, &body).as_bytes())), "body": body}), T)
        }
        fn wish(&self, who: &str) -> Value {
            let to = chaind_core::addr::address_of(&LITECOIN_TEST, &own_script(&key(9))).unwrap().1;
            json!({"op": "quote", "who": who, "x": hexs(&wish(0).x), "to": to, "price": 1_000_000, "rate": 2})
        }
        /// a payment as the browser makes it; `n` keeps them apart
        fn paid(&self, who: &str, n: u8, change: impl Fn(&mut Value)) -> Value {
            self.paid_by(who, n, u32::MAX, 500, change)
        }
        fn paid_by(&self, who: &str, n: u8, sequence: u32, fee: u64, change: impl Fn(&mut Value)) -> Value {
            let q = self.ask(self.wish(who));
            if q["code"].is_string() {
                return q;
            }
            let coin = Hash256([n; 32]);
            let value = q["value"].as_u64().unwrap();
            self.net.0.lock().unwrap().outs.insert((coin, 0), (value + fee, vec![0x51], 3));
            let mut t = Tx { version: 2, time: None, lock_time: 0, txid: Hash256::ZERO, raw: vec![], hogex: false,
                inputs: vec![TxIn { prevout: OutPoint { txid: coin, vout: 0 }, script_sig: vec![], sequence, witness: vec![] }],
                outputs: vec![TxOut { value, script_pubkey: unhex(q["pay_to"].as_str().unwrap()).unwrap() }] };
            t.raw = t.encode_legacy();
            let id = arcade_chain::hash::sha256d(&t.raw);
            let p = Pack::new(&Parent::new(ID).unwrap(), &own_script(&key(3)), 10_000, &own_script(&key(5)), &wish(1_000_000)).unwrap();
            let mut o = self.wish(who);
            (o["op"], o["payment"], o["sig"]) = (json!("order"), json!(hexs(&t.raw)), json!(hexs(&sign_as_buyer(&p, &id, value))));
            change(&mut o);
            self.ask(o)
        }
        fn states(&self) -> String {
            self.ask(json!({"op": "info"}))["orders"].as_array().unwrap().iter().map(|o| o["state"].as_str().unwrap().chars().next().unwrap()).collect()
        }
    }

    #[test]
    fn a_pack_goes_out_with_its_payment() {
        let s = stand("buy", 10);
        assert_eq!(s.paid("a", 1, |_| {})["state"], "paid");
        assert_eq!(s.paid("b", 3, |_| {})["state"], "paid");
        s.desk.tick(T);
        assert_eq!(s.states(), "ss");
        assert_eq!(s.paid("a", 2, |_| {})["code"], "open", "one at a time for each account");
        // the second one spends what the first one gave back, and one block takes all four
        let pool = s.net.pool();
        assert_eq!((pool.len(), pool[3].inputs[0].prevout), (4, OutPoint { txid: pool[2].txid, vout: 0 }));
        s.net.block();
        s.desk.tick(T);
        assert_eq!(s.ask(json!({"op": "info"}))["orders"][1]["block"], true);
        assert_eq!(s.paid("a", 4, |_| {})["state"], "paid");
        (0..7).for_each(|_| s.net.block());
        s.desk.tick(T);
        assert_eq!(s.states(), "dds");
        // after a restart the count and the parent's coin are the same
        assert_eq!(open_desk(&s.net, &s.dir, 10).unwrap().st.lock().unwrap().v, s.desk.st.lock().unwrap().v);
    }

    #[test]
    fn only_ten_packs_wait_at_once() {
        let s = stand("ten", 20);
        for n in 1..=12 {
            assert_eq!(s.ask(s.wish("x"))["room"], n <= 10, "{n}");
            assert_eq!(s.paid(&n.to_string(), n, |_| {})["state"], "paid");
        }
        s.desk.tick(T);
        s.desk.tick(T);
        assert_eq!(s.states(), "sssssssssspp", "nobody is turned away");
        s.net.block();
        s.desk.tick(T);
        assert_eq!((s.states(), s.net.pool().len()), ("s".repeat(12), 2));
    }

    #[test]
    fn a_payment_that_may_still_change_waits_for_its_block() {
        let s = stand("slow", 10);
        s.paid_by("a", 1, 0xffff_fffd, 500, |_| {});
        s.paid_by("b", 2, u32::MAX, 20, |_| {});
        s.paid("c", 3, |_| {});
        // c pays with a coin that has no block itself
        let coin = s.net.0.lock().unwrap().outs.remove(&(Hash256([3; 32]), 0)).unwrap();
        s.desk.tick(T);
        assert_eq!(s.states(), "ppp");
        s.net.0.lock().unwrap().outs.insert((Hash256([3; 32]), 0), coin);
        s.desk.tick(T);
        assert_eq!(s.states(), "pps", "the ones before it hold nobody up");
        s.net.block();
        s.desk.tick(T);
        assert_eq!(s.states(), "sss");
    }

    #[test]
    fn who_takes_a_payment_back_loses_only_the_own_pack() {
        let s = stand("back", 3);
        for (who, n) in [("a", 1), ("b", 2), ("c", 3)] {
            s.paid(who, n, |_| {});
        }
        s.desk.tick(T);
        let old = s.net.pool();
        assert_eq!((s.states().as_str(), old.len()), ("sss", 6));
        s.net.spent_elsewhere(Hash256([2; 32]));
        assert_eq!(s.net.pool().len(), 3, "a whole, and the payment of c");
        s.desk.tick(T);
        s.desk.tick(T + SURE - 1);
        assert_eq!(s.states(), "sss", "first it must last");
        s.desk.tick(T + SURE);
        assert_eq!(s.states(), "sls");
        // c's new pack hangs on a's, with the signature c gave once
        let pool = s.net.pool();
        assert_eq!((pool.len(), pool[3].inputs[0].prevout.txid, pool[3].inputs[1].prevout), (4, old[3].txid, old[5].inputs[1].prevout));
        assert_eq!(s.ask(json!({"op": "info"}))["sold"], 2, "b's pack is free again");
        s.net.block();
        s.desk.tick(T + SURE);
        assert_eq!(s.ask(json!({"op": "info"}))["orders"][2]["block"], true);
        // b also takes back what a block holds already: the payment itself, before the pack has one
        s.paid("b", 4, |_| {});
        s.paid("d", 5, |_| {});
        assert_eq!(s.states(), "slsp", "three are all there are");
        s.desk.tick(T);
        let pay = s.net.pool()[0].clone();
        {
            let mut c = s.net.0.lock().unwrap();
            c.pool.clear();
            c.outs.remove(&(Hash256([4; 32]), 0));
            c.mined.push(pay.txid);
        }
        s.desk.tick(T);
        s.desk.tick(T + SURE);
        assert_eq!(s.states(), "slsl");
    }

    #[test]
    fn a_pack_that_is_only_missing_is_never_sent_by_itself() {
        let s = stand("missing", 10);
        s.paid("a", 1, |_| {});
        s.paid("b", 2, |_| {});
        s.desk.tick(T);
        let v = s.desk.st.lock().unwrap().v.clone();
        s.net.0.lock().unwrap().pool.clear();
        for t in [0, SURE, LOST + 9] {
            s.desk.tick(T + t);
        }
        assert_eq!((s.desk.st.lock().unwrap().v.clone(), s.net.pool().len()), (v, 0));
        // the next one waits behind it, and is not tried again and again
        s.paid("c", 3, |_| {});
        s.desk.tick(T);
        let v = s.desk.st.lock().unwrap().v.clone();
        assert_eq!((s.states().as_str(), v["orders"][2]["error"].as_str()), ("ssp", Some("a pack before it is missing")));
        s.desk.tick(T + SURE);
        assert_eq!(s.desk.st.lock().unwrap().v, v);
        // by hand, with its payment
        assert_eq!(s.ask(json!({"op": "resend"})), json!({"again": 2, "back": 0}));
        s.desk.tick(T);
        assert_eq!((s.states().as_str(), s.net.pool().len()), ("sss", 6));
    }

    #[test]
    fn wrong_orders_are_refused() {
        let s = stand("wrong", 10);
        for (k, v) in [("price", json!(900_000)), ("price", json!(100)), ("sig", json!("00")), ("payment", json!("zz")), ("x", json!("11".repeat(32))), ("to", json!("tltc1qqqq")), ("who", json!(""))] {
            assert_eq!(s.paid("a", 1, |o| o[k] = v.clone())["code"], "refused", "{k} {v}");
        }
        assert_eq!(s.states(), "");
        // a changed, an old and a repeated request
        let body = json!({"op": "info"}).to_string();
        let ask = |t: u64, salt: &str, b: &str| s.desk.answer(&json!({"time": t, "salt": salt, "mac": hexs(&hmac(&[1; 32], signed_text(t, salt, &body).as_bytes())), "body": b}), T);
        let salt = "x".repeat(32);
        assert_eq!(ask(T, &salt, "{\"op\":\"resend\"}")["code"], "refused");
        assert_eq!(ask(T - 61, &salt, &body)["code"], "refused");
        assert_eq!(ask(T, &salt, &body)["packs"], 10);
        assert_eq!(ask(T, &salt, &body)["code"], "refused");
    }

    #[test]
    fn no_pack_too_many() {
        let s = stand("all", 2);
        assert_eq!((s.paid("a", 1, |_| {})["state"].clone(), s.paid("b", 2, |_| {})["state"].clone()), (json!("paid"), json!("paid")));
        assert_eq!(s.paid("c", 3, |_| {})["code"], "soldout", "waiting ones count");
        // b takes the payment back: its pack is free again
        s.net.block();
        let id = s.ask(json!({"op": "info"}))["orders"][1]["id"].as_str().unwrap().to_string();
        // (the service was off meanwhile and never saw its block)
        s.net.0.lock().unwrap().outs.remove(&(Hash256::from_hex(&id).unwrap(), 0));
        s.desk.tick(T);
        assert_eq!(s.states(), "sl");
        assert_eq!(s.paid("c", 3, |_| {})["state"], "paid");
    }

    #[test]
    fn a_payment_that_fell_out_may_come_back() {
        let s = stand("fell", 10);
        s.paid("a", 1, |_| {});
        s.net.0.lock().unwrap().pool.clear();
        s.desk.tick(T);
        assert_eq!(s.states(), "p", "its coins are still there");
        s.desk.tick(T + LOST + 9);
        assert_eq!(s.states(), "l");
    }

    #[test]
    fn a_refused_pack_stays_and_the_parent_stays_put() {
        let s = stand("refused", 10);
        s.paid("a", 1, |_| {});
        s.net.block();
        s.net.0.lock().unwrap().refuse = true;
        let parent = s.desk.st.lock().unwrap().v["parent"].clone();
        s.desk.tick(T);
        assert_eq!((s.states(), s.desk.st.lock().unwrap().v["parent"].clone()), ("p".to_string(), parent));
        s.net.0.lock().unwrap().refuse = false;
        s.desk.tick(T);
        assert_eq!(s.states(), "s");
    }

    #[test]
    fn packs_that_fell_out_are_sent_again_or_signed_anew() {
        let s = stand("again", 10);
        s.paid("a", 1, |_| {});
        s.paid("b", 2, |_| {});
        s.net.block();
        let orders = s.ask(json!({"op": "info"}));
        s.desk.tick(T);
        // both gone from the mempool, the chain is as before
        s.net.0.lock().unwrap().pool.clear();
        assert_eq!(s.ask(json!({"op": "resend"})), json!({"again": 2, "back": 0}));
        // now a's payment is spent elsewhere: b's pack must not hang on a's
        {
            let mut c = s.net.0.lock().unwrap();
            c.pool.clear();
            c.outs.remove(&(Hash256::from_hex(orders["orders"][0]["id"].as_str().unwrap()).unwrap(), 0));
        }
        assert_eq!(s.ask(json!({"op": "resend"})), json!({"again": 0, "back": 2}));
        s.desk.tick(T);
        assert_eq!(s.states(), "ls");
        assert_eq!(s.net.0.lock().unwrap().pool.len(), 1);
    }
}
