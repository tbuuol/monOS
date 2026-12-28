// Token (OmniLite auf tLTC und seit 2026-12-24 Litecoin main, Omni Core auf tBTC): zweiter Reiter "Omnilayer" in der Muenzliste.
// Umbau 2026-12-06 (vom User abgenommenes Design): token-zentriert und einfacher.
//   Adresse: Omni kennt nur Legacy und P2SH. Der Reiter nimmt von selbst die, auf der die Tokens liegen (Website-Plan, Paket 5);
//     Guthaben und "Receive" zeigen dann genau diese.
//   Mitte: Tokens (Liste -> Details mit Haltern, Grants, Crowdsale, NFT-Bereichen, DEx-Angeboten), History, Tools.
//   Rechts: die Box "Send" wird zu "Token actions" – mit gewaehltem Token nur die Aktionen, die zu Token und Rolle passen
//     (Halter / Herausgeber), Property fest eingestellt; ohne Token: Token anlegen, alles senden, auf dem DEx kaufen, Daten.
//   Senden wie bisher: die Box prueft wie OmniLite, baut die Transaktion und laesst sie im Trockenlauf pruefen, der
//   Browser signiert (Schluessel bleiben hier), /api/chainsend.
import * as W from './wallet.js?v=17';
import * as TD from './tokdata.js?v=2';
import * as KIT from './kit.js?v=3';

let X = null;   // Helfer aus app.js (api, esc, msg, toast, confirmCard, unlock, acct, cw, all, own, chain, panel, setBusy, txLink, chainParams, moved: dieser Reiter steht jetzt auf einer anderen Adresse)
export function setup(helpers) { X = helpers; TD.setup(helpers, () => NET); }

// Omnilayer auf tLTC und tBTC (Nutzer 2026-12-11): die Kette kommt aus dem Konto (X.chain()). Die Texte sind fuer tLTC
// geschrieben; auf tBTC tauscht loc() Einheit, Name der Implementierung und Kette aus (die Saetze, die nur
// fuer Litecoin galten, sind seit 2026-12-16 weg: Testnet-Regel, auf beiden Testnets keine Exodus-Adresse mehr).
// Litecoin main (Nutzer 2026-12-24, Plan omni-ltcmain-plan-2026-12-22.md): genau wie OmniLite 0.18.1, also mit Exodus (die
// Ausgabe steht hier fest, die Seite prueft sie), echtem Geld (main: rote Karte vor jeder Signatur) und nur Warnungen, wo
// OmniLite dort anders ist als auf tLTC - keine eigenen Sperren.
const SITES = {
  ltc: { unit: 'LTC', coin: 'LTC', engine: 'OmniLite', chain: 'Litecoin', main: true, exodus: { script: '76a9145c0bc5abc545e8c7387934507bcd20ea0fcb2ff288ac', sats: 5460 } },
  ltctest: { unit: 'tLTC', coin: 'LTC', engine: 'OmniLite', chain: 'Litecoin testnet' },
  btctest: { unit: 'tBTC', coin: 'BTC', engine: 'Omni Core', chain: 'Bitcoin testnet4' },
};
let NET = 'ltctest';
const site = (net = NET) => SITES[net] || SITES.ltctest;
function loc(s, net = NET) {
  if (net === 'ltctest' || typeof s !== 'string') return s;
  const t = site(net);
  return s.replace(/Litecoin testnet/g, t.chain).replace(/OmniLite/g, t.engine).replace(/\btLTC\b/g, t.unit).replace(/\bLTC\b/g, t.coin);
}
// alles, was in den Reiter und die Aktionen-Box gezeichnet wird, laeuft durch loc() (Textknoten und Platzhalter)
function locTree(root) {
  if (NET === 'ltctest' || !root) return;
  const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let n = w.nextNode(); n; n = w.nextNode()) { const v = loc(n.nodeValue); if (v !== n.nodeValue) n.nodeValue = v; }
  root.querySelectorAll?.('[placeholder],[title]').forEach((x) => {
    for (const a of ['placeholder', 'title']) { const v = x.getAttribute(a); if (v) { const l = loc(v); if (l !== v) x.setAttribute(a, l); } }
  });
}
const watched = new WeakSet();
function watch(el) {
  if (!el || watched.has(el)) return;
  watched.add(el);
  new MutationObserver((ms) => { for (const m of ms) m.addedNodes.forEach((n) => (n.nodeType === 3 ? (n.nodeValue = loc(n.nodeValue)) : locTree(n))); })
    .observe(el, { childList: true, subtree: true });
}
/** Litecoin main: rote Karte vor den Signaturen, die nicht direkt aus dem Formular kommen (automatische DEx-Zahlung,
 *  Class-B-Rueckholung). Eigenes Feld ueber der Seite: das Formular kann inzwischen neu gezeichnet sein. Testnetze: true.
 *  Mit `fee` laesst sich dort die Gebuehr aendern -> true, null oder 'again' (kit.js askFee) */
async function askMain(net, title, lines, ok, fee = null) {
  if (!site(net).main) return true;
  const host = document.createElement('div');
  host.className = 'box oask';
  document.body.append(host);
  try { return fee ? await KIT.askFee(fee, (f) => X.confirmCard(host, title, lines, ok, { chain: net, fee: f })) : await X.confirmCard(host, title, lines, ok, { chain: net }); } finally { host.remove(); }
}

// Was wo offen ist, je Kette und Adresse: wer zurueckkommt, sieht es wieder, mit dem letzten Stand und allem Getippten (LW3, C16)
const views = new Map();    // "Kette Adresse" -> Ansicht
const bodies = new Map();   // Ansicht + Reiter + Token -> der gezeichnete Kasten der Mitte
const drafts = new Map();   // Ansicht + Token + Aktion -> was im Formular eingetragen ist
const newView = (key = '', addr = '') => ({
  key, addr,
  sub: 'list',         // list | hist | tools
  detail: null,        // Property-ID in den Details
  info: null,          // die geladenen Daten dieses Tokens (fuer die Aktionen rechts)
  infos: new Map(),    // dasselbe fuer die zuletzt angesehenen Token
  acts: new Map(),     // Token (oder null) -> gewaehlte Aktion rechts
  pre: {},             // Vorbelegung der naechsten Aktion (Kaufen: offer, Bezahlen: seller, NFT: nft)
  nft: 0,              // die NFT-Nummer, die in den Details gerade zu sehen ist
  own: [],             // Token, deren Herausgeber diese Adresse ist (C1)
  tool: 'tx',
});
let st = newView();
/** Beim Abmelden: nichts von diesem Konto bleibt */
export function forget() { views.clear(); bodies.clear(); drafts.clear(); homes.clear(); st = newView(); }
/** Vor dem Zeichnen: Kette und Adresse des Kontos uebernehmen -> die Adresse oder null */
function use(el) {
  NET = X.chain?.() || 'ltctest';
  watch(el);
  const a = tokenAddr(), key = `${NET} ${a?.address || ''}`;
  if (st.key !== key) { st = views.get(key) || newView(key, a?.address || ''); views.set(key, st); }
  return a;
}
const e = (v) => X.esc(v);
const q = (method, params = [], net = NET) => X.api('/api/omni/q', { method, params, chain: net });
/** Fuer Fragen, auf die "gibt es nicht" eine Antwort ist: nur dann der Ersatzwert. Schweigt der Knoten, ist das ein Fehler (K2) */
const or = (d) => (err) => { if (err.lost || err.unsure || !err.status || err.status >= 500) throw err; return d; };
const sleep = (ms) => new Promise((ok) => { setTimeout(ok, ms); });
const num = (v) => Number(v || 0);
// Test-Oekosystem wie OmniLite (2 = TOMN und ab 2147483651)
const isTestEco = (id) => Number(id) === 2 || Number(id) >= 0x80000003;
const tokEl = () => document.getElementById('tokens');
const actEl = () => document.getElementById('tokact');

const lists = new Map();   // Kette -> {list, p}: omni_listproperties (nur Testnetze), fuer die Auswahl einer anderen Property und C1
function props(net = NET) {
  const x = lists.get(net) || { list: null, p: null };
  lists.set(net, x);
  x.p ||= q('omni_listproperties', [], net).then((l) => { x.list = Array.isArray(l) ? l : []; return x.list; }).catch((err) => { x.p = null; throw err; });
  return x.p;
}
const plist = () => lists.get(NET)?.list || null;

// Litecoin main hat rund 4.500 Properties (2,7 MB): dort nie die ganze Liste, nur die Namen, die gebraucht werden
const names = new Map();
const datas = new Map();   // Kette:id -> Datenfeld (aendert sich nie)
async function propLoad(id) {
  const k = `${NET}:${Number(id)}`;
  if (names.has(k) && datas.has(k)) return k;
  const p = await q('omni_getproperty', [Number(id)]);
  names.set(k, p.name || 'Property'); datas.set(k, p.data || '');
  return k;
}
const propName = async (id) => names.get(await propLoad(id));
const propData = async (id) => datas.get(await propLoad(id));
async function namesFor(ids) {
  const left = [...new Set(ids.map(Number))];
  await Promise.all([1, 2, 3, 4].map(async () => { while (left.length) await propName(left.pop()).catch(() => null); }));
}

// ------------------------------------------------------------------ Adresse: die, auf der die Tokens liegen (Website-Plan, Paket 5)
// Der Reiter sieht auf Nested SegWit und Legacy nach und nimmt die Adresse mit Tokens (oder mit einem selbst angelegten Token). Haben
// beide welche, stehen beide zur Wahl; ohne Tokens ist es Nested SegWit. Den letzten Stand merkt sich KIT.marks
const BOTH = ['nested', 'legacy'], homes = new Map();   // "Kette Nested-Adresse" -> {have: Typen mit Tokens, pick: der gewaehlte, at, run, err}
const addrs = () => X.cw()?.addresses || [];
const typeOf = (h) => (!h?.have ? null : h.have.includes(h.pick) ? h.pick : h.have[0] || 'nested');
const choice = (h) => h?.have?.length === 2;
const keepHome = (h) => KIT.marks.set('omnihome', h.key, { have: h.have, pick: h.pick });
function home() {
  const net = X.chain?.() || 'ltctest', two = BOTH.map((t) => addrs().find((a) => a.type === t && a.address));
  if (two.some((a) => !a)) return null;
  const key = `${net} ${two[0].address}`;
  let h = homes.get(key);
  if (!h) { const m = KIT.marks.get('omnihome', key); homes.set(key, h = { key, net, two, have: m?.have || null, pick: m?.pick || '', at: 0, run: null, err: '' }); }
  return h;
}
/** Auf beiden Adressen nachsehen, eine Frage zugleich */
function look(h) {
  h.run ??= (async () => {
    const was = `${typeOf(h)} ${h.have}`;
    try {
      const r = await X.api('/api/omni/wallet', { addresses: h.two.map((a) => a.address), chain: h.net });
      const mine = await Promise.all(h.two.map((a, i) => (r.addresses[i]?.tokens || []).length > 0 || issued(h.net, a.address).then((l) => l.length > 0, () => !!h.have?.includes(BOTH[i]))));
      h.have = BOTH.filter((t, i) => mine[i]); h.err = '';
      if (was !== `${typeOf(h)} ${h.have}`) keepHome(h);
    } catch (err) { h.err = err.message; }
    h.at = Date.now(); h.run = null;
    if (homes.get(h.key) === h && was !== `${typeOf(h)} ${h.have}`) X.moved?.();
  })();
}
/** Der Adresstyp, auf dem dieser Reiter gerade arbeitet; null, solange das noch niemand weiss */
export function typeNow() { const h = home(); if (h && (!h.at || (!h.have && Date.now() - h.at > 15e3))) look(h); return typeOf(h); }
function tokenAddr() { const t = typeNow(); return t ? addrs().find((a) => a.type === t) || null : null; }
function noAddr(el) { const h = home(); el.innerHTML = h?.err && !h.have ? `<p class="msg wait">${e(h.err)}</p>` : '<p class="muted">Loading …</p>'; }

/** Einen Token oeffnen; `act`, `pre`: die Aktion rechts und ihre Vorbelegung */
function openToken(id, act = null, pre = {}) {
  st.sub = 'list'; st.detail = Number(id); st.pre = pre; st.nft = 0;
  st.info = st.infos.get(st.detail) || null;
  if (act) st.acts.set(st.detail, act);
  tokensPane(tokEl()); actionsPane(actEl());
}
function backToAll() { st.detail = null; st.info = null; st.pre = {}; st.sub = 'list'; tokensPane(tokEl()); actionsPane(actEl()); }

/** Der Reiter "Tokens" (Mitte) in das Element `el` zeichnen: erst der letzte Stand, dann still der neue */
export function tokensPane(el) {
  if (!el) return;
  const a = use(el);
  el.innerHTML = `<div class="tabs" id="osub">${[['list', 'Tokens'], ['hist', 'History'], ['tools', 'Tools']].map(([k, t]) => `<button type="button" data-s="${k}" class="${k === st.sub ? 'on' : ''}">${t}</button>`).join('')}</div>${choice(home()) ? `<div class="chips" id="otype">${BOTH.map((t) => `<button type="button" data-t="${t}" class="${t === typeNow() ? 'on' : ''}">${e(W.TYPE_NAMES[t])}</button>`).join('')}</div>` : ''}`;
  el.querySelectorAll('#otype button').forEach((b) => { b.onclick = () => { const h = home(); if (h && b.dataset.t !== typeOf(h)) { h.pick = b.dataset.t; keepHome(h); X.moved?.(); } }; });
  el.querySelectorAll('#osub button').forEach((b) => {
    b.onclick = () => { const had = st.detail; st.sub = b.dataset.s; st.detail = null; st.info = null; st.pre = {}; tokensPane(el); if (had) actionsPane(actEl()); };
  });
  const key = `${st.key} ${st.sub} ${st.detail || ''}`, old = a && bodies.get(key), body = old || document.createElement('div');
  if (!old) { body.id = 'obody'; body.innerHTML = '<p class="muted">Loading …</p>'; }
  el.append(body);
  if (!a) { noAddr(body); return; }
  bodies.set(key, body);
  fill(body);
}
const fill = (body) => ({ list: drawList, hist: drawHistory, tools: drawTools })[st.sub](body, st.addr);

/** Nach einem Block / neuem Guthaben: Liste bzw. Details still neu (Formulare rechts bleiben, wenn sich nichts aendert) */
export function tokensRefresh(el) {
  if (!el) return;
  const was = st, a = use(el), body = el.querySelector('#obody'), h = home();
  if (lists.has(NET)) lists.get(NET).p = null;
  if (h && Date.now() - h.at > 20e3) look(h);
  if (st !== was || !body || choice(h) !== !!el.querySelector('#otype')) { tokensPane(el); actionsPane(actEl()); return; }
  if (a) fill(body);
}

/** Nur zeichnen, wenn sich etwas geaendert hat -> true, wenn gezeichnet wurde */
function put(body, html) {
  body.querySelector(':scope > .ostale')?.remove();
  if (body.dataset.ok && body._html === html) return false;
  body.dataset.ok = '1'; body._html = html; body.innerHTML = html;
  return true;
}
/** Der Knoten antwortet nicht: was da steht, bleibt stehen, mit einem Satz darueber (K2) */
function silent(body, err) {
  if (!body.dataset.ok) { body.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
  const p = body.querySelector(':scope > .ostale') || document.createElement('p');
  p.className = 'msg wait small ostale';
  p.textContent = `${err.message} This is the last state.`;
  body.prepend(p);
}

/** Token, deren Herausgeber diese Adresse ist, auch mit 0 Stueck (C1): ohne sie kaeme man an einen neuen Token nicht heran */
async function issued(net, addr) {
  if (!site(net).main) return (await props(net)).filter((p) => p.issuer === addr).map((p) => ({ propertyid: Number(p.propertyid), name: p.name }));
  // Litecoin main hat Tausende: der Omni-Explorer der Box kennt sie nach Herausgeber
  const r = await fetch(`/omni-explorer/api/ltc/address/${encodeURIComponent(addr)}`, { headers: { Accept: 'application/json' } });
  if (!r.ok) throw new Error('no answer');
  return ((await r.json()).issued || []).map((p) => ({ propertyid: Number(p.id), name: p.name }));
}

// ------------------------------------------------------------------ Liste
const thumbs = new Map();   // Kette:id -> kleines Bild
async function drawList(body, addr) {
  if (st.detail) return drawDetail(body, addr, st.detail);
  const my = st, net = NET;
  let r, sells, own;
  try {
    [r, sells, own] = await Promise.all([X.api('/api/omni/wallet', { addresses: [addr], chain: net }), q('omni_getactivedexsells', [], net), issued(net, addr).catch(() => my.own)]);
  } catch (err) { if (st === my && body.isConnected) silent(body, err); return; }
  my.own = own;
  // offene Reservierungen dieses Kaeufers oben, mit Frist und "Pay …" (User 2026-12-17: sonst bleiben sie unbemerkt liegen)
  const open = (Array.isArray(sells) ? sells : []).flatMap((o) => (o.accepts || []).filter((x) => x.buyer === addr).map((x) => ({ ...x, seller: o.seller, propertyid: Number(o.propertyid) })));
  for (const x of open) x.way = await underway(net, addr, x.seller, x.propertyid, x).catch(() => marked(net, addr, x.seller, x.propertyid, x));
  if (st !== my || my.detail || !body.isConnected) return;
  const resv = open.length ? `<div class="list">${open.map((x) => `<div class="li"><div><b>Reserved for you: ${e(x.amount)}</b> <span class="muted small mono">#${e(x.propertyid)}</span>
      <div class="small">${isPaid(x) ? `Paid. The payment of <b>${e(x.amounttopay)} tLTC</b> waits for its block.` : `Pay <b>${e(x.amounttopay)} tLTC</b> to <span class="mono brk">${e(x.seller)}</span> within <b>${e(x.blocksleft)} blocks</b> – otherwise the reservation lapses.`}</div></div>
      ${isPaid(x) ? '<span class="tag wait">paid, waiting for its block</span>' : `<button type="button" class="alt sm oresv" data-id="${e(x.propertyid)}" data-s="${e(x.seller)}">Pay …</button>`}</div>`).join('')}</div>` : '';
  const me = r.addresses[0] || {}, held = me.tokens || [], mineIds = new Set(own.map((p) => p.propertyid));
  const toks = [...held, ...own.filter((p) => !held.some((t) => Number(t.propertyid) === p.propertyid)).map((p) => ({ ...p, balance: '0', available: '0' }))];
  const pend = (me.pending || []).length;
  // kompakte Kacheln statt Zeilen ueber die ganze Breite; "balance" nur, wenn es vom verfuegbaren Betrag abweicht (User 2026-12-16)
  const html = !toks.length
    ? `${resv}<div class="empty"><p>No tokens on this address yet.</p><p class="muted">“Receive” shows the address for tokens. Or create your own token with “Create token”.${pend ? ` ${pend} unconfirmed Omni transaction(s) of this address are waiting for a block.` : ''}</p></div>`
    : `${resv}<div class="otoks">${toks.map((t) => {
      const extra = [num(t.reserved) ? `reserved ${e(t.reserved)}` : '', num(t.frozen) ? `frozen ${e(t.frozen)}` : '',
        num(t.pending_out) ? `<span class="tag wait">−${e(t.pending_out)} pending</span>` : '', String(t.balance) !== String(t.available) ? `balance ${e(t.balance)}` : ''].filter(Boolean).join(' · ');
      return `<div class="otk olink" role="button" tabindex="0" data-id="${e(t.propertyid)}"><span class="otpic hidden"></span><div class="otn"><b>${e(t.name || 'Property')}</b><span class="muted small mono">#${e(t.propertyid)}</span>${mineIds.has(Number(t.propertyid)) ? ' <span class="tag ok">yours</span>' : ''}</div>
      <div class="amt ${num(t.available) > 0 ? 'pos' : ''}">${e(t.available)}</div>${extra ? `<div class="muted small">${extra}</div>` : ''}</div>`;
    }).join('')}</div>
    <p class="muted small">Available = balance minus your own unconfirmed sends (as OmniLite shows it). Click a token for its details and actions.</p>`;
  if (!put(body, html)) return;
  body.querySelectorAll('.oresv').forEach((b) => { b.onclick = () => { openToken(b.dataset.id, 'dexpay', { seller: b.dataset.s }); X.panel('R'); }; });
  body.querySelectorAll('.olink').forEach((b) => {
    b.onclick = () => openToken(b.dataset.id);
    b.onkeydown = (ev) => { if (ev.key === 'Enter') b.onclick(); };
  });
  // kleine Bilder (nur aus Inschriften, aus unserem Index), hoechstens vier Abfragen zugleich
  const show = (b, src) => {
    const img = document.createElement('img'), at = b.querySelector('.otpic');
    img.alt = ''; img.src = src;
    at.replaceChildren(img); at.classList.remove('hidden');
  };
  const left = [...body.querySelectorAll('.olink')].filter((b) => { const src = thumbs.get(`${net}:${b.dataset.id}`); if (src) show(b, src); return src === undefined; });
  [1, 2, 3, 4].forEach(async () => {
    while (left.length) {
      const b = left.shift();
      if (!b.isConnected || NET !== net) return;
      const src = await propData(b.dataset.id).then(TD.thumb).catch(() => null);
      if (NET === net) thumbs.set(`${net}:${b.dataset.id}`, src || '');
      if (src) show(b, src);
    }
  });
}

// ------------------------------------------------------------------ Details eines Tokens
/** Alles, was Details und Aktionen ueber den Token brauchen */
async function loadInfo(addr, id) {
  const net = NET, p = await q('omni_getproperty', [id]);
  const nft = !!p['non-fungibletoken'];
  const crowd = !p.fixedissuance && !p.managedissuance;
  const [w, offers, ranges, c, g, holders] = await Promise.all([
    X.api('/api/omni/wallet', { addresses: [addr], chain: net }),
    q('omni_getactivedexsells'),
    nft ? q('omni_getnonfungibletokens', [addr, id]).then((r) => r?.[0]?.tokens || []).catch(or([])) : [],
    crowd ? q('omni_getcrowdsale', [id]).catch(or(null)) : null,
    p.managedissuance ? q('omni_getgrants', [id]).catch(or(null)) : null,
    q('omni_getallbalancesforid', [id]).catch(or([])),
  ]);
  const tok = (w?.addresses?.[0]?.tokens || []).find((t) => Number(t.propertyid) === id) || null;
  const off = (Array.isArray(offers) ? offers : []).filter((o) => Number(o.propertyid) === id);
  const accepts = off.flatMap((o) => (o.accepts || []).filter((x) => x.buyer === addr).map((x) => ({ ...x, seller: o.seller })));
  for (const x of accepts) x.way = await underway(net, addr, x.seller, id, x).catch(() => marked(net, addr, x.seller, id, x));   // schon bezahlt? (LW1)
  return {
    id, p, tok, nft, crowd, ranges, c, g, holders: Array.isArray(holders) ? holders : [], offers: off,
    mine: off.find((o) => o.seller === addr) || null,
    accepts,
    holder: (!!tok && (num(tok.balance) > 0 || num(tok.available) > 0)) || ranges.length > 0,
    issuer: p.issuer === addr,
  };
}

const kvh = (rows) => `<div class="kv">${rows.filter((x) => x[1] !== undefined && x[1] !== null && x[1] !== '').map(([k, v]) => `<b>${e(k)}</b><span class="brk">${v}</span>`).join('')}</div>`;
// Der Omni-Explorer der Box (Nutzer 2026-12-24): Token, Adressen und Omni-Transaktionen, in einem neuen Tab (die Wallet bleibt offen)
const XPL = { ltc: '', ltctest: '/tltc', btctest: '/tbtc' };
const xurl = (path) => `/omni-explorer${XPL[NET] ?? ''}/${path}`;
const xa = (path, html, cls = 'mono') => `<a href="${e(xurl(path))}" target="_blank" rel="noopener"${cls ? ` class="${cls}"` : ''}>${html}</a>`;
const txo = (txid) => xa(`tx/${txid}`, `${e(String(txid).slice(0, 16))}…`);
/** Eine Transaktion ohne Omni-Daten (Rueckholung der Multisig-Betraege): die kennt nur der Explorer der Kette */
const txa = (txid, net = NET) => { const u = X.txLink(net, txid); return u ? `<a href="${e(u)}" target="_blank" rel="noopener noreferrer" class="mono">${e(String(txid).slice(0, 16))}…</a>` : `<span class="mono">${e(txid)}</span>`; };
const when = (t) => (num(t) > 0 ? new Date(num(t) * 1000).toLocaleString('en-US') : '–');
const typeName = (p) => (p['non-fungibletoken'] ? 'NFT (non-fungible)' : p.fixedissuance ? 'Fixed supply' : p.managedissuance ? 'Managed supply' : 'Crowdsale');

async function drawDetail(body, addr, id) {
  const my = st, quiet = !!body.dataset.ok, here = () => st === my && my.detail === id && body.isConnected;
  let info;
  try { info = await loadInfo(addr, id); } catch (err) {
    if (!here()) return;
    silent(body, err);
    if (quiet) return;
    body.insertAdjacentHTML('beforeend', '<div class="row"><button type="button" class="alt" id="oback">Back to all tokens</button></div>');
    body.querySelector('#oback').onclick = backToAll;
    return;
  }
  my.infos.set(id, info);
  if (!here()) return;
  my.info = info;
  const { p, tok } = info;
  const url = /^https?:\/\//i.test(p.url || '') ? `<a href="${e(p.url)}" target="_blank" rel="noopener noreferrer">${e(p.url)}</a>` : e(p.url || '');
  const plain = ['text', 'empty'].includes(TD.parse(p.data).form);
  const parts = [kvh([['Issuer', `${xa(`address/${p.issuer}`, e(p.issuer))}${info.issuer ? ' <span class="tag ok">you</span>' : ''}`], ['Type', e(typeName(p))],
      ['Divisible', p.divisible ? 'yes' : 'no'], ['Total supply', e(p.totaltokens)], ['Category', e(p.category || '')], ['Subcategory', e(p.subcategory || '')],
      ['URL', url], ['Description', plain ? e(p.data || '') : ''], ['Created in tx', p.creationtxid ? txo(p.creationtxid) : ''],
      ['Freezing', p.managedissuance ? (p.freezingenabled ? 'enabled' : 'disabled') : '']])];
  parts.push('<h4 class="oh">Your balance</h4>', tok
    ? kvh([['Available', e(tok.available)], ['Balance', String(tok.balance) !== String(tok.available) ? e(tok.balance) : ''], ['Reserved', num(tok.reserved) ? e(tok.reserved) : ''], ['Frozen', num(tok.frozen) ? e(tok.frozen) : ''],
      ['Pending', num(tok.pending_out) ? `<span class="tag wait">−${e(tok.pending_out)}</span>` : '']])
    : '<p class="muted small">You hold none of this token.</p>');
  if (info.nft) parts.push(`<h4 class="oh">Your tokens</h4><p class="mono small">${e(info.ranges.map((r) => `#${r.tokenstart}–#${r.tokenend} (${r.amount})`).join(', ') || 'none')}</p>`);
  if (info.c) {
    const c = info.c;
    parts.push('<h4 class="oh">Crowdsale</h4>', kvh([['State', c.active ? '<span class="tag ok">active</span>' : `closed${c.closedearly ? ' early' : ''}${c.maxtokens ? ' (max tokens reached)' : ''}`],
      ['Desired property', `<span class="mono">#${e(c.propertyiddesired)}</span>`], ['Tokens per unit', e(c.tokensperunit)], ['Deadline', e(when(c.deadline))],
      ['Early bird bonus', `${e(c.earlybonus)} % per week`], ['Issuer percentage', `${e(c.percenttoissuer)} %`], ['Raised', e(c.amountraised)], ['Tokens issued', e(c.tokensissued)]]));
  }
  if (info.g) {
    const list = info.g.issuances || [];
    parts.push(`<h4 class="oh">Grants and revokes (${e(list.length)})</h4>`, list.length
      ? `<div class="list">${list.map((x) => `<div class="li"><span>${txo(x.txid)}</span><span class="amt ${x.grant ? 'pos' : 'neg'}">${x.grant ? `+${e(x.grant)}` : `−${e(x.revoke)}`}</span></div>`).join('')}</div>`
      : '<p class="muted small">None yet.</p>');
  }
  parts.push(`<h4 class="oh">Holders (${e(info.holders.length)})</h4>`, info.holders.length
    ? `<div class="list">${info.holders.slice(0, 100).map((h) => `<div class="li"><span class="mono small brk">${xa(`address/${h.address}`, e(h.address), '')}${h.address === addr ? ' <span class="tag ok">you</span>' : ''}</span><span class="amt">${e(h.balance)}</span></div>`).join('')}</div>${info.holders.length > 100 ? '<p class="muted small">The first 100 are shown.</p>' : ''}`
    : '<p class="muted small">Nobody holds it.</p>');
  parts.push('<h4 class="oh">DEx offers</h4>', info.offers.length
    ? `<div class="list">${info.offers.map((o) => {
      const acc = info.accepts.find((x) => x.seller === o.seller);
      return `<div class="li"><div><b>${e(o.amountavailable)}</b> for <b>${e(o.litecoindesired)} tLTC</b> <span class="muted small">(${e(o.unitprice)} tLTC each)</span>
        <div class="muted small">Seller <span class="mono brk">${e(o.seller)}</span> · window ${e(o.timelimit)} blocks · min. fee ${e(o.minimumfee)} tLTC</div>
        ${acc ? `<div class="small">Your accept: ${e(acc.amount)} tokens, ${isPaid(acc) ? 'paid, waiting for its block' : `pay ${e(acc.amounttopay)} tLTC, ${e(acc.blocksleft)} blocks left <button type="button" class="link opay" data-s="${e(o.seller)}">Pay …</button>`}</div>` : ''}</div>
        ${o.seller === addr ? '<span class="tag">your offer</span>' : `<button type="button" class="alt sm obuy" data-t="${e(o.txid)}">Buy</button>`}</div>`;
    }).join('')}</div>`
    : '<p class="muted small">No active offers.</p>');
  parts.push(`<details class="omore"><summary>All fields</summary><pre class="opre">${e(JSON.stringify(p, null, 2))}</pre></details>`,
    '<div class="row"><button type="button" class="alt" id="oback">Back to all tokens</button><button type="button" class="alt onlymob" id="oacts">Actions</button></div>');
  // oben Name, Bild und (bei NFTs) die einzelne Nummer: bleibt beim Auffrischen nach einem Block stehen, damit ein geladenes
  // Bild nicht jedes Mal neu geholt wird
  body.querySelector(':scope > .ostale')?.remove();
  let top = quiet ? body.querySelector(`.otop[data-id="${id}"]`) : null;
  if (!top) {
    body.dataset.ok = '1';
    body.innerHTML = `<div class="otop" data-id="${e(id)}"><h3 class="oh">${e(p.name || 'Property')} <span class="muted small mono">#${e(id)}</span></h3><p class="small">${xa(`token/${id}`, 'Show in the Omni Explorer', '')}</p><div class="tdview"></div>${info.nft ? '<div class="onft"></div>' : ''}</div><div class="orest"></div>`;
    top = body.querySelector('.otop');
    if (!plain) TD.view(top.querySelector('.tdview'), p.data).catch(() => { /* der rohe Inhalt steht unter "All fields" */ });
    if (info.nft) drawNft(top.querySelector('.onft'), id, info);
  }
  if (quiet && info.nft) { const had = top.querySelector('#onftn'); if (!had) drawNft(top.querySelector('.onft'), id, info); else top.querySelector('.onft')._again?.(); }   // inzwischen welche gemintet, bekommen, verschickt?
  const rest = body.querySelector('.orest'), html = parts.join('');
  actionsPane(actEl(), true);
  if (rest._html === html) return;
  rest._html = html; rest.innerHTML = html;
  rest.querySelector('#oback').onclick = backToAll;
  rest.querySelector('#oacts').onclick = toRight;
  rest.querySelectorAll('.obuy').forEach((b) => { b.onclick = () => openAct('buy', { offer: b.dataset.t }); });
  rest.querySelectorAll('.opay').forEach((b) => { b.onclick = () => openAct('dexpay', { seller: b.dataset.s }); });
}
const toRight = () => { X.panel('R'); actEl()?.scrollIntoView({ behavior: 'smooth', block: 'nearest' }); };
/** Eine Aktion rechts aufmachen, das Angeklickte schon eingetragen */
function openAct(k, pre = {}) {
  st.acts.set(st.detail, k); st.pre = pre;
  actionsPane(actEl());
  toRight();
}

/** Eine einzelne NFT ansehen: Nummer eintippen oder blaettern, immer genau EINE Nummer je Abfrage (Nutzer 2026-12-22). Bei
 *  eigenen stehen darunter "Send this one" und "Write a note" (C5): die Aktionen rechts folgen der Nummer, die man ansieht */
const OWN_MOST = 60;
function drawNft(el, id, first) {
  const info = () => (st.info?.id === id ? st.info : first), max = () => Math.floor(num(info().p.totaltokens));
  if (max() < 1) { el.innerHTML = '<h4 class="oh">NFTs</h4><p class="muted small">None minted yet.</p>'; return; }
  const isOwn = (k) => info().ranges.some((r) => k >= Number(r.tokenstart) && k <= Number(r.tokenend));
  let n = Number(info().ranges[0]?.tokenstart) || 1, seq = 0;
  el.innerHTML = `<h4 class="oh">NFT</h4><div class="onftown"></div><div class="inrow"><button type="button" class="alt sm" data-d="-1" aria-label="Previous">‹</button><input id="onftn" inputmode="numeric" autocapitalize="none" spellcheck="false" aria-label="Token number"><button type="button" class="alt sm" data-d="1" aria-label="Next">›</button></div>
    <p class="muted small onftof"></p><div class="row onftdo"></div><div class="tdview"></div><div class="onftkv"></div>`;
  const inp = el.querySelector('#onftn'), pic = el.querySelector('.tdview'), kv = el.querySelector('.onftkv');
  // Nummer, eigene Nummern und Knoepfe; auch nach jedem Block (die Nummer selbst bleibt stehen, was drinsteht, aendert nur ihr Besitzer)
  const own = () => {
    const list = [];
    for (const r of info().ranges) for (let k = Number(r.tokenstart); k <= Number(r.tokenend) && list.length <= OWN_MOST; k++) list.push(k);
    const html = list.length ? `<p class="small">Yours: ${list.slice(0, OWN_MOST).map((k) => `<button type="button" class="link${k === n ? ' on' : ''}" data-n="${k}">#${k}</button>`).join(' ')}${list.length > OWN_MOST ? ` <span class="muted">and more: ${e(ranges(info()))}</span>` : ''}</p>` : '';
    const at = el.querySelector('.onftown'), does = el.querySelector('.onftdo');
    if (at._html !== html) { at._html = html; at.innerHTML = html; at.querySelectorAll('[data-n]').forEach((b) => { b.onclick = () => show(Number(b.dataset.n)); }); }
    el.querySelector('.onftof').textContent = `Number ${n} of ${max()}`;
    const btns = isOwn(n) ? '<button type="button" class="alt sm" data-a="send">Send this one</button><button type="button" class="alt sm" data-a="hdata">Write a note</button>' : '';
    if (does._html !== btns) { does._html = btns; does.innerHTML = btns; does.querySelectorAll('button').forEach((b) => { b.onclick = () => openAct(b.dataset.a, { nft: n }); }); }
    st.nft = n;
    nftForm(n, isOwn(n));
  };
  const show = async (k) => {
    if (!Number.isInteger(k) || k < 1 || k > max()) { kv.innerHTML = `<p class="msg wait">Please enter a number from 1 to ${e(max())}.</p>`; pic.innerHTML = ''; seq++; return; }
    n = k; inp.value = String(k);
    const my = ++seq;
    own();
    pic.innerHTML = '<p class="muted">Loading …</p>'; kv.innerHTML = '';
    let d;
    try { d = await q('omni_getnonfungibletokendata', [id, k]); } catch (err) { if (my === seq) { pic.innerHTML = ''; kv.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; } return; }
    if (my !== seq || !el.isConnected) return;
    const t = (Array.isArray(d) ? d[0] : d) || {};
    const read = await TD.view(pic, t.grantdata, () => my === seq).catch(() => false);
    if (my !== seq || !el.isConnected) return;
    if (!read) pic.innerHTML = '';
    kv.innerHTML = kvh([['Owner', t.owner ? `<span class="mono">${e(t.owner)}</span>` : ''], ['Data', read ? '' : e(t.grantdata || '')], ['Issuer data', e(t.issuerdata || '')], ['Holder data', e(t.holderdata || '')]])
      + (read ? `<details class="omore"><summary>Stored data</summary><pre class="opre">${e(t.grantdata)}</pre></details>` : '');
  };
  el.querySelectorAll('[data-d]').forEach((b) => { b.onclick = () => show(Math.min(max(), Math.max(1, n + Number(b.dataset.d)))); });
  inp.onchange = () => show(/^\d+$/.test(inp.value.trim()) ? Number(inp.value.trim()) : NaN);
  let sig = JSON.stringify(info().ranges);
  el._again = () => {   // nach einem Block: hat sich mein Bestand geaendert, auch die Angaben neu holen
    const now = JSON.stringify(info().ranges);
    if (now !== sig && document.activeElement !== inp) { sig = now; show(n); } else own();
  };
  show(n);
}

// ------------------------------------------------------------------ Verlauf
/** Was eine Zeile im Verlauf zeigt (User 2026-12-17): Menge mit Vorzeichen nur, wo sich das Guthaben dieser Adresse
 *  aendert; Angebot und Reservierung bewegen nichts; Anlegen bringt Token; an sich selbst heisst "yourself". */
export function histLine(t, addr) {
  const out = t.sendingaddress === addr;
  const buys = Array.isArray(t.purchases) ? t.purchases : null;
  const ref = t.referenceaddress || buys?.[0]?.referenceaddress || '';
  const to = (r) => (r === addr ? 'to yourself' : `to ${r}`);
  const ty = t.type_int, amt = t.amount;
  if (buys) {
    return { what: buys.map((p) => `${out ? '+' : '−'}${p.amountbought} #${p.propertyid}`).join(' '), cls: out ? 'pos' : 'neg', who: out ? `paid to ${ref}` : `from ${t.sendingaddress}` };
  }
  if (ty === 22) return { what: out ? `reserves ${amt}` : `reserved ${amt}`, cls: '', who: out ? `from seller ${ref}` : `reserved by ${t.sendingaddress}` };
  if (ty === 20) {
    const want = t.litecoindesired ?? t.bitcoindesired;
    return { what: t.action === 'cancel' ? 'offer cancelled' : `offers ${amt}${want !== undefined ? ` for ${want} tLTC` : ''}`, cls: '', who: t.action === 'update' ? 'offer updated' : '' };
  }
  if ([50, 51, 54].includes(ty)) return { what: amt !== undefined && Number(amt) > 0 ? `+${amt}` : '', cls: 'pos', who: 'created' };
  if (ty === 55) {
    if (ref === addr) return { what: `+${amt}`, cls: 'pos', who: out ? 'granted to yourself' : `granted by ${t.sendingaddress}` };
    return { what: `grants ${amt}`, cls: '', who: to(ref) };
  }
  if (amt === undefined) return { what: '', cls: '', who: out ? (ref ? to(ref) : '') : `from ${t.sendingaddress}` };
  if (out && ref === addr) return { what: String(amt), cls: '', who: 'to yourself' };
  return { what: `${out ? '−' : '+'}${amt}`, cls: out ? 'neg' : 'pos', who: out ? (ref ? to(ref) : '') : `from ${t.sendingaddress}` };
}

async function drawHistory(body, addr) {
  const my = st;
  let list;
  try { list = await q('omni_listtransactions', [addr, 50, 0, 0, 999999999]); } catch (err) { if (st === my && body.isConnected) silent(body, err); return; }
  if (st !== my || !body.isConnected) return;
  if (!Array.isArray(list) || !list.length) { put(body, '<div class="empty"><p>No Omni transactions on this address yet.</p></div>'); return; }
  put(body, `<div class="list log">${list.map((t) => {
    const unconf = !t.confirmations;
    const state = unconf ? '<span class="tag wait">unconfirmed</span>' : t.valid === false ? `<span class="tag warnt">invalid</span>` : '<span class="tag ok">valid</span>';
    const { what, cls, who } = histLine(t, addr);
    return `<a class="li" href="${e(xurl(`tx/${t.txid}`))}" target="_blank" rel="noopener"><div><b>${e(t.type || `type ${t.type_int}`)}</b> ${state}
      <div class="muted small">${t.propertyid !== undefined ? `<span class="mono">#${e(t.propertyid)}</span> · ` : ''}${unconf ? 'waiting for a block' : `Block ${e(Number(t.block).toLocaleString('en-US'))}`}${who ? ` · <span class="mono brk">${e(who)}</span>` : ''}</div>
      ${t.valid === false && t.invalidreason ? `<div class="msg err small">${e(t.invalidreason)}</div>` : ''}<div class="muted small mono">${e(String(t.txid).slice(0, 20))}…</div></div>
      <div class="amt ${cls}">${e(what)}</div></a>`;
  }).join('')}</div>`);
}

// ------------------------------------------------------------------ Aktionen (rechts)
// Feld: k = Parametername von OmniLite (mit "_" vorne nur fuer die Seite), kind: to, amt, int, text, hex, eco, bool, sel, prop
// (Auswahl einer Property), fee (eigene Adresse fuer die Gebuehr), date (Unix-Zeit), note (nur Text).
// Weitere: def, opt, empty (leer = ''), help, more (unter "More options"), show(v) (nur sichtbar, wenn), opts, filter, none.
const F = (k, label, kind, extra = {}) => ({ k, label, kind, ...extra });
const REF = F('referenceamount', 'Reference amount in tLTC (optional)', 'amt', { opt: true, more: true, coin: true, help: 'tLTC sent to the receiver with the tokens; default is the minimum (0.0000546 legacy / 0.000054 P2SH). At most 0.01.' });
const FUNDED = F('_funded', 'Pay the fee from another of my addresses', 'bool');
const FEEADDR = F('feeaddress', 'Fee address (yours)', 'fee', { show: (v) => v._funded });
const FUNDNOTE = F('_fnote', '', 'note', { show: (v) => v._funded, html: 'All tLTC of the sending address are spent; the fee address pays the rest and gets the change (as OmniLite does).' });
const NOFUND = (f) => ({ ...f, show: (v) => !v._funded });

// Neue Token und NFTs tragen nur noch die ID einer Inschrift (Nutzer 2026-12-24): sie sagt selbst, was sie ist
const INSC_HELP = 'Picture or description of the token: an inscription that is already in a block. Only its ID is stored, and it can never be changed later. Leave it empty for none.';

/** Kurze Erklaerung "Was macht das?" je Aktion (oben im Formular) */
const HELP = {
  create: 'Creates a new token (an Omni “property”) on Litecoin testnet. Your address becomes its issuer. The kind decides how the supply works – see the note below the kind.',
  sendall: 'Moves every token you hold in the chosen ecosystem to one address in a single transaction (Omni type 4). tLTC itself is not moved, only Omni tokens.',
  buy: 'Takes a sell offer from the Omni DEx (decentralized exchange): tokens are traded directly against tLTC, without a middleman.',
  anydata: 'Writes any data you like permanently into the blockchain as an Omni transaction (type 200) – for example a note, a hash of a document as proof of existence, or a message to another address. No tokens and no balances change. Enter the data as hex (e.g. “48656c6c6f” = “Hello”). Without a receiver the sender itself counts as receiver.',
  send: 'Sends tokens of this property from your address to another address (Omni type 0 “simple send”; NFTs: type 5). The receiver needs no special wallet – any legacy or P2SH address works.',
  dex: 'Offers tokens for tLTC on the Omni DEx. The tokens are reserved while the offer is open. A buyer first “accepts” (reserves a part), then pays you tLTC within the payment window; only then do the tokens move.',
  hdata: 'Stores text on NFTs you own (holder data), e.g. a name or a note. The issuer cannot change it. It stays on the token when you send it on; the next owner can overwrite it.',
  grant: 'Creates new tokens of this managed property (“mint”) and gives them to you or another address. Only the issuer can do this.',
  revoke: 'Destroys tokens of this managed property from your own balance (“burn”). They are gone for good; the total supply shrinks.',
  issuer: 'Hands the issuer role of this token to another address. From then on only the new issuer can mint, burn, freeze or change issuer data.',
  freezing: 'Freezing lets the issuer block single addresses from moving this token (useful e.g. for regulated tokens). Turning it on takes effect with the block the transaction is in; turning it off unfreezes all frozen addresses at once.',
  freeze: 'Freeze blocks an address: it can no longer send this token until it is unfrozen. Unfreeze lifts the block. The amount field is required by OmniLite but ignored – freezing always applies to the whole balance of that address.',
  idata: 'Stores text on a range of NFTs as issuer data (e.g. serial number, link to an image). Only the issuer can set it; holders cannot change it.',
  close: 'Ends the crowdsale right now, before its deadline. Nobody can buy in afterwards; this cannot be undone.',
  sto: 'Send to owners (STO): distributes an amount of this token to all holders of a property, in proportion to their balance – like a dividend. OmniLite charges a small fee in OMNI/TOMNI per receiver; nobody holds OMNI on Litecoin testnet, so OmniLite refuses this here.',
  dexpay: 'Second step of a DEx purchase: pay the seller the tLTC for the tokens you accepted, within the payment window. If the window runs out, the reservation lapses.',
};
// Litecoin main: wo OmniLite dort anders ist als auf den Testnetzen (Feature 18 aus: tx.cpp 2269-2277)
const ISSUERDATA_WARN = 'On Litecoin anyone can overwrite issuer data, not only the issuer – OmniLite does not check it there. Do not rely on it.';
const HELP_MAIN = {
  idata: 'Stores text on a range of NFTs as issuer data (e.g. serial number, link to an image).',
  issuer: 'Hands the issuer role of this token to another address. From then on only the new issuer can mint, burn or freeze.',
};
const helpOf = (k) => (site().main && HELP_MAIN[k]) || HELP[k];
const KIND_HELP = {
  fixed: 'Fixed supply: all tokens are created now and go to you. Nobody can create more later.',
  managed: 'Managed: starts with 0 tokens. As issuer you can mint (create) and burn (destroy) tokens at any time, and optionally freeze addresses.',
  nft: 'NFT: managed property whose tokens are unique and numbered (#1, #2, …). Each token can carry issuer data and holder data.',
  crowd: 'Crowdsale: others send you a desired property (e.g. TOMNI or another token) and automatically get new tokens of this property in return, until the deadline.',
};
const DEXF = (o) => [F('amountforsale', 'Amount for sale', 'amt', { def: o?.amountavailable }), F('amountdesired', 'tLTC desired (for the whole amount)', 'amt', { def: o?.litecoindesired, coin: true }),
  F('paymentwindow', 'Payment window (blocks, 1–255)', 'int', { def: o?.timelimit ?? '20' }), F('minacceptfee', 'Minimum accept fee (tLTC)', 'amt', { def: o?.minimumfee ?? '', coin: true, help: `Buyers pay at least this as network fee for their reservation (to miners, not to you). Default: what a reservation (about ${ACCEPT_VB} vByte) costs at the chain's minimum rate.` })];
// Mindestgebuehr eines Accepts nach vByte (User 2026-12-17): ein Accept von Legacy misst 254-255 vByte (tLTC, tBTC)
const ACCEPT_VB = 255;
export const acceptMinFee = (rate) => sat8(BigInt(Math.ceil(ACCEPT_VB * rate)));
const dexpayNote = () => (site().exodus ? `An LTC payment to the seller within the payment window, marked with ${sat8(site().exodus.sats)} LTC to the Exodus address so the Omni layer books it. That small amount is gone.`
  : 'A tLTC payment to the seller within the payment window, marked with an empty “omni” OP_RETURN so the Omni layer books it.');
const ranges = (info) => info.ranges.map((r) => `#${r.tokenstart}–#${r.tokenend}`).join(', ');
const offerLabel = (o) => `${(st.info?.id === Number(o.propertyid) ? st.info.p.name : names.get(`${NET}:${Number(o.propertyid)}`) || (plist() || []).find((x) => Number(x.propertyid) === Number(o.propertyid))?.name) || 'Property'} #${o.propertyid} · ${o.amountavailable} for ${o.litecoindesired} tLTC · ${String(o.seller).slice(0, 10)}…`;

/** Kaufen auf dem DEx: Angebote anderer (aus den Details, sonst alle frisch geladen) */
function actBuy(addr, given) {
  const a = { k: 'buy', t: 'Buy on DEx', btns: [{ t: 'Accept offer', fn: 'dexaccept' }], offers: null,
    note: 'Accepting reserves the tokens for you; then you pay the seller in tLTC within the payment window (“Pay” in the token details).' };
  const setup = (list) => {
    a.offers = list.filter((o) => o.seller !== addr);
    const pick = a.offers.find((o) => o.txid === st.pre.offer) || a.offers[0];
    if (!pick) { a.empty = 'No active DEx offers from other addresses right now.'; return; }
    a.f = [F('_offer', 'Offer', 'sel', { opts: a.offers.map((o) => [o.txid, offerLabel(o)]), def: pick.txid }),
      F('_pic', '', 'slot'),
      F('amount', 'Amount to buy', 'amt', { def: pick.amountavailable }),
      F('override', 'Override the minimum-fee and payment-window checks (careful!)', 'bool', { more: true })];
  };
  a.f = [];
  if (given) setup(given);
  else a.prep = async () => {
    const [l] = await Promise.all([q('omni_getactivedexsells').catch(() => []), site().main ? null : props().catch(() => [])]);
    const list = Array.isArray(l) ? l : [];
    if (site().main) await namesFor(list.map((o) => o.propertyid));
    setup(list);
  };
  // Bild und Beschreibung des gewaehlten Angebots (nur wo mehrere Token zur Wahl stehen: in den Details stehen sie schon)
  const pic = async (box) => {
    const at = box.querySelector('#of-_pic'), sel = box.querySelector('#of-_offer');
    if (!at || given) return;
    const o = a.offers.find((x) => x.txid === sel.value), now = () => at.isConnected && sel.value === o?.txid;
    at.innerHTML = '';
    if (!o) return;
    const data = await propData(o.propertyid).catch(() => '');
    if (now() && !await TD.view(at, data, now).catch(() => true) && data && now()) at.innerHTML = `<p class="muted small brk">${e(data)}</p>`;
  };
  a.onready = pic;
  a.onchange = (box, ev) => { if (ev.target.id === 'of-_offer') { const o = a.offers.find((x) => x.txid === ev.target.value); if (o) KIT.put(box.querySelector('#of-amount'), o.amountavailable); pic(box); } };
  a.map = (v) => { const o = a.offers.find((x) => x.txid === v._offer); if (!o) throw new Error('Please pick an offer.'); return { toaddress: o.seller, propertyid: Number(o.propertyid), amount: v.amount, override: !!v.override }; };
  return a;
}

/** Litecoin main: "Send all" bewegt bei NFTs nur das Guthaben, die Nummern bleiben beim Absender (OmniLite tx.cpp 1192-1241,
 *  kein MoveNonFungibleTokens). Nur eine Warnung im Formular und auf der Karte, keine Sperre (Nutzer 2026-12-22). */
async function nftWarning(addr) {
  const what = '“Send all” moves only their balance: the token numbers stay with this address, and balance and numbers no longer match. Use “Send” in the details of each NFT property instead.';
  const held = await q('omni_getnonfungibletokens', [addr]).catch(() => null);
  return !Array.isArray(held) ? `If this address holds NFTs: ${what}` : held.length ? `This address holds NFTs (${held.map((x) => `#${x.propertyid}`).join(', ')}). ${what}` : '';
}
/** "Send all": das Oekosystem, in dem hier Token liegen; nur wenn in beiden welche liegen, waehlt man (C3). Die Karte zaehlt sie auf */
function actSendAll(addr, home) {
  const eco = F('ecosystem', 'All tokens of the ecosystem', 'eco', { def: home });
  const a = { k: 'sendall', t: 'Send all tokens', btns: [{ t: 'Next', fn: (v) => (v._funded ? 'funded_sendall' : 'sendall') }],
    f: [F('toaddress', 'To (legacy or P2SH address)', 'to'), eco, FUNDED, FEEADDR, FUNDNOTE, NOFUND(REF)] };
  a.prep = async () => {
    const r = await X.api('/api/omni/wallet', { addresses: [addr], chain: NET });
    const has = (r.addresses?.[0]?.tokens || []).filter((t) => num(t.available) > 0), of = (k) => has.filter((t) => isTestEco(t.propertyid) === (k === 2));
    const main = of(1), test = of(2);
    a.empty = has.length ? '' : 'There are no tokens to send on this address.';
    eco.def = main.length && !test.length ? 1 : test.length && !main.length ? 2 : home;
    eco.more = !main.length || !test.length;
    a.lines = (p) => [['Tokens', of(Number(p.ecosystem)).map((t) => `${t.available} ${t.name || 'Property'} #${t.propertyid}`).join(', ') || 'none']];
    a.warn = site().main ? await nftWarning(addr) : '';
  };
  return a;
}

/** Ohne gewaehlten Token */
function generalActions(addr) {
  const K = (v) => v._kind;
  const notNft = (v) => K(v) !== 'nft';
  const home = site().main ? 1 : 2;   // echtes Geld: das echte Oekosystem (C3)
  return [
    { k: 'create', t: 'Create token', btns: [{ t: 'Next', fn: (v) => ({ fixed: 'issuancefixed', managed: 'issuancemanaged', nft: 'issuancemanaged', crowd: 'issuancecrowdsale' })[v._kind] }],
      f: [F('_kind', 'Kind', 'sel', { opts: [['fixed', 'Fixed supply'], ['managed', 'Managed (mint/burn later)'], ['nft', 'NFT (non-fungible, managed)'], ['crowd', 'Crowdsale']] }),
        ...Object.entries(KIND_HELP).map(([k, h]) => F(`_kh${k}`, '', 'note', { show: (v) => K(v) === k, html: h })),
        F('ecosystem', 'Ecosystem', 'eco', { more: true, def: home }), F('name', 'Name', 'text'),
        F('_div', 'Divisible (8 decimal places)', 'bool', { def: true, show: notNft }),
        F('amount', 'Number of tokens', 'amt', { show: (v) => K(v) === 'fixed' }),
        F('propertyiddesired', 'Desired property (same ecosystem)', 'prop', { show: (v) => K(v) === 'crowd', filter: (v, x) => isTestEco(x.propertyid) === (String(v.ecosystem) === '2') }),
        F('tokensperunit', 'Tokens per unit invested', 'amt', { show: (v) => K(v) === 'crowd' }),
        F('deadline', 'Deadline', 'date', { show: (v) => K(v) === 'crowd', help: `OmniLite compares the deadline with the block time, not the clock.${site().main ? '' : ' Litecoin testnet block times often run hours ahead of real time, so pick a deadline well after the time of the latest block.'}` }),
        F('earlybonus', 'Early bird bonus (% per week, 0–255)', 'int', { def: '0', show: (v) => K(v) === 'crowd' }),
        F('issuerpercentage', 'Percentage for the issuer (0–255)', 'int', { def: '0', show: (v) => K(v) === 'crowd' }),
        F('_cnote', '', 'note', { show: (v) => K(v) === 'crowd', html: 'To take part in a crowdsale, others send the desired property to the issuer.' }),
        F('category', 'Category', 'text', { empty: true }), F('subcategory', 'Subcategory', 'text', { empty: true }),
        F('url', 'URL', 'text', { empty: true }), F('data', 'Inscription (optional)', 'insc', { empty: true, help: INSC_HELP })],
      map: (v) => {
        const out = strip(v);
        out.type = v._kind === 'nft' ? 5 : v._div ? 2 : 1;
        out.previousid = 0;
        return out;
      } },
    actSendAll(addr, home),
    actBuy(addr, null),
    { k: 'anydata', t: 'Send data', btns: [{ t: 'Next', fn: 'anydata' }], f: [F('data', 'Data (hex)', 'hex'), F('toaddress', 'Receiver (optional)', 'to', { opt: true })] },
  ];
}

/** Mit gewaehltem Token: nur was zu Token und Rolle passt */
function tokenActions(info, addr) {
  const { id, p } = info;
  const managed = !!p.managedissuance;
  const fixed = { propertyid: id };
  // genau das NFT, das man ansieht (C5); mehrere in einer Reihe unter "More options"
  const inRange = (k) => info.ranges.some((r) => k >= Number(r.tokenstart) && k <= Number(r.tokenend));
  const upTo = F('tokenend', 'Up to number (several in a row)', 'int', { opt: true, more: true, help: 'Leave it empty for just the one number above.' });
  const nftRange = (extra = []) => [F('tokenstart', 'NFT number', 'int', { def: st.pre.nft || (inRange(st.nft) ? st.nft : info.ranges[0]?.tokenstart), help: info.ranges.length ? `Yours: ${ranges(info)}` : '' }), upTo, ...extra];
  const row = (v) => ({ ...strip(v), tokenend: v.tokenend || v.tokenstart });
  const A = [];
  if (info.holder) {
    A.push(info.nft
      ? { k: 'send', t: 'Send', fixed, map: row, btns: [{ t: 'Next', fn: 'sendnonfungible' }], f: [F('toaddress', 'To (legacy or P2SH address)', 'to'), ...nftRange([REF])] }
      : { k: 'send', t: 'Send', fixed, btns: [{ t: 'Next', fn: (v) => (v._funded ? 'funded_send' : 'send') }],
        f: [F('toaddress', 'To (legacy or P2SH address)', 'to'), F('amount', 'Amount', 'amt', { help: info.tok ? `Available: ${info.tok.available}` : '' }), FUNDED, FEEADDR, FUNDNOTE, NOFUND(REF)] });
  }
  if (info.holder || info.mine) {
    const o = info.mine;
    A.push({ k: 'dex', t: 'Sell on DEx', fixed: { propertyidforsale: id }, f: DEXF(o),
      note: o ? `Your active offer: <b>${e(o.amountavailable)}</b> for <b>${e(o.litecoindesired)} tLTC</b>, window ${e(o.timelimit)} blocks, min. fee ${e(o.minimumfee)} tLTC${num(o.amountaccepted) ? `, ${e(o.amountaccepted)} accepted` : ''}.`
        : 'One active offer per address (OmniLite rule). Buyers accept it and then pay in tLTC.',
      btns: o ? [{ t: 'Update', fn: 'updatedexorder', title: 'Update sell offer' }, { t: 'Cancel offer', fn: 'canceldexorder', alt: true, bare: true, title: 'Cancel sell offer' }]
        : [{ t: 'Create offer', fn: 'newdexorder', title: 'New sell offer' }] });
  }
  if (info.nft && info.holder) {
    A.push({ k: 'hdata', t: 'Set holder data', fixed: { ...fixed, issuer: false }, map: row, btns: [{ t: 'Next', fn: 'setnonfungibledata' }],
      note: 'Holder data is a note of the owner – the NFT must be on this address.', f: nftRange([F('data', 'Data', 'text', { empty: true })]) });
  }
  if (info.issuer) {
    if (managed) {
      A.push({ k: 'grant', t: 'Mint', fixed, btns: [{ t: 'Next', fn: 'grant', title: 'Mint (grant)' }],
        f: [F('toaddress', 'To (optional, default: yourself)', 'to', { opt: true }), F('amount', info.nft ? 'Number of tokens' : 'Amount', 'amt'),
          ...(info.nft ? [F('grantdata', 'Inscription for the new tokens (optional)', 'insc', { opt: true, help: INSC_HELP })] : [])] });
      A.push({ k: 'revoke', t: 'Burn', fixed, btns: [{ t: 'Next', fn: 'revoke', title: 'Burn (revoke)' }], f: [F('amount', 'Amount', 'amt'), F('memo', 'Memo (optional)', 'text', { opt: true })] });
    }
    A.push({ k: 'issuer', t: 'Transfer ownership', fixed, btns: [{ t: 'Next', fn: 'changeissuer', title: 'Transfer ownership' }],
      note: 'The new issuer can manage the token from then on – you cannot take it back.', f: [F('toaddress', 'New issuer', 'to')] });
    if (managed) {
      const on = !!p.freezingenabled;
      A.push({ k: 'freezing', t: on ? 'Disable freezing' : 'Enable freezing', fixed, f: [],
        note: on ? 'Freezing is enabled: you can freeze tokens of an address.' : 'Freezing is disabled. Once the transaction that enables it is in a block, you can freeze addresses.',
        btns: [{ t: on ? 'Disable freezing' : 'Enable freezing', fn: on ? 'disablefreezing' : 'enablefreezing' }] });
      A.push({ k: 'freeze', t: 'Freeze / Unfreeze', fixed, f: [F('toaddress', 'Address', 'to'), F('amount', 'Amount', 'amt')],
        note: on ? '' : 'Freezing is not enabled for this token – enable it first, otherwise the transaction is invalid.',
        btns: [{ t: 'Freeze', fn: 'freeze', title: 'Freeze tokens of an address' }, { t: 'Unfreeze', fn: 'unfreeze', alt: true, title: 'Unfreeze tokens of an address' }] });
    }
    if (info.nft) {
      A.push({ k: 'idata', t: 'Set issuer data', any: true, warn: site().main ? ISSUERDATA_WARN : '', fixed: { ...fixed, issuer: true }, map: row, btns: [{ t: 'Next', fn: 'setnonfungibledata' }],
        f: [F('tokenstart', 'NFT number', 'int', { def: st.nft || 1, help: `1 to ${p.totaltokens}` }), upTo, F('data', 'Data', 'text', { empty: true })] });
    }
    if (info.c?.active) A.push({ k: 'close', t: 'Close crowdsale', fixed, f: [], btns: [{ t: 'Close crowdsale', fn: 'closecrowdsale' }] });
  }
  // Litecoin main: STO kostet OMNI, davon gibt es dort 0 - nicht angeboten
  if (info.holder && !info.nft && !site().main) {
    A.push({ k: 'sto', t: 'Send to owners', fixed, btns: [{ t: 'Next', fn: 'sto', title: 'Send to owners (STO)' }],
      f: [F('amount', 'Amount to distribute', 'amt'), F('distributionproperty', 'Distribute to holders of', 'prop', { opt: true, none: 'This token (default)' })] });
  }
  if (info.offers.some((o) => o.seller !== addr)) A.push(actBuy(addr, info.offers));
  if (info.accepts.length) {
    const due = info.accepts.filter((x) => !isPaid(x)), pick = due.find((x) => x.seller === st.pre.seller) || due[0];
    A.push(!pick ? { k: 'dexpay', t: 'Pay for accept', f: [], btns: [], empty: 'Paid. The payment waits for its block, then the tokens are yours.' }
      : { k: 'dexpay', t: 'Pay for accept', note: dexpayNote(), btns: [{ t: 'Next', fn: 'dexpay', title: 'Pay for an accepted offer' }],
        f: [F('_seller', 'Seller', 'sel', { opts: due.map((x) => [x.seller, `${x.seller} · ${x.amount} tokens · ${x.blocksleft} blocks left`]), def: pick.seller }),
          F('amount', 'tLTC to pay', 'amt', { def: rest(pick), coin: true })],
        onchange: (box, ev) => { if (ev.target.id === 'of-_seller') KIT.put(box.querySelector('#of-amount'), rest(due.find((x) => x.seller === ev.target.value))); },
        map: (v) => ({ toaddress: v._seller, propertyid: id, amount: v.amount }) });
  }
  return A;
}

/** Die offene NFT-Aktion folgt der Nummer, die man ansieht, solange niemand selbst eine eingetragen hat (C5) */
function nftForm(n, own) {
  const i = actEl()?.querySelector('#of-tokenstart'), box = i?.closest('.obox');
  if (i && box._draft && !('of-tokenstart' in box._draft) && (own || box._act.any)) i.value = String(n);
}

/** Die Box rechts (in "Send", wenn der Reiter "Tokens" offen ist). `quiet`: nach einem Block, nur wenn sich etwas geaendert hat */
export function actionsPane(el, quiet = false) {
  if (!el || el.classList.contains('hidden')) return;
  const a = use(el);
  if (!a) { el.dataset.sig = ''; noAddr(el); return; }
  const addr = a.address, i = st.info;
  let head, list;
  if (st.detail) {
    head = `<p class="otok"><span>Token: <b>${e(i?.p?.name || 'Property')}</b> <span class="muted mono">#${e(st.detail)}</span></span><button type="button" class="link" id="oall">Back to all tokens</button></p>`;
    if (!i) {
      el.dataset.sig = '';
      el.innerHTML = `${head}<p class="muted">Loading …</p>`;
      el.querySelector('#oall').onclick = backToAll;
      return;
    }
    list = tokenActions(i, addr);
  } else {
    head = '<p class="muted small">Choose a token in the middle for its actions, or:</p>';
    list = generalActions(addr);
  }
  const sig = JSON.stringify([st.key, st.detail, list.map((x) => x.k), i && [i.mine, i.p.freezingenabled, i.p.totaltokens, i.tok, i.ranges, i.offers.map((o) => [o.txid, o.amountavailable]), i.accepts.map((x) => [x.seller, x.amounttopay, x.blocksleft, String(x.way)])]]);
  if (quiet && sig === el.dataset.sig) return;
  el.dataset.sig = sig;
  const cur = list.find((x) => x.k === st.acts.get(st.detail)) || list[0];
  // Schreibmarke und Formular ueberstehen das Neuzeichnen: das alte bleibt stehen, bis das neue fertig ist
  const on = document.activeElement, spot = quiet && el.contains(on) && on.id ? [on.id, on.selectionStart, on.selectionEnd] : null;
  const old = quiet ? el.querySelector('#oform') : null;
  el.innerHTML = `${head}${list.length ? `<div class="chips oacts">${list.map((x) => `<button type="button" data-a="${x.k}" class="${x === cur ? 'on' : ''}">${e(x.t)}</button>`).join('')}</div><div id="oform"></div>`
    : '<p class="muted">Nothing to do with this token from this address: you neither hold nor issued it, and nobody offers it on the DEx.</p>'}`;
  if (old && old.dataset.k === cur?.k) el.querySelector('#oform').replaceWith(old);
  el.querySelector('#oall')?.addEventListener('click', backToAll);
  el.querySelectorAll('.oacts button').forEach((b) => { b.onclick = () => { st.acts.set(st.detail, b.dataset.a); st.pre = {}; actionsPane(el); }; });
  if (cur) drawForm(el.querySelector('#oform'), addr, cur, spot);
}

function field(f, addr) {
  const id = `of-${f.k}`;
  const v = f.def ?? '';
  const help = f.help ? `<p class="muted small">${e(f.help)}</p>` : '';
  const lbl = `<label for="${id}">${e(f.label)}</label>`;
  const opt = (val, t) => `<option value="${e(val)}"${String(val) === String(v) ? ' selected' : ''}>${e(t)}</option>`;
  let h;
  switch (f.kind) {
    case 'slot': h = `<div id="${id}" class="tdview"></div>`; break;
    case 'insc': h = `${lbl}<select id="${id}-own" data-late class="hidden" aria-label="Your inscriptions"></select><input id="${id}" class="oinsc" autocapitalize="none" spellcheck="false" placeholder="Inscription ID"><div class="tdview"></div><p class="msg wait oinscmsg"></p>
      <div class="row"><button type="button" class="link oinscnew">New inscription …</button></div>${help}`; break;
    case 'note': h = `<p class="muted small">${e(f.html)}</p>`; break;
    case 'eco': h = `${lbl}<select id="${id}">${opt(1, 'Main ecosystem (1)')}${opt(2, 'Test ecosystem (2)')}</select>${help}`; break;
    case 'sel': h = `${lbl}<select id="${id}">${f.opts.map(([k, t]) => opt(k, t)).join('')}</select>${help}`; break;
    case 'prop': if (site().main) { h = `${lbl}<div class="inrow"><input id="${id}" class="opid" inputmode="numeric" autocapitalize="none" spellcheck="false" placeholder="Property ID"><span class="muted small opname"></span></div>${help}`; break; }
      h = `${lbl}<select id="${id}" data-late><option value="">${e(f.none || 'Loading …')}</option></select>${help}`; break;
    case 'bool': h = `<label class="ocheck"><input type="checkbox" id="${id}"${f.def ? ' checked' : ''}> ${e(f.label)}</label>${help}`; break;
    case 'fee': h = `${lbl}<select id="${id}">${addrs().filter((a) => a.address !== addr).map((a) => `<option value="${e(a.address)}">${e(W.TYPE_NAMES[a.type])} · ${e(a.address)}${a.confirmed != null ? ` · ${(Number(a.confirmed) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 })} tLTC` : ''}</option>`).join('')}</select>${help}`; break;
    case 'date': h = `${lbl}<input id="${id}" type="datetime-local">${help}`; break;
    case 'hex': h = `${lbl}<textarea id="${id}" rows="3" autocapitalize="none" spellcheck="false"></textarea>${help}`; break;
    default: h = `${lbl}<input id="${id}" autocapitalize="none" spellcheck="false" value="${e(v)}"${f.kind === 'int' ? ' inputmode="numeric"' : f.kind === 'amt' ? ' inputmode="decimal"' : ''}>${f.kind === 'to' ? `<div class="chips own" id="${id}-own"></div>` : ''}${help}`;
  }
  return `<div class="ofld" data-k="${f.k}">${h}</div>`;
}

/** die rohen Werte (fuer show/filter) */
function raw(box, act) {
  const v = {};
  for (const f of act.f) { const el = box.querySelector(`#of-${f.k}`); if (el) v[f.k] = f.kind === 'bool' ? el.checked : el.value; }
  return v;
}
function fillProps(box, act, v) {
  if (!plist() || site().main) return;
  for (const f of act.f.filter((x) => x.kind === 'prop')) {
    const el = box.querySelector(`#of-${f.k}`);
    if (!el) continue;
    const list = plist().filter((x) => !f.filter || f.filter(v, x));
    const key = list.map((x) => x.propertyid).join(',');
    if (el.dataset.key === key) continue;
    el.dataset.key = key;
    const keep = box._draft?.[el.id] ?? el.value;
    el.innerHTML = `${f.none ? `<option value="">${e(f.none)}</option>` : list.length ? '' : '<option value="">No property in this ecosystem</option>'}${list.map((x) => `<option value="${e(x.propertyid)}">${e(x.name || 'Property')} #${e(x.propertyid)}</option>`).join('')}`;
    if ([...el.options].some((o) => o.value === keep)) el.value = keep;
  }
}
function sync(box, act) {
  const v = raw(box, act);
  for (const f of act.f) if (f.show) box.querySelector(`.ofld[data-k="${f.k}"]`)?.classList.toggle('hidden', !f.show(v));
  const more = box.querySelector('.omore');
  if (more) more.classList.toggle('hidden', ![...more.querySelectorAll('.ofld')].some((x) => !x.classList.contains('hidden')));
  fillProps(box, act, v);
}

async function drawForm(host, addr, act, spot = null) {
  const my = st, key = `${st.key} ${st.detail || ''} ${act.k}`, fresh = Object.keys(st.pre).length > 0;
  host.dataset.k = act.k;
  if (act.prep) {
    if (!host.firstChild) host.innerHTML = '<p class="muted">Loading …</p>';
    try { await act.prep(); } catch (err) { if (host.isConnected) host.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
    if (!host.isConnected || st !== my) return;
  }
  st.pre = {};
  const tokLine = st.detail && st.info ? `<p class="muted small">${e(act.t)} · <b>${e(st.info.p.name || 'Property')}</b> <span class="mono">#${e(st.detail)}</span> from your ${e(W.TYPE_NAMES[typeNow()])} address <span class="mono brk">${e(addr)}</span></p>`
    : `<p class="muted small">From your ${e(W.TYPE_NAMES[typeNow()])} address <span class="mono brk">${e(addr)}</span></p>`;
  const help = `${helpOf(act.k) ? `<p class="ohelp">${e(helpOf(act.k))}</p>` : ''}${act.warn ? `<p class="warnline">${e(act.warn)}</p>` : ''}`;
  if (act.empty) { host.innerHTML = `<div class="obox">${tokLine}${help}${act.note ? `<p class="muted small">${e(act.note)}</p>` : ''}<p class="muted">${e(act.empty)}</p></div>`; return; }
  const main = act.f.filter((f) => !f.more), more = act.f.filter((f) => f.more);
  host.innerHTML = `<div class="obox">${tokLine}${help}${act.note ? `<p class="muted small">${act.note.includes('<') ? act.note : e(act.note)}</p>` : ''}
    ${main.map((f) => field(f, addr)).join('')}
    ${more.length ? `<details class="omore"><summary>More options</summary>${more.map((f) => field(f, addr)).join('')}</details>` : ''}
    <label for="ofee">Network fee (sat/vByte)</label><div class="inrow"><input id="ofee" inputmode="decimal" autocomplete="off" value=""><button type="button" class="link hidden" id="ofeeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="ofeehint">Loading the fee level …</p>
    <div class="row">${act.btns.map((b, i) => `<button type="button" data-b="${i}"${b.alt ? ' class="alt"' : ''}>${e(b.t)}</button>`).join('')}</div><div class="oresult"></div></div>`;
  const box = host.querySelector('.obox'), $f = (id) => box.querySelector(`#${CSS.escape(id)}`);
  // was hier schon eingetragen war, steht wieder da (C16); gibt es eine Auswahl nicht mehr, faengt das Formular neu an
  const draft = fresh ? {} : drafts.get(key) || {}, was = Object.entries(draft).map(([id, v]) => [$f(id), v]).filter(([x]) => x);
  drafts.set(key, draft);
  box._draft = draft; box._act = act;
  KIT.remember(box);
  if (was.some(([x, v]) => x.tagName === 'SELECT' && !('late' in x.dataset) && ![...x.options].some((o) => o.value === v))) wipe(draft);
  else for (const [x, v] of was) { if (x.type === 'checkbox') x.checked = v; else x.value = v; if (x.closest('.omore')) x.closest('.omore').open = true; }
  const keep = (ev) => { const x = ev.target; if (x.id && !('late' in x.dataset && !x.value)) draft[x.id] = x.type === 'checkbox' ? x.checked : x.value; };
  box.addEventListener('input', keep);
  box.addEventListener('change', (ev) => { keep(ev); if (act.onchange) act.onchange(box, ev); sync(box, act); });
  sync(box, act);
  for (const x of act.f.filter((x) => x.kind === 'amt')) KIT.numLine($f(`of-${x.k}`), x.coin ? site().unit : '');
  if (act.k !== 'freeze') for (const x of act.f.filter((x) => x.kind === 'to')) X.own($f(`of-${x.k}-own`), $f(`of-${x.k}`), NET, typeNow());
  box._fee = KIT.feeField({ input: $f('ofee'), hint: $f('ofeehint'), use: $f('ofeeuse'), chain: NET });
  const mf = $f('of-minacceptfee');
  if (mf && !mf.value) KIT.level(NET).catch(() => null).then((lv) => { if (mf.isConnected && !mf.value) { mf.value = acceptMinFee(lv?.min || 1); mf.dispatchEvent(new Event('input')); } });
  // Litecoin main: die ID eintippen, der Name erscheint daneben
  box.querySelectorAll('.opid').forEach((i) => {
    const out = i.parentElement.querySelector('.opname');
    i.oninput = async () => {
      const v = i.value.trim();
      out.textContent = '';
      if (!/^\d+$/.test(v)) return;
      const n = await propName(v).catch((err) => err.message);
      if (i.value.trim() === v) out.textContent = n;
    };
    if (i.value) i.oninput();
  });
  box.querySelectorAll('.oinsc').forEach(inscField);
  act.onready?.(box);
  if (!site().main && act.f.some((f) => f.kind === 'prop')) props().then(() => { if (box.isConnected) sync(box, act); }).catch(() => { /* Auswahl bleibt leer */ });
  box.querySelectorAll('button[data-b]').forEach((b) => { b.onclick = () => submit(box, addr, act, act.btns[Number(b.dataset.b)]); });
  if (spot) { const x = $f(spot[0]); x?.focus({ preventScroll: true }); try { x?.setSelectionRange(spot[1], spot[2]); } catch { /* nicht jedes Feld hat eine Schreibmarke */ } }
}
const wipe = (draft) => { for (const k of Object.keys(draft)) delete draft[k]; };

/** Feld "Inscription": eigene Inschriften zur Auswahl (Native-SegWit-Adresse des Kontos), ID von Hand, Vorschau darunter */
function inscField(inp) {
  const own = inp.parentElement.querySelector('select'), pic = inp.parentElement.querySelector('.tdview'), msg = inp.parentElement.querySelector('.oinscmsg');
  const show = async () => {
    const v = inp.value.trim(), now = () => inp.isConnected && inp.value.trim() === v;
    pic.innerHTML = ''; msg.textContent = '';
    if (own.options.length) own.value = [...own.options].some((o) => o.value === TD.inscId(v)) ? TD.inscId(v) : '';
    if (!v) return;
    try { const id = await knownInsc(v); if (now()) await TD.view(pic, id, now); } catch (err) { if (now()) msg.textContent = err.message; }
  };
  inp.onchange = show;
  own.onchange = (ev) => { ev.stopPropagation(); KIT.put(inp, own.value); show(); };
  if (inp.value) show();
  inp.parentElement.querySelector('.oinscnew').onclick = () => document.querySelector('#ct [data-t="ord"]')?.click();
  const a = addrs().find((x) => x.type === 'native');
  if (!a) return;
  X.api('/api/ord/view', { chain: NET, address: a.address }).then((d) => {
    const l = d.inscriptions || [];
    if (!l.length || !own.isConnected) return;
    own.innerHTML = `<option value="">Choose one of yours …</option>${l.map((i) => `<option value="${e(i.id)}">#${e(i.number)} · ${e(i.content_type || '?')} · ${e(String(i.id).slice(0, 10))}…</option>`).join('')}`;
    own.classList.remove('hidden');
    own.value = [...own.options].some((o) => o.value === inp.value) ? inp.value : '';
  }).catch(() => { /* die ID laesst sich weiter eintippen */ });
}
/** Die volle ID einer Inschrift, die unser Index kennt; sonst ein Fehler (was gespeichert ist, bleibt fuer immer) */
async function knownInsc(v) {
  const id = TD.inscId(v);
  if (!id) throw new Error('This is not an inscription ID (64 characters, then i0).');
  try { await TD.content(id); } catch (err) { throw new Error(/no such inscription|not found/.test(err.message) ? 'Our index does not know this inscription. Is the ID right, and is it already in a block?' : `The inscription could not be checked: ${err.message}`); }
  return id;
}

const strip = (v) => Object.fromEntries(Object.entries(v).filter(([k]) => !k.startsWith('_')));

/** Die Werte des Formulars (nur sichtbare Felder) mit den Namen von OmniLite */
function values(box, act) {
  const out = {};
  for (const f of act.f) {
    if (f.kind === 'note' || box.querySelector(`.ofld[data-k="${f.k}"]`)?.classList.contains('hidden')) continue;
    const el = box.querySelector(`#of-${f.k}`);
    if (!el) continue;
    if (f.kind === 'bool') { out[f.k] = el.checked; continue; }
    if (f.kind === 'date') {
      if (!el.value) throw new Error(`${f.label}: please pick a date and time.`);
      out[f.k] = Math.floor(new Date(el.value).getTime() / 1000);
      continue;
    }
    const v = f.kind === 'amt' ? KIT.read(el) : String(el.value).trim();   // "5,000" ist nie still 5 (B10)
    if (!v) {
      if (f.empty) { out[f.k] = ''; continue; }
      if (f.opt) continue;
      throw new Error(`${f.label}: please fill in.`);
    }
    out[f.k] = v;
  }
  return out;
}

async function submit(box, addr, act, b) {
  const btns = [...box.querySelectorAll('button[data-b]')], res = box.querySelector('.oresult');
  const title = b.title || act.t, net = NET, main = site().main, fee = {}, who = X.acct();   // `who`: der Account bleibt bis zum Ende derselbe
  let fn, params;
  try {
    const v = b.bare ? {} : values(box, act);
    fn = typeof b.fn === 'function' ? b.fn(v) : b.fn;
    params = { ...(b.bare ? {} : act.map ? act.map(v) : strip(v)), ...(act.fixed || {}) };
    fee.rate = box._fee.rate(); fee.own = !!box._fee.own();
  } catch (err) { return X.msg(box, err.message); }
  let run = null;
  X.setBusy(true); btns.forEach((x) => { x.disabled = true; }); res.innerHTML = '';
  try {
    if (!b.bare) for (const f of act.f) if (f.kind === 'insc' && params[f.k]) params[f.k] = await knownInsc(params[f.k]);
    if (!await X.unlock(box)) return;
    await KIT.feeFor(net, fee);
    // die Schluessel aller Adressen dieses Accounts auf der Kette (Absender, Gebuehren-Adresse): nur hier im Browser
    const keys = myKeys(net, who);
    if (!keys[addr]) throw new Error('This address does not match your words – nothing sent.');
    // der oeffentliche Schluessel der Absender-Adresse: nur fuer Class B (er steht zuerst in jedem Multisig-Ausgang)
    const req = { ...params, fn, fromaddress: addr, pubkey: keys[addr].key.pub, chain: net };
    let offer, signed, auto;
    for (let ok = 'again'; ok === 'again';) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
      X.msg(box, 'Checking like OmniLite and building the transaction …', 'wait');
      [offer, signed] = await build(req, keys, fee.rate);
      X.msg(box, '', 'muted');
      // Accept (User 2026-12-17): danach zahlt die Seite selbst, sobald die Reservierung im Block steht - hoechstens so viel
      auto = fn === 'dexaccept' ? await autoPayPlan(net, params) : null;
      const d = offer.decoded || {}, eff = Math.max(signed.vsize, offer.tx.sigop_vsize || 0);
      const spent = offer.tx.inputs.reduce((a, i) => a + i.amount, 0) - offer.tx.outputs.filter((o) => offer.tx.inputs.some((i) => i.script === o.script)).reduce((a, o) => a + o.value, 0);
      const lines = [['Function', `${title} (type ${d.type_int ?? '?'})`], ...offer.lines, ...(act.lines?.(params) || []), ['From', `${offer.from} (${W.TYPE_NAMES[offer.kind] || offer.kind})`],
        ['Dry run', d.valid ? `valid – ${d.type || ''}` : 'not checked'], ['Size', `${signed.vsize} vByte${eff > signed.vsize ? ` – counted as ${eff} vByte for the fee (each multisig output counts 400: signature operations)` : ''}`],
        ['Fee', `${(offer.tx.fee / 1e8).toFixed(8)} tLTC${offer.min_fee ? ` (this offer asks at least ${(offer.min_fee / 1e8).toFixed(8)})` : ''}`],
        ['tLTC leaving your addresses', `${(Math.max(0, spent) / 1e8).toFixed(8)} tLTC (${fn === 'dexpay' ? 'price + fee' : 'fee + reference output'}${offer.tx.classb ? ' + multisig outputs' : ''}${exodusOut(offer.tx, net) ? ' + Exodus output' : ''})`],
        ...(act.warn ? [['Careful', act.warn]] : []),
        ...(offer.tx.classb ? [['Multisig outputs', `${multisigSum(offer.tx)} tLTC – reclaimed right after sending (a second transaction, ${net === 'btctest' ? '0.2' : '1'} sat/vByte)`]] : []),
        ...(auto ? [['Then automatically', `${main ? 'asks you to pay' : 'pays'} at most ${sat8(auto.max)} tLTC to ${auto.seller} as soon as the reservation is in a block (a second transaction with ${fee.own ? 'the same' : 'its own'} network fee, within ${auto.window} blocks). Keep this page open and unlocked – otherwise use “Pay …” in the tab Omnilayer.`]] : [])];
      if (offer.tx.classb && notes.list(net).length >= NOTES_MAX) throw new Error(`You have ${NOTES_MAX} Class B transactions whose multisig outputs are not reclaimed yet – reclaim them first (Tools → Reclaim multisig outputs).`);
      ok = await KIT.askFee(fee, (x) => X.confirmCard(box, `${title}?`, lines, 'Sign and send', { chain: net, fee: x }));
      if (!ok) { X.msg(box, 'Cancelled.', 'muted'); return; }
    }
    const note = (t) => X.msg(box, t, 'wait'), clB = offer.tx.classb, log = { ...entry(who, fn, title, offer), ...(clB ? { group: `omni ${KIT.txidOf(signed.hex)}` } : {}) };
    if (clB) run = KIT.begin(`${title}: a second transaction follows right away`);
    let r;
    try {
      // die Karte kann lange offen gewesen sein: eine Zahlung fuer eine abgelaufene Reservierung waere verloren
      if (fn === 'dexpay') r = await payNow(net, addr, params.toaddress, params.propertyid, units8(params.amount), offer, signed, note, log);
      else r = await KIT.sendTx('/api/omni/send', { offer: offer.offer, hex: signed.hex, chain: net }, { chain: net, note, log });
    } catch (err) {
      if (clB && err.unsure && err.txid) notes.add({ chain: net, txid: err.txid, fn, n: who.n });   // ging sie doch hinaus, holt man die Betraege damit zurueck
      throw err;
    }
    X.msg(box, '', 'muted');
    if (clB) notes.add({ ...(r.reclaim_note || { chain: net, txid: r.txid, fn }), n: who.n });
    const when = KIT.arrival(fee.rate, fee.level, 'It counts');
    res.innerHTML = `<p class="msg ok">Sent. ${e(when)} ${txo(r.txid)}</p>`;
    X.toast(`${title}: sent. ${when}`);
    KIT.clear(box); wipe(box._draft);
    // Class B (User 2026-12-16): gleich danach die Rueckholung der Multisig-Ausgaenge aus der txid, mit denselben Schluesseln
    if (clB) {
      try {
        const back = await reclaimOne(net, r.txid, keys, log);
        res.insertAdjacentHTML('beforeend', `<p class="msg ok">Multisig outputs reclaimed: ${(back.value / 1e8).toFixed(8)} tLTC back to ${e(offer.from)} – ${txa(back.txid, net)}</p>`);
      } catch (err) {
        res.insertAdjacentHTML('beforeend', `<p class="msg err">Reclaiming the multisig outputs did not go through: ${e(err.message)} This browser keeps the transaction ID – Tools → Reclaim multisig outputs.</p>`);
      }
    }
    if (auto) autoPay(net, r.txid, addr, who, auto, fee.own ? { rate: fee.rate, own: true } : {}, res);
    if (/^issuance/.test(fn)) waitNew(net, st.key, r.txid, params.name, fn !== 'issuancefixed' ? 'grant' : null);
  } catch (err) { X.msg(box, err.message); X.toast(loc(err.message, net), 'err'); } finally { run?.(); X.setBusy(false); btns.forEach((x) => { x.disabled = false; }); }
}
/** Was in der Activity steht: "Send: 5 Quantum", dazu, an wen es ging */
function entry(who, fn, title, offer) {
  const g = (k) => offer.lines.find(([x]) => x === k)?.[1] || '', name = (g('Property') || g('Crowdsale')).replace(/ \(#\d+\)$/, '') || g('Name');
  const what = [String(g('Amount') || g('Amount (burned)') || g('Tokens')).replace(/^(\d+)\.(\d*?)0+$/, (m, a, b) => (b ? `${a}.${b}` : a)), name].filter(Boolean).join(' ');
  return { n: who.n, kind: /nonfungible/.test(fn) ? 'nft' : 'token', text: `${title.replace(/ \([^)]*\)$/, '')}${what ? `: ${what}` : ''}`, addr: g('To') || g('Seller'), fee: offer.tx.fee };
}
/** Gebuehr wie beim Senden von Muenzen: mit 0 bauen, signieren, vByte messen, mit vByte x Satz + 1 neu bauen -> [Angebot, signiert] */
async function build(req, keys, rate) {
  let fee = 0, offer, signed;
  for (let n = 0; n < 5; n++) {
    offer = await X.api('/api/omni/offer', { ...req, fee });
    signed = W.signInputs(offer.tx, keys);
    // Core misst die Gebuehr an max(vByte, Sigop-Kosten x 20 / 4): nackte Multisig-Ausgaenge (Class B) zaehlen je 400 vByte
    const want = Math.ceil(Math.max(signed.vsize, offer.tx.sigop_vsize || 0) * rate) + 1;
    if (offer.tx.fee >= want) break;
    fee = want;
  }
  return [offer, signed];
}
/** Ein neuer Token (C1): ist er im Block, geht er von selbst auf und zeigt gleich "Mint", es sei denn, man tut dort gerade etwas anderes */
async function waitNew(net, key, txid, name, act) {
  for (let n = 0; n < 480; n++) {
    await sleep(15000);
    if (!X.acct() || !views.has(key)) return;
    const t = await q('omni_gettransaction', [txid], net).catch(() => null);
    if (!t?.confirmations) continue;
    if (t.valid === false) return X.toast(`“${name}” was not created: ${t.invalidreason || 'the network refused it'}.`, 'err');
    const v = views.get(key), typing = Object.keys(drafts.get(`${key}  ${v.acts.get(null) || 'create'}`) || {}).length;
    X.toast(`“${name}” is in a block: token #${t.propertyid}.`);
    if (v.detail || v.sub !== 'list' || typing) { if (st === v) tokensRefresh(tokEl()); return; }
    if (st === v && tokEl()?.isConnected && X.chain?.() === net) return openToken(t.propertyid, act);
    v.detail = Number(t.propertyid);
    if (act) v.acts.set(v.detail, act);
    return;
  }
}

/** Die Schluessel aller Adressen des Accounts `who` auf der Kette (nur hier im Browser, nur solange sein Wallet offen ist) */
function myKeys(net, who) {
  const c = (X.chainParams()?.chains || []).find((x) => x.chain === net), keys = {};
  if (!X.acct() || !c) throw new Error('The page is locked.');
  if (X.acct().words !== who.words) throw new Error('Another wallet is open in this tab now – nothing sent.');
  for (const t of W.typesOf(c)) {
    const k = W.keyFor(who, c, t);
    keys[W.addressOf(c, t, k)] = { key: k, type: t };
  }
  return keys;
}

// ------------------------------------------------------------------ DEx: automatisch zahlen (User 2026-12-17)
/** Betrag als ganze Einheiten (BigInt): teilbar mit 8 Stellen, sonst ganze Zahl */
export function units8(s, div = true) {
  const [i, f = ''] = String(s).trim().split('.');
  if (!/^\d+$/.test(i) || !/^\d*$/.test(f) || f.length > (div ? 8 : 0)) throw new Error(`Not an amount: ${s}`);
  return div ? BigInt(i) * 100000000n + BigInt((f + '00000000').slice(0, 8)) : BigInt(i);
}
const sat8 = (n) => { const v = BigInt(n); return `${v / 100000000n}.${String(v % 100000000n).padStart(8, '0')}`; };

/** Hoechstbetrag fuer die Zahlung aus dem Angebot, wie es jetzt steht: Menge x gewuenscht / angeboten, aufgerundet */
export function payCap(offer, amount, div) {
  const avail = units8(offer.amountavailable, div), want = units8(offer.litecoindesired, true);
  let acc = units8(amount, div);
  if (acc > avail) acc = avail;
  if (!(avail > 0n) || !(acc > 0n)) throw new Error('This offer has nothing left to accept.');
  return (acc * want + avail - 1n) / avail;
}

async function autoPayPlan(net, params) {
  const [list, p] = await Promise.all([q('omni_getactivedexsells', [], net), q('omni_getproperty', [Number(params.propertyid)], net)]);
  const o = (Array.isArray(list) ? list : []).find((x) => x.seller === params.toaddress && Number(x.propertyid) === Number(params.propertyid));
  if (!o) throw new Error('The offer is gone – nothing sent.');
  return { seller: o.seller, propertyid: Number(o.propertyid), max: payCap(o, params.amount, !!p.divisible), window: Number(o.timelimit) };
}

// Zahlungen fuer Reservierungen, die noch auf ihren Block warten: eine zweite waere verloren (LW1). Dieser Browser merkt sie
// sich verschluesselt (kit.js marks), und vor jeder Zahlung sieht die Box bei den wartenden Transaktionen nach (/api/paying):
// so weiss es auch ein zweites Geraet. Der Merker: {at, txid, sats, sure}
const PAID = 'omnipaid';
const paidName = (net, buyer, seller, propertyid, acc) => [net, buyer, seller, propertyid, acc.block].join(' ');
/** Was dieser Browser fuer die Reservierung schon gezahlt hat (wenn der Knoten nicht antwortet) */
const marked = (net, buyer, seller, propertyid, acc) => BigInt(KIT.marks.get(PAID, paidName(net, buyer, seller, propertyid, acc))?.sats || 0);
/** Wie viel fuer diese Reservierung gerade unterwegs ist -> BigInt; wirft, wenn der Knoten nicht antwortet */
async function underway(net, buyer, seller, propertyid, acc) {
  const r = await X.api('/api/paying', { chain: net, from: buyer, to: seller });
  if (r.txid) return BigInt(r.sats);
  const name = paidName(net, buyer, seller, propertyid, acc), m = KIT.marks.get(PAID, name);
  if (!m) return 0n;
  if (Date.now() - m.at < 60e3) return BigInt(m.sats);
  const s = await X.api(`/api/txstate?chain=${encodeURIComponent(net)}&txid=${m.txid}`);
  if (s.known ? s.height == null : !s.sure) return BigInt(m.sats);
  KIT.marks.set(PAID, name, null);   // sie steht im Block (dann zaehlt der offene Rest), oder sie ging nie hinaus
  return 0n;
}
/** Ist eine Reservierung mit dem, was unterwegs ist, schon ganz bezahlt? */
const isPaid = (x) => (x.way || 0n) >= units8(x.amounttopay);
const rest = (x) => sat8(units8(x.amounttopay) - (x.way || 0n));
/** Steht die Reservierung noch offen, und kostet sie zusammen mit dem, was unterwegs ist, mindestens `toPay`? */
async function stillOwed(net, addr, seller, propertyid, toPay) {
  const list = await q('omni_getactivedexsells', [], net);
  const o = (Array.isArray(list) ? list : []).find((x) => x.seller === seller && Number(x.propertyid) === Number(propertyid));
  const acc = (o?.accepts || []).find((x) => x.buyer === addr);
  if (!acc || units8(acc.amounttopay) < toPay) throw new Error('The reservation is no longer open (paid, lapsed or cancelled) – nothing paid.');
  if (await underway(net, addr, seller, propertyid, acc) + toPay > units8(acc.amounttopay)) throw new Error('This reservation is already paid. The payment waits for its block – nothing paid again.');
  return acc;
}
/** Bezahlen: noch einmal nachsehen, merken, senden, festhalten, was daraus wurde */
async function payNow(net, addr, seller, propertyid, sats, offer, signed, note, log) {
  const name = paidName(net, addr, seller, propertyid, await stillOwed(net, addr, seller, propertyid, sats));
  const mark = (v) => KIT.marks.set(PAID, name, v && { at: Date.now(), sats: String(sats), ...v });
  for (const [k, m] of KIT.marks.all(PAID)) if (Date.now() - m.at > 30 * 864e5) KIT.marks.set(PAID, k, null);
  mark({ txid: KIT.txidOf(signed.hex), sure: false });
  try {
    const r = await KIT.sendTx('/api/omni/send', { offer: offer.offer, hex: signed.hex, chain: net }, { chain: net, note, log: { ...log, sats } });
    mark({ txid: r.txid, sure: true });
    return r;
  } catch (err) { if (!err.unsure) mark(null); throw err; }
}
/** Die Exodus-Ausgabe (nur Litecoin main): genau eine, genau 5460 - sonst null */
function exodusOut(tx, net) {
  const x = site(net).exodus, l = x ? tx.outputs.filter((o) => o.script === x.script) : [];
  return l.length === 1 && l[0].value === x.sats ? l[0] : null;
}

/** Prueft die Zahlung der Box: der Trockenlauf kauft beim genannten Verkaeufer genau den offenen Betrag, und von unseren
 *  Adressen geht nicht mehr weg als dieser Betrag plus die Gebuehr zum gewaehlten Satz (kein Ausgang an Fremde sonst); auf
 *  Litecoin main dazu genau die Exodus-Ausgabe. */
export function checkDexPay(offer, signed, plan, toPay, rate, net = NET) {
  const exodus = site(net).exodus, unit = site(net).unit;
  const d = offer.decoded || {};
  if (d.valid !== true || !(d.purchases || []).some((x) => x.referenceaddress === plan.seller && units8(x.amountpaid) === toPay && Number(x.propertyid) === plan.propertyid)) {
    throw new Error(`The dry run does not buy from ${plan.seller} for ${sat8(toPay)} ${unit}${d.invalidreason ? ` (${d.invalidreason})` : ''} – nothing paid.`);
  }
  if (toPay > plan.max) throw new Error(`The seller now wants ${sat8(toPay)} ${unit}, more than the ${sat8(plan.max)} you confirmed – nothing paid.`);
  const tx = offer.tx;
  const own = new Set(tx.inputs.map((i) => i.script));
  const out = BigInt(tx.inputs.reduce((a, i) => a + i.amount, 0) - tx.outputs.filter((o) => own.has(o.script)).reduce((a, o) => a + o.value, 0));
  const eff = Math.max(signed.vsize, tx.sigop_vsize || 0);
  const feeCap = BigInt(Math.ceil(eff * rate) + 1);
  if (exodus && !exodusOut(tx, net)) throw new Error('The payment has no correct Exodus output – nothing paid.');
  if (BigInt(tx.fee) > feeCap || out > toPay + feeCap + BigInt(exodus?.sats || 0)) throw new Error('The payment would take more from your addresses than the price and the fee – nothing paid.');
}

/** Nach dem Senden des Accepts: alle 30 s nachsehen; steht er gueltig im Block und ist die Reservierung offen, bauen,
 *  pruefen, signieren, senden. Das geht auch, waehrend eine andere Kette oder ein anderer Account offen ist: bezahlt wird mit `who`, der
 *  reserviert hat (nur seine Zahlung zaehlt, D25). Gesperrt, abgemeldet, ein anderes Wallet, Reservierung weg oder teurer: nichts
 *  gezahlt, gesagt. `fee`: leer = der Vorschlag von dann */
async function autoPay(net, acceptTxid, addr, who, plan, fee, res) {
  const s = site(net), unit = s.unit, gives = s.main ? 'asks you to pay' : 'pays';
  const run = KIT.begin(`Your purchase on ${s.chain} waits for its block, then this page ${s.main ? 'asks you to pay' : 'pays by itself'}`);
  const line = document.createElement('p');
  res.append(line);
  const say = (text, cls = 'wait', html = '') => { line.className = `msg ${cls}`; line.innerHTML = `${e(text)}${html}`; if (cls !== 'wait') X.toast(text, cls === 'ok' ? undefined : 'err'); };
  const later = 'Use “Pay …” in the tab Omnilayer.', other = () => (!X.acct() ? `The page was locked – nothing paid. Unlock it and use “Pay …” in the tab Omnilayer.`
    : X.acct().words !== who.words ? 'Another wallet is open in this tab now – nothing paid. Open the wallet that reserved and use “Pay …” in the tab Omnilayer.' : '');
  say(`Waiting for the reservation to be in a block – then the page ${gives} at most ${sat8(plan.max)} ${unit} to ${plan.seller}.`);
  let errors = 0;
  try {
    for (let n = 0; n < 480; n++) {
      await sleep(30000);
      if (other()) return say(other(), 'err');
      try {
        const t = await q('omni_gettransaction', [acceptTxid], net).catch(or(null));
        if (!t || !t.confirmations) continue;
        if (t.valid === false) return say(`The reservation is invalid (${t.invalidreason || 'no reason'}) – nothing paid.`, 'err');
        const list = await q('omni_getactivedexsells', [], net);
        const o = (Array.isArray(list) ? list : []).find((x) => x.seller === plan.seller && Number(x.propertyid) === plan.propertyid);
        const acc = (o?.accepts || []).find((x) => x.buyer === addr);
        if (!acc) return say('The reservation is no longer open (paid, lapsed or cancelled) – nothing paid.', 'err');
        const toPay = units8(acc.amounttopay);
        if (toPay > plan.max) return say(`The seller now wants ${sat8(toPay)} ${unit}, more than the ${sat8(plan.max)} you confirmed – nothing paid. ${later}`, 'err');
        await stillOwed(net, addr, plan.seller, plan.propertyid, toPay);
        const now = `Reservation in block ${t.block} – ${s.main ? `please confirm the payment of ${sat8(toPay)} ${unit}` : `paying ${sat8(toPay)} ${unit} …`}`;
        say(now); run.say(now);
        const keys = myKeys(net, who);
        let offer, signed;
        for (let ok = 'again'; ok === 'again';) {
          await KIT.feeFor(net, fee);
          [offer, signed] = await build({ fn: 'dexpay', fromaddress: addr, toaddress: plan.seller, propertyid: plan.propertyid, amount: acc.amounttopay, pubkey: keys[addr].key.pub, chain: net }, keys, fee.rate);
          checkDexPay(offer, signed, plan, toPay, fee.rate, net);
          ok = await askMain(net, 'Pay for your DEx reservation?', [...offer.lines, ['From', addr], ['Fee', `${sat8(offer.tx.fee)} ${unit}`]], 'Sign and send', fee);
          if (!ok) return say(`Cancelled – nothing paid. ${later}`, 'err');
        }
        if (other()) return say(other(), 'err');
        const r = await payNow(net, addr, plan.seller, plan.propertyid, toPay, offer, signed, null, entry(who, 'dexpay', 'Paid on the DEx', offer));
        return say(`${s.main ? 'Paid' : 'Paid automatically'}: ${sat8(toPay)} ${unit} to ${plan.seller}. ${KIT.arrival(fee.rate, fee.level, 'The tokens arrive')} `, 'ok', txa(r.txid, net));
      } catch (err) {
        if (err.txid) return say(err.message, 'err');   // vom Senden: gesagt ist, was daraus wurde
        if (err.lost || err.unsure || err.status >= 500) continue;   // Netz, Box oder Knoten kurz weg: weiter versuchen
        const plain = /nothing paid/.test(err.message);   // was die Pruefung ablehnt, bleibt abgelehnt
        if (plain || ++errors >= 5) return say(`${err.message}${plain ? '' : ` – nothing paid. ${later}`}`, 'err');
      }
    }
    say('No block with the reservation for 4 hours – nothing paid.', 'err');
  } finally { run(); if (NET === net) tokensRefresh(tokEl()); }
}

// ------------------------------------------------------------------ Class-B-Rueckholung (User 2026-12-16)
const multisigSum = (tx) => (tx.outputs.filter((o) => /^51/.test(o.script) && /ae$/.test(o.script)).reduce((a, o) => a + o.value, 0) / 1e8).toFixed(8);

/** Prueft die Rueckholung der Box: nur Multisig-Ausgaenge der genannten txid, je mit UNSEREM Schluessel zuerst, eine
 *  einzige Ausgabe an die eigene Absender-Adresse, die Gebuehr nicht hoeher als der Satz der Box zulaesst; dann signiert. */
export function checkReclaim(o, txid, keys) {
  const tx = o.tx;
  if (!tx.inputs.length || tx.reclaim !== String(txid).toLowerCase()) throw new Error('The box offered another reclaim – nothing signed.');
  const owner = tx.inputs[0].address;
  const k = keys[owner];
  if (!k || !['legacy', 'nested'].includes(k.type)) throw new Error('The multisig outputs are not yours – nothing signed.');
  const total = tx.inputs.reduce((a, i) => {
    if (i.kind !== 'multisig' || i.owner !== k.type || i.address !== owner || i.txid !== tx.reclaim) throw new Error('The box offered coins that are not this transaction\'s multisig outputs – nothing signed.');
    if (!i.script.startsWith(`5121${k.key.pub}`) || !i.script.endsWith('ae')) throw new Error('A multisig output does not start with your key – nothing signed.');
    return a + i.amount;
  }, 0);
  if (tx.outputs.length !== 1 || tx.outputs[0].script !== W.scriptOf(k.type, k.key)) throw new Error('The coins would not come back to your address – nothing signed.');
  const fee = total - tx.outputs[0].value;
  const signed = W.signInputs(tx, keys);
  if (!(fee > 0) || fee > Math.ceil((signed.vsize + 4 * tx.inputs.length) * o.rate / 1000)) throw new Error('The fee of the reclaim is higher than expected – nothing signed.');
  return { ...signed, value: tx.outputs[0].value };
}

// Notizen der Class-B-Rueckholung (Plan 2026-12-16): je Konto verschluesselt in diesem Browser (kit.js marks), nur Kette,
// txid, Funktion, Zeitpunkt und welcher Account sie schickte (n, ohne = Account 1); hoechstens NOTES_MAX offen. Absender-Adresse und
// Schluessel stehen ohnehin in der Transaktion: beim Zurueckholen probiert der Browser dessen Legacy- und P2SH-Schluessel.
const NOTES_MAX = 20;
const notes = {
  list: (net = NET) => KIT.marks.all('reclaim').map(([, n]) => n).filter((n) => n.chain === net),
  add: (n) => KIT.marks.set('reclaim', `${n.chain} ${n.txid}`, { chain: n.chain, txid: n.txid, fn: n.fn || '', n: n.n || 0, created: n.created || Math.floor(Date.now() / 1000) }),
  drop: (net, txid) => KIT.marks.set('reclaim', `${net} ${txid}`, null),
};
KIT.marks.adopt((id) => {   // bis v147 lagen sie offen da
  const key = `arcade-reclaim:${id}`;
  JSON.parse(localStorage.getItem(key) || '[]').forEach(notes.add);
  localStorage.removeItem(key);
});

/** Rueckholung einer eigenen Class-B-Transaktion: Angebot -> pruefen + signieren -> senden. keys: wie in submit(). `log`: die Zeile der
 *  Activity, zu der sie gehoert, oder {n}: eine eigene */
async function reclaimOne(net, txid, keys, log) {
  let o = null, last = null;
  for (const [address, k] of Object.entries(keys)) {
    if (!['legacy', 'nested'].includes(k.type)) continue;
    try { o = await X.api('/api/omni/reclaim', { txid, chain: net, address, pubkey: k.key.pub }); break; } catch (err) { last = err; }
  }
  if (!o) throw last || new Error('No legacy or P2SH address of this account can reclaim it.');
  const s = checkReclaim(o, txid, keys);
  const unit = site(net).unit, id = String(txid).toLowerCase();
  if (!await askMain(net, 'Reclaim the multisig outputs?', [['Transaction', txid], ['Back to your address', `${sat8(s.value)} ${unit} to ${o.tx.inputs[0].address}`], ['Fee', `${sat8(o.tx.inputs.reduce((a, i) => a + i.amount, 0) - s.value)} ${unit}`]], 'Sign and send')) throw new Error('Cancelled – not reclaimed yet.');
  const fee = o.tx.inputs.reduce((a, i) => a + i.amount, 0) - s.value;
  let r;
  try { r = await KIT.sendTx('/api/omni/send', { offer: o.offer, hex: s.hex, chain: net }, { chain: net, log: log.group ? { ...log, fee: log.fee + fee } : { ...log, kind: 'self', text: 'Multisig amounts came back', sats: s.value, fee } }); } catch (err) { if (err.status === 410) notes.drop(net, id); throw err; }
  notes.drop(net, id);
  return { txid: r.txid, value: s.value };
}

/** Werkzeug: die offenen Rueckholungen (txid-Notizen dieses Browsers), je ein Knopf; nichts geht von selbst noch einmal raus */
async function drawReclaims(body, out) {
  const open = notes.list();
  if (!open.length) { out.textContent = 'Nothing to reclaim – every Class B transaction of this account has its multisig outputs back.'; return; }
  out.textContent = '';
  const list = document.createElement('div');
  list.innerHTML = open.map((n, i) => `<div class="row"><span class="mono">${e(String(n.txid).slice(0, 16))}…</span> <span class="muted small">${e(n.fn || '')}${n.created ? ` · ${e(new Date(n.created * 1000).toLocaleString('en-US'))}` : ''}</span>
    <button type="button" data-r="${i}">Reclaim</button></div>`).join('') + '<p class="omsg"></p>';
  body.appendChild(list);
  const msg = list.querySelector('.omsg');
  list.querySelectorAll('button[data-r]').forEach((b) => {
    b.onclick = async () => {
      const n = open[Number(b.dataset.r)];
      X.setBusy(true); b.disabled = true;
      try {
        if (!await X.unlock(list)) return;
        const who = X.all().find((a) => a.n === (n.n || 0));
        if (!who) throw new Error(`This one belongs to Account ${n.n + 1}. Open it in the menu at the top first (“+ Add account”).`);
        const back = await reclaimOne(n.chain, n.txid, myKeys(n.chain, who), { n: who.n });
        msg.innerHTML = `<span class="msg ok">Reclaimed ${(back.value / 1e8).toFixed(8)} tLTC – ${txa(back.txid, n.chain)}</span>`;
        b.closest('.row').remove();
      } catch (err) { msg.innerHTML = `<span class="msg err">${e(err.message)}</span>`; } finally { X.setBusy(false); b.disabled = false; }
    };
  });
}
// ------------------------------------------------------------------ Werkzeuge (nur was es sonst nirgends gibt)
const TOOLS = [
  { k: 'tx', t: 'Look up a transaction', m: 'omni_gettransaction', p: [['txid', 'Transaction ID']], h: 'Shows everything about one Omni transaction: type, sender, receiver, amount, and whether it is valid (and if not, why).' },
  { k: 'addr', t: 'Look up an address (all balances)', m: 'omni_getallbalancesforaddress', p: [['addr', 'Address']], h: 'Lists all Omni tokens an address holds, with available, reserved (e.g. in DEx offers) and frozen amounts.' },
  { k: 'decode', t: 'Decode a raw transaction', m: 'omni_decodetransaction', p: [['hex', 'Raw transaction (hex)']], h: 'Reads a raw, not yet sent transaction (hex) and shows what it would do as an Omni transaction – useful to check something before broadcasting.' },
  { k: 'payload', t: 'Show the payload of a transaction', m: 'omni_getpayload', p: [['txid', 'Transaction ID']], h: 'Shows the raw Omni payload (the hidden data part) of a transaction in hex.' },
  { k: 'sto', t: 'Send-to-owners recipients', m: 'omni_getsto', p: [['txid', 'Transaction ID'], ['str', 'Recipient filter (* = all)', '*']], h: 'Lists who received how much from a send-to-owners transaction. Filter by address or use * for all.' },
  { k: 'props', t: 'All properties', m: 'omni_listproperties', p: [], h: 'Lists every token (property) that exists on Litecoin testnet, with its ID and name.' },
  { k: 'crowds', t: 'Active crowdsales', m: 'omni_getactivecrowdsales', p: [], h: 'Lists all crowdsales that are still running, with price and deadline.' },
  { k: 'nftdata', t: 'NFT data', m: 'omni_getnonfungibletokendata', p: [['int', 'Property ID'], ['int', 'Token number']], h: 'Shows owner, grant data, issuer data and holder data of one NFT.' },
  { k: 'pending', t: 'Unconfirmed Omni transactions', m: 'omni_listpendingtransactions', p: [['optstr', 'Address filter (optional)', '']], h: 'Lists Omni transactions that were sent but are not yet in a block. Optionally only those of one address.' },
  { k: 'info', t: 'Omni state info', m: 'omni_getinfo', p: [], h: 'Shows the state of the Omni layer: version, current block, last transactions, alerts.' },
  { k: 'bhash', t: 'Balances hash of a property', m: 'omni_getbalanceshash', p: [['int', 'Property ID']], h: 'A checksum over all balances of one property at the current block. Two nodes with the same hash agree on all balances.' },
  { k: 'hash', t: 'Consensus hash', m: 'omni_getcurrentconsensushash', p: [], h: 'A checksum over the whole Omni state at the current block – used to check that two nodes (e.g. ours and OmniLite) agree completely.' },
  { k: 'act', t: 'Feature activations', m: 'omni_getactivations', p: [], h: 'Lists which Omni features are enabled and from which block on (e.g. NFTs, freezing).' },
  { k: 'block', t: 'Omni transactions in a block', m: 'omni_listblocktransactions', p: [['int', 'Block height']], h: 'Lists the IDs of all Omni transactions in one block.' },
  { k: 'blocks', t: 'Omni transactions in a block range', m: 'omni_listblockstransactions', p: [['int', 'First block'], ['int', 'Last block']], h: 'Lists the IDs of all Omni transactions in a range of blocks.' },
  { k: 'reclaim', t: 'Reclaim multisig outputs (Class B)', own: true, m: '', p: [], h: 'A Class B transaction leaves its data in multisig outputs that hold a little tLTC each. The page reclaims them right after sending; if that did not go through, this browser keeps the transaction ID here until you reclaim them.' },
];

function drawTools(body, _addr, again = false) {
  const tool = TOOLS.find((x) => x.k === st.tool) || TOOLS[0];
  if (body.dataset.ok && !again && !tool.own) return;   // Eingetipptes und Ergebnis bleiben stehen
  body.dataset.ok = '1';
  body.innerHTML = `<label for="otool">Tool</label><select id="otool">${TOOLS.map((x) => `<option value="${x.k}"${x.k === tool.k ? ' selected' : ''}>${e(x.t)}</option>`).join('')}</select>${tool.h ? `<p class="ohelp">${e(tool.h)}</p>` : ''}${tool.k === 'nftdata' && site().main ? `<p class="warnline">${e(ISSUERDATA_WARN)}</p>` : ''}
    ${tool.p.map(([kind, label, def], i) => kind === 'bool' ? `<label class="ocheck"><input type="checkbox" id="ot-${i}"> ${e(label)}</label>`
      : `<label for="ot-${i}">${e(label)}</label>${kind === 'hex' ? `<textarea id="ot-${i}" rows="4" spellcheck="false"></textarea>` : `<input id="ot-${i}" autocapitalize="none" spellcheck="false" value="${e(def || '')}">`}`).join('')}
    ${tool.own ? '' : `<div class="row"><button type="button" id="otgo">Show</button></div><p class="muted small">OmniLite: <span class="mono">${e(tool.m)}</span></p>`}<pre class="opre" id="otout"></pre>`;
  body.querySelector('#otool').onchange = (ev) => { st.tool = ev.target.value; drawTools(body, '', true); };
  if (tool.own) { drawReclaims(body, body.querySelector('#otout')); return; }
  const go = async () => {
    const out = body.querySelector('#otout');
    const params = [];
    try {
      tool.p.forEach(([kind, label], i) => {
        const el = body.querySelector(`#ot-${i}`);
        const v = kind === 'bool' ? el.checked : String(el.value).trim();
        if (kind === 'bool') { params.push(v); return; }
        if (!v) { if (kind.startsWith('opt')) return; throw new Error(`${label}: please fill in.`); }
        params.push(kind === 'int' || kind === 'optint' ? Number(v) : v);
      });
      out.textContent = 'Loading …';
      const r = await q(tool.m, params);
      out.textContent = typeof r === 'string' ? r : JSON.stringify(r, null, 2);
    } catch (err) { out.textContent = err.message; }
  };
  body.querySelector('#otgo').onclick = go;
  if (!tool.p.length) go();
}
