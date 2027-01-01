//! The queue: takes paid orders, waits for the block of each payment, then sends one pack after the other.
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
/// Core takes 25 linked transactions without a block
const LINKED: usize = 24;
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

/// What is asked of the node (the tests put their own here)
pub trait Net: Send + Sync {
    /// an unspent output, the mempool included: (value, script, confirmations)
    fn output(&self, op: &OutPoint) -> Result<Option<(u64, Vec<u8>, u64)>, String>;
    fn in_mempool(&self, txid: &Hash256) -> Result<bool, String>;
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
        Ok(Desk { p, sale, key, own, web_key, file, net, st: Mutex::new(State { v, salts: HashMap::new(), broken: false }) })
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
        let mut waiting = 0;
        for i in 0..n {
            let o = &mut st.v["orders"][i];
            if o["state"] == "sent" {
                let depth = self.depth(&id_of(o, "pack")?)?;
                if depth == Some(0) || depth.is_none() && o["block"].is_null() {
                    waiting += 1;
                }
                match depth {
                    // a reorg took its block
                    Some(0) => o["block"] = Value::Null,
                    Some(d) if d > DEEP => {
                        (o["state"], o["block"]) = (json!("done"), json!(true));
                        for k in ["raw", "payment", "sig", "from"] {
                            o.as_object_mut().map(|m| m.remove(k));
                        }
                    }
                    Some(_) => o["block"] = json!(true),
                    // all its cards moved on, or it fell out: `resend` tells which
                    None => {}
                }
            }
        }
        for i in 0..n {
            if st.v["orders"][i]["state"] != "paid" {
                continue;
            }
            let o = st.v["orders"][i].clone();
            let pay = id_of(&o, "id")?;
            match self.net.output(&OutPoint { txid: pay, vout: 0 })? {
                Some((_, _, 0)) => {}
                Some(_) => {
                    st.v["orders"][i]["seen"] = json!(true);
                    if waiting < LINKED && self.send_pack(st, i)? {
                        waiting += 1;
                    }
                }
                // taken back by the buyer (also while this service was off), or never arrived
                None => {
                    let old = o["seen"] == true || now > o["at"].as_u64().unwrap_or(0) + LOST;
                    if !self.net.in_mempool(&pay)? && (old || self.inputs_gone(&o)?) {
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

    /// Is a coin the payment spends no longer there? With the payment itself nowhere to be seen it was spent on, or never comes
    fn inputs_gone(&self, o: &Value) -> Result<bool, String> {
        let t = Tx::parse(&unhex(text(o, "payment")).ok_or("payment")?).map_err(|e| e.to_string())?;
        for i in &t.inputs {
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
        Ok(self.net.in_mempool(pack)?.then_some(0))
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
        let mut sent: Vec<usize> = (0..l.len()).filter(|i| l[*i]["state"] == "sent" && l[*i]["block"].is_null()).collect();
        sent.sort_by_key(|i| l[*i]["number"].as_u64());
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
                        let o = st.v["orders"][*i].as_object_mut().ok_or("order")?;
                        for k in ["pack", "raw", "from", "number", "block"] {
                            o.remove(k);
                        }
                        o.insert("state".into(), json!("paid"));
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

    /// A chain in memory: outputs with their confirmations, the mempool in order
    #[derive(Default)]
    struct Chain {
        outs: HashMap<(Hash256, u32), (u64, Vec<u8>, u64)>,
        pool: Vec<Tx>,
        refuse: bool,
    }
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<Chain>>);
    impl Fake {
        fn block(&self) {
            let mut c = self.0.lock().unwrap();
            c.pool.clear();
            c.outs.values_mut().for_each(|o| o.2 += 1);
        }
    }
    impl Net for Fake {
        fn output(&self, op: &OutPoint) -> Result<Option<(u64, Vec<u8>, u64)>, String> {
            Ok(self.0.lock().unwrap().outs.get(&(op.txid, op.vout)).cloned())
        }
        fn in_mempool(&self, t: &Hash256) -> Result<bool, String> {
            Ok(self.0.lock().unwrap().pool.iter().any(|x| x.txid == *t))
        }
        fn send(&self, raw: &[u8]) -> Result<(), SendErr> {
            let t = Tx::parse(raw).map_err(|e| SendErr::Refused(e.to_string()))?;
            let mut c = self.0.lock().unwrap();
            if c.refuse || t.inputs.iter().any(|i| !c.outs.contains_key(&(i.prevout.txid, i.prevout.vout))) {
                return Err(SendErr::Refused("missing inputs".into()));
            }
            t.inputs.iter().for_each(|i| { c.outs.remove(&(i.prevout.txid, i.prevout.vout)); });
            t.outputs.iter().enumerate().for_each(|(n, o)| { c.outs.insert((t.txid, n as u32), (o.value, o.script_pubkey.clone(), 0)); });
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
            let q = self.ask(self.wish(who));
            if q["code"].is_string() {
                return q;
            }
            let coin = Hash256([n; 32]);
            let value = q["value"].as_u64().unwrap();
            self.net.0.lock().unwrap().outs.insert((coin, 0), (value + 500, vec![0x51], 3));
            let mut t = Tx { version: 2, time: None, lock_time: 0, txid: Hash256::ZERO, raw: vec![], hogex: false,
                inputs: vec![TxIn { prevout: OutPoint { txid: coin, vout: 0 }, script_sig: vec![], sequence: u32::MAX, witness: vec![] }],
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
    fn a_pack_goes_out_once_its_payment_has_a_block() {
        let s = stand("buy", 10);
        assert_eq!(s.paid("a", 1, |_| {})["state"], "paid");
        s.desk.tick(T);
        assert_eq!(s.states(), "p", "without a block nothing goes out");
        assert_eq!(s.paid("a", 2, |_| {})["code"], "open", "one at a time for each account");
        assert_eq!(s.paid("b", 3, |_| {})["state"], "paid");
        s.net.block();
        s.desk.tick(T);
        assert_eq!(s.states(), "ss");
        // the second one spends what the first one gave back
        let pool: Vec<Tx> = s.net.0.lock().unwrap().pool.clone();
        assert_eq!(pool[1].inputs[0].prevout, OutPoint { txid: pool[0].txid, vout: 0 });
        assert_eq!(s.paid("a", 4, |_| {})["code"], "open");
        s.net.block();
        s.desk.tick(T);
        assert_eq!(s.paid("a", 4, |_| {})["state"], "paid");
        (0..7).for_each(|_| s.net.block());
        s.desk.tick(T);
        assert_eq!(s.states(), "dds");
        // after a restart the count and the parent's coin are the same
        assert_eq!(open_desk(&s.net, &s.dir, 10).unwrap().st.lock().unwrap().v, s.desk.st.lock().unwrap().v);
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
        let tx = s.net.0.lock().unwrap().pool.pop().unwrap();
        {
            let mut c = s.net.0.lock().unwrap();
            c.outs.remove(&(tx.txid, 0));
            c.outs.insert((tx.inputs[0].prevout.txid, 0), (1_000_000, vec![0x51], 3));
        }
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
        let (outs, orders) = (s.net.0.lock().unwrap().outs.clone(), s.ask(json!({"op": "info"})));
        s.desk.tick(T);
        // both gone from the mempool, the chain is as before
        let fall = |outs: HashMap<_, _>| { let mut c = s.net.0.lock().unwrap(); c.pool.clear(); c.outs = outs; };
        fall(outs.clone());
        assert_eq!(s.ask(json!({"op": "resend"})), json!({"again": 2, "back": 0}));
        // now a's payment is spent elsewhere: b's pack must not hang on a's
        let mut less = outs;
        less.remove(&(Hash256::from_hex(orders["orders"][0]["id"].as_str().unwrap()).unwrap(), 0));
        fall(less);
        assert_eq!(s.ask(json!({"op": "resend"})), json!({"again": 0, "back": 2}));
        s.desk.tick(T);
        assert_eq!(s.states(), "ls");
        assert_eq!(s.net.0.lock().unwrap().pool.len(), 1);
    }
}
