// Accounts und Wallets (Paket 4, Nutzer 2026-12-27): das Menue hinter dem Namen, "Your wallets" im Bereich Account, die eigenen
// Accounts als Empfaenger beim Senden und das Wiederfinden auf einem neuen Geraet.
//
// 12 Woerter = ein Wallet: ein Name, ein Messenger, eine Anmeldung. Account 2, 3 … sind weitere Toepfe darin mit eigenen Adressen
// (die letzte Zahl im Ableitungspfad: …/0/1, …/0/2). Wie viele es gibt, steht nur in diesem Browser, verschluesselt mit einem
// Schluessel aus den 12 Woertern (kit.js marks, "accounts:top"). Die Box erfaehrt weder das noch, welche Wallets hier liegen.
import * as V from './vault.js?v=2';
import * as W from './wallet.js?v=19';
import * as K from './kit.js?v=6';

let X = null;   // Helfer aus app.js
export function setup(x) { X = x; }
const $ = (s) => document.querySelector(s);
const e = (v) => X.esc(v);
const MOST = 90;   // hoechste Nummer; so viele Adressen je Wallet kennt auch der MWEB-Scan (mweb.js LAST)
const isOpen = (id) => !!X.acct() && id === X.localId();
const pause = (ms = 0) => new Promise((ok) => setTimeout(ok, ms));

/** Die hoechste Account-Nummer des offenen Wallets (0 = nur Account 1) */
export const top = () => K.marks.get('accounts', 'top') || 0;
/** Alle Accounts des offenen Wallets */
export const accounts = () => (X.acct() ? Array.from({ length: top() + 1 }, (_, n) => X.potOf(n)) : []);

// ------------------------------------------------------------------ Was ueber die Wallets hier bekannt ist (nur im Speicher)
const known = new Map();   // Wallet -> {one: Account 1, top, names: {kot, arctest}, sums: Map("Kette Nummer" -> {v, at})}
const about = (id) => { if (!known.has(id)) known.set(id, { one: null, top: null, names: {}, sums: new Map() }); return known.get(id); };
let side = null, queue = Promise.resolve();   // die Merker der Wallets, die gerade nicht offen sind, eines nach dem anderen
const topOf = (w) => (queue = queue.then(async () => {
  side ??= K.safe({ prefix: 'arcade-marks:', label: 'arcade-marks-v1' });
  try { await side.open(w.words, w.id); return side.map().get('accounts:top') || 0; } catch { return 0; } finally { side.close(); }
}));
/** Account 1 und die Zahl der Accounts eines Wallets. Das Rechnen haelt den Browser kurz an, darum erst zeichnen lassen */
async function meet(w) {
  const c = about(w.id);
  if (isOpen(w.id)) c.one = X.acct();
  if (!c.one) { await pause(); c.one = W.homeAccount(w.words, X.home().pkh); }
  c.top = isOpen(w.id) ? top() : await topOf(w);
  return c;
}
/** Der Name eines Wallets in der Ebene, die gerade offen ist: '' = es hat keinen, null = weiss noch niemand */
const nameNow = (w) => (isOpen(w.id) ? X.myName() : about(w.id).names[X.homeChain()]?.v ?? null);
const label = (w, i = V.wallets().indexOf(w)) => { const n = nameNow(w); return n || `Wallet ${i + 1}${n === '' ? ' (no name yet)' : ''}`; };
async function askName(w, c) {
  const chain = X.homeChain(), had = c.names[chain];
  if (isOpen(w.id) || (had && Date.now() - had.at < 60000)) return;
  try {
    let v;
    if (X.isArc()) {
      const p = (await X.loadParams()).chains.find((x) => x.chain === chain), a = W.allAddresses(c.one, [p])[chain].legacy;
      const r = await X.api(`/api/arc/profile?who=${encodeURIComponent(a)}`);
      v = r.tag ? `@${r.tag}` : '';
    } else v = (await X.mb('mb_owner', [c.one.address]))?.shown || '';
    c.names[chain] = { v, at: Date.now() };
  } catch { /* bleibt "Wallet 2" */ }
}
/** Das Guthaben eines Accounts auf der Kette der Ebene; null = die Box kann es gerade nicht lesen */
async function askSum(w, c, n) {
  const chain = X.homeChain(), k = `${chain} ${n}`, had = c.sums.get(k);
  if (had && Date.now() - had.at < 30000) return;
  try {
    const p = (await X.loadParams()).chains.find((x) => x.chain === chain), a = W.addressesOf({ words: w.words, n }, [p], [n])[0][chain];
    const r = await X.api('/api/wallets', { addrs: { [chain]: { legacy: a.legacy, nested: a.nested, native: a.native, pq: a.pq } } });
    c.sums.set(k, { v: r.wallets?.find((x) => x.chain === chain)?.total ?? null, at: Date.now() });
  } catch { if (!had) c.sums.set(k, { v: null, at: 0 }); }
}
function sumText(w, n) {
  const chain = X.homeChain(), live = isOpen(w.id) ? X.wallets().get(X.potOf(n)?.address)?.wallets?.find((x) => x.chain === chain)?.total : null;
  const v = live ?? about(w.id).sums.get(`${chain} ${n}`)?.v;
  return v == null ? about(w.id).sums.has(`${chain} ${n}`) ? '–' : '…' : `${X.pep(v)} ${X.unit()}`;
}
/** Alles holen, was im Menue oder in der Liste steht; `draw` nach jedem Stueck, `on` sagt, ob es noch jemand sieht */
async function fill(draw, on, sums) {
  const who = X.acct(), gone = () => X.acct() !== who || !on();
  for (const w of [...V.wallets()].sort((a, b) => isOpen(b.id) - isOpen(a.id))) {
    let c;
    try { c = await meet(w); } catch { continue; }
    if (gone()) return;
    draw();
    const jobs = [() => askName(w, c), ...(sums ? Array.from({ length: c.top + 1 }, (_, n) => () => askSum(w, c, n)) : [])];
    await Promise.all([0, 1, 2].map(async () => { for (let f = jobs.shift(); f && !gone(); f = jobs.shift()) { await f(); if (!gone()) draw(); } }));
    if (gone()) return;
  }
}
/** Das offene Wallet ist zu: nichts davon bleibt */
export function forget() { close(); known.clear(); labels.clear(); allOwn.clear(); clearTimeout(lookT); lookT = null; later.clear(); picked = ''; }

// ------------------------------------------------------------------ Das Menue hinter dem Namen
let menu = null;
export function button(btn) { btn.onclick = () => (menu ? close(true) : open()); if (menu) btn.setAttribute('aria-expanded', 'true'); }
function close(back = false) {
  if (!menu) return;
  menu.remove(); menu = null;
  document.removeEventListener('pointerdown', outside, true); document.removeEventListener('keydown', keys, true); window.removeEventListener('resize', place);
  $('#whobtn')?.setAttribute('aria-expanded', 'false');
  if (back) $('#whobtn')?.focus();
}
const outside = (ev) => { if (!ev.target.closest('.accmenu, #whobtn')) close(); };
function keys(ev) {
  if (ev.key === 'Escape') { ev.preventDefault(); return close(true); }
  if (ev.key === 'Tab') return close();
  if (!['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(ev.key)) return;
  const l = [...menu.querySelectorAll('button')], i = l.indexOf(document.activeElement);
  ev.preventDefault();
  l[ev.key === 'Home' ? 0 : ev.key === 'End' ? l.length - 1 : (i + (ev.key === 'ArrowDown' ? 1 : l.length - 1 + (i < 0))) % l.length].focus();
}
function place() {
  const b = $('#whobtn');
  if (!menu || !b) return;
  const r = b.getBoundingClientRect(), y = Math.round(r.bottom + 6), narrow = matchMedia('(max-width:700px), (orientation:portrait), (max-height:500px)').matches;
  menu.style.top = `${y}px`;
  menu.style.maxHeight = `${Math.round(innerHeight - y - 10)}px`;
  menu.style.right = `${narrow ? 8 : Math.max(8, Math.round(innerWidth - r.right))}px`;
  menu.style.left = narrow ? '8px' : 'auto';
}
function draw() {
  if (!menu) return;
  const n0 = X.pot()?.n, l = X.isArc() ? 'arcade' : 'kotia';
  const html = V.wallets().map((w, i) => {
    const on = isOpen(w.id), last = on ? top() : about(w.id).top || 0;
    return `<div class="amw" role="group" aria-label="${e(label(w, i))}"><h3>${e(label(w, i))}</h3>${Array.from({ length: last + 1 }, (_, n) => {
      const cur = on && n === n0;
      return `<button type="button" role="menuitemradio" aria-checked="${cur}" class="ama${cur ? ' on' : ''}" data-w="${e(w.id)}" data-n="${n}"><b>Account ${n + 1}</b><small>…/0/${n}</small><span>${e(sumText(w, n))}</span></button>`;
    }).join('')}${last < MOST ? `<button type="button" role="menuitem" class="amp" data-add="${e(w.id)}">+ Add account</button>` : ''}</div>`;
  }).join('') + `<button type="button" role="menuitem" class="amp" data-go="wallet">+ Add wallet (12 words)</button>
    <div class="amr"><button type="button" role="menuitem" data-go="list">Your wallets</button></div>
    <div class="amr aml" role="group" aria-label="Layer"><span>Layer</span>${[['kotia', 'Kotia'], ['arcade', 'Arcade']].map(([k, t]) => `<button type="button" role="menuitemradio" aria-checked="${k === l}" data-l="${k}"${k === l ? ' class="on"' : ''}>${t}</button>`).join('')}</div>
    <div class="amr"><button type="button" role="menuitem" data-go="lock">Lock</button><button type="button" role="menuitem" data-go="out">Sign out</button></div>`;
  if (menu._html === html) return;
  const at = document.activeElement?.closest?.('.accmenu') ? [...menu.querySelectorAll('button')].indexOf(document.activeElement) : -1, y = menu.scrollTop;
  menu._html = html; menu.innerHTML = html; menu.scrollTop = y;
  if (at >= 0) menu.querySelectorAll('button')[at]?.focus({ preventScroll: true });
}
function open() {
  document.querySelector('.navmenu')?.remove();
  menu = document.createElement('div');
  menu.className = 'accmenu';
  menu.setAttribute('role', 'menu');
  menu.setAttribute('aria-label', 'Accounts and wallets');
  menu.onclick = (ev) => {
    const b = ev.target.closest('button');
    if (!b) return;
    const d = b.dataset;
    close();
    if (d.w) go(d.w, Number(d.n)); else if (d.add) add(d.add); else if (d.l) X.openLayer(d.l);
    else if (d.go === 'wallet') addWallet();
    else if (d.go === 'list') toList();
    else if (d.go === 'lock') location.reload();   // wie Neuladen: danach oeffnet das Passwort (laeuft noch etwas, fragt der Browser nach)
    else if (d.go === 'out') { X.showPanel('M'); X.askOut(X.P.M.querySelector('.box') || X.P.M); }
  };
  document.body.append(menu);
  draw(); place();
  $('#whobtn')?.setAttribute('aria-expanded', 'true');
  menu.querySelector('.ama.on')?.focus({ preventScroll: true });
  document.addEventListener('pointerdown', outside, true); document.addEventListener('keydown', keys, true); window.addEventListener('resize', place);
  const mine = menu;
  fill(draw, () => menu === mine, true);
}
const go = (id, n) => (isOpen(id) ? X.openAccount(n) : X.askWallet(id, { n }));
/** "+ Add account": ein Klick, keine Eingabe. Er beginnt leer und bekommt eigene Adressen auf jeder Kette */
async function add(id) {
  if (!isOpen(id) && !await X.askWallet(id)) return;
  const n = top() + 1;
  if (n > MOST) return;
  K.marks.set('accounts', 'top', n);
  X.openAccount(n);
  X.changed();
  X.toast(`Account ${n + 1} is open. It has its own addresses on every chain.`);
}

// ------------------------------------------------------------------ "Your wallets" (Bereich Account)
let picked = '';   // das angeklickte Wallet
function toList() {
  if (X.area() !== 'arcade') location.hash = 'arcade';
  X.soon('#walbox', () => { X.showPanel('M'); X.P.M.scrollTop = 0; });
}
export function drawList() {
  const el = $('#wallist'), l = V.wallets();
  if (!el) return;
  if (!l.some((w) => w.id === picked)) picked = X.localId();
  const html = `<div class="list wals">${l.map((w, i) => {
    const on = isOpen(w.id), sel = w.id === picked, n = (on ? top() : about(w.id).top || 0) + 1;
    return `<div class="li wal${sel ? ' on' : ''}"><button type="button" class="walp" data-p="${e(w.id)}" aria-expanded="${sel}"><b>${e(label(w, i))}</b> <span class="muted small">${n} account${n === 1 ? '' : 's'}</span>${on ? ' <span class="tag ok">open</span>' : ''}</button>
      ${sel ? `<div class="row tight">${on ? '<button type="button" class="alt sm" data-do="add">+ Add account</button>' : '<button type="button" class="sm" data-do="open">Open</button>'}<button type="button" class="alt sm" data-do="words">Show 12 words</button><button type="button" class="alt sm" data-do="out">Remove</button></div>` : ''}</div>`;
  }).join('')}</div>`;
  if (!$('#walwords')) el.insertAdjacentHTML('afterend', '<div id="walwords"></div>');
  if (el._html !== html) {
    X.putHtml(el, html);
    el.querySelectorAll('[data-p]').forEach((b) => { b.onclick = () => { picked = b.dataset.p; hideWords(); drawList(); el.querySelector(`[data-p="${CSS.escape(picked)}"]`)?.focus(); }; });
    el.querySelectorAll('[data-do]').forEach((b) => { b.onclick = () => ({ add: () => add(picked), open: () => X.askWallet(picked), words: () => showWords(picked), out: () => remove(picked) })[b.dataset.do](); });
  }
  if (!el._filled) { el._filled = true; fill(drawList, () => $('#wallist') === el, false); }
}
const hideWords = () => $('#walwords')?.replaceChildren();
/** Die 12 Woerter eines Wallets: nur nach dem Passwort, auch wenn alles offen ist, und hoechstens zwei Minuten */
export function showWords(id) {
  if (X.area() !== 'arcade') location.hash = 'arcade';
  X.soon('#wallist .wal', async () => {
    X.showPanel('M');
    picked = id; drawList(); hideWords();
    const box = $('#walbox'), w = V.wallets().find((x) => x.id === id);
    if (!w) return;
    const pw = await X.askPassword(box, V.wallets().length > 1 ? `Password to show the 12 words of ${label(w)}. Make sure nobody is watching.` : 'Password to show your 12 words. Make sure nobody is watching.');
    if (!pw || !box.isConnected) return;
    try {
      X.msg(box, 'Opening …', 'wait');
      const words = (await V.read(V.tab(), pw)).list.find((x) => x.id === id)?.words, el = $('#walwords');
      X.msg(box, '', 'muted');
      if (!words || !el) return;
      el.innerHTML = `<div class="warnbox shown"><div class="words">${words.split(' ').map((x) => `<span>${e(x)}</span>`).join('')}</div><div class="row"><button type="button" class="alt" id="hidew">Hide again</button></div></div>`;
      const shown = el.firstElementChild;
      $('#hidew').onclick = hideWords;
      setTimeout(() => shown.remove(), 120000);
      shown.scrollIntoView({ block: 'nearest' });
    } catch (err) { X.msg(box, err.message); }
  });
}
/** Ein Wallet aus diesem Browser nehmen. Das letzte geht nur mit "Sign out", das offene erst, wenn ein anderes offen ist */
async function remove(id) {
  const box = $('#walbox'), l = V.wallets(), w = l.find((x) => x.id === id), t = w && label(w);
  if (!w) return;
  if (l.length < 2) { X.showPanel('R'); return X.askOut($('#outbox')); }
  hideWords();
  const next = l.find((x) => x.id !== id);
  if (!await X.confirmCard(box, `Remove ${t} from this browser?`, isOpen(id) ? [['Then', `${label(next)} is opened`]] : [], 'Remove', { warn: 'Its 12 words are deleted from this browser, in every open tab. Do you have them on paper? Without them this wallet is gone.' })) return;
  if (isOpen(id) && !await X.askWallet(next.id)) return;
  try { await V.remove([id]); } catch (err) { X.toast(err.message, 'err'); return; }
  X.lastOpen.forget([id]); known.delete(id);
  X.others.out([id]);
  X.changed();
  X.toast(`${t} is no longer in this browser.`);
}
/** "+ Add wallet": 12 Woerter eintippen oder neue bekommen. Sie kommen zu den anderen, unter dasselbe Passwort */
export function addWallet() {
  if (X.area() !== 'arcade') location.hash = 'arcade';
  X.soon('#walmask', () => {
    const mask = $('#walmask'), box = $('#walbox');
    if (mask.firstElementChild) return;
    const shut = () => { mask.innerHTML = ''; box.classList.remove('hidden'); };
    const choose = () => {
      mask.innerHTML = `<div class="box signin"><h2>Add a wallet</h2>
        <p class="muted small">Every wallet has its own 12 words, its own name and its own messages. It is locked in this browser together with the others, with the same password.</p>
        <div class="row"><button type="button" class="wide" id="wahave">I have 12 words</button></div>
        <div class="row"><button type="button" class="wide alt" id="wanew">Create new 12 words</button></div>
        <div class="row split"><button type="button" class="link" id="wano">Cancel</button></div></div>`;
      $('#wahave').onclick = () => { X.stepIn(choose); X.haveWords(mask, take); };
      $('#wanew').onclick = () => { X.stepIn(choose); X.newWords(mask, take); };
      $('#wano').onclick = X.stepOut;
    };
    const take = async (words) => {
      mask.innerHTML = '<div class="box"><p class="msg wait">Locking the words in this browser …</p></div>';
      const had = V.wallets().some((w) => w.words === words);
      let bad = '';
      if (!had) try { X.others.vault(await V.add(words)); } catch (err) { bad = err.message; }
      await X.stepsDone();
      shut();
      if (bad) return X.msg(box, bad);
      const w = V.wallets().find((x) => x.words === words);
      if (had) X.toast('This wallet is already here.', 'wait');
      picked = w.id;
      drawList();
      if (!isOpen(w.id) && await X.askWallet(w.id) && !had) X.toast('Wallet added. It is locked in this browser with the same password.');
    };
    X.showPanel('M');
    box.classList.add('hidden');
    X.stepIn(shut);
    choose();
    X.P.M.scrollTop = 0;
  });
}

// ------------------------------------------------------------------ Eigene Accounts als Empfaenger
const labels = new Map();   // Adresse -> "Account 2", fuer die Karte vor dem Senden
export const nameOf = (address) => labels.get(address) || '';
/** Unter "To": die anderen eigenen Accounts, ein Klick setzt die Adresse ein. Wer nur einen Account hat, sieht nichts davon */
export function own(el, input, chain, type = '') {
  if (!el || !input) return;
  const show = (to) => {
    if (!el.isConnected) return;
    X.putHtml(el, to.length ? `<span class="muted small">Your accounts</span>${to.map((x, i) => `<button type="button" data-i="${i}" title="${e(x.address)}">${e(x.t)}</button>`).join('')}` : '');
    el.querySelectorAll('button').forEach((b) => { b.onclick = () => K.put(input, to[Number(b.dataset.i)].address); });
  };
  if (!list(chain, type, show)) el.replaceChildren();
}
/** Die anderen eigenen Accounts auf dieser Kette, erst die des offenen Wallets, dann die der anderen: `show([{address, t}])` nach jedem
 *  Schritt. `type`: legacy, nested, native, pq oder mweb (sonst der, der im Wallet gewaehlt ist). false: es gibt keine */
export function list(chain, type, show) {
  const who = X.pot(), l = V.wallets(), to = [];
  if (!who || (l.length < 2 && !top())) return false;
  const from = (w, last, c, t) => {
    const mine = isOpen(w.id), ns = Array.from({ length: last + 1 }, (_, n) => n).filter((n) => to.length < 12 && !(mine && n === who.n));
    const all = t === 'mweb' ? [] : W.addressesOf({ words: w.words, n: 0 }, [c], ns).map((x) => x[chain]), got = t === 'mweb' ? ns.map((n) => X.mwebAddress(w.words, chain, n)) : all.map((x) => x[t]);
    ns.forEach((n, i) => {
      if (!got[i] || to.length >= 12) return;
      const name = `${mine ? '' : `${label(w)} · `}Account ${n + 1}`;
      to.push({ address: got[i], t: name });
      for (const a of [got[i], ...Object.values(all[i] || {})]) if (a) labels.set(a, name);   // auch seine anderen Adressformen: Token liegen auf Nested oder Legacy
    });
    show(to);
  };
  X.loadParams().then(async (p) => {
    const c = p.chains.find((x) => x.chain === chain), pick = type || X.curType(), t = pick === 'mweb' || (c && W.typesOf(c).includes(pick)) ? pick : c && W.typesOf(c).includes('native') ? 'native' : 'legacy';
    if (!c || X.pot() !== who) return;
    from(l.find((w) => isOpen(w.id)), top(), c, t);
    for (const w of l) {
      if (isOpen(w.id)) continue;
      const k = await meet(w);
      await askName(w, k);
      if (X.pot() !== who) return;
      from(w, k.top, c, t);
    }
  }).catch((err) => console.warn('own accounts:', err.message));
  return true;
}
/** Alle Adressen des offenen Wallets auf einer Kette -> Nummer ihres Accounts, auch die auf MWEB */
const allOwn = new Map();   // "Kette hoechste Nummer" -> {who, map}
export async function ours(chain) {
  const who = X.acct(), k = `${chain} ${top()}`, had = allOwn.get(k), map = new Map();
  if (!who) return map;
  if (had?.who === who) return had.map;
  const c = (await X.loadParams()).chains.find((x) => x.chain === chain), ns = Array.from({ length: top() + 1 }, (_, n) => n);
  if (!c || X.acct() !== who) return map;
  W.addressesOf(who, [c], ns).forEach((x, n) => Object.values(x[chain] || {}).forEach((a) => { if (a) map.set(a, n); }));
  if (X.hasMweb(chain)) ns.forEach((n) => map.set(X.mwebAddress(who.words, chain, n), n));
  allOwn.set(k, { who, map });
  return map;
}

// ------------------------------------------------------------------ Wiederfinden: gibt es auf den Ketten schon Account 2, 3 …?
// Je Kette die naechsten fuenf Nummern nach der hoechsten bekannten, nach Coins, Tokens und NFTs. Ein Treffer oeffnet alle bis
// dahin, und die Suche geht wieder fuenf weiter. Eine Kette, die gerade nicht antwortet, gilt nicht als gesucht. Bis wohin schon
// gesucht wurde, merkt sich der Browser ("accounts:looked"): das hier laeuft je Wallet und Geraet nur einmal
const GAP = 5, MB = { kot: 'legacy', ltc: 'native', ltctest: 'native', btc: 'native', btctest: 'native' }, OMNI = ['ltc', 'ltctest', 'btctest'];
let lookT = null, looking = false;
const later = new Map();   // Kette -> vorher nicht noch einmal fragen
const looked = () => K.marks.get('accounts', 'looked') || {};
const last = () => Math.min(top() + GAP, MOST);
const missing = (chains, n) => chains.filter((c) => (looked()[c.chain] || 0) < n && (later.get(c.chain) || 0) < Date.now());
/** Nach jedem frischen Guthaben gerufen; tut nur etwas, wenn noch etwas zu suchen ist, und erst, wenn die Seite steht */
export function look() {
  if (looking || lookT || !X.acct() || !K.marks.ready()) return;
  lookT = setTimeout(() => { lookT = null; search().catch((err) => console.warn('looking for accounts:', err.message)); }, 4000);
}
async function search() {
  const who = X.acct(), here = () => !!who && X.acct() === who && K.marks.ready() && !document.hidden, had = top();
  if (!here()) return;
  looking = true;
  try {
    const { chains } = await X.loadParams();
    for (let n = top() + 1; here() && n <= last(); n++) {
      const cs = missing(chains, n);
      if (!cs.length) continue;
      const r = await onAccount(who, n, cs);
      if (!here()) return;
      if (r.hit) raise(n);
      const l = { ...looked() };
      for (const c of cs) if (r.seen.has(c.chain)) l[c.chain] = Math.max(l[c.chain] || 0, n); else later.set(c.chain, Date.now() + 600e3);
      await K.marks.set('accounts', 'looked', l);
    }
    if (here() && top() > had) tell(had);
  } finally { looking = false; }
}
/** Liegt auf Account `n` etwas? -> {hit, seen: die Ketten, die eine Antwort gaben} */
async function onAccount(who, n, cs) {
  const all = W.addressesOf(who, cs, [n])[0], seen = new Set();
  const r = await X.api('/api/wallets', { addrs: Object.fromEntries(cs.map(({ chain: c }) => [c, { legacy: all[c].legacy, nested: all[c].nested, native: all[c].native, pq: all[c].pq }])) });
  let hit = false;
  for (const { chain } of cs) {
    const l = r.wallets?.find((x) => x.chain === chain)?.addresses || [];
    if (l.length && l.every((x) => x.ready && x.confirmed != null)) seen.add(chain);
    if (l.some((x) => x.confirmed || x.unconfirmed || x.immature || x.coins || x.held_coins)) hit = true;
  }
  if (hit) return { hit, seen };
  const any = (v) => (Array.isArray(v) ? v.length > 0 : !!v && Object.values(v).some((x) => (Array.isArray(x) ? x.length : Number(x))));
  await Promise.all([...seen].flatMap((chain) => {
    const net = chain === 'kot' ? undefined : chain, jobs = [];
    if (MB[chain]) jobs.push(X.mb('mb_balances', [all[chain][MB[chain]]], net), X.mb('mb_nfts', [all[chain][MB[chain]], null, null, 1], net).then((v) => (Array.isArray(v) ? v : v?.ranges || v?.list || v)));
    if (OMNI.includes(chain)) jobs.push(X.api('/api/omni/wallet', { addresses: [all[chain].legacy, all[chain].nested], chain }).then((v) => v.addresses.flatMap((a) => a.tokens || [])));
    return jobs.map((p) => p.then((v) => { if (any(v)) hit = true; }, () => { seen.delete(chain); }));
  }));
  return { hit, seen };
}
function raise(n) {
  if (n <= top() || n > MOST) return false;
  K.marks.set('accounts', 'top', n);
  X.changed(); draw();
  return true;
}
const tell = (had) => X.toast(top() === had + 1 ? `Found again: Account ${top() + 1}. Click your name at the top to open it.` : `Found again: Accounts ${had + 2} to ${top() + 1}. Click your name at the top to open them.`);
/** Der MWEB-Scan hat Coins auf einem Account gefunden, den es hier noch nicht gab */
export function found(chain, n) { const had = top(); if (raise(n)) tell(had); }
