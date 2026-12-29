// MWEB-Transaktionen bauen und pruefen (Nutzer 2026-12-21, Plan /state/log/mweb-senden-plan-2026-12-21.md), genau wie
// Litecoin Core (litecoin-24 src/libmw):
//   Ausgang   models/tx/Output.cpp Output::Create (Stealth: n, s, e, Ko, Ke, Maske, Range-Proof, Signatur des Senders)
//   Eingang   models/tx/Input.cpp Input::Create (Stealth-Schluessel K_i, k_agg = k_i + H(K_i||K_o)·k_o)
//   Kernel    models/tx/Kernel.cpp Kernel::Create (Gebuehr, Peg-in, Peg-outs, Stealth-Excess)
//   Ganzes    wallet/sign.cpp SignTx (kernel_offset, stealth_offset), Transaction.cpp (sortiert nach ID)
//   Pruefen   TxBody.cpp ValidateCrypto, KernelSumValidator, StealthSumValidator, mweb_policy.cpp
// Range-Proofs, Schnorr-Signaturen und Pedersen kommen aus secp256k1-zkp selbst (mweb.wasm, mwebzkp.js). Die
// Schluessel bleiben in diesem Browser.
import * as Z from './mwebzkp.js?v=1';
import * as M from './mwebcore.js?v=5';
import * as C from './crypto.js?v=18';

const { big, b32, G, N, mul, ser, point, mod, le64, u64le, u32le } = M._t;
const cat = (...x) => C.concatBytes(...x);
const hx = (b) => C.bytesToHex(b);
const TXT = new TextEncoder();

// ---------------------------------------------------------------- Bausteine
/** SecretKey::FromHash: der Hash selbst, wenn er ein gueltiger Schluessel ist, sonst "MWEB hash-to-scalar" mit Zaehler */
export function scalar(h) {
  let k = big(h);
  for (let n = 0; k === 0n || k >= N; n++) k = big(M.blake3(cat(TXT.encode('MWEB hash-to-scalar'), h, u32le(n))));
  return k;
}
const H = (tag, ...p) => scalar(M.hashed(tag, ...p));
/** zufaelliger Schluessel (SecretKey::Random) */
export function random() {
  for (;;) { const k = big(crypto.getRandomValues(new Uint8Array(32))); if (k > 0n && k < N) return k; }
}
/** CompactSize (Bitcoin serialize.h) */
export function compact(n) {
  if (n < 0xfd) return new Uint8Array([n]);
  if (n <= 0xffff) return new Uint8Array([0xfd, n & 255, n >> 8]);
  return cat(new Uint8Array([0xfe]), u32le(n));
}
/** VARINT (Bitcoin serialize.h WriteVarInt, NONNEGATIVE_SIGNED) */
export function varint(v) {
  v = BigInt(v);
  const o = [];
  let first = true;
  for (;;) { o.unshift(Number(v & 0x7fn) | (first ? 0 : 0x80)); first = false; if (v <= 0x7fn) break; v = (v >> 7n) - 1n; }
  return new Uint8Array(o);
}
const vec = (b) => cat(compact(b.length), b);
const P = (k) => mul(G, k);
const pub = (k) => ser(P(k));
/** Weight.h: Ausgang 18, Kernel mit Stealth 3, Peg-out-Skript 1 je angefangene 42 Byte, Eingang 0 */
export function weight(nOutputs, pegoutScripts = []) {
  return 18 * nOutputs + 3 + pegoutScripts.reduce((s, x) => s + Math.ceil(x.length / 42), 0);
}
/** policy.h BASE_MWEB_FEE: 100 sat je Gewicht */
export const feeFor = (w) => BigInt(w) * 100n;

/** tmweb1… / ltcmweb1… -> {A, B} (bech32, Version 0, A||B) */
export function parseAddress(s, hrp = 'tmweb') {
  const CH = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l';
  s = String(s).trim().toLowerCase();
  if (!s.startsWith(`${hrp}1`)) throw new Error(`not a ${hrp} address`);
  const d = [...s.slice(hrp.length + 1)].map((c) => { const i = CH.indexOf(c); if (i < 0) throw new Error('bad character'); return i; });
  if (d.length < 7) throw new Error('too short');
  const data = d.slice(0, -6);
  if (data[0] !== 0) throw new Error('unknown MWEB address version');
  let acc = 0, bits = 0;
  const out = [];
  for (const x of data.slice(1)) { acc = ((acc << 5) | x) & 0xffff; bits += 5; if (bits >= 8) { bits -= 8; out.push((acc >> bits) & 255); } }
  if (out.length !== 66) throw new Error('MWEB address: 66 bytes expected');
  const sub = { A: point(new Uint8Array(out.slice(0, 33))), B: point(new Uint8Array(out.slice(33))) };
  if (M.addressOf(sub, hrp) !== s) throw new Error('MWEB address checksum wrong');
  return sub;
}

/** Scan- und Spend-Secret aus den 12 Woertern (wie mwebcore keysOf, hier mit b zum Signieren; nur kurz im Speicher) */
export function secretsOf(words) {
  const root = C.HDKey.fromMasterSeed(C.mnemonicToSeed(C.normalizeWords(words)));
  return { a: big(root.derive("m/0'/100'/0'").privateKey), b: big(root.derive("m/0'/100'/1'").privateKey) };
}

// ---------------------------------------------------------------- Ausgang (Output::Create)
/** an Unteradresse `to` {A, B}, Betrag v (BigInt); ks = Schluessel des Senders, rewind = Rewind-Key des Senders */
export function makeOutput(to, v, ks, rewind) {
  const n = M.hashed('N', b32(ks)).subarray(0, 16);
  const s = H('S', ser(to.A), ser(to.B), u64le(v), n);
  const sA = ser(mul(to.A, s));
  const e = b32(H('D', sA));
  const Ko = mul(to.B, H('O', e));
  const Ke = mul(to.B, s);
  const blind = Z.blindSwitch(b32(H('B', e)), v);
  const mv = le64(M.hashed('Y', e)) ^ v;
  const xm = M.hashed('X', e);
  const mn = n.map((x, i) => x ^ xm[i]);
  const commit = Z.commit(blind, v);
  const Ks = pub(ks);
  const tag = M.hashed('T', sA)[0];
  const msg = cat(new Uint8Array([1]), ser(Ke), new Uint8Array([tag]), u64le(mv), mn);
  const mh = M.blake3(msg);
  const nonce = b32(H('P', b32(rewind), commit, mh));
  const proof = Z.prove(v, blind, nonce, e, msg);
  const sig = Z.sign(b32(ks), M.blake3(cat(commit, Ks, ser(Ko), mh, M.blake3(proof))));
  const id = M.blake3(cat(commit, Ks, ser(Ko), mh, M.blake3(proof), sig));
  return { bytes: cat(commit, Ks, ser(Ko), msg, proof, sig), id, commit, blind: big(blind), ks, value: v };
}

// ---------------------------------------------------------------- Eingang (Input::Create mit Stealth-Schluessel)
/**
 * Eigene Muenze ausgeben: coin {id hex, commit hex, ke hex, ko hex, value BigInt, index}, keys {a, b} (Scan- und
 * Spend-Secret). Prueft vorher, dass Ko, Commitment und Betrag zu den Schluesseln passen.
 */
export function makeInput(coin, keys) {
  const e = b32(H('D', ser(mul(point(C.hexToBytes(coin.ke)), keys.a))));
  const bi = mod(keys.b + H('A', u32le(coin.index), b32(keys.a)), N);
  const ko = mod(bi * H('O', e), N);
  const Ko = pub(ko);
  if (hx(Ko) !== coin.ko) throw new Error(`coin ${coin.id.slice(0, 12)}…: not yours (output key)`);
  const blind = Z.blindSwitch(b32(H('B', e)), coin.value);
  const commit = Z.commit(blind, coin.value);
  if (hx(commit) !== coin.commit) throw new Error(`coin ${coin.id.slice(0, 12)}…: amount does not match`);
  const ki = random();
  const Ki = pub(ki);
  const id = C.hexToBytes(coin.id);
  const kh = scalar(M.blake3(cat(Ki, Ko)));
  const sig = Z.sign(b32(mod(ko * kh + ki, N)), M.blake3(cat(new Uint8Array([1]), id)));
  return { bytes: cat(new Uint8Array([1]), id, commit, Ko, Ki, sig), id, commit, blind: big(blind), ki, ko };
}

// ---------------------------------------------------------------- Kernel (Kernel::Create)
/** fee BigInt; pegin BigInt|null; pegouts [{value BigInt, script Uint8Array}] */
export function makeKernel(fee, pegin, pegouts) {
  const features = 0x01 | (pegin != null ? 0x02 : 0) | (pegouts.length ? 0x04 : 0) | 0x10;
  const kb = random(), sb = random();
  const excess = Z.commit(b32(kb), 0n);
  const SE = pub(sb);
  const h = scalar(M.blake3(cat(Z.commitToPubkey(excess), SE)));
  const po = pegouts.length ? cat(compact(pegouts.length), ...pegouts.map((p) => cat(varint(p.value), vec(p.script)))) : new Uint8Array();
  const body = cat(varint(fee), pegin != null ? varint(pegin) : new Uint8Array(), po);
  const sig = Z.sign(b32(mod(kb * h + sb, N)), M.blake3(cat(new Uint8Array([features]), excess, body, SE)));
  const bytes = cat(new Uint8Array([features]), body, SE, excess, sig);
  return { bytes, id: M.blake3(bytes), excess, kb, sb, fee, pegin, pegouts };
}

// ---------------------------------------------------------------- Ganze MWEB-Transaktion (SignTx)
const byId = (x, y) => { for (let i = 0; i < 32; i++) if (x.id[i] !== y.id[i]) return x.id[i] - y.id[i]; return 0; };

/**
 * keys {a, b}; coins (eigene, siehe makeInput); outs [{to {A,B}, value BigInt}]; fee BigInt; pegin BigInt|null;
 * pegouts [{value, script}]. Ergebnis: {mweb (mw::Transaction, Bytes), wrapped (01 || mweb), kernel, outputs, inputs}.
 */
export function build({ keys, coins, outs, fee, pegin = null, pegouts = [] }) {
  const rewind = H('R', b32(keys.a));   // KeyDerivation.cpp DeriveRewindKey
  const kernel = makeKernel(fee, pegin, pegouts);
  const outputs = outs.map((o) => makeOutput(o.to, o.value, random(), rewind));
  const inputs = coins.map((c) => makeInput(c, keys));
  let ko = mod(-kernel.kb, N), so = mod(-kernel.sb, N);
  for (const o of outputs) { ko = mod(ko + o.blind, N); so = mod(so + o.ks, N); }
  for (const i of inputs) { ko = mod(ko - i.blind, N); so = mod(so + i.ki - i.ko, N); }
  inputs.sort(byId); outputs.sort(byId);
  const mweb = cat(b32(ko), b32(so), compact(inputs.length), ...inputs.map((x) => x.bytes),
    compact(outputs.length), ...outputs.map((x) => x.bytes), compact(1), kernel.bytes);
  return { mweb, wrapped: cat(new Uint8Array([1]), mweb), kernel, outputs, inputs };
}

/** Eine reine MWEB-Transaktion, wie sie ueber das Netz geht (primitives/transaction.h: Version 2, Flag 0x08) */
export function mwebOnlyTx(wrapped) {
  return cat(u32le(2), new Uint8Array([0, 8, 0, 0]), wrapped, u32le(0));
}

/** Die Nummer einer reinen MWEB-Transaktion (CTransaction::ComputeHash: BLAKE3 ihrer MWEB-Bytes) */
export const mwebTxid = (mweb) => C.bytesToHex(M.blake3(mweb).reverse());

/** Peg-in: die signierte normale Transaktion (hex) bekommt den MWEB-Teil (Flag |= 8, vor der Sperrzeit) */
export function attachMweb(rawHex, wrapped) {
  const r = C.hexToBytes(rawHex);
  const ver = r.subarray(0, 4), rest = r.subarray(4, r.length - 4), lock = r.subarray(r.length - 4);
  if (rest[0] === 0 && rest[1] !== 0) {   // SegWit: 00 | flags
    if (rest[1] & 8) throw new Error('already has an MWEB part');
    return cat(ver, new Uint8Array([0, rest[1] | 8]), rest.subarray(2), wrapped, lock);
  }
  return cat(ver, new Uint8Array([0, 8]), rest, wrapped, lock);
}

/** Skript eines Peg-in-Ausgangs: OP_9 PUSH32 <Kernel-ID> (script/standard.cpp GetScriptForPegin) */
export const peginScript = (kernelId) => cat(new Uint8Array([0x59, 0x20]), kernelId);

// ---------------------------------------------------------------- Pruefen (wie Litecoin, vor dem Senden)
/** Liest eine mw::Transaction (Bytes) und prueft sie wie Transaction::Validate + IsStandard; wirft mit dem Grund */
export function verify(mweb, { sums = true } = {}) {
  let o = 0;
  const take = (n) => { if (o + n > mweb.length) throw new Error('short'); const x = mweb.subarray(o, o + n); o += n; return x; };
  const cs = () => { const b = take(1)[0]; if (b < 0xfd) return b; if (b === 0xfd) { const x = take(2); return x[0] | (x[1] << 8); } throw new Error('count too large'); };
  const vi = () => { let n = 0n; for (;;) { const b = take(1)[0]; n = (n << 7n) | BigInt(b & 0x7f); if (b & 0x80) n += 1n; else return n; } };
  const koff = take(32).slice(), soff = take(32).slice();
  const ins = [], outs = [], kerns = [];
  for (let n = cs(); n--;) {
    const f = take(1)[0];
    if (f !== 1) throw new Error('input: only the standard stealth input');
    ins.push({ id: take(32).slice(), commit: take(33).slice(), Ko: take(33).slice(), Ki: take(33).slice(), sig: take(64).slice() });
  }
  for (let n = cs(); n--;) {
    const commit = take(33).slice(), Ks = take(33).slice(), Ko = take(33).slice();
    const ms = o;
    if (take(1)[0] !== 1) throw new Error('output: only standard fields');
    take(33 + 1 + 8 + 16);
    const msg = mweb.slice(ms, o);
    const proof = take(675).slice(), sig = take(64).slice();
    const id = M.blake3(cat(commit, Ks, Ko, M.blake3(msg), M.blake3(proof), sig));
    outs.push({ commit, Ks, Ko, msg, proof, sig, id });
  }
  for (let n = cs(); n--;) {
    const ks = o;
    const f = take(1)[0];
    if (f & 0x20) throw new Error('kernel: extra data is not standard');
    const fee = f & 1 ? vi() : 0n, pegin = f & 2 ? vi() : 0n;
    const pegouts = [];
    if (f & 4) { for (let m = cs(); m--;) { const v = vi(); const l = cs(); pegouts.push({ value: v, script: take(l).slice() }); } if (!pegouts.length) throw new Error('kernel: empty peg-outs'); }
    if (f & 8) vi();
    const bodyEnd = o;
    const SE = f & 0x10 ? take(33).slice() : null;
    const excess = take(33).slice(), sig = take(64).slice();
    const bytes = mweb.slice(ks, o);
    kerns.push({ f, fee, pegin, pegouts, SE, excess, sig, id: M.blake3(bytes), body: mweb.slice(ks + 1, bodyEnd) });
  }
  if (o !== mweb.length) throw new Error('bytes left over');
  if (!kerns.length) throw new Error('no kernel');
  const sorted = (a) => a.every((x, i) => !i || byId(a[i - 1], x) < 0);
  if (!sorted(ins) || !sorted(outs)) throw new Error('not sorted');
  // Signaturen
  for (const k of kerns) {
    const Pex = Z.commitToPubkey(k.excess);
    let Pk = point(Pex);
    if (k.SE) Pk = mul(Pk, scalar(M.blake3(cat(Pex, k.SE)))).add(point(k.SE));
    const m = M.blake3(cat(new Uint8Array([k.f]), k.excess, k.body, k.SE || new Uint8Array()));
    if (!Z.verifySig(k.sig, m, ser(Pk))) throw new Error('kernel signature');
  }
  for (const i of ins) {
    const Pk = mul(point(i.Ko), scalar(M.blake3(cat(i.Ki, i.Ko)))).add(point(i.Ki));
    if (!Z.verifySig(i.sig, M.blake3(cat(new Uint8Array([1]), i.id)), ser(Pk))) throw new Error('input signature');
  }
  for (const x of outs) {
    if (!Z.verifySig(x.sig, M.blake3(cat(x.commit, x.Ks, x.Ko, M.blake3(x.msg), M.blake3(x.proof))), x.Ks)) throw new Error('output signature');
    if (!Z.verifyProof(x.proof, x.commit, x.msg)) throw new Error('range proof');
  }
  if (!sums) return { inputs: ins.length, outputs: outs.length, kernels: kerns.length };
  // Summen (KernelSumValidator::ValidateForTx, StealthSumValidator)
  const supply = kerns.reduce((s, k) => s + k.pegin - k.fee - k.pegouts.reduce((t, p) => t + p.value, 0n), 0n);
  const supplyC = supply === 0n ? null : Z.commit(b32(0n) , supply < 0n ? -supply : supply);
  const lhsPos = outs.map((x) => x.commit).concat(supply < 0n ? [supplyC] : []);
  const lhsNeg = ins.map((x) => x.commit).concat(supply > 0n ? [supplyC] : []);
  const rhs = kerns.map((k) => k.excess).concat(big(koff) ? [Z.commit(koff, 0n)] : []);
  if (hx(Z.commitSum(lhsPos, lhsNeg)) !== hx(Z.commitSum(rhs, []))) throw new Error('kernel sums');
  const add = (a) => a.reduce((s, p) => (s ? s.add(p) : p), null);
  const L = add([...outs.map((x) => point(x.Ks)), ...ins.map((x) => point(x.Ki))]);
  const R = add([...kerns.filter((k) => k.SE).map((k) => point(k.SE)), ...ins.map((x) => point(x.Ko)), ...(big(soff) ? [P(big(soff))] : [])]);
  if (!L || !R || !L.equals(R)) throw new Error('stealth sums');
  return { inputs: ins.map((x) => hx(x.id)), outputs: outs.map((x) => hx(x.id)), kernels: kerns.map((k) => ({ id: hx(k.id), fee: k.fee, pegin: k.pegin, pegouts: k.pegouts })) };
}
