// Vorhaben (Paket 6, Plan /state/log/website-plan-2026-12-26.md): was zusammengehoert, bestaetigt man einmal, und es steht im selben Block.
//
// Ein Vorhaben ist eine Liste von Schritten. Ein Schritt sagt nur, WAS er will: {cmd: MoonBrix-Befehl}, {insc: Inschrift}, {move: Inschrift
// verschicken} oder {do: Art}, die ein anderes Modul angemeldet hat (kind). plan() laesst die Box alle Transaktionen bauen, jede hinter der
// vorigen (waiting.rs "after"), prueft und unterschreibt sie hier und kennt damit die genaue Summe, bevor irgendetwas hinausgeht. run()
// zeigt die eine Karte und sendet dann alle hintereinander.
//
// Reisst es mittendrin ab, steht da, was schon draussen ist, und "Finish" macht den Rest; von selbst geht nichts noch einmal hinaus. Was erst
// nach dem naechsten Block gehen kann, merkt sich die Seite verschluesselt in den Meldungen (notify.js, Typ "steps") und macht dort allein
// weiter, auch nach dem Neuladen: Kette, Nummern, Betraege; nie eine Datei, nie eine fertig unterschriebene Zahlung an andere.
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=19';
import * as T from './ordtx.js?v=5';
import * as S from './ordsign.js?v=3';
import * as MB from './moonbrix.js?v=10';
import * as K from './kit.js?v=6';

// Helfer aus app.js: {api, esc, msg, toast, note (notify.js), confirmCard, unlock, acct() -> Account 1 des offenen Wallets, all() -> seine
// Accounts, accountRow(Account) -> Zeile der Karte, chainParams, mbBuild(Nutzlast, o) -> ein Befehl auf Kotia, sent(Kette)}
let X = null, clock = null;
export function setup(x) {
  X = x;
  if (clock || !X.note) return;
  X.note.register('steps', NOTICE);
  clock = setInterval(tick, 20_000);
}
/** Gesperrt oder ein anderes Wallet: Unterschriebenes und Dateien bleiben nicht im Speicher */
export function forget() { mem.clear(); tries.clear(); for (const free of holds.values()) free?.(); holds.clear(); }

// ------------------------------------------------------------------ Wer sendet
const cpOf = (net) => (X.chainParams()?.chains || []).find((c) => c.chain === net) || null;
/** Absender auf der Kette: Kotia = der Account selbst, sonst seine Native-SegWit-Adresse (wie Ordinals). Ohne `by` immer Account 1:
 *  Dateien, Apps und TLDs gehoeren zum Namen (Website-Plan Paket 4) */
export function keysOf(net, by = X.acct()) {
  if (net === 'kot') return { addr: by.address, script: `76a914${C.bytesToHex(C.hash160(C.hexToBytes(by.pub)))}88ac` };
  const c = cpOf(net);
  if (!c) throw new Error(`${net}: no chain parameters`);
  const seg = W.keyFor(by, c, 'native'), tap = W.keyFor(by, c, 'taproot'), addr = W.addressOf(c, 'native', seg), segScript = `0014${C.bytesToHex(seg.h160)}`;
  return { c, seg, tap, addr, segAddr: addr, segScript, script: segScript, x: C.bytesToHex(T.xonly(tap.priv).x) };
}
/** Die Absender-Adresse auf `net` */
export const senderOn = (net, by) => keysOf(net, by).addr;
export const nameOf = (net) => (net === 'kot' ? 'Kotia' : cpOf(net)?.name || net), unitOf = (net) => (net === 'kot' ? 'KOT' : cpOf(net)?.unit || net);
export const coins = (net, v) => `${K.fmt((Number(v) / 1e8).toFixed(8))} ${unitOf(net)}`;

/** Wer angefangen hat, macht auch weiter (D25): ist inzwischen ein anderes Wallet in diesem Tab offen oder ist er gesperrt, haelt
 *  der Vorgang an. Ein anderer Account desselben Wallets stoert nicht. -> Funktion, die dann wirft */
export function sameOwner(what) {
  const who = X.acct()?.login.pubkey;
  return () => { if (!who || X.acct()?.login.pubkey !== who) throw halted(what); };
}
/** Der Satz dazu nennt `what`, denn er erscheint im anderen Wallet */
export const halted = (what, how = 'What is already on the chain stays there.') => Object.assign(new Error(`“${what}” stopped: ${X.acct() ? 'another wallet was opened' : 'the page was locked'}. ${how}`), { moved: true });

/** Der Commit zu einem MoonBrix-Umschlag (derselbe Leaf wie chaind mb_outputs: <x> OP_CHECKSIG OP_FALSE OP_IF "MB" ...) */
export function mbCommit(priv, payload) {
  const { x } = T.xonly(priv);
  const script = MB.envelope(x, payload);
  const leaf = T.tapLeaf(script);
  const q = T.tweak(x, leaf);
  return { script, leaf, program: q.x, control: C.concatBytes(Uint8Array.of(0xc0 | q.parity), x), scriptPubKey: C.concatBytes(Uint8Array.of(0x51, 0x20), q.x) };
}
export const mb = (net, method, params = []) => X.api('/api/mb', { method, params, net }).then((r) => r.result);
const shas = new WeakMap();   // eine grosse Datei nur einmal rechnen
export const shaOf = (d) => { if (d.length < 50000) return C.bytesToHex(C.sha256(d)); if (!shas.has(d)) shas.set(d, C.bytesToHex(C.sha256(d))); return shas.get(d); };
export const PART = (net) => (net === 'kot' ? 89000 : 99000);   // so viele Bytes traegt eine Transaktion (6 x 15.000 bzw. moonbrix_tx_max)
export const sleep = (s) => new Promise((r) => { setTimeout(r, s * 1000); });

export function b64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}
const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

// ------------------------------------------------------------------ Arten von Schritten
// Jede baut ihre Transaktion(en) auf ein Angebot der Box, prueft und unterschreibt sie: (Schritt, {net, by, k, rate, after, parent}) ->
// {id: ihre Nummer (worauf spaetere Schritte zeigen), txs: [{offer, hex, txid, tx, path, size}], own: eigene Skripte neben k.script, keep: so viel liegt
// danach auf einem eigenen Coin, extra: Gebuehr fuer einen spaeteren Teil, schon zurueckgelegt} oder {later: Grund}
const kinds = {};
/** Ein anderes Modul meldet seine Art an (Runes, Omnilayer …). `o`: {most(Schritt, Satz, Kette) -> was er hoechstens kostet, proto: wer ueber ihn
 *  urteilt ('mb', 'omni'; activity.js), sent({net, by, t: seine letzte Transaktion, s, built, group, line, state, say}): `state` go: gleich geht
 *  sie hinaus, sent: sie ist draussen, unsure: ungewiss, no: nicht hinausgegangen} */
export const kind = (name, build, o = {}) => { kinds[name] = { build, ...o }; };
const kindOf = (s) => kinds[s.do || (s.cmd ? 'mb' : s.insc ? 'insc' : s.move ? 'move' : '')];
/** Eine Stelle in einem Schritt, an die die Nummer eines frueheren kommt (sein `id`) */
export const ref = (id) => ({ $: id });
const PARTS = ['cmd', 'insc', 'move', 'req'];
const fillIn = (o, ids) => Object.fromEntries(Object.entries(o).map(([f, v]) => [f, v && typeof v === 'object' && v.$ ? ids[v.$] ?? v : v]));
const fill = (s, ids) => ({ ...s, ...Object.fromEntries(PARTS.filter((f) => s[f]).map((f) => [f, fillIn(s[f], ids)])) });

/** Commit und Reveal eines Angebots, in der Reihenfolge, in der sie hinausgehen */
const two = (o, s) => [...(o.phase === 'commit' ? [{ offer: o.commit_offer, hex: s.commit.hex, txid: o.commit_txid, tx: o.commit, path: '/api/ord/send', size: s.commit.vsize }] : []),
  { offer: o.reveal_offer, hex: s.reveal.hex, txid: s.reveal.txid, tx: o.reveal, path: '/api/ord/send', size: Math.ceil(s.reveal.weight / 4) }];

kind('mb', async (s, { net, by, k, rate, after, parent }) => {
  if (s.cmd.to && s.cmd.to === k.script) throw new Error('This is your own address.');
  const payload = MB.encode(s.cmd), pay = s.pay || [];
  if (net === 'kot') {
    const r = await X.mbBuild(payload, { pay, parent, after, loose: !!s.loose, rate, by });
    return r.later ? r : { id: r.txid, txs: [{ offer: r.offer, hex: r.hex, txid: r.txid, tx: r.tx, path: '/api/chainsend' }] };
  }
  const o = await X.api('/api/ord/mb', { chain: net, address: k.addr, x: k.x, payload: MB.hex(payload), rate, after, ...(s.loose ? { loose: true } : {}), ...(pay.length ? { pay } : {}), ...(parent ? { parent } : {}) });
  if (o.later) return o;
  if (o.via !== 'opreturn') {
    if (pay.length) throw new Error('This command is too large for an OP_RETURN here – shorten it (e.g. the message).');
    const g = S.checkAndSignCommit(o, k, mbCommit(k.tap.priv, payload));
    return { id: g.reveal.txid, keep: o.postage, half: o.phase === 'reveal', txs: two(o, g) };
  }
  const tx = o.tx, ret = tx.outputs.filter((x) => x.script.startsWith('6a')), own = k.script;
  if (tx.inputs.some((i) => i.script !== own)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  if (ret.some((x) => x.value !== 0) || !MB.carries(ret.map((x) => x.script), payload)) throw new Error('The offer does not carry exactly your command – nothing signed.');
  // ausser OP_RETURN und Wechselgeld genau: jede Zahlung mit ihrem Betrag (wie mbCheck auf Kotia);
  // eine Zahlung an die eigene Adresse ist von Wechselgeld nicht zu trennen -> die eigenen Ausgaben tragen sie mit
  const sc = (a) => T.scriptOf(k.c, a);
  const toSelf = pay.filter((p) => sc(p.to) === own).reduce((a, p) => a + p.value, 0);
  if (toSelf && tx.outputs.filter((x) => x.script === own).reduce((a, x) => a + x.value, 0) < toSelf) throw new Error('The offer does not pay the fee to your own address – nothing signed.');
  const want = pay.filter((p) => sc(p.to) !== own).map((p) => [sc(p.to), p.value]);
  const rest = tx.outputs.filter((x) => !x.script.startsWith('6a') && x.script !== own);
  if (rest.length !== want.length || rest.some((x, i) => x.script !== want[i][0] || x.value !== want[i][1])) throw new Error('The offer pays someone else – nothing signed.');
  const g = W.signMeasured(tx, k.seg, 'native'), txid = K.txidOf(g.hex);
  return { id: txid, txs: [{ offer: o.offer, hex: g.hex, txid, tx, path: '/api/ord/send', size: g.vsize }] };
}, { proto: 'mb' });

/** Eine Inschrift (Ordinals): {ctype, data, parent}. Sie liegt danach auf der eigenen Native-SegWit-Adresse */
kind('insc', async (s, { net, k, rate, after }) => {
  const { ctype, data } = s.insc, parent = s.insc.parent || null;
  const o = await X.api('/api/ord/inscribe', { chain: net, address: k.addr, x: k.x, content_type: ctype, body: b64(data), rate, after, ...(parent ? { parent } : {}) });
  if (o.later) return o;
  if ((o.parent || null) !== parent) throw new Error('The box answered with another parent than asked – nothing signed.');
  const g = S.checkAndSign(o, k, ctype, data, parent), id = `${g.reveal.txid}i0`;
  if (o.inscription_id !== id) throw new Error('The box names another inscription than the one you sign – nothing signed.');
  return { id, keep: o.postage, half: o.phase === 'reveal', txs: two(o, g) };
});

/** Eine Inschrift verschicken: {id, to, at: ihr Platz}; ohne `at` entsteht sie erst in diesem Vorhaben */
kind('move', async (s, { net, k, rate, after }) => {
  const { id, to } = s.move, o = await X.api('/api/ord/send_offer', { chain: net, address: k.addr, id, to, rate, after });
  if (o.later) return o;
  const g = S.checkSend(o, k, k.c, s.move.at || `${id.slice(0, 64)}:0:0`, to), txid = K.txidOf(g.hex);
  return { id: txid, value: o.value, others: (o.inscriptions || []).filter((x) => x !== id), txs: [{ offer: o.offer, hex: g.hex, txid, tx: o.tx, path: '/api/ord/send', size: g.vsize }] };
});

// ------------------------------------------------------------------ Schon bezahlte Dateien
// Eine Datei, die einmal eingeschrieben ist, wird nie zweimal bezahlt (D7): gemerkt wird ihre Pruefsumme, verschluesselt (kit.js marks)
export const paid = {
  put(net, sha, id, mime) {
    K.marks.set('paid', `${net} ${sha}`, { id, mime, at: Date.now() });
    K.marks.all('paid').sort((a, b) => b[1].at - a[1].at).slice(40).forEach(([n]) => K.marks.set('paid', n, null));
  },
  /** -> {id, waits: noch in keinem Block} oder null */
  async find(net, c) {
    const m = K.marks.get('paid', `${net} ${shaOf(c.data)}`);
    if (!m || m.mime !== c.mime) return null;
    const i = await mb(net, 'mb_inscription', [m.id, false]).catch(() => null);
    if (i) return i.size === c.data.length && i.mime === c.mime ? { id: m.id } : null;
    const t = await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${m.id}`).catch(() => null);
    return t?.known && !t.height ? { id: m.id, waits: true } : null;
  },
};
const isFile = (s) => s.cmd?.cmd === 'inscribe';

// ------------------------------------------------------------------ Bauen
const feeOf = (tx) => tx.inputs.reduce((a, i) => a + i.amount, 0) - tx.outputs.reduce((a, o) => a + o.value, 0);
/** Steht `t` zwingend hinter allen `txs`? Dann gibt sie (oder eine, deren Geld sie ausgibt) von jeder etwas aus */
function isBehind(t, txs) {
  const all = new Map(txs.map((x) => [x.txid, x.tx])), seen = new Set(), todo = [t.tx];
  while (todo.length) for (const i of todo.pop().inputs) if (all.has(i.txid) && !seen.has(i.txid)) { seen.add(i.txid); todo.push(all.get(i.txid)); }
  return txs.every((x) => seen.has(x.txid));
}
/** Was das Ganze kostet: {fee, pay: an andere}. Eigene Ausgaenge, die ein spaeterer Schritt nicht ausgibt, bleiben einem */
function cost(txs, own) {
  const made = new Set(txs.map((t) => t.txid)), used = new Set();
  let come = 0, stay = 0, fee = 0;
  for (const t of txs) for (const i of t.tx.inputs) if (made.has(i.txid)) used.add(`${i.txid}:${i.vout}`); else come += i.amount;
  for (const t of txs) { fee += feeOf(t.tx); t.tx.outputs.forEach((o, n) => { if (own.has(o.script) && !used.has(`${t.txid}:${n}`)) stay += o.value; }); }
  return { fee, pay: come - stay - fee };
}
const ANY = '0'.repeat(64), paysOf = (s) => (s?.pay || []).reduce((a, p) => a + p.value, 0);
/** Was ein Schritt hoechstens kostet, der erst nach dem naechsten Block gebaut wird (Gebuehr und Zahlung) */
export function atMost(net, s, rate) {
  const most = kindOf(s)?.most;
  if (most) return most(s, rate, net) + paysOf(s);
  const n = s.cmd ? MB.encode(fillIn(s.cmd, new Proxy({}, { get: () => ANY }))).length : s.insc ? s.insc.data.length : 0;
  const size = net === 'kot' ? n + 90 + 34 * 7 + 148 * 3 : s.move ? 450 : n > 400 || s.insc ? 760 + n / 3.9 : n + 420;
  return Math.ceil(size * rate) + paysOf(s);
}
/** Alle Schritte bauen, pruefen und unterschreiben; es geht nichts hinaus. `o`: {by: Account (sonst 1), fee (kit.js feeFor), parent: eigene
 *  wartende Transaktion, hinter der alles steht, ids: schon bekannte Nummern, stale(): niemand wartet mehr auf das Ergebnis}
 *  -> {net, by, own: eigene Skripte, rate, steps, built: [je Schritt], txs, ids, fee, pay, total, keep, had: schon bezahlte Dateien, left: null oder {at, why, wait, most: Gebuehr und Zahlung hoechstens, pay: die Zahlung davon}} */
export async function plan(net, steps, o = {}) {
  const sends = K.sends(), by = o.by || X.acct(), fee = o.fee || {}, k = keysOf(net, by), ids = { ...o.ids }, own = new Set([k.script]), txs = [], built = [], after = [], had = [];
  let left = null, parent = o.parent || '', waits = [];
  await K.feeFor(net, fee);
  for (const [i, raw] of steps.entries()) {
    if (o.stale?.()) throw Object.assign(new Error('stale'), { stale: true });
    const s = fill(raw, ids), make = kindOf(s), old = isFile(s) ? await paid.find(net, s.cmd) : null;
    if (old) {
      if (s.id) ids[s.id] = old.id;
      if (old.waits) waits.push(old.id);
      had.push(s.cmd.name); built.push({ id: old.id });
      continue;
    }
    // was schon frueher hinausging und noch wartet, muss vor diesem Schritt stehen: hinter einer davon geht es, hinter mehreren erst nach dem Block
    if (!s.loose && waits.length) {
      if (waits.length > 1 || txs.length || parent) { left = { at: i, why: 'It follows files that wait for their block.', wait: waits }; break; }
      [parent] = waits; waits = [];
    }
    const r = await make.build(s, { net, by, k, rate: fee.rate, after, parent: txs.length ? '' : parent });
    if (r.later) {
      if (!txs.length) throw new Error(`${r.later} It goes out after the next block: please try again then.`);
      left = { at: i, why: r.later, wait: waits };
      break;
    }
    // der Betrag eines Coins aus einem frueheren Schritt steht hier schon fest: die Box kann ihn nicht kleiner nennen
    const known = new Map([...txs, ...r.txs].map((x) => [x.txid, x.tx]));
    for (const t of r.txs) for (const c of t.tx.inputs) {
      const from = known.get(c.txid)?.outputs[c.vout];
      if (known.has(c.txid) && (!from || from.value !== c.amount || from.script !== c.script)) throw new Error('A coin of an earlier step does not add up – nothing signed.');
    }
    if (txs.length && !s.loose && !isBehind(r.txs[0], txs)) throw new Error('The box did not put these steps in order – nothing signed.');
    r.txs.forEach((t, n) => { after.push({ offer: t.offer, txid: t.txid }); txs.push({ ...t, step: i, last: n === r.txs.length - 1, id: r.id }); });
    for (const x of r.own || []) own.add(x);
    if (s.id) ids[s.id] = r.id;
    const { txs: _, ...rest } = r;
    built.push(rest);
  }
  if (!txs.length && !left) throw new Error('This is on the chain already.');
  const sum = cost(txs, own);
  sum.fee += built.reduce((a, b) => a + (b.extra || 0), 0);
  if (left) { const l = steps.slice(left.at); left.most = l.reduce((a, s) => a + atMost(net, s, fee.rate), 0); left.pay = l.reduce((a, s) => a + paysOf(s), 0); }
  return { net, by, k, own, rate: fee.rate, steps, built, txs, ids, had, ...sum, total: sum.fee + sum.pay + (left?.most || 0), keep: built.reduce((a, b) => a + (b.keep || 0), 0), left, at: Date.now(), sends };
}
const sizeOf = (t) => t.size || Math.ceil(t.hex.length / 2);

// ------------------------------------------------------------------ Fragen und senden
let jobs = 0;   // laufende Vorhaben: ihre Meldungen stehen in einem Kasten, den solange niemand neu zeichnen darf
export const working = () => jobs > 0;
export async function busyWith(f) { jobs += 1; try { return await f(); } finally { jobs -= 1; } }
/** In einem laufenden Vorhaben warten, ohne die anderen aufzuhalten; weiter geht es erst, wenn gerade nichts anderes gebaut, gefragt oder gesendet wird */
export async function idle(s) { jobs -= 1; try { await sleep(s); while (jobs > 0) await sleep(.5); } finally { jobs += 1; } }
/** Ist gleich nichts anderes mehr im Gang? Hoechstens `s` Sekunden warten */
export async function free(s) { for (let t = 0; jobs > 0; t++) { if (t >= s * 5) return false; await sleep(.2); } return true; }
// Meldung -> {r: das laufende Vorhaben mit allem Unterschriebenen, files: Pruefsumme -> Datei, busy: es laeuft gerade}; nur in diesem Tab
const mem = new Map();
const holds = new Map(), fileLock = (id) => `arcade ${id} file`;   // Meldung -> gibt die Sperre frei: solange dieser Tab ihre Datei hat, sehen das die anderen
const hold = (id, more) => {
  mem.set(id, { ...mem.get(id), ...more });
  if (!more.files?.size || holds.has(id) || !navigator.locks) return;
  holds.set(id, null);
  navigator.locks.request(fileLock(id), () => new Promise((free) => { if (mem.has(id)) holds.set(id, free); else free(); })).catch(() => {});
};
const release = (id) => { mem.delete(id); holds.get(id)?.(); holds.delete(id); };
let big = null, rough = null;          // bigfile.js: Dateien, die nicht in eine Transaktion passen
export const setBig = (f, g) => { big = f; rough = g; };
const tooBig = (net, steps) => steps.some((s) => isFile(s) && s.cmd.data.length > PART(net));
/** Passt eine Datei nicht in eine Transaktion, laesst sich das Vorhaben nicht im Voraus bauen: -> {fee: was alles zusammen etwa kostet, parts}, sonst null */
export const roughly = async (net, steps, o) => (rough && tooBig(net, steps) ? rough(net, steps, o) : null);
const linesOf = (o, p) => (typeof o.lines === 'function' ? o.lines(p) : o.lines || []);
/** Was mit derselben Karte fuer spaeter bestaetigt wird: {pay, fee: hoechstens, now: Gebuehr jetzt, also: was jetzt schon an andere geht} oder null. Die Gebuehr darf bis dahin aufs Doppelte
 *  steigen; braucht es mehr, wird neu gefragt */
function thenOf(p, o) {
  if (o.then) return { now: p.fee, also: p.pay, ...(typeof o.then === 'function' ? o.then(p) : o.then) };
  if (!o.first) return null;
  const pay = p.steps.slice(o.first).reduce((a, s) => a + paysOf(s), 0);
  if (p.left) return { pay, fee: p.left.most - pay, now: p.fee, also: p.pay };   // zu viel wartet schon: die Zahlung liess sich nur schaetzen
  const fee = p.txs.filter((t) => t.step >= o.first).reduce((a, t) => a + feeOf(t.tx), 0);
  return { pay, fee: 2 * fee, now: p.fee - fee, also: p.pay - pay };
}
/** Der Plan ohne die Schritte ab `first`: ihre Unterschriften sind damit weg */
function cut(p, first) {
  const steps = p.steps.slice(0, first), built = p.built.slice(0, first), txs = p.txs.filter((t) => t.step < first).map((t) => ({ ...t })), sum = cost(txs, p.own);
  return { ...p, steps, built, txs, ...sum, left: null, total: sum.fee + sum.pay, keep: built.reduce((a, b) => a + (b.keep || 0), 0) };
}
export const titleOf = (t) => String(t || 'Transaction').replace(/\?$/, '');

/** Die Karte: was der Aufrufer sagt, dann die Summe; Technisches unter "Details" */
function cardOf(p, o) {
  const u = (v) => coins(p.net, v), t = thenOf(p, o), rest = t ? t.fee : p.left ? p.left.most - p.left.pay : 0, total = t ? t.now + t.also + t.fee + t.pay : p.total, go = p.txs.filter((x) => !o.first || x.step < o.first), n = go.length, size = go.reduce((a, x) => a + sizeOf(x), 0), byte = p.net === 'kot' ? 'byte' : 'vByte';
  return {
    lines: [...linesOf(o, p), ...X.accountRow(p.by),
      ...(p.left && !t ? [['How', `in two blocks: the rest follows by itself after the ${K.nextBlock(p.net)}`]] : p.built.some((b) => b.half) ? [['First part', 'already on the chain, only the second part is sent']] : []),
      ...(p.had.length ? [['Already paid', `${p.had.join(', ')}: on the chain since before, not paid again`]] : []),
      ...(p.net === 'kot' ? [] : [['Chain', nameOf(p.net)]]), ['Fee', `${u(t ? t.now : p.fee)}${rest ? `, then at most ${u(rest)}` : ''}`], ...(p.pay || rest ? [['Total', `${rest ? 'at most ' : ''}${u(total)}`]] : [])],
    warn: [].concat(typeof o.warn === 'function' ? o.warn(p) : o.warn || []).filter(Boolean),
    details: [...(n > 1 ? [['Transactions', `${n}, one after the other${p.left && !t ? '' : ', all in the same block'}`]] : []), ['Size', `${K.fmt(size)} ${byte}s at ${p.rate} sat/${byte}`],
      ...(p.keep ? [['Stays yours', `${u(p.keep)} on your own address`]] : []), ...(typeof o.details === 'function' ? o.details(p) : o.details || [])],
  };
}

/** Ein Vorhaben: bauen, einmal fragen, zusammen senden. `box`: wo Karte und Meldungen stehen. `o`: {what: die Frage der Karte, lines (Zeilen oder
 *  Plan -> Zeilen), warn, ok: Knopf, by, fee, log: was die Zeile der Activity wissen soll ({kind, text, addr …}, false: keine), group: sie gehoert
 *  zu dieser Zeile (oder Plan -> das), parent, ids, details, ready: ein Plan, der eben im Hintergrund gebaut wurde, ask false: schon bestaetigt, most: so viel ist
 *  schon bestaetigt, rec: die Meldung, die es fortsetzt, auto: niemand sieht zu, quiet: kein Zwischenstand, part: ein Stueck eines groesseren
 *  Vorhabens, das selbst auf Abbrueche achtet, first: nur so viele Schritte gehen jetzt hinaus, bestaetigt wird alles (buy.js: erst die Reservierung,
 *  nach ihrem Block die Zahlung), then: {pay, fee} oder Plan -> das: was spaeter noch kommt, wenn es sich heute nicht bauen laesst}
 *  -> null (abgebrochen) oder {id: Nummer des letzten Schritts, txid, ids, later: der Rest geht nach dem Block, then: so viel ist fuer spaeter bestaetigt} */
export async function run(net, box, steps, o = {}) {
  const what = o.what || 'Send?', fee = o.fee || {}, by = o.by || X.acct(), say = (t, c = 'wait') => { if (!o.quiet) X.msg(box, t, c); };
  if (!await X.unlock(box)) return null;
  const same = sameOwner(titleOf(what)), all = { ...o, by, fee, what };
  return busyWith(async () => {
    if (big && !o.parts && tooBig(net, steps)) return big(net, box, steps, all, say);
    let p = o.ready && o.ready.rate === fee.rate && o.ready.sends === K.sends() && Date.now() - o.ready.at < 120e3 ? o.ready : null;
    for (;;) {   // aendert der Nutzer in der Karte die Gebuehr oder ging inzwischen etwas anderes hinaus, wird neu gebaut
      if (!p) { say(steps.length > 1 ? 'Building everything …' : 'Building the transaction …'); p = await plan(net, steps, all); }
      say('', 'muted');
      if (o.auto && p.total > o.most) return { dear: p.total };   // teurer als bestaetigt, und niemand sieht zu: die Meldung fragt
      if (o.ask === false || o.most >= p.total) break;
      const c = cardOf(p, o), ok = await K.askFee(fee, (f) => X.confirmCard(box, what, c.lines, o.ok || 'Sign and send', { chain: net, warn: c.warn, fee: f, details: c.details, more: o.more }));
      if (!ok) { say('Cancelled. Nothing was sent.', 'muted'); return null; }
      if (ok === true && p.sends === K.sends()) break;
      p = null;
    }
    same();
    const then = thenOf(p, o);
    if (o.first) p = cut(p, o.first);
    const got = await out(await begin(p, all, say));
    return then ? { ...got, then } : got;
  });
}
/** Ein einzelner MoonBrix-Befehl -> seine txid (auf Taproot die des Reveals) oder null (abgebrochen). `opts`: wie run, dazu pay: [{to, value}]
 *  Zahlungen in derselben Transaktion (TLD-Claim). Sonst geht nichts an andere: wen der Befehl meint, steht in ihm selbst (Nutzer 2026-12-25) */
export async function sendCmd(net, box, cmd, what, lines, opts = {}) {
  const r = await run(net, box, [{ cmd, pay: opts.pay || [] }], { ...opts, what, lines });
  return r && r.id;
}

/** Aus einem Plan wird ein laufendes Vorhaben. Mehr als eine Transaktion: es bekommt eine Meldung, damit es nach einem Abbruch weitergehen kann */
async function begin(p, o, say) {
  const what = titleOf(o.what), last = p.steps.at(-1), lines = linesOf(o, p), many = !o.part && (p.txs.length > 1 || !!p.left);
  const line = o.log === false ? false : last.cmd ? MB.entry(last.cmd, o.what, lines, o.log) : { kind: 'other', text: what, ...o.log };
  const r = { net: p.net, by: p.by, owner: X.acct().login.pubkey, what, say, p, at: 0, line, lines, group: (typeof o.group === 'function' ? o.group(p) : o.group) || (many ? `${p.net} ${p.txs[0].txid}` : ''), most: Math.max(o.most || 0, p.total), own: !!o.fee.own,
    id: o.rec || (many ? `steps ${p.net} ${p.txs[0].txid.slice(0, 20)}` : ''), cont: !!o.rec, part: !!o.part };
  if (r.id) { hold(r.id, { r }); await save(r, 'send'); }
  return r;
}

// ---- was eine Meldung davon behaelt
const SMALL = 2000;   // so kleine Inhalte (ein Text, ein LTC-20-Befehl) duerfen in die Meldung, eine Datei nie
function pack(v) {
  if (typeof v === 'bigint') return { $n: String(v) };
  if (v instanceof Uint8Array) return v.length <= SMALL ? { $b: b64(v) } : { $f: shaOf(v) };
  if (Array.isArray(v)) return v.map(pack);
  return v && typeof v === 'object' ? Object.fromEntries(Object.entries(v).map(([f, x]) => [f, pack(x)])) : v;
}
/** `files`: Pruefsumme -> Datei */
function unpack(v, files) {
  if (Array.isArray(v)) return v.map((x) => unpack(x, files));
  if (!v || typeof v !== 'object') return v;
  if (v.$n) return BigInt(v.$n);
  if (v.$b != null) return unb64(v.$b);
  if (v.$f) { const d = files?.get(v.$f); if (!d) throw new Error('The file is needed once more.'); return d; }
  return Object.fromEntries(Object.entries(v).map(([f, x]) => [f, unpack(x, files)]));
}
const filesIn = (steps) => steps.flatMap((s) => { const d = s.cmd?.data || s.insc?.data; return d instanceof Uint8Array && d.length > SMALL ? [{ name: s.cmd?.name || 'the file', sha: shaOf(d), size: d.length, data: d }] : []; });
const small = (l) => l.map(({ data: _, ...f }) => f);
/** Eine Transaktion, die nur einem selbst etwas zurueckgibt, darf fertig unterschrieben warten; eine Zahlung an andere nie */
const onlyMine = (t, own) => t.tx.outputs.every((x) => x.script === own || x.script.startsWith('6a') || x.script.startsWith('5120')) && t.hex.length <= 8000;
/** Wer sagt nach dem Block, ob dieser Schritt galt (activity.js) */
const asks = (t, s) => { const proto = t.last && s.cmd?.cmd !== 'part' && kindOf(s).proto; return proto ? { ask: `${proto} ${t.txid}` } : {}; };

/** Den Stand in die Meldung schreiben. `state`: send (geht gerade hinaus), wait (macht nach dem Block weiter), broken (abgerissen), dear (kostet
 *  mehr als bestaetigt), stop (abgelehnt) */
function save(r, state, more = {}) {
  if (!r.id || !X.note || X.acct()?.login.pubkey !== r.owner) return null;   // ein anderes Wallet: seine Meldungen sind andere
  const { p } = r, next = p.txs[r.at], from = next ? next.step : p.left ? p.left.at : p.steps.length, steps = p.steps.slice(from).map((s) => fill(s, p.ids)), hex = [], files = filesIn(steps);
  for (const t of p.txs.slice(r.at)) { if (!onlyMine(t, p.k.script)) break; hex.push({ offer: t.offer, hex: t.hex, txid: t.txid, path: t.path, last: t.last, fee: feeOf(t.tx), ...asks(t, p.steps[t.step]) }); }
  hold(r.id, { files: new Map([...(mem.get(r.id)?.files || []), ...files.map((f) => [f.sha, f.data])]) });
  const gone = p.txs.slice(0, r.at), spent = gone.reduce((a, t) => a + feeOf(t.tx) + (t.last ? paysOf(p.steps[t.step]) : 0), 0);
  return write(r.id, { net: r.net, n: r.by.n, what: r.what, group: r.group, line: r.line, lines: r.lines, rate: p.rate, own: r.own, most: Math.max(0, r.most - spent),
    state, out: gone.map((t) => t.txid), all: p.txs.length, left: pack(steps), hex, wait: [...(p.left?.wait || []), ...gone.map((t) => t.txid)].slice(-30), files: small(files), ids: p.ids, next: next ? { txid: next.txid, last: !!next.last } : null, at: Date.now(), seen: Date.now(), ...more });
}
async function write(id, data) {
  const item = { id, type: 'steps', kind: data.state === 'broken' || data.state === 'stop' ? 'err' : 'wait', text: data.what, data };
  if (X.note.get(id)) await X.note.update(id, item); else { X.note.add(item); await X.note.fresh(); }
}
const patch = (id, more, kind) => { const i = X.note?.get(id); return i ? X.note.update(id, { ...(kind ? { kind } : {}), data: { ...i.data, ...more } }) : null; };
const alone = (id, f) => (navigator.locks && id ? navigator.locks.request(`arcade ${id}`, { ifAvailable: true }, f) : f(true));
const UNSURE = 'It is still not sure whether the last transaction went out. Please try again in a moment.';

/** Der Art Bescheid geben, dass ihr Schritt hinausging: Omnilayer holt dann seine kleinen Betraege zurueck. Was dabei schiefgeht, sagt sie selbst */
const told = async (r, t, s, state) => { if (t.last) try { await kindOf(s).sent?.({ net: r.net, by: r.by, t, s, built: r.p.built[t.step], group: r.group, line: r.line, state, say: r.say }); } catch { /* der Schritt selbst ist draussen */ } };
/** Alles Unterschriebene hinaus, eins nach dem anderen */
async function out(r) {
  return alone(r.id, async (lock) => {
    if (!lock) throw new Error('Another tab of this browser is sending this right now.');
    const { p } = r, n = p.txs.length, same = sameOwner(r.what), end = n > 1 && !r.part ? K.begin(`${r.what}: sending`) : null;
    try {
      while (r.at < n) {
        const t = p.txs[r.at], s = p.steps[t.step];
        if (n > 1) r.say(`Sending ${r.at + 1} of ${n} …`);
        try {
          same();
          // war beim letzten Mal ungewiss, ob sie hinausging: erst nachsehen
          const went = t.unsure ? await K.wentOut(r.net, t.txid) : false;
          if (went === null) throw Object.assign(new Error(UNSURE), { unsure: true });
          if (!went) {
            const sats = t.last ? paysOf(s) : 0;
            await told(r, t, s, 'go');
            await K.sendTx(t.path, { ...(t.path === '/api/chainsend' ? {} : { chain: r.net }), offer: t.offer, hex: t.hex }, { chain: r.net, txid: t.txid, note: r.say,
              log: r.line && { n: r.by.n, ...(sats ? { sats } : {}), ...r.line, fee: feeOf(t.tx), ...(r.group ? { group: r.group, sum: true } : {}), ...asks(t, s) } });
          }
          await told(r, t, s, 'sent');
        } catch (err) { t.unsure = !!err.unsure; await told(r, t, s, err.unsure ? 'unsure' : 'no'); throw await broke(r, err); }
        r.at += 1;
        if (t.last && isFile(s)) paid.put(r.net, shaOf(s.cmd.data), t.id, s.cmd.mime);
        if (t.last && s.cmd?.cmd === 'meta') paid.put(r.net, C.bytesToHex(s.cmd.head.sha), t.id, s.cmd.head.mime);
        if (r.at < n) await save(r, 'send');
      }
    } finally { end?.(); }
    r.say('', 'muted');
    X.sent?.(r.net);
    const last = p.txs.at(-1), got = { id: last.id, txid: last.txid, ids: p.ids, later: !!p.left };
    if (p.left) { await save(r, 'wait'); hold(r.id, { r: null }); return got; }
    if (r.id) { release(r.id); await X.note?.remove(r.id); }
    return got;
  });
}
/** Mittendrin abgerissen. Ging noch nichts hinaus, ist alles wie vorher */
async function broke(r, err) {
  const why = err.moved ? K.MOVED : K.say(err.message), n = r.p.txs.length;
  if (!r.id || (err.moved && !r.at)) return err;
  if (!r.at && !err.unsure) {
    // ein neues Vorhaben ist damit wieder weg; die Fortsetzung eines alten behaelt ihre Meldung
    if (r.cont) await save(r, 'broken', { why }); else { release(r.id); await X.note?.remove(r.id); }
    return err;
  }
  await save(r, 'broken', { why, unsure: !!err.unsure });
  return Object.assign(new Error(`${r.at ? `${r.at} of ${n} transactions went out.` : 'It is not sure whether the first transaction went out.'} ${why} “Finish” in the notices at the top sends the rest.`), { moved: err.moved, unsure: err.unsure, finish: r.id });
}

// ------------------------------------------------------------------ Weitermachen: nach dem Block von selbst, nach einem Abbruch auf Knopfdruck
const tries = new Map();   // Meldung -> {n: vergebliche Versuche, at: vorher nicht wieder}
const going = new Set();   // Meldungen, die dieser Tab gerade weiterbringt
let ticking = false;
/** Nach jedem Block und alle 20 s: was auf seinen Block wartete, geht weiter */
export function tick() {
  if (ticking || !X?.note?.ready()) return;
  const l = X.note.all('steps').filter((i) => i.data.state === 'wait' && !going.has(i.id) && !mem.get(i.id)?.busy && !((tries.get(i.id)?.at || 0) > Date.now()));
  if (!l.length) return;
  const step = (i) => {
    going.add(i.id);
    return goOn(i).catch((err) => {
      const n = (tries.get(i.id)?.n || 0) + 1;
      tries.set(i.id, { n, at: Date.now() + Math.min(900e3, 20e3 * 2 ** n) });
      patch(i.id, { error: K.say(err.message) });
    }).finally(() => going.delete(i.id));
  }, long = (i) => (i.data.files || []).some((x) => x.size > PART(i.data.net));
  ticking = true;
  (async () => {
    for (const i of l) if (!long(i)) await step(i);
    l.filter(long).forEach(step);   // eine grosse Datei braucht mehrere Bloecke: die anderen warten nicht auf sie
  })().finally(() => { ticking = false; });
}
const accountOf = (n) => X.all().find((a) => a.n === n) || null, need = (i) => (i.data.files || []).filter((f) => !mem.get(i.id)?.files?.has(f.sha));
/** Hat MoonBrix einen dieser Befehle abgelehnt? -> der Grund oder ''. `at`: txid -> Hoehe */
export async function refusedIn(net, at) {
  for (const h of new Set(at.values())) {
    const bad = (await mb(net, 'mb_events', [h])).find((e) => at.has(e.txid) && !e.ok);
    if (bad) return bad.why || 'refused';
  }
  return '';
}
async function goOn(i) {
  const d = i.data;
  if (!accountOf(d.n) || need(i).length) return null;   // eine Datei hat nur der Tab, in dem sie gewaehlt wurde
  if (d.files.length && Date.now() - (d.seen || 0) > 60e3) patch(i.id, { seen: Date.now() });   // die anderen Tabs sehen: hier geht es weiter
  if (d.wait.length) {
    const got = await X.api('/api/txstate', { list: d.wait.map((t) => [d.net, t]) }), at = new Map((got.states || []).map((s) => [s.txid, s])), l = d.wait.map((t) => at.get(t));
    if (l.some((s) => s && !s.known && s.sure) && Date.now() - d.at > 1800e3) return patch(i.id, { state: 'stop', why: 'an earlier step no longer waits and stands in no block' }, 'err');
    if (l.some((s) => !s?.height)) return null;
    if (d.left.some((s) => s.cmd)) {
      const { height } = await mb(d.net, 'mb_status');
      if (height < Math.max(...l.map((s) => s.height))) return null;
      const why = await refusedIn(d.net, new Map(l.map((s) => [s.txid, s.height])));
      if (why) return patch(i.id, { state: 'stop', why }, 'err');
    }
  }
  return again(i.id, { auto: true });
}
/** Den Rest neu bauen und senden. Nur ein Tab zugleich, und nur, wenn der gespeicherte Stand es noch so sagt */
async function again(id, o = {}) {
  let what = '';
  const got = await alone(`${id} go`, async (lock) => {
    if (!lock) return null;
    await X.note.fresh();
    let d = X.note.get(id)?.data;
    if (!d || !(o.auto ? ['wait'] : ['wait', 'broken', 'dear']).includes(d.state)) return null;
    // war ungewiss, ob die naechste schon draussen ist: erst nachsehen, sonst ginge eine Zahlung an andere zweimal hinaus
    if (d.state === 'broken' && d.unsure && d.next) {
      const went = await K.wentOut(d.net, d.next.txid);
      if (went === null) throw new Error(UNSURE);
      const left = went && d.next.last ? d.left.slice(1) : d.left;
      await patch(id, { unsure: false, next: null, ...(went ? { out: [...d.out, d.next.txid], left } : {}) });
      if (!left.length) { await X.note.remove(id); return { id: d.next.txid }; }
      d = X.note.get(id).data;
    }
    const by = accountOf(d.n), box = o.box || document.createElement('div');
    if (!by) throw new Error(`Account ${d.n + 1} is not open here. Add it in the menu at the top first.`);
    what = d.what;
    const r = await run(d.net, box, unpack(d.left, mem.get(id)?.files), { what: `${d.what}?`, lines: d.lines, by, fee: d.own ? { rate: d.rate, own: true } : {}, log: d.line && { ...d.line }, group: d.group, ids: d.ids, most: d.most, rec: id,
      auto: !!o.auto, was: d.rate, quiet: !o.box, parent: d.state === 'broken' ? d.out.at(-1) || '' : '' });
    if (r?.dear) { await patch(id, { state: 'dear', cost: r.dear }); return null; }
    return r;
  });
  if (got && !got.later && o.auto) X.note.add({ kind: 'ok', text: `${what}: the last step is out.` });
  return got;
}
const NEXT = /waits for its block|after the next block/i, OLD = /too old|offer unknown/i, textOf = (err) => `${err.message} ${err.raw || ''}`;
/** "Finish": was in diesem Tab fertig unterschrieben liegt, sonst neu gebaut. `box`: wo eine Karte erscheinen darf */
export async function finish(id, box = document.createElement('div')) {
  const i = X.note?.get(id), r = mem.get(id)?.r;
  if (!i || !await X.unlock(box)) return null;
  const end = K.begin(i.data.what);
  try {
    if (r && r.at < r.p.txs.length) {
      try { return await out(r); } catch (err) { if (!OLD.test(textOf(err))) throw err; }
    } else if (i.data.hex?.length && i.data.state === 'broken') {
      try { const got = await outOfNotice(id, i.data); if (got) return got; } catch (err) { if (!OLD.test(textOf(err))) throw err; }
    }
    return await again(id, { box });
  } catch (err) {
    if (!NEXT.test(textOf(err)) || !X.note.get(id)) throw err;
    // der erste Teil steht noch in keinem Block: dann geht der Rest danach von selbst
    await patch(id, { state: 'wait', wait: X.note.get(id).data.out, why: '' }, 'wait');
    return { later: true };
  } finally { end(); }
}
/** Nach dem Neuladen: die kleinen Transaktionen, die nur an einen selbst gehen, liegen fertig in der Meldung. -> fertig, oder null: es bleibt ein Rest */
async function outOfNotice(id, d) {
  for (const [n, t] of d.hex.entries()) {
    const went = !n && d.unsure ? await K.wentOut(d.net, t.txid) : false;
    if (went === null) throw new Error(UNSURE);
    if (!went) await K.sendTx(t.path, { ...(t.path === '/api/chainsend' ? {} : { chain: d.net }), offer: t.offer, hex: t.hex }, { chain: d.net, txid: t.txid, log: d.line && { n: d.n, ...d.line, fee: t.fee, group: d.group, sum: true, ...(t.ask ? { ask: t.ask } : {}) } });
    const now = X.note.get(id)?.data;
    if (!now) return null;
    await patch(id, { out: [...now.out, t.txid], hex: now.hex.slice(1), left: t.last ? now.left.slice(1) : now.left, unsure: false });
  }
  X.sent?.(d.net);
  if (X.note.get(id)?.data.left.length) return null;
  await X.note.remove(id);
  return { id: d.hex.at(-1).txid };
}

// ---- die Meldung
const live = (i) => Date.now() - (i.data.seen || 0) < 150e3;   // ein anderer Tab haelt die Datei und meldet sich
const NOTICE = {
  /** Solange dieser Tab sendet, sagt es schon "Keep this tab open …" (kit.js begin) */
  hidden: (i) => mem.has(i.id) && (i.data.state === 'send' || !!mem.get(i.id).busy),
  short(i) {
    const d = i.data;
    if (d.state === 'send') return `${d.what} · sending ${Math.min(d.out.length + 1, d.all)} of ${d.all}`;
    return `${d.what} · ${{ wait: d.progress || (need(i).length && !live(i) ? 'needs its file again' : 'goes on after the next block'), broken: 'not finished', dear: 'costs more now', stop: 'stopped' }[d.state] || d.state}`;
  },
  html(i) {
    const d = i.data, e = X.esc, u = (v) => e(coins(d.net, v)), files = d.state === 'wait' && live(i) ? [] : need(i), b = (a, t, c = '') => `<button type="button"${c ? ` class="${c}"` : ''} data-act="${a}">${t}</button>`;
    const file = files.length ? ` choose “${e(files[0].name)}” once more. What is paid is not paid again.` : '', no = b('drop', 'Leave it', 'alt');
    let s, acts = '';
    if (d.state === 'send') s = `sending ${Math.min(d.out.length + 1, d.all)} of ${d.all} …`;
    else if (d.state === 'broken') { s = `${d.out.length} of ${d.all} transactions went out. ${e(d.why || '')}${file && ` To finish it,${file}`}`; acts = (file ? b('file', 'Choose the file') : b('finish', 'Finish')) + no; }
    else if (d.state === 'dear') { s = `the next step would cost ${u(d.cost)} now, you confirmed ${u(d.most)}.`; acts = b('finish', 'Look at it') + no; }
    else if (d.state === 'stop') s = `stopped: ${e(d.why || '')}. What is already on the chain stays there.`;
    else if (file) { s = `to go on,${file}`; acts = b('file', 'Choose the file') + no; }
    else {
      s = `${d.progress ? e(d.progress) : `the next step goes out by itself after the ${e(K.nextBlock(d.net))}, while you are signed in here.`}${d.files?.length ? ' Keep the tab open where you started it: only there is the file.' : ''}${d.error ? ` <span class="msg err small">Last try: ${e(d.error)}</span>` : ''}`;
      if (!mem.get(i.id)?.busy) acts = no;
    }
    return `<span class="nf-txt"><b>${e(d.what)}</b> · ${s}</span>${acts ? `<div class="nf-acts">${acts}</div>` : ''}`;
  },
  act(i, a) {
    if (a === 'file') return pickAgain(i);
    if (a === 'drop') { release(i.id); X.note.remove(i.id); X.toast(`${i.data.what}: the rest is not sent. What is already on the chain stays there.`); return null; }
    finish(i.id).then((r) => { if (r) X.toast(`${i.data.what}: ${r.later ? 'the rest follows after the next block' : 'everything is out'}.`); }, (err) => { X.toast(K.say(err.message), 'err'); });
    return null;
  },
  /** "Close all" laesst stehen, was noch laeuft; das × auf einem wartenden heisst wie "Leave it": den Rest nicht mehr senden */
  closing: (i, all) => !(all && i.data.state !== 'stop') && i.data.state !== 'send' && !mem.get(i.id)?.busy,
  /** Nach dem Entsperren: "sending" ohne einen Tab, der sendet, ist abgerissen */
  opened(i) {
    setTimeout(tick, 1500);
    if (mem.has(i.id)) return;
    if (i.data.state === 'wait' && i.data.files?.length && live(i)) navigator.locks?.query().then((q) => { if (!q.held.some((l) => l.name === fileLock(i.id)) && !mem.has(i.id)) patch(i.id, { seen: 0 }); }).catch(() => {});
    if (i.data.state !== 'send') return;
    setTimeout(() => alone(i.id, async (lock) => {
      if (!lock) return;
      await X.note.fresh();
      if (X.note.get(i.id)?.data.state === 'send') await patch(i.id, { state: 'broken', why: 'The page was closed in between.', unsure: true }, 'err');
    }), 4000);
  },
};
/** Eine Datei noch einmal waehlen; sie muss genau dieselbe sein */
function pickAgain(i) {
  const f = document.createElement('input');
  f.type = 'file';
  f.onchange = async () => {
    const file = f.files?.[0], want = need(i)[0];
    if (!file || !want) return null;
    const data = new Uint8Array(await file.arrayBuffer()), sha = shaOf(data);
    if (!need(i).some((x) => x.sha === sha)) return X.toast(`That is not the same file: “${want.name}” had ${want.size.toLocaleString('en-GB')} bytes.`, 'err');
    hold(i.id, { files: new Map([...(mem.get(i.id)?.files || []), [sha, data]]) });
    if (need(i).length) return X.toast(`Good. Now “${need(i)[0].name}”.`);
    tries.delete(i.id);
    if (i.data.state !== 'wait') return NOTICE.act(i, 'finish');
    await patch(i.id, { error: '', seen: Date.now() });
    return tick();
  };
  f.click();
}
/** Ein Vorhaben, das schon vor seinem Plan laeuft (bigfile.js), steht mit seinem Fortschritt in derselben Meldung */
export const long = {
  /** Laeuft es in diesem Tab gerade? */
  on: (id) => going.has(id) || !!mem.get(id)?.busy,
  /** `now` false: es soll gleich im Hintergrund anfangen (tick) */
  async open(id, { net, by, what, line, lines, fee, most, group, ids }, steps, now = true) {
    const files = filesIn(steps);
    hold(id, { busy: now, files: new Map(files.map((f) => [f.sha, f.data])) });
    await write(id, { net, n: by.n, what: titleOf(what), group, line, lines, rate: fee.rate, own: !!fee.own, most, state: 'wait', out: [], all: 0, wait: [], hex: [], left: pack(steps), files: small(files), ids: ids || {}, at: Date.now(), seen: Date.now() });
  },
  say(id, progress) { const d = X.note?.get(id)?.data; if (d && (d.progress !== progress || Date.now() - d.seen > 60e3)) patch(id, { progress, seen: Date.now() }); },
  /** Eine Datei ist ganz auf der Kette: ab hier geht es ohne sie weiter */
  steps: (id, steps, most) => patch(id, { left: pack(steps), files: small(filesIn(steps)), most, progress: '' }),
  rest(id) { if (mem.has(id)) hold(id, { busy: false }); },
};

// ------------------------------------------------------------------ Bescheid des Protokolls
/** Hat MoonBrix diesen Befehl abgelehnt? -> Funktion, die in den neuen Bloecken nachsieht: der Grund oder '' */
export function refusal(net, txid) {
  let seen = null;
  return async () => {
    const { height } = await mb(net, 'mb_status');
    if (seen === null) seen = height - 1;
    while (seen < height) {
      const ev = (await mb(net, 'mb_events', [seen + 1])).find((x) => x.txid === txid);
      seen += 1;
      if (ev && !ev.ok) return ev.why || 'refused';
    }
    return '';
  };
}
