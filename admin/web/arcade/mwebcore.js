// MWEB im Browser (Nutzer 2026-12-21, Plan /state/log/mweb-plan-2026-12-21.md): Schluessel, Adresse und das Pruefen,
// ob ein MWEB-Ausgang einem gehoert – genau wie Litecoin Core (litecoin-24 src/libmw):
//   Hashes        Hasher.h: BLAKE3(Tag-Byte || Daten), Tags A B D N O P Q R S T X Y
//   Schluessel    scriptpubkeyman.cpp: Scan-Key m/0'/100'/0', Spend-Key m/0'/100'/1' (aus denselben 12 Woertern)
//   Unteradresse  KeyDerivation.cpp DeriveSubaddress: B_i = B + H(A, i LE32, a)·G, A_i = a·B_i
//   Scannen       Keychain.cpp ScanOutput: View-Tag, Unteradresse, Betrag/Nonce entmaskieren, Commitment, Ke pruefen
//   Commitment    secp256k1-zkp blind_switch + pedersen_commit (Generatoren H und J aus dem Code)
// Scan- und Spend-Key verlassen den Browser nie; die Box liefert jedem denselben ganzen Index.
import * as C from './crypto.js?v=17';

const P = 0xfffffffffffffffffffffffffffffffffffffffffffffffffffffffefffffc2fn;
const N = 0xfffffffffffffffffffffffffffffffebaaedce6af48a03bbfd25e8cd0364141n;
const Pt = C.secp256k1.Point;
const G = Pt.BASE;

// ---------------------------------------------------------------- BLAKE3 (die Hashes hier bleiben unter 1024 Byte = ein Chunk; laenger nur die Nummer einer Transaktion)
const IV = new Uint32Array([0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]);
const PERM = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const rotr = (x, n) => (x >>> n) | (x << (32 - n));
function compress(cv, m, len, flags, counter = 0) {
  const v = new Uint32Array(16);
  v.set(cv, 0); v.set(IV.subarray(0, 4), 8); v[12] = counter; v[13] = 0; v[14] = len; v[15] = flags;
  let s = m.slice();
  const g = (a, b, c, d, x, y) => {
    v[a] = v[a] + v[b] + x; v[d] = rotr(v[d] ^ v[a], 16); v[c] = v[c] + v[d]; v[b] = rotr(v[b] ^ v[c], 12);
    v[a] = v[a] + v[b] + y; v[d] = rotr(v[d] ^ v[a], 8); v[c] = v[c] + v[d]; v[b] = rotr(v[b] ^ v[c], 7);
  };
  for (let r = 0; r < 7; r++) {
    g(0, 4, 8, 12, s[0], s[1]); g(1, 5, 9, 13, s[2], s[3]); g(2, 6, 10, 14, s[4], s[5]); g(3, 7, 11, 15, s[6], s[7]);
    g(0, 5, 10, 15, s[8], s[9]); g(1, 6, 11, 12, s[10], s[11]); g(2, 7, 8, 13, s[12], s[13]); g(3, 4, 9, 14, s[14], s[15]);
    if (r < 6) { const t = new Uint32Array(16); for (let i = 0; i < 16; i++) t[i] = s[PERM[i]]; s = t; }
  }
  const out = new Uint32Array(8);
  for (let i = 0; i < 8; i++) out[i] = v[i] ^ v[i + 8];
  return out;
}
/** Ein Chunk (bis 1024 Byte), der `counter`-te seines Baums; `root`: er ist der ganze Baum */
function chunk1(data, counter, root) {
  let cv = IV.slice();
  const blocks = Math.max(1, Math.ceil(data.length / 64));
  for (let b = 0; b < blocks; b++) {
    const chunk = new Uint8Array(64);
    const part = data.subarray(b * 64, b * 64 + 64);
    chunk.set(part);
    const m = new Uint32Array(16);
    for (let i = 0; i < 16; i++) m[i] = chunk[4 * i] | (chunk[4 * i + 1] << 8) | (chunk[4 * i + 2] << 16) | (chunk[4 * i + 3] << 24);
    let flags = 0;
    if (b === 0) flags |= 1;                       // CHUNK_START
    if (b === blocks - 1) flags |= root ? 2 | 8 : 2;   // CHUNK_END | ROOT
    cv = compress(cv, m, part.length, flags, counter);
  }
  return cv;
}
/** Laengere Eingaben: ein Baum aus Chunks, links immer die groesste Zweierpotenz */
function tree(data, counter, root) {
  if (data.length <= 1024) return chunk1(data, counter, root);
  let left = 1024;
  while (left * 2 < data.length) left *= 2;
  const m = new Uint32Array(16);
  m.set(tree(data.subarray(0, left), counter, false), 0);
  m.set(tree(data.subarray(left), counter + left / 1024, false), 8);
  return compress(IV, m, 64, root ? 4 | 8 : 4);   // PARENT | ROOT
}
export function blake3(data) {
  const cv = tree(data, 0, true), o = new Uint8Array(32);
  for (let i = 0; i < 8; i++) { o[4 * i] = cv[i]; o[4 * i + 1] = cv[i] >>> 8; o[4 * i + 2] = cv[i] >>> 16; o[4 * i + 3] = cv[i] >>> 24; }
  return o;
}
const TAG = (c) => new Uint8Array([c.charCodeAt(0)]);
export const hashed = (tag, ...parts) => blake3(C.concatBytes(TAG(tag), ...parts));

// ---------------------------------------------------------------- Zahlen und Punkte
const big = (b) => BigInt(`0x${C.bytesToHex(b) || '0'}`);
const b32 = (n) => C.hexToBytes(n.toString(16).padStart(64, '0'));
const mod = (a, m) => ((a % m) + m) % m;
function pow(b, e, m) { let r = 1n; b = mod(b, m); while (e > 0n) { if (e & 1n) r = r * b % m; b = b * b % m; e >>= 1n; } return r; }
const inv = (a) => pow(a, N - 2n, N);
const point = (b) => Pt.fromBytes ? Pt.fromBytes(b) : Pt.fromHex(C.bytesToHex(b));
const ser = (p) => (p.toBytes ? p.toBytes(true) : p.toRawBytes(true));
const mul = (p, k) => p.multiply(mod(k, N));
// Scannen: Ke·a ohne Zeit-Ausgleich (nur im eigenen Browser, ~3x schneller als multiply)
const mulFast = (p, k) => (p.multiplyUnsafe ? p.multiplyUnsafe(mod(k, N)) : mul(p, k));
const le64 = (b) => { let v = 0n; for (let i = 7; i >= 0; i--) v = (v << 8n) | BigInt(b[i]); return v; };
const u64le = (v) => { const o = new Uint8Array(8); for (let i = 0; i < 8; i++) { o[i] = Number(v & 0xffn); v >>= 8n; } return o; };
const u32le = (v) => new Uint8Array([v & 255, (v >>> 8) & 255, (v >>> 16) & 255, (v >>> 24) & 255]);

// Generator H (secp256k1-zkp generator/main_impl.h secp256k1_generator_const_h: x || y)
const H = point(C.hexToBytes('0450929b74c1a04954b78b4b6035e97a5e078a5a0f28ec96d547bfee9ace803ac0'
  + '31d3c6863973926e049e637cb1b5f40a36dac28af1766968c30c2313f3a38904'));
// Generator J (libmw crypto/secp256k1-zkp.h GENERATOR_J_PUB, als secp256k1_pubkey: x und y je 32 Byte little-endian)
const JRAW = '5f1521369393012a8d8b397e9bf454292f5a1b3d388516c2f303fc9567f560b8'
  + '3ac4c5a6dca20159fc56cf749aa6a565316aa50374423f42538faa2cd3093fa4';
const J = (() => {
  const r = C.hexToBytes(JRAW);
  const x = r.subarray(0, 32).slice().reverse(), y = r.subarray(32, 64).slice().reverse();
  return point(C.concatBytes(new Uint8Array([4]), x, y));
})();

/** Pedersen-Commitment v·H + x·G, 33 Byte wie secp256k1_pedersen_commitment_serialize (9 ^ y quadratischer Rest) */
function commitBytes(x, v) {
  const c = (v > 0n ? mul(H, v) : Pt.ZERO).add(mul(G, x)).toAffine();
  const quad = pow(c.y, (P - 1n) / 2n, P) === 1n;
  return C.concatBytes(new Uint8Array([quad ? 8 : 9]), b32(c.x));
}
/** secp256k1_blind_switch: x + SHA256(commit(x, v) || x·J) */
export function blindSwitch(x, v) {
  const h = C.sha256(C.concatBytes(commitBytes(x, v), ser(mul(J, x))));
  return mod(x + big(h), N);
}
/** Commitment::Switch(pre_blind, value) */
export const switchCommit = (preBlind, v) => commitBytes(blindSwitch(preBlind, v), v);

// ---------------------------------------------------------------- Schluessel und Adresse
/** Aus den 12 Woertern: {a (Scan-Secret, BigInt), B (Spend-Pubkey, Punkt)}; der Spend-Key selbst wird nicht behalten */
export function keysOf(words) {
  const root = C.HDKey.fromMasterSeed(C.mnemonicToSeed(C.normalizeWords(words)));
  const a = big(root.derive("m/0'/100'/0'").privateKey);
  const B = point(root.derive("m/0'/100'/1'").publicKey);
  return { a, B };
}
/** Der Spend-Pubkey der Unteradresse i (Punkt): mehr braucht der Scan nicht */
export const spendKey = (k, i) => k.B.add(mul(G, big(hashed('A', u32le(i), b32(k.a)))));
/** Unteradresse i: {A, B} (Punkte) */
export function subaddress(k, i) {
  const Bi = spendKey(k, i);
  return { A: mul(Bi, k.a), B: Bi };
}
const CHARS = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l';
function polymod(v) {
  const GEN = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
  let c = 1;
  for (const x of v) { const b = c >>> 25; c = ((c & 0x1ffffff) << 5) ^ x; for (let i = 0; i < 5; i++) if ((b >>> i) & 1) c ^= GEN[i]; }
  return c;
}
/** Bech32 (nicht m) ohne Laengengrenze, wie key_io.cpp: hrp, Version 0, A||B in 5-Bit */
export function addressOf(sub, hrp = 'tmweb') {
  const bytes = C.concatBytes(ser(sub.A), ser(sub.B));
  const d = [0];
  let acc = 0, bits = 0;
  for (const b of bytes) { acc = (acc << 8) | b; bits += 8; while (bits >= 5) { bits -= 5; d.push((acc >>> bits) & 31); } }
  if (bits) d.push((acc << (5 - bits)) & 31);
  const hx = [...hrp].map((c) => c.charCodeAt(0) >> 5).concat([0], [...hrp].map((c) => c.charCodeAt(0) & 31));
  const pm = polymod([...hx, ...d, 0, 0, 0, 0, 0, 0]) ^ 1;
  const chk = [0, 1, 2, 3, 4, 5].map((i) => (pm >>> (5 * (5 - i))) & 31);
  return `${hrp}1${[...d, ...chk].map((x) => CHARS[x]).join('')}`;
}

// ---------------------------------------------------------------- Scannen
/**
 * Ein Ausgangs-Datensatz der Box (157 Byte, chaind mweb store.rs): flags | id | commitment | Ke | Ko | Tag | Betrag | Nonce.
 * `subs`: Map Spend-Pubkey (hex, 33 Byte) -> Unteradress-Index. Ergebnis: null oder {id, value, index}.
 */
export function scan(rec, a, subs) {
  if (rec[0] !== 1) return null;
  const ke = rec.subarray(66, 99), ko = rec.subarray(99, 132), tag = rec[132];
  let Ke, S;
  try { Ke = point(ke); S = ser(mulFast(Ke, a)); } catch { return null; }
  if (hashed('T', S)[0] !== tag) return null;
  const t = hashed('D', S);
  const k = big(hashed('O', t));
  let Bi;
  try { Bi = mul(point(ko), inv(k)); } catch { return null; }
  const bHex = C.bytesToHex(ser(Bi));
  const index = subs.get(bHex);
  if (index === undefined) return null;
  const Ai = mul(Bi, a);
  const value = le64(rec.subarray(133, 141)) ^ le64(hashed('Y', t));
  const mask = hashed('X', t);
  const nonce = rec.subarray(141, 157).map((x, i) => x ^ mask[i]);
  if (C.bytesToHex(switchCommit(big(hashed('B', t)), value)) !== C.bytesToHex(rec.subarray(33, 66))) return null;
  const s = big(hashed('S', ser(Ai), ser(Bi), u64le(value), nonce));
  if (C.bytesToHex(ser(mul(Bi, s))) !== C.bytesToHex(ke)) return null;
  // Commitment, Ke und Ko: zum Ausgeben (mwebtx.js makeInput)
  return { id: C.bytesToHex(rec.subarray(1, 33)), value, index, commit: C.bytesToHex(rec.subarray(33, 66)), ke: C.bytesToHex(ke), ko: C.bytesToHex(ko) };
}

/** Fuer Tests: einen Ausgang an eine Unteradresse bauen wie Output::Create (ohne Range-Proof und Signatur) */
export function makeOutputRecord(sub, value, senderKey) {
  const n = hashed('N', b32(senderKey)).subarray(0, 16);
  const s = big(hashed('S', ser(sub.A), ser(sub.B), u64le(value), n));
  const e = hashed('D', ser(mul(sub.A, s)));
  const Ko = mul(sub.B, big(hashed('O', e)));
  const Ke = mul(sub.B, s);
  const commit = switchCommit(big(hashed('B', e)), value);
  const mv = u64le(value ^ le64(hashed('Y', e)));
  const mn = n.map((x, i) => x ^ hashed('X', e)[i]);
  const tag = hashed('T', ser(mul(sub.A, s)))[0];
  return C.concatBytes(new Uint8Array([1]), new Uint8Array(32), commit, ser(Ke), ser(Ko), new Uint8Array([tag]), mv, mn);
}
export const _t = { commitBytes, big, b32, H, J, G, N, mul, ser, point, mod, le64, u64le, u32le };
