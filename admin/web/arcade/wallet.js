// Adressen und Signieren fuer alle Ketten, wie die Standard-Wallets (User 2026-12-01: "Wir bauen wie die Standard
// Wallets"): je Adresstyp ein eigener BIP-Pfad und der registrierte SLIP-44-Coin-Type.
//   Legacy (P2PKH)               m/44'/coin'/0'/0/0
//   Nested SegWit (P2SH-P2WPKH)  m/49'/coin'/0'/0/0   (BIP49)
//   Native SegWit (P2WPKH)       m/84'/coin'/0'/0/0   (BIP84)
//   Taproot (P2TR, nur Litecoin, im Hintergrund fuer spaetere Inschriften, nicht waehlbar)  m/86'/coin'/0'/0/0 (BIP86)
//   Quantum Q (ML-DSA-44, nur Kotia, Nutzer 2026-12-29)  m/204'/10'/0'/0'/0': alle Stufen gehaertet, dieselben Adressen wie in qKotia
// Coin-Type nach SLIP-44 (satoshilabs/slips slip-0044.md, Nutzer 2026-12-01): Testnetze 1, Bitcoin 0, Litecoin 2,
// Dogecoin 3, DigiByte 20, Pepecoin 3434 (von den Pepecoin-Entwicklern angemeldet), Luckycoin 790 (Nutzer: 790, nicht 743),
// Bellscoin 762, Wojakcoin 20760, Shibacoin 4474, Junkcoin 2013. Ohne Eintrag (Kotia, Flopcoin): 3. Die frueheren Adressen
// mit 3 (wie arcade-v1) gibt es nicht mehr (Nutzer: "die alten Adressen fliegen raus").
//
// Wallet und Account (Nutzer 2026-12-27): 12 Woerter = ein Wallet = eine Person mit einem Namen. Die letzte Zahl des Pfads ist der
// Account, auf allen Ketten und Adresstypen gleich: 0 = "Account 1" (alle Adressen von vorher), 1 = "Account 2", … Jede Funktion
// hier nimmt darum ein Account-Objekt {words, n} und wirft bei blossen Woertern: sonst liefe ein vergessener Aufruf still ueber Account 1.
//
// Signieren: Legacy wie bisher (crypto.js signTx, mit Kotias Zeitfeld); SegWit nach BIP143 (Signatur-Hash) und BIP144
// (Serialisierung mit Witness). Die Box prueft danach, dass es die angebotene Transaktion ist; ungueltige Signaturen nimmt
// der Knoten nicht an (es geht also nichts verloren, es kommt nur ein Fehler).
import * as C from './crypto.js?v=18';
import * as T from './ordtx.js?v=5';
import * as PQ from './mldsa.js?v=1';

export const TYPES = ['legacy', 'nested', 'native'];
export const TYPE_NAMES = { legacy: 'Legacy', nested: 'Nested SegWit', native: 'Native SegWit', taproot: 'Taproot', pq: 'Quantum Q' };
/** Wie ein Typ auf einer Kette heisst: auf Kotia so wie in qKotia */
export const typeName = (chain, t) => (chain === 'kot' && t === 'legacy' ? 'Classic' : TYPE_NAMES[t]);
const PURPOSE = { legacy: 44, nested: 49, native: 84, taproot: 86, pq: 204 };
// Schluessel = Kettenname wie in /api/chainparams ("main" = Pepecoin)
// kot 10: wie Electrum-Kotia (BIP39-Vorgabe m/44'/10'/0', erste Adresse /0/0; die 10 stammt von Blackcoin), Nutzer 2026-12-01
const SLIP44 = { btc: 0, ltc: 2, doge: 3, dgb: 20, main: 3434, lky: 790, bel: 762, wjk: 20760, shic: 4474, jkc: 2013, kot: 10 };

export function coinType(c) { return c.coin ?? (c.testnet ? 1 : SLIP44[c.chain] ?? 3); }
/** Der Ableitungspfad eines Typs auf einer Kette; `n`: der Account, ab 0 */
export function pathOf(c, type, n) {
  if (!Number.isInteger(n) || n < 0 || n > 0x7fffffff) throw new Error('Internal error: no account number.');
  return type === 'pq' ? `m/${PURPOSE.pq}'/${coinType(c)}'/0'/0'/${n}'` : `m/${PURPOSE[type]}'/${coinType(c)}'/0'/0/${n}`;
}
/** Welche Typen eine Kette hat (c: {chain, segwit, hrp, pq, ...} von /api/chainparams; pq: das erste Byte der Q-Adressen) */
export function typesOf(c) { return c.segwit && c.hrp ? TYPES : c.pq != null ? ['legacy', 'pq'] : ['legacy']; }

// ------------------------------------------------------------------ bech32 / bech32m (BIP173 / BIP350)
const CHARSET = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l';
function polymod(v) {
  const G = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
  let chk = 1;
  for (const x of v) {
    const b = chk >>> 25;
    chk = ((chk & 0x1ffffff) << 5) ^ x;
    for (let i = 0; i < 5; i++) if ((b >>> i) & 1) chk ^= G[i];
  }
  return chk >>> 0;
}
const hrpExpand = (h) => [...[...h].map((c) => c.charCodeAt(0) >> 5), 0, ...[...h].map((c) => c.charCodeAt(0) & 31)];
function convert(data, from, to, pad) {
  let acc = 0, bits = 0;
  const out = [], max = (1 << to) - 1;
  for (const v of data) {
    acc = (acc << from) | v; bits += from;
    while (bits >= to) { bits -= to; out.push((acc >> bits) & max); }
  }
  if (pad && bits) out.push((acc << (to - bits)) & max);
  return out;
}
export function segwitAddress(hrp, version, program) {
  const data = [version, ...convert(program, 8, 5, true)];
  const konst = version === 0 ? 1 : 0x2bc830a3;
  const mod = polymod([...hrpExpand(hrp), ...data, 0, 0, 0, 0, 0, 0]) ^ konst;
  const chk = [0, 1, 2, 3, 4, 5].map((i) => (mod >>> (5 * (5 - i))) & 31);
  return `${hrp}1${[...data, ...chk].map((d) => CHARSET[d]).join('')}`;
}

// ------------------------------------------------------------------ Schluessel und Adressen
export const b58 = (version, payload) => {
  const v = C.concatBytes(Uint8Array.of(version), payload);
  const chk = C.sha256(C.sha256(v)).subarray(0, 4);
  const all = C.concatBytes(v, chk);
  const A = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
  let n = 0n;
  for (const b of all) n = n * 256n + BigInt(b);
  let s = '';
  while (n > 0n) { s = A[Number(n % 58n)] + s; n /= 58n; }
  for (const b of all) { if (b !== 0) break; s = `1${s}`; }
  return s;
};

/** Die Wurzel eines Wallets. Nur mit einem Account-Objekt (siehe oben) */
function rootOf(a) {
  if (typeof a?.words !== 'string' || !Number.isInteger(a.n)) throw new Error('Internal error: no account given.');
  return C.HDKey.fromMasterSeed(C.mnemonicToSeed(C.normalizeWords(a.words)));
}
/** `k`: der Knoten am Ende des Pfads. Bei Quantum Q ist sein privater Schluessel der Samen des eigentlichen Schluesselpaars (secret) */
const keyOf = (k, type) => {
  if (type !== 'pq') return { priv: k.privateKey, pub: C.bytesToHex(k.publicKey), h160: C.hash160(k.publicKey), pubBytes: k.publicKey };
  const q = PQ.keys(k.privateKey);
  return { secret: q.secret, pub: C.bytesToHex(q.pub), h160: C.hash160(q.pub), pubBytes: q.pub };
};
/** Der Schluessel des Accounts `a` ({words, n}) fuer einen Typ auf einer Kette: {priv (Quantum Q: secret), pub (hex), h160 (bytes)} */
export function keyFor(a, c, type) { return keyOf(rootOf(a).derive(pathOf(c, type, a.n)), type); }

/** Alle Schluessel eines Wallets unter einem anderen Coin-Type auf den Plaetzen 0..slots-1 (alte Arcade-Adressen, oldaddr.js), in
 *  einem Durchgang: [{type, path, address, key}] */
export function keysAt(a, c, coin, slots, types) {
  const root = rootOf(a), out = [];
  for (const type of types) {
    const base = `m/${PURPOSE[type]}'/${coin}'/0'/0`, node = root.derive(base);
    for (let i = 0; i < slots; i++) {
      const key = keyOf(node.deriveChild(i), type);
      out.push({ type, path: `${base}/${i}`, address: addressOf(c, type, key), key });
    }
  }
  return out;
}

// BIP341/BIP86: Q = P + int(hashTapTweak(x(P)))·G (ohne Skript-Baum), Adresse = bech32m(x(Q)), Version 1
function tagged(tag, msg) { const t = C.sha256(new TextEncoder().encode(tag)); return C.sha256(C.concatBytes(t, t, msg)); }
function taprootOutputKey(pubBytes) {
  const P0 = C.secp256k1.Point.fromBytes ? C.secp256k1.Point.fromBytes(pubBytes) : C.secp256k1.Point.fromHex(C.bytesToHex(pubBytes));
  const x = pubBytes.subarray(1, 33);
  // auf gerades y bringen (BIP340: lift_x)
  const P = P0.toAffine().y % 2n === 0n ? P0 : P0.negate();
  const t = BigInt(`0x${C.bytesToHex(tagged('TapTweak', x))}`);
  const Q = P.add(C.secp256k1.Point.BASE.multiply(t));
  const q = Q.toBytes ? Q.toBytes(true) : Q.toRawBytes(true);
  return q.subarray(1, 33);
}

/** Adresse eines Typs aus dem oeffentlichen Schluessel (c: Kettenparameter von der Box) */
export function addressOf(c, type, key) {
  if (type === 'legacy') return b58(c.pkh, key.h160);
  if (type === 'nested') return b58(c.p2sh, C.hash160(C.concatBytes(Uint8Array.of(0, 20), key.h160)));
  if (type === 'native') return segwitAddress(c.hrp, 0, key.h160);
  if (type === 'taproot') return segwitAddress(c.hrp, 1, taprootOutputKey(key.pubBytes));
  if (type === 'pq') return b58(c.pq, key.h160);
  throw new Error(`unknown address type ${type}`);
}

/** Ausgabe-Skript (hex) einer eigenen Legacy-, Nested- oder Q-Adresse (Omni: Pruefung der Class-B-Rueckholung) */
export function scriptOf(type, key) {
  if (type === 'legacy') return C.bytesToHex(C.concatBytes(Uint8Array.of(0x76, 0xa9, 0x14), key.h160, Uint8Array.of(0x88, 0xac)));
  if (type === 'nested') return C.bytesToHex(C.concatBytes(Uint8Array.of(0xa9, 0x14), C.hash160(C.concatBytes(Uint8Array.of(0, 20), key.h160)), Uint8Array.of(0x87)));
  if (type === 'pq') return C.bytesToHex(C.concatBytes(Uint8Array.of(0x14), key.h160, Uint8Array.of(0xb3)));   // <20 Bytes> OP_NOP4
  throw new Error(`no script for address type ${type}`);
}

/** Alle Adressen des Accounts `a`: {chain: {legacy, nested?, native?, taproot?, pq?}} (nur oeffentliche Teile). Jede Stufe eines Pfads
 *  wird nur einmal gerechnet (Ladezeiten, Nutzer 2026-12-26): die Test-Ketten haben denselben Pfad, m/44' alle zusammen */
export function allAddresses(a, chains) { return addressesOf(a, chains, [a.n])[0]; }
/** Dasselbe fuer mehrere Accounts eines Wallets (Namensmenue, Wiederfinden auf einem neuen Geraet), die Stufen zusammen */
export function addressesOf(a, chains, numbers) {
  const steps = new Map([['m', rootOf(a)]]), keys = new Map();
  const node = (path) => {
    if (!steps.has(path)) {
      const cut = path.lastIndexOf('/'), s = path.slice(cut + 1);
      steps.set(path, node(path.slice(0, cut)).deriveChild(parseInt(s, 10) + (s.endsWith("'") ? 0x80000000 : 0)));
    }
    return steps.get(path);
  };
  const at = (c, t, n) => {
    const path = pathOf(c, t, n);
    if (!keys.has(path)) keys.set(path, keyOf(node(path), t));
    return addressOf(c, t, keys.get(path));
  };
  return numbers.map((n) => {
    const out = {};
    for (const c of chains) {
      const all = {};
      for (const t of typesOf(c)) all[t] = at(c, t, n);
      if (c.chain === 'ltc' || c.chain === 'ltctest') all.taproot = at(c, 'taproot', n);
      out[c.chain] = all;
    }
    return out;
  });
}

// ------------------------------------------------------------------ Signieren
const u32 = (n) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n >>> 0, true); return b; };
const u64 = (n) => { const b = new Uint8Array(8); new DataView(b.buffer).setBigUint64(0, BigInt(n), true); return b; };
const varint = (n) => (n < 0xfd ? Uint8Array.of(n) : n <= 0xffff ? Uint8Array.of(0xfd, n & 0xff, n >> 8) : C.concatBytes(Uint8Array.of(0xfe), u32(n)));
const push = (b) => C.concatBytes(varint(b.length), b);
const dsha = (b) => C.sha256(C.sha256(b));
const txidLE = (hex) => C.hexToBytes(hex).reverse();
const outpoint = (i) => C.concatBytes(txidLE(i.txid), u32(i.vout));
const outputsBytes = (tx) => C.concatBytes(...tx.outputs.map((o) => { const s = C.hexToBytes(o.script); return C.concatBytes(u64(o.value), varint(s.length), s); }));

// BIP143: der Signatur-Hash einer SegWit-Eingabe (P2WPKH, auch in P2SH verpackt)
const seqOf = (i) => u32(i.sequence ?? 0xffffffff);
function bip143(tx, idx, h160, amount) {
  const hashPrevouts = dsha(C.concatBytes(...tx.inputs.map(outpoint)));
  const hashSequence = dsha(C.concatBytes(...tx.inputs.map(seqOf)));
  const hashOutputs = dsha(outputsBytes(tx));
  const scriptCode = C.concatBytes(Uint8Array.of(0x19, 0x76, 0xa9, 0x14), h160, Uint8Array.of(0x88, 0xac));
  return dsha(C.concatBytes(u32(tx.version), hashPrevouts, hashSequence, outpoint(tx.inputs[idx]), scriptCode, u64(amount), seqOf(tx.inputs[idx]), hashOutputs, u32(tx.locktime || 0), u32(1)));
}
export { bip143 as _bip143 };

/** Eine Transaktion der Box signieren: alle Eingaenge gehoeren zu EINER Adresse des Typs `type` (Senden nimmt nur die
 *  Muenzen der gewaehlten Adresse). Gibt das Hex der fertigen Transaktion. */
export function signFor(tx, key, type) {
  if (type === 'legacy') return C.signTx(tx, { priv: key.priv, pub: key.pub });
  if (type === 'pq') return signInputs({ ...tx, inputs: tx.inputs.map((i) => ({ ...i, kind: 'pq', address: '' })) }, { '': { key, type } }).hex;
  const h = key.h160;
  // scriptSig: Laenge 0x17, darin EIN Push (0x16) des Redeem-Scripts 0014{h160} (BIP49/BIP141 P2SH-P2WPKH). Bis 2026-12-01 fehlte
  // das Laengenbyte: das Script war dann OP_0 <h160> statt des Pushes -> "mandatory-script-verify-flag-failed".
  const nestedSig = Uint8Array.of(0x17, 0x16, 0x00, 0x14, ...h);
  const witnesses = tx.inputs.map((inp, i) => {
    const sig = C.secp256k1.sign(bip143(tx, i, h, inp.amount), key.priv, { prehash: false, format: 'der' });
    return C.concatBytes(varint(2), push(C.concatBytes(sig, Uint8Array.of(1))), push(key.pubBytes));
  });
  const ins = C.concatBytes(...tx.inputs.map((inp) => C.concatBytes(outpoint(inp), type === 'nested' ? nestedSig : Uint8Array.of(0), seqOf(inp))));
  const body = C.concatBytes(u32(tx.version), Uint8Array.of(0x00, 0x01), varint(tx.inputs.length), ins, varint(tx.outputs.length), outputsBytes(tx), ...witnesses, u32(tx.locktime || 0));
  return C.bytesToHex(body);
}

/** Signieren und messen: {hex, vsize}. vsize wie die Knoten (BIP141): (Basisgroesse x 3 + Gesamtgroesse) / 4, aufgerundet;
 *  Basisgroesse = ohne Marker/Flag und ohne Witness. Damit rechnet die Seite die Gebuehr (vByte x Satz + 1), statt zu schaetzen. */
export function signMeasured(tx, key, type) {
  const hex = signFor(tx, key, type);
  const total = hex.length / 2;
  if (type === 'legacy' || type === 'pq') return { hex, vsize: total };
  // Witness-Bytes: vorwaerts bis hinter die Ausgaenge lesen, dann jede Witness (Anzahl, je Element Laenge + Bytes)
  const b = C.hexToBytes(hex);
  let witness = 0;
  let p = 4 + 2;                       // Version, Marker, Flag
  const vi = () => { const x = b[p]; if (x < 0xfd) { p += 1; return x; } if (x === 0xfd) { const v = b[p + 1] | (b[p + 2] << 8); p += 3; return v; } const v = new DataView(b.buffer, b.byteOffset + p + 1, 4).getUint32(0, true); p += 5; return v; };
  const nIn = vi();
  for (let k = 0; k < nIn; k++) { p += 36; const sl = vi(); p += sl + 4; }
  const nOut = vi();
  for (let k = 0; k < nOut; k++) { p += 8; const sl = vi(); p += sl; }
  const wStart = p;
  for (let k = 0; k < nIn; k++) { const items = vi(); for (let j = 0; j < items; j++) { const l = vi(); p += l; } }
  witness = p - wStart;
  const base = total - 2 - witness;
  return { hex, vsize: Math.ceil((base * 3 + total) / 4) };
}

/** Eine Transaktion signieren, deren Eingaenge verschiedenen eigenen Adressen gehoeren koennen (Omni, omni.js: Absender und
 *  bei omni_funded_send die Gebuehren-Adresse). Jeder Eingang der Box nennt `address` und `kind`; keys: {Adresse: {key,
 *  type}}. Legacy: Signatur-Hash wie Core (SIGHASH_ALL, scriptCode = das ausgegebene Skript); Nested/Native: BIP143.
 *  Mit einem SegWit-Eingang wird mit Witness serialisiert (Legacy-Eingaenge haben dann eine leere Witness).
 *  Class-B-Rueckholung (kind 'multisig', User 2026-12-16): ein nacktes 1-aus-n-Multisig, dessen ERSTER Schluessel der des
 *  Absenders ist (`owner` = sein Typ, `address` = seine Adresse); Legacy-Signatur-Hash mit scriptCode = das Multisig,
 *  scriptSig OP_0 <sig>.
 *  Taproot (kind 'taproot', alte Arcade-Adressen, Nutzer 2026-12-25): Schluesselpfad nach BIP86/BIP341. tx.time: das
 *  Zeitfeld von Kotia hinter der Version (wie signTx).
 *  Quantum Q (kind 'pq', nur Kotia, Nutzer 2026-12-29): derselbe Signatur-Hash wie Legacy, scriptCode = das ausgegebene Skript, darueber
 *  ML-DSA-44. scriptSig: der oeffentliche Schluessel in 3, die Unterschrift in 5 Stuecken, ohne Hash-Typ dahinter (qKotia doc/p2mr.md).
 *  -> {hex, vsize} (vsize wie BIP141). */
/** Lange Daten im Skript: Stuecke von hoechstens 520 Bytes, jedes mit OP_PUSHDATA2 und seiner Laenge davor */
const pieces = (b) => C.concatBytes(...Array.from({ length: Math.ceil(b.length / 520) }, (_, i) => { const x = b.subarray(i * 520, (i + 1) * 520); return C.concatBytes(Uint8Array.of(0x4d, x.length & 255, x.length >> 8), x); }));
export function signInputs(tx, keys) {
  const who = tx.inputs.map((inp) => {
    const k = keys[inp.address];
    if (!k || k.type !== (inp.kind === 'multisig' ? inp.owner : inp.kind)) throw new Error('An input does not belong to this wallet – nothing signed.');
    return k;
  });
  const segwit = tx.inputs.some((inp) => ['nested', 'native', 'taproot'].includes(inp.kind));
  const head = tx.time == null ? u32(tx.version) : C.concatBytes(u32(tx.version), u32(tx.time));
  const outs = C.concatBytes(varint(tx.outputs.length), outputsBytes(tx));
  const scripts = [], witnesses = [];
  tx.inputs.forEach((inp, i) => {
    const { key, type } = who[i];
    if (inp.kind === 'multisig') {
      const ms = C.hexToBytes(inp.script);
      if (!(ms.length >= 37 && ms[0] === 0x51 && ms[1] === 33 && ms[ms.length - 1] === 0xae && C.bytesToHex(ms.subarray(2, 35)) === C.bytesToHex(key.pubBytes))) {
        throw new Error('A multisig input does not start with your key – nothing signed.');
      }
      const pre = C.concatBytes(head, varint(tx.inputs.length),
        ...tx.inputs.map((x, j) => C.concatBytes(outpoint(x), j === i ? push(ms) : Uint8Array.of(0), seqOf(x))),
        outs, u32(tx.locktime || 0), u32(1));
      const sig = C.secp256k1.sign(dsha(pre), key.priv, { prehash: false, format: 'der' });
      scripts.push(C.concatBytes(Uint8Array.of(0), push(C.concatBytes(sig, Uint8Array.of(1)))));
      witnesses.push(Uint8Array.of(0));
    } else if (type === 'legacy' || type === 'pq') {
      const want = scriptOf(type, key);
      if (inp.script !== want) throw new Error('An input does not belong to this key – nothing signed.');
      const pre = C.concatBytes(head, varint(tx.inputs.length),
        ...tx.inputs.map((x, j) => C.concatBytes(outpoint(x), j === i ? push(C.hexToBytes(x.script)) : Uint8Array.of(0), seqOf(x))),
        outs, u32(tx.locktime || 0), u32(1));
      if (type === 'pq') scripts.push(C.concatBytes(pieces(key.pubBytes), pieces(PQ.sign(dsha(pre), { pub: key.pubBytes, secret: key.secret }))));
      else {
        const sig = C.secp256k1.sign(dsha(pre), key.priv, { prehash: false, format: 'der' });
        scripts.push(C.concatBytes(push(C.concatBytes(sig, Uint8Array.of(1))), push(key.pubBytes)));
      }
      witnesses.push(Uint8Array.of(0));
    } else if (type === 'taproot') {
      const full = { version: tx.version, locktime: tx.locktime || 0, inputs: tx.inputs.map((x) => ({ txid: x.txid, vout: x.vout, sequence: x.sequence ?? 0xffffffff })), outputs: tx.outputs.map((o) => ({ value: o.value, script: C.hexToBytes(o.script) })) };
      const sig = T.signSchnorr(T.sighash(full, i, tx.inputs.map((x) => ({ value: x.amount, script: C.hexToBytes(x.script) }))), T.tweakPriv(key.priv));
      scripts.push(new Uint8Array(0));
      witnesses.push(C.concatBytes(varint(1), push(sig)));
    } else {
      const sig = C.secp256k1.sign(bip143(tx, i, key.h160, inp.amount), key.priv, { prehash: false, format: 'der' });
      scripts.push(type === 'nested' ? Uint8Array.of(0x16, 0x00, 0x14, ...key.h160) : new Uint8Array(0));
      witnesses.push(C.concatBytes(varint(2), push(C.concatBytes(sig, Uint8Array.of(1))), push(key.pubBytes)));
    }
  });
  const ins = C.concatBytes(varint(tx.inputs.length), ...tx.inputs.map((inp, i) => C.concatBytes(outpoint(inp), push(scripts[i]), seqOf(inp))));
  const base = C.concatBytes(head, ins, outs, u32(tx.locktime || 0));
  if (!segwit) return { hex: C.bytesToHex(base), vsize: base.length };
  const full = C.concatBytes(u32(tx.version), Uint8Array.of(0x00, 0x01), ins, outs, ...witnesses, u32(tx.locktime || 0));
  return { hex: C.bytesToHex(full), vsize: Math.ceil((base.length * 3 + full.length) / 4) };
}

/** Das Konto auf der Heimat Kotia (Nutzer 2026-12-19): der Schluessel der Kotia-Wallet (m/44'/10'/0'/0/0 wie
 *  Electrum-Kotia), nicht mehr der fruehere Konto-Pfad m/44'/1'/0'/0/0. Anmeldung, MoonBrix-Absender (IPs, Nachrichten,
 *  Wallet-Beweise) und Gebuehren laufen ueber diese Adresse; der Anmelde-Schluessel (login) bleibt. Das ist Account 1 (n = 0). */
export function homeAccount(words, pkh) { return account({ ...C.fullAccount(words), n: 0 }, 0, pkh); }
/** Account `n` desselben Wallets: eigener Schluessel und eigene Adresse auf Kotia. Anmeldung (login) und Nachrichten (msg) gehoeren
 *  zum Wallet und tragen keine Nummer */
export function account(a, n, pkh) {
  const k = keyFor({ words: a.words, n }, { chain: 'kot', testnet: false }, 'legacy');
  return { ...a, n, priv: k.priv, pub: k.pub, address: C.address(k.pubBytes, pkh) };
}
