// Omni-Explorer (liteworlds.quest/omni-explorer, Plan /state/log/omni-explorer-plan-2026-12-24.md, Nutzer 2026-12-24).
// Nur lesen, ohne Anmeldung. Alles kommt vom eigenen Dienst (omniexplorer, /omni-explorer/api/...). Die Seite hat dieselbe
// Herkunft wie die Arcade: was von der Kette kommt, geht nur durch esc() in die Seite, nie als HTML.
import * as TD from '/tokdata.js?v=2';
import { back } from '/back.js?v=1';
import * as X from '/omni-explorer/common.js?v=1';

const BASE = '/omni-explorer';
const NETS = {
  ltc: { path: '', name: 'Litecoin', unit: 'LTC' },
  tltc: { path: '/tltc', name: 'Litecoin testnet', unit: 'tLTC' },
  tbtc: { path: '/tbtc', name: 'Bitcoin testnet4', unit: 'tBTC' },
};
const $ = (s, el = document) => el.querySelector(s);
const main = $('#main');
export const esc = (v) => String(v ?? '').replace(/[&<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`);
let net = 'ltc', turn = 0, names = {}, state = {};   // state: {tip, filling} aus der letzten Antwort

// ------------------------------------------------------------------ Holen, Verweise
/** `gone`: gerade keine Antwort (Neustart, Netz weg): die Seite versucht es von selbst wieder */
const gone = (text = 'No answer right now. This page tries again by itself.') => Object.assign(new Error(text), { gone: true });
async function get(path) {
  let r;
  try { r = await fetch(`${BASE}/api/${net}/${path}`, { headers: { Accept: 'application/json' } }); } catch { throw gone(); }
  const v = await r.json().catch(() => null);
  if (!v) throw gone();
  if (!r.ok) throw r.status >= 500 ? gone(v.error) : new Error(v.error || 'That did not work.');
  if (v.tip !== undefined) state = { tip: v.tip, filling: v.filling };
  return v;
}
TD.setup({ esc, api: (_, b) => get(`content/${encodeURIComponent(b.id)}`) }, () => net, true);

const url = (path) => `${BASE}${NETS[net].path}/${path}`;
const a = (path, html, cls = '') => `<a href="${esc(url(path))}"${cls ? ` class="${cls}"` : ''}>${html}</a>`;
const short = (s, n = 8) => { const t = String(s ?? ''); return t.length > 2 * n + 1 ? `${t.slice(0, n)}…${t.slice(-n + 2)}` : t; };
const addr = (s, full) => (s ? `<span class="mono" title="${esc(s)}">${a(`address/${s}`, esc(full ? s : short(s)))}</span>` : '');
const txl = (s, full) => (s ? `<span class="mono" title="${esc(s)}">${a(`tx/${s}`, esc(full ? s : short(s)))}</span>` : '');
const blk = (h) => (h ? a(`block/${h}`, esc(group(h))) : '');
function tok(id, wide) {
  if (!id) return '';
  const n = names[id]?.name;
  return `<span class="tok${wide ? ' wide' : ''}">${a(`token/${id}`, `<b>#${esc(id)}</b> ${esc(n || '')}`)}</span>`;
}

// ------------------------------------------------------------------ Zahlen und Zeiten
const group = (n) => { const [i, f] = String(n).split('.'); return i.replace(/\B(?=(\d{3})+(?!\d))/g, ',') + (f === undefined ? '' : `.${f}`); };
/** "1500.00000000" -> "1,500" */
export const amount = (v) => { const t = String(v ?? ''); return /^-?\d+(\.\d+)?$/.test(t) ? group(t.includes('.') ? t.replace(/\.?0+$/, '') : t) : esc(t); };
const two = (n) => String(n).padStart(2, '0');
function when(t) {
  if (!t) return '';
  const d = new Date(t * 1000), s = Math.max(0, (Date.now() - d) / 1000);
  const full = `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`;
  const near = s < 90 ? 'just now' : s < 5400 ? `${Math.round(s / 60)} min ago` : s < 129600 ? `${Math.round(s / 3600)} h ago` : full.slice(0, 10);
  return `<time datetime="${esc(d.toISOString())}" title="${full}">${near}</time>`;
}
const fullTime = (t) => { if (!t) return ''; const d = new Date(t * 1000); return `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${two(d.getHours())}:${two(d.getMinutes())}`; };

const KIND = { 0: 'Send', 3: 'Send to owners', 4: 'Send all', 5: 'NFT send', 20: 'DEx offer', 22: 'DEx accept', 50: 'Token created', 51: 'Crowdsale created', 53: 'Crowdsale closed', 54: 'Token created',
  55: 'Mint', 56: 'Burn', 70: 'New issuer', 71: 'Freezing on', 72: 'Freezing off', 185: 'Freeze', 186: 'Unfreeze', 200: 'Data', 201: 'NFT data', 65533: 'Deactivation', 65534: 'Activation', 65535: 'Alert', '-1': 'DEx purchase', '-2': 'Unreadable' };
// ein Angebot ueber 0 Token nimmt das alte zurueck
const kind = (t) => (t.type === 'Crowdsale Purchase' ? 'Crowdsale purchase' : t.ty === 20 && t.amount !== undefined && Number(t.amount) === 0 ? 'DEx offer cancelled' : KIND[t.ty] || t.type || 'Unknown');
const span = (r) => (r ? (r[0] === r[1] ? `NFT ${group(r[0])}` : `NFT ${group(r[0])} to ${group(r[1])}`) : '');
const tag = (t, cls = '') => `<span class="tag ${cls}">${esc(t)}</span>`;

// ------------------------------------------------------------------ Bausteine
const box = (title, body, more = '') => `<section class="box"><h2>${title}${more}</h2>${body}</section>`;
const kv = (rows) => `<dl class="kv">${rows.filter(([, v]) => v !== '' && v != null).map(([k, v]) => `<dt>${k}</dt><dd>${v}</dd>`).join('')}</dl>`;
const none = (t) => `<p class="muted">${t}</p>`;
/** Tabelle. Am Handy hat jeder Eintrag zwei Zeilen (explorer.css); wohin eine Spalte dort gehoert, sagt ihre Klasse: p1 vorn, p2 daneben, p3 rechts, alles andere darunter (pe ganz rechts, pl mit ihrem Wort davor, pf nimmt den Rest, pn gar nicht) */
function table(cols, rows, cls = '') {
  return `<div class="twrap"><table class="${cls}"><thead><tr>${cols.map(([c, k]) => `<th class="${k || ''}">${c}</th>`).join('')}</tr></thead><tbody>${rows.map((r) => `<tr>${r.map((v, i) => `<td class="${cols[i][1] || ''}" data-l="${cols[i][2] ?? cols[i][0]}">${v}</td>`).join('')}</tr>`).join('')}</tbody></table></div>`;
}
/** `own`: auf der Seite eines Tokens steht er nicht noch einmal in jeder Zeile */
function txTable(list, empty = 'No transactions.', own = false) {
  if (!list.length) return none(empty);
  return table([['Type', 'p1'], ...(own ? [] : [['Token', 'p2']]), ['Amount', 'r p3'], ['From'], ['To', 'pl', '→'], ['Time'], ['Transaction', 'pe']], list.map((t) => {
    const buys = t.buys || [];
    const amt = buys.length ? buys.map((b) => `${amount(b.amount)} <small class="pn">for ${amount(b.paid)} ${NETS[net].unit}</small>`).join('<br>') : t.range ? span(t.range) : amount(t.amount);
    return [`${esc(kind(t))}${t.valid ? '' : ` ${tag('invalid', 'bad')}`}`, ...(own ? [] : [buys.length > 1 ? buys.map((b) => tok(b.prop)).join('<br>') : tok(t.prop)]), amt, addr(t.from), t.to && t.to !== t.from ? addr(t.to) : '', when(t.time), txl(t.txid)];
  }), 'txs');
}
/** Blaettern: die Seite steht in der Adresse */
function pager(v, q = {}) {
  const pages = Math.max(1, Math.ceil(v.total / v.size));
  if (pages < 2) return '';
  const to = (p) => { const u = new URLSearchParams({ ...q, ...(p > 1 ? { page: p } : {}) }).toString(); return `${location.pathname}${u ? `?${u}` : ''}`; };
  const b = (p, t, on) => (on ? `<a class="pg" href="${esc(to(p))}">${t}</a>` : `<span class="pg off">${t}</span>`);
  return `<div class="pager">${b(1, 'First', v.page > 1)}${b(v.page - 1, 'Previous', v.page > 1)}<span>Page ${group(v.page)} of ${group(pages)}</span>${b(v.page + 1, 'Next', v.page < pages)}${b(pages, 'Last', v.page < pages)}</div>`;
}
/** Auswahl: jede Moeglichkeit ist ein Verweis */
const chips = (list, on, q, key) => `<div class="chips">${list.map(([k, t]) => { const p = new URLSearchParams({ ...q, [key]: k }); if (!k) p.delete(key); const s = p.toString(); return `<a class="${k === on ? 'on' : ''}" href="${esc(`${location.pathname}${s ? `?${s}` : ''}`)}"${k === on ? ' aria-current="true"' : ''}>${t}</a>`; }).join('')}</div>`;
const tokenTags = (t) => `${t.nft ? tag('NFT', 'acc') : ''}${t.test ? tag('Test') : ''}`;
const tokenTable = (list) => table([['Number', 'num p1'], ['Name', 'p2'], ['Category', 'pf'], ['Supply', 'r p3 pl'], ['Transactions', 'r pl'], ['Created', 'pe']], list.map((t) => [
  a(`token/${t.id}`, `#${esc(t.id)}`), `<span class="tok wide">${a(`token/${t.id}`, esc(t.name || '(no name)'))}</span> <span class="pn">${tokenTags(t)}</span>`,
  `<span class="po">${tokenTags(t)}</span><span class="clip">${esc([t.category, t.subcategory].filter(Boolean).join(' · '))}</span>`, t.supply == null ? '' : amount(t.supply), group(t.txs), when(t.time)]), 'tokens');
const blocks = (n) => `${esc(n)} ${Number(n) === 1 ? 'block' : 'blocks'}`;
const offerTable = (list, withToken) => table([...(withToken ? [['Token', 'p1']] : []), ['Available', withToken ? 'r' : 'r p1'], ['Price each', 'r pl', withToken ? '×' : 'each'], ['All for', 'r p3'], ['Seller', 'pn'], ['Time to pay', 'r pn'], ['Minimum fee', 'r pn'], ['Offer', withToken ? 'pn' : 'pe'], ['', 'do']], list.map((o) => [
  ...(withToken ? [tok(o.propertyid)] : []), amount(o.amountavailable), `${Number(o.unitprice) ? amount(o.unitprice) : 'under 0.00000001'}<span class="${withToken ? 'pn' : ''}"> ${NETS[net].unit}</span>`, `${amount(o.litecoindesired)} ${NETS[net].unit}`, addr(o.seller), blocks(o.timelimit), `${amount(o.minimumfee)} ${NETS[net].unit}`, txl(o.txid), X.wallet(net, 'omni-dex', o.txid, 'Buy')]), 'offers');

// ------------------------------------------------------------------ Seiten
const pages = {
  async home() {
    const v = await get('home');
    names = v.names;
    const c = v.counts, w = (v.waiting || []).map((t) => ({ txid: t.txid, type: t.type, ty: t.type_int ?? -1, valid: true, from: t.sendingaddress, to: t.referenceaddress, amount: t.amount, prop: t.propertyid,
      range: t.tokenstart && Number(t.tokenstart) ? [t.tokenstart, t.tokenend] : null }));
    const stat = (k, n, path) => `<a class="stat" href="${esc(url(path))}"><small>${k}</small><b>${n}</b></a>`;
    return { title: '', html: `<div class="stats">${stat('Transactions', group(c.txs), 'txs')}${stat('Tokens', group(c.tokens), 'tokens?kind=tokens')}${stat('NFT collections', group(c.nfts), 'tokens?kind=nfts')}${stat('Test tokens', group(c.test), 'tokens?kind=test')}${stat('DEx purchases', group(c.buys), 'dex')}${stat('Paid on the DEx', `${amount(c.paid)} <i>${NETS[net].unit}</i>`, 'dex')}</div>
      ${w.length ? box('Waiting for a block', txTable(w)) : ''}
      ${box('Latest transactions', txTable(v.txs, 'No Omni transactions yet.'), a('txs', 'All', 'more'))}
      ${box('New tokens', v.tokens.length ? tokenTable(v.tokens.map((t) => ({ ...t, supply: null }))) : none('No tokens yet.'), a('tokens', 'All', 'more'))}`, live: true };
  },

  async txs(_, q) {
    const v = await get(`txs?${new URLSearchParams(q)}`);
    names = v.names;
    const f = q.kind ? { kind: q.kind } : {};
    return { title: 'Transactions', html: box(`Transactions <small>${group(v.total)}</small>`, `${chips([['', 'All'], ['sends', 'Sends'], ['mints', 'Mints'], ['creates', 'New tokens'], ['dex', 'DEx'], ['nftdata', 'NFT data'], ['other', 'Other']], q.kind || '', {}, 'kind')}${txTable(v.txs)}${pager(v, f)}`) };
  },

  async tokens(_, q) {
    const v = await get(`tokens?${new URLSearchParams(q)}`);
    const f = { ...(q.kind ? { kind: q.kind } : {}), ...(q.q ? { q: q.q } : {}), ...(q.sort ? { sort: q.sort } : {}) };
    return { title: 'Tokens', html: box(`Tokens <small>${group(v.total)}</small>`, `<form class="find" id="find"><input name="q" type="search" maxlength="100" autocapitalize="none" spellcheck="false" placeholder="Name, category or number" aria-label="Find a token" value="${esc(q.q || '')}"><button type="submit" class="alt">Find</button></form>
      ${chips([['', 'All'], ['tokens', 'Tokens'], ['nfts', 'NFT collections'], ['test', 'Test']], q.kind || '', f, 'kind')}${chips([['', 'Newest'], ['old', 'Oldest'], ['uses', 'Most used']], q.sort || '', f, 'sort')}
      ${v.tokens.length ? tokenTable(v.tokens) : none('No token matches.')}${pager(v, f)}`),
    ready() {
      $('#find').onsubmit = (e) => { e.preventDefault(); const n = { ...f, q: e.target.q.value.trim() }; if (!n.q) delete n.q; go(`${location.pathname}?${new URLSearchParams(n)}`); };
    } };
  },

  async token(id, q) {
    const v = await get(`token/${encodeURIComponent(id)}`);
    names = v.names;
    const t = v.token, nft = t['non-fungibletoken'], tab = ['holders', 'trades'].includes(q.tab) ? q.tab : '';
    const sale = v.crowdsale, page = { ...(q.page ? { page: q.page } : {}) };
    const [head, list] = await (tab === 'trades' ? [null, v] : tab === 'holders' ? get(`token/${v.id}/holders?${new URLSearchParams(page)}`).then((h) => [null, h]) : get(`token/${v.id}/txs?${new URLSearchParams(page)}`).then((h) => [h, h]));
    if (head) names = { ...names, ...head.names };
    const unit = NETS[net].unit;
    let body;
    if (tab === 'holders') body = list.holders.length ? table([['Address', 'p1'], [nft ? 'NFTs' : 'Balance', 'r pl'], ['Share', 'r pe'], ['Reserved', 'r pl']], list.holders.map((h) => [addr(h.address, true), amount(h.balance), `${esc(h.share)} %`, Number(h.reserved) ? amount(h.reserved) : '']), 'holders') + pager(list, { tab }) : none('Nobody holds this token.');
    else if (tab === 'trades') body = `<h3>Open offers</h3>${v.offers.length ? offerTable(v.offers) : none('No open offers.')}<h3>Latest purchases</h3>${v.buys.length ? table([['Amount', 'r p1'], ['Paid', 'r p3'], ['Buyer', 'pl', 'by'], ['Seller', 'pn'], ['Time'], ['Transaction', 'pe']], v.buys.map((b) => [amount(b.amount), `${amount(b.paid)} ${unit}`, addr(b.buyer), addr(b.seller), when(b.time), txl(b.txid)]), 'sales') : none('Never bought on the DEx.')}`;
    else body = txTable(list.txs, 'No transactions.', true) + pager(list);
    return { title: `${t.name || 'Token'} #${v.id}`, html: `${box(`${esc(t.name || '(no name)')} <small>#${esc(v.id)}</small>`, `<div class="split"><div>${kv([
        ['Kind', `${tag(nft ? 'NFT collection' : 'Token', nft ? 'acc' : '')}${v.test ? tag('Test') : ''}${sale?.active ? tag('Crowdsale running', 'ok') : ''}`],
        [nft ? 'NFTs' : 'Supply', `<b>${amount(t.totaltokens)}</b>`], ['Issuer', addr(t.issuer, true)], ['Category', esc([t.category, t.subcategory].filter(Boolean).join(' · '))],
        ['Website', t.url ? `<span class="brk">${esc(t.url)}</span>` : ''], ['Divisible', t.divisible ? 'Yes, 8 decimals' : 'No'],
        ['Issuance', t.fixedissuance ? 'Fixed' : t.managedissuance ? 'The issuer can mint and burn' : 'Crowdsale'], ['Freezing', t.freezingenabled ? 'The issuer can freeze balances' : ''],
        ['Created', v.time ? `${fullTime(v.time)} · block ${blk(v.block)}` : ''], ['Created in', /[1-9a-f]/.test(t.creationtxid || '') ? txl(t.creationtxid) : '']])}
        ${sale ? `<h3>Crowdsale</h3>${kv([['State', sale.active ? 'Running' : 'Closed'], ['Price', `${amount(sale.tokensperunit)} per unit of ${tok(sale.propertyiddesired)}`], ['Ends', fullTime(sale.deadline)], ['Early bird', `${esc(sale.earlybonus)} % per week`], ['For the issuer', `${esc(sale.percenttoissuer)} %`]])}` : ''}</div>
        <div><div class="tdview" id="data"></div><div id="nft"></div></div></div>`, X.wallet(net, nft ? 'omni-nft' : 'omni-tok', v.id))}
      ${box(`<span class="tabs">${[['', `Transactions <small>${group(v.txs)}</small>`], ['holders', nft ? 'Owners' : 'Holders'], ['trades', 'DEx']].map(([k, n]) => `<a class="${k === tab ? 'on' : ''}" href="${esc(url(`token/${v.id}${k ? `?tab=${k}` : ''}`))}">${n}</a>`).join('')}</span>`, body)}`,
    ready(still) {
      field($('#data'), t.data, still);
      if (nft) viewer($('#nft'), v.id, Number(t.totaltokens), Number(q.nft) || 1, still);
    } };
  },

  async address(s, q) {
    const v = await get(`address/${encodeURIComponent(s)}?${new URLSearchParams(q.page ? { page: q.page } : {})}`);
    names = v.names;
    const nfts = v.nfts.flatMap((n) => n.tokens.map((r) => ({ id: n.propertyid, ...r })));
    const link = (n) => a(`token/${n.id}?nft=${n.tokenstart}`, esc(span([n.tokenstart, n.tokenend])));
    return { title: `Address ${short(s)}`, html: `${box('Address', `<p class="mono big brk">${esc(v.address)}</p>${X.sameAddress('omni', net, v.address)}`)}
      ${box('Balances', v.balances.length ? table([['Token', 'p1'], ['Balance', 'r p3'], ['Reserved', 'r pl'], ['Frozen', 'r pl']], v.balances.map((b) => [tok(b.propertyid, true), amount(b.balance), Number(b.reserved) ? amount(b.reserved) : '', Number(b.frozen) ? amount(b.frozen) : ''])) : none(`No tokens on this address.${['segwit', 'taproot'].includes(X.addressOf(v.address)?.kind) ? ` ${X.OMNI_ONLY}` : ''}`))}
      ${nfts.length ? box(`NFTs <small>${group(nfts.length)} ${nfts.length === 1 ? 'entry' : 'entries'}</small>`, table([['Collection', 'p1'], ['Numbers', 'p2'], ['Amount', 'r p3']], nfts.slice(0, 100).map((n) => [tok(n.id, true), link(n), amount(n.amount)])) + (nfts.length > 100 ? none(`Showing the first 100 of ${group(nfts.length)}.`) : '')) : ''}
      ${v.offers.length ? box('Open DEx offers', offerTable(v.offers, true)) : ''}
      ${v.issued.length ? box(`Issued tokens <small>${group(v.issued_total)}</small>`, `<div class="toks">${v.issued.map((t) => `<span class="tok">${a(`token/${t.id}`, `<b>#${esc(t.id)}</b> ${esc(t.name)}`)}${tokenTags(t)}</span>`).join('')}</div>${v.issued_total > v.issued.length ? none(`Showing the newest ${v.issued.length}.`) : ''}`) : ''}
      ${box(`Transactions <small>${group(v.total)}</small>`, txTable(v.txs) + pager(v))}` };
  },

  async tx(id) {
    const v = await get(`tx/${encodeURIComponent(id)}`);
    names = v.names;
    const t = v.tx, r = v.row, unit = NETS[net].unit;
    const ext = `<a class="more" href="${esc(X.txPage(net, v.txid))}" target="_blank" rel="noopener">${esc(NETS[net].name)} transaction ↗</a>`;
    if (!t) return { title: `Transaction ${short(v.txid)}`, html: box('Transaction', kv([['Transaction', `<span class="mono brk">${esc(v.txid)}</span>`], ['Block', blk(r?.block)]]) + none('The index knows this transaction, but its Omni data cannot be read.'), ext) };
    const ty = t.type_int ?? -1, waits = !t.confirmations;
    const state = waits ? tag('Waiting for a block', 'acc') : t.valid === false ? `${tag('Invalid', 'bad')} <span>${esc(t.invalidreason || '')}</span>` : tag('Valid', 'ok');
    const range = Number(t.tokenstart) ? [t.tokenstart, t.tokenend] : null;
    const grant = t.grantdata !== undefined, isData = ty === 201 || grant || [50, 51, 54].includes(ty);
    const rows = [['Type', `<b>${esc(kind({ ty, type: t.type }))}</b> <small class="muted">${esc(t.type || '')}</small>`], ['State', state], ['Token', tok(t.propertyid, true) || esc(t.propertyname || '')],
      ['Name', [50, 51, 54].includes(ty) ? esc(t.propertyname) : ''], ['Category', esc([t.category, t.subcategory].filter(Boolean).join(' · '))], ['Website', t.url ? `<span class="brk">${esc(t.url)}</span>` : ''],
      ['Amount', t.amount === undefined || (ty === 54 && Number(t.amount) === 0) ? '' : `<b>${amount(t.amount)}</b>`], ['NFTs', range ? (range[0] === range[1] ? a(`token/${t.propertyid}?nft=${range[0]}`, esc(span(range))) : esc(span(range))) : ''],
      ['Action', esc({ new: 'New offer', update: 'Offer changed', cancel: 'Offer cancelled' }[t.action] || '')], ['Wants', t.litecoindesired !== undefined ? `${amount(t.litecoindesired)} ${unit}` : ''], ['Time to pay', t.timelimit !== undefined ? blocks(t.timelimit) : ''],
      ['Bought', t.purchasedpropertyid ? `${amount(t.purchasedtokens)} of ${tok(t.purchasedpropertyid)}` : ''], ['Written by', ty === 201 ? (t.issuer === 'true' ? 'Issuer' : 'Holder') : ''],
      ['From', addr(t.sendingaddress, true)], ['To', addr(t.referenceaddress, true)],
      ['Block', blk(t.block)], ['Time', t.blocktime ? fullTime(t.blocktime) : ''], ['Confirmations', waits ? '' : group(t.confirmations)], ['Network fee', t.fee ? `${amount(t.fee)} ${unit}` : ''],
      ['Transaction', `<span class="mono brk">${esc(v.txid)}</span>`]];
    return { title: `Transaction ${short(v.txid)}`, html: `${box('Transaction', `${kv(rows)}
        ${isData || (ty === 200 && t.data) ? '<h3>Data</h3><div class="tdview" id="data"></div>' : ''}`, ext)}
      ${t.purchases ? box('Purchases', table([['Token', 'p1'], ['Amount', 'r p2'], ['Paid', 'r p3'], ['Seller', 'pl', 'from']], t.purchases.map((p) => [tok(p.propertyid, true), amount(p.amountbought), `${amount(p.amountpaid)} ${unit}`, addr(p.referenceaddress)]))) : ''}
      ${t.subsends ? box('Sent tokens', table([['Token', 'p1'], ['Amount', 'r p3']], t.subsends.map((p) => [tok(p.propertyid, true), amount(p.amount)]))) : ''}
      ${v.recipients?.length ? box(`Recipients <small>${group(v.recipients.length)}</small>`, table([['Address', 'p1'], ['Amount', 'r p3']], v.recipients.slice(0, 200).map((p) => [addr(p.address, true), amount(p.amount)])) + (v.recipients.length > 200 ? none('Showing the first 200.') : '')) : ''}
      <details class="raw"><summary>Raw data</summary><pre>${esc(JSON.stringify(t, null, 2))}</pre></details>`,
    ready(still) { const el = $('#data'); if (el) field(el, grant ? t.grantdata : t.data, still, true); }, live: waits };
  },

  async block(h) {
    const v = await get(`block/${encodeURIComponent(h)}`);
    names = v.names;
    const step = (n, t) => (n ? a(`block/${n}`, t, 'pg') : `<span class="pg off">${t}</span>`);
    return { title: `Block ${group(v.block)}`, html: box(`Block ${group(v.block)} <small>${esc(fullTime(v.time))}</small>`, `<div class="pager top">${step(v.before, 'Previous')}<span>Blocks with Omni transactions</span>${step(v.after, 'Next')}</div>${txTable(v.txs, 'No Omni transactions in this block.')}`) };
  },

  async dex(_, q) {
    const v = await get(`dex?${new URLSearchParams(q.page ? { page: q.page } : {})}`);
    names = v.names;
    return { title: 'DEx', html: `${v.page > 1 ? '' : `${box(`Open offers <small>${group(v.offers.length)}</small>`, v.offers.length ? offerTable(v.offers, true) : none('No open offers.'))}
      ${v.crowdsales.length ? box('Running crowdsales', table([['Token', 'p1'], ['Tokens per unit', 'r p3 pl', 'per unit'], ['Pay with', 'pl', 'for'], ['Ends', 'pl', 'until'], ['Issuer', 'pn']], v.crowdsales.map((c) => [tok(c.propertyid, true), amount(c.tokensperunit), tok(c.propertyiddesired), fullTime(c.deadline), addr(c.issuer)]))) : ''}`}
      ${box(`Purchases <small>${group(v.total)}</small>`, txTable(v.txs, 'No purchases yet.') + pager(v))}` };
  },

  async search(_, q) {
    const s = (q.q || '').trim(), v = await get(`search?${new URLSearchParams({ q: s })}`);
    const path = (h) => (h.kind === 'token' ? `token/${h.token.id}` : h.kind === 'tx' ? `tx/${h.txid}` : `${h.kind}/${h[h.kind]}`);
    if (v.hits.length === 1 && !v.more) { go(url(path(v.hits[0])), true, s); return null; }
    const line = { token: (h) => `<span class="tok wide">${a(path(h), `<b>#${esc(h.token.id)}</b> ${esc(h.token.name)}`)}</span> ${tokenTags(h.token)} <span class="muted">${esc(h.token.category)}</span>`,
      block: (h) => `${a(path(h), `Block ${group(h.block)}`)} <span class="muted">${group(h.txs)} Omni transactions</span>`, tx: (h) => txl(h.txid, true), address: (h) => addr(h.address, true) };
    return { title: 'Search', html: box(`Search <small>${esc(s)}</small>`, v.hits.length ? `<ul class="hits">${v.hits.map((h) => `<li>${line[h.kind](h)}</li>`).join('')}</ul>${v.more ? none(`${group(v.more)} more tokens. ${a(`tokens?${new URLSearchParams({ q: s })}`, 'Show them all')}`) : ''}` : await X.nothing('omni', net, s, `Nothing found on ${NETS[net].name}. You can search for a token number or name, an address, a transaction ID or a block number.`)) };
  },
};

/** Ein Datenfeld: Bild, Name, Beschreibung (tokdata.js), sonst der Text, so wie er da steht */
async function field(el, raw, still, always) {
  if (!raw) { el.innerHTML = always ? none('Empty.') : ''; return; }
  const read = await TD.view(el, raw, still).catch(() => false);
  if (!still()) return;
  const text = `<pre class="stored">${esc(raw)}</pre>`;
  if (read) el.insertAdjacentHTML('beforeend', `<details class="raw"><summary>Stored data</summary>${text}</details>`);
  else el.innerHTML = text;
}

/** Eine Sammlung Stueck fuer Stueck: immer genau EINE Nummer je Frage (Nutzer 2026-12-22) */
function viewer(el, id, max, first, still) {
  if (!(max >= 1)) { el.innerHTML = `<h3>NFTs</h3>${none('None minted yet.')}`; return; }
  el.innerHTML = `<h3>NFT <small>of ${group(max)}</small></h3><form class="pick"><button type="button" class="alt" data-d="-1" aria-label="Previous">‹</button><input inputmode="numeric" aria-label="NFT number"><button type="button" class="alt" data-d="1" aria-label="Next">›</button></form><div class="tdview" id="pic"></div><div id="nftkv"></div>`;
  const inp = $('input', el), pic = $('#pic', el), info = $('#nftkv', el);
  let n = first, my = 0;
  const show = async (k, keep) => {
    const seq = ++my, ok = () => still() && seq === my;
    if (!Number.isInteger(k) || k < 1 || k > max) { pic.innerHTML = ''; info.innerHTML = `<p class="warn">Please enter a number from 1 to ${group(max)}.</p>`; return; }
    n = k; inp.value = String(k);
    const w = $('h2 .wal', main);
    if (w) w.outerHTML = X.wallet(net, 'omni-nft', [id, k]);   // der Knopf oben meint die NFT, die gerade zu sehen ist
    pic.innerHTML = none('Loading …'); info.innerHTML = '';
    if (!keep) { const u = new URL(location.href); u.searchParams.set('nft', k); history.replaceState(null, '', u); }
    let d;
    try { d = (await get(`token/${id}/nft/${k}`)).nft; } catch (err) { if (ok()) { pic.innerHTML = ''; info.innerHTML = `<p class="warn">${esc(err.message)}</p>`; } return; }
    if (!ok()) return;
    info.innerHTML = kv([['Owner', addr(d.owner, true)], ['Issuer data', d.issuerdata ? `<span class="brk">${esc(d.issuerdata)}</span>` : ''], ['Holder data', d.holderdata ? `<span class="brk">${esc(d.holderdata)}</span>` : '']]);
    field(pic, d.grantdata, ok);
  };
  el.querySelectorAll('[data-d]').forEach((b) => { b.onclick = () => show(Math.min(max, Math.max(1, n + Number(b.dataset.d)))); });
  $('form', el).onsubmit = (e) => { e.preventDefault(); const k = X.clean(inp.value); show(/^\d+$/.test(k) ? Number(k) : NaN); };
  inp.onchange = () => $('form', el).requestSubmit();
  show(Math.min(max, first), true);
}

// ------------------------------------------------------------------ Wechseln
function where() {
  const seg = location.pathname.slice(BASE.length).split('/').filter(Boolean).map((s) => { try { return decodeURIComponent(s); } catch { return s; } });
  const n = Object.keys(NETS).find((k) => NETS[k].path === `/${seg[0]}`);
  if (n) seg.shift();
  return { net: n || 'ltc', page: seg[0] || 'home', arg: seg[1] || '', q: Object.fromEntries(new URLSearchParams(location.search)) };
}
/** Von jeder Einzelseite gibt es auf der anderen Kette nur ihre Liste (common.js sameOn) */
const LIST_OF = { token: 'tokens', tx: 'txs', block: 'txs' };
/** `seek`: die Suche, die geradewegs hierher gefuehrt hat; sie steht weiter im Feld und kommt beim Wechsel der Kette mit */
function go(to, replace, seek) {
  history[replace ? 'replaceState' : 'pushState'](seek ? { seek } : null, '', to);
  draw();
}
async function draw(quiet) {
  const at = where(), my = ++turn, still = () => my === turn, seek = history.state?.seek || '';
  net = at.net;
  if (!quiet) {
    $('#chainname').textContent = NETS[net].name;
    $('.brand').href = url('');
    X.foot('omni', net);
    $('#nets').innerHTML = Object.entries(NETS).map(([k, n]) => `<a class="${k === net ? 'on' : ''}" href="${BASE}${n.path}/${k === net ? '' : esc(X.sameOn(k, at, LIST_OF, seek))}"${k === net ? ' aria-current="true"' : ''}>${n.unit}</a>`).join('');
    $('#nav').innerHTML = [['home', '', 'Overview'], ['txs', 'txs', 'Transactions'], ['tokens', 'tokens', 'Tokens'], ['dex', 'dex', 'DEx']].map(([k, p, t]) => a(p, t, k === at.page || (k === 'tokens' && at.page === 'token') ? 'on' : '')).join('');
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
    document.title = 'Omni Explorer';
    main.innerHTML = box('Nothing to show', `<p>${esc(err.message)}</p>`);
    window.scrollTo(0, 0);
    return;
  }
  document.title = v.title ? `${v.title} · Omni Explorer` : 'Omni Explorer';
  $('#tip').textContent = `${NETS[net].name} block ${group(state.tip)}`;
  main.innerHTML = (state.filling ? `<p class="warn">The list of transactions is still being built (block ${group(state.filling.done)} of ${group(state.filling.tip)}). Until then, some are missing here.</p>` : '') + v.html;
  main.classList.remove('busy');
  if (!quiet) window.scrollTo(0, 0);
  v.ready?.(still);
  if (v.live) again(still);
}
/** Was sich von selbst aendert (Start, Wartendes), alle 30 s neu, nur wenn jemand hinschaut */
function again(still, wait = 30000) {
  clearTimeout(draw.timer);
  draw.timer = setTimeout(function next() { if (!still()) return; if (document.hidden) draw.timer = setTimeout(next, 5000); else draw(true); }, wait);
}
document.addEventListener('click', (e) => {
  const l = e.target.closest?.('a[href]');
  if (!l || e.defaultPrevented || e.button || e.ctrlKey || e.metaKey || e.shiftKey || e.altKey || l.target) return;
  const u = new URL(l.href);
  if (u.origin !== location.origin || !(u.pathname === BASE || u.pathname.startsWith(`${BASE}/`))) return;
  e.preventDefault();
  go(u.pathname + u.search);
});
window.addEventListener('popstate', () => draw());
$('#search').onsubmit = (e) => { e.preventDefault(); const s = X.clean($('#q').value, true); if (s) { $('#q').blur(); go(url(`search?${new URLSearchParams({ q: s })}`)); } };
back($('#arcade'));
draw();
