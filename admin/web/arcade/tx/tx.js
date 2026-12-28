// Eine Transaktion ansehen: /tx/#<Kette>/<txid> (Website-Plan Paket 5, Nutzer 2026-12-28). Ohne Anmeldung, in einem eigenen Tab, fuer jede
// Kette dieser Arcade. Welche gemeint ist, steht hinter dem # und geht nur in die Frage an die eigene Box (/r/explorer/tx). Nur lesen; was
// von der Kette kommt, geht ausschliesslich durch esc() in die Seite. Solange sie wartet, fragt die Seite von selbst nach.
import { back } from '../back.js?v=1';

const $ = (s) => document.querySelector(s), main = $('#tx');
const esc = (v) => String(v ?? '').replace(/[&<>"'`]/g, (c) => `&#${c.charCodeAt(0)};`);
const NAMES = { kot: 'Kotia', ltctest: 'Litecoin Testnet', btctest: 'Bitcoin Testnet', ltc: 'Litecoin', btc: 'Bitcoin', test: 'Pepecoin Testnet', arctest: 'ARCADE Testnet', doge: 'Dogecoin', main: 'Pepecoin', dgb: 'DigiByte' };
// Litecoin laesst sich zusaetzlich bei einem Fremden nachsehen
const ALSO = { ltc: 'https://litecoinspace.org/tx/', ltctest: 'https://litecoinspace.org/testnet/tx/' };
const FEW = 20;   // so viele Zeilen je Seite stehen offen da
const coins = (s) => (Number(s || 0) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 });
const n = (v) => Number(v).toLocaleString('en-US');
const many = (k, what) => `${n(k)} ${what}${k === 1 ? '' : 's'}`;
const tag = (t, cls = '') => `<span class="tag ${cls}">${esc(t)}</span>`;
const kv = (rows) => `<div class="kv">${rows.filter(([, v]) => v).map(([k, v]) => `<b>${k}</b><span>${v}</span>`).join('')}</div>`;
const sum = (list) => (list.some((x) => x.value == null) ? null : list.reduce((a, x) => a + x.value, 0));

let at = '', last = null, gone = '', turn = 0, timer = 0, all = false;   // last: die letzte Antwort; gone: warum es gerade keine neue gibt
const asked = () => { const m = /^#([a-z]{2,12})\/([0-9a-f]{64})$/i.exec(location.hash); return m && { chain: m[1].toLowerCase(), txid: m[2].toLowerCase() }; };

async function load() {
  const my = ++turn, q = asked();
  clearTimeout(timer);
  if (!q) { at = ''; last = null; return put(card('No transaction', '<p class="muted">Open this page from a coin or a payment in your wallet.</p>')); }
  const key = `${q.chain} ${q.txid}`;
  if (key !== at) { at = key; last = null; gone = ''; all = false; put('<p class="muted">Loading …</p>'); }
  let r = null;
  try { r = await (await fetch(`/r/explorer/tx?args=${encodeURIComponent(JSON.stringify(q))}`, { signal: AbortSignal.timeout(20000) })).json(); } catch { /* unten */ }
  if (my !== turn) return;
  if (r?.ok) { last = r.result; gone = ''; }
  else gone = !r ? 'No answer right now. This page tries again by itself.' : String(r.error || 'That did not work.');
  draw(q);
  // wartet sie, oder liegt sie erst seit Kurzem im Block, oefter nachsehen
  timer = setTimeout(() => { if (!document.hidden) load(); }, last?.confirmations >= 6 ? 60e3 : 15e3);
}
function put(html) {
  if (main._html === html) return;
  const open = !!main.querySelector('details')?.open;   // wer die Details offen hat, behaelt sie
  main.innerHTML = main._html = html;
  if (open && main.querySelector('details')) main.querySelector('details').open = true;
  const copy = $('#copy');
  if (copy) copy.onclick = async () => { try { await navigator.clipboard.writeText(asked().txid); copy.textContent = 'Copied'; } catch { copy.textContent = 'Please select it by hand'; } setTimeout(() => { copy.textContent = 'Copy'; }, 2000); };
  if ($('#all')) $('#all').onclick = () => { all = true; draw(asked()); };
}
const card = (title, body) => `<section class="panel"><div class="box"><h2>${title}</h2>${body}</div></section>`;
const idRow = (q) => `<div class="txid"><span class="mono small">${esc(q.txid)}</span><button type="button" class="alt sm" id="copy">Copy</button></div>`;
const also = (q) => (ALSO[q.chain] ? `<p class="small"><a href="${ALSO[q.chain]}${q.txid}" target="_blank" rel="noopener noreferrer">See it on litecoinspace.org too</a></p>` : '');

function when(secs) {
  if (!secs) return '';
  const d = new Date(secs * 1000), s = (Date.now() - d) / 1000;
  const near = s < 60 ? 'just now' : s < 3600 ? `${Math.floor(s / 60)} min ago` : s < 86400 ? `${Math.floor(s / 3600)} h ago` : '';
  return `${d.toLocaleDateString('en-GB', { day: 'numeric', month: 'short', year: 'numeric' })}, ${d.toLocaleTimeString('en-GB', { hour: '2-digit', minute: '2-digit' })}${near ? ` · ${near}` : ''}`;
}

function draw(q) {
  const t = last, name = NAMES[q.chain] || t?.name || q.chain;
  if (!t) {
    const none = /^no transaction/i.test(gone), odd = / is not a chain /.test(gone);
    return put(card(none ? 'Not found' : odd ? 'No transaction' : 'One moment', `${none ? `<p>${esc(name)} does not know this transaction. It may still be on its way to this arcade, or it was never sent.</p>` : `<p class="msg wait">${esc(gone.charAt(0).toUpperCase() + gone.slice(1))}</p>`}${idRow(q)}${also(q)}`));
  }
  const unit = `<span class="unit">${esc(t.unit)}</span>`, wait = t.height == null, lost = wait && /^no transaction/i.test(gone);
  const state = lost ? tag('no longer waiting', 'warnt') : wait ? tag('waiting for its block', 'wait') : tag(many(t.confirmations, 'confirmation'), 'ok');
  if (t.private) return put(card(`Private payment ${state}`, `<p>MWEB to MWEB: who paid whom and how much is visible only to the two of them.</p>${kv([['Chain', esc(name)], ['Seen', esc(when(t.seen))]])}${idRow(q)}${also(q)}`));
  const from = new Set(t.inputs.map((i) => i.address).filter(Boolean)), pool = t.inputs.some((i) => i.mweb === 'pool');
  const back = (o) => !t.coinbase && !t.staked && !!o.address && from.has(o.address);
  // gross steht, was wirklich den Besitzer gewechselt hat; geht alles an dieselbe Adresse zurueck, ist es das Ganze
  const paid = t.outputs.filter((o) => !back(o) && !o.op_return && o.mweb !== 'pool'), moved = paid.length ? paid : t.outputs;
  const big = t.staked && t.reward != null ? t.reward : sum(moved) ?? 0;
  const first = t.coinbase && !sum(t.outputs);   // Kotia: der Lohn eines gestakten Blocks steht in seiner zweiten Transaktion
  const title = first ? 'Start of a block' : t.coinbase ? 'Mined' : t.staked ? 'Staked' : pool ? 'MWEB, all payments of this block' : 'Payment';
  const fee = t.fee == null ? '' : `${coins(t.fee)} ${esc(t.unit)} <span class="muted">for ${n(t.size)} bytes</span>`;
  put(`${card(`${title} ${state}`, `${first ? '<p class="muted">Every block begins with such a transaction. This one carries no coins.</p>' : `<p class="big">${coins(big)} ${unit}</p>`}${t.staked ? '<p class="muted small">The reward for staking. The staked coins themselves go back to their owner.</p>' : ''}
    ${gone && !lost ? `<p class="msg wait small">${esc(gone)}</p>` : lost ? '<p class="msg wait small">The network does not know it any more: it was dropped or replaced by another one. Its coins are free again.</p>' : ''}
    ${kv([['Chain', esc(name)], wait ? ['Seen', esc(when(t.seen))] : ['Time', esc(when(t.time))], ['Block', wait ? '' : n(t.height)], ['Fee', fee]])}${idRow(q)}${also(q)}`)}
    <section class="panel"><div class="sides"><div class="box"><h2>From</h2>${fromList(t)}</div><div class="box"><h2>To</h2>${toList(t, back)}</div></div>
    ${!all && (t.inputs.length > FEW || t.outputs.length > FEW) ? '<div class="row"><button type="button" class="alt sm" id="all">Show all</button></div>' : ''}${details(q, t)}</section>`);
}
const line = (who, value, unit, note = '') => `<div class="li"><div><span class="mono small">${who}</span>${note ? `<div class="muted small">${note}</div>` : ''}</div><div class="amt">${value == null ? '' : `${coins(value)} <small>${esc(unit)}</small>`}</div></div>`;
/** Woher: je Adresse eine Zeile, auch wenn sie mit hundert Coins bezahlt */
function fromList(t) {
  if (t.coinbase) return `<p class="muted">${sum(t.outputs) ? 'New coins, made with this block.' : 'Nobody.'}</p>`;
  const by = new Map();
  for (const i of t.inputs) { const k = i.mweb ? 'MWEB' : i.address || 'Unknown address'; by.set(k, [...(by.get(k) || []), i]); }
  const rows = [...by].map(([who, list]) => line(esc(who), sum(list), t.unit, list.length > 1 ? many(list.length, 'coin') : ''));
  return `<div class="list">${(all ? rows : rows.slice(0, FEW)).join('')}</div>`;
}
/** Wohin: jeder Ausgang, das Wechselgeld als solches */
function toList(t, back) {
  const rows = t.outputs.filter((o) => o.value || o.address || o.op_return || o.mweb).map((o) => (o.op_return ? line('Data', o.value || null, t.unit, 'readable by everyone')
    : o.mweb ? line('MWEB', o.value, t.unit, o.mweb === 'in' ? 'private from here on' : 'the shared pool of everyone')
      : line(esc(o.address || 'Other script'), o.value, t.unit, [back(o) ? 'back to the sender' : '', o.spent_by ? 'spent since' : ''].filter(Boolean).join(' · '))));
  return rows.length ? `<div class="list">${(all ? rows : rows.slice(0, FEW)).join('')}</div>` : '<p class="muted">Nobody.</p>';
}
/** Das Technische: jeder Coin mit der Transaktion, aus der er kam oder in die er ging */
function details(q, t) {
  const to = (id, text) => `<a class="mono" href="#${q.chain}/${esc(id)}">${esc(text)}</a>`, few = (list) => (all ? list : list.slice(0, FEW));
  const ins = t.coinbase ? '' : few(t.inputs).map((i) => `<p class="small">${to(i.txid, `${i.txid}:${i.vout}`)}${i.value == null ? '' : ` <span class="muted">${coins(i.value)} ${esc(t.unit)}</span>`}</p>`).join('');
  const outs = few(t.outputs.filter((o) => o.spent_by?.txid)).map((o) => `<p class="small">Output ${o.vout} ${to(o.spent_by.txid, o.spent_by.txid)}</p>`).join('');
  return `<details class="askd"><summary>Details</summary>${kv([['Size', `${n(t.size)} bytes`], ['Replaceable', t.height == null ? (t.rbf ? 'yes, its sender can still replace it' : 'no') : '']])}${ins ? `<h3>Coins it spent</h3>${ins}` : ''}${outs ? `<h3>Where its coins went</h3>${outs}` : ''}</details>`;
}

back($('#back'));
window.addEventListener('hashchange', load);
document.addEventListener('visibilitychange', () => { if (!document.hidden) load(); });
load();
