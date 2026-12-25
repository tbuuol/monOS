// Token (OmniLite auf tLTC und seit 2026-12-24 Litecoin main, Omni Core auf tBTC): zweiter Reiter "Omnilayer" in der Muenzliste.
// Umbau 2026-12-06 (vom User abgenommenes Design): token-zentriert und einfacher.
//   Adresse: genau die im Konto (links) gewaehlte; Omni kennt nur Legacy und P2SH – bei Native SegWit ein Hinweis mit
//     Knopf "Switch to Nested SegWit" (schaltet das Konto um, alles zeichnet neu).
//   Mitte: Tokens (Liste -> Details mit Haltern, Grants, Crowdsale, NFT-Bereichen, DEx-Angeboten), History, Tools.
//   Rechts: die Box "Send" wird zu "Token actions" – mit gewaehltem Token nur die Aktionen, die zu Token und Rolle passen
//     (Halter / Herausgeber), Property fest eingestellt; ohne Token: Token anlegen, alles senden, auf dem DEx kaufen, Daten.
//   Senden wie bisher: die Box prueft wie OmniLite, baut die Transaktion und laesst sie im Trockenlauf pruefen, der
//   Browser signiert (Schluessel bleiben hier), /api/chainsend.
import * as W from './wallet.js?v=14';
import * as TD from './tokdata.js?v=2';

let X = null;   // Helfer aus app.js (api, esc, msg, toast, confirmCard, unlock, acct, cp, cw, curType, setType, panel, setBusy, txLink)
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
const site = () => SITES[NET] || SITES.ltctest;
function loc(s) {
  if (NET === 'ltctest' || typeof s !== 'string') return s;
  const t = site();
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
const realMoney = () => (site().main ? `REAL MONEY on ${site().chain}. What is sent cannot be undone – check everything carefully.` : '');
/** Litecoin main: rote Karte vor den Signaturen, die nicht direkt aus dem Formular kommen (automatische DEx-Zahlung,
 *  Class-B-Rueckholung). Eigenes Feld ueber der Seite: das Formular kann inzwischen neu gezeichnet sein. Testnetze: true */
async function askMain(title, lines, ok) {
  if (!site().main) return true;
  const host = document.createElement('div');
  host.className = 'box oask';
  document.body.append(host);
  try { return await X.confirmCard(host, title, lines, ok, realMoney()); } finally { host.remove(); }
}
/** Vor dem Zeichnen: die Kette des Kontos uebernehmen */
function useChain(el) { NET = X.chain?.() || 'ltctest'; watch(el); }
const st = {
  sub: 'list',      // list | hist | tools
  detail: null,     // Property-ID in den Details
  info: null,       // die geladenen Daten dieses Tokens (fuer die Aktionen rechts)
  act: null,        // gewaehlte Aktion rechts
  pre: {},          // Vorbelegung der naechsten Aktion (Kaufen: offer, Bezahlen: seller)
  addr: '',         // Adresse, fuer die gezeichnet wurde
  sig: '',          // welche Aktionen rechts stehen (beim Auffrischen nur bei Aenderung neu zeichnen)
  plist: null,      // omni_listproperties (fuer die Auswahl einer anderen Property)
  tool: 'tx',
};
const e = (v) => X.esc(v);
const q = (method, params = []) => X.api('/api/omni/q', { method, params, chain: NET });
const num = (v) => Number(v || 0);
// Test-Oekosystem wie OmniLite (2 = TOMN und ab 2147483651)
const isTestEco = (id) => Number(id) === 2 || Number(id) >= 0x80000003;
const tokEl = () => document.getElementById('tokens');
const actEl = () => document.getElementById('tokact');

let propsP = null;
function props() {
  if (!propsP) propsP = q('omni_listproperties').then((l) => { st.plist = Array.isArray(l) ? l : []; return st.plist; }).catch((err) => { propsP = null; throw err; });
  return propsP;
}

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

// ------------------------------------------------------------------ Adresse: die des Kontos (nur Legacy / Nested SegWit)
function addrs() { return (X.cw()?.addresses || []); }
const tokenType = () => (['legacy', 'nested'].includes(X.curType()) ? X.curType() : null);
function tokenAddr() { const t = tokenType(); return t ? addrs().find((a) => a.type === t) || null : null; }
function noAddr(el) {
  el.innerHTML = tokenType()
    ? `<p class="muted">${X.cw()?.needs_unlock ? 'Unlock first (in the account on the left).' : 'Loading …'}</p>`
    : `<p class="muted">Tokens need a Legacy or Nested SegWit address.</p><div class="row"><button type="button" class="alt onested">Switch to Nested SegWit</button></div>`;
  el.querySelector('.onested')?.addEventListener('click', () => X.setType('nested'));
}

function resetToken() { st.detail = null; st.info = null; st.act = null; st.pre = {}; }
function backToAll() { resetToken(); st.sub = 'list'; tokensPane(tokEl()); actionsPane(actEl()); }

/** Der Reiter "Tokens" (Mitte) in das Element `el` zeichnen */
export function tokensPane(el) {
  if (!el) return;
  const was = NET; useChain(el); if (was !== NET) { propsP = null; st.addr = ''; st.sig = ''; }
  const a = tokenAddr();
  if ((a?.address || '') !== st.addr) { st.addr = a?.address || ''; resetToken(); }
  el.innerHTML = `<div class="tabs" id="osub">${[['list', 'Tokens'], ['hist', 'History'], ['tools', 'Tools']].map(([k, t]) => `<button type="button" data-s="${k}" class="${k === st.sub ? 'on' : ''}">${t}</button>`).join('')}</div>
    <div id="obody"><p class="muted">Loading …</p></div>`;
  el.querySelectorAll('#osub button').forEach((b) => {
    b.onclick = () => { st.sub = b.dataset.s; const had = st.detail; resetToken(); tokensPane(el); if (had) actionsPane(actEl()); };
  });
  const body = el.querySelector('#obody');
  el.dataset.addr = st.addr;
  if (!a) { noAddr(body); return; }
  ({ list: drawList, hist: drawHistory, tools: drawTools })[st.sub](body, a.address);
}

/** Nach einem Block / neuem Guthaben: Liste bzw. Details still neu (Formulare rechts bleiben, wenn sich nichts aendert) */
export function tokensRefresh(el) {
  if (!el) return;
  useChain(el);
  propsP = null;
  const a = tokenAddr();
  if ((a?.address || '') !== st.addr || !el.querySelector('#obody')) { tokensPane(el); actionsPane(actEl()); return; }
  if (!a) return;
  const body = el.querySelector('#obody');
  if (st.sub === 'list') { if (st.detail) drawDetail(body, a.address, st.detail, true); else drawList(body, a.address); }
  if (st.sub === 'hist') drawHistory(body, a.address);
}

// ------------------------------------------------------------------ Liste
async function drawList(body, addr) {
  if (!addr) return;
  if (st.detail) return drawDetail(body, addr, st.detail);
  let r, sells;
  try { [r, sells] = await Promise.all([X.api('/api/omni/wallet', { addresses: [addr], chain: NET }), q('omni_getactivedexsells').catch(() => [])]); } catch (err) { body.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
  if (!body.isConnected || st.detail) return;
  // offene Reservierungen dieses Kaeufers oben, mit Frist und "Pay …" (User 2026-12-17: sonst bleiben sie unbemerkt liegen)
  const open = (Array.isArray(sells) ? sells : []).flatMap((o) => (o.accepts || []).filter((x) => x.buyer === addr).map((x) => ({ ...x, seller: o.seller, propertyid: Number(o.propertyid) })));
  const resv = open.length ? `<div class="list">${open.map((x) => `<div class="li"><div><b>Reserved for you: ${e(x.amount)}</b> <span class="muted small mono">#${e(x.propertyid)}</span>
      <div class="small">Pay <b>${e(x.amounttopay)} tLTC</b> to <span class="mono brk">${e(x.seller)}</span> within <b>${e(x.blocksleft)} blocks</b> – otherwise the reservation lapses.</div></div>
      <button type="button" class="alt sm oresv" data-id="${e(x.propertyid)}" data-s="${e(x.seller)}">Pay …</button></div>`).join('')}</div>` : '';
  const hookResv = () => body.querySelectorAll('.oresv').forEach((b) => { b.onclick = () => { resetToken(); st.detail = Number(b.dataset.id); st.act = 'dexpay'; st.pre = { seller: b.dataset.s }; st.sig = ''; drawDetail(body, addr, st.detail); actionsPane(actEl()); }; });
  const me = r.addresses[0] || {};
  const toks = me.tokens || [];
  const pend = (me.pending || []).length;
  if (!toks.length) {
    body.innerHTML = `${resv}<div class="empty"><p>No tokens on this address yet.</p><p class="muted">Receive tokens at this address (Coins tab, right: Receive), or create your own token with “Create token” on the right.${pend ? ` ${pend} unconfirmed Omni transaction(s) of this address are waiting for a block.` : ''}</p></div>`;
    hookResv();
    return;
  }
  // kompakte Kacheln statt Zeilen ueber die ganze Breite; "balance" nur, wenn es vom verfuegbaren Betrag abweicht (User 2026-12-16)
  body.innerHTML = `${resv}<div class="otoks">${toks.map((t) => {
    const extra = [num(t.reserved) ? `reserved ${e(t.reserved)}` : '', num(t.frozen) ? `frozen ${e(t.frozen)}` : '',
      num(t.pending_out) ? `<span class="tag wait">−${e(t.pending_out)} pending</span>` : '', String(t.balance) !== String(t.available) ? `balance ${e(t.balance)}` : ''].filter(Boolean).join(' · ');
    return `<div class="otk olink" role="button" tabindex="0" data-id="${e(t.propertyid)}"><span class="otpic hidden"></span><div class="otn"><b>${e(t.name || 'Property')}</b><span class="muted small mono">#${e(t.propertyid)}</span></div>
      <div class="amt pos">${e(t.available)}</div>${extra ? `<div class="muted small">${extra}</div>` : ''}</div>`;
  }).join('')}</div>
    <p class="muted small">Available = balance minus your own unconfirmed sends (as OmniLite shows it). Click a token for its details and actions.</p>`;
  hookResv();
  body.querySelectorAll('.olink').forEach((b) => {
    b.onclick = () => { resetToken(); st.detail = Number(b.dataset.id); drawDetail(body, addr, st.detail); actionsPane(actEl()); };
    b.onkeydown = (ev) => { if (ev.key === 'Enter') b.onclick(); };
  });
  // kleine Bilder (nur aus Inschriften, aus unserem Index), hoechstens vier Abfragen zugleich
  const left = [...body.querySelectorAll('.olink')];
  [1, 2, 3, 4].forEach(async () => {
    while (left.length) {
      const b = left.shift();
      if (!b.isConnected) return;
      const src = await propData(b.dataset.id).then(TD.thumb).catch(() => null);
      if (!src) continue;
      const img = document.createElement('img');
      img.alt = ''; img.src = src;
      const at = b.querySelector('.otpic');
      at.replaceChildren(img); at.classList.remove('hidden');
    }
  });
}

// ------------------------------------------------------------------ Details eines Tokens
/** Alles, was Details und Aktionen ueber den Token brauchen */
async function loadInfo(addr, id) {
  const p = await q('omni_getproperty', [id]);
  const nft = !!p['non-fungibletoken'];
  const crowd = !p.fixedissuance && !p.managedissuance;
  const [w, offers, ranges, c, g, holders] = await Promise.all([
    X.api('/api/omni/wallet', { addresses: [addr], chain: NET }).catch(() => null),
    q('omni_getactivedexsells').catch(() => []),
    nft ? q('omni_getnonfungibletokens', [addr, id]).then((r) => r?.[0]?.tokens || []).catch(() => []) : [],
    crowd ? q('omni_getcrowdsale', [id]).catch(() => null) : null,
    p.managedissuance ? q('omni_getgrants', [id]).catch(() => null) : null,
    q('omni_getallbalancesforid', [id]).catch(() => []),
  ]);
  const tok = (w?.addresses?.[0]?.tokens || []).find((t) => Number(t.propertyid) === id) || null;
  const off = (Array.isArray(offers) ? offers : []).filter((o) => Number(o.propertyid) === id);
  return {
    id, p, tok, nft, crowd, ranges, c, g, holders: Array.isArray(holders) ? holders : [], offers: off,
    mine: off.find((o) => o.seller === addr) || null,
    accepts: off.flatMap((o) => (o.accepts || []).filter((x) => x.buyer === addr).map((x) => ({ ...x, seller: o.seller }))),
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
const txa = (txid) => { const u = X.txLink(NET, txid); return u ? `<a href="${e(u)}" target="_blank" rel="noopener noreferrer" class="mono">${e(String(txid).slice(0, 16))}…</a>` : `<span class="mono">${e(txid)}</span>`; };
const when = (t) => (num(t) > 0 ? new Date(num(t) * 1000).toLocaleString('en-US') : '–');
const typeName = (p) => (p['non-fungibletoken'] ? 'NFT (non-fungible)' : p.fixedissuance ? 'Fixed supply' : p.managedissuance ? 'Managed supply' : 'Crowdsale');

async function drawDetail(body, addr, id, quiet = false) {
  const back = '<div class="row"><button type="button" class="alt" id="oback">Back to all tokens</button></div>';
  if (!quiet) body.innerHTML = '<p class="muted">Loading …</p>';
  let info;
  try { info = await loadInfo(addr, id); } catch (err) {
    if (quiet || !body.isConnected) return;
    body.innerHTML = `<p class="msg err">${e(err.message)}</p>${back}`;
    body.querySelector('#oback').onclick = backToAll;
    return;
  }
  if (!body.isConnected || st.detail !== id || st.addr !== addr) return;
  st.info = info;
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
      const acc = (o.accepts || []).find((x) => x.buyer === addr);
      return `<div class="li"><div><b>${e(o.amountavailable)}</b> for <b>${e(o.litecoindesired)} tLTC</b> <span class="muted small">(${e(o.unitprice)} tLTC each)</span>
        <div class="muted small">Seller <span class="mono brk">${e(o.seller)}</span> · window ${e(o.timelimit)} blocks · min. fee ${e(o.minimumfee)} tLTC</div>
        ${acc ? `<div class="small">Your accept: ${e(acc.amount)} tokens, pay ${e(acc.amounttopay)} tLTC, ${e(acc.blocksleft)} blocks left <button type="button" class="link opay" data-s="${e(o.seller)}">Pay …</button></div>` : ''}</div>
        ${o.seller === addr ? '<span class="tag">your offer</span>' : `<button type="button" class="alt sm obuy" data-t="${e(o.txid)}">Buy</button>`}</div>`;
    }).join('')}</div>`
    : '<p class="muted small">No active offers.</p>');
  parts.push(`<details class="omore"><summary>All fields</summary><pre class="opre">${e(JSON.stringify(p, null, 2))}</pre></details>`,
    '<div class="row"><button type="button" class="alt" id="oback">Back to all tokens</button><button type="button" class="alt onlymob" id="oacts">Actions</button></div>');
  // oben Name, Bild und (bei NFTs) die einzelne Nummer: bleibt beim Auffrischen nach einem Block stehen, damit ein geladenes
  // Bild nicht jedes Mal neu geholt wird
  let top = quiet ? body.querySelector(`.otop[data-id="${id}"]`) : null;
  if (!top) {
    body.innerHTML = `<div class="otop" data-id="${e(id)}"><h3 class="oh">${e(p.name || 'Property')} <span class="muted small mono">#${e(id)}</span></h3><p class="small">${xa(`token/${id}`, 'Show in the Omni Explorer', '')}</p><div class="tdview"></div>${info.nft ? '<div class="onft"></div>' : ''}</div><div class="orest"></div>`;
    top = body.querySelector('.otop');
    if (!plain) TD.view(top.querySelector('.tdview'), p.data).catch(() => { /* der rohe Inhalt steht unter "All fields" */ });
    if (info.nft) drawNft(top.querySelector('.onft'), id, info);
  }
  if (quiet && info.nft && !top.querySelector('#onftn')) drawNft(top.querySelector('.onft'), id, info);   // inzwischen welche gemintet?
  body.querySelector('.orest').innerHTML = parts.join('');
  body.querySelector('#oback').onclick = backToAll;
  const toRight = () => { X.panel('R'); actEl()?.scrollIntoView({ behavior: 'smooth', block: 'nearest' }); };
  body.querySelector('#oacts').onclick = toRight;
  body.querySelectorAll('.obuy').forEach((b) => { b.onclick = () => { st.act = 'buy'; st.pre = { offer: b.dataset.t }; st.sig = ''; actionsPane(actEl()); toRight(); }; });
  body.querySelectorAll('.opay').forEach((b) => { b.onclick = () => { st.act = 'dexpay'; st.pre = { seller: b.dataset.s }; st.sig = ''; actionsPane(actEl()); toRight(); }; });
  actionsPane(actEl(), quiet);
}

/** Eine einzelne NFT ansehen: Nummer eintippen oder blaettern, immer genau EINE Nummer je Abfrage (Nutzer 2026-12-22) */
function drawNft(el, id, info) {
  const max = () => Math.floor(num(st.info?.id === id ? st.info.p.totaltokens : info.p.totaltokens));
  if (max() < 1) { el.innerHTML = '<h4 class="oh">NFTs</h4><p class="muted small">None minted yet.</p>'; return; }
  let n = Number(info.ranges[0]?.tokenstart) || 1, seq = 0;
  el.innerHTML = `<h4 class="oh">NFT</h4><div class="inrow"><button type="button" class="alt sm" data-d="-1" aria-label="Previous">‹</button><input id="onftn" inputmode="numeric" autocapitalize="none" spellcheck="false" aria-label="Token number"><button type="button" class="alt sm" data-d="1" aria-label="Next">›</button></div>
    <p class="muted small onftof"></p><div class="tdview"></div><div class="onftkv"></div>`;
  const inp = el.querySelector('#onftn'), pic = el.querySelector('.tdview'), kv = el.querySelector('.onftkv');
  const show = async (k) => {
    if (!Number.isInteger(k) || k < 1 || k > max()) { kv.innerHTML = `<p class="msg wait">Please enter a number from 1 to ${e(max())}.</p>`; pic.innerHTML = ''; seq++; return; }
    n = k; inp.value = String(k);
    const my = ++seq;
    el.querySelector('.onftof').textContent = `Number ${k} of ${max()}`;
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
  if (!addr) return;
  let list;
  try { list = await q('omni_listtransactions', [addr, 50, 0, 0, 999999999]); } catch (err) { body.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
  if (!body.isConnected) return;
  if (!Array.isArray(list) || !list.length) { body.innerHTML = '<div class="empty"><p>No Omni transactions on this address yet.</p></div>'; return; }
  body.innerHTML = `<div class="list log">${list.map((t) => {
    const out = t.sendingaddress === addr;
    const unconf = !t.confirmations;
    const state = unconf ? '<span class="tag wait">unconfirmed</span>' : t.valid === false ? `<span class="tag warnt">invalid</span>` : '<span class="tag ok">valid</span>';
    const { what, cls, who } = histLine(t, addr);
    return `<a class="li" href="${e(xurl(`tx/${t.txid}`))}" target="_blank" rel="noopener"><div><b>${e(t.type || `type ${t.type_int}`)}</b> ${state}
      <div class="muted small">${t.propertyid !== undefined ? `<span class="mono">#${e(t.propertyid)}</span> · ` : ''}${unconf ? 'waiting for a block' : `Block ${e(Number(t.block).toLocaleString('en-US'))}`}${who ? ` · <span class="mono brk">${e(who)}</span>` : ''}</div>
      ${t.valid === false && t.invalidreason ? `<div class="msg err small">${e(t.invalidreason)}</div>` : ''}<div class="muted small mono">${e(String(t.txid).slice(0, 20))}…</div></div>
      <div class="amt ${cls}">${e(what)}</div></a>`;
  }).join('')}</div>`;
}

// ------------------------------------------------------------------ Aktionen (rechts)
// Feld: k = Parametername von OmniLite (mit "_" vorne nur fuer die Seite), kind: to, amt, int, text, hex, eco, bool, sel, prop
// (Auswahl einer Property), fee (eigene Adresse fuer die Gebuehr), date (Unix-Zeit), note (nur Text).
// Weitere: def, opt, empty (leer = ''), help, more (unter "More options"), show(v) (nur sichtbar, wenn), opts, filter, none.
const F = (k, label, kind, extra = {}) => ({ k, label, kind, ...extra });
const REF = F('referenceamount', 'Reference amount in tLTC (optional)', 'amt', { opt: true, more: true, help: 'tLTC sent to the receiver with the tokens; default is the minimum (0.0000546 legacy / 0.000054 P2SH). At most 0.01.' });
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
const DEXF = (o) => [F('amountforsale', 'Amount for sale', 'amt', { def: o?.amountavailable }), F('amountdesired', 'tLTC desired (for the whole amount)', 'amt', { def: o?.litecoindesired }),
  F('paymentwindow', 'Payment window (blocks, 1–255)', 'int', { def: o?.timelimit ?? '20' }), F('minacceptfee', 'Minimum accept fee (tLTC)', 'amt', { def: o?.minimumfee ?? '', help: `Buyers pay at least this as network fee for their reservation (to miners, not to you). Default: what a reservation (about ${ACCEPT_VB} vByte) costs at the chain's minimum rate.` })];
// Mindestgebuehr eines Accepts nach vByte (User 2026-12-17): ein Accept von Legacy misst 254-255 vByte (tLTC, tBTC)
const ACCEPT_VB = 255;
export const acceptMinFee = (rate) => sat8(BigInt(Math.ceil(ACCEPT_VB * rate)));
const dexpayNote = () => (site().exodus ? `An LTC payment to the seller within the payment window, marked with ${sat8(site().exodus.sats)} LTC to the Exodus address so the Omni layer books it. That small amount is gone.`
  : 'A tLTC payment to the seller within the payment window, marked with an empty “omni” OP_RETURN so the Omni layer books it.');
const ranges = (info) => info.ranges.map((r) => `#${r.tokenstart}–#${r.tokenend}`).join(', ');
const offerLabel = (o) => `${(st.info?.id === Number(o.propertyid) ? st.info.p.name : names.get(`${NET}:${Number(o.propertyid)}`) || (st.plist || []).find((x) => Number(x.propertyid) === Number(o.propertyid))?.name) || 'Property'} #${o.propertyid} · ${o.amountavailable} for ${o.litecoindesired} tLTC · ${String(o.seller).slice(0, 10)}…`;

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
  a.onchange = (box, ev) => { if (ev.target.id === 'of-_offer') { const o = a.offers.find((x) => x.txid === ev.target.value); if (o) box.querySelector('#of-amount').value = o.amountavailable; pic(box); } };
  a.map = (v) => { const o = a.offers.find((x) => x.txid === v._offer); if (!o) throw new Error('Please pick an offer.'); return { toaddress: o.seller, propertyid: Number(o.propertyid), amount: v.amount, override: !!v.override }; };
  return a;
}

/** Litecoin main: "Send all" bewegt bei NFTs nur das Guthaben, die Nummern bleiben beim Absender (OmniLite tx.cpp 1192-1241,
 *  kein MoveNonFungibleTokens). Nur eine Warnung im Formular und auf der Karte, keine Sperre (Nutzer 2026-12-22). */
function nftWarning(addr) {
  return async function prep() {
    const what = '“Send all” moves only their balance: the token numbers stay with this address, and balance and numbers no longer match. Use “Send NFTs” in the details of each NFT property instead.';
    const held = await q('omni_getnonfungibletokens', [addr]).catch(() => null);
    this.warn = !Array.isArray(held) ? `If this address holds NFTs: ${what}` : held.length ? `This address holds NFTs (${held.map((x) => `#${x.propertyid}`).join(', ')}). ${what}` : '';
  };
}

/** Ohne gewaehlten Token */
function generalActions(addr) {
  const K = (v) => v._kind;
  const notNft = (v) => K(v) !== 'nft';
  return [
    { k: 'create', t: 'Create token', btns: [{ t: 'Next', fn: (v) => ({ fixed: 'issuancefixed', managed: 'issuancemanaged', nft: 'issuancemanaged', crowd: 'issuancecrowdsale' })[v._kind] }],
      f: [F('_kind', 'Kind', 'sel', { opts: [['fixed', 'Fixed supply'], ['managed', 'Managed (mint/burn later)'], ['nft', 'NFT (non-fungible, managed)'], ['crowd', 'Crowdsale']] }),
        ...Object.entries(KIND_HELP).map(([k, h]) => F(`_kh${k}`, '', 'note', { show: (v) => K(v) === k, html: h })),
        F('ecosystem', 'Ecosystem', 'eco'), F('name', 'Name', 'text'),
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
    { k: 'sendall', t: 'Send all tokens', prep: site().main ? nftWarning(addr) : null, btns: [{ t: 'Next', fn: (v) => (v._funded ? 'funded_sendall' : 'sendall') }],
      f: [F('toaddress', 'To (legacy or P2SH address)', 'to'), F('ecosystem', 'All tokens of the ecosystem', 'eco'), FUNDED, FEEADDR, FUNDNOTE, NOFUND(REF)] },
    actBuy(addr, null),
    { k: 'anydata', t: 'Send data', btns: [{ t: 'Next', fn: 'anydata' }], f: [F('data', 'Data (hex)', 'hex'), F('toaddress', 'Receiver (optional)', 'to', { opt: true })] },
  ];
}

/** Mit gewaehltem Token: nur was zu Token und Rolle passt */
function tokenActions(info, addr) {
  const { id, p } = info;
  const managed = !!p.managedissuance;
  const fixed = { propertyid: id };
  const nftRange = (extra = []) => [F('tokenstart', 'First token', 'int', { def: info.ranges[0]?.tokenstart, help: info.ranges.length ? `Your tokens: ${ranges(info)}` : '' }),
    F('tokenend', 'Last token', 'int', { def: info.ranges[0]?.tokenend }), ...extra];
  const A = [];
  if (info.holder) {
    A.push(info.nft
      ? { k: 'send', t: 'Send NFTs', fixed, btns: [{ t: 'Next', fn: 'sendnonfungible' }], f: [F('toaddress', 'To (legacy or P2SH address)', 'to'), ...nftRange([REF])] }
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
    A.push({ k: 'hdata', t: 'Set holder data', fixed: { ...fixed, issuer: false }, btns: [{ t: 'Next', fn: 'setnonfungibledata' }],
      note: 'Holder data is sent from the owner of the first token – that must be this address.', f: nftRange([F('data', 'Data', 'text', { empty: true })]) });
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
      A.push({ k: 'idata', t: 'Set issuer data', warn: site().main ? ISSUERDATA_WARN : '', fixed: { ...fixed, issuer: true }, btns: [{ t: 'Next', fn: 'setnonfungibledata' }],
        f: [F('tokenstart', 'First token', 'int', { def: '1' }), F('tokenend', 'Last token', 'int', { def: p.totaltokens }), F('data', 'Data', 'text', { empty: true })] });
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
    const pick = info.accepts.find((x) => x.seller === st.pre.seller) || info.accepts[0];
    A.push({ k: 'dexpay', t: 'Pay for accept', note: dexpayNote(), btns: [{ t: 'Next', fn: 'dexpay', title: 'Pay for an accepted offer' }],
      f: [F('_seller', 'Seller', 'sel', { opts: info.accepts.map((x) => [x.seller, `${x.seller} · ${x.amount} tokens · ${x.blocksleft} blocks left`]), def: pick.seller }),
        F('amount', 'tLTC to pay', 'amt', { def: pick.amounttopay })],
      map: (v) => ({ toaddress: v._seller, propertyid: id, amount: v.amount }) });
  }
  return A;
}

/** Die Box rechts (in "Send", wenn der Reiter "Tokens" offen ist) */
export function actionsPane(el, quiet = false) {
  if (!el || el.classList.contains('hidden')) return;
  useChain(el);
  const a = tokenAddr();
  if (!a) { st.sig = ''; noAddr(el); return; }
  const addr = a.address;
  let head, list;
  if (st.detail) {
    head = `<p class="otok"><span>Token: <b>${e(st.info?.p?.name || 'Property')}</b> <span class="muted mono">#${e(st.detail)}</span></span><button type="button" class="link" id="oall">Back to all tokens</button></p>`;
    if (!st.info || st.info.id !== st.detail) {
      st.sig = '';
      el.innerHTML = `${head}<p class="muted">Loading …</p>`;
      el.querySelector('#oall').onclick = backToAll;
      return;
    }
    list = tokenActions(st.info, addr);
  } else {
    head = '<p class="muted small">Choose a token in the middle for its actions, or:</p>';
    list = generalActions(addr);
  }
  const i = st.info;
  const sig = JSON.stringify([addr, st.detail, list.map((x) => x.k), i?.mine?.txid, i?.p?.freezingenabled, i?.accepts?.length, i?.offers?.length]);
  if (quiet && sig === st.sig) return;
  st.sig = sig;
  const cur = list.find((x) => x.k === st.act) || list[0];
  el.innerHTML = `${head}${list.length ? `<div class="chips oacts">${list.map((x) => `<button type="button" data-a="${x.k}" class="${x === cur ? 'on' : ''}">${e(x.t)}</button>`).join('')}</div><div id="oform"></div>`
    : '<p class="muted">Nothing to do with this token from this address: you neither hold nor issued it, and nobody offers it on the DEx.</p>'}`;
  el.querySelector('#oall')?.addEventListener('click', backToAll);
  el.querySelectorAll('.oacts button').forEach((b) => { b.onclick = () => { st.act = b.dataset.a; st.pre = {}; st.sig = ''; actionsPane(el); }; });
  if (cur) drawForm(el.querySelector('#oform'), addr, cur);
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
    case 'insc': h = `${lbl}<select id="${id}-own" class="hidden" aria-label="Your inscriptions"></select><input id="${id}" class="oinsc" autocapitalize="none" spellcheck="false" placeholder="Inscription ID"><div class="tdview"></div><p class="msg wait oinscmsg"></p>
      <div class="row"><button type="button" class="link oinscnew">New inscription …</button></div>${help}`; break;
    case 'note': h = `<p class="muted small">${e(f.html)}</p>`; break;
    case 'eco': h = `${lbl}<select id="${id}">${opt(2, 'Test ecosystem (2)')}${opt(1, 'Main ecosystem (1)')}</select>${help}`; break;
    case 'sel': h = `${lbl}<select id="${id}">${f.opts.map(([k, t]) => opt(k, t)).join('')}</select>${help}`; break;
    case 'prop': if (site().main) { h = `${lbl}<div class="inrow"><input id="${id}" class="opid" inputmode="numeric" autocapitalize="none" spellcheck="false" placeholder="Property ID"><span class="muted small opname"></span></div>${help}`; break; }
      h = `${lbl}<select id="${id}"><option value="">${e(f.none || 'Loading …')}</option></select>${help}`; break;
    case 'bool': h = `<label class="ocheck"><input type="checkbox" id="${id}"${f.def ? ' checked' : ''}> ${e(f.label)}</label>${help}`; break;
    case 'fee': h = `${lbl}<select id="${id}">${addrs().filter((a) => a.address !== addr).map((a) => `<option value="${e(a.address)}">${e(W.TYPE_NAMES[a.type])} · ${e(a.address)}${a.confirmed != null ? ` · ${(Number(a.confirmed) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 })} tLTC` : ''}</option>`).join('')}</select>${help}`; break;
    case 'date': h = `${lbl}<input id="${id}" type="datetime-local">${help}`; break;
    case 'hex': h = `${lbl}<textarea id="${id}" rows="3" autocapitalize="none" spellcheck="false"></textarea>${help}`; break;
    default: h = `${lbl}<input id="${id}" autocapitalize="none" spellcheck="false" value="${e(v)}"${f.kind === 'int' ? ' inputmode="numeric"' : f.kind === 'amt' ? ' inputmode="decimal"' : ''}>${help}`;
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
  if (!st.plist || site().main) return;
  for (const f of act.f.filter((x) => x.kind === 'prop')) {
    const el = box.querySelector(`#of-${f.k}`);
    if (!el) continue;
    const list = st.plist.filter((x) => !f.filter || f.filter(v, x));
    const key = list.map((x) => x.propertyid).join(',');
    if (el.dataset.key === key) continue;
    el.dataset.key = key;
    const keep = el.value;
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

async function drawForm(host, addr, act) {
  if (act.prep) {
    host.innerHTML = '<p class="muted">Loading …</p>';
    try { await act.prep(); } catch (err) { host.innerHTML = `<p class="msg wait">${e(err.message)}</p>`; return; }
    if (!host.isConnected) return;
  }
  st.pre = {};
  const tokLine = st.detail && st.info ? `<p class="muted small">${e(act.t)} · <b>${e(st.info.p.name || 'Property')}</b> <span class="mono">#${e(st.detail)}</span> from your ${e(W.TYPE_NAMES[tokenType()])} address <span class="mono brk">${e(addr)}</span></p>`
    : `<p class="muted small">From your ${e(W.TYPE_NAMES[tokenType()])} address <span class="mono brk">${e(addr)}</span></p>`;
  const help = `${helpOf(act.k) ? `<p class="ohelp">${e(helpOf(act.k))}</p>` : ''}${act.warn ? `<p class="warnline">${e(act.warn)}</p>` : ''}`;
  if (act.empty) { host.innerHTML = `<div class="obox">${tokLine}${help}${act.note ? `<p class="muted small">${e(act.note)}</p>` : ''}<p class="muted">${e(act.empty)}</p></div>`; return; }
  const main = act.f.filter((f) => !f.more), more = act.f.filter((f) => f.more);
  host.innerHTML = `<div class="obox">${tokLine}${help}${act.note ? `<p class="muted small">${act.note.includes('<') ? act.note : e(act.note)}</p>` : ''}
    ${main.map((f) => field(f, addr)).join('')}
    ${more.length ? `<details class="omore"><summary>More options</summary>${more.map((f) => field(f, addr)).join('')}</details>` : ''}
    <label for="ofee">Fee (sat/vByte)</label><div class="inrow"><input id="ofee" inputmode="decimal" value=""><button type="button" class="link hidden" id="ofeeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="ofeehint">Loading fee level …</p>
    <div class="row">${act.btns.map((b, i) => `<button type="button" data-b="${i}"${b.alt ? ' class="alt"' : ''}>${e(b.t)}</button>`).join('')}</div><div class="oresult"></div></div>`;
  const box = host.querySelector('.obox');
  const change = (ev) => { if (act.onchange) act.onchange(box, ev); sync(box, act); };
  box.addEventListener('change', change);
  sync(box, act);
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
  });
  box.querySelectorAll('.oinsc').forEach(inscField);
  act.onready?.(box);
  if (!site().main && act.f.some((f) => f.kind === 'prop')) props().then(() => { if (box.isConnected) sync(box, act); }).catch(() => { /* Auswahl bleibt leer */ });
  let min = 1;
  X.api(`/api/feehint?chain=${NET}`).then((h) => {
    const fe = box.querySelector('#ofee');
    if (!fe || !box.isConnected) return;
    min = h.min || 1;
    if (!fe.value) fe.value = String(min);
    const mf = box.querySelector('#of-minacceptfee');
    if (mf && !mf.value) mf.value = acceptMinFee(min);
    const sug = h.suggest;
    box.querySelector('#ofeehint').textContent = `At least ${String(min)} sat/vByte.${h.note ? ` ${h.note}` : ''}${sug && sug > min ? ` Suggested: ${String(sug)} sat/vByte.` : ''}`;
    if (sug && sug > min) { const u = box.querySelector('#ofeeuse'); u.classList.remove('hidden'); u.onclick = () => { fe.value = String(sug); }; }
  }).catch(() => { const h = box.querySelector('#ofeehint'); if (h) h.textContent = 'No fee level – the minimum fee of the chain applies.'; const mf = box.querySelector('#of-minacceptfee'); if (mf && !mf.value) mf.value = acceptMinFee(min); });
  box.querySelectorAll('button[data-b]').forEach((b) => { b.onclick = () => submit(box, addr, act, act.btns[Number(b.dataset.b)], () => min); });
}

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
  own.onchange = (ev) => { ev.stopPropagation(); inp.value = own.value; show(); };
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
    const v = String(el.value).trim();
    if (!v) {
      if (f.empty) { out[f.k] = ''; continue; }
      if (f.opt) continue;
      throw new Error(`${f.label}: please fill in.`);
    }
    out[f.k] = f.kind === 'amt' ? v.replace(',', '.') : v;
  }
  return out;
}

async function submit(box, addr, act, b, minRate) {
  const btns = [...box.querySelectorAll('button[data-b]')], res = box.querySelector('.oresult');
  const title = b.title || act.t;
  let fn, params;
  try {
    const v = b.bare ? {} : values(box, act);
    fn = typeof b.fn === 'function' ? b.fn(v) : b.fn;
    params = { ...(b.bare ? {} : act.map ? act.map(v) : strip(v)), ...(act.fixed || {}) };
  } catch (err) { return X.msg(box, err.message); }
  const rate = Number((box.querySelector('#ofee').value || String(minRate())).trim().replace(',', '.'));
  if (!(rate > 0)) return X.msg(box, 'Please enter a fee in sat/vByte.');
  if (rate < minRate()) return X.msg(box, `The fee must be at least ${String(minRate())} sat/vByte (otherwise the node will not take it).`);
  X.setBusy(true); btns.forEach((x) => { x.disabled = true; }); res.innerHTML = '';
  try {
    if (!b.bare) for (const f of act.f) if (f.kind === 'insc' && params[f.k]) params[f.k] = await knownInsc(params[f.k]);
    if (!await X.unlock(box, 'To sign, I need your password (it signs the transaction):')) return;
    X.msg(box, 'Checking like OmniLite and building the transaction …', 'wait');
    // die Schluessel aller tLTC-Adressen dieses Kontos (Absender, Gebuehren-Adresse): nur hier im Browser
    const keys = myKeys();
    if (!keys[addr]) throw new Error('This address does not match your words – nothing sent.');
    // der oeffentliche Schluessel der Absender-Adresse: nur fuer Class B (er steht zuerst in jedem Multisig-Ausgang)
    const req = { ...params, fn, fromaddress: addr, pubkey: keys[addr].key.pub };
    // Gebuehr wie beim Senden von Muenzen: mit 0 bauen, signieren, vByte messen, mit vByte x Satz + 1 neu bauen
    let fee = 0, offer, signed;
    for (let n = 0; n < 5; n++) {
      offer = await X.api('/api/omni/offer', { ...req, fee, chain: NET });
      signed = W.signInputs(offer.tx, keys);
      // Core misst die Gebuehr an max(vByte, Sigop-Kosten x 20 / 4): nackte Multisig-Ausgaenge (Class B) zaehlen je 400 vByte
      const want = Math.ceil(Math.max(signed.vsize, offer.tx.sigop_vsize || 0) * rate) + 1;
      if (offer.tx.fee >= want) break;
      fee = want;
    }
    X.msg(box, '', 'muted');
    // Accept (User 2026-12-17): danach zahlt die Seite selbst, sobald die Reservierung im Block steht - hoechstens so viel
    const auto = fn === 'dexaccept' ? await autoPayPlan(params) : null;
    const d = offer.decoded || {};
    const eff = Math.max(signed.vsize, offer.tx.sigop_vsize || 0);
    const spent = offer.tx.inputs.reduce((a, i) => a + i.amount, 0) - offer.tx.outputs.filter((o) => offer.tx.inputs.some((i) => i.script === o.script)).reduce((a, o) => a + o.value, 0);
    const lines = [['Function', `${title} (type ${d.type_int ?? '?'})`], ...offer.lines, ['From', `${offer.from} (${W.TYPE_NAMES[offer.kind] || offer.kind})`],
      ['Dry run', d.valid ? `valid – ${d.type || ''}` : 'not checked'], ['Size', `${signed.vsize} vByte${eff > signed.vsize ? ` – counted as ${eff} vByte for the fee (each multisig output counts 400: signature operations)` : ''}`],
      ['Fee', `${(offer.tx.fee / 1e8).toFixed(8)} tLTC (${(offer.tx.fee / eff).toFixed(2)} sat/vByte${offer.min_fee ? `, offer minimum ${(offer.min_fee / 1e8).toFixed(8)}` : ''})`],
      ['tLTC leaving your addresses', `${(Math.max(0, spent) / 1e8).toFixed(8)} tLTC (${fn === 'dexpay' ? 'price + fee' : 'fee + reference output'}${offer.tx.classb ? ' + multisig outputs' : ''}${exodusOut(offer.tx) ? ' + Exodus output' : ''})`],
      ...(act.warn ? [['Careful', act.warn]] : []),
      ...(offer.tx.classb ? [['Multisig outputs', `${multisigSum(offer.tx)} tLTC – reclaimed right after sending (a second transaction, ${NET === 'btctest' ? '0.2' : '1'} sat/vByte)`]] : []),
      ...(auto ? [['Then automatically', `${site().main ? 'asks you to pay' : 'pays'} at most ${sat8(auto.max)} tLTC to ${auto.seller} as soon as the reservation is in a block (a second transaction, ${rate} sat/vByte, within ${auto.window} blocks). Keep this page open and unlocked – otherwise use “Pay …” in the token details.`]] : [])];
    if (offer.tx.classb && notes.list().length >= NOTES_MAX) throw new Error(`You have ${NOTES_MAX} Class B transactions whose multisig outputs are not reclaimed yet – reclaim them first (Tools → Reclaim multisig outputs).`);
    if (!await X.confirmCard(box, `${title}?`, lines, 'Sign and send', offer.testnet ? '' : realMoney())) { X.msg(box, 'Cancelled.', 'muted'); return; }
    // die Karte kann lange offen gewesen sein: eine Zahlung fuer eine abgelaufene Reservierung waere verloren
    const owed = fn === 'dexpay' ? await stillOwed(addr, params.toaddress, params.propertyid, units8(params.amount)) : null;
    const r = await X.api('/api/omni/send', { offer: offer.offer, hex: signed.hex, chain: NET });
    if (owed) paid.add(owed);
    if (r.reclaim_note) notes.add(r.reclaim_note);
    res.innerHTML = `<p class="msg ok">Sent – waiting for the next block. ${txo(r.txid)}</p>`;
    X.toast(`${title}: sent (${String(r.txid).slice(0, 12)}…) – waiting for the next block.`);
    // Class B (User 2026-12-16): gleich danach die Rueckholung der Multisig-Ausgaenge aus der txid, mit denselben Schluesseln
    if (offer.tx.classb) {
      try {
        const back = await reclaimOne(r.txid, keys);
        res.insertAdjacentHTML('beforeend', `<p class="msg ok">Multisig outputs reclaimed: ${(back.value / 1e8).toFixed(8)} tLTC back to ${e(offer.from)} – ${txa(back.txid)}</p>`);
      } catch (err) {
        res.insertAdjacentHTML('beforeend', `<p class="msg err">Reclaiming the multisig outputs did not go through: ${e(err.message)} This browser keeps the transaction ID – Tools → Reclaim multisig outputs.</p>`);
      }
    }
    if (auto) autoPay(r.txid, addr, auto, rate, res);
  } catch (err) { X.msg(box, err.message); X.toast(loc(err.message), 'err'); } finally { X.setBusy(false); btns.forEach((x) => { x.disabled = false; }); }
}


/** Die Schluessel aller Adressen dieses Kontos auf der Kette (nur hier im Browser, nur entsperrt) */
function myKeys() {
  const c = X.cp(), acct = X.acct(), keys = {};
  if (!acct) throw new Error('The page is locked.');
  for (const t of W.typesOf(c)) {
    const k = W.keyFor(acct.words, c, t);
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

async function autoPayPlan(params) {
  const [list, p] = await Promise.all([q('omni_getactivedexsells'), q('omni_getproperty', [Number(params.propertyid)])]);
  const o = (Array.isArray(list) ? list : []).find((x) => x.seller === params.toaddress && Number(x.propertyid) === Number(params.propertyid));
  if (!o) throw new Error('The offer is gone – nothing sent.');
  return { seller: o.seller, propertyid: Number(o.propertyid), max: payCap(o, params.amount, !!p.divisible), window: Number(o.timelimit) };
}

// Reservierungen, die diese Seite schon bezahlt hat (Zahlung noch nicht im Block): keine zweite Zahlung fuer dieselbe
const paid = new Set();
/** Steht die Reservierung noch offen und kostet sie mindestens `toPay`? -> ihr Schluessel fuer `paid` */
async function stillOwed(addr, seller, propertyid, toPay) {
  const list = await q('omni_getactivedexsells');
  const o = (Array.isArray(list) ? list : []).find((x) => x.seller === seller && Number(x.propertyid) === Number(propertyid));
  const acc = (o?.accepts || []).find((x) => x.buyer === addr);
  if (!acc || units8(acc.amounttopay) < toPay) throw new Error('The reservation is no longer open (paid, lapsed or cancelled) – nothing paid.');
  const key = [NET, addr, seller, propertyid, acc.block].join(':');
  if (paid.has(key)) throw new Error('This page already paid for this reservation – waiting for the next block, nothing paid again.');
  return key;
}
/** Die Exodus-Ausgabe (nur Litecoin main): genau eine, genau 5460 - sonst null */
function exodusOut(tx) {
  const x = site().exodus, l = x ? tx.outputs.filter((o) => o.script === x.script) : [];
  return l.length === 1 && l[0].value === x.sats ? l[0] : null;
}

/** Prueft die Zahlung der Box: der Trockenlauf kauft beim genannten Verkaeufer genau den offenen Betrag, und von unseren
 *  Adressen geht nicht mehr weg als dieser Betrag plus die Gebuehr zum gewaehlten Satz (kein Ausgang an Fremde sonst); auf
 *  Litecoin main dazu genau die Exodus-Ausgabe. */
export function checkDexPay(offer, signed, plan, toPay, rate) {
  const d = offer.decoded || {};
  if (d.valid !== true || !(d.purchases || []).some((x) => x.referenceaddress === plan.seller && units8(x.amountpaid) === toPay && Number(x.propertyid) === plan.propertyid)) {
    throw new Error(`The dry run does not buy from ${plan.seller} for ${sat8(toPay)} tLTC${d.invalidreason ? ` (${d.invalidreason})` : ''} – nothing paid.`);
  }
  if (toPay > plan.max) throw new Error(`The seller now wants ${sat8(toPay)} tLTC, more than the ${sat8(plan.max)} you confirmed – nothing paid.`);
  const tx = offer.tx;
  const own = new Set(tx.inputs.map((i) => i.script));
  const out = BigInt(tx.inputs.reduce((a, i) => a + i.amount, 0) - tx.outputs.filter((o) => own.has(o.script)).reduce((a, o) => a + o.value, 0));
  const eff = Math.max(signed.vsize, tx.sigop_vsize || 0);
  const feeCap = BigInt(Math.ceil(eff * rate) + 1);
  if (site().exodus && !exodusOut(tx)) throw new Error('The payment has no correct Exodus output – nothing paid.');
  if (BigInt(tx.fee) > feeCap || out > toPay + feeCap + BigInt(site().exodus?.sats || 0)) throw new Error('The payment would take more from your addresses than the price and the fee – nothing paid.');
}

/** Nach dem Senden des Accepts: alle 30 s nachsehen; steht er gueltig im Block und ist die Reservierung offen, bauen,
 *  pruefen, signieren, senden. Gesperrt/abgemeldet, Seite zu, Reservierung weg oder teurer: nichts gezahlt, gesagt. */
async function autoPay(acceptTxid, addr, plan, rate, res) {
  const line = document.createElement('p');
  line.className = 'msg wait';
  res.append(line);
  const say = (text, cls = 'wait', html = '') => { line.className = `msg ${cls}`; line.innerHTML = `${e(text)}${html}`; if (cls !== 'wait') X.toast(loc(text), cls === 'ok' ? undefined : 'err'); };
  say(`Waiting for the reservation to be in a block – then the page ${site().main ? 'asks you to pay' : 'pays'} at most ${sat8(plan.max)} tLTC to ${plan.seller}.`);
  let errors = 0;
  const net = NET;
  for (let n = 0; n < 480; n++) {
    await new Promise((r) => setTimeout(r, 30000));
    if (X.chain?.() !== net || NET !== net) continue;   // gerade eine andere Kette offen: warten, bis er zurueck ist
    try {
      const t = await q('omni_gettransaction', [acceptTxid]).catch(() => null);
      if (!t || !t.confirmations) continue;
      if (t.valid === false) return say(`The reservation is invalid (${t.invalidreason || 'no reason'}) – nothing paid.`, 'err');
      const list = await q('omni_getactivedexsells');
      const o = (Array.isArray(list) ? list : []).find((x) => x.seller === plan.seller && Number(x.propertyid) === plan.propertyid);
      const acc = (o?.accepts || []).find((x) => x.buyer === addr);
      if (!acc) return say('The reservation is no longer open (paid, lapsed or cancelled) – nothing paid.', 'err');
      const toPay = units8(acc.amounttopay);
      if (toPay > plan.max) return say(`The seller now wants ${sat8(toPay)} tLTC, more than the ${sat8(plan.max)} you confirmed – nothing paid. Use “Pay …” in the token details if you still want it.`, 'err');
      if (!X.acct()) return say('The page was locked – nothing paid. Unlock and use “Pay …” in the token details.', 'err');
      await stillOwed(addr, plan.seller, plan.propertyid, toPay);
      say(`Reservation in block ${t.block} – ${site().main ? `please confirm the payment of ${sat8(toPay)} tLTC` : `paying ${sat8(toPay)} tLTC …`}`);
      const keys = myKeys();
      const req = { fn: 'dexpay', fromaddress: addr, toaddress: plan.seller, propertyid: plan.propertyid, amount: acc.amounttopay, pubkey: keys[addr].key.pub, chain: NET };
      let fee = 0, offer, signed;
      for (let k = 0; k < 5; k++) {
        offer = await X.api('/api/omni/offer', { ...req, fee });
        signed = W.signInputs(offer.tx, keys);
        const want = Math.ceil(Math.max(signed.vsize, offer.tx.sigop_vsize || 0) * rate) + 1;
        if (offer.tx.fee >= want) break;
        fee = want;
      }
      checkDexPay(offer, signed, plan, toPay, rate);
      if (!await askMain('Pay for your DEx reservation?', [...offer.lines, ['From', addr], ['Fee', `${sat8(offer.tx.fee)} ${site().unit}`]], 'Sign and send')) return say('Cancelled – nothing paid. Use “Pay …” in the token details within the payment window.', 'err');
      if (!X.acct() || NET !== net) return say('The page was locked or shows another chain – nothing paid. Use “Pay …” in the token details.', 'err');
      const owed = await stillOwed(addr, plan.seller, plan.propertyid, toPay);
      const r = await X.api('/api/omni/send', { offer: offer.offer, hex: signed.hex, chain: NET });
      paid.add(owed);
      return say(`${site().main ? 'Paid' : 'Paid automatically'}: ${sat8(toPay)} tLTC to ${plan.seller} – the tokens arrive with the next block. `, 'ok', txa(r.txid));
    } catch (err) {
      // Netz/Box kurz weg: weiter versuchen; was die Pruefung ablehnt, bleibt abgelehnt
      if (/nothing paid|locked/.test(err.message) || ++errors >= 5) return say(`${err.message}${/nothing paid/.test(err.message) ? '' : ' – nothing paid. Use “Pay …” in the token details.'}`, 'err');
    }
  }
  say('No block with the reservation for 4 hours – nothing paid.', 'err');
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

// Notizen der Class-B-Rueckholung (Plan 2026-12-16): nur in diesem Browser, je Konto (Hash, keine Adresse), nur Kette,
// txid, Funktion, Zeitpunkt; hoechstens NOTES_MAX offen. Absender-Adresse und Schluessel stehen ohnehin in der
// Transaktion: beim Zurueckholen probiert der Browser seine Legacy- und P2SH-Schluessel dieser Kette.
const NOTES_MAX = 20;
const notes = {
  key: () => `arcade-reclaim:${X.localId()}`,
  all() { try { return JSON.parse(localStorage.getItem(notes.key()) || '[]'); } catch { return []; } },
  save(l) { try { localStorage.setItem(notes.key(), JSON.stringify(l)); } catch { /* egal */ } },
  list: () => notes.all().filter((n) => n.chain === NET),
  add(n) { const l = notes.all().filter((x) => x.txid !== n.txid); l.push({ chain: n.chain, txid: n.txid, fn: n.fn || '', created: Math.floor(Date.now() / 1000) }); notes.save(l); },
  drop(txid) { notes.save(notes.all().filter((x) => !(x.chain === NET && x.txid === txid))); },
};

/** Rueckholung einer eigenen Class-B-Transaktion: Angebot -> pruefen + signieren -> senden. keys: wie in submit(). */
async function reclaimOne(txid, keys) {
  let o = null, last = null;
  for (const [address, k] of Object.entries(keys)) {
    if (!['legacy', 'nested'].includes(k.type)) continue;
    try { o = await X.api('/api/omni/reclaim', { txid, chain: NET, address, pubkey: k.key.pub }); break; } catch (err) { last = err; }
  }
  if (!o) throw last || new Error('No legacy or P2SH address of this account can reclaim it.');
  const s = checkReclaim(o, txid, keys);
  if (!await askMain('Reclaim the multisig outputs?', [['Transaction', txid], ['Back to your address', `${sat8(s.value)} ${site().unit} to ${o.tx.inputs[0].address}`], ['Fee', `${sat8(o.tx.inputs.reduce((a, i) => a + i.amount, 0) - s.value)} ${site().unit}`]], 'Sign and send')) throw new Error('Cancelled – not reclaimed yet.');
  let r;
  try { r = await X.api('/api/omni/send', { offer: o.offer, hex: s.hex, chain: NET }); } catch (err) { if (err.status === 410) notes.drop(String(txid).toLowerCase()); throw err; }
  notes.drop(String(txid).toLowerCase());
  return { txid: r.txid, value: s.value };
}

function allKeys() {
  const c = X.cp(), acct = X.acct(), keys = {};
  for (const t of W.typesOf(c)) {
    const k = W.keyFor(acct.words, c, t);
    keys[W.addressOf(c, t, k)] = { key: k, type: t };
  }
  return keys;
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
        const back = await reclaimOne(n.txid, allKeys());
        msg.innerHTML = `<span class="msg ok">Reclaimed ${(back.value / 1e8).toFixed(8)} tLTC – ${txa(back.txid)}</span>`;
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

function drawTools(body) {
  const tool = TOOLS.find((x) => x.k === st.tool) || TOOLS[0];
  body.innerHTML = `<label for="otool">Tool</label><select id="otool">${TOOLS.map((x) => `<option value="${x.k}"${x.k === tool.k ? ' selected' : ''}>${e(x.t)}</option>`).join('')}</select>${tool.h ? `<p class="ohelp">${e(tool.h)}</p>` : ''}${tool.k === 'nftdata' && site().main ? `<p class="warnline">${e(ISSUERDATA_WARN)}</p>` : ''}
    ${tool.p.map(([kind, label, def], i) => kind === 'bool' ? `<label class="ocheck"><input type="checkbox" id="ot-${i}"> ${e(label)}</label>`
      : `<label for="ot-${i}">${e(label)}</label>${kind === 'hex' ? `<textarea id="ot-${i}" rows="4" spellcheck="false"></textarea>` : `<input id="ot-${i}" autocapitalize="none" spellcheck="false" value="${e(def || '')}">`}`).join('')}
    ${tool.own ? '' : `<div class="row"><button type="button" id="otgo">Show</button></div><p class="muted small">OmniLite: <span class="mono">${e(tool.m)}</span></p>`}<pre class="opre" id="otout"></pre>`;
  body.querySelector('#otool').onchange = (ev) => { st.tool = ev.target.value; drawTools(body); };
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
