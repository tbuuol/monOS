// Atomic Swaps – HTLC zwischen tLTC, tBTC, Kotia (eigene Knoten) und Pepecoin (geliehen) (Plan v3,
// /state/log/swap-plan-2026-12-08.md). Seit S4 (G3) stehen Angebot, Annahme und Rueckzug als MoonBrix-Befehle 24-26 auf
// Kotia (OP_RETURN); die Box nennt nur die Felder, die Seite kodiert und sendet (app.js mbSend). Die Box haelt nie Schluessel oder Muenzen: sie baut Transaktionen, der Browser
// rechnet Skript, Adresse, Betraege, Ausgaben und Zeitsperren SELBST nach und signiert erst dann.
//
// Schluessel je Swap aus den 12 Woertern (nichts im Browser-Speicher, Neuladen = gesperrt):
//   m/24946'/1'/idx'  mit idx = die ersten 31 Bit von sha256(label)
//   Maker: label "maker:<x>:<n>:<y>:<m>:<dmin>:<exp>" (alles steht im Angebot auf der Kette -> wiederherstellbar)
//   Taker: label "taker:<offer txid>";  Secret S = HMAC-SHA256(Taker-Schluessel, offer txid), H = sha256(S)
// Der Taker sperrt zuerst und haelt deshalb das Secret. Texte der Seite auf Englisch (Nutzer 2026-12-08).
// Seit 2026-12-26 (Website-Plan, Paket 2): vor dem Sperren wird alles geprueft, auch das KOT fuer die Annahme; eine Karte nennt beide
// Gebuehren (vorbelegt mit dem Vorschlag fuer den naechsten Block, aenderbar). Der letzte Stand bleibt stehen, bis der neue da ist.
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=17';
import * as K from './kit.js?v=4';
import * as PT from './parts.js?v=1';

let X = null;          // Hilfen aus app.js (setup)
let ov = null;         // letzte Antwort von /api/swaps
let maskTab = 'how';
const ACC = 'kot';
const SEQ = 0xfffffffe;

export function setup(ctx) { X = ctx; }
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() {
  mask?.remove();
  document.removeEventListener('keydown', escClose);
  ov = null; seedCache = null; pushChecked = false; maskTab = 'how'; mask = null; secEl = null; posted = null;
  told.clear(); onWay.clear();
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
const segwit = (net) => net === 'ltctest' || net === 'btctest';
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
const makerLabel = (x, n, y, m, dmin, exp) => `maker:${x}:${n}:${y}:${m}:${dmin}:${exp}`;
const makerKey = (s) => swapKey(makerLabel(s.x, s.n, s.y, s.m, s.dmin, s.exp));
const takerKey = (id) => swapKey(`taker:${id}`);
const secretOf = (k, id) => hmac(k.priv, unhex(id));

// ------------------------------------------------------------------ Betraege, Zeiten
const coins = (sats) => (Number(sats || 0) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 });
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
// Spielraum, auf Kotia (der Takt aendert sich mit jedem Block um ein, zwei Sekunden) 5 % dazu, weit unter den 25 % Aufschlag
const notAgreed = (net, t, h, secs) => Math.abs(t - h - blocksFor(net, secs)) > 3 + (net === ACC ? blocksFor(net, secs) / 20 : 0);
function heightOf(net) {
  const h = chainOf(net).height;
  if (h == null) throw new Error(`The box does not know the height of ${chainOf(net).name} yet – try again in a minute.`);
  return h;
}

// ------------------------------------------------------------------ eigene Adressen
// Immer Account 1 (Nutzer 2026-12-27): ein Angebot gehoert zum Namen, und die Box prueft die Coins bei dessen Besitzer
// Auszahlungen: Native SegWit auf tLTC/tBTC, sonst Legacy (auf Kotia die Konto-Adresse)
function payTo(net) {
  const c = params(net);
  const type = segwit(net) && c.segwit && c.hrp ? 'native' : 'legacy';
  const key = W.keyFor(X.acct(), c, type);
  const address = W.addressOf(c, type, key);
  const script = type === 'native' ? cat(Uint8Array.of(0x00, 0x14), key.h160) : cat(Uint8Array.of(0x76, 0xa9, 0x14), key.h160, Uint8Array.of(0x88, 0xac));
  return { address, script: hex(script) };
}
// Woher eine Sperre bezahlt wird: die eigene Adresse auf der Kette mit dem meisten bestaetigten Guthaben
function payFrom(net, need) {
  const w = (X.wallets()?.wallets || []).find((x) => x.chain === net);
  const c = params(net);
  const list = (w?.addresses || []).filter((a) => W.typesOf(c).includes(a.type) && a.confirmed != null).sort((a, b) => b.confirmed - a.confirmed);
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
  const fee = chainOf(net).fee;
  if (tx.inputs.length !== 1 || i.txid !== lock.txid || Number(i.vout) !== Number(lock.vout) || Number(i.amount) !== Number(lock.value)) throw new Error('The transaction does not spend the swap lock – nothing signed.');
  if (i.script !== hex(script) || lock.script !== hex(script)) throw new Error('The lock script is not the one your browser computed – nothing signed.');
  if (Number(i.sequence) !== SEQ) throw new Error('Unexpected sequence – nothing signed.');
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== pay.script) throw new Error('The transaction does not pay to your own address – nothing signed.');
  if (tx.outputs[0].value !== Number(lock.value) - fee) throw new Error('The fee is not the announced one – nothing signed.');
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
  const from = net === ACC ? null : payFrom(net, value);
  const sign = (r) => { if (from) return W.signMeasured(r.tx, from.key, r.kind); const h = C.signTx(r.tx, X.acct()); return { hex: h, vsize: h.length / 2 }; };
  let fee = 0, r, signed;
  for (let k = 0; k < 5; k++) {
    r = await X.api('/api/swaps/lock', { ...body, ...(from ? { from: from.address } : {}), fee });
    signed = sign(r);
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

// Die Felder der Box (r.cmd) als MoonBrix-Befehl; gesendet wie jeder MoonBrix-Befehl (Pruefung + Bestaetigung in mbSend)
function mbCmd(c) {
  if (c.op === 24) return { cmd: 'swapOffer', x: c.x, n: c.n, y: c.y, m: c.m, dmin: c.dmin, key: unhex(c.key), exp: c.exp };
  if (c.op === 25) return { cmd: 'swapTake', offer: c.offer, h: unhex(c.h), d: c.d, key: unhex(c.key), lock: c.lock, vout: c.vout, t: c.t };
  if (c.op === 26) return { cmd: 'swapCancel', offer: c.offer };
  throw new Error('unexpected swap command');
}
const sendMb = (box, r, what, lines = [], warn = '', text = '') => X.mbSend(box, mbCmd(r.cmd), { what, lines, warn, log: text ? { text } : null });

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
  const reg = await navigator.serviceWorker.register('/sw.js?v=1', { scope: '/' });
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
/** Fuer den Bereich Account: {on: hier an} | {can: laesst sich einschalten, why} | {why: warum nicht} | {off: hier gibt es keine Swaps} */
export async function pushState() {
  if (!ov) await load();
  await renewing;
  if (!ov.enabled) return { off: true };
  if (!pushable()) return { why: APPLE() ? 'On an iPhone or iPad this needs the page as an app: Share → Add to Home Screen. Open it from there, sign in, then turn them on here.' : 'This browser cannot receive notifications.' };
  if (Notification.permission === 'denied') return { why: 'Your browser blocks notifications from this page. Allow them in the browser’s settings for this site, then come back.' };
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
  ov = { ...r, mine: r.mine || [] };
  renewing = renewPush();
  return ov;
}

// ------------------------------------------------------------------ Laufende Swaps: im Wallet und oben im Tausch-Fenster
const STEP = {
  1: 'Offer open',
  2: 'Taker locked – waiting for the maker to lock',
  3: 'Both locked – the taker collects',
  4: 'Secret revealed – the maker collects',
  5: 'Finished',
};
const NEXT = {
  lock: ['Lock my side now', 'lock'],
  redeem: ['Collect my coins', 'redeem'],
  presign: ['Sign the safety transactions', 'presign'],
  take: ['Finish taking the offer', 'finish'],
  wait_b: ['Waiting for confirmations of the taker’s lock …'],
  wait_a: ['Waiting for confirmations of the maker’s lock …'],
  too_late: ['Too late for this step – the coins go back to their owners after the time lock.'],
  unsure: ['It is not sure yet whether your lock went out. This arcade keeps looking; please do not lock again.'],
};
/** Der naechste Schritt. Gesperrt, aber noch nicht angenommen: genau ein Knopf, auch wenn die Rueckzahlung noch zu unterschreiben ist (E13) */
const nextOf = (s) => (s.role === 'taker' && s.state === 'open' && s.exp_secs > 0 && s.next === 'presign' ? 'take' : s.next);
const shown = (s) => s.active || ['lock', 'redeem', 'presign', 'take'].includes(s.next);
const told = new Map();    // Swap -> [Satz, Art]: was aus dem letzten Schritt wurde
const onWay = new Map();   // Angebot -> {text, at}: ein Kotia-Befehl dazu ist gesendet und wartet auf seinen Block
let posted = null;         // {text, at}: ein neues Angebot ist gesendet
const waits = (w) => (w && Date.now() - w.at < 30 * 60e3 ? w.text : '');
const now = (text) => ({ text, at: Date.now() });
const legs = (give, get) => [['You give', `${give.amount} ${give.unit} (${give.name})`], ['You get', `${get.amount} ${get.unit} (${get.name})`]];

let secEl = null, mask = null, failed = false;   // failed: die letzte Nachfrage ging nicht durch, der Takt fragt noch einmal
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

/** Im Wallet: der Knopf und, solange etwas laeuft, die Swaps mit ihrem naechsten Schritt */
export function accountSection(el) {
  if (!el) return;
  secEl = el;
  if (ov) drawSection();
  return fresh();
}
function drawSection(err = null) {
  if (!ov) return;
  if (!ov.enabled) { put(secEl, ''); return; }
  if (put(secEl, `<div class="swapsec"><button type="button" class="alt" id="swapopen">Atomic swap</button>${X.other() ? `<p class="muted small">${FIRST}</p>` : ''}${ov.mine.filter(shown).map(card).join('')}</div>`)) {
    secEl.querySelector('#swapopen').onclick = () => openMask();
    wire(secEl);
  }
  stale(secEl, ov.mine.some(shown) ? err : null);   // ohne laufenden Swap steht hier nichts, was alt sein koennte
}
const wire = (el) => el.querySelectorAll('[data-act]').forEach((b) => { b.onclick = () => act(b, b.dataset.id, b.dataset.act); });

function lockRow(label, l) {
  if (!l) return '';
  const sealed = (l.state === 'locked' || l.state === 'pending') && !l.unsure;
  const st = l.unsure ? 'not sure yet' : { pending: 'sent, waiting for the first block', locked: 'sealed', spent: 'collected', refunded: 'refunded' }[l.state] || l.state;
  return `<div class="kv small"><b>${X.esc(label)}</b><span>${X.esc(l.name)}</span>
    <b>Swap address</b><span class="mono brk">${X.esc(l.address)}</span>
    <b>Sealed</b><span>${l.unsure ? '' : sealed ? 'yes · ' : 'no · '}${X.esc(st)}</span>
    <b>Amount</b><span>${X.esc(l.amount)} ${X.esc(l.unit)}</span>
    <b>Confirmations</b><span>${l.confs ?? 0} of ${l.need_confs}</span>
    ${sealed ? `<b>Time left</b><span>${dur(l.secs_left)} (block ${l.t})</span>` : ''}</div>`;
}
function card(s) {
  const mine = s.role === 'maker' ? 'a' : 'b', theirs = mine === 'a' ? 'b' : 'a', id = X.esc(s.id), t = told.get(s.id);
  const next = nextOf(s), nx = NEXT[next], way = next === 'take' && waits(onWay.get(s.id));
  // gesperrt, aber das Angebot wurde zurueckgezogen oder lief ab, bevor die Annahme im Block stand
  const lost = s.role === 'taker' && s.d == null && s.active && !s.next;
  const line = way || (nx ? !nx[1] && nx[0] : lost && 'The offer ended before it was taken. Your coins come back by themselves after the time lock.');
  return `<div class="swapcard" data-swap="${id}">
    <p class="small"><b>Swap with ${X.esc(s.with)}</b> · you give ${X.esc(s.give.amount)} ${X.esc(s.give.unit)}, you get ${X.esc(s.get.amount)} ${X.esc(s.get.unit)}</p>
    <p class="muted small">Step ${s.step} of 5: ${X.esc(STEP[s.step] || '')}</p>
    ${lockRow('Your lock', s.locks[mine])}${lockRow('Their lock', s.locks[theirs])}
    ${line ? `<p class="muted small">${X.esc(line)}</p>` : nx ? `<div class="row"><button type="button" data-id="${id}" data-act="${nx[1]}">${X.esc(nx[0])}</button></div>` : ''}
    ${t ? `<p class="msg ${t[1]}">${X.esc(t[0])}</p>` : ''}</div>`;
}

/** Ein Schritt eines laufenden Swaps. Jeder liefert den Satz, der danach in der Karte steht, oder null (abgebrochen) */
async function act(btn, id, what) {
  const box = btn.closest('.swapcard'), s = (ov?.mine || []).find((x) => x.id === id);
  if (!s || btn.disabled) return;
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
    ok = await K.askFee(fee, (f) => X.confirmCard(box, `Lock ${coins(s.n)} ${chainOf(net).unit} for ${s.with}?`, [...legs(s.give, s.get),
      ['Swap address', built.r.lock.address], ['Refund from block', `${built.r.lock.t} (about ${dur(tA(d) * 1.25)})`],
      ['Fee', `${coins(built.fee)} ${chainOf(net).unit}`], ...realRow(net, s.y)], 'Lock', { chain: net, warn: warnings(net, s.y, fee), fee: f }));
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
  return 'Locked. The taker collects with the secret, then the box completes your side by itself.';
}

async function redeem(box, s) {
  const k = takerKey(s.id);
  if (hex(k.pub) !== s.pub_taker) throw new Error('This swap key does not come from your words.');
  X.msg(box, 'Collecting with your secret …', 'wait');
  const end = K.begin('Collecting the coins of a swap …');
  try {
    const r = await presign(s, 'redeem_b', k);
    return `Collected (${String(r.txid).slice(0, 12)}…). The secret is public now, so the maker’s side completes by itself.`;
  } catch (err) {
    throw err.unsure ? new Error('The connection broke while collecting. If the button is still there in a minute, press it again: it is the same payment and cannot go out twice.') : err;
  } finally { end(); }
}

const TAKEN = 'The acceptance is sent. It counts with the next Kotia block, then the maker gets a notification.';
/** Gesperrt ist schon, die Annahme auf Kotia fehlt noch: der Vorgang brach dazwischen ab */
async function finish(box, s) {
  const k = takerKey(s.id);
  if (!s.presigned.refund_b) { X.msg(box, 'Signing your refund …', 'wait'); await presign(s, 'refund_b', k); }
  const r = await X.api('/api/swaps/take', { offer: s.id });
  if (r.cmd.op !== 25 || r.cmd.key !== k.pubHex || r.cmd.h !== hex(C.sha256(secretOf(k, s.id)))) throw new Error('The acceptance does not carry your key – nothing signed.');
  if (!await sendMb(box, r, 'Finish taking the offer?', legs(s.give, s.get), '', 'Take a swap offer')) return null;
  onWay.set(s.id, now(TAKEN));
  return TAKEN;
}

// ------------------------------------------------------------------ Tausch-Fenster (ueber der ganzen Seite)
const TABS = [['how', 'How it works'], ['offers', 'Offers'], ['new', 'New offer']];
export function openMask(tab) {
  if (tab) maskTab = tab;
  if (!mask) {
    mask = document.createElement('div');
    mask.id = 'swapmask';
    mask.setAttribute('role', 'dialog'); mask.setAttribute('aria-modal', 'true'); mask.setAttribute('aria-label', 'Atomic swap');
    mask.innerHTML = `<div class="swapwin"><div class="swaphead"><h2>Atomic swap</h2>
        <button type="button" class="x" id="swapx" aria-label="Close">✕</button></div>
      <div class="swapbody" id="swapmine"></div>
      <div class="tabs" id="swaptabs">${TABS.map(([k, t]) => `<button type="button" data-t="${k}">${t}</button>`).join('')}</div>
      <div class="swapbody box" id="swapbody">${TABS.map(([k]) => `<div data-tab="${k}"><p class="muted">Loading …</p></div>`).join('')}</div></div>`;
    mask.querySelector('#swapx').onclick = closeMask;
    mask.querySelectorAll('#swaptabs button').forEach((b) => { b.onclick = () => { maskTab = b.dataset.t; showTab(); fresh(); }; });
  }
  if (!mask.isConnected) { document.body.append(mask); document.addEventListener('keydown', escClose); }
  showTab();
  drawMask();
  fresh();
}
/** Jeder Reiter bleibt gezeichnet und wird nur aus- und eingeblendet: was im Formular steht, bleibt (C16) */
function showTab() {
  mask.querySelectorAll('#swaptabs button').forEach((b) => b.classList.toggle('on', b.dataset.t === maskTab));
  mask.querySelectorAll('[data-tab]').forEach((x) => x.classList.toggle('hidden', x.dataset.tab !== maskTab));
  mask.querySelector('#swapbody > .msg')?.remove();
}
function escClose(e) { if (e.key === 'Escape' && !mask?.querySelector('.ask')) closeMask(); }
function closeMask() {
  mask?.remove();
  document.removeEventListener('keydown', escClose);
  if (secEl?.isConnected) fresh();
}
function drawMask(err = null) {
  const tab = (k) => mask.querySelector(`[data-tab="${k}"]`), mine = mask.querySelector('#swapmine');
  const all = (html) => { for (const [k] of TABS) put(tab(k), html); };
  if (!ov) { if (err) all(`<p class="msg err">${X.esc(err.message)}</p>`); return; }
  if (!ov.enabled) { put(mine, ''); all('<p class="muted">Atomic swaps are switched off on this arcade.</p>'); return; }
  const live = ov.mine.filter(shown);
  if (put(mine, live.length ? `<h3>My swaps</h3>${live.map(card).join('')}` : '')) wire(mine);
  stale(mine, err);
  put(tab('how'), howText());
  drawOffers(tab('offers'));
  drawNew(tab('new'));
}

function howText() {
  const lim = ov.limits || {};
  const ch = (ov.chains || []).map((c) => `${X.esc(c.name)} (${X.esc(c.unit)}, ${c.confs} confirmations${c.real ? ', <b>real coins</b>' : ''}${c.borrowed ? ', borrowed node' : ''})`).join(', ');
  const lent = (ov.chains || []).filter((c) => c.borrowed).map((c) => X.esc(c.name)).join(', ');
  return `<h3>What this is</h3>
  <p>An atomic swap trades coins of one chain for coins of another chain directly between two people – <b>without anyone in the middle holding the coins</b>. Either both sides get their coins, or both get their own back. Chains on this arcade: ${ch}. Coins of test networks are not real money; the others are – start with small amounts.</p>
  <h3>The idea: a lock with a secret and a clock</h3>
  <p>Each side puts its coins on a <b>swap address</b> (an HTLC – hash time locked contract). The coins there can leave in exactly two ways:</p>
  <ul><li><b>Collect:</b> the other side takes them, but only by showing a <b>secret S</b> whose fingerprint H = SHA-256(S) is written into the lock.</li>
  <li><b>Refund:</b> after a fixed block height (the time lock) the owner takes them back.</li></ul>
  <p>The taker of an offer creates the secret. Whoever collects first has to publish S on the chain – and with that S the other side can collect too. That is what makes it atomic.</p>
  <h3>Who does what</h3>
  <ol class="timeline">
    <li><b>Maker (A) posts an offer</b> on the Kotia chain (MoonBrix): “I give n of coin x for m of coin y”, a minimum time d<sub>min</sub> (${lim.dmin}–${lim.dmax} h) and how long the offer is valid (at most 7 days). One open offer per person for now. A needs a name and notifications switched on.</li>
    <li><b>Taker (B) accepts</b> – the box first sends A a silent check notification; only if A’s browser answers within 30 seconds (or A is online right now) can B go on. In one step B picks the time d ≥ d<sub>min</sub>, <b>locks m of coin y</b> on a swap address for A (time lock T<sub>B</sub> ≈ 2·d + 2 hours), signs the refund in advance, and writes the acceptance to the Kotia chain. B’s browser computes the secret S from B’s words; it never leaves the browser before B collects.</li>
    <li><b>A locks n of coin x</b> on a swap address for B (time lock T<sub>A</sub> ≈ d hours) after B’s lock has its confirmations – within 2 hours of the acceptance, otherwise the swap lapses and B gets a refund. A’s browser signs in advance: A’s refund, and A’s collection of B’s coins (still without S).</li>
    <li><b>B collects</b> A’s coins with S (at least one hour before T<sub>A</sub>). The box sees S.</li>
    <li><b>The box completes A’s side:</b> it inserts S into A’s pre-signed collection and sends it. If anything stops, the box sends the pre-signed refunds once the time locks run out.</li>
  </ol>
  <h3>Why the times are ordered this way</h3>
  <p>B locks first and holds the secret, so B’s lock must last longer: T<sub>B</sub> ends at least max(4 h, d/2) after T<sub>A</sub>. If B collects late, A still has hours left to collect. Every time lock gets 25 % extra blocks in case a chain is slow.</p>
  <h3>What the box can and cannot do</h3>
  <ul><li>It <b>never holds your keys or coins</b>. Each swap has its own key, derived from your 12 words (path m/24946'/1'/…); nothing is stored in this browser – reloading locks again.</li>
  <li>Your browser checks every transaction before signing: script, swap address, amount, outputs, fee and time lock. A signature only covers exactly those outputs – the box cannot redirect anything.</li>
  <li>The pre-signed transactions only let the box <i>send</i> what you already signed: your refund to your own address, your collection to your own address.</li></ul>
  ${lent ? `<h3>Borrowed chains</h3>
  <p>This arcade runs no node of its own for ${lent}: the blocks come from other arcades. The box does not take their word for it – it checks the work, the difficulty, the order and the age of every block itself and finds the locks in them. If nobody delivers fresh blocks, no new lock is possible on that chain, and collections and refunds have to wait until an arcade that shares it is reachable again.</p>` : ''}
  <h3>Reachable</h3>
  <p>Only offers of makers that are reachable show up: notifications are on and their arcade has seen them within the last ${Math.round((lim.reach_secs || 10800) / 3600)} hours. Notifications carry no amounts, addresses or names.</p>
  <h3>Costs</h3>
  <p>No fee for the arcade. You pay the normal network fees: the lock on your chain, the offer/acceptance on Kotia (KOT), and the fee of the collection or refund, which is taken from the coins you receive.</p>`;
}

const FIRST = 'Swaps run through Account 1: its coins are used, and what you get arrives there.';
function drawPush(el) {
  const who = X.other() ? `<p class="msg wait small">${FIRST}</p>` : '';
  if (!put(el, ov.push ? `${who}<p class="msg ok small">Notifications are on for this wallet.</p>`
    : `${who}<p class="msg muted small">Notifications are off. A swap needs them – you must be reachable.</p>
    <div class="row"><button type="button">Turn on notifications</button></div>`) || ov.push) return;
  const b = el.querySelector('button');
  b.onclick = async () => {
    b.disabled = true;
    try { await setPush(true); X.toast('Notifications are on.'); await fresh(); } catch (err) { X.msg(el, err.message); b.disabled = false; }
  };
}

function drawOffers(el) {
  if (!el.querySelector('[data-list]')) { el._html = null; el.innerHTML = '<div data-push></div><h3>Offers of reachable makers</h3><div data-list></div>'; }
  drawPush(el.querySelector('[data-push]'));
  const box = el.querySelector('[data-list]'), list = ov.offers || [];
  if (box.querySelector('.takecard:not(:empty)')) return;   // hier nimmt gerade jemand eines an
  if (ov.open_offer) posted = null;
  const btn = (o) => (waits(onWay.get(o.id)) ? `<span class="muted small">${X.esc(waits(onWay.get(o.id)))}</span>` : o.mine ? `<button type="button" class="alt sm" data-w="${X.esc(o.id)}">Withdraw</button>` : `<button type="button" class="sm" data-k="${X.esc(o.id)}">Take</button>`);
  // dieselbe Zeile wie an den Boersen von MoonBrix und Omnilayer (LW18): je Paar das guenstigste Stueck zuerst
  const l = list.map((o) => ({ o, pair: `${o.give.chain} ${o.get.chain}`, price: o.get.value, amount: o.give.value })), pairs = l.map((x) => x.pair);
  l.sort((x, y) => pairs.indexOf(x.pair) - pairs.indexOf(y.pair) || PT.cheapest(x, y));
  const row = ({ o, price, amount }) => `<div>${PT.offer({ key: null, what: `${K.fmt(o.give.amount)} ${o.give.unit}`, name: [o.maker || 'unnamed', o.online && 'online now', `min. ${o.dmin} h`].filter(Boolean).join(' · '), each: PT.each(price, amount, 8, o.get.unit), total: `${K.fmt(o.get.amount)} ${o.get.unit}`, time: `valid ${dur(o.exp_secs)}`, button: btn(o) })}<div class="takecard" id="tk-${X.esc(o.id)}"></div></div>`;
  if (!put(box, `${waits(posted) ? `<p class="msg ok">${X.esc(posted.text)}</p>` : ''}${l.length ? `<div class="plist">${l.map(row).join('')}</div>` : '<p class="muted">No offers right now. Post one under “New offer”.</p>'}`)) return;
  box.querySelectorAll('[data-k]').forEach((b) => { b.onclick = () => takeCard(box.querySelector(`#tk-${CSS.escape(b.dataset.k)}`), list.find((o) => o.id === b.dataset.k)); });
  box.querySelectorAll('[data-w]').forEach((b) => { b.onclick = () => cancel(b, b.dataset.w); });
}
async function cancel(btn, id) {
  const body = mask.querySelector('#swapbody');
  X.setBusy(true); btn.disabled = true;
  try {
    if (!await X.unlock(body)) return;
    X.msg(body, 'Building the withdrawal …', 'wait');
    const r = await X.api('/api/swaps/cancel', { offer: id });
    if (!await sendMb(body, r, 'Withdraw your swap offer?', [], '', 'Withdraw a swap offer')) return;
    onWay.set(id, now('Withdrawn. It is gone with the next Kotia block.'));
    X.toast('Offer withdrawn. It is gone with the next Kotia block.');
  } catch (err) { X.msg(body, err.message); X.toast(err.message, 'err'); } finally { X.setBusy(false); btn.disabled = false; fresh(); }
}

function takeCard(el, o) {
  const lim = ov.limits;
  const opts = [];
  for (let h = o.dmin; h <= lim.dmax; h++) opts.push(`<option value="${h}">${h} h</option>`);
  const gx = chainOf(o.give.chain), gy = chainOf(o.get.chain);
  const show = () => {
    const d = Number(el.querySelector('#tkd').value);
    el.querySelector('#tkinfo').innerHTML = `You lock <b>${X.esc(o.get.amount)} ${X.esc(o.get.unit)}</b> on ${X.esc(gy.name)} for about ${dur(tB(d) * 1.25)} at most.
      You receive <b>${X.esc(o.give.amount)} ${X.esc(o.give.unit)}</b> minus ${coins(gx.fee)} ${X.esc(gx.unit)} collection fee.
      The maker has 2 hours to lock their side, then about ${dur(tA(d) * 1.25)} for you to collect.
      You pay two network fees: for your lock on ${X.esc(gy.name)} and a small one in KOT for the acceptance on Kotia. Both are shown before you confirm.`;
  };
  el.innerHTML = `<label for="tkd">Time d (hours, at least the maker’s ${o.dmin})</label><select id="tkd">${opts.join('')}</select>
    <p class="small" id="tkinfo"></p><div class="row"><button type="button" id="tkgo">Accept and lock</button><button type="button" class="alt" id="tkno">Cancel</button></div>`;
  el.querySelector('#tkd').onchange = show; show();
  el.querySelector('#tkno').onclick = () => { el.innerHTML = ''; fresh(); };
  el.querySelector('#tkgo').onclick = async () => {
    const btn = el.querySelector('#tkgo');
    X.setBusy(true); btn.disabled = true;
    try {
      if (await take(el, o, Number(el.querySelector('#tkd').value))) { el.innerHTML = ''; mask.scrollTop = 0; }
    } catch (err) { X.msg(el, err.message); X.toast(err.message, 'err'); } finally { X.setBusy(false); btn.disabled = false; fresh(); }
  };
}

const confirmedOn = (net) => (X.wallets()?.wallets || []).find((x) => x.chain === net)?.addresses?.find((a) => a.type === 'legacy')?.confirmed ?? null;
/** Ein Angebot annehmen -> true, sobald die eigene Sperre draussen ist: dann geht es unter "My swaps" weiter, auch nach einem Abbruch */
async function take(el, o, d) {
  if (!ov.push) throw new Error('Turn on notifications first: a swap needs you to be reachable.');
  if (!await X.unlock(el)) return false;
  const net = o.get.chain, value = o.get.value, k = takerKey(o.id), H = C.sha256(secretOf(k, o.id));
  // 1. ist der Maker erreichbar? (stille Benachrichtigung, Antwort des Service Workers)
  X.msg(el, 'Asking the maker’s browser …', 'wait');
  const p = await X.api('/api/swaps/probe', { offer: o.id });
  let there = p.online;
  for (let i = 0; i < 15 && !there; i++) {
    await new Promise((r) => setTimeout(r, 2000));
    there = (await X.api(`/api/swaps/probe?id=${encodeURIComponent(p.id)}`)).acked;
  }
  if (!there) throw new Error('The maker did not answer within 30 seconds – they are not reachable right now. Nothing was locked.');
  // 2. alles pruefen, bevor etwas gesperrt wird (E13): Sperre und Annahme sind gebaut, eine Karte nennt beide Gebuehren
  const same = net === ACC, fee = await lockFee(net), kot = same ? fee : await K.feeFor(ACC, {}), KU = chainOf(ACC).unit;
  let built, c;
  for (let ok = 'again'; ok === 'again';) {
    X.msg(el, 'Building your lock …', 'wait');
    await load();   // frische Hoehen: Pepecoin hat jede Minute einen Block
    const hy = heightOf(net);
    const scriptFor = (t) => {
      if (notAgreed(net, t, hy, tB(d))) throw new Error('The time lock the box proposes is not the agreed one – nothing signed.');
      return htlcScript(H, unhex(o.pub), k.pub, t);   // A holt mit S ab, B bekommt nach T_B zurueck
    };
    built = await buildLock({ offer: o.id, side: 'b', d, pub: k.pubHex, h: hex(H) }, net, fee.rate, scriptFor, value);
    const t = Number(built.r.lock.t);
    c = { op: 25, offer: o.id, h: hex(H), d, key: k.pubHex, lock: K.txidOf(built.hex, TIMED(net)), vout: built.vout, t };
    let acc;
    try { acc = await X.mbSend(el, mbCmd(c), { dry: true, fee: kot }); } catch (err) { throw new Error(`The acceptance on Kotia needs a small fee. ${err.message} Nothing was locked.`); }
    const have = same ? confirmedOn(ACC) : null, need = value + built.fee + acc.fee;
    if (have !== null && have < need) throw new Error(`Not enough ${KU}: the lock and the acceptance need ${coins(need)} together, you have ${coins(have)}. Nothing was locked.`);
    X.msg(el, '', 'muted');
    const lines = [...legs(o.get, o.give), ['Swap address', built.r.lock.address], ['Refund from block', `${t} (about ${dur(tB(d) * 1.25)})`], ['Time d', `${d} h`],
      ...(same ? [['Fee', `${coins(built.fee + acc.fee)} ${KU} for the lock and the acceptance`]] : [['Fee', `${coins(built.fee)} ${chainOf(net).unit} for the lock`], ['Acceptance fee', `${coins(acc.fee)} ${KU}`]]),
      ...realRow(net, o.give.chain)];
    ok = await K.askFee(fee, (f) => X.confirmCard(el, `Lock ${coins(value)} ${chainOf(net).unit} and take the offer?`, lines, 'Lock and take',
      { chain: K.isReal(net) ? net : ACC, warn: warnings(net, o.give.chain, fee), fee: f, ...(same ? {} : { second: { key: 'Acceptance fee', rate: kot.rate, level: kot.level } }) }), kot);
    if (!ok) { X.msg(el, 'Cancelled. Nothing was locked.', 'muted'); return false; }
  }
  // 3. sperren, Rueckzahlung vorab unterschreiben, Annahme auf Kotia: ein Vorgang ohne weitere Frage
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
    const r = await X.api('/api/swaps/take', { offer: o.id });
    if (Object.keys(c).some((x) => String(r.cmd[x]).toLowerCase() !== String(c[x]).toLowerCase())) throw new Error('The box names another lock than the one you sent – nothing written.');
    await X.mbSend(el, mbCmd(c), { ask: false, fee: kot, log: { text: 'Take a swap offer' } });
    onWay.set(o.id, now(TAKEN));
    told.set(o.id, ['Locked and taken. The maker has up to 2 hours to lock – you get a notification. Your refund is signed in case they do not.', 'ok']);
    X.toast('Locked and taken. The maker has up to 2 hours to lock their side.');
  } catch (err) {
    if (!out) throw err;
    told.set(o.id, [`Your coins are locked, but the offer is not taken yet. ${err.message} Press “Finish taking the offer”.`, 'err']);
    X.toast('Your coins are locked, but the offer is not taken yet. See “My swaps”.', 'err');
  } finally { end(); }
  return true;
}

/** Das Formular wird einmal gebaut und bleibt; nur was darueber steht, zieht mit */
function drawNew(el) {
  const ch = ov.chains || [], key = JSON.stringify([ch.map((c) => [c.chain, c.name, c.unit, c.real]), ov.limits]);
  if (el._key !== key || !el.querySelector('.swapform')) {
    const was = [...el.querySelectorAll('input, select')].map((f) => [f.id, f.value]);
    const sel = (id, def) => `<select id="${id}">${ch.map((c) => `<option value="${X.esc(c.chain)}"${c.chain === def ? ' selected' : ''}>${X.esc(c.name)} (${X.esc(c.unit)}${c.real ? ', real coins' : ''})</option>`).join('')}</select>`;
    el._key = key; el._html = null;
    el.innerHTML = `<div data-push></div><p class="muted" data-have></p><div class="swapform">
      <label for="nwn">You give</label><div class="row2">${sel('nwx', ACC)}<div><input id="nwn" inputmode="decimal" autocomplete="off" placeholder="amount"></div></div>
      <label for="nwm">You get</label><div class="row2">${sel('nwy', 'ltctest')}<div><input id="nwm" inputmode="decimal" autocomplete="off" placeholder="amount"></div></div>
      <label for="nwd">Minimum time d<sub>min</sub> (hours, ${ov.limits.dmin}–${ov.limits.dmax})</label><input id="nwd" inputmode="numeric" value="6">
      <label for="nwv">Offer valid for (hours, at most 168)</label><input id="nwv" inputmode="numeric" value="24">
      <p class="muted small">The taker picks a time d ≥ d<sub>min</sub>: your coins are locked up to about d hours plus 25 %, the taker’s about 2·d + 2 hours. Writing the offer costs a small KOT fee on Kotia, so does withdrawing it.</p>
      <div class="row"><button type="button" id="nwgo">Post offer</button></div></div>`;
    K.remember(el);
    for (const [id, v] of was) { const f = el.querySelector(`#${id}`); if (f && (f.tagName !== 'SELECT' || [...f.options].some((o) => o.value === v))) f.value = v; }
    for (const [i, s] of [['#nwn', '#nwx'], ['#nwm', '#nwy']]) {
      const input = el.querySelector(i), pick = el.querySelector(s);
      K.numLine(input, () => chainOf(pick.value).unit);
      pick.onchange = () => { if (input.value) K.put(input, input.value); };
    }
    const btn = el.querySelector('#nwgo'), body = mask.querySelector('#swapbody');
    btn.onclick = async () => {
      X.setBusy(true); btn.disabled = true;
      try { await postOffer(body, el); } catch (err) { X.msg(body, err.message); X.toast(err.message, 'err'); } finally { X.setBusy(false); btn.disabled = false; fresh(); }
    };
  }
  drawPush(el.querySelector('[data-push]'));
  if (ov.open_offer) posted = null;
  const have = waits(posted) || (ov.open_offer ? 'You already have an open offer (one at a time for now). Withdraw it under “Offers” to post a new one.' : ''), line = el.querySelector('[data-have]');
  line.textContent = have; line.classList.toggle('hidden', !have);
  el.querySelector('.swapform').classList.toggle('hidden', !!have);
}

// Was die Karte ueber echte und Test-Coins sagt (give: was ICH gebe). Rot wird sie von selbst, wenn echtes Geld fliesst (kit.js card)
function realRow(give, get) {
  const real = [give, get].filter((n) => chainOf(n).real).map((n) => chainOf(n).unit);
  return real.length ? [['Real coins', real.join(' and ')]] : [];
}
const warnings = (give, get, fee = null) => [
  chainOf(give).real && !chainOf(get).real ? `You give REAL coins (${chainOf(give).unit}) and get test coins without value (${chainOf(get).unit}).` : '', fee ? slow(fee) : ''].filter(Boolean).join(' ');

async function postOffer(body, el) {
  const q = (s) => el.querySelector(s), x = q('#nwx').value, y = q('#nwy').value;
  if (x === y) throw new Error('Pick two different chains.');
  const n = Number(K.sats(q('#nwn'), 'Please enter both amounts.')), m = Number(K.sats(q('#nwm'), 'Please enter both amounts.'));
  const dmin = Number(q('#nwd').value), hours = Number(q('#nwv').value);
  if (!n || !m) throw new Error('Both amounts must be above 0.');
  if (!(dmin >= ov.limits.dmin && dmin <= ov.limits.dmax && Number.isInteger(dmin))) throw new Error(`The minimum time must be a whole number of hours from ${ov.limits.dmin} to ${ov.limits.dmax}.`);
  if (!(hours >= 1 && hours <= 168 && Number.isInteger(hours))) throw new Error('Validity: 1 to 168 whole hours.');
  if (!ov.push) throw new Error('Turn on notifications first: a swap needs you to be reachable.');
  if (!await X.unlock(body)) return;
  // so viele Kotia-Bloecke, wie es im Takt der letzten 100 sind; laenger als valid_blocks_max gilt kein Angebot (MoonBrix)
  const pace = chainOf(ACC).spacing;
  const valid = Math.min(Math.ceil((hours * 3600) / pace), ov.limits.valid_blocks_max || Infinity);
  const exp = Number(ov.kot_height) + valid;
  const k = swapKey(makerLabel(x, n, y, m, dmin, exp));
  X.msg(body, 'Building the offer …', 'wait');
  const r = await X.api('/api/swaps/offer', { give: { chain: x, amount: K.read(q('#nwn')) }, get: { chain: y, amount: K.read(q('#nwm')) }, dmin, valid_hours: hours, exp, pub: k.pubHex });
  X.msg(body, '', 'muted');
  const okc = await sendMb(body, r, 'Post this swap offer on Kotia?', [
    ['You give', `${coins(n)} ${chainOf(x).unit} (${chainOf(x).name})`], ['You get', `${coins(m)} ${chainOf(y).unit} (${chainOf(y).name})`],
    ['Minimum time', `${dmin} h`], ['Valid', `about ${dur(valid * pace)} (until Kotia block ${exp})`], ...realRow(x, y)], warnings(x, y), `Swap offer: ${coins(n)} ${chainOf(x).unit} for ${coins(m)} ${chainOf(y).unit}`);
  if (!okc) return;
  posted = now(`Your offer (${coins(n)} ${chainOf(x).unit} for ${coins(m)} ${chainOf(y).unit}) is on its way. It shows up with the next Kotia block. Keep notifications on.`);
  X.toast('Offer posted. It shows up with the next Kotia block.');
  K.clear(el);
  maskTab = 'offers';
  showTab();
}
