// MoonBrix: Token, NFTs und DEX im Wallet (Plan /state/log/moonbrix-offen-plan-2026-12-25.md, Nutzer "Ja, so bauen").
// Mengen sind im Protokoll immer die kleinste Einheit: teilbar 1 = 0,00000001, unteilbar 1 = 1. Hier wird mit BigInt
// gerechnet, angezeigt mit Kommastellen.
// DEX wie OmniLite, ohne gesperrte Coins und ohne Exodus: anbieten (31), annehmen (33), bezahlen (34). Drei Bestaende:
// frei, angeboten, reserviert. Bezahlt wird immer genau der volle Preis der Annahme, ganz oder gar nicht.
//
// Halten, senden, handeln: der offene Account (H.myAddr, H.send). Eine IP hat nur Account 1 (H.mainAddr): dort entstehen neue Token und NFTs.
import * as MB from './moonbrix.js?v=6';
import * as TD from './tokdata.js?v=2';
import * as KIT from './kit.js?v=2';

let X = null, H = null;
/** `h`: die Helfer aus mbtools.js (Kette, Lesen, Senden, Felder) */
export function setup(ctx, h) { X = ctx; H = h; }
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { opened.clear(); pages.clear(); watching.clear(); }
/** Was auf dieser Kette gerade aufgeschlagen ist: Property, NFT ("ART 3") und was zuletzt von ihm gezeichnet wurde, der Filter
 *  der Boerse und das Angebot im Kaufkasten. Jede Kette hat ihres: ein Angebot der einen gibt es auf der anderen nicht */
const opened = new Map();
const here = () => { const n = H.net(); if (!opened.has(n)) opened.set(n, { prop: '', nft: '', drawn: '', tic: '', buy: null }); return opened.get(n); };

export const KINDS = [[0, 'fixed, indivisible'], [1, 'managed, indivisible'], [2, 'fixed, divisible'], [3, 'managed, divisible'], [4, 'NFT']];
const kindName = (k) => KINDS.find((x) => x[0] === k)?.[1] || '';
const NFT = 4, WINDOW = 42, PAGE = 50;
const e = (s) => X.esc(s);
const TICKER = /^[A-Z0-9]{3,5}$/;
const short = (a) => `${String(a).slice(0, 10)}…${String(a).slice(-6)}`;
const xt = (t, html) => H.xa(`token/${t}`, html), xw = (a, html) => H.xa(`address/${a}`, html);   // in den Explorer
const at = (box, sel) => box.querySelector(sel);
const ids = (f, t) => (Number(f) === Number(t) ? `#${f}` : `#${f}–#${t}`);
const price = (v) => `${MB.amount(v, 8)} ${H.unit()}`;
const table = (heads, rows) => `<div class="mbscroll"><table class="tbl"><tr>${heads.map((h) => `<th>${h}</th>`).join('')}</tr>${rows.join('')}</table></div>`;
const what = (o) => (o.from != null ? `${o.ticker} ${ids(o.from, o.to)}` : `${MB.amount(o.amount, o.decimals)} ${o.ticker}`);
const guard = (box, f) => async () => { try { await H.busy(f); } catch (err) { X.msg(box, err.message); } };
/** Unter Mengenfeldern steht, was die Seite liest (B10) */
const reads = (box, id, unit) => KIT.numLine(at(box, `#${id}`), unit);
/** Die eigenen anderen Accounts als Empfaenger anbieten: ein Klick setzt die Adresse ein */
const ownTo = (box, chips, input) => X.own(at(box, chips), at(box, input), H.net(), H.kot() ? 'legacy' : 'native');

/** Preis je ganzem Token als Text ("≈" wenn gerundet) */
function each(o) {
  const n = BigInt(o.price) * 10n ** BigInt(o.decimals), a = BigInt(o.amount);
  return `${n % a ? '≈ ' : ''}${price(n / a)}`;
}
function sats(v) {
  const n = Number(v);
  if (!Number.isSafeInteger(n)) throw new Error('This price is too large for one payment.');
  return n;
}

/** Was nur der Besitzer der IP darf (anlegen, minten, issuer): immer Account 1, auch wenn ein anderer offen ist */
const byOne = () => ({ by: X.acct() });
const goesToOne = () => (X.pot().n ? '<p class="muted small">New ones arrive on Account 1: it holds the IP. From there you can send them to any account.</p>' : '');
/** Die Properties auf den eigenen IPs: nur ihr Besitzer mintet und setzt issuer */
async function myProps(mine) {
  const l = await Promise.all((mine?.ips || []).map((x) => H.mb('mb_ip', [x.tld, x.ip]).catch(() => null)));
  return (await Promise.all(l.flatMap((x) => x?.properties || []).map((t) => H.mb('mb_property', [t]).catch(() => null)))).filter(Boolean);
}

// ------------------------------------------------------------------ Token
export async function tokens(v, act, quiet) {
  const me = H.myAddr();
  const [bal, mine] = await Promise.all([H.mb('mb_balances', [me]), H.mb('mb_owner', [H.mainAddr()])]);
  const own = (bal || []).filter((b) => b.kind !== NFT), props = await myProps(mine);
  v.innerHTML = `<h2>Your tokens</h2>${own.length ? table(['Ticker', 'Name', 'Free', 'On the DEX', 'Reserved'], own.map((b) => `<tr><td><b>${xt(b.ticker, e(b.ticker))}</b></td><td>${e(b.name)}</td>
      ${['free', 'offered', 'reserved'].map((k) => `<td>${e(MB.amount(b[k], b.decimals))}</td>`).join('')}</tr>`)) : '<p class="muted">No tokens on this account.</p>'}
    <p class="muted small">Free: yours to use. On the DEX: offered for sale. Reserved: a buyer took them and has yet to pay. Only free tokens can be sent.</p>
    <h2>All tokens <span class="hx">${e(H.name())}</span></h2><div id="mball"></div><div id="mbprop"></div>`;
  const list = allTokens(at(v, '#mball'), at(v, '#mbprop'), quiet);
  list.catch((err) => X.msg(v, err.message));

  const ips = (mine?.ips || []).map((x) => `<option value="${e(x.tld)} ${e(x.ip)}">${e(x.name ? `${x.name}.${x.tld}` : `${x.ip}.${x.tld}`)}</option>`).join('');
  const free = own.filter((b) => b.free !== '0'), mints = props.filter((p) => p.kind === 1 || p.kind === 3);
  const opt = (l, f) => l.map((x) => `<option value="${e(x.ticker)}">${e(f(x))}</option>`).join('');
  act.innerHTML = `<div class="box" id="mbk1"><h2>Send tokens</h2>${free.length ? `<label for="kt">Token</label><select id="kt">${opt(free, (b) => `${b.ticker} – ${MB.amount(b.free, b.decimals)} free`)}</select>
      ${H.field('ka', 'Amount', 'inputmode="decimal"')}${H.field('kto', 'To (name.tld or address)')}<div class="chips own" id="kown"></div>${H.btn('kgo', 'Send')}` : '<p class="muted">Nothing free to send.</p>'}</div>
    <div class="box" id="mbk2"><h2>Create a property</h2>${ips ? `<label for="ci">On your IP</label><select id="ci">${ips}</select>
      <label for="ck">Kind</label><select id="ck">${KINDS.map(([k, t]) => `<option value="${k}">${e(t)}</option>`).join('')}</select>
      ${H.field('cn', 'Name')}${H.field('ct', 'Ticker (3–5 capitals or digits)', 'maxlength="5"')}<div id="csw">${H.field('cs', 'Amount', 'inputmode="decimal"')}</div>${H.btn('cgo', 'Create', 'alt')}
      <p class="muted small">Divisible tokens have 8 places after the point. Name and ticker exist only once on this chain.</p>${goesToOne()}` : '<p class="muted">You need an IP first (tab Names).</p>'}</div>
    ${mints.length ? `<div class="box" id="mbk3"><h2>Mint</h2><label for="mt">Your managed token</label><select id="mt">${opt(mints, (p) => `${p.ticker} – ${p.name}`)}</select>
      ${H.field('ma', 'Amount', 'inputmode="decimal"')}${H.btn('mgo', 'Mint', 'alt')}${goesToOne()}</div>` : ''}`;
  if (free.length) {
    const box = at(act, '#mbk1');
    at(act, '#kgo').onclick = guard(box, async () => {
      const b = free.find((x) => x.ticker === H.val(box, 'kt')), n = MB.units(H.val(box, 'ka'), b.decimals);
      if (n > BigInt(b.free)) throw new Error(`You have ${MB.amount(b.free, b.decimals)} ${b.ticker} free.`);
      const to = await H.target(H.val(box, 'kto'));
      await H.send(box, { cmd: 'tokenSend', ticker: b.ticker, amount: n, to: await H.toScript(to) }, `Send ${MB.amount(n, b.decimals)} ${b.ticker}?`, [['To', to]]);
    });
    reads(box, 'ka', () => H.val(box, 'kt'));
    ownTo(box, '#kown', '#kto');
  }
  if (ips) {
    const box = at(act, '#mbk2'), kind = () => Number(H.val(box, 'ck')), fixed = () => kind() === 0 || kind() === 2;
    at(act, '#ck').onchange = () => at(act, '#csw').classList.toggle('hidden', !fixed());
    at(act, '#cgo').onclick = guard(box, async () => {
      const [tld, ip] = H.val(box, 'ci').split(' '), name = H.val(box, 'cn'), ticker = H.val(box, 'ct').toUpperCase(), dec = kind() === 2 ? 8 : 0;
      if (!TICKER.test(ticker)) throw new Error('The ticker has 3–5 capital letters or digits.');
      if (!name) throw new Error('The property needs a name.');
      if (await H.mb('mb_property', [ticker])) throw new Error(`The ticker ${ticker} is taken.`);
      const supply = fixed() ? MB.units(H.val(box, 'cs'), dec) : undefined;
      await H.send(box, { cmd: 'propCreate', tld, ip, kind: kind(), name, ticker, supply }, `Create ${ticker}?`,
        [['On', `${ip}.${tld}`], ['Kind', kindName(kind())], ['Name', name], ...(supply ? [['Amount', MB.amount(supply, dec)]] : [])], byOne());
    });
    reads(box, 'cs', () => H.val(box, 'ct').toUpperCase());
  }
  if (mints.length) {
    const box = at(act, '#mbk3');
    at(act, '#mgo').onclick = guard(box, async () => {
      const p = mints.find((x) => x.ticker === H.val(box, 'mt')), n = MB.units(H.val(box, 'ma'), p.decimals);
      await H.send(box, { cmd: 'mint', ticker: p.ticker, amount: n }, `Mint ${MB.amount(n, p.decimals)} ${p.ticker}?`, [['Token', p.name]], byOne());
    });
    reads(box, 'ma', () => H.val(box, 'mt'));
  }
  if (quiet) await list;   // getauscht wird erst, wenn alles da ist
}

const pages = new Map();   // Liste -> so viele Seiten sind aufgeklappt; beim Auffrischen wieder so viele
/** Eine Liste, die seitenweise waechst: `load(letzter)` -> Zeilen, `draw(alle)` -> HTML */
async function paged(key, el, load, draw, after) {
  const all = [], name = `${H.net()} ${key}`;
  const more = async () => {
    const l = await load(all[all.length - 1]);
    if (!el.isConnected) return;
    all.push(...l);
    el.innerHTML = draw(all) + (l.length >= PAGE ? H.btn('more', 'More', 'alt') : '');
    after?.(el, all);
    const b = at(el, '#more');
    if (b) b.onclick = () => { b.disabled = true; pages.set(name, (pages.get(name) || 1) + 1); more().catch((err) => X.msg(el, err.message)); };
  };
  el.innerHTML = '<p class="muted">Loading …</p>';
  for (let n = pages.get(name) || 1; n > 0; n--) { await more(); if (!at(el, '#more')) break; }
}

async function allTokens(el, detail, quiet) {
  const s = here();
  let open = null;
  await paged('all', el, (last) => H.mb('mb_properties', [last?.ticker ?? null, PAGE]),
    (l) => (l.length ? table(['Ticker', 'Name', 'Kind', 'Total'], l.map((p) => `<tr class="olink" data-p="${e(p.ticker)}"><td><b>${e(p.ticker)}</b></td><td>${e(p.name)}</td><td class="small">${e(kindName(p.kind))}</td><td>${e(MB.amount(p.total, p.decimals))}</td></tr>`))
      : '<p class="muted">No token on this chain yet.</p>'),
    (_, l) => el.querySelectorAll('[data-p]').forEach((r) => { r.onclick = () => propCard(detail, l.find((p) => p.ticker === r.dataset.p)).catch((err) => X.msg(detail, err.message)); open ||= l.find((p) => p.ticker === s.prop); }));
  if (open) await propCard(detail, open, true);
}

async function propCard(el, p, quiet) {
  here().prop = p.ticker;
  el.innerHTML = `<h2>${xt(p.ticker, e(p.ticker))} <span class="hx">${e(p.name)}</span></h2><div class="kv"><b>Kind</b><span>${e(kindName(p.kind))}</span><b>${p.kind === NFT ? 'Minted' : 'Total'}</b><span>${e(MB.amount(p.total, p.decimals))}</span>
    <b>On</b><span class="mono">${H.xa(`ip/${p.ip}.${p.tld}`, `${e(p.ip)}.${e(p.tld)}`)}</span><b>Owner</b><span class="mono brk">${p.owner ? xw(p.owner, e(p.owner)) : '–'}</span><b>Created</b><span>block ${e(p.h)}</span></div><h3>Holders</h3><div class="mbh"></div>`;
  if (!quiet) el.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  const me = H.myAddr();
  await paged(`holders ${p.ticker}`, at(el, '.mbh'), (last) => H.mb('mb_holders', [p.ticker, last?.address ?? null, PAGE]),
    (l) => (l.length ? table(['Address', 'Free', 'On the DEX', 'Reserved'], l.map((x) => `<tr><td class="mono small">${xw(x.address, e(x.address))}${x.address === me ? ' (you)' : ''}</td>${['free', 'offered', 'reserved'].map((k) => `<td>${e(MB.amount(x[k], p.decimals))}</td>`).join('')}</tr>`))
      : '<p class="muted">Nobody holds any.</p>'));
}

// ------------------------------------------------------------------ NFTs
/** Alle eigenen Ranges (seitenweise geholt) */
async function myRanges(me) {
  const out = [];
  for (;;) {
    const last = out[out.length - 1];
    const l = await H.mb('mb_nfts', [me, null, last ? [last.ticker, last.from] : null, 500]);
    out.push(...l);
    if (l.length < 500 || out.length >= 5000) return out;
  }
}
/** Was unsere Seite in ein Datenfeld schreibt: eine Inscription-ID, die es gibt, oder nichts. Das Protokoll selbst nimmt
 *  jeden Text (Nutzer 2026-12-25) */
async function fieldText(raw) {
  const t = String(raw || '').trim().toLowerCase();
  if (!t) return '';
  if (!/^[0-9a-f]{64}(i\d{1,6})?$/.test(t)) throw new Error('This field takes an inscription id, or stays empty.');
  if (t.length === 64 && await H.mb('mb_inscription', [t, false])) return t;
  if (!H.kot() && H.net() !== 'btc') {
    try { await X.api('/api/ord/content', { chain: H.net(), id: t.length === 64 ? `${t}i0` : t }); return t.length === 64 ? `${t}i0` : t; } catch { /* unten */ }
  }
  throw new Error(`There is no such inscription on ${H.name()}.`);
}

/** Ein Datenfeld zeigen: MoonBrix-Inscription, sonst wie bei Omni (tokdata.js), sonst der Text */
async function showField(el, raw) {
  if (!raw) { el.innerHTML = '<span class="muted">empty</span>'; return; }
  if (/^[0-9a-f]{64}$/i.test(raw.trim()) && await H.showInscription(el, raw.trim().toLowerCase())) return;
  if (!H.kot() && H.net() !== 'btc' && await TD.view(el, raw)) return;
  el.innerHTML = `<span class="brk">${e(raw)}</span>`;
}

async function nftCard(el, ticker, id, quiet) {
  const s = here(), name = `${ticker} ${id}`;
  s.nft = name;
  if (!quiet) el.innerHTML = '<p class="muted">Loading …</p>';
  const n = await H.mb('mb_nft', [ticker, Number(id)]);
  if (s.nft !== name || !el.isConnected) return;
  const key = `${name} ${JSON.stringify(n)}`;
  el.dataset.keep = key;
  if (quiet && key === s.drawn) return;   // unveraendert: das gezeigte zieht mit um (Bild und Film laden nicht neu)
  s.drawn = key;
  if (!n) { el.innerHTML = `<p class="msg err">There is no ${e(ticker)} #${e(id)}.</p>`; return; }
  const me = H.myAddr(), state = { free: '', offered: 'offered on the DEX', reserved: 'sold on the DEX, waiting for the payment' }[n.state];
  el.innerHTML = `<h2>${H.xa(`nft/${ticker}/${id}`, e(ticker))} <span class="hx">#${e(id)}</span></h2><div class="kv"><b>Held by</b><span class="mono brk">${xw(n.holder, e(n.holder))}${n.holder === me ? ' (you)' : ''}</span>${state ? `<b>State</b><span>${state}</span>` : ''}
    <b>Minted</b><span>block ${e(n.h)}</span></div>
    ${[['grant', 'Grant data', 'set at the mint, for ever'], ['issuer', 'Issuer data', 'set by the owner of the property'], ['holder', 'Holder data', 'set by whoever holds the NFT']].map(([k, t, who]) => `<h3>${t} <span class="muted small">${who}</span></h3><div data-f="${k}"></div>`).join('')}`;
  for (const k of ['grant', 'issuer', 'holder']) { const x = at(el, `[data-f="${k}"]`); showField(x, n.data[k]).catch((err) => { x.innerHTML = `<p class="msg err">${e(err.message)}</p>`; }); }
}

export async function nfts(v, act, quiet) {
  const me = H.myAddr();
  if (!H.kot() && H.net() !== 'btc') TD.setup({ api: X.api, esc: X.esc }, () => X.chain());
  const [ranges, mine] = await Promise.all([myRanges(me), H.mb('mb_owner', [H.mainAddr()])]);
  const props = (await myProps(mine)).filter((p) => p.kind === NFT), tics = [...new Set(ranges.map((r) => r.ticker))];
  v.innerHTML = `<h2>Your NFTs</h2>${tics.length ? tics.map((t) => `<p class="mbt"><b>${e(t)}</b></p><div class="chips">${ranges.filter((r) => r.ticker === t).map((r) => `<button type="button" data-n="${e(t)} ${e(r.from)}">${ids(r.from, r.to)}${r.state === 'free' ? '' : r.state === 'offered' ? ' · on the DEX' : ' · reserved'}</button>`).join('')}</div>`).join('')
    : '<p class="muted">No NFTs on this account.</p>'}
    <div class="inrow"><input id="nq" autocomplete="off" spellcheck="false" placeholder="look at one, e.g. ART 3"><button type="button" class="alt" id="nqgo">Show</button></div><div id="nftone"></div>`;
  const one = at(v, '#nftone'), nq = at(v, '#nq');
  const show = (t, i) => { nq.value = `${t} ${i}`; nftCard(one, t, i).catch((err) => X.msg(one, err.message)); };
  v.querySelectorAll('[data-n]').forEach((b) => { b.onclick = () => show(...b.dataset.n.split(' ')); });
  const ask = () => { const m = /^([a-z0-9]{3,5})[\s#]+(\d{1,15})$/i.exec(nq.value.trim()); if (!m) { one.innerHTML = '<p class="msg err">Write the ticker and the number, e.g. ART 3</p>'; return; } show(m[1].toUpperCase(), Number(m[2])); };
  at(v, '#nqgo').onclick = ask;
  nq.onkeydown = (ev) => { if (ev.key === 'Enter') ask(); };
  const last = here().nft, [t0, i0] = last ? last.split(' ') : tics.length ? [ranges[0].ticker, ranges[0].from] : [];   // das zuletzt gezeigte, sonst das erste eigene
  if (t0 && !quiet) show(t0, i0);

  const free = ranges.filter((r) => r.state === 'free'), hint = '<p class="muted small">An inscription id. The tab Files gives you one: inscribe the picture there first.</p>';
  const rows = free.map((r) => `<option value="${e(r.ticker)} ${e(r.from)}">${e(r.ticker)} ${ids(r.from, r.to)}</option>`).join('');
  const range = (box, id) => free.find((r) => `${r.ticker} ${r.from}` === H.val(box, id));
  act.innerHTML = `${props.length ? `<div class="box" id="mbm1"><h2>Mint an NFT</h2><label for="nm">Your NFT property</label><select id="nm">${props.map((p) => `<option value="${e(p.ticker)}">${e(p.ticker)} – ${e(p.name)} (next: #${e(Number(p.total) + 1)})</option>`).join('')}</select>
      ${H.field('ng', 'Grant data (optional, stays for ever)')}${hint}${H.btn('nmgo', 'Mint')}${goesToOne()}</div>
      <div class="box" id="mbm2"><h2>Issuer data</h2><label for="nis">Your NFT property</label><select id="nis">${props.map((p) => `<option value="${e(p.ticker)}">${e(p.ticker)}</option>`).join('')}</select>
      ${H.field('nii', 'NFT number', 'inputmode="numeric"')}${H.field('nit', 'Inscription id (empty = clear the field)')}${H.btn('nigo', 'Set', 'alt')}</div>`
    : '<div class="box"><h2>Mint an NFT</h2><p class="muted">Create a property of the kind NFT first (tab Tokens).</p></div>'}
    ${free.length ? `<div class="box" id="mbm3"><h2>Send NFTs</h2><label for="ns">From</label><select id="ns">${rows}</select>
      <div class="row2">${H.field('nsa', 'First number', 'inputmode="numeric"')}${H.field('nsb', 'Last number', 'inputmode="numeric"')}</div>${H.field('nst', 'To (name.tld or address)')}<div class="chips own" id="nown"></div>${H.btn('nsgo', 'Send')}</div>
      <div class="box" id="mbm4"><h2>Holder data</h2><label for="nh">From</label><select id="nh">${rows}</select>${H.field('nhi', 'NFT number', 'inputmode="numeric"')}${H.field('nht', 'Inscription id (empty = clear the field)')}${H.btn('nhgo', 'Set', 'alt')}</div>` : ''}`;
  const whole = (s, name) => { if (!/^\d{1,15}$/.test(s) || Number(s) < 1) throw new Error(`${name}: a whole number from 1.`); return Number(s); };
  const data = async (box, ticker, id, field, raw) => {
    const text = await fieldText(raw), name = field === 1 ? 'Issuer' : 'Holder';
    await H.send(box, { cmd: 'nftData', ticker, id, field, text }, `${text ? 'Set' : 'Clear'} the ${name.toLowerCase()} data of ${ticker} #${id}?`, [[name, text || '(empty)']], field === 1 ? byOne() : {});
  };
  if (props.length) {
    const b1 = at(act, '#mbm1'), b2 = at(act, '#mbm2');
    at(act, '#nmgo').onclick = guard(b1, async () => {
      const ticker = H.val(b1, 'nm'), grant = await fieldText(H.val(b1, 'ng'));
      await H.send(b1, { cmd: 'nftMint', ticker, grant }, `Mint one ${ticker}?`, [['Grant data', grant || '(empty)'], ['Goes to', X.pot().n ? 'your Account 1' : 'you']], byOne());
    });
    at(act, '#nigo').onclick = guard(b2, () => data(b2, H.val(b2, 'nis'), whole(H.val(b2, 'nii'), 'NFT number'), 1, H.val(b2, 'nit')));
  }
  if (free.length) {
    const b3 = at(act, '#mbm3'), b4 = at(act, '#mbm4'), pick = () => {
      const r = range(b3, 'ns');
      at(b3, '#nsa').value = r.from; at(b3, '#nsb').value = r.to;
    }, pickH = () => { at(b4, '#nhi').value = range(b4, 'nh').from; };
    at(b3, '#ns').onchange = pick; pick();
    ownTo(b3, '#nown', '#nst');
    at(b4, '#nh').onchange = pickH; pickH();
    at(act, '#nsgo').onclick = guard(b3, async () => {
      const [from, last, r] = rangeIn(b3, 'nsa', 'nsb', range(b3, 'ns')), to = await H.target(H.val(b3, 'nst'));
      await H.send(b3, { cmd: 'nftSend', ticker: r.ticker, from, last, to: await H.toScript(to) }, `Send ${r.ticker} ${ids(from, last)}?`, [['NFTs', String(last - from + 1)], ['To', to]]);
    });
    at(act, '#nhgo').onclick = guard(b4, () => {
      const r = range(b4, 'nh'), id = whole(H.val(b4, 'nhi'), 'NFT number');
      if (id < r.from || id > r.to) throw new Error(`#${id} is not in ${ids(r.from, r.to)}.`);
      return data(b4, r.ticker, id, 2, H.val(b4, 'nht'));
    });
  }
  function rangeIn(box, a, b, r) {
    const from = whole(H.val(box, a), 'First number'), last = whole(H.val(box, b), 'Last number');
    if (last < from || from < r.from || last > r.to) throw new Error(`Pick numbers inside ${ids(r.from, r.to)}: a range must be unbroken.`);
    return [from, last, r];
  }
  if (t0 && quiet) { nq.value = `${t0} ${i0}`; await nftCard(one, t0, i0, true); }
}

// ------------------------------------------------------------------ DEX
const redraw = () => H.redraw('dex');

// Annahmen, die schon bezahlt sind: eine zweite Zahlung waere verloren (LW1). Dieser Browser merkt es sich verschluesselt
// (kit.js marks, PCD4), und vor jeder Zahlung sieht die Box bei den wartenden Transaktionen nach (/api/paying): so weiss es
// auch ein zweites Geraet. Der Merker: {at, txid, sure}; sure false: beim Senden riss die Verbindung ab.
const paid = {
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
/** Wartet eine Zahlung fuer diese Annahme schon auf ihren Block? -> true / false; wirft, wenn der Knoten nicht antwortet */
async function waitsPaid(net, me, a) {
  const r = await X.api('/api/paying', { chain: net, from: me, to: a.seller, payload: MB.hex(MB.encode({ cmd: 'pay', accept: a.id })) });
  if (r.txid && paid.get(a.id)?.txid !== r.txid) paid.put(a.id, { txid: r.txid, sure: true });
  if (r.txid) return true;
  const m = paid.get(a.id);
  if (!m) return false;
  // gemerkt, aber sie wartet nirgends: steht sie im Block, ist die Annahme gleich weg. Kennt der Knoten sie sicher nicht, ging
  // sie nie hinaus (das Senden riss ab): dann darf bezahlt werden
  if (Date.now() - m.at < (m.txid ? 60e3 : 600e3)) return true;
  if (!m.txid) { paid.put(a.id, null); return false; }   // der Tab ging vor der Antwort zu, und nichts wartet
  const s = await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${m.txid}`);
  if (s.known || !s.sure) return true;
  paid.put(a.id, null);
  return false;
}
const watching = new Map();   // Annahme -> {net, me, text}: wartet auf ihren Block

/** Die offene Annahme und wie viele Bloecke noch zum Bezahlen bleiben */
async function owed(net, me, id) {
  const [t, st] = await Promise.all([H.on(net, 'mb_trades', [me]), H.on(net, 'mb_status')]);
  const a = t.buys.find((x) => x.id === id);
  return a ? { a, left: a.until - Math.max(t.height, st?.tip ?? 0) } : null;
}

/** Es ist noch das Wallet offen, das reserviert hat (D25). Bezahlt wird immer mit dem Account `by`, der reserviert hat, auch wenn gerade
 *  ein anderer gezeigt wird: die Kette nimmt nur die Zahlung des Kaeufers, jede andere waere verloren */
function sameBuyer(by) {
  if (X.acct()?.words !== by.words) throw new Error('Another wallet is open in this tab now – nothing paid. Open the wallet that reserved and press “Pay” in the tab DEX.');
}
/** Bezahlen: genau der volle Preis an den Verkaeufer, in einer Transaktion mit Befehl 34. `most`: hoechstens so viel (die
 *  automatische Zahlung zahlt nie mehr als bestaetigt); ohne `most` wird gefragt */
async function pay(box, net, by, id, most, fee = {}) {
  sameBuyer(by);
  const me = H.addrOn(net, by), auto = most != null, o = await owed(net, me, id);
  if (!o) throw new Error('This reservation is no longer open (paid, or its time is over) – nothing paid.');
  if (o.left < (auto ? 2 : 1)) throw new Error('Too few blocks are left: the payment could come too late and the coins would be lost – nothing paid.');
  if (await waitsPaid(net, me, o.a)) throw new Error('This reservation is already paid. The payment waits for its block.');
  const due = BigInt(o.a.price), dust = BigInt(await X.dustFor(net, o.a.seller)), value = due < dust ? dust : due;
  if (auto && value > most) throw new Error('The price is higher than the one you confirmed – nothing paid.');
  sameBuyer(by);
  paid.put(id, { txid: '', sure: false });   // vor dem Senden: lieber einmal zu wenig als zweimal
  let r = null;
  try {
    r = await H.sendOn(net, box, { cmd: 'pay', accept: id }, `Pay for ${what(o.a)}?`,
      [['To the seller', o.a.seller], ['Price', price(value)], ['Blocks left', String(o.left)]],
      { by, pay: [{ to: o.a.seller, value: sats(value) }], ask: !auto, fee, warn: o.left < 4 ? 'Few blocks are left. If the payment comes after the last one, the coins are gone and you get nothing.' : '' });
  } catch (err) {
    // keine klare Antwort: die Zahlung kann draussen sein, also kein zweiter Versuch, bis der Knoten sie sicher nicht kennt
    if (!err.unsure) { paid.put(id, null); throw err; }
    paid.put(id, { txid: err.txid || '', sure: false });
    throw Object.assign(new Error('It is not certain whether the payment went out, so this page will not send a second one. Look at your coins and your tokens after the next block.'), { unsure: true });
  }
  if (!r) { paid.put(id, null); return null; }
  paid.put(id, { txid: r, sure: true });
  return { txid: r, value };
}

/** Nach dem Annehmen: auf den Block warten, dann von selbst bezahlen (wie Omni seit 2026-12-17) */
async function autoPay(net, by, id, most, fee) {
  const me = H.addrOn(net, by), w = { net, me, text: 'waiting for its block, then this page pays by itself' };
  watching.set(id, w);
  const run = KIT.begin('Your purchase waits for its block, then this page pays by itself');
  const say = (text, kind) => { X.toast(text, kind); watching.delete(id); run(); redraw(); };
  const refused = H.refusal(net, id);
  await refused().catch(() => {});   // merkt sich, ab welchem Block er nachsehen muss
  let errors = 0;
  for (let n = 0; n < 960; n++) {
    await new Promise((r) => setTimeout(r, 15000));
    if (!X.acct()) { watching.delete(id); return run(); }
    try {
      sameBuyer(by);
      const why = await refused();
      if (why) return say(`The reservation was not taken: ${why}. Nothing paid.`, 'err');
      if (!await owed(net, me, id)) continue;
      const r = await pay(document.createElement('div'), net, by, id, most, fee);
      return say(r ? `Paid ${MB.amount(r.value, 8)} ${H.unitOn(net)} for your reservation. ${KIT.arrival(fee.rate, fee.level, 'It is yours')}` : 'Nothing paid. Press “Pay” in the tab DEX.', r ? 'ok' : 'err');
    } catch (err) {
      if (err.lost || err.status >= 500) continue;   // die Box oder der Knoten antwortet gerade nicht: weiter warten, die Frist steht oben
      const plain = /nothing paid|already paid|not certain/i.test(err.message);
      if (plain || ++errors >= 5) return say(plain ? err.message : `${err.message} Nothing paid. Press “Pay” in the tab DEX.`, 'err');
    }
  }
  say('Your reservation did not get into a block for 4 hours – nothing paid.', 'err');
}

export async function dex(v, act, quiet) {
  const me = H.myAddr(), by = X.pot(), net = H.net(), s = here();
  const [t, st, bal, ranges] = await Promise.all([H.mb('mb_trades', [me]), H.mb('mb_status'), H.mb('mb_balances', [me]), myRanges(me)]);
  const h = Math.max(t.height, st?.tip ?? 0), left = (a) => a.until - h;
  const leftText = (a) => (left(a) > 0 ? `${left(a)} blocks` : 'time is over');
  const waits = [...watching].filter(([id, w]) => w.net === net && w.me === me && !t.buys.some((a) => a.id === id));
  const done = await Promise.all(t.buys.map((a) => waitsPaid(net, me, a).catch(() => !!paid.get(a.id))));   // auch auf einem anderen Geraet bezahlt (LW1)
  v.innerHTML = `<h2>DEX <span class="hx">${e(H.name())}</span></h2>
    ${t.buys.length || waits.length ? `<h3>You are buying</h3>${table(['What', 'Price', 'To pay within', ''], [
      ...t.buys.map((a, i) => `<tr><td><b>${H.xa(`tx/${a.id}`, e(what(a)))}</b></td><td>${e(price(a.price))}</td><td>${leftText(a)}</td><td>${done[i] ? '<span class="muted small">paid, waiting for its block</span>' : watching.has(a.id) ? '<span class="muted small">this page pays by itself in a moment</span>' : `<button type="button" data-pay="${e(a.id)}" ${left(a) < 1 ? 'disabled' : ''}>Pay</button>`}</td></tr>`),
      ...waits.map(([, w]) => `<tr><td colspan="4" class="muted small">A reservation is ${e(w.text)}.</td></tr>`)])}` : ''}
    ${t.sells.length ? `<h3>Reserved by buyers</h3>${table(['What', 'Price', 'Paid within', 'Buyer'], t.sells.map((a) => `<tr><td><b>${H.xa(`tx/${a.id}`, e(what(a)))}</b></td><td>${e(price(a.price))}</td><td>${leftText(a)}</td><td class="mono small">${xw(a.buyer, e(short(a.buyer)))}</td></tr>`))}` : ''}
    ${t.offers.length ? `<h3>Your offers</h3>${table(['What', 'Left', 'Price for all', 'Each', ''], t.offers.map((o) => `<tr><td><b>${H.xa(`tx/${o.id}`, e(what(o)))}</b></td><td>${e(MB.amount(o.left, o.decimals))}</td><td>${e(price(o.price))}</td><td>${e(each(o))}</td><td><button type="button" class="alt" data-off="${e(o.id)}">Take back</button></td></tr>`))}` : ''}
    <h3>All offers</h3><div class="inrow"><input id="dq" autocomplete="off" spellcheck="false" maxlength="5" placeholder="ticker, empty = all" value="${e(s.tic)}"><button type="button" class="alt" id="dqgo">Show</button></div><div id="dexall"></div>`;
  const all = at(v, '#dexall'), dq = at(v, '#dq');
  const load = () => paged(`offers ${s.tic}`, all, (last) => H.mb('mb_offers', [s.tic || null, last?.id ?? null, PAGE]),
    (l) => (l.length ? table(['For sale', 'Left', 'Price for all', 'Each', 'Pay within', ''], l.map((o) => `<tr><td><b>${H.xa(`tx/${o.id}`, e(what(o)))}</b><br><span class="muted small">${e(o.name || '')}</span></td><td>${e(MB.amount(o.left, o.decimals))}</td><td>${e(price(o.price))}</td><td>${e(each(o))}</td><td>${e(o.window)} blocks</td>
        <td>${o.seller === me ? '<span class="muted small">yours</span>' : o.left === '0' ? '<span class="muted small">reserved</span>' : `<button type="button" data-buy="${e(o.id)}">Buy</button>`}</td></tr>`)) : '<p class="muted">Nothing for sale.</p>'),
    (_, l) => all.querySelectorAll('[data-buy]').forEach((b) => { b.onclick = () => buyBox(act, l.find((o) => o.id === b.dataset.buy)); }));
  const loadNow = () => load().catch((err) => X.msg(all, err.message));
  const go = () => { s.tic = dq.value.trim().toUpperCase(); loadNow(); };
  at(v, '#dqgo').onclick = go;
  dq.onkeydown = (ev) => { if (ev.key === 'Enter') go(); };
  if (!quiet) loadNow();
  v.querySelectorAll('[data-pay]').forEach((b) => {
    b.onclick = async () => {
      b.disabled = true;
      const fee = H.feeHere();
      try {
        const r = await H.busy(() => pay(v, net, by, b.dataset.pay, null, fee));
        if (r) { X.toast(`Paid ${price(r.value)}. ${KIT.arrival(fee.rate, fee.level, 'It is yours')}`); redraw(); return; }
      } catch (err) { X.msg(v, err.message); }
      b.disabled = false;
    };
  });
  v.querySelectorAll('[data-off]').forEach((b) => {
    b.onclick = guard(v, async () => {
      const o = t.offers.find((x) => x.id === b.dataset.off);
      await H.send(v, { cmd: 'sellCancel', offer: o.id }, `Take back your offer of ${what(o)}?`, [['Comes back to you', `${MB.amount(o.left, o.decimals)} ${o.ticker}`], ...(o.open ? [['Still open', `${o.open} reservation(s) can still be paid`]] : [])]);
    });
  });

  // verkaufen
  const sellKey = (s) => `${s.ticker} ${s.nft ? s.nft.from : ''}`;
  const sell = [...(bal || []).filter((b) => b.kind !== NFT && b.free !== '0').map((b) => ({ ticker: b.ticker, dec: b.decimals, free: b.free })),
    ...ranges.filter((r) => r.state === 'free').map((r) => ({ ticker: r.ticker, dec: 0, nft: r }))];
  act.innerHTML = `<div id="dexbuy"></div><div class="box" id="mbd1"><h2>Sell</h2>${sell.length ? `<label for="ds">What</label><select id="ds">${sell.map((s) => `<option value="${e(sellKey(s))}">${s.nft ? `${e(s.ticker)} ${ids(s.nft.from, s.nft.to)}` : `${e(s.ticker)} – ${e(MB.amount(s.free, s.dec))} free`}</option>`).join('')}</select>
      <div id="dtok">${H.field('da', 'Amount', 'inputmode="decimal"')}</div><div id="dnft" class="row2">${H.field('dfa', 'First number', 'inputmode="numeric"')}${H.field('dfb', 'Last number', 'inputmode="numeric"')}</div>
      ${H.field('dp', `Price for all of it, in ${H.unit()}`, 'inputmode="decimal"')}${H.field('dw', 'Buyers pay within (blocks, 1–255)', `type="number" min="1" max="255" value="${WINDOW}"`)}
      ${t.offers.length ? `<label for="dr">Replaces</label><select id="dr"><option value="">nothing, a new offer</option>${t.offers.map((o) => `<option value="${e(o.id)}">${e(what(o))} for ${e(price(o.price))}</option>`).join('')}</select>` : ''}
      ${H.btn('dgo', 'Offer')}<p class="muted small">What you offer is frozen until it is sold or you take the offer back. No coins are locked. NFTs are sold together, never one by one out of an offer.</p>` : '<p class="muted">You have nothing free to sell.</p>'}</div>`;
  if (s.buy) {   // der Kaufkasten bleibt offen, mit dem frischen Stand des Angebots
    const now = quiet ? await H.mb('mb_offer', [s.buy.id]).catch(() => null) : s.buy;
    if (now && now.left !== '0') buyBox(act, { ...s.buy, left: now.left }, true); else s.buy = null;
  }
  if (sell.length) sellBox();
  if (quiet) await load();   // getauscht wird erst, wenn alles da ist

  function sellBox() {
  const box = at(act, '#mbd1'), cur = () => sell.find((s) => sellKey(s) === at(box, '#ds').value);
  const pick = () => { const s = cur(); at(box, '#dtok').classList.toggle('hidden', !!s.nft); at(box, '#dnft').classList.toggle('hidden', !s.nft); if (s.nft) { at(box, '#dfa').value = s.nft.from; at(box, '#dfb').value = s.nft.to; } };
  at(box, '#ds').onchange = pick; pick();
  reads(box, 'da', () => cur().ticker); reads(box, 'dp', H.unit());
  at(box, '#dgo').onclick = guard(box, async () => {
    const s = cur(), w = Number(H.val(box, 'dw')), p = MB.units(H.val(box, 'dp'), 8), replaces = at(box, '#dr')?.value || '';
    if (!Number.isInteger(w) || w < 1 || w > 255) throw new Error('Buyers pay within 1 to 255 blocks.');
    const dust = BigInt(await X.dustFor(net, me));
    if (p < dust) throw new Error(`The price is below the smallest payment ${H.name()} carries: at least ${price(dust)}.`);
    const c = { cmd: 'sell', replaces, ticker: s.ticker, price: p, window: w };
    let text;
    if (s.nft) {
      const [f, l] = [Number(H.val(box, 'dfa')), Number(H.val(box, 'dfb'))];
      if (!Number.isInteger(f) || !Number.isInteger(l) || l < f || f < s.nft.from || l > s.nft.to) throw new Error(`Pick numbers inside ${ids(s.nft.from, s.nft.to)}: a range must be unbroken.`);
      c.nfts = [f, l]; text = `${s.ticker} ${ids(f, l)}`;
    } else {
      c.amount = MB.units(H.val(box, 'da'), s.dec); text = `${MB.amount(c.amount, s.dec)} ${s.ticker}`;
      const back = replaces ? t.offers.find((o) => o.id === replaces && o.ticker === s.ticker && o.from == null) : null;
      if (c.amount > BigInt(s.free) + BigInt(back?.left || 0)) throw new Error(`You have ${MB.amount(s.free, s.dec)} ${s.ticker} free.`);
    }
    await H.send(box, c, `Offer ${text}?`, [['Price for all', price(p)], ...(s.nft ? [] : [['Each', each({ price: p, decimals: s.dec, amount: c.amount })]]), ['Buyers pay within', `${w} blocks`], ...(replaces ? [['Replaces', short(replaces)]] : [])]);
  });
  }
}

/** Kaufen: annehmen (33), danach bezahlt die Seite von selbst, sobald die Annahme im Block steht */
function buyBox(act, o, quiet = false) {
  const s = here();
  s.buy = o;
  const el = at(act, '#dexbuy'), nft = o.from != null, net = H.net(), by = X.pot();
  el.innerHTML = `<div class="box" id="mbd2" data-for="${e(o.id)}"><h2>Buy <span class="hx">${e(o.ticker)}</span></h2><div class="kv"><b>For sale</b><span>${e(nft ? what(o) : `${MB.amount(o.left, o.decimals)} ${o.ticker}`)}</span><b>${nft ? 'Price' : 'Each'}</b><span>${e(nft ? price(o.price) : each(o))}</span><b>Seller</b><span class="mono brk">${xw(o.seller, e(o.seller))}</span></div>
    ${nft ? '' : H.field('ba', 'Amount', `inputmode="decimal" value="${e(MB.amount(o.left, o.decimals))}"`)}<p class="muted" id="bp"></p><div class="row"><button type="button" id="bgo">Buy</button><button type="button" class="alt" id="bno">Close</button></div>
    <p class="muted small">Two steps, one confirmation: first a reservation, then the payment. This page pays by itself as soon as the reservation is in a block, so keep it open and unlocked. You have ${e(o.window)} blocks to pay.</p></div>`;
  const box = at(el, '#mbd2'), left = BigInt(o.left);
  const amount = () => { const n = nft ? left : MB.units(H.val(box, 'ba'), o.decimals); if (n > left) throw new Error(`Only ${MB.amount(left, o.decimals)} ${o.ticker} are left.`); return n; };
  const line = () => { try { at(box, '#bp').textContent = `You pay ${price(MB.priceOf(amount(), o.price, o.amount))}`; } catch (err) { at(box, '#bp').textContent = err.message; } };
  const inp = at(box, '#ba'); if (inp) { inp.oninput = line; reads(box, 'ba', o.ticker); }
  line();
  const close = () => { s.buy = null; el.innerHTML = ''; };
  at(box, '#bno').onclick = () => { close(); X.panel?.('M'); };
  if (!quiet) { X.panel?.('R'); box.scrollIntoView({ block: 'nearest', behavior: 'smooth' }); }   // am Handy liegt der Kasten im anderen Feld (D12)
  at(box, '#bgo').onclick = guard(box, async () => {
    const n = amount(), p = MB.priceOf(n, o.price, o.amount), dust = BigInt(await X.dustFor(net, o.seller));
    if (p < dust) throw new Error(`That costs ${price(p)}, less than the smallest payment ${H.name()} carries (${price(dust)}). Take more.`);
    sats(p);
    const now = await H.mb('mb_offer', [o.id]);
    if (!now || BigInt(now.left) < n) throw new Error('Someone else was faster: this much is no longer for sale.');
    const fee = H.feeHere();
    const r = await H.send(box, { cmd: 'accept', offer: o.id, amount: n }, `Buy ${nft ? what(o) : `${MB.amount(n, o.decimals)} ${o.ticker}`}?`,
      [['Price', price(p)], ['Seller', o.seller], ['Then', `this page pays ${price(p)} by itself once the reservation is in a block`]], { fee, by });
    if (!r?.txid) return;
    // eine selbst gewaehlte Gebuehr gilt auch fuer die Zahlung, sonst der Vorschlag von dann
    autoPay(net, by, r.txid, p, fee.own ? { rate: fee.rate, own: true } : {}).catch((err) => X.toast(err.message, 'err'));
    close();
    setTimeout(redraw);
    X.panel?.('M');
  });
}
