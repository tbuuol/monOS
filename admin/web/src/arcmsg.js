// Private Nachrichten wie arcade-v1 (arcade-msg envelope.rs, content.rs), fuer die Arcade-Ebene der Nutzer-Seite.
//   inner = crypto_box(Absender, Empfaenger, Kopf || Nachricht), 24 Byte Zufalls-Nonce
//   ct    = crypto_box_seal(Empfaenger, Absender-pk || Nonce || inner)
//   SINGLE: "arcm" 01 01 || Laenge (2, BE) || ct                                 Kopf = "arcm" 01 01
//   CHUNK:  "arcm" 01 02 || Kennung (8) || Laenge (2) || Countdown (2) || Teil   Kopf = "arcm" 01 02 || Kennung
//   API:    wie SINGLE mit Art 6, davor 8 Bytes Stempel "DA" 01 ... (Seiten untereinander, arcade.node)
// Der Countdown zaehlt auf 0 herunter: der letzte Teil traegt 0.
//
// Gebuendelt mit esbuild aus @noble/hashes, @noble/curves, @noble/ciphers (MIT, Paul Miller).
import { hsalsa, xsalsa20poly1305 } from '@noble/ciphers/salsa.js';
import { blake2b } from '@noble/hashes/blake2.js';
import { sha256, sha512 } from '@noble/hashes/sha2.js';
import { bytesToHex, hexToBytes, concatBytes, randomBytes, utf8ToBytes } from '@noble/hashes/utils.js';
import { x25519 } from '@noble/curves/ed25519.js';

/** So lang darf ein Teil sein, damit er in einen Eintrag der ARCADE-Chain passt (1028 ohne "arcd" und AnyData-Kopf) */
export const ROOM = 1020;
const HEAD = 18;
const SINGLE = 1, CHUNK = 2, API = 6;
const STAMP = Uint8Array.of(0x44, 0x41, 1, 0, 0, 0, 0, 0);
const SIGMA = new Uint32Array([0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);

const bound = (kind, id) => concatBytes(utf8ToBytes('arcm'), Uint8Array.of(1, kind), id || new Uint8Array(0));
const u16 = (n) => Uint8Array.of(n >> 8, n & 0xff);
const at16 = (p, i) => (p[i] << 8) | p[i + 1];
const starts = (b, with_) => b.length >= with_.length && with_.every((x, i) => b[i] === x);

function boxKey(secret, pub) {                       // crypto_box_beforenm
  const s = Uint8Array.from(x25519.getSharedSecret(secret, pub)), out = new Uint32Array(8);
  hsalsa(SIGMA, new Uint32Array(s.buffer), new Uint32Array(4), out);
  return new Uint8Array(out.buffer);
}
const sealNonce = (epk, pub) => blake2b(concatBytes(epk, pub), { dkLen: 24 });

function seal(me, to, head, message) {
  const nonce = randomBytes(24), esk = randomBytes(32), epk = x25519.getPublicKey(esk);
  const inner = xsalsa20poly1305(boxKey(me.secret, to), nonce).encrypt(concatBytes(head, message));
  return concatBytes(epk, xsalsa20poly1305(boxKey(esk, to), sealNonce(epk, to)).encrypt(concatBytes(hexToBytes(me.pubkey), nonce, inner)));
}
/** {sender, message} oder null (nicht fuer uns, oder nicht von dem, der es behauptet) */
function open(me, head, ct) {
  if (ct.length < 48) return null;
  const epk = ct.subarray(0, 32);
  let env, plain;
  try { env = xsalsa20poly1305(boxKey(me.secret, epk), sealNonce(epk, hexToBytes(me.pubkey))).decrypt(ct.subarray(32)); } catch { return null; }
  if (env.length < 72) return null;
  try { plain = xsalsa20poly1305(boxKey(me.secret, env.subarray(0, 32)), env.subarray(32, 56)).decrypt(env.subarray(56)); } catch { return null; }
  return starts(plain, head) ? { sender: bytesToHex(env.subarray(0, 32)), message: plain.subarray(head.length) } : null;
}

/** Eine Nachricht an `toPub` (hex) -> Nutzlasten (hex), jede hoechstens ROOM Bytes (v1 private_within) */
export function sealTo(me, toPub, message) {
  const to = hexToBytes(toPub);
  if (message.length + 134 <= ROOM) {
    const head = bound(SINGLE), ct = seal(me, to, head, message);
    return [bytesToHex(concatBytes(head, u16(ct.length), ct))];
  }
  const id = randomBytes(8), ct = seal(me, to, bound(CHUNK, id), message), step = ROOM - HEAD, n = Math.ceil(ct.length / step);
  return Array.from({ length: n }, (_, i) => {
    const part = ct.subarray(i * step, (i + 1) * step);
    return bytesToHex(concatBytes(bound(CHUNK), id, u16(part.length), u16(n - 1 - i), part));
  });
}

/** Eine Nachricht von Seite zu Seite (v1 node_send): genau ein Eintrag, sonst zu lang. -> [Nutzlast (hex)] */
export const API_MOST = ROOM - 134 - STAMP.length;
export function sealApi(me, toPub, message) {
  if (message.length > API_MOST) throw new Error('too long for one message');
  const head = bound(API), ct = seal(me, hexToBytes(toPub), head, concatBytes(STAMP, message));
  return [bytesToHex(concatBytes(head, u16(ct.length), ct))];
}

/** Liest Nachrichten in beliebiger Reihenfolge; merkt sich Teile, bis alle da sind. add(txid, von, hex) -> null oder
 *  {sender, message, first[, stamp]}: `first` ist die txid, unter der v1 eine Nachricht fuehrt (ihr erster Teil) */
export function reader(me) {
  const waiting = new Map();   // Absender-Adresse + Kennung -> {parts: Map(countdown -> {data, txid}), done}
  return {
    add(txid, from, hex) {
      const p = hexToBytes(hex);
      if (!starts(p, bound(p[5]))) return null;
      if (p[5] === SINGLE || p[5] === API) {
        const n = at16(p, 6);
        const r = p.length >= 8 + n && open(me, bound(p[5]), p.subarray(8, 8 + n));
        if (!r) return null;
        const stamp = p[5] === API ? bytesToHex(r.message.subarray(0, r.message.length >= 8 ? 8 : 0)) : null;
        return { ...r, ...(stamp == null ? {} : { stamp, message: r.message.subarray(stamp.length / 2) }), first: txid };
      }
      if (p[5] !== CHUNK || p.length < HEAD) return null;
      const id = p.subarray(6, 14), n = at16(p, 14), left = at16(p, 16), key = `${from}:${bytesToHex(id)}`;
      if (p.length < HEAD + n) return null;
      const w = waiting.get(key) || { parts: new Map(), done: false };
      waiting.set(key, w);
      if (w.done || w.parts.has(left)) return null;
      w.parts.set(left, { data: p.subarray(HEAD, HEAD + n), txid });
      const top = Math.max(...w.parts.keys());
      if (!w.parts.has(0) || w.parts.size !== top + 1) return null;
      const all = Array.from({ length: top + 1 }, (_, i) => w.parts.get(top - i));
      const r = open(me, bound(CHUNK, id), concatBytes(...all.map((x) => x.data)));
      // Teile mit derselben Kennung, von denen noch welche fehlen: weiter warten
      if (!r) return null;
      w.done = true; w.parts.clear();
      return { ...r, first: all[0].txid };
    },
  };
}

// ------------------------------------------------------------------ Inhalt (content.rs): reiner Text, oder 01 "ARCB" 01 Laenge JSON [Datei]
const ARCB = Uint8Array.of(1, 0x41, 0x52, 0x43, 0x42);
const text = (b) => new TextDecoder().decode(b);
export function parseBody(b) {
  if (b.length > 8 && starts(b, ARCB) && b[5] === 1) {
    const n = at16(b, 6);
    try {
      const j = JSON.parse(text(b.subarray(8, 8 + n))), out = { text: typeof j.text === 'string' ? j.text : '' };
      // eigene Kopie von etwas Gesendetem: an wen es ging
      if (typeof j.to === 'string' && /^[0-9a-f]{64}$/.test(j.to)) out.to = j.to;
      if (typeof j.to_address === 'string') out.toAddress = j.to_address.slice(0, 64);
      // eine Zeile in einer Gruppe, die neue Mitglieder nennt (v1 grpsvc.rs ADDED_KEY)
      if (Array.isArray(j.v1_added)) out.added = j.v1_added.slice(0, 50);
      if (j.file && typeof j.file === 'object') out.file = { name: String(j.file.name || 'attachment').slice(0, 120), size: Math.max(0, b.length - 8 - n), bytes: b.slice(8 + n) };
      return out;
    } catch { /* als Text zeigen */ }
  }
  return { text: text(b) };
}
/** Die eigene Kopie einer gesendeten Nachricht (v1 msgsvc.rs send) */
export function copyBody(message, toPub, toAddress) {
  return structured({ text: message, to: toPub, to_address: toAddress });
}
/** Ein Text mit weiteren Feldern im selben JSON (content.rs Body::encode) */
export function structured(o) {
  const j = utf8ToBytes(JSON.stringify(o));
  if (j.length > 0xffff) throw new Error('The message is too long.');
  return concatBytes(ARCB, Uint8Array.of(1), u16(j.length), j);
}
export const plain = (message) => utf8ToBytes(message);

// ------------------------------------------------------------------ Adressbuch (v1 arcledger.rs a_contact_save): ein Eintrag, an den eigenen Schluessel versiegelt
const CONTACT = utf8ToBytes('arcade A:// contact v1');
export const sealContact = (me, entry) => bytesToHex(seal(me, hexToBytes(me.pubkey), CONTACT, utf8ToBytes(JSON.stringify(entry))));
export function openContact(me, hex) {
  try { const r = open(me, CONTACT, hexToBytes(hex)); return r && r.sender === me.pubkey ? JSON.parse(text(r.message)) : null; } catch { return null; }
}
export const newId = () => bytesToHex(randomBytes(8));

// ------------------------------------------------------------------ Gruppenschluessel (v1 grpsvc.rs)
export function groupKey(secretHex) {
  const secret = secretHex ? hexToBytes(secretHex) : randomBytes(32);
  return { secret, pubkey: bytesToHex(x25519.getPublicKey(secret)) };
}
export const secretHex = (k) => bytesToHex(k.secret);
/** Kennung einer Gruppe: die ersten 8 Bytes von sha256(oeffentlicher Schluessel) */
export const groupId = (pubHex) => bytesToHex(sha256(hexToBytes(pubHex)).subarray(0, 8));
const live = (secret, label, n) => sha512(concatBytes(utf8ToBytes(label), secret)).slice(0, n);
export const liveRoom = (k) => bytesToHex(live(k.secret, 'arcade-group-room/1\n', 16));
export function sealLive(k, t) {
  const nonce = randomBytes(24);
  const b = concatBytes(nonce, xsalsa20poly1305(live(k.secret, 'arcade-group-live/1\n', 32), nonce).encrypt(utf8ToBytes(t)));
  let s = ''; for (const x of b) s += String.fromCharCode(x);
  return btoa(s);
}
export function openLive(k, b64) {
  try {
    const b = Uint8Array.from(atob(b64.trim()), (c) => c.charCodeAt(0));
    return b.length < 40 ? null : text(xsalsa20poly1305(live(k.secret, 'arcade-group-live/1\n', 32), b.subarray(0, 24)).decrypt(b.subarray(24)));
  } catch { return null; }
}
