// Activity (Paket 5, Plan /state/log/website-plan-2026-12-26.md): eine Liste fuer alles, was gesendet wurde, unterwegs ist oder ankam.
//
// Sie liegt nur in diesem Browser, je Wallet, verschluesselt mit einem Schluessel aus den 12 Woertern (kit.js safe); die Box sieht
// sie nie. Eine eigene Zahlung steht darin, BEVOR sie hinausgeht: bricht danach etwas ab, sieht die Seite nach, was daraus wurde.
// Nachrichten und Beitraege stehen nicht darin. Auf tARC kommt der ganze Verlauf aus der Chain dazu (/api/arc/history).
//
// Ein Eintrag: {id, chain, n: Account (0 = der erste), kind, state, at, txids, count, text, to, name, addr, sats, fee, height, done, why}
//   kind    out, in, self (an sich selbst), merge, mweb (hinein), mwebout (heraus), mined, token, nft, insc, name, swap, app, other
//   state   send (geht gleich hinaus, oder niemand weiss es), way (wartet auf seinen Block), in (im Block), no (ging nicht hinaus),
//           gone (wartet nicht mehr und steht in keinem Block)
//   done    genug Bloecke darueber: danach fragt niemand mehr
//   asks    "mb txid", "omni txid": hier urteilt nach dem Block noch das Protokoll. ok: alles galt; no: warum es etwas ablehnte (D3)
//   to, addr  was der Nutzer eingab, und die Adresse, an die es ging; bei eingehendem Geld steht in addr der Absender
//   mine    die eigene Adresse, auf der eingehendes Geld liegt
import * as K from './kit.js?v=6';

// Helfer aus app.js: {api, esc, pep, putHtml, note (notify.js), pot, chain, unit, txLink, ours(Kette) -> Map eigene Adresse -> Account,
// whoIs(Kette, Adresse) -> Name, tag(ARCADE-Adresse) -> Name, pay({chain, to, amount, mweb}), message(Name), talks(Name): kann man ihm schreiben,
// via(Adresse) -> "a swap" oder '', show(Kette, Account), who() -> Schluessel des offenen Wallets, changed()}. Das App-Fenster braucht nur `api`, `who` und `full`
let X = {};
export function setup(x) { X = x; }
const e = (v) => X.esc(v);

const MAX = 500, DEEP = 6, DAY = 86400e3, ARC = 'arctest';
const book = K.safe({ prefix: 'arcade-log:', label: 'arcade-log-v1', changed: () => X.changed?.(), failed: () => X.full?.() });
const tips = {};             // Kette -> Hoehe, von der letzten Nachfrage
const quiet = new Set();     // "Kette txid" eigener Transaktionen, die nicht in der Liste stehen (Nachrichten, Beitraege)
const missed = new Map();    // Eintrag -> seit wann ihn der Knoten nicht mehr kennt
const tries = new Map();     // "Kette txid" -> wie oft ein Absender schon nicht zu lesen war
const waits = new Map();     // Eintrag -> {n: Fragen ohne Urteil, at: vorher nicht wieder}

export async function open(words, id) { await book.open(words, id); }
/** Gesperrt oder ein anderes Wallet: nichts davon bleibt im Speicher; die verschluesselte Liste bleibt im Browser */
export function close() { book.close(); [quiet, missed, tries, waits, shown].forEach((x) => x.clear()); past = null; sel = ''; }
export const ready = () => book.ready();
const rows = () => [...book.map().values()], newest = (a, b) => b.at - a.at;
const last = (x) => x.next || x.txids?.at(-1) || '';
/** Die Eintraege zu einer Transaktion dieser Kette (zwischen eigenen Accounts sind es zwei) */
const about = (chain, txid) => rows().filter((x) => x.chain === chain && (x.next === txid || x.txids?.includes(txid) || x.more?.includes(String(txid).slice(0, 12))));
/** An einen Namen zahlt man wieder ueber den Namen, an alles andere (auch eigene Accounts) ueber die Adresse */
export const isName = (t) => /^@[a-z0-9_]{2,24}$/i.test(t || '') || /^[^\s·]+\.[a-z0-9_-]+$/i.test(t || '');
const target = (x) => (isName(x.name) ? x.name : x.addr || x.to || '');
/** Fertige Eintraege fallen heraus, wenn es zu viele sind, die aeltesten zuerst; was noch laeuft, nie */
function trim(m) {
  if (m.size <= MAX) return;
  const old = [...m.values()].filter((x) => x.done || x.state === 'no').sort(newest);
  while (m.size > MAX && old.length) m.delete(old.pop().id);
}
/** Einen Eintrag schreiben; fertig, sobald er gespeichert ist */
function put(x) { const p = book.change((m) => { m.set(x.id, x); trim(m); }); X.changed?.(); return p; }
function edit(id, patch) { const x = book.map().get(id); return x ? put({ ...x, ...patch }) : null; }

// ------------------------------------------------------------------ Was dieses Wallet sendet (kit.js sendTx ruft das)
export const log = {
  /** Gleich geht diese Transaktion hinaus. `group`: mehrere gehoeren zu einem Vorhaben und stehen in einer Zeile; `sure` false: eine
   *  reine MWEB-Transaktion, nach ihrem Block kennt sie kein Knoten mehr (den findet der Scan, mweb.js); `sum`: die Gebuehr kommt zu
   *  der bisherigen dieser Zeile dazu; `ask`: "mb txid" oder "omni txid", das Protokoll sagt nach dem Block, ob es galt; `mute`: eine
   *  Ablehnung meldet jemand anderes (buy.js); `side`: sie gehoert nur dazu (Omnilayer holt kleine Betraege zurueck), gemeint ist die davor */
  async start({ chain, txid = '', sure = true, group = '', sum = false, n = 0, ask = '', ...o }) {
    if (!book.ready()) return null;
    const id = group ? `g ${group}` : txid ? `${chain} ${txid}` : `x ${Date.now()} ${Math.random().toString(36).slice(2)}`, was = book.map().get(id);
    if (o.sats != null) o.sats = Number(o.sats);
    if (sum) o.fee = Number(o.fee || 0) + Number(was?.fee || 0);
    await put({ ...was, kind: 'other', ...o, id, chain, n, at: Date.now(), state: 'send', next: txid, height: null, done: false, lost: false, why: '', ...(sure ? {} : { mw: true }),
      ...(ask ? { asks: [...(was?.asks || []).filter((a) => a !== ask), ask].slice(-40), ok: false } : {}) });
    return id;
  },
  sent(id, txid) {
    const x = book.map().get(id);
    if (!x) return;
    // die letzten drei stehen ganz da; von allen davor und von dem, was nur dazugehoert, reicht der Anfang: so gilt ihr Wechselgeld nie als Eingang
    const { side, ...y } = x, l = (x.txids || []).filter((t) => t !== txid), all = side ? l : [...l, txid], old = [...all.slice(0, -3), ...(side ? [txid] : [])].map((t) => t.slice(0, 12));
    put({ ...y, state: 'way', txids: all.slice(-3), ...(old.length ? { more: [...(x.more || []), ...old] } : {}), count: (x.count || 0) + 1, next: '' });
  },
  failed(id, why) {
    const x = book.map().get(id);
    if (!x) return;
    // ein spaeterer Schritt eines Vorhabens: was davor hinausging, bleibt gesendet
    const asks = x.asks?.filter((a) => !a.endsWith(` ${x.next}`));
    put(x.count ? { ...x, asks, state: 'way', next: '', why: `A later step was not sent: ${why}` } : { ...x, asks, state: 'no', done: true, why });
  },
  unsure(id) { edit(id, { lost: true }); },
  /** Eine eigene Transaktion ohne Zeile: ihr Wechselgeld ist kein eingehendes Geld */
  own(chain, txid) { quiet.add(`${chain} ${txid}`); },
};
/** Eine eigene MWEB-Sendung steht jetzt in diesem Block (mweb.js: der Scan hat es gesehen) */
export function settled(chain, txid, height) {
  const x = about(chain, txid)[0];
  if (x && x.state !== 'in') put({ ...x, state: 'in', next: '', txids: x.txids?.length ? x.txids : [txid], height, lost: false });
}

// ------------------------------------------------------------------ Was aus den Zahlungen wurde
const deep = (x) => (x.height && tips[x.chain] ? Math.max(1, tips[x.chain] - x.height + 1) : 0);
let asking = false;
/** Alles, was noch unterwegs oder frisch im Block ist, in einer Frage (hoechstens 50). Ein Eintrag, der beim Senden abriss, wird so
 *  nach dem naechsten Entsperren aufgeklaert */
export async function tick() {
  if (asking || !book.ready()) return;
  verdicts();
  const open = rows().filter((x) => !x.done && x.state !== 'no' && last(x) && Date.now() - x.at < 14 * DAY).sort(newest).slice(0, 50);
  if (!open.length) return;
  const who = X.who?.();
  asking = true;
  try {
    const r = await X.api('/api/txstate', { list: open.map((x) => [x.chain, last(x)]) });
    if (!book.ready() || X.who?.() !== who) return;
    for (const [c, h] of Object.entries(r.tips || {})) if (h) tips[c] = h;
    for (const s of r.states || []) about(s.chain, s.txid).forEach((x) => judge(x, s));
    X.changed?.();
    verdicts();
  } catch { /* der naechste Takt fragt wieder */ } finally { asking = false; }
}
// Ein Befehl an MoonBrix oder Omnilayer kann in einem Block stehen und trotzdem nicht gelten: das sagt erst das Protokoll, wenn es den
// Block gelesen hat. -> '' (er galt), der Grund, oder null (noch nicht zu sagen)
const PROTO = {
  mb: ['MoonBrix', async (chain, txid, height, seen) => {
    const ask = (method, params) => X.api('/api/mb', { method, params, net: chain }).then((r) => r.result), once = (k, f) => seen.get(k) || (seen.set(k, f()), seen.get(k));
    if (((await once('tip', () => ask('mb_status', [])))?.height || 0) < height) return null;
    const ev = (await once(height, () => ask('mb_events', [height]))).find((x) => x.txid === txid);
    return !ev || ev.ok ? '' : ev.why || 'no reason given';
  }],
  omni: ['Omnilayer', async (chain, txid, height, seen) => {
    const ask = (method, params) => X.api('/api/omni/q', { method, params, chain }), once = (k, f) => seen.get(k) || (seen.set(k, f()), seen.get(k));
    if (((await once('omni', () => ask('omni_getinfo', [])))?.block || 0) < height) return null;
    let t;
    try { t = await ask('omni_gettransaction', [txid]); } catch (err) {
      // er hat den Block gelesen und kennt sie nicht: dann steht nichts darin, was er versteht
      if (err.status >= 400 && err.status < 500 && /no information|not an? /i.test(`${err.message} ${err.raw || ''}`)) return 'it holds nothing Omnilayer understands';
      throw err;
    }
    if (!t.confirmations) return null;
    if (t.purchases) return t.purchases.some((p) => p.valid !== false) ? '' : 'the payment bought nothing';
    return t.valid === false ? t.invalidreason || 'no reason given' : '';
  }],
};
let judging = false;
async function verdicts() {
  const l = judging ? [] : rows().filter((x) => x.asks?.length && x.state === 'in' && Date.now() - x.at < 14 * DAY && !((waits.get(x.id)?.at || 0) > Date.now())).sort(newest).slice(0, 8), who = X.who?.();
  if (!l.length) return;
  judging = true;
  const seen = new Map();   // Kette -> was in dieser Runde schon gelesen ist
  try {
    for (const { id, chain, asks } of l) {
      const said = new Map();
      try {
        const at = new Map(((await X.api('/api/txstate', { list: asks.map((a) => [chain, a.split(' ')[1]]) })).states || []).map((s) => [s.txid, s.height]));
        if (!seen.has(chain)) seen.set(chain, new Map());
        for (const a of asks) {
          const [p, txid] = a.split(' '), why = at.get(txid) ? await PROTO[p][1](chain, txid, at.get(txid), seen.get(chain)) : null;
          if (why !== null) said.set(a, why && { by: PROTO[p][0], why: K.say(why) });
        }
      } catch { /* was schon feststeht, gilt; der Rest beim naechsten Mal */ }
      const x = book.ready() && X.who?.() === who && book.map().get(id);
      if (!x) return;
      const n = (waits.get(id)?.n || 0) + 1, bad = [...said.values()].find(Boolean), left = x.asks.filter((a) => !said.has(a));
      if (left.length) waits.set(id, { n, at: Date.now() + Math.min(900e3, 10e3 * 2 ** n) }); else waits.delete(id);
      if (!said.size) continue;
      put({ ...x, asks: left, ok: !left.length && !x.no && !bad, ...(bad && !x.no ? { no: bad.why } : {}) });
      // ein Vorhaben, das deshalb anhaelt, meldet das selbst (steps.js)
      if (bad && !x.no && !x.mute && !X.note?.all('steps').some((i) => `g ${i.data.group}` === id)) X.note?.add({ id: `no ${id}`, kind: 'err', text: `${title(x)}: ${bad.by} refused it – ${bad.why}` });
    }
  } finally { judging = false; }
}
function judge(x, s) {
  if (s.error) return;
  const age = Date.now() - x.at, set = (p) => {
    const now = { ...x, ...p };
    if (JSON.stringify(now) === JSON.stringify(x)) return;
    put(now);
    if (now.state !== x.state) told(now);
  };
  if (s.known) missed.delete(x.id);
  if (x.mw && x.height) { if (deep(x) >= DEEP) set({ done: true }); return; }
  if (s.height) return set({ state: 'in', next: '', txids: x.txids?.length ? x.txids : [s.txid], height: s.height, lost: false, done: (tips[x.chain] || s.height) - s.height + 1 >= DEEP });
  if (s.known) return set({ state: 'way', next: '', txids: x.txids?.length ? x.txids : [s.txid], height: null, lost: false });
  if (x.mw) return;   // ob sie im Block ist, sieht der Scan
  if (x.state === 'send') {
    if (s.sure && age > 90e3) set(x.count ? { state: 'way', next: '' } : { state: 'no', done: true, why: 'Nothing went out.', lost: false });
    else if (!s.sure && age > 900e3 && !x.lost) set({ lost: true });
    return;
  }
  // erst nach einer Weile glauben: nach einem Neustart hat der Knoten seine wartenden Transaktionen noch nicht wieder
  if (!missed.has(x.id)) missed.set(x.id, Date.now());
  else if (Date.now() - missed.get(x.id) > (s.sure ? 600e3 : 6 * 3600e3)) set({ state: 'gone', height: null });
}

// ------------------------------------------------------------------ Eingehendes Geld (Plan Schritt 3)
// Je eigene Adresse merkt sich der Browser (K.marks "coins:Kette Adresse"), was dort schon bekannt ist: {s: Summen, h: Hoehe, c: Coins,
// die warten oder juenger als 20 Bloecke sind}. Aendern sich die Summen, wird die Liste der Coins geholt; ein Coin, den niemand kennt
// und der nicht aus einer eigenen Zahlung kommt, ist eingehendes Geld. Beim allerersten Mal gilt alles als bekannt
const YOUNG = 20;
const brief = (c) => `${String(c.txid).slice(0, 12)}:${c.vout}`;
const sums = (a) => [a.confirmed, a.unconfirmed, a.immature, a.maturing, a.held, a.held_coins, a.held_unchecked, a.coins, a.announced].map((v) => v || 0).join(' ');
function known(coins, was, s) {
  const h = coins.reduce((x, c) => Math.max(x, c.height ? c.height + Math.max(0, (c.confirmations || 1) - 1) : 0), was?.h || 0);
  return { s, h, c: coins.filter((c) => !c.height || c.height > h - YOUNG).map(brief).slice(0, 600) };
}
let looking = false;
/** Nach jedem frischen Guthaben: `list` = wallets der Box, `pot` = der Account, dem sie gehoeren */
export async function look(list, pot) {
  if (looking || !book.ready() || !K.marks.ready() || !list?.length) return;
  looking = true;
  const here = () => X.pot() === pot && book.ready() && K.marks.ready(), news = [];
  try {
    for (const w of list) for (const a of w.addresses || []) {
      if (!here()) return;
      if (!a.ready || !a.address) continue;
      const key = `${w.chain} ${a.address}`, was = K.marks.get('coins', key), s = sums(a);
      if (was?.s === s) continue;
      if (w.chain === ARC && past) past.old = true;
      if (!was && !a.coins && !a.announced) { K.marks.set('coins', key, { s, h: 0, c: [] }); continue; }
      let coins;
      try { coins = (await X.api(`/api/coins?chain=${encodeURIComponent(w.chain)}&addr=${encodeURIComponent(a.address)}&show=1`)).coins || []; } catch { continue; }
      if (!here()) return;
      // der erste Blick auf diese Adresse: was da liegt, gilt als bekannt; nur was ein eigener Account geschickt hat, bekommt seine Zeile
      if (!was) for (const id of new Set(rows().filter((x) => x.chain === w.chain && x.kind === 'out' && (x.n || 0) !== (pot.n || 0)).flatMap((x) => x.txids || []))) {
        const cs = coins.filter((c) => c.txid === id);
        if (cs.length) await fromMe(w.chain, a, pot.n || 0, cs);
      }
      if (!was || await sift(w.chain, a, was, coins, pot.n || 0, news)) { if (here()) K.marks.set('coins', key, known(coins, was, s)); }
    }
  } finally { looking = false; if (news.length && book.ready()) announce(news); }
}
/** Die neuen Coins einer Adresse einordnen. false: ein Absender war gerade nicht zu lesen, der naechste Takt sieht noch einmal nach */
async function sift(chain, a, was, coins, n, news) {
  const fresh = new Map();
  for (const c of coins) if ((!c.height || c.height > was.h - YOUNG) && !was.c.includes(brief(c)) && c.held !== 'unchecked') fresh.set(c.txid, [...(fresh.get(c.txid) || []), c]);
  // solange ein Coin wartet, weiss niemand, ob eine Inschrift oder Runen auf ihm liegen: gemeldet wurde er als Geld, sein Block berichtigt es
  for (const c of coins) if (c.held && c.held !== 'unchecked') {
    const x = book.map().get(`in ${chain} ${c.txid} ${n}`);
    if (!x || x.what || coins.some((o) => o.txid === c.txid && !o.held)) continue;
    const now = { ...x, what: c.held };
    put(now); told(now);
  }
  let all = true;
  const blocks = [];
  for (const [txid, cs] of fresh) {
    const c = cs[0], sats = cs.reduce((s, x) => s + Number(x.sats), 0), own = about(chain, txid);
    if (c.coinbase) { blocks.push(...cs); continue; }
    if (quiet.has(`${chain} ${txid}`)) continue;
    if (own.length) { await fromMe(chain, a, n, cs); continue; }
    if (c.pegout) {   // aus MWEB herausgezogen: die Zahlung steht schon da
      const o = rows().find((x) => x.chain === chain && x.kind === 'mwebout' && x.addr === a.address && Number(x.sats) === sats && !x.landed && x.state !== 'no');
      if (o) { put({ ...o, landed: true, state: 'in', next: '', height: c.height || o.height }); continue; }
    }
    const t = await origin(chain, txid);
    if (!t) { all = false; continue; }
    const ours = await X.ours(chain), from = (t.inputs || []).map((i) => i.address).filter(Boolean);
    if (from.some((x) => ours.has(x))) continue;   // selbst gesendet, von einem anderen Geraet aus oder frueher: Wechselgeld
    // ein kleiner Betrag mit einem Befehl von Omnilayer ist ein Token oder ein Eintrag, kein Geld. Anderes mit Datenfeld ist Geld: eine Bezahlung oder eine Notiz
    const cmd = sats <= 10000 ? t.outputs?.find((o) => o.omni != null) : null, data = cmd && (OMNI[cmd.omni] || 'tokens');
    const via = c.pegout ? 'MWEB' : X.via?.(from[0]) || '';
    const x = await arrive({ chain, n, txid, sats, mine: a.address, addr: via ? '' : from[0] || '', name: from[0] && !via ? await X.whoIs(chain, from[0]).catch(() => '') : '', height: c.height, at: (t.time || t.seen || 0) * 1000 || Date.now(),
      ...(c.held ? { what: c.held } : data ? { what: data } : {}), ...(via ? { via } : {}) });
    if (x && x.what !== 'reserve') news.push(x);   // dass reserviert ist und bis wann, meldet buy.js nach dem Block
  }
  if (blocks.length) mined(chain, n, blocks);
  return all;
}
/** Zwischen eigenen Accounts: beim Empfaenger steht es auch, gemeldet wird es nicht. `cs`: seine Coins aus dieser Transaktion */
async function fromMe(chain, a, n, cs) {
  const o = about(chain, cs[0].txid).find((x) => x.kind === 'out' && (x.n || 0) !== n);
  if (o) await arrive({ chain, n, txid: cs[0].txid, sats: cs.reduce((s, x) => s + Number(x.sats), 0), mine: a.address, addr: o.from || '', name: `Account ${(o.n || 0) + 1}`, height: cs[0].height, at: o.at });
}
const OMNI = { 22: 'reserve', 70: 'issuer', 200: 'data' };   // Befehle von Omnilayer, die dem Empfaenger keine Token bringen
/** Woher eine Transaktion kommt (oeffentliche Seite der Box); null: gerade nicht zu lesen; {}: auch beim dritten Mal nicht */
async function origin(chain, txid) {
  const k = `${chain} ${txid}`;
  try {
    const r = await fetch(`/r/explorer/tx?args=${encodeURIComponent(JSON.stringify({ chain, txid }))}`, { cache: 'no-store' }).then((x) => x.json());
    if (r.ok) return r.result;
  } catch { /* unten */ }
  tries.set(k, (tries.get(k) || 0) + 1);
  return tries.get(k) < 3 ? null : {};
}
/** Ein Geldeingang als Eintrag; null, wenn er schon da steht */
async function arrive({ chain, n, txid, height = null, at = Date.now(), ...o }) {
  const id = `in ${chain} ${txid} ${n}`;
  if (book.map().has(id)) return null;
  const x = { kind: 'in', done: false, txids: [txid], ...o, id, chain, n, at: Math.min(at, Date.now()), height: height || null, state: height ? 'in' : 'way' };
  await put(x);
  return x;
}
/** Etwas, von dem die Seite schon weiss, dass es kommt (Faucet) */
export const coming = (o) => arrive({ n: 0, ...o });
/** Neue MWEB-Coins aus dem Scan, die nicht aus einer eigenen Sendung stammen (mweb.js): [{n, id, sats, height, at}]. Ihre Kennung bleibt
 *  hier: danach wird die Box nie gefragt, sonst wuesste sie, welche MWEB-Coins zu wem gehoeren */
export async function mwebCame(chain, coins) {
  if (!book.ready()) return;
  const news = [];
  for (const c of coins) { const x = await arrive({ chain, n: c.n, txid: c.id, txids: [], done: true, sats: c.sats, height: c.height, at: c.at, via: 'MWEB' }); if (x) news.push(x); }
  if (news.length) announce(news);
}
/** Selbst geschuerft: eine Zeile je Tag */
function mined(chain, n, cs) {
  const days = new Map();
  for (const c of cs) {
    const at = Date.now() - Math.max(0, (c.confirmations || 1) - 1) * K.pace(chain) * 1000, d = new Date(at), id = `mined ${chain} ${n} ${d.getFullYear()}-${d.getMonth() + 1}-${d.getDate()}`;
    const x = days.get(id) || { at: 0, ids: { ...book.map().get(id)?.ids } };
    x.at = Math.max(x.at, at); x.ids[brief(c)] = Number(c.sats);
    days.set(id, x);
  }
  for (const [id, x] of days) put({ id, chain, n, kind: 'mined', state: 'in', done: true, at: Math.max(x.at, book.map().get(id)?.at || 0), ids: x.ids, count: Object.keys(x.ids).length, sats: Object.values(x.ids).reduce((s, v) => s + v, 0) });
}
/** Was hierher unterwegs ist und nicht aus diesem Wallet stammt (sat), fuer die Zeile unter dem Guthaben */
export const onWay = (chain, address) => rows().filter((x) => x.kind === 'in' && x.state === 'way' && x.chain === chain && x.mine === address && !x.what).reduce((s, x) => s + Number(x.sats || 0), 0);

/** Ist hier gerade eine eigene Zahlung unterwegs? Dann ist, was wartet und niemand geschickt hat, ihr Wechselgeld */
export const paying = (chain) => rows().some((x) => x.chain === chain && x.state === 'way' && !['in', 'mined'].includes(x.kind) && (x.n || 0) === (X.pot()?.n || 0));

// ------------------------------------------------------------------ Meldung oben (notify.js)
const what = (x) => ({ tokens: 'Tokens', runes: 'Runes', reserve: 'A reservation of your offer', issuer: 'The role of issuer', data: 'A note' }[x.what] || (x.what ? 'An inscription' : ''));
const money = (x) => `${X.pep(x.sats)} ${X.unit(x.chain)}`;
const said = (x) => `${what(x) || `+${money(x)}`}${x.name ? ` from ${x.name}` : x.via ? ` from ${x.via}` : ''} ${x.state === 'way' ? `– on the way, ${K.nextBlock(x.chain)}` : ['tokens', 'runes'].includes(x.what) ? 'have arrived' : 'has arrived'}`;
function announce(news) {
  if (!X.note) return;
  if (news.length > 3) {
    for (const chain of new Set(news.map((x) => x.chain))) {
      const l = news.filter((x) => x.chain === chain), sats = l.filter((x) => !x.what).reduce((s, x) => s + Number(x.sats), 0);
      X.note.add({ id: `in many ${chain}`, kind: 'ok', type: 'in', text: `${l.length} payments came in${sats ? `: +${X.pep(sats)} ${X.unit(chain)}` : ''}`, data: { chain, n: l[0].n } });
    }
  } else for (const x of news) X.note.add({ id: x.id, kind: 'ok', type: 'in', text: said(x), data: { chain: x.chain, n: x.n, id: x.id } });
  // Meldungen mit eigenem Typ raeumt notify.js nicht von selbst weg
  X.note.all('in').slice(8).forEach((i) => X.note.remove(i.id));
}
const told = (x) => { if (X.note?.get(x.id)) X.note.update(x.id, { text: x.state === 'gone' ? `${money(x)} never arrived: the payment is no longer on its way` : said(x) }); };
/** Der Meldungs-Typ "in"; einmal beim Start */
export const notices = () => X.note.register('in', { passes: true,
  html: (i) => `<span class="nf-txt">${e(i.text)}</span><div class="nf-acts"><button type="button" data-act="show">Show</button></div>`,
  act: (i) => { sel = i.data?.id || ''; X.show(i.data?.chain, i.data?.n || 0); },
});

// ------------------------------------------------------------------ Was andere Teile der Seite daraus brauchen
/** An wen auf dieser Kette zuletzt gezahlt wurde, jeder einmal: [{to, name, addr}]. `fits(an wen)`: fuer Token und Inschriften zaehlt auch,
 *  wem man solche schickte, aber nur, was dort als Empfaenger geht */
export function recent(chain, most = 4, fits = null) {
  const seen = new Set(), out = [], kinds = fits ? ['out', 'token', 'nft', 'insc'] : ['out'];
  for (const x of rows().filter((r) => r.chain === chain && kinds.includes(r.kind) && r.state !== 'no' && (r.to || r.addr)).sort(newest)) {
    const k = x.name || x.addr || x.to;
    if (seen.has(k) || (fits && !fits(target(x)))) continue;
    seen.add(k); out.push({ to: target(x), name: x.name || '', addr: x.addr || '' });
    if (out.length >= most) break;
  }
  return out;
}
/** Was mit einem Ding zuletzt geschah. `item`: seine Kennung, `span`: von bis (NFTs); beides gab sein Formular der Zeile mit, dazu `goes`: es geht
 *  damit weg, `qty`: so viel davon. -> {busy: steht noch in keinem Block oder das Protokoll hat noch nicht geurteilt, height, txid, to, text, goes, fresh: damit entstand es} oder null */
export function fate(chain, item, { n = X.pot()?.n || 0, at = null } = {}) {
  const x = rows().filter((r) => r.item === item && r.chain === chain && (r.n || 0) === n && r.state !== 'no' && !r.no && (at === null || !r.span || (r.span[0] <= at && at <= r.span[1]))).sort(newest)[0];
  return x ? { busy: onTheWay(x), height: x.height, txid: last(x), to: whom(x), text: x.text || '', goes: !!x.goes, fresh: !!x.fresh, at: x.at } : null;
}
const onTheWay = (x) => x.state === 'send' || x.state === 'way' || (x.state === 'in' && !!x.asks?.length && !x.ok && !x.no);
/** So viel davon ist gerade unterwegs (kleinste Einheit) */
export const flying = (chain, item, n = X.pot()?.n || 0) => rows().filter((r) => r.item === item && r.chain === chain && (r.n || 0) === n && r.qty && onTheWay(r)).reduce((s, r) => s + BigInt(r.qty), 0n);
/** Neues, das noch in keinem Block steht: Zeilen mit `fresh` (so heisst es) und einer Kennung, die mit `prefix` anfaengt -> [{item, title, span, txid, text}]. Mit einem anderen
 *  Feld `f` die Zeilen, die es haben, und sein Inhalt dazu: 'sale' {what, price, addr} (ein Angebot auf dem Weg an eine Boerse); bei Omnilayer 'pend' {addr, burn | back: Menge},
 *  'once' (was man bis zu seinem Block nicht noch einmal anbietet), 'into' (der Verkauf, in den man einkauft) */
export const going = (chain, prefix, n = X.pot()?.n || 0, f = 'fresh') => rows().filter((r) => r[f] && r.chain === chain && (r.n || 0) === n && r.item?.startsWith(prefix) && onTheWay(r)).sort(newest)
  .map((r) => ({ item: r.item, title: r.fresh, span: r.span, txid: last(r), text: r.text || '', [f]: r[f] }));
/** Was das Protokoll zu einem Befehl sagt -> {height: 0 = noch in keinem Block, gone: er wartet nirgends mehr, why: '' = er gilt, sonst der Grund, null = noch kein Urteil} */
export async function verdict(chain, proto, txid) {
  const s = (await X.api('/api/txstate', { list: [[chain, txid]] })).states?.[0];
  if (!s?.height) return { height: 0, gone: !!s && !s.known && !!s.sure, why: null };
  return { height: s.height, gone: false, why: await PROTO[proto][1](chain, txid, s.height, new Map()) };
}
/** Wohin die letzte Zahlung an diesen Namen auf dieser Kette ging */
export const paidTo = (chain, name) => rows().filter((x) => x.chain === chain && x.kind === 'out' && x.name === name && x.state !== 'no' && x.addr).sort(newest)[0]?.addr || '';
/** Unter welchem Namen an diese Adresse schon einmal gezahlt wurde */
export const nameOf = (chain, address) => rows().filter((x) => x.chain === chain && x.kind === 'out' && x.addr === address && x.name).sort(newest)[0]?.name || '';
/** Die juengste eigene Zahlung dieses Tages, fuer die Leiste unten: {text, state} */
export function latest() {
  const x = rows().filter((r) => !['in', 'mined'].includes(r.kind) && Date.now() - r.at < DAY).sort(newest)[0];
  return x ? { text: title(x), state: x.state === 'send' ? (x.lost ? 'not sure whether it went out' : 'sending') : x.state === 'way' ? 'on the way' : x.no ? 'refused' : x.ok ? 'done' : x.state === 'in' ? 'in a block' : 'not sent' } : null;
}

// ------------------------------------------------------------------ tARC: der ganze Verlauf aus der Chain
let past = null;   // {items, more, at, old, run}
async function ask(more = false) {
  const p = (past ??= { items: [], more: false, at: 0, old: true, run: null });
  if (p.run) return;
  p.run = X.api(`/api/arc/history${more && p.items.length ? `?before=${p.items.at(-1).txid}` : ''}`);
  try {
    const r = await p.run;
    if (past !== p) return;
    if (more) p.items.push(...r.items);
    else {   // die neue erste Seite schliesst an das Bekannte an, sonst faengt die Liste neu an
      const at = r.items.length ? p.items.findIndex((x) => x.txid === r.items.at(-1).txid) : -1;
      p.items = at >= 0 ? [...r.items, ...p.items.slice(at + 1)] : r.items;
      if (at < 0) p.more = r.more;
    }
    if (more || !p.items.length) p.more = r.more;
    if (r.height) tips[ARC] = r.height;
    p.old = false; p.why = '';
  } catch (err) {
    if (past !== p) return;
    if (err.status === 409) { p.items = []; p.old = true; } else p.why = err.message;
  } finally { p.run = null; p.at = Date.now(); if (past === p) X.changed?.(); }
}
const RECORD = { message: 'message', name: 'name entry', file: 'file', entry: 'post or entry' };
/** Eine Zeile der Chain als Eintrag */
function line(i) {
  const o = { id: `c ${i.txid}`, chain: ARC, n: 0, at: (i.time || 0) * 1000, txids: [i.txid], height: i.height, state: 'in', done: (tips[ARC] || 0) - i.height + 1 >= DEEP, fee: i.fee, chained: true };
  if (i.mined) return { ...o, kind: 'mined', count: 1, sats: i.in, day: new Date(o.at).toDateString() };
  if (i.record) return { ...o, kind: 'record', record: i.record, day: new Date(o.at).toDateString() };
  const w = [...(i.with || [])].sort((a, b) => b.sats - a.sats), first = w[0], out = i.out > i.in, name = first?.tag ? `@${first.tag}` : first ? X.tag?.(first.address) || '' : '';
  return { ...o, kind: out ? (first ? 'out' : 'self') : 'in', sats: out ? w.reduce((s, x) => s + x.sats, 0) : i.in - i.out, addr: first?.address || '', to: name || first?.address || '', name, others: Math.max(0, w.length - 1) };
}
/** Eigene Zeilen und die der Chain; was dieselbe Transaktion meint, steht einmal da. Nachrichten und Gemintes eines Tages in einer Zeile */
function withChain(own) {
  const have = new Set(own.flatMap((x) => x.txids || [])), from = past?.more ? (past.items.at(-1)?.time || 0) * 1000 : 0;
  const out = [];
  for (const x of [...own.filter((o) => o.at >= from), ...(past?.items || []).filter((i) => !have.has(i.txid)).map(line)].sort(newest)) {
    const p = out.at(-1);
    if (p && x.chained && p.chained && ['record', 'mined'].includes(x.kind) && p.kind === x.kind && p.day === x.day) {
      if (x.kind === 'mined') { p.count++; p.sats += x.sats; } else p.parts[x.record] = (p.parts[x.record] || 0) + 1;
      continue;
    }
    out.push(x.kind === 'record' ? { ...x, parts: { [x.record]: 1 } } : x);   // `parts` waechst mit jeder weiteren desselben Tages
  }
  return out;
}

// ------------------------------------------------------------------ Die Liste
const MORE = 20;
let sel = '';                // der ausgewaehlte Eintrag
const shown = new Map();     // "Kette Account" -> so viele Zeilen sind zu sehen
const tail = (a) => (String(a).length > 24 ? `${String(a).slice(0, 10)}…${String(a).slice(-4)}` : String(a));
const whom = (x) => x.name || (x.addr || x.to ? tail(x.addr || x.to) : '');
const many = (n, t) => `${n} ${n === 1 ? t : t === 'post or entry' ? 'posts and entries' : t.endsWith('y') ? `${t.slice(0, -1)}ies` : `${t}s`}`;
function title(x) {
  switch (x.kind) {
    case 'out': return `To ${whom(x) || 'another address'}${x.others ? ` and ${x.others} more` : ''}`;
    case 'in': return what(x) ? `${what(x)} from ${whom(x) || 'someone'}` : whom(x) ? `From ${whom(x)}` : x.via ? `From ${x.via}` : 'Received';
    case 'self': return x.text || 'To your own address';
    case 'mined': return `Mined · ${many(x.count || 1, 'coin')}`;
    case 'record': return Object.entries(x.parts).map(([k, n]) => many(n, RECORD[k] || 'entry')).join(' · ');
    default: return x.text || { merge: 'Coins merged into one', mweb: 'Moved to MWEB', mwebout: 'Moved out of MWEB' }[x.kind] || 'Transaction';
  }
}
/** Wann: "just now", "12 min ago", "10:42", "yesterday", "24 Dec" */
export function ago(at) {
  const d = new Date(at), now = new Date(), s = (now - d) / 1000, day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  if (!at) return '';
  if (s < 60) return 'just now';
  if (s < 3600) return `${Math.floor(s / 60)} min ago`;
  const n = Math.round((day(now) - day(d)) / DAY), clock = d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' });
  if (n < 1) return clock;
  if (n === 1) return `yesterday, ${clock}`;
  return `${d.getDate()} ${d.toLocaleDateString('en-US', { month: 'short' })}${d.getFullYear() === now.getFullYear() ? '' : ` ${d.getFullYear()}`}`;
}
const PAID = ['out', 'in', 'self'];
function tag(x) {
  if (x.state === 'send') return `<span class="tag wait">${x.lost ? 'not sure' : 'sending'}</span>`;
  if (x.state === 'way') return '<span class="tag wait">on the way</span>';
  if (x.state === 'no') return '<span class="tag warnt">not sent</span>';
  if (x.state === 'gone') return '<span class="tag warnt">not confirmed</span>';
  if (x.no) return '<span class="tag warnt">refused</span>';
  return x.done ? '' : `<span class="tag ok">${PAID.includes(x.kind) ? 'arrived' : x.ok ? 'done' : 'in a block'}</span>`;
}
function under(x) {
  const t = ago(x.at), n = deep(x);
  if (x.state === 'send') return x.lost ? `${t} · nobody can say yet whether it went out. Look at your coins before you send again` : `${t} · on its way out`;
  if (x.state === 'way') return `${t} · ${x.why || (x.mw || !K.pace(x.chain) ? 'waits for its block' : `waits for the ${K.nextBlock(x.chain)}`)}`;
  if (x.state === 'no') return `${t} · ${x.why || 'nothing went out'}`;
  if (x.state === 'gone') return `${t} · no longer waiting and in no block: the coins are where they were`;
  if (x.no) return `${t} · ${x.no}`;
  return x.done || !n ? `${t}${x.why ? ` · ${x.why}` : ''}` : `${t} · ${n} confirmation${n === 1 ? '' : 's'}`;
}
const LOOK = { out: ['↑', 'out'], in: ['↓', 'inc'], mined: ['↓', 'inc'], self: ['⇄', ''], merge: ['⇄', ''], mweb: ['⇄', ''], mwebout: ['⇄', ''], swap: ['⇄', ''], record: ['✎', ''] };
function row(x) {
  const [icon, cls] = LOOK[x.kind] || ['▣', ''], on = sel === x.id, u = e(X.unit(x.chain)), dead = ['no', 'gone'].includes(x.state);
  const add = more(x), can = !!add;
  const amount = !x.sats || (x.kind === 'in' && x.what) ? '' : `${cls === 'inc' ? '+' : cls === 'out' || !['mweb', 'mwebout', 'self', 'merge'].includes(x.kind) ? '−' : ''}${X.pep(x.sats)} <small>${u}</small>`;
  return `<div class="li act${on && can ? ' on' : ''}"${can ? ` role="button" tabindex="0" data-k aria-expanded="${on}"` : ''} data-id="${e(x.id)}"><span class="ai ${dead ? '' : cls}" aria-hidden="true">${icon}</span>
    <div class="acw"><b>${e(title(x))}</b> ${tag(x)}<div class="muted small">${e(under(x))}</div></div><div class="amt ${cls === 'inc' && !dead ? 'pos' : 'neg'}">${amount}</div></div>${on ? add : ''}`;
}
/** Unter dem ausgewaehlten Eintrag: was man damit tun kann, und das Technische klein */
function more(x) {
  const one = !x.parts || Object.values(x.parts).reduce((s, n) => s + n, 0) === 1, id = one && !(x.kind === 'mined' && x.count > 1) && last(x), link = id && !(x.mw && x.kind !== 'mwebout') && X.txLink(x.chain, id), person = !!x.name && X.talks(x.name);
  const pay = x.kind === 'out' && target(x) ? (x.state === 'no' ? 'Try again' : x.name ? `Pay ${x.name} again` : 'Pay this address again') : x.kind === 'in' && x.name && !x.via && !x.gift ? `Pay ${x.name}` : '';
  const facts = [x.addr && x.kind !== 'record' ? `${x.kind === 'in' ? 'from' : 'to'} ${x.addr}` : '', x.fee ? `fee ${X.pep(x.fee)} ${X.unit(x.chain)}` : '', (x.count || 0) > 1 && x.txids && x.kind !== 'mined' ? `${x.count} transactions` : ''].filter(Boolean).join(' · ');
  if (!pay && !person && !link && !facts) return '';
  return `<div class="actmore">${pay || person || link ? `<div class="row tight">${pay ? `<button type="button" class="sm" data-a="pay">${e(pay)}</button>` : ''}${person ? `<button type="button" class="alt sm" data-a="msg">Message ${e(x.name)}</button>` : ''}${link ? `<a class="link small" href="${e(link)}" target="_blank" rel="noopener">Show transaction</a>` : ''}</div>` : ''}${facts ? `<p class="muted small brk">${e(facts)}</p>` : ''}</div>`;
}
/** Die Liste der gewaehlten Kette und des offenen Accounts in `el` zeichnen (nur, was sich geaendert hat) */
export function draw(el) {
  if (!el) return;
  if (!book.ready()) return X.putHtml(el, '<p class="muted">Loading …</p>');
  const chain = X.chain(), n = X.pot()?.n || 0, at = `${chain} ${n}`, arc = chain === ARC && !n;
  if (arc && (!past || (!past.run && (past.old || Date.now() - past.at > 300e3) && Date.now() - past.at > 5000))) ask();
  const own = rows().filter((x) => x.chain === chain && (x.n || 0) === n), all = arc ? withChain(own) : own.sort(newest);
  const most = shown.get(at) || MORE, left = all.length > most || (arc && past?.more);
  const html = !all.length ? (arc && past?.run ? '<p class="muted">Loading …</p>' : `<div class="empty"><p>Nothing here yet.</p><p class="muted">${arc && past?.why ? e(past.why) : 'What you send and what arrives shows up here. The list is kept in this browser only, encrypted.'}</p></div>`)
    : `<div class="list log acts" data-keys>${all.slice(0, most).map(row).join('')}</div>${left ? '<div class="row"><button type="button" class="link" data-more>Show more</button></div>' : ''}`;
  if (el._html === html) return;
  const f = el.contains(document.activeElement) ? document.activeElement.closest('[data-id]')?.dataset.id : null;
  X.putHtml(el, html);
  el.querySelectorAll('.act').forEach((r) => {
    if (!r.hasAttribute('role')) return;
    const x = all.find((y) => y.id === r.dataset.id), pick = () => { sel = sel === x.id ? '' : x.id; draw(el); };
    r.onclick = pick;
    r.onkeydown = (ev) => { if (ev.target === r && (ev.key === 'Enter' || ev.key === ' ')) { ev.preventDefault(); pick(); } };
    const m = r.nextElementSibling?.classList.contains('actmore') ? r.nextElementSibling : null, on = (a, h) => { const b = m?.querySelector(`[data-a="${a}"]`); if (b) b.onclick = h; };
    on('pay', () => X.pay({ chain, to: target(x), amount: x.kind === 'out' && x.sats ? X.pep(x.sats).replace(/,/g, '') : '', mweb: !!x.mw }));
    on('msg', () => X.message(x.name));
  });
  const b = el.querySelector('[data-more]');
  if (b) b.onclick = async () => { b.disabled = true; shown.set(at, most + MORE); if (arc && past?.more && all.length <= most + MORE) await ask(true); draw(el); };
  if (f) el.querySelector(`[data-id="${CSS.escape(f)}"]`)?.focus({ preventScroll: true });
}
/** Den ausgewaehlten Eintrag ins Bild holen (aus einer Meldung heraus) */
export function reveal(el) { el?.querySelector('.act.on')?.scrollIntoView({ block: 'nearest' }); }
