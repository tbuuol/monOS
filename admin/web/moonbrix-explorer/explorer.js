// MoonBrix-Explorer (liteworlds.quest/moonbrix-explorer, Plan /state/log/moonbrix-explorer-plan-2026-12-25.md, Nutzer 2026-12-25).
// Nur lesen, ohne Anmeldung. Alles kommt vom eigenen Dienst (mbexplorer, /moonbrix-explorer/api/...), der Inhalt von Inschriften
// vom Weg /content/<id> der Arcade. Die Seite hat dieselbe Herkunft wie die Arcade: was von der Kette kommt, geht nur durch
// esc() in die Seite, nie als HTML. Bilder erst nach einem Klick oder mit "Show pictures"; HTML nur in einem Rahmen ohne eigene
// Herkunft, immer einzeln gestartet.
import * as TD from '/tokdata.js?v=2';
import { back } from '/back.js?v=1';
import * as X from '/omni-explorer/common.js?v=2';

const BASE = '/moonbrix-explorer';
// Eine Kette erscheint erst, wenn MoonBrix dort aktiviert ist: welche das sind, sagt der Dienst (/api/status)
const NETS = {
  kot: { path: '', name: 'Kotia', unit: 'KOT' },
  ltc: { path: '/ltc', name: 'Litecoin', unit: 'LTC', ord: true },
  btc: { path: '/btc', name: 'Bitcoin', unit: 'BTC' },
  tltc: { path: '/tltc', name: 'Litecoin testnet', unit: 'tLTC', ord: true },
  tbtc: { path: '/tbtc', name: 'Bitcoin testnet4', unit: 'tBTC', ord: true },
};
const $ = (s, el = document) => el.querySelector(s);
const main = $('#main');
const esc = (v) => String(v ?? '').replace(/[&<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`);
const e1 = encodeURIComponent;
let net = 'kot', nets = ['kot'], turn = 0, names = {}, state = {}, pics = false;   // names: {Ticker: {name, decimals, nft}}
try { pics = localStorage.getItem('mb-pictures') === 'on'; } catch { /* gesperrter Speicher: aus */ }

// ------------------------------------------------------------------ Holen, Verweise
/** `gone`: gerade keine Antwort (Neustart, Netz weg): die Seite versucht es von selbst wieder */
const gone = (text = 'No answer right now. This page tries again by itself.') => Object.assign(new Error(text), { gone: true });
async function load(u) {
  let r;
  try { r = await fetch(u, { headers: { Accept: 'application/json' } }); } catch { throw gone(); }
  const v = await r.json().catch(() => null);
  if (!v) throw gone();
  if (!r.ok) throw r.status >= 500 ? gone(v.error) : new Error(v.error || 'That did not work.');
  return v;
}
async function get(path, q = {}) {
  const s = new URLSearchParams(Object.entries(q).filter(([, v]) => v)).toString();
  const v = await load(`${BASE}/api/${net}/${path}${s ? `?${s}` : ''}`);
  names = { ...names, ...v.names };
  if (v.tip !== undefined) state = { tip: v.tip, filling: v.filling };
  return v;
}
// Ordinals in den Feldern einer NFT (nur auf Ketten mit eigenem Ordinals-Index): Inhalt vom Omni-Explorer
TD.setup({ esc, api: (_, b) => load(`/omni-explorer/api/${b.chain}/content/${e1(b.id)}`) }, () => net, true);

const url = (path) => `${BASE}${NETS[net].path}/${path}`;
const a = (path, html, cls = '') => `<a href="${esc(url(path))}"${cls ? ` class="${cls}"` : ''}>${html}</a>`;
const short = (s, n = 8) => { const t = String(s ?? ''); return t.length > 2 * n + 1 ? `${t.slice(0, n)}…${t.slice(-n + 2)}` : t; };
const isAddr = (s) => /^[0-9A-Za-z]{25,90}$/.test(s);
const addr = (s, full) => (!s ? '' : isAddr(s) ? `<span class="mono" title="${esc(s)}">${a(`address/${s}`, esc(full ? s : short(s)))}</span>` : `<span class="mono brk">${esc(s)}</span>`);
const txl = (s, full) => (s ? `<span class="mono" title="${esc(s)}">${a(`tx/${s}`, esc(full ? s : short(s)))}</span>` : '');
const insc = (s, t) => (s ? `<span class="mono" title="${esc(s)}">${a(`inscription/${s}`, esc(t || short(s)))}</span>` : '');
const blk = (h) => (h ? a(`block/${h}`, esc(group(h))) : '');
const tld = (t) => (t ? a(`tld/${e1(t)}`, `<b>.${esc(t)}</b>`) : '');
/** Eine IP: mit Namen "name.tld", sonst "1.0.0.1.tld" */
const place = (d, name) => (d.ip ? a(`ip/${e1(`${d.ip}.${d.tld}`)}`, `<b>${esc(`${name || d.ip}.${d.tld}`)}</b>`) : tld(d.tld));
const token = (t) => (t ? a(`token/${e1(t)}`, `<b>${esc(t)}</b>`) : '');

// ------------------------------------------------------------------ Zahlen und Zeiten
const group = (n) => { const [i, f] = String(n).split('.'); return i.replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (f === undefined ? '' : `.${f}`); };
/** Kleinste Einheit mit d Nachkommastellen, genau: ("1050000000", 8) -> "10.5" */
function units(v, d) {
  if (!/^\d+$/.test(String(v ?? ''))) return esc(v);
  const t = String(BigInt(v)).padStart(Number(d) + 1, '0'), n = t.length - Number(d);
  return group(Number(d) ? `${t.slice(0, n)}.${t.slice(n)}`.replace(/\.?0+$/, '') : t);
}
const amount = (v, t) => units(v, names[t]?.decimals ?? 0);
const coins = (v) => (v == null ? '' : `${units(v, 8)} ${NETS[net].unit}`);
const nfts = (x, y) => (String(x) === String(y) ? `#${group(x)}` : `#${group(x)} to #${group(y)}`);
const nftLink = (t, x, y) => (String(x) === String(y) ? a(`nft/${e1(t)}/${x}`, `<b>${esc(t)} #${group(x)}</b>`) : `${token(t)} ${a(`nft/${e1(t)}/${x}`, nfts(x, y))}`);
const size = (n) => (n == null ? '' : n < 1000 ? `${n} bytes` : n < 1e6 ? `${(n / 1000).toFixed(1)} kB` : `${(n / 1e6).toFixed(2)} MB`);
const two = (n) => String(n).padStart(2, '0');
const fullTime = (t) => { if (!t) return ''; const d = new Date(t * 1000); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`; };
function when(t) {
  if (!t) return '';
  const s = Math.max(0, Date.now() / 1000 - t), full = fullTime(t);
  return `<time datetime="${esc(new Date(t * 1000).toISOString())}" title="${full}">${s < 90 ? 'just now' : s < 5400 ? `${Math.round(s / 60)} min ago` : s < 129600 ? `${Math.round(s / 3600)} h ago` : full.slice(0, 10)}</time>`;
}
const blocks = (n) => `${esc(n)} ${Number(n) === 1 ? 'block' : 'blocks'}`;
const many = (n, one, more = `${one}s`) => `${group(n)} ${Number(n) === 1 ? one : more}`;

// ------------------------------------------------------------------ Bausteine
const tag = (t, cls = '') => `<span class="tag ${cls}">${esc(t)}</span>`;
const box = (title, body, more = '') => `<section class="box"><h2>${title}${more}</h2>${body}</section>`;
const kv = (rows) => `<dl class="kv">${rows.filter(([, v]) => v !== '' && v != null).map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join('')}</dl>`;
const none = (t) => `<p class="muted">${t}</p>`;
const quote = (t) => (t ? `<p class="quote">${esc(t)}</p>` : '');
/** Tabelle; am Handy zwei Zeilen je Eintrag. Die Klassen p1, p2, p3, pe, pl, pn der Spalten: siehe Omni-Explorer */
const table = (cols, rows, cls = '') => `<div class="twrap"><table class="${cls}"><thead><tr>${cols.map(([c, k]) => `<th class="${k || ''}">${c}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((v, i) => `<td class="${cols[i][1] || ''}" data-l="${cols[i][2] ?? cols[i][0]}">${v}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
const here = (q) => { const s = new URLSearchParams(Object.entries(q).filter(([, v]) => v)).toString(); return `${location.pathname}${s ? `?${s}` : ''}`; };
/** Blaettern: die Seite steht in der Adresse */
function pager(v, q = {}) {
  const pages = Math.max(1, Math.ceil(v.total / v.size));
  if (pages < 2) return '';
  const b = (p, t, on) => (on ? `<a class="pg" href="${esc(here({ ...q, page: p > 1 ? p : '' }))}">${t}</a>` : `<span class="pg off">${t}</span>`);
  return `<div class="pager">${b(1, 'First', v.page > 1)}${b(v.page - 1, 'Previous', v.page > 1)}<span>Page ${group(v.page)} of ${group(pages)}</span>${b(v.page + 1, 'Next', v.page < pages)}${b(pages, 'Last', v.page < pages)}</div>`;
}
const chips = (list, on, q, key) => `<div class="chips">${list.map(([k, t]) => `<a class="${k === on ? 'on' : ''}" href="${esc(here({ ...q, [key]: k }))}"${k === on ? ' aria-current="true"' : ''}>${t}</a>`).join('')}</div>`;
const tabs = (list, on) => `<span class="tabs">${list.map(([k, t]) => `<a class="${k === on ? 'on' : ''}" href="${esc(here({ tab: k }))}">${t}</a>`).join('')}</span>`;

// ------------------------------------------------------------------ Befehle
const OPS = ['Activation', 'Prices changed', 'TLD claimed', 'TLD given', 'List type set', 'Added to list', 'Removed from list', 'List cleared', 'IP limit set', 'IP claimed', 'IP given', 'IP named', 'Message key set',
  'Inscription', 'File part', 'File', 'Folder created', 'File placed', 'File removed', 'Token created', 'Tokens sent', 'Tokens minted', 'Message', 'Wallet proofs', 'Swap offer', 'Swap accepted', 'Swap offer cancelled', 'App',
  'NFT minted', 'NFTs sent', 'NFT data', 'DEX offer', 'DEX offer taken back', 'DEX accepted', 'DEX payment', 'Folder removed', 'Moved'];
const FIELD = { 1: 'issuer', 2: 'holder' };
const COIN = { 2: 'tLTC', 3: 'tBTC', 4: 'PEP', 5: 'KOT' };
const KINDS = ['Fixed supply', 'Managed supply', 'Fixed supply', 'Managed supply', 'NFT collection'];
const LISTS = ['Whitelist: only listed addresses can claim IPs', 'Blacklist: everyone can claim IPs, except listed addresses'];
function kind(t) {
  if (t.op == null) return 'Unreadable command';
  if (t.op === 15 && !t.d.mime) return 'File list';
  if (t.op === 11 && !t.d.name) return 'IP name removed';
  if (t.op === 19 && t.d.kind === 4) return 'NFT collection created';
  if (t.op === 31 && t.d.replaces) return 'DEX offer replaced';
  if (t.op === 29 && t.d.first === t.d.last) return 'NFT sent';
  return OPS[t.op] || `Command ${t.op}`;
}
/** Worum es geht: ein Angebot oder das, was davon genommen wurde */
const goods = (ticker, d, n) => (d.first != null ? nftLink(ticker, d.first, d.last) : `${n == null ? '' : `<b>${amount(n, ticker)}</b> `}${token(ticker)}`);
/** Was ein Befehl tut, in einer Zeile */
function about(t) {
  const d = t.d || {}, of = t.of, at = () => place(d, t.op === 11 ? '' : t.place), file = (p) => `<span class="path">${esc(p)}</span>`;
  switch (t.op) {
    case 0: return esc(d.message);
    case 2: return `${tld(d.tld)}${d.message ? ` “${esc(d.message)}”` : ''}`;
    case 3: case 5: case 6: return `${tld(d.tld)} → ${addr(d.to)}`;
    case 4: return `${tld(d.tld)} ${d.mode ? 'blacklist' : 'whitelist'}`;
    case 7: return tld(d.tld);
    case 8: return `${tld(d.tld)} ${Number(d.limit) ? `${many(d.limit, 'IP')} per address` : 'closed for others'}`;
    case 9: return place(d);
    case 12: return at();
    case 10: return `${at()} → ${addr(d.to)}`;
    case 11: return d.name ? `${place(d)} is now <b>${esc(`${d.name}.${d.tld}`)}</b>` : place(d);
    case 13: return `${insc(t.txid, d.name || 'no name')} ${esc(d.mime)} · ${size(d.size)}`;
    case 14: return size(d.size);
    case 15: return d.mime ? `${insc(t.txid, d.name || 'no name')} ${esc(d.mime)}` : '';
    case 16: case 18: case 35: return `${at()} ${file(d.path)}`;
    case 17: return `${at()} ${file(d.path)} ${insc(d.id, 'content')}`;
    case 36: return `${at()} ${file(d.path)} → ${file(d.new_path)}`;
    case 19: return `${token(d.ticker)} ${esc(d.name)}${d.supply ? ` · ${units(d.supply, d.kind === 2 ? 8 : 0)}` : ''}`;
    case 20: return `<b>${amount(d.amount, d.ticker)}</b> ${token(d.ticker)} → ${addr(d.to)}`;
    case 21: return `<b>${amount(d.amount, d.ticker)}</b> ${token(d.ticker)}`;
    case 22: return `encrypted, to ${at()}`;
    case 23: return t.ok ? 'linked addresses on other coins' : '';
    case 24: return `${units(d.n, 8)} ${esc(COIN[d.x] || `coin ${d.x}`)} for ${units(d.m, 8)} ${esc(COIN[d.y] || `coin ${d.y}`)}`;
    case 25: case 26: return `offer ${txl(d.offer)}`;
    case 27: return `<b>${esc(d.name)}</b> on ${at()}`;
    case 28: return d.got?.id != null ? nftLink(d.ticker, d.got.id, d.got.id) : token(d.ticker);
    case 29: return `${nftLink(d.ticker, d.first, d.last)} → ${addr(d.to)}`;
    case 30: return `${nftLink(d.ticker, d.first, d.first)} ${esc(FIELD[d.field] || `field ${d.field}`)} data${d.text ? '' : ' removed'}`;
    case 31: return `${goods(d.ticker, d, d.amount)} for ${coins(d.price)}`;
    case 32: return of ? goods(of.ticker, of) : `offer ${txl(d.offer)}`;
    case 33: return of ? `${goods(of.ticker, of, d.got?.amount ?? d.amount)}${d.got ? ` for ${coins(d.got.price)}` : ''}${t.state && t.state !== 'paid' ? ` ${tag(t.state === 'running' ? 'waiting for payment' : 'not paid in time', t.state === 'running' ? 'acc' : '')}` : ''}` : `offer ${txl(d.offer)}`;
    case 34: return d.got ? `${goods(d.got.ticker, { first: d.got.from, last: d.got.to }, d.got.amount)} for ${coins(d.got.price)} → ${addr(d.got.seller)}` : of ? goods(of.ticker, of) : `acceptance ${txl(d.accept)}`;
    default: return '';
  }
}
function txTable(list, empty = 'No commands yet.') {
  if (!list.length) return none(empty);
  return table([['Type', 'p1'], ['Details', 'p2'], ['From', 'pw'], ['Time'], ['Transaction', 'pe']], list.map((t) => [
    `${esc(kind(t))}${t.ok ? '' : ` ${tag('invalid', 'bad')}`}`, `<span>${about(t)}${t.ok ? '' : ` <small class="muted">${esc(t.why)}</small>`}</span>`, addr(t.from), when(t.time), txl(t.txid)]), 'txs');
}
const tokenTable = (list, supply = true) => table([['Ticker', 'p1'], ['Name', 'p2'], ['Kind'], ...(supply ? [['Supply', 'r p3']] : []), ['Created on', 'pl', 'on'], ['Commands', 'r pn'], ['Created', 'pe']], list.map((t) => [
  token(t.ticker), `<span class="clip">${esc(t.name)}</span>`, t.nft ? tag('NFT', 'acc') : esc(KINDS[t.kind]), ...(supply ? [t.total == null ? '' : units(t.total, t.decimals)] : []), place(t, t.place), group(t.txs), when(t.time)]), 'tokens');
const each = (o) => { const n = BigInt(o.amount || 0) || 1n, d = BigInt(10) ** BigInt(names[o.ticker]?.decimals ?? 0); const p = (BigInt(o.price) * d) / n; return p > 0n ? coins(p) : `under ${coins(1)}`; };
const offerTable = (list) => table([['For sale', 'p1'], ['Available', 'r'], ['Price each', 'r pl', '×'], ['All for', 'r p3'], ['Seller', 'pn'], ['Time to pay', 'r pn'], ['Offer', 'pe'], ['', 'do']], list.map((o) => [
  o.from != null ? nftLink(o.ticker, o.from, o.to) : token(o.ticker), `${amount(o.left, o.ticker)}${o.left === o.amount ? '' : ` <small class="muted">of ${amount(o.amount, o.ticker)}</small>`}`, each(o), coins(o.price), addr(o.seller), blocks(o.window), txl(o.id), X.wallet(net, 'mb-dex', o.id, 'Buy')]), 'offers');
const saleTable = (list) => table([['Bought', 'p1'], ['Paid', 'r p3'], ['Buyer', 'pl pw', 'by'], ['Seller', 'pn'], ['Time'], ['Transaction', 'pe']], list.map((s) => [goods(s.ticker, s, s.amount), coins(s.price), addr(s.buyer), addr(s.seller), when(s.time), txl(s.txid)]), 'sales');
/** Annahmen einer Adresse, die noch auf die Zahlung warten */
const waitTable = (list, who, key) => table([['Token', 'p1'], ['Price', 'r p3'], [who, 'pl'], ['Pay until block', 'r pl', 'until block'], ['Acceptance', 'pe']], list.map((t) => [goods(t.ticker, { first: t.from, last: t.to }, t.amount), coins(t.price), addr(t[key]), group(t.until), txl(t.id)]));

// ------------------------------------------------------------------ Inschriften
const file = (id) => `/content/${id}`;
const MEDIA = { image: 'Picture', video: 'Video', audio: 'Audio', html: 'HTML', text: 'Text', other: 'File' };
const img = (id, alt) => `<img loading="lazy" decoding="async" src="${file(id)}" alt="${esc(alt)}">`;
const picture = (i) => (i.media !== 'image' ? `<span class="what">${esc(MEDIA[i.media])}</span>` : pics ? img(i.id, i.name || 'Inscription') : `<span class="what">Picture</span><button type="button" class="alt" data-pic="${i.id}" aria-label="Show the picture ${esc(i.name)}">Show</button>`);
const card = (i) => `<a class="card" href="${esc(url(`inscription/${i.id}`))}"><span class="pic">${picture(i)}</span><span class="cap"><b>${esc(i.name || short(i.id))}</b><small title="${esc(i.mime)}">${esc(i.mime || 'no type')}${i.size == null ? '' : ` · ${size(i.size)}`}</small><small>${when(i.time)}</small></span></a>`;
function stage(i) {
  const start = (t) => `<span class="what muted">${esc(MEDIA[i.media])} · ${size(i.size)}</span><button type="button" class="alt" data-start="${i.id}">${t}</button>`;
  if (i.media === 'image') return pics ? img(i.id, i.name || 'Inscription') : start('Show picture');
  if (i.media === 'html') return start('Start');
  if (i.media === 'video' || i.media === 'audio') return start('Play');
  if (i.text != null) return `<pre>${esc(i.text)}</pre>`;
  return `<p class="muted">${esc(i.mime || 'File')} · ${size(i.size)}</p>`;
}
function begin(el, i) {
  if (i.media === 'image') { el.innerHTML = img(i.id, i.name || 'Inscription'); return; }
  if (i.media === 'html') {
    const f = document.createElement('iframe');
    f.title = 'Inscription'; f.referrerPolicy = 'no-referrer';
    f.setAttribute('sandbox', 'allow-scripts allow-pointer-lock');
    f.src = file(i.id);
    el.replaceChildren(f);
    return;
  }
  const m = document.createElement(i.media);
  m.controls = true; m.autoplay = true; m.src = file(i.id);
  el.replaceChildren(m);
}
const appView = (x) => `<div class="app"><b>${esc(x.name)}</b><span>${x.play ? insc(x.play, 'Open') : ''}</span><p class="muted">on ${place(x)}${x.version ? ` · version ${esc(x.version)}` : ''}${x.genre ? ` · ${esc(x.genre)}` : ''}${x.players ? ` · ${esc(x.players)} players` : ''}</p>${x.about ? `<p>${esc(x.about)}</p>` : ''}${x.rights?.length ? `<p>${x.rights.map((r) => tag(r)).join('')}</p>` : ''}</div>`;

/** Ein Datenfeld einer NFT: MoonBrix-Inschrift, Ordinals-Inschrift (wo es sie gibt) oder der Text selbst */
async function field(el, raw, found, still) {
  if (!raw) { el.innerHTML = none('Empty.'); return; }
  const i = found?.[raw.trim()];
  if (i) { el.innerHTML = `<div class="pic">${picture(i)}</div><p>${insc(i.id, i.name || 'Inscription')} <small class="muted">${esc(i.mime)}</small></p>`; return; }
  if (NETS[net].ord && await TD.view(el, raw, still).catch(() => false)) return;
  if (still()) el.innerHTML = `<pre class="stored">${esc(raw)}</pre>`;
}

// ------------------------------------------------------------------ Seiten
const pages = {
  async home() {
    const v = await get('home'), c = v.counts, x = v.activation;
    const stat = (k, n, path) => `<a class="stat" href="${esc(url(path))}"><small>${k}</small><b>${group(n)}</b></a>`;
    return { title: '', live: true, html: `<div class="stats">${stat('Commands', c.txs, 'txs')}${stat('TLDs', c.tlds, 'tlds')}${stat('IPs claimed', c.ips, 'txs?kind=names')}${stat('Tokens', c.tokens, 'tokens?kind=tokens')}${stat('NFT collections', c.nfts, 'tokens?kind=nfts')}${stat('Inscriptions', c.inscriptions, 'inscriptions')}${stat('DEX sales', c.sales, 'dex')}</div>
      ${box('Latest commands', txTable(v.txs), a('txs', 'All', 'more'))}
      ${box('New tokens', v.tokens.length ? tokenTable(v.tokens, false) : none('No tokens yet.'), a('tokens', 'All', 'more'))}
      ${box(`MoonBrix on ${esc(NETS[net].name)}`, `<div class="split"><div>${kv([['Active since', `Block ${blk(x.h)}${x.time ? ` · ${fullTime(x.time)}` : ''}`], ['Activated by', addr(x.owner, true)], ['Message', quote(x.message)], ['Activation', txl(x.txid)]])}</div>
        <div><h3>Price of a TLD</h3>${x.until && state.tip >= x.until ? `<p>The prices ended with block ${group(x.until)}. A TLD costs only the network fee until the protocol owner sets new ones.</p>` : `${kv((x.prices || []).map(([from, p], i, l) => [i + 1 < l.length ? (l[i + 1][0] - 1 === from ? many(from, 'character') : `${from} to ${l[i + 1][0] - 1} characters`) : `${from} characters or more`, coins(p)]))}${x.until ? `<p class="muted">Prices valid until block ${group(x.until)}. After that a TLD costs only the network fee, unless the protocol owner renews them.</p>` : ''}`}</div></div>`)}` };
  },

  async txs(_, q) {
    const v = await get('txs', { kind: q.kind, page: q.page });
    return { title: 'Commands', html: box(`Commands <small>${group(v.total)}</small>`, `${chips([['', 'All'], ['names', 'Names'], ['files', 'Files'], ['tokens', 'Tokens'], ['dex', 'DEX'], ['other', 'Other'], ['invalid', 'Invalid']], q.kind || '', {}, 'kind')}${txTable(v.txs, 'Nothing of this kind yet.')}${pager(v, { kind: q.kind })}`) };
  },

  async tlds(_, q) {
    const v = await get('tlds', { page: q.page });
    return { title: 'TLDs', html: box(`TLDs <small>${group(v.total)}</small>`, (v.tlds.length ? table([['TLD', 'p1'], ['Message', 'p2'], ['IPs', 'r pl'], ['Owner'], ['Claimed', 'pe']], v.tlds.map((t) => [tld(t.tld), `<span class="clip">${esc(t.message)}</span>`, group(t.ips), addr(t.owner), when(t.time)])) : none('No TLDs yet.')) + pager(v)) };
  },

  async tld(name, q) {
    const tab = q.tab === 'txs' ? 'txs' : '', v = await get(`tld/${e1(name)}`, { page: tab ? '' : q.page });
    const h = tab ? await get(`tld/${e1(name)}/txs`, { page: q.page }) : null;
    const ips = v.ips.length ? table([['Name', 'p1'], ['IP', 'p2'], ['Owner'], ['Claimed in block', 'r pe pl', 'block']], v.ips.map((i) => [i.name ? place({ ip: i.ip, tld: v.tld }, i.name) : '', place({ ip: i.ip, tld: v.tld }), addr(i.owner), blk(i.h)])) + pager(v) : none('No IPs on this TLD yet.');
    return { title: `.${v.tld}`, html: `${box(`.${esc(v.tld)} <small>TLD</small>`, `<div class="split"><div>${kv([['Owner', addr(v.owner, true)], ['Message', quote(v.message)], ['Claimed', `${v.time ? `${fullTime(v.time)} · ` : ''}block ${blk(v.block)}`], ['Claimed in', txl(v.txid)]])}</div>
        <div>${kv([['Who can claim', LISTS[v.mode]], ['Limit', Number(v.limit) ? `${many(v.limit, 'IP')} per address` : 'Closed: only the owner claims'], ['On the list', group(v.listed)]])}
        ${v.list.length ? `<details class="raw"><summary>${v.mode ? 'Blacklist' : 'Whitelist'}</summary><ul class="hits">${v.list.map((x) => `<li>${addr(x, true)}</li>`).join('')}</ul>${v.listed > v.list.length ? none(`Showing the first ${v.list.length}.`) : ''}</details>` : ''}</div></div>`)}
      ${box(tabs([['', `IPs <small>${group(v.total)}</small>`], ['txs', `Commands <small>${group(v.txs)}</small>`]], tab), h ? txTable(h.txs) + pager(h, { tab }) : ips)}` };
  },

  async ip(name, q) {
    const v = await get(`ip/${e1(name)}`), h = await get(`ip/${e1(name)}/txs`, { page: q.page }), at = `${v.ip}.${v.tld}`;
    const row = (f) => { const deep = f.path.split('/').length - 1; return [`<span class="path">${'  '.repeat(deep)}${f.id ? a(`inscription/${f.id}`, esc(f.path)) : `${esc(f.path)}/`}</span>`, f.id ? esc(f.mime || '') : 'Folder', blk(f.h)]; };
    return { title: v.name ? `${v.name}.${v.tld}` : at, html: `${box(`${esc(v.name ? `${v.name}.${v.tld}` : at)} <small>${esc(v.name ? at : 'IP')}</small>`, kv([['TLD', tld(v.tld)], ['Owner', addr(v.owner, true)], ['Message key', v.key ? `<span class="mono brk">${esc(v.key)}</span>` : ''], ['Claimed', `${v.time ? `${fullTime(v.time)} · ` : ''}block ${blk(v.block)}`], ['Claimed in', txl(v.txid)]]), net === 'kot' ? X.person(`${v.name || v.ip}.${v.tld}`) : X.wallet(net, 'mb-name', at))}
      ${v.files.length ? box(`Files <small>${group(v.files_total)}</small>`, table([['Path', 'p1'], ['Type'], ['Block', 'r pe pl', 'block']], v.files.map(row)) + (v.files_total > v.files.length ? none(`Showing the first ${group(v.files.length)}.`) : '')) : ''}
      ${v.tokens.length ? box(`Tokens <small>${group(v.tokens.length)}</small>`, tokenTable(v.tokens, false)) : ''}
      ${v.apps.length ? box(`Apps <small>${group(v.apps.length)}</small>`, v.apps.map(appView).join('')) : ''}
      ${box(`Commands <small>${group(h.total)}</small>`, txTable(h.txs) + pager(h))}` };
  },

  async tokens(_, q) {
    const v = await get('tokens', q), f = { kind: q.kind, q: q.q };
    return { title: 'Tokens', html: box(`Tokens <small>${group(v.total)}</small>`, `<form class="find" id="find"><input name="q" type="search" maxlength="100" autocapitalize="none" spellcheck="false" placeholder="Ticker or name" aria-label="Find a token" value="${esc(q.q || '')}"><button type="submit" class="alt">Find</button></form>
      ${chips([['', 'All'], ['tokens', 'Tokens'], ['nfts', 'NFT collections']], q.kind || '', f, 'kind')}${v.tokens.length ? tokenTable(v.tokens) : none(q.q ? 'No token matches.' : 'No tokens yet.')}${pager(v, f)}`),
    ready() { $('#find').onsubmit = (e) => { e.preventDefault(); go(here({ ...f, q: e.target.q.value.trim() })); }; } };
  },

  async token(t, q) {
    const v = await get(`token/${e1(t)}`), x = v.token, tab = ['holders', 'dex'].includes(q.tab) ? q.tab : '';
    const l = tab === 'dex' ? null : await get(`token/${e1(x.ticker)}/${tab || 'txs'}`, { page: q.page });
    let body;
    if (tab === 'holders') body = l.holders.length ? table([['Address', 'p1'], [x.nft ? 'NFTs' : 'Balance', 'r pl'], ['Share', 'r pe'], ['On the DEX', 'r pl'], ['Reserved by buyers', 'r pl', 'Reserved']], l.holders.map((h) => [addr(h.address, true), units(h.total, x.decimals), `${esc(h.share)} %`, Number(h.offered) ? units(h.offered, x.decimals) : '', Number(h.reserved) ? units(h.reserved, x.decimals) : '']), 'holders') + (l.more ? none(`Only the first ${group(l.total)} addresses are counted here.`) : '') + pager(l, { tab }) : none('Nobody holds this token.');
    else if (tab === 'dex') body = `<h3>Open offers</h3>${v.offers.length ? offerTable(v.offers) : none('No open offers.')}<h3>Latest sales</h3>${v.sales.length ? saleTable(v.sales) : none('Never sold on the DEX.')}`;
    else body = txTable(l.txs) + pager(l);
    return { title: `${x.ticker} · ${x.name}`, html: `${box(`${esc(x.name)} <small>${esc(x.ticker)}</small>`, `<div class="split"><div>${kv([['Kind', x.nft ? tag('NFT collection', 'acc') : esc(KINDS[x.kind])], [x.nft ? 'NFTs' : 'Supply', `<b>${units(x.total, x.decimals)}</b>`], ['Divisible', x.nft ? '' : x.decimals ? 'Yes, 8 decimals' : 'No'],
          ['Created on', place(x, x.place)], ['Owner', addr(x.owner, true)], ['Created by', x.creator === x.owner ? '' : addr(x.creator, true)], ['Created', `${fullTime(x.time)} · block ${blk(x.block)}`], ['Created in', txl(x.txid)]])}</div>
        <div>${x.nft && Number(x.total) ? `<h3>NFTs <small>#1 to #${group(x.total)}</small></h3><form class="pick" id="pick"><input inputmode="numeric" aria-label="NFT number" value="1"><button type="submit" class="alt">Show</button></form>` : ''}</div></div>`, X.wallet(net, 'mb-tok', x.ticker))}
      ${box(tabs([['', `Commands <small>${group(x.txs)}</small>`], ['holders', x.nft ? 'Owners' : 'Holders'], ['dex', 'DEX']], tab), body)}`,
    ready() { const f = $('#pick'); if (f) f.onsubmit = (e) => { e.preventDefault(); const n = X.clean($('input', f).value); if (/^\d{1,18}$/.test(n)) go(url(`nft/${e1(x.ticker)}/${n}`)); }; } };
  },

  // immer genau EINE NFT je Frage (Nutzer 2026-12-22)
  async nft(t, q, n) {
    const [v, k] = await Promise.all([get(`token/${e1(t)}/nft/${e1(n)}`), get(`token/${e1(t)}`)]), x = v.nft, last = Number(k.token.total);
    const step = (i, l) => (i >= 1 && i <= last ? a(`nft/${e1(x.ticker)}/${i}`, l, 'pg') : `<span class="pg off">${l}</span>`);
    const st = { free: '', offered: `Offered on the DEX in ${txl(x.in)}`, reserved: `Sold on the DEX, waiting for the payment (${txl(x.in)})` }[x.state];
    return { title: `${x.ticker} #${x.id}`, html: box(`${esc(x.ticker)} #${group(x.id)} <small>${esc(k.token.name)}</small>`, `<div class="pager head">${step(x.id - 1, 'Previous')}<span>of ${group(last)}</span>${step(x.id + 1, 'Next')}</div>
      ${kv([['Collection', token(x.ticker)], ['Owner', addr(x.holder, true)], ['State', st], ['Minted in', `${txl(x.txid)} · block ${blk(x.h)}`]])}
      <div class="fields">${[['grant', 'Grant data', 'set when it was minted, for ever'], ['issuer', 'Issuer data', 'set by the owner of the collection'], ['holder', 'Holder data', 'set by whoever holds the NFT']].map(([f, l, who]) => `<div><h3>${l} <small>${who}</small></h3><div data-f="${f}"></div></div>`).join('')}</div>`, X.wallet(net, 'mb-nft', [x.ticker, x.id])),
    ready(still) { for (const f of ['grant', 'issuer', 'holder']) field($(`[data-f="${f}"]`), x.data[f], v.inscriptions, still); } };
  },

  async dex(_, q) {
    const v = await get('dex', { page: q.page });
    return { title: 'DEX', live: v.page === 1, html: `${v.page > 1 ? '' : `${box(`Open offers <small>${group(v.offers.length)}</small>`, v.offers.length ? offerTable(v.offers) : none('No open offers.'))}
      ${v.running.length ? box(`Waiting for payment <small>${group(v.running.length)}</small>`, table([['Token', 'p1'], ['Price', 'r p3'], ['Buyer', 'pl pw', 'by'], ['Seller', 'pn'], ['Pay until block', 'r pl', 'until block'], ['Acceptance', 'pn']], v.running.map((t) => [goods(t.of?.ticker, t.of || {}, t.d.got.amount), coins(t.d.got.price), addr(t.from), addr(t.of?.seller), group(t.d.got.until), txl(t.txid)]))) : ''}`}
      ${box(`Sales <small>${group(v.total)}</small>`, (v.sales.length ? saleTable(v.sales) : none('No sales yet.')) + pager(v))}` };
  },

  async inscriptions(_, q) {
    const v = await get('inscriptions', q);
    return { title: 'Inscriptions', html: box(`Inscriptions <small>${group(v.total)}</small>`, `${chips([['', 'All'], ['image', 'Pictures'], ['video', 'Video'], ['audio', 'Audio'], ['html', 'HTML'], ['text', 'Text'], ['other', 'Other']], q.kind || '', {}, 'kind')}${v.inscriptions.length ? `<div class="cards">${v.inscriptions.map(card).join('')}</div>` : none(q.kind ? 'Nothing of this kind yet.' : 'No inscriptions yet.')}${pager(v, { kind: q.kind })}`) };
  },

  async inscription(id) {
    const v = await get(`inscription/${e1(id)}`), i = v.inscription;
    return { title: i.name || 'Inscription', html: `${box(`${esc(i.name || 'Inscription')} <small>${esc(MEDIA[i.media])}</small>`, `<div class="insc"><div class="stage" id="stage">${stage(i)}</div><div>${kv([['Name', esc(i.name)], ['Content type', esc(i.mime)], ['Size', size(i.size)], ['Stored in', i.kind === 'single' ? '1 transaction' : i.lists > 1 ? many(i.lists, 'list of parts', 'lists of parts') : many(i.parts?.length, 'part')],
        ['Sender', addr(i.sender, true)], ['Inscribed', `${v.time ? `${fullTime(v.time)} · ` : ''}block ${blk(i.h)}`], ['SHA-256', `<span class="mono brk">${esc(i.sha)}</span>`], ['ID', `<span class="mono brk">${a(`tx/${i.id}`, esc(i.id))}</span>`]])}</div></div>`, X.wallet(net, 'mb-file', i.id))}
      ${v.uses.length ? box('Used by', txTable(v.uses)) : ''}`,
    ready() { main.onclick = (e) => { if (e.target.closest('[data-start]')) begin($('#stage'), i); }; } };
  },

  async apps() {
    const v = await get('apps');
    return { title: 'Apps', html: box(`Apps <small>${group(v.total)}</small>`, v.apps.length ? v.apps.map(appView).join('') + (v.total > v.apps.length ? none(`Showing the first ${v.apps.length}.`) : '') : none('No apps yet.')) };
  },

  async address(s, q) {
    const v = await get(`address/${e1(s)}`, { page: q.page }), wait = (l) => l.filter((x) => x.until > state.tip);
    const buys = wait(v.buys), sells = wait(v.sells);
    return { title: `Address ${short(s)}`, html: `${box(`Address${v.shown ? ` <small>${esc(v.shown)}</small>` : ''}`, `<p class="mono big brk">${esc(v.address)}</p>${X.sameAddress('mb', net, v.address)}`)}
      ${v.tlds.length || v.ips.length ? box('Names', kv([['TLDs', v.tlds.map(tld).join(' ')], ['IPs', !v.ips.length ? '' : `<span class="toks">${v.ips.map((i) => `<span>${place(i, i.name)}${i.name ? ` <small>${esc(i.ip)}</small>` : ''}</span>`).join('')}</span>${v.ips_total > v.ips.length ? none(`Showing the first ${v.ips.length} of ${group(v.ips_total)}.`) : ''}`]])) : ''}
      ${box('Tokens', v.balances.length ? table([['Token', 'p1'], ['Name', 'p2'], ['Free', 'r p3'], ['On the DEX', 'r pl'], ['Reserved by buyers', 'r pl', 'Reserved']], v.balances.map((b) => [token(b.ticker), `<span class="clip">${esc(b.name)}</span>`, units(b.free, b.decimals), Number(b.offered) ? units(b.offered, b.decimals) : '', Number(b.reserved) ? units(b.reserved, b.decimals) : ''])) : none('No tokens on this address.'))}
      ${v.nfts.length ? box('NFTs', table([['NFTs', 'p1'], ['State', 'p3']], v.nfts.map((n) => [nftLink(n.ticker, n.from, n.to), { free: 'free', offered: 'offered on the DEX', reserved: 'waiting for payment' }[n.state] || ''])) + (v.nfts.length >= 500 ? none('Showing the first 500 entries.') : '')) : ''}
      ${v.offers.length ? box('Open DEX offers', offerTable(v.offers)) : ''}
      ${buys.length ? box('Has to pay', waitTable(buys, 'Seller', 'seller')) : ''}${sells.length ? box('Waiting for payment', waitTable(sells, 'Buyer', 'buyer')) : ''}
      ${v.wallets?.length ? box('Linked addresses <small>proven with a signature</small>', kv(v.wallets.map(([c, x]) => [esc(c.toUpperCase()), `<span class="mono brk">${esc(x)}</span>`]))) : ''}
      ${box(`Commands <small>${group(v.total)}</small>`, txTable(v.txs, 'No MoonBrix commands from or to this address.') + pager(v))}` };
  },

  async tx(id) {
    const v = await get(`tx/${e1(id)}`), t = v.tx, d = t.d || {}, g = d.got || {}, of = t.of;
    const ext = `<a class="more" href="${esc(X.txPage(net, t.txid))}" target="_blank" rel="noopener">${esc(NETS[net].name)} transaction ↗</a>`;
    const o = v.offer, offer = t.op !== 31 || !t.ok ? '' : o ? `${tag('open', 'ok')} ${amount(o.left, o.ticker)} of ${amount(o.amount, o.ticker)} left${o.open ? `, ${many(o.open, 'buyer')} still to pay` : ''}` : tag('closed');
    const tic = d.ticker || of?.ticker, mb = (x, l) => (x ? insc(x, l || x) : ''), txt = (x) => (x ? `<span class="brk">${esc(x)}</span>` : '');
    const rows = [['Type', `<b>${esc(kind(t))}</b>`], ['State', t.ok ? tag('Valid', 'ok') : `${tag('Invalid', 'bad')} ${esc(t.why)}`], ['Offer', offer], ['Payment', t.state ? { paid: tag('paid', 'ok'), running: tag('waiting for payment', 'acc'), expired: tag('not paid in time') }[t.state] : ''],
      ['From', addr(t.from, true)], ['To', addr(d.to, true)], ['TLD', d.ip ? '' : tld(d.tld)], ['IP', d.ip ? `${place(d, t.place)}${t.place ? ` <small>${esc(d.ip)}</small>` : ''}` : ''],
      ['Name', t.op === 11 ? (d.name ? `<b>${esc(d.name)}</b>` : 'removed') : txt(d.name)], ['Message', t.op === 22 ? `Encrypted for the owner of the IP, ${size(d.size)}` : quote(d.message)],
      ['List', d.mode === undefined ? '' : LISTS[d.mode] || esc(d.mode)], ['Limit', d.limit === undefined ? '' : Number(d.limit) ? `${many(d.limit, 'IP')} per address` : 'Closed for others'], ['Message key', d.key ? `<span class="mono brk">${esc(d.key)}</span>` : ''],
      ['Token', token(tic)], ['Kind', d.kind === undefined ? '' : `${esc(KINDS[d.kind] || d.kind)}${d.kind === 2 || d.kind === 3 ? ', divisible' : ''}`], ['Supply', d.supply ? units(d.supply, d.kind === 2 ? 8 : 0) : ''],
      ['Amount', d.amount ? `<b>${amount(d.amount, tic)}</b>` : ''], ['Reserved', t.op === 33 && t.ok ? amount(g.amount, tic) : ''], ['Bought', t.op === 34 && t.ok && g.from == null ? `<b>${amount(g.amount, tic)}</b>` : ''],
      ['NFTs', d.first != null ? nftLink(tic, d.first, d.last) : g.id != null ? nftLink(tic, g.id, g.id) : of?.first != null ? nftLink(tic, of.first, of.last) : ''],
      ['Price', d.price ? coins(d.price) : g.price ? coins(g.price) : ''], ['Seller', of ? addr(of.seller, true) : ''], ['Time to pay', d.window === undefined ? '' : blocks(d.window)], ['Pay until', g.until ? `Block ${group(g.until)}` : ''],
      ['Replaces', txl(d.replaces, true)], ['For offer', txl(of && t.op !== 31 ? of.offer : d.offer, true)], ['Acceptance', txl(d.accept, true)],
      ['Data field', d.field === undefined ? '' : esc(FIELD[d.field] || d.field)], ['Data', t.op === 28 ? txt(d.grant) || '<span class="muted">Empty</span>' : t.op === 30 ? txt(d.text) || '<span class="muted">Removed</span>' : ''],
      ['Path', d.path === undefined ? '' : `<span class="path">${esc(d.path)}</span>`], ['New path', d.new_path === undefined ? '' : `<span class="path">${esc(d.new_path)}</span>`], ['Inscription', v.inscription ? insc(t.txid, 'Show the content') : mb(d.id)],
      ['Content type', esc(d.mime)], ['Size', [13, 14].includes(t.op) ? size(d.size) : ''], ['Parts', d.parts ? d.parts.slice(0, 100).map((p) => txl(p)).join(' ') + (d.parts.length > 100 ? ` and ${group(d.parts.length - 100)} more` : '') : ''], ['Next list', t.op === 15 ? txl(d.next, true) : ''],
      ['About', txt(d.about)], ['Version', esc(d.version)], ['Genre', esc(d.genre)], ['Players', esc(d.players)], ['Play page', mb(d.play)], ['Cover', mb(d.cover)], ['Icon', mb(d.icon)], ['Rights', (d.rights || []).map((r) => tag(r)).join('')],
      ['Gives', t.op === 24 ? `${units(d.n, 8)} ${esc(COIN[d.x] || d.x)}` : ''], ['Wants', t.op === 24 ? `${units(d.m, 8)} ${esc(COIN[d.y] || d.y)}` : ''], ['Until block', t.op === 24 ? group(d.exp) : ''],
      ['Fees go to', addr(d.fee, true)], ['TLD prices', d.prices ? d.prices.map(([n, p]) => `from ${many(n, 'character')}: ${coins(p)}`).join('<br>') : ''], ['Linked', (d.proofs || []).map(([c, x]) => `${esc(c.toUpperCase())} <span class="mono brk">${esc(x)}</span>`).join('<br>')],
      ['Block', blk(t.block)], ['Time', fullTime(t.time)], ['Confirmations', group(t.confirmations)], ['Transaction', `<span class="mono brk">${esc(t.txid)}</span>`]];
    return { title: `${kind(t)} ${short(t.txid)}`, html: `${box('Transaction', kv(rows), ext)}${v.uses.length ? box(t.op === 31 || t.op === 33 ? 'What followed' : 'Used by', txTable(v.uses)) : ''}` };
  },

  async block(h) {
    const v = await get(`block/${e1(h)}`), step = (n, t) => (n ? a(`block/${n}`, t, 'pg') : `<span class="pg off">${t}</span>`);
    return { title: `Block ${group(v.block)}`, html: box(`Block ${group(v.block)} <small>${esc(fullTime(v.time))}</small>`, `<div class="pager head">${step(v.before, 'Previous')}<span>Blocks with MoonBrix commands</span>${step(v.after, 'Next')}</div>${txTable(v.txs, 'No MoonBrix commands in this block.')}`) };
  },

  async search(_, q) {
    const s = (q.q || '').trim(), v = await get('search', { q: s });
    const path = (h) => (h.kind === 'token' ? `token/${e1(h.token.ticker)}` : `${h.kind}/${e1(h[h.kind])}`);
    if (v.hits.length === 1 && !v.more) { go(url(path(v.hits[0])), true, s); return null; }
    const line = { token: (h) => `${token(h.token.ticker)} ${esc(h.token.name)} ${h.token.nft ? tag('NFT', 'acc') : ''}`, tld: (h) => `${tld(h.tld)} <span class="muted">TLD</span>`, ip: (h) => `${a(path(h), `<b>${esc(h.name || h.ip)}</b>`)} <span class="muted">${h.name ? esc(h.ip) : 'IP'}</span>`,
      block: (h) => `${a(path(h), `Block ${group(h.block)}`)} <span class="muted">${many(h.txs, 'MoonBrix command')}</span>`, tx: (h) => txl(h.tx, true), inscription: (h) => insc(h.inscription, h.inscription), address: (h) => addr(h.address, true) };
    return { title: 'Search', html: box(`Search <small>${esc(s)}</small>`, v.hits.length ? `<ul class="hits">${v.hits.map((h) => `<li>${line[h.kind](h)}</li>`).join('')}</ul>${v.more ? none(`${group(v.more)} more. Please search for a longer part of the name.`) : ''}` : await X.nothing('mb', net, s, `Nothing found on ${NETS[net].name}. You can search for a name, a TLD, an IP, a token, an address, a transaction ID or a block number.`)) };
  },
};

// ------------------------------------------------------------------ Wechseln
function where() {
  const seg = location.pathname.slice(BASE.length).split('/').filter(Boolean).map((s) => { try { return decodeURIComponent(s); } catch { return s; } });
  const n = Object.keys(NETS).find((k) => NETS[k].path && NETS[k].path === `/${seg[0]}`);
  if (n) seg.shift();
  return { net: n || 'kot', page: seg[0] || 'home', arg: seg[1] || '', arg2: seg[2] || '', q: Object.fromEntries(new URLSearchParams(location.search)) };
}
/** Von jeder Einzelseite gibt es auf der anderen Kette nur ihre Liste (common.js sameOn) */
const LIST_OF = { tx: 'txs', block: 'txs', tld: 'tlds', ip: 'tlds', token: 'tokens', nft: 'tokens', inscription: 'inscriptions' };
const seekNow = () => history.state?.seek || '';
/** `seek`: die Suche, die geradewegs hierher gefuehrt hat; sie steht weiter im Feld und kommt beim Wechsel der Kette mit */
function go(to, replace, seek) {
  history[replace ? 'replaceState' : 'pushState'](seek ? { seek } : null, '', to);
  draw();
}
const NAV = [['home', '', 'Overview'], ['txs', 'txs', 'Commands', ['tx', 'block']], ['tlds', 'tlds', 'Names', ['tld', 'ip']], ['tokens', 'tokens', 'Tokens', ['token', 'nft']], ['dex', 'dex', 'DEX'], ['inscriptions', 'inscriptions', 'Inscriptions', ['inscription']], ['apps', 'apps', 'Apps']];
function drawNets() {
  const list = Object.keys(NETS).filter((k) => nets.includes(k)), at = where();
  $('#nets').innerHTML = list.map((k) => `<a class="${k === net ? 'on' : ''}" href="${BASE}${NETS[k].path}/${k === net ? '' : esc(X.sameOn(k, at, LIST_OF, seekNow()))}"${k === net ? ' aria-current="true"' : ''}>${NETS[k].unit}</a>`).join('');
}
async function draw(quiet) {
  const at = where(), my = ++turn, still = () => my === turn;
  net = at.net;
  clearTimeout(draw.timer);
  if (!quiet) {
    names = {};
    $('#chainname').textContent = NETS[net].name;
    $('.brand').href = url('');
    X.foot('mb', net);
    drawNets();
    $('#nav').innerHTML = NAV.map(([k, p, t, sub]) => a(p, t, k === at.page || sub?.includes(at.page) ? 'on' : '')).join('');
    $('#q').value = at.page === 'search' ? at.q.q || '' : seekNow();
    main.classList.add('busy');
  }
  let v;
  try {
    const page = Object.hasOwn(pages, at.page) ? pages[at.page] : null;
    if (!page) throw new Error('There is no such page.');
    v = await page(at.arg, at.q, at.arg2);
    if (!still() || !v) return;
  } catch (err) {
    if (!still()) return;
    if (quiet || err.gone) again(still, 5000);   // auch nach einem Fehler geht es von selbst weiter
    if (quiet) { $('#tip').textContent = 'Not up to date: no answer right now, trying again …'; return; }
    main.classList.remove('busy');
    document.title = 'MoonBrix Explorer';
    main.onclick = null;
    main.innerHTML = box('Nothing to show', `<p>${esc(err.message)}</p>`);
    window.scrollTo(0, 0);
    return;
  }
  document.title = v.title ? `${v.title} · MoonBrix Explorer` : 'MoonBrix Explorer';
  $('#tip').textContent = `${NETS[net].name} block ${group(state.tip)}`;
  main.onclick = null;
  main.innerHTML = (state.filling ? `<p class="warn">The list of commands is still being built (block ${group(state.filling.done)} of ${group(state.filling.tip)}). Until then, some are missing here.</p>` : '') + v.html;
  main.classList.remove('busy');
  if (!quiet) window.scrollTo(0, 0);
  v.ready?.(still);
  if (v.live) again(still);
}
/** Was sich von selbst aendert, alle 30 s neu, nur wenn jemand hinschaut */
function again(still, wait = 30000) {
  clearTimeout(draw.timer);
  draw.timer = setTimeout(function next() { if (!still()) return; if (document.hidden) draw.timer = setTimeout(next, 5000); else draw(true); }, wait);
}

// ------------------------------------------------------------------ Bilder an und aus
function switchPics(on) {
  pics = on;
  const b = $('#pics');
  b.setAttribute('aria-pressed', String(on));
  b.textContent = on ? 'Pictures on' : 'Show pictures';
}
$('#pics').onclick = () => {
  switchPics(!pics);
  try { localStorage.setItem('mb-pictures', pics ? 'on' : 'off'); } catch { /* dann gilt es bis zum Neuladen */ }
  draw();
};
switchPics(pics);
main.addEventListener('error', (e) => { if (e.target.tagName === 'IMG') { const s = document.createElement('span'); s.className = 'what'; s.textContent = 'Cannot be shown'; e.target.replaceWith(s); } }, true);
document.addEventListener('click', (e) => {
  const b = e.target.closest?.('[data-pic]');
  if (b) { e.preventDefault(); b.closest('.pic').innerHTML = img(b.dataset.pic, 'Inscription'); return; }
  const l = e.target.closest?.('a[href]');
  if (!l || e.defaultPrevented || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || l.target) return;
  const u = new URL(l.href);
  if (u.origin !== location.origin || !(u.pathname === BASE || u.pathname.startsWith(`${BASE}/`))) return;
  e.preventDefault();
  go(u.pathname + u.search);
});
window.addEventListener('popstate', () => draw());
$('#search').onsubmit = (e) => { e.preventDefault(); const s = X.clean($('#q').value); if (s) { $('#q').blur(); go(url(`search?${new URLSearchParams({ q: s })}`)); } };
load(`${BASE}/api/status`).then((l) => { nets = l.map((x) => x.id); drawNets(); }).catch(() => {});
back($('#arcade'));
draw();
