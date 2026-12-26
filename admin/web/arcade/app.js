// LiteWorldsQuest monOS: die Nutzer-Seite (Wallet, Nachrichten, Apps, Deine Arcade). Konten wie in den Arcades: 12 Woerter, im Browser mit dem Passwort verschluesselt;
// die Box kann es nicht oeffnen. Seit S4 (Plan /state/log/moonbrix-s4-plan-2026-12-19.md) ist Kotia die Heimat: Namen
// sind MoonBrix-IPs (name.tld) statt @names, Nachrichten und Wallet-Beweise sind MoonBrix-Befehle (moonbrix.js).
//
// Aufbau wie der SyFy-Kontrollraum: Kopfleiste mit Modus-Reitern, drei Panels (links / Mitte / rechts), Laufband unten;
// die Seite scrollt nie, nur die Panels. v10 (Plan /state/log/user-ui-plan-v10-2026-11-30.md, 2026-12-01): je Bereich
// das Wichtigste in die Mitte; eigene Bestaetigungs-Karte, Meldungen oben rechts, Werteleiste ueberall, Statuslaempchen,
// leere Zustaende fuehren weiter; Nachrichten wie ein Messenger; Handy: Panel-Reiter unten.
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=15';
import * as O from './omni.js?v=21';
import * as S from './swap.js?v=6';
import * as D from './ord.js?v=18';
import * as U from './upload.js?v=18';
import * as MT from './mbtools.js?v=23';
import { qrSvg } from './qr.js?v=1';
import * as MB from './moonbrix.js?v=4';
import * as N from './notify.js?v=3';
import * as MBL from './mbltc.js?v=21';
import * as MW from './mweb.js?v=11';
import * as OT from './ordtx.js?v=3';
import * as RI from './rings.js?v=1';
import * as OA from './oldaddr.js?v=2';
import * as MG from './merge.js?v=2';
// Die Heimat ist Kotia (Plan MoonBrix S4): Konto-Adressen in Kotia-Form (/api/home)
const HOME = await fetch('/api/home', { cache: 'no-store' }).then((r) => (r.ok ? r.json() : null)).catch(() => null);
C.setHome(HOME);
const HU = 'KOT';                  // Einheit der Heimat
const HN = 'Kotia';                // ihr Name
const ACC = 'kot';                 // das Konto der Arcade in der Kettenliste (/api/wallets "account")
// Die Ebene (Nutzer 2026-12-23): beim Anmelden und Entsperren waehlt man Kotia oder Arcade; dieselben 12 Woerter, dasselbe
// Konto. Alles Eigene der Arcade-Ebene (@name, Messenger von arcade-v1, erste Schritte mit tARC) steht in arc.js und wird
// nur dort geladen. Gemerkt wird im Browser nur die Wahl.
const ARC = 'arctest';
let A = null;                      // arc.js, sobald gebraucht

const $ = (s) => document.querySelector(s);
const P = { L: $('#L'), M: $('#M'), R: $('#R') };   // Inhalte der drei Panels
let acct = null;      // entsperrtes Konto (nur in diesem Tab): {words, priv, pub, address, login, msg}
let timer = null, quickTimer = null;
const draft = { to: '', tx: '' };   // halb geschriebene Nachricht ueberlebt das Auffrischen
const emptyInbox = () => ({ mine: [], seen: new Set(), wait: new Map(), told: new Set(), ready: false });
let inbox = emptyInbox();   // entschluesselte Nachrichten (nur in diesem Tab)
const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
N.setup({ esc });   // Sicherheits-Fix 2026-12-20 (A-W01): Meldungstexte escapen
const pep = (s) => (Number(s || 0) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 });
const clean = (t) => String(t || '').trim().replace(/^@/, '').toLowerCase();
const looksAddr = (t) => /^[1-9A-HJ-NP-Za-km-z]{26,35}$/.test(String(t || '').trim());
const store = {   // nur kleine Merker dieses Browsers (zuletzt geoeffnete Apps); Fehler egal
  get(k, d) { try { return JSON.parse(localStorage.getItem(k) || 'null') ?? d; } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* egal */ } },
};

// Anmeldung ohne Nutzerdatenbank (Plan 2026-12-16): die 12 Woerter liegen offen nur im RAM (acct); mit dem Passwort
// dieses Tabs versiegelt (arcadeSeal: PBKDF2-SHA512 600 000, AES-256-GCM) im sessionStorage (Neuladen = gesperrt, das
// Passwort entsperrt; Tab zu = weg) und nur auf Wunsch ("Remember on this device") in IndexedDB. Nie im Browser-
// Speicher: die Woerter offen, Schluessel, Adressen. Das App-Fenster (eigener Tab) bekommt den versiegelten Block
// ueber BroadcastChannel – im selben Browser, nie ueber das Netz.
const SEAL = 'arcade-sealed';
const idb = (mode, fn) => new Promise((res) => {
  try {
    const o = indexedDB.open('arcade', 1);
    o.onupgradeneeded = () => o.result.createObjectStore('kv');
    o.onerror = () => res(null);
    o.onsuccess = () => {
      try { const t = o.result.transaction('kv', mode), r = fn(t.objectStore('kv')); t.oncomplete = () => res(r && 'result' in r ? r.result : null); t.onerror = () => res(null); } catch { res(null); }
    };
  } catch { res(null); }
});
const sealed = {
  tab() { try { return JSON.parse(sessionStorage.getItem(SEAL) || 'null'); } catch { return null; } },
  setTab(b) { try { sessionStorage.setItem(SEAL, JSON.stringify(b)); } catch { /* egal */ } },
  kept: async () => (await idb('readonly', (st) => st.get(SEAL))) || null,
  keep: (b) => idb('readwrite', (st) => st.put(b, SEAL)),
  async forget() { try { sessionStorage.removeItem(SEAL); } catch { /* egal */ } await idb('readwrite', (st) => st.delete(SEAL)); },
};
// Sicherheits-Fix 2026-12-21 (A-W03, Nutzer: Rueckfrage): der Block geht erst nach "Allow" in diesem Tab hinaus. Sofort
// geht nur "asking" zurueck, damit das App-Fenster weiss, dass es warten soll.
try {
  const bc = new BroadcastChannel('arcade-seal');
  let asking = null;   // die offene Rueckfrage (nur eine zugleich)
  bc.onmessage = (e) => {
    if (!e.data || e.data.q !== 'sealed' || typeof e.data.id !== 'string' || !acct || !sealed.tab()) return;
    const id = e.data.id.slice(0, 40);
    if (asking) { bc.postMessage({ a: 'denied', id }); return; }
    bc.postMessage({ a: 'asking', id });
    const t = document.createElement('div');
    t.className = 'toast ask-seal';
    t.setAttribute('role', 'alertdialog');
    t.innerHTML = '<span>An app window in this browser asks for your account (locked with the password of this tab). Allow it only if you just opened an app.</span><button type="button" class="yes">Allow</button><button type="button" class="alt no">Deny</button>';
    const done = (yes) => {
      clearTimeout(asking); asking = null; t.remove();
      const b = sealed.tab();
      bc.postMessage(yes === true && acct && b ? { a: 'sealed', id, blob: b } : { a: yes === 'timeout' ? 'timeout' : 'denied', id });
    };
    asking = setTimeout(() => done('timeout'), 115000);
    t.querySelector('.yes').onclick = () => done(true);
    t.querySelector('.no').onclick = () => done(false);
    $('#toasts').prepend(t);
    if (document.title.indexOf('(!) ') !== 0) {
      const was = document.title; document.title = `(!) ${was}`;
      const back = () => { document.title = was; };
      t.querySelector('.yes').addEventListener('click', back); t.querySelector('.no').addEventListener('click', back);
      setTimeout(back, 115000);
    }
  };
} catch { /* ohne BroadcastChannel: das App-Fenster fragt dann nach den 12 Woertern */ }
// Merker dieses Browsers je Konto (App-Zustimmungen, Rueckhol-Notizen): Schluessel = Hash, nie Adresse oder Schluessel
const localId = (a = acct) => (a ? C.bytesToHex(C.sha256(new TextEncoder().encode(`arcade-local:${a.login.pubkey}`))).slice(0, 24) : '');
const grants = { get: (a = acct) => store.get(`arcade-grants:${localId(a)}`, {}), set: (g) => store.set(`arcade-grants:${localId()}`, g) };
// Anklingeln (rings.js, wie arcade-v1): je App ein Schalter, nur auf der Arcade-Ebene (dort steht das Adressbuch) und nur bei
// Apps auf tARC und tPEP. Gemerkt nur in diesem Browser, je Konto.
const ringing = { get: () => store.get(`arcade-rings:${localId()}`, {}), set: (g) => store.set(`arcade-rings:${localId()}`, g) };
const canRing = (a) => !!(me && acct && isArc() && a.card && ['test', ARC].includes(a.chain));
const ringSync = () => RI.set(!!(me && acct && isArc() && A && me.arc?.address && Object.keys(ringing.get()).length));
RI.setup({ esc, apps: () => loadApps(), allowed: (card) => !!ringing.get()[card], box: () => $('#toasts'), opened: (a) => recent(appKey(a)),
  known: async (address, tag) => { await A.poll(); return A.contactOf(address, tag); },
  get: async (path) => { const r = await fetch(path, { cache: 'no-store', credentials: 'same-origin' }); if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.json(); } });
// Anzeige-Name: die IP, die das Konto am laengsten haelt (name.tld, MoonBrix), sonst guest<Nummer> (von der Box)
const myName = () => (!me ? '' : isArc() ? (me.arc?.tag ? `@${me.arc.tag}` : me.guest || me.arc?.guest || 'guest') : me.held || me.guest);
let layer = store.get('arcade-layer', 'kotia') === 'arcade' ? 'arcade' : 'kotia';
const isArc = () => layer === 'arcade';
const homeNet = () => (isArc() ? ARC : ACC);
const layerName = () => (isArc() ? 'ARCADE' : HN);
const layerUnit = () => (isArc() ? 'tARC' : HU);
/** Unter dem Titel: in welchem Netz das Konto gerade steht */
function subline() { $('#sub').textContent = `monOS · ${isArc() ? 'Account in the Arcade network · ARCADE testnet' : `Account on ${HN}`}`; }
/** Die Wahl auf der Anmelde- und der Entsperr-Seite */
const layerChoice = () => `<div class="tabs layer" role="group" aria-label="Layer">${[['kotia', 'Kotia'], ['arcade', 'Arcade']].map(([k, t]) => `<button type="button" data-l="${k}" aria-pressed="${layer === k}" class="${layer === k ? 'on' : ''}">${t}</button>`).join('')}</div><p class="muted small" id="layt"></p>`;
function layerWire() {
  const show = () => {
    document.querySelectorAll('.layer button').forEach((b) => { b.classList.toggle('on', b.dataset.l === layer); b.setAttribute('aria-pressed', String(b.dataset.l === layer)); });
    $('#layt').textContent = isArc() ? 'Your @name and messenger of the Arcade network, wallet starts with tARC.' : 'Your name.tld and messenger on Kotia, wallet starts with KOT.';
    if ($('#layh')) $('#layh').textContent = `${layerName()} · ${layerUnit()}`;
    if ($('#layn')) $('#layn').textContent = layerName();
    subline();
    ticker();
  };
  document.querySelectorAll('.layer button').forEach((b) => { b.onclick = () => { layer = b.dataset.l; store.set('arcade-layer', layer); curChain = startChain(); show(); }; });
  show();
}
/** Was die Arcade-Ebene braucht: ihre Datei und den Stand auf der ARCADE-Chain (me.arc) */
const arcFile = () => import('./arc.js?v=9');
async function loadArc(m) {
  if (!isArc()) return m;
  if (!A) {
    const a = await arcFile();
    a.setup({ api, esc, pep, msg, toast, confirmCard, copy, loadParams, layout, showPanel, stats, P, me: () => me, acct: () => acct,
      setBusy: (on) => { busyNow = on; }, reload: () => home(), opened: () => store.get('arcade-recent-apps', []).length > 0,
      arrived: (n) => { if (area() !== 'msgs') { unread += n; navMenu(area()); } toast(n === 1 ? 'New message' : `${n} new messages`); },
      pay: (to) => { curChain = ARC; store.set(chainKey(), curChain); draft4(ARC).to = to; sendName = ''; focusAmount = true; location.hash = 'wallet'; } });
    A = a;
  }
  try { m.arc = await A.load(); } catch (e) { if (e.status === 401) throw e; m.arc = { ...(me?.arc?.address ? me.arc : {}), error: e.message }; }
  if (!m.guest) m.arc.guest = 'guest';
  return m;
}
// Bei der Box anmelden: Unterschrift mit dem Konto-Schluessel und mit der Kotia-Adresse ueber dieselbe Zufallszahl
// dazu der Schluessel der Test-Ketten (44'/1', derselbe fuer tPEP und tARC): Apps sehen das Wallet ihrer Kette (2026-12-22)
async function signIn(a) {
  const t = W.keyFor(a.words, { chain: 'test', testnet: true }, 'legacy');
  const ch = await api('/api/challenge');
  await api('/api/login', { pubkey: a.login.pubkey, address: a.address, coinpub: a.pub, nonce: ch.nonce,
    sig: C.signLogin(a.login.secret, ch.message), coinsig: C.signMessage(a.priv, ch.message),
    testpub: t.pub, testsig: C.signMessage(t.priv, ch.message), grants: grants.get(a) });
}

// Kettenabhaengige Aufrufe stellen das Laempchen (A4): gelingen sie -> synchron; 5xx / "baut noch auf" -> wird geholt
const CHAINISH = /^\/(api\/(mb|mbtx|chainpay|chainsend)|r\/)/;
// Kommt auf eine Abfrage 12 s lang nichts oder reisst die Verbindung ab, fragt die Seite einmal neu (Nutzer 2026-12-26,
// Ladezeiten; Chrome merkt selbst erst nach rund 10 s, dass eine alte Verbindung tot ist). Die erste Frage laeuft weiter, es
// gilt, was zuerst antwortet: ist die Box nur langsam, geht nichts verloren. Nach 36 s ohne Anfang einer Antwort ist Schluss.
// Nur was liest: Anmelden, Bauen und Senden gehen genau einmal hinaus und warten auf ihre Antwort
const ASKS = /^\/api\/(wallets|mb)$/, WAIT = 12000;
async function askTwice(once) {
  const stop = new AbortController(), timers = [];
  const after = (ms, f) => timers.push(setTimeout(f, ms)), clear = () => timers.forEach((t) => clearTimeout(t));
  const ask = (ms) => { after(ms, () => stop.abort()); return once(stop.signal, clear); };
  const first = ask(3 * WAIT);
  const again = new Promise((ok) => { after(WAIT, ok); first.catch(ok); }).then(() => ask(2 * WAIT));
  try { return await Promise.any([first, again]); } finally { clear(); stop.abort(); }
}
async function api(path, body) {
  const reads = body === undefined || ASKS.test(path);
  const opt = body === undefined ? { cache: 'no-store', credentials: 'same-origin' }
    : { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) };
  // `began`: der Anfang der Antwort ist da
  const once = async (signal, began) => { const r = await fetch(path, { ...opt, signal }); began?.(); return [r, await r.text()]; };
  let r, text;
  try {
    [r, text] = await (reads ? askTwice(once) : once());
  } catch (e) { lamp('bad', 'Box unreachable'); throw new Error('The box cannot be reached right now.'); }
  if ($('#lamp')?.classList.contains('bad')) lamp('ok', 'connected');
  let j;
  try { j = JSON.parse(text); } catch { j = { error: `HTTP ${r.status}` }; }
  if (!r.ok) {
    const e = new Error(j.error || `HTTP ${r.status}`); e.status = r.status;
    if (CHAINISH.test(path) && (r.status >= 500 || /still building|being fetched/i.test(e.message))) lamp('wait', 'Fetching chain');
    throw e;
  }
  if (CHAINISH.test(path)) lamp('ok', 'Chain in sync');
  return j;
}
function msg(el, text, cls = 'err') { const m = el.querySelector(':scope > .msg') || el.appendChild(document.createElement('p')); m.className = `msg ${cls}`; m.textContent = text; }
function busy(btn, on) { if (btn) btn.disabled = on; }

// ------------------------------------------------------------------ A2: Meldungen oben rechts (+ ins Laufband)
const events = [];   // die letzten Meldungen fuers Laufband
function toast(text, kind = 'ok') {
  events.unshift({ text, kind }); events.length = Math.min(events.length, 3);
  // entsperrt: ein Fehler bleibt im Feld oben in der Mitte stehen (dort wegklicken); hier nur kurz
  const kept = kind === 'err' && N.ready() && !!N.add({ kind: 'err', text });
  ticker();
  const t = document.createElement('div');
  t.className = `toast ${kind}`;
  t.setAttribute('role', kind === 'err' ? 'alert' : 'status');
  t.innerHTML = `<span>${esc(text)}</span><button type="button" class="x" aria-label="Close">×</button>`;
  $('#toasts').prepend(t);
  const go = () => { t.classList.add('out'); setTimeout(() => t.remove(), 300); };
  t.querySelector('.x').onclick = go;
  if (kind !== 'err' || kept) setTimeout(go, 5000);   // Fehler bleiben stehen (gesperrt hier, entsperrt im Feld oben)
}
// A4: Statuslaempchen in der Kopfleiste
let lampKnown = false;   // hat schon ein kettenabhaengiger Aufruf etwas gesagt?
function lamp(state, text) {
  if (text !== 'connected' && text !== 'checking …') lampKnown = true;
  const l = $('#lamp');
  if (!l) return;
  l.className = `lamp ${state}`;
  l.querySelector('span').textContent = text;
  l.title = state === 'ok' ? 'The chain is up to date; balances and messages are current.'
    : state === 'wait' ? 'The box is catching up on blocks – some things work in a moment.' : 'No connection to the box right now.';
}

// ------------------------------------------------------------------ A1: Bestaetigungs-Karte (statt confirm()) und Passwort im selben Stil
// Wer bei offener Rueckfrage die Kette oder den Bereich wechselt, hat sie abgebrochen: ohne das wartete ihr Ablauf ewig, und
// solange er lief, frischte die Seite nichts mehr auf (Nutzer 2026-12-26: "wenn er aktiv ist haengt es manchmal")
function whenGone(d, f) {
  const o = new MutationObserver(() => { if (!d.isConnected) f(); });
  o.observe(document.body, { childList: true, subtree: true });
  return () => o.disconnect();
}
function confirmCard(box, title, lines, ok = 'Send', warn = '') {
  box.querySelector('.ask')?.remove();
  return new Promise((resolve) => {
    const d = document.createElement('div');
    d.className = `ask confirm${warn ? ' danger' : ''}`;
    d.innerHTML = `${warn ? `<p class="warnline">${esc(warn)}</p>` : ''}<p class="askt">${esc(title)}</p>${lines.length ? `<div class="kv">${lines.map(([k, v]) => `<b>${esc(k)}</b><span>${esc(v)}</span>`).join('')}</div>` : ''}
      <div class="row"><button type="button" class="yes">${esc(ok)}</button><button type="button" class="alt no">Cancel</button></div>`;
    box.querySelector('h2') ? box.querySelector('h2').after(d) : box.prepend(d);
    const done = (v) => { shown(); d.remove(); document.removeEventListener('keydown', key); resolve(v); };
    const key = (e) => { if (e.key === 'Escape') done(false); };
    const shown = whenGone(d, () => done(false));
    document.addEventListener('keydown', key);
    d.querySelector('.yes').onclick = () => done(true);
    d.querySelector('.no').onclick = () => done(false);
    d.querySelector('.yes').focus();
    d.scrollIntoView({ block: 'nearest', behavior: 'smooth' });
  });
}
function askPassword(box, why) {
  box.querySelector('.ask')?.remove();
  return new Promise((resolve) => {
    const d = document.createElement('div');
    d.className = 'ask pwask';
    d.innerHTML = `<label>${esc(why)}</label><input type="password" autocomplete="current-password">
      <div class="row"><button type="button">OK</button><button type="button" class="alt">Cancel</button></div>`;
    box.querySelector('h2') ? box.querySelector('h2').after(d) : box.prepend(d);
    const i = d.querySelector('input');
    const done = (v) => { shown(); d.remove(); resolve(v); };
    const shown = whenGone(d, () => done(null));
    d.querySelector('button').onclick = () => done(i.value);
    d.querySelector('.alt').onclick = () => done(null);
    i.onkeydown = (e) => { if (e.key === 'Enter') done(i.value); if (e.key === 'Escape') done(null); };
    i.focus();
  });
}

// ------------------------------------------------------------------ Rahmen: Modus-Reiter, Panels, Laufband, Uhr
const AREAS = [['wallet', 'Wallet'], ['msgs', 'Messages'], ['apps', 'Apps'], ['arcade', 'Arcade']];
// in der Arcade-Ebene dazu die Leute: Profil, Suche, Folgen (arc.js)
const areas = () => (isArc() ? [...AREAS.slice(0, 2), ['people', 'People'], ...AREAS.slice(2)] : AREAS);
let me = null;          // letzte Antwort von /api/me
let busyNow = false;    // waehrend Senden/Entsperren nichts neu zeichnen
let unread = 0;         // neue Nachrichten seit dem letzten Blick auf "Nachrichten"
// Senden-Entwurf, nur in diesem Tab (User 2026-12-08): ein Name (name.tld) gilt auf jeder Coin und bleibt beim
// Coin-Wechsel stehen (sendName); eine Adresse und der Betrag gehoeren zu ihrer Coin (drafts). "Send coins to name.tld"
// aus den Nachrichten setzt den Namen.
const drafts = {};
let sendName = '';
const draft4 = (c) => (drafts[c] ??= { to: '', amount: '' });
const draftTo = (c) => draft4(c).to || sendName;
function setDraftTo(c, v) {
  if (splitName(v)) { sendName = v; draft4(c).to = ''; } else { draft4(c).to = v; sendName = ''; }
}
let focusAmount = false;
const area = () => { const a = location.hash.slice(1); return areas().some((x) => x[0] === a) ? a : 'wallet'; };

// Modus-Reiter, leere Panels, Handy-Reiter. names: Titel fuer links/Mitte/rechts; first: welches Panel das Handy zeigt (G)
function layout(active, names, first = 'M') {
  document.body.dataset.view = active;   // Anordnung je Ansicht (style.css, 2026-12-15)
  navMenu(active);
  ['L', 'M', 'R'].forEach((k) => { P[k].innerHTML = ''; P[k].scrollTop = 0; });
  $('#MS').innerHTML = '';
  $('#MS').classList.add('hidden');
  $('#ptabs').innerHTML = ['L', 'M', 'R'].map((k, i) => `<button type="button" data-p="${k}">${esc(names[i])}</button>`).join('');
  $('#ptabs').querySelectorAll('button').forEach((b) => { b.onclick = () => showPanel(b.dataset.p); });
  showPanel(first);
  head();
}
// Bereiche als Dropdown im Kopf (User 2026-12-08: Platz): der Knopf zeigt den aktuellen Bereich (und neue Nachrichten),
// das Menue haengt am body (der Kopf ist ein Glas-Panel mit clip-path, das schnitte es ab) und schliesst bei Klick
// daneben, Escape oder Auswahl
// Die Explorer (User 2026-12-24) sind eigene, oeffentliche Seiten: neuer Tab, denn Neuladen sperrt das Konto
const EXPLORERS = [['/omni-explorer/', 'Omni Explorer'], ['/ord-explorer/', 'Ordinals Explorer'], ['/moonbrix-explorer/', 'MoonBrix Explorer']];
function navMenu(active) {
  const items = me ? areas() : [['apps', 'Apps'], ['in', 'Sign in']];
  const cur = items.find(([k]) => k === active) || items[0];
  const badge = (k) => (k === 'msgs' && unread ? ` <span class="badge">${unread}</span>` : '');
  const anyNew = me && unread && active !== 'msgs';
  $('#modes').innerHTML = `<button type="button" class="navbtn" id="navbtn" aria-haspopup="menu" aria-expanded="false">${esc(cur[1])}${anyNew ? ` <span class="badge">${unread}</span>` : ''}<span class="caret" aria-hidden="true">▾</span></button>`;
  const btn = $('#navbtn');
  const close = () => { document.querySelector('.navmenu')?.remove(); btn.setAttribute('aria-expanded', 'false'); document.removeEventListener('pointerdown', outside, true); document.removeEventListener('keydown', esc_); };
  const outside = (e) => { if (!e.target.closest('.navmenu, #navbtn')) close(); };
  const esc_ = (e) => { if (e.key === 'Escape') { close(); btn.focus(); } };
  btn.onclick = () => {
    if (document.querySelector('.navmenu')) return close();
    const m = document.createElement('div');
    m.className = 'navmenu';
    m.setAttribute('role', 'menu');
    m.innerHTML = items.map(([k, t]) => `<button type="button" role="menuitem" data-a="${k}" class="${k === active ? 'on' : ''}">${esc(t)}${badge(k)}</button>`).join('')
      + EXPLORERS.map(([u, t], i) => `<a role="menuitem" href="${u}" target="_blank" rel="noopener"${i ? '' : ' class="first"'}>${esc(t)}<span aria-hidden="true">↗</span></a>`).join('')
      // am Handy steckt der Stil-Schalter im Menue (der im Kopf ist dort ausgeblendet); theme.js bleibt der Schalter
      + `<div class="navtheme" role="group" aria-label="Theme"><span>Style</span>${[...document.querySelectorAll('.top .switch button')]
        .map((b) => `<button type="button" data-t="${esc(b.dataset.t)}" aria-pressed="${b.getAttribute('aria-pressed')}">${esc(b.textContent)}</button>`).join('')}</div>`;
    document.body.append(m);
    const r = btn.getBoundingClientRect();
    m.style.top = `${Math.round(r.bottom + 4)}px`;
    m.style.minWidth = `${Math.round(r.width)}px`;
    m.style.left = `${Math.round(Math.max(8, Math.min(r.left, innerWidth - m.offsetWidth - 8)))}px`;
    btn.setAttribute('aria-expanded', 'true');
    m.querySelectorAll('.navtheme button').forEach((b) => {
      b.onclick = () => {
        document.querySelector(`.top .switch button[data-t="${b.dataset.t}"]`)?.click();
        m.querySelectorAll('.navtheme button').forEach((o) => o.setAttribute('aria-pressed', String(o === b)));
      };
    });
    m.querySelectorAll('button[data-a]').forEach((b) => {
      b.onclick = () => {
        close();
        if (b.dataset.a === 'in') return start();
        if (location.hash.slice(1) === b.dataset.a) return me ? home() : guest();
        location.hash = b.dataset.a;   // hashchange zeichnet
      };
    });
    m.querySelectorAll('a').forEach((l) => { l.onclick = () => close(); });
    m.querySelector('button.on, button[data-a]')?.focus();
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('keydown', esc_);
  };
}
function showPanel(k) {
  document.body.dataset.panel = k;
  $('#ptabs').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.p === k));
}
// Kopfleiste rechts: wer, Guthaben, Abmelden klein daneben (E)
function head() {
  $('#who').innerHTML = me
    ? `<b>${esc(myName())}</b>${isArc() ? (me.arc?.tag ? '' : '<small>no @name yet</small>') : me.held ? '' : '<small>no IP yet</small>'}<button type="button" class="link out" id="hdrout">Sign out</button>`
    : '<b>Guest</b><small>not signed in</small>';
  if ($('#hdrout')) $('#hdrout').onclick = logout;
  ticker();
}
// Laufband: nur was die Seite ohnehin weiss, die letzten Meldungen vorne
function ticker() {
  const it = events.map((e) => `<b class="${e.kind}">${esc(e.text)}</b>`);
  if (me) {
    it.push(`Account <b>${esc(myName())}</b>${isArc() ? (me.arc?.tag ? '' : ' (no @name yet)') : me.held ? '' : ' (no IP yet)'}`);
    if (isArc()) { if (me.arc?.address) it.push(`Balance <b>${pep(me.arc.confirmed)}</b> tARC${me.arc.unconfirmed ? ` · pending <b>${pep(me.arc.unconfirmed)}</b>` : ''}`); }
    else it.push(accOpen() ? `Balance <b>${pep(me.confirmed)}</b> ${HU}${me.unconfirmed ? ` · pending <b>${pep(me.unconfirmed)}</b>` : ''}` : acct ? 'Balance <b>loading …</b>' : 'Wallet <b>locked</b> – unlock it in the wallet');
    it.push(unread ? `Messages <b>${unread}</b> new` : 'Messages: nothing new');
  } else {
    it.push('Play as a guest, no account needed');
  }
  if (appsCache) it.push(`Apps <b>${appsCache.length}</b>`);
  it.push(`Network <b>${layerName()}</b> · runs on this arcade, every block checked here`);
  it.push('Keys stay in your browser');
  const row = it.map((x) => `<span>◆ ${x}</span>`).join('');
  $('#tk').innerHTML = row + row;   // doppelt: laeuft nahtlos
}
function clock() {
  const d = new Date();
  $('#clk').textContent = d.toLocaleTimeString('en-US', { hour12: false });
  $('#date').textContent = d.toLocaleDateString('en-US');
}
clock();
setInterval(clock, 1000);

window.addEventListener('hashchange', () => { if (me) home(); else if (area() === 'apps') guest(); });

// Werteleiste unten in der Mitte (A3), fuer jeden Bereich: [Titel, Wert, Einheit]
function stats(list) {
  const el = $('#MS');
  el.innerHTML = list.map(([k, v, u], i) => `<div><span class="k">${esc(k)}</span><span class="v" id="st${i}">${esc(v)}${u ? ` <small>${esc(u)}</small>` : ''}</span></div>`).join('');
  el.classList.remove('hidden');
}
function stat(i, v) { const e = $(`#st${i}`); if (e) e.textContent = v; }

// H: Pfeiltasten in Listen (Conversations, App-Karten): naechster / voriger Eintrag
document.addEventListener('keydown', (e) => {
  if (!['ArrowDown', 'ArrowUp', 'ArrowRight', 'ArrowLeft'].includes(e.key)) return;
  const cur = document.activeElement;
  const list = cur?.closest('[data-keys]');
  if (!list) return;
  const items = [...list.querySelectorAll('[data-k]')];
  const i = items.indexOf(cur);
  if (i < 0) return;
  const n = items[i + (e.key === 'ArrowDown' || e.key === 'ArrowRight' ? 1 : -1)];
  if (n) { e.preventDefault(); n.focus(); }
});

// ------------------------------------------------------------------ F: Abgemeldet – Mitte Anmelden, links "Was ist das?", rechts die Apps
// ------------------------------------------------------------------ Kontrollraum-Teile wie im Monitor (2026-12-16): Messringe,
// Balken, Protokoll-Zeilen, das Tor in der Mitte. Alles aus den Daten, die die Seite ohnehin hat (Apps, Heimat, Lampe).
const SVGNS = 'http://www.w3.org/2000/svg';
function gauge(label, sub, val, max, acc = false) {
  const p = max ? Math.max(0, Math.min(1, val / max)) : 0, c = 2 * Math.PI * 20;
  return `<div class="gauge${acc ? ' a' : ''}"><svg viewBox="-26 -26 52 52" aria-hidden="true"><circle class="g0" r="20"/><circle class="g1" r="20" stroke-dasharray="${(p * c).toFixed(1)} ${c.toFixed(1)}" transform="rotate(-90)"/></svg>
    <b>${esc(String(val))}</b><span class="k">${esc(label)}</span><span class="s">${esc(sub)}</span></div>`;
}
function makerCounts(apps) {
  const m = new Map();
  apps.forEach((a) => { const k = a.by ? a.by : 'this box'; m.set(k, (m.get(k) || 0) + 1); });
  return [...m].sort((x, y) => y[1] - x[1] || x[0].localeCompare(y[0]));
}
function makerBars(apps, clickable = false) {
  const list = makerCounts(apps), top = list[0] ? list[0][1] : 1;
  return list.map(([k, n]) => `<${clickable ? 'button type="button"' : 'div'} class="mbar" data-q="${esc(k.replace(/^@/, ''))}"><span class="mk">${esc(k)}</span><span class="mn">${n} app${n === 1 ? '' : 's'}</span>
    <i class="seg"><i style-w="${Math.round((n / top) * 100)}"></i></i></${clickable ? 'button' : 'div'}>`).join('');
}
// Breiten der Balken ohne Inline-Style (CSP): als Klasse in 5er-Schritten
function setBars(root) { root.querySelectorAll('[style-w]').forEach((i) => { i.className = `w${Math.max(5, Math.round(i.getAttribute('style-w') / 5) * 5)}`; i.removeAttribute('style-w'); }); }
function appLog(apps) {
  return apps.map((a) => `<div class="lg"><span class="t">${a.version ? `v${esc(a.version)}` : 'box'}</span><span class="n">${esc(a.name)}</span><span class="b">${a.by ? esc(a.by) : 'runs here'}</span>${a.wallet ? '<span class="w">wallet</span>' : ''}</div>`).join('');
}
// Das Tor: Ringe mit Skala, die Apps als Knoten im Band, Speichen zur Mitte, ein Radar-Strahl; die Mitte bleibt fuer das Formular frei
function gateSvg(apps) {
  const s = document.createElementNS(SVGNS, 'svg');
  s.setAttribute('viewBox', '-540 -540 1080 1080');
  s.setAttribute('class', 'gsvg');
  s.setAttribute('aria-hidden', 'true');
  let h = '<defs><radialGradient id="gglow"><stop offset="0" class="gs0"/><stop offset="1" class="gs1"/></radialGradient>'
    + '<linearGradient id="gsw" x1="0" y1="0" x2="1" y2="0"><stop offset="0" class="sw0"/><stop offset="1" class="sw1"/></linearGradient></defs>'
    + '<circle class="gbg" r="470"/><circle class="go spin" r="500"/><circle class="go2" r="468"/>';
  for (let i = 0; i < 120; i++) {
    const a = (i * 3 - 90) * Math.PI / 180, l = i % 10 === 0 ? 26 : i % 5 === 0 ? 16 : 9, r0 = 462, r1 = r0 - l;
    h += `<line class="${i % 10 === 0 ? 'tk2' : 'tk'}" x1="${(Math.cos(a) * r0).toFixed(1)}" y1="${(Math.sin(a) * r0).toFixed(1)}" x2="${(Math.cos(a) * r1).toFixed(1)}" y2="${(Math.sin(a) * r1).toFixed(1)}"/>`;
  }
  h += '<circle class="band" r="378"/><circle class="bl" r="342"/><circle class="bl" r="414"/>';
  const n = Math.max(apps.length, 1);
  apps.forEach((a, i) => {
    const ang = (-90 + (i * 360) / n) * Math.PI / 180, x = Math.cos(ang) * 378, y = Math.sin(ang) * 378;
    const xi = Math.cos(ang) * 300, yi = Math.sin(ang) * 300, xo = Math.cos(ang) * 340, yo = Math.sin(ang) * 340;
    const src = a.icon || a.cover;
    h += `<line class="spoke${a.wallet ? ' w' : ''}" x1="${xi.toFixed(1)}" y1="${yi.toFixed(1)}" x2="${xo.toFixed(1)}" y2="${yo.toFixed(1)}"/>`
      + `<clipPath id="gc${i}"><circle cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="27"/></clipPath>`
      + `<g class="node${a.wallet ? ' w' : ''}"><circle class="nb" cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="31"/>`
      + (src ? `<image href="${esc(src)}" x="${(x - 27).toFixed(1)}" y="${(y - 27).toFixed(1)}" width="54" height="54" preserveAspectRatio="xMidYMid slice" clip-path="url(#gc${i})"/>`
        : `<text class="ni" x="${x.toFixed(1)}" y="${(y + 7).toFixed(1)}">${esc(initials(a))}</text>`)
      + `<circle class="nr" cx="${x.toFixed(1)}" cy="${y.toFixed(1)}" r="31"/></g>`;
  });
  h += '<circle class="in" r="300"/><circle class="in2" r="288"/><circle class="core" r="286"/>'
    + '<g class="sweep"><path d="M0 0L0-286A286 286 0 0 1 183.8-219.1Z"/></g>'
    + ['000', '090', '180', '270'].map((t, i) => { const a = (i * 90 - 90) * Math.PI / 180; return `<text class="deg" x="${(Math.cos(a) * 316).toFixed(1)}" y="${(Math.sin(a) * 316 + 6).toFixed(1)}">${t}</text>`; }).join('');
  s.innerHTML = h;
  return s;
}

// ------------------------------------------------------------------ F: Abgemeldet – wie Monitor (2026-12-16): links Daten in
// Abschnitten (Messringe, Macher, Konto, Protokoll waechst bis unten), Mitte das Tor mit dem Formular und eingepassten
// Eck-Kacheln, rechts alle Apps als Leisten. Handy: Info / Sign in / Apps wie bisher.
function start() {
  stopTimers();
  me = null;
  if (location.hash) { try { window.history.replaceState(null, '', location.pathname); } catch { /* egal */ } }
  layout('in', ['Info', 'Sign in', 'Apps']);
  P.L.innerHTML = `<div class="box"><h2>This arcade <span class="hx" id="layh">${esc(layerName())} · ${esc(layerUnit())}</span></h2><div class="gauges" id="gg"><p class="muted small">Loading …</p></div></div>
    <div class="box"><h2>Your account <span class="hx">12 words</span></h2><div class="facts">
      <span>Sign in</span><b>your 12 words</b>
      <span>Keys</span><b>only in your browser</b>
      <span>Box keeps</span><b>nothing about you</b>
      <span>Other arcades</span><b>same 12 words work</b></div></div>
    <div class="box wideonly"><h2>New here?</h2><div class="row two"><button type="button" class="alt" id="tosignup2">New 12 words</button><button type="button" class="alt" id="toguest2">Play as guest</button></div></div>
    <div class="box"><h2>Makers <span class="hx" id="mkN"></span></h2><div class="mbars" id="mk"></div></div>
    <div class="box fill"><h2>App log <span class="hx">version · app · maker</span></h2><div class="applog" id="alog"></div></div>`;
  P.M.innerHTML = `<div class="gate wideonly" id="gate" aria-hidden="true"></div>
    <div class="ctile tl wideonly"><span class="k">Network <b>testnet</b></span><span class="v" id="layn">${esc(layerName())}</span><i class="bar"><i class="w100"></i></i></div>
    <div class="ctile tr wideonly"><span class="k"><b id="ctState">checking</b> System</span><span class="v" id="ctSys">…</span><i class="bar"><i class="w100"></i></i></div>
    <div class="ctile bl wideonly"><span class="k">Apps <b id="ctBox">–</b></span><span class="v" id="ctApps">–</span><i class="bar"><i id="ctAppsBar" class="w5"></i></i></div>
    <div class="ctile br wideonly"><span class="k"><b id="ctWal">–</b> With wallet</span><span class="v" id="ctWalN">–</span><i class="bar"><i id="ctWalBar" class="w5"></i></i></div>
    <div id="pane"></div>`;
  P.R.innerHTML = '<div class="box"><h2>What is here <span class="hx" id="prevN"></span></h2><div id="preview"><p class="muted">Loading …</p></div></div>';
  $('#tosignup2').onclick = () => words(C.newWords());
  $('#toguest2').onclick = () => { location.hash = 'apps'; };
  gateState();
  signinPane();
  appsPreview();
}
// rechte obere Kachel folgt dem Statuslaempchen unten rechts
function gateState() {
  const l = $('#lamp'), v = $('#ctSys'), st = $('#ctState');
  if (!l || !v) return;
  const put = () => { v.textContent = l.querySelector('span').textContent; st.textContent = l.classList.contains('bad') ? 'offline' : l.classList.contains('wait') ? 'busy' : 'ok'; v.parentElement.dataset.s = l.className.replace('lamp', '').trim(); };
  put();
  new MutationObserver(put).observe(l, { attributes: true, childList: true, subtree: true, characterData: true });
}

async function appsPreview() {
  const el = $('#preview');
  let apps;
  try { apps = await loadApps(); } catch (e) { el.innerHTML = `<p class="msg err">${esc(e.message)}</p>`; return; }
  if (!el.isConnected) return;
  ticker();
  const wal = apps.filter((a) => a.wallet).length, box = apps.filter((a) => !a.card).length, ins = apps.length - box, mk = makerCounts(apps).length;
  $('#gg').innerHTML = gauge('Apps', 'switched on', apps.length, apps.length) + gauge('Inscribed', 'on the chain', ins, apps.length)
    + gauge('Wallet', 'may ask', wal, apps.length, true) + gauge('Makers', 'who built them', mk, apps.length);
  $('#mk').innerHTML = makerBars(apps); setBars($('#mk'));
  $('#mkN').textContent = `${mk}`;
  $('#alog').innerHTML = appLog(apps);
  $('#prevN').textContent = `${apps.length}`;
  if ($('#gate')) {
    $('#gate').replaceChildren(gateSvg(apps));
    $('#ctApps').textContent = String(apps.length); $('#ctBox').textContent = `${box} on the box`;
    $('#ctWalN').textContent = `${wal} of ${apps.length}`; $('#ctWal').textContent = wal ? 'consent' : '–';
    $('#ctAppsBar').className = 'w100'; $('#ctWalBar').className = `w${Math.max(5, Math.round((wal / Math.max(apps.length, 1)) * 20) * 5)}`;
  }
  if (!apps.length) { el.innerHTML = '<p class="muted">No app is switched on right now.</p>'; return; }
  el.innerHTML = `<div class="list prev">${apps.map((a) => `<a class="li prevapp" href="${openUrl(a)}" target="_blank" rel="noopener" data-r="${esc(appKey(a))}"><span class="pth">${a.cover || a.icon ? `<img src="${esc(a.cover || a.icon)}" alt="" loading="lazy">` : esc(initials(a))}</span><span class="pt"><span class="pn"><b>${esc(a.name)}</b><span class="meta">${a.by ? esc(a.by) : 'box'}${a.version ? ` · v${esc(a.version)}` : ''}${a.wallet ? ' · <em>wallet</em>' : ''}</span></span><span class="muted small clamp1">${esc(String(a.about || (a.card ? '' : 'runs on the box')).slice(0, 160))}</span></span></a>`).join('')}</div>
    <div class="row prevfoot"><button type="button" class="alt sm" id="asguest">See all apps</button><span class="muted small">no account needed</span></div>`;
  el.querySelectorAll('.prevapp').forEach((x) => { x.onclick = () => recent(x.dataset.r); });
  $('#asguest').onclick = () => { location.hash = 'apps'; };
}

function signinPane() {
  $('#pane').innerHTML = `<div class="box hero-box"><h2>Sign in</h2>${layerChoice()}
    <p class="muted small">Your 12 words are your account – wallet, names and messages, at every arcade. They stay in this browser.</p>
    <label for="wd">Your 12 words</label><textarea id="wd" rows="3" autocomplete="off" autocapitalize="none" spellcheck="false"></textarea>
    <div class="row"><button type="button" id="go" class="wide">Next</button></div>
    <div class="row split"><button type="button" class="link" id="neww">No words yet? Get 12 new ones</button></div></div>
    <div class="box narrowonly"><h2>New here?</h2><p class="muted">Get 12 new words, write them down, set a password for this tab.</p>
    <div class="row"><button type="button" class="alt" id="tosignup">New 12 words</button><button type="button" class="alt" id="toguest">Play as guest</button></div></div>`;
  layerWire();
  $('#neww').onclick = $('#tosignup').onclick = () => words(C.newWords());
  $('#toguest').onclick = () => { location.hash = 'apps'; };
  const go = () => {
    const box = $('#go').closest('.box'), w = C.normaliseWords($('#wd').value);
    if (!C.validWords(w)) return msg(box, 'Your 12 words are not right (spelling or order).');
    $('#wd').value = '';
    passwordPane(w);
  };
  $('#go').onclick = go;
  $('#wd').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); go(); } };
  if (!matchMedia('(max-width:700px), (orientation:portrait)').matches) $('#wd').focus();
}

// Passwort fuer diesen Tab: versiegelt die Woerter im Browser (sessionStorage, auf Wunsch IndexedDB), dann anmelden
function passwordPane(w) {
  showPanel('M');
  $('#pane').innerHTML = `<div class="box"><h2>Password for this tab</h2>
    <p class="muted">It locks your 12 words in this browser: after a reload the page is locked and this password opens it. When you close the tab, you sign in with your 12 words again.</p>
    <label for="pw">Password (at least ${C.MIN_PASSWORD} characters – a few words in a row work well)</label><input id="pw" type="password" autocomplete="new-password">
    <label for="pw2">Repeat password</label><input id="pw2" type="password" autocomplete="new-password">
    <label class="ocheck"><input type="checkbox" id="keep"> Remember on this device</label>
    <p class="muted small">Off by default. With it, your words stay here encrypted even after you close the tab – anyone who gets to this device can try passwords against them, so use a strong one. Signing out deletes them.</p>
    <div class="row"><button type="button" id="go">Sign in</button><button type="button" class="alt" id="back">Back</button></div></div>`;
  $('#back').onclick = () => start();
  const go = async () => {
    const box = $('#go').closest('.box'), pw = $('#pw').value;
    if ([...pw].length < C.MIN_PASSWORD) return msg(box, `The password needs at least ${C.MIN_PASSWORD} characters.`);
    if (pw !== $('#pw2').value) return msg(box, 'The passwords do not match.');
    busy($('#go'), true);
    try {
      msg(box, 'Locking your words in this browser (a few seconds) …', 'wait');
      const a = W.homeAccount(w, HOME.pkh);
      const blob = await C.arcadeSeal(a.words, pw);
      if (await C.arcadeOpen(blob, pw) !== a.words) throw new Error('Encryption failed.');
      msg(box, 'Signing in …', 'wait');
      await signIn(a);
      sealed.setTab(blob);
      if ($('#keep').checked) await sealed.keep(blob); else await idb('readwrite', (st) => st.delete(SEAL));
      forgetWallet();
      acct = a;
      toast('Signed in');
      home();
    } catch (e) { msg(box, e.message); busy($('#go'), false); }
  };
  $('#go').onclick = go; $('#pw2').onkeydown = (e) => { if (e.key === 'Enter') go(); };
  $('#pw').focus();
}

// Gesperrt (nach dem Neuladen, oder "gemerkt" auf diesem Geraet): das Passwort oeffnet die Woerter wieder
function lockPane(blob) {
  stopTimers();
  layout('in', ['Info', 'Locked', 'Apps']);
  P.L.innerHTML = `<div class="box"><h2>Locked</h2><p class="muted">Your 12 words are in this browser, locked with the password of this tab. Nobody else – not even the box – can open them.</p></div>`;
  P.M.innerHTML = `<div class="box hero-box"><h2>Unlock</h2>${layerChoice()}
    <label for="pw">Password</label><input id="pw" type="password" autocomplete="current-password">
    <div class="row"><button type="button" id="go" class="wide">Unlock</button></div>
    <div class="row split"><button type="button" class="link" id="other">Sign in with 12 words instead</button></div></div>`;
  P.R.innerHTML = '<div class="box"><h2>Forgot the password?</h2><p class="muted">Sign in with your 12 words again and set a new one.</p></div>';
  layerWire();
  $('#other').onclick = async () => { await sealed.forget(); await api('/api/logout', {}).catch(() => {}); start(); };
  const go = async () => {
    const box = $('#go').closest('.box');
    busy($('#go'), true);
    try {
      msg(box, 'Unlocking …', 'wait');
      // waehrend der Browser das Passwort rechnet, kommt schon, was danach gebraucht wird (Ladezeiten, Nutzer 2026-12-26)
      const asked = api('/api/me').catch(() => null);   // null: keine Sitzung (mehr)
      loadParams().catch(() => {});
      if (isArc()) arcFile().catch(() => {});
      let words;
      try { words = await C.arcadeOpen(blob, $('#pw').value); } catch { throw new Error('The password is wrong.'); }
      const a = W.homeAccount(words, HOME.pkh);
      let m = await asked;
      if (!m || m.pubkey !== a.login.pubkey || m.address !== a.address || !(m.apps && m.apps.test)) { await signIn(a); m = null; }   // alte Sitzung (Konto 44'/1' vor S4) -> neu anmelden
      sealed.setTab(blob);
      forgetWallet();
      acct = a;
      home(m);
    } catch (e) { msg(box, e.message); busy($('#go'), false); }
  };
  $('#go').onclick = go; $('#pw').onkeydown = (e) => { if (e.key === 'Enter') go(); };
  $('#pw').focus();
}

// Beim Laden und ohne entsperrte Woerter: versiegelter Block da -> gesperrt; sonst eine alte Sitzung beenden, Anmelden
async function boot() {
  const blob = sealed.tab() || await sealed.kept();
  if (blob) return lockPane(blob);
  me = null;
  await api('/api/logout', {}).catch(() => {});
  lamp('ok', 'ready');
  return area() === 'apps' && location.hash ? guest() : start();
}

// Neue 12 Woerter: einmal zeigen, drei davon pruefen, dann das Passwort fuer diesen Tab
function words(w) {
  const list = w.split(' '), ask = [1, 5, 9];
  layout('in', ['Info', 'Your words', 'Check']);
  P.L.innerHTML = `<div class="box"><h2>New account</h2><p class="muted">These 12 words are your account at every arcade. Once you are in, you can claim ${isArc() ? 'an @name' : 'an IP as your name'}.</p></div>`;
  P.M.innerHTML = `<div class="box warnbox"><h2>Write down these 12 words</h2>
    <p>On paper. They are shown only now. With them you get into your account at any arcade. Whoever has them has your account – and without them it is gone.</p>
    <div class="words">${list.map((x) => `<span>${esc(x)}</span>`).join('')}</div>
    <div class="row onlysmall"><button type="button" class="alt" id="tocheck">Continue to check</button></div></div>`;
  P.R.innerHTML = `<div class="box"><h2>Check</h2>${ask.map((i) => `<label>Word ${i + 1}</label><input data-i="${i}" autocomplete="off" autocapitalize="none" spellcheck="false">`).join('')}
    <div class="row"><button type="button" id="ok">Next</button><button type="button" class="alt" id="back">Back</button></div></div>`;
  $('#tocheck').onclick = () => showPanel('R');
  $('#back').onclick = () => start();
  $('#ok').onclick = () => {
    const box = $('#ok').closest('.box');
    for (const inp of P.R.querySelectorAll('input[data-i]')) if (inp.value.trim().toLowerCase() !== list[+inp.dataset.i]) return msg(box, `Word ${+inp.dataset.i + 1} is not right.`);
    layout('in', ['Info', 'Password', 'Apps']);
    P.M.innerHTML = '<div id="pane"></div>';
    passwordPane(w);
  };
}

// ------------------------------------------------------------------ Angemeldet: vier Bereiche
/** `got`: die Antwort von /api/me, wenn sie gerade erst kam (Entsperren) */
async function home(got = null) {
  stopTimers();
  if (!acct) return boot();
  if (!N.ready()) await N.open(acct.words, localId()).catch(() => {});
  const params = loadParams().catch(() => {});
  try { me = keepName(await loadArc(got || await api('/api/me'))); await params; } catch (e) {
    // Sitzung weg (z. B. Neustart der Box, sie haelt Sitzungen nur im RAM): mit den entsperrten Woertern neu anmelden
    if (e.status === 401) { try { await signIn(acct); return home(); } catch { me = null; acct = null; return boot(); } }
    layout('wallet', ['Info', 'Error', '–']);
    P.M.innerHTML = `<div class="box"><h2>No connection</h2><p class="msg err">${esc(e.message)}</p><div class="row"><button type="button" id="again">Try again</button></div></div>`;
    $('#again').onclick = () => home();
    return;
  }
  if (!lampKnown) lamp('ok', 'connected');
  ringSync();
  const a = area();
  if (!wallets && a !== 'wallet') loadWallets();   // Kopfzeile: Guthaben erst, wenn die Adressen abgeleitet sind
  if (a === 'msgs') unread = 0;
  ({ wallet: walletArea, msgs: isArc() ? A.area : msgsArea, people: () => A.people(), apps: appsArea, arcade: arcadeArea })[a]();
  const sig = (m) => JSON.stringify([m.held, m.pending, m.confirmed, m.unconfirmed, m.msgkey, m.tag, m.arc && [m.arc.tag, m.arc.claiming, m.arc.confirmed, m.arc.unconfirmed, m.arc.msgkey, m.arc.address]]);
  let was = sig(me);
  pulse = async () => {
    if (resting()) return;
    try {
      const now = keepName(await loadArc(await api('/api/me')));
      const changed = sig(now) !== was;
      me = now;
      was = sig(now);
      head();
      if (isArc()) A.tick(); else pollMsgs(now);
      // neuer Block / neues Guthaben: nur die Zahlen und Listen, nicht die ganze Seite (User 2026-12-01: "laedt die halbe Seite neu")
      if (changed && area() === 'wallet') walletRefresh();
    } catch (e) { if (e.status === 401) home(); }
  };
  timer = setInterval(() => pulse(), 30000);
  freshTimer = setInterval(freshen, 15000);
  // der offene Messenger fragt oefter, aber nur nach dem, was im Mempool wartet
  quickTimer = setInterval(() => {
    if (resting() || area() !== 'msgs') return;
    (isArc() ? A.quick() : quickMsgs()).catch(() => {});
  }, 5000);
}
// Auffrischen (Nutzer 2026-12-26, Ladezeiten): Guthaben, Coins und Gebuehren kommen in einem festen Takt von 15 s, der auch
// weiterlaeuft, wenn einmal nichts gefragt wurde, und sofort, wenn jemand in den Tab zurueckkommt oder wieder online ist.
// Nichts gefragt wird, solange der Tab nicht zu sehen ist, eine Rueckfrage offen steht oder gerade gesendet wird
let freshTimer = null, pulse = null, backAt = 0;
function stopTimers() { clearInterval(timer); clearInterval(quickTimer); clearInterval(freshTimer); }
const resting = () => document.hidden || busyNow || !!document.querySelector('.ask');
function freshen() {
  if (!me || !acct || resting()) return;
  if (area() !== 'wallet' || !$('#chainsel')) { if (!wallets && !walletsRun) loadWallets(); return; }
  if (!walletsRun) loadWallets();
  if (!coinsRun) loadCoins();
  loadFee();
}
function comeBack() {
  if (document.hidden || !me || !acct || !pulse || Date.now() - backAt < 1000) return;
  backAt = Date.now();
  pulse(); freshen();
}
document.addEventListener('visibilitychange', comeBack);
window.addEventListener('online', comeBack);
window.addEventListener('pageshow', comeBack);

// Gast: nur die Apps (Spielen geht ohne Konto)
function guest() {
  stopTimers();
  appsArea();
}

// ------------------------------------------------------------------ B: Wallet – Konto + Erste Schritte · Verlauf | Sammlung · Senden + Empfangen
// Gewaehlte Kette und Adresse (User 2026-12-01): Dropdown fuer die Kette, darunter der Adresstyp (Legacy / Nested SegWit /
// Native SegWit, wo die Kette SegWit hat). Konto, Mitte, Senden und Empfangen gelten fuer genau diese Adresse.
// frueher hiess das Konto "test" (tPEP) bzw. "arctest" (ARCADE): einmal auf Kotia umstellen
// (in der Arcade-Ebene beginnt es mit tARC und merkt sich seine Wahl fuer sich)
const chainKey = () => (isArc() ? 'arcade-chain-arc' : 'arcade-chain');
const startChain = () => (isArc() ? store.get(chainKey(), ARC) : ((c) => (c === 'test' || c === 'arctest' ? ACC : c))(store.get(chainKey(), ACC)));
let curChain = startChain();
let wallets = null;       // letzte Antwort von /api/wallets
let chainParams = null;   // /api/chainparams
// Testnet oder echtes Geld: sagt die Box je Kette ("testnet", aus TESTNETS in admin/src/wallets.rs); unbekannt = echtes Geld
const cw = () => (wallets?.wallets || []).find((w) => w.chain === curChain) || null;
const cp = () => (chainParams?.chains || []).find((c) => c.chain === curChain) || null;
const typeKey = (c) => `arcade-type:${c}`;
// MWEB (Nutzer 2026-12-21): auf tLTC ein vierter Adresstyp neben Legacy / Nested SegWit / Native SegWit (mweb.js); die
// MWEB-Adresse geht nie an die Box, die Seite scannt den ganzen MWEB-Index selbst mit dem Scan-Key
function typesHere() {
  const c = cp();
  const types = c ? W.typesOf(c) : ['legacy'];
  return MW.CHAINS.includes(curChain) ? [...types, 'mweb'] : types;
}
const typeName = (t) => (t === 'mweb' ? 'MWEB' : W.TYPE_NAMES[t]);
const isMw = () => !isAccount() && curType() === 'mweb';
function curType() {
  const types = typesHere();
  const t = store.get(typeKey(curChain), types.includes('native') ? 'native' : 'legacy');
  return types.includes(t) ? t : types[0];
}
const curAddr = () => (cw()?.addresses || []).find((a) => a.type === curType()) || null;
const curUnit = () => cw()?.unit || cp()?.unit || (curChain === ACC ? HU : '');
/** Zurueckgehaltene Coins (Admin ordguard.rs, Nutzer 2026-12-22): mit Inscription oder Runes, oder darauf noch nicht geprueft */
const heldLine = (a, unit) => `${a.held_coins ? `<p class="muted">+${pep(a.held)} ${esc(unit)} held back: ${a.held_coins} coin${a.held_coins === 1 ? '' : 's'} with ${esc(a.held_what || 'an inscription')} – never spent as money${(a.held_what || '').includes('runes') ? ', only moved in the Ordinals tab' : ''}</p>` : ''}${a.held_unchecked ? `<p class="muted">${a.held_unchecked} coin${a.held_unchecked === 1 ? '' : 's'} not checked for inscriptions yet – cannot be sent right now</p>` : ''}`;
const isAccount = () => false;   // seit S4: das Kotia-Konto ist eine Kette wie jede andere (chainpay/chainsend)
let accMode = null;       // mit welcher Ansicht walletArea zuletzt gebaut hat (Konto oder Muenzen)

// Reiter der Muenzliste auf den Testnetzen mit Ord/Omni (Nutzer 2026-12-11): "Coins | Omnilayer | Ordinals".
// Omnilayer = omni.js (tLTC, tBTC und seit 2026-12-24 Litecoin main), Ordinals = ord.js. Die Box rechts folgt dem Reiter: Send / Omni actions / Ord actions.
const hasTokens = () => ['ltc', 'ltctest', 'btctest'].includes(curChain);
// Ordinals: auf denselben Ketten (Litecoin main seit 2026-12-20)
const hasOrd = () => hasTokens();
// MoonBrix-Reiter: Kotia (2026-12-19), Litecoin Testnet4 + Litecoin (Nutzer 2026-12-20: fuer alle, folgt der Wallet-Kette),
// in beiden Ebenen (Nutzer 2026-12-24: fehlte in der Arcade-Ebene)
// Bitcoin und tBTC seit der Aktivierung dort auch fuer alle (Nutzer 2026-12-26)
const hasMb = () => [ACC, 'ltctest', 'ltc', 'btctest', 'btc'].includes(curChain);
// mit MWEB gewaehlt keine Protokoll-Reiter (Omni/Ord/MoonBrix leben auf den normalen Adressen)
const hasTabs = () => (hasTokens() || hasOrd() || hasMb()) && curType() !== 'mweb';
const tabKey = () => (curChain === ACC ? 'arcade-kot-tab' : 'arcade-ltctest-tab');
let coinTab = store.get('arcade-ltctest-tab', 'coins');
if (!['coins', 'tokens', 'ord', 'mb'].includes(coinTab)) coinTab = 'coins';
let omniReady = false;
let ordReady = false;
let mtReady = false;
MW.setup({ api, esc, acct: () => acct, changed: () => {
  if (area() !== 'wallet' || isAccount() || !MW.CHAINS.includes(curChain) || !$('#kbody')) return;
  drawKonto();
  if (isMw()) drawCoinsMw();
  // Senden-Formular neu, sobald Senden moeglich/unmoeglich wird (Scan fertig, Guthaben da/weg); sonst bleibt es stehen
  const sf = $('#sendform'), sm = isMw() && MW.summary(curChain);
  if (sf && sm && sf.dataset.mwcan !== String(!!(sm.ready && sm.balance > 0n))) sendFormChain();
} });
function coinTabs() {
  if (curChain === ACC) return mbTabs();
  mtSetup();
  if (!['coins', 'tokens', 'ord', 'mb'].includes(coinTab) || (!hasTokens() && coinTab === 'tokens') || (!hasOrd() && coinTab === 'ord') || (!hasMb() && coinTab === 'mb')) coinTab = 'coins';
  if (!omniReady) {
    omniReady = true;
    O.setup({ api, localId: () => localId(), esc, msg, toast, confirmCard, unlock, txLink, cw, cp, curType, setType, panel: showPanel, acct: () => acct, chain: () => curChain, setBusy: (on) => { busyNow = on; } });
  }
  if (!ordReady) {
    ordReady = true;
    D.setup({ api, esc, msg, toast, note: N, confirmCard, unlock, txLink, cw, cp, curType, setType, panel: showPanel, acct: () => acct, chain: () => curChain, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; } });
  }
  const show = () => {
    const tok = coinTab === 'tokens';
    const ord = coinTab === 'ord';
    const mbt = coinTab === 'mb';
    const tg = (sel, on) => { const x = $(sel); if (x) x.classList.toggle('hidden', !on); };
    $('#ct').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.t === coinTab));
    $('#coinspane').classList.toggle('hidden', tok || ord || mbt);
    tg('#tokens', tok); tg('#ordpane', ord); tg('#mbpane', mbt);
    $('#sendh').textContent = tok ? 'Omni actions' : ord ? 'Ord actions' : mbt ? 'MoonBrix actions' : 'Send';
    $('#sendform').classList.toggle('hidden', tok || ord || mbt);
    tg('#tokact', tok); tg('#ordact', ord); tg('#mbtact', mbt);
    $('#sendbox').querySelector(':scope > .msg')?.remove();
    const pt = (k, t) => { const b = $('#ptabs').querySelector(`[data-p="${k}"]`); if (b) b.textContent = t; };
    pt('M', tok ? 'Omnilayer' : ord ? 'Ordinals' : mbt ? 'MoonBrix' : 'Coins'); pt('R', tok || ord || mbt ? 'Actions' : 'Send');
    if (tok) { O.tokensPane($('#tokens')); O.actionsPane($('#tokact')); }
    if (ord) { D.ordPane($('#ordpane')); D.actionsPane($('#ordact')); }
    if (mbt) MT.draw($('#mbpane'), $('#mbtact'));
  };
  $('#ct').querySelectorAll('button').forEach((b) => { b.onclick = () => { coinTab = b.dataset.t; store.set('arcade-ltctest-tab', coinTab); show(); }; });
  show();
}
/** Kotia: Coins | MoonBrix (mbtools.js) */
let kotTab = store.get('arcade-kot-tab', 'coins');
function mtSetup() {
  if (mtReady) return;
  mtReady = true;
  MT.setup({ mb, mbSend, named: namedNow, esc, msg, toast, pep, HU, me: () => me, kotAddress, p2pkhScript, feeFields, readFees, priceLines, dustFor, checkDust, ACC,
    api, confirmCard, unlock, loadParams, localId: () => localId(), acct: () => acct, chainParams: () => chainParams, chain: () => curChain,
    uploadDraw: async (el, pick) => { U.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, acct: () => acct, chainParams: () => chainParams }); try { await loadParams(); } catch (e) { return toast(e.message, 'err'); } U.draw(el, pick); } });
}
function mbTabs() {
  mtSetup();
  if (!['coins', 'mb'].includes(kotTab)) kotTab = 'coins';
  const show = () => {
    const on = kotTab === 'mb';
    $('#ct').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.t === kotTab));
    $('#coinspane').classList.toggle('hidden', on);
    $('#mbpane').classList.toggle('hidden', !on);
    $('#sendh').textContent = on ? 'MoonBrix actions' : 'Send';
    $('#sendform').classList.toggle('hidden', on);
    $('#mbtact').classList.toggle('hidden', !on);
    $('#sendbox').querySelector(':scope > .msg')?.remove();
    const pt = (k, t) => { const b = $('#ptabs')?.querySelector(`[data-p="${k}"]`); if (b) b.textContent = t; };
    pt('M', on ? 'MoonBrix' : 'Coins'); pt('R', on ? 'Actions' : 'Send');
    if (on) MT.draw($('#mbpane'), $('#mbtact'));
  };
  $('#ct').querySelectorAll('button').forEach((b) => { b.onclick = () => { kotTab = b.dataset.t; store.set('arcade-kot-tab', kotTab); show(); }; });
  show();
}
/** Links in der Names-Box: zum MoonBrix-Reiter */
function openMbTab() { kotTab = 'mb'; store.set('arcade-kot-tab', 'mb'); if ($('#ct')) mbTabs(); showPanel('M'); }
/** Nach neuem Block / neuen Muenzen: den offenen Reiter auffrischen */
function coinTabsRefresh() {
  if (!hasTokens() && !hasOrd()) return;
  if (coinTab === 'tokens' && $('#tokens')) O.tokensRefresh($('#tokens'));
  if (coinTab === 'ord' && $('#ordpane')) D.ordRefresh($('#ordpane'));
}

// Atomic Swaps (Testnet, swap.js): in der Account-Box nur der Knopf "Atomic swap" und – solange Muenzen gesperrt
// sind – die Swap-Adressen mit Stand und naechstem Schritt; die Maske (Erklaerung, Angebote, neues Angebot) liegt darueber.
let swapReady = false;
function swapSection() {
  if (!swapReady) {
    swapReady = true;
    S.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, acct: () => acct, wallets: () => wallets, chainParams: () => chainParams,
      setBusy: (on) => { busyNow = on; }, busy: () => busyNow });
  }
  if (!busyNow && !document.getElementById('swapmask')) S.accountSection($('#swapsec'));
}
// Ist das Konto (Kotia) entsperrt: der Browser hat seine Adresse aus den Woertern abgeleitet und sie passt zum Konto?
function accOpen() {
  const w = (wallets?.wallets || []).find((x) => x.chain === ACC);
  return !!(me && w && !w.needs_unlock && (w.addresses || []).some((a) => a.type === 'legacy' && a.address === me.address));
}

function walletArea() {
  if (curChain !== ACC && wallets && !cw()) curChain = isArc() && wallets.wallets?.some((w) => w.chain === ARC) ? ARC : ACC;
  const acc = isAccount();
  accMode = acc;
  layout('wallet', ['Wallet', 'Coins', 'Send'], 'L');
  P.L.innerHTML = `<div id="mbact"></div><div id="mbltc"></div><div id="mbrenew"></div><div class="box" id="acctbox"><h2>Wallet</h2>
      <label id="chainlbl">Chain</label><div id="chainsel" class="csel"></div>
      <div class="chips" id="types"></div>
      <div id="kbody"></div><p class="muted small" id="offered"></p><div id="swapsec"></div></div>
    <div id="oldbox"></div><div id="faucet"></div><div id="names"></div><div id="steps"></div>`;
  P.M.innerHTML = `<div class="box">${hasTabs() ? `<div class="tabs" id="ct"><button type="button" data-t="coins">Coins</button>${hasTokens() ? '<button type="button" data-t="tokens">Omnilayer</button>' : ''}${hasOrd() ? '<button type="button" data-t="ord">Ordinals</button>' : ''}${hasMb() ? '<button type="button" data-t="mb">MoonBrix</button>' : ''}</div>` : ''}
      <div id="coinspane"><h2 id="coinsh">Coins on this address</h2><div id="coinmerge"></div><div id="coins"><p class="muted">Loading …</p></div>
      <p class="muted small" id="coinsnote">The unspent coins of the selected address. History and collection exist only for the account address so far.</p></div>
      ${hasTokens() ? '<div id="tokens" class="hidden"></div>' : ''}${hasOrd() ? '<div id="ordpane" class="hidden"></div>' : ''}${hasMb() ? '<div id="mbpane" class="hidden"></div>' : ''}</div>`;
  P.R.innerHTML = `<div class="box" id="sendbox"><h2 id="sendh">Send</h2><div id="sendform"></div>${hasTokens() ? '<div id="tokact" class="hidden"></div>' : ''}${hasOrd() ? '<div id="ordact" class="hidden"></div>' : ''}${hasMb() ? '<div id="mbtact" class="hidden"></div>' : ''}</div>
    <div class="box"><h2>Receive</h2><div id="recv"></div></div>`;
  drawChainSelect();
  drawTypes();
  drawKonto();
  drawRecv();
  loadWallets();
  loadCoins();
  sendFormChain();
  if (hasTabs()) coinTabs();
  oldBox();

  firstSteps();
  swapSection();
  if (focusAmount && $('#sendform') && ($('#pam') || $('#cam'))) {
    focusAmount = false;
    showPanel('R'); ($('#pam') || $('#cam')).focus();
  }
  namesBox();
  faucetBox();
  actCard();
  ltcActCard();
  renewCard();
}

// Coins von den alten Arcade-Adressen (oldaddr.js, Nutzer 2026-12-25): der Kasten erscheint nur, wenn dort etwas liegt
function oldBox() {
  MG.setup({ api, esc, pep, msg, toast, confirmCard, unlock, acct: () => acct, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; },
    changed: () => { setTimeout(() => { if (area() === 'wallet' && !busyNow) { loadWallets(); loadCoins(); } }, 3000); } });
  OA.setup({ api, esc, pep, msg, toast, confirmCard, unlock, txLink, acct: () => acct, chain: () => curChain, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; },
    changed: () => { setTimeout(() => { if (area() === 'wallet' && !busyNow) loadWallets(); }, 5000); } });
  OA.draw();
  if (wallets) OA.look();   // beim ersten Mal erst nach den Guthaben (loadWallets): das Ableiten haelt die Seite kurz auf
}

// Wallet nach einem neuen Block auffrischen, ohne die Bereiche neu aufzubauen: Konto, Verlauf/Sammlung bzw. Muenzen und die
// ersten Schritte werden an Ort und Stelle ersetzt; Senden (samt Eingaben), Empfangen, Tabs, Filter und Scroll bleiben.
function walletRefresh() {
  if (!$('#chainsel')) return home();
  if (!walletsRun) loadWallets();
  if ($('#coins') && !coinsRun) loadCoins();
  if (!$('#names')?.contains(document.activeElement)) namesBox();
  faucetBox();
  if (!$('#mbact')?.contains(document.activeElement)) actCard();
  if (!$('#mbltc')?.contains(document.activeElement)) ltcActCard();
  if (!$('#mbrenew')?.contains(document.activeElement)) renewCard();
  firstSteps();
  swapSection();
  coinTabsRefresh();
}

// Dropdown: alle Ketten mit ihrem Total
let chainMenuOpen = false, chainMenuDoc = false;
function drawChainSelect() {
  // Eigenes Menue mit 2 Ebenen (User 2026-12-02): Eigene Knoten / Geliehene Knoten, darin Mainnet / Testnet
  const sel = $('#chainsel');
  if (!sel) return;
  const list = wallets?.wallets?.length ? wallets.wallets : [isArc() ? { chain: ARC, name: 'ARCADE', unit: 'tARC', needs_unlock: true, testnet: true } : { chain: ACC, name: HN, unit: HU, needs_unlock: true, testnet: true }];
  const bal = (w) => (w.needs_unlock ? (acct ? 'loading …' : 'unlock') : w.total != null && (w.ready || w.total || (w.addresses || []).some((x) => x.confirmed != null)) ? `${pep(w.total)} ${w.unit}` : w.source === 'borrowed' ? 'being read …' : '…');
  const cur = list.find((w) => w.chain === curChain) || list[0];
  const item = (w) => `<button type="button" role="option" class="csel-item${w.chain === cur.chain ? ' on' : ''}" aria-selected="${w.chain === cur.chain}" data-chain="${esc(w.chain)}"><span>${esc(w.name)}</span><span class="csel-bal">${esc(bal(w))}</span></button>`;
  // Gliederung (Nutzer 2026-12-21): Home chain / Nodes on this Arcade / Nodes from other Arcades, darin Mainnet / Testnet;
  // vorne die genannten Ketten in dieser Reihenfolge, danach alle weiteren nach Namen
  const FIRST = { own: ['btc', 'ltc', 'btctest', 'ltctest'], borrowed: ['doge', 'dgb', 'main', 'dogetest', 'dgbtest', 'test'] };
  const ordered = (xs, first) => [...xs].sort((x, y) => {
    const i = first.indexOf(x.chain), j = first.indexOf(y.chain);
    return i >= 0 || j >= 0 ? (i < 0 ? 1e3 : i) - (j < 0 ? 1e3 : j) : String(x.name).localeCompare(String(y.name));
  });
  const nets = (ws, first) => [['Mainnet', ws.filter((w) => !w.testnet)], ['Testnet', ws.filter((w) => w.testnet)]]
    .filter(([, xs]) => xs.length).map(([sub, xs]) => `<div class="csel-h2">${sub}</div>${ordered(xs, first).map(item).join('')}`).join('');
  const isHome = (w) => (isArc() ? w.chain === ARC : w.account), homeW = list.filter(isHome);
  const groups = [
    ['Home chain', homeW.map(item).join('')],
    ['Nodes on this Arcade', nets(list.filter((w) => !isHome(w) && w.source !== 'borrowed'), FIRST.own)],
    ['Nodes from other Arcades', nets(list.filter((w) => !isHome(w) && w.source === 'borrowed'), FIRST.borrowed)],
  ];
  const panel = groups.filter(([, h]) => h).map(([title, h]) => `<div class="csel-h1">${title}</div>${h}`).join('');
  // Auffrischen alle 15 s (loadWallets) baute das Menue neu und setzte das offene Menue nach oben zurueck (User 2026-12-16):
  // gleicher Inhalt -> nichts anfassen; sonst Scroll-Stelle und den Fokus im Menue behalten
  const html = `<button type="button" class="csel-btn" aria-haspopup="listbox" aria-expanded="${chainMenuOpen}" aria-labelledby="chainlbl"><span>${esc(cur.name)}</span><span class="csel-bal">${esc(bal(cur))}</span></button>
    <div class="csel-panel${chainMenuOpen ? '' : ' hidden'}" role="listbox" aria-labelledby="chainlbl">${panel}</div>`;
  if (sel.dataset.html === html && sel.firstElementChild) return drawOffered();
  const keepTop = sel.querySelector('.csel-panel')?.scrollTop || 0, keepFocus = sel.contains(document.activeElement) ? document.activeElement.dataset.chain || 'btn' : null;
  sel.innerHTML = html;
  sel.dataset.html = html;
  sel.querySelector('.csel-panel').scrollTop = keepTop;
  if (keepFocus) (keepFocus === 'btn' ? sel.querySelector('.csel-btn') : sel.querySelector(`.csel-item[data-chain="${CSS.escape(keepFocus)}"]`))?.focus({ preventScroll: true });
  const open = (on) => { chainMenuOpen = on; sel.querySelector('.csel-panel').classList.toggle('hidden', !on); sel.querySelector('.csel-btn').setAttribute('aria-expanded', String(on)); };
  sel.querySelector('.csel-btn').onclick = () => { open(!chainMenuOpen); if (chainMenuOpen) sel.querySelector('.csel-item.on')?.focus(); };
  sel.querySelectorAll('.csel-item').forEach((b) => { b.onclick = () => { chainMenuOpen = false; curChain = b.dataset.chain; store.set(chainKey(), curChain); walletArea(); }; });
  sel.onkeydown = (e) => {
    if (e.key === 'Escape' && chainMenuOpen) { open(false); sel.querySelector('.csel-btn').focus(); }
    if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && chainMenuOpen) {
      const its = [...sel.querySelectorAll('.csel-item')], i = its.indexOf(document.activeElement);
      its[(i + (e.key === 'ArrowDown' ? 1 : its.length - 1)) % its.length]?.focus(); e.preventDefault();
    }
  };
  if (!chainMenuDoc) {
    chainMenuDoc = true;   // einmal: ein Klick ausserhalb schliesst das Menue
    document.addEventListener('click', (e) => { const s = $('#chainsel'); if (chainMenuOpen && s && !s.contains(e.target)) { chainMenuOpen = false; drawChainSelect(); } });
  }
  drawOffered();
}
function drawOffered() {
  const off = wallets?.offered || [], el = $('#offered');
  if (el) el.textContent = off.length ? `Also offered in the mesh: ${off.map((o) => o.name).join(', ')} – not usable yet (borrowing off or not checkable here).` : '';
}

// Adresstyp (nur bei Ketten mit SegWit)
function drawTypes() {
  const el = $('#types');
  if (!el) return;
  const types = typesHere();
  el.classList.toggle('hidden', types.length < 2);
  const html = types.map((t) => `<button type="button" data-t="${t}" class="${t === curType() ? 'on' : ''}">${esc(typeName(t))}</button>`).join('');
  if (el.dataset.html === html) return;
  el.innerHTML = html; el.dataset.html = html;
  el.querySelectorAll('button').forEach((b) => { b.onclick = () => setType(b.dataset.t); });
}
// Adresstyp des Kontos umschalten (Chips oben, auch "Switch to Nested SegWit" im Reiter Tokens): alles neu zeichnen
function setType(t) { store.set(typeKey(curChain), t); walletArea(); }

// Konto: Guthaben der gewaehlten Adresse, dazu das Total der Kette (all address types)
function drawKonto() {
  const el = $('#kbody');
  if (!el) return;
  const w = cw(), a = curAddr();
  if (!w) { el.innerHTML = '<p class="muted">Loading …</p>'; return; }
  if (isMw()) return drawKontoMw(el, w);
  const src = w.source === 'borrowed' ? '<span class="tag wait">borrowed</span>' : '<span class="tag ok">this arcade</span>';
  const real = !w.testnet ? '<span class="tag warnt">real money</span>' : '<span class="tag">Testnet</span>';
  let body;
  if (acct && (w.needs_unlock || !a)) {
    body = '<p class="muted">Loading …</p>';
  } else if (w.needs_unlock || !a) {
    body = '<p class="muted">For this chain the page needs your key once to derive your addresses.</p><div class="row"><button type="button" class="alt" id="unl">Unlock</button></div>';
  } else if (a.ready) {
    body = `<p class="big">${pep(a.confirmed)} <span class="unit">${esc(w.unit)}</span></p>
      <p class="muted">available on this address${a.unconfirmed ? ` · +${pep(a.unconfirmed)} pending` : ''}</p>
      ${a.immature ? `<p class="muted">+${pep(a.immature)} ${esc(w.unit)} mined, not mature yet (can be sent later)</p>` : ''}
      ${a.maturing ? `<p class="muted">+${pep(a.maturing)} ${esc(w.unit)} from an MWEB peg-out, maturing (${esc(a.maturing_confirmations)}/${esc(a.pegout_maturity)} confirmations) – can be sent after ${esc(a.pegout_maturity)}</p>` : ''}
      ${heldLine(a, w.unit)}`;
  } else if (a.error) {
    body = `<p class="msg err">${esc(a.error)}</p>`;
  } else if (w.source === 'borrowed') {
    body = `<p class="msg wait">${esc(a.status || 'being read …')}</p>`;
  } else {
    // Index zieht nach (User 2026-12-02): der Kontostand bleibt immer stehen, die Info darunter
    const pct = a.tip ? Math.min(100, Math.floor((100 * (a.height || 0)) / a.tip)) : 0;
    const at = esc((a.height || 0).toLocaleString('en-US'));
    const bal = a.confirmed != null ? `<p class="big">${pep(a.confirmed)} <span class="unit">${esc(w.unit)}</span></p>
      <p class="muted">available on this address${a.unconfirmed ? ` · +${pep(a.unconfirmed)} pending` : ''}</p>` : '';
    body = `${bal}<p class="muted small">Index catching up … ${pct}% · block ${at} of ${esc((a.tip || 0).toLocaleString('en-US'))}</p><progress max="100" value="${pct}"></progress>${a.confirmed != null ? `<p class="muted small">As of block ${at}, may still change.${a.sendable ? ' Coins from the latest blocks may be missing; if one is already spent, the network refuses it and nothing is lost.' : ' Sending works again once the index is at most 6 blocks behind.'}</p>` : ''}`;
  }
  const multi = (w.addresses || []).length > 1;
  const total = multi && w.total != null ? totalLine(w) : '';
  el.innerHTML = `<p class="cname">${esc(w.name)} ${src} ${real}</p>${body}${total}${w.source === 'borrowed' && a?.ready ? `<p class="muted small">Borrowed: the coins come from this arcade\'s own index, made from blocks that at least three arcades agree on. Sending goes through the sharers.</p>` : ''}${
    // Nutzer 2026-12-22 (Plan Eigene Knoten): geliehene Ketten haben keinen Ord-Index, dort haelt der Schutz nichts zurueck
    w.source === 'borrowed' ? '<p class="msg warn">Inscriptions are not recognized on borrowed chains: a coin that carries one looks like any other coin here and can be spent when you send.</p>' : ''}`;
  if ($('#unl')) $('#unl').onclick = async () => { busyNow = true; const ok = await unlock($('#acctbox'), 'Password to derive your addresses on all chains:'); busyNow = false; if (ok) { await loadWallets(); walletArea(); } };
  stats([['Available', a?.confirmed != null ? pep(a.confirmed) : '–', w.unit], ['Total', w.total != null ? pep(w.total + mwBal()) : '–', w.unit], ['Source', w.source === 'borrowed' ? 'borrowed' : 'this arcade', ''], ['Network', w.testnet ? 'Testnet' : 'Mainnet', '']]);
}
// MWEB-Guthaben (Satoshi), sobald in diesem Tab gescannt; sonst 0
function mwBal() {
  const s = MW.CHAINS.includes(curChain) ? MW.summary(curChain) : null;
  return s?.ready ? Number(s.balance) : 0;
}
// Total der Kette: alle Adresstypen, auf MWEB-Ketten mit dem hier gescannten MWEB-Guthaben
function totalLine(w) {
  const s = MW.CHAINS.includes(curChain) ? MW.summary(curChain) : null;
  const note = !s ? 'all address types' : s.ready ? 'all address types incl. MWEB' : 'all address types, MWEB not scanned yet';
  return `<div class="kv total"><b>Total</b><span>${pep((w.total || 0) + mwBal())} ${esc(w.unit)}${w.total_unconfirmed ? ` · +${pep(w.total_unconfirmed)}` : ''} <span class="muted small">(${note})</span></span></div>`;
}
// Konto mit MWEB gewaehlt: Guthaben aus dem Scan hier im Browser
function drawKontoMw(el, w) {
  const real = !w.testnet ? '<span class="tag warnt">real money</span>' : '<span class="tag">Testnet</span>';
  const s = MW.summary(curChain);
  let body;
  if (!s) {
    body = '<p class="muted">For MWEB the page needs your key once to derive your scan key (it stays in this browser).</p><div class="row"><button type="button" class="alt" id="unl">Unlock</button></div>';
  } else if (s.error) {
    body = `<p class="msg err">${esc(s.status)}</p>`;
  } else if (s.ready) {
    body = `<p class="big">${MW.amount(s.balance)} <span class="unit">${esc(w.unit)}</span></p><p class="muted">available on MWEB · ${s.coins} coin${s.coins === 1 ? '' : 's'}</p><p class="muted small">${esc(s.status)}</p>${s.progress ? `<progress max="100" value="${s.progress.pct}"></progress>` : ''}
      <div class="row"><button type="button" class="alt sm" id="mwresync" ${MW.busyNow() ? 'disabled' : ''} title="Delete the saved MWEB state in this browser and scan the whole index again">Resync</button></div>`;
  } else {
    body = `<p class="msg wait">${esc(s.status)}</p>${s.progress ? `<progress max="100" value="${s.progress.pct}"></progress>` : ''}`;
  }
  el.innerHTML = `<p class="cname">${esc(w.name)} <span class="tag ok">this arcade</span> ${real}</p>${body}${w.total != null ? totalLine(w) : ''}<p class="muted small">The box gives everyone the same whole MWEB index; your scan key finds your coins here – neither scan nor spend key leaves this browser. The box stores nothing about you; the scan result is kept only in this browser, encrypted.</p>`;
  if ($('#unl')) $('#unl').onclick = async () => { busyNow = true; const ok = await unlock($('#acctbox'), 'Password to derive your addresses on all chains:'); busyNow = false; if (ok) { await loadWallets(); walletArea(); } };
  if ($('#mwresync')) $('#mwresync').onclick = () => { MW.resync(curChain); };
  stats([['Available', s?.ready ? MW.amount(s.balance) : '–', w.unit], ['Total', w.total != null ? pep(w.total + mwBal()) : '–', w.unit], ['Source', 'this arcade', ''], ['Network', w.testnet ? 'Testnet' : 'Mainnet', '']]);
}

// Empfangen: die gewaehlte Adresse + QR
function drawRecv() {
  const el = $('#recv');
  if (!el) return;
  const acc = isAccount(), w = cw();
  if (isMw()) return drawRecvMw(el, w);
  const addr = acc ? me.address : ownAddr();
  if (!addr) { el.innerHTML = `<p class="muted">${acct ? 'Loading …' : 'Unlock first (in the wallet on the left), then your address shows here.'}</p>`; return; }
  const held = isArc() ? A.paysTags(curChain) && me.arc?.tag && `@${me.arc.tag}` : curChain === ACC && me.held;
  el.innerHTML = `<p class="muted">Your ${esc(acc ? HN : w?.name || cp()?.name || curChain)} address (${esc(typeName(curType()))})${held ? ` – or simply ${esc(held)}` : ''}.</p>
    <div class="qrbox" id="qr"></div><p class="addr" id="myaddr">${esc(addr)}</p>
    <div class="row"><button type="button" class="alt" id="copy">Copy address</button>${held ? `<button type="button" class="alt" id="copytag">Copy ${esc(held)}</button>` : ''}</div>`;
  try { $('#qr').innerHTML = qrSvg(addr, `QR code of your address ${addr}`); } catch { $('#qr').remove(); }
  $('#copy').onclick = (e) => copy(addr, e.target);
  if ($('#copytag')) $('#copytag').onclick = (e) => copy(held, e.target);
}

// Empfangen mit MWEB: Unteradresse 2 (wie Litecoin Core; 0 Wechselgeld, 1 Peg-in), nur hier abgeleitet
function drawRecvMw(el, w) {
  const addr = MW.address(curChain);
  if (!addr) { el.innerHTML = '<p class="muted">Unlock first (in the wallet on the left), then your MWEB address shows here.</p>'; return; }
  el.innerHTML = `<p class="muted">Your ${esc(w?.name || curChain)} address (MWEB).</p>
    <div class="qrbox" id="qr"></div><p class="addr" id="myaddr">${esc(addr)}</p>
    <div class="row"><button type="button" class="alt" id="copy">Copy address</button></div>
    <p class="muted small">Only wallets with MWEB can pay to it. It is made here from your 12 words and never sent to the box; a name.tld points to your normal addresses.</p>`;
  try { $('#qr').innerHTML = qrSvg(addr, `QR code of your address ${addr}`); } catch { $('#qr').remove(); }
  $('#copy').onclick = (e) => copy(addr, e.target);
}

// "Erste Schritte" als Checkliste, solange nicht alles erledigt ist (je mit Knopf dorthin)
function firstSteps() {
  const el = $('#steps');
  if (!el) return;
  if (isArc()) return A.firstSteps();
  if (!accOpen()) { el.innerHTML = ''; return; }   // ohne Unlock kein Guthaben, also auch keine Schritte dazu
  const bal = me.confirmed + me.unconfirmed;
  const opened = store.get('arcade-recent-apps', []).length > 0;
  const steps = [
    { done: bal > 0, t: 'Get coins', how: 'copy' },
    { done: !!me.held, t: 'Claim an IP (your name)', how: 'claim', need: me.confirmed > 0 },
    { done: opened, t: 'Open your first app', how: 'apps' },
  ];
  if (steps.every((s) => s.done)) { el.innerHTML = ''; return; }
  const n = steps.filter((s) => s.done).length;
  el.innerHTML = `<div class="box"><h2>First steps <span class="muted small">${n} of ${steps.length}</span></h2><ol class="steps">${steps.map((s, i) => `<li class="${s.done ? 'done' : s.wait ? 'wait' : ''}">
      <span class="ck" aria-hidden="true">${s.done ? '✓' : i + 1}</span><span class="st">${esc(s.t)}${s.wait ? ' <span class="tag wait">in progress</span>' : ''}</span>
      ${s.done || s.wait ? '' : `<button type="button" class="alt sm" data-how="${s.how}" ${s.how === 'claim' && !s.need ? `disabled title="Names live on the Kotia chain: get some KOT first (they must be in a block)"` : ''}>${{ copy: 'Copy address', claim: 'Claim', msgs: 'Go to messages', apps: 'Go to apps' }[s.how]}</button>`}</li>`).join('')}</ol></div>`;
  el.querySelectorAll('button[data-how]').forEach((b) => {
    b.onclick = async () => {
      const box = b.closest('.box');
      if (b.dataset.how === 'copy') copy(me.address, b);
      else if (b.dataset.how === 'claim') { showPanel('L'); $('#ipc')?.focus(); }
      else location.hash = b.dataset.how;
    };
  });
}

async function copy(text, btn, sel = $('#myaddr')) {
  const was = btn.textContent;
  try { await navigator.clipboard.writeText(text); btn.textContent = 'Copied ✓'; } catch {
    // ohne Zwischenablage (Rechte): markieren, dann Strg+C
    if (sel) { const r = document.createRange(); r.selectNodeContents(sel); getSelection().removeAllRanges(); getSelection().addRange(r); }
    btn.textContent = 'Selected – Ctrl+C';
  }
  setTimeout(() => { btn.textContent = was; }, 2000);
}

// Alle Ketten (User 2026-12-01): die Adressen leitet DIESER Browser aus den 12 Woertern ab (wallet.js, wie die Standard-
// Wallets), die Box bekommt nur die oeffentlichen Adressen. Alles erst nach Unlock (User 2026-12-08): die Adressen
// liegen nur im Speicher dieses Tabs, nach dem Neuladen ist das Wallet wieder gesperrt. Frueher im Browser gemerkte
// Adressen (arcade-addrs:*) werden geloescht.
try { Object.keys(localStorage).filter((k) => k.startsWith('arcade-addrs:')).forEach((k) => localStorage.removeItem(k)); } catch { /* egal */ }
const memAddrs = new Map();
let paramsRun = null;
async function loadParams(again = false) {
  if (chainParams && !again) return chainParams;
  paramsRun ??= api('/api/chainparams').then((r) => { chainParams = r; }).finally(() => { paramsRun = null; });
  await paramsRun;
  return chainParams;
}
/** Die gewaehlte Adresse, hier aus den 12 Woertern abgeleitet: sie steht fest, bevor die Box zum ersten Mal antwortet */
const ownAddr = () => (me && memAddrs.get(me.address)?.[curChain]?.[curType()]) || null;
let addrsRun = null;
async function myAddrs() {
  if (!me) return {};
  await loadParams();
  const mine = () => memAddrs.get(me?.address) || {}, missing = () => !!(me && acct) && (chainParams.chains || []).some((c) => !mine()[c.chain]);
  if (missing()) {
    // erst den Browser zeichnen lassen, dann rechnen; wer gleichzeitig wartet, bekommt dasselbe Ergebnis
    await (addrsRun ??= new Promise((ok) => setTimeout(ok, 0)).then(() => { if (missing()) memAddrs.set(me.address, W.allAddresses(acct.words, chainParams.chains || [])); }).finally(() => { addrsRun = null; }));
  }
  const have = mine();
  // nur die waehlbaren Typen gehen an die Box (Taproot bleibt im Browser, fuer spaeter)
  const send = {};
  for (const [k, v] of Object.entries(have)) send[k] = { legacy: v.legacy, nested: v.nested, native: v.native };
  return send;
}
// walletsRun: wie viele Fragen laufen; walletsTurn/Done: eine alte Antwort ueberholt keine neue
let walletsRun = 0, walletsTurn = 0, walletsDone = 0;
async function loadWallets() {
  const turn = ++walletsTurn, who = acct, asked = Date.now();
  let got;
  walletsRun++;
  try { got = await api('/api/wallets', { addrs: await myAddrs() }); } catch { return; } finally { walletsRun--; }
  if (turn < walletsDone || !me || acct !== who) return;
  walletsDone = turn;
  const open = accOpen();
  wallets = got;
  // eine Kette, die es beim Entsperren noch nicht gab: ihre Parameter holen, der naechste Takt leitet dann die Adressen ab
  if (acct && got.wallets?.some((w) => w.needs_unlock)) loadParams(true).catch(() => {});
  head();
  if (area() !== 'wallet' || !$('#chainsel')) return;
  if (accMode !== isAccount()) return walletArea();
  // die gemerkte Kette gibt es hier nicht (mehr): neu aufbauen mit der, die die Auswahl zeigt
  if (curChain !== ACC && wallets.wallets?.length && !cw()) return walletArea();
  drawChainSelect();
  drawTypes();
  if (acct) OA.look();
  // erst jetzt ist das Konto offen (direkt nach der Anmeldung): Names-Box und erste Schritte standen noch auf "unlock"
  if (accOpen() !== open) { namesBox(); firstSteps(); }
  if (!isAccount()) {
    const before = $('#kbody')?.dataset.sig, w = cw(), a = curAddr();
    const sig = JSON.stringify([w?.total, w?.needs_unlock, a?.ready, a?.confirmed, a?.immature, a?.maturing, a?.maturing_confirmations, a?.held, a?.held_unchecked, a?.status, a?.address, a?.error, a?.sendable, a?.tip ? Math.floor((100 * (a.height || 0)) / a.tip) : 0]);
    if (before !== sig) {
      drawKonto(); drawRecv();
      if ($('#kbody')) $('#kbody').dataset.sig = sig;
      if (coinsAsked < asked) loadCoins();   // geaendert, seit die Liste zuletzt gefragt hat (z. B. nach dem Senden)
      coinTabsRefresh();
    } else if (a && !a.ready) drawKonto();   // der Index zieht nach: die Blockzahl geht mit
    sendFormFresh();
  }
}

// Mitte: die unverbrauchten Muenzen der gewaehlten Adresse
// Muenzen der gewaehlten Adresse, live (User 2026-12-08): mit dem Mempool (unbestaetigt), alle 15 s neu (freshen). Liegt der
// Index zurueck oder antwortet eine Kette gerade nicht, bleibt die letzte Liste stehen und der Grund darueber (Nutzer 2026-12-26)
let coinsRun = 0, coinsTurn = 0, coinsAsked = 0;
const coinsSeen = new Map();   // "Kette Adresse" -> letzte Antwort, nur in diesem Tab
const forgetWallet = () => { wallets = null; coinsSeen.clear(); };
const LAG = 6;                 // so weit darf der Index beim Senden zurueckliegen (Box: SEND_LAG)
/** Die Liste nur neu zeichnen, wenn sie sich geaendert hat */
const putCoins = (el, html) => { if (el._html !== html) { el.innerHTML = html; el._html = html; } };
async function loadCoins() {
  const el = $('#coins');
  if (!el) return;
  if (isMw()) { MG.draw($('#coinmerge'), null, []); drawCoinsMw(); MW.update(curChain); return; }
  const turn = ++coinsTurn, chain = curChain, here = () => turn === coinsTurn && el.isConnected;
  coinsAsked = Date.now(); coinsRun++;
  try {
    await myAddrs().catch(() => {});   // beim ersten Mal leitet der Browser sie hier ab
    if (!here()) return;
    if (!$('#myaddr')) drawRecv();
    const address = ownAddr(), id = `${chain} ${address}`, old = coinsSeen.get(id);
    if (!address) return putCoins(el, `<p class="muted">${acct ? 'Loading …' : 'Unlock first (in the wallet on the left).'}</p>`);
    if (old && !el._html) drawCoins(el, old, address);
    let r;
    try { r = await api(`/api/coins?chain=${encodeURIComponent(chain)}&addr=${encodeURIComponent(address)}&show=1`); } catch (e) {
      if (here()) drawCoins(el, old || null, address, e.message);
      return;
    }
    coinsSeen.set(id, r);
    if (here()) drawCoins(el, r, address);
  } finally { coinsRun--; }
}
/** Die Liste zeichnen; `why`: warum es gerade keine neue gibt */
function drawCoins(el, r, address, why = '') {
  const n = (x) => esc(Number(x).toLocaleString('en-US'));
  const top = why ? `<p class="msg wait">${esc(why)}</p>`
    : r.height != null ? `<p class="msg wait small">Index catching up: block ${n(r.height)} of ${n(r.tip)}. The newest coins may still be missing here.</p>` : '';
  if (!r) return putCoins(el, top);
  const unit = curUnit(), near = r.height == null || r.tip - r.height <= LAG;
  MG.draw($('#coinmerge'), near && acct ? { chain: curChain, address, type: curType() } : null, near ? r.coins : []);
  if (!r.coins.length) {
    return putCoins(el, `${top}<div class="empty"><p>No coins on this address yet.</p><p class="muted">Share it (right, Receive) – or pick another address type above.</p></div>`);
  }
  const rows = [...r.coins].sort((x, y) => (y.height || Infinity) - (x.height || Infinity));
  // Klick auf eine Muenze: ihre Transaktion auf litecoinspace.org, neuer Tab (User 2026-12-01; nur die Litecoin-Ketten)
  const open = (c) => { const u = txLink(curChain, c.txid); return u ? `<a class="li" href="${esc(u)}" target="_blank" rel="noopener noreferrer" title="View transaction on litecoinspace.org">` : '<div class="li">'; };
  const close = (c) => (txLink(curChain, c.txid) ? '</a>' : '</div>');
  // MWEB-Peg-out (Nutzer 2026-12-22): reift 6 Bloecke ("Peg-out · n/6 confirmations"), danach bleibt das Schild "Peg-out"
  const pegTag = (c) => (!c.pegout ? '' : c.confirmations < c.pegout_maturity
    ? `<span class="tag wait">Peg-out · ${esc(c.confirmations)}/${esc(c.pegout_maturity)} confirmations</span>` : '<span class="tag">Peg-out</span>');
  // Gemint und noch nicht reif (Nutzer 2026-12-26): wie viele Bloecke er schon hat, die Reife sagt die Kette
  const mineTag = (c) => (MG.unripe(c) ? `<span class="tag wait">Mined · ${esc(c.confirmations)}/${esc(c.maturity)} confirmations</span>` : '');
  // Schutz (Nutzer 2026-12-22): Coins mit Inscription oder Runes gibt kein Senden aus, nur der Reiter Ordinals bewegt sie
  const heldTag = (c) => (!c.held ? '' : `<span class="tag wait">${c.held === 'unchecked' ? 'not checked for inscriptions yet' : `Held back · ${esc(c.held)}`}</span>`);
  putCoins(el, `${top}<div class="list log">${rows.map((c) => `${open(c)}<div><b>Coin</b> ${c.confirmations === 0 ? '<span class="tag wait">unconfirmed</span>' : ''}${mineTag(c)}${pegTag(c)}${heldTag(c)}<div class="muted small"><span class="mono">${c.height ? `Block ${esc(Number(c.height).toLocaleString('en-US'))}` : c.confirmations ? `${esc(c.confirmations)} confirmations` : 'waiting for the block'}</span> · <span class="mono">${esc(String(c.txid).slice(0, 16))}…:${esc(c.vout)}</span></div></div>
    <div class="amt pos">${pep(c.sats)} <small>${esc(unit)}</small></div>${close(c)}`).join('')}</div>`);
}

// Mitte mit MWEB: eigene Coins + vollstaendige History aus dem Scan hier (neu gezeichnet, waehrend der Scan laeuft)
function drawCoinsMw() {
  const el = $('#coins');
  if (!el) return;
  putCoins(el, MW.coinsHtml(curChain, curUnit()));
  const h = $('#coinsh'), n = $('#coinsnote');
  if (h) h.textContent = 'MWEB coins and history';
  if (n) n.textContent = 'Your unspent MWEB coins, then every block that touched them: received, spent (incl. fee), peg-in.';
}

// Block-Explorer fuer eine Transaktion: litecoinspace.org fuer Litecoin und Litecoin-Testnet, sonst keiner.
function txLink(chain, txid) {
  if (!/^[0-9a-f]{64}$/i.test(String(txid))) return null;
  const base = { ltc: 'https://litecoinspace.org/tx/', ltctest: 'https://litecoinspace.org/testnet/tx/' }[chain];
  return base ? base + txid : null;
}

// Gebuehren je Kette, in diesem Tab gemerkt und alle 15 s frisch (freshen, Nutzer 2026-12-26). Im Feld steht das Minimum der
// Kette; wer selbst etwas eintraegt, behaelt es
const fees = new Map();   // Kette -> Antwort von /api/feehint, null: keine bekommen
const feeMin = () => fees.get(curChain)?.min || 1;
async function loadFee() {
  const chain = curChain;
  try { fees.set(chain, await api(`/api/feehint?chain=${encodeURIComponent(chain)}`)); } catch { if (!fees.has(chain)) fees.set(chain, null); }
  if (chain === curChain) showFee();
}
function showFee() {
  const k = $('#mfee') ? 'mfee' : 'cfee', i = $(`#${k}`), h = fees.get(curChain);
  if (!i || h === undefined) return;   // kein Formular da, oder noch keine Antwort
  const hint = $(`#${k}hint`), use = $(`#${k}use`);
  if (!h) { hint.textContent = 'No fee level – the minimum fee of the chain applies.'; return; }
  const min = String(feeMin()), sug = h.suggest > feeMin() ? String(h.suggest) : '';
  if (document.activeElement !== i && (!i.value || i.value === i.dataset.min)) i.value = min;
  i.dataset.min = min;
  hint.textContent = `At least ${min} sat/vByte.${h.note ? ` ${h.note}` : ''}${sug ? ` Suggested: ${sug} sat/vByte.` : ''}`;
  use.classList.toggle('hidden', !sug);
  use.onclick = () => { i.value = sug; };
}
/** Kann die gewaehlte Adresse gerade senden, und wenn nicht: warum */
function sendState() {
  const a = curAddr(), can = !!((a?.ready || a?.sendable) && a.confirmed > 0);
  return { can, why: can ? '' : !a ? 'Loading your balance …' : !a.ready && a.confirmed ? 'Sending works again once the index is at most 6 blocks behind.' : 'Sending works once this address has a balance.' };
}
/** Wovon die Texte im Formular abhaengen */
const sendAt = () => JSON.stringify([curChain, curType(), curUnit(), cw()?.name || cp()?.name, cw()?.testnet ?? cp()?.testnet]);
/** Neue Guthaben: Knoepfe und Hinweis nachziehen, was schon getippt ist, bleibt stehen (frueher blieb "Next" gesperrt, wenn
 *  jemand vor den Guthaben tippte) */
function sendFormFresh() {
  const el = $('#sendform');
  if (!el || busyNow || isMw()) return;
  if (el.dataset.at !== sendAt()) return sendFormChain();
  const { can, why } = sendState(), t = $('#cwhy');
  $('#call').disabled = $('#csend').disabled = !can;
  t.textContent = why; t.classList.toggle('hidden', can);
}

// Senden aus der gewaehlten Adresse (nur ihre Muenzen) an eine Adresse dieser Kette (jeder Typ) oder an name.tld: die
// Box loest es auf (Kotia: der Besitzer der IP, sonst die Adresse aus seinem Wallet-Beweis, wallets.rs pay_to).
// Gebuehr: voreingestellt die Mindestgebuehr der Kette (User 2026-12-01), im Feld anhebbar; darunter ein Vorschlag aus dem
// Mempool (eigener Knoten: Median; geliehen: Schaetzung des Teilers). "Alles senden": die ganze Adresse minus Gebuehr.
function sendFormChain() {
  const el = $('#sendform'), w = cw(), a = curAddr();
  if (isMw()) return sendFormMw(el);
  const unit = curUnit(), name = w?.name || cp()?.name || curChain, mainnet = !(w?.testnet ?? cp()?.testnet);
  const { can, why } = sendState();
  el.dataset.at = sendAt();
  const tagsHere = isArc() && A.paysTags(curChain);   // Arcade-Ebene: tARC und tPEP gehen an @namen
  let all = false;
  el.innerHTML = `<p class="muted">${esc(unit)} from your ${esc(typeName(curType()))} address to a ${esc(name)} address.${mainnet ? ' <span class="tag warnt">real money</span>' : ''}</p>
    <label for="cto">To (${tagsHere ? '@name' : 'name.tld'} or ${esc(name)} address${MW.CHAINS.includes(curChain) ? ', or an MWEB address: peg-in' : ''})</label><input id="cto" autocapitalize="none" spellcheck="false" placeholder="${tagsHere ? '@name' : 'name.tld'} or address">
    <p class="msg muted small" id="ctom"></p>
    <label for="cam">Amount (${esc(unit)})</label><div class="inrow"><input id="cam" inputmode="decimal" placeholder="e.g. 0.5"><button type="button" class="alt sm" id="call" ${can ? '' : 'disabled'}>All</button></div>
    <label for="cfee">Fee (sat/vByte)</label><div class="inrow"><input id="cfee" inputmode="decimal" value=""><button type="button" class="link hidden" id="cfeeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="cfeehint">Loading fee level …</p>
    <div class="row"><button type="button" id="csend" ${can ? '' : 'disabled'}>Next</button></div>
    <p class="muted small${can ? ' hidden' : ''}" id="cwhy">${why}</p>`;
  const d = draft4(curChain), chainNow = curChain;
  $('#cto').value = draftTo(chainNow); if (d.amount) $('#cam').value = d.amount;
  let ctoTimer = null;
  const checkCto = () => {
    const el = $('#ctom'), v = $('#cto')?.value.trim();
    if (!el) return;
    clearTimeout(ctoTimer);
    if (MW.CHAINS.includes(chainNow) && MW.isAddress(chainNow, v)) { el.className = 'msg muted small'; el.textContent = 'MWEB address: this is a peg-in – the coins move into MWEB (the MWEB fee comes on top).'; return; }
    const tag = tagsHere && A.isTag(v);
    if (!splitName(v) && !tag) { el.textContent = ''; return; }
    ctoTimer = setTimeout(async () => {
      try {
        const r = tag ? await A.payTo(chainNow, v) : await api(`/api/payto?chain=${encodeURIComponent(chainNow)}&to=${encodeURIComponent(v)}`);
        if ($('#cto')?.value.trim() !== v) return;
        el.className = `msg ${r.error ? 'err' : 'ok'} small`;
        el.textContent = r.error || `${v} found ✓ · ${String(r.address).slice(0, 14)}…`;
      } catch (e) { el.className = 'msg err small'; el.textContent = e.message; }
    }, 350);
  };
  $('#cto').oninput = () => { setDraftTo(chainNow, $('#cto').value); checkCto(); };
  $('#cam').oninput = () => { d.amount = $('#cam').value; };
  if ($('#cto').value) checkCto();
  showFee(); loadFee();
  $('#call').onclick = () => {
    all = !all;
    $('#call').classList.toggle('on', all);
    $('#cam').disabled = all;
    $('#cam').value = all ? 'all (minus fee)' : '';
  };
  $('#csend').onclick = async () => {
    const box = $('#sendbox'), typed = $('#cto').value.trim(), amount = $('#cam').value.trim().replace(',', '.'), min = feeMin();
    const rate = Number(($('#cfee').value || String(min)).trim().replace(',', '.'));
    let to = typed;
    if (!to) return msg(box, `Please enter ${tagsHere ? 'an @name' : 'a name.tld'} or an address.`);
    if (!all && (!/^\d*\.?\d{0,8}$/.test(amount || 'x') || !Number(amount))) return msg(box, 'Please enter an amount (with a dot, at most 8 decimal places) – or “All”.');
    if (!(rate > 0)) return msg(box, 'Please enter a fee in sat/vByte.');
    if (rate < min) return msg(box, `The fee must be at least ${String(min)} sat/vByte (otherwise the node will not take it).`);
    busyNow = true; busy($('#csend'), true);
    try {
      if (!await unlock(box, 'To send, I need your password (it signs the transaction):')) return;
      msg(box, 'Building the transaction …', 'wait');
      const tag = tagsHere && A.isTag(typed) ? await A.payTo(chainNow, typed) : null;
      if (tag) to = tag.address;
      const from = curAddr().address, type = curType(), c = cp();
      const key = W.keyFor(acct.words, c, type);
      if (W.addressOf(c, type, key) !== from) throw new Error('This address does not match your words – nothing sent.');
      // Gebuehr ohne Schaetzung (User 2026-12-01): 1. Durchlauf ohne Gebuehr bauen und signieren, die echte Groesse in vByte
      // ablesen; Gebuehr = vByte x Satz + 1 sat; 2. Durchlauf mit dieser Gebuehr neu bauen und signieren. Aendert sich die
      // Groesse dabei (z. B. Wechselgeld faellt weg), wird noch einmal gemessen. Erst die fertige sieht der Nutzer.
      // Peg-in (MWEB, Nutzer 2026-12-21): zuerst der MWEB-Teil hier im Browser (sein Kernel steht im Ausgang OP_9 <Kernel>);
      // Litecoin zaehlt je Peg-in 41 vByte mehr (GetTransactionWeight): die zahlt die MWEB-Gebuehr (Nutzer 2026-12-22), der
      // normale Teil hat so genau den gewaehlten Satz; die MWEB-Gebuehr kommt oben auf den Betrag
      const pegin = MW.CHAINS.includes(curChain) && MW.isAddress(curChain, to);
      if (pegin && all) { msg(box, '“All” does not work for a peg-in – please enter an amount.'); return; }
      let part = null;
      if (pegin) {
        msg(box, 'Building the MWEB part (range proof, signatures) …', 'wait');
        part = await MW.peginPart(curChain, to, toSats(amount), rate);
      }
      // Peg-in: der Ausgang OP_9 traegt Betrag + MWEB-Gebuehr, damit auf MWEB genau der Betrag ankommt
      const build = (fee) => api('/api/chainpay', all ? { chain: curChain, from, to, all: true, fee } : { chain: curChain, from, to, amount: part ? MW.amount(part.pegin) : amount, fee, ...(part ? { pegin: part.kernel } : {}) });
      let fee = 0, offer, signed;
      for (let n = 0; n < 5; n++) {
        offer = await build(fee);
        signed = W.signMeasured(offer.tx, key, offer.kind);
        const want = Math.ceil(signed.vsize * rate) + 1;
        if (fee >= want) break;
        fee = want;
      }
      if (part && (offer.tx.pegin !== part.kernel || BigInt(offer.tx.outputs[0].value) !== part.pegin)) throw new Error('The peg-in offer does not match the MWEB part – nothing sent.');
      msg(box, '', 'muted');
      const paid = offer.tx.outputs[0].value, total = paid + offer.tx.fee;
      // Peg-in: gezeigt wird, was auf MWEB ankommt (die MWEB-Gebuehr steht extra und ist im Total)
      const shown = part ? Number(part.arrives) : paid;
      if (tag && offer.to !== to) throw new Error('The box offered a different recipient – nothing sent.');
      const whom = tag ? `@${tag.tag} (${offer.to})` : offer.to_tag ? `${offer.to_tag} (${offer.to})` : offer.to;
      const eff = (offer.tx.fee / signed.vsize).toFixed(2);
      const ok = await confirmCard(box, `${offer.all ? 'All: ' : ''}${part ? 'Peg-in: ' : ''}Send ${pep(shown)} ${offer.unit} to ${whom}?`,
        [['Chain', name], ['From', `${from} (${W.TYPE_NAMES[type]})`], ['Amount', `${pep(shown)} ${offer.unit}`],
          ...(part ? [['Kind', 'Peg-in (into MWEB)'], ['Arrives on MWEB', `${MW.amount(part.arrives)} ${offer.unit}`], ['MWEB fee', `${MW.amount(part.fee)} ${offer.unit} (on top: ${String(rate)} sat/vByte × (100 per MWEB weight + 41 for the peg-in))`]] : []),
          ['Size', `${signed.vsize} vByte`], ['Fee', `${pep(offer.tx.fee)} ${offer.unit} (${signed.vsize} × ${String(rate)} + 1 sat)`],
          ['Total', `${pep(total)} ${offer.unit}`], ...(offer.all ? [['After', offer.left || curAddr()?.immature ? `coins that are not mature stay${offer.left ? `, and ${offer.left} small ones (too many for one transaction)` : ''}` : offer.held_coins || offer.held_unchecked ? 'only the coins held back stay' : 'the address is empty']] : []),
          ...(offer.all && (offer.held_coins || offer.held_unchecked) ? [['Held back', [offer.held_coins ? `${offer.held_coins} coin${offer.held_coins === 1 ? '' : 's'} (${pep(offer.held)} ${offer.unit}) with ${offer.held_what || 'an inscription'} – not sent` : '', offer.held_unchecked ? `${offer.held_unchecked} not checked for inscriptions yet – not sent` : ''].filter(Boolean).join('; ')]] : [])],
        'Send', offer.testnet ? '' : `REAL MONEY on ${name}. A payment cannot be undone – check the address carefully.`);
      if (!ok) { msg(box, 'Cancelled.', 'muted'); return; }
      const r = await api('/api/chainsend', { offer: offer.offer, hex: part ? MW.attach(signed.hex, part) : signed.hex });
      if (part) await MW.peginSent(curChain, to, part, r.txid, toSats(amount));
      toast(`Sent: ${pep(shown)} ${offer.unit} (${String(r.txid).slice(0, 12)}…) – arrives with the next block.`);
      $('#cto').value = ''; $('#ctom').textContent = ''; drafts[chainNow] = { to: '', amount: '' }; sendName = ''; if (all) $('#call').click(); else $('#cam').value = '';
      setTimeout(() => { if (area() === 'wallet' && !busyNow) loadWallets(); }, 5000);
    } catch (e) { msg(box, e.message); toast(e.message, 'err'); } finally { busyNow = false; sendFormFresh(); }
  };
}



/** "0.5" -> 50000000n (hoechstens 8 Nachkommastellen, wie die Box parse_amount) */
function toSats(v) {
  const [i, f = ''] = String(v).trim().split('.');
  return BigInt(i || '0') * 100000000n + BigInt((f + '00000000').slice(0, 8));
}

// MWEB senden (Nutzer 2026-12-21, Plan /state/log/mweb-senden-plan-2026-12-21.md): von den MWEB-Coins an eine MWEB-Adresse
// (MWEB -> MWEB) oder an eine normale Adresse / name.tld (Peg-out). Gebaut und signiert wird ganz hier (mweb.js); die Box
// gibt die fertige Transaktion nur an ihren Knoten weiter. Gebuehr wie Litecoin.
function sendFormMw(el) {
  const unit = curUnit(), name = cw()?.name || cp()?.name || curChain, mainnet = !(cw()?.testnet ?? cp()?.testnet);
  const s = MW.summary(curChain);
  const can = !!(s?.ready && s.balance > 0n);
  el.dataset.mwcan = String(can);
  let all = false;
  el.innerHTML = `<p class="muted">${esc(unit)} from your MWEB coins: to an MWEB address (stays private), or to a normal ${esc(name)} address or name.tld (peg-out: arrives in the next block, spendable there after 6 blocks).${mainnet ? ' <span class="tag warnt">real money</span>' : ''}</p>
    <label for="mto">To (MWEB address, name.tld or ${esc(name)} address)</label><input id="mto" autocapitalize="none" spellcheck="false" placeholder="${esc(MW.HRP[curChain] || 'tmweb')}1… / name.tld / address">
    <p class="msg muted small" id="mtom"></p>
    <label for="mam">Amount (${esc(unit)})</label><div class="inrow"><input id="mam" inputmode="decimal" placeholder="e.g. 0.5"><button type="button" class="alt sm" id="mall" ${can ? '' : 'disabled'}>All</button></div>
    <label for="mfee">Fee (sat/vByte)</label><div class="inrow"><input id="mfee" inputmode="decimal" value=""><button type="button" class="link hidden" id="mfeeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="mfeehint">Loading fee level …</p>
    <p class="muted small">The MWEB fee is counted as Litecoin does: 100 vByte per MWEB weight (a payment with change weighs 39, at 1 sat/vByte 3,900 sat); a peg-out also pays the bytes of its output.</p>
    <div class="row"><button type="button" id="msend" ${can ? '' : 'disabled'}>Next</button></div>
    ${can ? '' : `<p class="muted small">${s?.ready ? 'Sending works once there is a balance on MWEB.' : 'Sending works once your MWEB coins are scanned.'}</p>`}`;
  const chainNow = curChain;
  const checkTo = async () => {
    const m = $('#mtom'), v = $('#mto')?.value.trim();
    if (!m) return;
    if (!v) { m.textContent = ''; return; }
    if (MW.isAddress(chainNow, v)) { m.className = 'msg muted small'; m.textContent = 'MWEB → MWEB: amount and addresses stay private.'; return; }
    m.className = 'msg muted small';
    m.textContent = 'Normal address: this is a peg-out – it leaves MWEB (visible on the chain).';
    if (!splitName(v)) return;
    try {
      const r = await api(`/api/payto?chain=${encodeURIComponent(chainNow)}&to=${encodeURIComponent(v)}`);
      if ($('#mto')?.value.trim() !== v) return;
      m.className = `msg ${r.error ? 'err' : 'ok'} small`;
      m.textContent = r.error || `Peg-out to ${v} ✓ · ${String(r.address).slice(0, 14)}…`;
    } catch (e) { m.className = 'msg err small'; m.textContent = e.message; }
  };
  let toTimer = null;
  $('#mto').oninput = () => { clearTimeout(toTimer); toTimer = setTimeout(checkTo, 350); };
  showFee(); loadFee();
  $('#mall').onclick = () => {
    all = !all;
    $('#mall').classList.toggle('on', all);
    $('#mam').disabled = all;
    $('#mam').value = all ? 'all (minus fee)' : '';
  };
  $('#msend').onclick = async () => {
    const box = $('#sendbox'), to = $('#mto').value.trim(), amt = $('#mam').value.trim().replace(',', '.'), min = feeMin();
    const rate = Number(($('#mfee').value || String(min)).trim().replace(',', '.'));
    if (!to) return msg(box, 'Please enter an MWEB address, a name.tld or an address.');
    if (!all && (!/^\d*\.?\d{0,8}$/.test(amt || 'x') || !Number(amt))) return msg(box, 'Please enter an amount (with a dot, at most 8 decimal places) – or “All”.');
    if (!(rate > 0)) return msg(box, 'Please enter a fee in sat/vByte.');
    if (rate < min) return msg(box, `The fee must be at least ${String(min)} sat/vByte (otherwise the node will not take it).`);
    busyNow = true; busy($('#msend'), true);
    try {
      if (!await unlock(box, 'To send, I need your password (it signs the transaction):')) return;
      let pegout = null, whom = to, dust = 0n;
      if (!MW.isAddress(chainNow, to)) {
        // Peg-out: name.tld -> Adresse (wie beim normalen Senden), dann ihr Skript; die echte Staubgrenze gilt
        let addr = to;
        if (splitName(to)) {
          const r = await api(`/api/payto?chain=${encodeURIComponent(chainNow)}&to=${encodeURIComponent(to)}`);
          if (r.error) throw new Error(r.error);
          addr = r.address; whom = `${to} (${addr})`;
        }
        pegout = C.hexToBytes(OT.scriptOf(cp(), addr));
        dust = BigInt(await dustFor(chainNow, addr));
        if (!all && toSats(amt) < dust) throw new Error(`Too little: at least ${MW.amount(dust)} ${unit} (dust limit for this address).`);
      }
      const p = MW.plan(chainNow, { pegout, amount: all ? 0n : toSats(amt), all, rate });
      if (pegout && p.amount < dust) throw new Error(`Too little after the fee: at least ${MW.amount(dust)} ${unit} (dust limit for this address).`);
      const ok = await confirmCard(box, `${all ? 'All: ' : ''}Send ${MW.amount(p.amount)} ${unit} to ${whom}?`,
        [['Chain', name], ['From', 'your MWEB coins'], ['Kind', pegout ? 'Peg-out (MWEB → normal address)' : 'MWEB → MWEB'], ['Amount', `${MW.amount(p.amount)} ${unit}`],
          ['Fee', `${MW.amount(p.fee)} ${unit} (${String(rate)} sat/vByte × (100 per MWEB weight${pegout ? ' + the peg-out output' : ''}))`],
          ['Total', `${MW.amount(p.amount + p.fee)} ${unit}`], ['Change', p.change > 0n ? `${MW.amount(p.change)} ${unit} back to your MWEB` : 'none'],
          ['Arrives', pegout ? 'in the next block, spendable there after 6 blocks' : 'with the next block']],
        'Send', mainnet ? `REAL MONEY on ${name}. A payment cannot be undone – check the address carefully.` : '');
      if (!ok) { msg(box, 'Cancelled.', 'muted'); return; }
      msg(box, 'Building the MWEB transaction (range proofs, signatures) …', 'wait');
      const r = await MW.send(chainNow, { to, pegout, p });
      msg(box, '', 'muted');
      toast(`Sent: ${MW.amount(p.amount)} ${unit} (${String(r.txid).slice(0, 12)}…) – arrives with the next block.`);
      $('#mto').value = ''; $('#mtom').textContent = ''; if (all) $('#mall').click(); else $('#mam').value = '';
    } catch (e) { msg(box, e.message); toast(e.message, 'err'); } finally { busyNow = false; busy($('#msend'), false); }
  };
}

let histRows = null, histNote = '';
// Art eines Eintrags: aeltere Eintraege im Konto-Log tragen noch die deutschen Namen
const KINDS = { Senden: 'Sent', 'Inschrift senden': 'Inscription sent', 'App-Senden': 'Sent by app', Schluessel: 'Messenger key', Nachricht: 'Message', Startguthaben: 'Starter coins', erhalten: 'Received' };
const kindText = (k) => KINDS[k] || String(k ?? '').replace(/ beansprucht$/, ' claimed');


// ------------------------------------------------------------------ D: Apps (auch fuer Gaeste) – Suche/Filter/Zuletzt · Karten · Details
let appsCache = null;
let appFilter = 'all', appQuery = '', appSel = null;
async function loadApps() { if (!appsCache) appsCache = (await api('/api/apps')).apps || []; return appsCache; }
const appKey = (a) => String(a.card || a.url || a.name);
const openUrl = (a) => esc(a.url || `/app/?id=${a.card}`);
// Bild einer App (cover fuer Karten, icon fuer kleine Stellen; vom Admin aus der App-Karte), sonst die Initialen
const art = (a, want) => { const src = want === 'cover' ? a.cover || a.icon : a.icon || a.cover; return src ? `<div class="ph img"><img src="${esc(src)}" alt="" loading="lazy"></div>` : `<div class="ph">${esc(initials(a))}</div>`; };
const initials = (a) => String(a.name || '?').replace(/[^\p{L}\p{N}]+/gu, ' ').trim().split(' ').map((w) => w[0]).join('').slice(0, 2).toUpperCase() || '?';
// zuletzt geoeffnet: nur in diesem Browser gemerkt
function recent(k) { const l = store.get('arcade-recent-apps', []).filter((x) => x !== k); l.unshift(k); store.set('arcade-recent-apps', l.slice(0, 5)); }

async function appsArea() {
  layout('apps', ['Recent', 'Apps', 'Details'], 'M');
  // wie Monitor (2026-12-15): Suche + Filter im Kopf der Mitte, Apps als Leisten (Bild links, Text rechts);
  // rechts oben Details, darunter Zuletzt + Hinweis
  // 2026-12-16: unter den Details Zuletzt, Messringe und die Macher (klick = Suche), die Macher wachsen bis unten
  P.L.innerHTML = `${me ? '<div class="box"><h2>Your apps</h2><p class="muted small">Put a game or app on Kotia, Litecoin Testnet or Bitcoin Testnet – on one of your IPs.</p><div class="row"><button type="button" class="alt" id="uppub">Publish an app</button></div></div>' : ''}
    <div class="box"><h2>Recently opened</h2><div id="recent"><p class="muted small">Loading …</p></div></div>
    <div class="box"><h2>This arcade <span class="hx">wallet only with consent</span></h2><div class="gauges" id="gg"></div></div>
    <div class="box fill"><h2>Makers <span class="hx">click = search</span></h2><div class="mbars" id="mk"></div></div>`;
  P.M.innerHTML = `<div class="box"><div class="bhead"><h2>Apps</h2>
      <input id="aq" type="search" placeholder="Name or description" value="${esc(appQuery)}" aria-label="Search apps">
      <div class="chips" id="af"><button type="button" data-f="all">All</button><button type="button" data-f="wallet">With wallet</button><button type="button" data-f="box">On the box</button></div></div>
      <div id="applist"><p class="muted">Loading …</p></div></div>`;
  P.R.innerHTML = '<div class="box" id="appinfo"><h2>Details</h2><p class="muted">Pick an app.</p></div>';
  if ($('#uppub')) $('#uppub').onclick = async () => {
    U.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, acct: () => acct, chainParams: () => chainParams });
    try { await loadParams(); } catch (e) { return toast(e.message, 'err'); }
    showPanel('R');
    U.draw(P.R);
  };
  let apps, given = {};
  try { apps = await loadApps(); } catch (e) { $('#applist').innerHTML = `<p class="msg err">${esc(e.message)}</p>`; return; }
  if (me && acct) given = grants.get();
  ticker();
  { const wal = apps.filter((a) => a.wallet).length, box = apps.filter((a) => !a.card).length;
    $('#gg').innerHTML = gauge('Apps', 'switched on', apps.length, apps.length) + gauge('Inscribed', 'on the chain', apps.length - box, apps.length)
      + gauge('Wallet', 'may ask', wal, apps.length, true) + gauge('On the box', 'runs here', box, apps.length);
    $('#mk').innerHTML = makerBars(apps, true); setBars($('#mk'));
    $('#mk').querySelectorAll('.mbar').forEach((b) => { b.onclick = () => { appQuery = b.dataset.q === 'this box' ? '' : b.dataset.q; $('#aq').value = appQuery; draw(); }; }); }
  stats([['Apps', String(apps.length), ''], ['With wallet', String(apps.filter((a) => a.wallet).length), ''], ['Shared by you', me ? String(Object.keys(given).length) : '–', '']]);
  const draw = () => {
    const q = appQuery.toLowerCase();
    const shown = apps.filter((a) => (appFilter === 'all' || (appFilter === 'wallet' ? a.wallet : !a.card))
      && (!q || `${a.name} ${a.about || ''} ${a.by || ''}`.toLowerCase().includes(q)));
    if (!apps.length) { $('#applist').innerHTML = '<div class="empty"><p>No app is switched on right now.</p><p class="muted">Check back later.</p></div>'; return; }
    if (!shown.length) { $('#applist').innerHTML = '<p class="muted">No app matches the search.</p>'; return; }
    $('#applist').innerHTML = `<div class="bars apps" data-keys>${shown.map((a) => `<button type="button" class="card appcard bar ${appSel === a ? 'on' : ''}" data-k="${esc(appKey(a))}">${art(a, 'cover')}
        <div class="ct"><div class="pn"><b>${esc(a.name)}</b><span class="meta">${a.version ? `v${esc(a.version)}` : ''}</span></div>
        <div class="tags"><span>${a.by ? esc(a.by) : 'this box'}</span><span>${a.card ? 'inscribed' : 'on the box'}</span>${a.wallet ? '<span class="w">wallet</span>' : ''}</div>
        <p class="desc">${esc(String(a.about || '').slice(0, 220)) || '<span class="muted">No description.</span>'}</p></div></button>`).join('')}</div>`;
    $('#applist').querySelectorAll('.appcard').forEach((c) => {
      const a = apps.find((x) => appKey(x) === c.dataset.k);
      c.onclick = () => { info(a); if (matchMedia('(max-width:700px), (orientation:portrait)').matches) showPanel('R'); };
      c.ondblclick = () => { recent(appKey(a)); window.open(a.url || `/app/?id=${a.card}`, "_blank", "noopener"); };
      c.onkeydown = (e) => { if (e.key === 'Enter' && e.shiftKey) { e.preventDefault(); c.ondblclick(); } };
    });
  };
  const drawRecent = () => {
    const keys = store.get('arcade-recent-apps', []);
    const list = keys.map((k) => apps.find((a) => appKey(a) === k)).filter(Boolean);
    $('#recent').innerHTML = list.length
      ? `<div class="list">${list.map((a) => `<button type="button" class="li conv rec" data-k="${esc(appKey(a))}"><span><b>${esc(a.name)}</b></span><span class="tag">open</span></button>`).join('')}</div>`
      : '<p class="muted small">none yet · remembered only in this browser</p>';
    $('#recent').querySelectorAll('.rec').forEach((b) => { b.onclick = () => info(apps.find((a) => appKey(a) === b.dataset.k)); });
  };
  const info = (a) => {
    appSel = a;
    const k = a.card && given[a.card];
    $('#appinfo').innerHTML = `<div class="apphead"><h2>${esc(a.name)}</h2>${a.version ? `<span class="muted small">v${esc(a.version)}</span>` : ''}</div>
      <div class="appart">${a.cover || a.icon ? `<img src="${esc(a.cover || a.icon)}" alt="">` : `<span>${esc(initials(a))}</span>`}</div>
      <div class="facts dfacts"><span>Maker</span><b>${a.by ? esc(a.by) : 'this box'}</b><span>Version</span><b>${a.version ? `v${esc(a.version)}` : '–'}</b>
        <span>Runs</span><b>${a.card ? `inscribed · ${esc(a.chain || HN)}` : 'here on the box'}</b><span>Wallet</span><b>${a.wallet ? 'asks for consent' : 'not needed'}</b></div>
      <p class="about">${esc(String(a.about || '').slice(0, 600)) || '<span class="muted">No description.</span>'}</p>
      <div class="row"><a class="btn wide" id="openapp" href="${openUrl(a)}" target="_blank" rel="noopener">Open</a></div>
      ${me && a.card ? `<div class="kv access"><b>Wallet</b><span>${k ? `This app sees your wallet <span class="tag ok">yes</span> <button type="button" class="link" id="revoke">revoke</button>` : `This app sees your wallet <span class="tag">no</span>${a.wallet ? '<br><span class="muted small">It asks for it when you open it.</span>' : ''}`}</span></div>`
        : ''}${canRing(a) ? `<div class="kv access"><b>Ringing</b><span>People in your address book can ring you from this app <span class="tag ${ringing.get()[a.card] ? 'ok' : ''}">${ringing.get()[a.card] ? 'yes' : 'no'}</span> <button type="button" class="link" id="ringsw">${ringing.get()[a.card] ? 'switch off' : 'switch on'}</button><br><span class="muted small">Only while this tab is open and unlocked. Works in apps that can ring.</span></span></div>` : ''}`;
    $('#openapp').onclick = () => recent(appKey(a));
    if ($('#ringsw')) $('#ringsw').onclick = () => {
      const g = { ...ringing.get() }, now = !g[a.card];
      if (now) g[a.card] = Math.floor(Date.now() / 1000); else delete g[a.card];
      ringing.set(g); ringSync(); info(a);
      // eine Meldung des Geraets, wenn der Tab im Hintergrund ist: nur mit dessen Erlaubnis
      if (now && 'Notification' in window && Notification.permission === 'default') Notification.requestPermission().catch(() => {});
      toast(now ? `People in your address book can ring you from ${a.name}.` : `${a.name} no longer rings.`);
    };
    if ($('#revoke')) $('#revoke').onclick = async () => {
      try { await api(`/api/access/${a.card}`, { wallet: false }); delete given[a.card]; grants.set({ ...given }); toast(`${a.name} no longer sees your wallet.`); stat(2, String(Object.keys(given).length)); info(a); } catch (e) { toast(e.message, 'err'); }
    };
    $('#applist').querySelectorAll('.appcard').forEach((c) => c.classList.toggle('on', c.dataset.k === appKey(a)));
  };
  $('#aq').oninput = () => { appQuery = $('#aq').value; draw(); };
  $('#af').querySelectorAll('button').forEach((b) => {
    b.classList.toggle('on', b.dataset.f === appFilter);
    b.onclick = () => { appFilter = b.dataset.f; $('#af').querySelectorAll('button').forEach((x) => x.classList.toggle('on', x === b)); draw(); };
  });
  draw();
  drawRecent();
  if (apps.length) info(apps.find((a) => appSel && appKey(a) === appKey(appSel)) || apps[0]);
}

// ------------------------------------------------------------------ E: Arcade – Konto · Freigaben + Diese Arcade · Sicherheit
async function arcadeArea() {
  layout('arcade', ['Account', 'Access', 'Security'], 'M');
  const held = isArc() ? me.arc?.tag && `@${me.arc.tag}` : me.held;
  P.L.innerHTML = `<div class="box"><h2>Account</h2>
      <div class="kv"><b>Layer</b><span>${isArc() ? 'Arcade' : 'Kotia'} <span class="muted small">– to change it, reload the page and pick the other one when you unlock</span></span>
      <b>Name</b><span>${isArc() ? (held ? `${esc(held)} <span class="tag ok">your @name</span>` : `${esc(myName())} <span class="tag">no @name yet</span>`) : held ? `${esc(held)} <span class="tag ok">your IP</span>` : `${esc(me.guest)} <span class="tag">no IP yet</span>`}</span>
      <b>Address</b><span class="mono small brk">${esc(isArc() ? me.arc?.address || '…' : me.address)}</span>
      <b>Sign-in</b><span>your 12 words</span>
      <b>Sign-in key</b><span class="mono small brk">${esc(me.pubkey.slice(0, 16))}…</span>
      <b>Messages</b><span>${held ? `to ${esc(held)}` : isArc() ? 'to your address, or claim an @name' : 'only with an IP'}</span></div>
      <p class="muted small">Your account is your 12 words. They stay in this browser, locked with the password of this tab; the box keeps nothing about you. At other arcades and on other devices you sign in with the same 12 words.</p></div>`;
  P.M.innerHTML = `<div class="box" id="accbox"><h2>Wallet access</h2><p class="muted">Apps you show your wallet to (address, balance, inscriptions). Sending still asks every time.</p><div id="acc"><p class="muted">Loading …</p></div></div>
    <div class="box"><h2>This arcade</h2>
      <div class="kv"><b>Address</b><span class="mono">${esc(location.host)}</span>
      <b>System</b><span>monOS</span>
      <b>Network</b><span>${layerName()} · runs on this arcade, every block checked here</span>
      <b>Apps</b><span id="arcapps">…</span></div></div>`;
  P.R.innerHTML = `<div class="box" id="keepbox"><h2>This device</h2><p class="muted" id="keeptxt">…</p>
      <div class="row"><button type="button" class="alt" id="keepgo">…</button></div></div>
    <div class="box" id="wordsbox"><h2>Your 12 words</h2><p class="muted">Only after the password of this tab, and only here in the browser. Make sure nobody is watching.</p>
      <div class="row"><button type="button" class="alt" id="showw">Show your 12 words</button></div></div>
    <div class="box"><h2>Sign out</h2><p class="muted">Ends the session on the box and deletes your locked words from this browser (also “remembered” ones).</p><div class="row"><button type="button" class="alt" id="out">Sign out</button></div></div>`;
  stats([['Sign-in', '12 words', ''], ['Name', held ? (isArc() ? 'your @name' : 'your IP') : 'open', ''], ['Access', '…', '']]);
  $('#out').onclick = logout;
  keepBox();
  $('#showw').onclick = showWords;
  loadApps().then((a) => { if ($('#arcapps')) $('#arcapps').textContent = `${a.length} enabled`; ticker(); }).catch(() => {});
  access();
}

// "12 Woerter anzeigen" nur nach dem Passwort (auch wenn das Konto schon entsperrt ist)
async function showWords() {
  const box = $('#wordsbox');
  const pw = await askPassword(box, 'Password to show your 12 words:');
  if (!pw) return;
  try {
    msg(box, 'Opening …', 'wait');
    let words;
    try { words = await C.arcadeOpen(sealed.tab(), pw); } catch { throw new Error('The password is wrong.'); }
    msg(box, '', 'muted');
    box.querySelector('.shown')?.remove();
    const d = document.createElement('div');
    d.className = 'shown warnbox';
    d.innerHTML = `<div class="words">${words.split(' ').map((x) => `<span>${esc(x)}</span>`).join('')}</div><div class="row"><button type="button" class="alt" id="hidew">Hide again</button></div>`;
    box.appendChild(d);
    const hide = () => d.remove();
    $('#hidew').onclick = hide;
    setTimeout(hide, 120000);   // spaetestens nach 2 Minuten wieder weg
  } catch (e) { msg(box, e.message); }
}

// "Auf diesem Geraet merken": der versiegelte Block dieses Tabs zusaetzlich in IndexedDB, oder wieder weg
async function keepBox() {
  const kept = !!(await sealed.kept());
  if (!$('#keepbox')) return;
  $('#keeptxt').textContent = kept
    ? 'Your words are remembered here, locked with your password: after closing the tab, the password opens them again.'
    : 'Your words are only in this tab. Remembering keeps them here locked with your password after the tab is closed – anyone at this device can then try passwords against them.';
  $('#keepgo').textContent = kept ? 'Forget on this device' : 'Remember on this device';
  $('#keepgo').onclick = async () => {
    const b = sealed.tab();
    if (kept) await idb('readwrite', (st) => st.delete(SEAL)); else if (b) await sealed.keep(b);
    toast(kept ? 'Forgotten on this device.' : 'Remembered on this device (locked with your password).');
    keepBox();
  };
}

async function access() {
  const el = $('#acc');
  let given, apps = [];
  given = grants.get();
  try { apps = await loadApps(); } catch { /* Namen fehlen dann */ }
  const cards = Object.keys(given);
  stat(2, String(cards.length));
  if (!cards.length) { el.innerHTML = '<div class="empty"><p class="muted">No app sees your wallet. If an app asks for it, you decide when you open it.</p></div>'; return; }
  el.innerHTML = `<div class="list">${cards.map((c) => {
    const a = apps.find((x) => x.card === c);
    return `<div class="li"><div><b>${esc(a ? a.name : `App ${c.slice(0, 12)}…`)}</b>${a ? '' : ' <span class="tag">no longer offered</span>'}<div class="muted small">allowed on ${esc(new Date(given[c] * 1000).toLocaleString('en-US'))}</div></div>
      <button type="button" class="alt rv" data-c="${esc(c)}">Revoke</button></div>`;
  }).join('')}</div>`;
  el.querySelectorAll('.rv').forEach((b) => {
    b.onclick = async () => {
      busy(b, true);
      try { await api(`/api/access/${b.dataset.c}`, { wallet: false }); const g = grants.get(); delete g[b.dataset.c]; grants.set(g); toast('Access revoked.'); access(); } catch (e) { msg($('#accbox'), e.message); busy(b, false); }
    };
  });
}

async function logout() {
  await api('/api/logout', {}).catch(() => {});
  await sealed.forget();
  acct = null; me = null; forgetWallet(); ringSync(); N.close(); forgetKeys(); inbox = emptyInbox();
  sentMem.length = 0; unread = 0; conv = null; unseen.clear(); A?.reset();
  try { window.history.replaceState(null, '', location.pathname); } catch { /* egal */ }
  toast('Signed out.');
  start();
}

// Angemeldet heisst jetzt immer entsperrt (Plan 2026-12-16): gesperrt ist die ganze Seite (lockPane)
async function unlock(box) {
  if (acct) return true;
  msg(box, 'Locked – please unlock the page first.');
  boot();
  return false;
}





// ------------------------------------------------------------------ MoonBrix auf Kotia (Plan S4, Spec /state/log/moonbrix-spec.md)
// Die Seite kodiert jeden Befehl selbst (moonbrix.js), die Box baut nur die unsignierte Kotia-Transaktion dazu
// (/api/mbtx). Vor dem Signieren prueft die Seite: alle Eingaenge vom Konto, die OP_RETURN-Ausgaben tragen genau diese
// Bytes, sonst nur das Ziel, die Zahlungen und Wechselgeld ans Konto. Gesendet wird ueber /api/chainsend.
const mb = (method, params = [], net) => api('/api/mb', net ? { method, params, net } : { method, params }).then((r) => r.result);
let mine = null;   // mb_owner des Kontos: {shown, tlds, ips, wallets}
// /api/me merkt sich "kein Name" bis zu einer Minute: was die Seite schon von der Kette weiss, bleibt so lange stehen
const keepName = (m) => { if (m && !m.held && me && m.address === me.address && mine?.shown) m.held = mine.shown; return m; };
async function loadMine() { if (!me) return null; try { mine = await mb('mb_owner', [me.address]); } catch { mine = null; } return mine; }
const nameOf = (x) => `${x.name || x.ip}.${x.tld}`;
/** "home.moon" / "10.0.0.1.moon" -> {who, tld}; sonst null (eine Adresse hat keinen Punkt) */
function splitName(s) {
  const t = String(s || '').trim().toLowerCase();
  const i = t.lastIndexOf('.');
  return i > 0 && i < t.length - 1 ? { who: t.slice(0, i), tld: t.slice(i + 1) } : null;
}
const isIp = (s) => /^\d{1,3}(\.\d{1,3}){3}$/.test(s);
const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';
/** Kotia-P2PKH-Adresse -> Skript (hex); wirft bei falscher Pruefsumme oder fremder Version */
function p2pkhScript(addr) {
  let n = 0n;
  for (const ch of String(addr)) { const v = B58.indexOf(ch); if (v < 0) throw new Error(`${addr} is not a Kotia address`); n = n * 58n + BigInt(v); }
  const bytes = [];
  while (n > 0n) { bytes.unshift(Number(n & 0xffn)); n >>= 8n; }
  for (const ch of String(addr)) { if (ch !== '1') break; bytes.unshift(0); }
  const b = Uint8Array.from(bytes);
  if (b.length !== 25 || b[0] !== HOME.pkh) throw new Error(`${addr} is not a Kotia address`);
  const sum = C.sha256(C.sha256(b.subarray(0, 21)));
  if (sum.subarray(0, 4).some((x, i) => x !== b[21 + i])) throw new Error(`${addr}: wrong checksum`);
  return `76a914${C.bytesToHex(b.subarray(1, 21))}88ac`;
}
const ownScript = () => `76a914${C.bytesToHex(C.hash160(C.hexToBytes(acct.pub)))}88ac`;
/** name.tld oder Adresse -> Kotia-Adresse (IP-Besitzer, /api/payto) */
async function kotAddress(to) {
  const t = String(to || '').trim();
  if (!t) throw new Error('Please enter a name.tld or a Kotia address.');
  if (!splitName(t)) { p2pkhScript(t); return t; }
  const r = await api(`/api/payto?chain=${ACC}&to=${encodeURIComponent(t)}`);
  if (r.error) throw new Error(r.error);
  return r.address;
}

function mbCheck(offer, payload, pay) {
  const tx = offer.tx, own = ownScript();
  if (tx.chain !== ACC) throw new Error('The offer is not on Kotia – nothing signed.');
  if (tx.inputs.some((i) => i.script !== own)) throw new Error('An input is not from your account – nothing signed.');
  const ret = tx.outputs.filter((o) => o.script.startsWith('6a'));
  if (ret.some((o) => o.value !== 0) || !MB.carries(ret.map((o) => o.script), payload)) throw new Error('The offer does not carry exactly your command – nothing signed.');
  const rest = tx.outputs.filter((o) => !o.script.startsWith('6a') && o.script !== own);
  // eine Zahlung an die eigene Adresse (z. B. der Protokoll-Besitzer claimt eine TLD, Gebuehrenadresse = Konto) ist
  // von Wechselgeld nicht zu unterscheiden: MoonBrix zaehlt alle Ausgaben an die Adresse (rules.rs paid) -> die eigenen
  // Ausgaben muessen zusammen mindestens den Betrag tragen
  const toSelf = pay.filter((p) => p2pkhScript(p.to) === own).reduce((a, p) => a + p.value, 0);
  if (toSelf && tx.outputs.filter((o) => o.script === own).reduce((a, o) => a + o.value, 0) < toSelf) throw new Error('The offer does not pay the fee to your own address – nothing signed.');
  // sonst geht nichts an andere: wen der Befehl meint, steht in ihm selbst (Nutzer 2026-12-25)
  const want = pay.filter((p) => p2pkhScript(p.to) !== own).map((p) => [p2pkhScript(p.to), p.value]);
  if (rest.length !== want.length || rest.some((o, i) => o.script !== want[i][0] || o.value !== want[i][1])) throw new Error('The offer pays someone else – nothing signed.');
}

/** Einen MoonBrix-Befehl auf Kotia senden: bauen (Gebuehr in zwei Durchlaeufen), pruefen, bestaetigen, signieren, senden */
// parent: eigene unbestaetigte Transaktion, deren Wechselgeld diese ausgibt (steht im Block danach); ask false: der
// Nutzer hat diesen Schritt schon mit dem vorigen bestaetigt (Name-Claim, Nutzer 2026-12-19)
async function mbSend(box, c, { pay = [], what = 'Send?', lines = [], parent = '', ask = true } = {}) {
  if (!await unlock(box)) return null;
  if (c.to && c.to === ownScript()) throw new Error('This is your own address.');
  const payload = MB.encode(c), ph = MB.hex(payload);
  msg(box, 'Building the transaction …', 'wait');
  const h = await api(`/api/feehint?chain=${ACC}`).catch(() => ({}));
  const rate = h.min || 10;
  let fee = 0, offer, hex;
  for (let n = 0; n < 5; n++) {
    offer = await api('/api/mbtx', { payload: ph, pay, fee, ...(parent ? { parent } : {}) });
    mbCheck(offer, payload, pay);
    hex = C.signTx(offer.tx, acct);
    const want = Math.ceil((hex.length / 2) * rate) + 1;
    if (fee >= want) break;
    fee = want;
  }
  msg(box, '', 'muted');
  const own = ownScript();
  const spent = offer.tx.inputs.reduce((a, i) => a + i.amount, 0) - offer.tx.outputs.filter((o) => o.script === own).reduce((a, o) => a + o.value, 0);
  const rows = [...lines, ['Size', `${hex.length / 2} bytes`], ['Fee', `${pep(offer.tx.fee)} ${HU}`], ['Total', `${pep(spent)} ${HU}`]];
  if (ask && !await confirmCard(box, what, rows, 'Send', 'REAL MONEY on Kotia. What is written on the chain stays there.')) { msg(box, 'Cancelled.', 'muted'); return null; }
  const r = await api('/api/chainsend', { offer: offer.offer, hex });
  mine = null;
  return r;
}

// ------------------------------------------------------------------ Namen: TLDs und IPs (ersetzen die @names)
// Der gezeigte Name eines Kontos = die IP, die es am laengsten haelt ("Ab Besitz", Nutzer 2026-12-19), als name.tld.
// Nachrichten gehen nur an IPs: ohne IP bekommt ein Konto keine (F1).
// Kotia-Faucet (Nutzer 2026-12-22): 0,1 KOT je Claim, Konto und Netz (IP) warten danach 24 h; Betrag, Sperre und
// Auffuellen entscheidet das Faucet-Programm der Box, die Seite zeigt nur seinen Stand
let faucetTimer = 0, faucetBusy = false;
const inTime = (s) => { const m = Math.max(1, Math.ceil(s / 60)); return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`; };
async function faucetBox() {
  const el = $('#faucet');
  clearTimeout(faucetTimer);
  if (!el) return;
  if (!me || curChain !== ACC) { el.innerHTML = ''; return; }
  if (faucetBusy) return;
  let f;
  try { f = await api('/api/faucet'); if (f.error) throw new Error(f.error); } catch (e) { f = { off: e.message }; }
  if (!el.isConnected || curChain !== ACC || faucetBusy) return;
  faucetDraw(el, f);
  faucetTimer = setTimeout(faucetBox, 60000);
}
function faucetDraw(el, f) {
  if (f.off) { el.innerHTML = `<div class="box"><h2>Faucet <span class="hx">${esc(HN)}</span></h2><p class="msg err">${esc(f.off)}</p></div>`; return; }
  const known = f.balance != null, wait = f.wait_until ? f.wait_until - f.now : 0;
  const empty = known && f.balance < f.claim + 1e4;
  const next = `${inTime(f.next_fill - f.now)} (0:00 UTC)`;
  const note = wait > 0 ? `Next claim in ${inTime(wait)}. One claim every 24 hours per account and per internet connection.`
    : empty ? `The faucet is empty. Next refill in ${next}.`
      : `Free ${HU} for your ${HN} address, once every 24 hours per account and per internet connection.`;
  el.innerHTML = `<div class="box" id="faucetbox"><h2>Faucet <span class="hx">${esc(HN)}</span></h2>
    <p class="big">${known ? pep(f.balance) : '–'} <span class="unit">${esc(HU)}</span></p>
    <p class="muted">in the faucet${known && f.balance < f.low ? ` · +${pep(f.fill)} ${esc(HU)} in ${next}` : ''}</p>
    ${known ? `<progress max="${f.low}" value="${Math.min(f.balance, f.low)}" aria-label="Fill level"></progress>` : `<p class="msg wait">The ${esc(HN)} node does not answer right now.</p>`}
    <p class="muted small">${esc(note)}</p>
    <div class="row"><button type="button" id="fclaim" ${wait > 0 || empty || !known ? 'disabled' : ''}>Claim ${pep(f.claim)} ${esc(HU)}</button></div></div>`;
  $('#fclaim').onclick = async (e) => {
    const box = $('#faucetbox');
    faucetBusy = true; e.target.disabled = true;
    let r;
    try { r = await api('/api/faucet', {}); } catch (x) { r = { error: x.message }; }
    faucetBusy = false;
    if (r.txid) { toast(`${pep(r.amount)} ${HU} are on their way to you.`); loadWallets(); if ($('#coins')) loadCoins(); return faucetBox(); }
    if (r.code === 'cooldown') { toast('No coins this time: this account or your internet connection has already claimed in the last 24 hours.', 'err'); return faucetBox(); }
    if (box.isConnected) { msg(box, r.code === 'empty' ? 'The faucet is empty right now.' : r.error || 'That did not work.'); e.target.disabled = false; }
  };
}
/** Ein Name-Claim ist gesendet oder steht im Block (mbtools.js): Kopf, Names-Box und Reiter neu */
async function namedNow() {
  if (!me) return;
  if (isArc()) { if (area() === 'wallet') MT.namesRefresh(); return; }
  const m = await loadMine();
  if (me && m?.shown && me.held !== m.shown) { me.held = m.shown; head(); }
  if (area() !== 'wallet') return;
  namesBox(); firstSteps(); MT.namesRefresh();
}
let namesTurn = 0;
async function namesBox() {
  const el = $('#names'), turn = ++namesTurn;
  if (!el) return;
  if (me && isArc()) return A.nameBox();
  if (!me) { el.innerHTML = ''; return; }
  // gesperrt oder andere Kette: sichtbar sagen, wo es weitergeht (Nutzer 2026-12-19 sah die Aktivierung nicht)
  if (curChain !== ACC) { el.innerHTML = `<div class="box"><h2>Names · MoonBrix</h2><p class="muted">Names, messages, apps and the MoonBrix activation live on ${esc(HN)}: pick <b>${esc(HN)}</b> under Chain above.</p></div>`; return; }
  if (!accOpen() && acct) { el.innerHTML = '<div class="box"><h2>Names · MoonBrix</h2><p class="muted">Loading …</p></div>'; return; }   // offen, die Guthaben kommen gleich (loadWallets)
  if (!accOpen()) { el.innerHTML = `<div class="box"><h2>Names · MoonBrix</h2><p class="muted">Unlock your wallet above (password of this tab) – then your names, the IP claim and, while ${esc(HN)} is not activated yet, “Activate MoonBrix” show here.</p></div>`; return; }
  const m = await loadMine();
  if (turn !== namesTurn || !$('#names')) return;
  if (!m) { el.innerHTML = '<div class="box"><h2>Names</h2><p class="muted">MoonBrix is not readable right now.</p></div>'; return; }
  const ips = m.ips || [], tlds = m.tlds || [], coming = MT.claiming(ACC);
  const st = await mb('mb_status').catch(() => null);
  // Auffrischen im Hintergrund: eine offene Karte bleibt stehen, ein halb eingetippter Name auch (Nutzer 2026-12-24)
  if (turn !== namesTurn || !$('#names') || el.querySelector('.ask')) return;
  const typed = coming ? null : $('#ipc');
  const keep = typed && { v: typed.value, on: document.activeElement === typed, at: typed.selectionStart };
  el.innerHTML = `<div class="box" id="namebox"><h2>Names <span class="hx">MoonBrix · ${esc(HN)}</span></h2>
    ${m.shown ? `<p class="name">${esc(m.shown)}</p><p class="muted small">Your shown name: the IP you have held the longest. Others pay and write to it.</p>`
      : '<p class="muted">No IP yet. With an IP you get a name others can pay and write to – messages go only to IPs.</p>'}
    ${ips.length ? `<div class="list">${ips.map((x, i) => `<div class="li"><span><b>${esc(nameOf(x))}</b>${x.name ? `<span class="muted small">${esc(x.ip)}.${esc(x.tld)}</span>` : ''}</span>
      <span class="row tight"><button type="button" class="link" data-n="${i}">Name</button><button type="button" class="link" data-g="${i}">Give</button></span></div>`).join('')}</div>` : ''}
    ${tlds.length ? `<p class="muted small">Your TLDs: ${tlds.map((t) => `<b>.${esc(t)}</b>`).join(' ')}</p>` : ''}
    <label for="ipc">Get a name</label><div class="inrow"><input id="ipc" autocapitalize="none" spellcheck="false" placeholder="your name"><span class="muted">.${MT.PUBLIC_TLD}</span><button type="button" class="alt sm" id="ipgo">Get</button></div>
    <p class="msg ${coming ? 'wait' : 'muted'} small" id="ipm">${coming ? esc(MT.claimText(coming)) : ''}</p>
    <p class="small"><button type="button" class="link" id="mbopen">More: TLDs, tokens, files, apps → MoonBrix tab</button></p>
    <div id="proofs"></div></div>`;
  const box = $('#namebox');

  $('#mbopen').onclick = openMbTab;
  let t = null;
  $('#ipc').oninput = () => {
    clearTimeout(t);
    const v = $('#ipc').value.trim().toLowerCase(), out = $('#ipm');
    if (!v) { out.textContent = ''; return; }
    if (!/^[a-z0-9_-]{1,32}$/.test(v)) { out.className = 'msg err small'; out.textContent = '1–32 of a–z, 0–9, - and _'; return; }
    t = setTimeout(async () => {
      try {
        const [tl, ip] = await Promise.all([mb('mb_tld', [MT.PUBLIC_TLD]), mb('mb_ip', [MT.PUBLIC_TLD, v])]);
        out.className = `msg ${!tl || ip ? 'err' : 'ok'} small`;
        out.textContent = !tl ? `.${MT.PUBLIC_TLD} does not exist yet – claim it first (MoonBrix tab → TLDs)` : ip ? `${v}.${MT.PUBLIC_TLD} is taken` : `${v}.${MT.PUBLIC_TLD} is free ✓`;
      } catch (e) { out.className = 'msg err small'; out.textContent = e.message; }
    }, 350);
  };
  if (keep?.v) { $('#ipc').value = keep.v; $('#ipc').oninput(); }
  if (keep?.on) { $('#ipc').focus({ preventScroll: true }); $('#ipc').setSelectionRange(keep.at, keep.at); }
  $('#ipgo').onclick = () => MT.claimName(box, $('#ipc').value, ACC).catch((e) => msg(box, e.message));
  el.querySelectorAll('[data-n]').forEach((b) => { b.onclick = () => ipNameAsk(box, ips[Number(b.dataset.n)]); });
  el.querySelectorAll('[data-g]').forEach((b) => { b.onclick = () => ipGiveAsk(box, ips[Number(b.dataset.g)]); });
  proofsBox();
}

// ------------------------------------------------------------------ MoonBrix aktivieren (Befehl 0) / Gebuehren (1)
// Nutzer 2026-12-19: Werkzeug auf der Website, nur fuer Kotia. Gesendet wird nur auf Klick (der Nutzer schickt jede
// Aktivierung selbst). Text, Genesis-Blockhash und der Verweis auf "Mono was here" sind fest (Spec 4); wer zuerst
// aktiviert, ist Protokoll-Besitzer. Preise in KOT (Spec: 1-3 Zeichen 10.000, 4: 1.000, 5-6: 100, ab 7: 10).
const KOT_GENESIS = '000008e4586479cd9dc5832b262414a60f152381e371cf7940ffe9f5aa4b80a0';
const MONO_TXID = '21a47040f5b7410a93d76c6c877da8725678c50c434344d22b5d1357ec88fd2f';
const KOT_PRICES = [[1, 10000e8], [4, 1000e8], [5, 100e8], [7, 10e8]];
const priceLines = (p, u = HU) => p.map(([l, v], i) => [i + 1 < p.length ? `${l}–${p[i + 1][0] - 1} characters` : `from ${l} characters`, `${pep(v)} ${u}`]);
function feeFields(fee, prices, u = HU) {
  return `<label for="mbfee">Fee address (TLD prices are paid here)</label><input id="mbfee" spellcheck="false" value="${esc(fee)}">
    <label for="mbpr">Prices: one line each, “from length: price in ${u}”</label>
    <textarea id="mbpr" rows="4" spellcheck="false">${esc(prices.map(([l, v]) => `${l}: ${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')}`).join('\n'))}</textarea>`;
}
/** Die echte Staubgrenze fuer `addr` auf `chain` (/api/dust, Admin wallets::dust_of; Nutzer 2026-12-20) */
async function dustFor(chain, addr) {
  const r = await api(`/api/dust?chain=${encodeURIComponent(chain)}&address=${encodeURIComponent(addr)}`);
  if (r.error || !Number.isFinite(r.dust)) throw new Error(`Dust limit of ${addr} not readable${r.error ? `: ${r.error}` : ''}.`);
  return r.dust;
}
const fmtCoin = (v, unit) => `${(v / 1e8).toFixed(8).replace(/\.?0+$/, '')} ${unit}`;
/** Preise zwischen 0 und der Staubgrenze der Gebuehren-Adresse sperren (0 = frei bleibt erlaubt; Nutzer 2026-12-20) */
async function checkDust(chain, fee, prices, unit) {
  const dust = await dustFor(chain, fee);
  const bad = prices.find(([, v]) => v > 0 && v < dust);
  if (bad) throw new Error(`Price ${fmtCoin(bad[1], unit)} (from ${bad[0]} characters) is below the dust limit of the fee address ${fee}: ${fmtCoin(dust, unit)} (${dust} sat). Use 0 (free) or at least ${fmtCoin(dust, unit)}.`);
  return dust;
}
function readFees() {
  const fee = $('#mbfee').value.trim();
  if (!fee) throw new Error('The fee address is missing.');
  const prices = $('#mbpr').value.split('\n').map((x) => x.trim()).filter(Boolean).map((x) => {
    const m = /^(\d{1,3})\s*:\s*(\d+(?:\.\d{1,8})?)$/.exec(x);
    if (!m || Number(m[1]) < 1 || Number(m[1]) > 255) throw new Error(`Not a price line: “${x}” (e.g. 4: 1000)`);
    const [a, b = ''] = m[2].split('.');
    return [Number(m[1]), Number(BigInt(a) * 100000000n + BigInt((b + '00000000').slice(0, 8)))];
  });
  if (!prices.length || prices.some(([l], i) => i && l <= prices[i - 1][0])) throw new Error('Prices: at least one line, lengths rising.');
  return { fee, prices };
}
/** Oben im Wallet, unabhaengig von Kette und Entsperren (Nutzer 2026-12-19): solange Kotia nicht aktiviert ist */
/** MoonBrix aktivieren: nur fuer tbuuol.lwq sichtbar (Nutzer 2026-12-20, mbltc.js), seit 2026-12-21 nur solange die
 *  gewaehlte Kette noch nicht aktiviert ist */
let mblReady = false;
function ltcActCard() {
  if (isArc()) return;   // MoonBrix gehoert zur Kotia-Ebene
  if (!me) { const el = $('#mbltc'); if (el) el.innerHTML = ''; return; }
  if (!mblReady) {
    MBL.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, mb, loadMine, loadParams, dustFor, checkDust, chain: () => curChain, acct: () => acct, chainParams: () => chainParams });
    mblReady = true;
  }
  MBL.draw($('#mbltc')).catch(() => {});
}
/** Die TLD-Preise laufen nach einem Jahr ab (Nutzer 2026-12-25): kurz davor und danach die Karte zum Erneuern, nur fuer den Protokoll-Besitzer */
function renewCard() {
  const el = $('#mbrenew');
  if (!el || isArc()) return;
  if (!me) { el.innerHTML = ''; return; }
  mtSetup();
  // ausser auf Kotia ist die eigene Adresse erst entsperrt bekannt: bis dahin zaehlt der gezeigte Name, wie bei der Aktivierungskarte
  MT.renewCard(el, async () => (await loadMine())?.shown === MBL.OWNER_NAME).catch(() => {});
}
async function actCard() {
  const el = $('#mbact');
  if (!el || isArc()) return;
  if (!me) { el.innerHTML = ''; return; }
  let st;
  try { st = await mb('mb_status'); } catch (e) { el.innerHTML = `<div class="box"><h2>Activate MoonBrix</h2><p class="msg err">MoonBrix status not readable: ${esc(e.message)}</p></div>`; return; }
  if (!$('#mbact')) return;
  if (st && st.activation) { el.innerHTML = ''; return; }
  if ($('#actbox')) return;   // steht schon (Eingaben bleiben)
  activateBox(el);
}
function activateBox(el) {
  el.innerHTML = `<div class="box" id="actbox"><h2>Activate MoonBrix <span class="hx">${esc(HN)}</span></h2>
    <p class="muted">MoonBrix is not active on ${esc(HN)} yet. Until it is, no TLD, IP, message or app counts. There is exactly one activation per chain: the first valid one wins, its sender becomes the protocol owner (may change the fees later).</p>
    <div class="kv"><span>Text</span><b>MoonBrix on ${esc(HN)} activated</b><span>Genesis block</span><span class="mono brk">${KOT_GENESIS}</span><span>Points at</span><span class="mono brk">“Mono was here” ${MONO_TXID}</span><span>Sender</span><span class="mono brk">${esc(me.address)}</span></div>
    ${feeFields(me.address, KOT_PRICES)}
    <label for="mbmsg">Message (optional, stays forever)</label><input id="mbmsg" maxlength="200">
    <div class="row"><button type="button" id="actgo">Activate MoonBrix on ${esc(HN)}</button></div></div>`;
  const box = $('#actbox');
  $('#actgo').onclick = async () => {
    try {
      const { fee, prices } = readFees();
      await checkDust(ACC, fee, prices, HU);
      const message = $('#mbmsg').value;
      const c = { cmd: 'activate', text: `MoonBrix on ${HN} activated`, genesis: KOT_GENESIS, fee, prices, mono: MONO_TXID, message };
      const r = await mbSend(box, c, { what: `Activate MoonBrix on ${HN}?`, lines: [['Protocol owner', me.address], ['Fee address', fee], ...priceLines(prices), ...(message ? [['Message', message]] : [])] });
      if (r) toast('Activation sent – MoonBrix is active from the next block.');
    } catch (e) { msg(box, e.message); }
  };
}

function askLine(box, label, ph, ok, run) {
  box.querySelector('.ask')?.remove();
  const d = document.createElement('div');
  d.className = 'ask';
  d.innerHTML = `<label>${esc(label)}</label><input autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="${esc(ph)}">
    <div class="row"><button type="button">${esc(ok)}</button><button type="button" class="alt">Cancel</button></div>`;
  box.querySelector('h2').after(d);
  const i = d.querySelector('input');
  d.querySelector('.alt').onclick = () => d.remove();
  d.querySelector('button').onclick = async () => { const v = i.value.trim(); d.remove(); try { await run(v); } catch (e) { msg(box, e.message); } };
  i.focus();
}
function ipNameAsk(box, x) {
  askLine(box, `Name for ${x.ip}.${x.tld} (empty removes it)`, 'e.g. home', 'Set name', async (v) => {
    const r = await mbSend(box, { cmd: 'ipName', tld: x.tld, ip: x.ip, name: v.toLowerCase() }, { what: v ? `Name ${x.ip}.${x.tld} “${v}.${x.tld}”?` : `Remove the name of ${x.ip}.${x.tld}?` });
    if (r) toast('Done with the next block.');
  });
}
function ipGiveAsk(box, x) {
  askLine(box, `Give ${nameOf(x)} to (name.tld or Kotia address)`, 'name.tld or address', 'Next', async (v) => {
    const to = await kotAddress(v);
    const r = await mbSend(box, { cmd: 'ipGive', tld: x.tld, ip: x.ip, to: p2pkhScript(to) }, { what: `Give ${nameOf(x)} away?`,
      lines: [['To', v === to ? to : `${v} (${to})`], ['Goes along', 'its name, folders, files, apps and properties']] });
    if (r) toast(`${nameOf(x)} goes to ${v} with the next block.`);
  });
}

// ------------------------------------------------------------------ Wallet-Beweise (23): name.tld auf jeder Coin
// Je Kette signiert die eigene Adresse (SegWit, wo es geht, sonst Legacy), dass sie zum Kotia-Konto gehoert; so zahlen
// andere an name.tld auf jeder Coin (wallets.rs pay_to). Nie von selbst: nur auf "Link now", oeffentlich, mit Gebuehr.
function proofWanted() {
  const out = [];
  for (const c of chainParams?.chains || []) {
    if (c.chain === ACC || c.chain === 'arctest' || out.length >= 7) continue;   // ARCADE geht raus (S5)
    const type = W.typesOf(c).includes('native') ? 'native' : 'legacy';
    const k = W.keyFor(acct.words, c, type);
    out.push({ coin: c.chain, name: c.name, address: W.addressOf(c, type, k), priv: k.priv });
  }
  return out;
}
function proofsBox() {
  const el = $('#proofs');
  if (!el || !acct || !mine || !(mine.ips || []).length || !chainParams) { if (el) el.innerHTML = ''; return; }
  const want = proofWanted();
  const have = new Set(((mine.wallets && mine.wallets.proofs) || []).map((x) => `${x[0]} ${x[1]}`));
  const missing = want.filter((x) => !have.has(`${x.coin} ${x.address}`));
  if (!missing.length) { el.innerHTML = `<p class="muted small">Your addresses on ${want.length} other coins are linked to ${esc(mine.shown)} ✓</p>`; return; }
  el.innerHTML = `<p class="muted small">${missing.length} of your ${want.length} other coin addresses ${missing.length === 1 ? 'is' : 'are'} not linked to ${esc(mine.shown)}. Linked, others can pay you by name on every coin. Public, one small fee.</p>
    <div class="row"><button type="button" class="alt sm" id="prgo">Link now</button></div>`;
  $('#prgo').onclick = async () => {
    const box = $('#namebox');
    try {
      const sha = (b) => C.sha256(b);
      const proofs = want.map((x) => {
        const s = C.secp256k1.sign(MB.proofDigest(sha, MB.proofMessage(me.address, x.coin, x.address)), x.priv, { prehash: false, format: 'recovered' });
        return [x.coin, x.address, C.concatBytes(Uint8Array.of(31 + s[0]), s.subarray(1))];
      });
      const set = Math.max(Math.floor(Date.now() / 1000), ((mine.wallets && mine.wallets.set) || 0) + 1);
      const r = await mbSend(box, { cmd: 'wallets', set, proofs }, { what: `Link ${want.length} addresses to ${mine.shown}?`, lines: want.map((x) => [x.name, x.address]) });
      if (r) toast(`Linked – from the next block on, others can pay ${mine.shown} on every coin.`);
    } catch (e) { msg(box, e.message); }
  };
}

// ------------------------------------------------------------------ C: Nachrichten wie ein Messenger – auf MoonBrix (Befehl 22)
// Nachrichten gehen nur an IPs (F1). Verschluesselt an den Schluessel der IP (mb_msgkey: ihr Nachrichten-Schluessel,
// sonst der, den ihr Besitzer zuletzt beim Senden gezeigt hat = sein Konto-Schluessel); die Box sieht nie, was drinsteht.
// Der Browser oeffnet die Nachrichten an die eigenen IPs mit dem Konto-Schluessel. Gesendetes zeigt nur dieser Tab
// (eine Kopie auf der Chain gibt es bei MoonBrix nicht); nirgends gespeichert.
try { Object.keys(localStorage).filter((k) => k.startsWith('arcade-sent:') || k.startsWith('arcade-msgkey:')).forEach((k) => localStorage.removeItem(k)); } catch { /* egal */ }
function forgetKeys() { try { Object.keys(localStorage).filter((k) => k.startsWith('arcade-msgkey:') || k.startsWith('arcade-main:') || k.startsWith('arcade-addrs:')).forEach((k) => localStorage.removeItem(k)); } catch { /* egal */ } }
const sentMem = [];       // {to, text, txid}: gerade Gesendetes, nur in diesem Tab
const unseen = new Set();
const names = {};         // Adresse -> gezeigter Name (mb_owner), fuer "von"
let conv = null, convQuery = '', composeNew = false;

async function nameFor(addr) {
  if (!(addr in names)) { names[addr] = null; try { names[addr] = (await mb('mb_owner', [addr])).shown || null; } catch { /* spaeter */ } }
  return names[addr];
}
const whoOf = (addr) => names[addr] || `${String(addr).slice(0, 10)}…`;

function allMessages() {
  return [
    ...inbox.mine.map((x) => ({ in: true, txid: x.txid, who: whoOf(x.from), from: x.from, text: x.text, to: x.to, when: `Block ${x.h}`, sort: x.h })),
    ...[...inbox.wait.values()].filter((x) => x.text != null).map((x) => ({ in: true, txid: x.txid, who: whoOf(x.from), from: x.from, text: x.text, to: x.to, when: 'just now · waiting for the block', sort: Infinity })),
    ...sentMem.map((x) => ({ in: false, txid: x.txid, who: x.to, text: x.text, when: 'sent from this tab', sort: Infinity })),
  ].sort((a, b) => b.sort - a.sort);
}

async function msgsArea() {
  layout('msgs', ['Conversations', 'Chat', 'Contact'], conv ? 'M' : 'L');
  await loadMine();
  const ips = (mine && mine.ips) || [];
  P.L.innerHTML = `<div class="box"><h2>Conversations</h2>
      <input id="cq" type="search" placeholder="Search" value="${esc(convQuery)}" aria-label="Search conversations">
      <div class="row tight"><button type="button" class="alt wide" id="newc">+ New conversation</button></div>
      <div id="convs"><p class="muted">Searching …</p></div></div>`;
  P.M.innerHTML = `<div class="box chatbox"><h2 id="chath">Inbox</h2><div id="list" class="chat"><p class="muted">Looking for your messages …</p></div></div>
    <div class="box composer" id="msgbox">
      <div id="towrap"><label for="to">To</label><input id="to" autocapitalize="none" spellcheck="false" placeholder="name.tld or 10.0.0.1.tld"><p class="msg muted small" id="tom"></p></div>
      <label for="tx" class="sr">Message</label><textarea id="tx" rows="3" maxlength="7000" placeholder="Write a message …"></textarea>
      <div class="row"><button type="button" id="snd">Send</button><span class="muted small grow">Encrypted on the Kotia chain; only the owner of the IP can read it. Small fee in ${HU}.</span></div></div>`;
  P.R.innerHTML = `<div id="peer"></div>
    <div class="box"><h2>Messenger</h2>${ips.length ? `<p class="msg ok">People write to ${esc(mine.shown)}${ips.length > 1 ? ` and your other ${ips.length - 1} IP${ips.length > 2 ? 's' : ''}` : ''}.</p>
      <p class="muted small">Your reply address is in the text: write your name into the message if they should answer.</p>`
      : '<p class="muted">Messages go only to IPs. Claim an IP (Wallet → Names), then people can write to you.</p>'}<div id="mbkeys"></div></div>`;
  msgKeys(ips);
  $('#to').value = draft.to; $('#tx').value = draft.tx;
  $('#to').oninput = () => { draft.to = $('#to').value; checkMsgTo(); };
  $('#tx').oninput = () => { draft.tx = $('#tx').value; };
  $('#tx').onkeydown = (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $('#snd').click(); } };
  $('#cq').oninput = () => { convQuery = $('#cq').value; showList(); };
  $('#newc').onclick = () => { conv = null; composeNew = true; showList(); showPanel('M'); $('#to').value = draft.to = ''; $('#to').focus(); };
  $('#snd').onclick = async () => { busyNow = true; try { await sendNow(); } finally { busyNow = false; } };
  await pollMsgs(me, true);
}

/** "Turn on messages" nur, wo eine IP noch keinen Schluessel hat (z. B. geschenkt bekommen und nie etwas gesendet): Befehl 12 */
async function msgKeys(ips) {
  const l = await Promise.all(ips.map((x) => mb('mb_msgkey', [x.tld, x.ip]).then((k) => (k?.key ? null : x), () => null))), off = l.filter(Boolean), el = $('#mbkeys');
  if (!el || !off.length) return;
  el.innerHTML = off.map((x, i) => `<p class="muted small">Nobody can write to ${esc(nameOf(x))} yet: it has no key.</p><div class="row"><button type="button" class="alt" data-k="${i}">Turn on messages</button></div>`).join('');
  el.querySelectorAll('[data-k]').forEach((b) => {
    b.onclick = async () => {
      const x = off[Number(b.dataset.k)];
      try {
        if (!await unlock(el)) return;
        const r = await mbSend(el, { cmd: 'msgKey', tld: x.tld, ip: x.ip, key: C.hexToBytes(acct.pub) }, { what: `Turn on messages for ${nameOf(x)}?`, lines: [['What happens', 'your public key is written to the IP, so people can encrypt messages for you']] });
        if (r) { b.disabled = true; toast(`Messages for ${nameOf(x)} – on with the next block.`); }
      } catch (e) { msg(el, e.message); }
    };
  });
}

/** Empfaenger: name.tld -> {tld, ip, key, label} */
async function msgTarget(to) {
  const n = splitName(to);
  if (!n) throw new Error('Messages go to IPs: write name.tld or 10.0.0.1.tld');
  const ip = await mb('mb_ip', [n.tld, n.who]);
  if (!ip) throw new Error(`${to} is not claimed`);
  const k = await mb('mb_msgkey', [n.tld, n.who]);
  if (!k || !k.key) throw new Error(`${to} has no key yet (its owner has not sent anything on Kotia so far)`);
  return { tld: n.tld, ip: ip.ip, key: k.key, label: `${n.who}.${n.tld}` };
}

async function sendNow() {
  const box = $('#msgbox');
  const to = (conv && !composeNew ? conv : $('#to').value).trim().toLowerCase(), text = $('#tx').value.trim();
  if (!to) return msg(box, 'To whom? Please enter a name.tld.');
  if (!text) return msg(box, 'Please write a message.');
  try {
    msg(box, `Looking up ${to} …`, 'wait');
    const t = await msgTarget(to);
    const cipher = await MB.seal(C.secp256k1, C.hexToBytes(t.key), text);
    const r = await mbSend(box, { cmd: 'message', tld: t.tld, ip: t.ip, cipher }, { what: `Send message to ${t.label}?`, lines: [['Length', `${[...text].length} characters`]] });
    if (!r) return;
    sentMem.push({ to: t.label, text, txid: r.txid });
    $('#tx').value = ''; draft.tx = '';
    toast(`Sent to ${t.label}.`);
    if (composeNew) { composeNew = false; conv = t.label; }
    showList();
  } catch (e) { msg(box, e.message); }
}

let msgToTimer = null;
function checkMsgTo() {
  const el = $('#tom'), v = $('#to')?.value.trim().toLowerCase();
  if (!el) return;
  clearTimeout(msgToTimer);
  if (!v) { el.textContent = ''; return; }
  msgToTimer = setTimeout(async () => {
    try {
      const t = await msgTarget(v);
      if ($('#to')?.value.trim().toLowerCase() !== v) return;
      el.className = 'msg ok small'; el.textContent = `${t.label} found ✓`;
    } catch (e) { el.className = 'msg err small'; el.textContent = e.message; }
  }, 350);
}

// Neue Nachrichten an die eigenen IPs holen und oeffnen (auch in den anderen Bereichen, fuer die Zahl am Reiter)
async function pollMsgs(m, draw = false) {
  if (!acct || !m) return;
  if (!mine) await loadMine();
  const box = inbox, first = !box.ready;
  let fresh = 0;
  try {
    for (const x of (mine && mine.ips) || []) {
      for (const it of await mb('mb_messages', [x.tld, x.ip])) {
        if (box !== inbox) return;   // inzwischen abgemeldet
        if (box.seen.has(it.txid)) continue;
        box.seen.add(it.txid);
        const text = await MB.open(C.secp256k1, acct.priv, it.cipher);
        if (text == null) continue;   // nicht fuer diesen Schluessel (z. B. an einen frueheren Besitzer der IP)
        await nameFor(it.from);
        box.mine.push({ ...it, text, to: nameOf(x) });
        box.wait.delete(it.txid);
        draw = true;
        if (!first && !box.told.has(it.txid)) { fresh++; unseen.add(it.txid); }
      }
    }
    const w = await pollWaiting(box);
    if (box !== inbox) return;
    if (!first) { fresh += w.ids.length; w.ids.forEach((id) => unseen.add(id)); }
    draw ||= w.changed;
    box.ready = true;
  } catch (e) { if ($('#list')) $('#list').innerHTML = `<p class="msg err">${esc(e.message)}</p>`; return; }
  arrivedMsgs(fresh);
  if (draw && $('#list')) showList();
}
function arrivedMsgs(n) {
  if (!n) return;
  if (area() !== 'msgs') { unread += n; navMenu(area()); }
  toast(n === 1 ? 'New message' : `${n} new messages`);
}

/** Was im Mempool an die eigenen IPs wartet (Nutzer 2026-12-24), jedes Mal alles. -> {ids: neu, gone: etwas wartet dort nicht mehr, changed}.
 *  Was fehlt, bleibt noch eine Minute stehen: meist steht es gerade in einem Block, den die Seite noch nicht las */
async function pollWaiting(box) {
  const ips = (mine && mine.ips) || [], out = { ids: [], gone: false, changed: false };
  let list = [];
  if (ips.length) { try { list = await mb('mb_waiting', [ips.slice(0, 500).map((x) => [x.tld, x.ip])]); } catch { return out; } }
  const there = new Set(list.map((it) => it.txid)), now = Date.now();
  for (const it of list) {
    if (box !== inbox || !acct) return out;
    if (box.seen.has(it.txid)) continue;
    const w = box.wait.get(it.txid);
    if (w) { w.last = now; continue; }
    const x = ips.find((i) => i.tld === it.tld && i.ip === it.ip), e = { ...it, text: null, to: x ? nameOf(x) : '', last: now };
    box.wait.set(it.txid, e);
    const text = await MB.open(C.secp256k1, acct.priv, it.cipher);
    if (text == null) continue;
    await nameFor(it.from);
    e.text = text; out.changed = true;
    if (!box.told.has(it.txid)) { box.told.add(it.txid); out.ids.push(it.txid); }
  }
  for (const [id, w] of box.wait) {
    if (there.has(id)) continue;
    if (w.text != null && now - w.last < 60000) { out.gone = true; continue; }
    box.wait.delete(id);
    out.changed ||= w.text != null;
  }
  return out;
}
/** Bei offenem Messenger alle paar Sekunden: nur das Wartende; ist etwas davon weg, gleich nach dem Block sehen */
let quickBusy = false;
async function quickMsgs() {
  const box = inbox;
  if (quickBusy || !box.ready || !acct) return;
  quickBusy = true;
  try {
    const w = await pollWaiting(box);
    if (box !== inbox) return;
    w.ids.forEach((id) => unseen.add(id));
    arrivedMsgs(w.ids.length);
    if (w.gone) await pollMsgs(me);
    if ((w.changed || w.ids.length) && $('#list')) showList();
  } finally { quickBusy = false; }
}

function shown(text) { return String(text || '').replace(/[\u0000-\u0008\u000b-\u001f]/g, ''); }

function showList() {
  const el = $('#list');
  if (!el) return;
  const all = allMessages();
  const byWho = new Map();
  for (const r of all) { const c = byWho.get(r.who) || { n: 0, last: r, unseen: 0 }; c.n++; if (unseen.has(r.txid)) c.unseen++; byWho.set(r.who, c); }
  if (conv) for (const r of all) if (r.who === conv) unseen.delete(r.txid);
  const cv = $('#convs');
  if (cv) {
    const q = convQuery.trim().toLowerCase();
    const list = [...byWho].filter(([w, c]) => !q || w.toLowerCase().includes(q) || shown(c.last.text).toLowerCase().includes(q));
    cv.innerHTML = byWho.size
      ? `<div class="list convs"><button type="button" class="li conv ${conv || composeNew ? '' : 'on'}" data-w=""><span><b>Inbox</b><span class="muted small">all messages</span></span><span class="tag">${all.length}</span></button>${list.map(([w, c]) => `<button type="button" class="li conv ${conv === w ? 'on' : ''}" data-w="${esc(w)}"><span><b>${esc(w)}</b><span class="muted small">${esc(shown(c.last.text).slice(0, 40))}</span></span>${c.unseen ? `<span class="badge">${c.unseen}</span>` : `<span class="tag">${c.n}</span>`}</button>`).join('')}</div>
        ${list.length ? '' : '<p class="muted small">No conversation matches the search.</p>'}`
      : '<div class="empty"><p class="muted">No conversations yet.</p><p class="muted small">Write to someone – with “+ New conversation”.</p></div>';
    cv.querySelectorAll('.conv').forEach((b) => { b.onclick = () => { conv = b.dataset.w || null; composeNew = false; showList(); showPanel('M'); if (conv) $('#tx')?.focus(); }; });
  }
  const chat = conv && !composeNew;
  $('#chath').textContent = composeNew ? 'New conversation' : chat ? conv : 'Inbox';
  $('#towrap').classList.toggle('hidden', chat);
  const rows = chat ? all.filter((r) => r.who === conv).reverse() : composeNew ? [] : all;
  el.classList.toggle('thread', chat);
  if (composeNew) el.innerHTML = '<p class="muted">To whom? Enter a name.tld below and start writing.</p>';
  else if (!rows.length) el.innerHTML = '<div class="empty"><p>No messages yet.</p><p class="muted">Write to someone – with “+ New conversation” on the left. Messages to your IPs show up here.</p></div>';
  else {
    el.innerHTML = rows.map((r) => `<div class="m ${r.in ? 'in' : 'out'}">${chat ? '' : `<div class="mh"><b>${r.in ? `from ${esc(r.who)} to ${esc(r.to)}` : `to ${esc(r.who)}`}</b></div>`}
      <div class="mt">${esc(shown(r.text))}</div>
      <div class="mw">${esc(r.when)}${!chat && splitName(r.who) ? ` · <button type="button" class="link op" data-w="${esc(r.who)}">${r.in ? 'Reply' : 'Open'}</button>` : ''}</div></div>`).join('');
    el.querySelectorAll('.op').forEach((b) => { b.onclick = () => { conv = b.dataset.w; showList(); $('#tx')?.focus(); }; });
  }
  if (chat) requestAnimationFrame(() => { P.M.scrollTop = P.M.scrollHeight; });
  peerInfo();
  stats([['Conversations', String(byWho.size), ''], ['Unread', String([...byWho.values()].reduce((a, c) => a + c.unseen, 0)), ''], ['IPs', String(((mine && mine.ips) || []).length), '']]);
}

function peerInfo() {
  const el = $('#peer');
  if (!el) return;
  if (!conv || composeNew) { el.innerHTML = '<div class="box"><h2>Contact</h2><p class="muted">Pick a conversation on the left – this shows who you are writing with.</p></div>'; return; }
  const named = !!splitName(conv);
  el.innerHTML = `<div class="box"><h2>Contact</h2><p class="name small-name">${esc(conv)}</p>
    ${named ? `<div class="row"><button type="button" class="alt" id="paypeer">Send coins to ${esc(conv)}</button></div><p class="muted small">On the coin chosen in the wallet; on other coins than ${HN} when ${esc(conv)} has linked an address there.</p>`
      : '<p class="muted small">No IP – a sender without an IP cannot get a reply.</p>'}</div>`;
  if ($('#paypeer')) $('#paypeer').onclick = () => { sendName = conv; draft4(curChain).to = ''; focusAmount = true; location.hash = 'wallet'; };
}

// Beim Laden: angemeldet (Sitzung) -> Konto; sonst Anmelden, oder die Apps, wenn #apps in der Adresse steht
subline();
lamp('wait', 'checking …');
boot();
