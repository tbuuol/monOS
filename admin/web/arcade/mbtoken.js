// MoonBrix: Token, NFTs und die Boerse im Wallet (Regeln: /state/log/moonbrix-offen-plan-2026-12-25.md; so seit Paket 6: Plan
// /state/log/website-plan-2026-12-26.md). Mengen sind im Protokoll immer die kleinste Einheit: teilbar 1 = 0,00000001, unteilbar 1 = 1. Hier wird
// mit BigInt gerechnet, angezeigt mit Kommastellen.
// Boerse ohne gesperrte Coins: anbieten (31), annehmen (33), bezahlen (34). Drei Bestaende: frei, angeboten, reserviert. Bezahlt wird immer
// genau der volle Preis der Annahme, ganz oder gar nicht; das Bezahlen uebernimmt buy.js.
//
// Halten, senden, handeln: der offene Account (H.me). Einen Namen hat nur Account 1 (H.main): dort entstehen neue Token und NFTs.
import * as MB from './moonbrix.js?v=10';
import * as TD from './tokdata.js?v=2';
import * as KIT from './kit.js?v=6';
import * as ST from './steps.js?v=3';
import * as PT from './parts.js?v=3';
import * as MF from './mbfiles.js?v=3';
import * as BUY from './buy.js?v=3';

let X = null, H = null;
/** `h`: die Helfer aus mbtools.js (Kette, Lesen, Auswaehlen) */
export function setup(ctx, h) { X = ctx; H = h; BUY.way('mb', WAY); }
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { fresh.clear(); }

const NFT = 4, WINDOW = 42, PAGE = 50, TICKER = /^[A-Z0-9]{3,5}$/;
const KINDS = ['fixed amount, whole pieces', 'more can be minted, whole pieces', 'fixed amount, can be split', 'more can be minted, can be split', 'NFT collection'];
const e = (s) => X.esc(s), at = (el, s) => el.querySelector(s), bytes = (t) => new TextEncoder().encode(t).length;
const ids = (f, t) => (Number(f) === Number(t) ? `${f}` : `${f}–${t}`);
const price = (v, net = H.net()) => ST.coins(net, v);
const what = (o, n = o.amount) => (o.from != null ? `${o.ticker} ${ids(o.from, o.to)}` : `${PT.fmt(n, o.decimals)} ${o.ticker}`);
const table = (heads, rows) => `<div class="mbscroll"><table class="tbl"><tr>${heads.map((h) => `<th>${h}</th>`).join('')}</tr>${rows.join('')}</table></div>`;
const one = () => (X.pot().n ? '<p class="muted small">It arrives on Account 1: the name it belongs to is there.</p>' : '');
/** Was es kostet, eine Zahlung an diese Adresse zu sein (fuer Preise) */
const dusts = new Map();
async function dust(net, addr) { const k = `${net} ${addr}`; if (!dusts.has(k)) dusts.set(k, BigInt(await X.dustFor(net, addr))); return dusts.get(k); }
/** Die Properties auf den eigenen IPs: nur ihr Besitzer mintet und setzt das Bild des Herausgebers */
async function myProps(mine) {
  const l = await Promise.all((mine?.ips || []).map((x) => H.mb('mb_ip', [x.tld, x.ip]).catch(() => null)));
  return (await Promise.all(l.flatMap((x) => x?.properties || []).map((t) => H.mb('mb_property', [t]).catch(() => null)))).filter(Boolean);
}
const sumOf = (b) => ['free', 'offered', 'reserved'].reduce((a, k) => a + BigInt(b[k] || 0), 0n);
/** Kleine Zahlen an den Reitern: aus den Bestaenden, die ohnehin gelesen sind */
const tally = (bal) => { const l = (bal || []).filter((b) => sumOf(b) > 0n); H.count({ tok: l.filter((b) => b.kind !== NFT).length, nft: Number(l.filter((b) => b.kind === NFT).reduce((a, b) => a + sumOf(b), 0n)) }); };
/** Der Knopf "Get a name", wenn etwas Neues einen braucht */
function needName(a, title, text) { a.innerHTML = `${PT.head(title)}${PT.empty(text, 'Get a name', 'name')}`; PT.does(a, { name: () => H.go('names') }); return true; }

// ------------------------------------------------------------------ Name und Ticker von etwas Neuem
/** Vorschlaege fuer den Ticker aus dem Namen */
function tickers(name) {
  const w = name.toUpperCase().normalize('NFD').replace(/[^A-Z0-9 ]+/g, '').split(/\s+/).filter(Boolean), all = w.join('');
  return [...new Set([w.length === 1 ? all : '', w.map((x) => x[0]).join(''), all.slice(0, 4), all.slice(0, 3), all.slice(0, 5), ...[1, 2, 3].map((n) => `${all.slice(0, 4)}${n}`)])].filter((t) => TICKER.test(t));
}
/** Zwei Felder: der Ticker wird aus dem Namen vorgeschlagen, solange niemand selbst einen schreibt; beides gibt es auf einer Kette nur einmal (D22).
 *  -> {good(still): {name, ticker}, ticker()} */
function called(el, { id, d, label, hint, changed, next }) {
  el.innerHTML = '<div class="n1"></div><div class="n2"></div>';
  const free = async (t) => !await H.mb('mb_property', [t]);
  let turn = 0;
  const suggest = async (x) => {
    const n = ++turn, own = () => d.ticker && d.ticker !== d.hint;
    if (own()) return;
    for (const t of tickers(x)) {
      if (t !== d.hint && !await free(t)) continue;
      if (n === turn && !own() && tic.input.isConnected && t !== d.ticker) { d.hint = t; tic.set(t); }
      return;
    }
  };
  // den Namen vergleicht die Kette ohne Gross und Klein (rules.rs); wer ihn schon hat, weiss nur der Explorer der Box
  const taken = async (x) => (await H.xapi(`tokens?q=${encodeURIComponent(x.toLowerCase())}`).catch(() => null))?.tokens?.some((t) => t.name.toLowerCase() === x.toLowerCase());
  const nm = PT.field(at(el, '.n1'), { id: `${id}n`, label, hint, d, f: 'name', empty: 'It needs a name.', changed, next: () => tic.input.focus(), check: async (x) => {
    if (bytes(x) > 64) return 'At most 64 letters.';
    suggest(x).catch(() => {});
    return await taken(x) ? `Something here is called “${x}” already.` : '';
  } });
  const tic = PT.field(at(el, '.n2'), { id: `${id}t`, label: 'Ticker', hint: '3–5 letters or digits', d, f: 'ticker', upper: true, attrs: 'maxlength="5"', empty: 'It needs a ticker, e.g. GOLD.', changed, next,
    check: async (t) => (!TICKER.test(t) ? '3–5 letters or digits, no spaces' : await free(t) ? { ok: `${t} is free ✓` } : `${t} is taken`) });
  return { ticker: () => tic.value(), async good(still) { const name = await nm.good(still); if (!still && !tic.value()) await suggest(name); return { name, ticker: await tic.good(still) }; } };
}
const ipPick = (id, ips, d) => (ips.length > 1 ? `<label for="${id}">On your name</label><select id="${id}">${ips.map((x) => `<option value="${e(H.ipKey(x))}"${H.ipKey(x) === d.ip ? ' selected' : ''}>${e(H.full(x))}</option>`).join('')}</select>` : '');
const ipOf = (ips, d) => ips.find((x) => H.ipKey(x) === d.ip) || ips[0];

// ------------------------------------------------------------------ Token
export async function tokens(v, a, quiet) {
  const s = H.spot('tok'), me = H.me(), [bal, mine] = await Promise.all([H.mb('mb_balances', [me]), H.mb('mb_owner', [H.main()])]), made = await myProps(mine), props = made.filter((p) => p.kind !== NFT);
  const have = (bal || []).filter((b) => b.kind !== NFT), own = [...have, ...props.filter((p) => !have.some((b) => b.ticker === p.ticker)).map((p) => ({ ...p, free: '0', offered: '0', reserved: '0' }))];
  const mints = (t) => props.find((p) => p.ticker === t && (p.kind === 1 || p.kind === 3)), fly = (t) => H.flying('tok', `tok ${t}`), left = (b) => { const n = BigInt(b.free) - fly(b.ticker); return n > 0n ? n : 0n; };
  tally(bal);
  const line = (b) => PT.row({ key: b.ticker, title: b.ticker, num: PT.fmt(left(b), b.decimals), side: PT.arrow(H.href(`token/${b.ticker}`)),
    sub: `${e(b.name)}${H.fate('tok', `tok ${b.ticker}`)?.busy ? ' · <span class="going">sending …</span>' : mints(b.ticker) ? ' · yours to mint' : ''}`,
    note: [b.offered !== '0' && `${e(PT.fmt(b.offered, b.decimals))} on the DEX`, b.reserved !== '0' && `${e(PT.fmt(b.reserved, b.decimals))} reserved`].filter(Boolean).join(' · ') });
  v.innerHTML = `<h2>Your tokens</h2><div class="plist">${PT.plus('New token', own.length ? '' : 'Your own, in one minute')}${H.coming('tok ').filter((w) => !own.some((b) => w.item === `tok ${b.ticker}`)).map((w) => PT.coming(w.title)).join('')}${own.map(line).join('')}</div>
    <h2>All tokens <span class="hx">${e(H.name())}</span></h2><div class="plist all"><p class="muted">Loading …</p></div>`;
  const list = allTokens(at(v, '.all'), s, own).catch((err) => { at(v, '.all').innerHTML = `<p class="msg err">${e(KIT.say(err.message))}</p>`; });
  if (quiet) await list;   // getauscht wird erst, wenn alles da ist
  const go = await PT.picks(v, a, s, (k, x) => {
    if (!k) return newToken(a, s, mine?.ips || []);
    const p = x?.p, b = own.find((y) => y.ticker === k), f = H.fate('tok', `tok ${k}`), mint = mints(k);
    if (!b && !p) return PT.gone(a, H.net(), f, k) || PT.lost(a, s, k, k, `There is no token ${k} on ${H.name()}.`);
    // eine Sammlung: die eigenen NFTs daraus und das Minten stehen im Reiter NFTs
    const col = p?.kind === NFT, held = col && (bal || []).some((y) => y.ticker === k && sumOf(y) > 0n), issuer = col && made.some((y) => y.ticker === k);
    const n = b ? left(b) : 0n, dec = (b || p).decimals, part = b && ['offered', 'reserved'].filter((x) => b[x] !== '0').map((x) => `${PT.fmt(b[x], dec)} ${x === 'offered' ? 'on the DEX' : 'reserved by a buyer'}`);
    a.innerHTML = `${PT.head(k, (b || p).name)}${b ? `<p class="much"><b>${e(PT.fmt(n, dec))}</b> <span class="muted">free${part.length ? ` · ${e(part.join(' · '))}` : ''}</span></p>` : ''}${f?.busy ? PT.fateLine(H.net(), f) : ''}<div class="dd"></div><div class="ml"></div>`;
    const some = { ticker: k, dec, free: n };
    PT.deeds(at(a, '.dd'), s, [n > 0n && { k: 'send', t: 'Send', draw: (el) => sendTok(el, s, some) }, n > 0n && { k: 'sell', t: 'Sell', draw: (el) => sellForm(el, s, some) },
      mint && { k: 'mint', t: 'Mint', draw: (el) => mintTok(el, s, mint) },
      held && { k: 'mine', t: `Your ${k}`, main: true, run: async () => { const [r] = await H.mb('mb_nfts', [me, k, null, 1]).catch(() => []); H.go('nft', r ? `${k} ${r.from}` : '', (y) => { y.tab = k; }); } },
      issuer && { k: 'more', t: 'Mint', main: !held, run: () => H.go('nft', '', (y) => { Object.assign(PT.draft(y, 'new'), { col: k, other: false }); }) },
      !n && (b || x.sale) && { k: 'dex', t: x?.sale ? `Buy ${k}` : `${k} on the DEX`, main: !held && !issuer, run: () => H.go('dex', '', (y) => { y.tab = k; }) }]);
    if (!b && !x.sale && !held && !issuer) at(a, '.dd').innerHTML = `<p class="muted small">You have none of it, and nobody offers any right now. It belongs to ${H.xa(`ip/${p.ip}.${p.tld}`, e(`${p.ip}.${p.tld}`))}.</p>`;
    if (p) PT.fold(at(a, '.ml'), s, `mb ${H.net()} ${k}`, () => details(p));
    return true;
  }, async (k) => { const [p, l] = await Promise.all([H.mb('mb_property', [k]), H.mb('mb_offers', [k, null, 50]).catch(() => [])]); return { p, sale: l.some((o) => o.left !== '0' && o.seller !== me) }; });
  list.then(() => go.mark());
  return go;
}
/** Alle Token der Kette, seitenweise */
async function allTokens(el, s, own) {
  const l = [], most = (s.pages || 1) * PAGE;
  let last = null;
  do { last = await H.mb('mb_properties', [l.at(-1)?.ticker ?? null, PAGE]); l.push(...last); } while (last.length === PAGE && l.length < most);
  if (!el.isConnected) return;
  const rest = l.filter((p) => !own.some((b) => b.ticker === p.ticker));
  el.innerHTML = rest.length ? `${rest.map((p) => PT.row({ key: p.ticker, title: p.ticker, sub: `${e(p.name)}${p.kind === NFT ? ' · NFT collection' : ''}`, num: PT.fmt(p.total, p.decimals), note: p.kind === NFT ? 'minted' : 'in all', side: PT.arrow(H.href(`token/${p.ticker}`)) })).join('')}${last.length === PAGE ? PT.MORE : ''}` : `<p class="muted">${l.length ? 'No others yet.' : 'No token on this chain yet.'}</p>`;
  const b = at(el, '[data-more]');
  if (b) b.onclick = () => { b.disabled = true; s.pages = (s.pages || 1) + 1; H.again(); };
}
/** Was es zu einem Token noch zu wissen gibt, als HTML */
async function details(p) {
  const l = await H.mb('mb_holders', [p.ticker, null, PAGE]), me = H.me();
  return `<div class="kv"><b>Kind</b><span>${e(KINDS[p.kind] || '')}</span><b>${p.kind === NFT ? 'Minted' : 'In all'}</b><span>${e(PT.fmt(p.total, p.decimals))}</span><b>Belongs to</b><span>${H.xa(`ip/${p.ip}.${p.tld}`, e(`${p.ip}.${p.tld}`))}</span>
    ${p.owner ? `<b>Owner</b><span class="brk">${H.xa(`address/${p.owner}`, e(PT.short(p.owner)))}</span>` : ''}<b>Since</b><span>block ${e(KIT.fmt(p.h))}</span></div>
    ${l.length ? `${table(['Holder', 'Free', 'On the DEX', 'Reserved'], l.map((x) => `<tr><td>${H.xa(`address/${x.address}`, e(PT.short(x.address)))}${x.address === me ? ' (you)' : ''}</td>${['free', 'offered', 'reserved'].map((k) => `<td>${e(PT.fmt(x[k], p.decimals))}</td>`).join('')}</tr>`))}${l.length === PAGE ? `<p class="small">${H.xa(`token/${p.ticker}`, 'All holders')}</p>` : ''}` : '<p class="muted">Nobody holds any yet.</p>'}`;
}

function sendTok(el, s, o) {
  const d = PT.draft(s, 'send', o.ticker), net = H.net(), t = o.ticker;
  el.innerHTML = '<div class="af"></div><div class="tf"></div><div class="ft"></div>';
  let ft = null;
  const changed = () => ft?.changed();
  const am = PT.amount(at(el, '.af'), { id: 'ktam', unit: t, have: o.free, dec: o.dec, d, changed, next: () => to.input.focus() });
  const to = PT.to(at(el, '.tf'), { id: 'kt', net, mode: 'mb', self: H.me(), d, changed, next: () => ft.go() });
  const much = () => { try { return `${PT.fmt(am.value(), o.dec)} ${t}`; } catch { return t; } };
  ft = PT.foot(at(el, '.ft'), { id: 'ktgo', net, d, by: X.pot(), it: 'They arrive', button: () => { const r = to.target(); return `Send ${much()}${r ? ` to ${PT.toName(r)}` : ''}`; },
    make: async (still) => {
      const n = am.value(), r = await to.need(still);
      return { steps: [{ cmd: { cmd: 'tokenSend', ticker: t, amount: n, to: await PT.scriptOf(net, r.address) } }], what: `Send ${PT.fmt(n, o.dec)} ${t}?`, lines: [PT.toLine(r)], warn: PT.toWarn(r), log: { item: `tok ${t}`, qty: String(n), goes: true, ...PT.toLog(r) } };
    }, sent: () => { delete s.d.send; H.redraw('tok'); } });
}
function mintTok(el, s, p) {
  const d = PT.draft(s, 'mint', p.ticker), net = H.net();
  el.innerHTML = `<div class="af"></div><div class="ft"></div>${one()}`;
  let ft = null;
  const am = PT.amount(at(el, '.af'), { id: 'kmam', unit: p.ticker, dec: p.decimals, d, changed: () => ft?.changed(), next: () => ft.go() });
  ft = PT.foot(at(el, '.ft'), { id: 'kmgo', net, d, by: X.acct(), it: 'They arrive', button: () => { try { return `Mint ${PT.fmt(am.value(), p.decimals)} ${p.ticker}`; } catch { return 'Mint'; } },
    make: async () => { const n = am.value(); return { steps: [{ cmd: { cmd: 'mint', ticker: p.ticker, amount: n } }], what: `Mint ${PT.fmt(n, p.decimals)} ${p.ticker}?`, lines: [['Then there are', `${PT.fmt(BigInt(p.total) + n, p.decimals)} in all`]], log: { item: `tok ${p.ticker}` } }; },
    sent: () => { delete s.d.mint; H.redraw('tok'); } });
}
function newToken(a, s, ips) {
  if (!ips.length) return needName(a, 'New token', 'A token belongs to one of your names. Get a name first.');
  const d = PT.draft(s, 'new'), net = H.net();
  a.innerHTML = `${PT.head('New token')}<div class="nf"></div><div class="af"></div>
    <label class="chk"><input type="checkbox" id="ktsplit"${d.split ? ' checked' : ''}> Can be split (8 decimals)</label><label class="chk"><input type="checkbox" id="ktmore"${d.more ? ' checked' : ''}> I can mint more later</label>
    ${ips.length > 1 ? PT.extra(ipPick('ktip', ips, d), !!d.ip) : ''}<div class="ft"></div>${one()}`;
  let ft = null;
  const changed = () => ft?.changed(), dec = () => (d.split ? 8 : 0);
  let am = null;
  const amount = () => { am = PT.amount(at(a, '.af'), { id: 'ktna', label: 'How many', dec: dec(), d, changed, next: () => ft.go() }); };
  const nm = called(at(a, '.nf'), { id: 'ktn', d, label: 'Name', hint: 'e.g. Golden Apple', changed, next: () => am.input.focus() });
  amount();
  at(a, '#ktsplit').onchange = (ev) => { d.split = ev.target.checked; amount(); changed(); };
  at(a, '#ktmore').onchange = (ev) => { d.more = ev.target.checked; changed(); };
  const sel = at(a, '#ktip');
  if (sel) sel.onchange = () => { d.ip = sel.value; changed(); };
  ft = PT.foot(at(a, '.ft'), { id: 'ktngo', net, d, by: X.acct(), it: 'It is there', button: () => `Create ${nm.ticker() || 'it'}`,
    make: async (still) => {
      const { name, ticker } = await nm.good(still), n = am.value(), ip = ipOf(ips, d), kind = (d.split ? 2 : 0) + (d.more ? 1 : 0), on = { tld: ip.tld, ip: ip.ip };
      if (n <= 0n) throw new Error('How many? At least one.');
      return { steps: [{ cmd: { cmd: 'propCreate', ...on, kind, name, ticker, supply: d.more ? undefined : n } }, ...(d.more ? [{ cmd: { cmd: 'mint', ticker, amount: n } }] : [])], what: `Create ${ticker}?`, ok: 'Create it',
        lines: [['Name', name], ['Amount', `${PT.fmt(n, dec())} ${ticker}${d.more ? ', more later whenever you like' : ', never more'}`], ['Belongs to', H.full(ip)]], log: { text: `Create ${ticker}`, item: `tok ${ticker}`, fresh: ticker } };
    }, sent: () => { delete s.d.new; H.redraw('tok'); } });
  return true;
}

// ------------------------------------------------------------------ Verkaufen (Token und NFTs)
/** `o`: {ticker, dec, free} oder ein NFT {ticker, from, max: bis dahin reicht die lueckenlose Reihe} */
function sellForm(el, s, o) {
  const nft = o.from != null, t = o.ticker, d = PT.draft(s, 'sell', nft ? `${t} ${o.from}` : t), net = H.net(), me = H.me();
  el.innerHTML = `<div class="af"></div><div class="pf"></div><p class="muted small each" data-still></p>${PT.extra(`<label for="ksw">Buyers pay within (blocks, 1–255)</label><input id="ksw" type="number" min="1" max="255" value="${e(d.window || WINDOW)}"><p class="muted small win"></p>`, !!d.window)}<div class="ft"></div>`;
  let ft = null;
  const win = () => Number(d.window || WINDOW), said = () => { at(el, '.win').textContent = KIT.blocks(win() || 0, net); };
  const changed = () => { const p = at(el, '.each'); try { p.textContent = nft ? '' : `${PT.each(pr.value(), am.value(), o.dec, H.unit())} each`; } catch { p.textContent = ''; } ft?.changed(); };
  const am = nft ? nextOnes(at(el, '.af'), d, o, changed) : PT.amount(at(el, '.af'), { id: 'ksam', unit: t, have: o.free, dec: o.dec, d, changed, next: () => pr.input.focus() });
  const pr = PT.amount(at(el, '.pf'), { id: 'kspr', label: nft ? 'Price' : 'Price for all of it', unit: H.unit(), dec: 8, d, f: 'price', changed, next: () => ft.go() });
  at(el, '#ksw').oninput = (ev) => { d.window = ev.target.value; said(); ft?.changed(); };
  const name = () => (nft ? `${t} ${ids(o.from, am.value())}` : `${PT.fmt(am.value(), o.dec)} ${t}`);
  ft = PT.foot(at(el, '.ft'), { id: 'ksgo', net, d, by: X.pot(), it: 'It is for sale', button: () => { try { return `Offer ${name()}`; } catch { return 'Offer'; } },
    make: async () => {
      const n = am.value(), p = pr.value(), w = win(), low = await dust(net, me);
      if (p < low) throw new Error(`At least ${price(low)}: smaller payments are not carried on ${H.name()}.`);
      if (!Number.isInteger(w) || w < 1 || w > 255) throw new Error('Buyers pay within 1 to 255 blocks.');
      return { steps: [{ cmd: { cmd: 'sell', replaces: '', ticker: t, price: p, window: w, ...(nft ? { nfts: [o.from, n] } : { amount: n }) } }], what: `Offer ${name()}?`, ok: 'Offer',
        lines: [['Price', price(p)], ...(nft ? [] : [['Each', PT.each(p, n, o.dec, H.unit())]]), ['Until it is sold', 'it cannot be sent; you can take it back any time']], details: [['Buyers pay within', KIT.blocks(w, net)]],
        log: { text: `Offer ${name()}`, sale: { what: name(), price: price(p) }, ...(nft ? { item: `nft ${t}`, span: [o.from, n] } : { item: `tok ${t}`, qty: String(n) }) } };
    }, sent: () => { delete s.d.sell; BUY.offered('mb', net, X.pot().n); H.redraw('tok', 'nft', 'dex'); } });
  said();
}
/** "Also the next ones": eine lueckenlose Reihe ab diesem NFT -> {value(): die letzte Nummer} */
const nextOnes = (el, d, o, changed) => PT.series(el, d, { from: o.from, max: o.max, say: `You hold ${e(o.ticker)} ${ids(o.from, o.max)} without a gap.` }, changed);

// ------------------------------------------------------------------ NFTs
/** Alle eigenen Ranges (seitenweise geholt) */
async function myRanges(me) {
  const out = [];
  for (;;) {
    const last = out.at(-1), l = await H.mb('mb_nfts', [me, null, last ? [last.ticker, last.from] : null, 500]);
    out.push(...l);
    if (l.length < 500 || out.length >= 5000) return out;
  }
}
const fresh = new Map();   // "Kette Ticker Nummer" -> das Bild eines NFTs, das eben erst entsteht
const ordHere = () => ['ltc', 'ltctest', 'btctest'].includes(H.net());
const pictureOf = (n) => n && (n.data.grant || n.data.issuer || n.data.holder);
/** Was ein Datenfeld klein zeigt: die eigenen Inschriften von MoonBrix, sonst wie bei Omnilayer (tokdata.js), sonst der Text */
async function thumb(k) {
  const own = fresh.get(`${H.net()} ${k}`), [t, i] = k.split(' '), n = await H.mb('mb_nft', [t, Number(i)]).catch((err) => { if (own) return null; throw err; }), raw = pictureOf(n);
  if (!raw) return own || { text: k };
  const t2 = raw.trim().toLowerCase();
  if (/^[0-9a-f]{64}$/.test(t2)) { const m = await MF.small(t2); if (m) return m; }
  const p = ordHere() ? await TD.thumb(raw) : null;
  return p ? { mime: 'image/*', pic: p } : { text: raw };
}
/** Ein Datenfeld gross */
async function showField(el, raw) {
  const t = raw.trim().toLowerCase();
  if (/^[0-9a-f]{64}$/.test(t) && await MF.meta(t)) return MF.show(el, t);
  if (ordHere() && await TD.view(el, raw)) return null;
  el.innerHTML = `<p class="brk">${e(raw)}</p>`;
  return null;
}

export async function nfts(v, a) {
  if (ordHere()) TD.setup({ api: X.api, esc: X.esc }, () => H.net());
  const s = H.spot('nft'), me = H.me(), net = H.net(), [bal, ranges, mine, t] = await Promise.all([H.mb('mb_balances', [me]), myRanges(me), H.mb('mb_owner', [H.main()]), H.mb('mb_trades', [me])]);
  const props = (await myProps(mine)).filter((p) => p.kind === NFT), own = (bal || []).filter((b) => b.kind === NFT && sumOf(b) > 0n), all = own.reduce((n, b) => n + Number(sumOf(b)), 0);
  tally(bal);
  BUY.selling('mb', net, X.pot().n, tradesOf(t));
  if (s.tab && !own.some((b) => b.ticker === s.tab)) s.tab = '';
  const nameOf = (tic) => own.find((b) => b.ticker === tic)?.name || props.find((p) => p.ticker === tic)?.name || '', offerOf = (tic, i) => t.offers.find((o) => o.ticker === tic && o.from <= i && i <= o.to);
  const state = (tic, i, r) => { const o = r.state === 'offered' ? offerOf(tic, i) : null; return H.fate('nft', `nft ${tic}`, i)?.busy ? '<span class="going">sending …</span>' : r.state === 'reserved' ? 'reserved by a buyer' : r.state === 'offered' ? `on the DEX${o ? ` · ${e(price(o.price))}` : ''}` : e(nameOf(tic)); };
  v.innerHTML = `<h2>Your NFTs</h2>${own.length > 1 ? PT.chips([['', `All · ${KIT.fmt(all)}`], ...own.map((b) => [b.ticker, `${b.ticker} · ${KIT.fmt(sumOf(b))}`])], s.tab || '', 'nft') : ''}<div class="tiles"></div><div class="mo"></div>
    <form class="inrow look"><input id="nq" autocomplete="off" autocapitalize="characters" spellcheck="false" placeholder="Look at any NFT, e.g. ART 3" aria-label="Look at any NFT"><button class="alt sm">Show</button></form><p class="msg err small lookm" aria-live="polite"></p>`;
  let go = null;
  const grid = () => {
    const most = 23 + (s.more || 0), l = [], total = ranges.filter((r) => !s.tab || r.ticker === s.tab).reduce((n, r) => n + r.to - r.from + 1, 0);
    for (const r of [...ranges].reverse()) { if (s.tab && r.ticker !== s.tab) continue; for (let i = r.to; i >= r.from && l.length < most; i--) l.push([r.ticker, i, r]); }
    const wait = H.coming('nft ').filter((w) => w.span && (!s.tab || w.item === `nft ${s.tab}`) && !ranges.some((r) => w.item === `nft ${r.ticker}` && r.from <= w.span[0] && w.span[0] <= r.to));
    at(v, '.tiles').innerHTML = `${PT.plus('New NFT', 'Drop pictures here or click', true)}${wait.map((w) => PT.coming(w.title, { tile: true, thumb: w.title })).join('')}${l.map(([tic, i, r]) => PT.tile({ key: `${tic} ${i}`, title: `${tic} ${i}`, sub: state(tic, i, r), thumb: `${tic} ${i}` })).join('')}`;
    at(v, '.mo').innerHTML = total > l.length ? PT.MORE : '';
    PT.more(at(v, '.mo'), s, 48, grid);
    PT.dropOn(at(v, '.new'), (f) => { if (!f.length) return; Object.assign(PT.draft(s, 'new'), { pic: null, picMore: f }); go(''); });
    PT.thumbs(v, `nft ${net}`, thumb);
    go?.mark();
  };
  grid();
  PT.onChip(v, (k) => { s.tab = k; s.more = 0; grid(); });
  at(v, '.look').onsubmit = (ev) => {
    ev.preventDefault();
    const m = /^([a-z0-9]{3,5})[\s#]+(\d{1,15})$/i.exec(at(v, '#nq').value.trim());
    at(v, '.lookm').textContent = m ? '' : 'Write the ticker and the number, e.g. ART 3';
    if (m) go(`${m[1].toUpperCase()} ${Number(m[2])}`);
  };
  go = await PT.picks(v, a, s, (k, got) => {
    if (!k) return newNft(a, s, { ips: mine?.ips || [], props });
    const [tic, no] = k.split(' '), i = Number(no), r = ranges.find((x) => x.ticker === tic && x.from <= i && i <= x.to), f = H.fate('nft', `nft ${tic}`, i), n = got?.n, issuer = props.some((p) => p.ticker === tic);
    if (!n) { a.innerHTML = `${PT.head(k)}<p class="muted">There is no ${e(k)} on ${e(H.name())}.</p>`; return true; }
    const raw = pictureOf(n), more = [['issuer', 'From the issuer'], ['holder', 'From the holder']].filter(([x]) => n.data[x] && n.data[x] !== raw), o = r?.state === 'offered' ? offerOf(tic, i) : null, name = nameOf(tic) || got.p?.name || '';
    a.innerHTML = `${PT.head(k)}<div class="shot" data-keep="${e(`nft ${net} ${k} ${raw}`)}"></div><p class="cap muted small">${e(name)} · minted in block ${e(KIT.fmt(n.h))} · ${H.xa(`nft/${tic}/${i}`, 'Explorer')}</p>
      ${more.map(([x, title]) => `<h3>${title}</h3><div class="shot" data-keep="${e(`nft ${net} ${k} ${x} ${n.data[x]}`)}" data-x="${x}"></div>`).join('')}
      ${r ? '' : `<div class="kv"><b>Held by</b><span class="brk">${H.xa(`address/${n.holder}`, e(X.nameOf(n.holder) || PT.short(n.holder)))}</span></div>${got.sale || n.holder === me ? '' : `<p class="muted small">${n.state === 'reserved' ? 'Someone is buying it right now.' : 'It is not for sale right now.'}</p>`}`}${f && (f.busy || (!r && f.goes && Date.now() - f.at < 864e5)) ? PT.fateLine(net, f, k) : ''}
      ${r?.state === 'reserved' ? '<p class="msg wait small">A buyer has reserved it and has yet to pay. If the time runs out, it is yours again.</p>' : o && o.to > o.from ? `<p class="small">It is offered together with others: ${e(what(o))} for ${e(price(o.price))}.</p>` : ''}<div class="dd"></div>`;
    if (raw) showField(at(a, '.shot'), raw).catch(() => {}); else at(a, '.shot').innerHTML = '<div class="dbig"><p class="muted">No picture yet.</p></div>';
    a.querySelectorAll('[data-x]').forEach((x) => { showField(x, n.data[x.dataset.x]).catch(() => {}); });
    if (f?.busy) return true;
    const some = r && { ticker: tic, from: i, max: r.to }, free = r?.state === 'free';
    PT.deeds(at(a, '.dd'), s, [free && { k: 'send', t: 'Send', draw: (el) => sendNft(el, s, some) }, free && { k: 'sell', t: 'Sell', draw: (el) => sellForm(el, s, some) }, ...(o ? offerDeeds(s, o) : []),
      !r && got.sale && { k: 'buy', t: `Buy${got.sale.to > got.sale.from ? ` ${what(got.sale)}` : ''} for ${price(got.sale.price)}`, main: true, run: () => H.go('dex', got.sale.id, (y) => { y.tab = ''; }) }, (free || issuer) && { k: 'pic', t: 'Set picture', draw: (el) => setPicture(el, s, { ticker: tic, i, n, free, issuer }) }]);
    return true;
  }, async (k) => {
    const [tic, no] = k.split(' '), i = Number(no), [n, p] = await Promise.all([H.mb('mb_nft', [tic, i]), H.mb('mb_property', [tic])]);
    const sale = n?.state === 'offered' && n.holder !== me ? (await H.mb('mb_offers', [tic, null, 500]).catch(() => [])).find((x) => x.from <= i && i <= x.to && x.left !== '0') : null;
    return { n, p, sale };
  });
  return go;
}
function sendNft(el, s, o) {
  const d = PT.draft(s, 'send', `${o.ticker} ${o.from}`), net = H.net(), t = o.ticker;
  el.innerHTML = '<div class="tf"></div><div class="af"></div><div class="ft"></div>';
  let ft = null;
  const changed = () => ft?.changed(), to = PT.to(at(el, '.tf'), { id: 'kn', net, mode: 'mb', self: H.me(), d, changed, next: () => ft.go() }), last = nextOnes(at(el, '.af'), d, o, changed), name = () => `${t} ${ids(o.from, last.value())}`;
  ft = PT.foot(at(el, '.ft'), { id: 'kngo', net, d, by: X.pot(), it: 'It arrives', button: () => { const r = to.target(); try { return `Send ${name()}${r ? ` to ${PT.toName(r)}` : ''}`; } catch { return 'Send'; } },
    make: async (still) => {
      const n = last.value(), r = await to.need(still);
      return { steps: [{ cmd: { cmd: 'nftSend', ticker: t, from: o.from, last: n, to: await PT.scriptOf(net, r.address) } }], what: `Send ${name()}?`, lines: [...(n > o.from ? [['How many', KIT.fmt(n - o.from + 1)]] : []), PT.toLine(r)], warn: PT.toWarn(r), log: { item: `nft ${t}`, span: [o.from, n], goes: true, ...PT.toLog(r) } };
    }, sent: () => { delete s.d.send; H.redraw('nft'); } });
}
/** Ein NFT minten: Bild waehlen, fertig. Die Sammlung wird nur gefragt, wenn es mehrere gibt; ohne eine stehen Name und Ticker gleich hier (D16) */
function newNft(a, s, { ips, props }) {
  if (!ips.length) return needName(a, 'New NFT', 'NFTs belong to one of your names. Get a name first.');
  const d = PT.draft(s, 'new'), net = H.net(), on = H.coming('nft ');
  // eine Sammlung, die eben erst entsteht, gibt es auf der Kette noch nicht: ihr naechstes NFT geht trotzdem schon
  if (d.made && (props.some((p) => p.ticker === d.made.ticker) || !on.some((w) => w.item === `nft ${d.made.ticker}`))) d.made = null;
  const cols = [...props, ...(d.made ? [d.made] : [])], next = (p) => Number(p.total) + 1 + on.filter((w) => w.item === `nft ${p.ticker}` && w.span?.[0] > Number(p.total)).length;
  if (!cols.some((p) => p.ticker === d.col)) d.col = d.other && cols.length ? '' : cols[0]?.ticker || '';
  a.innerHTML = `${PT.head('New NFT')}<div class="pf"></div><div class="cf"></div><div class="mo"></div><div class="ft"></div>${one()}`;
  let ft = null, nm = null;
  const changed = () => ft?.changed(), col = () => cols.find((p) => p.ticker === d.col) || null;
  const pic = PT.picture(at(a, '.pf'), { id: 'npic', d, title: 'Drop pictures here', accept: 'image/*', only: 'image', many: true, mine: () => MF.mine('image'), typed: MF.typedAny, changed });
  const where = () => {
    const c = col(), box = at(a, '.cf');
    if (cols.length > 1 || (cols.length && !c)) {
      box.innerHTML = `<label for="ncol">Collection</label><select id="ncol">${cols.map((p) => `<option value="${e(p.ticker)}"${p.ticker === d.col ? ' selected' : ''}>${e(p.ticker)} – ${e(p.name)}</option>`).join('')}<option value=""${c ? '' : ' selected'}>A new one …</option></select><div class="nf"></div>`;
      at(box, '#ncol').onchange = (ev) => { d.col = ev.target.value; d.other = !d.col; where(); changed(); };
    } else box.innerHTML = c ? `<p class="small">It becomes <b>${e(c.ticker)} ${next(c)}</b> in “${e(c.name)}”. <button type="button" class="link" data-do="other">New collection</button></p>` : '<div class="nf"></div>';
    PT.does(box, { other: () => { d.col = ''; d.other = true; where(); changed(); } });
    nm = c ? null : called(at(box, '.nf'), { id: 'nc', d, label: 'Name of the collection', hint: 'e.g. My first series', changed, next: () => ft.go() });
    at(a, '.mo').innerHTML = PT.extra(`${c ? '' : ipPick('ncip', ips, d)}<label class="chk"><input type="checkbox" id="nbare"${d.bare ? ' checked' : ''}> Without a picture; it can be set later</label>`, !!(d.bare || (!c && d.ip)));
    at(a, '#nbare').onchange = (ev) => { d.bare = ev.target.checked; changed(); };
    const sel = at(a, '#ncip');
    if (sel) sel.onchange = () => { d.ip = sel.value; changed(); };
  };
  where();
  ft = PT.foot(at(a, '.ft'), { id: 'nmgo', net, d, by: X.acct(), it: 'It is there', button: () => { const c = col(); return c ? `Mint ${c.ticker} ${next(c)}` : nm.ticker() ? `Mint ${nm.ticker()} 1` : 'Mint'; },
    make: async (still) => {
      const p = d.pic || null, c = col();
      if (!p && !d.bare) { if (still) return null; throw pic.missing('Choose a picture first.'); }
      const { ticker, name } = c || await nm.good(still), no = c ? next(c) : 1, ip = ipOf(ips, d);
      return { steps: [...(p?.data ? [{ id: 'pic', cmd: { cmd: 'inscribe', mime: p.mime, name: p.name, data: p.data } }] : []), ...(c ? [] : [{ cmd: { cmd: 'propCreate', tld: ip.tld, ip: ip.ip, kind: NFT, name, ticker } }]), { cmd: { cmd: 'nftMint', ticker, grant: !p ? '' : p.data ? ST.ref('pic') : p.id } }],
        what: `Mint ${ticker} ${no}?`, ok: 'Mint it', lines: [['Picture', p ? [p.name, p.data && PT.size(p.data.length)].filter(Boolean).join(', ') || p.id : 'none, it can be set later'], [c ? 'Collection' : 'New collection', c ? name : `${name}, on ${H.full(ip)}`], ...(X.pot().n ? [['Goes to', 'your Account 1']] : [])],
        log: { text: `Mint ${ticker} ${no}`, item: `nft ${ticker}`, span: [no, no], fresh: `${ticker} ${no}` }, col: c || { ticker, name, total: 0, kind: NFT }, no, pic: p };
    }, sent: (r, w) => {
      const p = w.pic;
      if (p && (p.pic || p.data?.length < 2e6)) fresh.set(`${net} ${w.col.ticker} ${w.no}`, { mime: p.mime, pic: p.pic || `data:${p.mime.split(';')[0]};base64,${ST.b64(p.data)}` });
      if (!r.later && !props.some((x) => x.ticker === w.col.ticker)) d.made = w.col;
      Object.assign(d, { pic: null, col: w.col.ticker, other: false, name: '', ticker: '', hint: '' });
      H.redraw('nft');
    } });
  return true;
}
/** Ein Bild nachtraeglich setzen: als Herausgeber (Besitzer des Namens) oder als Halter (Datenfelder 1 und 2) */
function setPicture(el, s, { ticker, i, n, free, issuer }) {
  const d = PT.draft(s, 'pic', `${ticker} ${i}`), net = H.net(), can = [issuer && ['issuer', 'as the issuer'], free && ['holder', 'as the holder']].filter(Boolean);
  if (!can.some(([k]) => k === d.as)) [[d.as]] = can;
  el.innerHTML = `${can.length > 1 ? `<label for="kpa">You set it</label><select id="kpa">${can.map(([k, t]) => `<option value="${k}"${k === d.as ? ' selected' : ''}>${t}</option>`).join('')}</select>` : ''}<div class="pf"></div><div class="rm"></div><div class="ft"></div>
    <p class="muted small">${n.data.grant ? 'The picture from the mint stays for ever. This one stands below it.' : 'It can be changed again at any time.'}</p>`;
  let ft = null;
  const field = () => (d.as === 'issuer' ? 1 : 2), by = () => (d.as === 'issuer' ? X.acct() : X.pot());
  const pic = PT.picture(at(el, '.pf'), { id: 'kpic', d, title: 'Drop a picture here', accept: 'image/*', only: 'image', mine: () => MF.mine('image'), typed: MF.typedAny, changed: () => ft?.changed() });
  const old = () => { at(el, '.rm').innerHTML = n.data[d.as] ? `<label class="chk"><input type="checkbox"${d.off ? ' checked' : ''}> Take off the one that is there</label>` : ''; const c = at(el, '.rm input'); if (c) c.onchange = () => { d.off = c.checked; ft?.changed(); }; };
  old();
  const sel = at(el, '#kpa');
  if (sel) sel.onchange = () => { d.as = sel.value; d.off = false; old(); ft?.changed(); };
  ft = PT.foot(at(el, '.ft'), { id: 'kpgo', net, d, by: by(), it: 'It is there', button: () => (d.off && !d.pic ? 'Take the picture off' : `Set the picture of ${ticker} ${i}`),
    make: async (still) => {
      const p = d.pic;
      if (!p && !d.off) { if (still) return null; throw pic.missing('Choose a picture first.'); }
      return { by: by(), steps: [...(p?.data ? [{ id: 'pic', cmd: { cmd: 'inscribe', mime: p.mime, name: p.name, data: p.data } }] : []), { cmd: { cmd: 'nftData', ticker, id: i, field: field(), text: !p ? '' : p.data ? ST.ref('pic') : p.id } }],
        what: p ? `Set the picture of ${ticker} ${i}?` : `Take the picture off ${ticker} ${i}?`, lines: p ? [['Picture', [p.name, p.data && PT.size(p.data.length)].filter(Boolean).join(', ') || p.id], ['You set it', d.as === 'issuer' ? 'as the issuer' : 'as the holder']] : [], log: { kind: 'nft', item: `nft ${ticker}`, span: [i, i] } };
    }, sent: () => { delete s.d.pic; PT.stale(`nft ${net}`, `${ticker} ${i}`); H.redraw('nft'); } });
}

// ------------------------------------------------------------------ Boerse
/** Der Preis fuer das, was von einem Angebot noch da ist */
const priceLeft = (o) => (o.from != null ? BigInt(o.price) : MB.priceOf(BigInt(o.left), o.price, o.amount));
/** Preis aendern und Zuruecknehmen am eigenen Angebot */
function offerDeeds(s, o) {
  const net = H.net(), nft = o.from != null, item = nft ? { item: `nft ${o.ticker}`, span: [o.from, o.to] } : { item: `offer ${o.id}` }, now = what(o, o.left), left = BigInt(o.left);
  return left > 0n ? [{ k: 'price', t: 'Change price', draw: (el) => {
    const d = PT.draft(s, 'price', o.id), was = priceLeft(o);
    d.price ??= MB.amount(was, 8);
    el.innerHTML = '<div class="pf"></div><p class="muted small each" data-still></p><div class="ft"></div>';
    let ft = null;
    const said = () => { const p = at(el, '.each'); try { p.textContent = nft ? '' : `${PT.each(pr.value(), left, o.decimals, H.unit())} each`; } catch { p.textContent = ''; } };
    const pr = PT.amount(at(el, '.pf'), { id: 'kcpr', label: `Price for ${now}`, unit: H.unit(), dec: 8, d, f: 'price', changed: () => { said(); ft?.changed(); }, next: () => ft.go() });
    said();
    ft = PT.foot(at(el, '.ft'), { id: 'kcgo', net, d, by: X.pot(), it: 'The new price holds', button: () => 'Change the price', make: async (still) => {
      const p = pr.value(), low = await dust(net, H.me());
      if (p === was) { if (still) return null; throw new Error('This is the price already.'); }
      if (p < low) throw new Error(`At least ${price(low)}: smaller payments are not carried on ${H.name()}.`);
      return { steps: [{ cmd: { cmd: 'sell', replaces: o.id, ticker: o.ticker, price: p, window: o.window, ...(nft ? { nfts: [o.from, o.to] } : { amount: left }) } }], what: `Offer ${now} for ${price(p)}?`, lines: [['Until now', price(was)]], ok: 'Change it', log: { text: `New price for ${now}`, ...item } };
    }, sent: () => { delete s.d.price; H.redraw('dex', 'nft', 'tok'); } });
  } }, { k: 'back', t: 'Take back', draw: (el) => {
    el.innerHTML = '<div class="ft"></div>';
    PT.foot(at(el, '.ft'), { id: 'kbgo', net, d: PT.draft(s, 'back', o.id), by: X.pot(), it: 'It is yours again', button: () => `Take ${now} back`,
      make: async () => ({ steps: [{ cmd: { cmd: 'sellCancel', offer: o.id } }], what: `Take ${now} back?`, lines: [], warn: o.open ? `${H.times(o.open, 'buyer')} reserved a part already and can still pay for it.` : '', ok: 'Take it back', log: { text: `Take ${now} back`, ...item } }), sent: () => H.redraw('dex', 'nft', 'tok') });
  } }] : [];
}
export async function dex(v, a) {
  const s = H.spot('dex'), me = H.me(), net = H.net(), n = X.pot().n, [t, st, bal, ranges] = await Promise.all([H.mb('mb_trades', [me]), H.mb('mb_status'), H.mb('mb_balances', [me]), myRanges(me)]), all = [];
  for (;;) { const l = await H.mb('mb_offers', [null, all.at(-1)?.id ?? null, 500]); all.push(...l); if (l.length < 500 || all.length >= 5000) break; }
  const h = Math.max(t.height, st?.tip ?? 0), timeOf = (x) => { const k = x.until - h; return k > 0 ? `${KIT.blocks(k, net)} left` : 'time is over'; };
  tally(bal);
  H.count({ dex: t.buys.length + t.sells.length + t.offers.length });
  BUY.selling('mb', net, n, tradesOf(t));
  const buys = await Promise.all(t.buys.map(async (x) => ({ ...x, said: BUY.get(x.id)?.state, paid: BUY.get(x.id)?.state === 'paid' || await waits(net, me, x).catch(() => !!marks.get(x.id)) }))), wait = BUY.waiting('mb', net, n).filter((w) => !t.buys.some((x) => x.id === w.id)), asked = new Set(wait.map((w) => w.all)), out = H.selling().filter((w) => !t.offers.some((o) => o.id === w.txid));
  const tics = [...all.filter((o) => o.left !== '0').reduce((m, o) => m.set(o.ticker, (m.get(o.ticker) || 0) + 1), new Map())].sort((x, y) => y[1] - x[1] || x[0].localeCompare(y[0]));
  if (s.tab && !tics.some(([x]) => x === s.tab)) tics.push([s.tab, 0]);
  const pic = (o) => (o.from != null ? `${o.ticker} ${o.from}` : ''), mark = (o) => (H.fate('dex', `offer ${o.id}`)?.busy ? '<span class="small going">sending …</span>' : '');
  const deal = (x, key, side = '') => PT.offer({ key, what: what(x), thumb: pic(x), total: price(x.price), time: timeOf(x), button: side, href: H.href(`tx/${x.id}`) });
  v.innerHTML = `${buys.length || wait.length ? `<h2>You are buying</h2><div class="plist">${wait.map((w) => PT.coming(w.what, { note: 'the reservation waits for its block' })).join('')}${buys.map((x) => deal(x, `buy ${x.id}`, x.paid ? '<span class="small going">paid, waits for its block</span>' : `<button type="button" class="sm" data-to="buy ${e(x.id)}">Pay</button>`)).join('')}</div>` : ''}
    ${t.sells.length ? `<h2>Reserved by buyers</h2><div class="plist">${t.sells.map((x) => deal(x, `res ${x.id}`)).join('')}</div>` : ''}
    <h2>${t.offers.length || out.length ? 'Your offers' : 'DEX'} <span class="hx">${e(H.name())}</span></h2><div class="plist">${PT.plus('New offer', 'Sell a token or an NFT')}${out.map((w) => PT.coming(w.sale.what, { note: `for ${w.sale.price} · sending …` })).join('')}${t.offers.map((o) => PT.offer({ key: o.id, what: what(o, o.left), thumb: pic(o), each: o.from == null ? PT.each(o.price, o.amount, o.decimals, H.unit()) : '', total: price(priceLeft(o)), time: o.open ? `${H.times(o.open, 'part')} reserved` : '', button: mark(o), href: H.href(`tx/${o.id}`) })).join('')}</div>
    <h2>All offers</h2>${tics.length > 1 || s.tab ? PT.chips([['', `All · ${KIT.fmt(all.filter((o) => o.left !== '0').length)}`], ...tics.map(([x, c]) => [x, `${x} · ${c}`])], s.tab || '', 'dex') : ''}<div class="plist all"></div><div class="mo"></div>`;
  let go = null;
  const list = () => {
    // je Ticker das guenstigste Stueck zuerst; was ganz reserviert ist, steht hinten
    const order = new Map(tics.map(([x], i) => [x, i])), l = all.filter((o) => !s.tab || o.ticker === s.tab).sort((x, y) => (x.left === '0') - (y.left === '0') || (order.get(x.ticker) ?? 99) - (order.get(y.ticker) ?? 99) || PT.cheapest(x, y)), most = 50 + (s.more || 0);
    at(v, '.all').innerHTML = l.slice(0, most).map((o) => PT.offer({ key: o.id, what: what(o, o.left === '0' ? o.amount : o.left), thumb: pic(o), name: o.name || '', each: o.from == null ? PT.each(o.price, o.amount, o.decimals, H.unit()) : '', total: price(o.left === '0' ? o.price : priceLeft(o)), href: H.href(`tx/${o.id}`),
      button: o.seller === me ? '<span class="muted small">yours</span>' : asked.has(o.id) ? '<span class="small going">reserving …</span>' : o.left === '0' ? '<span class="muted small">reserved</span>' : `<button type="button" class="sm" data-to="${e(o.id)}">Buy</button>` })).join('') || PT.empty(s.tab ? `Nobody offers ${s.tab} right now.` : 'Nothing is for sale on this chain right now.', 'Sell something', 'sell');
    at(v, '.mo').innerHTML = l.length > most ? PT.MORE : '';
    PT.more(at(v, '.mo'), s, 50, list);
    PT.does(at(v, '.all'), { sell: () => go('') });
    PT.thumbs(v, `nft ${net}`, thumb);
    v.querySelectorAll('[data-to]').forEach((b) => { b.onclick = () => go(b.dataset.to); });
    go?.mark();
  };
  list();
  PT.onChip(v, (k) => { s.tab = k; s.more = 0; list(); });
  go = await PT.picks(v, a, s, (k) => {
    if (!k) return newOffer(a, bal || [], ranges);
    if (k.startsWith('buy ')) return buying(a, buys.find((x) => `buy ${x.id}` === k), timeOf);
    if (k.startsWith('res ')) {
      const x = t.sells.find((y) => `res ${y.id}` === k);
      if (!x) return false;
      a.innerHTML = `${PT.head(what(x), 'reserved')}<div class="kv"><b>Price</b><span>${e(price(x.price))}</span><b>Buyer</b><span class="brk">${H.xa(`address/${x.buyer}`, e(PT.short(x.buyer)))}</span><b>Time to pay</b><span>${e(timeOf(x))}</span></div><p class="muted small">Nothing to do for you. When the payment is in a block, the coins are yours and you see it at the top. If the time runs out, it is for sale again.</p>`;
      return true;
    }
    const o = all.find((x) => x.id === k), mine = t.offers.find((x) => x.id === k), f = H.fate('dex', `offer ${k}`);
    if (!o && !mine) return PT.lost(a, s, k, 'Offer', 'This offer is gone: someone bought it, or its seller took it back.');
    if (mine) {
      a.innerHTML = `${PT.head(what(mine, mine.left), 'your offer')}${pic(mine) ? '<div class="shot"></div>' : ''}<div class="kv"><b>Price</b><span>${e(price(priceLeft(mine)))}</span>${mine.from == null ? `<b>Each</b><span>${e(PT.each(mine.price, mine.amount, mine.decimals, H.unit()))}</span>` : ''}<b>Buyers pay within</b><span>${e(KIT.blocks(mine.window, net))}</span></div>${f?.busy ? PT.fateLine(net, f) : ''}<div class="dd"></div>`;
      shot(a, mine);
      if (!f?.busy) PT.deeds(at(a, '.dd'), s, offerDeeds(s, mine));
      return true;
    }
    return buyForm(a, s, o);
  });
  return go;
}
/** Das Bild des angebotenen NFTs (genau dieses eine wird gefragt) */
function shot(a, o) {
  const el = at(a, '.shot');
  if (!el) return;
  el.dataset.keep = `offer ${H.net()} ${o.id}`;
  H.mb('mb_nft', [o.ticker, o.from]).then((n) => { const raw = pictureOf(n); if (raw) return showField(el, raw); el.innerHTML = ''; return null; }).catch(() => {});
}
/** "New offer": was man frei hat; ein Klick fuehrt zum Verkaufen dort */
function newOffer(a, bal, ranges) {
  const l = [...bal.filter((b) => b.kind !== NFT && b.free !== '0').map((b) => ['tok', b.ticker, `${PT.fmt(b.free, b.decimals)} ${b.ticker}`, b.name]), ...ranges.filter((r) => r.state === 'free').map((r) => ['nft', `${r.ticker} ${r.from}`, `${r.ticker} ${ids(r.from, r.to)}`, bal.find((b) => b.ticker === r.ticker)?.name || 'NFT'])];
  a.innerHTML = `${PT.head('New offer')}${l.length ? `<p>What do you want to sell?</p><div class="plist">${l.slice(0, 60).map(([sub, k, t, n], i) => `<button type="button" class="pick" data-i="${i}"><span class="pw"><b>${e(t)}</b><small>${e(n)}</small></span><span aria-hidden="true">›</span></button>`).join('')}</div>` : PT.empty('You have nothing free to sell on this account.', 'New token', 'tok')}`;
  a.querySelectorAll('[data-i]').forEach((b) => { b.onclick = () => { const [sub, k] = l[Number(b.dataset.i)]; H.go(sub, k, (y) => { y.act = 'sell'; }); }; });
  PT.does(a, { tok: () => H.go('tok') });
  return true;
}
/** Etwas, das man reserviert hat */
function buying(a, x, timeOf) {
  if (!x) return false;
  const net = H.net(), auto = ['wait', 'open'].includes(x.said);
  a.innerHTML = `${PT.head(what(x), 'reserved for you')}<div class="kv"><b>Price</b><span>${e(price(x.price))}</span><b>Seller</b><span class="brk">${H.xa(`address/${x.seller}`, e(PT.short(x.seller)))}</span><b>Time to pay</b><span>${e(timeOf(x))}</span></div>
    ${x.paid ? `<p class="msg wait small">Paid. It is yours with the ${e(KIT.nextBlock(net))}.</p>` : `${auto ? '<p class="muted small">This page pays by itself in a moment.</p>' : ''}<div class="row"><button type="button" class="payb">Pay ${e(price(x.price))}</button></div>`}<p class="msg small"></p>`;
  const b = at(a, '.payb');
  if (b) b.onclick = () => { b.disabled = true; H.busy(() => BUY.payNow({ proto: 'mb', net, n: X.pot().n, id: x.id, what: what(x), seller: x.seller, due: x.price, fee: 0, item: x.from != null ? `nft ${x.ticker}` : `tok ${x.ticker}` }, a)).then((ok) => { if (ok) H.redraw('dex'); }, (err) => X.msg(a, KIT.say(err.message))).finally(() => { b.disabled = false; }); };
  return true;
}
/** Kaufen: eine Karte fuer Reservierung und Zahlung */
function buyForm(a, s, o) {
  const nft = o.from != null, net = H.net(), left = BigInt(o.left), d = PT.draft(s, 'buy', o.id), by = X.pot();
  a.innerHTML = `${PT.head(what(o, left || o.amount), o.name || '')}${nft ? '<div class="shot"></div>' : ''}<div class="kv"><b>${nft ? 'Price' : 'Each'}</b><span>${e(nft ? price(o.price) : PT.each(o.price, o.amount, o.decimals, H.unit()))}</span><b>Seller</b><span class="brk">${H.xa(`address/${o.seller}`, e(PT.short(o.seller)))}</span></div>
    ${left ? '<div class="af"></div><p class="pay" data-still></p><div class="ft"></div><p class="muted small">First it is reserved for you. After that block this page pays by itself, once and never more than you confirm.</p>' : '<p class="msg wait small">Other buyers have reserved all of it. If they do not pay in time, it is for sale again.</p>'}`;
  shot(a, o);
  if (!left) return true;
  if (BUY.waiting('mb', net, by.n).some((w) => w.all === o.id)) { at(a, '.ft').nextElementSibling.remove(); at(a, '.ft').outerHTML = '<p class="msg wait small">You are buying it: the reservation waits for its block.</p>'; return true; }
  let ft = null;
  d.amount ??= MB.amount(left, o.decimals);
  const cost = () => MB.priceOf(n(), o.price, o.amount), line = () => { let t = ''; try { t = `You pay ${price(cost())}`; } catch { /* der Knopf sagt es */ } at(a, '.pay').textContent = nft ? '' : t; };
  const am = nft ? null : PT.amount(at(a, '.af'), { id: 'kbam', unit: o.ticker, have: left, dec: o.decimals, d, changed: () => { line(); ft?.changed(); }, next: () => ft.go() }), n = () => (nft ? left : am.value()), name = () => what(o, n());
  line();
  ft = PT.foot(at(a, '.ft'), { id: 'kbgo', net, d, by, it: 'It is reserved for you', button: () => { try { return `Buy ${name()} for ${price(cost())}`; } catch { return 'Buy'; } },
    make: async (still) => {
      const want = n(), p = cost(), low = await dust(net, o.seller);
      if (want <= 0n) throw new Error('How many?');
      if (p < low) throw new Error(`That costs ${price(p)}, less than the smallest payment ${H.name()} carries (${price(low)}). Take more.`);
      if (!Number.isSafeInteger(Number(p))) throw new Error('This price is too large for one payment.');
      if (!still) { const now = await H.mb('mb_offer', [o.id]); if (!now || BigInt(now.left) < want) throw new Error('Someone else was faster: this much is no longer for sale.'); }
      return { steps: [{ id: 'acc', cmd: { cmd: 'accept', offer: o.id, amount: want } }, { cmd: { cmd: 'pay', accept: ST.ref('acc') }, pay: [{ to: o.seller, value: Number(p) }] }], first: 1, what: `Buy ${name()}?`, ok: 'Buy', p, whole: want === left,
        lines: [['Price', price(p)], ['Seller', o.seller], ['How', 'reserved now, paid by this page after the next block']], log: { text: `Reserve ${name()}`, item: `buy ${o.id}`, mute: true } };
    }, sent: (r, w, f) => {
      BUY.begin({ proto: 'mb', net, n: by.n, id: r.ids.acc, what: ST.titleOf(w.what).replace(/^Buy /, ''), seller: o.seller, due: w.p, fee: r.then.fee, ...(f.own ? { rate: f.rate, own: true } : {}), item: nft ? `nft ${o.ticker}` : `tok ${o.ticker}`, all: w.whole ? o.id : '' });
      delete s.d.buy; s.sel = '';
      H.redraw('dex');
    } });
  return true;
}

// ------------------------------------------------------------------ Der Kauf hinter der Karte (buy.js)
// Annahmen, die schon bezahlt sind: eine zweite Zahlung waere verloren (LW1). Dieser Browser merkt es sich verschluesselt (kit.js marks), und vor jeder
// Zahlung sieht die Box bei den wartenden Transaktionen nach (/api/paying): so weiss es auch ein zweites Geraet. Der Merker: {at, txid, sure}
const marks = {
  get: (id) => KIT.marks.get('mbpaid', id),
  put(id, v) {
    KIT.marks.set('mbpaid', id, v && { at: Date.now(), ...v });
    for (const [k, x] of KIT.marks.all('mbpaid')) if (Date.now() - x.at > 30 * 864e5) KIT.marks.set('mbpaid', k, null);
  },
};
KIT.marks.adopt((id) => {   // bis v147 lagen sie offen da
  const key = `arcade-mbpaid:${id}`;
  for (const [k, t] of Object.entries(JSON.parse(localStorage.getItem(key) || '{}'))) KIT.marks.set('mbpaid', k, { at: t, txid: '', sure: true });
  localStorage.removeItem(key);
});
/** Wartet eine Zahlung fuer diese Annahme schon auf ihren Block? Wirft, wenn der Knoten nicht antwortet */
async function waits(net, me, x) {
  const r = await X.api('/api/paying', { chain: net, from: me, to: x.seller, payload: MB.hex(MB.encode({ cmd: 'pay', accept: x.id })) });
  if (r.txid && marks.get(x.id)?.txid !== r.txid) marks.put(x.id, { txid: r.txid, sure: true });
  if (r.txid) return true;
  const m = marks.get(x.id);
  if (!m) return false;
  // gemerkt, aber sie wartet nirgends: steht sie im Block, ist die Annahme gleich weg. Kennt der Knoten sie sicher nicht, ging
  // sie nie hinaus (das Senden riss ab): dann darf bezahlt werden
  if (Date.now() - m.at < (m.txid ? 60e3 : 600e3)) return true;
  if (!m.txid) { marks.put(x.id, null); return false; }   // der Tab ging vor der Antwort zu, und nichts wartet
  const t = await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${m.txid}`);
  if (t.known || !t.sure) return true;
  marks.put(x.id, null);
  return false;
}
const tradesOf = (t) => ({ height: t.height, offers: t.offers.length, res: t.sells.map((x) => ({ id: x.id, what: what(x), price: x.price, left: x.until - t.height })) });
const WAY = {
  async find(net, me, d) {
    const [t, st] = await Promise.all([H.on(net, 'mb_trades', [me]), H.on(net, 'mb_status')]), x = t.buys.find((y) => y.id === d.id);
    return x ? { due: x.price, left: x.until - Math.max(t.height, st?.tip ?? 0), x } : null;
  },
  waits: (net, me, d, o) => waits(net, me, o.x),
  mark: (d, _, v) => marks.put(d.id, v),
  /** Genau der volle Preis an den Verkaeufer, in einer Transaktion mit Befehl 34; unter der Staubgrenze auf sie angehoben */
  async steps(d, o) { const due = BigInt(o.due), low = await dust(d.net, o.x.seller); return [{ cmd: { cmd: 'pay', accept: d.id }, pay: [{ to: o.x.seller, value: Number(due < low ? low : due) }] }]; },
  height: async (net) => (await H.on(net, 'mb_status'))?.height || 0,
  trades: async (net, me) => tradesOf(await H.on(net, 'mb_trades', [me])),
  /** Verkauft seit Block `since`: der Explorer der Box fuehrt die Liste, das Neueste zuerst */
  async sales(net, me, since, till) {
    const r = await H.xapi('dex', net);
    if (r.tip < till) throw new Error('not that far yet');   // sonst fehlte der Verkauf aus dem neuesten Block fuer immer
    return (r.sales || []).filter((x) => x.seller === me && x.block > since).reverse().map((x) => ({ price: x.price, what: x.first != null ? `${x.ticker} ${ids(x.first, x.last)}` : `${PT.fmt(x.amount, r.names?.[x.ticker]?.decimals || 0)} ${x.ticker}` }));
  },
};
