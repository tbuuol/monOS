// Karten-Packs im Reiter "Ordinals" (Nutzer 2026-12-31, Plan nft-packs): ansehen, kaufen, oeffnen. Verkauft wird nur dort, wo die Box einen
// Verkauf hat, und bis zur Freigabe nur fuer die Konten, die der Betreiber nennt; alle anderen sehen den Unterreiter nicht.
//
// Welche Karte in einem Pack liegt, bestimmt erst der Block, der es bestaetigt. Das rechnet das Haupt-Script selbst, hier dieselbe Datei
// (cards-engine.js, unveraendert), aus der Liste aller Karten und den Hashes ihrer Bloecke. "Versiegelt" ist nur, was dieser Browser noch
// nicht geoeffnet hat (Merker, verschluesselt): am Inhalt aendert das Oeffnen nichts.
import * as KIT from './kit.js?v=6';
import * as ST from './steps.js?v=4';
import * as PT from './parts.js?v=4';
import * as PS from './packsign.js?v=2';

// Helfer aus ord.js: {api, esc, F (sein Rahmen), load, sendInsc, xa, rescue, wire, itsFate, GOING}
let X = null;
const e = (v) => X.esc(v), at = (el, q) => el.querySelector(q), many = (n, one) => `${KIT.fmt(n)} ${one}${Number(n) === 1 ? '' : 's'}`;
export function setup(x) { X = x; ST.kind('pack', build); }

// ------------------------------------------------------------------ Was die Box weiss
const shops = new Map(), lists = new Map();   // Kette -> {s: Stand, at, run, none: hier gibt es keine}; Kette -> {l, at, run}
const once = (m, k, old, get) => {
  const c = m.get(k) || {};
  m.set(k, c);
  if (c.v && Date.now() - c.at < old) return Promise.resolve(c.v);
  return c.run ??= get().then((v) => { if (m.get(k) === c) { c.v = v; c.at = Date.now(); } return v; }).finally(() => { c.run = null; });
};
const shop = (chain, old = 3000) => once(shops, chain, old, () => X.api(`/api/packs/state?chain=${encodeURIComponent(chain)}`));
/** Gibt es hier Packs? true, false oder null (noch nicht gefragt) */
export const here = (chain) => { const v = shops.get(chain)?.v; return v ? !v.none : null; };
export const ask = (chain) => (['ltctest', 'ltc'].includes(chain) ? shop(chain, 60e3) : Promise.resolve({ none: true })).then((s) => !s.none);
/** Aendert sich mit jedem Schritt eines eigenen Packs und mit jedem verkauften */
export const stand = (chain) => (here(chain) ? shop(chain, 1000).then((s) => JSON.stringify([s.on, s.price, s.sold, s.mine])) : Promise.resolve(''));
/** Wartet zu dieser Zahlung ("txid:0") noch ein Pack auf seinen Weg? Steht der Verkauf still, darf der Kaeufer sie zurueckholen */
export const busy = (chain, id) => shop(chain, 1000).then((s) => !s.stuck && (s.mine || []).some((o) => BUSY(o) && String(id).startsWith(o.id)), () => false);
export function forget() { shops.clear(); lists.clear(); }

let engine = null;
const cardsOf = () => engine ??= new Promise((ok, no) => {
  const s = document.createElement('script');
  s.src = '/cards-engine.js?v=1';
  s.onload = () => (globalThis.AvatarEngine ? ok(globalThis.AvatarEngine) : no(new Error('The cards could not be loaded.')));
  s.onerror = () => { engine = null; s.remove(); no(new Error('The cards could not be loaded. Please try again.')); };
  document.head.append(s);
});
/** Alle gueltigen Karten in ihrer Reihenfolge -> {all: [{id, tx, h, number, a}], by: id -> Karte, packs: txid -> Karten} */
async function cards(chain, sold, again = false) {
  const E = await cardsOf(), r = await once(lists, chain, 20e3, () => X.api(`/api/packs/cards?chain=${encodeURIComponent(chain)}`).then((v) => {
    const l = v.txs.flatMap(([tx, h, n]) => n.map((i) => ({ id: `${tx}i${i}`, tx, h }))), a = E.assign(l.map((c) => ({ id: c.id, hash: v.hashes[c.h] }))), all = [];
    l.forEach((c, i) => { if (a[i].valid) all.push({ ...c, number: a[i].number, a: a[i] }); });
    const packs = new Map();
    for (const c of all) packs.set(c.tx, [...(packs.get(c.tx) || []), c]);
    return { E, all, packs, by: new Map(all.map((c) => [c.id, c])) };
  }));
  if (!sold || r.packs.has(sold) || again) return r;
  lists.delete(chain);   // eben bestaetigt: noch einmal lesen
  return cards(chain, sold, true);
}
const mark = (chain, tx) => `${chain} ${tx}`, opened = (chain, tx) => !!KIT.marks.get('pack', mark(chain, tx));
const tierOf = (E, c) => E.TIERS[c.a.tier];

// ------------------------------------------------------------------ Kaufen
async function build(s, { net, k, rate, after }) {
  if (after.length) return { later: 'A pack goes out on its own.' };
  const { parent, price } = s.req, o = await X.api('/api/packs/offer', { chain: net, address: k.addr, x: k.x, rate });
  const g = PS.checkAndSign(o, k, { parent, price, rate });
  return { id: g.txid, fee: o.pack.fee, together: o.tx.together === true, txs: [{ offer: { id: o.offer, sig: g.sig }, hex: g.hex, txid: g.txid, tx: o.tx, path: '/api/packs/buy', size: g.vsize }] };
}
const BUSY = (o) => o.state === 'paid' || (o.state === 'sent' && !o.block);
function buy(a, s, me, st) {
  const d = PT.draft(s, 'buy'), c = me.chain, u = (v) => ST.coins(c, v), wait = st.mine.find(BUSY);
  a.innerHTML = `${PT.head('Buy a pack')}<div class="cpack" aria-hidden="true"><b>5</b><span>cards</span></div><p>Five cards from a collection of ${KIT.fmt(st.packs * PS.CARDS)}. Nobody knows what is inside, not even this arcade: the block that confirms your pack decides.</p><div class="ft"></div>`;
  const say = (t) => { at(a, '.ft').innerHTML = `<p class="msg wait" data-fact>${e(t)}</p>`; };
  if (wait) return say('Your last pack is still on its way. You can buy the next one when it is there.');
  if (st.sold >= st.packs) return say('All packs are sold.');
  if (!st.on) return say('The sale is closed right now.');
  PT.foot(at(a, '.ft'), { id: 'dpgo', net: c, d, by: me.who, it: 'Your payment is confirmed', button: () => `Buy for ${u(st.price)}`,
    make: async () => ({ steps: [{ do: 'pack', req: { parent: st.parent, price: st.price } }], what: 'Buy a card pack?', ok: 'Buy it',
      lines: (p) => [['Price', u(st.price)], ['On the cards', `${u(PS.CARDS * PS.POSTAGE)}, they stay with your cards`], ['Fee of the pack', u(p.built[0].fee)], ['Arrives', p.built[0].together ? 'with the next block, together with your payment' : 'after two blocks: first your payment, then the pack']],
      log: { kind: 'insc', text: 'Buy a card pack', item: 'pack' } }),
    sent: () => { shops.delete(c); delete s.d.buy; shop(c, 0).catch(() => {}).then(() => X.F.redraw('packs')); } });
}

// ------------------------------------------------------------------ Der Unterreiter
export async function draw(v, a, me, s) {
  const c = me.chain, [st, d] = await Promise.all([shop(c, 3000), X.load(me)]), mine = st.mine.filter((o) => o.pack).map((o) => o.pack), there = st.mine.filter((o) => o.pack && o.block).map((o) => o.pack);
  const L = await cards(c, there.at(-1)), all = s.view === 'all', held = new Map((d.inscriptions || []).map((i) => [i.id, i]));
  // versiegelt, sobald die Karten zu lesen sind: auch wenn der Signierdienst den Block noch nicht gesehen hat
  const sealed = (t) => mine.includes(t) && !opened(c, t), closed = mine.filter((t) => L.packs.has(t) && sealed(t)), reading = there.filter((t) => !L.packs.has(t));
  const show = (all ? L.all : L.all.filter((x) => held.has(x.id))).filter((x) => !sealed(x.tx)).reverse(), most = 24 + (s.more || 0), l = show.slice(0, most);
  const step = (o) => (o.state === 'paid' ? 'paid, the pack follows' : 'on its way, it opens with the next block');
  v.innerHTML = `<h2>Card packs</h2><div class="plist">${PT.plus('Buy a pack', st.sold >= st.packs ? 'All packs are sold' : st.on ? `5 cards for ${ST.coins(c, st.price)}` : 'The sale is closed right now')}
    ${st.mine.filter((o) => BUSY(o) && !L.packs.has(o.pack)).map((o) => PT.coming('Your pack', { note: step(o) })).join('')}${reading.map(() => PT.coming('Your pack', { note: 'just arrived …' })).join('')}
    ${closed.map((t) => PT.row({ key: `pack ${t}`, title: `Pack ${KIT.fmt(Math.ceil(L.packs.get(t)[0].number / PS.CARDS))}`, sub: '<span class="going">sealed: open it</span>', cls: 'sealed' })).join('')}
    ${st.mine.filter((o) => o.state === 'lost').map((o) => PT.row({ key: `lost ${o.id}`, title: 'A pack that did not go out', sub: 'Your coins are still yours' })).join('')}</div>
    <p class="muted small">${e(`${KIT.fmt(st.sold)} of ${KIT.fmt(st.packs)} packs are sold.`)}</p>
    ${PT.chips([['', 'My cards'], ['all', 'All cards']], all ? 'all' : '')}
    ${l.length ? `<div class="tiles cards">${l.map((x) => PT.tile({ key: x.id, title: L.E.nameOf(x.a), thumb: `card ${x.id} ${x.a.look}`, sub: held.has(x.id) && X.itsFate(me, `insc ${x.id}`)?.busy ? X.GOING : `#${x.number} · <span class="tier" data-tier="${x.a.tier}">${e(tierOf(L.E, x)[0])}</span>` })).join('')}</div>` : `<p class="muted">${all ? 'No card is revealed yet.' : closed.length ? 'Open your pack to see its cards.' : 'You have no card yet.'}</p>`}
    ${show.length > l.length ? PT.MORE : ''}${X.rescue}`;
  X.wire(v, me);
  if (reading.length) setTimeout(() => X.F.redraw('packs'), 5000);   // der Index ist noch einen Schritt zurueck
  PT.onChip(v, (k) => { s.view = k; s.more = 0; X.F.again(); });
  PT.more(v, s, 24, () => X.F.again());
  PT.thumbs(v, `packs ${c}`, async (k) => {
    const x = L.by.get(k.split(' ')[1]), cv = document.createElement('canvas');
    L.E.render(cv, x.a, x.number, 360);
    return { pic: cv.toDataURL('image/webp', .88) };
  });
  return PT.picks(v, a, s, (k) => {
    if (!k) { buy(a, s, me, st); return true; }
    if (k.startsWith('pack ')) return L.packs.has(k.slice(5)) ? open(a, s, me, L, k.slice(5)) : false;
    if (k.startsWith('lost ')) return lost(a);
    const x = L.by.get(k);
    return x && !sealed(x.tx) ? card(a, s, me, L, x, held.get(k)) : false;
  });
}
function lost(a) {
  a.innerHTML = `${PT.head('A pack that did not go out')}<p>The payment was not confirmed or was spent another way, so there is no pack for it. If it is on the chain, <b>Recover</b> in the middle brings the coins back to your address.</p>`;
  return true;
}
/** Eine Karte, beweglich, mit dem, was sie ist */
function card(a, s, me, L, x, i) {
  const c = me.chain, name = L.E.nameOf(x.a), f = X.itsFate(me, `insc ${x.id}`);
  a.innerHTML = `${PT.head(name, `#${x.number}`)}<div class="cshow" data-keep="${e(`card ${c} ${x.id} ${x.a.look}`)}"></div>
    <div class="kv">${Object.entries(L.E.traits(x.a)).map(([k, t]) => `<b>${e(k)}</b><span>${e(t)}</span>`).join('')}</div>${f?.busy || (f && !i) ? PT.fateLine(c, f, name) : ''}<div class="dd"></div>
    <p class="muted small">Pack ${KIT.fmt(Math.ceil(x.number / PS.CARDS))} · block ${X.xa(`block/${x.h}`, e(KIT.fmt(x.h)), c)} · ${X.xa(`inscription/${x.id}`, 'Explorer', c)}</p>`;
  L.E.mount(at(a, '.cshow'), x.a, x.number, 800);
  if (i && !f?.busy) PT.deeds(at(a, '.dd'), s, [{ k: 'send', t: 'Send', draw: (el) => X.sendInsc(el, s, me, i, { t: name, note: 'The card goes along.' }) }]);
  return true;
}
/** Das Pack: erst versiegelt, dann fuenf verdeckte Karten, jede dreht sich beim Antippen */
function open(a, s, me, L, tx) {
  const c = me.chain, l = L.packs.get(tx), n = KIT.fmt(Math.ceil(l[0].number / PS.CARDS)), seen = (s.seen ??= new Map());
  if (!opened(c, tx) && !seen.has(tx)) {
    a.innerHTML = `${PT.head(`Pack ${n}`)}<button type="button" class="cpack shut" data-do="open" aria-label="Open pack ${n}"><b>5</b><span>cards</span></button><div class="row"><button type="button" data-do="open">Open it</button></div>`;
    PT.does(a, { open: () => { seen.set(tx, new Set()); open(a, s, me, L, tx); const b = at(a, '[data-back]'); if (b) b.onclick = () => X.panel('M'); } });
    return true;
  }
  const up = seen.get(tx) || new Set(l.map((x) => x.id));
  a.innerHTML = `${PT.head(`Pack ${n}`)}<div data-keep="${e(`five ${c} ${tx} ${l[0].a.look}`)}"><div class="cfive">${l.map((x, i) => `<button type="button" class="cflip" data-n="${i}" aria-label="Turn card ${i + 1}"><span class="cin"><span class="cback" aria-hidden="true"></span><span class="cface"></span></span></button>`).join('')}</div>
    <p class="cname" aria-live="polite"></p><div class="row"><button type="button" class="alt" data-do="all">Turn all</button></div></div>`;
  const five = at(a, '.cfive');
  const turn = (i, quiet = false) => {
    const x = l[i], b = five.children[i];
    if (!b.classList.contains('up')) {
      b.classList.add('up'); b.style.setProperty('--tier', tierOf(L.E, x)[2]); b.setAttribute('aria-label', `${L.E.nameOf(x.a)}, ${tierOf(L.E, x)[0]}`);
      L.E.mount(at(b, '.cface'), x.a, x.number, 440);
      up.add(x.id);
    } else if (!quiet) { X.F.go('packs', x.id); return; }
    if (!quiet) at(five.parentElement, '.cname').textContent = `${L.E.nameOf(x.a)} · ${tierOf(L.E, x)[0]} · #${x.number}`;
    if (up.size === l.length) {
      const all = at(five.parentElement, '[data-do="all"]');
      if (all) all.remove();
      if (!opened(c, tx)) { KIT.marks.set('pack', mark(c, tx), 1); X.F.redraw('packs'); }
    }
  };
  l.forEach((x, i) => { if (up.has(x.id)) turn(i, true); five.children[i].onclick = () => turn(i); });
  PT.does(a, { all: () => l.forEach((x, i) => setTimeout(() => turn(i, true), i * 220)) });
  return true;
}
