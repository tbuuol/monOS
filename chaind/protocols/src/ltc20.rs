//! LTC-20 (spec 3), profile standard on Litecoin: deploy, mint, transfer-inscribe and the settlement of a transfer
//! inscription on its first move.

use crate::addr::{hex, unhex};
use crate::amount::{decimal, dotted, maxu, MAX_DEC};
use crate::engine::{text_or_json, Created, Ctx, Moved};
use crate::store::{be32, k, lscript, Did, Insc, Plugin, R};
use crate::unicode::lower;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

const P: Plugin = Plugin::Ltc20;

/// u128 stored as decimal text
mod u128s {
  use serde::{Deserialize, Deserializer, Serializer};
  pub fn serialize<S: Serializer>(v: &u128, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&v.to_string())
  }
  pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<u128, D::Error> {
    String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
  }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Token {
  pub ticker: String,
  pub original: String,
  pub deployment: String,
  pub deploy_height: u32,
  /// index of the deploy event among the block's ltc20 events
  pub deploy_event: u32,
  pub dec: u8,
  #[serde(with = "u128s")]
  pub max: u128,
  #[serde(with = "u128s")]
  pub lim: u128,
  #[serde(with = "u128s")]
  pub minted: u128,
  #[serde(with = "u128s")]
  pub burned: u128,
  #[serde(with = "u128s")]
  pub unattributed: u128,
  pub holders: u64,
  pub self_mint: bool,
  /// accepted actions of the token (deploy, mints, transfer-inscribes, settlements)
  pub transactions: u64,
  pub mint_start: Option<String>,
  pub mint_end: Option<String>,
}

/// An open transfer; gone from the table when it is settled
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Reservation {
  pub ticker: String,
  pub original: String,
  pub sender: String,
  #[serde(with = "u128s")]
  pub amount: u128,
  /// the transfer inscription at its creation place
  pub insc: Insc,
}

pub fn key_token(tick: &str) -> Vec<u8> {
  k(&[b"tT", tick.as_bytes()])
}
pub fn key_balance(tick: &str, script: &[u8]) -> Vec<u8> {
  k(&[b"tB", tick.as_bytes(), &[0], &lscript(script)])
}
pub fn key_wallet(script: &[u8], tick: &str) -> Vec<u8> {
  k(&[b"tW", &lscript(script), tick.as_bytes()])
}
pub fn key_reservation(seq: u32) -> Vec<u8> {
  k(&[b"tR", &be32(seq)])
}
pub fn key_note_wallet(script: &[u8], seq: u32) -> Vec<u8> {
  k(&[b"tn", &lscript(script), &be32(seq)])
}
pub fn key_note_ticker(tick: &str, seq: u32) -> Vec<u8> {
  k(&[b"tN", tick.as_bytes(), &[0], &be32(seq)])
}
/// (available, reserved) of a balance value; the script stands after them
pub fn balance_load(v: &[u8]) -> (u128, u128) {
  if v.len() < 32 {
    return (0, 0);
  }
  (u128::from_be_bytes(v[..16].try_into().unwrap()), u128::from_be_bytes(v[16..32].try_into().unwrap()))
}

fn balance_store(a: u128, r: u128) -> Vec<u8> {
  let mut v = a.to_be_bytes().to_vec();
  v.extend(r.to_be_bytes());
  v
}

pub(crate) fn get_token(ctx: &Ctx, tick: &str) -> R<Option<Token>> {
  ctx.db.get_json(ctx.w, &key_token(tick))
}

pub(crate) fn put_token(ctx: &mut Ctx, t: &Token) -> R<()> {
  ctx.db.put_json(ctx.w, &key_token(&t.ticker), t)
}

pub(crate) fn balance(ctx: &Ctx, tick: &str, script: &[u8]) -> R<(u128, u128)> {
  Ok(ctx.db.get(ctx.w, &key_balance(tick, script))?.map(|v| balance_load(&v)).unwrap_or((0, 0)))
}

/// Change a balance by (available, reserved) deltas; keeps the holder count and the wallet's ticker list
pub(crate) fn change(ctx: &mut Ctx, t: &mut Token, script: &[u8], da: i128, dr: i128) -> R<()> {
  let (a, r) = balance(ctx, &t.ticker, script)?;
  let add = |x: u128, d: i128| -> R<u128> {
    if d >= 0 {
      x.checked_add(d as u128).ok_or_else(|| "ltc20: balance overflow".to_string())
    } else {
      x.checked_sub(d.unsigned_abs()).ok_or_else(|| "ltc20: balance underflow".to_string())
    }
  };
  let (na, nr) = (add(a, da)?, add(r, dr)?);
  // BRC-20: the module script is no holder (OPI ticker_holders.rs, brc20-spec B22)
  let counts = !(ctx.cfg.chain == crate::Chain::Bitcoin && hex(script) == crate::prog::MODULE_SCRIPT);
  let before = counts && a + r > 0;
  let after = counts && na.checked_add(nr).ok_or("ltc20: balance overflow")? > 0;
  match (before, after) {
    (false, true) => t.holders += 1,
    (true, false) => t.holders -= 1,
    _ => {}
  }
  let v = balance_store(na, nr);
  ctx.db.put(ctx.w, &key_balance(&t.ticker, script), &[v.as_slice(), script].concat())?;
  ctx.db.put(ctx.w, &key_wallet(script, &t.ticker), &[])?;
  Ok(())
}

/// The decimals of a deploy (spec 3.4 step 1): absent or not a string -> 18; a string must be ASCII digits 0..=18
pub fn deploy_decimals(v: Option<&Value>) -> Option<u8> {
  match v {
    Some(Value::String(s)) => {
      if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
      }
      let n: u8 = s.parse().ok()?;
      (n <= MAX_DEC).then_some(n)
    }
    _ => Some(MAX_DEC),
  }
}

pub(crate) fn amount_field(o: &Map<String, Value>, f: &str, dec: u8) -> Option<u128> {
  match o.get(f) {
    Some(Value::String(s)) => decimal(s, dec),
    _ => None,
  }
}

/// The LTC-20 message of a created event, if it is one (spec 3.1); (object, owner, lowercase tick, original tick)
fn message(ev: &Created) -> Option<(Map<String, Value>, Vec<u8>, String, String)> {
  if ev.sent_as_fee || !text_or_json(ev.content_type.as_deref()) {
    return None;
  }
  let body = std::str::from_utf8(ev.body.as_deref()?).ok()?;
  let Value::Object(o) = crate::json::strict(body.as_bytes())? else { return None };
  if o.get("p")? != "ltc-20" {
    return None;
  }
  if ev.cursed() || ev.insc.vindicated || ev.unbound {
    return None;
  }
  let owner = ev.owner_or_destination()?;
  let Some(Value::String(tick)) = o.get("tick") else { return None };
  if !(4..=5).contains(&tick.len()) || tick.contains('\0') {
    return None;
  }
  let original = tick.clone();
  Some((o, owner, lower(&original), original))
}

pub fn created(ctx: &mut Ctx, ev: &Created) -> R<()> {
  if ctx.cfg.chain == crate::Chain::Bitcoin {
    return crate::brc20::created(ctx, ev);
  }
  let Some((o, owner, tick, original)) = message(ev) else { return Ok(()) };
  match o.get("op").and_then(Value::as_str).unwrap_or("") {
    "deploy" => deploy(ctx, ev, &o, &owner, tick, original),
    "mint" => mint(ctx, ev, &o, &owner, tick, original),
    "transfer" => transfer(ctx, ev, &o, &owner, tick, original),
    _ => Ok(()),
  }
}

fn deploy(ctx: &mut Ctx, ev: &Created, o: &Map<String, Value>, owner: &[u8], tick: String, original: String) -> R<()> {
  if get_token(ctx, &tick)?.is_some() {
    return Ok(());
  }
  let Some(dec) = deploy_decimals(o.get("dec")) else { return Ok(()) };
  let self_mint = original.len() == 5;
  if self_mint && o.get("self_mint") != Some(&Value::String("true".into())) {
    return Ok(());
  }
  let Some(mut max) = amount_field(o, "max", dec).filter(|&m| m <= maxu(dec)) else { return Ok(()) };
  if max == 0 && !self_mint {
    return Ok(());
  }
  let mut lim = if o.contains_key("lim") {
    match amount_field(o, "lim", dec).filter(|&l| l > 0 && l <= maxu(dec)) {
      Some(l) => l,
      None => return Ok(()),
    }
  } else {
    max
  };
  if self_mint && max == 0 {
    max = maxu(dec);
    if lim == 0 {
      lim = maxu(dec);
    }
  }
  let row = format!(
    "deploy-inscribe;{};{};{tick};{original};{};{dec};{};{self_mint}",
    ev.insc.id,
    hex(owner),
    dotted(max, dec),
    dotted(lim, dec)
  );
  let idx = ctx.emit(P, row);
  ctx.did(ev.insc.seq, Did::new(Did::DEPLOY, 0, &original))?;
  let t = Token {
    ticker: tick,
    original,
    deployment: ev.insc.id.clone(),
    deploy_height: ctx.h,
    deploy_event: idx,
    dec,
    max,
    lim,
    minted: 0,
    burned: 0,
    unattributed: 0,
    holders: 0,
    self_mint,
    transactions: 1,
    mint_start: None,
    mint_end: None,
  };
  // its mints name it as parent: it must be known where it sits (D6)
  if self_mint {
    ctx.follow(ev.insc.seq);
  }
  put_token(ctx, &t)
}

pub(crate) fn mint(ctx: &mut Ctx, ev: &Created, o: &Map<String, Value>, owner: &[u8], tick: String, original: String) -> R<()> {
  let Some(mut t) = get_token(ctx, &tick)? else { return Ok(()) };
  if t.self_mint && ev.parent.as_deref() != Some(t.deployment.as_str()) {
    return Ok(());
  }
  let Some(amt) = amount_field(o, "amt", t.dec).filter(|&a| a > 0 && a <= t.lim) else { return Ok(()) };
  let minted = amt.min(t.max - t.minted);
  if minted == 0 {
    return Ok(());
  }
  let parent = ev.parent.clone().unwrap_or_default();
  let row = format!("mint-inscribe;{};{};{tick};{original};{};{parent}", ev.insc.id, hex(owner), dotted(minted, t.dec));
  ctx.emit(P, row);
  ctx.did(ev.insc.seq, Did::new(Did::MINT, minted, &original))?;
  change(ctx, &mut t, owner, minted as i128, 0)?;
  t.minted += minted;
  t.transactions += 1;
  if t.mint_start.is_none() {
    t.mint_start = Some(ev.insc.id.clone());
  }
  t.mint_end = Some(ev.insc.id.clone());
  put_token(ctx, &t)
}

pub(crate) fn transfer(ctx: &mut Ctx, ev: &Created, o: &Map<String, Value>, owner: &[u8], tick: String, original: String) -> R<()> {
  let Some(mut t) = get_token(ctx, &tick)? else { return Ok(()) };
  let Some(amt) = amount_field(o, "amt", t.dec).filter(|&a| a > 0) else { return Ok(()) };
  let (available, _) = balance(ctx, &tick, owner)?;
  if amt > available {
    return Ok(());
  }
  let row = format!("transfer-inscribe;{};{};{tick};{original};{}", ev.insc.id, hex(owner), dotted(amt, t.dec));
  ctx.emit(P, row);
  ctx.did(ev.insc.seq, Did::new(Did::TRANSFER, amt, &original))?;
  // i128 holds every amount: amt <= available <= MAXU(18) < 2^127
  change(ctx, &mut t, owner, -(amt as i128), amt as i128)?;
  t.transactions += 1;
  put_token(ctx, &t)?;
  let res = Reservation { ticker: tick.clone(), original, sender: hex(owner), amount: amt, insc: ev.insc.clone() };
  ctx.db.put_json(ctx.w, &key_reservation(ev.insc.seq), &res)?;
  ctx.db.put(ctx.w, &key_note_wallet(owner, ev.insc.seq), &[])?;
  ctx.db.put(ctx.w, &key_note_ticker(&tick, ev.insc.seq), &[])?;
  ctx.follow(ev.insc.seq);
  Ok(())
}

/// The first event of a transfer inscription after its reservation settles it (spec 3.7)
pub fn moved(ctx: &mut Ctx, ev: &Moved) -> R<()> {
  if ctx.cfg.chain == crate::Chain::Bitcoin && crate::brc20::moved(ctx, ev)? {
    return Ok(());
  }
  let seq = ev.seq;
  let Some(res) = ctx.db.get_json::<Reservation>(ctx.w, &key_reservation(seq))? else { return Ok(()) };
  let mut t = get_token(ctx, &res.ticker)?.ok_or_else(|| format!("ltc20: token {} of a reservation missing", res.ticker))?;
  let sender = unhex(&res.sender).ok_or("ltc20: sender unreadable")?;
  // fee event (and a lost landing, which never comes first): refund, no spent script
  let refund = ev.fee || ev.destination.is_none();
  let spent: Option<Vec<u8>> = if refund { None } else { ev.destination.clone() };
  let receiver: Option<Vec<u8>> = match spent.as_deref() {
    None => Some(sender.clone()),
    Some([]) => Some(sender.clone()),
    Some([0x6a]) => None,
    Some(s) => Some(s.to_vec()),
  };
  let amt = res.amount as i128;
  if receiver.as_deref() == Some(sender.as_slice()) {
    change(ctx, &mut t, &sender, amt, -amt)?;
  } else {
    change(ctx, &mut t, &sender, 0, -amt)?;
    match &receiver {
      Some(r) => change(ctx, &mut t, r, amt, 0)?,
      None => t.burned += res.amount,
    }
  }
  ctx.db.del(ctx.w, &key_reservation(seq))?;
  ctx.db.del(ctx.w, &key_note_wallet(&sender, seq))?;
  ctx.db.del(ctx.w, &key_note_ticker(&res.ticker, seq))?;
  ctx.unfollow(seq);
  t.transactions += 1;
  put_token(ctx, &t)?;
  let id = &res.insc.id;
  let spent_hex = spent.as_deref().map(hex);
  let row = format!(
    "transfer-transfer;{id};{};{};{};{};{}",
    res.sender,
    spent_hex.clone().unwrap_or_default(),
    res.ticker,
    res.original,
    dotted(res.amount, t.dec)
  );
  ctx.emit(P, row);
  // BRC-20 onto the module script: booked like any script above, and the tokens go into the EVM (OPI
  // brc20_transfer_transfer, brc20-spec X3/P6)
  if ctx.cfg.chain == crate::Chain::Bitcoin && spent_hex.as_deref() == Some(crate::prog::MODULE_SCRIPT) {
    crate::brc20::deposit(ctx, &res.sender, &res.ticker, crate::amount::scaled_u128(res.amount, t.dec), id)?;
  }
  Ok(())
}
