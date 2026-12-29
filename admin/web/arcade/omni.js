// Omnilayer (OmniLite auf tLTC und Litecoin main, Omni Core auf tBTC), ein Reiter der Muenzliste. Neu gebaut mit Paket 6 (Plan
// /state/log/website-plan-2026-12-26.md, Schritt 4): in der Mitte, was man hat, rechts das Angeklickte mit seinen Knoepfen (parts.js).
//   Adresse: Omni kennt nur Legacy und P2SH. Der Reiter nimmt von selbst die, auf der die Tokens liegen (Paket 5); Guthaben und "Receive"
//     zeigen dann genau diese.
//   Senden: die Box prueft wie OmniLite, baut die Transaktion und laesst sie im Trockenlauf pruefen. Der Browser sieht sich jeden Ausgang noch
//     einmal an und unterschreibt (steps.js, Art "omni"); die Schluessel bleiben hier. Was ein langer Befehl in Multisig-Ausgaengen
//     zuruecklaesst (Class B), holt die Seite gleich danach zurueck.
//   Litecoin main ist genau wie OmniLite 0.18.1 (Nutzer 2026-12-22): mit Exodus, echtem Geld und nur Warnungen, wo OmniLite dort anders ist
//     als auf den Testnetzen, keine eigenen Sperren.
import * as C from './crypto.js?v=18';
import * as W from './wallet.js?v=18';
import * as T from './ordtx.js?v=4';
import * as MB from './moonbrix.js?v=10';
import * as TD from './tokdata.js?v=2';
import * as KIT from './kit.js?v=6';
import * as PT from './parts.js?v=3';
import * as ST from './steps.js?v=3';
import * as BUY from './buy.js?v=3';

// Helfer aus app.js: {api, esc, msg, toast, note (notify.js), panel, unlock, loadParams, chain, chainParams, acct, pot, all, nameOf, cw() -> Zeile der offenen
// Kette mit ihren Guthaben, moved(): der Reiter steht jetzt auf einer anderen Adresse, fate, flying, going (activity.js)}
let X = null;
export function setup(x) { X = x; setInterval(stillOut, 20_000); }

const SITES = {   // back: Gebuehr je vByte, zu der die Box die kleinen Betraege zurueckholt (omni.rs reclaim_rate)
  ltc: { engine: 'OmniLite', main: true, path: '', back: 1, exodus: { script: '76a9145c0bc5abc545e8c7387934507bcd20ea0fcb2ff288ac', sats: 5460 } },
  ltctest: { engine: 'OmniLite', path: '/tltc', back: 1 },
  btctest: { engine: 'Omni Core', path: '/tbtc', back: 0.2 },
};
const site = (net) => SITES[net] || SITES.ltctest;
const e = (v) => X.esc(v), at = (el, s) => el.querySelector(s), enc = (t) => new TextEncoder().encode(t);
const q = (method, params, net) => X.api('/api/omni/q', { method, params, chain: net });
/** Fuer Fragen, auf die "gibt es nicht" eine Antwort ist: nur dann der Ersatzwert. Schweigt der Knoten, ist das ein Fehler (K2) */
const or = (d) => (err) => { if (err.lost || err.unsure || !err.status || err.status >= 500) throw err; return d; };
const cp = (net) => (X.chainParams()?.chains || []).find((c) => c.chain === net) || null;
// Test-Oekosystem wie OmniLite (2 = TOMN und ab 2147483651)
const testEco = (id) => Number(id) === 2 || Number(id) >= 0x80000003;
// Der Omni-Explorer der Box (Nutzer 2026-12-24), immer in einem neuen Tab: die Wallet bleibt offen
const href = (net, path) => `/omni-explorer${site(net).path}/${path}`, xa = (net, path, html) => `<a href="${e(href(net, path))}" target="_blank" rel="noopener">${html}</a>`;
const whoHtml = (net, a) => xa(net, `address/${a}`, e(X.nameOf(a) || PT.short(a)));
/** Betrag als ganze Einheiten (BigInt): teilbar mit 8 Stellen, sonst ganze Zahl */
export function units8(s, div = true) {
  const [i, f = ''] = String(s).trim().split('.');
  if (!/^\d+$/.test(i) || !/^\d*$/.test(f) || f.length > (div ? 8 : 0)) throw new Error(`Not an amount: ${s}`);
  return div ? BigInt(i) * 100000000n + BigInt((f + '00000000').slice(0, 8)) : BigInt(i);
}
const read8 = (v, div) => { try { return units8(v ?? '0', div); } catch { return 0n; } };

// ------------------------------------------------------------------ Token kennen: Name, Bild, Art
const known = new Map();   // "Kette Nummer" -> {name, data, dec, nft}; was davon hier steht, aendert sich nie
const lists = new Map();   // Kette -> {h: aus welchem Block, run}: alle Token (nur Testnetze)
const learn = (net, p) => known.set(`${net} ${Number(p.propertyid)}`, { name: p.name || 'Property', data: p.data || '', dec: p.divisible ? 8 : 0, nft: !!p['non-fungibletoken'] });
const kn = (net, id) => known.get(`${net} ${Number(id)}`) || null, nameNow = (net, id) => kn(net, id)?.name || `#${id}`;
function props(net, h = 0) {
  const x = lists.get(net);
  if (x && (!h || x.h === h)) return x.run;
  const run = q('omni_listproperties', [], net).then((l) => { (l || []).forEach((p) => learn(net, p)); return l || []; });
  lists.set(net, { h, run });
  run.catch(() => { if (lists.get(net)?.run === run) lists.delete(net); });
  return run;
}
/** Litecoin main hat rund 4.500 Token (2,7 MB): dort nie die ganze Liste, nur die, die gebraucht werden */
async function prop(net, id) {
  if (!kn(net, id) && !site(net).main) await props(net);
  if (!kn(net, id)) learn(net, await q('omni_getproperty', [Number(id)], net));
  return kn(net, id);
}
async function namesFor(net, ids) {
  const left = [...new Set(ids.map(Number))].filter((id) => id && !kn(net, id));
  await Promise.all([1, 2, 3, 4].map(async () => { while (left.length) await prop(net, left.pop()).catch(() => null); }));
}
const made = new Map();   // "Kette Adresse" -> {h, list}
/** Token, deren Herausgeber diese Adresse ist, auch mit 0 Stueck (C1): ohne sie kaeme man an einen neuen Token nicht heran -> [{id, name}] */
async function issued(net, addr, h = 0) {
  if (!site(net).main) return (await props(net, h)).filter((p) => p.issuer === addr).map((p) => ({ id: Number(p.propertyid), name: p.name }));
  const k = `${net} ${addr}`, x = made.get(k);
  if (x && (!h || x.h === h)) return x.list;
  // Litecoin main hat Tausende: der Omni-Explorer der Box kennt sie nach Herausgeber
  const r = await fetch(`/omni-explorer/api/ltc/address/${encodeURIComponent(addr)}`, { headers: { Accept: 'application/json' } });
  if (!r.ok) throw new Error('no answer');
  const list = ((await r.json()).issued || []).map((p) => ({ id: Number(p.id), name: p.name }));
  made.set(k, { h, list });
  return list;
}
/** Hat dieser Token ein Bild, das bei uns im Index liegt? */
const pictured = (net, id) => { const p = TD.parse(kn(net, id)?.data); return !!p.insc || p.pics.some((x) => x.insc); };
const thumbOf = (net, id) => (pictured(net, id) ? String(id) : '');
async function thumb(net, k) { const p = await prop(net, k), pic = await TD.thumb(p.data); return pic ? { mime: 'image/*', pic } : { letters: PT.letters(p.name) }; }
const thumbs = (v, net) => PT.thumbs(v, `omni ${net}`, (k) => thumb(net, k));
/** Das Datenfeld eines Tokens oder NFTs gross; ist nichts Lesbares darin, steht der Text selbst da */
async function show(el, raw) {
  if (!el) return;
  if (!String(raw || '').trim()) { el.innerHTML = ''; return; }
  el.innerHTML = '<div class="dbig"><p class="muted">Loading …</p></div>';
  if (!await TD.view(el, raw).catch(() => false)) el.innerHTML = `<p class="brk small">${e(raw)}</p>`;
  // die lange Kennung einer Inschrift: kurz, und ein Klick fuehrt zu ihr
  for (const x of el.querySelectorAll('.kv > .mono')) { const id = TD.inscId(x.textContent); if (id) x.innerHTML = `<a href="/ord-explorer${{ ltctest: '/tltc', btctest: '/tbtc' }[X.chain()] || ''}/inscription/${e(id)}" target="_blank" rel="noopener">${e(`${id.slice(0, 10)}…${id.slice(-8)}`)}</a>`; }
}

// ------------------------------------------------------------------ Adresse: die, auf der die Tokens liegen (Website-Plan, Paket 5)
// Der Reiter sieht auf Nested SegWit und Legacy nach und nimmt die Adresse mit Tokens (oder mit einem selbst angelegten Token). Haben
// beide welche, stehen beide zur Wahl; ohne Tokens ist es Nested SegWit. Den letzten Stand merkt sich KIT.marks
const BOTH = ['nested', 'legacy'], addrs = new WeakMap();   // Account -> {Kette: {Art: Adresse}}
const homes = new Map(), places = new Map();   // "Kette Nested-Adresse" -> {have: Arten mit Tokens, pick: die gewaehlte, at, run, err}; "Kette Adresse" -> ihr Stand
/** Die eigenen Adressen eines Accounts auf der Kette; null, solange die Kettenparameter fehlen */
function addrsOf(net, who) {
  const c = cp(net);
  if (!c || !who || !SITES[net]) return null;
  if (!addrs.has(who)) addrs.set(who, {});
  const l = addrs.get(who);
  return l[net] ??= Object.fromEntries(W.typesOf(c).map((t) => [t, W.addressOf(c, t, W.keyFor(who, c, t))]));
}
const typeOf = (h) => (!h?.have ? null : h.have.includes(h.pick) ? h.pick : h.have[0] || 'nested');
const keepHome = (h) => KIT.marks.set('omnihome', h.key, { have: h.have, pick: h.pick });
function home() {
  const net = X.chain(), a = addrsOf(net, X.pot());
  if (!a?.nested || !a.legacy) return null;
  const key = `${net} ${a.nested}`;
  let h = homes.get(key);
  if (!h) { const m = KIT.marks.get('omnihome', key); homes.set(key, h = { key, net, addrs: BOTH.map((t) => a[t]), have: m?.have || null, pick: m?.pick || '', at: 0, run: null, err: '' }); }
  return h;
}
/** Auf beiden Adressen nachsehen, eine Frage zugleich */
function look(h) {
  h.run ??= (async () => {
    const was = `${typeOf(h)} ${h.have}`;
    try {
      const r = await X.api('/api/omni/wallet', { addresses: h.addrs, chain: h.net });
      const got = await Promise.all(h.addrs.map((a, i) => (r.addresses[i]?.tokens || []).length > 0 || issued(h.net, a).then((l) => l.length > 0, () => !!h.have?.includes(BOTH[i]))));
      h.have = BOTH.filter((_, i) => got[i]); h.err = '';
      if (was !== `${typeOf(h)} ${h.have}`) keepHome(h);
    } catch (err) { h.err = KIT.say(err.message); }
    h.at = Date.now(); h.run = null;
    if (homes.get(h.key) === h && was !== `${typeOf(h)} ${h.have}`) X.moved?.();
  })();
}
/** Die Adressart, auf der dieser Reiter gerade arbeitet; null, solange das noch niemand weiss */
export function typeNow() { const h = home(); if (h && (!h.at || (!h.have && Date.now() - h.at > 15e3))) look(h); return typeOf(h); }
/** Die offene Adresse: {net, addr, type, who: ihr Account, data: was dort liegt, ver: zaehlt mit jedem neuen Stand} oder null */
function here() {
  const net = X.chain(), who = X.pot(), type = typeNow(), addr = type && addrsOf(net, who)?.[type], key = `${net} ${addr}`;
  if (!addr) return null;
  if (!places.has(key)) places.set(key, { key, net, addr, type, who, data: null, at: 0, ver: 0, sig: '', run: null, made: null });
  return places.get(key);
}

// ------------------------------------------------------------------ Was dort liegt
/** Ein Angebot der Boerse: `price` in sat fuer alles, was noch frei ist (`amount`, kleinste Einheit) */
function offerOf(o) {
  const div = String(o.amountavailable).includes('.');
  return { id: o.txid, seller: o.seller, pid: Number(o.propertyid), dec: div ? 8 : 0, amount: read8(o.amountavailable, div), price: read8(o.litecoindesired ?? o.bitcoindesired, true), window: Number(o.timelimit), minfee: o.minimumfee || '0',
    accepts: (o.accepts || []).map((x) => ({ buyer: x.buyer, block: x.block, amount: read8(x.amount, div), due: read8(x.amounttopay, true), pay: x.amounttopay, left: Number(x.blocksleft) })) };
}
const offersOn = async (net) => { const l = await q('omni_getactivedexsells', [], net); return (Array.isArray(l) ? l : []).map(offerOf); };
/** Alles auf dieser Adresse, eine Frage zugleich; `old`: so alt darf der Stand sein (ms) */
function load(me, old = 4000) {
  if (me.data && Date.now() - me.at < old) return Promise.resolve(me.data);
  return me.run ??= (async () => {
    const { net, addr } = me, h = Number((await q('omni_getinfo', [], net)).block) || 0;
    const [w, sells, own] = await Promise.all([X.api('/api/omni/wallet', { addresses: [addr], chain: net }), offersOn(net), issued(net, addr, h).catch(() => me.data?.own || [])]);
    const r = w.addresses?.[0] || {}, held = r.tokens || [], open = sells.flatMap((o) => o.accepts.filter((x) => x.buyer === addr).map((acc) => ({ key: `buy ${o.pid} ${o.seller}`, o, acc, paid: false })));
    await namesFor(net, [...held.map((t) => t.propertyid), ...own.map((p) => p.id), ...sells.filter((o) => o.seller === addr).map((o) => o.pid), ...open.map((x) => x.o.pid)]);
    await Promise.all(open.map(async (x) => { x.paid = await waits(net, addr, x.o, x.acc).catch(() => !!KIT.marks.get(PAID, paidName(net, addr, x.o, x.acc))); }));
    const toks = held.map((t) => { const n = (v) => read8(v, !!t.divisible); return { id: Number(t.propertyid), name: t.name || 'Property', dec: t.divisible ? 8 : 0, free: n(t.frozen) ? 0n : n(t.available), reserved: n(t.reserved), frozen: n(t.frozen), out: n(t.pending_out), burn: 0n, back: 0n }; });
    // was gerade verbrannt wird oder mit "Send all" geht, zieht die Box vor dem Block nicht ab; bei einem neuen Preis zieht sie dieselbe Menge ein zweites Mal ab
    for (const { item, pend: { addr: from, burn, back, all } } of X.going(net, 'omni ', me.who.n, 'pend')) {
      if (all && from === addr) for (const y of toks) if (all.includes(y.id)) { y.out += y.free; y.free = 0n; }
      const t = from === addr && toks.find((y) => `omni ${y.id}` === item), n = BigInt(burn || back || 0);
      if (t && burn && n <= t.free) { t.free -= n; t.burn += n; }
      if (t && back && n <= t.out) { t.out -= n; t.back += n; }
    }
    const sig = JSON.stringify([r, own, sells, open.map((x) => x.paid)], (_, v) => (typeof v === 'bigint' ? String(v) : v));
    if (sig !== me.sig) { me.sig = sig; me.ver += 1; }
    me.data = { h, own, sells, open, mine: sells.filter((o) => o.seller === addr), waits: (r.pending || []).length,
      toks: [...toks, ...own.filter((p) => !toks.some((t) => t.id === p.id)).map((p) => ({ ...p, dec: kn(net, p.id)?.dec || 0, free: 0n, reserved: 0n, frozen: 0n, out: 0n }))] };
    me.at = Date.now();
    if (here() === me) F.count({ tok: me.data.toks.length, dex: open.length + me.data.mine.length });
    BUY.selling('omni', net, me.who.n, tradesOf(net, me.data.h, me.data.mine));
    return me.data;
  })().finally(() => { me.run = null; });
}
const SUBS = [['tok', 'Tokens'], ['dex', 'Market'], ['hist', 'History'], ['adv', 'Advanced']];
const spot = (k) => PT.spot(`omni ${here()?.key || ''} ${k}`);
const F = PT.frame({ id: 'osub', subs: SUBS, fn: () => ({ tok: tokens, dex: market, hist: history, adv: advanced }), key: (k) => `${here()?.key || ''} ${k}`, who: () => here()?.key || '', spot,
  stand: () => { const me = here(); return load(me, 1000).then((d) => { const c = coinsOn(me); return `${d.h} ${me.ver} ${c?.confirmed ?? ''} ${c?.unconfirmed ?? ''}`; }); }, ready: () => !!here(),
  note: () => { const h = home(); return h?.have?.length === 2 ? `<div class="chips own"><span class="muted small">Tokens on</span>${BOTH.map((t) => `<button type="button" data-kind="${t}"${t === typeOf(h) ? ' class="on" aria-pressed="true"' : ' aria-pressed="false"'}>${e(W.TYPE_NAMES[t])}</button>`).join('')}</div>` : ''; } });
let pane = null;
/** Weiss noch niemand, welche Adresse es ist, weil die Box nicht antwortet, steht das da */
const unsaid = () => { const h = home(); if (h?.err && !h.have && pane?.isConnected) pane.innerHTML = `<p class="msg wait">${e(h.err)}</p>`; };
export function draw(view, act) {
  pane = view;
  TD.setup({ api: X.api, esc: X.esc }, () => X.chain());
  view.onclick = (ev) => {   // beide Adressen haben Tokens: diese hier
    const b = ev.target.closest?.('[data-kind]'), h = b && home();
    if (h && h.pick !== b.dataset.kind) { h.pick = b.dataset.kind; keepHome(h); X.moved?.(); }
  };
  F.draw(view, act);
  if (!here()) unsaid();
}
export const refresh = () => { if (here()) F.tick(); else unsaid(); };
export const { news, choose } = F;
/** Ein Kauf ging weiter: Mitte und Boerse neu */
export const bought = () => F.redraw('tok', 'dex', 'hist');
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { F.forget(); for (const m of [places, homes, known, lists, made]) m.clear(); said = ''; X.note?.live('omniback', null); }

// ------------------------------------------------------------------ Bauen und unterschreiben (steps.js, Art "omni")
/** Die Schluessel aller Adressen des Accounts auf der Kette (nur hier im Browser, nur solange sein Wallet offen ist) */
function myKeys(net, who) {
  const c = cp(net), keys = {};
  if (!X.acct() || !c) throw new Error('The page is locked.');
  if (X.acct().words !== who.words) throw new Error('Another wallet is open in this tab now. Nothing was sent.');
  for (const t of W.typesOf(c)) { const k = W.keyFor(who, c, t); keys[W.addressOf(c, t, k)] = { key: k, type: t }; }
  return keys;
}
const scripts = (net, keys) => Object.keys(keys).map((a) => T.scriptOf(cp(net), a));
/** Gebuehr ohne Schaetzung: mit 0 bauen, unterschreiben, messen, mit vByte x Satz + 1 neu bauen */
async function build(net, req, keys, rate) {
  let fee = 0, o, g, size;
  for (let n = 0; n < 6; n++) {
    o = await X.api('/api/omni/offer', { ...req, pubkey: keys[req.fromaddress].key.pub, chain: net, fee });
    g = W.signInputs(o.tx, keys);
    // Core misst die Gebuehr an max(vByte, Sigop-Kosten x 20 / 4): nackte Multisig-Ausgaenge (Class B) zaehlen je 400 vByte
    size = Math.max(g.vsize, o.tx.sigop_vsize || 0);
    const want = Math.ceil(size * rate) + 1;
    if (o.tx.fee >= want) break;
    fee = want;
  }
  return { req, o, g, size };
}
const EMPTY = /insufficient funds|no confirmed|has no coins/i;
/** Bei Send und Send all zahlt eine andere eigene Adresse, wenn die mit den Tokens zu wenig hat (C10; nur dort erlaubt es OmniLite) */
async function funded(net, req, keys, rate) {
  try { return await build(net, req, keys, rate); } catch (err) {
    if (!/^send(all)?$/.test(req.fn) || !EMPTY.test(err.raw || err.message)) throw err;
    const { referenceamount: _, ...rest } = req, l = X.chain() === net ? X.cw()?.addresses || [] : [], has = (a) => l.find((x) => x.address === a)?.confirmed || 0;
    for (const a of Object.keys(keys).filter((x) => x !== req.fromaddress).sort((x, y) => has(y) - has(x))) {
      try { return await build(net, { ...rest, fn: `funded_${req.fn}`, feeaddress: a }, keys, rate); } catch { /* die naechste */ }
    }
    throw err;
  }
}
/** Jeder Ausgang muss etwas sein, das zu diesem Befehl gehoert: Wechselgeld, die Daten, der Empfaenger (bei einer Zahlung genau der Preis), auf
 *  Litecoin main einmal Exodus, und Multisig-Ausgaenge, die mit dem eigenen Schluessel anfangen. Alles andere wird nicht unterschrieben */
function checked(net, { req, o, g, size }, keys, price) {
  const no = (t) => new Error(`${t} Nothing was signed.`), own = scripts(net, keys), { exodus } = site(net), pub = keys[req.fromaddress].key.pub, multi = [];
  const to = req.toaddress && !/freeze$/.test(req.fn) ? T.scriptOf(cp(net), req.toaddress) : '';
  let gone = 0, mark = 0;
  for (const x of o.tx.outputs) {
    if (own.includes(x.script) || (x.script.startsWith('6a') && x.value === 0)) continue;
    if (exodus && x.script === exodus.script && x.value === exodus.sats && !mark) mark = x.value;
    else if (x.script.startsWith(`5121${pub}`) && x.script.endsWith('ae')) multi.push(x);
    else if (to && x.script === to && !gone && (price == null ? x.value <= 1e6 : x.value === price)) gone = x.value;
    else throw no('The box offered a payment to someone else.');
  }
  if (req.fn === 'dexpay') {
    const d = o.decoded || {};
    if (gone !== price || (exodus && !mark)) throw no('The box did not offer exactly this payment.');
    if (d.valid !== true || !(d.purchases || []).some((x) => x.referenceaddress === req.toaddress && Number(x.propertyid) === Number(req.propertyid) && units8(x.amountpaid) === BigInt(price))) throw no(`This payment would not buy anything${d.invalidreason ? ` (${d.invalidreason})` : ''}.`);
  }
  const txid = KIT.txidOf(g.hex), back = multi.reduce((a, x) => a + x.value, 0);
  if (back && notes.list(net).length >= NOTES_MAX) throw no(`Small amounts of ${NOTES_MAX} earlier commands are still out. Bring them back first (at the top, or under “Advanced”).`);
  return { id: txid, txs: [{ offer: o.offer, hex: g.hex, txid, tx: o.tx, path: '/api/omni/send', size }], own: [...own, ...multi.map((x) => x.script)], fn: req.fn, lines: o.lines, says: o.decoded?.type || '', payer: req.feeaddress ? keys[req.feeaddress].type : '',
    ...(back ? { back, extra: Math.ceil((44 + 116 * multi.length) * site(net).back) } : {}) };
}
ST.kind('omni', async (s, { net, by, rate, after }) => {
  if (after.length) return { later: 'Omnilayer spends only coins that are in a block.' };
  const keys = myKeys(net, by);
  if (!keys[s.req.fromaddress]) throw new Error('This address does not match your words. Nothing was signed.');
  return checked(net, await funded(net, s.req, keys, rate), keys, s.pay?.length ? s.pay[0].value : null);
}, {
  proto: 'omni',
  /** Was ein Befehl hoechstens kostet, der erst nach dem naechsten Block gebaut wird. `size`, `extra`: gemessen von trial() */
  most: (s, rate, net) => Math.ceil(2 * (s.size || 350) * rate) + (s.extra || 0) + (site(net).exodus?.sats || 0) + (s.req.toaddress && s.req.fn !== 'dexpay' ? 5460 : 0),
  /** Ging er hinaus, kommen die kleinen Betraege in seinen Multisig-Ausgaengen gleich zurueck (Nutzer 2026-12-16; ohne zweite Frage seit 2026-12-28).
   *  Gemerkt sind sie schon davor: wird die Seite genau dazwischen geschlossen, holt sie ein Klick */
  async sent({ net, by, t, built, group, line, state, say }) {
    if (!built.back) return;
    if (state === 'no') { notes.drop(net, t.txid); return; }
    notes.add({ chain: net, txid: t.txid, fn: built.fn, n: by.n });
    if (state !== 'sent') return;
    say('Bringing the small amounts back …');
    const keys = myKeys(net, by), from = t.tx.inputs[0]?.address;
    await reclaim(net, t.txid, keys[from] ? { [from]: keys[from], ...keys } : keys, line === false ? false : { n: by.n, ...(line && group ? { ...line, group, sum: true, side: true } : { kind: 'self', text: 'Small amounts came back' }) });
  },
});
/** Einen Befehl schon einmal bauen, den erst ein spaeterer Block zulaesst: so stehen Fehler und Kosten vor dem ersten Senden fest */
async function trial(me, req) {
  const net = me.net, keys = myKeys(net, me.who), r = checked(net, await build(net, { ...req, fromaddress: me.addr }, keys, KIT.lastLevel(net)?.start || 1), keys, null);
  return { size: r.txs[0].size, ...(r.back ? { back: r.back, extra: r.extra } : {}) };
}
/** Coins von einer eigenen Adresse auf eine andere: {from, to, value} */
ST.kind('coins', async (s, { net, by, rate, after }) => {
  if (after.length) return { later: 'It follows after its block.' };
  const keys = myKeys(net, by), own = scripts(net, keys), { from, to, value } = s.req, also = Object.keys(keys).filter((a) => a !== from && a !== to);
  let fee = 0, o, g;
  for (let n = 0; n < 6; n++) {
    o = await X.api('/api/chainpay', { chain: net, from, to, amount: MB.amount(value, 8), fee, ...(also.length ? { also } : {}) });
    g = o.tx.inputs.every((i) => !i.address || i.address === from) ? W.signMeasured(o.tx, keys[from].key, o.kind) : W.signInputs(o.tx, keys);
    const want = Math.ceil(g.vsize * rate) + 1;
    if (fee >= want) break;
    fee = want;
  }
  const out = o.tx.outputs, txid = KIT.txidOf(g.hex);
  if (!keys[to] || out[0].script !== T.scriptOf(cp(net), to) || out[0].value !== value || out.some((x) => !own.includes(x.script))) throw new Error('The box offered something else than moving your own coins. Nothing was signed.');
  return { id: txid, txs: [{ offer: o.offer, hex: g.hex, txid, tx: o.tx, path: '/api/chainsend', size: g.vsize }], own };
});

// ------------------------------------------------------------------ Kleine Betraege zurueckholen (Class B, Nutzer 2026-12-16)
/** Prueft die Rueckholung der Box: nur Multisig-Ausgaenge der genannten txid, je mit UNSEREM Schluessel zuerst, eine
 *  einzige Ausgabe an die eigene Absender-Adresse, die Gebuehr nicht hoeher als der Satz der Box zulaesst; dann unterschrieben. */
export function checkReclaim(o, txid, keys) {
  const no = (t) => new Error(`${t} Nothing was signed.`), tx = o.tx, owner = tx.inputs[0]?.address, k = keys[owner];
  if (!tx.inputs.length || tx.reclaim !== String(txid).toLowerCase()) throw no('The box offered another transaction.');
  if (!k || !BOTH.includes(k.type)) throw no('These small amounts are not yours.');
  const total = tx.inputs.reduce((a, i) => {
    if (i.kind !== 'multisig' || i.owner !== k.type || i.address !== owner || i.txid !== tx.reclaim) throw no('The box offered coins that do not belong to this transaction.');
    if (!i.script.startsWith(`5121${k.key.pub}`) || !i.script.endsWith('ae')) throw no('One of the outputs does not start with your key.');
    return a + i.amount;
  }, 0);
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== W.scriptOf(k.type, k.key)) throw no('The coins would not come back to your address.');
  const fee = total - tx.outputs[0].value, signed = W.signInputs(tx, keys);
  if (!(fee > 0) || fee > Math.ceil((signed.vsize + 4 * tx.inputs.length) * o.rate / 1000)) throw no('The fee is higher than expected.');
  return { ...signed, value: tx.outputs[0].value, fee };
}
// Notizen dazu (Plan 2026-12-16): je Konto verschluesselt in diesem Browser (kit.js marks), nur Kette, txid, Funktion, Zeitpunkt und
// welcher Account sie schickte (n, ohne = Account 1). Absender-Adresse und Schluessel stehen ohnehin in der Transaktion: beim
// Zurueckholen probiert der Browser dessen Legacy- und P2SH-Schluessel.
const NOTES_MAX = 20, busyBack = new Set();
const notes = {
  list: (net = '') => (KIT.marks.ready() ? KIT.marks.all('reclaim') : []).map(([, n]) => n).filter((n) => !net || n.chain === net),
  add: (n) => KIT.marks.set('reclaim', `${n.chain} ${n.txid}`, { chain: n.chain, txid: n.txid, fn: n.fn || '', n: n.n || 0, created: n.created || Math.floor(Date.now() / 1000) }),
  drop: (net, txid) => KIT.marks.set('reclaim', `${net} ${txid}`, null),
};
KIT.marks.adopt((id) => {   // bis v147 lagen sie offen da
  const key = `arcade-reclaim:${id}`;
  JSON.parse(localStorage.getItem(key) || '[]').forEach(notes.add);
  localStorage.removeItem(key);
});
/** Eine Rueckholung: Angebot, pruefen, unterschreiben, senden. `log`: die Zeile der Activity, zu der sie gehoert, oder false */
async function reclaim(net, txid, keys, log) {
  const id = String(txid).toLowerCase();
  busyBack.add(id);
  try {
    let o = null, last = null;
    for (const [address, k] of Object.entries(keys).filter(([, x]) => BOTH.includes(x.type))) {
      try { o = await X.api('/api/omni/reclaim', { txid, chain: net, address, pubkey: k.key.pub }); break; } catch (err) { last = err; }
    }
    if (!o) throw last || new Error('None of your addresses here can bring it back.');
    const s = checkReclaim(o, txid, keys);
    try {
      await KIT.sendTx('/api/omni/send', { offer: o.offer, hex: s.hex, chain: net }, { chain: net, log: log && { ...log, fee: s.fee, ...(log.group ? {} : { sats: s.value }) } });
    } catch (err) { if (err.status === 410) notes.drop(net, id); throw err; }
    notes.drop(net, id);
    return s.value;
  } catch (err) {
    // die Transaktion selbst ging nie hinaus: dann gibt es nichts zu holen
    const n = notes.list(net).find((x) => x.txid === id);
    if (n && Date.now() / 1000 - n.created > 1800) {
      const t = await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${id}`).catch(() => null);
      if (t && !t.known && t.sure) { notes.drop(net, id); return 0; }
    }
    throw err;
  } finally { busyBack.delete(id); stillOut(); }
}
/** Auf Klick: alles, was noch draussen ist (oder nur `list`); nichts geht von selbst ein zweites Mal hinaus -> so viel kam zurueck */
async function bringBack(list, box) {
  if (!await X.unlock(box)) return 0;
  await X.loadParams();
  let sum = 0;
  for (const n of list) {
    const who = X.all().find((a) => a.n === (n.n || 0));
    if (!who) throw new Error(`This one belongs to Account ${n.n + 1}. Open it in the menu at the top first (“+ Add account”).`);
    sum += await reclaim(n.chain, n.txid, myKeys(n.chain, who), { n: who.n, kind: 'self', text: 'Small amounts came back' });
  }
  return sum;
}
let said = '';
/** Was noch draussen ist, steht oben bei den Meldungen, mit einem Knopf (C28) */
function stillOut() {
  if (!X?.note?.ready() || !KIT.marks.ready()) return;
  const l = notes.list().filter((n) => !busyBack.has(n.txid) && Date.now() / 1000 - n.created > 45), sig = l.map((n) => n.txid).join(' ');
  if (sig === said) return;
  said = sig;
  X.note.live('omniback', !l.length ? null : { kind: 'info', text: `${l.length === 1 ? 'A small amount' : `Small amounts of ${l.length} commands`} of Omnilayer did not come back yet.`, foot: 'It is yours. One click brings it back to your own address.', button: 'Bring it back', close: true,
    act: () => { const end = KIT.begin('Bringing small amounts back'); bringBack(l, document.createElement('div')).then((v) => X.toast(v ? 'The small amounts are on their way back to you.' : 'There was nothing left to bring back.'), (err) => X.toast(KIT.say(err.message), 'err')).finally(end); } });
}

// ------------------------------------------------------------------ Kleine Helfer der Ansichten
const unit = (net) => ST.unitOf(net), money = (net, v) => ST.coins(net, v);
const nm = (t, most = 28) => { const s = String(t || ''); return s.length > most ? `${s.slice(0, most - 1)}…` : s; };
/** "5 Quantum" */
const much = (t, v) => `${PT.fmt(v, t.dec)} ${nm(t.name)}`;
const kv = (rows) => { const l = rows.filter((x) => x && x[1]); return l.length ? `<div class="kv">${l.map(([k, v]) => `<b>${e(k)}</b><span class="brk">${v}</span>`).join('')}</div>` : ''; };   // rechts HTML
const when = (t) => (Number(t) > 0 ? new Date(Number(t) * 1000).toLocaleString('en-GB', { dateStyle: 'medium', timeStyle: 'short' }) : '');
const fate = (me, id, n = null) => X.fate(me.net, `omni ${id}`, { n: me.who.n, at: n });
const GOING = '<span class="going">sending …</span>', ASKED = '<span class="small going">reserving …</span>';
const RANGE = ([a, b]) => (a === b ? `#${a}` : `#${a}–${b}`);
/** Was von einem Token nicht frei ist */
const bound = (t) => [t.reserved > 0n && `${PT.fmt(t.reserved, t.dec)} on the market`, t.frozen > 0n && `${PT.fmt(t.frozen, t.dec)} frozen`, t.out > 0n && `${PT.fmt(t.out, t.dec)} on the way`, t.burn > 0n && `${PT.fmt(t.burn, t.dec)} being burned`, t.back > 0n && `${PT.fmt(t.back, t.dec)} free again with the next block`].filter(Boolean);
/** Saetze der Werkzeuge stehen fuer tLTC da; auf den anderen Ketten heissen Kette, Muenze und Programm anders */
const loc = (net, t) => String(t).replace(/Litecoin testnet/g, ST.nameOf(net)).replace(/tLTC/g, unit(net)).replace(/OmniLite/g, site(net).engine);

// ------------------------------------------------------------------ Kein Geld fuer die Gebuehr (C10)
/** So viel braucht ein gewoehnlicher Befehl ungefaehr: Gebuehr und der kleine Betrag an den Empfaenger */
const usual = (net) => Math.ceil(420 * (KIT.lastLevel(net)?.start || 1)) + 5460;
const onPage = (me) => (X.chain() === me.net ? X.cw()?.addresses || [] : []), coinsOn = (me) => onPage(me).find((a) => a.address === me.addr) || null;
/** Liegt auf der Adresse mit den Tokens zu wenig, steht das gleich beim Oeffnen da, mit einem Knopf, der etwas hierher holt. Das Formular bleibt, wie es
 *  ist, und nach dem Block geht es weiter. `need`: so viel braucht es; `other`: eine andere eigene Adresse darf die Gebuehr zahlen (Send) */
function poor(el, me, need, other = false) {
  const { net } = me, mine = coinsOn(me), u = unit(net), name = (t) => W.TYPE_NAMES[t], put = (html) => { if (el._html !== html) { el._html = html; el.innerHTML = html; return true; } return false; };
  if (at(el, '.ask')) return;
  if (mine?.confirmed == null || mine.confirmed >= need) return void put('');
  const [most] = onPage(me).filter((a) => a.address !== me.addr && W.TYPES.includes(a.type) && a.confirmed > 0).sort((x, y) => y.confirmed - x.confirmed);
  if (other && mine.confirmed > 0 && most?.confirmed >= need) return void put('');   // die zahlt von selbst, und die Karte nennt sie
  if (mine.unconfirmed > 0 || X.flying(net, 'omni coins', me.who.n) > 0n) return void put(`<p class="small going">The ${e(u)} for it are on the way to this address. You can go on after the ${e(KIT.nextBlock(net))}.</p>`);
  const lack = need - mine.confirmed, want = Math.ceil(Math.max(100000, lack + usual(net)) / 10000) * 10000, can = (most?.confirmed || 0) - Math.ceil(400 * (KIT.lastLevel(net)?.start || 1)), value = Math.min(want, can);
  const why = `Your tokens lie on your ${name(me.type)} address. It needs about ${money(net, need)} for this and has ${mine.confirmed ? `only ${money(net, mine.confirmed)}` : 'none'}.`;
  if (value < lack || value < 10000) return void put(`<div class="movef"><p class="small">${e(why)} Your other addresses have too little as well: get some ${e(u)} first.</p></div>`);
  if (!put(`<div class="movef"><p class="small">${e(why)}</p><div class="row"><button type="button" class="alt">Bring ${e(money(net, value))} here from ${e(name(most.type))}</button></div><p class="msg small"></p></div>`)) return;
  at(el, 'button').onclick = (ev) => {
    ev.target.disabled = true;
    F.busy(() => ST.run(net, el.firstChild, [{ do: 'coins', req: { from: most.address, to: me.addr, value } }], { what: `Bring ${money(net, value)} here?`, ok: 'Bring it here', by: me.who, lines: [['Moves', `from your ${name(most.type)} to your ${name(me.type)} address, where the tokens lie`]],
      log: { kind: 'self', text: `${money(net, value)} for Omnilayer`, item: 'omni coins', qty: String(value), sats: value } }))
      .then((r) => { if (r) { X.toast(`On the way. You can go on after the ${KIT.nextBlock(net)}.`); el._html = null; poor(el, me, need, other); } }, (err) => X.msg(el.firstChild, KIT.say(err.message))).finally(() => { ev.target.disabled = false; });
  };
}

// ------------------------------------------------------------------ Formulare
/** Ein Befehl als Vorhaben (steps.js run). `o`: {what, lines, warn, ok, log, …}, dazu before: Schritte vorher (ein Bild), step: was trial() dazu gemessen hat */
function job(me, req, { before = [], step = {}, lines = [], ...o }) {
  const back = (p) => p.built.reduce((a, b) => a + (b.back || 0), p.left ? step.back || 0 : 0);
  return { ...o, steps: [...before, { do: 'omni', req: { ...req, fromaddress: me.addr }, ...step }],
    lines: (p) => [...lines, ...p.built.filter((b) => b.payer).map((b) => ['Fee paid by', `your ${W.TYPE_NAMES[b.payer]} address, this one has too little`]), ...(back(p) ? [['Comes back', `${money(me.net, back(p))}, in a second small transaction right afterwards`]] : [])],
    details: (p) => [['From', `${me.addr} (${W.TYPE_NAMES[me.type]})`], ...p.built.flatMap((b) => [...(b.says ? [['Command', b.says]] : []), ...(b.lines || []).map(([k, v]) => [k, String(v ?? '').replace(/[\s/]+$/, '')]).filter(([, v]) => v)])],
    group: (p) => (p.txs.length === 1 && p.built.some((b) => b.back) ? `omni ${p.txs[0].txid}` : '') };
}
/** Ein Formular an einem Ding. `o`: {id, key: sein Entwurf, of: wozu er gehoert, html(d), fields(el, d, changed, go) -> die Felder, text(Felder): Knopf (plain: solange
 *  etwas fehlt), make(Felder, still, d) -> job(…), it, need(Felder): so viel braucht es, other (poor), note: Satz darunter, sent(r, w, Gebuehr)} */
function form(el, me, s, o) {
  const d = PT.draft(s, o.key, o.of || ''), need = () => { try { return o.need(x); } catch { return usual(me.net); } };
  let ft = null, x = {};
  const changed = () => { if (ft) { poor(at(el, '.hint'), me, o.need ? need() : usual(me.net), o.other); ft.changed(); } };
  el.innerHTML = `${o.html ? o.html(d) : ''}<div class="hint"></div><div class="ft"></div>${o.note ? `<p class="muted small">${e(o.note)}</p>` : ''}`;
  x = o.fields?.(el, d, changed, () => ft.go()) || {};
  poor(at(el, '.hint'), me, o.need ? need() : usual(me.net), o.other);
  ft = PT.foot(at(el, '.ft'), { id: o.id, net: me.net, d, by: me.who, it: o.it || 'It counts', button: () => { try { return o.text(x, d); } catch { return o.plain; } }, make: (still) => o.make(x, still, d),
    hush: (t) => !!at(el, '.hint').firstChild && /^There is no confirmed |^There is no coin |^Not enough |^Error (with selected|choosing) inputs|^Insufficient funds/.test(t),
    sent: (r, w, f) => { delete s.d[o.key]; me.at = 0; o.sent?.(r, w, f); F.redraw('tok', 'dex', 'hist'); } });
  return x;
}
/** Etwas, das nur seine Karte braucht (Einfrieren an der Zeile des Halters): die Gebuehr ist der Vorschlag und laesst sich in der Karte aendern */
const quick = (me, box, j) => F.busy(async () => {
  try {
    if (await ST.run(me.net, box, j.steps, { ...j, by: me.who })) { me.at = 0; X.toast(`${ST.titleOf(j.what)} – sent. It counts with the ${KIT.nextBlock(me.net)}.`); F.redraw('tok', 'hist'); }
  } catch (err) { X.msg(box, KIT.say(err.message)); }
});
const toField = (el, me, d, o) => PT.to(el, { net: me.net, mode: 'omni', type: me.type, self: me.addr, d, ...o });
/** Der kleine Betrag, der mit Tokens mitgeht; leer = so wenig wie moeglich */
const REF = (d) => PT.extra('<div class="rf"></div>', !!d.ref);
const refField = (el, me, d, changed) => PT.field(at(el, '.rf'), { id: 'oref', label: `${unit(me.net)} that go along`, hint: 'as little as possible', d, f: 'ref', attrs: 'inputmode="decimal"', changed, note: `A tiny amount of ${unit(me.net)} always goes along with tokens. It can be more, up to 0.01.`,
  check: (t) => { const v = KIT.sats(t); return v > 1000000n ? 'At most 0.01.' : v < 5460n ? 'At least 0.0000546.' : ''; } });
const refOf = async (f, still) => { const v = await f.good(still); return v ? { referenceamount: KIT.read(v) } : {}; };
/** Ein Bild fuer einen Token oder ein NFT: in die Kette kommt nur die Nummer seiner Inschrift (Nutzer 2026-12-24); eine Datei schreibt dasselbe Vorhaben vorher ein */
const MAX_FILE = 397000, DUMMY = `${'0'.repeat(64)}i0`;
const picField = (el, me, d, changed) => PT.picture(el, { id: 'opic', d, f: 'pic', title: 'Drop a picture here', only: 'image', accept: 'image/*', max: MAX_FILE, changed, note: 'It can never be changed later. Without one it shows its name.',
  mine: async () => {
    const k = ST.keysOf(me.net, me.who), r = await X.api('/api/ord/view', { chain: me.net, address: k.addr, taproot: W.addressOf(k.c, 'taproot', k.tap) });
    return (r.inscriptions || []).filter((i) => !i.delegate && /^image\//.test(i.content_type || '')).map((i) => ({ id: i.id, name: i.number == null ? PT.short(i.id) : `Inscription ${i.number}`, mime: i.content_type, pic: `/content/${i.id}`, url: `/content/${i.id}` }));
  },
  typed: async (t) => {
    const id = TD.inscId(t);
    if (!id) throw new Error('The number of an inscription has 64 characters.');
    const c = await TD.content(id).catch((err) => { throw new Error(/no such|not found/i.test(`${err.message} ${err.raw || ''}`) ? `There is no such inscription on ${ST.nameOf(me.net)}.` : err.message); });
    return { id, name: PT.short(id), mime: c.content_type || '', url: `/content/${id}`, size: c.size };
  } });
/** Der Befehl `req` mit dem Bild im Feld `f`: eine Datei wird vorher eingeschrieben, der Befehl folgt von selbst einen Block spaeter */
async function withPicture(me, req, f, p, o) {
  const line = ['Picture', p ? [p.name, p.data && PT.size(p.data.length)].filter(Boolean).join(', ') : 'none'];
  if (!p?.data) return job(me, { ...req, ...(p || f === 'data' ? { [f]: p?.id || '' } : {}) }, { ...o, lines: [...o.lines, line] });
  return job(me, { ...req, [f]: ST.ref('pic') }, { ...o, lines: [...o.lines, line], before: [{ id: 'pic', insc: { ctype: p.mime, data: p.data } }], step: await trial(me, { ...req, [f]: DUMMY }) });
}

// ------------------------------------------------------------------ Tokens
/** Kaeufe, die hier noch zu bezahlen sind oder auf ihren Block warten: immer ganz oben (Nutzer 2026-12-17) */
function buysOf(me) {
  const { open } = me.data, wait = BUY.waiting('omni', me.net, me.who.n).filter((w) => !open.some((x) => x.o.pid === w.pid && x.o.seller === w.seller)), name = (x) => much({ name: nameNow(me.net, x.o.pid), dec: x.o.dec }, x.acc.amount);
  if (!open.length && !wait.length) return '';
  return `<h2>You are buying</h2><div class="plist">${wait.map((w) => PT.coming(w.what, { note: 'the reservation waits for its block' })).join('')}${open.map((x) => PT.offer({ key: x.key, what: name(x), thumb: thumbOf(me.net, x.o.pid), total: money(me.net, x.acc.due), time: `${KIT.blocks(x.acc.left, me.net)} left`,
    button: x.paid ? '<span class="small going">paid, waits for its block</span>' : `<button type="button" class="sm" data-to="${e(x.key)}">Pay</button>` })).join('')}</div>`;
}
/** Die Meldung (buy.js) zu einer Reservierung, wenn sie hier bestaetigt wurde */
const noticeOf = (me, x) => (X.note?.ready() ? X.note.all('buy') : []).map((i) => i.data).find((d) => d.proto === 'omni' && d.net === me.net && d.n === me.who.n && d.pid === x.o.pid && d.seller === x.o.seller) || null;
function buying(a, me, key) {
  const x = me.data.open.find((y) => y.key === key), { net } = me;
  if (!x) return false;
  const t = { name: nameNow(net, x.o.pid), dec: x.o.dec }, said = noticeOf(me, x), auto = ['wait', 'open'].includes(said?.state), what = much(t, x.acc.amount);
  a.innerHTML = `${PT.head(what, 'reserved for you')}${kv([['Price', e(money(net, x.acc.due))], ['Seller', whoHtml(net, x.o.seller)], ['Time to pay', `${e(KIT.blocks(x.acc.left, net))}`]])}
    ${x.paid ? `<p class="msg wait small">Paid. It is yours with the ${e(KIT.nextBlock(net))}.</p>` : `${auto ? '<p class="muted small">This page pays by itself in a moment.</p>' : ''}<div class="hint"></div><div class="row"><button type="button" class="payb">Pay ${e(money(net, x.acc.due))}</button></div>`}<p class="msg small"></p>`;
  const b = at(a, '.payb');
  if (!b) return true;
  poor(at(a, '.hint'), me, Number(x.acc.due) + usual(net) + (site(net).exodus?.sats || 0));
  b.onclick = () => {
    b.disabled = true;
    F.busy(() => BUY.payNow({ proto: 'omni', net, n: me.who.n, id: said?.id || `${net} ${x.o.pid} ${x.o.seller} ${x.acc.block}`, what, seller: x.o.seller, pid: x.o.pid, addr: me.addr, due: String(x.acc.due), fee: 0, item: `omni ${x.o.pid}` }, a))
      .then((ok) => { if (ok) { me.at = 0; bought(); } }, (err) => X.msg(a, KIT.say(err.message))).finally(() => { b.disabled = false; });
  };
  return true;
}
const toButtons = (v, go) => v.querySelectorAll('[data-to]').forEach((b) => { b.onclick = () => go(b.dataset.to); });

async function tokens(v, a) {
  const me = here(), { net } = me, s = spot('tok'), d = await load(me), mine = new Set(d.own.map((p) => p.id)), pics = d.toks.some((t) => thumbOf(net, t.id));
  // ein neuer Token ist da: er geht von selbst auf, es sei denn, man tut hier gerade etwas anderes (C1)
  const now = me.made && d.own.find((p) => p.name === me.made.name && !me.made.had.includes(p.id));
  if (now) { if (!s.sel && !s.d.new?.name && !s.d.new?.pic) { s.sel = String(now.id); s.act = me.made.mint ? 'mint' : ''; } me.made = null; }
  const line = (t) => PT.row({ key: String(t.id), title: nm(t.name, 60), num: PT.fmt(t.free, t.dec), side: PT.arrow(href(net, `token/${t.id}`)), thumb: pics ? String(t.id) : '', note: e(bound(t).join(' · ')),
    sub: [`#${t.id}`, kn(net, t.id)?.nft && 'NFTs', fate(me, t.id)?.busy ? GOING : mine.has(t.id) && 'you are the issuer'].filter(Boolean).join(' · ') });
  v.innerHTML = `${buysOf(me)}<h2>Your tokens <span class="hx">${e(ST.nameOf(net))}</span></h2><div class="plist">${PT.plus('New token', d.toks.length ? '' : 'Your own, with a name and a picture')}${X.going(net, 'omni new', me.who.n).filter((w) => !d.toks.some((t) => t.name === w.title)).map((w) => PT.coming(w.title)).join('')}${d.toks.map(line).join('')}</div>
    <div class="row">${d.toks.some((t) => t.free > 0n) ? '<button type="button" class="link" data-to="all">Send all tokens</button>' : ''}<button type="button" class="link" data-to="data">Send data</button></div>`;
  thumbs(v, net);
  const go = await PT.picks(v, a, s, (k, x) => {
    if (!k) return newToken(a, me, s);
    if (k === 'all') return sendAll(a, me, s);
    if (k === 'data') return sendData(a, me, s);
    if (k.startsWith('buy ')) return buying(a, me, k);
    if (!x) { a.innerHTML = `${PT.head(`#${k}`)}<p class="msg wait">The node does not answer right now.</p>`; return true; }
    return token(a, me, s, Number(k), x);
  }, (k) => (/^\d+$/.test(k) ? about(me, Number(k), s) : null));
  toButtons(v, go);
  return go;
}
const rangesOf = (r) => (r?.[0]?.tokens || []).map((x) => [Number(x.tokenstart), Number(x.tokenend)]);
/** Genau EIN NFT je Frage (Nutzer 2026-12-22) */
const nftOf = async (net, id, n) => { const r = await q('omni_getnonfungibletokendata', [id, n], net); return (Array.isArray(r) ? r[0] : r) || {}; };
/** Alles, was die rechte Seite ueber einen Token wissen muss -> {p, c: der Verkauf, aus dem er kommt, bei NFTs: ranges (eigene), n (die Nummer, die man ansieht), one: ihre Daten, total} */
async function about(me, id, s) {
  const { net } = me, [p, have] = await Promise.all([q('omni_getproperty', [id], net), kn(net, id)?.nft === false ? null : q('omni_getnonfungibletokens', [me.addr, id], net).catch(or([]))]);
  learn(net, p);
  if (!p['non-fungibletoken']) return { p, c: id > 2 && !p.fixedissuance && !p.managedissuance ? await q('omni_getcrowdsale', [id], net).catch(or(null)) : null };
  const ranges = rangesOf(have), total = Math.floor(Number(p.totaltokens)) || 0, was = s.nft?.id === id ? s.nft.n : 0, n = was >= 1 && was <= total ? was : ranges[0]?.[0] || Math.min(1, total);
  return { p, ranges, total, n, one: n ? await nftOf(net, id, n) : null };
}
const KINDS = (p) => (Number(p.propertyid) < 3 ? 'The token of Omnilayer itself' : p['non-fungibletoken'] ? 'NFT collection' : p.fixedissuance ? 'Fixed supply' : p.managedissuance ? 'The issuer can mint more' : 'Crowdsale');

/** Ein Token, rechts */
function token(a, me, s, id, x) {
  const { net } = me, { p } = x, f = fate(me, id), issuer = p.issuer === me.addr, held = me.data.toks.find((y) => y.id === id), t = held || { id, name: p.name || 'Property', dec: p.divisible ? 8 : 0, free: 0n, reserved: 0n, frozen: 0n, out: 0n };
  const nft = !!p['non-fungibletoken'], cap = `<p class="cap muted small">${[e(KINDS(p)), issuer && 'you are the issuer', xa(net, `token/${id}`, 'Explorer')].filter(Boolean).join(' · ')}</p>`;
  a.innerHTML = `${PT.head(nm(p.name || 'Property', 80), `#${id}`)}${nft ? '<div class="one"></div>' : `${p.data ? `<div class="shot" data-keep="${e(`omni ${net} ${id}`)}"></div>` : ''}${cap}<p class="much"><b>${e(PT.fmt(t.free, t.dec))}</b> <span class="muted">${e(['free', ...bound(t)].join(' · '))}</span></p>`}
    ${t.frozen > 0n ? '<p class="msg wait small">The issuer has frozen it on this address: it cannot be sent until that is lifted.</p>' : ''}${!nft && f && (f.busy || (f.goes && !held && Date.now() - f.at < 864e5)) ? PT.fateLine(net, f, t.name) : ''}<div class="dd"></div><div class="det"></div>`;
  if (!nft) {
    show(at(a, '.shot'), p.data);
    const l = tokenDeeds(me, s, t, x, issuer);
    PT.deeds(at(a, '.dd'), s, l);
    if (!held && !l.some(Boolean)) at(a, '.dd').innerHTML = `<p class="muted small">You have none of it, and nobody sells any here right now.${p.issuer ? ` Its issuer is ${whoHtml(net, p.issuer)}.` : ''}</p>`;
  } else nftPart(a, me, s, t, x, { issuer, cap });
  PT.fold(at(a, '.det'), s, `omni ${net} ${id}`, () => details(me, id, p, issuer), (box) => box.querySelectorAll('[data-ice]').forEach((b) => { b.onclick = () => ice(me, at(box, '.icebox'), t, b.dataset.ice, b.dataset.on !== '1'); }));
  return true;
}
/** Ist genau das schon auf dem Weg? Dann bietet der Token es bis zu seinem Block nicht noch einmal an (`once` im Log) */
const once = (me, id, k) => X.going(me.net, `omni ${id}`, me.who.n, 'once').some((w) => w.item === `omni ${id}` && w.once === k);
function tokenDeeds(me, s, t, { p, c }, issuer) {
  const managed = !!p.managedissuance, mine = me.data.mine.find((o) => o.pid === t.id), others = me.data.sells.some((o) => o.pid === t.id && o.seller !== me.addr && o.amount > 0n);
  const fuel = me.data.toks.find((y) => y.id === (testEco(t.id) ? 2 : 1))?.free > 0n;   // "Send to owners" kostet OMNI bzw. TOMNI
  const more = [...(issuer && managed ? icing(me, s, t, p) : []), issuer && !once(me, t.id, 'hand') && { k: 'hand', t: 'New issuer', draw: (el) => newIssuer(el, me, s, t) }, issuer && c?.active && !once(me, t.id, 'close') && { k: 'close', t: 'Close the sale', draw: (el) => closeSale(el, me, s, t) },
    t.free > 0n && fuel && { k: 'owners', t: 'Send to owners', draw: (el) => sendOwners(el, me, s, t) }].filter(Boolean);
  return [t.free > 0n && { k: 'send', t: 'Send', draw: (el) => sendTok(el, me, s, t) }, t.free > 0n && !mine && { k: 'sell', t: 'Sell', draw: (el) => sellTok(el, me, s, t) }, ...(mine ? offerDeeds(me, s, mine) : []),
    issuer && managed && { k: 'mint', t: Number(p.totaltokens) ? 'Mint more' : 'Mint', draw: (el) => mintMore(el, me, s, t) }, issuer && managed && t.free > 0n && { k: 'burn', t: 'Burn', draw: (el) => burn(el, me, s, t) },
    others && { k: 'buy', t: 'Buy', main: true, run: () => F.go('dex', '', (y) => { y.tab = String(t.id); }) }, !issuer && c?.active && { k: 'in', t: 'Buy in', main: !others, run: () => F.go('dex', `sale ${t.id}`) }, more.length && { k: 'more', t: 'More …', draw: (el) => PT.deeds(el, s.under?.of === t.id ? s.under : (s.under = { of: t.id, act: '' }), more, true) }];
}

function sendTok(el, me, s, t) {
  form(el, me, s, { key: 'send', of: String(t.id), id: 'osd', other: true, it: 'They arrive', plain: 'Send', html: (d) => `<div class="af"></div><div class="tf"></div>${REF(d)}`,
    fields: (_, d, changed, go) => {
      const am = PT.amount(at(el, '.af'), { id: 'osam', unit: nm(t.name), have: t.free, dec: t.dec, d, changed, next: () => to.input.focus() }), to = toField(at(el, '.tf'), me, d, { id: 'os', changed, next: go });
      return { am, to, ref: refField(el, me, d, changed) };
    },
    text: ({ am, to }) => { const r = to.target(); return `Send ${much(t, am.value())}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async ({ am, to, ref }, still) => {
      const n = am.value(), r = await to.need(still), more = await refOf(ref, still);
      return job(me, { fn: 'send', toaddress: r.address, propertyid: t.id, amount: MB.amount(n, t.dec), ...more }, { what: `Send ${much(t, n)}?`, lines: [PT.toLine(r)], log: { kind: 'token', item: `omni ${t.id}`, qty: String(n), goes: true, ...PT.toLog(r) } });
    } });
}

// ------------------------------------------------------------------ Verkaufen: ein Angebot je Adresse (Regel von Omnilayer)
// Mindestgebuehr einer Reservierung nach vByte (Nutzer 2026-12-17): eine von Legacy misst 254 bis 255 vByte
const ACCEPT_VB = 255, WINDOW = 20, LEAST = 5460n;
const minFee = async (net) => MB.amount(BigInt(Math.ceil(ACCEPT_VB * ((await KIT.level(net)).min || 1))), 8);
/** Der Preis: fuer alles oder je Stueck, das andere steht darunter (C19). `n()`: die Menge */
function priceField(el, me, t, d, n, changed, next) {
  const { net } = me, one = 10n ** BigInt(t.dec);
  const total = () => { const v = pr.value(); return d.by === 'one' ? (v * n() + one - 1n) / one : v; };
  const said = () => { const p = at(el, '.each'); try { p.textContent = d.by === 'one' ? `${money(net, total())} for all of it` : `${PT.each(pr.value(), n(), t.dec, unit(net))} each`; } catch { p.textContent = ''; } };
  let pr = null;
  const draw = () => {
    el.innerHTML = `${PT.chips([['all', 'Price for all'], ['one', 'Price each']], d.by || 'all')}<div class="pi"></div><p class="muted small each" data-still></p>`;
    pr = PT.amount(at(el, '.pi'), { id: 'ospr', label: d.by === 'one' ? `Price for one ${nm(t.name)}` : 'Price for all of it', unit: unit(net), dec: 8, d, f: 'price', changed: () => { said(); changed(); }, next });
    PT.onChip(el, (k) => {
      if (k === (d.by || 'all')) return;
      try { const all = total(); d.price = MB.amount(k === 'one' ? all * one / n() : all, 8); } catch { d.price = ''; }   // der Preis bleibt derselbe, nur anders gesagt
      d.by = k; draw(); changed();
    });
    said();
  };
  draw();
  return { total, said, focus: () => pr.input.focus() };
}
const priceOk = (net, p) => {
  if (p < LEAST) throw new Error(`At least ${money(net, LEAST)}: smaller payments are not carried.`);
  if (p > 2100000000000000n * 4n) throw new Error('This price is too large.');
};
/** Das eigene Angebot dieser Adresse, das noch auf seinen Block wartet (hoechstens eines zaehlt) */
const selling = (me) => (me.data.mine.length ? [] : X.going(me.net, 'omni ', me.who.n, 'sale').filter((w) => w.sale.addr === me.addr));
function sellTok(el, me, s, t) {
  const { net } = me, other = me.data.mine.find((o) => o.pid !== t.id);
  const [wait] = selling(me);
  if (wait && !other) { el.innerHTML = `<p class="small">Omnilayer allows one offer per address, and yours (${e(wait.sale.what)} for ${e(wait.sale.price)}) waits for its block.</p>`; return; }
  if (other) {
    el.innerHTML = `<p class="small">Omnilayer allows one offer per address, and yours is ${e(much({ name: nameNow(net, other.pid), dec: other.dec }, other.amount))} for ${e(money(net, other.price))}. Take it back first.</p><div class="row"><button type="button" class="alt sm" data-do="old">Look at it</button></div>`;
    PT.does(el, { old: () => F.go('dex', other.id) });
    return;
  }
  form(el, me, s, { key: 'sell', of: String(t.id), id: 'osl', it: 'It is for sale', plain: 'Offer', note: 'Until it is sold it cannot be sent. You can take it back at any time.',
    html: (d) => `<div class="af"></div><div class="pf"></div>${PT.extra(`<label for="oswin">Buyers pay within (blocks, 1–255)</label><input id="oswin" type="number" min="1" max="255" value="${e(d.window || WINDOW)}"><p class="muted small win"></p><div class="mf"></div>`, !!(d.window || d.minfee))}`,
    fields: (_, d, changed, go) => {
      const am = PT.amount(at(el, '.af'), { id: 'osam', unit: nm(t.name), have: t.free, dec: t.dec, d, changed: () => { pr.said(); changed(); }, next: () => pr.focus() }), pr = priceField(at(el, '.pf'), me, t, d, () => am.value(), changed, go), said = () => { at(el, '.win').textContent = KIT.blocks(Number(d.window || WINDOW) || 0, net); };
      at(el, '#oswin').oninput = (ev) => { d.window = ev.target.value; said(); changed(); };
      said();
      const fee = PT.field(at(el, '.mf'), { id: 'osmin', label: `A buyer’s network fee is at least (${unit(net)})`, hint: 'the minimum of the network', d, f: 'minfee', attrs: 'inputmode="decimal"', changed, note: 'It goes to the miners, not to you. It keeps people from reserving for almost nothing.', check: (v) => { KIT.sats(v); return ''; } });
      return { am, pr, fee };
    },
    text: ({ am, pr }) => `Offer ${much(t, am.value())} for ${money(net, pr.total())}`,
    make: async ({ am, pr, fee }, still, d) => {
      const n = am.value(), p = pr.total(), w = Number(d.window || WINDOW), least = await fee.good(still);
      priceOk(net, p);
      if (!Number.isInteger(w) || w < 1 || w > 255) throw new Error('Buyers pay within 1 to 255 blocks.');
      return job(me, { fn: 'newdexorder', propertyidforsale: t.id, amountforsale: MB.amount(n, t.dec), amountdesired: MB.amount(p, 8), paymentwindow: String(w), minacceptfee: least ? KIT.read(least) : await minFee(net) },
        { what: `Offer ${much(t, n)}?`, ok: 'Offer', lines: [['Price', money(net, p)], ['Each', PT.each(p, n, t.dec, unit(net))]], log: { kind: 'token', item: `omni ${t.id}`, qty: String(n), sale: { what: much(t, n), price: money(net, p), addr: me.addr } } });
    }, sent: () => BUY.offered('omni', net, me.who.n) });
}
/** Preis aendern und Zuruecknehmen am eigenen Angebot */
function offerDeeds(me, s, o) {
  const { net } = me, t = { id: o.pid, name: nameNow(net, o.pid), dec: o.dec }, what = much(t, o.amount), free = me.data.toks.find((x) => x.id === o.pid)?.free || 0n, log = { kind: 'token', item: `omni ${o.pid}` };
  return [o.amount > 0n && { k: 'price', t: 'Change price', draw: (el) => form(el, me, s, { key: 'price', of: o.id, id: 'ocp', it: 'The new price holds', plain: 'Change the price', html: (d) => { d.price ??= MB.amount(o.price, 8); return '<div class="pf"></div>'; },
    fields: (_, d, changed, go) => ({ pr: priceField(at(el, '.pf'), me, t, d, () => o.amount, changed, go) }), text: ({ pr }) => `Change it to ${money(net, pr.total())}`,
    make: async ({ pr }, still) => {
      const p = pr.total(), order = { propertyidforsale: o.pid, amountforsale: MB.amount(o.amount, o.dec), amountdesired: MB.amount(p, 8), paymentwindow: String(o.window), minacceptfee: String(o.minfee) };
      if (p === o.price) { if (still) return null; throw new Error('This is the price already.'); }
      priceOk(net, p);
      // Aendern verlangt, dass dieselbe Menge noch einmal frei ist (Regel von Omnilayer). Ist sie das nicht: zuruecknehmen und nach dem Block neu anbieten
      const two = free < o.amount ? [{ do: 'omni', req: { fn: 'canceldexorder', propertyidforsale: o.pid, fromaddress: me.addr } }] : [];
      return job(me, { fn: two.length ? 'newdexorder' : 'updatedexorder', ...order }, { before: two, what: `Offer ${what} for ${money(net, p)}?`, ok: 'Change it', lines: [['Until now', money(net, o.price)], ...(two.length ? [['In between', 'it is off the market until the next block']] : [])], log: { ...log, text: `New price for ${what}`, ...(two.length ? {} : { pend: { addr: me.addr, back: String(o.amount) } }) } });
    } }) },
  { k: 'back', t: 'Take back', draw: (el) => form(el, me, s, { key: 'back', of: o.id, id: 'otb', it: 'It is yours again', plain: `Take ${what} back`, text: () => `Take ${what} back`,
    make: async () => job(me, { fn: 'canceldexorder', propertyidforsale: o.pid }, { what: `Take ${what} back?`, ok: 'Take it back', warn: o.accepts.length ? 'A buyer has reserved a part already and can still pay for it.' : '', log: { ...log, text: `Take ${what} back` } }) }) }].filter(Boolean);
}

// ------------------------------------------------------------------ Als Herausgeber
const optTo = (d) => PT.extra('<div class="tf"></div>', !!d.to);
async function mintTo(to, still) { return to.input.value.trim() ? to.need(still) : null; }
function mintMore(el, me, s, t, nft = false) {
  form(el, me, s, { key: 'mint', of: String(t.id), id: 'omi', it: nft ? 'It is there' : 'They arrive', plain: nft ? 'Mint' : 'Mint more', html: (d) => `<div class="pf"></div><div class="af"></div>${optTo(d)}`,
    fields: (_, d, changed, go) => {
      if (nft && !d.amount) d.amount = '1';
      const pic = nft ? picField(at(el, '.pf'), me, d, changed) : null, am = PT.amount(at(el, '.af'), { id: 'omam', label: nft ? 'How many with this picture' : 'Amount', unit: nft ? '' : nm(t.name), dec: t.dec, d, changed, next: go });
      return { am, pic, to: toField(at(el, '.tf'), me, d, { id: 'om', label: 'To someone else', changed, next: go }) };
    },
    text: ({ am, to }) => { const r = to.target(); return `Mint ${nft ? `${KIT.fmt(am.value())} ${am.value() === 1n ? 'NFT' : 'NFTs'}` : much(t, am.value())}${r ? ` for ${PT.toName(r)}` : ''}`; },
    make: async ({ am, to }, still, d) => {
      const n = am.value(), r = await mintTo(to, still), req = { fn: 'grant', propertyid: t.id, amount: MB.amount(n, t.dec), ...(r ? { toaddress: r.address } : {}) }, o = { what: `Mint ${nft ? `${KIT.fmt(n)} ${n === 1n ? 'NFT' : 'NFTs'} of ${nm(t.name)}` : much(t, n)}?`, ok: 'Mint', lines: r ? [PT.toLine(r)] : [], log: { kind: nft ? 'nft' : 'token', item: `omni ${t.id}`, ...(r ? PT.toLog(r) : {}) } };
      return nft ? withPicture(me, req, 'grantdata', d.pic || null, o) : job(me, req, o);
    } });
}
function burn(el, me, s, t) {
  form(el, me, s, { key: 'burn', of: String(t.id), id: 'obu', it: 'They are gone', plain: 'Burn', html: (d) => `<div class="af"></div>${PT.extra('<div class="memo"></div>', !!d.memo)}`,
    fields: (_, d, changed, go) => ({ am: PT.amount(at(el, '.af'), { id: 'obam', unit: nm(t.name), have: t.free, dec: t.dec, d, changed, next: go }), memo: PT.field(at(el, '.memo'), { id: 'obme', label: 'A note with it', hint: 'optional', d, f: 'memo', changed, check: (v) => (enc(v).length > 255 ? 'At most 255 letters.' : '') }) }),
    text: ({ am }) => `Burn ${much(t, am.value())}`,
    make: async ({ am, memo }, still) => {
      const n = am.value(), m = await memo.good(still);
      return job(me, { fn: 'revoke', propertyid: t.id, amount: MB.amount(n, t.dec), ...(m ? { memo: m } : {}) }, { what: `Burn ${much(t, n)}?`, ok: 'Burn', warn: 'They are gone for good.', log: { kind: 'token', item: `omni ${t.id}`, qty: String(n), pend: { addr: me.addr, burn: String(n) } } });
    } });
}
function newIssuer(el, me, s, t) {
  form(el, me, s, { key: 'hand', of: String(t.id), id: 'ohi', plain: 'Make them the issuer', html: () => '<div class="tf"></div>', fields: (_, d, changed, go) => ({ to: toField(at(el, '.tf'), me, d, { id: 'oh', label: 'New issuer', changed, next: go }) }),
    text: ({ to }) => `Make ${PT.toName(to.target()) || 'them'} the issuer`, make: async ({ to }, still) => { const r = await to.need(still); return job(me, { fn: 'changeissuer', propertyid: t.id, toaddress: r.address }, { what: `Hand ${nm(t.name)} over?`, ok: 'Hand it over', lines: [['New issuer', PT.toLine(r)[1]]], warn: 'Only they can mint, burn and freeze from then on. You cannot take this back.', log: { kind: 'token', item: `omni ${t.id}`, once: 'hand', ...PT.toLog(r) } }); } });
}
/** Einfrieren: erst erlauben, dann einzelne Adressen; in den Details steht der Knopf direkt beim Halter (C27) */
function icing(me, s, t, p) {
  const on = !!p.freezingenabled, one = (k, title, fn, text, warn = '') => ({ k, t: title, draw: (el) => form(el, me, s, { key: k, of: String(t.id), id: 'oic', plain: title, text: () => title, note: text, make: async () => job(me, { fn, propertyid: t.id }, { what: `${title} for ${nm(t.name)}?`, ok: title, warn, log: { kind: 'token', item: `omni ${t.id}`, once: 'icing' } }) }) });
  if (once(me, t.id, 'icing')) return [];
  return on ? [{ k: 'ice', t: 'Freeze an address', draw: (el) => form(el, me, s, { key: 'ice', of: String(t.id), id: 'oif', plain: 'Freeze', note: 'Then nothing of this token can leave that address until you lift it. Who holds it stands under “Details”, each with a button.', html: () => '<div class="tf"></div>',
    fields: (_, d, changed, go) => ({ to: toField(at(el, '.tf'), me, d, { id: 'of', label: 'Address', changed, next: go }) }), text: ({ to }) => `Freeze ${PT.toName(to.target()) || 'it'}`,
    make: async ({ to }, still) => { const r = await to.need(still); return iceJob(me, t, r.address, true); } }) }, one('noice', 'Stop freezing', 'disablefreezing', 'Everyone who is frozen can move this token again at once.')]
    : [one('icing', 'Allow freezing', 'enablefreezing', 'After that you can freeze this token on single addresses. Holders see that it is possible.')];
}
const iceJob = (me, t, address, on, amount = '1') => job(me, { fn: on ? 'freeze' : 'unfreeze', propertyid: t.id, toaddress: address, amount }, { what: `${on ? 'Freeze' : 'Unfreeze'} ${nm(t.name)} on ${X.nameOf(address) || PT.short(address)}?`, ok: on ? 'Freeze' : 'Unfreeze', lines: [['Address', address]],
  warn: on ? 'All of this token on that address is frozen, not only a part.' : '', log: { kind: 'token', item: `omni ${t.id}`, addr: address } });
const ice = (me, box, t, address, on) => quick(me, box, iceJob(me, t, address, on));
function closeSale(el, me, s, t) {
  form(el, me, s, { key: 'close', of: String(t.id), id: 'ocl', plain: 'Close the sale', text: () => 'Close the sale', note: 'It ends right away, before its time. Nobody can buy in afterwards.', make: async () => job(me, { fn: 'closecrowdsale', propertyid: t.id }, { what: `Close the sale of ${nm(t.name)}?`, ok: 'Close it', warn: 'This cannot be undone.', log: { kind: 'token', item: `omni ${t.id}`, once: 'close' } }) });
}
function sendOwners(el, me, s, t) {
  form(el, me, s, { key: 'owners', of: String(t.id), id: 'oso', it: 'They arrive', plain: 'Send to all owners', html: (d) => `<div class="af"></div>${PT.extra('<div class="wf"></div>', !!d.whose)}`, note: `Everyone who holds it gets a share, by how much they hold. Omnilayer takes a small fee in ${testEco(t.id) ? 'TOMNI' : 'OMNI'} for each of them.`,
    fields: (_, d, changed, go) => ({ am: PT.amount(at(el, '.af'), { id: 'ooam', unit: nm(t.name), have: t.free, dec: t.dec, d, changed, next: go }), whose: numberField(at(el, '.wf'), me, { id: 'oow', label: 'To the holders of another token (its number)', d, f: 'whose', changed }) }),
    text: ({ am }) => `Share out ${much(t, am.value())}`,
    make: async ({ am, whose }, still) => { const n = am.value(), w = await whose.good(still); return job(me, { fn: 'sto', propertyid: t.id, amount: MB.amount(n, t.dec), ...(w ? { distributionproperty: Number(w.replace('#', '')) } : {}) }, { what: `Share out ${much(t, n)}?`, ok: 'Share it out', lines: [['To', `everyone who holds ${w ? nameNow(me.net, w.replace('#', '')) : nm(t.name)}`]], log: { kind: 'token', item: `omni ${t.id}`, qty: String(n), goes: true } }); } });
}
/** Die Nummer eines Tokens; darunter steht, wie er heisst */
const numberField = (el, me, o) => PT.field(el, { hint: 'e.g. 4', attrs: 'inputmode="numeric"', check: async (v) => { const n = Number(v.replace('#', '')); if (!Number.isInteger(n) || n < 1) return 'A whole number.'; const p = await prop(me.net, n).catch(or(null)); return p ? { ok: `${p.name} ✓` } : 'There is no token with this number.'; }, ...o });

// ------------------------------------------------------------------ NFTs: immer genau eine Nummer (Nutzer 2026-12-22)
// Omnilayer selbst laesst NFTs an dieser Boerse nicht verkaufen, nicht verbrennen und ihre Sammlung nicht weitergeben: die Knoepfe gibt es dort nicht
const OWN_MOST = 60;
function nftPart(a, me, s, t, x, { issuer, cap }) {
  const { net } = me, { p, ranges, total } = x, el = at(a, '.one'), { id } = t, mineAt = (n) => ranges.find(([b, c]) => b <= n && n <= c), own = [];
  for (const [b, c] of ranges) for (let n = b; n <= c && own.length <= OWN_MOST; n++) own.push(n);
  let turn = 0;
  const deeds = () => {
    const { n } = x, r = n && mineAt(n), f = n && fate(me, id, n), more = issuer && p.managedissuance ? icing(me, s, t, p) : [];
    PT.deeds(at(a, '.dd'), s, [r && !(f?.busy && f.goes) && { k: 'send', t: 'Send', draw: (box) => sendNfts(box, me, s, t, n, r[1]) }, r && !f?.busy && { k: 'note', t: 'Write a note', draw: (box) => writeNft(box, me, s, t, n, r[1], x.one, false) },
      issuer && { k: 'mint', t: total ? 'Mint more' : 'Mint', draw: (box) => mintMore(box, me, s, t, true) }, issuer && n && { k: 'idata', t: 'Issuer data', draw: (box) => writeNft(box, me, s, t, n, total, x.one, true) },
      more.length && { k: 'more', t: 'More …', draw: (box) => PT.deeds(box, (s.under ??= { act: '' }), more) }]);
  };
  if (!total) { el.innerHTML = `${cap}<p class="muted">None minted yet.</p>`; deeds(); return; }
  const draw = () => {
    const { n, one } = x, f = fate(me, id, n), extra = [['issuerdata', 'From the issuer'], ['holderdata', 'From the holder']].filter(([k]) => one[k]);
    el.innerHTML = `${one.grantdata ? `<div class="shot" data-keep="${e(`omni ${net} ${id} ${n} ${one.grantdata}`)}"></div>` : ''}${cap}
      <div class="inrow nav"><button type="button" class="alt sm" data-d="-1" aria-label="The one before"${n > 1 ? '' : ' disabled'}>‹</button><input id="onftn" inputmode="numeric" autocomplete="off" aria-label="Number of the NFT" value="${n}"><button type="button" class="alt sm" data-d="1" aria-label="The next one"${n < total ? '' : ' disabled'}>›</button></div>
      <p class="muted small onof" aria-live="polite">Number ${KIT.fmt(n)} of ${KIT.fmt(total)}${mineAt(n) ? ' · yours' : ''}</p>${own.length ? `<p class="small">Yours: ${own.slice(0, OWN_MOST).map((k) => `<button type="button" class="link${k === n ? ' on' : ''}" data-n="${k}">#${k}</button>`).join(' ')}${own.length > OWN_MOST ? ` <span class="muted">and more: ${e(ranges.map(RANGE).join(', '))}</span>` : ''}</p>` : ''}
      ${f && (f.busy || (f.goes && !mineAt(n) && Date.now() - f.at < 864e5)) ? PT.fateLine(net, f, `#${n}`) : ''}${mineAt(n) || !one.owner ? '' : kv([['Held by', whoHtml(net, one.owner)]])}
      ${extra.map(([k, title]) => `<h3>${title}</h3><div class="shot" data-x="${k}" data-keep="${e(`omni ${net} ${id} ${n} ${k} ${one[k]}`)}"></div>`).join('')}`;
    if (one.grantdata) show(at(el, '.shot'), one.grantdata);
    el.querySelectorAll('[data-x]').forEach((y) => { show(y, one[y.dataset.x]); });
    el.querySelectorAll('[data-d]').forEach((b) => { b.onclick = () => to(x.n + Number(b.dataset.d)); });
    el.querySelectorAll('[data-n]').forEach((b) => { b.onclick = () => to(Number(b.dataset.n)); });
    at(el, '#onftn').onchange = (ev) => to(/^\s*#?\d+\s*$/.test(ev.target.value) ? Number(ev.target.value.replace('#', '')) : NaN);
  };
  /** Zu einer anderen Nummer: das alte Bild bleibt stehen, bis das neue da ist */
  const to = async (n) => {
    const my = ++turn, line = at(el, '.onof');
    if (!Number.isInteger(n) || n < 1 || n > total) { line.textContent = `A number from 1 to ${KIT.fmt(total)}.`; return; }
    line.textContent = `Number ${KIT.fmt(n)} …`;
    try {
      const one = await nftOf(net, id, n);
      if (my !== turn || !el.isConnected) return;
      Object.assign(x, { n, one }); s.nft = { id, n };
      draw(); deeds();
    } catch (err) { if (my === turn && el.isConnected) line.textContent = KIT.say(err.message); }
  };
  draw(); deeds();
}
const seriesOf = (el, t, from, max, d, changed, say) => PT.series(el, d, { from, max, say }, changed), called = (t, a, b) => `${nm(t.name)} ${RANGE([a, b])}`;
function sendNfts(el, me, s, t, from, max) {
  form(el, me, s, { key: 'send', of: `${t.id} ${from}`, id: 'osn', it: 'It arrives', plain: 'Send', html: (d) => `<div class="tf"></div><div class="af"></div>${REF(d)}`,
    fields: (_, d, changed, go) => ({ to: toField(at(el, '.tf'), me, d, { id: 'on', changed, next: go }), last: seriesOf(at(el, '.af'), t, from, max, d, changed, `You hold ${e(RANGE([from, max]))} without a gap.`), ref: refField(el, me, d, changed) }),
    text: ({ to, last }) => { const r = to.target(); return `Send ${called(t, from, last.value())}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async ({ to, last, ref }, still) => {
      const n = last.value(), r = await to.need(still), more = await refOf(ref, still);
      return job(me, { fn: 'sendnonfungible', toaddress: r.address, propertyid: t.id, tokenstart: String(from), tokenend: String(n), ...more }, { what: `Send ${called(t, from, n)}?`, lines: [...(n > from ? [['How many', KIT.fmt(n - from + 1)]] : []), PT.toLine(r)], log: { kind: 'nft', item: `omni ${t.id}`, span: [from, n], goes: true, ...PT.toLog(r) } });
    } });
}
// Litecoin main: wo OmniLite dort anders ist als auf den Testnetzen (Feature 18 aus: tx.cpp 2269-2277), steht eine Warnung (Nutzer 2026-12-22)
const ISSUERDATA_WARN = 'On Litecoin anyone can overwrite issuer data, not only the issuer – OmniLite does not check it there. Do not rely on it.';
/** Die Notiz des Halters oder die Angaben des Herausgebers an einem NFT */
function writeNft(el, me, s, t, from, max, one, issuer) {
  const key = issuer ? 'idata' : 'note', warn = issuer && site(me.net).main ? ISSUERDATA_WARN : '', was = one?.[issuer ? 'issuerdata' : 'holderdata'] || '';
  form(el, me, s, { key, of: `${t.id} ${from}`, id: 'own', it: 'It is there', plain: 'Write it', note: issuer ? 'Only the issuer can change it. Holders see it with the NFT.' : 'It stays with the NFT when you send it on. The next holder can change it.',
    html: (d) => { d.text ??= was; return `${warn ? `<p class="msg wait small">${e(warn)}</p>` : ''}<div class="xf"></div><div class="af"></div>`; },
    fields: (_, d, changed) => ({ text: PT.field(at(el, '.xf'), { id: 'ownt', label: issuer ? `Issuer data of #${from}` : `Your note on #${from}`, rows: 2, hint: 'Text, or the number of an inscription', d, f: 'text', changed }), last: seriesOf(at(el, '.af'), t, from, max, d, changed, issuer ? `There are ${KIT.fmt(max)} so far.` : `You hold ${e(RANGE([from, max]))} without a gap.`) }),
    text: ({ text, last }) => (text.value() || !was ? `Write it on ${RANGE([from, last.value()])}` : `Take it off ${RANGE([from, last.value()])}`),
    make: async ({ text, last }, still) => {
      const v = text.value(), n = last.value();
      if (v === was && n === from) { if (still) return null; throw new Error(was ? 'This stands there already.' : 'Write something first.'); }
      return job(me, { fn: 'setnonfungibledata', propertyid: t.id, tokenstart: String(from), tokenend: String(n), issuer, data: v }, { what: `${v ? 'Write on' : 'Take the text off'} ${called(t, from, n)}?`, ok: v ? 'Write it' : 'Take it off', warn, lines: [['Text', v ? nm(v, 200) : 'none']], log: { kind: 'nft', item: `omni ${t.id}`, span: [from, n] } });
    } });
}

// ------------------------------------------------------------------ Details eines Tokens (zugeklappt)
async function details(me, id, p, issuer) {
  const { net } = me, managed = !!p.managedissuance, crowd = !p.fixedissuance && !managed && id > 2;
  const [holders, g, c] = await Promise.all([q('omni_getallbalancesforid', [id], net).catch(or([])), managed ? q('omni_getgrants', [id], net).catch(or(null)) : null, crowd ? q('omni_getcrowdsale', [id], net).catch(or(null)) : null]);
  if (c) await namesFor(net, [c.propertyiddesired]);
  const l = (Array.isArray(holders) ? holders : []).map((h) => ({ ...h, all: read8(h.balance, !!p.divisible) + read8(h.reserved, !!p.divisible) })).sort((x, y) => (x.all < y.all ? 1 : x.all > y.all ? -1 : 0)), can = issuer && managed && p.freezingenabled, dec = p.divisible ? 8 : 0;
  const url = /^https?:\/\//i.test(p.url || '') ? `<a href="${e(p.url)}" target="_blank" rel="noopener noreferrer">${e(p.url)}</a>` : e(p.url || '');
  return `${kv([['In all', e(KIT.fmt(p.totaltokens))], ['Can be split', p.divisible ? 'yes, 8 decimals' : 'no'], ['Issuer', `${whoHtml(net, p.issuer)}${issuer ? ' (you)' : ''}`], ['Category', e([p.category, p.subcategory].filter(Boolean).join(' · '))], ['Website', url], ['Freezing', managed ? (p.freezingenabled ? 'the issuer can freeze addresses' : 'off') : ''], ['Created', p.creationtxid && !/^0+$/.test(p.creationtxid) ? xa(net, `tx/${p.creationtxid}`, 'look at the transaction') : '']])}
    ${c ? `<h3>Sale</h3>${kv([['State', c.active ? 'running' : `closed${c.closedearly ? ' early' : ''}${c.maxtokens ? ', all sold' : ''}`], ['Paid with', `${e(nameNow(net, c.propertyiddesired))} #${e(c.propertyiddesired)}`], ['For one of them', `${e(KIT.fmt(c.tokensperunit))} ${e(nm(p.name))}`], ['Until', e(when(c.deadline))], ['Early bonus', Number(c.earlybonus) ? `${e(c.earlybonus)} % per week left` : ''], ['For the issuer', Number(c.percenttoissuer) ? `${e(c.percenttoissuer)} % on top` : ''], ['Raised', e(KIT.fmt(c.amountraised ?? 0))], ['Handed out', e(KIT.fmt(c.tokensissued ?? 0))]])}` : ''}
    <h3>Holders <span class="hx">${KIT.fmt(l.length)}</span></h3>${l.length ? `<div class="slist">${l.slice(0, 50).map((h) => { const ice = Number(h.frozen) > 0; return `<div><span>${whoHtml(net, h.address)}${h.address === me.addr ? ' (you)' : ''}${ice ? ' <span class="muted small">frozen</span>' : ''}</span><span>${e(PT.fmt(h.all, dec))}${can && h.address !== me.addr ? ` <button type="button" class="link" data-ice="${e(h.address)}" data-on="${ice ? 1 : 0}">${ice ? 'Unfreeze' : 'Freeze'}</button>` : ''}</span></div>`; }).join('')}</div>${l.length > 50 ? `<p class="small">${xa(net, `token/${id}`, 'All holders')}</p>` : ''}<div class="icebox"><p class="msg small"></p></div>` : '<p class="muted small">Nobody holds it.</p>'}
    ${g?.issuances?.length ? `<h3>Minted and burned</h3><div class="slist">${g.issuances.slice(-20).reverse().map((y) => `<div><span>${xa(net, `tx/${y.txid}`, y.grant ? 'Minted' : 'Burned')}</span><span>${y.grant ? `+${e(KIT.fmt(y.grant))}` : `−${e(KIT.fmt(y.revoke))}`}</span></div>`).join('')}</div>` : ''}`;
}

// ------------------------------------------------------------------ Neuer Token (C7): Name, Menge, Bild; alles andere zugeklappt
const MAKE = { fixed: 'issuancefixed', managed: 'issuancemanaged', nft: 'issuancemanaged', crowd: 'issuancecrowdsale' };
const KIND = [['fixed', 'Fixed: all of it is made now'], ['managed', 'I can mint more later'], ['nft', 'A collection of NFTs'], ['crowd', 'A sale: others get it for another token']];
function newToken(a, me, s) { a.innerHTML = `${PT.head('New token')}<div class="nt"></div>`; newForm(a, me, s); return true; }
function newForm(a, me, s) {
  const { net } = me, home = site(net).main ? '1' : '2', d0 = PT.draft(s, 'new'), kind = d0.kind || 'fixed', dec = () => (d0.whole ? 0 : 8), text = (cls, label, f, hint = '') => (d, changed) => PT.field(at(a, cls), { id: `on${f}`, label, hint, d, f, changed, check: (v) => (enc(v).length > 255 ? 'At most 255 letters.' : '') });
  const split = `<label class="chk"><input type="checkbox" id="onsplit"${d0.whole ? '' : ' checked'}> Can be split (8 decimals)</label>`;
  form(at(a, '.nt'), me, s, { key: 'new', id: 'onw', it: 'It is there', plain: 'Create it',
    note: kind === 'fixed' ? '' : kind === 'crowd' ? 'Whoever sends you the other token gets this one by itself, until the sale ends.' : 'Once its block is there, it opens here by itself and you mint the first ones.',
    html: (d) => `<div class="n1"></div>${kind === 'fixed' ? '<div class="n2"></div>' : ''}<div class="n3"></div>
      ${kind === 'crowd' ? '<div class="n4"></div><div class="n5"></div><label for="onend">The sale ends</label><input id="onend" type="datetime-local"><p class="muted small">What counts is the time in the blocks, not your clock. On testnets it can run hours ahead.</p>' : ''}
      ${PT.extra(`<label for="onkind">What kind</label><select id="onkind">${KIND.map(([k, y]) => `<option value="${k}"${k === kind ? ' selected' : ''}>${e(y)}</option>`).join('')}</select>${kind === 'nft' ? '' : split}${kind === 'crowd' ? '<div class="n6"></div><div class="n7"></div>' : ''}<div class="n8"></div><div class="n9"></div><div class="n10"></div>
        ${kind === 'crowd' ? '' : `<label for="oneco">Belongs to</label><select id="oneco"><option value="1"${(d.eco || home) === '1' ? ' selected' : ''}>the main tokens (OMNI)</option><option value="2"${(d.eco || home) === '2' ? ' selected' : ''}>the test tokens (TOMNI)</option></select>`}`, !!(d.kind || d.whole || d.cat || d.sub || d.url || d.eco))}`,
    fields: (_, d, changed, go) => {
      const x = { name: PT.field(at(a, '.n1'), { id: 'onname', label: 'Name', hint: 'e.g. Quantum', d, f: 'name', empty: 'It needs a name.', changed, next: () => x.am?.input.focus(), check: (v) => (enc(v).length > 255 ? 'At most 255 letters.' : '') }) };
      const amounts = () => {
        if (kind === 'fixed') x.am = PT.amount(at(a, '.n2'), { id: 'onam', label: 'How many', dec: dec(), d, changed, next: go });
        if (kind === 'crowd') x.per = PT.amount(at(a, '.n5'), { id: 'onper', label: 'How many they get for one', dec: dec(), d, f: 'per', changed });
      };
      amounts();
      picField(at(a, '.n3'), me, d, changed);
      if (kind === 'crowd') {
        x.want = numberField(at(a, '.n4'), me, { id: 'onwant', label: 'They pay with (number of the token)', d, f: 'want', empty: 'Which token do they pay with?', changed });
        const whole = (v) => (/^\d+$/.test(v) && Number(v) <= 255 ? '' : 'A whole number from 0 to 255.');
        x.early = PT.field(at(a, '.n6'), { id: 'onearly', label: 'Early bonus (% per week left)', hint: '0', d, f: 'early', attrs: 'inputmode="numeric"', changed, check: whole });
        x.cut = PT.field(at(a, '.n7'), { id: 'oncut', label: 'For you on top (%)', hint: '0', d, f: 'cut', attrs: 'inputmode="numeric"', changed, check: whole });
        const end = at(a, '#onend');
        end.value = d.end || '';
        end.oninput = () => { d.end = end.value; changed(); };
      }
      x.cat = text('.n8', 'Category', 'cat')(d, changed); x.sub = text('.n9', 'Subcategory', 'sub')(d, changed); x.url = text('.n10', 'Website', 'url', 'https://…')(d, changed);
      at(a, '#onkind').onchange = (ev) => { d.kind = ev.target.value; newForm(a, me, s); };
      const c = at(a, '#onsplit'), eco = at(a, '#oneco');
      if (eco) eco.onchange = () => { d.eco = eco.value; changed(); };
      if (c) c.onchange = () => { d.whole = !c.checked; amounts(); changed(); };
      return x;
    },
    text: ({ name }) => `Create ${nm(name.value()) || 'it'}`,
    make: async (x, still, d) => {
      const name = await x.name.good(still), eco = Number(d.eco || home), req = { fn: MAKE[kind], ecosystem: eco, type: kind === 'nft' ? 5 : d.whole ? 1 : 2, previousid: 0, category: await x.cat.good(still), subcategory: await x.sub.good(still), name, url: await x.url.good(still) }, lines = [['Name', name]];
      if (kind === 'fixed') { const n = x.am.value(); req.amount = MB.amount(n, dec()); lines.push(['Amount', `${PT.fmt(n, dec())}, never more`]); } else if (kind !== 'crowd') lines.push(['Amount', 'none yet, you mint them']);
      if (kind === 'crowd') {
        const want = Number((await x.want.good(still)).replace('#', '')), per = x.per.value(), end = Math.floor(new Date(d.end || '').getTime() / 1000);
        if (!(end > Date.now() / 1000)) throw new Error('When does the sale end? Choose a time that is still to come.');
        // beide gehoeren zu derselben Art, haupt oder test: das legt der Token fest, mit dem bezahlt wird
        Object.assign(req, { ecosystem: testEco(want) ? 2 : 1, propertyiddesired: want, tokensperunit: MB.amount(per, dec()), deadline: end, earlybonus: Number(await x.early.good(still) || 0), issuerpercentage: Number(await x.cut.good(still) || 0) });
        lines.push(['Paid with', `${nameNow(net, want)} #${want}`], ['For one of them', `${PT.fmt(per, dec())} ${nm(name)}`], ['Until', when(end)]);
      }
      return withPicture(me, req, 'data', d.pic || null, { what: `Create ${nm(name, 40)}?`, ok: 'Create it', lines, name, log: { kind: 'token', text: `Create ${nm(name, 40)}`, item: 'omni new', fresh: nm(name, 40) } });
    },
    sent: (r, w) => { me.made = { name: w.name, had: me.data.own.map((p) => p.id), mint: ['managed', 'nft'].includes(kind) }; } });
}

// ------------------------------------------------------------------ Alles schicken, Daten schicken
/** Litecoin main: "Send all" bewegt bei NFTs nur das Guthaben, die Nummern bleiben beim Absender (OmniLite tx.cpp 1192-1241, kein
 *  MoveNonFungibleTokens). Nur eine Warnung, keine Sperre (Nutzer 2026-12-22) */
async function nftWarning(me) {
  const what = '“Send all” moves only their balance: the numbers stay with this address, and balance and numbers no longer match. Send NFTs one by one instead.', held = await q('omni_getnonfungibletokens', [me.addr], me.net).catch(() => null);
  return !Array.isArray(held) ? `If this address holds NFTs: ${what}` : held.length ? `This address holds NFTs (${held.map((x) => `#${x.propertyid}`).join(', ')}). ${what}` : '';
}
function sendAll(a, me, s) {
  const has = me.data.toks.filter((t) => t.free > 0n), of = (k) => has.filter((t) => testEco(t.id) === (k === '2')), both = of('1').length && of('2').length;
  if (!has.length) return false;
  a.innerHTML = `${PT.head('Send all tokens')}<div class="sa"></div>`;
  const eco = (d) => (both ? d.eco || '1' : of('2').length ? '2' : '1'), list = (d) => of(eco(d));
  form(at(a, '.sa'), me, s, { key: 'all', id: 'osa', other: true, it: 'They arrive', plain: 'Send all', note: `Only tokens are sent, no ${unit(me.net)}.`,
    html: (d) => `${both ? `<label for="osaeco">Which ones</label><select id="osaeco"><option value="1">the main tokens</option><option value="2"${d.eco === '2' ? ' selected' : ''}>the test tokens</option></select>` : ''}<div class="slist sal"></div><div class="tf"></div>${REF(d)}`,
    fields: (_, d, changed, go) => {
      const draw = () => { at(a, '.sal').innerHTML = list(d).map((t) => `<div><span>${e(nm(t.name, 60))} <span class="muted small">#${t.id}</span></span><span>${e(PT.fmt(t.free, t.dec))}</span></div>`).join(''); }, sel = at(a, '#osaeco');
      draw();
      if (sel) sel.onchange = () => { d.eco = sel.value; draw(); changed(); };
      return { to: toField(at(a, '.tf'), me, d, { id: 'oa', changed, next: go }), ref: refField(a, me, d, changed) };
    },
    text: ({ to }) => { const r = to.target(); return `Send all${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async ({ to, ref }, still, d) => {
      const r = await to.need(still), l = list(d), more = await refOf(ref, still);
      return job(me, { fn: 'sendall', toaddress: r.address, ecosystem: Number(eco(d)), ...more }, { what: `Send ${l.length === 1 ? 'your token' : `all ${l.length} tokens`}?`, lines: [['Tokens', l.map((t) => much(t, t.free)).join(', ')], PT.toLine(r)], warn: site(me.net).main ? await nftWarning(me) : '', log: { kind: 'token', text: `All tokens: ${l.length}`, item: 'omni all', pend: { addr: me.addr, all: l.map((t) => t.id) }, ...PT.toLog(r) } });
    } });
  return true;
}
const hexOf = (t) => [...enc(t)].map((b) => b.toString(16).padStart(2, '0')).join('');
function sendData(a, me, s) {
  a.innerHTML = `${PT.head('Send data')}<div class="sd"></div>`;
  form(at(a, '.sd'), me, s, { key: 'data', id: 'osda', it: 'It is there', plain: 'Write it to the chain', note: 'It stays on the chain for ever, and everyone can read it. No tokens move.',
    html: (d) => `<div class="xf"></div><label class="chk"><input type="checkbox" id="oshex"${d.hex ? ' checked' : ''}> This is hex already</label>${optTo(d)}`,
    fields: (_, d, changed, go) => {
      const text = PT.field(at(a, '.xf'), { id: 'osdt', label: 'What to write', rows: 4, hint: 'A note, or the hash of a document as proof that it exists today', d, f: 'text', empty: 'Write something first.', changed, check: (v) => (d.hex && !/^([0-9a-f]{2})+$/i.test(v.replace(/\s/g, '')) ? 'Hex has only 0–9 and a–f, always two of them together.' : '') });
      at(a, '#oshex').onchange = (ev) => { d.hex = ev.target.checked; text.look(0); changed(); };
      return { text, to: toField(at(a, '.tf'), me, d, { id: 'od', label: 'To someone', changed, next: go }) };
    },
    text: ({ to }) => { const r = to.target(); return r ? `Send it to ${PT.toName(r)}` : 'Write it to the chain'; },
    make: async ({ text, to }, still, d) => {
      const v = await text.good(still), r = await mintTo(to, still), hex = d.hex ? v.replace(/\s/g, '').toLowerCase() : hexOf(v);
      return job(me, { fn: 'anydata', data: hex, ...(r ? { toaddress: r.address } : {}) }, { what: r ? 'Send this data?' : 'Write this to the chain?', lines: [[d.hex ? 'Hex' : 'Text', nm(v, 200)], ['Size', PT.size(hex.length / 2)], ...(r ? [PT.toLine(r)] : [])], log: { kind: 'other', text: `Data: ${nm(v, 40)}`, item: 'omni data', ...(r ? PT.toLog(r) : {}) } });
    } });
  return true;
}

// ------------------------------------------------------------------ Boerse: Angebote gegen Coins und laufende Verkaeufe (C20)
const sales = new Map();   // Kette -> {at, list}
/** Token, die gerade gegen einen anderen Token verkauft werden */
async function salesOn(net) {
  const x = sales.get(net);
  if (x && Date.now() - x.at < 60e3) return x.list;
  const list = (await q('omni_getactivecrowdsales', [], net) || []).map((c) => ({ id: Number(c.propertyid), name: c.name || '', issuer: c.issuer, want: Number(c.propertyiddesired), per: String(c.tokensperunit), end: Number(c.deadline), early: Number(c.earlybonus) || 0 }));
  sales.set(net, { at: Date.now(), list });
  return list;
}
async function market(v, a) {
  const me = here(), { net, addr } = me, s = spot('dex'), d = await load(me), run = (await salesOn(net).catch(() => [])).filter((c) => c.issuer !== addr), all = d.sells.filter((o) => o.seller !== addr && (o.amount > 0n || o.accepts.length)), mine = d.mine[0], [wait] = selling(me), asked = new Set(BUY.waiting('omni', net, me.who.n).map((w) => w.all));
  await namesFor(net, [...all.map((o) => o.pid), ...run.flatMap((c) => [c.id, c.want])]);
  const name = (o, n = o.amount) => much({ name: nameNow(net, o.pid), dec: o.dec }, n), one = (o) => PT.each(o.price, o.amount, o.dec, unit(net)), held = d.mine.flatMap((o) => o.accepts.map((x) => ({ o, x, key: `res ${x.buyer} ${x.block}` })));
  const ids = [...all.reduce((m, o) => m.set(o.pid, (m.get(o.pid) || 0) + 1), new Map())].sort((x, y) => y[1] - x[1] || x[0] - y[0]);
  if (s.tab && !ids.some(([k]) => String(k) === s.tab)) ids.push([Number(s.tab), 0]);
  v.innerHTML = `${buysOf(me)}${held.length ? `<h2>Reserved by buyers</h2><div class="plist">${held.map(({ o, x, key }) => PT.offer({ key, what: name(o, x.amount), thumb: thumbOf(net, o.pid), total: money(net, x.due), time: `${KIT.blocks(x.left, net)} left` })).join('')}</div>` : ''}
    <h2>${mine || wait ? 'Your offer' : 'Market'} <span class="hx">${e(ST.nameOf(net))}</span></h2><div class="plist">${mine ? PT.offer({ key: mine.id, what: name(mine), thumb: thumbOf(net, mine.pid), each: one(mine), total: money(net, mine.price), time: mine.accepts.length ? 'a part is reserved' : '', button: fate(me, mine.pid)?.busy ? '<span class="small going">sending …</span>' : '', href: href(net, `tx/${mine.id}`) }) : wait ? PT.coming(wait.sale.what, { note: `for ${wait.sale.price} · sending …` }) : PT.plus('New offer', 'Sell a token')}</div>
    ${run.length ? `<h2>Running sales</h2><div class="plist">${run.map((c) => PT.offer({ key: `sale ${c.id}`, what: nm(c.name || nameNow(net, c.id)), thumb: thumbOf(net, c.id), name: `${KIT.fmt(c.per)} for 1 ${nm(nameNow(net, c.want))}`, total: `until ${when(c.end)}`, button: `<button type="button" class="sm" data-to="sale ${c.id}">Buy in</button>`, href: href(net, `token/${c.id}`) })).join('')}</div>` : ''}
    <h2>All offers</h2>${ids.length > 1 || s.tab ? PT.chips([['', `All · ${KIT.fmt(all.length)}`], ...ids.slice(0, 30).map(([k, n]) => [String(k), `${nm(nameNow(net, k), 18)} · ${n}`])], s.tab || '', 'omni') : ''}<div class="plist all"></div><div class="mo"></div>`;
  let go = null;
  const list = () => {
    // je Token das guenstigste Stueck zuerst; was ganz reserviert ist, steht hinten
    const order = new Map(ids.map(([k], i) => [k, i])), l = all.filter((o) => !s.tab || String(o.pid) === s.tab).sort((x, y) => (x.amount === 0n) - (y.amount === 0n) || order.get(x.pid) - order.get(y.pid) || PT.cheapest(x, y)), most = 50 + (s.more || 0);
    at(v, '.all').innerHTML = l.slice(0, most).map((o) => PT.offer({ key: o.id, what: o.amount ? name(o) : nameNow(net, o.pid), thumb: thumbOf(net, o.pid), name: `#${o.pid}`, each: o.amount ? one(o) : '', total: o.amount ? money(net, o.price) : '', href: href(net, `tx/${o.id}`),
      button: asked.has(o.id) ? ASKED : o.amount ? `<button type="button" class="sm" data-to="${e(o.id)}">Buy</button>` : '<span class="muted small">reserved</span>' })).join('') || PT.empty(s.tab ? `Nobody else offers ${nameNow(net, s.tab)} right now.` : 'Nobody else offers anything on this chain right now.', mine || wait ? '' : 'Sell something', 'sell');
    PT.does(at(v, '.all'), { sell: () => go('') });
    at(v, '.mo').innerHTML = l.length > most ? PT.MORE : '';
    PT.more(at(v, '.mo'), s, 50, list);
    thumbs(v, net);
    toButtons(v, (k) => go(k));
    go?.mark();
  };
  list();
  PT.onChip(v, (k) => { s.tab = k; s.more = 0; list(); });
  go = await PT.picks(v, a, s, (k) => {
    if (!k) {
      if (mine) { s.sel = mine.id; return offerView(a, me, s, mine); }
      if (wait) { a.innerHTML = `${PT.head(wait.sale.what, 'your offer')}${kv([['Price', e(wait.sale.price)]])}<p class="msg wait small" data-fact>On its way: it is for sale with the ${e(KIT.nextBlock(net))}.</p>`; return true; }
      return newOffer(a, me);
    }
    if (k.startsWith('buy ')) return buying(a, me, k);
    if (k.startsWith('sale ')) { const c = run.find((x) => `sale ${x.id}` === k); return c ? buyIn(a, me, s, c) : false; }
    if (k.startsWith('res ')) {
      const y = held.find((x) => x.key === k);
      if (!y) return false;
      a.innerHTML = `${PT.head(name(y.o, y.x.amount), 'reserved')}${kv([['Price', e(money(net, y.x.due))], ['Buyer', whoHtml(net, y.x.buyer)], ['Time to pay', e(KIT.blocks(y.x.left, net))]])}<p class="muted small">Nothing to do for you. When the payment is in a block, the coins are yours and you see it at the top. If the time runs out, it is for sale again.</p>`;
      return true;
    }
    const o = d.sells.find((x) => x.id === k);
    return !o ? PT.lost(a, s, k, 'Offer', 'This offer is gone: someone bought it, or its seller took it back.') : o.seller === addr ? offerView(a, me, s, o) : buyForm(a, me, s, o);
  });
  toButtons(v, go);
  return go;
}
const shotOf = (net, pid) => (kn(net, pid)?.data ? `<div class="shot" data-keep="${e(`omni ${net} ${pid}`)}"></div>` : ''), fillShot = (a, net, pid) => { const el = at(a, '.shot'); if (el) show(el, kn(net, pid).data); };
function offerView(a, me, s, o) {
  const { net } = me, t = { name: nameNow(net, o.pid), dec: o.dec }, f = fate(me, o.pid);
  a.innerHTML = `${PT.head(much(t, o.amount), 'your offer')}${shotOf(net, o.pid)}${kv([['Price', e(money(net, o.price))], ['Each', o.amount ? e(PT.each(o.price, o.amount, o.dec, unit(net))) : ''], ['Buyers pay within', e(KIT.blocks(o.window, net))], ['Their network fee', Number(o.minfee) ? `at least ${e(KIT.fmt(o.minfee))} ${e(unit(net))}` : '']])}${f?.busy ? PT.fateLine(net, f) : ''}<div class="dd"></div>`;
  fillShot(a, net, o.pid);
  if (!f?.busy) PT.deeds(at(a, '.dd'), s, offerDeeds(me, s, o));
  return true;
}
/** "New offer": was man frei hat; ein Klick fuehrt zum Verkaufen dort */
function newOffer(a, me) {
  const l = me.data.toks.filter((t) => t.free > 0n && !kn(me.net, t.id)?.nft);
  a.innerHTML = `${PT.head('New offer')}${l.length ? `<p>What do you want to sell?</p><div class="plist">${l.slice(0, 60).map((t) => `<button type="button" class="pick" data-t="${t.id}"><span class="pw"><b>${e(much(t, t.free))}</b><small>#${t.id}</small></span><span aria-hidden="true">›</span></button>`).join('')}</div>` : PT.empty('You have nothing free to sell on this address.', 'New token', 'tok')}`;
  a.querySelectorAll('[data-t]').forEach((b) => { b.onclick = () => F.go('tok', b.dataset.t, (y) => { y.act = 'sell'; }); });
  PT.does(a, { tok: () => F.go('tok') });
  return true;
}
/** Kaufen: eine Karte fuer Reservierung und Zahlung (buy.js zahlt nach dem Block) */
function buyForm(a, me, s, o) {
  const { net } = me, t = { id: o.pid, name: nameNow(net, o.pid), dec: o.dec }, x = site(net).exodus?.sats || 0, high = read8(o.minfee, true), risk = [o.window < 10 && `There are only ${o.window} blocks to pay. If the payment comes too late, the coins are gone and you get nothing.`, high > 1000000n && `The seller asks for a network fee of at least ${money(net, high)} just to reserve.`].filter(Boolean);
  a.innerHTML = `${PT.head(o.amount ? much(t, o.amount) : nm(t.name, 60), `#${o.pid}`)}${shotOf(net, o.pid)}${kv([['Each', o.amount ? e(PT.each(o.price, o.amount, o.dec, unit(net))) : ''], ['Seller', whoHtml(net, o.seller)], ['Time to pay', e(KIT.blocks(o.window, net))]])}<div class="bf"></div>`;
  fillShot(a, net, o.pid);
  if (BUY.waiting('omni', net, me.who.n).some((w) => w.all === o.id)) { at(a, '.bf').innerHTML = '<p class="msg wait small">You are buying it: the reservation waits for its block.</p>'; return true; }
  if (!o.amount) { at(a, '.bf').innerHTML = '<p class="msg wait small">Other buyers have reserved all of it. If they do not pay in time, it is for sale again.</p>'; return true; }
  const cost = (am) => MB.priceOf(am.value(), o.price, o.amount);
  form(at(a, '.bf'), me, s, { key: 'buy', of: o.id, id: 'oby', it: 'It is reserved for you', plain: 'Buy', note: 'First it is reserved for you. After that block this page pays by itself, once and never more than you confirm.',
    html: (d) => { d.amount ??= MB.amount(o.amount, o.dec); return `<div class="af"></div><p class="pay" data-still></p>${risk.length ? `<p class="msg wait small">${e(risk.join(' '))}</p><label class="chk"><input type="checkbox" id="obyok"${d.ok ? ' checked' : ''}> I want it anyway</label>` : ''}`; },
    need: ({ am }) => Number(cost(am)) + 2 * usual(net) + x + Number(high),
    fields: (_, d, changed, go) => {
      const said = () => { let y = ''; try { y = `You pay ${money(net, cost(am))}`; } catch { /* der Knopf sagt es */ } at(a, '.pay').textContent = y; }, am = PT.amount(at(a, '.af'), { id: 'obyam', unit: nm(t.name), have: o.amount, dec: o.dec, d, changed: () => { said(); changed(); }, next: go }), ok = at(a, '#obyok');
      if (ok) ok.onchange = () => { d.ok = ok.checked; changed(); };
      said();
      return { am };
    },
    text: ({ am }) => `Buy ${much(t, am.value())} for ${money(net, cost(am))}`,
    make: async ({ am }, still, d) => {
      const n = am.value(), p = cost(am), what = much(t, n);
      if (p < LEAST) throw new Error(`That costs ${money(net, p)}, less than the smallest payment ${ST.nameOf(net)} carries (${money(net, LEAST)}). Take more.`);
      if (risk.length && !d.ok) { if (still) return null; throw new Error('Please read the warning and tick the box first.'); }
      if (!still) { const now = (await offersOn(net)).find((y) => y.id === o.id); if (!now || now.amount < n) throw new Error('Someone else was faster: this much is no longer for sale.'); }
      const j = job(me, { fn: 'dexaccept', toaddress: o.seller, propertyid: o.pid, amount: MB.amount(n, o.dec), override: !!risk.length }, { what: `Buy ${what}?`, ok: 'Buy', lines: [['Price', money(net, p)], ['Seller', o.seller], ['How', 'reserved now, paid by this page after the next block'], ...(x ? [['Also', `${money(net, x)} go to the Exodus address with the payment, as Omnilayer asks`]] : [])], warn: risk, log: { kind: 'token', text: `Reserve ${what}`, item: `omni buy ${o.id}`, mute: true } });
      return { ...j, steps: [{ ...j.steps[0], id: 'acc' }, { do: 'omni', req: { fn: 'dexpay', fromaddress: me.addr, toaddress: o.seller, propertyid: o.pid, amount: MB.amount(p, 8) }, pay: [{ to: o.seller, value: Number(p) }] }], first: 1, p, named: what, whole: n === o.amount };
    },
    sent: (r, w, f) => {
      BUY.begin({ proto: 'omni', net, n: me.who.n, id: r.ids.acc, what: w.named, seller: o.seller, pid: o.pid, addr: me.addr, due: w.p, fee: r.then.fee, ...(f.own ? { rate: f.rate, own: true } : {}), item: `omni ${o.pid}`, all: w.whole ? o.id : '' });
      s.sel = '';
    } });
  return true;
}
/** Bei einem laufenden Verkauf mitmachen: den gewuenschten Token an seinen Herausgeber schicken, mehr ist es nicht */
function buyIn(a, me, s, c) {
  const { net } = me, w = me.data.toks.find((t) => t.id === c.want) || { id: c.want, name: nameNow(net, c.want), dec: kn(net, c.want)?.dec || 0, free: 0n }, name = nm(c.name || nameNow(net, c.id));
  const gets = (n) => { const k = Number(MB.amount(n, w.dec)) * Number(c.per) * (1 + Math.max(0, c.end - Date.now() / 1000) / 604800 * c.early / 100); return `about ${KIT.fmt(kn(net, c.id)?.dec ? k.toFixed(8) : String(Math.floor(k)))} ${name}`; };
  const sent = X.going(net, `omni ${w.id}`, me.who.n, 'into').filter((x) => x.into === c.id).map((x) => PT.fateLine(net, { busy: true, text: x.text })).join('');
  a.innerHTML = `${PT.head(name, `#${c.id}`)}${shotOf(net, c.id)}${kv([['For 1 '.concat(nm(w.name)), `${e(KIT.fmt(c.per))} ${e(name)}`], ['Early bonus', c.early ? `${c.early} % per week left` : ''], ['Until', e(when(c.end))], ['Issuer', whoHtml(net, c.issuer)]])}${sent}<div class="bf"></div>`;
  fillShot(a, net, c.id);
  if (!w.free) { at(a, '.bf').innerHTML = `<p class="small">You need ${e(nm(w.name))} (#${w.id}) to buy in, and this address has none free.</p>`; return true; }
  form(at(a, '.bf'), me, s, { key: 'in', of: String(c.id), id: 'obi', other: true, it: 'They arrive', plain: 'Buy in', html: () => '<div class="af"></div><p class="pay" data-still></p>',
    fields: (_, d, changed, go) => { const said = () => { let y = ''; try { y = `You get ${gets(am.value())}`; } catch { /* der Knopf sagt es */ } at(a, '.pay').textContent = y; }, am = PT.amount(at(a, '.af'), { id: 'obiam', label: 'You give', unit: nm(w.name), have: w.free, dec: w.dec, d, changed: () => { said(); changed(); }, next: go }); said(); return { am }; },
    text: ({ am }) => `Buy in with ${much(w, am.value())}`,
    make: async ({ am }) => { const n = am.value(); return job(me, { fn: 'send', toaddress: c.issuer, propertyid: w.id, amount: MB.amount(n, w.dec) }, { what: `Buy ${name} with ${much(w, n)}?`, ok: 'Buy in', lines: [['You get', gets(n)], ['Goes to', `the issuer (${c.issuer})`]], log: { kind: 'token', item: `omni ${w.id}`, qty: String(n), addr: c.issuer, into: c.id } }); } });
  return true;
}

// ------------------------------------------------------------------ Der Kauf hinter der Karte (buy.js)
// Reservierungen, die schon bezahlt sind: eine zweite Zahlung waere verloren (LW1). Dieser Browser merkt es sich verschluesselt, und vor jeder Zahlung
// sieht die Box bei den wartenden Transaktionen nach (/api/paying): so weiss es auch ein zweites Geraet. Der Merker: {at, txid, sats, sure}
const PAID = 'omnipaid', paidName = (net, buyer, o, acc) => [net, buyer, o.seller, o.pid, acc.block].join(' ');
function mark(name, v) {
  KIT.marks.set(PAID, name, v && { at: Date.now(), ...v });
  for (const [k, m] of KIT.marks.all(PAID)) if (Date.now() - m.at > 30 * 864e5) KIT.marks.set(PAID, k, null);
}
/** Wartet eine Zahlung fuer diese Reservierung schon auf ihren Block? Wirft, wenn der Knoten nicht antwortet */
async function waits(net, buyer, o, acc) {
  const name = paidName(net, buyer, o, acc), m = KIT.marks.get(PAID, name), r = await X.api('/api/paying', { chain: net, from: buyer, to: o.seller });
  if (r.txid) { if (m?.txid !== r.txid) mark(name, { txid: r.txid, sats: String(r.sats), sure: true }); return true; }
  if (!m) return false;
  if (Date.now() - m.at < (m.txid ? 60e3 : 600e3)) return true;
  const t = m.txid && await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${m.txid}`);
  if (t && (t.known ? t.height == null : !t.sure)) return true;
  // sie ging nie hinaus, oder sie steht im Block und hat nicht alles bezahlt: hat Omnilayer den Block gelesen, zaehlt der offene Rest
  if (t?.known && (Number((await q('omni_getinfo', [], net)).block) || 0) < t.height) return true;
  mark(name, null);
  return false;
}
/** Was an den eigenen Angeboten gerade reserviert ist */
const tradesOf = (net, h, mine) => ({ height: h, offers: mine.length, res: mine.flatMap((o) => o.accepts.map((x) => ({ id: `${net} ${o.pid} ${x.buyer}`, what: much({ name: nameNow(net, o.pid), dec: o.dec }, x.amount), price: String(x.due), left: x.left }))) });
BUY.way('omni', {
  /** Der Kauf nennt die Adresse, die reserviert hat; wer verkauft, kann es von beiden getan haben */
  addr: (d, by) => d.addr || BOTH.map((t) => addrsOf(d.net, by)?.[t]).join(' '),
  async find(net, me, d) { const o = (await offersOn(net)).find((x) => x.pid === d.pid && x.seller === d.seller), acc = o?.accepts.find((x) => x.buyer === me); return acc ? { due: acc.due, left: acc.left, o, acc } : null; },
  waits: (net, me, d, x) => waits(net, me, x.o, x.acc),
  mark: (d, x, v) => mark(paidName(d.net, d.addr, x.o, x.acc), v && { sats: String(x.acc.due), ...v }),
  /** Genau der offene Betrag, in einer Transaktion */
  steps: (d, x) => [{ do: 'omni', req: { fn: 'dexpay', fromaddress: d.addr, toaddress: d.seller, propertyid: d.pid, amount: x.acc.pay }, pay: [{ to: d.seller, value: Number(x.acc.due) }] }],
  height: async (net) => Number((await q('omni_getinfo', [], net)).block) || 0,
  async trades(net, me) {
    const l = (await offersOn(net)).filter((o) => me.split(' ').includes(o.seller)), h = Number((await q('omni_getinfo', [], net)).block) || 0;
    await namesFor(net, l.map((o) => o.pid));
    return tradesOf(net, h, l);
  },
  /** Verkauft seit Block `since`, das Aelteste zuerst */
  async sales(net, me, since) {
    const out = [];
    for (const addr of me.split(' ')) for (const t of await q('omni_listtransactions', [addr, 100, 0, since + 1, 999999999], net).catch(or([]))) for (const x of t.purchases || []) if (t.confirmations > 0 && x.referenceaddress === addr && x.valid !== false) out.push({ t, x });
    await namesFor(net, out.map(({ x }) => x.propertyid));
    return out.sort((y, z) => y.t.block - z.t.block).map(({ t, x }) => { const div = String(x.amountbought).includes('.'); return { id: `${net} ${x.propertyid} ${t.sendingaddress}`, what: much({ name: nameNow(net, x.propertyid), dec: div ? 8 : 0 }, read8(x.amountbought, div)), price: String(read8(x.amountpaid, true)) }; });
  },
});

// ------------------------------------------------------------------ Verlauf in einfachen Worten (C24)
/** Eine Transaktion aus der Sicht dieser Adresse -> {t: was geschah, num: Menge, mit Vorzeichen nur, wo sich das Guthaben aendert, oder die Nummern der NFTs, pid, who: der andere, how: "to", "from"} */
export function told(t, addr) {
  const out = t.sendingaddress === addr, ref = t.referenceaddress || '', self = out && (!ref || ref === addr), ty = t.type_int, amt = t.amount == null ? '' : KIT.fmt(t.amount), pid = Number(t.propertyid) || 0, buys = t.purchases, nfts = t.tokenstart != null ? RANGE([Number(t.tokenstart), Number(t.tokenend)]) : '';
  const l = (what, sign = '', who = '', how = '', num = nfts || amt) => ({ t: what, num: num && sign !== null ? `${num === nfts ? '' : sign}${num}` : '', pid, who, how });
  if (buys) { const x = buys.find((y) => out || y.referenceaddress === addr) || buys[0] || {}; return { ...l(out ? 'Bought' : 'Sold', out ? '+' : '−', out ? x.referenceaddress : t.sendingaddress, out ? 'from' : 'to', KIT.fmt(x.amountbought ?? 0)), pid: Number(x.propertyid) || 0, paid: x.amountpaid }; }
  if (t.purchasedpropertyid != null) {   // Einkauf in einen Verkauf: der eine bekommt die neuen Token, der andere das, womit bezahlt wurde
    const got = [t.purchasedtokens, Number(t.purchasedpropertyid)];
    return out ? { ...l('Bought', '+', ref, 'from', KIT.fmt(got[0])), pid: got[1], also: ['Paid with', amt, pid] } : { ...l('Your sale brought in', '+', t.sendingaddress, 'from'), also: ['They got', ...got] };
  }
  if (ty === 20) { const want = t.litecoindesired ?? t.bitcoindesired; return { ...l({ update: 'Changed the offer of', cancel: 'Took back' }[t.action] || 'Offered', t.action === 'cancel' ? null : ''), ...(t.action === 'cancel' ? {} : { paid: want }) }; }
  if (ty === 22) return out ? l('Reserved', '', ref, 'from') : l('A buyer reserved', '', t.sendingaddress, 'by');
  if ([50, 51, 54].includes(ty)) return l('Created', Number(t.amount) > 0 ? '+' : null);
  if (ty === 55) return self ? l('Minted', '+') : out ? l('Minted', '', ref, 'to') : l('Got newly minted', '+', t.sendingaddress, 'by');
  if (ty === 56) return l('Burned', '−');
  if (ty === 4) return out ? l('Sent all tokens', null, ref, 'to') : l('Got all tokens of someone', null, t.sendingaddress, 'from');
  if (ty === 3) return out ? l('Shared out', '−') : l('Got a share of', null, t.sendingaddress, 'from');
  if (ty === 0 || ty === 5) return self ? l('Sent yourself') : out ? l('Sent', '−', ref, 'to') : l('Received', '+', t.sendingaddress, 'from');
  const other = { 53: 'Closed the sale of', 71: 'Allowed freezing of', 72: 'Ended freezing of', 200: out ? 'Wrote data' : 'Got data', 201: 'Wrote on' }[ty];
  if (other) return l(other, ty === 201 ? '' : null, self ? '' : out ? ref : t.sendingaddress, out ? 'to' : 'from');
  if (ty === 70) return out ? l('Handed over', null, ref, 'to') : l('Became the issuer of', null, t.sendingaddress, 'from');
  if (ty === 185 || ty === 186) return l(ty === 185 ? 'Froze' : 'Unfroze', null, ref, 'at');
  return l(t.type || `Type ${ty}`, '', self ? '' : out ? ref : t.sendingaddress, out ? 'to' : 'from');
}
const PAGE = 50;
async function history(v, a) {
  const me = here(), { net, addr } = me, s = spot('hist'), most = PAGE + (s.more || 0), l = await q('omni_listtransactions', [addr, most + 1, 0, 0, 999999999], net), list = (Array.isArray(l) ? l : []).slice(0, most).map((t) => ({ t, x: told(t, addr) }));
  await namesFor(net, list.flatMap(({ x }) => [x.pid, x.also?.[2]]).filter(Boolean));
  const name = (x) => (x.pid ? nm(nameNow(net, x.pid)) : ''), pics = list.some(({ x }) => x.pid && thumbOf(net, x.pid));
  const state = (t) => (!t.confirmations ? '<span class="going">on its way</span>' : t.valid === false ? `<span class="nope">did not count: ${e(t.invalidreason || 'no reason given')}</span>` : '');
  v.innerHTML = `<h2>History <span class="hx asis">${e(PT.short(addr))}</span></h2>${list.length ? `<div class="plist">${list.map(({ t, x }) => PT.row({ key: t.txid, title: `${x.t}${x.pid ? ` ${name(x)}` : ''}`, num: x.num, thumb: pics && x.pid ? String(x.pid) : '', side: PT.arrow(href(net, `tx/${t.txid}`)),
    sub: [x.who && `${x.how} ${e(X.nameOf(x.who) || PT.short(x.who))}`, state(t), e(when(t.blocktime))].filter(Boolean).join(' · ') })).join('')}</div>${l.length > most ? PT.MORE : ''}` : PT.empty('Nothing has happened on this address yet.')}`;
  thumbs(v, net);
  const b = at(v, '[data-more]');
  if (b) b.onclick = () => { b.disabled = true; s.more = (s.more || 0) + PAGE; F.again(); };
  return PT.picks(v, a, s, (k) => {
    if (!k) { a.innerHTML = `${PT.head('History')}<p class="muted">${list.length ? 'Click a line to see more about it.' : 'What you do with tokens shows up here.'}</p>`; return true; }
    const y = list.find((z) => z.t.txid === k);
    if (!y) return false;
    const { t, x } = y, dec = x.pid && kn(net, x.pid) ? x.pid : 0;
    a.innerHTML = `${PT.head(`${x.t}${x.pid ? ` ${name(x)}` : ''}`)}${dec ? shotOf(net, x.pid) : ''}${kv([['Amount', e(x.num)], ['Token', x.pid ? `<button type="button" class="link" data-do="tok">${e(nameNow(net, x.pid))}</button> #${x.pid}` : ''], x.also ? [x.also[0], `${e(KIT.fmt(x.also[1]))} ${e(nm(nameNow(net, x.also[2])))}`] : ['', ''], ['Price', x.paid == null ? '' : `${e(KIT.fmt(x.paid))} ${e(unit(net))}`],
      [{ to: 'To', from: 'From', by: 'By', at: 'Address' }[x.how] || 'Address', x.who ? whoHtml(net, x.who) : ''], ['When', t.confirmations ? `${e(when(t.blocktime))}, block ${e(KIT.fmt(t.block))}` : 'waits for its block'], ['Network fee', t.fee && t.sendingaddress === addr ? `${e(KIT.fmt(t.fee))} ${e(unit(net))}` : ''], ['Data', t.data && t.type_int === 200 ? e(plainOf(t.data)) : ''], ['Kind', e(t.type || '')], ['', xa(net, `tx/${t.txid}`, 'Look at it in the explorer')]])}
      ${t.confirmations && t.valid === false ? `<p class="msg err small">It did not count: ${e(t.invalidreason || 'no reason given')}. Nothing changed.</p>` : ''}`;
    if (dec) fillShot(a, net, x.pid);
    PT.does(a, { tok: () => F.go('tok', String(x.pid)) });
    return true;
  });
}
/** Daten als Text, wenn es welcher ist, sonst hex */
function plainOf(hex) { try { const t = new TextDecoder('utf-8', { fatal: true }).decode(C.hexToBytes(hex)); return /[\x00-\x08\x0e-\x1f]/.test(t) ? hex : t; } catch { return hex; } }

// ------------------------------------------------------------------ Advanced: was es sonst nirgends gibt (C28, nichts davon faellt weg)
const TOOLS = [
  { k: 'tx', t: 'Look up a transaction', m: 'omni_gettransaction', p: [['txid', 'Transaction ID']], h: 'Shows everything about one Omni transaction: type, sender, receiver, amount, and whether it is valid (and if not, why).' },
  { k: 'addr', t: 'Look up an address (all balances)', m: 'omni_getallbalancesforaddress', p: [['addr', 'Address']], h: 'Lists all Omni tokens an address holds, with available, reserved (e.g. in DEx offers) and frozen amounts.' },
  { k: 'decode', t: 'Decode a raw transaction', m: 'omni_decodetransaction', p: [['hex', 'Raw transaction (hex)']], h: 'Reads a raw, not yet sent transaction (hex) and shows what it would do as an Omni transaction – useful to check something before broadcasting.' },
  { k: 'payload', t: 'Show the payload of a transaction', m: 'omni_getpayload', p: [['txid', 'Transaction ID']], h: 'Shows the raw Omni payload (the hidden data part) of a transaction in hex.' },
  { k: 'sto', t: 'Send-to-owners recipients', m: 'omni_getsto', p: [['txid', 'Transaction ID'], ['str', 'Recipient filter (* = all)', '*']], h: 'Lists who received how much from a send-to-owners transaction. Filter by address or use * for all.' },
  { k: 'props', t: 'All properties', m: 'omni_listproperties', p: [], h: 'Lists every token (property) that exists on Litecoin testnet, with its ID and name.' },
  { k: 'crowds', t: 'Active crowdsales', m: 'omni_getactivecrowdsales', p: [], h: 'Lists all crowdsales that are still running, with price and deadline.' },
  { k: 'nftdata', t: 'NFT data', m: 'omni_getnonfungibletokendata', p: [['int', 'Property ID'], ['int', 'Token number']], h: 'Shows owner, grant data, issuer data and holder data of one NFT.' },
  { k: 'pending', t: 'Unconfirmed Omni transactions', m: 'omni_listpendingtransactions', p: [['optstr', 'Address filter (optional)', '']], h: 'Lists Omni transactions that were sent but are not yet in a block. Optionally only those of one address.' },
  { k: 'info', t: 'Omni state info', m: 'omni_getinfo', p: [], h: 'Shows the state of the Omni layer: version, current block, last transactions, alerts.' },
  { k: 'bhash', t: 'Balances hash of a property', m: 'omni_getbalanceshash', p: [['int', 'Property ID']], h: 'A checksum over all balances of one property at the current block. Two nodes with the same hash agree on all balances.' },
  { k: 'hash', t: 'Consensus hash', m: 'omni_getcurrentconsensushash', p: [], h: 'A checksum over the whole Omni state at the current block – used to check that two nodes (e.g. ours and OmniLite) agree completely.' },
  { k: 'act', t: 'Feature activations', m: 'omni_getactivations', p: [], h: 'Lists which Omni features are enabled and from which block on (e.g. NFTs, freezing).' },
  { k: 'block', t: 'Omni transactions in a block', m: 'omni_listblocktransactions', p: [['int', 'Block height']], h: 'Lists the IDs of all Omni transactions in one block.' },
  { k: 'blocks', t: 'Omni transactions in a block range', m: 'omni_listblockstransactions', p: [['int', 'First block'], ['int', 'Last block']], h: 'Lists the IDs of all Omni transactions in a range of blocks.' },
  { k: 'reclaim', t: 'Bring small amounts back', own: true, m: '', p: [], h: 'A long command leaves its data in a few outputs that hold a little tLTC each. This page brings them back right after sending. If that did not work, this browser remembers it here.' },
];
const CUT = 200000;
async function advanced(v, a) {
  const me = here(), { net } = me, s = spot('adv'), out = (s.out ??= {}), open = notes.list().length;
  v.innerHTML = `<h2>Advanced</h2><p class="muted small">Look things up directly in ${e(site(net).engine)}. The ${xa(net, '', 'Omni explorer')} shows most of it as pages.</p><div class="plist">${TOOLS.map((t) => PT.row({ key: t.k, title: loc(net, t.t), sub: e(loc(net, t.h)), note: t.own && open ? `${open} open` : '' })).join('')}</div>`;
  return PT.picks(v, a, s, (k) => {
    const t = TOOLS.find((x) => x.k === k);
    if (!t) { a.innerHTML = `${PT.head('Advanced')}<p class="muted">Click something to look it up.</p>`; return !k; }
    const d = PT.draft(s, k);
    a.innerHTML = `${PT.head(loc(net, t.t))}<p class="small">${e(loc(net, t.h))}</p>${k === 'nftdata' && site(net).main ? `<div><p class="msg wait small">${e(ISSUERDATA_WARN)}</p></div>` : ''}${t.own ? '<div class="own"></div>' : `${t.p.map((_, i) => `<div class="p${i}"></div>`).join('')}<div class="row"><button type="button" class="ask1">Show</button></div><p class="msg small"></p><pre class="dtext res${out[k] ? '' : ' hidden'}">${e(out[k] || '')}</pre><p class="muted small">Command: <span class="mono">${e(t.m)}</span></p>`}`;
    if (t.own) { backTool(at(a, '.own')); return true; }
    const btn = at(a, '.ask1'), res = at(a, '.res'), here = () => res.isConnected;
    const go = async () => {
      if (btn.disabled) return;
      btn.disabled = true; X.msg(a, 'Looking it up …', 'wait');
      try {
        const params = [];
        t.p.forEach(([kind, label], i) => {
          const x = f[i].value();
          if (!x) { if (kind.startsWith('opt')) return; throw new Error(`${label}: please fill it in.`); }
          if (kind === 'int' && !/^\d+$/.test(x)) throw new Error(`${label}: a whole number.`);
          params.push(kind === 'int' ? Number(x) : x);
        });
        const r = await q(t.m, params, net), text = typeof r === 'string' ? r : JSON.stringify(r, null, 2);
        out[k] = text.length > CUT ? `${text.slice(0, CUT)}\n… cut here: ${KIT.fmt(text.length)} characters in all` : text;
        if (here()) { res.textContent = out[k]; res.classList.remove('hidden'); X.msg(a, '', 'muted'); }
      } catch (err) { if (here()) X.msg(a, KIT.say(err.message)); } finally { btn.disabled = false; }
    };
    const f = t.p.map(([kind, label, def], i) => { if (def && d[i] == null) d[i] = def; return PT.field(at(a, `.p${i}`), { id: `oa${i}`, label, d, f: i, next: go, ...(kind === 'hex' ? { rows: 4 } : {}), ...(kind === 'int' ? { attrs: 'inputmode="numeric"' } : {}) }); });
    btn.onclick = go;
    if (!t.p.length && !out[k]) go();
    return true;
  });
}
/** Was von langen Befehlen noch draussen ist, je Zeile ein Knopf */
function backTool(el) {
  const l = notes.list();
  el.innerHTML = l.length ? `<div class="slist">${l.map((n, i) => `<div><span>${e(ST.nameOf(n.chain))} <span class="muted small">${e(when(n.created))}</span></span><button type="button" class="alt sm" data-i="${i}">Bring it back</button></div>`).join('')}</div><p class="msg small"></p>` : '<p class="muted">Nothing is out: everything came back.</p>';
  el.querySelectorAll('[data-i]').forEach((b) => { b.onclick = () => {
    const n = l[Number(b.dataset.i)];
    b.disabled = true;
    F.busy(() => bringBack([n], el)).then((v) => { X.toast(v ? `${money(n.chain, v)} are on their way back to you.` : 'There was nothing left to bring back.'); backTool(el); }, (err) => { X.msg(el, KIT.say(err.message)); b.disabled = false; });
  }; });
}
