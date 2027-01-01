// MoonBrix in the browser (Plan /state/log/moonbrix-s4-plan-2026-12-19.md, Spec /state/log/moonbrix-spec.md):
// the commands as bytes, exactly as chaind-moonbrix cmd.rs writes them ("MB", command number, fields). The box never
// encodes: the page sends only the payload (/api/mbtx on Kotia, /api/ord/mb on tLTC/tBTC) and checks the offered
// transaction before signing. Activation (0) and fees (1) are not here: the owner sends those himself.
//
// Field forms: str = varint length + UTF-8, var = LEB128 (7 bits, low first), ip = 4 bytes, id = 32 bytes in the order a
// txid is shown, key = 33 bytes (compressed), addr = kind of address + its hash (Addr in wire.rs).
import { read } from './kit.js?v=6';

const te = new TextEncoder();
export const MARKER = te.encode('MB');

/** The rights an app asks for (bits), as cmd.rs APP_RIGHTS */
export const APP_RIGHTS = [[1, 'wallet'], [2, 'multiplayer'], [4, 'media'], [8, 'pictures'], [16, 'notify'], [32, 'contacts'], [64, 'groups']];

/** Wallet proof magic (spec 10) */
export const WALLET_MAGIC = 'MoonBrix Signed Message:\n';

const ADDR = [/^76a914([0-9a-f]{40})88ac$/, /^a914([0-9a-f]{40})87$/, /^0014([0-9a-f]{40})$/, /^0020([0-9a-f]{64})$/, /^5120([0-9a-f]{64})$/];

class Wr {
  constructor() { this.b = []; }
  u8(v) { if (!Number.isInteger(v) || v < 0 || v > 255) throw new Error('byte out of range'); this.b.push(v); return this; }
  var(v) {
    let n = BigInt(v);
    if (n < 0n || n > 0xffffffffffffffffn) throw new Error('number out of range');
    for (;;) { const byte = Number(n & 0x7fn); n >>= 7n; if (n === 0n) { this.b.push(byte); return this; } this.b.push(byte | 0x80); }
  }
  str(s) { const e = te.encode(String(s)); this.var(e.length); this.b.push(...e); return this; }
  raw(a, len) {
    const u = a instanceof Uint8Array ? a : Uint8Array.from(a);
    if (len !== undefined && u.length !== len) throw new Error(`expected ${len} bytes, got ${u.length}`);
    for (const x of u) this.b.push(x);
    return this;
  }
  /** `addr`, from the output script (hex) that pays the address: 0 P2PKH, 1 P2SH, 2 P2WPKH, 3 P2WSH, 4 P2TR */
  addr(script) {
    const s = String(script || '');
    for (const [kind, form] of ADDR.entries()) { const m = form.exec(s); if (m) return this.u8(kind).raw(unhex(m[1])); }
    throw new Error('this kind of address cannot receive in MoonBrix');
  }
  done() { return Uint8Array.from(this.b); }
}

/** Die Zeile dieses Befehls in der Activity (kit.js sendTx `log`): `what` ist die Frage der Karte, `lines` ihre Zeilen, `more` was der
 *  Aufrufer dazu weiss. false: Nachrichten und der Schluessel dafuer stehen dort nicht */
export function entry(c, what, lines = [], more = null) {
  const t = c.cmd, to = lines.find(([k]) => k === 'To')?.[1];
  if (more === false || t === 'message' || t === 'msgKey') return false;
  const kind = /^nft/.test(t) ? 'nft' : /^swap/.test(t) ? 'swap' : /^(ip|tld|list|wallets)/.test(t) ? 'name'
    : /^(propCreate|tokenSend|mint|sell|sellCancel|accept|pay)$/.test(t) ? 'token' : /^(app|inscribe|part|meta|move|file|folder)/.test(t) ? 'app' : 'other';
  return { kind, text: String(what || '').replace(/\?$/, ''), ...(to ? { addr: to } : {}), ...more };
}

export const hex = (u) => Array.from(u, (b) => b.toString(16).padStart(2, '0')).join('');
export function unhex(s) {
  s = String(s || '').trim();
  if (s.length % 2 || /[^0-9a-fA-F]/.test(s)) throw new Error('not hex');
  return Uint8Array.from(s.match(/../g) || [], (h) => parseInt(h, 16));
}
/** A txid (hex, as shown) as an id field; '' / null = 32 zero bytes (none) */
export const id = (h) => (h ? unhex(h) : new Uint8Array(32));
/** "1.2.3.4" -> 4 bytes */
export function ip(s) {
  const p = String(s).trim().split('.');
  if (p.length !== 4 || p.some((x) => !/^\d{1,3}$/.test(x) || Number(x) > 255)) throw new Error(`${s} is not an IP (like 10.0.0.1)`);
  return Uint8Array.from(p.map(Number));
}

const OPS = {
  activate: 0, setFees: 1, tldClaim: 2, tldGive: 3, listMode: 4, listAdd: 5, listRemove: 6, listClear: 7, ipLimit: 8, ipClaim: 9, ipGive: 10, ipName: 11,
  msgKey: 12, inscribe: 13, part: 14, meta: 15, folder: 16, file: 17, fileDelete: 18, propCreate: 19, tokenSend: 20, mint: 21,
  message: 22, wallets: 23, swapOffer: 24, swapTake: 25, swapCancel: 26, app: 27,
  nftMint: 28, nftSend: 29, nftData: 30, sell: 31, sellCancel: 32, accept: 33, pay: 34, folderDelete: 35, move: 36,
};
// The address a command means is its last field `to` (user 2026-12-25), here as its output script (hex): every command is a
// transaction to oneself, no coins go to the other address.

function putPrices(w, p) {
  if (!p.length || p.some(([l], i) => l < 1 || (i && l <= p[i - 1][0]))) throw new Error('prices: at least one, lengths from 1 and rising');
  w.var(p.length); for (const [l, v] of p) w.u8(l).var(v);
}
/** One command {cmd: name, ...fields} as payload bytes */
export function encode(c) {
  const op = OPS[c.cmd];
  if (op === undefined) throw new Error(`unknown MoonBrix command ${c.cmd}`);
  const w = new Wr().raw(MARKER).var(op);
  switch (c.cmd) {
    // 0/1 (Nutzer 2026-12-19: Werkzeug nur fuer Kotia): prices = [[ab Laenge, Preis], ...], mono = Verweis (nur Kotia)
    case 'activate': w.str(c.text).raw(id(c.genesis), 32).str(c.fee); putPrices(w, c.prices); if (c.mono) w.raw(id(c.mono), 32); w.raw(new TextEncoder().encode(c.message ?? '')); break;
    case 'setFees': w.str(c.fee); putPrices(w, c.prices); break;
    case 'tldClaim': w.str(c.tld).u8(c.mode).str(c.message ?? ''); break;
    case 'tldGive': case 'listAdd': case 'listRemove': w.str(c.tld).addr(c.to); break;
    case 'listClear': w.str(c.tld); break;
    case 'listMode': w.str(c.tld).u8(c.mode); break;
    case 'ipLimit': w.str(c.tld).var(c.limit); break;
    case 'ipClaim': w.str(c.tld).raw(ip(c.ip)); break;
    case 'ipGive': w.str(c.tld).raw(ip(c.ip)).addr(c.to); break;
    case 'ipName': w.str(c.tld).raw(ip(c.ip)).str(c.name); break;
    case 'msgKey': w.str(c.tld).raw(ip(c.ip)).raw(c.key, 33); break;
    case 'inscribe': w.str(c.mime).str(c.name ?? '').raw(c.data); break;
    case 'part': w.raw(c.data); break;
    case 'meta':
      w.u8(c.head ? 1 : 0).raw(id(c.next), 32).var(c.parts.length);
      for (const p of c.parts) w.raw(id(p), 32);
      if (c.head) w.str(c.head.mime).str(c.head.name).raw(c.head.sha, 32);
      break;
    case 'folder': case 'fileDelete': w.str(c.tld).raw(ip(c.ip)).str(c.path); break;
    case 'file': w.str(c.tld).raw(ip(c.ip)).str(c.path).raw(id(c.id), 32); break;
    case 'propCreate':
      if (!Number.isInteger(c.kind) || c.kind < 0 || c.kind > 4) throw new Error('property kind is 0 to 4');
      w.str(c.tld).raw(ip(c.ip)).u8(c.kind).str(c.name).str(c.ticker);
      if (c.kind === 0 || c.kind === 2) w.var(c.supply);
      break;
    case 'tokenSend': w.str(c.ticker).var(c.amount).addr(c.to); break;
    case 'mint': w.str(c.ticker).var(c.amount); break;
    case 'message': w.str(c.tld).raw(ip(c.ip)).raw(c.cipher); break;
    case 'wallets':
      w.var(c.set);
      if (c.proofs.length > 7) throw new Error('at most 7 wallet proofs');
      for (const [coin, addr, sig] of c.proofs) { const ce = te.encode(coin), ae = te.encode(addr); w.u8(ce.length).raw(ce).u8(ae.length).raw(ae).raw(sig, 65); }
      break;
    case 'swapOffer': w.u8(c.x).var(c.n).u8(c.y).var(c.m).u8(c.dmin).raw(c.key, 33).var(c.exp); break;
    case 'swapTake': w.raw(id(c.offer), 32).raw(c.h, 32).u8(c.d).raw(c.key, 33).raw(id(c.lock), 32).var(c.vout).var(c.t); break;
    case 'swapCancel': w.raw(id(c.offer), 32); break;
    case 'app':
      w.str(c.tld).raw(ip(c.ip)).str(c.name).str(c.about ?? '').str(c.version ?? '').str(c.genre ?? '').str(c.players ?? '')
        .raw(id(c.play), 32).raw(id(c.cover), 32).raw(id(c.icon), 32).var(c.rights ?? 0);
      break;
    // NFTs and DEX (user 2026-12-25). Amounts and prices in the smallest unit; `nfts` [from, to] instead of `amount`
    case 'nftMint': w.str(c.ticker).str(c.grant ?? ''); break;
    case 'nftSend': w.str(c.ticker).var(c.from).var(c.last).addr(c.to); break;
    case 'nftData': w.str(c.ticker).var(c.id).u8(c.field).str(c.text ?? ''); break;
    case 'sell':
      w.raw(id(c.replaces), 32).str(c.ticker).u8(c.nfts ? 1 : 0);
      if (c.nfts) w.var(c.nfts[0]).var(c.nfts[1]); else w.var(c.amount);
      w.var(c.price).u8(c.window);
      break;
    case 'sellCancel': w.raw(id(c.offer), 32); break;
    case 'accept': w.raw(id(c.offer), 32).var(c.amount); break;
    case 'pay': w.raw(id(c.accept), 32); break;
    case 'folderDelete': w.str(c.tld).raw(ip(c.ip)).str(c.path); break;
    case 'move': w.str(c.tld).raw(ip(c.ip)).str(c.path).str(c.dest); break;
  }
  return w.done();
}

const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
/** The output script (hex) of a P2PKH address with the version byte `pkh`; anything else throws */
export function p2pkh(sha256, addr, pkh) {
  const bad = () => new Error(`${addr} is not a Kotia address`);
  let n = 0n;
  for (const ch of String(addr)) { const v = B58.indexOf(ch); if (v < 0) throw bad(); n = n * 58n + BigInt(v); }
  const h = n.toString(16).padStart(50, '0');
  if (h.length !== 50) throw bad();
  const b = unhex(h);
  if (b[0] !== pkh || hex(sha256(sha256(b.subarray(0, 21))).subarray(0, 4)) !== h.slice(42)) throw bad();
  return `76a914${h.slice(2, 42)}88ac`;
}

/** "1.5" with `dec` places -> the smallest units as BigInt (user 2026-12-25: divisible 1 = 0.00000001, else 1 = 1) */
export function units(text, dec) {
  const t = read(String(text ?? ''));   // "5,000" is never silently 5 (kit.js)
  if (!t) throw new Error('Please enter an amount.');
  const [a, b = ''] = t.split('.'), f = b.replace(/0+$/, '');
  if (f.length > dec) throw new Error(dec ? `At most ${dec} places after the point.` : 'Whole pieces only: this token cannot be divided.');
  const v = BigInt(a) * 10n ** BigInt(dec) + BigInt((f + '0'.repeat(dec)).slice(0, dec) || '0');
  if (v < 1n || v > 0xffffffffffffffffn) throw new Error(v < 1n ? 'The amount must be more than 0.' : 'This amount is too large.');
  return v;
}
/** Smallest units (text, number, BigInt) -> "1.5" */
export function amount(v, dec) {
  const n = BigInt(v), one = 10n ** BigInt(dec);
  const f = dec ? String(n % one).padStart(dec, '0').replace(/0+$/, '') : '';
  return `${n / one}${f ? `.${f}` : ''}`;
}
/** Price of `got` out of an offer of `whole` for `price`: rounded up, exactly as chaind (dex.rs) */
export const priceOf = (got, price, whole) => (BigInt(got) * BigInt(price) + BigInt(whole) - 1n) / BigInt(whole);

/** Rights names -> bits */
export const rightsBits = (names) => APP_RIGHTS.filter(([, n]) => names.includes(n)).reduce((a, [b]) => a | b, 0);

// ------------------------------------------------------------------ Taproot envelope (tLTC / tBTC)

function push(s, d) {
  if (d.length < 0x4c) s.push(d.length);
  else if (d.length <= 0xff) s.push(0x4c, d.length);
  else s.push(0x4d, d.length & 0xff, d.length >> 8);
  for (const x of d) s.push(x);
}
/** The leaf chaind's mb_outputs builds: <x> OP_CHECKSIG OP_FALSE OP_IF "MB" <pieces of 520> OP_ENDIF (extract.rs) */
export function envelope(x, payload) {
  const s = [];
  push(s, x); s.push(0xac, 0x00, 0x63);
  push(s, MARKER);
  for (let i = MARKER.length; i < payload.length; i += 520) push(s, payload.subarray(i, i + 520));
  s.push(0x68);
  return Uint8Array.from(s);
}

/** Does an offered transaction carry exactly this payload in its OP_RETURN outputs (in order)? scripts: hex list */
export function carries(scripts, payload) {
  const parts = [];
  for (const h of scripts) {
    const s = unhex(h);
    if (s[0] !== 0x6a) continue;
    let i = 1;
    while (i < s.length) {
      const op = s[i++];
      let n = op;
      if (op === 0x4c) n = s[i++];
      else if (op === 0x4d) { n = s[i] | (s[i + 1] << 8); i += 2; }
      else if (op === 0x4e) { n = s[i] | (s[i + 1] << 8) | (s[i + 2] << 16) | (s[i + 3] << 24); i += 4; }
      else if (op > 0x4b) return false;
      parts.push(s.subarray(i, i + n)); i += n;
    }
  }
  const got = new Uint8Array(parts.reduce((a, p) => a + p.length, 0));
  let o = 0; for (const p of parts) { got.set(p, o); o += p.length; }
  return got.length === payload.length && got.every((b, k) => b === payload[k]);
}

// ------------------------------------------------------------------ Messages (22): ECDH + HKDF-SHA256 + AES-256-GCM

const INFO = te.encode('MoonBrix message');

async function aesKey(secp, priv, pub) {
  const shared = secp.getSharedSecret(priv, pub, true).subarray(1); // x of the shared point
  const ikm = await crypto.subtle.importKey('raw', shared, 'HKDF', false, ['deriveKey']);
  return crypto.subtle.deriveKey({ name: 'HKDF', hash: 'SHA-256', salt: new Uint8Array(0), info: INFO }, ikm, { name: 'AES-GCM', length: 256 }, false, ['encrypt', 'decrypt']);
}

// The one-time key comes from the sender's own private key, the nonce (random, open in the cipher) and the receiver's key (user 2026-12-31):
// new for every message, nobody else can work it out, and the sender can again on any device. For the receiver nothing is different.
const OWN = te.encode('MoonBrix one-time key');
async function oneTime(priv, nonce, receiverPub) {
  const k = await crypto.subtle.importKey('raw', priv, { name: 'HMAC', hash: 'SHA-256' }, false, ['sign']);
  return new Uint8Array(await crypto.subtle.sign('HMAC', k, Uint8Array.from([...OWN, ...nonce, ...receiverPub])));
}
const same = (a, b) => a.length === b.length && a.every((x, i) => x === b[i]);

/** Cipher for the receiver's key (33 bytes), from the sender's private key: one-time key (33) | nonce (12) | AES-256-GCM(text) */
export async function seal(secp, priv, receiverPub, text) {
  const nonce = crypto.getRandomValues(new Uint8Array(12)), eph = await oneTime(priv, nonce, receiverPub);
  const k = await aesKey(secp, eph, receiverPub);
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv: nonce }, k, te.encode(text)));
  const out = new Uint8Array(33 + 12 + ct.length);
  out.set(secp.getPublicKey(eph, true)); out.set(nonce, 33); out.set(ct, 45);
  return out;
}

/** Open a cipher with the receiver's private key; null if it is not for this key */
export async function open(secp, priv, cipher) {
  try {
    const c = cipher instanceof Uint8Array ? cipher : unhex(cipher);
    const k = await aesKey(secp, priv, c.subarray(0, 33));
    return new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: c.subarray(33, 45) }, k, c.subarray(45)));
  } catch { return null; }
}

/** Open a cipher this private key sent to `receiverPub`; null if it did not, or if it was sent before 2026-12-31 (its one-time key was random) */
export async function openOwn(secp, priv, receiverPub, cipher) {
  try {
    const c = cipher instanceof Uint8Array ? cipher : unhex(cipher), eph = await oneTime(priv, c.subarray(33, 45), receiverPub);
    if (!same(secp.getPublicKey(eph, true), c.subarray(0, 33))) return null;
    const k = await aesKey(secp, eph, receiverPub);
    return new TextDecoder().decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: c.subarray(33, 45) }, k, c.subarray(45)));
  } catch { return null; }
}

// ------------------------------------------------------------------ Wallet proofs (23)

/** The text a proof signs (rules.rs proof_message) */
export const proofMessage = (owner, coin, address) => `${owner} ${coin} ${address}`;

function compact(n) { return n < 253 ? [n] : [253, n & 0xff, n >> 8]; }
/** The digest a proof signs: sha256d(compact(magic) magic compact(msg) msg) (rules.rs proof_digest) */
export function proofDigest(sha256, message) {
  const m = te.encode(WALLET_MAGIC), t = te.encode(message);
  return sha256(sha256(Uint8Array.from([...compact(m.length), ...m, ...compact(t.length), ...t])));
}
