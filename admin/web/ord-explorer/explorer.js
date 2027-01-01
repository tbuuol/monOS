// Ordinals-Explorer (liteworlds.quest/ord-explorer, Plan /state/log/ord-explorer-plan-2026-12-24.md, Nutzer 2026-12-24).
// Nur lesen, ohne Anmeldung. Alles kommt vom eigenen Dienst (ordexplorer: /ord-explorer/api/..., Inhalte /ord-explorer/on/...).
// Die Seite hat dieselbe Herkunft wie die Arcade: was von der Kette kommt, geht nur durch esc() in die Seite, nie als HTML.
// Bilder erscheinen erst nach einem Klick oder mit dem Schalter "Show pictures"; HTML laeuft nur in einem Rahmen ohne eigene
// Herkunft und wird, wie Video, Ton und 3D, immer einzeln gestartet. Nur die eigenen Sammelkarten zeichnet die Seite selbst (cards.js).
import * as BM from '/blockmap.js';
import { back } from '/back.js?v=1';
import * as X from '/omni-explorer/common.js?v=2';
import * as TC from './cards.js?v=1';

const BASE = '/ord-explorer';
const NETS = {
  ltc: { path: '', name: 'Litecoin', unit: 'LTC', token: 'LTC-20', map: 'litemap', names: '.ltc names', colour: BM.COLOUR.ltc },
  tltc: { path: '/tltc', name: 'Litecoin testnet', unit: 'tLTC', token: 'LTC-20', map: 'litemap', names: '.ltc names', colour: BM.COLOUR.ltc },
  tbtc: { path: '/tbtc', name: 'Bitcoin testnet4', unit: 'tBTC', token: 'BRC-20', map: 'bitmap', names: 'Sats names', colour: BM.COLOUR.btctest },
};
const $ = (s, el = document) => el.querySelector(s);
const main = $('#main');
const esc = (v) => String(v ?? '').replace(/[&<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`);
let net = 'ltc', turn = 0, tip = 0, pics = false;
try { pics = localStorage.getItem('ord-pictures') === 'on'; } catch { /* gesperrter Speicher: aus */ }

// ------------------------------------------------------------------ Holen, Verweise
/** `gone`: gerade keine Antwort (Neustart, Netz weg): die Seite versucht es von selbst wieder */
const gone = (text = 'No answer right now. This page tries again by itself.') => Object.assign(new Error(text), { gone: true });
async function get(path) {
  let r;
  try { r = await fetch(`${BASE}/api/${net}/${path}`, { headers: { Accept: 'application/json' } }); } catch { throw gone(); }
  const v = await r.json().catch(() => null);
  if (!v) throw gone();
  if (!r.ok) throw r.status >= 500 ? gone(v.error) : new Error(v.error || 'That did not work.');
  if (v.tip) tip = v.tip;
  return v;
}
const e1 = encodeURIComponent;
const url = (path) => `${BASE}${NETS[net].path}/${path}`;
const file = (id) => `${BASE}/on/${net}/content/${id}`;
const a = (path, html, cls = '') => `<a href="${esc(url(path))}"${cls ? ` class="${cls}"` : ''}>${html}</a>`;
const short = (s, n = 8) => { const t = String(s ?? ''); return t.length > 2 * n + 1 ? `${t.slice(0, n)}…${t.slice(-n + 2)}` : t; };
const addr = (s, full) => (s ? `<span class="mono" title="${esc(s)}">${a(`address/${e1(s)}`, esc(full ? s : short(s)))}</span>` : '');
const out = (o) => (o ? `<span class="mono brk">${a(`output/${o}`, esc(o))}</span>` : '');
const blk = (h) => (h == null ? '' : a(`block/${h}`, group(h)));
const txl = (t) => `<span class="mono brk"><a href="${esc(X.txPage(net, t))}" target="_blank" rel="noopener">${esc(t)} ↗</a></span>`;
const insc = (id, number) => a(`inscription/${id}`, number == null ? `<span class="mono">${esc(short(id))}</span>` : num(number));
const ofRune = (n) => a(`rune/${e1(n)}`, esc(n));

// ------------------------------------------------------------------ Zahlen und Zeiten
const group = (n) => { const [i, f] = String(n).split('.'); return i.replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (f === undefined ? '' : `.${f}`); };
const num = (n) => `#${group(n)}`;
const amount = (v) => { const t = String(v ?? ''); return /^-?\d+(\.\d+)?$/.test(t) ? group(t.includes('.') ? t.replace(/\.?0+$/, '') : t) : esc(t); };
/** Ganze Zahl mit d Nachkommastellen, genau (Runen: bis 38 Stellen) */
function units(v, d) {
  const t = String(BigInt(String(v ?? 0))).padStart(Number(d) + 1, '0'), n = t.length - Number(d);
  return amount(Number(d) ? `${t.slice(0, n)}.${t.slice(n)}` : t);
}
const coins = (sat) => (sat == null ? '' : `${units(sat, 8)} ${NETS[net].unit}`);
const size = (n) => (n == null ? '' : n < 1000 ? `${n} bytes` : n < 1e6 ? `${(n / 1000).toFixed(1)} kB` : `${(n / 1e6).toFixed(2)} MB`);
const two = (n) => String(n).padStart(2, '0');
const fullTime = (t) => { if (!t) return ''; const d = new Date(t * 1000); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`; };
function when(t) {
  if (!t) return '';
  const s = Math.max(0, Date.now() / 1000 - t), full = fullTime(t);
  return `<time title="${full}">${s < 90 ? 'just now' : s < 5400 ? `${Math.round(s / 60)} min ago` : s < 129600 ? `${Math.round(s / 3600)} h ago` : full.slice(0, 10)}</time>`;
}
const percent = (part, all) => { const p = Number(all) ? (100 * Number(part)) / Number(all) : 0; return `${p > 0 && p < 0.01 ? '< 0.01' : p > 99.99 && p < 100 ? '> 99.99' : Number(p.toFixed(2))} %`; };

// ------------------------------------------------------------------ Bausteine
const tag = (t, cls = '') => `<span class="tag ${cls}">${esc(t)}</span>`;
const box = (title, body, more = '') => `<section class="box"><h2>${title}${more}</h2>${body}</section>`;
const kv = (rows) => `<dl class="kv">${rows.filter(([, v]) => v !== '' && v != null).map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join('')}</dl>`;
const none = (t) => `<p class="muted">${t}</p>`;
/** Tabelle; am Handy zwei Zeilen je Eintrag. Die Klassen p1, p2, p3, pe, pl, pn der Spalten: siehe Omni-Explorer */
const table = (cols, rows, cls = '') => `<div class="twrap"><table class="${cls}"><thead><tr>${cols.map(([c, k]) => `<th class="${k || ''}">${c}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((v, i) => `<td class="${cols[i][1] || ''}" data-l="${cols[i][2] ?? cols[i][0]}">${v}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
const here = (q) => { const s = new URLSearchParams(Object.entries(q).filter(([, v]) => v)).toString(); return `${location.pathname}${s ? `?${s}` : ''}`; };
/** Blaettern: mit Gesamtzahl (total, size) oder nur "gibt es mehr" (more); die Seite steht in der Adresse */
function pager(v, q = {}) {
  const pages = v.total == null ? 0 : Math.ceil(v.total / v.size), more = pages ? v.page < pages : v.more;
  if (v.page <= 1 && !more) return '';
  const b = (p, t, on) => (on ? `<a class="pg" href="${esc(here({ ...q, page: p > 1 ? p : '' }))}">${t}</a>` : `<span class="pg off">${t}</span>`);
  return `<div class="pager">${b(1, 'First', v.page > 1)}${b(v.page - 1, 'Previous', v.page > 1)}<span>Page ${group(v.page)}${pages ? ` of ${group(pages)}` : ''}</span>${b(v.page + 1, 'Next', more)}${pages ? b(pages, 'Last', more) : ''}</div>`;
}
const chips = (list, on, q, key) => `<div class="chips">${list.map(([k, t]) => `<a class="${k === on ? 'on' : ''}" href="${esc(here({ ...q, [key]: k }))}"${k === on ? ' aria-current="true"' : ''}>${t}</a>`).join('')}</div>`;
const finder = (q, hint, max = 80) => `<form class="find" id="find"><input name="q" type="search" maxlength="${max}" autocapitalize="none" spellcheck="false" placeholder="${hint}" aria-label="${hint}" value="${esc(q || '')}"><button type="submit" class="alt">Find</button></form>`;
const findReady = (f = {}) => { $('#find').onsubmit = (e) => { e.preventDefault(); go(here({ ...f, q: e.target.q.value.trim() })); }; };
const filling = (v) => (v.filling ? `<p class="warn">Older inscriptions are still being read. Until then, the end of this list is missing.</p>` : '');
const search = (path, q) => `${path}?${new URLSearchParams(q)}`;

const KINDS = { image: 'Picture', video: 'Video', audio: 'Audio', '3d': '3D model', html: 'HTML', text: 'Text', other: 'File' };
/** 'application/pdf' -> 'PDF', sonst das, was es ist */
const what = (i) => { const t = (i.type || '').split(';')[0].trim(); return i.kind === 'other' ? (t === 'application/pdf' ? 'PDF' : t.startsWith('font/') ? 'Font' : t ? 'File' : 'No content') : KINDS[i.kind]; };
const img = (id, alt) => `<img loading="lazy" decoding="async" src="${file(id)}" alt="${esc(alt)}">`;
function picture(i) {
  if (i.text != null) return `<pre>${esc(i.text)}</pre>`;
  if (i.kind !== 'image') return `<span class="what">${esc(what(i))}</span>`;
  return pics ? img(i.id, `Inscription ${i.number}`) : `<span class="what">Picture</span><button type="button" class="alt" data-pic="${i.id}" aria-label="Show the picture of inscription ${esc(i.number)}">Show</button>`;
}
const card = (i) => `<a class="card"${i.kind === 'html' ? ` data-tc="${esc(i.id)}" data-num="${esc(i.number)}"` : ''} href="${esc(url(`inscription/${i.id}`))}"><span class="pic">${picture(i)}</span><span class="cap"><b>${i.title ? esc(i.title) : num(i.number)}</b><small title="${esc(i.type)}">${i.title ? num(i.number) : esc((i.type || 'no type').split(';')[0])}</small><small>${when(i.time)}</small></span></a>`;
const cards = (list, empty = 'Nothing here.', few = false) => (list?.length ? `<div class="cards${few ? ' few' : ''}">${list.map(card).join('')}</div>` : none(empty));

/** Die eigenen Sammelkarten einer Liste: Bild und Name statt "HTML". Ohne Antwort bleibt es beim Wort */
async function tradingCards(still) {
  const l = [...main.querySelectorAll('[data-tc]')];
  if (!l.length) return;
  const put = (by) => l.forEach((el) => {
    const x = by.get(el.dataset.tc);
    if (!x || el.dataset.done) return;
    el.dataset.done = 1;
    el.classList.add('tc');
    TC.small($('.pic', el), el.dataset.tc, x);
    $('.cap b', el).textContent = TC.name(x);
    $('.cap small', el).textContent = `${num(el.dataset.num)} · ${TC.rarity(x)}`;
  });
  const now = TC.known(net);
  if (now) put(now);   // ohne Flackern beim Auffrischen
  try { const by = await TC.cards(net, tip, get); if (still()) put(by); } catch { /* dann steht dort weiter HTML */ }
}

// ------------------------------------------------------------------ Metadaten (CBOR, RFC 8949)
/** Bytes -> {t: Art, v: Wert}; wirft bei allem, was nicht aufgeht */
function cbor(b) {
  let p = 0, left = 20000;
  const take = (n) => { if (p + n > b.length) throw new Error('short'); p += n; return b.subarray(p - n, p); };
  const uint = (n) => take(n).reduce((s, x) => s * 256n + BigInt(x), 0n);
  const utf8 = new TextDecoder();
  function one(deep) {
    if (deep > 40 || --left < 0) throw new Error('deep');
    const head = take(1)[0], major = head >> 5, info = head & 31;
    const len = info < 24 ? BigInt(info) : info < 28 ? uint(1 << (info - 24)) : info === 31 ? null : (() => { throw new Error('info'); })();
    const many = (f) => { const r = []; if (len === null) { while (b[p] !== 0xff) r.push(f()); p++; } else { if (len > BigInt(b.length)) throw new Error('long'); for (let i = 0n; i < len; i++) r.push(f()); } return r; };
    const bytes = () => { if (len !== null) return take(Number(len)); const r = []; while (b[p] !== 0xff) r.push(...one(deep + 1).raw); p++; return Uint8Array.from(r); };
    if (len === null && (major < 2 || major === 6)) throw new Error('info');
    if (major === 0) return { t: 'text', v: String(len) };
    if (major === 1) return { t: 'text', v: String(-1n - len) };
    if (major === 2) { const raw = bytes(); return { t: 'text', raw, v: [...raw].map((x) => x.toString(16).padStart(2, '0')).join('') }; }
    if (major === 3) { const raw = bytes(); return { t: 'text', raw, v: utf8.decode(raw) }; }
    if (major === 4) return { t: 'list', v: many(() => one(deep + 1)) };
    if (major === 5) return { t: 'map', v: many(() => [one(deep + 1), one(deep + 1)]) };
    if (major === 6) return one(deep + 1);
    if (info >= 25 && info <= 27) {
      const d = new DataView(new ArrayBuffer(8)); d.setBigUint64(0, len);
      if (info === 27) return { t: 'text', v: String(d.getFloat64(0)) };
      if (info === 26) return { t: 'text', v: String(d.getFloat32(4)) };
      const h = Number(len), x = (h >> 10) & 31, m = h & 1023;
      return { t: 'text', v: String((h >> 15 ? -1 : 1) * (x === 0 ? m * 2 ** -24 : x === 31 ? (m ? NaN : Infinity) : (1 + m / 1024) * 2 ** (x - 15))) };
    }
    return { t: 'text', v: { 20: 'false', 21: 'true', 22: 'null', 23: 'undefined' }[info] ?? String(len) };
  }
  return one(0);
}
const tree = (x) => (x.t === 'text' ? esc(x.v) : x.t === 'list' ? `<ul class="tree">${x.v.map((y) => `<li>${tree(y)}</li>`).join('')}</ul>` : `<ul class="tree">${x.v.map(([k, y]) => `<li><span class="muted">${tree(k)}:</span> ${tree(y)}</li>`).join('')}</ul>`);
function metadata(hex) {
  if (!hex) return '';
  try { return tree(cbor(Uint8Array.from(hex.match(/../g) || [], (x) => parseInt(x, 16)))); } catch { return `<span class="mono brk">${esc(hex.length > 2000 ? `${hex.slice(0, 2000)}…` : hex)}</span>`; }
}

// ------------------------------------------------------------------ Runen
const big = (v) => BigInt(String(v ?? 0));
const ENDLESS = 10n ** 15n;
/** Menge, Praegung, Zeitraum einer Rune (ord RuneEntry: supply, start, end) */
function runeNumbers(e) {
  const t = e.terms, per = big(t?.amount), cap = big(t?.cap), mints = big(e.mints);
  const at = (i, pick) => { const l = [t?.height?.[i], t?.offset?.[i] == null ? null : Number(t.offset[i]) + Number(e.block)].filter((x) => x != null).map(Number); return l.length ? pick(...l) : null; };
  return { per, cap, mints, supply: big(e.premine) + mints * per, start: t && at(0, Math.max), end: t && at(1, Math.min) };
}
const runeAmount = (v, e) => `${units(v, e.divisibility)} ${esc(e.symbol || '¤')}`;
const runeTable = (list) => table([['Number', 'num'], ['Rune', 'p1'], ['Supply', 'r p3'], ['Mints', 'r pl'], ['Etched', 'pe']], list.map(([, e]) => { const n = runeNumbers(e); return [num(e.number), `<b>${ofRune(e.spaced_rune)}</b>`, runeAmount(n.supply, e), e.terms ? `${group(e.mints)}${n.cap < ENDLESS ? ` <small class="muted">of ${group(n.cap)}</small>` : ''}` : '<span class="muted nl">not mintable</span>', e.timestamp ? when(e.timestamp) : blk(e.block)]; }), 'runes');
const tokenTable = (list) => table([['Ticker', 'p1'], ['Holders', 'r p3 pl'], ['Minted', 'r pn'], ['Supply', 'r pl'], ['Progress', 'r pe pl', 'minted'], ['Deployed', 'pn']], list.map((t) => [`<b>${a(`token/${e1(t.ticker)}`, esc(t.ticker))}</b>${t.self_mint ? ` ${tag('self mint')}` : ''}`, group(t.holders), amount(t.minted), amount(t.max), percent(t.minted, t.max), blk(t.block)]), 'tokens');

/** Das Bild eines Blocks (.litemap / .bitmap), aus den Betraegen seiner Transaktionen */
async function mapPicture(el, h, still) {
  try {
    const v = await get(`map/${h}`);
    if (!still()) return;
    const c = document.createElement('canvas');
    c.className = 'map';
    BM.draw(c, v.values.map(Number), NETS[net].colour);
    el.replaceChildren(c);
  } catch (err) { if (still()) el.innerHTML = none(esc(err.message)); }
}

// ------------------------------------------------------------------ Eine Inschrift zeigen
/** Was auf der Buehne steht, bevor jemand klickt */
function stage(v) {
  const i = v.inscription, t = i.effective_content_type || '';
  if (v.text != null) return `<pre>${esc(v.text)}</pre>`;
  if (!t && !i.content_length) return none('This inscription has no content.');
  const start = (k, label, note = '') => `<button type="button" data-start="${k}">${label}</button>${note ? `<p class="muted">${note}</p>` : ''}`;
  if (v.kind === 'image') return pics ? img(i.id, `Inscription ${i.number}`) : start('image', 'Show picture');
  if (v.kind === 'video') return start('video', 'Play video');
  if (v.kind === 'audio') return start('audio', 'Play audio');
  if (v.kind === '3d') return start('3d', 'Open 3D model');
  if (v.kind === 'html') return start('html', 'Run this page', 'It runs in a closed frame, without access to this site or the internet.');
  if (t === 'application/pdf') return start('pdf', 'Open PDF');
  return none(`${v.kind === 'text' ? 'This text is too long to show here.' : `${esc(t)} cannot be shown here.`} You can download it.`);
}
async function begin(el, k, v, still) {
  const i = v.inscription, src = file(i.id);
  if (k === 'image') { el.innerHTML = img(i.id, `Inscription ${i.number}`); return; }
  if (k === 'video' || k === 'audio') { const m = document.createElement(k); m.controls = true; m.autoplay = true; m.playsInline = true; if (k === 'video') m.loop = true; m.src = src; m.onerror = () => { el.innerHTML = none('This browser cannot play it. You can download it.'); }; el.replaceChildren(m); return; }
  // PDF: ohne Sandbox, sonst zeigt es der Browser nicht; die Regel fuer genau diesen Typ steht im Caddyfile (ordcontent)
  if (k === 'html' || k === 'pdf') { const f = document.createElement('iframe'); if (k === 'html') f.setAttribute('sandbox', 'allow-scripts allow-pointer-lock'); f.referrerPolicy = 'no-referrer'; f.title = `Inscription ${i.number}`; f.src = src; el.replaceChildren(f); return; }
  if (k === '3d') {
    el.innerHTML = none('Loading …');
    const d = document.createElement('div'); d.className = 'view3d';
    try { const m = await import('./view3d.js?v=1'); if (!still()) return; el.replaceChildren(d); await m.show(d, src, () => still() && d.isConnected); } catch { if (still()) el.innerHTML = none('This model cannot be shown here. You can download it.'); }
  }
}

// ------------------------------------------------------------------ Seiten
const listPage = (title, load) => async (id, q) => { const v = await get(load(id, q)); return { v, html: (head, more = '') => box(`${title}${v.total != null ? ` <small>${group(v.total)}</small>` : ''}`, `${head}${cards(v.items)}${pager(v)}`, more) }; };
const paged = (path, q) => `${path}${q.page ? `?page=${e1(q.page)}` : ''}`;
const tabs = (list, on) => `<span class="tabs">${list.map(([p, t]) => a(p, t, p === on ? 'on' : '')).join('')}</span>`;

const pages = {
  async home() {
    const v = await get('home'), c = v.counts, k = c.kinds || {}, N = NETS[net];
    const stat = (t, n, path) => `<a class="stat" href="${esc(url(path))}"><small>${t}</small><b>${n == null ? '–' : group(n)}</b></a>`;
    return { title: '', live: true, html: `<div class="stats">${stat('Inscriptions', c.inscriptions, 'inscriptions?kind=all')}${stat('Pictures', k.image || 0, 'inscriptions?kind=image')}${stat('HTML pages', k.html || 0, 'inscriptions?kind=html')}${stat('3D models', k['3d'] || 0, 'inscriptions?kind=3d')}${stat('Runes', c.runes, 'runes')}${stat('Block', v.tip, `block/${v.tip}`)}</div>
      ${filling(v)}${box('Latest inscriptions', cards(v.latest, 'Nothing to look at yet.'), a('inscriptions', 'All', 'more'))}
      ${v.collections.length ? box('Active collections', cards(v.collections), a('collections', 'All', 'more')) : ''}
      ${v.runes.length ? box('New runes', runeTable(v.runes), a('runes', 'All', 'more')) : ''}
      ${v.tokens?.length ? box(`${N.token} tokens with the most holders`, tokenTable(v.tokens), a('tokens', 'All', 'more')) : ''}` };
  },

  async inscriptions(_, q) {
    const v = await get(search('inscriptions', q));
    return { title: 'Inscriptions', html: box(`Inscriptions <small>${v.total == null ? '' : group(v.total)}</small>`, `${chips([['', 'To look at'], ['image', 'Pictures'], ['video', 'Video'], ['audio', 'Audio'], ['3d', '3D'], ['html', 'HTML'], ['other', 'Other'], ['all', 'Everything']], q.kind || '', {}, 'kind')}${q.kind === 'all' ? '' : filling(v)}${cards(v.items, 'None on this chain.')}${pager(v, { kind: q.kind })}`) };
  },

  async inscription(id) {
    const v = await get(`inscription/${e1(id)}`), i = v.inscription, d = v.details, p = i.properties?.attributes || {}, N = NETS[net], tc = v.kind === 'html' ? (await TC.cards(net, tip, get).catch(() => TC.known(net)))?.get(i.id) : null;
    const step = (x, t) => (x ? a(`inscription/${x}`, t, 'pg') : `<span class="pg off">${t}</span>`), [txid] = i.id.split('i'), at = i.satpoint?.lastIndexOf(':') ?? -1, output = at > 0 ? i.satpoint.slice(0, at) : '';
    const events = (v.token_events || []).map((e) => `${esc({ 'deploy-inscribe': 'Deploy', 'mint-inscribe': 'Mint', 'transfer-inscribe': 'Transfer', 'transfer-transfer': 'Transfer sent' }[e.type] || e.type)} ${e.amount ? `${amount(e.amount)} ` : ''}${e.tick ? a(`token/${e1(e.tick)}`, esc(e.tick)) : ''}`).join('<br>');
    const group4 = (t, list, n, path) => (list.length ? box(`${t}${n == null ? '' : ` <small>${group(n)}</small>`}`, cards(list, '', true), path && (n ?? 9) > list.length ? a(path, 'All', 'more') : '') : '');
    return { title: tc ? TC.name(tc) : `Inscription ${num(i.number)}`, html: `${box(`${tc ? `${esc(TC.name(tc))} <small>${num(i.number)}</small>` : p.title ? `${esc(p.title)} <small>${num(i.number)}</small>` : `Inscription ${num(i.number)}`}`, `<div class="insc"><div><div class="stage" id="stage">${tc ? '' : stage(v)}</div>
        <div class="under"><span class="step">${step(i.previous, 'Previous')}${step(i.next, 'Next')}</span>${v.active || tc ? '<button type="button" class="alt" data-start="html">Run with scripts</button>' : ''}${i.content_length || d.delegate ? `<a href="${file(i.id)}?download" download>Download</a>` : ''}</div>
        ${v.map != null ? `<h3>${group(v.map)}.${N.map}</h3><div class="mappic" id="map">${none('Drawing the block …')}</div>` : ''}</div>
        <div>${kv([...(tc ? [['Card', `<b>${group(tc.number)}</b> of ${group(tc.E.CONFIG.maxSupply)} · pack ${group(TC.pack(tc))}`], ['Rarity', esc(TC.rarity(tc))], ...TC.traits(tc).filter(([k]) => k !== 'Rarity').map(([k, x]) => [esc(k), esc(x)])] : []), ['Kind', `${tag(what({ kind: v.kind, type: i.effective_content_type }), 'acc')}${i.number < 0 ? tag('cursed', 'bad') : ''}${(i.charms || []).filter((c) => c !== 'cursed').map((c) => tag(c)).join('')}`],
          ['Name', v.name ? `<b>${esc(v.name)}</b>` : ''], [N.map === 'litemap' ? 'Litemap' : 'Bitmap', v.map != null ? a(`map/${v.map}`, `Block ${group(v.map)}`) : ''], [N.token, events],
          ...Object.entries(p.traits || {}).map(([k, x]) => [esc(k), esc(x === null ? '–' : x)]),
          ['Owner', addr(i.address, true)], ['Value', coins(i.value)], ['Rune', i.rune ? ofRune(i.rune) : ''], ['Metaprotocol', esc(i.metaprotocol)],
          ['Metadata', metadata(d.metadata)], ['Burn metadata', metadata(d.burn_metadata)],
          ['Delegate', d.delegate ? `<span class="mono brk">${a(`inscription/${d.delegate}`, esc(d.delegate))}</span>` : ''],
          ['Content type', esc(i.content_type || i.effective_content_type)], ['Encoding', esc(d.content_encoding)], ['Size', size(i.content_length)],
          ['Inscribed', `${fullTime(i.timestamp)} · block ${blk(i.height)}`], ['Network fee', coins(i.fee)],
          ['ID', `<span class="mono brk">${esc(i.id)}</span>`], ['Reveal transaction', txl(txid)], ['Output', /^0{64}/.test(output) ? 'Not on any output' : out(output)], ['Offset', at > 0 ? group(i.satpoint.slice(at + 1)) : '']])}</div></div>`, X.wallet(net, 'ord-insc', i.id))}
      ${group4('Parents', v.parents, null, `parents/${i.id}`)}${group4('Children', v.children, i.child_count, `children/${i.id}`)}${group4('Gallery', v.gallery, v.gallery_total, `gallery/${i.id}`)}`,
    ready(still) {
      main.onclick = (e) => { const b = e.target.closest('[data-start]'); if (b) begin($('#stage'), b.dataset.start, v, still); };
      if (tc) TC.big($('#stage'), tc);
      if (v.map != null) mapPicture($('#map'), v.map, still);
    } };
  },

  children: async (id, q) => { const p = await listPage('Children', () => paged(`children/${e1(id)}`, q))(id, q); return { title: 'Children', html: p.html(ofParent(p.v)) }; },
  parents: async (id, q) => { const p = await listPage('Parents', () => paged(`parents/${e1(id)}`, q))(id, q); return { title: 'Parents', html: p.html(ofParent(p.v)) }; },
  gallery: async (id, q) => { const p = await listPage('Gallery', () => paged(`gallery/${e1(id)}`, q))(id, q); return { title: 'Gallery', html: p.html(ofParent(p.v)) }; },
  collections: async (id, q) => { const p = await listPage(tabs([['collections', 'Collections'], ['galleries', 'Galleries']], 'collections'), () => paged('collections', q))(id, q); return { title: 'Collections', html: p.html(none('Inscriptions with children, the most recently used first.')) }; },
  galleries: async (id, q) => { const p = await listPage(tabs([['collections', 'Collections'], ['galleries', 'Galleries']], 'galleries'), () => paged('galleries', q))(id, q); return { title: 'Galleries', html: p.html(none('Inscriptions that show a list of other inscriptions.')) }; },

  async runes(_, q) {
    const v = await get(paged('runes', q));
    return { title: 'Runes', html: box(`Runes <small>${group(v.total)}</small>`, (v.runes.length ? runeTable(v.runes) : none('No runes on this chain.')) + pager(v)) };
  },

  async rune(r) {
    const v = await get(`rune/${e1(r)}`), e = v.rune.entry, n = runeNumbers(e), t = e.terms;
    return { title: e.spaced_rune, html: box(`${esc(e.spaced_rune)} <small>rune ${num(e.number)}</small>`, `<div class="split"><div>${kv([
      ['Mint', t ? tag(v.rune.mintable ? 'open' : 'closed', v.rune.mintable ? 'ok' : '') : 'Never mintable'], ['Supply', `<b>${runeAmount(n.supply, e)}</b>`],
      ['Per mint', t ? runeAmount(n.per, e) : ''], ['Mints', !t ? '' : n.cap < ENDLESS ? `${group(e.mints)} of ${group(n.cap)}<div class="bar"><i data-w="${n.cap ? Number((n.mints * 10000n) / n.cap) / 100 : 0}"></i></div>` : `${group(e.mints)} <small>no limit</small>`], ['Mints left', t && n.cap < ENDLESS ? group(n.cap > n.mints ? n.cap - n.mints : 0n) : ''],
      ['Mint from', n.start != null ? `Block ${group(n.start)}` : ''], ['Mint until', n.end != null ? `Block ${group(n.end)}` : ''],
      ['Premine', `${runeAmount(e.premine, e)}${n.supply ? ` <small>(${percent(e.premine, n.supply)})</small>` : ''}`], ['Burned', runeAmount(e.burned, e)]])}</div><div>${kv([
      ['ID', esc(v.rune.id)], ['Symbol', esc(e.symbol || '¤')], ['Decimals', esc(e.divisibility)], ['Turbo', e.turbo ? 'Yes' : 'No'], ['Etched', `${fullTime(e.timestamp)}${e.timestamp ? ' · ' : ''}block ${blk(e.block)}`], ['Etching', /^0+$/.test(e.etching) ? 'Built into the protocol' : txl(e.etching)]])}
      ${v.parent ? `<h3>Picture</h3>${cards([v.parent], '', true)}` : ''}</div></div>`, X.wallet(net, 'ord-rune', e.spaced_rune)) };
  },

  async tokens(_, q) {
    const v = await get(search('tokens', q)), f = { q: q.q, sort: q.sort };
    return { title: NETS[net].token, html: box(`${NETS[net].token} tokens`, `${finder(q.q, 'Start of the ticker', 20)}${chips([['', 'Most holders'], ['new', 'Newest'], ['progress', 'Mint progress']], q.sort || '', f, 'sort')}${v.tokens.length ? tokenTable(v.tokens) : none('No token matches.')}${pager(v, f)}`), ready: () => findReady({ sort: q.sort }) };
  },

  async token(tick, q) {
    const v = await get(paged(`token/${e1(tick)}`, q)), t = v.token, first = (v.page - 1) * v.size;
    return { title: t.ticker, html: `${box(`${esc(t.ticker)} <small>${NETS[net].token}</small>`, kv([['Minted', `<b>${amount(t.minted)}</b> of ${amount(t.max)} <small>(${percent(t.minted, t.max)})</small><div class="bar"><i data-w="${Number(t.max) ? (100 * Number(t.minted)) / Number(t.max) : 0}"></i></div>`], ['Limit per mint', amount(t.limit)], ['Burned', Number(t.burned) ? amount(t.burned) : ''], ['Mint', t.self_mint ? 'Only the deployer' : ''], ['Holders', group(t.holders)], ['Deployed', `Block ${blk(t.block)}`], ['Inscription', t.deploy ? `<span class="mono brk">${a(`inscription/${t.deploy}`, esc(t.deploy))}</span>` : '']]), X.wallet(net, 'ord-tok', t.ticker))}
      ${box(`Holders <small>${group(v.total)}</small>`, (v.holders.length ? table([['Rank', 'num pl'], ['Address', 'p1'], ['Balance', 'r pl'], ['Share', 'r pe']], v.holders.map((h, i) => [group(first + i + 1), h.address ? addr(h.address, true) : `<span class="mono brk">${esc(h.script)}</span>`, amount(h.balance), percent(h.balance, t.minted)]), 'holders') : none('Nobody holds this token.')) + pager(v))}` };
  },

  async names(_, q) {
    const v = await get(search('names', q));
    return { title: 'Names', html: box(NETS[net].names, `${finder(q.q, 'Start of the name')}${v.found.length ? table([['Name', 'p1'], ['Inscription'], ['Registered', 'pe pl', 'block']], v.found.map((n) => [`<b class="brk">${a(`inscription/${n.id}`, esc(n.name))}</b>`, insc(n.id, n.number), blk(n.block)])) : none('No name starts like that.')}${more(v, q)}`), ready: () => findReady() };
  },

  async maps(_, q) {
    const v = await get(search('maps', q)), m = NETS[net].map;
    return { title: m === 'litemap' ? 'Litemaps' : 'Bitmaps', html: box(m === 'litemap' ? 'Litemaps' : 'Bitmaps', `${none(`Whoever inscribes “840000.${m}” first owns that block. Look one up by its number.`)}${finder(q.q, 'Block number', 10)}${v.found.length ? table([['Map', 'p1'], ['Inscription'], ['Inscribed', 'pe pl', 'block']], v.found.map((n) => [`<b>${a(`map/${n.map}`, `${esc(n.map)}.${m}`)}</b>`, insc(n.id, n.number), blk(n.block)])) : q.q ? none(`Nobody owns such a ${m} yet.${/^\d+$/.test(q.q) ? ` ${a(`map/${q.q}`, 'Show the block')}` : ''}`) : ''}${more(v, q)}`), ready() { $('#find').onsubmit = (e) => { e.preventDefault(); go(here({ q: X.clean(e.target.q.value) })); }; } };
  },

  async map(h) {
    const v = await get(`map/${e1(h)}`), m = NETS[net].map, c = v.claim;
    return { title: `${v.block}.${m}`, html: box(`${esc(v.block)}.${m}`, `<div class="split"><div class="mappic"><canvas class="map" id="c" aria-label="Picture of block ${esc(v.block)}"></canvas></div><div>${kv([['Block', blk(v.block)], ['Transactions', group(v.values.length)], ['State', c ? tag('claimed', 'acc') : tag('free', 'ok')], ['Inscription', c ? insc(c.id, c.number) : ''], ['Owner', c ? addr(c.address, true) : '']])}<p class="muted">Every square is a transaction. The more it pays out, the larger the square.</p></div></div>`), ready() { BM.draw($('#c'), v.values.map(Number), NETS[net].colour); } };
  },

  async address(s, q) {
    const v = await get(search(`address/${e1(s)}`, q)), names = [].concat(v.names?.names || v.names?.results || v.names || []).filter((n) => n?.name);
    const f = { after: q.after }, all = v.next || v.after ? '' : ` <small>${group(v.total)}</small>`;
    return { title: `Address ${short(s)}`, html: `${box('Address', `<p class="mono big brk">${esc(v.address)}</p>${X.sameAddress('ord', net, v.address)}`)}
      ${v.runes?.length ? box('Runes', table([['Rune', 'p1'], ['Balance', 'r p3']], v.runes.map((r) => [`<b>${ofRune(r.name)}</b>`, runeAmount(r.amount, r)])) + (v.runes_more ? none('Only the first 1,000 outputs with runes are counted here.') : '')) : ''}
      ${v.tokens?.length ? box(NETS[net].token, table([['Ticker', 'p1'], ['Balance', 'r p3'], ['Available', 'r pl']], v.tokens.map((t) => [`<b>${a(`token/${e1(t.ticker)}`, esc(t.ticker))}</b>`, amount(t.balance), amount(t.available)]))) : ''}
      ${names.length ? box('Names', `<div class="toks">${names.map((n) => a(`inscription/${n.inscription_id}`, esc(n.name))).join('')}</div>`) : ''}
      ${box(`Inscriptions${all}`, `${v.next || v.after ? none('This address holds very many inscriptions. They are shown in parts of 1,000 outputs.') : ''}${cards(v.items, 'No inscriptions on this address.')}${pager(v, f)}${v.next ? `<div class="pager"><a class="pg" href="${esc(here({ after: v.next }))}">Next 1,000 outputs</a></div>` : ''}`)}` };
  },

  async block(h, q) {
    const v = await get(paged(`block/${e1(h)}`, q));
    const step = (n, t) => (n >= 0 && n <= v.best ? a(`block/${n}`, t, 'pg') : `<span class="pg off">${t}</span>`);
    return { title: `Block ${group(v.height)}`, html: `${box(`Block ${group(v.height)} <small>${fullTime(v.time)}</small>`, `<div class="pager">${step(v.height - 1, 'Previous')}${step(v.height + 1, 'Next')}</div>${kv([['Transactions', group(v.txs)], ['Inscriptions', group(v.total)], ['Runes', group(v.runes.length)], ['Block ID', `<span class="mono brk">${esc(v.hash)}</span>`], [NETS[net].map === 'litemap' ? 'Litemap' : 'Bitmap', a(`map/${v.height}`, `${v.height}.${NETS[net].map}`)]])}`)}
      ${v.runes.length ? box('Runes etched', `<div class="toks">${v.runes.map(ofRune).join('')}</div>`) : ''}${box(`Inscriptions <small>${group(v.total)}</small>`, cards(v.items, 'No inscriptions in this block.') + pager(v))}` };
  },

  async output(o) {
    const v = await get(`output/${e1(o)}`), x = v.output, runes = Object.entries(x.runes || {});
    return { title: `Output ${short(o)}`, html: `${box('Output', kv([['Output', `<span class="mono brk">${esc(x.outpoint)}</span>`], ['State', x.spent ? tag('spent', 'bad') : tag('unspent', 'ok')], ['Value', coins(x.value)], ['Address', addr(x.address, true)], ['Confirmations', group(x.confirmations)], ['Runes', runes.map(([n, p]) => `${ofRune(n)} ${runeAmount(p.amount, p)}`).join('<br>')], ['Script', `<span class="mono brk">${esc(x.script_pubkey)}</span>`], ['Transaction', txl(x.transaction)]]))}
      ${box(`Inscriptions <small>${group(v.total)}</small>`, cards(v.items, 'No inscriptions on this output.') + (v.total > v.items.length ? none(`Showing the first ${v.items.length}.`) : ''))}` };
  },

  async status() {
    const v = await get('status');
    return { title: 'Status', html: v.chains.map((c) => box(esc(c.name), kv([['Block', c.tip ? group(c.tip) : ''], ['Inscriptions', c.ord ? group(c.ord.inscriptions) : ''], ['Cursed', c.ord ? group(c.ord.cursed_inscriptions) : ''], ['Runes', c.ord ? group(c.ord.runes) : ''], ['To look at', `${group(c.visible)}${c.missing_before ? ' <small>still reading older ones</small>' : ''}`], ['Shortest free rune name', c.ord ? `${esc(c.ord.minimum_rune_for_next_block)}` : ''], ['Sat index', c.ord ? (c.ord.sat_index ? 'On' : 'Off') : ''], ['Problem', esc(c.problem)]]))).join('') };
  },

  async search(_, q) {
    const s = (q.q || '').trim(), v = await get(search('search', { q: s }));
    const path = (h) => ({ inscription: () => `inscription/${h.item.id}`, name: () => `inscription/${h.id}`, block: () => `block/${h.block}`, output: () => `output/${h.output}`, address: () => `address/${h.address}`, rune: () => `rune/${e1(h.rune)}`, token: () => `token/${e1(h.token.ticker)}`, map: () => `map/${h.map}` }[h.kind]());
    if (v.hits.length === 1) { go(url(path(v.hits[0])), true, s); return null; }
    const line = { inscription: (h) => `Inscription ${num(h.item.number)} <span class="muted">${esc(what(h.item))}</span>`, name: (h) => esc(h.name), block: (h) => `Block ${group(h.block)}`, output: (h) => `Output ${esc(h.output)}`, address: (h) => esc(h.address), rune: (h) => `Rune ${esc(h.rune)}`, token: (h) => `${NETS[net].token} ${esc(h.token.ticker)} <span class="muted">${group(h.token.holders)} holders</span>`, map: (h) => `${h.map}.${NETS[net].map}` };
    return { title: 'Search', html: box(`Search <small>${esc(s)}</small>`, v.hits.length ? `<ul class="hits">${v.hits.map((h) => `<li>${a(path(h), line[h.kind](h))}</li>`).join('')}</ul>` : await X.nothing('ord', net, s, `Nothing found on ${NETS[net].name}. You can search for an inscription ID or number, an address, a rune, a token, a name, a block, a transaction or an output.`)) };
  },
};
const ofParent = (v) => (v.of ? `<p>of ${a(`inscription/${v.of.id}`, v.of.title ? esc(v.of.title) : `inscription ${num(v.of.number)}`)}</p>` : '');
const more = (v, q) => (v.next || q.after ? `<div class="pager">${q.after ? `<a class="pg" href="${esc(here({ q: q.q }))}">First</a>` : ''}${v.next ? `<a class="pg" href="${esc(here({ q: q.q, after: v.next }))}">Next</a>` : ''}</div>` : '');

// ------------------------------------------------------------------ Wechseln
function where() {
  const seg = location.pathname.slice(BASE.length).split('/').filter(Boolean).map((s) => { try { return decodeURIComponent(s); } catch { return s; } });
  const n = Object.keys(NETS).find((k) => NETS[k].path === `/${seg[0]}`);
  if (n) seg.shift();
  return { net: n || 'ltc', page: seg[0] || 'home', arg: seg[1] || '', q: Object.fromEntries(new URLSearchParams(location.search)) };
}
/** Von jeder Einzelseite gibt es auf der anderen Kette nur ihre Liste (common.js sameOn) */
const LIST_OF = { inscription: 'inscriptions', children: 'inscriptions', parents: 'inscriptions', gallery: 'galleries', rune: 'runes', token: 'tokens', map: 'maps', block: 'inscriptions', output: 'inscriptions' };
/** `seek`: die Suche, die geradewegs hierher gefuehrt hat; sie steht weiter im Feld und kommt beim Wechsel der Kette mit */
function go(to, replace, seek) {
  history[replace ? 'replaceState' : 'pushState'](seek ? { seek } : null, '', to);
  draw();
}
const NAV = [['home', '', () => 'Overview'], ['inscriptions', 'inscriptions', () => 'Inscriptions', ['inscription', 'children', 'parents', 'gallery']], ['collections', 'collections', () => 'Collections', ['galleries']], ['runes', 'runes', () => 'Runes', ['rune']], ['tokens', 'tokens', () => NETS[net].token, ['token']], ['names', 'names', () => 'Names'], ['maps', 'maps', () => (NETS[net].map === 'litemap' ? 'Litemaps' : 'Bitmaps'), ['map']]];
async function draw(quiet) {
  const at = where(), my = ++turn, still = () => my === turn, seek = history.state?.seek || '';
  net = at.net;
  if (!quiet) {
    $('#chainname').textContent = NETS[net].name;
    $('.brand').href = url('');
    X.foot('ord', net);
    $('#nets').innerHTML = Object.entries(NETS).map(([k, n]) => `<a class="${k === net ? 'on' : ''}" href="${BASE}${n.path}/${k === net ? '' : esc(X.sameOn(k, at, LIST_OF, seek))}"${k === net ? ' aria-current="true"' : ''}>${n.unit}</a>`).join('');
    $('#nav').innerHTML = NAV.map(([k, p, t, sub]) => a(p, t(), k === at.page || sub?.includes(at.page) ? 'on' : '')).join('');
    $('#q').value = at.page === 'search' ? at.q.q || '' : seek;
    main.classList.add('busy');
  }
  let v;
  try {
    const page = Object.hasOwn(pages, at.page) ? pages[at.page] : null;
    if (!page) throw new Error('There is no such page.');
    v = await page(at.arg, at.q);
    if (!still() || !v) return;
  } catch (err) {
    if (!still()) return;
    if (quiet || err.gone) again(still, 5000);   // auch nach einem Fehler geht es von selbst weiter (F9)
    if (quiet) { $('#tip').textContent = 'Not up to date: no answer right now, trying again …'; return; }
    main.classList.remove('busy');
    document.title = 'Ordinals Explorer';
    main.innerHTML = box('Nothing to show', `<p>${esc(err.message)}</p>`);
    window.scrollTo(0, 0);
    return;
  }
  document.title = v.title ? `${v.title} · Ordinals Explorer` : 'Ordinals Explorer';
  $('#tip').innerHTML = tip ? `<a href="${esc(url('status'))}" title="Status of this index">${esc(NETS[net].name)} block ${group(tip)}</a>` : '';
  main.onclick = null;
  // einzeln gezeigte Bilder bleiben beim stillen Auffrischen stehen
  const shown = quiet ? [...main.querySelectorAll('[data-shown]')].map((x) => x.dataset.shown) : [];
  main.innerHTML = v.html;
  main.querySelectorAll('[data-w]').forEach((b) => { b.style.width = `${Math.min(100, Number(b.dataset.w))}%`; });
  shown.forEach((id) => reveal(main.querySelector(`[data-pic="${id}"]`)));
  main.classList.remove('busy');
  if (!quiet) window.scrollTo(0, 0);
  v.ready?.(still);
  tradingCards(still);
  if (v.live) again(still);
}
/** Was sich von selbst aendert, jede Minute neu, nur wenn jemand hinschaut */
function again(still, wait = 60000) {
  clearTimeout(draw.timer);
  draw.timer = setTimeout(function next() { if (!still()) return; if (document.hidden) draw.timer = setTimeout(next, 5000); else draw(true); }, wait);
}

// ------------------------------------------------------------------ Bilder an und aus
function reveal(b) {
  if (!b) return;
  const el = b.closest('.pic');
  el.innerHTML = img(b.dataset.pic, 'Inscription');
  el.dataset.shown = b.dataset.pic;
}
function switchPics(on) {
  pics = on;
  const b = $('#pics');
  b.setAttribute('aria-pressed', String(on));
  b.textContent = on ? 'Pictures on' : 'Show pictures';
}
$('#pics').onclick = () => {
  switchPics(!pics);
  try { localStorage.setItem('ord-pictures', pics ? 'on' : 'off'); } catch { /* dann gilt es bis zum Neuladen */ }
  draw();
};
switchPics(pics);
main.addEventListener('error', (e) => { if (e.target.tagName === 'IMG') { const s = document.createElement('span'); s.className = 'what'; s.textContent = 'Cannot be shown'; e.target.replaceWith(s); } }, true);
document.addEventListener('click', (e) => {
  const b = e.target.closest?.('[data-pic]');
  if (b) { e.preventDefault(); reveal(b); return; }
  const l = e.target.closest?.('a[href]');
  if (!l || e.defaultPrevented || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || l.target || l.hasAttribute('download')) return;
  const u = new URL(l.href);
  if (u.origin !== location.origin || !(u.pathname === BASE || u.pathname.startsWith(`${BASE}/`))) return;
  e.preventDefault();
  go(u.pathname + u.search);
});
window.addEventListener('popstate', () => draw());
$('#search').onsubmit = (e) => { e.preventDefault(); const s = X.clean($('#q').value, true); if (s) { $('#q').blur(); go(url(search('search', { q: s }))); } };
back($('#arcade'));
draw();
