// Atomic Swaps – HTLC zwischen allen Ketten der Arcade, Test-Coins nur gegen Test-Coins, echte nur gegen echte (Plaene
// /state/log/swap-plan-2026-12-08.md und swap-plan-2026-12-30.md). Es gibt zwei Orderbuecher, je Ebene eines (Nutzer 2026-12-30): in der
// Kotia-Ebene MoonBrix-Befehle 24-26 (die Seite kodiert und sendet, app.js mbSend), in der Arcade-Ebene AnyData "SWAP" auf ARCADE (die Box
// baut, die Seite vergleicht Byte fuer Byte, arc.js entry). Dass die angebotenen Coins einem gehoeren, zeigt eine Unterschrift nur der Box; auf
// keiner Kette steht etwas davon. Laufende Swaps gehen aus beiden Ebenen weiter. Die Box haelt nie Schluessel oder Muenzen: sie baut Transaktionen, der Browser
// rechnet Skript, Adresse, Betraege, Ausgaben und Zeitsperren SELBST nach und signiert erst dann.
//
// Schluessel je Swap aus den 12 Woertern (nichts im Browser-Speicher, Neuladen = gesperrt):
//   m/24946'/1'/idx'  mit idx = die ersten 31 Bit von sha256(label)
//   Maker: label "maker:<x>:<n>:<y>:<m>:<dmin>:<exp>", auf ARCADE "maker:arctest:<x>:…" (alles steht im Angebot auf der Kette -> wiederherstellbar)
//   Taker: label "taker:<offer txid>";  Secret S = HMAC-SHA256(Taker-Schluessel, offer txid), H = sha256(S)
// Der Taker sperrt zuerst und haelt deshalb das Secret. Texte der Seite auf Englisch (Nutzer 2026-12-08).
// Seit 2026-12-29 (Paket 7): das Fenster oeffnet mit den Angeboten, was fehlt, steht mit seinem Knopf darueber; anbieten braucht drei Felder, annehmen
// eine Karte; bei jedem laufenden Swap steht, was als Naechstes geschieht und bis wann. Echte Coins gibt es nur gegen echte (swaps.rs trading).
// Seit 2026-12-26 (Website-Plan, Paket 2): vor dem Sperren wird alles geprueft, auch das KOT fuer die Annahme; eine Karte nennt beide
// Gebuehren (vorbelegt mit dem Vorschlag fuer den naechsten Block, aenderbar). Der letzte Stand bleibt stehen, bis der neue da ist.
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=19';
import * as K from './kit.js?v=6';
import * as PT from './parts.js?v=4';

// Hilfen aus app.js (setup); fuer den Tausch besonders: book() (das Orderbuch der offenen Ebene), toBook(b) (in seine Ebene wechseln), arc() (arc.js, nur in
// der Arcade-Ebene), name() (der eigene Name dort), names() (einen holen), mine() (mb_owner des Kontos), loadMine(), freeCoins() (Faucet -> "0.1 KOT"), typeName
let X = null;
let ov = null;         // letzte Antwort von /api/swaps
let maskTab = 'offers';
const ACC = 'kot', ARC = 'arctest';   // zugleich die Namen der Orderbuecher: die Kette, auf der es steht
const SEQ = 0xfffffffe;

export function setup(ctx) { X = ctx; }
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() {
  mask?.remove();
  document.removeEventListener('keydown', escClose);
  ov = null; seedCache = null; pushChecked = false; maskTab = 'offers'; mask = null; secEl = goEl = null; posted = coming = null; lead = taking = here = '';
  told.clear(); said.clear(); onWay.clear(); unfolded.clear(); drafts.clear();
}

// ------------------------------------------------------------------ Bytes, Hashes
const enc = new TextEncoder();
const hex = (b) => C.bytesToHex(b);
const unhex = (h) => C.hexToBytes(h);
const cat = (...a) => C.concatBytes(...a);
const u32 = (n) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n >>> 0, true); return b; };
const u64 = (n) => { const b = new Uint8Array(8); new DataView(b.buffer).setBigUint64(0, BigInt(n), true); return b; };
const varint = (n) => (n < 0xfd ? Uint8Array.of(n) : n <= 0xffff ? Uint8Array.of(0xfd, n & 0xff, n >> 8) : cat(Uint8Array.of(0xfe), u32(n)));
const dsha = (b) => C.sha256(C.sha256(b));
function hmac(key, msg) {
  let k = key.length > 64 ? C.sha256(key) : key;
  const pad = new Uint8Array(64); pad.set(k);
  const ip = pad.map((x) => x ^ 0x36), op = pad.map((x) => x ^ 0x5c);
  return C.sha256(cat(op, C.sha256(cat(ip, msg))));
}
function pushData(d) {
  if (d.length === 0) return Uint8Array.of(0);
  if (d.length <= 75) return cat(Uint8Array.of(d.length), d);
  if (d.length <= 255) return cat(Uint8Array.of(0x4c, d.length), d);
  return cat(Uint8Array.of(0x4d, d.length & 0xff, d.length >> 8), d);
}
function scriptnum(n) {
  const v = [];
  let x = n;
  while (x > 0) { v.push(x & 0xff); x = Math.floor(x / 256); }
  if (v.length && (v[v.length - 1] & 0x80)) v.push(0);
  return Uint8Array.from(v);
}

// ------------------------------------------------------------------ HTLC (wie admin/src/swaps.rs htlc_script)
// OP_IF OP_SIZE 32 OP_EQUALVERIFY OP_SHA256 <H> OP_EQUALVERIFY <recv> OP_ELSE <T> OP_CLTV OP_DROP <refund> OP_ENDIF OP_CHECKSIG
export function htlcScript(H, recv, refund, t) {
  const lock = t >= 1 && t <= 16 ? Uint8Array.of(0x50 + t) : pushData(scriptnum(t));
  return cat(Uint8Array.of(0x63, 0x82, 0x01, 0x20, 0x88, 0xa8), pushData(H), Uint8Array.of(0x88), pushData(recv), Uint8Array.of(0x67),
    lock, Uint8Array.of(0xb1, 0x75), pushData(refund), Uint8Array.of(0x68, 0xac));
}
const segwit = (net) => ['ltctest', 'btctest', 'ltc', 'btc'].includes(net);
const TIMED = (net) => net === 'kot';   // Kotia: jede Transaktion traegt eine Zeit, auch im Signatur-Hash
export function outScript(net, script) {
  return segwit(net) ? cat(Uint8Array.of(0x00, 0x20), C.sha256(script)) : cat(Uint8Array.of(0xa9, 0x14), C.hash160(script), Uint8Array.of(0x87));
}
function b58check(version, payload) {
  const v = cat(Uint8Array.of(version), payload);
  const all = cat(v, dsha(v).subarray(0, 4));
  const A = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
  let n = 0n;
  for (const b of all) n = n * 256n + BigInt(b);
  let s = '';
  while (n > 0n) { s = A[Number(n % 58n)] + s; n /= 58n; }
  for (const b of all) { if (b !== 0) break; s = `1${s}`; }
  return s;
}
function htlcAddress(net, script) {
  const c = params(net);
  return segwit(net) ? W.segwitAddress(c.hrp, 0, C.sha256(script)) : b58check(c.p2sh, C.hash160(script));
}
const params = (net) => {
  const c = (X.chainParams()?.chains || []).find((x) => x.chain === net);
  if (!c) throw new Error(`No parameters for ${net} yet – reload the page.`);
  return c;
};

// Signatur-Hash SIGHASH_ALL der einen Eingabe: Legacy (P2SH, scriptCode = HTLC-Skript) bzw. BIP143 (P2WSH)
const outputsBytes = (tx) => cat(...tx.outputs.map((o) => { const s = unhex(o.script); return cat(u64(o.value), varint(s.length), s); }));
const outpoint = (i) => cat(unhex(i.txid).reverse(), u32(i.vout));
export function sighash(tx, script, seg) {
  const i = tx.inputs[0];
  if (!seg) {
    return dsha(cat(u32(tx.version), tx.time != null ? u32(tx.time) : new Uint8Array(0), varint(1), outpoint(i), varint(script.length), script, u32(i.sequence),
      varint(tx.outputs.length), outputsBytes(tx), u32(tx.locktime), u32(1)));
  }
  return dsha(cat(u32(tx.version), dsha(outpoint(i)), dsha(u32(i.sequence)), outpoint(i), varint(script.length), script,
    u64(i.amount), u32(i.sequence), dsha(outputsBytes(tx)), u32(tx.locktime), u32(1)));
}
function signHash(h, priv) {
  const sig = C.secp256k1.sign(h, priv, { prehash: false, format: 'der', lowS: true });
  return hex(cat(sig, Uint8Array.of(1)));
}

// ------------------------------------------------------------------ Schluessel je Swap
let seedCache = null;
function seed() {
  const words = X.acct()?.words;
  if (!words) throw new Error('Unlock your wallet first.');
  if (!seedCache || seedCache.words !== words) seedCache = { words, seed: C.mnemonicToSeed(C.normalizeWords(words)) };
  return seedCache.seed;
}
function swapKey(label) {
  const h = C.sha256(enc.encode(label));
  const idx = ((h[0] << 24) | (h[1] << 16) | (h[2] << 8) | h[3]) & 0x7fffffff;
  const k = C.HDKey.fromMasterSeed(seed()).derive(`m/24946'/1'/${idx}'`);
  return { priv: k.privateKey, pub: k.publicKey, pubHex: hex(k.publicKey) };
}
const makerLabel = (b, x, n, y, m, dmin, exp) => `maker:${b === ARC ? `${ARC}:` : ''}${x}:${n}:${y}:${m}:${dmin}:${exp}`;
const makerKey = (s) => swapKey(makerLabel(s.book, s.x, s.n, s.y, s.m, s.dmin, s.exp));
const takerKey = (id) => swapKey(`taker:${id}`);
const secretOf = (k, id) => hmac(k.priv, unhex(id));

// ------------------------------------------------------------------ Betraege, Zeiten
const coins = (sats) => K.fmt((Number(sats || 0) / 1e8).toFixed(8));
function dur(secs) {
  secs = Math.max(0, Math.round(Number(secs) || 0));
  const d = Math.floor(secs / 86400), h = Math.floor((secs % 86400) / 3600), m = Math.floor((secs % 3600) / 60);
  return d ? `${d} d${h ? ` ${h} h` : ''}` : h ? `${h} h${m ? ` ${m} min` : ''}` : `${m} min`;
}
const chainOf = (net) => (ov?.chains || []).find((c) => c.chain === net) || { chain: net, name: net, unit: net, spacing: 150, confs: 3 };
const blocksFor = (net, secs) => Math.ceil((secs * 5) / 4 / chainOf(net).spacing);
const tB = (d) => (2 * d + 2) * 3600;
const tA = (d) => d * 3600;
const margin = (d) => Math.max(4 * 3600, d * 1800);
// Ist t nicht die vereinbarte Sperrhoehe? Die Box rechnet mit Hoehe und Takt von jetzt, diese Seite mit denen von eben: 3 Bloecke
// Spielraum, auf Kotia und ARCADE (der Takt aendert sich mit jedem Block um ein, zwei Sekunden) 5 % dazu, weit unter den 25 % Aufschlag
const notAgreed = (net, t, h, secs) => Math.abs(t - h - blocksFor(net, secs)) > 3 + (net === ACC || net === ARC ? blocksFor(net, secs) / 20 : 0);
function heightOf(net) {
  const h = chainOf(net).height;
  if (h == null) throw new Error(`The box does not know the height of ${chainOf(net).name} yet – try again in a minute.`);
  return h;
}

// ------------------------------------------------------------------ eigene Adressen
// Immer Account 1 (Nutzer 2026-12-27): ein Angebot gehoert zum Namen
// Auszahlungen: Native SegWit auf tLTC/tBTC, sonst Legacy (auf Kotia die Konto-Adresse)
function payTo(net) {
  const c = params(net);
  const type = segwit(net) && c.segwit && c.hrp ? 'native' : 'legacy';
  const key = W.keyFor(X.acct(), c, type);
  const address = W.addressOf(c, type, key);
  const script = type === 'native' ? cat(Uint8Array.of(0x00, 0x14), key.h160) : cat(Uint8Array.of(0x76, 0xa9, 0x14), key.h160, Uint8Array.of(0x88, 0xac));
  return { address, script: hex(script) };
}
// Woher eine Sperre bezahlt wird: die eigene Adresse auf der Kette mit dem meisten bestaetigten Guthaben (Kotia: nur Classic)
function payFrom(net, need) {
  const w = (X.wallets()?.wallets || []).find((x) => x.chain === net);
  const c = params(net);
  const list = (w?.addresses || []).filter((a) => W.typesOf(c).includes(a.type) && a.type !== 'pq' && a.confirmed != null).sort((a, b) => b.confirmed - a.confirmed);
  const a = list[0];
  if (!a) throw new Error(`Your coins on ${chainOf(net).name} cannot be read right now. Nothing was locked, please try again in a minute.`);
  if (a.confirmed < need) throw new Error(`Not enough confirmed coins on ${chainOf(net).name}: you need ${coins(need)} ${chainOf(net).unit} plus the fee on one address.`);
  const key = W.keyFor(X.acct(), c, a.type);
  if (W.addressOf(c, a.type, key) !== a.address) throw new Error('An address does not match your words – nothing signed.');
  return { address: a.address, type: a.type, key };
}

// ------------------------------------------------------------------ Pruefungen vor dem Signieren
function checkLock(r, net, script, value, fromScript) {
  const l = r.lock;
  if (l.chain !== net) throw new Error('The lock is on the wrong chain – nothing signed.');
  if (l.script !== hex(script)) throw new Error('The lock script is not the one your browser computed – nothing signed.');
  if (l.address !== htlcAddress(net, script)) throw new Error('The swap address does not match the script – nothing signed.');
  if (Number(l.value) !== value) throw new Error('The locked amount is not the agreed one – nothing signed.');
  const out = hex(outScript(net, script));
  const outs = r.tx.outputs;
  if (outs.filter((o) => o.script === out).length !== 1 || outs.find((o) => o.script === out).value !== value) throw new Error('The transaction does not lock exactly the agreed amount – nothing signed.');
  if (outs.some((o) => o.script !== out && o.script !== fromScript)) throw new Error('The transaction pays somewhere else – nothing signed.');
}
function checkSpend(r, lock, script, pay, refund) {
  const tx = r.tx, i = tx.inputs?.[0], net = lock.net || lock.chain;
  const fee = tx.outputs.length === 1 ? Number(lock.value) - tx.outputs[0].value : -1;
  if (tx.inputs.length !== 1 || i.txid !== lock.txid || Number(i.vout) !== Number(lock.vout) || Number(i.amount) !== Number(lock.value)) throw new Error('The transaction does not spend the swap lock – nothing signed.');
  if (i.script !== hex(script) || lock.script !== hex(script)) throw new Error('The lock script is not the one your browser computed – nothing signed.');
  if (Number(i.sequence) !== SEQ) throw new Error('Unexpected sequence – nothing signed.');
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== pay.script) throw new Error('The transaction does not pay to your own address – nothing signed.');
  // angesagt ist sie im Fenster; auf Litecoin und Bitcoin folgt sie dem Mempool und kann sich seither bewegt haben, bis zum Dreifachen
  if (!(fee > 0 && fee <= 3 * chainOf(net).fee && fee <= Number(lock.value) / 4)) throw new Error('The fee is not the announced one – nothing signed.');
  if (Number(tx.locktime) !== (refund ? Number(lock.t) : 0)) throw new Error('The time lock of the transaction is wrong – nothing signed.');
  if (Number(tx.version) !== (segwit(net) ? 2 : 1)) throw new Error('Unexpected transaction version – nothing signed.');
  if (TIMED(net) ? !(Math.abs(Number(tx.time) - Date.now() / 1000) < 3600) : tx.time != null) throw new Error('Unexpected transaction time – nothing signed (is your clock right?).');
}

/** Die Gebuehr einer Sperre: der Vorschlag fuer den naechsten Block (Pepecoin: mindestens die dort uebliche), bis der Nutzer sie aendert */
async function lockFee(net) {
  const fee = await K.feeFor(net, {});
  fee.rate = Math.max(fee.rate, chainOf(net).rate || 0);
  return fee;
}
const SLOW = 'With a fee below the suggestion your lock can come too late. Then the swap lapses, and your coins only come back after the time lock.';
const slow = (fee) => (fee.level && fee.rate < fee.level.start ? SLOW : '');
/** Eine Sperre bauen (messen, dann genau bezahlen) und pruefen. scriptFor(t) prueft die Zeitsperre, die die Box nennt, und rechnet
 *  daraus das Skript selbst. -> {r, hex, fee, vout} */
async function buildLock(body, net, rate, scriptFor, value) {
  if (X.other()) await X.loadWallets();   // ein anderer Account ist offen: die Guthaben von Account 1 holt dann niemand sonst
  const home = net === ACC, from = home ? X.acct() : payFrom(net, value);   // auf Kotia liegt das Geld auf der Adresse des Kontos selbst
  const sign = (r) => { if (!home) return W.signMeasured(r.tx, from.key, r.kind); const h = C.signTx(r.tx, from); return { hex: h, vsize: h.length / 2 }; };
  let fee = 0, r, signed;
  for (let k = 0; k < 5; k++) {
    r = await X.api('/api/swaps/lock', { ...body, from: from.address, fee, rate });
    signed = sign(r);
    if (net === ARC) break;   // dort rechnet die Box die Gebuehr aus dem Satz
    const want = Math.ceil(signed.vsize * rate) + 1;
    if (fee >= want) break;
    fee = want;
  }
  const own = r.tx.inputs[0].script, script = scriptFor(Number(r.lock.t));
  if (r.tx.inputs.some((x) => x.script !== own)) throw new Error('An input is not from your address – nothing signed.');
  checkLock(r, net, script, value, own);
  const out = hex(outScript(net, script));
  return { r, hex: signed.hex, fee: r.tx.fee, vout: r.tx.outputs.findIndex((o) => o.script === out) };
}
/** Die signierte Sperre absenden. Ist nicht klar, ob sie hinausging, merkt sich die Box sie trotzdem und sieht weiter nach. `sats`: was
 *  darin liegt, `get`: was man dafuer bekommt (fuer die Activity) */
async function sendLock(box, built, net, sats, get) {
  const log = { n: 0, kind: 'swap', text: `Swap for ${coins(get.value)} ${chainOf(get.chain).unit}`, addr: built.r.lock.address, sats, fee: built.fee };
  try { return await K.sendTx('/api/swaps/locksend', { offer: built.r.offer, hex: built.hex }, { chain: net, note: (t) => X.msg(box, t, 'wait'), log }); } catch (err) {
    throw err.unsure ? new Error('It is not sure whether your lock went out. This arcade keeps looking; “My swaps” shows what became of it. Please do not lock again.') : err;
  }
}

// ------------------------------------------------------------------ Die zwei Orderbuecher
const bookName = (b) => (b === ARC ? 'ARCADE' : 'Kotia');
const layerOf = (b) => (b === ARC ? 'Arcade layer' : 'Kotia layer');
const other = (b) => (b === ARC ? ACC : ARC);
const nextBlock = (b) => `with the next ${bookName(b)} block`;
const u16 = (n) => Uint8Array.of(n >> 8, n & 0xff), be = (b) => b.reverse();
/** Der Eintrag auf ARCADE (arcledger swaps.rs), hex: "SWAP" 1, die Art, die Felder; Zahlen big endian */
export function entryHex(c) {
  const head = cat(enc.encode('SWAP'), Uint8Array.of(1, c.op - 23));
  if (c.op === 24) return hex(cat(head, Uint8Array.of(c.x), be(u64(c.n)), Uint8Array.of(c.y), be(u64(c.m)), u16(c.dmin), unhex(c.key), be(u32(c.exp))));
  if (c.op === 25) return hex(cat(head, unhex(c.offer), unhex(c.h), u16(c.d), unhex(c.key), unhex(c.lock), be(u32(c.vout)), be(u32(c.t))));
  return hex(cat(head, unhex(c.offer)));
}
/** Was der Befehl `c` im Orderbuch `b` kostet: auf Kotia wird er dafuer wirklich gebaut */
async function entryCost(box, b, c, fee) {
  if (b === ACC) return (await X.mbSend(box, mbCmd(c), { dry: true, fee })).fee;
  await K.feeFor(ARC, fee);
  return X.arc().entryFee(entryHex(c), fee.rate);
}
/** Ins Orderbuch `b` schreiben, aus seiner Ebene. `op`, `body`: der Aufruf der Box, die prueft (und auf ARCADE baut); `c`: was dort stehen soll, hier
 *  selbst gerechnet. -> true oder null (abgebrochen) */
async function write(box, b, op, body, c, { what = '', lines = [], warn = '', text = '', fee = {}, ask = true }) {
  const log = text ? { text } : null, path = `/api/swaps/${op}`;
  if (b !== X.book()) throw new Error(`Please switch to the ${layerOf(b)} first.`);
  if (b === ARC) return await X.arc().entry(box, (rate) => X.api(path, { ...body, rate }), entryHex(c), { what, lines, warn, fee, confirm: ask, log }) ? true : null;
  const r = await X.api(path, body);
  if (Object.keys(c).some((x) => String(r.cmd[x]).toLowerCase() !== String(c[x]).toLowerCase())) throw new Error('The box names other terms than your browser – nothing signed.');
  X.msg(box, '', 'muted');
  return await X.mbSend(box, mbCmd(c), { what, lines, warn, fee, ask, log }) ? true : null;
}
/** Geschrieben wird aus der Ebene des Orderbuchs: ist die andere offen, wechselt die Seite dorthin, das Fenster bleibt -> true, wenn sie es tat */
async function toBook(b) {
  if (X.book() === b) return false;
  await X.toBook(b);
  if (X.book() !== b) throw new Error(`The ${layerOf(b)} cannot be opened right now.`);
  X.toast(`This is written on ${bookName(b)}: you are in the ${layerOf(b)} now.`);
  await openMask();
  return true;
}
/** Der Box zeigen, dass die Coins einem gehoeren (Nutzer 2026-12-30, statt "Link now"): eine Unterschrift mit dem Schluessel der Adresse, auf der sie
 *  liegen. Sie gilt nur hier und nur fuer dieses eine Angebot, und die Box gibt sie niemandem */
function proof(b, give, need, key, exp) {
  const f = payFrom(give, need);
  return { from: f.address, sig: C.signMessage(f.key.priv, ['monos-swap', ov.site, give, f.address, b, key, exp].join('\n')) };
}

// Die Felder als MoonBrix-Befehl; gesendet wie jeder MoonBrix-Befehl (Pruefung + Bestaetigung in mbSend)
function mbCmd(c) {
  if (c.op === 24) return { cmd: 'swapOffer', x: c.x, n: c.n, y: c.y, m: c.m, dmin: c.dmin, key: unhex(c.key), exp: c.exp };
  if (c.op === 25) return { cmd: 'swapTake', offer: c.offer, h: unhex(c.h), d: c.d, key: unhex(c.key), lock: c.lock, vout: c.vout, t: c.t };
  if (c.op === 26) return { cmd: 'swapCancel', offer: c.offer };
  throw new Error('unexpected swap command');
}

// eine Ausgabe der Sperre vorab (bzw. beim Abholen sofort) signieren
async function presign(s, kind, key) {
  const id = s.id, H = unhex(s.H);
  const pm = unhex(s.pub_maker), pt = unhex(s.pub_taker);
  const plan = {
    refund_a: { lock: s.locks.a, recv: pt, refund: pm, pay: s.x, refund_: true },
    redeem_a: { lock: s.locks.b, recv: pm, refund: pt, pay: s.y, refund_: false },
    refund_b: { lock: s.locks.b, recv: pm, refund: pt, pay: s.y, refund_: true },
    redeem_b: { lock: s.locks.a, recv: pt, refund: pm, pay: s.x, refund_: false },
  }[kind];
  if (!plan.lock) throw new Error('That lock does not exist yet.');
  // refund_a / redeem_a signiert der Maker, refund_b / redeem_b der Taker
  if (hex(key.pub) !== hex(kind.endsWith('_a') ? pm : pt)) throw new Error('This swap key does not come from your words – nothing signed.');
  const net = plan.lock.chain;
  const script = htlcScript(H, plan.recv, plan.refund, Number(plan.lock.t));
  const pay = payTo(net);
  const r = await X.api('/api/swaps/spendtx', { offer: id, kind, to: pay.address });
  const lock = { ...r.lock, net: r.lock.net || net };
  checkSpend(r, lock, script, pay, plan.refund_);
  const sig = signHash(sighash(r.tx, script, segwit(net)), key.priv);
  const body = { offer: id, kind, sig };
  if (kind === 'redeem_b') {
    const S = secretOf(key, id);
    if (hex(C.sha256(S)) !== s.H) throw new Error('Your secret does not match this swap.');
    body.secret = hex(S);
  }
  return X.api('/api/swaps/sign', body);
}

// ------------------------------------------------------------------ Push (Benachrichtigungen)
const b64u = (s) => Uint8Array.from(atob(s.replace(/-/g, '+').replace(/_/g, '/') + '==='.slice((s.length + 3) % 4)), (c) => c.charCodeAt(0));
const pushable = () => 'serviceWorker' in navigator && 'PushManager' in window && 'Notification' in window;
async function subscribe(ask) {
  if (!pushable()) throw new Error('This browser cannot receive notifications.');
  if (!ov?.vapid) throw new Error('The box has no push key yet.');
  if (ask && Notification.permission !== 'granted' && await Notification.requestPermission() !== 'granted') throw new Error('Notifications were not allowed – a swap needs them.');
  if (Notification.permission !== 'granted') return false;
  const reg = await navigator.serviceWorker.register('/sw.js?v=3', { scope: '/' });
  await navigator.serviceWorker.ready;
  let sub = await reg.pushManager.getSubscription();
  const key = b64u(ov.vapid);
  if (sub && sub.options?.applicationServerKey && hex(new Uint8Array(sub.options.applicationServerKey)) !== hex(key)) { await sub.unsubscribe(); sub = null; }
  if (!sub) sub = await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key });
  await X.api('/api/swaps/push', sub.toJSON());
  return true;
}
// Eingeschaltet wird nur durch einen Klick, je Wallet und Browser (Merker "push:on": 1 an, 0 aus). Still erneuert wird nur, was hier
// eingeschaltet ist: "Turn off" bleibt aus, und die Box erfaehrt nie von selbst, dass zwei Wallets im selben Browser liegen
let pushChecked = false, renewing = null;
async function renewPush() {
  if (pushChecked || !pushable() || Notification.permission !== 'granted' || !K.marks.ready()) return;
  pushChecked = true;
  const want = K.marks.get('push', 'on');
  if (want == null ? !(ov.push && X.alone()) : !want) return;   // ohne Merker, aber an: von vor Paket 4
  try { if (await subscribe(false) && want == null) K.marks.set('push', 'on', 1); } catch { /* egal */ }
}
const APPLE = () => /iPhone|iPad/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1);
/** Warum sich Meldungen hier nicht einschalten lassen; '' wenn doch */
function pushWhy() {
  if (!pushable()) return APPLE() ? 'On an iPhone or iPad notifications need the page as an app: Share → Add to Home Screen. Open it from there, sign in, then turn them on here.' : 'This browser cannot receive notifications.';
  return Notification.permission === 'denied' ? 'Your browser blocks notifications from this page. Allow them in the browser’s settings for this site, then come back.' : '';
}
/** Fuer den Bereich Account: {on: hier an} | {can: laesst sich einschalten, why} | {why: warum nicht} | {off: hier gibt es keine Swaps} */
export async function pushState() {
  if (!ov) await load();
  await renewing;
  if (!ov.enabled) return { off: true };
  if (pushWhy()) return { why: pushWhy() };
  if (ov.push && K.marks.get('push', 'on') === 1 && Notification.permission === 'granted') return { on: true };
  return { can: true, why: ov.push ? 'On in another browser of yours. You can turn them on here as well.' : '' };
}
/** An oder aus, fuer dieses Wallet in diesem Browser. -> ein Satz, wenn dazu noch etwas zu sagen ist */
export async function setPush(on) {
  if (on) { await subscribe(true); K.marks.set('push', 'on', 1); await load(); return ''; }
  const sub = await (await navigator.serviceWorker.getRegistration('/'))?.pushManager.getSubscription();
  if (sub) await X.api('/api/swaps/unpush', { endpoint: sub.endpoint });
  K.marks.set('push', 'on', 0);
  await load();
  return !ov.push && (ov.open_offer || ov.mine.some((x) => x.active)) ? 'You have an offer or a swap running: look here often enough not to miss your turn.' : '';
}

// ------------------------------------------------------------------ Daten
/** Kommt eine Zahlung an uns aus einem eigenen Swap? `address`: woher sie kam. -> "a swap" oder '' (Activity) */
export const via = (address) => (address && (ov?.mine || []).some((s) => [s.locks.a, s.locks.b].some((l) => l?.address === address)) ? 'a swap' : '');
export async function load() {
  const who = X.acct(), r = await X.api('/api/swaps');
  if (who !== X.acct()) return ov;   // inzwischen abgemeldet
  const ran = new Set((ov?.mine || []).filter(shown).map((s) => s.id));
  ov = { ...r, mine: r.mine || [] };
  // eben lief er noch: dann sagt die Seite, was daraus wurde, statt dass er nur verschwindet
  for (const s of ov.mine) if (ran.has(s.id) && !shown(s)) { const [what, more] = fate(s); X.toast(`${what}: ${sum(s.give)} for ${sum(s.get)}${more ? `, ${more}` : ''}.`, what === 'Swap finished' ? 'ok' : 'err'); }
  renewing = renewPush();
  return ov;
}

// ------------------------------------------------------------------ Laufende Swaps: im Wallet und oben im Tausch-Fenster
/** Der naechste Schritt. Gesperrt, aber noch nicht angenommen: genau ein Knopf, auch wenn die Rueckzahlung noch zu unterschreiben ist (E13) */
const nextOf = (s) => (s.role === 'taker' && s.state === 'open' && s.exp_secs > 0 && s.next === 'presign' ? 'take' : s.next);
const shown = (s) => s.active || ['lock', 'redeem', 'presign', 'take'].includes(s.next);
const told = new Map();    // Swap -> [Satz, Art]: was aus dem letzten Schritt wurde
const said = new Map();    // Angebot -> [Satz, Art]: warum es sich gerade nicht annehmen liess
const onWay = new Map();   // Angebot -> {text, at}: ein Eintrag dazu ist gesendet und wartet auf seinen Block
const unfolded = new Set();   // Swaps, deren "Details" offen sind
let posted = null;         // {text, at}: ein neues Angebot ist gesendet
let coming = null;         // {text, at}: KOT vom Faucet sind unterwegs
const waits = (w) => (w && Date.now() - w.at < 30 * 60e3 ? w.text : '');
const now = (text) => ({ text, at: Date.now() });
const secs = () => Date.now() / 1000;
const sum = (leg) => `${K.fmt(leg.amount)} ${leg.unit}`;
const hours = (h) => `${h} hour${Number(h) === 1 ? '' : 's'}`;
const legs = (give, get) => [['You give', sum(give)], ['You get', `${sum(get)}, minus ${coins(chainOf(get.chain).fee)} to collect it`]];
/** Kann man hier gerade mit dieser Kette tauschen? Der Betreiber schaltet das (swaps.rs trading) */
const trades = (net) => chainOf(net).trade === true;

let secEl = null, goEl = null, here = '', mask = null, failed = false;   // here: die Kette, die im Wallet offen ist; failed: die letzte Nachfrage ging nicht durch, der Takt fragt noch einmal
setInterval(() => {
  if (!X?.busy || document.hidden || X.busy()) return;
  if (mask?.isConnected || (secEl?.isConnected && (failed || (ov?.mine || []).some(shown)))) fresh();
}, 30_000);

/** Nur zeichnen, wenn sich etwas geaendert hat -> true, wenn gezeichnet wurde */
function put(el, html) { if (el._html === html) return false; el._html = html; el.innerHTML = html; return true; }
/** Keine Antwort: was da steht, bleibt stehen, mit einem Satz darueber */
function stale(el, err) {
  let p = el.querySelector(':scope > .ostale');
  if (!err) { p?.remove(); return; }
  if (!p) { p = document.createElement('p'); p.className = 'msg wait small ostale'; el.prepend(p); }
  p.textContent = `${err.message} This is the last state.`;
}
/** Still neu holen und zeichnen, wo gerade etwas zu sehen ist */
async function fresh() {
  const who = X.acct();
  let err = null;
  try { await load(); } catch (x) { err = x; }
  failed = !!err;
  if (who !== X.acct() || X.busy()) return;
  if (secEl?.isConnected) drawSection(err);
  if (mask?.isConnected) drawMask(err);
}

/** Im Wallet: beim Guthaben der Knopf (nur auf Ketten, die hier tauschen, E17) und auf jeder Kette die laufenden Swaps mit ihrem naechsten Schritt */
export function accountSection(el, go, chain) {
  if (!el) return;
  secEl = el; goEl = go; here = chain;
  if (ov) drawSection();
  return fresh();
}
function drawSection(err = null) {
  if (!ov) return;
  const can = ov.enabled && trades(here), live = ov.enabled ? ov.mine.filter(shown) : [];
  if (goEl?.isConnected && put(goEl, can ? '<button type="button" class="alt">Swap</button>' : '') && can) goEl.querySelector('button').onclick = () => openMask('offers');
  if (put(secEl, live.length ? `<div class="swapsec">${live.map(card).join('')}</div>` : '')) wire(secEl);
  stale(secEl, live.length ? err : null);   // ohne laufenden Swap steht hier nichts, was alt sein koennte
}
function wire(el) {
  el.querySelectorAll('[data-act]').forEach((b) => { b.onclick = () => act(b, b.dataset.id, b.dataset.act); });
  el.querySelectorAll('[data-fold]').forEach((d) => { d.ontoggle = () => { if (d.open) unfolded.add(d.dataset.fold); else unfolded.delete(d.dataset.fold); }; });
}

function lockRow(label, l) {
  if (!l) return '';
  const sealed = (l.state === 'locked' || l.state === 'pending') && !l.unsure;
  const st = l.unsure ? 'not sure yet' : { pending: 'sent, waiting for the first block', locked: 'sealed', spent: 'collected', refunded: 'refunded' }[l.state] || l.state;
  return `<div class="kv small"><b>${X.esc(label)}</b><span>${X.esc(l.name)}</span>
    <b>Swap address</b><span class="mono brk">${X.esc(l.address)}</span>
    <b>Sealed</b><span>${l.unsure ? '' : sealed ? 'yes · ' : 'no · '}${X.esc(st)}</span>
    <b>Amount</b><span>${X.esc(sum(l))}</span>
    <b>Confirmations</b><span>${l.confs ?? 0} of ${l.need_confs}</span>
    ${sealed ? `<b>Locked until</b><span>block ${l.t}, about ${X.esc(K.clock(l.until))}</span>` : ''}</div>`;
}
const QUIET = 'You get a notification. Nothing to do until then.';
/** Was als Naechstes geschieht und bis wann (E14) -> [Satz, leiser Satz darunter, [Knopf, Schritt]] */
function story(s) {
  const Who = s.with || 'The other side', next = nextOf(s), { a, b } = s.locks, t = secs(), get = sum(s.get), give = sum(s.give);
  const back = (l) => `Your ${give} come back by themselves, at about ${K.clock(l.until)}.`;
  if (next === 'unsure') return ['It is not sure yet whether your lock went out.', 'This arcade keeps looking; please do not lock again.'];
  if (next === 'presign') return ['Your coins are locked, only the safety transactions are missing.', 'With them this arcade brings your coins home at the right time, whatever happens.', ['Sign the safety transactions', 'presign']];
  if (s.role === 'taker') {
    if (s.d == null) {   // gesperrt, aber die Annahme steht noch in keinem Block
      if (next === 'take') return waits(onWay.get(s.id)) ? [waits(onWay.get(s.id)), QUIET] : ['Your coins are locked, but the offer is not taken yet.', '', ['Finish taking the offer', 'finish']];
      return ['The offer ended before it was taken.', b ? back(b) : ''];
    }
    if (!a) return s.lock_by > t ? [`${Who} locks the ${s.get.unit}, by ${K.clock(s.lock_by)} at the latest.`, QUIET] : [`${Who} did not lock in time.`, b ? back(b) : ''];
    if (s.secret_known) return [`Your ${get} are on their way to you.`, ''];
    if (next === 'redeem') return [`Your ${get} are ready. Collect them by ${K.clock(s.collect_by)}.`, '', [`Collect ${get}`, 'redeem']];
    // gleich nach dem Senden hat die Box die Sperre noch nicht gesehen ("pending"): dann wartet man, vorbei ist nichts
    if (next === 'wait_a' || (a.state === 'pending' && s.collect_by > t)) return [`${Who} has locked. Your ${get} are ready at about ${K.clock(t + a.wait_secs)}, then you collect them by ${K.clock(s.collect_by)}.`, QUIET];
    return ['The time to collect is over.', b ? back(b) : ''];
  }
  if (s.d == null) return ['Someone is taking your offer. It counts ' + nextBlock(s.book) + '.', QUIET];
  if (!a) {
    if (next === 'lock') return [`${Who} has locked. Lock your ${give} by ${K.clock(s.lock_by)}.`, 'After that the swap is off, and nothing left your wallet.', [`Lock ${give}`, 'lock']];
    if (next === 'wait_b' || (b?.state === 'pending' && s.lock_by > t)) return [`${Who} has taken your offer. Their coins are safe at about ${K.clock(t + (b?.wait_secs || 0))}, then it is your turn until ${K.clock(s.lock_by)}.`, QUIET];
    return ['The time to lock is over. The swap is off, and nothing left your wallet.', ''];
  }
  if (s.secret_known) return [`Your ${get} are on their way: this arcade collects them for you.`, ''];
  if (s.collect_by > t) return [`${Who} collects first, by ${K.clock(s.collect_by)} at the latest. Right after that this arcade collects your ${get}.`, 'You get a notification. Nothing to do for you.'];
  return [`${Who} did not collect in time.`, back(a)];
}
/** 1 Angebot, 2 der Annehmende sperrt, 3 der Anbietende sperrt, 4 der eine holt ab, 5 der andere: das, was gerade laeuft */
const stepOf = (s) => (s.d == null ? 2 : Math.min(5, s.step + 1));
function card(s) {
  const mine = s.role === 'maker' ? 'a' : 'b', theirs = mine === 'a' ? 'b' : 'a', id = X.esc(s.id), t = told.get(s.id), [line, more, button] = story(s);
  return `<div class="swapcard" data-swap="${id}">
    <p><b>${X.esc(sum(s.give))} for ${X.esc(sum(s.get))}</b> <span class="muted small">· ${bookName(s.book)}</span></p>
    <p class="small">Step ${stepOf(s)} of 5 · ${X.esc(line)}</p>
    ${more ? `<p class="muted small">${X.esc(more)}</p>` : ''}
    ${button ? `<div class="row"><button type="button" data-id="${id}" data-act="${button[1]}">${X.esc(button[0])}</button></div>` : ''}
    ${t ? `<p class="msg ${t[1]}">${X.esc(t[0])}</p>` : ''}
    <details class="small" data-fold="${id}"${unfolded.has(s.id) ? ' open' : ''}><summary>Details</summary>${lockRow('Your lock', s.locks[mine])}${lockRow('Their lock', s.locks[theirs])}</details></div>`;
}

/** Ein Schritt eines laufenden Swaps. Jeder liefert den Satz, der danach in der Karte steht, oder null (abgebrochen) */
async function act(btn, id, what) {
  const box = btn.closest('.swapcard'), s = (ov?.mine || []).find((x) => x.id === id);
  if (!s || btn.disabled) return;
  if (what === 'finish' && s.book !== X.book()) {   // nur das muss noch ins Orderbuch
    try { await toBook(s.book); } catch (err) { X.toast(err.message, 'err'); return; }
    const again = mask?.querySelector(`[data-act="finish"][data-id="${CSS.escape(id)}"]`);
    if (again) await act(again, id, what);
    return;
  }
  X.setBusy(true); btn.disabled = true; told.delete(id);
  try {
    if (!await X.unlock(box)) return;
    const t = await ({ lock: lockA, redeem, presign: presignAll, finish })[what](box, s);
    told.set(id, t ? [t, 'ok'] : ['Cancelled. Nothing was sent.', 'muted']);
    if (t) X.toast(t);
  } catch (err) { told.set(id, [err.message, 'err']); X.toast(err.message, 'err'); } finally {
    X.setBusy(false); btn.disabled = false;
    await fresh();
  }
}

async function presignAll(box, s) {
  if (s.role === 'maker') {
    const k = makerKey(s);
    if (hex(k.pub) !== s.pub_maker) throw new Error('This swap key does not come from your words.');
    if (s.locks.a && !s.presigned.refund_a) { X.msg(box, 'Signing your refund …', 'wait'); await presign(s, 'refund_a', k); }
    if (s.locks.b && !s.presigned.redeem_a) { X.msg(box, 'Signing your collection …', 'wait'); await presign(s, 'redeem_a', k); }
  } else {
    const k = takerKey(s.id);
    if (s.locks.b && !s.presigned.refund_b) { X.msg(box, 'Signing your refund …', 'wait'); await presign(s, 'refund_b', k); }
  }
  return 'Safety transactions signed – the box sends them at the right time.';
}

/** Wann eine Sperre bei Block `t` von `net` endet (Hoehe jetzt `h`), als Uhrzeit */
const backAt = (net, t, h) => K.clock(secs() + (t - h) * chainOf(net).spacing);
async function lockA(box, s) {
  const k = makerKey(s);
  if (hex(k.pub) !== s.pub_maker) throw new Error('This swap key does not come from your words.');
  const d = Number(s.d), net = s.x, b = s.locks.b, H = unhex(s.H), pt = unhex(s.pub_taker), fee = await lockFee(net);
  let built;
  for (let ok = 'again'; ok === 'again';) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    X.msg(box, 'Building your lock …', 'wait');
    await load();   // frische Hoehen: Pepecoin hat jede Minute einen Block
    const hy = heightOf(s.y), hx = heightOf(net);
    // die Regel selbst nachrechnen: bis T_B bleibt mindestens T_A + Abstand
    if ((Number(b.t) - hy) * chainOf(s.y).spacing < blocksFor(net, tA(d)) * chainOf(net).spacing + margin(d)) throw new Error('Too late: the taker’s lock would end too soon after yours.');
    const scriptFor = (t) => {
      if (notAgreed(net, t, hx, tA(d))) throw new Error('The time lock the box proposes is not the agreed one – nothing signed.');
      return htlcScript(H, pt, k.pub, t);   // B holt mit S ab, A bekommt nach T_A zurueck
    };
    built = await buildLock({ offer: s.id, side: 'a' }, net, fee.rate, scriptFor, s.n);
    X.msg(box, '', 'muted');
    const t = Number(built.r.lock.t);
    ok = await K.askFee(fee, (f) => X.confirmCard(box, `Lock ${sum(s.give)} for ${s.with}?`, [...legs(s.give, s.get),
      ['Fee', `${coins(built.fee)} ${chainOf(net).unit}`], ['If it fails', `your ${sum(s.give)} are back by about ${backAt(net, t, hx)}`], ...realRow(net, s.y)], 'Lock',
    { chain: net, warn: warnings(net, s.y, fee), fee: f, details: [['Swap address', built.r.lock.address], ['Refund from block', String(t)], ['Chains', `${chainOf(net).name}, ${chainOf(s.y).name}`]] }));
    if (!ok) return null;
  }
  const end = K.begin('Locking your side of a swap …');
  try {
    X.msg(box, 'Sending your lock …', 'wait');
    await sendLock(box, built, net, s.n, s.get);
    try {
      await load();
      const s2 = (ov.mine || []).find((x) => x.id === s.id);
      if (s2) await presignAll(box, s2);
    } catch (err) { throw new Error(`Your lock is out, but its safety transactions are not signed yet. ${err.message}`); }
  } finally { end(); }
  return 'Locked. The other side collects first, then this arcade collects your coins by itself.';
}

async function redeem(box, s) {
  const k = takerKey(s.id);
  if (hex(k.pub) !== s.pub_taker) throw new Error('This swap key does not come from your words.');
  X.msg(box, 'Collecting with your secret …', 'wait');
  const end = K.begin('Collecting the coins of a swap …');
  try {
    const r = await presign(s, 'redeem_b', k);
    return `Collected (${String(r.txid).slice(0, 12)}…). The other side completes by itself now.`;
  } catch (err) {
    throw err.unsure ? new Error('The connection broke while collecting. If the button is still there in a minute, press it again: it is the same payment and cannot go out twice.') : err;
  } finally { end(); }
}

const takenText = (b) => `The offer is taken ${nextBlock(b)}. Then it is the other side’s turn to lock.`;
/** Gesperrt ist schon, die Annahme im Orderbuch fehlt noch: der Vorgang brach dazwischen ab */
async function finish(box, s) {
  const k = takerKey(s.id);
  if (!s.presigned.refund_b) { X.msg(box, 'Signing your refund …', 'wait'); await presign(s, 'refund_b', k); }
  const l = s.locks.b, c = { op: 25, offer: s.id, h: hex(C.sha256(secretOf(k, s.id))), d: Number(s.locked_d), key: k.pubHex, lock: l.txid, vout: Number(l.vout), t: Number(l.t) };
  if (!await write(box, s.book, 'take', { offer: s.id }, c, { what: 'Finish taking the offer?', lines: legs(s.give, s.get), text: 'Take a swap offer' })) return null;
  onWay.set(s.id, now(takenText(s.book)));
  return takenText(s.book);
}

// ------------------------------------------------------------------ Tausch-Fenster (ueber der ganzen Seite)
// Es oeffnet mit den Angeboten; die Erklaerung steht in zwei Saetzen darueber und ganz hinter "How it works" (Paket 7)
const TABS = [['offers', 'Offers'], ['new', 'New offer'], ['past', 'History']];
let lead = '';   // zu diesem Swap fuehrt ein Link oder eine Meldung (show), sobald die Daten da sind
export function openMask(tab) {
  if (tab) maskTab = tab;
  if (!mask) {
    mask = document.createElement('div');
    mask.id = 'swapmask';
    mask.setAttribute('role', 'dialog'); mask.setAttribute('aria-modal', 'true'); mask.setAttribute('aria-label', 'Atomic swap');
    mask.innerHTML = `<div class="swapwin"><div class="swaphead"><h2>Atomic swap</h2>
        <button type="button" class="x" id="swapx" aria-label="Close">✕</button></div>
      <div class="swapbody" id="swapmine"></div>
      <p class="muted small">You give coins of one chain and get coins of another, directly from the other person. Either both get theirs, or both get their own back.</p>
      <p class="small"><button type="button" class="link" id="swaphow" aria-expanded="false" aria-controls="swapexp">How it works</button></p>
      <div class="swapbody hidden" id="swapexp"></div>
      <p class="msg wait small hidden" id="swapone">${FIRST}</p>
      <div class="tabs" id="swaptabs">${TABS.map(([k, t]) => `<button type="button" data-t="${k}">${t}</button>`).join('')}</div>
      <div class="swapbody box" id="swapbody">${TABS.map(([k]) => `<div data-tab="${k}"><p class="muted">Loading …</p></div>`).join('')}</div></div>`;
    mask.querySelector('#swapx').onclick = closeMask;
    mask.querySelectorAll('#swaptabs button').forEach((b) => { b.onclick = () => { maskTab = b.dataset.t; showTab(); fresh(); }; });
    const how = mask.querySelector('#swaphow'), exp = mask.querySelector('#swapexp');
    how.onclick = () => { const on = exp.classList.contains('hidden'); exp.classList.toggle('hidden', !on); how.setAttribute('aria-expanded', String(on)); how.textContent = on ? 'Hide' : 'How it works'; if (on && ov) put(exp, howText()); };
  }
  if (!mask.isConnected) { document.body.append(mask); document.addEventListener('keydown', escClose); }
  mask.querySelector('#swapone').classList.toggle('hidden', !X.other());
  showTab();
  drawMask();
  if (!X.mine()) X.loadMine().then(() => { if (mask?.isConnected && !X.busy()) drawMask(); }, () => {});
  if (X.other()) X.loadWallets().then(() => { if (mask?.isConnected && !X.busy()) drawMask(); }, () => {});
  return fresh();
}
/** Genau diesen Swap zeigen: aus einer Meldung oder einem Link (E4). Eine laufende Rueckfrage bleibt, wie sie ist */
export async function show(id) {
  await openMask();   // mit frischen Daten: ein eben erst angenommenes Angebot kennt der letzte Stand noch nicht
  lead = id;
  toLead();
}
function toLead() {
  if (!lead || !ov || !mask?.isConnected) return;
  const id = lead, s = ov.mine.find((x) => x.id === id), open = (ov.offers || []).some((o) => o.id === id);
  if (!s && !open) { if (!failed) { lead = ''; X.toast('This swap belongs to another wallet.', 'err'); } return; }
  lead = '';
  if (!s || !shown(s)) { maskTab = open ? 'offers' : 'past'; showTab(); }
  const el = mask.querySelector(`[data-swap="${CSS.escape(id)}"]`);
  if (!el) return;
  el.scrollIntoView({ block: 'nearest' });
  el.classList.add('led');
  setTimeout(() => el.classList.remove('led'), 2500);
}
/** Jeder Reiter bleibt gezeichnet und wird nur aus- und eingeblendet: was im Formular steht, bleibt (C16) */
function showTab() {
  mask.querySelectorAll('#swaptabs button').forEach((b) => { const on = b.dataset.t === maskTab; b.classList.toggle('on', on); b.setAttribute('aria-pressed', String(on)); });
  mask.querySelectorAll('[data-tab]').forEach((x) => x.classList.toggle('hidden', x.dataset.tab !== maskTab));
  mask.querySelector('#swapbody > .msg')?.remove();
}
function escClose(e) { if (e.key === 'Escape' && !mask?.querySelector('.ask')) closeMask(); }
/** Von aussen, wenn darunter etwas gezeigt wird */
export function close() { if (mask?.isConnected) closeMask(); }
function closeMask() {
  mask?.remove();
  document.removeEventListener('keydown', escClose);
  if (secEl?.isConnected) fresh();
}
function drawMask(err = null) {
  const tab = (k) => mask.querySelector(`[data-tab="${k}"]`), mine = mask.querySelector('#swapmine'), exp = mask.querySelector('#swapexp');
  const all = (html) => { for (const [k] of TABS) put(tab(k), html); };
  if (!ov) { if (err) all(`<p class="msg err" role="alert">${X.esc(err.message)}</p>`); return; }
  if (!ov.enabled) { put(mine, ''); all('<p class="muted">Atomic swaps are switched off on this arcade.</p>'); return; }
  const live = ov.mine.filter(shown);
  if (put(mine, live.length ? `<h3>My swaps</h3>${live.map(card).join('')}` : '')) wire(mine);
  stale(mine, err);
  if (!exp.classList.contains('hidden')) put(exp, howText());
  drawOffers(tab('offers'));
  drawNew(tab('new'));
  drawPast(tab('past'));
  toLead();
}

function howText() {
  const lim = ov.limits || {}, on = (ov.chains || []).filter((c) => c.trade), real = on.some((c) => c.real);
  const ch = on.map((c) => `${X.esc(c.name)} (${X.esc(c.unit)}, ${c.confs} confirmations${c.real ? ', <b>real coins</b>' : ''}${c.borrowed ? ', borrowed node' : ''})`).join(', ');
  const lent = on.filter((c) => c.borrowed).map((c) => X.esc(c.name)).join(', ');
  return `<h3>What this is</h3>
  <p>An atomic swap trades coins of one chain for coins of another chain directly between two people – <b>without anyone in the middle holding the coins</b>. Either both sides get their coins, or both get their own back.${ch ? ` Chains on this arcade: ${ch}.` : ''} ${real ? 'Coins of test networks are not real money; the others are – start with small amounts.' : 'These are coins of test networks, not real money.'}</p>
  <h3>The idea: a lock with a secret and a clock</h3>
  <p>Each side puts its coins on a <b>swap address</b> (an HTLC – hash time locked contract). The coins there can leave in exactly two ways:</p>
  <ul><li><b>Collect:</b> the other side takes them, but only by showing a <b>secret S</b> whose fingerprint H = SHA-256(S) is written into the lock.</li>
  <li><b>Refund:</b> after a fixed block height (the time lock) the owner takes them back.</li></ul>
  <p>The taker of an offer creates the secret. Whoever collects first has to publish S on the chain – and with that S the other side can collect too. That is what makes it atomic.</p>
  <h3>Who does what</h3>
  <ol class="timeline">
    <li><b>Maker (A) posts an offer</b> in the order book of the layer A is in – on Kotia in the Kotia layer, on ARCADE in the Arcade layer: “I give n of coin x for m of coin y”, a minimum time d<sub>min</sub> (${lim.dmin}–${lim.dmax} h) and how long the offer is valid (at most 7 days). One open offer per person for now, in one of the two. A needs a name there and notifications switched on. A’s browser shows this arcade, and nobody else, that the coins are A’s: it signs with the key of their address.</li>
    <li><b>Taker (B) accepts</b> – the box first sends A a silent check notification; only if A’s browser answers within 30 seconds (or A is online right now) can B go on. In one step B picks the time d ≥ d<sub>min</sub>, <b>locks m of coin y</b> on a swap address for A (time lock T<sub>B</sub> ≈ 2·d + 2 hours), signs the refund in advance, and writes the acceptance into the same order book. B’s browser computes the secret S from B’s words; it never leaves the browser before B collects.</li>
    <li><b>A locks n of coin x</b> on a swap address for B (time lock T<sub>A</sub> ≈ d hours) after B’s lock has its confirmations – within 2 hours of the acceptance, otherwise the swap lapses and B gets a refund. A’s browser signs in advance: A’s refund, and A’s collection of B’s coins (still without S).</li>
    <li><b>B collects</b> A’s coins with S (at least one hour before T<sub>A</sub>). The box sees S.</li>
    <li><b>The box completes A’s side:</b> it inserts S into A’s pre-signed collection and sends it. If anything stops, the box sends the pre-signed refunds once the time locks run out.</li>
  </ol>
  <p>Once an offer is taken, this arcade keeps its own copy of the terms: a swap that runs goes on from both layers, even if the order book does not answer.</p>
  <h3>Who sees what</h3>
  <p>The order book shows your name, the amounts and the times, not the address your coins lie on. The other side only learns whether you have enough. <b>After a swap that address can be found:</b> the lock is a normal payment from it, and the acceptance in the order book names the lock.</p>
  <h3>Why the times are ordered this way</h3>
  <p>B locks first and holds the secret, so B’s lock must last longer: T<sub>B</sub> ends at least max(4 h, d/2) after T<sub>A</sub>. If B collects late, A still has hours left to collect. Every time lock gets 25 % extra blocks in case a chain is slow.</p>
  <h3>What the box can and cannot do</h3>
  <ul><li>It <b>never holds your keys or coins</b>. Each swap has its own key, derived from your 12 words (path m/24946'/1'/…); nothing is stored in this browser – reloading locks again.</li>
  <li>Your browser checks every transaction before signing: script, swap address, amount, outputs, fee and time lock. A signature only covers exactly those outputs – the box cannot redirect anything.</li>
  <li>The pre-signed transactions only let the box <i>send</i> what you already signed: your refund to your own address, your collection to your own address.</li></ul>
  ${lent ? `<h3>Borrowed chains</h3>
  <p>This arcade runs no node of its own for ${lent}: the blocks come from other arcades. The box does not take their word for it – it checks the work, the difficulty, the order and the age of every block itself and finds the locks in them. If nobody delivers fresh blocks, no new lock is possible on that chain, and collections and refunds have to wait until an arcade that shares it is reachable again.</p>` : ''}
  <h3>Reachable</h3>
  <p>Only offers of makers that are reachable show up: notifications are on and their arcade has seen them within the last ${reach()} hours. Notifications carry no amounts, addresses or names.</p>
  <h3>Costs</h3>
  <p>No fee for the arcade. You pay the normal network fees: the lock on your chain, the offer or acceptance on Kotia (KOT) or ARCADE (tARC), and the fee of the collection or refund, which is taken from the coins you receive.</p>`;
}
const reach = () => Math.round((ov.limits?.reach_secs || 10800) / 3600);
const FIRST = 'Swaps run through Account 1: its coins are used, and what you get arrives there.';

// ------------------------------------------------------------------ Was vorher da sein muss (E15)
const confirmedOn = (net) => (X.wallets()?.wallets || []).find((x) => x.chain === net)?.addresses?.find((a) => a.type === 'legacy')?.confirmed ?? null;
/** -> [{ok, text, button, go}] fuer das Orderbuch der offenen Ebene */
function needs() {
  const b = X.book(), name = X.name(), KU = chainOf(b).unit, have = confirmedOn(b), l = [];
  l.push(name ? { ok: true, text: `Your name: ${name}` } : { text: `You have no ${b === ARC ? '@name' : 'name'} yet. The other side sees it.`, button: 'Choose a name', go: 'name' });
  const enough = have === null || have >= 500 * (K.lastLevel(b)?.start || 1);   // so gross wird ein Angebot oder eine Annahme hoechstens
  l.push(enough ? { ok: true, text: `${KU} for the small fees` } : b === ACC && waits(coming) ? { text: waits(coming) } : { text: `You need a little ${KU} for the fees`, ...(b === ACC ? { button: `Get ${KU}`, go: 'kot' } : {}) });
  const why = ov.push ? '' : pushWhy();
  l.push(ov.push ? { ok: true, text: 'Notifications are on' } : why ? { text: why } : { text: 'Notifications are off. They tell you when it is your turn.', button: 'Turn on', go: 'push' });
  return l;
}
const MISSING = 'Something is still missing for a swap: see the list at the top.';
/** Was fehlt, mit seinem Knopf; ist alles da, ist die Liste weg */
function drawNeeds(el, off = false) {
  const l = off ? [] : needs();
  if (!put(el, l.every((x) => x.ok) ? '' : `<h3>${ov.mine.length ? 'Before you can swap' : 'Before your first swap'}</h3><div class="needs">${l.map((x) => `<div class="need${x.ok ? ' ok' : ''}"><span>${x.ok ? '✓ ' : ''}${X.esc(x.text)}</span>${x.button ? `<button type="button" class="sm" data-go="${x.go}">${X.esc(x.button)}</button>` : ''}</div>`).join('')}</div>`)) return;
  el.querySelectorAll('[data-go]').forEach((b) => { b.onclick = () => fix(b, el); });
}
async function fix(btn, el) {
  const what = btn.dataset.go;
  if (what === 'name') { closeMask(); return X.names(); }
  X.setBusy(true); btn.disabled = true;
  try {
    if (what === 'kot') coming = now(`${await X.freeCoins()} are on their way. They count with the next block.`);
    if (what === 'push') { await setPush(true); X.toast('Notifications are on.'); }
  } catch (err) { X.msg(el, what === 'kot' ? `${err.message} Any ${chainOf(ACC).unit} sent to your ${chainOf(ACC).name} address will do.` : err.message); } finally { X.setBusy(false); btn.disabled = false; }
  if (!el.querySelector('.msg.err')) fresh();
}

// ------------------------------------------------------------------ Angebote
const alike = (x, y) => !!chainOf(x).real === !!chainOf(y).real;
let taking = '';   // dieses Angebot nimmt man gerade an: solange bleibt die Liste stehen
function drawOffers(el) {
  if (!el.querySelector('[data-list]')) { el._html = null; el.innerHTML = '<div data-needs></div><div data-list></div>'; }
  if (taking) return;
  drawNeeds(el.querySelector('[data-needs]'));
  const b = X.book(), o2 = other(b), box = el.querySelector('[data-list]'), all = ov.offers || [], list = all.filter((o) => o.mine || o.book === b), t = secs();
  if (ov.open_offer) posted = null;
  const wait = (o) => waits(onWay.get(o.id));
  const btn = (o) => (wait(o) ? `<span class="muted small">${X.esc(wait(o))}</span>` : o.mine ? `<button type="button" class="alt sm" data-w="${X.esc(o.id)}">Withdraw</button>` : `<button type="button" class="sm" data-k="${X.esc(o.id)}">Take</button>`);
  // dieselbe Zeile wie an den Boersen von MoonBrix und Omnilayer (LW18)
  const row = (o) => {
    const note = said.get(o.id), who = o.mine ? '' : [o.maker || 'unnamed', o.online ? 'online now' : `seen ${K.clock(t - o.seen_secs)}`].join(' · ');
    return `<div data-swap="${X.esc(o.id)}">${PT.offer({ key: null, what: sum(o.give), name: who, each: PT.each(o.get.value, o.give.value, 8, o.get.unit), total: sum(o.get), time: o.mine || o.exp_secs > 3 * 3600 ? '' : `ends in ${dur(o.exp_secs)}`, button: btn(o) })}<div class="takecard" id="tk-${X.esc(o.id)}">${note ? `<p class="msg ${note[1]}">${X.esc(note[0])}</p>` : ''}</div></div>`;
  };
  const own = (o) => `<h3>Your offer${o.book === b ? '' : ` · in the order book on ${bookName(o.book)}`}</h3><div class="plist">${row(o)}</div>${wait(o) ? '' : `<p class="muted small">${!ov.push ? 'Others do not see it right now: your notifications are off.' : trades(o.give.chain) && trades(o.get.chain) ? `Others see it in the ${layerOf(o.book)} while this page is open, and until ${K.clock(t + (ov.limits.reach_secs || 10800))} after that.` : 'Others do not see it right now: one of the two coins is not open for swaps on this arcade.'} It ends ${K.clock(t + o.exp_secs)}.</p>`}`;
  // je Paar das guenstigste Stueck zuerst; oben, was zur offenen Coin passt; echte gegen Test-Coins ganz unten, mit Warnung (Entscheidung 3)
  const groups = new Map();
  for (const o of list.filter((x) => !x.mine)) { const k = `${o.give.chain} ${o.get.chain}`; if (!groups.has(k)) groups.set(k, []); groups.get(k).push(o); }
  const rank = ([o]) => (alike(o.give.chain, o.get.chain) ? 0 : 10) + (o.get.chain === here ? 0 : o.give.chain === here ? 1 : 2);
  const html = [...groups.values()].sort((a, b) => rank(a) - rank(b)).map((l) => {
    const [o] = l, warn = alike(o.give.chain, o.get.chain) ? '' : warnings(o.get.chain, o.give.chain) || `${o.give.unit} are real coins, ${o.get.unit} are test coins without value.`;
    l.sort((a, b) => PT.cheapest({ price: a.get.value, amount: a.give.value }, { price: b.get.value, amount: b.give.value }));
    return `<h3 class="asis">${X.esc(o.give.unit)} for ${X.esc(o.get.unit)}</h3>${warn ? `<p class="msg err small">${X.esc(warn)}</p>` : ''}<div class="plist">${l.map(row).join('')}</div>`;
  }).join('');
  // Eintraege der anderen Ebene stehen nicht dazwischen, aber sie sind einen Klick entfernt
  const there = all.filter((o) => !o.mine && o.book === o2).length;
  const hint = there ? `<p class="small"><button type="button" class="link" data-layer>${there} more offer${there === 1 ? '' : 's'} on the ${layerOf(o2)}</button></p>` : '';
  const quiet = (k) => (ov.books?.[k]?.error ? `<p class="msg wait small">The order book on ${bookName(k)} does not answer right now. Swaps that run go on.</p>` : '');
  const none = html || quiet(b) ? '' : `<p class="muted">No offers ${list.length ? 'of others ' : ''}right now.${ov.open_offer || waits(posted) ? '' : ' <button type="button" class="link" data-make>Make one</button>'}</p>`;
  if (!put(box, `<h3 class="asis">Order book: ${b === ARC ? 'ARCADE (testnet)' : 'Kotia'}</h3>${quiet(b)}${waits(posted) ? `<p class="msg ok">${X.esc(posted.text)}</p>` : ''}${list.filter((o) => o.mine).map(own).join('')}${html}${none}${hint}${quiet(o2)}`)) return;
  const go = box.querySelector('[data-layer]');
  if (go) go.onclick = async () => { try { await X.toBook(o2); await fresh(); } catch (err) { X.toast(err.message, 'err'); } };
  box.querySelectorAll('[data-k]').forEach((b) => { b.onclick = () => takeNow(b, box.querySelector(`#tk-${CSS.escape(b.dataset.k)}`), list.find((o) => o.id === b.dataset.k)); });
  box.querySelectorAll('[data-w]').forEach((b) => { b.onclick = () => cancel(b, b.dataset.w); });
  const make = box.querySelector('[data-make]');
  if (make) make.onclick = () => { maskTab = 'new'; showTab(); };
}
async function cancel(btn, id) {
  const body = mask.querySelector('#swapbody'), b = (ov.offers || []).find((o) => o.id === id)?.book || X.book();
  try { await toBook(b); } catch (err) { X.toast(err.message, 'err'); return; }
  X.setBusy(true); btn.disabled = true;
  try {
    if (!await X.unlock(body)) return;
    X.msg(body, 'Building the withdrawal …', 'wait');
    if (!await write(body, b, 'cancel', { offer: id }, { op: 26, offer: id }, { what: 'Withdraw your swap offer?', text: 'Withdraw a swap offer' })) { X.msg(body, '', 'muted'); return; }
    onWay.set(id, now(`Withdrawn. It is gone ${nextBlock(b)}.`));
    drawMask();
    X.toast(`Offer withdrawn. It is gone ${nextBlock(b)}.`);
  } catch (err) { X.msg(body, err.message); X.toast(err.message, 'err'); } finally { X.setBusy(false); btn.disabled = false; fresh(); }
}

/** "Take": fehlt noch etwas, steht es oben in der Liste; sonst kommt gleich die eine Karte */
async function takeNow(btn, el, o) {
  said.delete(o.id);
  if (needs().some((x) => !x.ok)) { X.msg(el, MISSING); mask.scrollTop = 0; mask.querySelector('[data-tab="offers"] .needs')?.classList.add('led'); return; }
  X.setBusy(true); btn.disabled = true; taking = o.id;
  let done = false;
  try { done = await take(el, o); if (!done) said.set(o.id, ['Cancelled. Nothing was locked.', 'muted']); } catch (err) { said.set(o.id, [err.message, 'err']); X.toast(err.message, 'err'); } finally {
    X.setBusy(false); btn.disabled = false; taking = '';
    await fresh();
    if (done && mask?.isConnected) mask.scrollTop = 0;   // weiter geht es oben unter "My swaps"
  }
}
/** In der Karte: aus der Zeit wird eine Auswahl; eine andere baut die Karte neu */
function pickHours(row, d, o, done) {
  const s = document.createElement('select');
  s.setAttribute('aria-label', 'Hours to swap');
  for (let h = o.dmin; h <= ov.limits.dmax; h++) { const x = document.createElement('option'); x.value = h; x.textContent = `${hours(h)}${h === o.dmin ? ' (shortest)' : ''}`; x.selected = h === d; s.append(x); }
  s.onchange = () => done(Number(s.value));
  row.replaceChildren(s);
  s.focus();
}
/** Ein Angebot annehmen -> true, sobald die eigene Sperre draussen ist: dann geht es unter "My swaps" weiter, auch nach einem Abbruch */
async function take(el, o) {
  if (!await X.unlock(el)) return false;
  const net = o.get.chain, value = o.get.value, k = takerKey(o.id), H = C.sha256(secretOf(k, o.id));
  // 1. ist der Maker erreichbar? (stille Benachrichtigung, Antwort des Service Workers)
  X.msg(el, `Asking ${o.maker || 'the other side'} …`, 'wait');
  const p = await X.api('/api/swaps/probe', { offer: o.id });
  let there = p.online;
  for (let i = 0; i < 15 && !there; i++) {
    await new Promise((r) => setTimeout(r, 2000));
    there = (await X.api(`/api/swaps/probe?id=${encodeURIComponent(p.id)}`)).acked;
  }
  if (!there) throw new Error(`${o.maker || 'The other side'} did not answer within 30 seconds – they are not reachable right now. Nothing was locked.`);
  // 2. alles pruefen, bevor etwas gesperrt wird (E13): Sperre und Annahme sind gebaut, eine Karte nennt beide Gebuehren
  const B = o.book, same = net === B, fee = await lockFee(net), kot = same ? fee : await K.feeFor(B, {}), KU = chainOf(B).unit;   // kot: der Satz fuer das Orderbuch
  let built, c, d = o.dmin;   // die kuerzeste Zeit ist gesetzt
  for (let ok = 'again'; ok === 'again';) {
    X.msg(el, 'Building your lock …', 'wait');
    await load();   // frische Hoehen: Pepecoin hat jede Minute einen Block
    const hy = heightOf(net), h = d;
    const scriptFor = (t) => {
      if (notAgreed(net, t, hy, tB(h))) throw new Error('The time lock the box proposes is not the agreed one – nothing signed.');
      return htlcScript(H, unhex(o.pub), k.pub, t);   // A holt mit S ab, B bekommt nach T_B zurueck
    };
    built = await buildLock({ offer: o.id, side: 'b', d, pub: k.pubHex, h: hex(H) }, net, fee.rate, scriptFor, value);
    const t = Number(built.r.lock.t);
    c = { op: 25, offer: o.id, h: hex(H), d, key: k.pubHex, lock: K.txidOf(built.hex, TIMED(net)), vout: built.vout, t };
    let acc;
    try { acc = await entryCost(el, B, c, kot); } catch (err) { throw new Error(`The acceptance on ${bookName(B)} needs a small fee. ${err.message} Nothing was locked.`); }
    const have = same || B === ARC ? confirmedOn(B) : null, need = (same ? value + built.fee : 0) + acc;
    if (have !== null && have < need) throw new Error(`Not enough ${KU}: ${same ? 'the lock and the acceptance need' : 'the acceptance needs'} ${coins(need)}${same ? ' together' : ''}, you have ${coins(have)}. Nothing was locked.`);
    X.msg(el, '', 'muted');
    const time = d === o.dmin ? 'Shortest time' : 'Time';
    const lines = [...legs(o.get, o.give), ['With', o.maker || 'unnamed'],
      ...(same ? [['Fee', `${coins(built.fee + acc)} ${KU} for the lock and the acceptance`]] : [['Fee', `${coins(built.fee)} ${chainOf(net).unit}`], [`Fee on ${bookName(B)}`, `${coins(acc)} ${KU}`]]),
      ['If it fails', `your ${sum(o.get)} are back by about ${backAt(net, t, hy)}`], [time, hours(d)], ...realRow(net, o.give.chain)];
    ok = await K.askFee(fee, async (f) => {
      const r = await X.confirmCard(el, `Swap ${sum(o.get)} for ${sum(o.give)}?`, lines, 'Swap', { chain: K.isReal(net) ? net : B, warn: warnings(net, o.give.chain, fee), fee: f, pick: { key: time, open: (row, done) => pickHours(row, h, o, done) },
        details: [['Swap address', built.r.lock.address], ['Refund from block', String(t)], ['Chains', `${chainOf(net).name}, ${chainOf(o.give.chain).name}`]], ...(same ? {} : { second: { key: `Fee on ${bookName(B)}`, rate: kot.rate, level: kot.level } }) });
      if (r?.pick) d = r.pick;
      return r;
    }, kot);
    if (!ok) return false;
  }
  // 3. sperren, Rueckzahlung vorab unterschreiben, Annahme ins Orderbuch: ein Vorgang ohne weitere Frage
  const end = K.begin('Taking a swap offer …');
  let out = false;
  try {
    X.msg(el, 'Sending your lock …', 'wait');
    await sendLock(el, built, net, value, o.give);
    out = true;
    await load();
    const s = (ov.mine || []).find((x) => x.id === o.id);
    if (!s?.locks.b) throw new Error('This arcade does not show your lock yet.');
    X.msg(el, 'Signing your refund …', 'wait');
    await presign(s, 'refund_b', k);
    X.msg(el, 'Writing the acceptance …', 'wait');
    await write(el, B, 'take', { offer: o.id }, c, { ask: false, fee: kot, text: 'Take a swap offer' });
    onWay.set(o.id, now(takenText(B)));
    X.toast('Locked and taken. You get a notification when it is your turn.');
  } catch (err) {
    if (!out) throw err;
    told.set(o.id, [`${err.message} Press “Finish taking the offer”.`, 'err']);
    X.toast('Your coins are locked, but the offer is not taken yet. See “My swaps”.', 'err');
  } finally { end(); }
  return true;
}

// ------------------------------------------------------------------ Selbst anbieten: drei Felder (Paket 7)
const drafts = new Map();   // Kette, die man gibt -> {n, m, y, open, time, fee}: halb Ausgefuelltes bleibt in diesem Tab liegen
/** Was man gibt: die Coin, die im Wallet offen ist; tauscht sie nicht (das Fenster ging aus einem laufenden Swap auf), die erste, von der man etwas hat */
function giveNow() {
  if (trades(here)) return here;
  const l = (ov.chains || []).filter((c) => c.trade).map((c) => c.chain);
  return l.find((c) => funds(c)?.sats > 0) || l[0] || '';
}
/** Was man auf `net` anbieten kann: eine Sperre kommt von einer Adresse, der mit dem meisten (payFrom)
 *  -> {sats, type, more: anderswo liegt auch etwas} oder null */
function funds(net) {
  const w = (X.wallets()?.wallets || []).find((x) => x.chain === net);
  const [a, ...rest] = (w?.addresses || []).filter((x) => x.confirmed != null && x.type !== 'pq' && x.type !== 'mweb').sort((x, y) => y.confirmed - x.confirmed);
  return a ? { sats: Number(a.confirmed), type: a.type, more: rest.some((x) => Number(x.confirmed) > 0) } : null;
}
/** Das Formular wird je Coin einmal gebaut und bleibt; nur was darueber und darunter steht, zieht mit */
function drawNew(el) {
  const b = X.book(), give = giveNow(), U = (c) => chainOf(c).unit, to = (ov.chains || []).filter((c) => c.trade && c.chain !== give && alike(c.chain, give));
  if (!give || !to.length) { el._key = ''; put(el, '<p class="muted">Nothing can be swapped on this arcade right now.</p>'); return; }
  const key = JSON.stringify([b, give, to.map((c) => c.chain), ov.limits]);
  if (el._key !== key || !el.querySelector('.swapform')) {
    el._key = key; el._html = null;
    if (!drafts.has(give)) drafts.set(give, { n: '', m: '', y: '', open: '24', time: '6', fee: '' });
    const d = drafts.get(give);
    if (!to.some((c) => c.chain === d.y)) d.y = to[0].chain;
    el.innerHTML = `<div data-needs></div><div data-have></div><div class="swapform">
      <label for="nwn">You give (${X.esc(U(give))})</label><div class="inrow"><input id="nwn" inputmode="decimal" autocomplete="off" enterkeyhint="next" placeholder="e.g. 0.5"><button type="button" class="alt sm" id="nwall">All</button></div>
      <p class="muted small" id="nwof"></p>
      <label for="nwm">You get</label><div class="inrow"><input id="nwm" inputmode="decimal" autocomplete="off" enterkeyhint="next" placeholder="e.g. 0.5">${to.length > 1 ? `<select id="nwy" aria-label="The coin you get">${to.map((c) => `<option value="${X.esc(c.chain)}"${c.chain === d.y ? ' selected' : ''}>${X.esc(c.unit)}</option>`).join('')}</select>` : `<span class="unitbox">${X.esc(to[0].unit)}</span>`}</div>
      <p class="muted small" id="nweach"></p>
      <p class="small"><span id="nwtimes"></span> · <button type="button" class="link" id="nwch" aria-expanded="false" aria-controls="nwtime">change</button></p>
      <div class="hidden" id="nwtime"><div class="row2"><div><label for="nwv">Open for (hours, at most 168)</label><input id="nwv" inputmode="numeric" autocomplete="off" enterkeyhint="next"></div>
        <div><label for="nwd">Time to swap (hours, ${ov.limits.dmin}–${ov.limits.dmax})</label><input id="nwd" inputmode="numeric" autocomplete="off" enterkeyhint="next"></div></div>
        <p class="muted small" id="nwlong"></p></div>
      <p class="muted small">It goes into the order book on ${b === ARC ? 'ARCADE' : 'Kotia'}. Others see it while this page is open and for ${hours(reach())} after that.</p>
      <div data-fee></div>
      <div class="row"><button type="button" id="nwgo">Post offer</button></div></div>`;
    const q = (s) => el.querySelector(s), n = q('#nwn'), m = q('#nwm'), y = q('#nwy'), body = mask.querySelector('#swapbody');
    let timer = 0;
    /** Was der Eintrag kostet: er wird dafuer wirklich gebaut */
    const soon = () => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const at = JSON.stringify(d);
        try {
          const v = wanted(give, d);
          if (!el.isConnected || X.busy()) return;
          const cost = await entryCost(el, b, v.cmd, { rate: fee.rate(), own: true });
          if (at === JSON.stringify(d)) fee.quote(`${coins(cost)} ${U(b)}`);
        } catch { fee.quote(''); }
      }, 700);
    };
    const fee = K.feeLine(q('[data-fee]'), { id: 'nwfee', chain: b, value: d.fee, changed: (v) => { d.fee = v; soon(); } });
    const paint = () => {
      let each = '', a = 0n;
      try { a = K.sats(n.value); const b = K.sats(m.value); if (a > 0n && b > 0n) each = `${PT.each(b, a, 8, U(d.y))} for each ${U(give)}`; } catch { /* noch keine Zahl */ }
      const f = funds(give), of = q('#nwof'), over = f && a > BigInt(f.sats), text = !f ? '' : `${over ? 'More than you have there:' : 'of'} ${coins(f.sats)} ${U(give)}${f.more ? ` on your ${X.typeName(f.type, give)} address (an offer uses one address)` : ''}`;
      if (of.textContent !== text) of.textContent = text;
      of.classList.toggle('bad', !!over); of.classList.toggle('muted', !over);
      q('#nweach').textContent = each;
      q('#nwtimes').textContent = `Open for ${hours(d.open || '?')}, at least ${hours(d.time || '?')} to swap`;
      q('#nwlong').textContent = d.time > 0 ? `If something goes wrong, your coins come back after about ${dur(tA(Number(d.time)) * 1.25)}.` : '';
    };
    for (const [i, k] of [[n, 'n'], [m, 'm'], [q('#nwv'), 'open'], [q('#nwd'), 'time']]) {
      i.value = d[k];
      if (k === 'n' || k === 'm') K.numLine(i, '', { quiet: true });
      i.addEventListener('input', () => { d[k] = i.value.trim(); paint(); soon(); });
      // die Eingabetaste geht weiter: ins naechste leere Feld, sonst zur Karte; gesendet wird erst dort (F15)
      i.onkeydown = (ev) => { if (ev.key !== 'Enter' || ev.isComposing) return; ev.preventDefault(); if (k === 'n' && !m.value.trim()) m.focus(); else if (!q('#nwgo').disabled) q('#nwgo').click(); };
    }
    if (y) y.onchange = () => { d.y = y.value; if (m.value) K.put(m, m.value); paint(); soon(); };
    // "All": ein wenig bleibt fuer die Gebuehren der Sperre und des Abholens, sonst liesse sich spaeter nicht sperren
    q('#nwall').onclick = () => { const f = funds(give), r = Math.max(K.lastLevel(give)?.start || 1, chainOf(give).rate || 0), v = f ? f.sats - chainOf(give).fee - Math.ceil(400 * r) : 0; if (v > 0) { K.put(n, (v / 1e8).toFixed(8).replace(/\.?0+$/, '')); n.dispatchEvent(new Event('input')); } };
    q('#nwch').onclick = () => { const on = q('#nwtime').classList.contains('hidden'); q('#nwtime').classList.toggle('hidden', !on); q('#nwch').textContent = on ? 'close' : 'change'; q('#nwch').setAttribute('aria-expanded', String(on)); };
    el._paint = paint;
    const btn = q('#nwgo');
    btn.onclick = async () => {
      if (needs().some((x) => !x.ok)) { X.msg(body, MISSING); mask.scrollTop = 0; return; }
      X.setBusy(true); btn.disabled = true;
      try { await postOffer(body, give, d, fee); } catch (err) { X.msg(body, err.message); X.toast(err.message, 'err'); } finally { X.setBusy(false); btn.disabled = false; fresh(); }
    };
    if (d.n && d.m) soon();
  }
  el._paint();
  if (ov.open_offer) posted = null;
  const o = (ov.offers || []).find((x) => x.mine), have = waits(posted) || (ov.open_offer ? `You already have an open offer${o ? `: ${sum(o.give)} for ${sum(o.get)}` : ''}, in the order book on ${bookName(ov.open_offer)}. One at a time for now.` : '');
  drawNeeds(el.querySelector('[data-needs]'), !!have);
  const hv = el.querySelector('[data-have]');
  if (put(hv, have ? `<p class="muted">${X.esc(have)}</p>${o && !waits(onWay.get(o.id)) ? '<div class="row"><button type="button" class="alt sm">Withdraw it</button></div>' : ''}` : '') && hv.querySelector('button')) hv.querySelector('button').onclick = (e) => cancel(e.target, o.id);
  el.querySelector('.swapform').classList.toggle('hidden', !!have);
}
/** Der Entwurf als Angebot fuer das Orderbuch der offenen Ebene, geprueft -> {n, m, dmin, open, valid, exp, key, cmd}; sonst ein Fehler mit Satz */
function wanted(give, d) {
  const b = X.book(), at = ov.books?.[b] || {};
  const n = Number(K.sats(d.n, 'Please enter both amounts.')), m = Number(K.sats(d.m, 'Please enter both amounts.')), dmin = Number(d.time), open = Number(d.open);
  if (!n || !m) throw new Error('Both amounts must be above 0.');
  if (!(dmin >= ov.limits.dmin && dmin <= ov.limits.dmax && Number.isInteger(dmin))) throw new Error(`The time to swap must be a whole number of hours from ${ov.limits.dmin} to ${ov.limits.dmax}.`);
  if (!(open >= 1 && open <= 168 && Number.isInteger(open))) throw new Error('An offer can be open for 1 to 168 whole hours.');
  if (at.height == null) throw new Error(`The order book on ${bookName(b)} does not answer right now. Please try again in a minute.`);
  // so viele Bloecke, wie es im Takt der letzten 100 sind; laenger als blocks_max gilt kein Angebot
  const valid = Math.min(Math.ceil((open * 3600) / at.spacing), at.blocks_max || Infinity), exp = Number(at.height) + valid;
  const key = swapKey(makerLabel(b, give, n, d.y, m, dmin, exp));
  return { n, m, dmin, open, valid, exp, key, cmd: { op: 24, x: chainOf(give).id, n, y: chainOf(d.y).id, m, dmin, key: key.pubHex, exp } };
}

// Was die Karte ueber echte und Test-Coins sagt (give: was ICH gebe). Rot wird sie von selbst, wenn echtes Geld fliesst (kit.js card)
function realRow(give, get) {
  const real = [give, get].filter((n) => chainOf(n).real).map((n) => chainOf(n).unit);
  return real.length ? [['Real coins', real.join(' and ')]] : [];
}
const warnings = (give, get, fee = null) => [
  chainOf(give).real && !chainOf(get).real ? `You give REAL coins (${chainOf(give).unit}) and get test coins without value (${chainOf(get).unit}).` : '', fee ? slow(fee) : ''].filter(Boolean).join(' ');

async function postOffer(body, give, d, line) {
  if (!await X.unlock(body)) return;
  if (X.other()) await X.loadWallets();
  const b = X.book(), v = wanted(give, d), fee = { rate: line.rate(), level: line.level(), own: !!line.own() }, gu = chainOf(give).unit, yu = chainOf(d.y).unit;
  X.msg(body, 'Building the offer …', 'wait');
  const ask = { book: b, give: { chain: give, amount: K.read(d.n) }, get: { chain: d.y, amount: K.read(d.m) }, dmin: v.dmin, exp: v.exp, pub: v.key.pubHex, ...proof(b, give, v.n + chainOf(give).fee, v.key.pubHex, v.exp) };
  const ok = await write(body, b, 'offer', ask, v.cmd, { what: 'Post this swap offer?', lines: [['You give', `${coins(v.n)} ${gu}`], ['You get', `${coins(v.m)} ${yu}`], ['Price', `${PT.each(v.m, v.n, 8, yu)} for each ${gu}`],
    ['Open until', `about ${K.clock(secs() + v.valid * ov.books[b].spacing)}`], ['Time to swap', `at least ${hours(v.dmin)}`], ['Order book', bookName(b)], ...realRow(give, d.y)],
  warn: warnings(give, d.y), text: `Swap offer: ${coins(v.n)} ${gu} for ${coins(v.m)} ${yu}`, fee });
  if (!ok) { X.msg(body, '', 'muted'); return; }
  posted = now(`Your offer (${coins(v.n)} ${gu} for ${coins(v.m)} ${yu}) is on its way. It shows up ${nextBlock(b)}. Keep notifications on.`);
  X.toast(`Offer posted. It shows up ${nextBlock(b)}.`);
  drafts.delete(give);
  mask.querySelector('[data-tab="new"]')._key = '';   // beim naechsten Mal leer
  maskTab = 'offers';
  drawMask();   // gleich, nicht erst mit der naechsten Antwort der Box
  showTab();
}

// ------------------------------------------------------------------ Was beendet ist
const past = (s) => !shown(s) && !(s.state === 'open' && s.exp_secs > 0);
/** Was aus einem beendeten Swap wurde -> [Satz, was mit dem eigenen Geld ist] */
function fate(s) {
  const [own, other] = s.role === 'maker' ? [s.locks.a, s.locks.b] : [s.locks.b, s.locks.a], safe = 'nothing left your wallet';
  if (own?.state === 'spent' && other?.state === 'refunded') return ['Only half done', `your ${sum(s.give)} were collected, theirs went back to them`];
  if (own?.state === 'refunded') return ['Did not go through', `your ${sum(s.give)} came back`];
  if (s.state === 'cancelled') return ['Withdrawn', safe];
  if (s.state === 'open') return ['Not taken', safe];
  if (s.done && !s.refunded) return ['Swap finished', ''];
  return ['Did not go through', own ? '' : safe];
}
function drawPast(el) {
  const when = (s) => s.ended || s.began || s.at || 0, l = ov.mine.filter(past).sort((a, b) => when(b) - when(a)), few = l.slice(0, 50);
  put(el, l.length ? `<div class="past">${few.map((s) => { const [what, more] = fate(s); return `<div class="pastrow" data-swap="${X.esc(s.id)}"><b>${what}</b><small class="muted">${X.esc([`${sum(s.give)} for ${sum(s.get)}`, bookName(s.book), when(s) ? K.clock(when(s)) : '', more].filter(Boolean).join(' · '))}</small></div>`; }).join('')}</div>${l.length > few.length ? `<p class="muted small">The last ${few.length} of ${l.length}.</p>` : ''}`
    : '<p class="muted">Nothing here yet. Your finished swaps show up here, and offers that ended.</p>');
}
