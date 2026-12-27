// LiteWorldsQuest monOS: die Nutzer-Seite (Wallet, Nachrichten, Apps, Deine Arcade). Konten wie in den Arcades: 12 Woerter, im Browser mit dem Passwort verschluesselt;
// die Box kann es nicht oeffnen. Seit S4 (Plan /state/log/moonbrix-s4-plan-2026-12-19.md) ist Kotia die Heimat: Namen
// sind MoonBrix-IPs (name.tld) statt @names, Nachrichten und Wallet-Beweise sind MoonBrix-Befehle (moonbrix.js).
//
// Aufbau wie der SyFy-Kontrollraum: Kopfleiste mit Modus-Reitern, drei Panels (links / Mitte / rechts), Laufband unten;
// die Seite scrollt nie, nur die Panels. v10 (Plan /state/log/user-ui-plan-v10-2026-11-30.md, 2026-12-01): je Bereich
// das Wichtigste in die Mitte; eigene Bestaetigungs-Karte, Meldungen oben rechts, Werteleiste ueberall, Statuslaempchen,
// leere Zustaende fuehren weiter; Nachrichten wie ein Messenger; Handy: Panel-Reiter unten.
import * as C from './crypto.js?v=17';
import * as W from './wallet.js?v=16';
import * as O from './omni.js?v=23';
import * as S from './swap.js?v=9';
import * as D from './ord.js?v=20';
import * as U from './upload.js?v=20';
import * as MT from './mbtools.js?v=25';
import { qrSvg } from './qr.js?v=1';
import * as MB from './moonbrix.js?v=6';
import * as N from './notify.js?v=5';
import * as MBL from './mbltc.js?v=23';
import * as MW from './mweb.js?v=13';
import * as OT from './ordtx.js?v=3';
import * as RI from './rings.js?v=2';
import * as OA from './oldaddr.js?v=4';
import * as MG from './merge.js?v=4';
import * as K from './kit.js?v=2';
import * as V from './vault.js?v=1';
import * as SI from './signin.js?v=1';
import * as AC from './accounts.js?v=1';
// die Fassung dieser Seite, wie sie in index.html steht: daran merkt ein offener Tab, dass es eine neuere gibt (LW7)
const VERSION = Number(new URL(import.meta.url).searchParams.get('v') || 0);
// Die Heimat ist Kotia (Plan MoonBrix S4): Konto-Adressen in Kotia-Form (/api/home). Gefragt wird beim Laden, gebraucht erst beim
// Anmelden: antwortet die Box gerade nicht, steht die Seite trotzdem sofort da (A17)
let HOME = null, homeRun = null;
async function needHome() {
  if (!HOME) await (homeRun ??= api('/api/home').then((h) => { HOME = h; C.setHome(h); }).finally(() => { homeRun = null; }));
  return HOME;
}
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
let acct = null;      // das offene Wallet = sein Account 1 (nur in diesem Tab): {words, n: 0, priv, pub, address, login, msg}
// Der offene Account (Nutzer 2026-12-27): derselbe wie `acct`, oder Account 2, 3 … desselben Wallets mit eigenem Schluessel und
// eigenen Adressen. Name, Nachrichten, Anmeldung, TLDs, Dateien, Apps, Faucet und Tausch laufen immer ueber `acct`
let pot = null;
const pots = new Map();   // Nummer -> Account, damit derselbe auch dasselbe Objekt bleibt
const potOf = (n) => { if (!n) return acct; if (!pots.has(n)) pots.set(n, W.account(acct, n, HOME.pkh)); return pots.get(n); };
let timer = null, quickTimer = null;
const draft = { to: '' };   // halb geschriebener Empfaenger einer neuen Nachricht
const talks = new Map();    // Gespraech ('' = Posteingang, '+' = neues) -> halb geschriebene Nachricht, nur in diesem Tab (E10)
const emptyInbox = () => ({ mine: [], seen: new Set(), wait: new Map(), told: new Set(), ready: false });
let inbox = emptyInbox();   // entschluesselte Nachrichten (nur in diesem Tab)
const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
N.setup({ esc });   // Sicherheits-Fix 2026-12-20 (A-W01): Meldungstexte escapen
K.setup({ api, esc, who: () => acct?.login.pubkey, live: N.live, full: N.full, mine: (address) => AC.nameOf(address), chain: (net) => (wallets?.wallets || []).find((w) => w.chain === net) || (chainParams?.chains || []).find((c) => c.chain === net) || (net === ACC ? { chain: ACC, name: HN, unit: HU, testnet: false } : null) });
SI.setup({ esc, msg });
const pep = (s) => (Number(s || 0) / 1e8).toLocaleString('en-US', { maximumFractionDigits: 8 });
const store = {   // nur kleine Merker dieses Browsers (zuletzt geoeffnete Apps); Fehler egal
  get(k, d) { try { return JSON.parse(localStorage.getItem(k) || 'null') ?? d; } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* egal */ } },
};

// Anmeldung ohne Nutzerdatenbank (Plan 2026-12-16): die 12 Woerter liegen offen nur im RAM (acct), versiegelt mit dem Passwort
// dieses Tabs im Tresor (vault.js). Das App-Fenster (eigener Tab) bekommt den versiegelten Block ueber BroadcastChannel – im
// selben Browser, nie ueber das Netz.
// Die anderen Tabs und App-Fenster dieses Browsers (BroadcastChannel, nie ueber das Netz):
//   {q:'sealed', id, tab?}  bittet um den versiegelten Block. Sicherheits-Fix 2026-12-21 (A-W03, Nutzer: Rueckfrage): er geht erst
//                           nach "Allow" in diesem Tab hinaus. Sofort geht nur "asking" zurueck, damit der andere warten kann
//   {q:'here', id}          ist ein Tab angemeldet? -> {a:'here', id}
//   {q:'running', id}       laeuft in einem Tab gerade etwas? -> {a:'running', id, text}
//   {q:'out', acct, ids, ct} diese Wallets wurden abgemeldet oder entfernt: jeder Tab vergisst seine Kopie (PAE1)
//   {q:'in', acct}          dieses Wallet ist jetzt angemeldet: Tabs mit denselben Woertern gehen mit, App-Fenster halten an
//   {q:'vault', n}          in einem Tab kam ein Wallet dazu oder das Passwort ist neu. n: sein Block, verschlossen mit dem Schluessel des
//                           Tresors: aufmachen kann das nur ein Tab, der ihn schon entsperrt hat
const others = (() => {
  let bc = null, asking = null;   // die offene Rueckfrage: {id, fromTab, timer} (nur eine zugleich)
  try { bc = new BroadcastChannel('arcade-seal'); } catch { /* ohne Kanal fragt das App-Fenster nach den 12 Woertern */ }
  const waits = new Map();        // Nummer -> Funktion, die eine Antwort bekommt
  function askHere(id, fromTab) {
    // wer fragt, hat inzwischen neu geladen und fragt noch einmal: dieselbe Karte, die Antwort geht an die neue Frage
    if (asking && asking.fromTab === fromTab) { asking.id = id; bc.postMessage({ a: 'asking', id }); return; }
    if (asking) { bc.postMessage({ a: 'denied', id }); return; }
    const q = asking = { id, fromTab };
    bc.postMessage({ a: 'asking', id });
    const t = document.createElement('div');
    t.className = 'toast ask-seal';
    t.setAttribute('role', 'alertdialog');
    t.innerHTML = `<span>${fromTab ? 'Another arcade tab in this browser wants to use your account (locked with the password of this tab). Allow it only if you just opened it.' : 'An app window in this browser asks for your account (locked with the password of this tab). Allow it only if you just opened an app.'}</span><button type="button" class="yes">Allow</button><button type="button" class="alt no">Deny</button>`;
    const done = async (yes) => {
      clearTimeout(q.timer); asking = null; t.remove();
      // ein App-Fenster bekommt nur das offene Wallet, ein zweiter Tab alle
      const b = yes === true && acct ? fromTab ? V.tab() : await V.only(localId()) : null;
      bc.postMessage(b ? { a: 'sealed', id: q.id, blob: b } : { a: yes === 'timeout' ? 'timeout' : 'denied', id: q.id });
    };
    q.timer = setTimeout(() => done('timeout'), 115000);
    t.querySelector('.yes').onclick = () => done(true);
    t.querySelector('.no').onclick = () => done(false);
    $('#toasts').prepend(t);
    if (document.title.indexOf('(!) ') !== 0) {
      const was = document.title; document.title = `(!) ${was}`;
      const back = () => { document.title = was; };
      t.querySelector('.yes').addEventListener('click', back); t.querySelector('.no').addEventListener('click', back);
      setTimeout(back, 115000);
    }
  }
  if (bc) bc.onmessage = (e) => {
    const d = e.data;
    if (!d) return;
    if (d.a) { waits.get(d.id)?.(d); return; }
    if (d.q === 'out') { leftElsewhere(d).catch(() => {}); return; }
    if (d.q === 'vault') { hearing = hearing.then(() => vaultNews(d.n)).catch(() => {}); return; }
    if (d.q === 'in') { follow(String(d.acct)); return; }
    if (typeof d.id !== 'string' || !acct || !V.tab()) return;
    if (d.q === 'here') bc.postMessage({ a: 'here', id: d.id.slice(0, 40) });
    if (d.q === 'running' && K.running()) bc.postMessage({ a: 'running', id: d.id.slice(0, 40), text: K.runningText() });
    if (d.q === 'sealed') askHere(d.id.slice(0, 40), !!d.tab);
  };
  /** Fragen und auf eine Antwort warten; `f` sagt, welche Antwort das Ende ist */
  const ask = (q, ms, f) => new Promise((ok) => {
    if (!bc) return ok(null);
    const id = Math.random().toString(36).slice(2) + Date.now().toString(36);
    const end = (v) => { clearTimeout(t); waits.delete(id); ok(v); };
    let t = setTimeout(() => end(null), ms);
    waits.set(id, (d) => { const v = f(d); if (v === 'wait') { clearTimeout(t); t = setTimeout(() => end(null), 120000); } else end(v); });
    bc.postMessage({ ...q, id });
  });
  return {
    /** Ist in diesem Browser schon ein Tab angemeldet? */
    here: () => ask({ q: 'here' }, 500, () => true),
    /** Den versiegelten Block des anderen Tabs holen (dort "Allow") -> Block, 'denied' oder null */
    seal: () => ask({ q: 'sealed', tab: true }, 1500, (d) => (d.a === 'asking' ? 'wait' : d.a === 'sealed' ? d.blob : d.a === 'timeout' ? null : 'denied')),
    /** Laeuft in einem anderen Tab gerade etwas? -> was, oder null */
    running: () => ask({ q: 'running' }, 300, (d) => d.text || 'Something'),
    out: (ids, ct = '') => bc?.postMessage({ q: 'out', acct: ids[0], ids, ct }),
    signedIn: () => bc?.postMessage({ q: 'in', acct: localId() }),
    vault: (n) => bc?.postMessage({ q: 'vault', n }),
  };
})();
let hearing = Promise.resolve();
async function vaultNews(n) {
  const r = await V.heard(n);
  if (r === 'password') return relock();
  if (!r) await V.reread();
  walletsChanged();
}
/** In einem anderen Tab gilt jetzt ein neues Passwort: dieser hier sperrt, sobald nichts mehr laeuft. Es gibt immer nur eines */
function relock() {
  if (!acct) return;
  if (switching || busyNow || K.running()) { setTimeout(relock, 1000); return; }
  V.leave(); closeWallet();
  lockPane(V.tab(), 'The password was changed in another tab. Please use the new one.');
}
/** In einem anderen Tab wurden Wallets abgemeldet oder entfernt: hier bleibt von ihnen auch nichts stehen */
async function leftElsewhere({ acct: id, ids, ct }) {
  const gone = Array.isArray(ids) ? ids : [id], b = V.tab();
  if (!acct) {   // gesperrt: den Block aendern kann nur, wer ihn oeffnet
    if (!b) return;
    const of = V.idsOf(b);
    if (of.length ? of.every((x) => gone.includes(x)) : b.sealed === ct) { await V.forget(gone, ct); hasSeal = false; toast('Signed out in another tab.'); start(); } else if (of.some((x) => gone.includes(x))) V.strike(gone);
    return;
  }
  const left = V.wallets().filter((w) => !gone.includes(w.id));
  if (left.length === V.wallets().length) return;
  if (!left.length) { await wipe(gone, ct); toast('Signed out in another tab.'); start(); return; }
  await V.remove(gone);
  if (!gone.includes(localId())) walletsChanged(); else if (!switching && !following) await openWallet(left[0].id);
}
// Merker dieses Browsers je Wallet (App-Zustimmungen, Rueckhol-Notizen): Schluessel = Hash, nie Adresse oder Schluessel
const localId = (a = acct) => (a ? V.idOf(a.login.pubkey) : '');
const grants = { get: (a = acct) => store.get(`arcade-grants:${localId(a)}`, {}), set: (g) => store.set(`arcade-grants:${localId()}`, g) };
// Anklingeln (rings.js, wie arcade-v1): je App ein Schalter, nur auf der Arcade-Ebene (dort steht das Adressbuch) und nur bei
// Apps auf tARC und tPEP. Gemerkt nur in diesem Browser, je Konto.
const ringing = { get: () => store.get(`arcade-rings:${localId()}`, {}), set: (g) => store.set(`arcade-rings:${localId()}`, g) };
const canRing = (a) => !!(me && acct && isArc() && a.card && ['test', ARC].includes(a.chain));
const ringSync = () => RI.set(!!(me && acct && isArc() && A && me.arc?.address && Object.keys(ringing.get()).length));
RI.setup({ esc, apps: () => loadApps(), allowed: (card) => !!ringing.get()[card], box: () => $('#toasts'), opened: (a) => recent(appKey(a)),
  known: async (address, tag) => { await A.poll(); return A.contactOf(address, tag); },
  get: async (path) => { const r = await fetch(path, { cache: 'no-store', credentials: 'same-origin' }); if (!r.ok) throw new Error(`HTTP ${r.status}`); return r.json(); } });
// Anzeige-Name: der Name, den das Konto am laengsten haelt (name.tld, MoonBrix), in der Arcade-Ebene sein @name. Ohne einen steht dort
// der Anfang seiner Adresse; "guest" heisst nur, wer nicht angemeldet ist (A19)
const myName = () => (!me ? '' : (isArc() ? me.arc?.tag && `@${me.arc.tag}` : me.held) || shortOf((isArc() ? me.arc?.address : me.address) || '') || 'Your account');
const shortOf = (a) => (a ? `${a.slice(0, 6)}…${a.slice(-4)}` : '');
let layer = store.get('arcade-layer', 'kotia') === 'arcade' ? 'arcade' : 'kotia';
const isArc = () => layer === 'arcade';
const layerName = () => (isArc() ? 'ARCADE' : HN);
const layerUnit = () => (isArc() ? 'tARC' : HU);
/** Unter dem Titel: in welchem Netz das Konto gerade steht */
function subline() { $('#sub').textContent = `monOS · ${isArc() ? 'Account in the Arcade network · ARCADE testnet' : `Account on ${HN}`}`; }
/** Die Wahl auf der Anmelde- und der Entsperr-Seite */
const layerChoice = () => `<div class="tabs layer" role="group" aria-label="Layer">${[['kotia', 'Kotia'], ['arcade', 'Arcade']].map(([k, t]) => `<button type="button" data-l="${k}" aria-pressed="${layer === k}" class="${layer === k ? 'on' : ''}">${t}</button>`).join('')}</div><p class="muted small" id="layt"></p>`;
function layerWire(fresh = false) {
  const show = () => {
    document.querySelectorAll('.layer button').forEach((b) => { b.classList.toggle('on', b.dataset.l === layer); b.setAttribute('aria-pressed', String(b.dataset.l === layer)); });
    // wer neu ist, soll vorher wissen, dass es fuer tARC hier keinen Faucet gibt (A9)
    $('#layt').textContent = !isArc() ? 'Your name.tld and messenger on Kotia, wallet starts with KOT.' : `Your @name and messenger of the Arcade network, wallet starts with tARC.${fresh ? ' New here? tARC only comes from someone who has some. Kotia starts with free coins, and you can switch at any time.' : ''}`;
    if ($('#layh')) $('#layh').textContent = `${layerName()} · ${layerUnit()}`;
    if ($('#layn')) { $('#layn').textContent = layerName(); $('#laynet').textContent = isArc() ? 'testnet' : 'mainnet'; }
    subline();
    ticker();
  };
  document.querySelectorAll('.layer button').forEach((b) => { b.onclick = () => { layer = b.dataset.l; store.set('arcade-layer', layer); curChain = startChain(); show(); }; });
  show();
}
/** Was die Arcade-Ebene braucht: ihre Datei und den Stand auf der ARCADE-Chain (me.arc) */
const arcFile = () => import('./arc.js?v=11');
async function loadArc(m) {
  if (!isArc()) return m;
  if (!A) {
    const a = await arcFile();
    a.setup({ api, esc, pep, msg, toast, confirmCard, copy, loadParams, layout, showPanel, stats, P, me: () => me, acct: () => acct, account1: () => !pot?.n,
      setBusy: (on) => { busyNow = on; }, reload: () => home(), opened: () => store.get('arcade-recent-apps', []).length > 0,
      arrived: (n) => { if (area() !== 'msgs') { unread += n; navMenu(area()); } toast(n === 1 ? 'New message' : `${n} new messages`); },
      pay: (to) => { curChain = ARC; store.set(chainKey(), curChain); draft4(ARC).to = to; sendName = ''; focusAmount = true; location.hash = 'wallet'; } });
    A = a;
  }
  try { m.arc = await A.load(); } catch (e) { if (e.status === 401) throw e; m.arc = { ...(me?.arc?.address ? me.arc : {}), error: e.message }; }
  return m;
}
// Bei der Box anmelden: Unterschrift mit dem Konto-Schluessel und mit der Kotia-Adresse ueber dieselbe Zufallszahl
// dazu der Schluessel der Test-Ketten (44'/1', derselbe fuer tPEP und tARC): Apps sehen das Wallet ihrer Kette (2026-12-22)
/** Die Sitzung liegt im Cookie, und das haben alle Tabs gemeinsam: meldet sich nebenan ein anderes Konto an, antwortet die Box
 *  hier fuer jenes. Dann ist dieser Tab gesperrt, statt Fremdes zu zeigen */
const foreign = (m) => !!(acct && m?.pubkey && m.pubkey !== acct.login.pubkey);
let leaving = null;   // eine alte Sitzung wird gerade beendet (boot): erst danach kommt die neue
async function signIn(a) {
  await leaving;
  const t = W.keyFor(a, { chain: 'test', testnet: true }, 'legacy');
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
// Sitzungen liegen bei der Box nur im Arbeitsspeicher. Kennt sie unsere nicht mehr (Neustart), meldet sich die Seite EINMAL still
// neu an und fragt dasselbe noch einmal (A10); gleichzeitige Fragen teilen sich die Anmeldung. Ausgefuehrt war davon nichts.
let relog = null;
const LOST = 'The arcade is restarting or cannot be reached right now.';
// Jede Anfrage nennt ihr Wallet (Paket 4): die Sitzung im Cookie haben alle Tabs gemeinsam, und nichts darf im falschen landen.
// Ist es nicht mehr das angemeldete, lehnt die Box ab (409), und dieser Tab geht mit (follow)
const NOWALLET = /^\/api\/(login|logout|challenge|home)$/, SWITCHED = K.MOVED;
async function api(path, body, again = false) {
  const reads = body === undefined || ASKS.test(path), who = acct, named = who && !NOWALLET.test(path) ? { 'X-Wallet': who.login.pubkey.slice(0, 16) } : {};
  const opt = body === undefined ? { cache: 'no-store', credentials: 'same-origin', headers: named }
    : { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json', ...named }, body: JSON.stringify(body) };
  // `began`: der Anfang der Antwort ist da
  const once = async (signal, began) => { const r = await fetch(path, { ...opt, signal }); began?.(); return [r, await r.text()]; };
  // Anmelden und Senden warten ohne Grenze; nach 15 s steht wenigstens da, worauf
  const slow = reads ? null : setTimeout(() => N.live('slow', { kind: 'wait', text: 'Still waiting for the arcade …', foot: 'Nothing is sent twice.' }), 15000);
  let r, text, j = null;
  try { [r, text] = await (reads ? askTwice(once) : once()); } catch { /* unten */ } finally { if (slow) { clearTimeout(slow); N.live('slow', null); } }
  try { if (r) j = JSON.parse(text); } catch { /* kein JSON: das kam nicht von der Box, sondern vom Webserver davor (K1) */ }
  // was fuer das vorige Wallet kommt, zeigt niemand mehr an; was gesendet wurde, meldet sich trotzdem
  if (reads && who && acct !== who) throw Object.assign(new Error(SWITCHED), { status: 409, moved: true });
  if (!j || typeof j !== 'object') {
    lamp('bad', 'Arcade unreachable');
    throw Object.assign(new Error(LOST), { status: r?.status || 0, lost: true, unsure: !reads });
  }
  if ($('#lamp')?.classList.contains('bad')) lamp('ok', 'connected');
  const here = CHAINISH.test(path) && (body?.net || body?.chain || ACC) === curChain;   // die Lampe spricht von der gewaehlten Kette
  if (!r.ok) {
    if (r.status === 401 && acct && !again && !/^\/api\/(login|logout|challenge)$/.test(path)) {
      const a = acct;
      // `refused`: die Box lehnt dieses Konto ab (nicht: sie ist gerade weg oder hat zu viele Anmeldungen)
      relog ??= signIn(a).catch((e) => { throw Object.assign(e, { refused: [400, 401, 403].includes(e.status) }); }).finally(() => { relog = null; });
      await relog;
      if (acct === a) return api(path, body, true);
    }
    if (r.status === 409 && j.wallet) { if (acct === who) follow(V.idOf(j.wallet)); throw Object.assign(new Error(reads ? SWITCHED : 'Another wallet is open in this browser now. Nothing was done.'), { status: 409, moved: true }); }
    const raw = String(j.error || `HTTP ${r.status}`), old = /offer unknown/.test(raw);
    // "offer unknown": beim zweiten Anlauf weg, weil die Box neu startete; sonst kann die Zahlung schon draussen sein (kit.js sendTx)
    const e = new Error(old && again ? 'The arcade was restarted in the meantime. Nothing was sent. Please build it again.' : K.say(raw));
    Object.assign(e, { status: r.status, raw, unsure: !!j.unsure || (old && !again) });
    if (e.message !== raw) console.warn(`${path}: ${raw}`);
    if (here && (r.status >= 500 || /still building|being fetched/i.test(raw))) lamp('wait', 'Fetching chain');
    throw e;
  }
  if (here) lamp('ok', 'Chain in sync');
  return j;
}
function msg(el, text, cls = 'err') {
  if (text === SWITCHED) return;
  // die Maske des Vorgangs ist nicht mehr da, oder gleich nicht mehr: ein anderer Tab hat das Wallet gewechselt (dann bleibt es im Meldungsfeld des alten)
  if (text && (cls === 'err' && following || !el.isConnected && !['wait', 'ok'].includes(cls) && (K.running() || text.startsWith(SWITCHED)))) toast(text, cls === 'err' ? 'err' : 'ok');
  const m = el.querySelector(':scope > .msg') || el.appendChild(document.createElement('p')); m.className = `msg ${cls}`; m.textContent = text;
}
function busy(btn, on) { if (btn) btn.disabled = on; }

// ------------------------------------------------------------------ A2: Meldungen oben rechts (+ ins Laufband)
const events = [];   // die letzten Meldungen fuers Laufband
function toast(text, kind = 'ok') {
  if (text === SWITCHED || (events[0]?.text === text && Date.now() - events[0].at < 2000)) return;
  events.unshift({ text, kind, at: Date.now() }); events.length = Math.min(events.length, 3);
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
  l.title = state === 'ok' ? 'The arcade answers; balances and messages are current.'
    : state === 'wait' ? 'The arcade is catching up on blocks – some things work in a moment.' : 'The arcade is restarting or cannot be reached. The page keeps trying by itself.';
}

// ------------------------------------------------------------------ A1: Bestaetigungs-Karte (statt confirm()) und Passwort im selben Stil
const { card: confirmCard, whenGone } = K;   // eine Karte fuer alle Reiter (kit.js)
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
const AREAS = [['wallet', 'Wallet'], ['msgs', 'Messages'], ['apps', 'Apps'], ['arcade', 'Account']];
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
const draft4 = (c) => (drafts[c] ??= { to: '', amount: '', all: false, fee: '' });
const draftTo = (c) => draft4(c).to || sendName;
function setDraftTo(c, v) {
  if (splitName(v)) { sendName = v; draft4(c).to = ''; } else { draft4(c).to = v; sendName = ''; }
}
let focusAmount = false;
const area = () => { const a = location.hash.slice(1); return areas().some((x) => x[0] === a) ? a : 'wallet'; };

// Modus-Reiter, leere Panels, Handy-Reiter. names: Titel fuer links/Mitte/rechts; first: welches Panel das Handy zeigt (G)
// Wo jemand stand, gilt beim Zurueckkommen wieder (LW3): Name der Ansicht -> Rollstellen ihrer Panels
const spots = new Map();
const PANES = ['L', 'M', 'R'];
const keepSpots = (k, ps = PANES) => spots.set(k, ps.map((p) => [p, P[p].scrollTop]));
/** nach dem Zeichnen; was erst noch laedt, ist kuerzer, darum im naechsten Bild noch einmal */
function backToSpots(k) {
  const s = spots.get(k), put = () => s.forEach(([p, y]) => { if (y && P[p].scrollTop !== y) P[p].scrollTop = y; });
  if (s) { put(); requestAnimationFrame(put); }
}
function layout(active, names, first = 'M') {
  if (document.body.dataset.view) keepSpots(document.body.dataset.view);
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
  const items = me ? areas() : [['apps', 'Apps'], ['in', hasSeal ? 'Unlock' : 'Sign in']];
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
        if (b.dataset.a === 'in') return boot();   // liegen die Woerter gesperrt hier, reicht das Passwort (A3)
        if (location.hash.slice(1) === b.dataset.a) return me ? openArea() : guest();
        location.hash = b.dataset.a;   // hashchange zeichnet
      };
    });
    m.querySelectorAll('a').forEach((l) => { l.onclick = () => close(); });
    m.querySelector('button.on, button[data-a]')?.focus();
    document.addEventListener('pointerdown', outside, true);
    document.addEventListener('keydown', esc_);
  };
}
/** Die Box konnte die Coins dieses Kontos gerade nicht lesen: sie nennt dann keinen Betrag (null), nie 0 */
const silent = (m) => !!m && (m.confirmed === null || m.confirmed === undefined);
let hasSeal = false;   // liegt in diesem Browser ein versiegeltes Konto? (boot, Anmelden, Abmelden)
function showPanel(k) {
  document.body.dataset.panel = k;
  $('#ptabs').querySelectorAll('button').forEach((b) => b.classList.toggle('on', b.dataset.p === k));
}
// Kopfleiste rechts: wer. Dahinter liegen alle Accounts und Wallets, Ebene, Sperren und Abmelden (accounts.js, Paket 4)
function head() {
  const el = $('#who');
  if (me && acct) {
    const none = isArc() ? !me.arc?.tag && 'no @name yet' : !me.held && 'no name yet', at = pot.n ? `Account ${pot.n + 1}` : none || (AC.top() ? 'Account 1' : '');
    const html = `<button type="button" class="whobtn" id="whobtn" aria-haspopup="menu" aria-expanded="false" title="Accounts and wallets"><b>${esc(myName())}</b>${at ? `<small>${esc(at)}</small>` : ''}<span class="caret" aria-hidden="true">▾</span></button>`;
    if (el._html !== html) { el.innerHTML = html; el._html = html; AC.button($('#whobtn')); }
  } else { el.innerHTML = el._html = hasSeal ? '<b>Locked</b><small>your password opens it</small>' : '<b>Guest</b><small>not signed in</small>'; }
  ticker();
}
// Laufband: nur was die Seite ohnehin weiss, die letzten Meldungen vorne
function ticker() {
  const it = events.map((e) => `<b class="${e.kind}">${esc(e.text)}</b>`);
  if (me) {
    it.push(`${pot?.n ? `<b>${esc(myName())}</b> · Account <b>${pot.n + 1}</b>` : `Account <b>${esc(myName())}</b>${isArc() ? (me.arc?.tag ? '' : ' (no @name yet)') : me.held ? '' : ' (no name yet)'}`}`);
    // ein Knoten, der nicht antwortet, ist kein leeres Konto (K2, G8)
    if (pot?.n) { const w = wallets?.wallets?.find((x) => x.chain === (isArc() ? ARC : ACC)); it.push(w?.total != null ? `Balance <b>${pep(w.total)}</b> ${layerUnit()}${w.total_unconfirmed ? ` · pending <b>${pep(w.total_unconfirmed)}</b>` : ''}` : 'Balance <b>loading …</b>'); }
    else if (isArc()) { if (me.arc?.address) it.push(me.arc.error ? 'Balance <b>–</b> (the ARCADE node is not answering right now)' : `Balance <b>${pep(me.arc.confirmed)}</b> tARC${me.arc.unconfirmed ? ` · pending <b>${pep(me.arc.unconfirmed)}</b>` : ''}`); }
    else it.push(silent(me) ? `Balance <b>–</b> (${esc(HN)} is not answering right now)` : accOpen() ? `Balance <b>${pep(me.confirmed)}</b> ${HU}${me.unconfirmed ? ` · pending <b>${pep(me.unconfirmed)}</b>` : ''}` : acct ? 'Balance <b>loading …</b>' : 'Wallet <b>locked</b> – unlock it in the wallet');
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

window.addEventListener('hashchange', () => {
  if (me) openArea(); else if (acct) return;
  else if (area() === 'apps' && location.hash) guest(); else if (document.body.dataset.view === 'apps') boot();   // ein Gast geht zurueck: die Startseite (A12)
});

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
  apps.forEach((a) => { const k = maker(a); m.set(k, (m.get(k) || 0) + 1); });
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
  return apps.map((a) => `<div class="lg"><span class="t">${a.version ? `v${esc(a.version)}` : 'box'}</span><span class="n">${esc(a.name)}</span><span class="b">${a.card ? esc(maker(a)) : 'runs here'}</span>${a.wallet ? '<span class="w">wallet</span>' : ''}</div>`).join('');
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
  V.any().then((b) => { if (!!b !== hasSeal) { hasSeal = !!b; if (!me) { head(); navMenu('in'); } } });
  if (location.hash) { try { window.history.replaceState(null, '', location.pathname); } catch { /* egal */ } }
  layout('in', ['Info', 'Sign in', 'Apps']);
  P.L.innerHTML = `<div class="box"><h2>This arcade <span class="hx" id="layh">${esc(layerName())} · ${esc(layerUnit())}</span></h2><div class="gauges" id="gg"><p class="muted small">Loading …</p></div></div>
    <div class="box"><h2>Your account <span class="hx">12 words</span></h2><div class="facts">
      <span>Sign in</span><b>your 12 words</b>
      <span>Keys</span><b>only in your browser</b>
      <span>Box keeps</span><b>nothing about you</b>
      <span>Other arcades</span><b>same 12 words work</b></div></div>
    <div class="box"><h2>Makers <span class="hx" id="mkN"></span></h2><div class="mbars" id="mk"></div></div>
    <div class="box fill"><h2>App log <span class="hx">version · app · maker</span></h2><div class="applog" id="alog"></div></div>`;
  P.M.innerHTML = `<div class="gate wideonly" id="gate" aria-hidden="true"></div>
    <div class="ctile tl wideonly"><span class="k">Network <b id="laynet"></b></span><span class="v" id="layn">${esc(layerName())}</span><i class="bar"><i class="w100"></i></i></div>
    <div class="ctile tr wideonly"><span class="k"><b id="ctState">checking</b> System</span><span class="v" id="ctSys">…</span><i class="bar"><i class="w100"></i></i></div>
    <div class="ctile bl wideonly"><span class="k">Apps <b id="ctBox">–</b></span><span class="v" id="ctApps">–</span><i class="bar"><i id="ctAppsBar" class="w5"></i></i></div>
    <div class="ctile br wideonly"><span class="k"><b id="ctWal">–</b> With wallet</span><span class="v" id="ctWalN">–</span><i class="bar"><i id="ctWalBar" class="w5"></i></i></div>
    <div id="pane"></div>`;
  P.R.innerHTML = '<div class="box"><h2>What is here <span class="hx" id="prevN"></span></h2><div id="preview"><p class="muted">Loading …</p></div></div>';
  gateState();
  startPane();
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
  el.innerHTML = `<div class="list prev">${apps.map((a) => `<a class="li prevapp" href="${openUrl(a)}" target="_blank" rel="noopener" data-r="${esc(appKey(a))}"><span class="pth">${a.cover || a.icon ? `<img src="${esc(a.cover || a.icon)}" alt="" loading="lazy">` : esc(initials(a))}</span><span class="pt"><span class="pn"><b>${esc(a.name)}</b><span class="meta">${a.card ? esc(maker(a)) : 'box'}${a.version ? ` · v${esc(a.version)}` : ''}${a.wallet ? ' · <em>wallet</em>' : ''}</span></span><span class="muted small clamp1">${esc(String(a.about || (a.card ? '' : 'runs on the box')).slice(0, 160))}</span></span></a>`).join('')}</div>
    <div class="row prevfoot"><button type="button" class="alt sm" id="asguest">See all apps</button><span class="muted small">no account needed</span></div>`;
  el.querySelectorAll('.prevapp').forEach((x) => { x.onclick = () => recent(x.dataset.r); });
  $('#asguest').onclick = () => { location.hash = 'apps'; };
}

// Zurueck geht beim Anmelden genau einen Schritt, auch mit der Zurueck-Taste von Browser und Handy (A12): jeder Schritt steht
// im Verlauf, und die Funktion hier zeichnet den davor
const steps = [];
if (window.history.state?.step) window.history.replaceState(null, '');   // mitten in einer Maske neu geladen: ihre Schritte gibt es nicht mehr
function stepIn(back) { steps.push(back); window.history.pushState({ step: steps.length }, ''); }
const stepOut = () => window.history.back();
window.addEventListener('popstate', (e) => { let f = null; while (steps.length > (e.state?.step || 0)) f = steps.pop(); f?.(); });
/** Am Ziel: die Schritte verschwinden wieder aus dem Verlauf. Fertig, sobald der Browser dort steht (hoechstens eine Sekunde) */
function stepsDone() {
  const n = steps.length;
  steps.length = 0;
  if (!n) return Promise.resolve();
  return new Promise((ok) => { window.addEventListener('popstate', () => ok(), { once: true }); setTimeout(ok, 1000); window.history.go(-n); });
}

/** Die Startseite: ein neues Konto oder die 12 Woerter (A14) */
function startPane() {
  showPanel('M');
  $('#pane').innerHTML = `<div class="box hero-box"><h2>Sign in</h2>${layerChoice()}
    <p class="muted small">12 words are your account: wallet, name and messages, at every arcade. They stay in this browser.</p>
    <div class="row"><button type="button" class="wide" id="neww">Create account</button></div>
    <div class="row"><button type="button" class="wide alt" id="havew">I have 12 words</button></div>
    <div class="row split"><button type="button" class="link" id="toguest">Play as guest</button>${hasSeal ? '<button type="button" class="link" id="tolock">Back to “Unlock”</button>' : ''}</div></div>`;
  layerWire(true);
  $('#neww').onclick = () => { stepIn(startPane); newWords($('#pane'), passwordPane); };
  $('#havew').onclick = () => { stepIn(startPane); haveWords($('#pane'), passwordPane); };
  $('#toguest').onclick = () => { location.hash = 'apps'; };
  if ($('#tolock')) $('#tolock').onclick = () => boot();
}
/** 12 neue Woerter zeigen und pruefen, dann `next(Woerter)`; auch fuer "+ Add wallet" */
function newWords(el, next) { SI.fresh(el, { words: C.newWords(), back: stepOut, step: stepIn, got: next }); }
/** 12 Woerter eintippen, dann `next(Woerter)`. Zurueck zeigt sie wieder, wie sie dastanden */
function haveWords(el, next, text = '') { SI.enter(el, { text, back: stepOut, got: (w) => { stepIn(() => haveWords(el, next, w)); next(w); } }); }
/** Das Passwort fuer diesen Tab, dann anmelden */
function passwordPane(w) { SI.choose($('#pane'), { back: stepOut, done: (pw, keep, box) => signUp(w, pw, keep, box) }); }
async function signUp(w, pw, keep, box) {
  await needHome();
  const a = W.homeAccount(w, HOME.pkh), id = localId(a);
  // hier liegen schon andere Woerter: ersetzt werden sie erst nach einem Ja, und erst wenn die Anmeldung steht (A1)
  const old = [V.tab(), await V.kept()].filter((b) => b && (!V.idsOf(b).length || V.idsOf(b).some((x) => x !== id)))[0];
  if (old) {
    const n = V.idsOf(old).filter((x) => x !== id).length;
    const what = n > 1 ? `the locked 12 words of ${n} other wallets` : n ? 'the locked 12 words of another wallet' : 'locked 12 words';
    if (!await confirmCard(box, 'Replace what is locked in this browser?', [], 'Replace it', { warn: `This browser still holds ${what}. They are replaced by the ones you just entered. Do you have them on paper?${n ? ' To keep both, cancel, unlock with your password and use “+ Add wallet”.' : ''}` })) return msg(box, 'Nothing was changed.', 'muted');
  }
  msg(box, 'Locking your words in this browser …', 'wait');
  const v = await V.create([a.words], pw);
  msg(box, 'Signing in …', 'wait');
  await signIn(a);
  V.take(v);
  await (keep ? V.keep() : V.unkeep());
  enterWallet(a, 0);
  others.signedIn();
  await stepsDone();
  toast('Signed in');
  home();
}

// Gesperrt (nach dem Neuladen, oder "gemerkt" auf diesem Geraet): das Passwort oeffnet die Woerter wieder
function lockPane(blob, why = '') {
  stopTimers();
  hasSeal = true;
  layout('in', ['Info', 'Locked', 'Help']);
  P.L.innerHTML = `<div class="box"><h2>Locked</h2><p class="muted">Your 12 words are in this browser, locked with the password of this tab. Nobody else – not even the box – can open them.</p></div>`;
  P.M.innerHTML = `<div class="box hero-box"><h2>Unlock</h2>${layerChoice()}
    <label for="pw">Password</label><input id="pw" type="password" autocomplete="current-password">
    <div class="row"><button type="button" id="go" class="wide">Unlock</button></div>
    <div class="row split"><button type="button" class="link" id="other">Sign in with 12 words instead</button></div></div>`;
  const many = V.idsOf(blob).length;
  P.R.innerHTML = `<div class="box"><h2>Forgot the password?</h2><p class="muted">Sign in with your 12 words again and set a new one.${many > 1 ? ` This browser holds ${many} wallets: afterwards add the others again with their 12 words.` : ''}</p></div>`;
  layerWire();
  $('#other').onclick = () => start();   // geloescht wird hier nichts (A1)
  if (why) msg($('#go').closest('.box'), why, 'muted');
  const go = async () => {
    const box = $('#go').closest('.box');
    busy($('#go'), true);
    try {
      msg(box, 'Unlocking …', 'wait');
      // waehrend der Browser das Passwort rechnet, kommt schon, was danach gebraucht wird (Ladezeiten, Nutzer 2026-12-26)
      const asked = api('/api/me').catch(() => null);   // null: keine Sitzung (mehr)
      loadParams().catch(() => {});
      if (isArc()) arcFile().catch(() => {});
      const v = await V.read(blob, $('#pw').value).catch(async (e) => {   // nebenan wurde das Passwort geaendert, als dieser Tab gesperrt war
        const k = await V.kept();
        if (!k || k.salt === blob.salt || !V.idsOf(k).some((x) => V.idsOf(blob).includes(x))) throw e;
        return V.read(k, $('#pw').value);
      });
      await needHome();
      let m = await asked;
      // welches Wallet: das angemeldete (die Sitzung haben alle Tabs gemeinsam), sonst das zuletzt benutzte
      const at = [m?.pubkey && V.idOf(m.pubkey), lastOpen.tab().id, lastOpen.any().id].map((id) => v.list.find((x) => x.id === id)).find(Boolean) || v.list[0];
      const a = W.homeAccount(at.words, HOME.pkh);
      if (!m || m.pubkey !== a.login.pubkey || m.address !== a.address || !(m.apps && m.apps.test)) { await signIn(a); m = null; }   // alte Sitzung (Konto 44'/1' vor S4) -> neu anmelden
      V.take(v);
      if (v.block !== blob && (await V.kept())?.sealed === blob.sealed) await V.keep(); else await V.reread();   // aeltere Bloecke tragen ihr Wallet noch nicht; und nebenan kann eines dazugekommen sein
      enterWallet(a, lastOpen.account(localId(a)));
      if (!m) others.signedIn();
      home(m);
    } catch (e) { msg(box, e.message); busy($('#go'), false); }
  };
  $('#go').onclick = go; $('#pw').onkeydown = (e) => { if (e.key === 'Enter') go(); };
  $('#pw').focus();
}

// Beim Laden und ohne entsperrte Woerter: versiegelter Block da -> gesperrt. Sonst: ist in diesem Browser schon ein Tab
// angemeldet, bleibt dessen Sitzung stehen (A2/E3: frueher meldete ein zweiter Tab den ersten ab); wenn nicht, eine alte
// Sitzung beenden und anmelden
async function boot() {
  const blob = await V.any();
  hasSeal = !!blob;
  if (blob) return lockPane(blob);
  me = null;
  if (area() === 'apps' && location.hash) guest(); else start();   // sofort; der Rest laeuft daneben (A17)
  if (await others.here()) { lamp('ok', 'connected'); if (!acct && $('#havew')) otherTab(); return; }
  if (!acct) leaving = api('/api/logout', {}).then(() => lamp('ok', 'ready'), () => {});   // gruen erst nach einer echten Antwort (K1)
}
/** Ein zweiter Tab: das Konto von nebenan benutzen (dort "Allow", hier das Passwort) oder andere Woerter eingeben */
function otherTab() {
  stopTimers();
  layout('in', ['Info', 'Sign in', 'Help']);
  P.L.innerHTML = '<div class="box"><h2>Another tab</h2><p class="muted">This browser already has an arcade tab with your account. Both tabs can be used at the same time.</p></div>';
  P.M.innerHTML = `<div class="box hero-box"><h2>You are signed in in another tab</h2>
    <p class="muted">You can use the same account here: press the button, then “Allow” in the other tab, then enter the password of that tab.</p>
    <div class="row"><button type="button" id="usehere" class="wide">Use it here</button></div>
    <div class="row split"><button type="button" class="link" id="other">Sign in with 12 words instead</button><button type="button" class="link" id="oguest">Play as guest</button></div></div>`;
  P.R.innerHTML = '<div class="box"><h2>Why ask the other tab?</h2><p class="muted">Your 12 words stay locked. The other tab only hands over the locked form, and only after you allow it.</p></div>';
  $('#other').onclick = () => start();
  $('#oguest').onclick = () => { location.hash = 'apps'; };
  $('#usehere').onclick = async () => {
    const box = $('#usehere').closest('.box');
    busy($('#usehere'), true);
    msg(box, 'Asking the other tab … press “Allow” there.', 'wait');
    const b = await others.seal();
    if (!box.isConnected) return;
    if (!b || b === 'denied') { busy($('#usehere'), false); return msg(box, b ? 'The other tab said no.' : 'The other tab did not answer. Is it still open?'); }
    V.setTab(b);
    lockPane(b, 'Now the password of the other tab.');
  };
}

// ------------------------------------------------------------------ Angemeldet: vier Bereiche
let againT = null;
// Wo zuletzt gearbeitet wurde: {id: Wallet (Hash), n: {Wallet: Account-Nummer}}, je Tab und fuer den Browser
const lastOpen = {
  tab() { try { return JSON.parse(sessionStorage.getItem('arcade-open') || 'null') || {}; } catch { return {}; } },
  any: () => store.get('arcade-open', {}),
  account(id) { return lastOpen.tab().n?.[id] ?? lastOpen.any().n?.[id] ?? 0; },
  put(id, n) {
    const add = (o) => ({ id, n: { ...o.n, [id]: n } });
    try { sessionStorage.setItem('arcade-open', JSON.stringify(add(lastOpen.tab()))); } catch { /* egal */ }
    store.set('arcade-open', add(lastOpen.any()));
  },
  forget(ids) {
    const cut = (o) => ({ id: ids.includes(o.id) ? '' : o.id, n: Object.fromEntries(Object.entries(o.n || {}).filter(([k]) => !ids.includes(k))) });
    try { sessionStorage.setItem('arcade-open', JSON.stringify(cut(lastOpen.tab()))); } catch { /* egal */ }
    store.set('arcade-open', cut(lastOpen.any()));
  },
};
let wantN = null;       // der Account, den home() zeigt, sobald die Merker dieses Wallets offen sind
/** Ab jetzt ist dieses Wallet offen; gezeigt wird es mit home() */
function enterWallet(a, n) { forgetWallet(); pots.clear(); acct = pot = a; wantN = n; hasSeal = true; }

// ---- Wechsel (Nutzer 2026-12-27): alle Wallets liegen im selben Tresor, darum ohne Passwort. Die Sitzung bei der Box haben alle
// Tabs dieses Browsers gemeinsam: sie zeigen immer dasselbe Wallet, der Account kann in jedem Tab ein anderer sein
let switching = false, following = null;
/** Ein anderes Wallet aus dem Tresor oeffnen. Erst die Anmeldung, dann alles auf einmal: scheitert sie, bleibt das alte offen.
 *  `n`: der Account (sonst der letzte dort), `signed`: ein anderer Tab hat es schon angemeldet */
async function openWallet(id, { n = null, signed = false } = {}) {
  const words = V.wordsOf(id), was = acct;
  if (!acct || switching || !words || id === localId()) return false;
  switching = true;
  document.querySelectorAll('.app .ask').forEach((x) => x.remove());   // eine offene Rueckfrage ist damit abgebrochen
  N.live('wallet', { kind: 'wait', text: 'Opening the other wallet …' });
  try {
    const a = W.homeAccount(words, HOME.pkh);
    return await K.still(async () => {
      if (!signed) await signIn(a);
      if (acct !== was) return false;   // inzwischen gesperrt
      closeWallet();
      P.M.innerHTML = '<div class="box"><p class="muted">Opening the other wallet …</p></div>';
      enterWallet(a, n ?? lastOpen.account(id));
      if (!signed) others.signedIn();
      await home();   // danach ist auch das Meldungsfeld des neuen Wallets da: was angehalten hat, sagt es dort
      return true;
    });
  } catch (e) { toast(`The other wallet could not be opened. ${e.message}`, 'err'); return false; } finally { switching = false; N.live('wallet', null); }
}
/** Vor einem Wechsel: eine offene Rueckfrage ist abgebrochen. Wird hier gerade etwas gebaut oder gesendet, geht das vor -> false */
async function quiet() {
  document.querySelectorAll('.app .ask').forEach((x) => x.remove());
  for (let i = 0; busyNow && i < 20; i++) await new Promise((ok) => setTimeout(ok, 25));   // wer fragte, raeumt noch auf
  if (busyNow) toast('Please wait until the current step is done.', 'wait');
  return !busyNow;
}
/** Der Nutzer will ein anderes Wallet: laeuft hier oder in einem anderen Tab noch etwas, erst nachfragen. `box`: wo gefragt wird */
async function askWallet(id, opt = {}) {
  if (!await quiet()) return false;
  const busyText = K.running() ? K.runningText() : await others.running();
  if (busyText) {
    const box = P.M.querySelector('.box') || P.M;
    showPanel('M');
    if (!await confirmCard(box, 'Open the other wallet now?', [['Still running', busyText]], 'Switch anyway', { warn: 'What is still running belongs to the wallet that is open now. It may stop halfway: what is already sent stays sent.' })) return false;
  }
  return openWallet(id, opt);
}
/** Ein anderer Tab hat ein anderes Wallet angemeldet. Kennt dieser Tab dessen Woerter, geht er mit; sonst sperrt er. Fremdes zeigt
 *  er nie. Was hier noch laeuft, nimmt die Box ohnehin nicht mehr an: es haelt an und sagt es */
async function follow(id) {
  if (!acct || switching || following === id) return;
  following = id === localId() ? null : id;
  if (!following) return;
  await hearing;
  await V.reread();
  const go = () => {
    if (following !== id) return;
    if (!acct || id === localId()) { following = null; return; }
    document.querySelectorAll('.app .ask').forEach((x) => x.remove());
    if (switching || busyNow) { setTimeout(go, 1000); return; }
    following = null;
    if (V.wordsOf(id)) openWallet(id, { signed: true }); else lockedByOther();
  };
  go();
}
/** Einen anderen Account desselben Wallets oeffnen: keine Anmeldung, nur andere Adressen. Was noch laeuft, bleibt bei dem
 *  Account, der es angefangen hat */
function openAccount(n) {
  if (!acct || !Number.isInteger(n) || n < 0 || n > AC.top()) return;
  if (n !== pot.n) {
    const was = document.body.dataset.view === 'wallet' && $('#acctbox') ? spot() : null;
    if (was) keepSpots(was, MR);
    pot = potOf(n);
    lastOpen.put(localId(), n);
    // der Entwurf beim Senden bleibt stehen, nur nicht an sich selbst; "All" galt dem anderen Account
    for (const d of Object.values(drafts)) { if (AC.nameOf(d.to) === `Account ${n + 1}`) d.to = ''; if (d.all) Object.assign(d, { all: false, amount: '' }); }
    wallets = walletsOf.get(pot.address) || null;
    document.querySelectorAll('.app .ask').forEach((x) => x.remove());
    head();
  }
  if (area() !== 'wallet') { location.hash = 'wallet'; return; }
  if (!me || document.body.dataset.view !== 'wallet') return;
  walletArea();
  P.M.scrollTop = P.R.scrollTop = 0;
  backToSpots(spot());
}
/** Kotia oder Arcade, ohne Neuladen und ohne Passwort (Nutzer 2026-12-26, Frage 8) */
async function openLayer(l) {
  if (l === layer || !acct || !await quiet()) return;
  layer = l; store.set('arcade-layer', l);
  curChain = startChain();
  subline();
  P.L.innerHTML = '';   // links steht je Ebene etwas anderes: der Rahmen faengt neu an
  if (location.hash === '#people') { try { window.history.replaceState(null, '', '#wallet'); } catch { /* egal */ } }
  await home();
}
/** In der Liste der Wallets hat sich etwas geaendert (auch in einem anderen Tab) */
function walletsChanged() {
  head();
  if ($('#wallist')) AC.drawList();
  if ($('#acctn')) accountTag();
}
const accountTag = () => { $('#acctn').textContent = AC.top() ? `Account ${pot.n + 1}` : ''; };
/** Nebenan ist ein Wallet angemeldet, dessen Woerter dieser Tab nicht hat */
async function lockedByOther() {
  const b = await V.any();
  V.leave(); closeWallet();
  if (b) lockPane(b, 'Another account signed in in another tab of this browser. Your password brings this one back.'); else start();
}
/** `got`: die Antwort von /api/me, wenn sie gerade erst kam (Entsperren) */
async function home(got = null) {
  stopTimers();
  if (!acct) return boot();
  const who = acct;
  if (!N.ready()) await N.open(acct.words, localId()).catch(() => {});
  const params = loadParams().catch(() => {});
  if (!K.marks.ready()) await K.marks.open(acct.words, localId()).catch(() => {});
  if (acct !== who) return;
  if (wantN != null) { pot = potOf(Math.min(wantN, AC.top())); wantN = null; lastOpen.put(localId(), pot.n); }
  try {
    const m = got || await api('/api/me');
    if (foreign(m)) return follow(V.idOf(m.pubkey));
    me = keepName(await loadArc(m)); await params;
  } catch (e) {
    if (acct !== who || e.status === 409) return;   // ein anderes Wallet ist offen: follow() macht weiter
    // die Box kennt das Konto nicht mehr und nimmt auch die Anmeldung nicht an: sperren. Alles andere geht vorbei (K5)
    if (e.refused || e.status === 401) { V.leave(); closeWallet(); return boot(); }
    me = null;
    layout('wallet', ['Info', 'Connection', '–']);
    P.M.innerHTML = `<div class="box"><h2>No connection</h2><p class="msg err">${esc(e.message)}</p><p class="muted" id="againt">Trying again by itself …</p><div class="row"><button type="button" id="again">Try now</button></div></div>`;
    $('#again').onclick = () => home();
    clearTimeout(againT);
    againT = setTimeout(() => { if (acct && !me) home(); }, 5000);
    return;
  }
  if (!lampKnown) lamp('ok', 'connected');
  ringSync();
  meSig = sigOf(me);
  openArea(false);
}
let meSig = '';
const sigOf = (m) => JSON.stringify([m.held, m.pending, m.confirmed, m.unconfirmed, m.msgkey, m.tag, m.arc && [m.arc.tag, m.arc.claiming, m.arc.confirmed, m.arc.unconfirmed, m.arc.msgkey, m.arc.address, m.arc.error]]);
/** Den gewaehlten Bereich zeigen. Beim Wechseln steht er sofort da, mit dem, was der Tab schon weiss (E19: frueher wartete
 *  jeder Wechsel erst auf /api/me); `ask`: danach still nachfragen */
function openArea(ask = true) {
  stopTimers();
  steps.length = 0;   // eine angefangene Maske ("+ Add wallet") ist verlassen
  const a = area();
  if (!wallets && a !== 'wallet') loadWallets();   // Kopfzeile: Guthaben erst, wenn die Adressen abgeleitet sind
  if (a === 'msgs') unread = 0;
  ({ wallet: walletArea, msgs: isArc() ? A.area : msgsArea, people: () => A.people(), apps: appsArea, arcade: accountArea })[a]();
  backToSpots(a);
  pulse = async () => {
    if (resting()) return;
    try {
      const got = await api('/api/me');
      if (foreign(got)) return follow(V.idOf(got.pubkey));
      const now = keepName(await loadArc(got));
      const sig = sigOf(now), changed = sig !== meSig;
      me = now;
      meSig = sig;
      head();
      if (isArc()) A.tick(); else pollMsgs(now);
      // neuer Block / neues Guthaben: nur die Zahlen und Listen, nicht die ganze Seite (User 2026-12-01: "laedt die halbe Seite neu")
      if (changed && area() === 'wallet') walletRefresh();
    } catch (e) { if (e.refused || e.status === 401) home(); }
  };
  if (ask) pulse();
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
const resting = () => document.hidden || busyNow || !!document.querySelector('.app .ask');
function freshen() {
  if (!me || !acct || resting()) return;
  if (area() !== 'wallet' || !$('#chainsel')) { if (!wallets && !walletsRun) loadWallets(); return; }
  if (!walletsRun) loadWallets();
  if (!coinsRun) loadCoins();
  K.freshFees();
  if (mbOpen()) MT.tick();   // ein neuer Block: der offene MoonBrix-Unterreiter holt sich seinen Stand (D1, offener Punkt 2)
}
/** Ist der MoonBrix-Reiter gerade offen? */
const mbOpen = () => mtReady && hasTabs() && !!$('#mbpane') && (curChain === ACC ? kotTab : coinTab) === 'mb';
function comeBack() {
  K.watchVersion(VERSION);   // gibt es eine neuere Seite? (LW7; auch gesperrt)
  if (document.hidden || !me || !acct || !pulse || Date.now() - backAt < 1000) return;
  backAt = Date.now();
  pulse(); freshen();
}
document.addEventListener('visibilitychange', comeBack);
window.addEventListener('online', comeBack);
window.addEventListener('pageshow', comeBack);
setInterval(() => K.watchVersion(VERSION), 600e3);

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
let wallets = null;       // letzte Antwort von /api/wallets fuer den offenen Account
const walletsOf = new Map();   // Kotia-Adresse eines Accounts -> seine letzte Antwort: beim Wechseln steht sie sofort da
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
const isMw = () => curType() === 'mweb';
function curType() {
  const types = typesHere();
  const t = store.get(typeKey(curChain), types.includes('native') ? 'native' : 'legacy');
  return types.includes(t) ? t : types[0];
}
const curAddr = () => (cw()?.addresses || []).find((a) => a.type === curType()) || null;
const curUnit = () => cw()?.unit || cp()?.unit || (curChain === ACC ? HU : '');
/** Zurueckgehaltene Coins (Admin ordguard.rs, Nutzer 2026-12-22): mit Inscription oder Runes, oder darauf noch nicht geprueft */
const heldLine = (a, unit) => `${a.held_coins ? `<p class="muted">+${pep(a.held)} ${esc(unit)} held back: ${a.held_coins} coin${a.held_coins === 1 ? '' : 's'} with ${esc(a.held_what || 'an inscription')} – never spent as money${(a.held_what || '').includes('runes') ? ', only moved in the Ordinals tab' : ''}</p>` : ''}${a.held_unchecked ? `<p class="muted">${a.held_unchecked} coin${a.held_unchecked === 1 ? '' : 's'} not checked for inscriptions yet – cannot be sent right now</p>` : ''}`;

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
let coinTab = store.get('arcade-ltctest-tab', 'coins');
if (!['coins', 'tokens', 'ord', 'mb'].includes(coinTab)) coinTab = 'coins';
let omniReady = false;
let ordReady = false;
let mtReady = false;
MW.setup({ api, esc, acct: () => pot, top: () => AC.top(), found: (chain, n) => AC.found(chain, n), changed: () => {
  if (area() !== 'wallet' || !MW.CHAINS.includes(curChain) || !$('#kbody')) return;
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
    O.setup({ api, esc, msg, toast, confirmCard, unlock, txLink, cw, curType, setType, panel: showPanel, acct: () => pot, all: () => AC.accounts(), own: AC.own, chain: () => curChain, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; } });
  }
  if (!ordReady) {
    ordReady = true;
    D.setup({ api, esc, msg, toast, note: N, confirmCard, unlock, txLink, cw, cp, curType, setType, panel: showPanel, acct: () => acct, pot: () => pot, all: () => AC.accounts(), own: AC.own, openAccount, chain: () => curChain, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; } });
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
  $('#ct').querySelectorAll('button').forEach((b) => { b.onclick = () => { const was = spot(); coinTab = b.dataset.t; store.set('arcade-ltctest-tab', coinTab); keepSpots(was, MR); show(); P.M.scrollTop = P.R.scrollTop = 0; backToSpots(spot()); }; });
  show();
}
/** Kotia: Coins | MoonBrix (mbtools.js) */
let kotTab = store.get('arcade-kot-tab', 'coins');
function mtSetup() {
  if (mtReady) return;
  mtReady = true;
  MT.setup({ mb, mbSend, named: namedNow, esc, msg, toast, pep, HU, me: () => me, kotAddress, p2pkhScript, feeFields, readFees, priceLines, dustFor, checkDust, ACC,
    api, confirmCard, unlock, loadParams, localId: () => localId(), acct: () => acct, pot: () => pot, accountRow, own: AC.own, openAccount, chainParams: () => chainParams, chain: () => curChain, panel: showPanel, setBusy: (on) => { busyNow = on; },
    uploadDraw: (el, pick, rate) => publishForm(el, pick, { rate }) });
}
/** Die Maske "Publish an app" (upload.js); `rate`: das Gebuehrenfeld des MoonBrix-Reiters, sonst gilt der Vorschlag (D11) */
async function publishForm(el, pick, { rate = null, back = null } = {}) {
  U.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, acct: () => acct, accountRow, chainParams: () => chainParams });
  try { await loadParams(); } catch (e) { return toast(e.message, 'err'); }
  await U.draw(el, pick, { back, rate });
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
  $('#ct').querySelectorAll('button').forEach((b) => { b.onclick = () => { const was = spot(); kotTab = b.dataset.t; store.set('arcade-kot-tab', kotTab); keepSpots(was, MR); show(); P.M.scrollTop = P.R.scrollTop = 0; backToSpots(spot()); }; });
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
function swapSetup() {
  if (swapReady) return;
  swapReady = true;
  S.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, acct: () => acct, wallets: () => (pot?.n ? walletsOf.get(acct.address) : wallets), loadWallets: loadFirst, other: () => !!pot?.n, alone: () => V.wallets().length < 2, chainParams: () => chainParams, openAccount,
    setBusy: (on) => { busyNow = on; }, busy: () => busyNow });
}
function swapSection() {
  swapSetup();
  if (!busyNow && !document.getElementById('swapmask')) S.accountSection($('#swapsec'));
}
/** Die Guthaben von Account 1, auch wenn gerade ein anderer offen ist: ueber ihn laeuft jeder Tausch */
async function loadFirst() {
  const who = acct;
  if (!pot?.n) { await loadWallets(); return; }
  const got = await api('/api/wallets', { addrs: await myAddrs(who) });
  if (acct === who) walletsOf.set(who.address, got);
}
// Ist das Konto (Kotia) entsperrt: der Browser hat seine Adresse aus den Woertern abgeleitet und sie passt zum Konto?
function accOpen() {
  const w = (wallets?.wallets || []).find((x) => x.chain === ACC);
  return !!(me && pot && w && !w.needs_unlock && (w.addresses || []).some((a) => a.type === 'legacy' && a.address === pot.address));
}

// Rollstelle je Kette, Adresstyp und Reiter
const spot = () => `wallet ${pot?.n || 0} ${curChain} ${curType()} ${curChain === ACC ? kotTab : coinTab}`, MR = ['M', 'R'];
/** Eine andere Kette oder ein anderer Adresstyp: der Rahmen bleibt stehen, jedes Feld zeigt sofort den letzten Stand dieses Tabs
 *  und fragt still nach (LW3). `change` stellt die Wahl um */
function walletSwitch(change) {
  const was = spot();
  change();
  keepSpots(was, MR);
  document.querySelectorAll('.app .ask').forEach((x) => x.remove());   // wer bei offener Rueckfrage wechselt, hat sie abgebrochen (kit.js whenGone)
  walletArea();
  P.M.scrollTop = P.R.scrollTop = 0;
  backToSpots(spot());
}
const pickChain = (c) => walletSwitch(() => { curChain = c; store.set(chainKey(), c); });
function walletArea() {
  if (curChain !== ACC && wallets && !cw()) curChain = isArc() && wallets.wallets?.some((w) => w.chain === ARC) ? ARC : ACC;
  // schon hier: links bleibt der Rahmen stehen, Mitte und rechts werden neu gebaut und gleich aus dem Gemerkten gefuellt
  const stay = document.body.dataset.view === 'wallet' && !!$('#acctbox');
  if (!stay) { layout('wallet', ['Wallet', 'Coins', 'Send'], 'L');
  P.L.innerHTML = `<div id="mbltc"></div><div id="mbrenew"></div><div id="steps"></div><div class="box" id="acctbox"><h2>Wallet <span class="hx" id="acctn"></span></h2>
      <label id="chainlbl">Chain</label><div id="chainsel" class="csel"></div>
      <div class="chips" id="types"></div>
      <div id="kbody"></div><p class="msg wait small hidden" id="stale"></p><p class="muted small" id="offered"></p><div id="swapsec"></div></div>
    <div id="oldbox"></div><div id="faucet"></div><div id="names"></div>`; }
  P.M.innerHTML = `<div class="box">${hasTabs() ? `<div class="tabs" id="ct"><button type="button" data-t="coins">Coins</button>${hasTokens() ? '<button type="button" data-t="tokens">Omnilayer</button>' : ''}${hasOrd() ? '<button type="button" data-t="ord">Ordinals</button>' : ''}${hasMb() ? '<button type="button" data-t="mb">MoonBrix</button>' : ''}</div>` : ''}
      <div id="coinspane"><h2 id="coinsh">Coins on this address</h2><div id="coinmerge"></div><div id="coins"><p class="muted">Loading …</p></div>
      <p class="muted small" id="coinsnote">The unspent coins of the selected address.</p></div>
      ${hasTokens() ? '<div id="tokens" class="hidden"></div>' : ''}${hasOrd() ? '<div id="ordpane" class="hidden"></div>' : ''}${hasMb() ? '<div id="mbpane" class="hidden"></div>' : ''}</div>`;
  P.R.innerHTML = `<div class="box" id="sendbox"><h2 id="sendh">Send</h2><div id="sendform"></div>${hasTokens() ? '<div id="tokact" class="hidden"></div>' : ''}${hasOrd() ? '<div id="ordact" class="hidden"></div>' : ''}${hasMb() ? '<div id="mbtact" class="hidden"></div>' : ''}</div>
    <div class="box"><h2>Receive</h2><div id="recv"></div></div>`;
  $('#kbody').dataset.sig = '';
  if (stay) { $('#mbltc').innerHTML = ''; $('#mbrenew').innerHTML = ''; }   // Karten des Protokoll-Besitzers gehoeren zu einer Kette
  accountTag();
  drawChainSelect();
  drawTypes();
  drawKonto();
  drawRecv();
  loadWallets();
  loadCoins();
  sendFormChain();
  if (hasTabs()) coinTabs(); else if (stay) { const pt = (k, t) => { const b = $('#ptabs').querySelector(`[data-p="${k}"]`); if (b) b.textContent = t; }; pt('M', 'Coins'); pt('R', 'Send'); }
  oldBox();
  firstSteps();
  swapSection();
  if (focusAmount && $('#sendform') && ($('#pam') || $('#cam'))) {
    focusAmount = false;
    showPanel('R'); ($('#pam') || $('#cam')).focus();
  }
  namesBox();
  faucetBox();
  ltcActCard();
  renewCard();
}

// Coins von den alten Arcade-Adressen (oldaddr.js, Nutzer 2026-12-25): der Kasten erscheint nur, wenn dort etwas liegt
function oldBox() {
  MG.setup({ api, esc, pep, msg, toast, confirmCard, unlock, acct: () => pot, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; },
    changed: () => { setTimeout(() => { if (area() === 'wallet' && !busyNow) { loadWallets(); loadCoins(); } }, 3000); } });
  OA.setup({ api, esc, pep, msg, toast, confirmCard, unlock, txLink, acct: () => acct, off: () => !!pot?.n, chain: () => curChain, chainParams: () => chainParams, setBusy: (on) => { busyNow = on; },
    changed: () => { setTimeout(() => { if (area() === 'wallet' && !busyNow) loadWallets(); }, 5000); } });
  OA.draw();
  if (wallets && !pot.n) OA.look();   // beim ersten Mal erst nach den Guthaben (loadWallets): das Ableiten haelt die Seite kurz auf
}

// Wallet nach einem neuen Block auffrischen, ohne die Bereiche neu aufzubauen: Konto, Verlauf/Sammlung bzw. Muenzen und die
// ersten Schritte werden an Ort und Stelle ersetzt; Senden (samt Eingaben), Empfangen, Tabs, Filter und Scroll bleiben.
function walletRefresh() {
  if (!$('#chainsel')) return home();
  if (!walletsRun) loadWallets();
  if ($('#coins') && !coinsRun) loadCoins();
  if (!$('#names')?.contains(document.activeElement)) namesBox();
  faucetBox();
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
  sel.querySelectorAll('.csel-item').forEach((b) => { b.onclick = () => { chainMenuOpen = false; pickChain(b.dataset.chain); }; });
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
function setType(t) { walletSwitch(() => store.set(typeKey(curChain), t)); }

/** Geliehene Ketten: steht ihr Index gerade still, sagt die Box warum und bei welchem Block (K4) */
const asOf = (w) => (w.note ? `<p class="msg wait small">${esc(w.note)}${w.as_of ? ` As of block ${esc(Number(w.as_of).toLocaleString('en-US'))}.` : ''}</p>` : '');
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
      <p class="muted">available on this address${a.unconfirmed ? ` · +${pep(a.unconfirmed)} pending` : ''}${newestLeft(a)}</p>
      ${a.immature ? `<p class="muted">+${pep(a.immature)} ${esc(w.unit)} mined, not mature yet (can be sent later)</p>` : ''}
      ${a.maturing ? `<p class="muted">+${pep(a.maturing)} ${esc(w.unit)} from an MWEB peg-out, maturing (${esc(a.maturing_confirmations)}/${esc(a.pegout_maturity)} confirmations) – can be sent after ${esc(a.pegout_maturity)}</p>` : ''}
      ${heldLine(a, w.unit)}${asOf(w)}`;
  } else if (a.error) {
    body = `<p class="big">– <span class="unit">${esc(w.unit)}</span></p><p class="msg wait">${esc(a.error)}</p>`;
  } else if (w.source === 'borrowed') {
    body = `<p class="msg wait">${esc(a.status || 'being read …')}</p>${asOf(w)}`;
  } else {
    // Index zieht nach (User 2026-12-02): der Kontostand bleibt immer stehen, die Info darunter
    const pct = a.tip ? Math.min(100, Math.floor((100 * (a.height || 0)) / a.tip)) : 0;
    const at = esc((a.height || 0).toLocaleString('en-US'));
    const bal = a.confirmed != null ? `<p class="big">${pep(a.confirmed)} <span class="unit">${esc(w.unit)}</span></p>
      <p class="muted">available on this address${a.unconfirmed ? ` · +${pep(a.unconfirmed)} pending` : ''}</p>` : '';
    body = `${bal}<p class="muted small">Index catching up … ${pct}% · block ${at} of ${esc((a.tip || 0).toLocaleString('en-US'))}</p><progress max="100" value="${pct}"></progress>${a.confirmed != null ? `<p class="muted small">${a.kept ? 'This is your last known balance here, it' : `As of block ${at}, it`} may still change. Sending works again once the index is at most 6 blocks behind.</p>` : ''}`;
  }
  const multi = (w.addresses || []).length > 1;
  const total = multi && w.total != null ? totalLine(w) : '';
  el.innerHTML = `<p class="cname">${esc(w.name)} ${src} ${real}</p>${body}${total}${w.source === 'borrowed' && a?.ready ? `<p class="muted small">Borrowed: the coins come from this arcade\'s own index, made from blocks that at least three arcades agree on. Sending goes through the sharers.</p>` : ''}${
    // Nutzer 2026-12-22 (Plan Eigene Knoten): geliehene Ketten haben keinen Ord-Index, dort haelt der Schutz nichts zurueck
    w.source === 'borrowed' ? '<p class="msg warn">Inscriptions are not recognized on borrowed chains: a coin that carries one looks like any other coin here and can be spent when you send.</p>' : ''}`;
  if ($('#unl')) $('#unl').onclick = async () => { busyNow = true; const ok = await unlock($('#acctbox'), 'Password to derive your addresses on all chains:'); busyNow = false; if (ok) { await loadWallets(); walletArea(); } };
  stats([['Available', a?.confirmed != null ? pep(a.confirmed) : '–', w.unit], ['Total', w.total != null ? pep(w.total + mwBal()) : '–', w.unit], ['Source', w.source === 'borrowed' ? 'borrowed' : 'this arcade', ''], ['Network', w.testnet ? 'Testnet' : 'Mainnet', '']]);
}
/** Es fehlen nur die neuesten Bloecke (bis zu LAG): alles bleibt, wie es ist, und in der Zeile unter dem Betrag steht, dass sie
 *  gerade gelesen werden */
function newestLeft(a) {
  const n = a.tip ? a.tip - a.height : 0;
  return n > 0 ? ` · reading the newest ${n > 1 ? `${n} blocks` : 'block'} …` : '';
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
  const w = cw();
  if (isMw()) return drawRecvMw(el, w);
  const addr = ownAddr();
  if (!addr) { el.innerHTML = `<p class="muted">Loading …</p>`; return; }
  const held = pot.n ? '' : isArc() ? A.paysTags(curChain) && me.arc?.tag && `@${me.arc.tag}` : curChain === ACC && me.held;
  el.innerHTML = `<p class="muted">Your ${esc(w?.name || cp()?.name || curChain)} address (${esc(typeName(curType()))})${held ? ` – or simply ${esc(held)}` : ''}.</p>
    <div class="qrbox" id="qr"></div><p class="addr" id="myaddr">${esc(addr)}</p>
    <div class="row"><button type="button" class="alt" id="copy">Copy address</button>${held ? `<button type="button" class="alt" id="copytag">Copy ${esc(held)}</button>` : ''}</div>`;
  try { $('#qr').innerHTML = qrSvg(addr, `QR code of your address ${addr}`); } catch { $('#qr').remove(); }
  $('#copy').onclick = (e) => copy(addr, e.target);
  if ($('#copytag')) $('#copytag').onclick = (e) => copy(held, e.target);
}

// Empfangen mit MWEB: Unteradresse 2 (wie Litecoin Core; 0 Wechselgeld, 1 Peg-in), nur hier abgeleitet
function drawRecvMw(el, w) {
  const addr = MW.address(curChain);
  if (!addr) { el.innerHTML = '<p class="muted">Loading …</p>'; return; }
  el.innerHTML = `<p class="muted">Your ${esc(w?.name || curChain)} address (MWEB).</p>
    <div class="qrbox" id="qr"></div><p class="addr" id="myaddr">${esc(addr)}</p>
    <div class="row"><button type="button" class="alt" id="copy">Copy address</button></div>
    <p class="muted small">Only wallets with MWEB can pay to it. It is made here from your 12 words and never sent to the box${pot.n ? '' : '; a name.tld points to your normal addresses'}.</p>`;
  try { $('#qr').innerHTML = qrSvg(addr, `QR code of your address ${addr}`); } catch { $('#qr').remove(); }
  $('#copy').onclick = (e) => copy(addr, e.target);
}

// "Erste Schritte" (Paket 4): ganz oben, bis alles erledigt ist oder jemand die Liste mit x wegklickt. Jeder Schritt bringt mit, was
// er braucht: den Knopf fuer die ersten Coins, das Feld fuer den Namen. Solange er hier offen ist, steht er weiter unten nicht noch
// einmal (Faucet, Name). Geschenkte Coins und Name gehoeren Account 1
/** Was noch offen ist: {coins, name, app}; null, wenn die Liste nicht zu sehen ist (auch ohne Antwort: "0" waere dann geraten) */
function stepsOpen() {
  if (!me || !acct || isArc() || pot.n || !accOpen() || silent(me) || K.marks.get('steps', 'hide')) return null;
  const s = { coins: !(me.confirmed + me.unconfirmed > 0), name: !me.held, app: !store.get('arcade-recent-apps', []).length };
  if (s.coins || s.name) { if (!K.marks.get('steps', 'new')) K.marks.set('steps', 'new', 1); return s; }
  return s.app && K.marks.get('steps', 'new') ? s : null;   // wer schon beides hat und die Liste nie brauchte, ist nicht neu hier
}
/** Wie es um das Faucet steht: {free} oder {why: ein Satz} */
function faucetNow() {
  const f = faucetSeen;
  if (!f) return { why: 'Asking the faucet …' };
  if (f.off || f.balance == null) return { why: 'The faucet cannot be reached right now.' };
  if (f.wait_until > f.now) return { why: `This account or your internet connection already got coins today. Next in ${inTime(f.wait_until - f.now)}.` };
  if (f.balance < f.claim + 1e4) return { why: `The faucet is empty. Next refill in ${inTime(f.next_fill - f.now)}.` };
  return { free: true };
}
function firstSteps() {
  const el = $('#steps');
  if (!el || el.querySelector('.ask')) return;
  if (isArc()) { if (pot?.n) putHtml(el, ''); else A.firstSteps(); return; }
  const s = stepsOpen();
  if (!s) return putHtml(el, '');
  const fc = faucetNow(), gift = `${faucetSeen?.claim ? pep(faucetSeen.claim) : '0.1'} ${HU}`, coming = MT.claiming(ACC);
  // den Namen gibt es, sobald eine Gebuehr bezahlt werden kann: mit Coins im Block, mit denen vom Faucet auch schon davor
  const can = me.confirmed > 0 || !!faucetTx || (s.coins && fc.free);
  const items = [
    [!s.coins, 'Get your first coins', `<div class="row tight">${fc.free ? `<button type="button" class="sm" id="fsget">Get ${esc(gift)}</button>` : ''}<button type="button" class="alt sm" id="fsaddr">Copy address</button></div>
      <p class="muted small">${esc(fc.free ? `Free ${HU} from this arcade, once every 24 hours.` : `${fc.why} Someone who has ${HU} can also send some to your address.`)}</p>`],
    [!s.name, 'Choose your name', coming ? `<p class="msg wait small">${esc(MT.claimText(coming))}</p>`
      : `<div class="inrow"><input id="fsname" aria-label="Your name" autocapitalize="none" spellcheck="false" maxlength="32" placeholder="your name"><span class="muted">.${MT.PUBLIC_TLD}</span><button type="button" class="${s.coins ? 'alt ' : ''}sm" id="fsgo" ${can ? '' : 'disabled'}>${s.coins && fc.free ? 'Get it free' : 'Get it'}</button></div>
        <p class="msg muted small" id="fsm"></p><p class="muted small">${can ? s.coins ? `The faucet pays: coins and name in one step.` : 'Others pay and write to it.' : s.coins ? `It needs a little ${HU} for the network fee.` : 'Your coins arrive with the next block, then you can get your name here.'}</p>`],
    [!s.app, 'Open your first app', '<div class="row tight"><button type="button" class="alt sm" id="fsapps">Go to apps</button></div>'],
  ];
  const html = `<div class="box firststeps"><h2>First steps <span class="hx">${items.filter((x) => x[0]).length} of ${items.length}</span><button type="button" class="x" id="fsx" aria-label="Hide this list" title="Hide this list">×</button></h2>
    <ol class="steps">${items.map(([done, t, more], i) => `<li class="${done ? 'done' : ''}"><span class="ck" aria-hidden="true">${done ? '✓' : i + 1}</span><div class="st"><span>${esc(t)}</span>${done ? '' : more}</div></li>`).join('')}</ol></div>`;
  if (el._html === html) return;
  const back = holdField('#fsname');
  putHtml(el, html);
  const box = el.querySelector('.box'), on = (sel, h) => { const b = $(sel); if (b) b.onclick = h; };
  on('#fsx', () => { K.marks.set('steps', 'hide', 1); firstSteps(); faucetBox(); namesBox(); });
  on('#fsaddr', (e) => copy(me.address, e.target, null));
  on('#fsget', (e) => coinsFree(box, e.target));
  on('#fsapps', () => { location.hash = 'apps'; });
  if ($('#fsname')) {
    nameField($('#fsname'), $('#fsm'));
    $('#fsname').onkeydown = (e) => { if (e.key === 'Enter' && !$('#fsgo').disabled) $('#fsgo').click(); };
    on('#fsgo', () => getName(box, $('#fsname').value, s.coins && fc.free));
  }
  back();
}
/** Was in einem Feld steht, uebersteht das Neuzeichnen: vorher merken, die zurueckgegebene Funktion setzt es danach ein */
function holdField(sel) {
  const i = $(sel), k = i && { v: i.value, on: document.activeElement === i, at: i.selectionStart };
  return () => {
    const n = $(sel);
    if (!n || !k) return;
    if (k.v) { n.value = k.v; n.oninput?.(); }
    if (k.on) { n.focus({ preventScroll: true }); n.setSelectionRange(k.at, k.at); }
  };
}
/** Ein Feld fuer einen Namen auf .lwq: beim Tippen steht in `out`, ob er noch frei ist */
function nameField(inp, out) {
  let t = null;
  const say = (text, cls) => { out.className = `msg ${cls} small`; out.textContent = text; };
  inp.oninput = () => {
    clearTimeout(t);
    const v = inp.value.trim().toLowerCase();
    if (!v) return say('', 'muted');
    if (!/^[a-z0-9_-]{1,32}$/.test(v)) return say('1–32 of a–z, 0–9, - and _', 'err');
    t = setTimeout(async () => {
      try {
        const [tl, ip] = await Promise.all([tldThere || mb('mb_tld', [MT.PUBLIC_TLD]).then((x) => (tldThere = !!x)), mb('mb_ip', [MT.PUBLIC_TLD, v])]);
        if (inp.isConnected && inp.value.trim().toLowerCase() === v) say(!tl ? `.${MT.PUBLIC_TLD} does not exist yet – claim it first (MoonBrix tab → TLDs)` : ip ? `${v}.${MT.PUBLIC_TLD} is taken` : `${v}.${MT.PUBLIC_TLD} is free ✓`, !tl || ip ? 'err' : 'ok');
      } catch (e) { say(e.message, 'err'); }
    }, 350);
  };
}
/** Den Namen holen. Wer noch keine Coins hat (`free`), bekommt sie im selben Zug aus dem Faucet: eine Karte fuer alles */
async function getName(box, raw, free = false) {
  mtSetup();
  try { await MT.claimName(box, raw, ACC, { coins: free ? { amount: faucetSeen.claim, get: claimCoins } : null, parent: me.confirmed > 0 ? '' : faucetTx }); } catch (e) { msg(box, e.message); }
  firstSteps(); faucetBox();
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
const memAddrs = new Map();   // Kotia-Adresse eines Accounts -> seine Adressen auf allen Ketten
let paramsRun = null;
async function loadParams(again = false) {
  if (chainParams && !again) return chainParams;
  paramsRun ??= api('/api/chainparams').then((r) => { chainParams = r; }).finally(() => { paramsRun = null; });
  await paramsRun;
  return chainParams;
}
/** Die gewaehlte Adresse, hier aus den 12 Woertern abgeleitet: sie steht fest, bevor die Box zum ersten Mal antwortet */
const ownAddr = () => (me && pot && memAddrs.get(pot.address)?.[curChain]?.[curType()]) || null;
let addrsRun = null;
async function myAddrs(who = pot) {
  if (!me || !who) return {};
  await loadParams();
  const mine = () => memAddrs.get(who.address) || {}, missing = () => (chainParams.chains || []).some((c) => !mine()[c.chain]);
  if (missing()) {
    // erst den Browser zeichnen lassen, dann rechnen; wer gleichzeitig wartet, bekommt dasselbe Ergebnis
    if (addrsRun?.who !== who) addrsRun = { who, run: new Promise((ok) => setTimeout(ok, 0)).then(() => { if (missing()) memAddrs.set(who.address, W.allAddresses(who, chainParams.chains || [])); }).finally(() => { if (addrsRun?.who === who) addrsRun = null; }) };
    await addrsRun.run;
  }
  const have = mine();
  // nur die waehlbaren Typen gehen an die Box (Taproot bleibt im Browser, fuer spaeter)
  const send = {};
  for (const [k, v] of Object.entries(have)) send[k] = { legacy: v.legacy, nested: v.nested, native: v.native };
  return send;
}
// walletsRun: wie viele Fragen laufen; walletsTurn/Done: eine alte Antwort ueberholt keine neue
let walletsRun = 0, walletsTurn = 0, walletsDone = 0, walletsAt = 0;
/** Kam laenger nichts Neues, steht da, wie alt die Zahlen sind (K5: frueher blieb das still) */
function stale(failed) {
  const el = $('#stale'), min = Math.floor((Date.now() - walletsAt) / 60000);
  if (!el) return;
  const t = !failed ? '' : !walletsAt ? 'Your balances cannot be read right now. Trying again …' : min >= 1 ? `Last update ${min} min ago. Trying again …` : '';
  el.textContent = t;
  el.classList.toggle('hidden', !t);
}
/** Liegt der Index mehr als ein paar Bloecke zurueck, nennt der Knoten gar keine Coins. Dann bleibt der letzte Stand dieses Tabs
 *  stehen (Nutzer 2026-12-02: der Kontostand bleibt immer stehen), als solcher benannt */
function keepLast(got) {
  for (const w of got.wallets || []) {
    const old = wallets?.wallets?.find((x) => x.chain === w.chain), list = w.addresses || [];
    for (const a of list) {
      const o = old?.addresses?.find((x) => x.address === a.address);
      if (a.ready || a.error || a.height == null || a.confirmed != null || o?.confirmed == null) continue;
      Object.assign(a, { confirmed: o.confirmed, unconfirmed: o.unconfirmed, immature: o.immature, coins: o.coins, kept: true });
    }
    if (w.total == null && old?.total != null && list.some((a) => a.kept) && list.every((a) => a.confirmed != null)) Object.assign(w, { total: old.total, total_unconfirmed: old.total_unconfirmed });
  }
  return got;
}
async function loadWallets() {
  const turn = ++walletsTurn, who = pot, asked = Date.now();
  let got;
  walletsRun++;
  try { got = await api('/api/wallets', { addrs: await myAddrs(who) }); } catch { if (pot === who) stale(true); return; } finally { walletsRun--; }
  if (!me || !acct || pot !== who) { if (acct && got && who?.words === acct.words) walletsOf.set(who.address, got); return; }   // inzwischen ist ein anderer Account offen
  if (turn < walletsDone) return;
  walletsDone = turn; walletsAt = Date.now(); stale(false);
  const open = accOpen();
  wallets = keepLast(got);
  walletsOf.set(who.address, wallets);
  // eine Kette, die es beim Entsperren noch nicht gab: ihre Parameter holen, der naechste Takt leitet dann die Adressen ab
  if (acct && got.wallets?.some((w) => w.needs_unlock)) loadParams(true).catch(() => {});
  head();
  if (area() !== 'wallet' || !$('#chainsel')) return;
  // die gemerkte Kette gibt es hier nicht (mehr): neu aufbauen mit der, die die Auswahl zeigt
  if (curChain !== ACC && wallets.wallets?.length && !cw()) return walletArea();
  drawChainSelect();
  drawTypes();
  if (!pot.n) OA.look();
  AC.look();
  // erst jetzt ist das Konto offen (direkt nach der Anmeldung): Names-Box und erste Schritte standen noch auf "unlock"
  if (accOpen() !== open) { namesBox(); firstSteps(); faucetBox(); }
  const before = $('#kbody')?.dataset.sig, w = cw(), a = curAddr();
  const sig = JSON.stringify([w?.total, w?.total_unconfirmed, w?.note, w?.as_of, w?.needs_unlock, a?.ready, a?.confirmed, a?.unconfirmed, a?.immature, a?.maturing, a?.maturing_confirmations, a?.held, a?.held_unchecked, a?.status, a?.address, a?.error, !a?.tip ? 0 : a.ready ? newestLeft(a) : Math.floor((100 * (a.height || 0)) / a.tip)]);
  if (before !== sig) {
    drawKonto(); drawRecv();
    if ($('#kbody')) $('#kbody').dataset.sig = sig;
    if (coinsAsked < asked) loadCoins();   // geaendert, seit die Liste zuletzt gefragt hat (z. B. nach dem Senden)
    coinTabsRefresh();
  } else if (a && !a.ready) drawKonto();   // der Index zieht nach: die Blockzahl geht mit
  sendFormFresh();
}

// Mitte: die unverbrauchten Muenzen der gewaehlten Adresse
// Muenzen der gewaehlten Adresse, live (User 2026-12-08): mit dem Mempool (unbestaetigt), alle 15 s neu (freshen). Liegt der
// Index zurueck oder antwortet eine Kette gerade nicht, bleibt die letzte Liste stehen und der Grund darueber (Nutzer 2026-12-26)
let coinsRun = 0, coinsTurn = 0, coinsAsked = 0;
const coinsSeen = new Map();   // "Kette Adresse" -> letzte Antwort, nur in diesem Tab
const forgetWallet = () => { wallets = null; walletsAt = 0; walletsOf.clear(); coinsSeen.clear(); spots.clear(); };
const LAG = 6;                 // so weit darf der Index zurueckliegen, ohne dass etwas anders ist (Box: SEND_LAG)
/** Die Liste nur neu zeichnen, wenn sie sich geaendert hat */
/** Nur zeichnen, was sich geaendert hat: sonst springt die Liste und Markiertes geht verloren */
const putHtml = (el, html) => { if (el._html !== html) { el.innerHTML = html; el._html = html; } };
async function loadCoins() {
  const el = $('#coins');
  if (!el) return;
  if (isMw()) { coinsTurn++; el.dataset.id = 'mweb'; MG.draw($('#coinmerge'), null, []); drawCoinsMw(); MW.update(curChain); return; }
  const turn = ++coinsTurn, chain = curChain, here = () => turn === coinsTurn && el.isConnected;
  // eine andere Adresse als eben: sofort ihr letzter Stand, sonst "Loading …"; nie die Coins der vorigen
  const show = (address) => {
    const id = `${chain} ${address}`, old = address && coinsSeen.get(id);
    if (el.dataset.id === id) return old;
    el.dataset.id = id;
    if (old) drawCoins(el, old, address); else { MG.draw($('#coinmerge'), null, []); putHtml(el, `<p class="muted">${acct ? 'Loading …' : 'Unlock first (in the wallet on the left).'}</p>`); }
    return old;
  };
  show(ownAddr());
  coinsAsked = Date.now(); coinsRun++;
  try {
    await myAddrs().catch(() => {});   // beim ersten Mal leitet der Browser sie hier ab
    if (!here()) return;
    if (!$('#myaddr')) drawRecv();
    const address = ownAddr(), id = `${chain} ${address}`, old = show(address);
    if (!address) return;
    let r;
    try { r = await api(`/api/coins?chain=${encodeURIComponent(chain)}&addr=${encodeURIComponent(address)}&show=1`); } catch (e) {
      const lag = /still catching up/.test(e.raw || '');
      if (here()) drawCoins(el, old || null, address, lag ? `This arcade is still reading new blocks of this chain. ${old ? 'This is the last known list.' : 'Your coins appear after that.'}` : e.message);
      return;
    }
    coinsSeen.set(id, r);
    if (here()) drawCoins(el, r, address);
  } finally { coinsRun--; }
}
/** Die Liste zeichnen; `why`: warum es gerade keine neue gibt */
function drawCoins(el, r, address, why = '') {
  const n = (x) => esc(Number(x).toLocaleString('en-US'));
  const late = r?.height != null && r.tip - r.height > LAG;
  const top = why ? `<p class="msg wait">${esc(why)}</p>`
    : late ? `<p class="msg wait small">Index catching up: block ${n(r.height)} of ${n(r.tip)}. The newest coins may still be missing here.</p>` : '';
  if (!r) return putHtml(el, top);
  const unit = curUnit();
  MG.draw($('#coinmerge'), !late && acct ? { chain: curChain, address, type: curType() } : null, late ? [] : r.coins);
  if (!r.coins.length) {
    return putHtml(el, `${top}<div class="empty"><p>No coins on this address yet.</p><p class="muted">Share it (right, Receive) – or pick another address type above.</p></div>`);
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
  putHtml(el, `${top}<div class="list log">${rows.map((c) => `${open(c)}<div><b>Coin</b> ${c.confirmations === 0 ? '<span class="tag wait">unconfirmed</span>' : ''}${mineTag(c)}${pegTag(c)}${heldTag(c)}<div class="muted small"><span class="mono">${c.height ? `Block ${esc(Number(c.height).toLocaleString('en-US'))}` : c.confirmations ? `${esc(c.confirmations)} confirmations` : 'waiting for the block'}</span> · <span class="mono">${esc(String(c.txid).slice(0, 16))}…:${esc(c.vout)}</span></div></div>
    <div class="amt pos">${pep(c.sats)} <small>${esc(unit)}</small></div>${close(c)}`).join('')}</div>`);
}

// Mitte mit MWEB: eigene Coins + vollstaendige History aus dem Scan hier (neu gezeichnet, waehrend der Scan laeuft)
function drawCoinsMw() {
  const el = $('#coins');
  if (!el) return;
  putHtml(el, MW.coinsHtml(curChain, curUnit()));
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

/** Betrag, "All" und Gebuehr der beiden Sende-Formulare (`k`: 'c' normal, 'm' MWEB). Was getippt ist, steht im Entwurf der Kette
 *  und uebersteht jeden Wechsel; die Gebuehr ist mit dem Vorschlag fuer den naechsten Block belegt (kit.js) */
function moneyFields(k, chain, unit) {
  const d = draft4(chain), at = `${pot?.n || 0} ${curType()}`, am = $(`#${k}am`), allB = $(`#${k}all`), feeI = $(`#${k}fee`);
  if (d.all && d.allAt !== at) d.all = false;   // "All" meint die Coins dieser Adresse, nicht die der naechsten
  const show = () => {
    allB.classList.toggle('on', d.all); allB.setAttribute('aria-pressed', String(d.all));
    am.disabled = d.all;
    K.put(am, d.all ? 'all (minus fee)' : d.amount);
  };
  K.numLine(am, unit);
  am.oninput = () => { if (!d.all) d.amount = am.value; };
  allB.onclick = () => { d.all = !d.all; d.allAt = at; show(); };
  if (d.fee) feeI.value = d.fee;
  const fee = K.feeField({ input: feeI, hint: $(`#${k}feehint`), use: $(`#${k}feeuse`), chain, changed: (v) => { d.fee = v; } });
  show();
  return { d, fee, sats: () => { const v = K.sats(am, 'Please enter an amount, or press “All”.'); if (v <= 0n) throw new Error('Please enter an amount, or press “All”.'); return v; },
    /** gesendet: der naechste faengt leer an, wieder mit dem Vorschlag als Gebuehr */
    clear: () => { Object.assign(d, { to: '', amount: '', all: false, fee: '' }); sendName = ''; } };
}
const feeHtml = (k) => `<label for="${k}fee">Network fee (sat/vByte)</label><div class="inrow"><input id="${k}fee" inputmode="decimal" autocomplete="off"><button type="button" class="link hidden" id="${k}feeuse">Use suggestion</button></div>
    <p class="muted small feebox" id="${k}feehint">Loading the fee level …</p>`;
/** "Sent: 5 DOGE (abc…). It arrives with the next block." – oder was die Seite sonst weiss */
const sentText = (what, r, rate, lv) => `${r.found ? 'It went out' : 'Sent'}: ${what} (${String(r.txid).slice(0, 12)}…). ${K.arrival(rate, lv)}`;
/** Kann die gewaehlte Adresse gerade senden, und wenn nicht: warum */
function sendState() {
  // auch mit Geld, das noch auf seinen Block wartet: eigenes Wechselgeld nimmt die Box schon, bei fremdem sagt sie den Grund (D4)
  const a = curAddr(), can = !!(a?.ready && (a.confirmed > 0 || a.unconfirmed > 0));
  // antwortet der Knoten nicht, steht hier sein Grund und nicht "no balance" (K2)
  return { can, why: can ? '' : !a ? 'Loading your balance …' : a.error || (!a.ready && a.confirmed ? 'Sending works again once the index is at most 6 blocks behind.' : !a.ready && a.status) || 'Sending works once this address has a balance.' };
}
/** Wovon die Texte im Formular abhaengen */
const sendAt = () => JSON.stringify([pot?.n || 0, curChain, curType(), curUnit(), cw()?.name || cp()?.name, cw()?.testnet ?? cp()?.testnet]);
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
// Gebuehr: voreingestellt der Vorschlag fuer den naechsten Block, aendern kann sie der Nutzer immer (Nutzer 2026-12-26), im
// Feld und noch in der Bestaetigungs-Karte. "Alles senden": die ganze Adresse minus Gebuehr.
function sendFormChain() {
  const el = $('#sendform'), w = cw();
  if (isMw()) return sendFormMw(el);
  const unit = curUnit(), name = w?.name || cp()?.name || curChain, mainnet = !(w?.testnet ?? cp()?.testnet);
  const { can, why } = sendState();
  el.dataset.at = sendAt();
  const tagsHere = isArc() && A.paysTags(curChain);   // Arcade-Ebene: tARC und tPEP gehen an @namen
  el.innerHTML = `<p class="muted">${esc(unit)} from your ${esc(typeName(curType()))} address to a ${esc(name)} address.${mainnet ? ' <span class="tag warnt">real money</span>' : ''}</p>
    <label for="cto">To (${tagsHere ? '@name' : 'name.tld'} or ${esc(name)} address${MW.CHAINS.includes(curChain) ? ', or an MWEB address: peg-in' : ''})</label><input id="cto" autocapitalize="none" spellcheck="false" placeholder="${tagsHere ? '@name' : 'name.tld'} or address">
    <p class="msg muted small" id="ctom"></p><div class="chips own" id="cown"></div>
    <label for="cam">Amount (${esc(unit)})</label><div class="inrow"><input id="cam" inputmode="decimal" placeholder="e.g. 0.5"><button type="button" class="alt sm" id="call" ${can ? '' : 'disabled'}>All</button></div>
    ${feeHtml('c')}
    <div class="row"><button type="button" id="csend" ${can ? '' : 'disabled'}>Next</button></div>
    <p class="muted small${can ? ' hidden' : ''}" id="cwhy">${esc(why)}</p>`;
  const chainNow = curChain, m = moneyFields('c', chainNow, unit);
  $('#cto').value = draftTo(chainNow);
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
  if ($('#cto').value) checkCto();
  AC.own($('#cown'), $('#cto'), chainNow);
  $('#csend').onclick = async () => {
    const box = $('#sendbox'), typed = $('#cto').value.trim(), { all } = m.d;
    let to = typed, want, rate;
    const who = pot;   // von diesem Account geht es ab, auch wenn waehrenddessen ein anderer geoeffnet wird
    if (!to) return msg(box, `Please enter ${tagsHere ? 'an @name' : 'a name.tld'} or an address.`);
    try { want = all ? 0n : m.sats(); rate = m.fee.rate(); } catch (e) { return msg(box, e.message); }
    busyNow = true; busy($('#csend'), true);
    try {
      if (!await unlock(box, 'To send, I need your password (it signs the transaction):')) return;
      msg(box, 'Building the transaction …', 'wait');
      const tag = tagsHere && A.isTag(typed) ? await A.payTo(chainNow, typed) : null;
      if (tag) to = tag.address;
      const from = curAddr().address, type = curType(), c = cp();
      const key = W.keyFor(who, c, type);
      if (W.addressOf(c, type, key) !== from) throw new Error('This address does not match your words – nothing sent.');
      // Gebuehr ohne Schaetzung (User 2026-12-01): 1. Durchlauf ohne Gebuehr bauen und signieren, die echte Groesse in vByte
      // ablesen; Gebuehr = vByte x Satz + 1 sat; 2. Durchlauf mit dieser Gebuehr neu bauen und signieren. Aendert sich die
      // Groesse dabei (z. B. Wechselgeld faellt weg), wird noch einmal gemessen. Erst die fertige sieht der Nutzer.
      // Peg-in (MWEB, Nutzer 2026-12-21): zuerst der MWEB-Teil hier im Browser (sein Kernel steht im Ausgang OP_9 <Kernel>);
      // Litecoin zaehlt je Peg-in 41 vByte mehr (GetTransactionWeight): die zahlt die MWEB-Gebuehr (Nutzer 2026-12-22), der
      // normale Teil hat so genau den gewaehlten Satz; die MWEB-Gebuehr kommt oben auf den Betrag
      const pegin = MW.CHAINS.includes(chainNow) && MW.isAddress(chainNow, to);
      if (pegin && all) { msg(box, '“All” does not work for a peg-in – please enter an amount.'); return; }
      for (;;) {   // aendert der Nutzer die Gebuehr in der Karte, wird mit ihr neu gebaut
      let part = null;
      if (pegin) {
        msg(box, 'Building the MWEB part (range proof, signatures) …', 'wait');
        part = await MW.peginPart(chainNow, to, want, rate);
      }
      // Peg-in: der Ausgang OP_9 traegt Betrag + MWEB-Gebuehr, damit auf MWEB genau der Betrag ankommt
      const build = (fee) => api('/api/chainpay', all ? { chain: chainNow, from, to, all: true, fee } : { chain: chainNow, from, to, amount: MW.amount(part ? part.pegin : want), fee, ...(part ? { pegin: part.kernel } : {}) });
      let fee = 0, offer, signed;
      for (let n = 0; n < 5; n++) {
        offer = await build(fee);
        signed = W.signMeasured(offer.tx, key, offer.kind);
        const least = Math.ceil(signed.vsize * rate) + 1;
        if (fee >= least) break;
        fee = least;
      }
      if (part && (offer.tx.pegin !== part.kernel || BigInt(offer.tx.outputs[0].value) !== part.pegin)) throw new Error('The peg-in offer does not match the MWEB part – nothing sent.');
      msg(box, '', 'muted');
      const paid = offer.tx.outputs[0].value, total = paid + offer.tx.fee;
      // Peg-in: gezeigt wird, was auf MWEB ankommt (die MWEB-Gebuehr steht extra und ist im Total)
      const shown = part ? Number(part.arrives) : paid;
      if (!all && !part && BigInt(paid) !== want) throw new Error('The box offered a different amount – nothing sent.');
      if (tag && offer.to !== to) throw new Error('The box offered a different recipient – nothing sent.');
      const whom = tag ? `@${tag.tag} (${offer.to})` : offer.to_tag ? `${offer.to_tag} (${offer.to})` : AC.nameOf(offer.to) ? `${AC.nameOf(offer.to)} (${offer.to})` : offer.to;
      const ok = await confirmCard(box, `${offer.all ? 'All: ' : ''}${part ? 'Peg-in: ' : ''}Send ${pep(shown)} ${offer.unit} to ${whom}?`,
        [['Chain', name], ['From', `${AC.top() ? `Account ${who.n + 1}: ` : ''}${from} (${W.TYPE_NAMES[type]})`], ['Amount', `${pep(shown)} ${offer.unit}`],
          ...(part ? [['Kind', 'Peg-in (into MWEB)'], ['Arrives on MWEB', `${MW.amount(part.arrives)} ${offer.unit}`], ['MWEB fee', `${MW.amount(part.fee)} ${offer.unit} on top`]] : []),
          ['Fee', `${pep(offer.tx.fee)} ${offer.unit} for ${signed.vsize} vByte`],
          ['Total', `${pep(total)} ${offer.unit}`], ...(offer.all ? [['After', offer.left || curAddr()?.immature ? `coins that are not mature stay${offer.left ? `, and ${offer.left} small ones (too many for one transaction)` : ''}` : offer.held_coins || offer.held_unchecked ? 'only the coins held back stay' : 'the address is empty']] : []),
          ...(offer.all && (offer.held_coins || offer.held_unchecked) ? [['Held back', [offer.held_coins ? `${offer.held_coins} coin${offer.held_coins === 1 ? '' : 's'} (${pep(offer.held)} ${offer.unit}) with ${offer.held_what || 'an inscription'} – not sent` : '', offer.held_unchecked ? `${offer.held_unchecked} not checked for inscriptions yet – not sent` : ''].filter(Boolean).join('; ')]] : [])],
        'Send', { chain: chainNow, fee: { rate, level: m.fee.level() } });
      if (!ok) { msg(box, 'Cancelled.', 'muted'); return; }
      if (ok.rate) { rate = ok.rate; if ($('#cfee')?.isConnected) K.put($('#cfee'), String(rate)); msg(box, 'Building the transaction …', 'wait'); continue; }
      const r = await K.sendTx('/api/chainsend', { offer: offer.offer, hex: part ? MW.attach(signed.hex, part) : signed.hex }, { chain: chainNow, note: (t) => msg(box, t, 'wait') });
      if (part) await MW.peginSent(chainNow, to, part, r.txid, want);
      msg(box, '', 'muted');
      toast(sentText(`${pep(shown)} ${offer.unit}`, r, rate, m.fee.level()));
      m.clear();
      if (el.isConnected) el.dataset.at = '';   // das Formular faengt leer an (sendFormFresh unten)
      setTimeout(() => { if (area() === 'wallet' && !busyNow) loadWallets(); }, 5000);
      return;
      }
    } catch (e) { msg(box, e.message); toast(e.message, 'err'); } finally { busyNow = false; busy($('#csend'), false); sendFormFresh(); }
  };
}



// MWEB senden (Nutzer 2026-12-21, Plan /state/log/mweb-senden-plan-2026-12-21.md): von den MWEB-Coins an eine MWEB-Adresse
// (MWEB -> MWEB) oder an eine normale Adresse / name.tld (Peg-out). Gebaut und signiert wird ganz hier (mweb.js); die Box
// gibt die fertige Transaktion nur an ihren Knoten weiter. Gebuehr wie Litecoin.
function sendFormMw(el) {
  const unit = curUnit(), name = cw()?.name || cp()?.name || curChain, mainnet = !(cw()?.testnet ?? cp()?.testnet);
  const s = MW.summary(curChain);
  const can = !!(s?.ready && s.balance > 0n);
  el.dataset.mwcan = String(can);
  el.innerHTML = `<p class="muted">${esc(unit)} from your MWEB coins: to an MWEB address (stays private), or to a normal ${esc(name)} address or name.tld (peg-out: arrives in the next block, spendable there after 6 blocks).${mainnet ? ' <span class="tag warnt">real money</span>' : ''}</p>
    <label for="mto">To (MWEB address, name.tld or ${esc(name)} address)</label><input id="mto" autocapitalize="none" spellcheck="false" placeholder="${esc(MW.HRP[curChain] || 'tmweb')}1… / name.tld / address">
    <p class="msg muted small" id="mtom"></p><div class="chips own" id="mown"></div>
    <label for="mam">Amount (${esc(unit)})</label><div class="inrow"><input id="mam" inputmode="decimal" placeholder="e.g. 0.5"><button type="button" class="alt sm" id="mall" ${can ? '' : 'disabled'}>All</button></div>
    ${feeHtml('m')}
    <p class="muted small">The MWEB fee is counted as Litecoin does: 100 vByte per MWEB weight (a payment with change weighs 39, at 1 sat/vByte 3,900 sat); a peg-out also pays the bytes of its output.</p>
    <div class="row"><button type="button" id="msend" ${can ? '' : 'disabled'}>Next</button></div>
    ${can ? '' : `<p class="muted small">${s?.ready ? 'Sending works once there is a balance on MWEB.' : 'Sending works once your MWEB coins are scanned.'}</p>`}`;
  const chainNow = curChain, m = moneyFields('m', chainNow, unit);
  $('#mto').value = draftTo(chainNow);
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
  $('#mto').oninput = () => { setDraftTo(chainNow, $('#mto').value); clearTimeout(toTimer); toTimer = setTimeout(checkTo, 350); };
  if ($('#mto').value) checkTo();
  AC.own($('#mown'), $('#mto'), chainNow, 'mweb');
  $('#msend').onclick = async () => {
    const box = $('#sendbox'), to = $('#mto').value.trim(), { all } = m.d;
    let want, rate;
    const who = pot;
    if (!to) return msg(box, 'Please enter an MWEB address, a name.tld or an address.');
    try { want = all ? 0n : m.sats(); rate = m.fee.rate(); } catch (e) { return msg(box, e.message); }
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
        if (!all && want < dust) throw new Error(`Too little: at least ${MW.amount(dust)} ${unit} (dust limit for this address).`);
      }
      for (;;) {
      const p = MW.plan(chainNow, { n: who.n, pegout, amount: want, all, rate });
      if (pegout && p.amount < dust) throw new Error(`Too little after the fee: at least ${MW.amount(dust)} ${unit} (dust limit for this address).`);
      const ok = await confirmCard(box, `${all ? 'All: ' : ''}Send ${MW.amount(p.amount)} ${unit} to ${AC.nameOf(to) ? `${AC.nameOf(to)} (${whom})` : whom}?`,
        [['Chain', name], ['From', AC.top() ? `your MWEB coins of Account ${who.n + 1}` : 'your MWEB coins'], ['Kind', pegout ? 'Peg-out (MWEB → normal address)' : 'MWEB → MWEB'], ['Amount', `${MW.amount(p.amount)} ${unit}`],
          ['Fee', `${MW.amount(p.fee)} ${unit}`],
          ['Total', `${MW.amount(p.amount + p.fee)} ${unit}`], ['Change', p.change > 0n ? `${MW.amount(p.change)} ${unit} back to your MWEB` : 'none'],
          ['Arrives', pegout ? 'in the next block, spendable there after 6 blocks' : 'with the next block']],
        'Send', { chain: chainNow, fee: { rate, level: m.fee.level() } });
      if (!ok) { msg(box, 'Cancelled.', 'muted'); return; }
      if (ok.rate) { rate = ok.rate; if ($('#mfee')?.isConnected) K.put($('#mfee'), String(rate)); continue; }
      msg(box, 'Building the MWEB transaction (range proofs, signatures) …', 'wait');
      const r = await MW.send(chainNow, { to, pegout, p, note: (t) => msg(box, t, 'wait') });
      msg(box, '', 'muted');
      toast(sentText(`${MW.amount(p.amount)} ${unit}`, r, rate, m.fee.level()));
      m.clear();
      if (el.isConnected && isMw()) sendFormMw(el);
      return;
      }
    } catch (e) { msg(box, e.message); toast(e.message, 'err'); } finally { busyNow = false; busy($('#msend'), false); }
  };
}

// ------------------------------------------------------------------ D: Apps (auch fuer Gaeste) – Suche/Filter/Zuletzt · Karten · Details
let appsCache = null, appsAsk = null;
let appFilter = 'all', appQuery = '', appSel = null;   // appSel: Kennung der gewaehlten App
/** Die Apps dieser Arcade, aus dem Gedaechtnis des Tabs; `fresh` fragt neu (beim Oeffnen des Bereichs) */
async function loadApps(fresh = false) {
  if (appsCache && !fresh) return appsCache;
  appsAsk ??= api('/api/apps').then((r) => { appsCache = r.apps || []; return appsCache; }).finally(() => { appsAsk = null; });
  return appsAsk;
}
// Kennung und Link einer App bleiben ueber alle Versionen gleich (/app/?app=<Kennung>, Admin apps.rs; D10, PAE6); die Karte
// (card) wechselt mit jeder Version, an ihr haengt nur die Zustimmung zum Wallet
const appKey = (a) => String(a.url || a.card || a.name);
const isApp = (a, k) => appKey(a) === k || a.card === k;   // "zuletzt geoeffnet" kannte frueher nur die Karte
const openUrl = (a) => esc(a.url || `/app/?id=${a.card}`);
/** Von wem eine App ist: sein Name, sonst seine kurze Adresse; "this box" sind nur Apps, die hier laufen (E1) */
const maker = (a) => a.by || (a.card ? (a.creator ? `${String(a.creator).slice(0, 10)}…` : 'unknown') : 'this box');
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
  P.L.innerHTML = `${me ? '<div class="box"><h2>Your apps</h2><p class="muted small">Put a game or app on Kotia, Litecoin, Bitcoin, Litecoin Testnet or Bitcoin Testnet – under one of your names.</p><div class="row"><button type="button" class="alt" id="uppub">Publish an app</button></div></div>' : ''}
    <div class="box"><h2>Recently opened</h2><div id="recent"><p class="muted small">Loading …</p></div></div>
    <div class="box"><h2>This arcade <span class="hx">wallet only with consent</span></h2><div class="gauges" id="gg"></div></div>
    <div class="box fill"><h2>Makers <span class="hx">click = search</span></h2><div class="mbars" id="mk"></div></div>`;
  P.M.innerHTML = `<div class="box"><div class="bhead"><h2>Apps</h2>
      <input id="aq" type="search" placeholder="Name or description" value="${esc(appQuery)}" aria-label="Search apps">
      <div class="chips" id="af"><button type="button" data-f="all">All</button><button type="button" data-f="wallet">With wallet</button><button type="button" data-f="box">On the box</button></div></div>
      <div id="applist"><p class="muted">Loading …</p></div></div>`;
  P.R.innerHTML = '<div class="box" id="appinfo"><h2>Details</h2><p class="muted">Pick an app.</p></div><div id="pubbox" class="hidden"></div>';
  // das Formular hat seinen eigenen Kasten und wird nur ausgeblendet: Getipptes und gewaehlte Dateien bleiben (E12)
  const pub = (on) => { $('#pubbox').classList.toggle('hidden', !on); $('#appinfo').classList.toggle('hidden', on); };
  if ($('#uppub')) $('#uppub').onclick = async () => {
    const b = $('#pubbox');
    if (!b.firstElementChild) await publishForm(b, undefined, { back: () => { pub(false); showPanel('L'); } });
    if (!b.isConnected || !b.firstElementChild) return;   // nicht lesbar: der Grund stand schon da
    pub(true); showPanel('R');
  };
  const at = $('#applist'), had = !!appsCache;
  let apps, given = {};
  try { apps = await loadApps(); } catch (e) { if (at.isConnected) at.innerHTML = `<p class="msg err">${esc(e.message)}</p>`; return; }
  if (!at.isConnected) return;
  if (me && acct) given = grants.get();
  const around = () => {
    ticker();
    const wal = apps.filter((a) => a.wallet).length, box = apps.filter((a) => !a.card).length;
    $('#gg').innerHTML = gauge('Apps', 'switched on', apps.length, apps.length) + gauge('Inscribed', 'on the chain', apps.length - box, apps.length)
      + gauge('Wallet', 'may ask', wal, apps.length, true) + gauge('On the box', 'runs here', box, apps.length);
    $('#mk').innerHTML = makerBars(apps, true); setBars($('#mk'));
    $('#mk').querySelectorAll('.mbar').forEach((b) => { b.onclick = () => { search(b.querySelector('.mk').textContent); showPanel('M'); }; });
    stats([['Apps', String(apps.length), ''], ['With wallet', String(wal), ''], ['Shared by you', me ? String(Object.keys(given).length) : '–', '']]);
  };
  /** Nur die Apps dieses Machers zeigen */
  const search = (who) => {
    appFilter = who === 'this box' ? 'box' : 'all'; appQuery = who === 'this box' ? '' : who.replace(/^@|…$/g, '');
    $('#aq').value = appQuery;
    $('#af').querySelectorAll('button').forEach((x) => x.classList.toggle('on', x.dataset.f === appFilter));
    draw();
  };
  const draw = () => {
    const q = appQuery.toLowerCase();
    const shown = apps.filter((a) => (appFilter === 'all' || (appFilter === 'wallet' ? a.wallet : !a.card))
      && (!q || `${a.name} ${a.about || ''} ${maker(a)} ${a.creator || ''}`.toLowerCase().includes(q)));
    if (!apps.length) { $('#applist').innerHTML = '<div class="empty"><p>No app is switched on right now.</p><p class="muted">Check back later.</p></div>'; return; }
    if (!shown.length) { $('#applist').innerHTML = '<p class="muted">No app matches the search.</p>'; return; }
    $('#applist').innerHTML = `<div class="bars apps" data-keys>${shown.map((a) => `<button type="button" class="card appcard bar ${appSel && isApp(a, appSel) ? 'on' : ''}" data-k="${esc(appKey(a))}">${art(a, 'cover')}
        <div class="ct"><div class="pn"><b>${esc(a.name)}</b><span class="meta">${a.version ? `v${esc(a.version)}` : ''}</span></div>
        <div class="tags"><span>${esc(maker(a))}</span><span>${a.card ? 'inscribed' : 'on the box'}</span>${a.wallet ? '<span class="w">wallet</span>' : ''}</div>
        <p class="desc">${esc(String(a.about || '').slice(0, 220)) || '<span class="muted">No description.</span>'}</p></div></button>`).join('')}</div>`;
    $('#applist').querySelectorAll('.appcard').forEach((c) => {
      const a = apps.find((x) => appKey(x) === c.dataset.k);
      c.onclick = () => { pub(false); info(a); if (matchMedia('(max-width:700px), (orientation:portrait)').matches) showPanel('R'); };
      c.ondblclick = () => { opened(a); window.open(a.url || `/app/?id=${a.card}`, '_blank', 'noopener'); };
      c.onkeydown = (e) => { if (e.key === 'Enter' && e.shiftKey) { e.preventDefault(); c.ondblclick(); } };
    });
  };
  const drawRecent = () => {
    const keys = store.get('arcade-recent-apps', []);
    const list = [...new Set(keys.map((k) => apps.find((a) => isApp(a, k))).filter(Boolean))];
    // ein Tipp oeffnet die App, wie das Schild es sagt (E20)
    $('#recent').innerHTML = list.length
      ? `<div class="list">${list.map((a, i) => `<a class="li rec" href="${openUrl(a)}" target="_blank" rel="noopener" data-i="${i}"><span><b>${esc(a.name)}</b></span><span class="tag">open</span></a>`).join('')}</div>`
      : '<p class="muted small">none yet · remembered only in this browser</p>';
    $('#recent').querySelectorAll('.rec').forEach((b) => { b.onclick = () => { const a = list[Number(b.dataset.i)]; setTimeout(() => { if (at.isConnected) opened(a); }, 0); }; });
  };
  const opened = (a) => { recent(appKey(a)); drawRecent(); };
  const info = (a) => {
    appSel = appKey(a);
    const k = a.card && given[a.card];
    $('#appinfo').innerHTML = `<div class="apphead"><h2>${esc(a.name)}</h2>${a.version ? `<span class="muted small">v${esc(a.version)}</span>` : ''}</div>
      <div class="appart">${a.cover || a.icon ? `<img src="${esc(a.cover || a.icon)}" alt="">` : `<span>${esc(initials(a))}</span>`}</div>
      <div class="facts dfacts"><span>Maker</span><b>${a.card ? `<button type="button" class="link" id="bymaker" title="Show all apps of this maker">${esc(maker(a))}</button>` : 'this box'}</b><span>Version</span><b>${a.version ? `v${esc(a.version)}` : '–'}</b>
        <span>Runs</span><b>${a.card ? `inscribed · ${esc(a.chain_name || a.chain || HN)}` : 'here on the box'}</b><span>Wallet</span><b>${a.wallet ? 'asks for consent' : 'not needed'}</b></div>
      <p class="about">${esc(String(a.about || '').slice(0, 600)) || '<span class="muted">No description.</span>'}</p>
      <div class="row"><a class="btn wide" id="openapp" href="${openUrl(a)}" target="_blank" rel="noopener">Open</a></div>
      ${me && a.card ? `<div class="kv access"><b>Wallet</b><span>${k ? `This app sees your wallet <span class="tag ok">yes</span> <button type="button" class="link" id="revoke">revoke</button>` : `This app sees your wallet <span class="tag">no</span>${a.wallet ? '<br><span class="muted small">It asks for it when you open it.</span>' : ''}`}</span></div>`
        : ''}${canRing(a) ? `<div class="kv access"><b>Ringing</b><span>People in your address book can ring you from this app <span class="tag ${ringing.get()[a.card] ? 'ok' : ''}">${ringing.get()[a.card] ? 'yes' : 'no'}</span> <button type="button" class="link" id="ringsw">${ringing.get()[a.card] ? 'switch off' : 'switch on'}</button><br><span class="muted small">Only while this tab is open and unlocked. Works in apps that can ring.</span></span></div>` : ''}`;
    $('#openapp').onclick = () => setTimeout(() => { if (at.isConnected) opened(a); }, 0);
    if ($('#bymaker')) $('#bymaker').onclick = () => { search(maker(a)); showPanel('M'); };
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
  const all = () => { around(); draw(); drawRecent(); if (apps.length) info(apps.find((a) => appSel && isApp(a, appSel)) || apps[0]); };
  all();
  // sofort das Gemerkte, danach still nachfragen: was der Betreiber eben eingeschaltet hat, erscheint ohne Neuladen (E19)
  if (had) loadApps(true).then((l) => { if (at.isConnected && JSON.stringify(l) !== JSON.stringify(apps)) { apps = l; all(); } }).catch(() => {});
}

// ------------------------------------------------------------------ E: Account (Paket 4): Konto · Wallets, Mitteilungen, Freigaben · dieses Geraet
async function accountArea() {
  layout('arcade', ['Account', 'Wallets', 'This device'], 'M');
  const held = isArc() ? me.arc?.tag && `@${me.arc.tag}` : me.held, first = AC.top() ? ' <span class="muted small">of Account 1</span>' : '';
  P.L.innerHTML = `<div class="box"><h2>Account</h2>
      <div class="tabs layer" role="group" aria-label="Layer">${[['kotia', 'Kotia'], ['arcade', 'Arcade']].map(([k, t]) => `<button type="button" data-l="${k}" aria-pressed="${layer === k}" class="${layer === k ? 'on' : ''}">${t}</button>`).join('')}</div>
      <p class="muted small">Two layers, the same 12 words and coins. Kotia has your name.tld and its messenger, Arcade your @name and its messenger.</p>
      <div class="kv"><b>Name</b><span>${held ? `${esc(held)} <span class="tag ok">yours</span>` : `${esc(myName())} <span class="tag">${isArc() ? 'no @name yet' : 'no name yet'}</span>`}</span>
      <b>Address</b><span><span class="mono small brk">${esc(isArc() ? me.arc?.address || '…' : me.address)}</span>${first}</span>
      <b>Messages</b><span>${held ? `to ${esc(held)}` : isArc() ? 'to your address, or get an @name' : 'only with a name'}</span>
      <b>Sign-in</b><span>your 12 words</span>
      <b>Sign-in key</b><span class="mono small brk">${esc(me.pubkey.slice(0, 16))}…</span></div>
      <p class="muted small">Your 12 words stay in this browser, locked with your password; the box keeps nothing about you. At other arcades and on other devices you sign in with the same 12 words.</p></div>
    <div class="box"><h2>This arcade</h2>
      <div class="kv"><b>Address</b><span class="mono">${esc(location.host)}</span>
      <b>System</b><span>monOS</span>
      <b>Network</b><span>${layerName()} · runs on this arcade, every block checked here</span>
      <b>Apps</b><span id="arcapps">…</span></div></div>`;
  P.M.innerHTML = `<div id="walmask"></div><div class="box" id="walbox"><h2>Your wallets</h2>
      <p class="muted small">12 words are one wallet with one name. Accounts are separate pots of coins in it. One password opens everything here.</p>
      <div id="wallist"></div><div class="row"><button type="button" class="alt" id="waladd">+ Add wallet</button></div></div>
    <div class="box" id="notebox"><h2>Notifications</h2><div id="notes"><p class="muted">Loading …</p></div></div>
    <div class="box" id="accbox"><h2>Wallet access</h2><p class="muted">Apps you show your wallet to (address, balance, inscriptions). Sending still asks every time.</p><div id="acc"><p class="muted">Loading …</p></div></div>`;
  P.R.innerHTML = `<div class="box" id="keepbox"><h2>This device</h2><p class="muted" id="keeptxt">…</p>
      <div class="row"><button type="button" class="alt" id="keepgo">…</button><button type="button" class="alt" id="pwgo">Change password</button></div></div>
    <div class="box"><h2>On another device</h2>
      <p class="muted small"><b>Your 12 words bring back</b> what is on the chains: coins, names, tokens and the messages others sent you. MWEB coins show up after a new scan, saved games at this arcade.</p>
      <p class="muted small"><b>Only in this browser</b> are: notifications, the second step of a rune that sends itself, the text of messages you sent on ${HN}, which apps may see your wallet, and accounts that are still empty (bring them back with “+ Add account”).</p></div>
    <div class="box" id="outbox"><h2>Sign out</h2><p class="muted">Ends the session on the box and deletes your locked words from this browser, also “remembered” ones.</p><div class="row"><button type="button" class="alt" id="out">Sign out</button></div></div>`;
  stats([['Wallets', String(V.wallets().length), ''], ['Name', held || 'none yet', ''], ['Access', '…', '']]);
  P.L.querySelectorAll('.layer button').forEach((b) => { b.onclick = () => openLayer(b.dataset.l); });
  AC.drawList();
  $('#waladd').onclick = () => AC.addWallet();
  $('#out').onclick = () => askOut($('#outbox'));
  $('#pwgo').onclick = newPassword;
  keepBox();
  noteBox();
  loadApps().then((a) => { if ($('#arcapps')) $('#arcapps').textContent = `${a.length} enabled`; ticker(); }).catch(() => {});
  access();
}

/** Das Passwort fuer alles, was in diesem Browser liegt, aendern (A26) */
function newPassword() {
  const box = $('#keepbox');
  box.querySelector('.ask')?.remove();
  const d = document.createElement('div');
  d.className = 'ask pwask';
  d.innerHTML = `<label for="pwold">Old password</label><input id="pwold" type="password" autocomplete="current-password">
    <label for="pwnew">New password (at least ${C.MIN_PASSWORD} characters)</label><div class="inrow"><input id="pwnew" type="password" autocomplete="new-password"><button type="button" class="alt sm" id="pwsee" aria-pressed="false">Show</button></div>
    <div class="row"><button type="button" id="pwok">Change</button><button type="button" class="alt" id="pwno">Cancel</button></div>`;
  box.querySelector('h2').after(d);
  SI.showable($('#pwnew'), $('#pwsee'));
  $('#pwno').onclick = () => { d.remove(); msg(box, '', 'muted'); };
  $('#pwok').onclick = async () => {
    const old = $('#pwold').value, fresh = $('#pwnew').value, short = SI.tooShort(fresh);
    if (!old || short) { msg(d, old ? short : 'Please enter the old password.'); $(old ? '#pwnew' : '#pwold').focus(); return; }
    busy($('#pwok'), true);
    msg(d, 'Locking your words again …', 'wait');
    try { others.vault(await V.newPassword(old, fresh)); } catch (e) { msg(d, e.message); busy($('#pwok'), false); return; }
    d.remove();
    toast('Password changed. Other open tabs ask for the new one now.');
  };
  $('#pwnew').onkeydown = (e) => { if (e.key === 'Enter') $('#pwok').click(); };
  $('#pwold').focus();
}

// "Auf diesem Geraet merken": der versiegelte Block dieses Tabs zusaetzlich in IndexedDB, oder wieder weg
async function keepBox() {
  const kept = !!(await V.kept());
  if (!$('#keepbox')) return;
  $('#keeptxt').textContent = kept
    ? 'Your words are remembered here, locked with your password: after closing the tab, the password opens them again.'
    : 'Your words are only in this tab. Remembering keeps them here, locked with your password, after the tab is closed. Anyone at this device can then try passwords against them.';
  $('#keepgo').textContent = kept ? 'Forget on this device' : 'Remember on this device';
  $('#keepgo').onclick = async () => {
    if (kept) await V.unkeep(); else await V.keep();
    toast(kept ? 'Forgotten on this device. This tab stays open.' : 'Remembered on this device (locked with your password).');
    keepBox();
  };
}

/** Alles, was sich von selbst melden darf, an einer Stelle (A16): laufende Swaps und, in der Arcade-Ebene, das Klingeln der Apps */
async function noteBox() {
  if (!$('#notes')) return;
  swapSetup();
  const who = acct, [sw, apps] = await Promise.all([S.pushState().catch((e) => ({ why: e.message })), isArc() ? loadApps().catch(() => []) : []]);
  const el = $('#notes');
  if (!el || acct !== who) return;
  const rings = apps.filter((a) => canRing(a) && ringing.get()[a.card]);
  const row = (t, text, btn) => `<div class="li"><div><b>${esc(t)}</b><div class="muted small">${esc(text)}</div></div>${btn}</div>`;
  const html = `<div class="list">${sw.off ? '' : row('Swaps', sw.on ? 'On in this browser. It tells you when it is your turn, also when the page is closed.' : sw.why || 'Tells you when it is your turn in a swap, also when the page is closed.', sw.on ? '<button type="button" class="alt sm" data-push="0">Turn off</button>' : sw.can ? '<button type="button" class="sm" data-push="1">Turn on</button>' : '')}
    ${rings.map((a, i) => row(`Ringing: ${a.name}`, 'People in your address book can ring you from this app while this tab is open and unlocked.', `<button type="button" class="alt sm" data-ring="${i}">Turn off</button>`)).join('')}</div>
    ${isArc() ? `<p class="muted small">${rings.length ? 'More apps can ring you' : 'Apps can ring you'}: pick one under <button type="button" class="link" id="toring">Apps</button> and switch it on there.</p>` : sw.off ? '<p class="muted">Nothing here sends notifications right now.</p>' : ''}`;
  putHtml(el, html);
  el.querySelectorAll('[data-push]').forEach((b) => {
    b.onclick = async () => {
      busy(b, true);
      const on = b.dataset.push === '1';
      try { const more = await S.setPush(on); toast(`Notifications for swaps are ${on ? 'on' : 'off'}.${more ? ` ${more}` : ''}`); msg($('#notebox'), '', 'muted'); } catch (e) { msg($('#notebox'), e.message); }
      busy(b, false);
      noteBox();
    };
  });
  el.querySelectorAll('[data-ring]').forEach((b) => { b.onclick = () => { const g = { ...ringing.get() }, a = rings[Number(b.dataset.ring)]; delete g[a.card]; ringing.set(g); ringSync(); toast(`${a.name} no longer rings.`); noteBox(); }; });
  if ($('#toring')) $('#toring').onclick = () => { location.hash = 'apps'; };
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

/** `f`, sobald es dieses Element gibt (hoechstens 6 s lang) */
function soon(sel, f, tries = 60) { if ($(sel)) f(); else if (tries) setTimeout(() => soon(sel, f, tries - 1), 100); }
/** "Sign out" fragt vorher: die Woerter aller Wallets verschwinden aus diesem Browser, in allen Tabs (A1, PAE1) */
async function askOut(box) {
  const n = V.wallets().length;
  const yes = confirmCard(box, 'Sign out?', [], 'Sign out', { warn: n > 1
    ? `The 12 words of all ${n} wallets are deleted from this browser, in every open tab. Do you have them on paper? Without them these wallets are gone. To take out only one, use “Remove” under “Your wallets”.`
    : 'Your 12 words are deleted from this browser, in every open tab. Do you have them on paper? Without them the account is gone.' });
  const t = box.querySelector('.ask .askt');
  if (t) {
    t.insertAdjacentHTML('afterend', '<p class="small"><button type="button" class="link" id="outwords">Show my 12 words first</button></p>');
    $('#outwords').onclick = () => { box.querySelector('.ask .no').click(); AC.showWords(localId()); };
    box.querySelector('.ask .no').focus();
  }
  if (await yes) logout();
}
/** Dieses Wallet ist zu: alles, was der Tab von ihm weiss, ist weg, auch der Name, Entwuerfe und alte Meldungen (B22, PB3) */
function closeWallet() {
  K.dropCards();
  acct = pot = null; me = null; mine = null; wantN = null; pots.clear(); memAddrs.clear(); forgetWallet(); ringSync(); N.close(); K.marks.close(); forgetKeys(); inbox = emptyInbox();
  sentMem.length = 0; unread = 0; conv = null; composeNew = false; convQuery = ''; unseen.clear(); Object.keys(names).forEach((k) => { delete names[k]; }); A?.reset();
  Object.keys(drafts).forEach((c) => { delete drafts[c]; });
  sendName = ''; talks.clear(); draft.to = ''; events.length = 0; appSel = null; faucetSeen = null; faucetTx = '';
  MT.forget(); O.forget(); D.forget(); S.forget(); MW.forget(); AC.forget();
  ['L', 'M', 'R'].forEach((k) => { P[k].innerHTML = ''; });   // nichts davon bleibt anklickbar
}
/** Alle Wallets dieses Browsers sind abgemeldet */
async function wipe(ids = V.wallets().map((w) => w.id), ct = V.tab()?.sealed) {
  await V.forget(ids, ct);
  lastOpen.forget(ids);
  closeWallet();
  hasSeal = false;
  try { window.history.replaceState(null, '', location.pathname); } catch { /* egal */ }
}
async function logout() {
  const ids = V.wallets().map((w) => w.id), ct = V.tab()?.sealed || '';
  await api('/api/logout', {}).catch(() => {});
  others.out(ids, ct);
  await wipe(ids, ct);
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
// antwortet MoonBrix nicht, bleibt der letzte Stand: ein Aussetzer ist kein "du hast keinen Namen" (K2)
async function loadMine() { if (!me) return null; const a = me.address; try { const r = await mb('mb_owner', [a]); if (me?.address === a) mine = r; } catch { if (mine && me?.address !== a) mine = null; } return mine; }
const nameOf = (x) => `${x.name || x.ip}.${x.tld}`;
/** "home.moon" / "10.0.0.1.moon" -> {who, tld}; sonst null (eine Adresse hat keinen Punkt) */
function splitName(s) {
  const t = String(s || '').trim().toLowerCase();
  const i = t.lastIndexOf('.');
  return i > 0 && i < t.length - 1 ? { who: t.slice(0, i), tld: t.slice(i + 1) } : null;
}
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
const ownScript = (by = acct) => `76a914${C.bytesToHex(C.hash160(C.hexToBytes(by.pub)))}88ac`;
/** name.tld oder Adresse -> Kotia-Adresse (IP-Besitzer, /api/payto) */
async function kotAddress(to) {
  const t = String(to || '').trim();
  if (!t) throw new Error('Please enter a name.tld or a Kotia address.');
  if (!splitName(t)) { p2pkhScript(t); return t; }
  const r = await api(`/api/payto?chain=${ACC}&to=${encodeURIComponent(t)}`);
  if (r.error) throw new Error(r.error);
  return r.address;
}

function mbCheck(offer, payload, pay, own) {
  const tx = offer.tx;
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
// fee: {rate, own} gilt fuer alle Schritte eines Vorgangs (kit.js feeFor); ohne Angabe der Vorschlag fuer den naechsten Block
// by: der Account, der bezahlt und unterschreibt (ohne Angabe Account 1); er gilt bis zum Ende, auch wenn inzwischen ein anderer offen ist
// dry: nur bauen und die Gebuehr nennen -> {fee}; so weiss der Tausch vor dem Sperren, ob das KOT fuer die Annahme reicht (E13)
/** Mit mehreren Accounts steht in jeder Karte, wer zahlt */
const accountRow = (by) => (AC.top() ? [['From', `Account ${by.n + 1}`]] : []);
async function mbSend(box, c, { pay = [], what = 'Send?', lines = [], parent = '', ask = true, fee = {}, warn = '', dry = false, by = acct } = {}) {
  if (!await unlock(box)) return null;
  const own = ownScript(by);
  if (c.to && c.to === own) throw new Error('This is your own address.');
  const payload = MB.encode(c), ph = MB.hex(payload);
  await K.feeFor(ACC, fee);
  for (;;) {   // aendert der Nutzer in der Karte die Gebuehr, wird mit ihr neu gebaut
    msg(box, 'Building the transaction …', 'wait');
    let sum = 0, offer, hex;
    for (let n = 0; n < 5; n++) {
      offer = await api('/api/mbtx', { payload: ph, pay, fee: sum, ...(parent ? { parent } : {}), ...(by.n ? { from: by.address } : {}) });
      mbCheck(offer, payload, pay, own);
      hex = C.signTx(offer.tx, by);
      const want = Math.ceil((hex.length / 2) * fee.rate) + 1;
      if (sum >= want) break;
      sum = want;
    }
    msg(box, '', 'muted');
    if (dry) return { fee: offer.tx.fee };
    const spent = offer.tx.inputs.reduce((a, i) => a + i.amount, 0) - offer.tx.outputs.filter((o) => o.script === own).reduce((a, o) => a + o.value, 0);
    const rows = [...lines, ...accountRow(by), ['Fee', `${pep(offer.tx.fee)} ${HU} for ${hex.length / 2} bytes`], ['Total', `${pep(spent)} ${HU}`]];
    const ok = !ask || await K.askFee(fee, (f) => confirmCard(box, what, rows, 'Send', { chain: ACC, warn, fee: f }));
    if (!ok) { msg(box, 'Cancelled.', 'muted'); return null; }
    if (ok === 'again') continue;
    const r = await K.sendTx('/api/chainsend', { offer: offer.offer, hex }, { chain: ACC, note: (t) => msg(box, t, 'wait') });
    msg(box, '', 'muted');
    mine = null;
    return r;
  }
}

// ------------------------------------------------------------------ Namen: TLDs und IPs (ersetzen die @names)
// Der gezeigte Name eines Kontos = die IP, die es am laengsten haelt ("Ab Besitz", Nutzer 2026-12-19), als name.tld.
// Nachrichten gehen nur an IPs: ohne IP bekommt ein Konto keine (F1).
// Kotia-Faucet (Nutzer 2026-12-22): 0,1 KOT je Claim, Konto und Netz (IP) warten danach 24 h; Betrag, Sperre und
// Auffuellen entscheidet das Faucet-Programm der Box, die Seite zeigt nur seinen Stand
// faucetTx: die Zahlung des Faucets, solange sie auf ihren Block wartet. Damit bezahlt schon der Name (im selben Block)
let faucetTimer = 0, faucetBusy = false, faucetSeen = null, faucetTx = '';
const inTime = (s) => { const m = Math.max(1, Math.ceil(s / 60)); return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`; };
async function faucetBox() {
  const el = $('#faucet'), who = acct, need = () => !!me && !pot.n && (curChain === ACC || !!stepsOpen()?.coins);
  clearTimeout(faucetTimer);
  if (!el) return;
  if (!need()) return putHtml(el, '');
  if (faucetBusy) return;
  if (faucetSeen) faucetDraw(el);
  let f;
  try { f = await api('/api/faucet'); if (f.error) throw new Error(f.error); } catch (e) { f = { off: e.message }; }
  if (!el.isConnected || acct !== who || !need() || faucetBusy) return;
  faucetSeen = f;
  faucetDraw(el); firstSteps();
  faucetTimer = setTimeout(faucetBox, 60000);
}
function faucetDraw(el) {
  const f = faucetSeen;
  if (curChain !== ACC || stepsOpen()?.coins) return putHtml(el, '');
  if (f.off) return putHtml(el, `<div class="box"><h2>Faucet <span class="hx">${esc(HN)}</span></h2><p class="msg err">${esc(f.off)}</p></div>`);
  const known = f.balance != null, wait = f.wait_until ? f.wait_until - f.now : 0;
  if (wait > 0) return putHtml(el, `<div class="box slim"><p class="muted small"><b>Faucet</b> · again in ${esc(inTime(wait))}</p></div>`);
  const empty = known && f.balance < f.claim + 1e4;
  const next = `${inTime(f.next_fill - f.now)} (0:00 UTC)`;
  const note = empty ? `The faucet is empty. Next refill in ${next}.` : `Free ${HU} for your ${HN} address, once every 24 hours per account and per internet connection.`;
  const html = `<div class="box" id="faucetbox"><h2>Faucet <span class="hx">${esc(HN)}</span></h2>
    <p class="big">${known ? pep(f.balance) : '–'} <span class="unit">${esc(HU)}</span></p>
    <p class="muted">in the faucet${known && f.balance < f.low ? ` · +${pep(f.fill)} ${esc(HU)} in ${next}` : ''}</p>
    ${known ? `<progress max="${f.low}" value="${Math.min(f.balance, f.low)}" aria-label="Fill level"></progress>` : `<p class="msg wait">The ${esc(HN)} node does not answer right now.</p>`}
    <p class="muted small">${esc(note)}</p>
    <div class="row"><button type="button" id="fclaim" ${empty || !known ? 'disabled' : ''}>Claim ${pep(f.claim)} ${esc(HU)}</button></div></div>`;
  if (el._html === html) return;
  putHtml(el, html);
  $('#fclaim').onclick = (e) => coinsFree($('#faucetbox'), e.target);
}
/** Das Faucet um Coins bitten -> {txid, amount}; sonst ein Fehler mit Satz */
async function claimCoins() {
  const who = acct;
  faucetBusy = true;
  try {
    const r = await api('/api/faucet', {});
    if (!r.txid) throw new Error(r.code === 'cooldown' ? 'No coins this time: this account or your internet connection has already got some in the last 24 hours.' : r.code === 'empty' ? 'The faucet is empty right now.' : r.error || 'That did not work.');
    if (acct === who) faucetTx = r.txid;
    return r;
  } finally { faucetBusy = false; }
}
async function coinsFree(box, btn) {
  btn.disabled = true;
  try {
    const r = await claimCoins();
    toast(`${pep(r.amount)} ${HU} are on their way to you. They arrive with the next block.`);
    loadWallets(); if ($('#coins')) loadCoins();
    pulse?.();
  } catch (e) { if (box.isConnected) msg(box, e.message); else toast(e.message, 'err'); btn.disabled = false; }
  faucetBox();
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
let namesTurn = 0, tldThere = false;   // tldThere: .lwq gibt es, einmal gefragt genuegt
async function namesBox() {
  const el = $('#names'), turn = ++namesTurn;
  if (!el || el.querySelector('.ask')) return;   // eine offene Karte bleibt stehen
  if (!me) return putHtml(el, '');
  if (pot.n) {   // der Name gehoert dem ganzen Wallet und zeigt auf Account 1
    const nm = isArc() ? me.arc?.tag && `@${me.arc.tag}` : me.held;
    putHtml(el, `<div class="box"><h2>Your name</h2>${nm ? `<p class="name">${esc(nm)}</p><p class="muted small">One name for all accounts of this wallet. Payments to it arrive on Account 1.</p>` : '<p class="muted small">A name belongs to the whole wallet. You get one with Account 1.</p>'}
      <div class="row"><button type="button" class="alt sm" id="toone">Open Account 1</button></div></div>`);
    $('#toone').onclick = () => openAccount(0);
    return;
  }
  if (isArc()) return A.nameBox();
  if (stepsOpen()?.name && !mine?.ips?.length) return putHtml(el, '');   // das Feld steht oben in den ersten Schritten
  // andere Kette: sichtbar sagen, wo es weitergeht (Nutzer 2026-12-19 sah die Aktivierung nicht)
  if (curChain !== ACC) {
    putHtml(el, `<div class="box"><h2>Your name</h2>${me.held ? `<p class="name">${esc(me.held)}</p>` : ''}<p class="muted small">The name others pay and write to lives on ${esc(HN)}. For names and tokens on this chain see its MoonBrix tab.</p><div class="row"><button type="button" class="alt sm" id="tohome">Show my name on ${esc(HN)}</button></div></div>`);
    $('#tohome').onclick = () => pickChain(ACC);
    return;
  }
  if (!accOpen() || !mine && !el.querySelector('#namebox')) putHtml(el, '<div class="box"><h2>Your name</h2><p class="muted">Loading …</p></div>');
  if (!accOpen()) return;   // die Guthaben kommen gleich (loadWallets)
  const m = await loadMine();
  if (turn !== namesTurn || !$('#names') || !me || pot.n || el.querySelector('.ask')) return;
  if (!m) return putHtml(el, `<div class="box"><h2>Your name</h2><p class="msg wait">The ${esc(HN)} node is not answering right now. Your names are safe.</p></div>`);
  if (stepsOpen()?.name && !m.ips?.length) return putHtml(el, '');
  const ips = m.ips || [], tlds = m.tlds || [], coming = MT.claiming(ACC), one = ips.length === 1;
  const has = ips.some((x) => x.tld === MT.PUBLIC_TLD && x.name);   // auf .lwq gibt es einen Namen je Adresse
  const acts = (x, i, cls) => `<button type="button" class="${cls}" data-n="${i}">${x.name ? 'Rename' : 'Name it'}</button><button type="button" class="${cls}" data-g="${i}">Give</button>`;
  const html = `<div class="box" id="namebox"><h2>Your name <span class="hx">${esc(HN)}</span></h2>
    ${m.shown ? `<p class="name">${esc(m.shown)}</p><p class="muted small">Others pay and write to it${ips.length > 1 ? '. It is the one you have held the longest' : ''}.</p>
      <div class="row tight"><button type="button" class="alt sm" id="ncopy">Copy</button>${one ? acts(ips[0], 0, 'alt sm') : ''}</div>`
      : '<p class="muted">You have none yet. With a name others can pay you and write to you.</p>'}
    ${ips.length > 1 ? `<div class="list">${ips.map((x, i) => `<div class="li"><b>${esc(nameOf(x))}</b><span class="row tight">${acts(x, i, 'link')}</span></div>`).join('')}</div>` : ''}
    ${tlds.length ? `<p class="muted small">Your TLDs: ${tlds.map((t) => `<b>.${esc(t)}</b>`).join(' ')}</p>` : ''}
    ${has || coming ? '' : `<label for="ipc">Get a name</label><div class="inrow"><input id="ipc" autocapitalize="none" spellcheck="false" maxlength="32" placeholder="your name"><span class="muted">.${MT.PUBLIC_TLD}</span><button type="button" class="alt sm" id="ipgo">Get</button></div>`}
    <p class="msg ${coming ? 'wait' : 'muted'} small" id="ipm">${coming ? esc(MT.claimText(coming)) : ''}</p>
    <p class="small"><button type="button" class="link" id="mbopen">More: TLDs, tokens, files, apps → MoonBrix tab</button></p>
    <div id="proofs"></div></div>`;
  if (el._html !== html) {   // Auffrischen im Hintergrund: ein halb eingetippter Name bleibt (Nutzer 2026-12-24)
    const back = holdField('#ipc');
    putHtml(el, html);
    const box = $('#namebox');
    $('#mbopen').onclick = openMbTab;
    if ($('#ncopy')) $('#ncopy').onclick = (e) => copy(m.shown, e.target, el.querySelector('.name'));
    if ($('#ipc')) { nameField($('#ipc'), $('#ipm')); $('#ipgo').onclick = () => getName(box, $('#ipc').value); }
    el.querySelectorAll('[data-n]').forEach((b) => { b.onclick = () => ipNameAsk(box, ips[Number(b.dataset.n)]); });
    el.querySelectorAll('[data-g]').forEach((b) => { b.onclick = () => ipGiveAsk(box, ips[Number(b.dataset.g)]); });
    back();
  }
  proofsBox();
}

// ------------------------------------------------------------------ MoonBrix: Preise und Gebuehren-Adresse (Befehl 1), auch fuer mbtools.js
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
function readFees(box = document) {
  const fee = box.querySelector('#mbfee').value.trim();
  if (!fee) throw new Error('The fee address is missing.');
  const prices = box.querySelector('#mbpr').value.split('\n').map((x) => x.trim()).filter(Boolean).map((x) => {
    const m = /^(\d{1,3})\s*:\s*([\d.,\s]+)$/.exec(x);
    if (!m || Number(m[1]) < 1 || Number(m[1]) > 255) throw new Error(`Not a price line: “${x}” (e.g. 4: 1000)`);
    return [Number(m[1]), Number(K.sats(m[2]))];
  });
  if (!prices.length || prices.some(([l], i) => i && l <= prices[i - 1][0])) throw new Error('Prices: at least one line, lengths rising.');
  return { fee, prices };
}
/** MoonBrix aktivieren: nur fuer tbuuol.lwq sichtbar (Nutzer 2026-12-20, mbltc.js), seit 2026-12-21 nur solange die
 *  gewaehlte Kette noch nicht aktiviert ist */
let mblReady = false;
function ltcActCard() {
  if (isArc()) return;   // MoonBrix gehoert zur Kotia-Ebene
  if (!me) { const el = $('#mbltc'); if (el) el.innerHTML = ''; return; }
  if (!mblReady) {
    MBL.setup({ api, esc, msg, toast, confirmCard, unlock, mbSend, mb, loadMine, loadParams, dustFor, checkDust, chain: () => curChain, acct: () => acct, accountRow, chainParams: () => chainParams });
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
  askLine(box, x.name ? `New name for ${nameOf(x)} (empty removes it)` : `Name for ${nameOf(x)}`, 'e.g. home', 'Set name', async (v) => {
    const r = await mbSend(box, { cmd: 'ipName', tld: x.tld, ip: x.ip, name: v.toLowerCase() }, { what: v ? `Name ${x.ip}.${x.tld} “${v}.${x.tld}”?` : `Remove the name of ${x.ip}.${x.tld}?` });
    if (r) toast('Done with the next block.');
  });
}
function ipGiveAsk(box, x) {
  askLine(box, `Give ${nameOf(x)} to (name.tld or Kotia address)`, 'name.tld or address', 'Next', async (v) => {
    const to = await kotAddress(v);
    const r = await mbSend(box, { cmd: 'ipGive', tld: x.tld, ip: x.ip, to: p2pkhScript(to) }, { what: `Give ${nameOf(x)} away?`,
      lines: [['To', v === to ? to : `${v} (${to})`], ['Goes along', 'its folders, files, apps and properties']] });
    if (r) toast(`${nameOf(x)} goes to ${v} with the next block.`);
  });
}

// ------------------------------------------------------------------ Wallet-Beweise (23): name.tld auf jeder Coin
// Je Kette signiert die eigene Adresse (SegWit, wo es geht, sonst Legacy), dass sie zum Kotia-Konto gehoert; so zahlen
// andere an name.tld auf jeder Coin (wallets.rs pay_to). Nie von selbst: nur auf "Link now", oeffentlich, mit Gebuehr.
// Hoechstens sieben passen in einen Eintrag: echte Coins zuerst, dann Testnetze; muss eines weg, ist es das von Pepecoin (PB4)
function proofWanted() {
  const rank = (c) => (c.testnet ? (c.chain === 'test' || c.chain === 'peptest' ? 2 : 1) : 0);
  const list = (chainParams?.chains || []).filter((c) => c.chain !== ACC && c.chain !== 'arctest').sort((a, b) => rank(a) - rank(b));   // ARCADE geht raus (S5)
  return list.slice(0, 7).map((c) => {
    const type = W.typesOf(c).includes('native') ? 'native' : 'legacy';
    const k = W.keyFor(acct, c, type);
    return { coin: c.chain, name: c.name, address: W.addressOf(c, type, k), priv: k.priv };
  });
}
const listOf = (l) => (l.length < 2 ? l.join('') : `${l.slice(0, -1).join(', ')} and ${l[l.length - 1]}`);
function proofsBox() {
  const el = $('#proofs');
  if (!el || !acct || !mine || !(mine.ips || []).length || !chainParams) { if (el) el.innerHTML = ''; return; }
  const want = proofWanted();
  const have = new Set(((mine.wallets && mine.wallets.proofs) || []).map((x) => `${x[0]} ${x[1]}`));
  const missing = want.filter((x) => !have.has(`${x.coin} ${x.address}`));
  if (!missing.length) { el.innerHTML = `<p class="muted small">Others can pay ${esc(mine.shown)} on ${esc(HN)}, ${esc(listOf(want.map((x) => x.name)))} ✓</p>`; return; }
  el.innerHTML = `<p class="muted small">Not linked to ${esc(mine.shown)} yet: ${esc(listOf(missing.map((x) => x.name)))}. Linked, others can pay you there by name. Your addresses become public; one small fee.</p>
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
      if (r) toast(`Linked – from the next block on, others can pay ${mine.shown} on ${listOf(want.map((x) => x.name))}.`);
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
const sentMem = [];       // {to, text, txid, sort}: gerade Gesendetes, nur in diesem Tab
const unseen = new Set();
const names = {};         // Adresse -> gezeigter Name (mb_owner), fuer "von"
let conv = null, convQuery = '', composeNew = false;
const talk = () => (composeNew ? '+' : conv || '');   // zu welchem Gespraech das Schreibfeld gerade gehoert

async function nameFor(addr) {
  if (!(addr in names)) { names[addr] = null; try { names[addr] = (await mb('mb_owner', [addr])).shown || null; } catch { delete names[addr]; /* beim naechsten Mal */ } }
  return names[addr];
}
const whoOf = (addr) => names[addr] || `${String(addr).slice(0, 10)}…`;

function allMessages() {
  return [
    ...inbox.mine.map((x) => ({ in: true, txid: x.txid, who: whoOf(x.from), from: x.from, text: x.text, to: x.to, when: `Block ${x.h}`, sort: x.h })),
    ...[...inbox.wait.values()].filter((x) => x.text != null).map((x, i) => ({ in: true, txid: x.txid, who: whoOf(x.from), from: x.from, text: x.text, to: x.to, when: 'just now · waiting for the block', sort: 1e12 + i })),
    ...sentMem.map((x) => ({ in: false, txid: x.txid, who: x.to, text: x.text, when: 'sent from this tab', sort: x.sort })),
  ].sort((a, b) => b.sort - a.sort);
}

async function msgsArea() {
  layout('msgs', ['Conversations', 'Chat', 'Contact'], conv ? 'M' : 'L');
  P.L.innerHTML = `<div class="box"><h2>Conversations</h2>
      <input id="cq" type="search" placeholder="Search" value="${esc(convQuery)}" aria-label="Search conversations">
      <div class="row tight"><button type="button" class="alt wide" id="newc">+ New conversation</button></div>
      <div id="convs"><p class="muted">Searching …</p></div></div>`;
  P.M.innerHTML = `<div class="box chatbox"><h2 id="chath">Inbox</h2><div id="list" class="chat"><p class="muted">Looking for your messages …</p></div></div>
    <div class="box composer" id="msgbox">
      <div id="towrap"><label for="to">To</label><input id="to" autocapitalize="none" spellcheck="false" placeholder="name.tld"><p class="msg muted small" id="tom"></p></div>
      <label for="tx" class="sr">Message</label><textarea id="tx" rows="3" maxlength="7000" placeholder="Write a message …"></textarea>
      <div class="row"><button type="button" id="snd">Send</button><span class="muted small grow">Encrypted on the Kotia chain; only the owner of the name can read it. Small fee in ${HU}.</span></div></div>`;
  P.R.innerHTML = `<div id="peer"></div>
    <div class="box"><h2>Messenger</h2><div id="mbme"><p class="muted">Loading …</p></div><div id="mbkeys"></div></div>`;
  $('#to').value = draft.to;
  $('#to').oninput = () => { draft.to = $('#to').value; checkMsgTo(); };
  // je Gespraech ein eigener Entwurf: was fuer A geschrieben ist, geht nie an B (E10)
  $('#tx').oninput = () => { const t = $('#tx'); if (t.value) talks.set(t.dataset.at || '', t.value); else talks.delete(t.dataset.at || ''); };
  $('#tx').onkeydown = (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $('#snd').click(); } };
  $('#cq').oninput = () => { convQuery = $('#cq').value; showList(); };
  $('#newc').onclick = () => { conv = null; composeNew = true; showList(); showPanel('M'); $('#to').value = draft.to = ''; $('#to').focus(); };
  $('#snd').onclick = async () => { busyNow = true; busy($('#snd'), true); try { await sendNow(); } finally { busyNow = false; if ($('#snd')) busy($('#snd'), false); } };
  // sofort, was der Tab schon weiss; das Neue kommt still dazu (E19)
  peerInfo();
  if (mine) msgMe();
  if (inbox.ready) showList();
  const at = $('#list'), before = JSON.stringify(mine?.ips);
  await loadMine();
  if (!at.isConnected) return;
  if (!mine || JSON.stringify(mine.ips) !== before) msgMe();
  await pollMsgs(me, true);
}
/** Rechts: unter welchen Namen man hier Post bekommt */
function msgMe() {
  const el = $('#mbme'), ips = mine?.ips || [];
  if (!el) return;
  el.innerHTML = !mine ? `<p class="msg wait">The ${esc(HN)} node is not answering right now. Your messages are safe.</p>`
    : ips.length ? `<p class="msg ok">People write to ${esc(mine.shown)}${ips.length > 1 ? ` and your other ${ips.length - 1} name${ips.length > 2 ? 's' : ''}` : ''}.</p>`
      : '<p class="muted">Without a name nobody can write to you yet.</p><div class="row"><button type="button" class="alt" id="getname">Get a name</button></div>';
  if ($('#getname')) $('#getname').onclick = () => { if (curChain !== ACC) { curChain = ACC; store.set(chainKey(), ACC); } location.hash = 'wallet'; soon('#fsname, #ipc', () => { showPanel('L'); $('#fsname, #ipc').focus(); }); };
  $('#mbkeys').innerHTML = '';
  msgKeys(ips);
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
        const r = await mbSend(el, { cmd: 'msgKey', tld: x.tld, ip: x.ip, key: C.hexToBytes(acct.pub) }, { what: `Turn on messages for ${nameOf(x)}?`, lines: [['What happens', 'your public key is written to the name, so people can encrypt messages for you']] });
        if (r) { b.disabled = true; toast(`Messages for ${nameOf(x)} – on with the next block.`); }
      } catch (e) { msg(el, e.message); }
    };
  });
}

/** Empfaenger: name.tld -> {tld, ip, key, label} */
async function msgTarget(to) {
  const n = splitName(to);
  if (!n) throw new Error('Messages go to names: write name.tld.');
  const ip = await mb('mb_ip', [n.tld, n.who]);
  if (!ip) throw new Error(`Nobody has the name ${to} yet.`);
  const k = await mb('mb_msgkey', [n.tld, n.who]);
  if (!k || !k.key) throw new Error(`${to} has no key yet (its owner has not sent anything on Kotia so far)`);
  return { tld: n.tld, ip: ip.ip, key: k.key, label: `${n.who}.${n.tld}` };
}

async function sendNow() {
  const box = $('#msgbox'), at = talk();   // wer waehrenddessen das Gespraech wechselt, behaelt dort seinen eigenen Entwurf
  const to = (conv && !composeNew ? conv : $('#to').value).trim().toLowerCase(), text = $('#tx').value.trim();
  if (!to) return msg(box, 'To whom? Please enter a name.tld.');
  if (!text) return msg(box, 'Please write a message.');
  try {
    msg(box, `Looking up ${to} …`, 'wait');
    const t = await msgTarget(to);
    const cipher = await MB.seal(C.secp256k1, C.hexToBytes(t.key), text);
    const r = await mbSend(box, { cmd: 'message', tld: t.tld, ip: t.ip, cipher }, { what: `Send message to ${t.label}?`, lines: [['Length', `${[...text].length} characters`]] });
    if (!r) return;
    // eine Antwort aus einem spaeteren Block steht darunter, zwei eigene in der Reihenfolge, wie sie gesendet wurden
    const newest = Math.max(0, ...inbox.mine.map((x) => x.h || 0));
    sentMem.push({ to: t.label, text, txid: r.txid, sort: newest + .5 + sentMem.length * 1e-6 });
    talks.delete(at); draft.to = '';
    if ($('#tx')?.dataset.at === at) $('#tx').value = '';
    toast(`${r.found ? 'It went out' : 'Sent'} to ${t.label}. It arrives with the next block.`);
    if (at === '+' && talk() === '+') { composeNew = false; conv = t.label; if ($('#to')) $('#to').value = ''; }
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
  if (first) draw = true;
  try {
    if (!mine) throw new Error(`The ${HN} node is not answering right now. Your messages are safe.`);   // sonst zaehlte beim naechsten Mal alles Alte als neu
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
  } catch (e) { if ($('#list') && !box.ready && box === inbox) $('#list').innerHTML = `<p class="msg wait">${esc(e.message)}</p>`; return; }   // ein offenes Gespraech bleibt stehen (PAE5)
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
    putHtml(cv, byWho.size
      ? `<div class="list convs"><button type="button" class="li conv ${conv || composeNew ? '' : 'on'}" data-w=""><span><b>Inbox</b><span class="muted small">all messages</span></span><span class="tag">${all.length}</span></button>${list.map(([w, c]) => `<button type="button" class="li conv ${conv === w ? 'on' : ''}" data-w="${esc(w)}"><span><b>${esc(w)}</b><span class="muted small">${esc(shown(c.last.text).slice(0, 40))}</span></span>${c.unseen ? `<span class="badge">${c.unseen}</span>` : `<span class="tag">${c.n}</span>`}</button>`).join('')}</div>
        ${list.length ? '' : '<p class="muted small">No conversation matches the search.</p>'}`
      : '<div class="empty"><p class="muted">No conversations yet.</p><p class="muted small">Write to someone – with “+ New conversation”.</p></div>');
    cv.querySelectorAll('.conv').forEach((b) => { b.onclick = () => { conv = b.dataset.w || null; composeNew = false; showList(); showPanel('M'); if (conv) $('#tx')?.focus(); }; });
  }
  const chat = conv && !composeNew;
  $('#chath').textContent = composeNew ? 'New conversation' : chat ? conv : 'Inbox';
  $('#towrap').classList.toggle('hidden', !!chat);
  const tx = $('#tx'), key = talk(), other = tx.dataset.at !== key;
  if (other) { tx.dataset.at = key; tx.value = talks.get(key) || ''; }
  // ein neues Gespraech beginnt unten; wer weiter oben liest, bleibt dort (LW3)
  const down = other || P.M.scrollHeight - P.M.scrollTop - P.M.clientHeight < 80;
  const rows = chat ? all.filter((r) => r.who === conv).reverse() : composeNew ? [] : all;
  el.classList.toggle('thread', !!chat);
  let html;
  if (composeNew) html = '<p class="muted">To whom? Enter a name.tld below and start writing.</p>';
  else if (!rows.length) html = '<div class="empty"><p>No messages yet.</p><p class="muted">Write to someone – with “+ New conversation”. Messages to your names show up here.</p></div>';
  else {
    html = rows.map((r) => `<div class="m ${r.in ? 'in' : 'out'}">${chat ? '' : `<div class="mh"><b>${r.in ? `from ${esc(r.who)} to ${esc(r.to)}` : `to ${esc(r.who)}`}</b></div>`}
      <div class="mt">${esc(shown(r.text))}</div>
      <div class="mw">${esc(r.when)}${!chat && splitName(r.who) ? ` · <button type="button" class="link op" data-w="${esc(r.who)}">${r.in ? 'Reply' : 'Open'}</button>` : ''}</div></div>`).join('');
  }
  putHtml(el, html);
  el.querySelectorAll('.op').forEach((b) => { b.onclick = () => { conv = b.dataset.w; showList(); $('#tx')?.focus(); }; });
  if (chat && down) requestAnimationFrame(() => { P.M.scrollTop = P.M.scrollHeight; });
  peerInfo();
  stats([['Conversations', String(byWho.size), ''], ['Unread', String([...byWho.values()].reduce((a, c) => a + c.unseen, 0)), ''], ['Names', String(((mine && mine.ips) || []).length), '']]);
}

function peerInfo() {
  const el = $('#peer');
  if (!el) return;
  if (!conv || composeNew) { el.innerHTML = '<div class="box"><h2>Contact</h2><p class="muted">Pick a conversation – this shows who you are writing with.</p></div>'; return; }
  const named = !!splitName(conv);
  el.innerHTML = `<div class="box"><h2>Contact</h2><p class="name small-name">${esc(conv)}</p>
    ${named ? `<div class="row"><button type="button" class="alt" id="paypeer">Send coins to ${esc(conv)}</button></div><p class="muted small">On the coin chosen in the wallet; on other coins than ${HN} when ${esc(conv)} has linked an address there.</p>`
      : '<p class="muted small">No name – a sender without a name cannot get a reply.</p>'}</div>`;
  if ($('#paypeer')) $('#paypeer').onclick = () => { sendName = conv; draft4(curChain).to = ''; focusAmount = true; location.hash = 'wallet'; };
}

// Beim Laden: angemeldet (Sitzung) -> Konto; sonst Anmelden, oder die Apps, wenn #apps in der Adresse steht
AC.setup({ api, esc, pep, msg, toast, putHtml, confirmCard, askPassword, mb, P, showPanel, soon, stepIn, stepOut, stepsDone, newWords, haveWords, others, lastOpen, localId, loadParams, wallets: () => walletsOf,
  acct: () => acct, pot: () => pot, me: () => me, isArc, openAccount, openWallet, askWallet, openLayer, askOut, changed: walletsChanged,
  myName: () => (isArc() ? me?.arc?.tag && `@${me.arc.tag}` : me?.held) || '', home: () => HOME, homeChain: () => (isArc() ? ARC : ACC), unit: () => (isArc() ? 'tARC' : HU),
  potOf, curType, mwebAddress: (words, chain, n) => MW.addressIn(words, chain, n), area });
subline();
lamp('wait', 'checking …');
boot();
