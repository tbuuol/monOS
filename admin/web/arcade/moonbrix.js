// MoonBrix in the browser (Plan /state/log/moonbrix-s4-plan-2026-12-19.md, Spec /state/log/moonbrix-spec.md):
// the commands as bytes, exactly as chaind-moonbrix cmd.rs writes them ("MB", command number, fields). The box never
// encodes: the page sends only the payload (/api/mbtx on Kotia, /api/ord/mb on tLTC/tBTC) and checks the offered
// transaction before signing. Activation (0) and fees (1) are not here: the owner sends those himself.
//
// Field forms: str = varint length + UTF-8, var = LEB128 (7 bits, low first), ip = 4 bytes, id = 32 bytes in the order a
// txid is shown, key = 33 bytes (compressed), addr = kind of address + its hash (Addr in wire.rs).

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
  }
  return w.done();
}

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

/** Cipher for the receiver's key (33 bytes): one-time key (33) | nonce (12) | AES-256-GCM(text) */
export async function seal(secp, receiverPub, text) {
  const eph = (secp.utils.randomSecretKey ?? secp.utils.randomPrivateKey)();
  const k = await aesKey(secp, eph, receiverPub);
  const nonce = crypto.getRandomValues(new Uint8Array(12));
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

// ------------------------------------------------------------------ Wallet proofs (23)

/** The text a proof signs (rules.rs proof_message) */
export const proofMessage = (owner, coin, address) => `${owner} ${coin} ${address}`;

function compact(n) { return n < 253 ? [n] : [253, n & 0xff, n >> 8]; }
/** The digest a proof signs: sha256d(compact(magic) magic compact(msg) msg) (rules.rs proof_digest) */
export function proofDigest(sha256, message) {
  const m = te.encode(WALLET_MAGIC), t = te.encode(message);
  return sha256(sha256(Uint8Array.from([...compact(m.length), ...m, ...compact(t.length), ...t])));
}
