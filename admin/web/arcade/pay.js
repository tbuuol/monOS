// Bezahlen (Paket 5, Plan /state/log/website-plan-2026-12-26.md): ein Formular fuer alle Ketten und Adresstypen. Gefragt wird nur nach
// Empfaenger und Betrag, alles andere steht schon da.
//
//   lesen    read(Text)     was jemand eingab oder einfuegte: Name, Adresse, MWEB-Adresse oder Zahlungs-Link, und auf welche Ketten es passt
//   finden   find(…)        daraus die Adresse, an die es geht. Namen loest die Box auf (/api/payto, /api/arc/payto)
//   bauen    build(o)       die fertige, unterschriebene Zahlung mit ihrer echten Gebuehr (gebaut, nie geschaetzt; Nutzer 2026-12-01). Es geht
//                           nichts hinaus. Einmal im Hintergrund, wenn Empfaenger und Betrag dastehen; "Next" nimmt genau diese
//   fragen   form()         das Formular: "Send" rechts, "Move to MWEB" und "Move out" am Guthaben (dort steht der Empfaenger fest)
// Was hinausgeht, steht vorher in der Activity (activity.js).
import * as K from './kit.js?v=6';
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=19';
import * as OT from './ordtx.js?v=5';
import * as MW from './mweb.js?v=17';
import * as H from './activity.js?v=5';
import { parseAddress } from './mwebtx.js?v=4';

// Helfer aus app.js: {api, esc, pep, putHtml, msg, toast, busy, unlock, loadParams, dustFor, mb, splitName, typeName(Typ, Kette), setType(Typ),
// pot, chain, type, chains() -> /api/chainparams, row(Kette) -> ihre Zeile aus /api/wallets, addrs(Kette) -> {legacy, nested, native, pq},
// nameOf(Adresse) -> "Account 2", accounts(Kette, Typ, zeigen), many() -> hat das Wallet mehrere Accounts, whose(Kette, Adresse) -> Nummer
// des eigenen Accounts oder null, people(Kette) -> [{t, to}], go({chain, to, amount}), write(Name) -> Funktion oder null, copy, isArc,
// setBusy, working, sent}
let X = null;
export function setup(x) { X = x; }
const e = (v) => X.esc(v);
const ARC = 'arctest', HOME = 'kot';
const info = (chain) => X.chains().find((c) => c.chain === chain) || null;
const unit = (chain) => info(chain)?.unit || '', called = (chain) => info(chain)?.name || chain;
const tagged = (chain) => chain === ARC || chain === 'test';   // hier zahlt man an @namen
const amt = (v) => X.pep(Number(v));
export const short = (a) => (String(a).length > 26 ? `${String(a).slice(0, 12)}…${String(a).slice(-6)}` : String(a));

// ------------------------------------------------------------------ Entwuerfe, nur in diesem Tab
// Ein Name gilt auf jeder Coin und bleibt beim Wechsel stehen; eine Adresse und der Betrag gehoeren zu ihrer Coin (Nutzer 2026-12-08)
const drafts = {};
let someone = '';
export const draft = (c) => (drafts[c] ??= { to: '', amount: '', all: false, fee: '' });
const draftTo = (c) => draft(c).to || someone;
export function setTo(c, v) { if (X.splitName(v)) { someone = v; draft(c).to = ''; } else { draft(c).to = v; someone = ''; } }
/** Ein anderer Account ist offen (`n`): an sich selbst zahlt niemand, und "All" meinte die Coins des vorigen */
export function switched(n) { for (const d of Object.values(drafts)) { if (d.to && X.nameOf(d.to) === `Account ${n + 1}`) d.to = ''; if (d.all) Object.assign(d, { all: false, amount: '' }); } }
/** Das Wallet ist zu: nichts davon bleibt */
export function forget() { [drafts, moves, gifts].forEach((o) => Object.keys(o).forEach((c) => { delete o[c]; })); someone = ''; moving = ''; asked.clear(); forms.clear(); }

// ------------------------------------------------------------------ Lesen
const SCHEMES = { bitcoin: ['btc', 'btctest'], litecoin: ['ltc', 'ltctest'], dogecoin: ['doge'], digibyte: ['dgb'], pepecoin: ['main', 'test'], kotia: [HOME], arcade: [ARC] };
const SCHEME = Object.fromEntries(Object.entries(SCHEMES).flatMap(([s, cs]) => cs.map((c) => [c, s])));
const AMOUNT = /^\d{1,12}(\.\d{1,8})?$/, TAG = /^@[a-z0-9_]{2,24}$/i;
const OLD = { ltc: 5, ltctest: 196 };   // Litecoins alte Form der "M…"-Adressen: dieselbe Adresse, vorn die Zahl von Bitcoin
/** Die uebliche Form fuer einen QR-Code */
export const uri = (chain, address, amount = '') => `${SCHEME[chain] || chain}:${address}${amount ? `?amount=${amount}` : ''}`;
/** Die Bitte um eine Zahlung als Link auf diese Seite. Alles steht hinter dem #, die Box sieht es nicht */
export const link = (chain, to, amount = '') => `${location.origin}/#pay/${chain}/${encodeURIComponent(to)}${amount ? `/${amount}` : ''}`;
/** So ein Link (oder nur sein Teil ab #) -> {chain, to, amount} oder null */
export function fromLink(text) {
  const m = /#pay\/([a-z]{2,12})\/([^/\s]{1,300})(?:\/([^/\s]*))?$/.exec(String(text || ''));
  if (!m) return null;
  let to;
  try { to = decodeURIComponent(m[2]).trim(); } catch { return null; }
  return /^[\w@.-]{2,200}$/.test(to) ? { chain: m[1], to, amount: AMOUNT.test(m[3] || '') ? m[3] : '' } : null;
}
/** Auf welche Ketten passt diese Adresse, mit Pruefsumme? -> [{chain, name, addr, mweb, old}] */
function fit(t) {
  const out = [];
  for (const c of X.chains()) {
    const o = { chain: c.chain, name: c.name }, low = t.toLowerCase();
    if (MW.CHAINS.includes(c.chain) && MW.isAddress(c.chain, t)) {
      try { parseAddress(t, MW.HRP[c.chain]); out.push({ ...o, addr: low, mweb: true }); } catch { /* verschrieben */ }
      continue;
    }
    try { OT.scriptOf(c, t); out.push({ ...o, addr: c.hrp && low.startsWith(`${c.hrp}1`) ? low : t }); continue; } catch { /* nicht von hier */ }
    if (OLD[c.chain] === undefined) continue;
    try { const s = OT.scriptOf({ pkh: -1, p2sh: OLD[c.chain] }, t); out.push({ ...o, addr: W.b58(c.p2sh, C.hexToBytes(s.slice(4, 44))), old: true }); } catch { /* auch nicht */ }
  }
  return out;
}
/** Was steht da? -> {t, kind: '' | 'tag' | 'name' | 'addr' | 'bad', why, fits, link, amount, only}. `only`: Ketten, die ein Link nannte */
export function read(text, only = null) {
  let t = String(text || '').trim(), amount = '', link = false;
  const own = fromLink(t), m = !own && /^([a-z]+):(?:\/\/)?([^?\s]+)(?:\?(\S*))?$/i.exec(t), cs = m && SCHEMES[m[1].toLowerCase()];
  if (own) { t = own.to; amount = own.amount; only = [own.chain]; link = true; }
  else if (cs) { const a = new URLSearchParams(m[3] || '').get('amount') || ''; t = m[2]; amount = AMOUNT.test(a) ? a : ''; only = cs; link = true; }
  const r = { t, amount, only, link };
  if (!t) return { ...r, kind: '' };
  if (t.startsWith('@')) return TAG.test(t) ? { ...r, kind: 'tag' } : { ...r, kind: 'bad', why: 'An @name has 2 to 24 letters, digits or _.' };
  if (X.splitName(t) && !/[\s/]/.test(t)) return { ...r, kind: 'name' };
  const fits = fit(t).filter((f) => !only || only.includes(f.chain));
  if (fits.length) return { ...r, kind: 'addr', fits };
  return { ...r, kind: 'bad', why: t.length > 24 && /^[a-z0-9]+$/i.test(t) ? 'This is not a valid address on any chain here. Maybe a character is missing or wrong.' : 'Please enter a name like mckay.lwq, an @name or an address.' };
}

// ------------------------------------------------------------------ Finden
const asked = new Map();   // "Kette Name" -> {at, run}
/** Die Adresse eines Namens auf einer Kette, hoechstens eine Minute alt -> {address} oder {error} */
export function lookup(chain, name) {
  const k = `${chain} ${name}`, old = asked.get(k);
  if (old && Date.now() - old.at < 60e3) return old.run;
  const run = X.api(`${name.startsWith('@') ? '/api/arc/payto' : '/api/payto'}?chain=${encodeURIComponent(chain)}&to=${encodeURIComponent(name)}`)
    .catch((err) => { asked.delete(k); return { error: err.status === 404 ? `Nobody has the name ${name} on ARCADE.` : err.message }; });
  asked.set(k, { at: Date.now(), run });
  return run;
}
const names = (l) => (l.length < 2 ? l.join('') : `${l.slice(0, -1).join(', ')} or ${l.at(-1)}`);
/** Kotias Q-Adressen und Nested auf Litecoin testnet fangen gleich an. Eine eigene von dort erkennt die Seite, bei einer fremden sieht es niemand.
 *  -> Satz, wenn sie auf der anderen Kette einem selbst gehoert und hier nicht, sonst '' */
async function alike(chain, fits) {
  const pair = [HOME, 'ltctest'], there = pair.includes(chain) && fits.find((x) => x.chain !== chain && pair.includes(x.chain) && !x.mweb && !x.old);
  if (!there || await X.whose(there.chain, there.addr) === null || await X.whose(chain, there.addr) !== null) return '';
  return chain === HOME ? `This is your own Nested SegWit address on ${called('ltctest')}. It only looks like a Quantum Q address: on ${called(HOME)} nobody could use coins sent to it.`
    : `This is your own Quantum Q address on ${called(HOME)}. It only looks like an address of ${called(chain)}: nobody could use coins sent to it there.`;
}
/** Wohin geht es auf dieser Kette? -> {address, name, on: wo der Name wohnt, mweb, old, say, warn}, oder ohne Adresse {why, bad, to: andere
 *  Ketten, auf die es passt, ask: dieser Name hat hier noch keine Adresse} */
export async function find(chain, type, r) {
  if (r.kind === 'bad') return { why: r.why, bad: true };
  if (r.kind === 'addr') {
    const f = r.fits.find((x) => x.chain === chain), mine = f && X.nameOf(f.addr);
    if (!f) return { why: `This is a ${names(r.fits.map((x) => x.name))} address.`, to: r.fits.map((x) => x.chain) };
    const lost = await alike(chain, r.fits);
    if (lost) return { why: lost, bad: true };
    const say = f.old ? `Same address in the usual form: ${short(f.addr)}. An address with ${r.t[0]}… can also be meant for Bitcoin.`
      : f.mweb ? (type === 'mweb' ? 'Stays on MWEB: amount and addresses are private.' : 'Goes to MWEB: from there on it is private.')
      : type === 'mweb' ? `Leaves MWEB: visible to everyone, and spendable there after ${K.blocks(6, chain)}.` : mine ? `Your ${mine} ✓` : `Valid ${called(chain)} address ✓`;
    return { address: f.addr, mweb: !!f.mweb, old: f.old ? r.t : '', say, fine: !f.old && !f.mweb && type !== 'mweb' };
  }
  const name = r.t.toLowerCase(), tag = r.kind === 'tag';
  if (tag && !tagged(chain)) { const to = X.chains().filter((c) => tagged(c.chain)); return { why: `@names can be paid on ${names(to.map((c) => c.name))}.`, to: to.map((c) => c.chain) }; }
  if (!tag && chain === ARC) return { why: `${name} is a name on Kotia. On ${called(chain)} you pay an @name.`, to: [HOME] };
  const got = await lookup(chain, name);
  const ask = / has not linked /.test(got.error || '') ? name : '';   // die Box nennt die Kette anders als die Seite
  if (!got.address) return { why: ask ? `${name} has not linked a ${called(chain)} address yet.` : got.error || `${name} cannot be read right now.`, bad: true, ask };
  const was = H.paidTo(chain, name);
  return { address: got.address, name, on: tag ? 'ARCADE' : 'Kotia', mweb: false, say: `name on ${tag ? 'ARCADE' : 'Kotia'} · ${short(got.address)}${type === 'mweb' ? ' · leaves MWEB' : ''}`,
    warn: was && was !== got.address ? `${name} leads to another address than at your last payment (${short(was)}). Make sure it is still the right person.` : '' };
}
const twin = new Map();   // "Kette Name" -> wem er dort gehoert
/** Gehoert derselbe Name auf Litecoin oder Bitcoin jemand anderem? Bezahlt wird immer, wem er auf Kotia gehoert -> Satz oder '' */
export async function twins(chain, name) {
  const n = X.splitName(name), nets = (info(chain)?.testnet ? [chain] : ['ltc', 'btc']).filter((c) => ['ltc', 'btc', 'ltctest', 'btctest'].includes(c) && info(c));
  const hit = await Promise.all(nets.map(async (net) => {
    const k = `${net} ${name}`;
    if (!twin.has(k)) twin.set(k, X.mb('mb_ip', [n.tld, n.who], net).then((v) => v?.owner || '', () => { twin.delete(k); return ''; }));
    const owner = await twin.get(k);
    return owner && (await lookup(net, name)).address !== owner ? called(net) : '';
  }));
  const l = hit.filter(Boolean);
  return l.length ? `On ${l.join(' and ')} the name ${name} leads to an address that is not linked to this one. It can belong to someone else.` : '';
}

// ------------------------------------------------------------------ Wie viel ist da
/** Hilft `other` aus, wenn auf `type` zu wenig liegt? Auf Kotia zahlt Quantum Q nie fuer Classic, sein Geld bleibt auf Q (Nutzer 2026-12-29); Classic hilft Q */
const helps = (type, other) => other !== type && other !== 'pq';
/** {known, own, more, can, why, pq}: own auf der gewaehlten Adresse, more auf den anderen dieses Accounts, die aushelfen (nie MWEB); beide mit eigenem
 *  Wechselgeld. pq: was auf Quantum Q liegt und hier nicht mitzaehlt */
export function room(chain, type) {
  let pq = 0n;
  const no = (why, known = false) => ({ known, own: 0n, more: 0n, full: 0n, waits: 0n, can: false, why, pq });
  if (type === 'mweb') {
    const s = MW.summary(chain);
    if (!s?.ready) return no(s?.needs ? 'Read your MWEB coins first: “Scan now” in the wallet.' : 'Reading your MWEB coins …');
    return s.balance > 0n ? { known: true, own: s.balance, more: 0n, full: s.balance, waits: s.waits, can: true, why: '' } : no(s.waits > 0n ? `${amt(s.waits)} ${unit(chain)} wait for the ${K.nextBlock(chain)}. You can send them after it.` : 'Sending works once there is a balance on MWEB.', true);
  }
  const list = X.row(chain)?.addresses || [], a = list.find((x) => x.type === type), u = unit(chain);
  if (!a) return no('Loading your balance …');
  // `change`: eigenes Wechselgeld, das schon vor seinem Block wieder hinaus darf (sagt die Box), nur nicht mit "All"; `wait`: der Rest wartet auf den Block
  const way = H.onWay(chain, a.address), change = a.change || 0, wait = Math.max(0, (a.unconfirmed || 0) - change - way);
  const sum = (is) => BigInt(list.filter((x) => x !== a && x.ready && is(x)).reduce((s, x) => s + (x.confirmed || 0) + (x.change || 0), 0));
  const own = BigInt((a.confirmed || 0) + change), more = sum((x) => helps(type, x.type));
  pq = sum((x) => x.type === 'pq');
  if (a.ready && own + more > 0n) return { known: true, own, more, full: BigInt(a.confirmed || 0), waits: BigInt(change), can: true, why: '', pq };
  // der Grund, warum gerade nichts geht (K2: antwortet der Knoten nicht, steht hier sein Satz und nicht "no balance")
  const why = a.error || (!a.ready && a.confirmed ? 'Sending works again once the index is at most 6 blocks behind.' : !a.ready && a.status)
    || (way ? `${amt(way)} ${u} on the way. You can send them after the ${K.nextBlock(chain)}.`
      : wait ? `${amt(wait)} ${u} wait for the ${K.nextBlock(chain)}. You can send them after it.`
      : a.immature ? `${amt(a.immature)} ${u} were mined recently. You can send them once they are mature.`
      : a.maturing ? `${amt(a.maturing)} ${u} just came out of MWEB. You can send them ${a.pegout_maturity} blocks after that.`
      : a.held_coins ? `The coins here carry ${a.held_what || 'an inscription'}: they are never spent as money.` : 'Sending works once this address has a balance.');
  return no(why, a.confirmed != null);
}
/** Die anderen eigenen Adressen dieses Accounts, die billigste Form zuerst; auch leere, denn ihr Wechselgeld darf mit */
const others = (chain, type) => ['native', 'nested', 'legacy'].filter((t) => helps(type, t)).map((t) => (X.row(chain)?.addresses || []).find((x) => x.type === t && x.ready)?.address).filter(Boolean);

// ------------------------------------------------------------------ Bauen
const wrong = (text) => Object.assign(new Error(text), { input: true });   // gehoert ans Feld, nicht in die Meldungen
const MANY = 100;   // so viele Coins unterschreibt die Seite nicht nebenbei: das haelt den Browser an
/** Die fertige Zahlung. `o`: {chain, type, who, from, also, to, mweb, want (BigInt), all, rate}; `light`: im Hintergrund, eine sehr grosse wirft
 *  dann {heavy}. -> o und {amount: kommt an, fee: alle Gebuehren, total, vsize, send(note, log)} */
export async function build(o, { note = () => {}, light = false } = {}) {
  return o.type === 'mweb' ? fromMweb(o, note) : fromCoins(o, note, light);
}
async function fromMweb(o, note) {
  const { chain, to, rate, all } = o;
  await MW.scanned(chain);
  const pegout = o.mweb ? null : C.hexToBytes(OT.scriptOf(info(chain), to)), dust = pegout ? BigInt(await X.dustFor(chain, to)) : 0n;
  const least = `at least ${amt(dust)} ${unit(chain)} for this address`;
  if (!all && o.want < dust) throw wrong(`Too little: ${least}.`);
  let p;
  try { p = MW.plan(chain, { n: o.who.n, pegout, amount: o.want, all, rate }); } catch (err) { throw wrong(err.message); }
  if (p.amount < dust) throw wrong(`Too little after the fee: ${least}.`);
  return { ...o, amount: p.amount, fee: p.fee, total: p.amount + p.fee, pegout: !!pegout, change: p.change,
    send: (say, log) => { say('Building the MWEB transaction …', 'wait'); return MW.send(chain, { to, pegout, p, note: say, log }); } };
}
async function fromCoins(o, note, light) {
  const { chain, from, also, to, rate, all, mweb } = o, c = info(chain), keys = {}, mine = new Set();
  for (const [type, address] of Object.entries(X.addrs(chain) || {})) {
    if (address !== from && !also.includes(address)) continue;
    const key = W.keyFor(o.who, c, type);
    if (W.addressOf(c, type, key) !== address) throw new Error('This address does not match your words – nothing sent.');
    keys[address] = { key, type }; mine.add(OT.scriptOf(c, address));
  }
  if (!keys[from]) throw new Error('This address does not match your words – nothing sent.');
  const one = (tx) => tx.inputs.every((i) => !i.address || i.address === from);
  const sign = (x) => {
    if (light && x.tx.inputs.reduce((n, i) => n + (i.kind === 'pq' ? 10 : 1), 0) > MANY) throw Object.assign(new Error('Too many coins to build this on the side.'), { heavy: true });
    return one(x.tx) ? W.signMeasured(x.tx, keys[from].key, x.kind) : W.signInputs(x.tx, keys);
  };
  const offerOf = (q) => X.api('/api/chainpay', { chain, from, ...q }).catch((err) => { throw err.status === 400 ? wrong(err.message) : err; });
  const cost = (vsize) => Math.ceil(vsize * rate) + 1;
  let fee = 0, want = o.want, part = null, first = null, offer, signed;
  if (mweb && all) {
    // Alles nach MWEB: erst sehen, was hier liegt und wie gross die Zahlung wird. Ihr Ausgang (OP_9 <Kernel>) ist 34 Bytes lang
    first = await offerOf({ to: from, all: true, fee: 0 });
    const s = sign(first);
    fee = cost(s.vsize + 34 - first.tx.outputs[0].script.length / 2);
    want = BigInt(first.tx.inputs.reduce((x, i) => x + i.amount, 0) - fee) - MW.peginFee(rate);
    if (want <= 0n) throw wrong('Too little to move after the fee.');
  }
  // Gebuehr ohne Schaetzung (Nutzer 2026-12-01): erst ohne bauen und unterschreiben, die echte Groesse ablesen, dann mit vByte x Satz + 1 sat
  // noch einmal. Aendert sich die Groesse dabei (Wechselgeld faellt weg), noch einmal. Peg-in: der MWEB-Teil entsteht hier im Browser, sein
  // Kernel steht im Ausgang; die MWEB-Gebuehr kommt oben auf den Betrag, damit genau er ankommt (Nutzer 2026-12-21)
  for (let n = 0; n < 6; n++) {
    if (mweb && (!part || all)) { note('Building the MWEB part …', 'wait'); part = await MW.peginPart(chain, to, want, rate); }
    offer = await offerOf(all && !mweb ? { to, all: true, fee } : { to, amount: MW.amount(part ? part.pegin : want), fee, ...(also.length ? { also } : {}), ...(part ? { pegin: part.kernel } : {}) });
    signed = sign(offer);
    const least = cost(signed.vsize);
    if (fee >= least) break;
    if (mweb && all) want -= BigInt(least - fee);
    fee = least;
  }
  const out = offer.tx.outputs, paid = BigInt(out[0].value), used = new Map();
  for (const i of offer.tx.inputs) used.set(i.address || from, (used.get(i.address || from) || 0) + i.amount);   // von wo die Coins wirklich kommen
  if (offer.to !== to || out[0].script !== (part ? `5920${part.kernel}` : OT.scriptOf(c, to))) throw new Error('The box offered a different recipient – nothing sent.');
  if (out.slice(1).some((x) => !mine.has(x.script))) throw new Error('The box offered a payment to someone else – nothing sent.');
  if (part ? offer.tx.pegin !== part.kernel || paid !== part.pegin : !all && paid !== want) throw new Error('The box offered a different amount – nothing sent.');
  const sats = offer.tx.inputs.reduce((x, i) => x + i.amount, 0) - out.reduce((x, y) => x + y.value, 0), held = first || offer;
  return { ...o, want, amount: part ? part.arrives : paid, fee: BigInt(sats) + (part?.fee || 0n), total: paid + BigInt(sats), part, vsize: signed.vsize, used: [...used].map(([address, n]) => ({ address, kind: keys[address].type, sats: n })), keeps: offer.keeps || [], rest: out.slice(1).some((x) => x.script === OT.scriptOf(c, from)),
    left: held.left || 0, held: held.held || 0, heldCoins: held.held_coins || 0, heldWhat: held.held_what || '', unchecked: held.held_unchecked || 0,
    async send(say, log) {
      const r = await K.sendTx('/api/chainsend', { offer: offer.offer, hex: part ? MW.attach(signed.hex, part) : signed.hex }, { chain, note: say, log });
      if (part) await MW.peginSent(chain, to, part, r.txid, want);
      return r;
    } };
}

// ------------------------------------------------------------------ Das Formular
const forms = new Map();   // Element -> was dort gerade zu sehen ist
/** Neue Guthaben oder ein neuer Block: Knoepfe und die Zeile unter dem Betrag nachziehen; was getippt ist, bleibt stehen */
export function fresh() { for (const [el, f] of forms) if (el.isConnected) f.fresh(); else forms.delete(el); }
const enter = (input, f) => { input.onkeydown = (ev) => { if (ev.key === 'Enter' && !ev.isComposing) { ev.preventDefault(); f(); } }; };

/** Das Feld "To" in `el`: liest, was dasteht, prueft es beim Tippen und schlaegt Empfaenger vor. `o`: {k: Vorsilbe der Felder, chain, type (fuer die
 *  eigenen Accounts), label, hint, value, seek(gelesen) -> wie find(), fits(an wen): gehoert dieser Vorschlag hierher (sonst alle), here(): das
 *  Formular ist noch zu sehen, typed(Text), linked(Betrag aus einem Link), changed(), picked(): ein Vorschlag wurde angetippt, next(): Eingabetaste, go({chain, to}): Knoepfe "Pay on …"}
 *  -> {input, target(): der gepruefte Empfaenger oder null, found(): Promise darauf, check(Wartezeit), typed(), missing(Satz)} */
export function toField(el, o) {
  const { k, chain } = o;
  el.innerHTML = `<label for="${k}to">${e(o.label || 'To')}</label><input id="${k}to" autocomplete="off" autocapitalize="none" spellcheck="false" enterkeyhint="next" placeholder="${e(o.hint)}">
    <div id="${k}tom" class="tom" aria-live="polite"></div><div class="chips own" id="${k}own"></div>`;
  const input = el.querySelector(`#${k}to`), m = el.querySelector(`#${k}tom`), box = el.querySelector(`#${k}own`), here = () => input.isConnected && (!o.here || o.here());
  let target = null, turn = 0, wake = null, run = Promise.resolve(), only = null, mine = [];
  function tell(f) {
    if (!f) return X.putHtml(m, '');
    const both = !!(f.name && f.address), say = (!both && f.warn) || f.say || f.why || '';   // ein Name: erst wohin er fuehrt, darunter die Warnung
    X.putHtml(m, `${say || f.name ? `<p class="msg small ${f.warn && !both ? 'wait' : f.address ? (f.name || f.fine ? 'ok' : 'muted') : f.bad ? 'err' : 'wait'}">${both || (f.name && !f.warn) ? `${e(f.name)} ✓ <span class="muted">${e(say)}</span>` : e(say)}</p>` : ''}
      ${both && f.warn ? `<p class="msg wait small">${e(f.warn)}</p>` : ''}
      ${o.go && f.to?.length ? `<div class="row tight">${f.to.map((c) => `<button type="button" class="alt sm" data-go="${e(c)}">Pay on ${e(called(c))}</button>`).join('')}</div>` : ''}
      ${f.ask && X.write(f.ask) ? '<div class="row tight"><button type="button" class="alt sm" data-ask>Ask for it</button></div>' : ''}`);
    m.querySelectorAll('[data-go]').forEach((b) => { b.onclick = () => o.go({ chain: b.dataset.go, to: input.value.trim() }); });
    const ask = m.querySelector('[data-ask]');
    if (ask) ask.onclick = () => X.write(f.ask)(`Hi, I would like to pay you in ${called(chain)}. Please link your address to your name: open your wallet and press “Link now” under Names.`);
    if (f.name && f.on === 'Kotia') twins(chain, f.name).then((t) => { if (!t || t === f.warn || target !== f || !here()) return; m.insertAdjacentHTML('beforeend', `<p class="msg wait small">${e(t)}</p>`); m._html = null; }).catch(() => {});
  }
  function check(wait = 350) {
    const t = input.value.trim(), n = ++turn;
    target = null; wake?.();
    chips(); o.changed?.();
    if (!t) { only = null; run = Promise.resolve(); return tell(null); }
    run = new Promise((ok) => { wake = ok; setTimeout(ok, wait); }).then(X.loadParams).then(() => (n === turn ? o.seek(read(t, only)) : null)).catch((err) => ({ why: err.message, bad: true }))
      .then((f) => { if (n !== turn || !here()) return; target = f; tell(f); o.changed?.(); });
  }
  /** Der Empfaenger, sobald er geprueft ist */
  const found = async () => { for (let r; r !== run;) { r = run; await r; } return target; };
  function typed() {
    const r = read(input.value);
    if (r.link && r.kind) {   // ein Zahlungs-Link: Adresse und Betrag kommen an ihre Plaetze
      input.value = r.t; only = r.only;
      if (r.amount) o.linked?.(r.amount);
    } else only = null;
    o.typed?.(input.value);
    check();
  }
  function chips() {
    const v = input.value.trim().toLowerCase(), l = [], add = (t, to) => { if (to && (!o.fits || o.fits(to)) && !l.some((x) => x.to.toLowerCase() === to.toLowerCase())) l.push({ t, to }); };
    // ein eigener Account steht hier einmal, mit der Adresse, die hierher gehoert
    H.recent(chain, 3, o.fits).forEach((x) => { const t = x.name || X.nameOf(x.addr) || short(x.addr), own = mine.find((m) => m.t === t); add(t, own ? own.address : x.to); });
    mine.forEach((x) => add(x.t, x.address));
    X.people(chain).forEach((x) => { if (l.length < 8) add(x.t, x.to); });
    const paste = !!navigator.clipboard?.readText;
    X.putHtml(box, `${l.map((x) => `<button type="button" data-to="${e(x.to)}" title="${e(x.to)}"${x.to.toLowerCase() === v ? ' class="on"' : ''}>${e(x.t)}</button>`).join('')}${paste ? '<button type="button" data-paste>Paste</button>' : ''}`);
    box.querySelectorAll('[data-to]').forEach((b) => { b.onclick = () => { K.put(input, b.dataset.to); o.picked?.(); }; });
    const p = box.querySelector('[data-paste]');
    if (p) p.onclick = async () => {
      let t = '';
      try { t = (await navigator.clipboard.readText()).trim().slice(0, 500); } catch { /* der Browser erlaubt es nicht */ }
      if (t) K.put(input, t); else { input.focus(); tell({ why: 'Nothing to paste. Copy a name or an address first.' }); }
    };
  }
  input.value = o.value || '';
  input.oninput = typed;
  if (o.next) enter(input, o.next);
  if (input.value) typed(); else chips();
  if (o.type) X.accounts(chain, o.type, (l) => { if (!here()) return; mine = l; chips(); if (target?.fine && !target.name) check(0); });
  return { input, target: () => target, found, check, typed, missing(why) { if (!input.value.trim()) tell({ why, bad: true }); input.focus(); } };
}
/** `k`: Vorsilbe der Felder; `d`: der Entwurf; `box`: wo die Karte erscheint; `fixed`: der Empfaenger steht fest ({address, mweb, label, way}: man selbst auf
 *  einem anderen Adresstyp, `way` sagt wohin, z. B. "to MWEB", mit `alone` nur mit dem, was hier liegt; mit `person` jemand, dessen Karte offen ist, wie
 *  `find` ihn nennt); `fromQ()`: von Quantum Q bezahlen, wenn das Geld dort liegt; `done(gesendet)`: danach */
function form(el, { k, chain, type, d, box, fixed = null, fromQ = null, done }) {
  const nameOf = (t) => X.typeName(t, chain);
  /** Was hier zaehlt (room) */
  const space = () => { const r = room(chain, type); return fixed?.alone ? { ...r, more: 0n, can: r.can && r.own > 0n } : r; };
  const who = X.pot(), u = unit(chain), at = `${who?.n || 0} ${type}`, q = (s) => el.querySelector(`#${k}${s}`), move = !!fixed && !fixed.person;
  const several = W.typesOf(info(chain) || {}).length > 1, on = several || type === 'mweb' ? ` on ${nameOf(type)}` : '';
  const rest = type === 'pq' ? `your ${nameOf('legacy')} address` : 'your other addresses';
  if (d.all && d.allAt !== at) d.all = false;   // "All" meint die Coins dieser Adresse, nicht die der naechsten
  el.innerHTML = `${fixed ? '' : `<div id="${k}tof"></div>`}
    <label for="${k}am">Amount${u ? ` (${e(u)})` : ''}</label><div class="inrow"><input id="${k}am" inputmode="decimal" autocomplete="off" enterkeyhint="go"><button type="button" class="alt sm" id="${k}all" aria-pressed="false">All</button></div>
    <p class="muted small amof" id="${k}of" aria-live="polite"></p><p class="hidden" id="${k}fromq"><button type="button" class="link"></button></p>
    <div id="${k}feel"></div>
    <div class="row"><button type="button" id="${k}send">Next</button>${fixed ? `<button type="button" class="link" id="${k}no">Cancel</button>` : ''}</div>
    <p class="muted small hidden" id="${k}why"></p>`;
  const am = q('am'), allB = q('all'), next = q('send');
  let timer = null, job = null;   // die eben gebaute Zahlung: {key, at, run}
  let to = null;                  // das Feld fuer den Empfaenger; steht er fest, keins
  const target = () => (fixed?.person ? fixed : to?.target() || null);
  let bad = '', badAt = '', fee = null;   // was am Betrag nicht stimmt, und bei welchem Guthaben
  const have = () => { const r = space(); return `${r.own} ${r.more}`; };
  const self = {}, here = () => el.isConnected && forms.get(el) === self;
  forms.set(el, self);
  fee = K.feeLine(q('feel'), { id: `${k}fee`, chain, value: d.fee, changed: (v) => { d.fee = v; soon(); } });
  K.numLine(am, u, { quiet: true });

  // ---- der Betrag
  function showAmount() {
    allB.classList.toggle('on', d.all); allB.setAttribute('aria-pressed', String(d.all));
    am.value = d.all ? '' : d.amount;
    am.placeholder = d.all ? 'all, minus the fee' : 'e.g. 0.5';
    line();
  }
  const amount = () => {
    if (d.all) {
      const r = space();
      if (r.full <= 0n && r.waits > 0n) throw new Error(`${amt(r.waits)} ${u} wait for the ${K.nextBlock(chain)}. “All” takes them after it.`);
      return 0n;
    }
    const v = K.sats(am, 'Please enter an amount, or press “All”.'); if (v <= 0n) throw new Error('Please enter an amount, or press “All”.');
    return v;
  };
  /** Unter dem Betrag: wie viel da ist; rot, wenn es nicht reicht oder etwas nicht stimmt (`bad`) */
  function line(why = '') {
    if (why) { bad = why; badAt = have(); }
    const r = space(), n = K.num(am.value);
    let v = null, t = bad;
    if (!d.all && n.v) try { v = K.sats(n.v); } catch { /* zu viele Stellen: das sagt "Next" */ }
    const over = !bad && r.known && v !== null && v > r.own + r.more;
    if (over) t = `More than you have${r.pq > 0n || fixed?.alone ? on : ''}: ${amt(r.own + r.more)} ${u}`;
    else if (!t && r.known) t = d.all ? [r.full > 0n ? `all ${amt(r.full)} ${u}${on}, minus the fee` : '', r.waits > 0n ? `${amt(r.waits)} ${u} wait for the ${K.nextBlock(chain)}` : ''].filter(Boolean).join(' · ') : v !== null && v > r.own ? r.own > 0n ? `${amt(r.own)} ${u}${on}, the rest comes from ${rest}` : `nothing${on}: it comes from ${rest}` : `of ${amt(r.own)} ${u}${on}`;
    const p = q('of');
    p.textContent = t; p.classList.toggle('bad', !!bad || over); p.classList.toggle('muted', !bad && !over);
    // Classic reicht nicht, und auf Quantum Q liegt etwas: von dort zahlt man nur, wenn man es selbst waehlt
    const h = q('fromq'), s = fromQ && r.pq > 0n && (!r.can || over || /^Not enough /.test(bad)) ? `${amt(r.pq)} ${u} on ${nameOf('pq')} – pay from there` : '';
    h.classList.toggle('hidden', !s); if (h.firstChild.textContent !== s) h.firstChild.textContent = s;
  }

  // ---- bauen
  function order() {
    const whom = fixed || target();
    return { chain, type, who, to: whom.address, mweb: !!whom.mweb, all: d.all, want: amount(), rate: fee.rate(), from: X.addrs(chain)?.[type] || '', also: d.all || type === 'mweb' || fixed?.alone ? [] : others(chain, type) };
  }
  const keyOf = (o) => { const r = space(); return JSON.stringify([o.to, o.all, String(o.want), o.rate, o.from, o.also, String(r.own), String(r.more)]); };
  function soon() {
    clearTimeout(timer);
    if (!(fixed || target()?.address) || (!d.all && !am.value.trim())) fee?.quote('');
    timer = setTimeout(quote, 700);
  }
  async function quote() {
    if (!here() || X.working() || !(fixed || target()?.address) || !space().can) return;
    let o;
    try { o = order(); } catch { return fee.quote(''); }
    const key = keyOf(o), r = space();
    if (!o.all && r.known && o.want > r.own + r.more) return fee.quote('');   // mehr als da ist: das steht schon am Feld
    if (job?.key === key && Date.now() - job.at < 50e3) return;
    const j = job = { key, at: Date.now(), run: build(o, { light: true }) };
    try {
      const p = await j.run;
      if (job !== j || !here()) return;
      fee.quote(`${amt(p.fee)} ${u}`);
      if (d.all) am.value = amt(p.amount).replace(/,/g, '');
    } catch (err) { if (job !== j) return; job = null; fee.quote(''); if (err.input && here()) line(err.message); }
  }

  // ---- fragen und senden
  function ask(p, level) {
    const t = target(), all = p.all ? 'all: ' : '', from = p.used?.length ? p.used : [], names = from.map((x) => `${nameOf(x.kind)} ${amt(x.sats)} ${u}`);
    const whom = fixed ? fixed.label : t.name || X.nameOf(p.to) || short(p.to);
    const late = space().waits, stay = [p.all && late > 0n ? `${amt(late)} ${u} that wait for the ${K.nextBlock(chain)}` : '', p.left ? `${p.left} small coins (too many for one transaction)` : '', p.heldCoins ? `${amt(p.held)} ${u} in ${p.heldCoins} coin${p.heldCoins === 1 ? '' : 's'} with ${p.heldWhat || 'an inscription'}` : '', p.unchecked ? `${p.unchecked} coin${p.unchecked === 1 ? '' : 's'} not checked for inscriptions yet` : ''].filter(Boolean).join(', ');
    return K.card(box, move ? `Move ${all}${amt(p.amount)} ${u} ${fixed.way}?` : `Send ${all}${amt(p.amount)} ${u} to ${whom}?`,
      [['To', move ? fixed.label : t.name ? `${t.name} (name on ${t.on})` : p.to], ['Amount', `${amt(p.amount)} ${u}`], ['Fee', `${amt(p.fee)} ${u}`], ['Total', `${amt(p.total)} ${u}`], ['Chain', called(chain)],
        ...(X.many() ? [['From', `Account ${who.n + 1}`]] : []), ...(p.pegout ? [['Can be spent', `after ${K.blocks(6, chain)}`]] : []), ...(p.all && stay ? [['Stays here', stay]] : [])],
      'Sign and send', { chain, fee: { rate: p.rate, level },
        warn: [t?.warn || '', from.length > 1 ? `This takes coins from ${from.length === 2 ? 'two' : from.length} of your addresses (${names.join(', ')}). Everyone can then see that they belong together.${type === 'pq' && p.rest ? ` The change, ${amt(BigInt(from.reduce((n, x) => n + x.sats, 0)) - p.total)} ${u}, goes to ${nameOf(type)}.` : ''}`
          : from.length && from[0].address !== p.from ? `There is nothing to spend on ${nameOf(type)}, so the coins come from your ${nameOf(from[0].kind)} address.${p.rest ? ` The change goes to ${nameOf(type)}: others can then see that both belong together.` : ''}` : ''].filter(Boolean),
        details: [...(t?.name || fixed ? [['Address', p.to]] : []), ...(t?.old ? [['You entered', t.old]] : []),
          ...(type === 'mweb' ? [['From', 'your MWEB coins']] : from.map((x) => [`From${from.length > 1 ? ` (${nameOf(x.kind)})` : ''}`, `${x.address}${from.length > 1 ? '' : on && ` (${nameOf(x.kind)})`}`])),
          ...(p.part ? [['Of the fee', `${amt(p.part.fee)} ${u} for MWEB`]] : []), ...(p.vsize ? [['Size', `${p.vsize} vByte at ${p.rate} sat/vByte`]] : [['Fee rate', `${p.rate} sat/vByte`]]),
          ...(p.keeps?.length ? [['Goes back', p.keeps.map((x) => `${amt(x.sats)} ${u} to ${x.address}`).join(', ')]] : []), ...(!p.all && p.heldCoins ? [['Held back', stay]] : [])] });
  }
  /** Was in der Activity steht */
  async function entry(p) {
    const n = await X.whose(chain, p.to).catch(() => null), same = n === who.n, name = target()?.name;
    const kind = same ? (p.mweb && type !== 'mweb' ? 'mweb' : type === 'mweb' && !p.mweb ? 'mwebout' : 'self') : 'out';
    return { kind, n: who.n, to: name || p.to, name: name || (n !== null && !same ? `Account ${n + 1}` : X.nameOf(p.to)), addr: p.to, from: p.from || '', sats: Number(p.amount), fee: Number(p.fee), ...(kind === 'self' && move ? { text: `Moved ${fixed.way}` } : {}) };
  }
  async function pay() {
    const say = (t, c = 'err') => X.msg(box, t, c);
    if (next.disabled) return;
    if (X.working()) return say('Something else is still running. Please try again in a moment.', 'wait');
    let sending = false;
    say('', 'muted'); X.setBusy(true); X.busy(next, true);
    try {
      if (!await X.unlock(box)) return;
      if (fixed?.name) {   // der Name kann inzwischen woandershin fuehren
        const now = await lookup(chain, fixed.name);
        if (now.address !== fixed.address) throw new Error(now.address ? `${fixed.name} leads to another address now. Please open the card again.` : now.error || `${fixed.name} cannot be read right now.`);
      }
      if (!fixed) {
        if (target()?.name) to.check(0);   // der Name kann inzwischen woandershin fuehren (hoechstens eine Minute alt)
        if (!(await to.found())?.address) return to.missing('Who gets the coins? Enter a name or an address.');
      }
      let o;
      try { fee.rate(); } catch (err) { fee.open(); return say(err.message); }
      try { o = order(); } catch (err) { am.focus(); return line(err.message); }
      for (;;) {   // aendert der Nutzer die Gebuehr in der Karte, wird mit ihr neu gebaut
        const key = keyOf(o);
        let p = null;
        if (job?.key === key && Date.now() - job.at < 60e3) p = await job.run.catch(() => null);
        if (!p) { say('Building the payment …', 'wait'); job = { key, at: Date.now(), run: build(o, { note: say }) }; p = await job.run; }
        say('', 'muted');
        fee.quote(`${amt(p.fee)} ${u}`);
        const ok = await ask(p, fee.level());
        if (!ok) { say('Cancelled.', 'muted'); return; }
        if (ok.rate) { o.rate = ok.rate; if (here()) K.put(q('fee'), String(ok.rate)); continue; }
        job = null; sending = true;
        const whom = target()?.name || fixed?.label || X.nameOf(p.to) || short(p.to), log = await entry(p), r = await p.send(say, log);
        say('', 'muted');
        X.toast(`${r.found ? 'It went out' : move ? 'Moving' : 'Sent'}: ${amt(p.amount)} ${u} ${move ? fixed.way : `to ${whom}`}. ${K.arrival(p.rate, fee.level())}`);
        Object.assign(d, { to: '', amount: '', all: false, fee: '' });
        if (!fixed) someone = '';
        X.sent();
        done(true);
        return;
      }
    } catch (err) {
      job = null;
      if (err.input && !sending && here()) { say('', 'muted'); line(err.message); return; }
      say(err.message);
      if (sending) X.toast(err.message, 'err');   // Eingabefehler stehen nur am Feld, was beim Senden schiefging auch in den Meldungen
    } finally { X.setBusy(false); X.busy(next, false); if (here()) state(); }
  }
  function state() {
    const r = space(), w = q('why');
    allB.disabled = !(r.own > 0n); next.disabled = !r.can;
    w.textContent = r.why; w.classList.toggle('hidden', r.can);
  }
  self.fresh = () => { if (X.working()) return; state(); if (bad && badAt !== have()) { bad = ''; soon(); } line(); };
  am.oninput = () => { bad = ''; d.all = false; d.amount = am.value; allB.classList.remove('on'); allB.setAttribute('aria-pressed', 'false'); am.placeholder = 'e.g. 0.5'; line(); soon(); };
  allB.onclick = () => { bad = ''; d.all = !d.all; d.allAt = at; d.amount = ''; showAmount(); soon(); };
  next.onclick = pay;
  q('fromq').firstChild.onclick = () => fromQ();
  enter(am, pay);
  showAmount(); state();
  if (fixed) q('no').onclick = () => done(false);
  else to = toField(q('tof'), { k, chain, type, value: draftTo(chain), hint: `${chain === ARC || (tagged(chain) && X.isArc()) ? '@name' : 'name.tld'} or address`, here, seek: (r) => find(chain, type, r),
    typed: (v) => setTo(chain, v), changed: soon, linked: (v) => { d.all = false; d.amount = v; showAmount(); }, picked: () => { if (!am.value) am.focus(); },
    next: () => (am.value || d.all ? pay() : am.focus()), go: (x) => X.go({ ...x, amount: d.all ? '' : am.value.trim() }) });
}
const gifts = {};    // "Kette Person" -> Entwurf
/** Geld an jemanden, dessen Karte offen ist (Paket 7, E9). `to`: @name, name.tld oder Adresse, aufgeloest wie im Feld "To"; `owner`: die Adresse, die
 *  auf der Karte steht, wo es dieselbe sein muss */
export async function personForm(el, { chain, to, owner = '', label, box, done }) {
  const types = W.typesOf(info(chain) || {}), type = types.includes('native') ? 'native' : types.includes('pq') && !room(chain, 'legacy').can && room(chain, 'pq').own > 0n ? 'pq' : types[0] || 'legacy', r = await find(chain, type, read(to, [chain]));
  if (!r.address) throw new Error(r.why || r.say || 'This person cannot be paid on this chain.');
  if (owner && r.address !== owner) throw new Error(`${to} belongs to someone else now.`);
  if (!el.isConnected) return;
  const k = `${chain} ${to}`;
  const show = (t) => form(el, { k: 'p', chain, type: t, d: (gifts[k] ??= { amount: '', all: false, fee: '' }), box, fixed: { ...r, person: true, label }, fromQ: () => show('pq'), done: (sent) => { if (sent) delete gifts[k]; done(sent); } });
  show(type);
}
/** Rechts unter "Send"; neu gezeichnet wird nur, wenn es um eine andere Adresse geht */
export function sendForm(el, again = false) {
  if (!el) return;
  const chain = X.chain(), type = X.type(), at = JSON.stringify([chain, type, X.pot()?.n || 0, unit(chain), called(chain)]);
  if (!again && el.dataset.at === at && el.firstElementChild) return fresh();
  el.dataset.at = at;
  form(el, { k: 'c', chain, type, d: draft(chain), box: el.closest('.box'), fromQ: () => X.setType('pq'), done: () => { if (el.isConnected) sendForm(el, true); } });
}

// ------------------------------------------------------------------ Umziehen, am Guthaben: nach MWEB und heraus, auf Kotia zwischen Classic und Quantum Q
const moves = {};    // "Kette Richtung" -> Entwurf
let moving = '';     // welches Formular offen ist
/** Wohin es von diesem Adresstyp aus geht -> {button, head, text, to: der Empfaenger, wie form() ihn nimmt} oder null */
function wayOf(chain, type, n) {
  const own = X.addrs(chain) || {};
  if (MW.CHAINS.includes(chain)) return type === 'mweb'
    ? { button: 'Move out', head: 'Move out of MWEB', text: `To your Native SegWit address. There everyone can see the coins again, and they can be spent after ${K.blocks(6, chain)}.`, to: { address: own.native, mweb: false, label: 'your Native SegWit address', way: 'out of MWEB' } }
    : { button: 'Move to MWEB', head: 'Move to MWEB', text: 'On MWEB, amounts and addresses are private. You can move them back at any time.', to: { address: MW.address(chain, n), mweb: true, label: 'your MWEB address', way: 'to MWEB' } };
  if (!own.pq) return null;
  const to = type === 'pq' ? 'legacy' : 'pq', name = X.typeName(to, chain), head = `Move to ${name}`;
  return { button: head, head, text: to === 'pq' ? `${name} is protected by ML-DSA-44, a post-quantum signature. Names, messages and swaps are paid from ${X.typeName('legacy', chain)}, so leave a little there. You can move the coins back at any time.`
    : `Names, messages and swaps are paid from your ${name} address.`, to: { address: own[to], mweb: false, alone: true, label: `your ${name} address`, way: `to ${name}` } };
}
/** Unter dem Guthaben dieser Ketten ein Knopf, dahinter ein Feld: der Empfaenger ist man selbst */
export function moveBox(el) {
  if (!el) return;
  const chain = X.chain(), type = X.type(), who = X.pot(), at = `${chain} ${type} ${who?.n || 0}`, w = who && wayOf(chain, type, who.n);
  if (!w || !(room(chain, type).own > 0n)) { if (el.dataset.at !== at || !el.querySelector('.movef')) { el.replaceChildren(); el.dataset.at = ''; } return; }
  const open = moving === at;
  if (el.dataset.at === at && !!el.querySelector('.movef') === open && el.firstElementChild) return;
  el.dataset.at = at;
  if (!open) {
    el.innerHTML = `<div class="row tight"><button type="button" class="alt sm" id="mvopen">${e(w.button)}</button></div>`;
    el.querySelector('#mvopen').onclick = () => { moving = at; moveBox(el); el.querySelector('#vam')?.focus(); };
    return;
  }
  el.innerHTML = `<div class="movef"><h3>${e(w.head)}</h3><p class="muted small">${e(w.text)}</p><div></div></div>`;
  form(el.querySelector('.movef > div'), { k: 'v', chain, type, d: (moves[at] ??= { amount: '', all: false, fee: '' }), box: el.closest('.box'), fixed: w.to,
    done: () => { if (moving === at) moving = ''; delete moves[at]; if (el.isConnected) { el.dataset.at = ''; moveBox(el); } } });
}

// ------------------------------------------------------------------ Um einen Betrag bitten, unter "Receive"
/** `qr(Text)` zeichnet den Code neu: ohne Betrag die blosse Adresse, sonst die uebliche Form mit Betrag */
export function request(el, { chain, address, name = '', qr }) {
  el.innerHTML = `<details class="askd"><summary>Request an amount</summary><label for="rqam">Amount (${e(unit(chain))})</label><input id="rqam" inputmode="decimal" autocomplete="off" placeholder="e.g. 0.5">
    <div class="row tight"><button type="button" class="alt sm" id="rqcopy">Copy link</button>${navigator.share ? '<button type="button" class="alt sm" id="rqshare">Share link</button>' : ''}</div>
    <p class="muted small">Who opens the link sees this payment filled in and only has to confirm it. The QR code carries the amount, too.</p></details>`;
  const am = el.querySelector('#rqam'), value = () => { const n = K.num(am.value); return n.v && Number(n.v) > 0 && AMOUNT.test(n.v) ? n.v : ''; };
  const to = () => { K.sats(am, 'Please enter an amount.'); return link(chain, name || address, value()); };
  K.numLine(am, unit(chain), { quiet: true });
  am.oninput = () => { const v = value(); qr(v ? uri(chain, address, v) : address); };
  const say = (err) => { const p = el.querySelector('.askd > .msg') || el.querySelector('.askd').appendChild(document.createElement('p')); p.className = 'msg err small'; p.setAttribute('role', 'alert'); p.textContent = err.message; };
  el.querySelector('#rqcopy').onclick = (ev) => { try { X.copy(to(), ev.target); } catch (err) { say(err); } };
  const share = el.querySelector('#rqshare');
  if (share) share.onclick = () => { try { navigator.share({ title: `Payment request: ${value()} ${unit(chain)}`, url: to() }).catch(() => {}); } catch (err) { say(err); } };
}
