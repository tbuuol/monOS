// Ordinals (Plan /state/log/ord-tool-plan-2026-12-11.md, Nutzer 2026-12-11 "Ja, so bauen"): dritter Reiter
// "Ordinals" in der Muenzliste von tLTC und tBTC, seit 2026-12-20 auch Litecoin main (Nutzer, fuer alle).
//   Adresse: nur die Native-SegWit-Adresse des Kontos (Ord ist auf SegWit beschraenkt; Taproot nur im Hintergrund fuer
//     Commit/Reveal, nie waehlbar). Der Reiter nimmt sie von selbst, egal was unter "Coins" gewaehlt ist (Website-Plan, Paket 5).
//   Mitte: Inscriptions (mit Vorschau) | Tokens (LTC-20 / BRC-20) | Runes | Names.
//   Rechts: "Ord actions".
// Vorschau: Text als Text, Bilder nur als <img> aus einer data:-URL (dort laufen keine Skripte), alles andere als Download.
// Seit 2026-12-26 (Website-Plan, Paket 2): beide Seiten zeigen dieselben Daten; der letzte Stand bleibt stehen, bis der neue da
// ist, und jedes Formular bleibt, wie es verlassen wurde. Die Gebuehr ist mit dem Vorschlag fuer den naechsten Block belegt.

import * as W from './wallet.js?v=17';
import * as T from './ordtx.js?v=3';
import * as C from './crypto.js?v=17';
import * as M from './blockmap.js?v=1';
import * as KIT from './kit.js?v=3';

let X = null;   // Helfer aus app.js (api, esc, msg, toast, note, confirmCard, unlock, txLink, cw, panel, acct, pot, all, own, openAccount, chain, chainParams, setBusy)
export function setup(helpers) {
  X = helpers;
  if (X.note && !revealTimer) {
    X.note.register('reveal', REVEAL);
    revealTimer = setInterval(revealTick, 60_000);
  }
}

// Was wo offen ist, je Kette und Adresse: wer zurueckkommt, sieht es wieder (LW3, C13, C16)
const views = new Map();   // "Kette Adresse" -> Ansicht
const forms = new Map();   // Ansicht + Aktion -> der Kasten rechts, so wie er verlassen wurde
const newView = (key = '', addr = '') => ({
  key, addr, chain: key.split(' ')[0],
  who: X?.pot() || null,   // der Account, dem die Adresse gehoert: er signiert, auch wenn inzwischen ein anderer gezeigt wird
  sub: 'insc',        // insc | tok | runes | names
  detail: null,       // gewaehlte Inschrift (id)
  data: null,         // /api/ord/view: der letzte Stand
  at: 0,              // wann er kam
  loading: null,
  act: 'insc',        // die Aktion rechts
  sendId: '',         // welche Inschrift "Send" meint
  back: false,        // "Recover" soll gleich nachsehen
  pending: null,      // Commit ist draussen, der Reveal noch nicht: signiert liegt er nur in diesem Tab
  going: new Map(),   // Inschrift -> ihr Platz, als sie losgeschickt wurde
  want: null,         // aus der Muenzliste heraus (B19): was auf diesem Coin liegt, soll gleich aufgehen
});
let st = newView();
let paneEl = null, actEl = null;
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { views.clear(); forms.clear(); previews.clear(); says.clear(); st = newView(); }

const e = (v) => X.esc(v);
const api = (op, body) => X.api(`/api/ord/${op}`, { chain: X.chain(), ...body });
const SUBS = [['insc', 'Inscriptions'], ['tok', 'Tokens'], ['runes', 'Runes'], ['names', 'Names']];
// Unser Ordinals-Explorer (2026-12-24) zeigt nur diese Ketten; auf den anderen (tPEP, tARC) bleibt es beim Text
const XPL = { ltc: '', ltctest: '/tltc', btctest: '/tbtc' };
const xa = (path, html, chain = X.chain()) => (chain in XPL ? `<a href="${e(`/ord-explorer${XPL[chain]}/${path}`)}" target="_blank" rel="noopener">${html}</a>` : html);
const paramsOf = (chain) => (X.chainParams()?.chains || []).find((c) => c.chain === chain) || null;
const unitOf = (v) => v.data?.unit || paramsOf(v.chain)?.unit || '';
const coin = (n, unit) => `${(n / 1e8).toFixed(8)} ${unit}`;

function segwitAddr() { return (X.cw()?.addresses || []).find((a) => a.type === 'native') || null; }
/** Kette und Adresse des Kontos uebernehmen -> die Adresse oder null */
function use() {
  const a = segwitAddr(), key = `${X.chain()} ${a?.address || ''}`;
  if (st.key !== key) { st = views.get(key) || newView(key, a?.address || ''); views.set(key, st); }
  return a;
}
const noAddr = (el) => { el.innerHTML = '<p class="muted">Loading …</p>'; };
/** Aus der Muenzliste heraus: die Inschrift auf `coin` ({txid, vout, held}) geht auf, sobald der Reiter gezeichnet wird; liegen dort nur
 *  Runes, ihre Liste; ohne `coin` die Liste der Inschriften */
export function find(coin = null) { use(); st.sub = 'insc'; st.detail = null; st.want = coin; }
function wanted(v) {
  if (!v.want || !v.data) return false;
  const c = v.want, i = (v.data.inscriptions || []).find((x) => String(x.satpoint || '').startsWith(`${c.txid}:${c.vout}:`));
  v.want = null; v.detail = i?.id || null; v.sub = !i && /runes/.test(c.held || '') ? 'runes' : 'insc';
  return true;
}

/** Schluessel dieses Accounts nur hier im Browser: SegWit (zahlt, empfaengt) und Taproot BIP86 (nur im Hintergrund) */
function keys(v) {
  const c = paramsOf(v.chain);
  if (!v.who || X.acct()?.words !== v.who.words) throw new Error('Another wallet is open in this tab now – nothing sent.');
  const seg = W.keyFor(v.who, c, 'native'), tap = W.keyFor(v.who, c, 'taproot');
  const k = { c, seg, segAddr: W.addressOf(c, 'native', seg), segScript: `0014${T.hex(seg.h160)}`, tap };
  if (k.segAddr !== v.addr) throw new Error('This address does not match your words – nothing sent.');
  return k;
}
/** The background Taproot address (BIP86): computed here from the words, kept nowhere */
function tapAddr(v) { try { const k = keys(v); return W.addressOf(k.c, 'taproot', k.tap); } catch { return ''; } }

/** Die Box merkt sich angefangene Commits je Anmeldung, also fuer alle Accounts zusammen. Jeder liegt auf dem Taproot-Schluessel dessen,
 *  der ihn begann, und nur der kann ihn fertigstellen oder zurueckholen -> dessen Nummer (0 = Account 1), null = keiner von den bekannten */
function ownerOf(v, c) {
  const p = paramsOf(v.chain), a = X.all().find((x) => `5120${T.hex(T.tweak(T.xonly(W.keyFor(x, p, 'taproot').priv).x, T.unhex(c.leaf)).x)}` === c.script);
  return a ? a.n : null;
}
const elsewhere = (n) => (n == null ? 'It belongs to another account of yours. Open it in the menu at the top first (“+ Add account”).' : `It belongs to Account ${n + 1}.`);
const openIt = (n) => (n == null ? '' : `<button type="button" class="alt" data-open="${n}">Open Account ${n + 1}</button>`);
const wireOpen = (el) => el.querySelectorAll('[data-open]').forEach((b) => { b.onclick = () => X.openAccount(Number(b.dataset.open)); });

// ------------------------------------------------------------------ Mitte
/** Der Reiter (Mitte): erst der letzte Stand, dann still der neue */
export function ordPane(el) {
  if (!el) return;
  paneEl = el;
  const a = use();
  wanted(st);
  el.innerHTML = `<div class="tabs" id="dsub">${SUBS.map(([k, t]) => `<button type="button" data-s="${k}" class="${k === st.sub ? 'on' : ''}">${t}</button>`).join('')}</div><div id="dbody"></div>`;
  el.querySelectorAll('#dsub button').forEach((b) => { b.onclick = () => { st.sub = b.dataset.s; st.detail = null; ordPane(el); }; });
  const body = el.querySelector('#dbody');
  if (!a) { noAddr(body); return; }
  if (st.data) draw(body); else body.innerHTML = '<p class="muted">Loading …</p>';
  if (!st.data || Date.now() - st.at > 15_000) ask();
}
/** Nach neuem Block oder Guthaben: neu fragen; beide Seiten ziehen nach */
export function ordRefresh(el) {
  if (!el) return;
  const was = st, a = use();
  if (st !== was || !el.querySelector('#dbody')) { ordPane(el); actionsPane(actEl); return; }
  if (a) ask();
}
/** Den Stand dieser Adresse holen, eine Frage zugleich. Gezeichnet wird nur, was sich geaendert hat; antwortet der Knoten nicht,
 *  bleibt der letzte Stand stehen (K2) */
function ask(v = st) {
  v.loading ??= api('view', { chain: v.chain, address: v.addr, taproot: tapAddr(v) }).then((d) => {
    v.data = d; v.at = Date.now();
    for (const [id, sat] of v.going) if ((d.inscriptions || []).find((i) => i.id === id)?.satpoint !== sat) v.going.delete(id);   // angekommen
  }).then(() => null, (err) => err).then((err) => {
    v.loading = null;
    if (st !== v) return;
    if (wanted(v) && paneEl?.isConnected) return ordPane(paneEl);
    const body = paneEl?.isConnected ? paneEl.querySelector('#dbody') : null;
    if (body) { if (err) silent(body, v, err); else draw(body); }
    if (!err) shown(actEl)?._data?.();
  });
  return v.loading;
}
/** Der Kasten, der rechts gerade zu sehen ist */
const shown = (el) => (el?.isConnected ? el.querySelector(':scope > #dactbody') : null);
/** Die Daten dieser Ansicht, notfalls erst holen */
async function dataOf(v) {
  if (!v.data) await ask(v);
  if (!v.data) throw new Error('This arcade cannot read your inscriptions right now. Please try again in a moment.');
  return v.data;
}
/** Nur zeichnen, wenn sich etwas geaendert hat -> true, wenn gezeichnet wurde */
function put(body, html) {
  body.querySelector(':scope > .ostale')?.remove();
  if (body._html === html) return false;
  body._html = html; body.innerHTML = html;
  return true;
}
function silent(body, v, err) {
  if (!v.data) { body._html = ''; body.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
  const p = body.querySelector(':scope > .ostale') || document.createElement('p');
  p.className = 'msg wait small ostale';
  p.textContent = `${err.message} This is the last state.`;
  body.prepend(p);
}
function draw(body) {
  if (!st.data) return;
  ({ insc: drawInsc, tok: drawTokens, runes: drawRunes, names: drawNames })[st.sub](body, st.data);
}
/** Hint above the view: coins on the background Taproot address (they belong on SegWit) */
function tapHint(d) {
  const t = d.taproot;
  return !t || !t.outputs ? '' : `<div class="msg wait">${(t.total / 1e8).toFixed(8)} ${e(d.unit)} in ${t.outputs} output${t.outputs === 1 ? '' : 's'} sit on your background Taproot address${t.carried ? ` (${t.carried} with inscriptions or runes)` : ''} – they belong on SegWit. <button type="button" class="link dtapback">Bring back to SegWit …</button></div>`;
}
const wireHint = (body) => body.querySelector('.dtapback')?.addEventListener('click', () => { st.back = true; openAct('rec'); });
/** Zu einer Aktion rechts gehen, am Handy auch in ihr Feld (C6) */
function openAct(k) { st.act = k; actionsPane(actEl); X.panel('R'); actEl?.scrollIntoView?.({ behavior: 'smooth', block: 'nearest' }); }

// ------------------------------------------------------------------ Inscriptions
const nameText = (n) => (typeof n === 'string' ? n : n?.name || '');
const mapHeight = (m) => String(m?.claim?.litemap_number ?? m?.claim?.bitmap_number ?? '');   // the index gives the claimed block as litemap_number (for .bitmap too)
/** Was eine Inschrift ist und was mit ihr mitgeht (C9): Name, Block, Transfer. {t: Worte, open | used, note} */
function what(i, d) {
  if (i.name) return { t: `Name ${nameText(i.name)}`, note: 'The name goes along.' };
  if (i.map) { const h = mapHeight((d.maps || []).find((m) => m.inscription_id === i.id)); return { t: h ? `Block ${h}${d.map_suffix || ''}` : 'Block claim', note: 'The block goes along.' }; }
  const open = (d.transfers || []).find((x) => x.inscription_id === i.id);
  if (open) { const n = `${amt(open.amount)} ${open.tick}`; return { t: `Transfer ${n}`, open: true, note: `${n} go to whoever gets it.` }; }
  const j = says.get(`${d.chain} ${i.id}`), cut = (s) => String(s ?? '').slice(0, 40);
  if (j?.op === 'transfer') return { t: `Transfer ${cut(j.amt)} ${cut(j.tick)}`, used: !!d.transfers, note: d.transfers ? 'This transfer is used or not valid: sending it moves no tokens.' : '' };
  if (j?.op === 'deploy') return { t: `Deploy ${cut(j.tick)}`, note: String(j.self_mint) === 'true' ? `Whoever holds this inscription can mint ${cut(j.tick)}.` : '' };
  if (j?.op === 'mint') return { t: `Mint ${cut(j.amt)} ${cut(j.tick)}`, note: 'The minted tokens stay with you: sending this inscription moves none.' };
  return { t: '', note: '' };
}
const badge = (w, going) => (going ? ' <span class="tag wait">sending …</span>' : w.open ? ' <span class="tag ok">open</span>' : w.used ? ' <span class="tag">used</span>' : '');
/** Neueste zuerst, verbrauchte Transfers am Ende */
const ordered = (d) => (d.inscriptions || []).map((i) => ({ i, w: what(i, d) })).sort((a, b) => !!a.w.used - !!b.w.used || Number(b.i.number) - Number(a.i.number));

function drawInsc(body, d) {
  if (st.detail) return drawDetail(body, d, st.detail);
  const v = st, list = d.inscriptions || [];
  const label = ({ i, w }) => `<b>#${e(i.number)}</b>${w.t ? ` · ${e(w.t)}` : ''}${badge(w, v.going.has(i.id))}`;
  const page = () => `${tapHint(d)}${list.length ? `<div class="dgrid">${ordered(d).map((x) => `<div class="dcard" role="button" tabindex="0" data-id="${e(x.i.id)}">
      <div class="dprev" data-p="${e(x.i.id)}"><span class="muted small">${e(x.i.content_type || '?')}</span></div>
      <div class="small dwhat">${label(x)}</div>
      <div class="muted small">Block ${e(x.i.height)}</div></div>`).join('')}</div>
    <p class="muted small">${d.total} inscription${d.total === 1 ? '' : 's'} on ${xa(`address/${encodeURIComponent(d.address)}`, e(d.address))}${d.more ? ` (the first ${list.length} shown)` : ''}.</p>`
    : `<div class="empty"><p>No inscriptions on this address yet.</p><p class="muted">Inscribe something with “Ord actions”, or receive one at <span class="mono brk">${e(d.address)}</span>.</p></div>`}`;
  const html = page();
  if (!put(body, html)) return;
  wireHint(body);
  body.querySelectorAll('.dcard').forEach((c) => {
    const open = () => { st.detail = c.dataset.id; ordPane(paneEl); };
    c.onclick = open; c.onkeydown = (ev) => { if (ev.key === 'Enter') open(); };
  });
  // die Vorschauen sagen auch, welche Transfers verbraucht sind: danach einmal beschriften und einreihen, ohne neu zu zeichnen
  Promise.allSettled([...body.querySelectorAll('.dprev')].map((p) => preview(p, d.chain, p.dataset.p, false))).then(() => {
    const now = page();
    if (!body.isConnected || body._html !== html || now === html) return;
    const grid = body.querySelector('.dgrid'), by = new Map([...grid.children].map((c) => [c.dataset.id, c]));
    for (const x of ordered(d)) { const c = by.get(x.i.id); c.querySelector('.dwhat').innerHTML = label(x); grid.append(c); }
    body._html = now;
  });
}

function drawDetail(body, d, id) {
  const i = (d.inscriptions || []).find((x) => x.id === id), v = st;
  if (!i) { st.detail = null; return drawInsc(body, d); }
  const w = what(i, d);
  const html = `${tapHint(d)}<div class="row"><button type="button" class="link dback">← All inscriptions</button></div>
    <div class="dbig" data-p="${e(id)}"><p class="muted">Loading …</p></div>
    <dl class="kv"><dt>Number</dt><dd>#${e(i.number)}</dd>${w.t ? `<dt>What</dt><dd>${e(w.t)}${badge(w)}${w.note ? `<br><span class="muted small">${e(w.note)}</span>` : ''}</dd>` : ''}<dt>ID</dt><dd class="mono brk">${xa(`inscription/${id}`, e(id))}</dd>
    <dt>Type</dt><dd>${e(i.content_type || '?')}${i.delegate ? ' · delegate' : i.content_length != null ? ` · ${e(i.content_length)} bytes` : ''}</dd>${i.rune ? `<dt>Rune</dt><dd>${xa(`rune/${encodeURIComponent(i.rune)}`, e(i.rune))}</dd>` : ''}
    <dt>Block</dt><dd>${xa(`block/${encodeURIComponent(i.height)}`, e(i.height))}</dd><dt>Location</dt><dd class="mono brk">${e(i.satpoint || '')}</dd></dl>
    <div class="row">${v.going.has(id) ? '<span class="tag wait">sending … it leaves with the next block</span>' : '<button type="button" class="alt dsend">Send this inscription …</button>'}${d.chain in XPL ? xa(`inscription/${id}`, 'Open in the explorer') : ''}</div>`;
  if (!put(body, html)) return;
  wireHint(body);
  body.querySelector('.dback').onclick = () => { st.detail = null; ordPane(paneEl); };
  body.querySelector('.dsend')?.addEventListener('click', () => { st.sendId = id; openAct('send'); });
  preview(body.querySelector('.dbig'), d.chain, id, true).then(() => { if (body.isConnected && body._html === html && st.detail === id) drawDetail(body, d, id); }, () => {});
}

const previews = new Map();   // "Kette Inschrift" -> Promise ihres Inhalts (er aendert sich nie)
const says = new Map();       // "Kette Inschrift" -> was ihr Text ueber Token sagt ({op, tick, amt, …}), sonst null
function content(chain, id) {
  const key = `${chain} ${id}`;
  if (!previews.has(key)) {
    if (previews.size > 300) previews.delete(previews.keys().next().value);
    previews.set(key, api('content', { chain, id }).then((c) => {
      let j = null;
      if (c.text != null && c.text.length < 1000) try { j = JSON.parse(c.text); } catch { /* gewoehnlicher Text */ }
      says.set(key, j && typeof j === 'object' && /^(ltc-20|brc-20)$/i.test(j.p) ? j : null);
      return c;
    }).catch((err) => { previews.delete(key); throw err; }));
  }
  return previews.get(key);
}
/** Vorschau in `el`: Text (gekuerzt, wenn klein), Bild als <img>, sonst Download */
async function preview(el, chain, id, big) {
  try {
    const c = await content(chain, id);
    if (!el.isConnected) return;
    if (c.too_large) { el.innerHTML = `<span class="muted small">${e(c.content_type)} · ${e(c.size)} bytes (too large for a preview)</span>`; return; }
    if (c.text != null) {
      const t = big ? c.text : c.text.slice(0, 160);
      el.innerHTML = `<pre class="dtext">${e(t)}${!big && c.text.length > 160 ? '…' : ''}</pre>`;
      return;
    }
    const ct = String(c.content_type || '');
    if (/^image\/(png|jpeg|gif|webp|avif|svg\+xml)$/.test(ct) && !c.content_encoding) {
      const img = document.createElement('img');
      img.alt = ''; img.className = 'dimg'; img.src = `data:${ct};base64,${c.base64}`;
      el.replaceChildren(img);
      return;
    }
    el.innerHTML = `<span class="muted small">${e(ct || '?')} · ${e(c.size)} bytes</span>${big ? ` <a href="data:application/octet-stream;base64,${e(c.base64)}" download="${e(id)}">Download</a>` : ''}`;
  } catch (err) { if (el.isConnected) el.innerHTML = `<span class="muted small">${e(err.message)}</span>`; }
}

// ------------------------------------------------------------------ Tokens / Runes / Names
/** Betrag mit 18 Stellen (OPI-Form) auf die Stellen des Tickers */
function amt(raw, dec) {
  const s = String(raw || '0').padStart(19, '0');
  const int = s.slice(0, -18).replace(/^0+(?=\d)/, '');
  const frac = s.slice(-18).slice(0, Number(dec ?? 18)).replace(/0+$/, '');
  return frac ? `${int}.${frac}` : int;
}

function drawTokens(body, d) {
  const list = (d.tokens || []).filter((t) => t.total_balance !== '0' || t.balance !== '0');
  const html = `${tapHint(d)}${list.length ? `<div class="list log">${list.map((t) => {
    const dec = t.ticker_decimals;
    const trans = BigInt(t.balance || '0') - BigInt(t.available_balance || '0');
    return `<div class="li"><div><b>${xa(`token/${encodeURIComponent(t.tick)}`, e(t.tick))}</b></div><div class="small">Available <b>${e(amt(t.available_balance, dec))}</b>${trans > 0n ? ` · transferable ${e(amt(trans.toString(), dec))}` : ''}${t.prog_balance && t.prog_balance !== '0' ? ` · in BRC2.0 ${e(amt(t.prog_balance, dec))}` : ''}</div></div>`;
  }).join('')}</div><p class="muted small">${e(d.token_name)}: available = can be inscribed as a transfer; transferable = waiting in transfer inscriptions.</p>`
    : `<div class="empty"><p>No ${e(d.token_name)} tokens on this address yet.</p></div>`}`;
  if (put(body, html)) wireHint(body);
}

function drawRunes(body, d) {
  const list = d.runes || [];
  const pics = d.rune_pictures || {};   // rune -> inscription of its etching (its picture, or its name as text)
  const html = `${tapHint(d)}${list.length ? `<div class="list log">${list.map((r) => `<div class="li"><div class="picrow">${pics[r[0]] ? `<div class="drpic sm" data-pic="${e(pics[r[0]])}"></div>` : ''}<b>${xa(`rune/${encodeURIComponent(r[0])}`, e(r[0]))}</b></div><div class="small">${e(r[1])} ${e(r[2] || '')}</div></div>`).join('')}</div>`
    : '<div class="empty"><p>No runes on this address yet.</p></div>'}`;
  if (!put(body, html)) return;
  wireHint(body);
  body.querySelectorAll('[data-pic]').forEach((p) => preview(p, d.chain, p.dataset.pic, false));
}

function drawNames(body, d) {
  const names = d.names || [], maps = d.maps || [], suffix = d.map_suffix || '.litemap';
  const html = `${tapHint(d)}${names.length || maps.length ? `<div class="list log">${names.map((n) => `<div class="li"><div><b>${xa(`inscription/${encodeURIComponent(n.inscription_id)}`, e(nameText(n.name)))}</b></div><div class="muted small mono brk">${e(n.inscription_id)}</div></div>`).join('')}
    ${maps.map((m) => { const h = mapHeight(m), ok = /^\d+$/.test(h); return `<div class="li"><div class="picrow">${ok ? `<div class="drpic sm bmap" data-h="${e(h)}"></div>` : ''}<b>${ok ? xa(`map/${h}`, e(`${h}${suffix}`)) : '?'}</b></div><div class="muted small mono brk">${e(m.inscription_id)}</div></div>`; }).join('')}</div>`
    : '<div class="empty"><p>No names and no block claims on this address yet.</p></div>'}`;
  if (!put(body, html)) return;
  wireHint(body);
  // the block pictures one after the other (each is a block read on the box)
  (async () => { for (const el of body.querySelectorAll('.bmap')) await blockPicture(el, el.dataset.h, d.chain).catch(() => {}); })();
}

// ------------------------------------------------------------------ Block pictures (.litemap / .bitmap, blockmap.js)
const blockAmounts = new Map();   // chain:height -> Promise of the amounts per transaction

/** Draws block `height` of this chain into `el` (a .drpic box); returns the number of transactions */
async function blockPicture(el, height, chain = X.chain()) {
  const key = `${chain}:${height}`;
  if (!blockAmounts.has(key)) blockAmounts.set(key, api('mapblock', { chain, height: String(height) }).catch((err) => { blockAmounts.delete(key); throw err; }));
  const r = await blockAmounts.get(key);
  const c = document.createElement('canvas');
  M.draw(c, r.values, M.COLOUR[chain] || M.COLOUR.ltc);
  c.setAttribute('aria-label', `Block ${height}: ${r.values.length} transactions`);
  el.replaceChildren(c);
  return r.values.length;
}

// ------------------------------------------------------------------ Aktionen (rechts)
/** Der Inhalt in einem Wort, fuer die Activity */
const sortOf = (t) => (/^text\/html/.test(t) ? 'a web page' : /^text\//.test(t) ? 'a text' : /^image\//.test(t) ? 'a picture' : /^audio\//.test(t) ? 'a sound' : /^video\//.test(t) ? 'a video' : t);
const ACTS = [['insc', 'Inscribe'], ['send', 'Send'], ['tok', 'Tokens'], ['name', 'Names'], ['rune', 'Runes'], ['rec', 'Recover']];
const DRAW = { insc: (b, v) => drawInscribe(b, v), send: (b, v) => drawSend(b, v), tok: (b, v) => drawTokenAct(b, v), name: (b, v) => drawNameAct(b, v), rune: (b, v) => drawRuneAct(b, v), rec: (b, v) => drawRecover(b, v) };

/** Rechts: die gewaehlte Aktion. Jedes Formular wird einmal gebaut und danach nur weggelegt und wieder hingestellt: was getippt
 *  oder ausgewaehlt ist und was gerade laeuft, bleibt (C16) */
export function actionsPane(el) {
  if (el) actEl = el;
  if (!el || el.classList.contains('hidden')) return;
  const a = use(), v = st;
  if (!a) { noAddr(el); return; }
  el.innerHTML = `<div class="tabs" id="dact">${ACTS.map(([k, t]) => `<button type="button" data-a="${k}" class="${k === v.act ? 'on' : ''}">${t}</button>`).join('')}</div>`;
  el.querySelectorAll('#dact button').forEach((b) => { b.onclick = () => { v.act = b.dataset.a; actionsPane(el); }; });
  const key = `${v.key} ${v.act}`;
  let f = forms.get(key);
  if (!f) { f = document.createElement('div'); f.id = 'dactbody'; forms.set(key, f); DRAW[v.act](f, v); KIT.remember(f); }
  el.append(f);
  f._show();
}
const FEE = `<label for="dfee">Network fee (sat/vByte)</label><div class="inrow"><input id="dfee" inputmode="decimal" autocomplete="off"><button type="button" class="link hidden" id="dfeeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="dfeehint">Loading the fee level …</p>`;
/** Der Kasten einer Aktion: Erklaerung, Felder, Gebuehr, Knopf. `go`: beim Klick; `data`: neue Daten (auch beim Wiederzeigen) */
function form(box, v, help, fields, label, { go, data = null, show = null }) {
  box.innerHTML = `<div class="obox"><p class="ohelp">${help}</p>${fields}
    <p class="muted small" id="dpreview"></p>
    ${FEE}
    <div class="row"><button type="button" id="dgo">${e(label)}</button></div><div class="oresult" id="dres"></div></div>`;
  const q = (s) => box.querySelector(s);
  const fee = KIT.feeField({ input: q('#dfee'), hint: q('#dfeehint'), use: q('#dfeeuse'), chain: v.chain });
  const f = { box, v, q, res: q('#dres'), btn: q('#dgo'),
    /** die Gebuehr dieses Vorgangs (kit.js askFee), so wie sie im Feld steht */
    fee: () => ({ rate: fee.rate(), level: fee.level() }),
    /** in der Karte geaendert: das Feld zieht mit */
    took: (x) => KIT.put(fee.input, String(x.rate)) };
  f.btn.onclick = () => go(f);
  box._data = () => data?.(f);
  box._show = () => { fee.wake(); data?.(f); show?.(f); };
  return f;
}
/** Ein Ablauf: der Knopf wartet, die Seite frischt so lange nicht auf, ein Fehler steht im Formular */
async function run(f, work) {
  if (f.btn.disabled) return null;
  X.setBusy(true); f.btn.disabled = true; f.res.innerHTML = '';
  try { return await work(); } catch (err) { X.msg(f.box, err.message); X.toast(err.message, 'err'); return null; } finally { X.setBusy(false); f.btn.disabled = false; }
}
/** Eine Karte mit aenderbarer Gebuehr -> true, 'again' (neu bauen) oder null (abgebrochen) */
async function askCard(f, fee, title, lines, warn = '') {
  const ok = await KIT.askFee(fee, (x) => X.confirmCard(f.box, title, lines, 'Sign and send', { chain: f.v.chain, warn, fee: x }));
  if (!ok) X.msg(f.box, 'Cancelled. Nothing was sent.', 'muted'); else if (ok === 'again') f.took(fee);
  return ok;
}
/** `log`: was in der Activity steht (activity.js) */
const sendOffer = (f, offer, hex, log) => KIT.sendTx('/api/ord/send', { chain: f.v.chain, offer, hex }, { chain: f.v.chain, note: (t) => X.msg(f.box, t, 'wait'), log: { n: f.v.who.n, ...log } });
/** Gesendet: Satz im Formular und oben; `more`: Link in den eigenen Explorer */
function done(f, text, r, fee, more = '') {
  const t = `${r.found ? 'It went out' : 'Sent'}: ${text}. ${KIT.arrival(fee.rate, fee.level)}`, link = X.txLink(f.v.chain, r.txid), id = `${String(r.txid).slice(0, 16)}…`;
  X.msg(f.box, '', 'muted');
  f.res.innerHTML = `<p class="msg ok">${e(t)} ${more ? `${more} · ` : ''}${link ? `<a href="${e(link)}" target="_blank" rel="noopener noreferrer" class="mono">${e(id)}</a>` : `<span class="mono">${e(id)}</span>`}</p>`;
  X.toast(t);
  KIT.clear(f.box);
  if (st === f.v && paneEl?.isConnected && paneEl.querySelector('#dbody')) draw(paneEl.querySelector('#dbody'));
}

function b64(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

function drawInscribe(box, v) {
  const f = form(box, v, `Writes a text or a file into the chain as an inscription. It arrives at your SegWit address <span class="mono brk">${e(v.addr)}</span>. Two transactions: a commit (pays) and a reveal (writes); both are built by the box and checked and signed here.`,
    `<label class="ocheck"><input type="radio" name="dkind" value="text" checked> Text</label>
    <label class="ocheck"><input type="radio" name="dkind" value="file"> File</label>
    <div id="dtextin"><label for="dtext">Text</label><textarea id="dtext" rows="5" spellcheck="false"></textarea></div>
    <div id="dfilein" class="hidden"><label for="dfile">File (up to about 397,000 bytes)</label><input type="file" id="dfile"></div>
    <label for="dctype">Content type</label><input id="dctype" autocapitalize="none" spellcheck="false" value="text/plain;charset=utf-8">`, 'Inscribe …', {
      go: async () => {
        let body, ctype, fee;
        try {
          if (kind() === 'text') body = new TextEncoder().encode(f.q('#dtext').value);
          else {
            const file = f.q('#dfile').files?.[0];
            if (!file) throw new Error('Please choose a file.');
            body = new Uint8Array(await file.arrayBuffer());
          }
          if (!body.length) throw new Error('Nothing to inscribe.');
          ctype = f.q('#dctype').value.trim();
          if (!ctype) throw new Error('Please give a content type.');
          fee = f.fee();
        } catch (err) { return X.msg(box, err.message); }
        await run(f, () => inscribe(f, ctype, body, fee));
      },
      show: () => { if (v.pending && !f.res.innerHTML && !f.btn.disabled) drawPending(f); },
    });
  const kind = () => box.querySelector('input[name="dkind"]:checked').value;
  box.querySelectorAll('input[name="dkind"]').forEach((r) => { r.onchange = () => {
    f.q('#dtextin').classList.toggle('hidden', kind() !== 'text');
    f.q('#dfilein').classList.toggle('hidden', kind() !== 'file');
    if (kind() === 'text') f.q('#dctype').value = 'text/plain;charset=utf-8';
  }; });
  f.q('#dfile').onchange = (ev) => { const x = ev.target.files?.[0]; if (x?.type) f.q('#dctype').value = x.type; };
}

/** Prueft das Angebot der Box gegen die eigene Rechnung, signiert Commit und Reveal. `parent`: id ...i0 einer eigenen
 *  Einschreibung (LTC-20 Self-Mint, Nutzer 2026-12-20): Tag 3 = ihre txid (interne Reihenfolge), ihr Coin ist der zweite
 *  Eingang des Reveals und kommt als zweiter Ausgang unveraendert zurueck */
export function checkAndSign(o, k, ctype, body, parent = null) {
  const tags = parent ? [[3, parentTag(parent)]] : [];
  return checkAndSignCommit(o, k, T.commitFor(k.tap.priv, ctype, body, tags), !!parent);
}
export function parentTag(id) {
  if (!/^[0-9a-f]{64}i0$/.test(id)) throw new Error('A parent must be an inscription id ending in i0.');
  return T.unhex(id.slice(0, 64)).reverse();
}
const parentLine = (o, parent, coin) => (parent ? [['Parent', `${parent} – goes along and comes straight back (${coin(o.reveal.inputs[1].amount)})`]] : []);
/** Dasselbe fuer jeden Umschlag, den der Taproot-Schluessel des Kontos signiert (z. B. MoonBrix, upload.js) */
// (`dest`: Skript einer eigenen alten Arcade-Adresse, auf die der Reveal geht, oldaddr.js)
export function checkAndSignCommit(o, k, commit, withParent = false, dest = k.segScript) {
  const spk = T.hex(commit.scriptPubKey);
  const c = o.commit, r = o.reveal;
  const asTx = (t) => ({ version: t.version, locktime: t.locktime, inputs: t.inputs.map((i) => ({ txid: i.txid, vout: i.vout, sequence: i.sequence })), outputs: t.outputs.map((x) => ({ value: x.value, script: T.unhex(x.script) })) });
  let commitSigned = null;
  if (o.phase === 'reveal') {
    // a commit for this content waits already (found by the box at our own commit address): only the reveal
    if (r.inputs.length !== (withParent ? 2 : 1) || r.inputs[0].script !== spk) throw new Error('The reveal does not spend your commit for this content – nothing signed.');
  } else {
    if (!c.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
    if (c.outputs[0]?.script !== spk) throw new Error('The commit address of the box does not match your key and content – nothing signed.');
    if (c.outputs.slice(1).some((x) => x.script !== k.segScript) || c.outputs.length > 2) throw new Error('The commit pays somewhere else – nothing signed.');
    const ctx = asTx(c);
    if (T.txid(ctx) !== o.commit_txid || r.inputs.length !== (withParent ? 2 : 1) || r.inputs[0].txid !== o.commit_txid || r.inputs[0].vout !== 0) throw new Error('The reveal does not spend this commit – nothing signed.');
    if (r.inputs[0].amount !== c.outputs[0].value || r.inputs[0].script !== spk) throw new Error('The reveal input does not match the commit – nothing signed.');
    commitSigned = W.signMeasured(c, k.seg, 'native');
  }
  if (r.outputs.length !== (withParent ? 2 : 1) || r.outputs[0].script !== dest) throw new Error('The reveal does not go to your address – nothing signed.');
  if (withParent) {
    // the parent's coin: on the own SegWit address, back to it with its full value (the fee comes from the commit)
    const pi = r.inputs[1], po = r.outputs[1];
    if (pi.script !== k.segScript || po.script !== k.segScript || po.value !== pi.amount) throw new Error('The parent inscription would not come straight back to you – nothing signed.');
  }
  const rtx = asTx(r);
  const prev = [{ value: r.inputs[0].amount, script: commit.scriptPubKey }, ...(withParent ? [{ value: r.inputs[1].amount, script: T.unhex(k.segScript) }] : [])];
  const msg = T.sighash(rtx, 0, prev, 0, commit.leaf);
  rtx.inputs[0].witness = [T.signSchnorr(msg, k.tap.priv), commit.script, commit.control];
  if (withParent) {
    // P2WPKH (BIP143, SIGHASH_ALL) for the parent's coin
    const sig = C.secp256k1.sign(W._bip143(r, 1, k.seg.h160, r.inputs[1].amount), k.seg.priv, { prehash: false, format: 'der' });
    rtx.inputs[1].witness = [C.concatBytes(sig, Uint8Array.of(1)), k.seg.pubBytes];
  }
  const w = T.weight(rtx);
  if (w > T.MAX_STANDARD_TX_WEIGHT) throw new Error(`The reveal weighs ${w} WU, more than ${T.MAX_STANDARD_TX_WEIGHT} – nothing signed.`);
  return { commit: commitSigned, reveal: { hex: T.hex(T.serialize(rtx)), weight: w, txid: T.txid(rtx) } };
}

/** Commit und Reveal bauen lassen, pruefen, zeigen, signieren, senden. `what`: was die Karte unter "What" nennt */
async function inscribe(f, ctype, body, fee, { parent = null, what: text = '' } = {}) {
  const { box, v } = f, unit = unitOf(v), sat = (n) => coin(n, unit);
  if (!await X.unlock(box)) return;
  const k = keys(v), x = T.hex(T.xonly(k.tap.priv).x), data = b64(body);
  for (;;) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    X.msg(box, 'The box builds commit and reveal …', 'wait');
    const o = await api('inscribe', { chain: v.chain, address: v.addr, x, content_type: ctype, body: data, rate: fee.rate, ...(parent ? { parent } : {}) });
    if ((o.parent || null) !== parent) throw new Error('The box answered with another parent than asked – nothing signed.');
    const s = checkAndSign(o, k, ctype, body, parent);
    X.msg(box, '', 'muted');
    // ein Commit fuer genau diesen Inhalt wartet schon: dann geht nur noch der Reveal hinaus, seine Gebuehr liegt darin bereit
    const half = o.phase === 'reveal';
    const lines = [['What', text || `${ctype}, ${body.length.toLocaleString('en-GB')} bytes`], ['To', `${v.addr} (Native SegWit)`], ...parentLine(o, parent, sat),
      ...(half ? [['First part', `already there (${String(o.commit_txid).slice(0, 16)}…) – only the second part (reveal) is sent`], ['Reveal fee', `${sat(o.reveal.fee)}, already set aside`]]
        : [['Fee', `${sat(o.commit.fee + o.reveal.fee)} for ${s.commit.vsize} + ${o.reveal_vsize} vByte`]]),
      ['Inscription output', `${sat(o.postage)} (stays yours, carries the inscription)`],
      ...(half ? [] : [['Total', sat(o.commit.fee + o.reveal.fee + o.postage)]]), ['Inscription', o.inscription_id]];
    if (half) { if (!await X.confirmCard(box, 'Finish this inscription?', lines, 'Sign and send', { chain: v.chain })) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return; } } else {
      const ok = await askCard(f, fee, 'Inscribe?', lines);
      if (!ok) return;
      if (ok === 'again') continue;
    }
    const log = { kind: 'insc', group: `insc ${o.commit_txid}`, text: `Inscribed: ${text || `${sortOf(ctype)}, ${body.length.toLocaleString('en-GB')} bytes`}`, ...(half ? {} : { fee: o.commit.fee + o.reveal.fee }) };
    const p = v.pending = { o, s, fee, log, commit: half ? o.commit_txid : '', looked: true };
    const end = KIT.begin('Inscribing …');   // zwischen Commit und Reveal nicht schliessen (LW2)
    try {
      if (!half) {
        try { p.commit = (await sendOffer(f, o.commit_offer, s.commit.hex, log)).txid; } catch (err) {
          if (!err.unsure) { v.pending = null; throw err; }
          p.commit = err.txid; drawPending(f, err); return;
        }
      }
      await sendReveal(f);
    } finally { end(); }
    return;
  }
}

/** Der zweite Teil. Er liegt fertig signiert in diesem Tab und geht nur auf Knopfdruck noch einmal hinaus */
async function sendReveal(f) {
  const { v } = f, p = v.pending, id = p.s.reveal.txid;
  try {
    // war beim letzten Mal ungewiss, ob er hinausging: erst nachsehen
    const r = !p.looked && await KIT.wentOut(v.chain, id) ? { txid: id, found: true } : await sendOffer(f, p.o.reveal_offer, p.s.reveal.hex, p.log);
    v.pending = null;
    done(f, `inscription ${String(p.o.inscription_id).slice(0, 12)}…`, r, p.fee, v.chain in XPL ? xa(`inscription/${p.o.inscription_id}`, 'Open in the explorer', v.chain) : '');
  } catch (err) { p.looked = !err.unsure; drawPending(f, err); }
}

/** Commit ist draussen, der Reveal noch nicht: hier nachholen */
function drawPending(f, err = null) {
  const p = f.v.pending;
  if (!p) return;
  const why = err ? ` ${e(err.message)}` : '', old = /offer unknown/.test(err?.raw || '');
  X.msg(f.box, '', 'muted');
  if (old) f.v.pending = null;   // die Box hat das Angebot vergessen: mit demselben Inhalt findet sie den ersten Teil wieder
  f.res.innerHTML = `<p class="msg wait">The first part (commit <span class="mono">${e(String(p.commit).slice(0, 16))}…</span>) went out, the second part (reveal) is still missing.${old ? '' : why}</p>
    ${old ? '<p class="small">Press the button above again with the same content: the page finds the first part and only sends the second one.</p>' : '<div class="row"><button type="button" id="dfinish">Send the second part</button></div>'}
    <p class="muted small">Keep this tab open until it is sent. The coins of the first part are not lost: with the same content it can be finished, and “Recover” brings them back.</p>`;
  f.res.querySelector('#dfinish')?.addEventListener('click', () => run(f, () => sendReveal(f)));
}

// ------------------------------------------------------------------ Send an inscription
function drawSend(box, v) {
  const f = form(box, v, `Sends one inscription to another address. Only the coin that carries it moves (with its ${e(unitOf(v))} value); the fee comes from your free coins.`,
    `<p class="muted" id="dsnone">Loading …</p><div id="dsform"><label for="dsid">Inscription</label><select id="dsid"></select><p class="small muted" id="dswhat"></p>
    <label for="dsto">To (Native SegWit address)</label><input id="dsto" autocapitalize="none" spellcheck="false"><div class="chips own" id="dsown"></div></div>`, 'Send …',
    { go: sendInscription, data: list, show: () => X.own(box.querySelector('#dsown'), box.querySelector('#dsto'), v.chain, 'native') });
  /** Die Auswahl aus denselben Daten wie die Mitte (C13); was gerade hinausgeht, fehlt */
  function list() {
    const d = v.data, l = d ? ordered(d).filter(({ i }) => !v.going.has(i.id)) : [], sel = box.querySelector('#dsid');
    const none = box.querySelector('#dsnone');
    none.textContent = !d ? 'Loading …' : v.going.size && !l.length ? 'Your inscriptions are on their way out.' : 'No inscriptions on your SegWit address to send.';
    none.classList.toggle('hidden', !!l.length); box.querySelector('#dsform').classList.toggle('hidden', !l.length);
    box.querySelector('#dgo').disabled = !l.length;
    const html = l.map(({ i, w }) => `<option value="${e(i.id)}">#${e(i.number)} · ${e(w.t || i.content_type || '?')}${w.open ? ' · open' : w.used ? ' · used' : ''}</option>`).join('');
    if (sel._html !== html) { sel._html = html; sel.innerHTML = html; }
    if (!l.some(({ i }) => i.id === v.sendId)) v.sendId = l[0]?.i.id || '';
    sel.value = v.sendId;
    box.querySelector('#dswhat').textContent = l.find(({ i }) => i.id === v.sendId)?.w.note || '';
    // was in Texten steht (Transfer, Deploy …), kommt nach
    const unread = l.filter(({ i, w }) => !w.t && /^text\//.test(i.content_type || '') && (i.content_length || 0) < 1000 && !says.has(`${v.chain} ${i.id}`));
    if (unread.length && !box._reading) {
      box._reading = true;
      Promise.allSettled(unread.map(({ i }) => content(v.chain, i.id))).then(() => { box._reading = false; if (unread.some(({ i }) => says.get(`${v.chain} ${i.id}`))) list(); });
    }
  }
  box.querySelector('#dsid').onchange = (ev) => { v.sendId = ev.target.value; list(); };
  return f;
}

/** Inschriften und Runes gehen nur an Native SegWit (Nutzer 2026-12-22), nie an Legacy, P2SH oder Taproot -> Skript */
export function ordTo(c, to) {
  const s = T.scriptOf(c, to);
  if (!/^0014[0-9a-f]{40}$/.test(s)) throw new Error(`Inscriptions and runes go to Native SegWit addresses only (${c.hrp || ''}1q…).`);
  return s;
}

/** Prueft das Angebot der Box (Eingang 0 = der Ausgang der Inschrift, Ziel selbst aus der Adresse gerechnet) und signiert */
export function checkSend(o, k, c, satpoint, to) {
  const tx = o.tx;
  const [stx, svout] = String(satpoint).split(':');
  if (tx.inputs[0]?.txid !== stx || String(tx.inputs[0]?.vout) !== svout) throw new Error('The box spends another output than the inscription\'s – nothing signed.');
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  const want = ordTo(c, to);
  if (tx.outputs[0]?.script !== want) throw new Error('Output 0 does not go to the address you typed – nothing signed.');
  if (tx.outputs[0].value !== tx.inputs[0].amount) throw new Error('Output 0 does not carry the whole inscription output – nothing signed.');
  if (tx.outputs.length > 2 || tx.outputs.slice(1).some((x) => x.script !== k.segScript)) throw new Error('The rest does not come back to you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

async function sendInscription(f) {
  const { box, v, q } = f, id = v.sendId;
  let ins, to, fee;
  try {
    ins = (v.data?.inscriptions || []).find((i) => i.id === id);
    if (!ins) throw new Error('Please choose an inscription.');
    to = q('#dsto').value.trim();
    if (!to) throw new Error('Please give the recipient\'s address.');
    if (to.startsWith('@')) throw new Error('Inscriptions go to addresses only (no @name).');
    ordTo(paramsOf(v.chain), to);
    if (to.toLowerCase() === v.addr.toLowerCase()) throw new Error('That is your own address.');
    fee = f.fee();
  } catch (err) { return X.msg(box, err.message); }
  await run(f, async () => {
    if (!await X.unlock(box)) return;
    const k = keys(v), w = what(ins, v.data);
    for (;;) {
      X.msg(box, 'The box builds the transaction …', 'wait');
      const o = await api('send_offer', { chain: v.chain, address: v.addr, id, to, rate: fee.rate });
      const signed = checkSend(o, k, k.c, ins.satpoint, to);
      X.msg(box, '', 'muted');
      const others = (o.inscriptions || []).filter((x) => x !== id).length;
      const lines = [['Inscription', `#${ins.number} · ${w.t || ins.content_type || '?'}${w.open ? ' · open' : ''}`], ...(w.note && !w.used ? [['With it', w.note]] : []), ['To', to], ['Coins along', coin(o.value, o.unit)],
        ...(others ? [['Also on this coin', `${others} more inscription${others === 1 ? '' : 's'} – they go along`]] : []),
        ['Fee', `${coin(o.tx.fee, o.unit)} for ${signed.vsize} vByte`]];
      const warn = [others ? 'This coin carries more than one inscription: all of them go to the recipient.' : '', w.used ? w.note : ''].filter(Boolean).join(' ');
      const ok = await askCard(f, fee, 'Send inscription?', lines, warn);
      if (!ok) return;
      if (ok === 'again') continue;
      const r = await sendOffer(f, o.offer, signed.hex, { kind: 'insc', text: `Sent inscription #${ins.number}${w.t ? ` (${w.t})` : ''}`, addr: to, fee: o.tx.fee });
      v.going.set(id, ins.satpoint);
      done(f, `inscription #${ins.number}${w.t ? ` (${w.t})` : ''}`, r, fee);
      box._data();
      return;
    }
  });
}

// ------------------------------------------------------------------ Tokens (LTC-20 / BRC-20) and names: text inscriptions
/** "12.5" with `dec` places -> BigInt in 18-place units (as the index gives balances), or throws */
export function units18(s, dec = 18) {
  const t = String(s).trim();
  if (!/^\d+(\.\d+)?$/.test(t)) throw new Error('Amounts are digits with an optional decimal point.');
  const [i, f = ''] = t.split('.');
  if (f.length > dec) throw new Error(`This token has ${dec} decimal places.`);
  if (f.length > 18) throw new Error('At most 18 decimal places.');
  return BigInt(i) * 10n ** 18n + BigInt((f + '0'.repeat(18)).slice(0, 18));
}
/** The inscription text of a token operation (same rules as chaind's index: tag, ticker bytes) */
export function tokenText(chain, op, f) {
  const p = chain === 'btctest' ? 'brc-20' : 'ltc-20';
  const tick = String(f.tick || '').trim();
  const n = new TextEncoder().encode(tick).length;
  if (chain === 'btctest' ? n !== 4 : (n < 4 || n > 5)) throw new Error(chain === 'btctest' ? 'BRC-20 tickers here have 4 bytes (5-byte self-mint and 6-byte tickers are not offered yet).' : 'LTC-20 tickers have 4 or 5 bytes (5 bytes: self-mint).');
  if (tick.includes('\0') || tick.includes('"') || tick.includes('\\')) throw new Error('This ticker cannot be used.');
  const num = (k, v, dec) => { units18(v, dec); return String(v).trim(); };
  const o = { p, op, tick };
  if (op === 'deploy') {
    const dec = f.dec === '' || f.dec == null ? null : Number(f.dec);
    if (dec != null && !(Number.isInteger(dec) && dec >= 0 && dec <= 18)) throw new Error('Decimals: a whole number from 0 to 18.');
    o.max = num('max', f.max, dec ?? 18);
    // LTC-20 with 5 bytes = self-mint (spec 3.4): "self_mint":"true", only the holder of this deploy mints; max "0" = no limit
    const self = p === 'ltc-20' && n === 5;
    if (units18(o.max, dec ?? 18) === 0n && !self) throw new Error('The maximum supply must be above 0.');
    if (f.lim) { o.lim = num('lim', f.lim, dec ?? 18); if (units18(o.lim, dec ?? 18) === 0n) throw new Error('The limit per mint must be above 0.'); }
    if (dec != null) o.dec = String(dec);
    if (self) o.self_mint = 'true';
  } else if (op === 'mint' || op === 'transfer') {
    o.amt = num('amt', f.amt, f.dec ?? 18);
    if (units18(o.amt, f.dec ?? 18) === 0n) throw new Error('The amount must be above 0.');
  } else throw new Error('unknown operation');
  return JSON.stringify(o);
}

const TEXT = 'text/plain;charset=utf-8';
function drawTokenAct(box, v) {
  const btc = v.chain === 'btctest', name = btc ? 'BRC-20' : 'LTC-20';
  const f = form(box, v, `${name} tokens are text inscriptions. <b>Deploy</b> creates a ticker, <b>mint</b> takes from it, <b>transfer</b> inscribes an amount you then hand over with “Send” (the transfer counts when that inscription moves).`,
    `<label for="dtop">Operation</label><select id="dtop">${['deploy', 'mint', 'transfer'].map((o) => `<option${o === 'mint' ? ' selected' : ''}>${o}</option>`).join('')}</select>
    <label for="dttick">Ticker</label><input id="dttick" autocapitalize="none" spellcheck="false">
    <div id="dtself" class="muted small hidden"></div>
    <div id="dtamt"><label for="dtamtin">Amount</label><input id="dtamtin" inputmode="decimal"></div>
    <div id="dtdep"><label for="dtmax">Maximum supply</label><input id="dtmax" inputmode="decimal">
    <label for="dtlim">Limit per mint (optional)</label><input id="dtlim" inputmode="decimal">
    <label for="dtdec">Decimals (optional, 18 if empty)</label><input id="dtdec" inputmode="numeric"></div>`, 'Check and inscribe …', { go: inscribeToken });
  const q = f.q, tick = () => q('#dttick').value.trim();
  for (const id of ['#dtamtin', '#dtmax', '#dtlim']) KIT.numLine(q(id), tick);
  const sync = () => {
    const op = q('#dtop').value;
    q('#dtamt').classList.toggle('hidden', op === 'deploy');
    q('#dtdep').classList.toggle('hidden', op !== 'deploy');
    // LTC-20: 5 bytes = self-mint (user 2026-12-20)
    const h = q('#dtself');
    h.classList.toggle('hidden', btc || new TextEncoder().encode(tick()).length !== 5);
    h.textContent = op === 'deploy'
      ? '5 bytes = self-mint: only whoever holds this deploy inscription can mint (each mint carries it as parent and gives it straight back). Maximum supply 0 = no limit.'
      : '5 bytes = self-mint: minting needs the deploy inscription of this ticker on your address; it goes along and comes straight back.';
  };
  q('#dtop').onchange = sync; q('#dttick').oninput = () => { sync(); for (const id of ['#dtamtin', '#dtmax', '#dtlim']) if (q(id).value) KIT.put(q(id), q(id).value); }; sync();
}
async function inscribeToken(f) {
  const { box, v, q } = f, chain = v.chain, op = q('#dtop').value, tick = q('#dttick').value.trim();
  let fee, amount, max, lim;
  try {
    if (!tick) throw new Error('Please give the ticker.');
    fee = f.fee();
    if (op === 'deploy') { max = KIT.read(q('#dtmax')); lim = KIT.read(q('#dtlim')); if (!max) throw new Error('Please give the maximum supply.'); } else {
      amount = KIT.read(q('#dtamtin'));
      if (!amount) throw new Error('Please enter an amount.');
    }
  } catch (err) { return X.msg(box, err.message); }
  await run(f, async () => {
    X.msg(box, 'Asking the index …', 'wait');
    const c = await api('check', { chain, kind: 'ticker', key: tick });
    let text, parent = null;
    if (op === 'deploy') {
      if (c.exists) throw new Error(`The ticker ${tick} exists already.`);
      text = tokenText(chain, op, { tick, max, lim, dec: q('#dtdec').value.trim() });
    } else {
      if (!c.exists) throw new Error(`There is no ticker ${tick}.`);
      const t = c.ticker, dec = Number(t.ticker_decimals ?? 18);
      // self-mint: a mint carries the deploy as parent (only its holder can); a transfer needs nothing extra
      if ((t.is_self_mint === true || t.is_self_mint === 'true') && op === 'mint') {
        parent = t.deploy_inscription_id;
        if (!/^[0-9a-f]{64}i0$/.test(String(parent || ''))) throw new Error('The index gives no deploy inscription (…i0) for this self-mint ticker – not offered.');
      }
      text = tokenText(chain, op, { tick: t.original_tick || tick, amt: amount, dec });
      const want = units18(JSON.parse(text).amt, dec);
      if (op === 'mint') {
        if (BigInt(t.remaining_supply ?? '0') <= 0n) throw new Error('Everything of this ticker is minted.');
        if (t.limit_per_mint != null && want > BigInt(t.limit_per_mint)) throw new Error(`At most ${amt(t.limit_per_mint, dec)} per mint.`);
        if (want > BigInt(t.remaining_supply)) throw new Error(`Only ${amt(t.remaining_supply, dec)} left to mint.`);
      } else {
        const mine = ((await dataOf(v)).tokens || []).find((x) => x.tick?.toLowerCase() === tick.toLowerCase());
        if (!mine || want > BigInt(mine.available_balance || '0')) throw new Error(`You have ${mine ? amt(mine.available_balance, dec) : '0'} ${tick} available.`);
      }
    }
    X.msg(box, '', 'muted');
    q('#dpreview').textContent = `Inscription text: ${text}`;
    const j = JSON.parse(text);
    await inscribe(f, TEXT, new TextEncoder().encode(text), fee, { parent, what: op === 'deploy' ? `Deploy ${j.tick}, maximum supply ${j.max}` : `${op === 'mint' ? 'Mint' : 'Transfer'} ${j.amt} ${j.tick}` });
  });
}

function drawNameAct(box, v) {
  const btc = v.chain === 'btctest', suffix = () => v.data?.map_suffix || (btc ? '.bitmap' : '.litemap');
  const kind = () => box.querySelector('input[name="dnk"]:checked').value;
  const f = form(box, v, btc ? 'A name (SNS, e.g. <b>alice.sats</b>) or a block (<b>N.bitmap</b>): the first inscription of it wins. Free names and blocks are checked before you sign.'
    : 'A <b>.ltc</b> name or a block (<b>N.litemap</b>): the first inscription of it wins. Free names and blocks are checked before you sign.',
  `<label class="ocheck"><input type="radio" name="dnk" value="name" checked> Name</label>
    <label class="ocheck"><input type="radio" name="dnk" value="map"> Block (${e(suffix())})</label>
    <label for="dnkey" id="dnlabel"></label><input id="dnkey" autocapitalize="none" spellcheck="false">
    <div id="dnmap" class="hidden"><div id="dnmappic" class="drpic hidden"></div><p class="muted small" id="dnmapst"></p></div>`, 'Check and inscribe …', { go: async () => {
      let key, text, fee;
      const k = kind();
      try {
        key = f.q('#dnkey').value.trim().toLowerCase();
        if (!key) throw new Error(k === 'map' ? 'Please give a block height.' : 'Please give a name.');
        if (k === 'map') {
          if (!/^(0|[1-9]\d{0,9})$/.test(key)) throw new Error('A block height (digits only).');
          text = `${key}${suffix()}`;
        } else {
          if (!btc && !key.includes('.')) key = `${key}.ltc`;
          if (/\s/.test(key)) throw new Error('A name has no spaces.');
          text = key;
        }
        fee = f.fee();
      } catch (err) { return X.msg(box, err.message); }
      await run(f, async () => {
        X.msg(box, 'Asking the index …', 'wait');
        const c = await api('check', { chain: v.chain, kind: k, key: k === 'map' ? key : text });
        if (!c.free) throw new Error(`${text} is taken already.`);
        X.msg(box, '', 'muted');
        f.q('#dpreview').textContent = `Inscription text: ${text} – free right now; the first one in a block wins.`;
        await inscribe(f, TEXT, new TextEncoder().encode(text), fee, { what: `${k === 'map' ? 'Block' : 'Name'} ${text}` });
      });
    } });
  let wait = null;
  const sync = () => {
    const map = kind() === 'map';
    f.q('#dnlabel').textContent = map ? 'Block height' : (btc ? 'Name (e.g. alice.sats)' : 'Name (e.g. alice.ltc)');
    f.q('#dnmap').classList.toggle('hidden', !map);
    clearTimeout(wait); if (map) wait = setTimeout(() => mapPreview(box, v.chain), 350);
  };
  box.querySelectorAll('input[name="dnk"]').forEach((r) => { r.onchange = sync; });
  f.q('#dnkey').oninput = sync;
  sync();
}

/** While typing a block height: the picture of that block, in a box of fixed size */
function mapPreview(box, chain) {
  const key = box.querySelector('#dnkey')?.value.trim() || '', pic = box.querySelector('#dnmappic'), stt = box.querySelector('#dnmapst');
  if (!pic || box.querySelector('input[name="dnk"]:checked')?.value !== 'map') return;
  const off = (text, cls = 'muted small') => { pic.classList.add('hidden'); pic.replaceChildren(); stt.className = cls; stt.textContent = text; };
  if (!key) return off('Type a block height to see its picture.');
  if (!/^(0|[1-9]\d{0,9})$/.test(key)) return off('A block height (digits only).', 'msg err small');
  stt.className = 'muted small'; stt.textContent = 'Reading the block …';
  blockPicture(pic, key, chain).then((n) => {
    if (box.querySelector('#dnkey')?.value.trim() !== key) return;
    pic.classList.remove('hidden');
    stt.className = 'muted small'; stt.textContent = `Block ${Number(key).toLocaleString('en-GB')}: ${n.toLocaleString('en-GB')} transaction${n === 1 ? '' : 's'}, one square each (bigger = more paid out).`;
  }).catch((err) => { if (box.querySelector('#dnkey')?.value.trim() === key) off(err.message, 'msg err small'); });
}

// ------------------------------------------------------------------ Runes: mint and send (one transaction each)
/** "12.5" with `div` places -> BigInt in the rune's smallest unit, or throws */
export function runeUnits(s, div) {
  const t = String(s).trim();
  if (!/^\d+(\.\d+)?$/.test(t)) throw new Error('Amounts are digits with an optional decimal point.');
  const [i, f = ''] = t.split('.');
  if (f.length > div) throw new Error(`This rune has ${div} decimal places.`);
  return BigInt(i + f.padEnd(div, '0'));
}
const idOf = (s) => { const [b, t] = String(s).split(':'); if (!/^\d+$/.test(b || '') || !/^\d+$/.test(t || '')) throw new Error('rune id'); return { block: BigInt(b), tx: BigInt(t) }; };

/** Mint: checks the box's offer (own inputs, output 0 = own POSTAGE, runestone = mint of this id) and signs */
export function checkMint(o, k, id) {
  const tx = o.tx, outs = tx.outputs;
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  const want = T.hex(T.runestone({ mint: idOf(id) }));
  if (outs[outs.length - 1]?.script !== want || outs[outs.length - 1].value !== 0) throw new Error('The runestone of the box is not a mint of this rune – nothing signed.');
  if (outs[0]?.script !== k.segScript || !outs.slice(0, -1).every((x) => x.script === k.segScript)) throw new Error('The minted runes or the change do not stay with you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

/** Send: the first `kept` outputs give coins that also carry an inscription straight back to you, each with exactly its value (C2);
 *  the output after them = the typed address, runestone = edict(id, amount -> there) (+ pointer to the own output behind it), rest own.
 *  `held`: outpoints of your inscriptions as this page knows them */
export function checkRuneSend(o, k, c, id, units, to, held = new Set()) {
  const tx = o.tx, outs = tx.outputs, n = Number(o.kept || 0);
  if (!Number.isInteger(n) || n < 0 || n > outs.length - 2) throw new Error('The offer of the box does not add up – nothing signed.');
  if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
  for (let i = 0; i < n; i++) if (outs[i].script !== k.segScript || outs[i].value !== tx.inputs[i]?.amount) throw new Error('An inscription would not stay with you – nothing signed.');
  if (tx.inputs.slice(n).some((i) => held.has(`${i.txid}:${i.vout}`))) throw new Error('A coin with an inscription would be spent – nothing signed.');
  if (outs[n]?.script !== ordTo(c, to)) throw new Error('The runes would not go to the address you typed – nothing signed.');
  const { block, tx: t } = idOf(id);
  const want = T.hex(T.runestone({ edicts: [{ block, tx: t, amount: units, output: n }], ...(o.rest ? { pointer: n + 1 } : {}) }));
  if (outs[outs.length - 1]?.script !== want || outs[outs.length - 1].value !== 0) throw new Error('The runestone of the box does not send exactly this amount – nothing signed.');
  if (o.rest && outs[n + 1]?.script !== k.segScript) throw new Error('The rest of your runes would not come back to you – nothing signed.');
  if (!outs.slice(n + 1, -1).every((x) => x.script === k.segScript)) throw new Error('The change does not come back to you – nothing signed.');
  return W.signMeasured(tx, k.seg, 'native');
}

function drawRuneAct(box, v) {
  const op = () => box.querySelector('input[name="drop"]:checked').value;
  const f = form(box, v, 'Runes are fungible tokens in a transaction’s runestone. <b>Mint</b> takes one portion of an open rune; <b>send</b> moves an amount of yours to an address (the rest stays with you). Each rune output holds a small amount of coins of its own.',
    `<label class="ocheck"><input type="radio" name="drop" value="mint" checked> Mint</label>
    <label class="ocheck"><input type="radio" name="drop" value="send"> Send</label>
    <label class="ocheck"><input type="radio" name="drop" value="etch"> Etch (create a rune)</label>
    <label for="drname">Rune (name or id)</label><input id="drname" autocapitalize="characters" spellcheck="false" list="drlist"><datalist id="drlist"></datalist>
    <div id="drsend"><label for="dramt">Amount</label><input id="dramt" inputmode="decimal"><label for="drto">To (Native SegWit address)</label><input id="drto" autocapitalize="none" spellcheck="false"><div class="chips own" id="drown"></div></div>
    <div id="dretch"><div id="dretchopen" class="etchopen"></div><p class="muted small">Name: letters A–Z, • or . between words. Etching takes two steps: a commit now, the reveal after 6 blocks (this form finds the commit again by the name – nothing is stored).</p>
    <label for="drdiv">Decimals (0–38)</label><input id="drdiv" inputmode="numeric" value="0"><label for="drsym">Symbol (one character, optional)</label><input id="drsym" maxlength="2">
    <label for="drpre">Premine (to you)</label><input id="drpre" inputmode="decimal"><label for="drper">Open minting: amount per mint</label><input id="drper" inputmode="decimal"><label for="drcap">Open minting: number of mints (cap)</label><input id="drcap" inputmode="numeric">${v.chain === 'ltctest' ? `
    <label for="drpic">Picture (optional): id of an inscription there is</label><input id="drpic" autocapitalize="none" spellcheck="false" placeholder="…i0">
    <div id="drpicst" class="muted small">Empty: the rune gets its name as text. With an id: the rune shows that inscription (a delegate, as ord does – nothing is copied). Step 2 needs the same id again.</div>
    <div id="drpicprev" class="drpic hidden"></div>` : ''}</div>`, 'Check …', {
      go: () => (op() === 'etch' ? etchGo(f) : runeGo(f, op())),
      data: () => { const html = (v.data?.runes || []).map((r) => `<option value="${e(r[0])}">`).join(''), l = box.querySelector('#drlist'); if (l._html !== html) { l._html = html; l.innerHTML = html; } },
      show: () => { X.own(f.q('#drown'), f.q('#drto'), v.chain, 'native'); if (op() === 'etch') loadEtchings(f); },
    });
  for (const id of ['#dramt', '#drpre', '#drper', '#drcap']) KIT.numLine(f.q(id));
  const sync = () => {
    f.q('#drsend').classList.toggle('hidden', op() !== 'send');
    f.q('#dretch').classList.toggle('hidden', op() !== 'etch');
    f.btn.textContent = op() === 'etch' ? 'Check / continue …' : 'Check …';
    if (op() === 'etch' && box.isConnected) loadEtchings(f);
  };
  box.querySelectorAll('input[name="drop"]').forEach((r) => { r.onchange = sync; }); sync();
  const pic = f.q('#drpic');
  if (pic) { let t; pic.oninput = () => { clearTimeout(t); t = setTimeout(() => checkPicture(box, v.chain), 400); }; }
}

async function runeGo(f, op) {
  const { box, v, q } = f, chain = v.chain, unit = unitOf(v), name = q('#drname').value.trim();
  let to = '', amountText = '', fee;
  try {
    if (!name) throw new Error('Please give the rune.');
    if (op === 'send') {
      amountText = KIT.read(q('#dramt'));
      if (!amountText) throw new Error('Please enter an amount.');
      to = q('#drto').value.trim();
      if (!to) throw new Error('Please give the recipient\'s address.');
      if (to.startsWith('@')) throw new Error('Runes go to addresses only (no @name).');
      ordTo(paramsOf(chain), to);
    }
    fee = f.fee();
  } catch (err) { return X.msg(box, err.message); }
  await run(f, async () => {
    X.msg(box, 'Asking the index …', 'wait');
    const info = await api('check', { chain, kind: 'rune', key: name });
    const ent = info.entry || {}, div = Number(ent.divisibility || 0), sym = ent.symbol && ent.symbol !== '\u0000' ? ent.symbol : '', rune = ent.spaced_rune || name;
    if (op === 'mint' && info.mintable !== true) throw new Error(`${rune} cannot be minted now.`);
    const units = op === 'send' ? runeUnits(amountText, div) : 0n;
    if (op === 'send' && units === 0n) throw new Error('The amount must be above 0.');
    if (!await X.unlock(box)) return;
    const k = keys(v), held = op === 'send' ? new Set(((await dataOf(v)).inscriptions || []).map((i) => String(i.satpoint).split(':').slice(0, 2).join(':'))) : null;
    for (;;) {
      X.msg(box, 'The box builds the transaction …', 'wait');
      let o, signed, lines, sent, text;
      if (op === 'mint') {
        o = await api('rune_mint', { chain, address: v.addr, rune: info.id, rate: fee.rate });
        if (o.id !== info.id) throw new Error('The box offered another rune – nothing signed.');
        signed = checkMint(o, k, info.id);
        sent = `mint of ${fmtRune(ent.terms?.amount, div)} ${rune}`; text = `Minted ${fmtRune(ent.terms?.amount, div)} ${rune}`;
        lines = [['Rune', `${rune} ${sym} (${info.id})`], ['You get', `${fmtRune(ent.terms?.amount, div)} ${rune}`], ['To', `${v.addr} (Native SegWit)`],
          ['Rune output', `${coin(o.postage, unit)} (stays yours, carries the runes)`]];
      } else {
        o = await api('rune_send', { chain, address: v.addr, rune: info.id, amount: amountText, to, rate: fee.rate });
        if (o.id !== info.id || o.amount !== units.toString()) throw new Error('The box offered another rune or amount – nothing signed.');
        signed = checkRuneSend(o, k, k.c, info.id, units, to, held);
        sent = `${amountText} ${rune}`; text = `Sent ${sent}`;
        lines = [['Rune', `${rune} ${sym} (${info.id})`], ['Amount', `${KIT.fmt(amountText)} ${rune}`], ['To', to],
          ['Coins along', `${coin(o.postage, unit)} to the recipient${o.rest ? `, ${coin(o.postage, unit)} with your rest` : ''}`],
          ...(o.kept ? [['Stays with you', `the inscription${o.kept === 1 ? '' : 's'} on the same coin${o.kept === 1 ? '' : 's'} (for example the rune’s own)`]] : [])];
      }
      lines.push(['Fee', `${coin(o.tx.fee, unit)} for ${signed.vsize} vByte`]);
      X.msg(box, '', 'muted');
      const ok = await askCard(f, fee, op === 'mint' ? 'Mint rune?' : 'Send runes?', lines);
      if (!ok) return;
      if (ok === 'again') continue;
      const r = await sendOffer(f, o.offer, signed.hex, { kind: 'token', text, addr: to, fee: o.tx.fee });
      done(f, sent, r, fee, chain in XPL ? xa(`rune/${encodeURIComponent(rune)}`, 'Open the rune in the explorer', chain) : '');
      return;
    }
  });
}

/** Smallest units -> text with `div` places (display only; a JSON number above 2^53 is shown as the index sent it) */
export function fmtRune(v, div) {
  if (v == null) return '?';
  const s = String(v);
  if (!/^\d+$/.test(s)) return s;
  if (!div) return s;
  const p = s.padStart(div + 1, '0');
  const f = p.slice(-div).replace(/0+$/, '');
  return f ? `${p.slice(0, -div)}.${f}` : p.slice(0, -div);
}

// ------------------------------------------------------------------ Runes: etch (commit, 6 blocks, reveal)
/** The form as the box reads it, plus what the page computes itself (spaced name, commitment, runestone) */
export function etchPlan(f) {
  const text = String(f.rune || '').trim().toUpperCase();
  if (!text) throw new Error('Please give a name.');
  const s = T.spacedRune(text);
  if (!/^[A-Z]+$/.test(s.name)) throw new Error('Rune names are letters A–Z (spacers • or . between them).');
  let spaced = '';
  [...s.name].forEach((c, i) => { spaced += c; if (s.spacers & (1 << i)) spaced += '•'; });
  const div = f.divisibility === '' || f.divisibility == null ? 0 : Number(f.divisibility);
  if (!(Number.isInteger(div) && div >= 0 && div <= 38)) throw new Error('Decimals: 0 to 38');
  const sym = String(f.symbol || '').trim();
  if ([...sym].length > 1) throw new Error('The symbol is one character.');
  const u = (v, d) => (String(v || '').trim() ? runeUnits(v, d) : 0n);
  const premine = u(f.premine, div), amount = u(f.amount, div), cap = u(f.cap, 0);
  if ((amount > 0n) !== (cap > 0n)) throw new Error('Open minting needs both: an amount per mint and a number of mints (cap).');
  if (premine === 0n && amount === 0n) throw new Error('Without premine and without open minting there would be nothing of this rune.');
  const etching = { rune: s.rune, spacers: s.spacers, divisibility: div, symbol: sym || undefined, premine, ...(amount > 0n ? { terms: { amount, cap } } : {}) };
  const commitment = T.runeCommitment(s.rune), picture = String(f.picture || '').trim();
  const plan = { spaced, rune: s.rune, picture, stone: T.hex(T.runestone({ etching })) };
  // a picture: i0 has no content type and no body, only the delegate (tag 11) and the commitment (tag 13)
  if (picture) Object.assign(plan, { ct: '', body: new Uint8Array(0), tags: [[11, delegateValue(picture)], [13, commitment]] });
  else Object.assign(plan, { ct: 'text/plain;charset=utf-8', body: new TextEncoder().encode(spaced), tags: [[13, commitment]] });
  return plan;
}

const PIC_ID = /^[0-9a-f]{64}i\d+$/;
/** ord's InscriptionId::value: the txid in its own byte order (the reverse of the hex), the index little endian without trailing zeros */
export function delegateValue(id) {
  if (!PIC_ID.test(id) || Number(id.slice(65)) > 0xffffffff) throw new Error('Picture: an inscription id is 64 hex characters, i and a number.');
  const txid = T.unhex(id.slice(0, 64)).reverse(), le = [];
  for (let n = Number(id.slice(65)); n > 0; n = Math.floor(n / 256)) le.push(n % 256);
  return Uint8Array.from([...txid, ...le]);
}

/** While typing the picture id: does the inscription exist here? Then show it, in a box of fixed size */
function checkPicture(box, chain) {
  const id = box.querySelector('#drpic').value.trim(), st2 = box.querySelector('#drpicst'), pv = box.querySelector('#drpicprev');
  const off = (text, cls) => { st2.className = cls; st2.textContent = text; pv.classList.add('hidden'); pv.replaceChildren(); };
  if (!id) return off('Empty: the rune gets its name as text.', 'muted small');
  if (!PIC_ID.test(id)) return off('Not an inscription id (64 hex characters, i, a number).', 'msg err small');
  st2.className = 'muted small'; st2.textContent = 'Looking …';
  const same = () => box.querySelector('#drpic').value.trim() === id;
  content(chain, id).then((c) => {
    if (!same()) return;
    st2.className = 'msg ok small'; st2.textContent = `Found: ${c.content_type || '?'} · ${Number(c.size || 0).toLocaleString('en-GB')} bytes`;
    pv.classList.remove('hidden'); preview(pv, chain, id, false);
  }).catch((err) => { if (same()) off(/no such/.test(err.raw || err.message) ? 'There is no such inscription on this chain.' : err.message, 'msg err small'); });
}

/** Commit: own inputs, output 0 = our own commit script for this name, rest own. Reveal: that commit -> own POSTAGE + our runestone */
export function checkEtch(o, k, plan) {
  const commit = T.commitFor(k.tap.priv, plan.ct, plan.body, plan.tags);
  const spk = T.hex(commit.scriptPubKey);
  if (o.commit_script !== spk || o.runestone !== plan.stone || o.rune !== plan.spaced) throw new Error('The box computed another commit or runestone – nothing signed.');
  const tx = o.tx;
  if (o.phase === 'commit') {
    if (!tx.inputs.every((i) => i.script === k.segScript)) throw new Error('The box offered coins that are not on your SegWit address – nothing signed.');
    if (tx.outputs[0]?.script !== spk || tx.outputs.length > 2 || tx.outputs.slice(1).some((x) => x.script !== k.segScript)) throw new Error('The commit pays somewhere else – nothing signed.');
    return W.signMeasured(tx, k.seg, 'native');
  }
  if (tx.inputs.length !== 1 || tx.inputs[0].script !== spk) throw new Error('The reveal does not spend this commit – nothing signed.');
  if (tx.outputs.length !== 2 || tx.outputs[0].script !== k.segScript || tx.outputs[1].script !== plan.stone || tx.outputs[1].value !== 0) throw new Error('The reveal does not pay to you with this runestone – nothing signed.');
  return signReveal(k, commit, tx);
}

/** The reveal as the page signs it: script path of the commit; tx = {version, locktime, inputs: [{txid, vout, sequence, amount}], outputs: [{value, script hex}]} */
const revealTx = (tx) => ({ version: tx.version, locktime: tx.locktime, inputs: [{ txid: tx.inputs[0].txid, vout: tx.inputs[0].vout, sequence: tx.inputs[0].sequence }], outputs: tx.outputs.map((x) => ({ value: x.value, script: T.unhex(x.script) })) });
function signReveal(k, commit, tx) {
  const rtx = revealTx(tx);
  const msg = T.sighash(rtx, 0, [{ value: tx.inputs[0].amount, script: commit.scriptPubKey }], 0, commit.leaf);
  rtx.inputs[0].witness = [T.signSchnorr(msg, k.tap.priv), commit.script, commit.control];
  const w = T.weight(rtx);
  if (w > T.MAX_STANDARD_TX_WEIGHT) throw new Error('The reveal is too large – nothing signed.');
  return { hex: T.hex(T.serialize(rtx)), vsize: Math.ceil(w / 4), txid: T.txid(rtx) };
}

// ------------------------------------------------------------------ Etch: reveal signed in advance (only in this browser)
// With the commit the page also signs the reveal, locked by BIP68 to 5 blocks (as ord: it can not get into a block before
// the commit has 6 confirmations). It waits in the notifications (encrypted with a key from the words); while this
// account is unlocked in a tab, the page sends it itself once the box says the commit is old enough - and only if the
// box offers exactly this transaction (same txid). The box never holds it and never sends it on its own.
const REVEAL_SEQ = 5;
let revealTimer = null;
const revealId = (chain, commit) => `reveal:${chain}:${commit}`;

function presignReveal(o, k, plan, form, v, rate, commitTxid) {
  if (!X.note?.ready()) return;
  try {
    const commit = T.commitFor(k.tap.priv, plan.ct, plan.body, plan.tags);
    const value = o.tx.outputs[0].value;
    const tx = { version: 2, locktime: 0, inputs: [{ txid: commitTxid, vout: 0, sequence: REVEAL_SEQ, amount: value }], outputs: [{ value: o.postage, script: k.segScript }, { value: 0, script: plan.stone }] };
    const s = signReveal(k, commit, tx);
    X.note.add({ id: revealId(v.chain, commitTxid), kind: 'wait', type: 'reveal', text: `${o.rune}: reveal signed, sends itself after 6 blocks`,
      data: { chain: v.chain, rune: o.rune, commit: commitTxid, hex: s.hex, txid: s.txid, form, address: v.addr, n: v.who.n, x: T.hex(T.xonly(k.tap.priv).x), rate, state: 'pending' } });
  } catch (err) { X.toast(`The reveal could not be signed in advance (${err.message}) – “Finish etching” does it by hand.`, 'err'); }
}

function revealDone(chain, commit, txid, how) {
  const i = X.note?.get(revealId(chain, commit));
  if (i) X.note.update(i.id, { kind: 'ok', text: `${i.data.rune}: etching sent`, data: { ...i.data, state: 'sent', sent: txid, how } });
}

const REVEAL = {
  short(i) { const d = i.data; return d.state === 'pending' ? `${d.rune} · ${d.left != null ? `${d.left} block${d.left === 1 ? '' : 's'} left` : 'waiting'}` : `${d.rune} · ${d.state}`; },
  html(i) {
    const d = i.data, esc2 = X.esc;
    let s;
    if (d.state === 'pending') s = `reveal signed in advance – it sends itself when the commit is 6 blocks old${d.left != null ? ` (about ${d.left} more)` : ''}, while you are signed in here.${d.error ? ` <span class="msg err small">Last try: ${esc2(d.error)}</span>` : ''}`;
    else if (d.state === 'sent') {
      const link = X.txLink(d.chain, d.sent);
      s = `etching sent${d.how === 'hand' ? ' (Finish etching)' : ' by itself'} – the rune exists after the next block. ${link ? `<a href="${esc2(link)}" target="_blank" rel="noopener noreferrer" class="mono">${esc2(String(d.sent).slice(0, 16))}…</a>` : ''}`;
    } else if (d.state === 'gone') s = 'the commit was spent elsewhere (finished or brought back) – nothing sent.';
    else s = esc2(d.error || d.state);
    return `<span class="nf-txt"><b>${esc2(d.rune)}</b> · ${s}</span>${d.state === 'pending' ? '<div class="nf-acts"><button type="button" class="alt" data-act="cancel">Do not send</button></div>' : ''}`;
  },
  act(i, a) { if (a === 'cancel') { X.note.remove(i.id); X.toast(`${i.data.rune}: the signed reveal is gone – “Finish etching” still works by hand.`); } },
  // × on a waiting one = do not send; "Close all" leaves waiting ones alone
  closing(i, all) { return !(all && i.data.state === 'pending'); },
  opened() { setTimeout(revealTick, 1500); },
};

/** Einer nach dem anderen und immer nur aus einem Tab dieses Browsers: sonst schickten zwei Tabs denselben Reveal */
let revealBusy = false;
function revealTick() {
  if (revealBusy || !X?.note?.ready() || !X.note.all('reveal').some((i) => i.data.state === 'pending')) return;
  revealBusy = true;
  const work = async (lock) => { if (lock !== null) for (const i of X.note.all('reveal')) if (i.data.state === 'pending') await revealOne(i); };
  (navigator.locks ? navigator.locks.request('arcade-reveal', { ifAvailable: true }, work) : work()).catch(() => {}).finally(() => { revealBusy = false; });
}
async function revealOne(i) {
  const d = i.data;
  try {
    const et = await api('etchings', { chain: d.chain });
    const c = (et.etchings || []).find((x) => x.id === `${d.commit}:0`);
    if (!c) {
      if (Date.now() - i.t < 10 * 60_000) return;
      // der Commit ist ausgegeben: war es dieser Reveal (die Antwort beim Senden ging verloren) oder etwas anderes?
      const t = await X.api(`/api/txstate?chain=${encodeURIComponent(d.chain)}&txid=${d.txid}`);
      if (t.known) return revealDone(d.chain, d.commit, d.txid, 'auto');
      X.note.update(i.id, { kind: 'info', data: { ...d, state: 'gone' } });
      return;
    }
    if (c.name_taken) { X.note.update(i.id, { kind: 'err', data: { ...d, state: 'stopped', error: `${d.rune} was etched by someone else meanwhile – nothing sent. Bring the commit back with “Recover”.` } }); return; }
    const left = Number(c.blocks_left ?? et.needed);
    if (c.state !== 'ready' || left > 0) { if (d.left !== left || d.error) X.note.update(i.id, { data: { ...d, left, error: '' } }); return; }
    const o = await api('etch', { chain: d.chain, address: d.address, x: d.x, ...d.form, rate: d.rate });
    if (o.phase !== 'reveal') return;
    // exactly the signed transaction (txid covers inputs, sequence, outputs and so the fee)
    if (T.txid(revealTx(o.tx)) !== d.txid) {
      X.note.update(i.id, { kind: 'err', data: { ...d, state: 'stopped', error: 'The box offers another reveal than the one you signed – nothing sent. “Finish etching” shows it to you.' } });
      return;
    }
    const r = await KIT.sendTx('/api/ord/send', { chain: d.chain, offer: o.offer, hex: d.hex }, { chain: d.chain, log: { n: d.n || 0, kind: 'token', group: `etch ${d.commit}`, text: `Etched ${d.rune}` } });
    revealDone(d.chain, d.commit, r.txid, 'auto');
    X.toast(`${d.rune}: reveal sent by itself – the rune exists after the next block.`);
  } catch (err) { X.note.update(i.id, { data: { ...d, error: err.message } }); }
}

/**
 * Unfinished etchings of this wallet (from the commit notes the box keeps anyway): state, blocks left, and once the
 * commit is 6 blocks old a "Finish etching" button that takes the noted form - nothing to type again. Refreshes once a
 * minute while the Etch tab is open; signing still needs the password.
 */
function loadEtchings(f) {
  const el = f.q('#dretchopen'), v = f.v;
  clearTimeout(el._t);
  api('etchings', { chain: v.chain }).then((o) => {
    if (!el.isConnected) return;
    const list = o.etchings || [];
    const html = !list.length ? '' : `<p class="muted small">Your unfinished etchings:</p>` + list.map((c, i) => {
      const x = c.form || {}, left = Number(c.blocks_left ?? o.needed), who = ownerOf(v, c), mine = who === v.who.n, ready = mine && c.state === 'ready' && left === 0 && !c.name_taken;
      const stt = !mine ? elsewhere(who)
        : c.name_taken ? 'the name was etched by someone else – only bringing back is left (Recover)'
        : c.state === 'unseen' ? 'this arcade does not see the commit right now – it can still arrive'
        : c.state !== 'ready' ? 'commit waits for its block'
        : left > 0 ? `commit ${Number(c.confirmations || 0)} of ${o.needed} blocks – about ${left} more` : 'ready for step 2';
      const pre = X.note?.get(revealId(v.chain, String(c.id).split(':')[0]))?.data?.state === 'pending';
      return `<div class="etchrow">${x.picture ? `<div class="drpic sm" data-pic="${e(x.picture)}"></div>` : ''}<div class="etchtxt"><b>${e(x.rune || '?')}</b>${x.symbol ? ` ${e(x.symbol)}` : ''}<br><span class="${ready ? 'msg ok' : 'muted'} small">${e(stt)}${pre ? ' · reveal signed, sends itself' : ''}</span></div>
        ${mine ? `<button type="button" data-fin="${i}"${ready ? '' : ' disabled'}>Finish etching …</button>` : openIt(who)}</div>`;
    }).join('');
    if (el._html === html) return;
    el._html = html; el.innerHTML = html;
    el.querySelectorAll('[data-pic]').forEach((p) => preview(p, v.chain, p.dataset.pic, false));
    el.querySelectorAll('[data-fin]').forEach((b) => { b.onclick = () => etchRun(f, list[Number(b.dataset.fin)].form).then(() => loadEtchings(f)); });
    wireOpen(el);
  }).catch(() => { /* der letzte Stand bleibt stehen */ }).finally(() => {
    if (el.isConnected && f.box.querySelector('input[name="drop"]:checked').value === 'etch') el._t = setTimeout(() => loadEtchings(f), 60_000);
  });
}

function etchGo(f) {
  const q = f.q, pic = q('#drpic')?.value.trim() || '';
  let x;
  try {
    x = { rune: q('#drname').value, divisibility: q('#drdiv').value.trim(), symbol: q('#drsym').value, premine: KIT.read(q('#drpre')), amount: KIT.read(q('#drper')), cap: KIT.read(q('#drcap')), ...(pic ? { picture: pic } : {}) };
  } catch (err) { return X.msg(f.box, err.message); }
  return etchRun(f, x);
}

/** Etch with this form (from the Runes tab, or from a note of an unfinished etching in Recover) */
async function etchRun(f, x) {
  const { box, res, v } = f;
  let plan, fee;
  try { plan = etchPlan(x); fee = f.fee(); } catch (err) { return X.msg(box, err.message); }
  await run(f, async () => {
    if (!await X.unlock(box)) return;
    const k = keys(v), s = (t) => String(t ?? '').trim();
    for (;;) {
      X.msg(box, 'Asking the box …', 'wait');
      const o = await api('etch', { chain: v.chain, address: v.addr, x: T.hex(T.xonly(k.tap.priv).x), ...x, rate: fee.rate }), sat = (n) => coin(n, o.unit);
      if (o.phase === 'wait') {
        X.msg(box, '', 'muted');
        res.innerHTML = `<p class="msg wait">The commit for ${e(o.rune)} is sent (<span class="mono">${e(String(o.commit_txid).slice(0, 16))}…</span>): ${o.confirmations} of 6 blocks – about ${o.blocks_left} more. Then press “Check / continue” again (also after a reload: same name).</p>`;
        return;
      }
      const signed = checkEtch(o, k, plan), first = o.phase === 'commit';
      X.msg(box, '', 'muted');
      const lines = [['Rune', `${o.rune}${s(x.symbol) ? ` ${s(x.symbol)}` : ''}`], ['Decimals', String(x.divisibility || 0)], ['Premine to you', s(x.premine) ? KIT.fmt(s(x.premine)) : '0'],
        ['Open minting', s(x.amount) ? `${KIT.fmt(s(x.amount))} per mint, ${KIT.fmt(s(x.cap))} mints` : 'none (fixed supply)'],
        ['Picture', plan.picture ? `${plan.picture.slice(0, 12)}…${plan.picture.slice(-4)} (delegate)` : 'the name as text']];
      if (first) {
        const later = o.tx.outputs[0].value - o.postage;   // die Gebuehr des zweiten Schritts liegt im Commit bereit
        lines.push(['Fee', `${sat(o.tx.fee + later)} for both steps`], ['Rune output', `${sat(o.postage)} (stays yours)`], ['Total', sat(o.tx.fee + o.tx.outputs[0].value)],
          ['Then', X.note?.ready() ? 'the reveal is signed now as well and sends itself after 6 blocks while you are signed in (you can stop it)' : 'wait 6 blocks, then step 2 (reveal) with this form']);
        const ok = await askCard(f, fee, 'Etch – step 1 of 2: commit?', lines);
        if (!ok) return;
        if (ok === 'again') continue;
      } else {
        lines.push(['Commit', `${o.confirmations} blocks old`], ['Reveal fee', `${sat(o.tx.fee)}, already set aside`], ['Rune output', `${sat(o.postage)} to ${v.addr} (premine + ${plan.picture ? 'the picture inscription' : 'the name inscription'})`]);
        if (!await X.confirmCard(box, 'Etch – step 2 of 2: reveal?', lines, 'Sign and send', { chain: v.chain })) { X.msg(box, 'Cancelled. Nothing was sent.', 'muted'); return; }
      }
      const r = await sendOffer(f, o.offer, signed.hex, { kind: 'token', group: `etch ${first ? KIT.txidOf(signed.hex) : o.tx.inputs[0].txid}`, text: first ? `Etching ${o.rune}, step 1 of 2` : `Etched ${o.rune}`, ...(first ? { fee: o.tx.fee + o.tx.outputs[0].value - o.postage } : {}) });
      if (first) presignReveal(o, k, plan, x, v, fee.rate, r.txid);
      else revealDone(v.chain, o.tx.inputs[0].txid, r.txid, 'hand');
      done(f, first ? `the commit for ${o.rune} (step 1 of 2)` : `the etching of ${o.rune}`, r, fee);
      if (first) res.insertAdjacentHTML('beforeend', `<p class="small">${X.note?.get(revealId(v.chain, r.txid)) ? 'The reveal is signed too and sends itself after 6 blocks while you are signed in (see the notifications at the top).' : 'After 6 blocks “Finish etching” under Runes → Etch turns on for step 2 (nothing to type again).'}</p>`);
      if (f.q('#dretchopen')) setTimeout(() => { if (f.q('#dretchopen').isConnected) loadEtchings(f); }, 3000);
      return;
    }
  });
}

// ------------------------------------------------------------------ Recover: one button, the box finds what is on Taproot
/**
 * Checks the box's recovery and signs it by the key path: every input must be exactly our Taproot key tweaked with its
 * leaf (none = the background address) - so a wrong leaf or foreign coins are refused - and the one output our SegWit.
 */
export function checkRecover(o, k) {
  const tx = o.tx, { x } = T.xonly(k.tap.priv);
  if (!tx.inputs.length) throw new Error('Nothing to sign.');
  const roots = tx.inputs.map((i) => {
    const root = i.leaf ? T.unhex(i.leaf) : null;
    if (root && root.length !== 32) throw new Error('A leaf of the box is not 32 bytes – nothing signed.');
    if (`5120${T.hex(T.tweak(x, root).x)}` !== i.script) throw new Error('The box offered coins that are not on your Taproot key – nothing signed.');
    return root;
  });
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== k.segScript) throw new Error('The coins would not come back to your SegWit address – nothing signed.');
  const rtx = { version: tx.version, locktime: tx.locktime, inputs: tx.inputs.map((i) => ({ txid: i.txid, vout: i.vout, sequence: i.sequence })), outputs: tx.outputs.map((y) => ({ value: y.value, script: T.unhex(y.script) })) };
  const prev = tx.inputs.map((i) => ({ value: i.amount, script: T.unhex(i.script) }));
  rtx.inputs.forEach((inp, i) => { inp.witness = [T.signSchnorr(T.sighash(rtx, i, prev, 0, null), T.tweakPriv(k.tap.priv, roots[i]))]; });
  const w = T.weight(rtx);
  return { hex: T.hex(T.serialize(rtx)), vsize: Math.ceil(w / 4), txid: T.txid(rtx) };
}

function drawRecover(box, v) {
  const f = form(box, v, 'No coins should stay on Taproot (it is only used in the background). “Check Taproot” looks at your background Taproot address and at commits the box started for you (inscriptions, etchings) whose second step never came – and offers what can be done.',
    '', 'Check Taproot', { go: check, show: () => { if (v.back) { v.back = false; check(); } } });
  const { res } = f;
  async function check() {
    await run(f, async () => {
      if (!await X.unlock(box)) return;
      const k = keys(v);
      X.msg(box, 'Looking …', 'wait');
      const o = await api('taproot', { chain: v.chain, address: v.addr, x: T.hex(T.xonly(k.tap.priv).x) });
      X.msg(box, '', 'muted');
      drawFound(o, k);
    });
  }
  function drawFound(o, k) {
    const rows = [], ready = [], sat = (n) => coin(n, e(o.unit));
    if (o.key.outputs) {
      ready.push('key');
      rows.push(`<div class="dfound"><p><b>Background Taproot address</b>: ${sat(o.key.total)} in ${o.key.outputs} output${o.key.outputs === 1 ? '' : 's'}${o.key.carried ? ` (${o.key.carried} with inscriptions or runes – they come along)` : ''}.</p>
        <div class="row"><button type="button" class="alt" data-back="key">Bring back to SegWit</button></div></div>`);
    }
    for (const c of o.commits) {
      const name = c.kind === 'etch' ? `Unfinished etching <b>${e(c.form?.rune || '?')}</b>` : `Unfinished inscription: ${e(c.content_type || '?')}, ${Number(c.size || 0).toLocaleString('en-GB')} bytes`;
      const short = e(String(c.id).slice(0, 12)), who = ownerOf(v, c);
      if (who !== v.who.n) {
        rows.push(`<div class="dfound"><p>${name} – commit <span class="mono">${short}…</span>. ${elsewhere(who)}</p><div class="row">${openIt(who)}</div></div>`);
        continue;
      }
      if (c.state !== 'ready') {
        rows.push(`<div class="dfound"><p>${name} – commit <span class="mono">${short}…</span> ${c.state === 'unseen' ? 'is not seen by this arcade right now. It can still arrive; check again later.' : 'waits for its block. Check again after the next block.'}</p></div>`);
        continue;
      }
      ready.push(c.id);
      let note = '', finish = '';
      if (c.kind === 'etch') {
        if (c.name_taken) note = ' The name was etched by someone else meanwhile – only bringing back is left.';
        else if (c.blocks_left > 0) note = ` ${c.confirmations} of 6 blocks – finishing is possible in ${c.blocks_left} more block${c.blocks_left === 1 ? '' : 's'}.`;
        else finish = `<button type="button" data-etch="${e(c.id)}">Finish etching …</button>`;
      } else {
        finish = `<button type="button" data-ins="${e(c.id)}">Finish inscription … (choose the file)</button>`;
      }
      rows.push(`<div class="dfound"><p>${name} – ${sat(c.value)} in commit <span class="mono">${short}…</span>.${note}</p>
        <div class="row">${finish}<button type="button" class="alt" data-back="${e(c.id)}">Bring back to SegWit</button></div></div>`);
    }
    if (!rows.length) { res.innerHTML = '<p class="msg ok">Nothing on Taproot – all on SegWit.</p>'; return; }
    if (ready.length > 1) rows.push(`<div class="row"><button type="button" class="alt" data-all="1">Bring all back to SegWit</button></div>`);
    res.innerHTML = rows.join('') + '<input type="file" id="dinsfile" class="hidden">';
    res.querySelectorAll('[data-back]').forEach((b) => { b.onclick = () => bringBack([b.dataset.back]); });
    res.querySelector('[data-all]')?.addEventListener('click', () => bringBack(ready));
    wireOpen(res);
    res.querySelectorAll('[data-etch]').forEach((b) => { b.onclick = () => { const c = o.commits.find((x) => x.id === b.dataset.etch); etchRun(f, c.form); }; });
    res.querySelectorAll('[data-ins]').forEach((b) => {
      b.onclick = () => {
        const c = o.commits.find((x) => x.id === b.dataset.ins), fi = res.querySelector('#dinsfile');
        fi.value = '';
        fi.onchange = async () => {
          const file = fi.files?.[0]; if (!file) return;
          let body, fee;
          try {
            body = new Uint8Array(await file.arrayBuffer());
            if (T.hex(T.commitFor(k.tap.priv, c.content_type, body).scriptPubKey) !== c.script) throw new Error(`That file is not the content of this commit (it was ${c.content_type}, ${c.size} bytes).`);
            fee = f.fee();
          } catch (err) { return X.msg(box, err.message); }
          await run(f, () => inscribe(f, c.content_type, body, fee));
        };
        fi.click();
      };
    });
  }
  async function bringBack(items) {
    let fee;
    try { fee = f.fee(); } catch (err) { return X.msg(box, err.message); }
    await run(f, async () => {
      if (!await X.unlock(box)) return;
      const k = keys(v), unit = unitOf(v);
      for (;;) {
        X.msg(box, 'Asking the box …', 'wait');
        const o = await api('recover', { chain: v.chain, address: v.addr, x: T.hex(T.xonly(k.tap.priv).x), items, rate: fee.rate });
        const s = checkRecover(o, k);
        X.msg(box, '', 'muted');
        const lines = [['From', `${o.tx.inputs.length} Taproot output${o.tx.inputs.length === 1 ? '' : 's'}`], ['Back to', `${v.addr} (Native SegWit)`],
          ['Amount', coin(o.tx.outputs[0].value, unit)], ['Fee', `${coin(o.tx.fee, unit)} for ${s.vsize} vByte`],
          ...(o.carried ? [['Carried along', `${o.carried} output${o.carried === 1 ? '' : 's'} with inscriptions or runes – they come to your SegWit address too`]] : [])];
        const ok = await askCard(f, fee, 'Bring back to SegWit?', lines);
        if (!ok) return;
        if (ok === 'again') continue;
        const r = await sendOffer(f, o.offer, s.hex, { kind: 'self', text: 'Brought back to Native SegWit', sats: o.tx.outputs[0].value, fee: o.tx.fee });
        done(f, `${coin(o.tx.outputs[0].value, unit)} back to your SegWit address`, r, fee);
        return;
      }
    });
  }
}
