// Kaufen an den Boersen von MoonBrix und Omnilayer (Paket 6, Plan /state/log/website-plan-2026-12-26.md, Schritt 5).
//
// Beide Boersen brauchen zwei Schritte: erst die Reservierung, nach ihrem Block die Zahlung. Bestaetigt wird einmal, mit Hoechstbetrag. Danach
// steht der Kauf verschluesselt in den Meldungen (notify.js, Typ "buy"), und diese Seite bezahlt von selbst, sobald die Reservierung im Block
// steht: egal welche Kette offen ist, und nach dem Neuladen gleich nach dem Entsperren. Nie doppelt: vor jeder Zahlung sieht die Box bei den
// wartenden Transaktionen nach, und dieser Browser merkt sich seine eigene (LW1). Eine Reservierung, die nicht hier bestaetigt wurde, bezahlt
// nur ein Klick. Wer verkauft, erfaehrt hier, dass jemand reserviert hat und dass bezahlt ist.
import * as K from './kit.js?v=4';
import * as ST from './steps.js?v=1';

// Helfer aus app.js: {api, esc, toast, note (notify.js), unlock, acct, all() -> Accounts des offenen Wallets, loadParams, verdict(Kette, Protokoll, txid), news(Protokoll)}
let X = null, clock = null;
export function setup(x) {
  X = x;
  if (clock || !X.note) return;
  X.note.register('buy', NOTICE);
  clock = setInterval(tick, 20_000);
}
export function forget() { tries.clear(); seenAt.clear(); }

// Je Boerse: {find(Kette, Adresse, Kauf) -> {due: genau zu zahlen (BigInt), left: Bloecke, …} oder null, waits(Kette, Adresse, Kauf, o) -> wartet schon eine
// Zahlung dafuer? (wirft, wenn das nicht zu sagen ist), mark(Kauf, o, {txid, sure} oder null), steps(Kauf, o) -> Schritte der Zahlung (steps.js), type:
// Adressart des Kaeufers, trades(Kette, Adresse) -> {height, offers: Zahl, res: [{id, what, price, left}]}, sales(Kette, Adresse, nach Block, bis Block) -> [{what, price}] (wirft, wenn
// die Liste noch nicht so weit ist)}
const ways = {};
export const way = (name, w) => { ways[name] = w; };
const addrOf = (d, by) => (ways[d.proto].addr ? ways[d.proto].addr(d, by) : ST.senderOn(d.net, by));
const money = (net, v) => ST.coins(net, v), accountOf = (n) => X.all().find((a) => a.n === n) || null;
const stop = (t) => Object.assign(new Error(`${t} Nothing was paid.`), { plain: true });
const alone = (name, f) => (navigator.locks ? navigator.locks.request(`arcade ${name}`, { ifAvailable: true }, f) : f(true));
const patch = (id, more, kind) => { const i = X.note.get(id); return i ? X.note.update(id, { ...(kind ? { kind } : {}), data: { ...i.data, ...more } }) : null; };

/** Ein bestaetigter Kauf, dessen Reservierung eben hinausging. `d`: {proto, net, n: Account, id: txid der Reservierung, what, seller, due: hoechstens so viel
 *  (Text, sat), fee: hoechste Gebuehr der Zahlung, rate, own: selbst gewaehlter Satz, item, all: die Kennung des Angebots, wenn es alles davon ist, …was die Boerse dazu braucht} */
export function begin(d) {
  const i = X.note.add({ id: `buy ${d.id}`, type: 'buy', kind: 'wait', text: `Buying ${d.what}`, data: { ...d, due: String(d.due), state: 'wait', at: Date.now() } });
  if (!i) X.toast(`Reserved: ${d.what}. Unlock the page to pay for it.`, 'err');
}
/** Der gemerkte Kauf zu einer Reservierung, sonst null */
export const get = (id) => X?.note?.get(`buy ${id}`)?.data || null;
/** Kaeufe dieser Kette und dieses Accounts, deren Reservierung noch in keinem Block steht */
export const waiting = (proto, net, n) => (X?.note?.ready() ? X.note.all('buy') : []).map((i) => i.data).filter((d) => d.proto === proto && d.net === net && d.n === n && d.state === 'wait');

// ------------------------------------------------------------------ Bezahlen
/** Genau der offene Preis. `auto`: niemand sieht zu, also nie mehr als bestaetigt und nie auf den letzten Block -> {txid} | null (abgebrochen) | {ask: Grund} */
async function pay(d, box, auto) {
  const by = accountOf(d.n), w = ways[d.proto], me = addrOf(d, by), o = await w.find(d.net, me, d);
  if (!o) throw stop('This reservation is no longer open: it is paid, or its time is over.');
  if (o.left < 1) throw stop('The time to pay is over.');
  if (auto && o.left < 2) return { ask: 'only one block is left' };
  if (await w.waits(d.net, me, d, o)) throw Object.assign(stop('This reservation is already paid. The payment waits for its block.'), { paid: true });
  const due = BigInt(o.due), most = BigInt(d.due || 0);
  if (auto && due > most) return { ask: `the seller now wants ${money(d.net, due)}, you confirmed ${money(d.net, most)}` };
  const steps = await w.steps(d, o), who = X.acct()?.login.pubkey, mark = (v) => { if (X.acct()?.login.pubkey === who) w.mark(d, o, v); };   // die Merker eines anderen Wallets sind andere
  mark({ txid: '', sure: false });   // vor dem Senden: lieber einmal zu wenig als zweimal
  let r = null;
  try {
    r = await ST.run(d.net, box, steps, { what: `Pay for ${d.what}?`, by, fee: auto && d.own ? { rate: d.rate, own: true } : {}, ok: 'Pay', auto, quiet: auto, ...(auto ? { most: Number(due) + d.fee } : {}),
      lines: [['Price', money(d.net, due)], ['To the seller', d.seller], ['Time left', K.blocks(o.left, d.net)]], warn: o.left < 4 ? 'Few blocks are left. If the payment comes after the last one, the coins are gone and you get nothing.' : '',
      log: { ...(d.proto === 'omni' ? { kind: 'token' } : {}), text: `Pay for ${d.what}`, item: d.item, addr: d.seller, mute: true } });
  } catch (err) {
    // keine klare Antwort: die Zahlung kann draussen sein, also kein zweiter Versuch, bis der Knoten sie sicher nicht kennt
    if (err.unsure && err.txid) { mark({ txid: err.txid, sure: false }); throw Object.assign(new Error('It is not certain whether the payment went out, so this page will not send a second one. Look at your coins after the next block.'), { maybe: true, txid: err.txid }); }
    mark(null);
    throw err;
  }
  if (!r || r.dear) { mark(null); return r ? { ask: `the network fee is higher than you confirmed: ${money(d.net, r.dear)} in all` } : null; }
  mark({ txid: r.txid, sure: true });
  return { txid: r.txid };
}

/** Auf Klick bezahlen, mit Karte: eine Reservierung aus der Boerse (`d` wie begin, `box`: wo die Karte steht) -> true: bezahlt */
export async function payNow(d, box) {
  if (!await X.unlock(box)) return false;
  if (d.net !== 'kot') await X.loadParams();
  if (!accountOf(d.n)) throw new Error(`Account ${d.n + 1} is not open here. Add it in the menu at the top first.`);
  const id = `buy ${d.id}`, r = await alone(id, async (lock) => { if (!lock) throw new Error('Another tab of this browser is paying this right now.'); return pay({ ...d, ...get(d.id) }, box, false); });
  if (!r) return false;
  X.toast(`Paid for ${d.what}. It is yours with the ${K.nextBlock(d.net)}.`);
  if (X.note.get(id)) await patch(id, { state: 'paid', txid: r.txid, paidAt: Date.now() }, 'wait');
  else X.note.add({ id, type: 'buy', kind: 'wait', text: `Paid for ${d.what}`, data: { ...d, due: String(d.due), state: 'paid', txid: r.txid, at: Date.now(), paidAt: Date.now() } });
  X.news?.(d.proto);
  return true;
}

// ------------------------------------------------------------------ Von selbst weiter
const tries = new Map();   // Kauf -> {n: vergebliche Versuche, at: vorher nicht wieder}
let ticking = false;
/** Alle 20 s und nach jedem Block */
export function tick() {
  if (ticking || !X?.note?.ready()) return;
  ticking = true;
  (async () => {
    for (const i of X.note.all('buy')) {
      if ((tries.get(i.id)?.at || 0) > Date.now()) continue;
      try { await look(i); tries.delete(i.id); } catch (err) {
        if (!X.note.ready()) return;
        const n = (tries.get(i.id)?.n || 0) + 1, net = err.lost || err.status >= 500;   // die Box antwortet gerade nicht: weiter warten, die Frist steht auf der Kette
        tries.set(i.id, { n, at: Date.now() + (net ? 20e3 : Math.min(300e3, 20e3 * 2 ** n)) });
        if (err.maybe) await patch(i.id, { state: 'paid', why: '', txid: err.txid, paidAt: Date.now() }, 'wait');
        else if (!net && n >= 4 && i.data.state !== 'paid') await patch(i.id, { state: 'ask', why: K.say(err.message) }, 'err');
      }
    }
    await sellers();
  })().catch(() => {}).finally(() => { ticking = false; });
}
async function end(i, kind, text) {
  await X.note.remove(i.id);
  X.note.add({ kind, text });
  X.news?.(i.data.proto);
}
const LOST = 1800e3;
async function look(i) {
  const d = i.data, w = ways[d.proto], by = accountOf(d.n);
  if (!w || !by) return;
  if (d.net !== 'kot') await X.loadParams();
  if (d.state === 'paid') return paid(i, d);
  const me = addrOf(d, by), o = await w.find(d.net, me, d);
  if (!o) {
    const v = await X.verdict(d.net, d.proto, d.id);
    if (v.why) return end(i, 'err', `The reservation of ${d.what} was refused: ${v.why}. Nothing was paid.`);
    if (v.why === '') {
      // angenommen, aber nicht mehr offen: bezahlt (vielleicht auf einem anderen Geraet) oder abgelaufen
      return end(i, 'info', `${d.what} is no longer reserved: it is paid, or its time was over. Look at what you have.`);
    }
    if (v.gone && Date.now() - d.at > LOST) return end(i, 'err', `The reservation of ${d.what} did not get into a block. Nothing was paid.`);
    return;
  }
  if (o.left < 1) return end(i, 'err', `The time to pay for ${d.what} is over. Nothing was paid.`);
  if (d.left !== o.left) await patch(i.id, { left: o.left, now: String(o.due) });
  if (d.state === 'ask') return;
  await alone(i.id, async (lock) => {
    if (!lock) return;
    await X.note.fresh();
    if (!['wait', 'open'].includes(X.note.get(i.id)?.data.state)) return;
    await patch(i.id, { state: 'open' });
    let r;
    try { r = await pay(d, document.createElement('div'), true); } catch (err) {
      if (!err.paid) throw err;
      r = { txid: '' };
    }
    if (!r) return;
    if (r.ask) { await patch(i.id, { state: 'ask', why: r.ask }, 'err'); return; }
    await patch(i.id, { state: 'paid', txid: r.txid, paidAt: Date.now() }, 'wait');
    X.toast(`Paid for ${d.what}. It is yours with the ${K.nextBlock(d.net)}.`);
    X.news?.(d.proto);
  });
}
/** Die Zahlung ist draussen: bis sie im Block steht und gilt */
async function paid(i, d) {
  const w = ways[d.proto], me = addrOf(d, accountOf(d.n));
  if (d.txid) {
    const v = await X.verdict(d.net, d.proto, d.txid);
    if (v.why === '') return end(i, 'ok', `${d.what} is yours.`);
    if (v.why) return end(i, 'err', `The payment for ${d.what} did not count: ${v.why}. The coins are with the seller (${d.seller}).`);
    if (!v.gone || Date.now() - (d.paidAt || 0) < LOST) return;
    return patch(i.id, { state: 'ask', why: 'the payment did not get into a block' }, 'err');
  }
  // welche Zahlung es ist, weiss diese Seite nicht (sie kam von einem anderen Geraet, oder das Senden riss ab): die Reservierung sagt es
  const o = await w.find(d.net, me, d);
  if (!o) return end(i, 'info', `${d.what} is no longer reserved: it is paid, or its time was over. Look at what you have.`);
  if (!await w.waits(d.net, me, d, o) && Date.now() - (d.paidAt || d.at) > 600e3) await patch(i.id, { state: 'ask', why: 'the payment did not go out' }, 'err');
}

// ------------------------------------------------------------------ Verkaufen
// Wer etwas anbietet, erfaehrt, dass jemand reserviert hat und dass es bezahlt ist. Gemerkt ist verschluesselt nur: welche Boerse, Kette und
// welcher Account, bis zu welchem Block schon nachgesehen ist, und welche Reservierungen schon gemeldet sind
const SELL = 'selling', seenAt = new Map();
/** Eben ging ein eigenes Angebot hinaus: ab jetzt darauf achten, auch wenn niemand mehr in die Boerse schaut. `fresh`: bis es im Block steht (hoechstens einen
 *  Tag), ist dort nichts zu sehen */
export async function offered(proto, net, n) {
  if (!K.marks.ready()) return;
  const name = `${proto} ${net} ${n}`, h = await ways[proto].height(net).catch(() => 0), m = K.marks.get(SELL, name);
  if (m || h) K.marks.set(SELL, name, { at: Date.now(), h, res: [], ...m, fresh: Date.now() });
}
/** Dieser Account hat hier etwas im Angebot (die Boerse hat es eben gelesen): ab jetzt darauf achten */
export function selling(proto, net, n, t) {
  if (!K.marks.ready()) return;
  const name = `${proto} ${net} ${n}`, m = K.marks.get(SELL, name);
  if (!m && (t.offers || t.res.length)) K.marks.set(SELL, name, { at: Date.now(), h: t.height, res: t.res.map((x) => x.id) });
}
async function sellers() {
  for (const [name, m] of K.marks.all(SELL)) {
    const [proto, net, n] = name.split(' '), w = ways[proto], by = accountOf(Number(n));
    if (!w || !by || Date.now() - (seenAt.get(name) || 0) < 55e3) continue;
    seenAt.set(name, Date.now());
    try {
      if (net !== 'kot') await X.loadParams();
      const me = addrOf({ proto, net }, by), h = await w.height(net);
      if (!h || h <= m.h) continue;
      const t = await w.trades(net, me), sold = await w.sales(net, me, m.h, Math.max(h, t.height)), res = new Set(t.res.map((x) => x.id));
      for (const id of m.res.filter((x) => !res.has(x))) X.note.remove(`res ${id}`);   // bezahlt oder abgelaufen: die Frist in der Meldung gilt nicht mehr
      for (const x of t.res.filter((y) => !m.res.includes(y.id))) X.note.add({ id: `res ${x.id}`, kind: 'info', text: `Reserved: ${x.what} for ${money(net, x.price)}. The buyer has ${K.blocks(x.left, net)} to pay.` });
      for (const x of sold) { if (x.id) X.note.remove(`res ${x.id}`); X.note.add({ kind: 'ok', text: `Sold: ${x.what} for ${money(net, x.price)}.` }); }
      const young = !t.offers && Date.now() - (m.fresh || 0) < 864e5;
      K.marks.set(SELL, name, t.offers || t.res.length || young ? { at: Date.now(), h: Math.max(h, t.height), res: [...res], ...(young ? { fresh: m.fresh } : {}) } : null);
      if (sold.length || t.res.length !== m.res.length) X.news?.(proto);
    } catch { /* beim naechsten Block wieder: der Merker steht noch auf dem alten Stand */ }
  }
}

// ------------------------------------------------------------------ Die Meldung
const NOTICE = {
  short(i) { const d = i.data; return `${d.what} · ${{ wait: 'reservation waits for its block', open: 'paying', ask: 'pay now', paid: 'paid, waits for its block' }[d.state]}`; },
  html(i) {
    const d = i.data, e = X.esc, price = e(money(d.net, d.now || d.due)), left = d.left ? ` · ${e(K.blocks(d.left, d.net))}` : '', b = '<div class="nf-acts"><button type="button" data-act="pay">Pay now</button></div>';
    if (d.state === 'wait') return `<span class="nf-txt"><b>Buying ${e(d.what)}</b> · the reservation waits for the ${e(K.nextBlock(d.net))}. After it this page pays ${price} by itself, while you are signed in here.</span>`;
    if (d.state === 'paid') return `<span class="nf-txt"><b>${e(d.what)}</b> · paid. It is yours with the ${e(K.nextBlock(d.net))}.</span>`;
    return `<span class="nf-txt"><b>Reserved: ${e(d.what)}</b> · ${price}${left}${d.state === 'ask' && d.why ? `. Not paid by itself: ${e(d.why)}` : ''}</span>${b}`;
  },
  act(i, a) { if (a === 'pay') { const end = K.begin(`Paying for ${i.data.what}`); payNow(i.data, document.createElement('div')).catch((err) => X.toast(K.say(err.message), 'err')).finally(end); } },
  /** Das × auf einem laufenden Kauf: die Seite bezahlt nicht mehr von selbst */
  closing(i, all) {
    if (all || i.data.state === 'paid') return false;
    X.toast(`${i.data.what}: this page will not pay by itself. Until its time is over you can still pay in the exchange tab.`);
    return true;
  },
  opened() { setTimeout(tick, 1500); },
};
