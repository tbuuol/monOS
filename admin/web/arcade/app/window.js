// App-Fenster (LiteWorldsQuest monOS): oeffnet eine eingeschriebene App, die der Betreiber freigeschaltet hat, in
// einer Sandbox (eigener leerer Ursprung: kein Zugriff auf diese Seite, ihre Cookies oder den Browser-Speicher mit
// den Woertern) und beantwortet ihre Fragen - nur die aus genau diesem Rahmen:
//   storage  arcade.storage: angemeldet auf der Box (je Konto und Seite), als Gast nur in diesem Browser
//   app      arcade.app: Zustand (offen)
//   access   arcade.access: Status; wallet() fragt den angemeldeten Nutzer (Karte), Zustimmung je Konto und App
//   senden   POST /r/send der App: Karte mit Empfaenger, Betrag/Inschrift, Gebuehr; signiert nur nach dem Ja (hier)
//   realtime arcade.realtime: Raeume mit Spielern aller Arcades (Gast oder @name), schnelle Spur (WebRTC, sonst ueber die Arcades), Anklingeln; Kamera, Mikrofon und Bildschirm (media.js)
//   contacts, groups  Adressbuch und private Gruppen (ARCADE): je Fenster einmal fragen, geoeffnet nur hier
//   svc, llm, node, apps, theme, owner, files, folder  Dienste anderer Arcades und der Rest (doors.js)
//   moonbrix arcade.moonbrix: Token und NFTs des Spielers auf Kotia lesen (Wallet-Zugriff), senden nur mit Karte je Vorgang
//   swap     arcade.swap.trade: Tausch zwischen zwei @name-Spielern im selben Raum, eine Transaktion (trade.rs)
import { makeMedia } from './media.js?v=1';
import { makeDoors } from './doors.js?v=2';
import * as K from '../kit.js?v=6';
import * as H from '../activity.js?v=5';
import { back } from '../back.js?v=1';
const $ = (s) => document.querySelector(s);
const esc = (t) => String(t ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
// Die Adresse nennt die App (?app=, gilt ueber alle Versionen) oder, in Links von frueher, die Karte einer Version (?id=).
// `id` ist die Karte der Version, die hier laeuft: daran haengen Zustimmung, Bitten und Ticket
const wanted = ((q) => q.get('app') || q.get('id') || '')(new URLSearchParams(location.search));
let id = '';
let frame = null, page = '', account = null, ticket = '';

// Kamera, Mikrofon, Bildschirm (media.js): Zustimmung, Bilder ueber dem Rahmen, Anzeige mit "Stop" in der Kopfzeile
let mediaLayer = null;
const media = makeMedia({
  tell: (name, ev, transfer) => tell(name, ev, transfer),
  card: (...a) => card(...a),
  name: () => (appInfo && appInfo.name) || 'this app',
  layer: () => { if (!mediaLayer) { mediaLayer = document.createElement('div'); mediaLayer.className = 'tiles'; $('#stage').append(mediaLayer); } return mediaLayer; },
  air: (what) => { $('#onairwhat').textContent = what; $('#onair').classList.toggle('on', !!what); },
  coming: (peer) => !peer.pieces && !(peer.tries >= 3 && peer.pc && ['failed', 'closed'].includes(peer.pc.connectionState)),
});
$('#onairstop').onclick = () => media.stopEverything();

/** Eine Frage an die Box. Fehler sind Saetze (kit.js say) und tragen `status`, `lost` (das kam nicht von der Box) und `unsure`
 *  (niemand weiss, ob eine Sendung hinausging). Jede nennt das Wallet, dem dieses Fenster gehoert (siehe hold) */
async function call(url, body) {
  const named = account ? { 'X-Wallet': account.pubkey.slice(0, 16) } : {};
  const opt = body === undefined ? { cache: 'no-store', credentials: 'same-origin', headers: named }
    : { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json', ...named }, body: JSON.stringify(body) };
  let r, j = null;
  try { r = await fetch(url, opt); j = await r.json(); } catch { /* unten */ }
  if (!j || typeof j !== 'object') throw Object.assign(new Error('The arcade is restarting or cannot be reached right now.'), { status: r?.status || 0, lost: true, unsure: body !== undefined });
  if (r.ok) return j;
  if (r.status === 409 && j.wallet) { hold(true); throw Object.assign(new Error('Another wallet is open in this browser now. Nothing was done.'), { status: 409 }); }
  const raw = String(j.error || `HTTP ${r.status}`);
  throw Object.assign(new Error(K.say(raw)), { status: r.status, raw, unsure: !!j.unsure || /offer unknown|^this request is (sent|approved|already)/.test(raw) });
}
const get = (url) => call(url), post = (url, body = {}) => call(url, body);

// Was kit.js (Karte, Gebuehr, Senden) von diesem Fenster braucht. ARCADE und Kotia stehen fest, jede andere Kette nennt die
// Bitte, um die es geht
const chains = new Map([['arctest', { name: 'ARCADE', unit: 'tARC', testnet: true }], ['kot', { name: 'Kotia', unit: 'KOT', testnet: false }]]);
// Was von hier aus gesendet wird, steht auch in der Activity des Arcade-Tabs (dieselbe verschluesselte Liste, offen erst nach dem Passwort)
H.setup({ api: call, who: () => acct?.address || null, full() {} });
const thisApp = () => (appInfo && appInfo.name) || 'An app';
K.setup({ api: call, esc, chain: (net) => chains.get(net) || null, full() {}, log: H.log, live: (_id, run) => { $('#run').textContent = run ? run.text : ''; } });
/** Was aus einer Zahlung wurde, oben ueber der App; ein Fehler bleibt, bis man ihn wegklickt */
function notice(text, bad = false) {
  const t = document.createElement('div'), s = document.createElement('span'), b = document.createElement('button');
  t.className = `told${bad ? ' bad' : ''}`; t.setAttribute('role', bad ? 'alert' : 'status');
  s.textContent = text; b.type = 'button'; b.textContent = '✕'; b.setAttribute('aria-label', 'Close'); b.onclick = () => t.remove();
  t.append(s, b); $('#stage').append(t);
  if (!bad) setTimeout(() => t.remove(), 8000);
}
/** Ein Satz statt der App, mit einem Knopf, wenn es etwas zu tun gibt */
function instead(text, button, act) {
  const p = document.createElement('p'), b = document.createElement('button');
  p.className = 'note'; p.textContent = text;
  if (button) { b.type = 'button'; b.textContent = button; b.onclick = act; p.append(document.createElement('br'), b); }
  $('#stage').replaceChildren(p);
}
// Alle Tabs teilen sich eine Sitzung. Wird in einem Arcade-Tab ein anderes Wallet geoeffnet, gilt sie ab da fuer jenes; diese App gehoert
// noch dem vorigen. Sie steht dann still, und die Box lehnt ab, was von hier kommt: so landet nichts im falschen (Website-Plan Paket 4).
// Geht ihr Wallet wieder auf, laeuft sie weiter; nach dem Neuladen spielt das andere
let held = null;
function hold(on) {
  if (!on) { held?.remove(); held = null; return; }
  if (held || !account || !frame) return;
  const add = (tag, text, cls = '') => { const x = document.createElement(tag); x.textContent = text; x.className = cls; return x; };
  const c = add('div', '', 'card'), row = add('div', '', 'row'), b = add('button', 'Reload', 'yes');
  held = add('div', '', 'ask');
  b.type = 'button'; b.onclick = () => location.reload();
  row.append(b);
  c.append(add('h2', 'Another wallet is open now'), add('p', `This app was opened by ${$('#who').textContent}. Nothing is saved until that wallet is open again in the Arcade tab.`),
    add('p', 'Reload to go on with the wallet that is open now.'), row);
  held.append(c); $('#stage').append(held);
  b.focus();
}
back($('.back'));
// Krypto erst bei Bedarf, dann auf die Heimat-Chain der Arcade gestellt (Adressform, Signatur-Praefix: crypto.js setHome)
let HOMEP = null;   // /api/home (Kotia)
async function loadC() {
  const c = await import('../crypto.js?v=18');
  HOMEP = await get('/api/home').catch(() => null);
  c.setHome(HOMEP);
  return c;
}

// ------------------------------------------------------------------ Woerter und Zustimmungen (Plan 2026-12-16)
// Die Box hat keine Nutzerdatenbank: die 12 Woerter liegen versiegelt (Passwort des Arcade-Tabs) in diesem Browser.
// Dieses Fenster ist ein eigener Tab: es nimmt den Block aus seinem sessionStorage, sonst aus "Remember on this device"
// (IndexedDB), sonst fragt es den offenen Arcade-Tab ueber BroadcastChannel – im selben Browser, nie ueber das Netz.
// Oeffnen, auch mit mehreren Wallets darin, kann ihn vault.js.
const SEAL = 'arcade-sealed';
let vaultNew = false;   // im Arcade-Tab hat sich der Tresor geaendert (anderes Passwort, ein Wallet mehr): die Kopie hier ist aelter
// Sicherheits-Fix 2026-12-21 (A-W03): der Arcade-Tab gibt den Block erst heraus, wenn man dort "Allow" klickt. Er meldet
// sich sofort mit "asking" (dann wartet dieses Fenster bis 2 Minuten); ohne Meldung in 1,5 s ist kein Arcade-Tab offen.
async function sealedBlob(V, note) {
  const own = V.tab();
  if (own && !vaultNew) return own;
  const kept = await V.kept();
  if (kept) return kept;
  return await askTab(note) || own;
}
function askTab(note) {
  return new Promise((res, rej) => {
    try {
      const bc = new BroadcastChannel('arcade-seal'), q = Math.random().toString(36).slice(2);
      let t = setTimeout(() => { bc.close(); res(null); }, 1500);
      bc.onmessage = (e) => {
        if (!e.data || e.data.id !== q) return;
        if (e.data.a === 'asking') {
          clearTimeout(t);
          t = setTimeout(() => { bc.close(); rej(new Error('No answer in the Arcade tab – try again.')); }, 120000);
          if (note) note.textContent = 'Switch to your Arcade tab and click "Allow" there …';
        } else if (e.data.a === 'timeout') {
          clearTimeout(t); bc.close(); rej(new Error('No answer in the Arcade tab – try again.'));
        } else if (e.data.a === 'denied') {
          clearTimeout(t); bc.close(); rej(new Error('Not allowed in the Arcade tab.'));
        } else if (e.data.a === 'sealed' && e.data.blob) {
          clearTimeout(t); bc.close(); res(e.data.blob);
        }
      };
      bc.postMessage({ q: 'sealed', id: q });
    } catch { res(null); }
  });
}
// Wer die App im Arcade-Tab mit einem Klick geoeffnet hat, bekam eine Nummer mit (hinter dem #): nur mit ihr gibt jener Tab den Nachweis her, wer hier
// spielt (app.js proofFor). Sie bleibt in diesem Fenster und steht nicht mehr in der Adresse, die jemand weitergibt
const PASS = 'arcade-pass';
const number = (() => {
  const h = location.hash.slice(1);
  try {
    if (/^[0-9a-f]{32}$/.test(h)) { sessionStorage.setItem(PASS, h); history.replaceState(null, '', location.pathname + location.search); return h; }
    return sessionStorage.getItem(PASS) || '';
  } catch { return ''; }
})();
/** Den Arcade-Tab um den Nachweis bitten -> {cert} oder {as: 'guest' | 'ask'}; null: er antwortet nicht, dann fragt die Karte wie immer */
function proof(more = {}) {
  return new Promise((ok) => {
    if (!number || !account) return ok(null);
    let bc, t = 0;
    try { bc = new BroadcastChannel('arcade-seal'); } catch { return ok(null); }
    const q = Math.random().toString(36).slice(2), end = (v) => { clearTimeout(t); bc.close(); ok(v); };
    t = setTimeout(() => end(null), 900);
    bc.onmessage = ({ data: d }) => {
      if (d?.id !== q) return;
      if (d.a === 'mine') { clearTimeout(t); t = setTimeout(() => end(null), 15000); }
      if (d.a === 'proof') end(d.cert ? { cert: d.cert } : d.as ? { as: d.as } : null);
    };
    bc.postMessage({ q: 'proof', id: q, n: number, ...more });
  });
}
let early = null;   // gleich beim Start gefragt: dann ist der Arcade-Tab noch wach
/** Dieses Konto in den Merkern des Browsers: Hash des Anmeldeschluessels, wie app.js localId */
async function localId() {
  C = C || await loadC();
  return C.bytesToHex(C.sha256(new TextEncoder().encode(`arcade-local:${account.pubkey}`))).slice(0, 24);
}
// Was in den Arcade-Tabs geschieht (app.js others): wer sich dort abmeldet, ist es auch hier, und die Kopie der Woerter geht;
// oeffnet jemand ein anderes Wallet, steht die App still
try {
  new BroadcastChannel('arcade-seal').onmessage = async ({ data: d }) => {
    if (d?.q === 'vault') { vaultNew = true; return; }
    if (!['in', 'out'].includes(d?.q) || !account) return;
    const mine = await localId();
    if (d.q === 'in') return hold(d.acct !== mine);
    if (!(d.ids || [d.acct]).includes(mine)) return;
    try { sessionStorage.removeItem(SEAL); } catch { /* egal */ }
    account = acct = cert = ringCert = early = null;
    walletOn = false; showWallet();
    leaveRooms();
    frame = held = null;
    $('#who').textContent = 'Signed out';
    instead('You signed out in the Arcade tab, so this app was closed here too.', 'Open it as a guest', () => location.reload());
  };
} catch { /* ohne Kanal bleibt es bei diesem Fenster */ }
// Zustimmungen fuehrt der Browser je Konto
async function grantSet(on) {
  const k = `arcade-grants:${await localId()}`;
  let g = {};
  try { g = JSON.parse(localStorage.getItem(k) || '{}'); } catch { /* leer */ }
  if (on) g[id] = Math.floor(Date.now() / 1000); else delete g[id];
  try { localStorage.setItem(k, JSON.stringify(g)); } catch { /* egal */ }
}

// ------------------------------------------------------------------ Speicher
// Ein Gast spielt nach einer neuen Version der App weiter: der Stand haengt an der App (bis 2026-12-26 an der Fassung ihrer Seite,
// was dort liegt, zieht einmal um)
const localKey = () => `arcade-app:${appInfo.id}`;
function localItems() {
  const before = `arcade-page:${page}`;
  try {
    const old = localStorage.getItem(before);
    if (old && !localStorage.getItem(localKey())) {
      localStorage.removeItem(before);
      try { localStorage.setItem(localKey(), old); } catch { localStorage.setItem(before, old); return JSON.parse(old); }
    }
    return JSON.parse(localStorage.getItem(localKey()) || '{}');
  } catch { return {}; }
}
function localSave(items) { try { localStorage.setItem(localKey(), JSON.stringify(items)); return true; } catch { return false; } }

async function storage(m) {
  if (account) {
    if (m.op === 'load') return { items: (await get(`/api/storage/${page}`)).items || {} };
    const r = await post(`/api/storage/${page}`, { op: m.op, key: m.key, value: m.value });
    return m.op === 'history' ? { history: r.history || {} } : {};
  }
  // Gast: nur in diesem Browser, ohne Verlauf
  const items = localItems();
  if (m.op === 'load') return { items };
  if (m.op === 'history') return { history: {} };
  if (m.op === 'set') { if (String(m.value).length > 65536) throw new Error('a value is at most 65536 characters'); items[String(m.key)] = String(m.value); }
  else if (m.op === 'remove') delete items[String(m.key)];
  else if (m.op === 'clear') for (const k of Object.keys(items)) delete items[k];
  else throw new Error('unknown op');
  if (!localSave(items)) throw new Error('this browser keeps nothing for the page');
  return {};
}

/** Wer hier als Gast gespielt hat und jetzt angemeldet ist, kann seinen Stand mitnehmen (Website-Plan A13). Was das Konto in dieser App
 *  schon hat, wird nie ungefragt ersetzt; nach einem Nein fragt erst ein neuer Gast-Stand wieder. -> ein Satz, wenn es nicht ging */
async function guestProgress() {
  const items = localItems(), keys = Object.keys(items), no = `arcade-app-no:${appInfo.id}`;
  if (!keys.length) return '';
  C = C || await loadC();
  const print = C.bytesToHex(C.sha256(new TextEncoder().encode(JSON.stringify(items)))).slice(0, 16), store = `/api/storage/${page}`;
  try { if (localStorage.getItem(no) === print) return ''; } catch { return ''; }
  let there;
  try { there = Object.keys((await get(store)).items || {}); } catch { return ''; }   // beim naechsten Mal
  const name = appInfo.name || 'this app', who = $('#who').textContent;
  const take = there.length
    ? !await card('Which progress do you want to keep?', [`You played ${name} here as a guest, and your account ${who} has progress of its own.`, 'Only one of them can be in your account.'], 'Keep my account’s', 'Take the guest’s')
    : await card('Take your guest progress with you?', [`You played ${name} here as a guest. That progress can move into your account ${who}. Then it is there on every device.`], 'Take it with me', 'Not now');
  try {
    if (!take) { localStorage.setItem(no, print); return ''; }
    for (const k of keys) await post(store, { op: 'set', key: k, value: items[k] });
    for (const k of there) if (!Object.hasOwn(items, k)) await post(store, { op: 'remove', key: k });
    localStorage.removeItem(localKey()); localStorage.removeItem(no);
    return '';
  } catch (e) { return `Your guest progress could not be moved completely: ${e.message} It is still in this browser, and the question comes back next time.`; }
}

// ------------------------------------------------------------------ Raeume (arcade.realtime)
// Der Raum heisst im Mesh "<diese Seite>/<Raum>"; die Marke kennt nur dieses Fenster. Ereignisse holt es per
// Long-Polling und reicht sie an den Rahmen weiter.
//
// SCHNELLE SPUR (join mit {fast: true}): jedes Spielerpaar wird direkt verbunden (WebRTC, zwei Datenkanaele: 'u'
// ungeordnet ohne Wiederholung, 'r' geordnet zuverlaessig). Ausgehandelt wird ueber den Raum, als versteckte
// Nachrichten im Format der Arcades ("\u001farcade-rtc:" + {to, k, i, n, d}, Stuecke zu 300 Zeichen): die kleinere
// Kennung bietet an, jede Seite schickt EINE verkleinerte Beschreibung mit ihren Kandidaten (kein Nachreichen).
// Kommt keine direkte Verbindung zustande (12 s), traegt der Raum das Paar ('room'), hoechstens 3 Nachrichten/s.
// Die Verbindungen leben HIER, nicht in der App in der Sandbox; die App hoert {type: 'fast'} und {type: 'peer'}.
const RTC = '\u001farcade-rtc:', FAST_WAIT = 12000, FAST_MAX = 16384, FAST_PEERS = 19, FAST_PEERS_MAX = 60, RTC_PIECE = 300, FAST_TO_MAX = 64;
const ICE = [{ urls: 'stun:stun.cloudflare.com:3478' }];
const LANES_EVERY = 2000, LANE_MAX = 10000, LANE_BATCH = 32, LANE_BYTES = 60000;
const seats = {};   // Raumname der Seite -> Platz

function tell(name, ev, transfer) { if (frame) frame.contentWindow.postMessage({ arcade: 'realtime', event: { ...ev, room: name } }, '*', transfer || []); }

function b64(buf) { const u = new Uint8Array(buf); let s = ''; for (let i = 0; i < u.length; i++) s += String.fromCharCode(u[i]); return btoa(s); }
function unb64(t) { const x = atob(t), u = new Uint8Array(x.length); for (let i = 0; i < x.length; i++) u[i] = x.charCodeAt(i); return u.buffer; }

// Beschreibung verkleinert (wie die Arcades): ICE-Name und -Passwort, DTLS-Fingerabdruck und Rolle, bis 10 UDP-Kandidaten
const SDP_KEEP = { r: 3, s: 4, p: 2, h: 10 }, SDP_MOST = 10;
function sdpPack(sdp, kind) {
  const out = { t: kind, c: [] }, found = { r: [], s: [], p: [], h: [] };
  for (const l of sdp.split(/\r?\n/)) {
    let m;
    if ((m = /^a=ice-ufrag:(.+)$/.exec(l))) out.u = m[1];
    else if ((m = /^a=ice-pwd:(.+)$/.exec(l))) out.p = m[1];
    else if ((m = /^a=fingerprint:sha-256 (.+)$/i.exec(l))) out.f = m[1].replace(/:/g, '');
    else if ((m = /^a=setup:(\w+)$/.exec(l))) out.s = m[1];
    else if ((m = /^a=candidate:\S+ 1 udp \d+ (\S+) (\d+) typ (host|srflx|prflx|relay)/i.exec(l))) {
      const k = m[3][0].toLowerCase();
      if (found[k].length < SDP_KEEP[k]) found[k].push(`${m[1]} ${m[2]} ${k}`);
    }
  }
  for (const k of ['r', 's', 'p', 'h']) for (const c of found[k]) if (out.c.length < SDP_MOST) out.c.push(c);
  return out;
}
function sdpUnpack(o) {
  const types = { h: ['host', 2130706431], s: ['srflx', 1694498815], p: ['prflx', 1862270975], r: ['relay', 16777215] };
  const fp = String(o.f || '').toUpperCase().match(/../g) || [];
  const lines = ['v=0', `o=- ${Date.now()} 2 IN IP4 127.0.0.1`, 's=-', 't=0 0', 'a=group:BUNDLE 0', 'a=msid-semantic: WMS',
    'm=application 9 UDP/DTLS/SCTP webrtc-datachannel', 'c=IN IP4 0.0.0.0', `a=ice-ufrag:${o.u}`, `a=ice-pwd:${o.p}`,
    `a=fingerprint:sha-256 ${fp.join(':')}`, `a=setup:${o.s}`, 'a=mid:0', 'a=sctp-port:5000', 'a=max-message-size:262144'];
  (o.c || []).forEach((c, i) => {
    const f = String(c).split(' '), t = types[f[2]] || types.h;
    lines.push(`a=candidate:${i + 1} 1 udp ${t[1] - i} ${f[0]} ${f[1]} typ ${t[0]}${t[0] === 'host' ? '' : ' raddr 0.0.0.0 rport 0'}`);
  });
  lines.push('a=end-of-candidates');
  return { type: o.t === 'o' ? 'offer' : 'answer', sdp: lines.join('\r\n') + '\r\n' };
}

const wantsLink = (s, id) => !s.link || s.link.includes(String(id));
function peerSay(name, s, p, state) {
  const peer = s.fast && s.fast.peers[p.id];
  if (peer) { if (peer.state === state) return; peer.state = state; }
  tell(name, { type: 'peer', member: p, state });
}
function fastSignal(name, s, to, body) {
  const text = JSON.stringify(body), k = (++s.fast.k).toString(36), n = Math.ceil(text.length / RTC_PIECE);
  for (let i = 0; i < n; i++) s.fast.out.push({ to, k, i, n, d: text.slice(i * RTC_PIECE, (i + 1) * RTC_PIECE) });
  fastPump(name, s);
}
const viaRoom = (s) => Object.values(s.fast.peers).some((p) => p.state === 'room');
// Was die schnelle Spur im Raum sagt: hoechstens 3/s (die App behaelt Platz fuer ihre eigenen 5/s)
function fastPump(name, s) {
  if (!s.fast || s.fast.pump) return;
  s.fast.pump = setInterval(() => {
    if (!s.fast || seats[name] !== s) return;
    let msg = s.fast.out.shift();
    if (!msg && viaRoom(s)) {
      let it = null;
      if (s.fast.reliable.length) { it = s.fast.reliable.shift(); msg = { f: 1, r: 1, d: it.d }; }
      else if (s.fast.latest != null) { it = s.fast.latest; msg = { f: 1, d: it.d }; s.fast.latest = null; }
      if (it && it.b) msg.b = 1;
      if (it && it.t) msg.t = it.t;
    }
    if (!msg) { if (!viaRoom(s)) { clearInterval(s.fast.pump); s.fast.pump = null; } return; }
    post('/rt/send', { token: s.token, data: RTC + JSON.stringify(msg) }).catch(() => {});
  }, 340);
}
// Der Weg ueber die Arcades (rt.rs /rt/fast, meshd fast.rs): fuer jeden, den der Browser nicht direkt erreicht. Ist er
// da, ist das Paar 'direct' wie mit WebRTC; sonst traegt der Raum (hoechstens 3/s).
const rtcOpen = (peer) => !!peer.r && peer.r.readyState === 'open' && !!peer.pc && !['failed', 'closed'].includes(peer.pc.connectionState);
function wayOf(name, s, peer) {
  if (rtcOpen(peer) || s.fast.lanes[peer.p.id]) { clearTimeout(peer.timer); peerSay(name, s, peer.p, 'direct'); }
  else if (peer.state === 'direct' || peer.pieces) { clearTimeout(peer.timer); peerSay(name, s, peer.p, 'room'); fastPump(name, s); }
}
async function lanesLook(name, s) {
  const fast = s.fast;
  if (!fast || seats[name] !== s || Object.values(fast.peers).every(rtcOpen)) return;   // niemand braucht ihn
  let r; try { r = await get(`/rt/lanes?token=${s.token}`); } catch { r = {}; }
  if (s.fast !== fast) return;
  fast.lanes = r.lanes || {};
  for (const peer of Object.values(fast.peers)) wayOf(name, s, peer);
}
// Unzuverlaessiges, das noch wartet, weicht dem Neuesten fuer dieselben Spieler; Zuverlaessiges bleibt in seiner Reihe
function laneSend(s, msg) {
  const lane = s.fast.lane, key = msg.reliable ? null : msg.to.join(',');
  if (key !== null) {
    const i = lane.out.findIndex((x) => !x.reliable && x.to.join(',') === key);
    if (i >= 0) { lane.out[i] = msg; return; }
  } else if (lane.out.length >= LANE_MAX) return;
  lane.out.push(msg);
  laneNext(s, s.fast);
}
async function laneNext(s, fast) {
  const lane = fast.lane;
  if (lane.busy) return;
  lane.busy = true;
  while (s.fast === fast && lane.out.length) {
    let n = 0, size = 0;
    while (n < lane.out.length && n < LANE_BATCH && (!n || size + (lane.out[n].data || lane.out[n].b64).length <= LANE_BYTES)) { size += (lane.out[n].data || lane.out[n].b64).length; n++; }
    const msgs = lane.out.splice(0, n);
    let r; try { r = await post('/rt/fast', { token: s.token, msgs }); } catch { r = { done: 0, wait: true, lost: true }; }
    if (r.wait) {
      lane.out.unshift(...msgs.slice(r.done | 0).filter((m) => m.reliable));
      await new Promise((ok) => setTimeout(ok, r.lost ? 1000 : 50));
    }
  }
  lane.busy = false;
}
function fastDrop(s, id, keep) {
  const peer = s.fast && s.fast.peers[id];
  if (!peer) return;
  clearTimeout(peer.timer);
  media.gone(s, peer, keep);
  try { if (peer.pc) peer.pc.close(); } catch {}
  delete s.fast.peers[id];
}
function fastMeet(name, s, p) {
  if (!s.fast || p.id === s.me.id || s.fast.peers[p.id] || !wantsLink(s, p.id)) return;
  if (Object.keys(s.fast.peers).length >= (s.fastMax || FAST_PEERS)) return;
  const peer = s.fast.peers[p.id] = { p, state: '', tries: 0, born: Date.now() };
  peerSay(name, s, p, 'connecting');
  if (s.me.id < p.id) fastOffer(name, s, peer);
  if (s.fast.lanes[p.id]) wayOf(name, s, peer); else if (s.fast.look) setTimeout(() => lanesLook(name, s), 600);
  peer.timer = setTimeout(() => {
    if (s.fast && s.fast.peers[p.id] === peer && peer.state !== 'direct') { peerSay(name, s, p, 'room'); fastPump(name, s); }
  }, FAST_WAIT);
}
// STUN und Relay fremder Arcades (relay.rs); ohne Antwort das oeffentliche STUN
function iceOf(s) {
  const f = s.fast;
  if (!f.ice || Date.now() > f.iceUntil) {
    f.iceUntil = Date.now() + 1800000;
    f.ice = get(`/rt/ice?token=${s.token}`).then((r) => { if (!r.relay) f.iceUntil = Date.now() + 60000; return r.iceServers || ICE; }, () => { f.iceUntil = 0; return ICE; });
  }
  return f.ice;
}
function fastPc(name, s, peer, ice) {
  try { if (peer.pc) peer.pc.close(); } catch {}
  const pc = peer.pc = new RTCPeerConnection({ iceServers: ice });
  peer.u = pc.createDataChannel('u', { negotiated: true, id: 0, ordered: false, maxRetransmits: 0 });
  peer.r = pc.createDataChannel('r', { negotiated: true, id: 1, ordered: true });
  for (const dc of [peer.u, peer.r]) {
    dc.binaryType = 'arraybuffer';
    dc.onopen = () => { if (peer.pc === pc && s.fast) wayOf(name, s, peer); };
    dc.onmessage = (ev) => tell(name, { type: 'fast', member: peer.p, data: ev.data });
  }
  media.link(name, s, peer, pc);
  pc.onconnectionstatechange = () => {
    if (peer.pc !== pc || !s.fast || s.fast.peers[peer.p.id] !== peer) return;
    if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
      if (peer.state === 'direct') { wayOf(name, s, peer); lanesLook(name, s); }
      else if (!s.fast.lanes[peer.p.id]) { peerSay(name, s, peer.p, 'room'); fastPump(name, s); }
      if (s.me.id < peer.p.id && peer.tries < 3 && !peer.pieces) setTimeout(() => { if (s.fast && s.fast.peers[peer.p.id] === peer) fastOffer(name, s, peer); }, 2000 * peer.tries);
    }
  };
  return pc;
}
// bis alle Kandidaten da sind, hoechstens 2,5 s
function gathered(pc) {
  return new Promise((done) => {
    if (pc.iceGatheringState === 'complete') return done();
    const t = setTimeout(done, 2500);
    pc.addEventListener('icegatheringstatechange', () => { if (pc.iceGatheringState === 'complete') { clearTimeout(t); done(); } });
  });
}
async function fastOffer(name, s, peer) {
  peer.tries++;
  try {
    const fast = s.fast, ice = await iceOf(s);
    if (s.fast !== fast || fast.peers[peer.p.id] !== peer) return;
    const pc = fastPc(name, s, peer, ice);
    await pc.setLocalDescription(await pc.createOffer());
    await gathered(pc);
    if (peer.pc === pc) fastSignal(name, s, peer.p.id, sdpPack(pc.localDescription.sdp, 'o'));
  } catch {}
}
async function fastAnswer(name, s, p, o) {
  let peer = s.fast.peers[p.id];
  if (!peer) { fastMeet(name, s, p); peer = s.fast.peers[p.id]; }
  if (!peer) { if (!wantsLink(s, p.id)) fastSignal(name, s, p.id, { t: 'n' }); return; }
  try {
    const fast = s.fast, ice = await iceOf(s);
    if (s.fast !== fast || fast.peers[p.id] !== peer) return;
    const pc = fastPc(name, s, peer, ice);
    await pc.setRemoteDescription(sdpUnpack(o));
    await pc.setLocalDescription(await pc.createAnswer());
    await gathered(pc);
    if (peer.pc === pc) fastSignal(name, s, p.id, sdpPack(pc.localDescription.sdp, 'a'));
  } catch {}
}
// Eine versteckte Nachricht der schnellen Spur aus dem Raum
function rtcHeard(name, s, p, text) {
  let msg; try { msg = JSON.parse(text); } catch { return; }
  if (!s.fast || !p || p.id === s.me.id) return;
  if (msg.f) {                                   // Daten, die der Raum fuer ein Paar ohne direkte Verbindung traegt
    const peer = s.fast.peers[p.id];
    if (peer && peer.state === 'direct' && rtcOpen(peer)) return;
    if (msg.t && (!Array.isArray(msg.t) || !msg.t.includes(s.me.id))) return;
    if (typeof msg.d === 'string') { try { tell(name, { type: 'fast', member: p, data: msg.b ? unb64(msg.d) : msg.d }); } catch {} }
    return;
  }
  if (msg.to !== s.me.id || typeof msg.d !== 'string') return;
  const key = `${p.id}/${msg.k}`, got = s.fast.parts[key] || (s.fast.parts[key] = []);
  got[msg.i | 0] = msg.d;
  const n = msg.n | 0;
  if (n < 1 || n > 8) { delete s.fast.parts[key]; return; }
  for (let i = 0; i < n; i++) if (got[i] == null) return;
  delete s.fast.parts[key];
  let o; try { o = JSON.parse(got.join('')); } catch { return; }
  if (o.t === 'n') { if (s.fast.peers[p.id]) { fastDrop(s, p.id); peerSay(name, s, p, 'gone'); } return; }
  if (o.t === 'h') {                             // sie wollen die Verbindung und warten auf unser Angebot
    let ph = s.fast.peers[p.id];
    if (ph && o.s && ph.s && ph.s !== o.s) { fastDrop(s, p.id); ph = null; }
    if (!ph) { fastMeet(name, s, p); ph = s.fast.peers[p.id]; if (ph) ph.s = o.s; return; }
    if (o.s) ph.s = o.s;
    if (ph.state !== 'direct' && s.me.id < p.id && !(ph.tries && Date.now() - ph.born < 8000)) fastOffer(name, s, ph);
    return;
  }
  if (o.t === 'p') {                             // dort gibt es kein WebRTC (Desktop einer anderen Arcade): der Weg der Arcades
    const pp = s.fast.peers[p.id];
    if (pp && !rtcOpen(pp)) { pp.pieces = true; try { if (pp.pc) pp.pc.close(); } catch {} wayOf(name, s, pp); lanesLook(name, s); }
    return;
  }
  if (o.t === 'o') fastAnswer(name, s, p, o);
  else if (o.t === 'a') {
    const pr = s.fast.peers[p.id];
    if (pr && pr.pc && pr.pc.signalingState === 'have-local-offer' && !pr.pc.currentRemoteDescription) pr.pc.setRemoteDescription(sdpUnpack(o)).catch(() => {});
  }
}
// fast.send der App: direkt an jedes verbundene Gegenueber, sonst ueber die Arcades, zuletzt ueber den Raum
function fastSend(s, m) {
  if (!s.fast) return;
  const bin = m.data instanceof ArrayBuffer;
  const data = bin ? m.data : String(m.data == null ? '' : m.data);
  if ((bin ? data.byteLength : data.length) > FAST_MAX) return;
  const to = Array.isArray(m.to) ? m.to.slice(0, FAST_TO_MAX).map(String) : null;
  let room = false;
  const lane = [];
  for (const [id, peer] of Object.entries(s.fast.peers)) {
    if (to && !to.includes(id)) continue;
    const dc = m.reliable ? peer.r : peer.u;
    if (rtcOpen(peer) && dc.readyState === 'open') { try { dc.send(data); } catch {} }
    else if (s.fast.lanes[id]) lane.push(id);
    else if (peer.state === 'room') room = true;
  }
  if (lane.length) laneSend(s, { to: lane.slice(0, FAST_TO_MAX), reliable: !!m.reliable, ...(bin ? { b64: b64(data) } : { data }) });
  if (room) {
    const d = bin ? b64(data) : data, it = { d };
    if (bin) it.b = 1;
    if (to) it.t = to;
    if (d.length <= 400 && JSON.stringify(it).length <= 470) {
      if (m.reliable) { if (s.fast.reliable.length < 50) s.fast.reliable.push(it); } else s.fast.latest = it;
    }
  }
}
function fastStart(name, s) {
  s.fast = { peers: {}, lanes: {}, lane: { out: [], busy: false }, look: 0, out: [], parts: {}, latest: null, reliable: [], k: 0, s: Math.random().toString(36).slice(2, 10) };
  for (const p of Object.values(s.members)) {
    fastMeet(name, s, p);
    if (s.fast.peers[p.id] && p.id < s.me.id) fastSignal(name, s, p.id, { t: 'h', s: s.fast.s });
  }
  s.fast.look = setInterval(() => lanesLook(name, s), LANES_EVERY);
  lanesLook(name, s);
}
function fastStop(s) {
  if (!s || !s.fast) return;
  for (const id of Object.keys(s.fast.peers)) fastDrop(s, id, true);
  clearInterval(s.fast.pump);
  clearInterval(s.fast.look);
  s.fast = null;
}

// Ereignisse des Raums: versteckte Nachrichten (\u001f...) gehen nicht an die App
function heard(name, s, ev) {
  const p = ev.member;
  if (ev.type === 'message' && typeof ev.data === 'string' && ev.data.startsWith('\u001f')) {
    if (ev.data.startsWith(RTC)) rtcHeard(name, s, p, ev.data.slice(RTC.length));
    else if (ev.data.startsWith(TRADE)) tradeHeard(name, s, p, ev.data.slice(TRADE.length));
    return;
  }
  if (ev.type === 'fast') {                      // ueber die Arcades: nur von jemandem, mit dem die App verbunden ist
    if (!s.fast || !p || !s.fast.peers[p.id]) return;
    try { tell(name, { type: 'fast', member: p, data: typeof ev.b64 === 'string' ? unb64(ev.b64) : ev.data }); } catch {}
    return;
  }
  if (ev.type === 'join' && p) { s.members[p.id] = p; fastMeet(name, s, p); }
  if (ev.type === 'leave' && p) { delete s.members[p.id]; if (s.fast && s.fast.peers[p.id]) { fastDrop(s, p.id); peerSay(name, s, p, 'gone'); } }
  if (ev.type === 'rejoined' && s.fast) { fastStop(s); fastStart(name, s); }
  tell(name, ev);
}
async function pollSeat(name, s) {
  while (s.live) {
    try {
      const r = await get(`/rt/poll?token=${s.token}&wait=25`);
      for (const ev of r.events || []) heard(name, s, ev);
    } catch (e) {
      if (e.status === 404) { s.live = false; media.close(s); fastStop(s); tell(name, { type: 'closed', why: 'the arcade closed this seat' }); return; }
      await new Promise((ok) => setTimeout(ok, 3000));
    }
  }
}
async function fastRoutes(s) {
  const out = {};
  if (!s.fast) return out;
  await Promise.all(Object.entries(s.fast.peers).map(async ([id, peer]) => {
    if (!rtcOpen(peer)) { out[id] = s.fast.lanes[id] || (peer.state === 'room' ? 'none' : 'connecting'); return; }
    try {
      const st = await peer.pc.getStats();
      let pair = null; const byId = {};
      st.forEach((r) => { byId[r.id] = r; });
      st.forEach((r) => { if (r.type === 'transport' && r.selectedCandidatePairId) pair = byId[r.selectedCandidatePairId]; });
      if (!pair) st.forEach((r) => { if (!pair && r.type === 'candidate-pair' && r.nominated && r.state === 'succeeded') pair = r; });
      const near = pair && byId[pair.localCandidateId], far = pair && byId[pair.remoteCandidateId];
      out[id] = near && near.candidateType === 'relay' || far && far.candidateType === 'relay' ? 'relay' : 'direct';
    } catch { out[id] = 'direct'; }
  }));
  return out;
}
const canMedia = (s) => ({ media: !!s.fast && media.can(), screen: media.canScreen() });
async function realtime(m) {
  const name = String(m.room || '');
  if (m.op === 'join') {
    if (seats[name]) { const s = seats[name]; return { online: true, me: s.me, members: Object.values(s.members), fast: !!s.fast, ...canMedia(s) }; }
    const cert = await playerCert();
    const r = await post('/rt/join', { page, room: name, game: String(m.game || ''), fast: !!m.fast, ...(cert || {}) });
    if (!r.online) return { online: false, why: r.why || 'offline', fast: false, media: false };
    const s = seats[name] = { token: r.token, me: r.me, members: {}, live: true, fast: null,
      link: Array.isArray(m.link) ? m.link.slice(0, FAST_PEERS_MAX).map(String) : null, fastMax: Math.max(1, Math.min(FAST_PEERS_MAX, (m.max | 0) || FAST_PEERS)) };
    for (const p of r.members || []) s.members[p.id] = p;
    if (m.fast) fastStart(name, s);
    pollSeat(name, s);
    return { online: true, me: r.me, members: r.members || [], fast: !!s.fast, ...canMedia(s) };
  }
  if (m.op === 'ring') return ringOut(m);
  if (m.op === 'ringed') return { ring: ringId && page ? (await get(`/rt/ring?id=${ringId}&page=${page}`).catch(() => ({}))).ring || null : null };
  const s = seats[name];
  if (m.op === 'fast') { if (s) fastSend(s, m); return null; }       // viele je Sekunde: nie beantwortet
  if (!s) throw new Error('join the room first');
  if (m.op === 'send') { await post('/rt/send', { token: s.token, data: String(m.data || '') }); return {}; }
  if (m.op === 'media') return media.door(name, s, m);
  if (m.op === 'leave') { s.live = false; media.close(s); fastStop(s); delete seats[name]; post('/rt/leave', { token: s.token }).catch(() => {}); return {}; }
  if (m.op === 'fastroutes') return { routes: await fastRoutes(s) };
  if (m.op === 'fastlink') {
    s.link = Array.isArray(m.link) ? m.link.slice(0, FAST_PEERS_MAX).map(String) : null;
    s.fastMax = Math.max(1, Math.min(FAST_PEERS_MAX, (m.max | 0) || FAST_PEERS));
    if (s.fast) {
      for (const id of Object.keys(s.fast.peers)) if (!wantsLink(s, id)) { const p = s.fast.peers[id].p; fastDrop(s, id); peerSay(name, s, p, 'gone'); fastSignal(name, s, p.id, { t: 'n' }); }
      for (const p of Object.values(s.members)) { const had = !!s.fast.peers[p.id]; fastMeet(name, s, p); if (!had && s.fast.peers[p.id] && p.id < s.me.id) fastSignal(name, s, p.id, { t: 'h' }); }
    }
    return { fast: !!s.fast };
  }
  throw new Error('not available on this arcade yet');
}
// Anklingeln (rings.rs): der Anrufer beweist seine ARCADE-Adresse wie in einem Raum; der Schluessel ist derselbe
const ringId = /^[0-9a-f]{16}$/.test(new URLSearchParams(location.search).get('ring') || '') ? new URLSearchParams(location.search).get('ring') : '';
let ringCert = null;
async function ringOut(m) {
  if (!account) throw new Error('sign in first: a ring says who you are');
  if (!ownNet()) throw new Error('ringing works in apps on tARC and tPEP');
  if (!ringCert || ringCert.expires < Date.now() / 1000 + 600) {
    const h = await get('/rt/hello?net=arctest');
    if (!h.online) return { rung: false, why: h.why || 'this arcade is not on the mesh' };
    if (!h.sign || !h.who.address) throw new Error('Reload the Arcade tab and sign in again: a ring says who you are');
    const tab = acct ? null : await proof({ ring: true });
    const a = acct || await keyCard(`Ring someone from ${(appInfo && appInfo.name) || 'this app'}?`,
      ['They see your @name or address. It only rings if you are in their address book and they switched ringing on for this app.', 'Your browser signs a proof for this once (valid for one day). Nobody can spend anything with it.'], 'Ring', 'Not now', tab && (() => proof({ ring: true, yes: true })));
    if (!a) return { rung: false, why: 'not now' };
    C = C || await loadC();
    ringCert = a.cert || { address: h.who.address, expires: h.sign.expires, sig: C.signMessage(a.priv, h.sign.message) };
  }
  const r = await post('/rt/ring', { page, to: String(m.to || ''), line: String(m.line || ''), link: String(m.link || ''), ...ringCert });
  return { rung: !!r.rung, why: r.why || '' };
}
function leaveRooms() {
  for (const s of Object.values(seats)) {
    s.live = false;
    media.close(s);
    fastStop(s);
    try { navigator.sendBeacon('/rt/leave', new Blob([JSON.stringify({ token: s.token })], { type: 'application/json' })); } catch {}
  }
}
window.addEventListener('pagehide', leaveRooms);

// ------------------------------------------------------------------ Wallet-Zugriff (arcade.access.wallet)
// Die Karte zeichnet DIESES Fenster ueber dem Rahmen, wo die App nicht hinkommt; die App bekommt nur die Antwort.
// Die Zustimmung fuehrt der Browser (grantSet) und gibt sie der Box (/api/access/<Karte>, dort nur im RAM der Sitzung);
// /r/wallet fragt sie bei jedem Aufruf,
// darum wirken Ja und Zuruecknehmen sofort, ohne die Seite neu zu laden (das Ticket hat der Rahmen schon).
let walletOn = false, asking = null, appInfo = null;

function showWallet() { $('#wallet').classList.toggle('on', walletOn); }

/** Wer die App gemacht hat: sein Name, sonst der Anfang seiner Adresse (E1) */
const maker = () => appInfo.by || (appInfo.creator ? `${String(appInfo.creator).slice(0, 10)}…` : 'unknown');

/** Die Bestaetigung vor jeder Zahlung: dieselbe Karte wie auf der Seite (kit.js card: rot bei echtem Geld, Gebuehr aenderbar),
 *  ueber dem Rahmen, wo die App nicht hinkommt. -> true, false oder {rate} */
async function confirm(title, lines, yes, opt) {
  const box = document.createElement('div'), c = document.createElement('div');
  box.className = 'ask'; c.className = 'card'; box.append(c);
  $('#stage').append(box);
  try { return await K.card(c, title, lines, yes, opt); } finally { box.remove(); }
}
/** Der Knoten schwieg beim Senden: nachsehen, was daraus wurde. Noch einmal gesendet wird nichts */
async function lookUp(chain, txid) {
  const r = await K.wentOut(chain, txid);
  if (r) return;
  throw Object.assign(new Error(r === false ? 'Not sent. Nothing went out, you can try again.' : 'It is not sure whether this went out. Look at what you own before you try again.'), { unsure: r !== false });
}

/** `pick`: laeuft direkt im Klick auf Ja (Dialoge des Browsers brauchen das); sein Ergebnis ist die Antwort */
function card(title, text, yes, no, pick) {
  return new Promise((done) => {
    const box = document.createElement('div');
    box.className = 'ask';
    const c = document.createElement('div');
    c.className = 'card';
    const h = document.createElement('h2'); h.textContent = title;
    c.append(h);
    for (const t of text) { const p = document.createElement('p'); p.textContent = t; c.append(p); }
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = no;
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = yes;
    row.append(bn, by); c.append(row); box.append(c);
    const end = (v) => { box.remove(); done(v); };
    bn.onclick = () => end(false);
    by.onclick = async () => { if (!pick) return end(true); by.disabled = bn.disabled = true; end(await pick()); };
    $('#stage').append(box);
    by.focus();
  });
}

async function walletAsk() {
  if (!account) throw new Error('wallet off: sign in first: wallet access is for a player who is signed in');
  if (walletOn) return { wallet: true, status: 'already' };
  if (asking) return asking;                       // eine Karte zur Zeit; jede Frage bekommt dieselbe Antwort
  asking = (async () => {
    const name = appInfo.name || 'This app';
    const yes = await card(`${name} wants to see your wallet`, [
      `${name} by ${maker()} wants to know who is playing: your ${chainWord()} address${ownNet() ? ' and @name' : account.tag ? ` and ${account.tag}` : ''}, your ${chainWord()} balance and how many inscriptions you own there.`,
      'The app cannot spend anything with this. You can revoke your consent in the bar at the top at any time.',
    ], 'Yes, show', 'No');
    if (!yes) return { wallet: false, status: 'declined' };
    await post(`/api/access/${id}`, { wallet: true });
    await grantSet(true);
    walletOn = true; showWallet();
    return { wallet: true, status: 'allowed' };
  })();
  try { return await asking; } finally { asking = null; }
}

// ------------------------------------------------------------------ Senden (POST /r/send der App, sendreq.rs)
// Die App stellt nur eine Bitte. Dieses Fenster fragt die Box nach offenen Bitten seiner Seite, laesst die
// UNSIGNIERTE Transaktion bauen und zeigt sie. Nur nach dem Ja entsperrt der Browser den Tresor mit dem Passwort,
// signiert hier (crypto.js signTx) und die Box sendet genau das. Die Schluessel verlassen den Browser nie.
let acct = null, sendBusy = false, C = null;
// Laeuft die App auf einer Kette mit eigenem Wallet und @names (tPEP, tARC)? Sonst (MoonBrix) gilt Kotia
const ownNet = () => !!appInfo && (appInfo.chain === 'test' || appInfo.chain === 'arctest');
const chainWord = () => ({ test: 'tPEP', arctest: 'tARC' }[appInfo && appInfo.chain] || 'Kotia');
const myAddress = () => (account ? (ownNet() ? (account.apps || {})[appInfo.chain] : account.address) || '' : '');

// ------------------------------------------------------------------ als @name in Raeumen (rt.rs "wer ist wer")
// Angemeldet spielt man als die eigene Adresse: der Browser signiert einmal je Sitzung die Worte, die die Box nennt
// (arcade-realtime / Netz / Knoten / Adresse / Ablauf, wie signmessage). Aus dem Arcade-Tab geoeffnet, unterschreibt jener (proof oben):
// der Klick auf "Open" war das Ja, ein Passwort braucht es nicht (Paket 7, E2). Sonst fragt die Karte; wer nicht mag, spielt als Gast.
// Die Worte und der Schluessel bleiben im Browser; die Box prueft nur die Signatur.
let cert = null, asGuest = false, certAsking = null;

const certCard = (who, quick) => keyCard(`Play in ${(appInfo && appInfo.name) || 'This app'} as ${who.tag ? (who.tag.includes('.') ? who.tag : `@${who.tag}`) : 'yourself'}?`,
  ['The other players then see your name and your address instead of a guest name. Your browser signs a proof for this once (valid for one day). Nobody can spend anything with it.'],
  'Play as me', 'Play as guest', quick);
/** Eine Frage, die zugleich den Tresor oeffnet (Passwort nur, solange er zu ist). -> das Konto, oder null bei Nein. `quick`: der Arcade-Tab
 *  unterschreibt selbst, dann ohne Passwort -> {cert}; antwortet er nicht mehr, kommt das Feld doch noch */
function keyCard(title, lines, yes, no, quick = null) {
  return new Promise((done) => {
    const box = document.createElement('div'); box.className = 'ask';
    const c = document.createElement('div'); c.className = 'card';
    const add = (tag, text) => { const e = document.createElement(tag); e.textContent = text; c.append(e); return e; };
    add('h2', title);
    lines.forEach((t) => add('p', t));
    const why = add('p', '');
    let pw = null;
    const field = () => {
      pw = document.createElement('input'); pw.type = 'password'; pw.className = 'pw';
      pw.placeholder = 'Password of your Arcade tab'; pw.autocomplete = 'current-password';
      pw.onkeydown = (e) => { if (e.key === 'Enter') go(); };
      why.after(pw);
    };
    if (!acct && !quick) field();
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = no;
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = yes;
    row.append(bn, by); c.append(row); box.append(c);
    const end = (v) => { box.remove(); done(v); };
    bn.onclick = () => end(null);
    const go = async () => {
      by.disabled = bn.disabled = true;
      try {
        if (!quick || acct) return end(await unlockWith(pw ? pw.value : '', why));
        const r = await quick();
        if (r?.cert) return end(r);
        quick = null; field(); pw.focus();
        throw new Error('Your Arcade tab does not answer. Its password works, too.');
      } catch (e) { why.textContent = String(e.message || e); by.disabled = bn.disabled = false; }
    };
    by.onclick = go;
    $('#stage').append(box);
    (pw || by).focus();
  });
}

// Gast in einer App, die nur bewiesene Adressen zulaesst (Box: GUEST_PASS, z. B. Video Call): ein Wegwerf-Schluessel,
// nur im Speicher dieses Fensters. In allen anderen Apps bleibt er ein Gast ohne Adresse.
let pass = null;
async function guestPass() {
  if (pass && (!pass.sig || pass.expires > Date.now() / 1000 + 600)) return pass.sig ? pass : null;
  if (certAsking) return certAsking;
  certAsking = (async () => {
    let h;
    try { h = await get(`/rt/hello?page=${page}`); } catch { return null; }
    if (!h.online) return null;
    if (!h.pass) { pass = {}; return null; }
    C = C || await loadC();
    const a = pass && pass.key ? pass.key : C.account(C.newWords()), address = C.address(C.hexToBytes(a.pub), h.pass.pkh);
    const { network, node, expires } = h.cert;
    pass = { pass: true, address, expires, sig: C.signMessage(a.priv, `arcade-realtime\n${network}\n${node}\n${address}\n${expires}`) };
    Object.defineProperty(pass, 'key', { value: a });          // nie Teil dessen, was an die Box geht
    return pass;
  })();
  try { return await certAsking; } finally { certAsking = null; }
}
async function playerCert() {
  if (!account || asGuest) return guestPass();
  if (cert && cert.expires > Date.now() / 1000 + 600) return cert;
  if (certAsking) { const r = await certAsking; return r === 'guest' ? guestPass() : r; }
  certAsking = (async () => {
    const first = early, tab = acct ? null : await first || await proof();
    early = null;
    if (tab?.as === 'guest') { asGuest = true; return 'guest'; }
    if (tab?.cert) { cert = tab.cert; return cert; }
    let h;
    try { h = await get(`/rt/hello?page=${page}`); } catch { return null; }
    if (!h.online || !h.sign || !h.who || !h.who.address) return null;
    const a = acct || await certCard(h.who, tab && (() => proof({ yes: true })));
    if (!a) { asGuest = true; return 'guest'; }
    if (a.cert) { cert = a.cert; return cert; }
    if (a.address !== h.who.address) return null;
    C = C || await loadC();
    cert = { address: a.address, expires: h.sign.expires, sig: C.signMessage(a.priv, h.sign.message) };
    return cert;
  })();
  let got; try { got = await certAsking; } finally { certAsking = null; }
  return got === 'guest' ? guestPass() : got;
}
const pep = (s) => (s / 1e8).toFixed(8).replace(/0+$/, '').replace(/\.$/, '');

async function unlockWith(pw, note) {
  if (acct) return acct;
  C = C || await loadC();
  const V = await import('../vault.js?v=2'), W = await import('../wallet.js?v=19');
  const me = await get('/api/me'), blob = await sealedBlob(V, note), id = await localId();
  if (!blob) throw new Error('Open the Arcade page in this browser and sign in with your 12 words first (or unlock it there).');
  // im Block koennen mehrere Wallets liegen: gemeint ist das angemeldete, sein Account 1 (wallet.js homeAccount, Electrum-Pfad 44'/10')
  const one = (await V.read(blob, pw)).list.find((x) => x.id === id);
  if (!one) throw new Error('The wallet that is signed in is not kept in this browser. Open the Arcade tab and sign in with its 12 words again.');
  let a = W.homeAccount(one.words, HOMEP.pkh);
  if (a.address !== me.address) throw new Error('These words do not belong to the signed-in account.');
  // eine App auf tPEP oder tARC: gespielt und gesendet wird mit dem Wallet ihrer Kette (44'/1', Nutzer 2026-12-22)
  if (ownNet()) {
    const k = W.keyFor(a, { chain: appInfo.chain, testnet: true }, 'legacy');
    a = { ...a, priv: k.priv, pub: k.pub, address: (me.apps || {})[appInfo.chain] || '' };
    if (!a.address) throw new Error('Reload the Arcade tab and sign in again: this app needs your wallet of its own chain.');
  }
  V.setTab(blob); vaultNew = false;
  await H.open(one.words, id).catch(() => {});
  acct = a;
  return acct;
}

// Gesendet wird auf der Kette der App (Nutzer 2026-12-22). Vorbelegt ist die Gebuehr fuer den naechsten Block, aendern kann sie der
// Nutzer in der Karte (Nutzer 2026-12-26). Damit dort die genaue Gebuehr steht, wird vorher signiert und die Groesse abgelesen;
// ARCADE (measure: false) rechnet sie beim Bau selbst aus.
// Was eine Bitte tut; die Einzelheiten stehen in ihren Worten (r.what, vom Ledger-Programm der Box)
const ASKS = { credit: 'buy credit at a service', inscription: 'send an inscription', token: 'send tokens', market: 'trade on the token market', state: 'write its game state', repo: 'write to a repository', social: 'write to the public feed' };
// Kosten einer Bitte: bei zweien nennt die Box die Gebuehr beider
const costsOf = (o) => (o.steps === 2 ? { fee: o.fee, total: o.fee } : costs(o.tx));
function costs(tx) {
  const inSum = tx.inputs.reduce((s, i) => s + i.amount, 0);
  const own = tx.outputs.filter((o) => o.script === tx.inputs[0].script).reduce((s, o) => s + o.value, 0);
  return { fee: inSum - tx.outputs.reduce((s, o) => s + o.value, 0), total: inSum - own };
}
const plainLines = (lines) => lines.map(([k, v]) => `${k}: ${v}`);
/** Eine Bitte der App zeigen und nach dem Ja senden. -> true (gesendet), false (Nein) oder null: vielleicht gesendet, die Box sieht
 *  nach und fragt nur wieder, wenn nichts hinausging */
async function sendCard(r) {
  const title = `${(appInfo && appInfo.name) || 'This app'} wants to ${ASKS[r.kind] || 'send coins'}`, path = `/api/sendreqs/${r.id}`, fee = {};
  chains.set(r.net, { name: r.chain_name, unit: r.unit, testnet: r.testnet });
  const lines = [
    ...(['coins', 'credit', 'inscription', 'token'].includes(r.kind) ? [['To', r.to_tag ? `${r.to_tag} (${r.to_address})` : r.to_address]] : []),
    r.what ? [r.kind === 'token' ? 'Tokens' : 'What', r.what] : r.kind === 'inscription' ? ['Inscription', r.name || r.inscription] : ['Amount', `${pep(r.sats)} ${r.unit}`],
    ['Chain', `${r.chain_name}${r.testnet ? ' (test coins)' : ''}`],
    ...(r.kind === 'credit' ? [['Note', `${r.name} (everyone can read it on the chain)`]] : []),
    ...(r.steps === 2 ? [['Sends', 'two transactions with one yes: the files or text first, then the entry that names them']] : []),
    ...(r.label || r.note ? [['The app says', [r.label, r.note].filter(Boolean).join(' – ')]] : []),
  ];
  const build = (sats) => post(`${path}/build`, r.net === 'arctest' ? { rate: fee.rate } : { fee: sats });
  for (let warn = ''; ;) {
    let o, hex;
    try {
      await K.feeFor(r.net, fee);
      o = await build(0);
      if (!acct && !await keyCard(title, [...plainLines(lines), 'The next step shows the exact network fee. Nothing is sent yet.'], 'Next', 'No')) return false;
      hex = C.signTx(o.tx, acct);
      for (let n = 0; o.measure !== false && n < 5; n++) {
        const want = Math.ceil((hex.length / 2) * fee.rate) + 1;
        if (o.tx.fee >= want) break;
        o = await build(want); hex = C.signTx(o.tx, acct);
      }
    } catch (e) {
      if (/^(this request is|no such request)/.test(e.raw || '')) return null;   // laengst beantwortet oder abgelaufen
      if (await card(title, [...plainLines(lines), `Not possible right now: ${e.message}`], 'Try again', 'No')) continue;
      return false;
    }
    const k = costsOf(o);
    const ok = await K.askFee(fee, (f) => confirm(title, [...lines, ['Fee', `${pep(k.fee)} ${r.unit}`], ['Total', `${pep(k.total)} ${r.unit} from your balance`]], warn ? 'Try again' : 'Send', { chain: r.net, warn, fee: f }));
    if (!ok) return false;
    if (ok === 'again') continue;
    try {
      if (r.kind === 'repo') await sendRepo(path, build, o, hex);
      else await K.sendTx(`${path}/send`, { offer: o.offer, hex }, { chain: r.net, hex, log: { n: 0, kind: 'app', text: `${thisApp()}: ${ASKS[r.kind] || 'send coins'}`,
        ...(r.to_address ? { addr: r.to_tag ? `${r.to_tag} (${r.to_address})` : r.to_address } : {}), ...(['coins', 'credit'].includes(r.kind) ? { sats: r.sats } : {}), fee: k.fee } });
      notice(`Sent. ${K.arrival(fee.rate, fee.level, ['coins', 'credit', 'inscription', 'token'].includes(r.kind) ? 'It arrives' : 'It counts')}`);
      return true;
    } catch (e) {
      if (!e.unsure && !e.txid) { warn = e.message; continue; }   // nicht gesendet: die Karte kommt mit dem Grund wieder
      notice(e.unsure ? e.message : 'Not sent. Nothing went out. This question comes back by itself.', true);
      return null;
    }
  }
}
/** Arbeit an einem Repo sind oft zwei Transaktionen: die erste liegt signiert bei der Box, gesendet wird erst, wenn auch die
 *  zweite signiert ist */
async function sendRepo(path, build, o, hex) {
  const end = K.begin('Writing to a repository …');
  try {
    if (!(await post(`${path}/send`, { offer: o.offer, hex })).next) return;
    const last = await build(0);
    await post(`${path}/send`, { offer: last.offer, hex: C.signTx(last.tx, acct) });
  } finally { end(); }
}

// Guthaben kauft nur das Fenster, das danach dem Anbieter die Zahlung meldet: eine Kaufkarte aus einem frueheren Fenster
// (neu geladen, geschlossen) erscheint nicht wieder - bezahlt waere sie, gutgeschrieben nicht. Sie verfaellt bei der Box
const awaited = new Set();
let sendListing = false;   // nur eine Abfrage zugleich: zwei zeigten sonst dieselbe Bitte in zwei Karten
async function sendRequests() {
  if (!account || !walletOn || sendBusy || sendListing) return;
  sendListing = true;
  let list;
  try { list = (await get(`/api/sendreqs?card=${id}`)).requests || []; } catch { return; } finally { sendListing = false; }
  list = list.filter((r) => r.kind !== 'credit' || awaited.has(r.id));
  if (!list.length || sendBusy) return;
  sendBusy = true;
  try {
    for (const r of list) if (await sendCard(r) === false) await post(`/api/sendreqs/${r.id}/deny`, {}).catch(() => {});
  } finally { sendBusy = false; }
}

// ------------------------------------------------------------------ Gewinne und Spielstaende (claim.rs, sendreq.rs)
// Die Seite schickt wie bei arcade-v1 {arcade: 'claim', seq, pool, secret, replay} und bekommt {txid, piece}; mit
// {arcade: 'seed', ...} den Startwert vom Schiedsrichter eines Topfs. Immer mit Karte; signiert wird nur, was die
// eigenen Coins angeht - zahlt der Topf die Gebuehr, ist nichts zu signieren.
async function withWallet() {
  if (!account) throw new Error('sign in first: prizes and game state belong to a player who is signed in');
  if (!walletOn && !(await walletAsk()).wallet) throw new Error('this app has no wallet access');
}
async function claimCard(want) {
  const fee = await K.feeFor(appInfo.chain, {});
  for (let warn = ''; ;) {
    const p = await post('/api/claims/plan', { ...want, rate: fee.rate });
    chains.set(p.tx.chain, { name: p.chain_name, unit: p.unit, testnet: p.testnet });
    const title = `Claim ${p.what}?`, lines = [
      ['From', `prize pool #${p.number}${p.name ? ` “${p.name}”` : ''} of ${p.creator_tag ? `@${p.creator_tag}` : p.creator}`],
      ['Chain', `${p.chain_name}${p.testnet ? ' (test coins)' : ''}`],
      ...(p.refereed ? [['Referee', 'another arcade replays your run and learns your address of this chain; it pays only if the run holds']] : []),
      ...(p.pool_pays ? [['Cost', 'nothing, the pool pays the fee']] : [['Price', `${pep(p.price)} ${p.unit}`], ['Fee', `${pep(p.fee)} ${p.unit}`], ['Total', `${pep(p.total)} ${p.unit}`]]),
    ];
    if (p.sign && !acct && !await keyCard(title, plainLines(lines), 'Next', 'No')) throw new Error('not claimed');
    const ok = await K.askFee(fee, (f) => confirm(title, lines, warn ? 'Try again' : 'Claim it', { chain: p.tx.chain, warn, fee: p.pool_pays ? null : f }));
    if (!ok) throw new Error(warn || 'not claimed');
    if (ok === 'again') continue;
    const end = K.begin(p.refereed ? 'The referee is checking your run …' : 'Claiming a prize …');
    try {
      const got = await post('/api/claims/send', { card: id, id: p.id, ...(p.sign ? { hex: C.signTxPart(p.tx, acct) } : {}) });
      if (got.unsure) await lookUp(p.tx.chain, got.txid);
      notice(`Claimed: ${p.what}. It is yours with the next block.`);
      return { txid: got.txid, piece: got.piece };
    } catch (e) {
      if (!e.unsure) { warn = e.message; continue; }
      const text = e.lost ? 'The connection broke while claiming. It is not sure whether the claim went out: look at what you own before you try again.' : e.message;
      notice(text, true);
      throw new Error(text);
    } finally { end(); }
  }
}
async function claimDoor(m) {
  await withWallet();
  if (sendBusy) throw new Error('another question is open in this window');
  sendBusy = true;
  try { return await claimCard({ card: id, pool: m.pool, secret: String(m.secret || ''), lot: m.lot, replay: m.replay }); }
  finally { sendBusy = false; }
}
async function seedDoor(m) {
  await withWallet();
  return post('/api/claims/seed', { card: id, pool: m.pool, game: m.game, session: m.session, judge: m.judge, referee: m.referee });
}
async function stateDoor(m) {
  if (m.op !== 'update') throw new Error('state: op is update');
  await withWallet();
  const asked = await post('/api/state', { card: id, items: m.items });
  return { txids: [(await sentOf(asked.id)).txid], updates: asked.updates };
}
/** Die Karte zeigen und warten, bis die Bitte gesendet oder abgelehnt ist */
async function sentOf(asked) {
  awaited.add(asked);
  sendRequests();
  for (;;) {
    await pause(1500);
    const v = await get(`/r/send/${encodeURIComponent(asked)}`).catch((e) => ({ status: e.status === 404 ? 'gone' : 'pending', error: e.message }));
    if (v.status === 'sent') return v;
    if (!['pending', 'approved'].includes(v.status)) throw new Error(v.error || v.status);
  }
}

// ------------------------------------------------------------------ Der oeffentliche Feed (arcade.feed, arcade.social; social.rs)
// Formen wie bei arcade-v1 (appwindow.js). Lesen darf jede App; jedes Schreiben braucht Wallet-Zugriff und zeigt die
// Karte mit Text und Gebuehr. Geschrieben wird immer auf ARCADE. Wen man stummschaltet, steht nur in diesem Browser,
// als Pruefsumme und nie als Adresse; die Box erfaehrt es nicht.
const feedGet = async (op, args) => (await get(`/api/social/${op}?args=${encodeURIComponent(JSON.stringify(args || {}))}`)).result;
async function feedPut(op, args) {
  await withWallet();
  const v = await sentOf((await post(`/api/social/${op}`, { card: id, args })).id);
  return { txid: v.txid, txids: [v.txid], fee: v.fee || 0 };
}
async function hushed() {
  C = C || await loadC();
  const sum = (t) => C.bytesToHex(C.sha256(new TextEncoder().encode(t))).slice(0, 24);
  const who = account ? account.pubkey : 'guest', k = `arcade-feed:${sum(`arcade-local:${who}`)}`;
  let v = {};
  try { v = JSON.parse(localStorage.getItem(k) || '{}'); } catch { /* leer */ }
  return { hide: !!v.hide, friends: !!v.friends, muted: new Set(Array.isArray(v.muted) ? v.muted : []), mark: (a) => sum(`${who}:${a}`),
    keep(o) { try { localStorage.setItem(k, JSON.stringify({ hide: o.hide, friends: o.friends, muted: [...o.muted].slice(-500) })); } catch { throw new Error('this browser keeps nothing for the page'); } } };
}
function quiet(posts, h) {
  return posts.map((p) => {
    const off = !!(p.author && h.muted.has(h.mark(p.author.address)));
    return { ...p, ...(off ? { muted: true, text: null, file: null } : {}), replies: quiet(p.replies || [], h) };
  }).filter((p) => !(p.muted && h.hide));
}
const feedFiles = new Map();
const HEX64 = /^[0-9a-f]{64}$/;
async function feedDoor(m) {
  const s = (v, n) => String(v || '').slice(0, n);
  switch (m.op) {
    case 'read': {
      const v = m.view || {}, offset = Math.max(0, Math.floor(Number(v.offset) || 0));
      if (v.order === 'friends' || ((await hushed()).friends && await allowed('contacts'))) return friendsFeed(v, offset);
      const f = await feedGet('feed', { order: v.order === 'new' || v.order === 'newest' ? 'new' : 'popular', channel: s(v.channel, 40),
        tag: v.tag ? s(v.tag, 40).replace(/^@/, '') : undefined, limit: Math.max(1, Math.min(100, Math.floor(Number(v.limit) || 30))), offset });
      return { ...f, posts: quiet(f.posts || [], await hushed()) };
    }
    case 'channels': return feedGet('feed_channels');
    case 'settings': {
      const h = await hushed();
      if (m.set) {
        h.hide = !!m.set.hide_muted;
        h.friends = !!m.set.contacts_only && await allowed('contacts');
        h.keep(h);
      }
      return { hide_muted: h.hide, contacts_only: h.friends && asked.contacts !== false };
    }
    case 'file': {
      const t = s(m.txid, 64);
      if (!HEX64.test(t)) throw new Error("txid: a post's txid");
      if (!feedFiles.has(t)) {
        if (feedFiles.size > 60) feedFiles.clear();
        feedFiles.set(t, feedGet('feed_file', { txid: t }));
        feedFiles.get(t).catch(() => feedFiles.delete(t));
      }
      return feedFiles.get(t);
    }
    case 'chains': return [{ key: 'arctest', name: 'ARCADE testnet', unit: 'tARC', default: true, test: true, balance: walletOn ? (await feedGet('me')).balance : null }];
    // wer man ist, erfaehrt eine App wie ueberall erst mit Wallet-Zugriff
    case 'me': { if (!walletOn) return { address: '', tag: '' }; const r = await feedGet('me'); return { address: r.address, tag: r.tag }; }
    case 'follows': { if (!m.who && !walletOn) throw new Error('this app has no wallet access'); return feedGet('feed_follows', { who: s(m.who, 80) }); }
    case 'post': {
      const p = m.post || {}, text = String(p.text || '');
      const file = p.file && typeof p.file === 'object' ? { name: s(p.file.name || 'file', 120), type: s(p.file.type || 'application/octet-stream', 100), data: String(p.file.data || '') } : undefined;
      if (!text.trim() && !file) throw new Error('nothing to post');
      if (text.length > 4000) throw new Error('too long: at most 4000 characters');
      if (file && file.data.length > 12000) throw new Error('the attachment is too large: at most about 7 KB on this arcade');
      return feedPut('post', { text, channel: s(p.channel, 40), file });
    }
    case 'act': {
      const kinds = ['like', 'unlike', 'dislike', 'undislike', 'reply', 'share', 'tip', 'edit', 'delete'];
      if (!kinds.includes(m.kind)) throw new Error(`kind: ${kinds.join(', ')}`);
      if (!HEX64.test(String(m.target || ''))) throw new Error("target: a post's txid");
      const amount = Math.max(0, Math.floor(Number(m.amount) || 0));
      if (m.kind === 'tip' && !amount) throw new Error('amount: the tip in satoshis');
      return feedPut('act', { kind: m.kind, target: m.target, text: s(m.text, 4000), amount });
    }
    case 'follow': return feedPut('follow', { who: s(m.who, 80), on: m.on !== false });
    case 'mute': {
      const a = s(m.address, 80), h = await hushed();
      if (!/^[1-9A-HJ-NP-Za-km-z]{25,40}$/.test(a)) throw new Error('address: whom to mute');
      if (m.on === false) h.muted.delete(h.mark(a)); else h.muted.add(h.mark(a));
      h.keep(h);
      return { ok: true };
    }
    default: throw new Error('feed ops are read, channels, settings, file, chains, me, follows, post, act, follow and mute');
  }
}
// Beitraege von Leuten aus dem Adressbuch, und die eigenen. Gesiebt wird hier: die Box soll nicht erfahren, wer darin steht
let feedAll = null;
async function friendsFeed(v, offset) {
  const empty = { posts: [], total: 0, offset, order: v.order || 'popular' };
  if (!await allowed('contacts')) return empty;
  const a = await arcMod(), friends = new Set(a.contactRows().map((c) => c.address).filter(Boolean)), order = v.order === 'popular' || !v.order ? 'popular' : 'new';
  friends.add(a.mine().address);
  if (!feedAll || feedAll.order !== order || Date.now() - feedAll.at > 60000) {
    const all = [];
    for (let at = 0; at < 3000;) {
      const f = await feedGet('feed', { order, limit: 100, offset: at }), got = f.posts || [];
      all.push(...got); at += 100;
      if (got.length < 100 || at >= f.total) break;
    }
    feedAll = { order, at: Date.now(), all };
  }
  const tag = String(v.tag || '').replace(/^@/, '').toLowerCase();
  const l = feedAll.all.filter((p) => p.author && friends.has(p.author.address) && (!v.channel || p.channel === v.channel) && (!tag || p.author.tag === tag));
  return { ...empty, posts: quiet(l.slice(offset, offset + Math.max(1, Math.min(100, Math.floor(Number(v.limit) || 30)))), await hushed()), total: l.length };
}

// ------------------------------------------------------------------ Adressbuch und Gruppen (arcade.contacts, arcade.groups; arc.js, arcgroups.js)
// Beides liegt verschluesselt auf der ARCADE-Chain und wird nur hier geoeffnet. Einmal je Fenster fragt eine Karte, ob die App es
// sehen darf; gemerkt wird die Antwort nicht. Jedes Schreiben zeigt eine eigene Karte mit den Kosten.
let AR = null, arcMe = null;
const asked = {};          // contacts, groups -> true / false / die offene Frage
const WHY = {
  contacts: ['your address book', 'the names and addresses in your address book on ARCADE'],
  node: ['answers sealed to you', 'your public messenger key and the answers other arcades sealed to you after this app wrote to them on ARCADE'],
  groups: ['your group chats', 'the names, members and messages of your private groups on ARCADE'],
};
async function allowed(kind) {
  if (!account) return false;
  if (asked[kind] === undefined) {
    asked[kind] = (async () => {
      const a = await keyCard(`${appInfo.name || 'This app'} wants to see ${WHY[kind][0]}`, [
        `${appInfo.name || 'This app'} by ${maker()} wants to read ${WHY[kind][1]}. It cannot change or send anything without asking you again.`,
        'The permission ends when you close this window.'], 'Yes, show', 'No');
      return (asked[kind] = !!a);
    })().catch(() => (asked[kind] = false));
  }
  return asked[kind];
}
async function arcMod() {
  if (!AR) {
    AR = (async () => {
      const m = await import('../arc.js?v=16');
      arcMe = await get('/api/arc/me');
      let params = null;
      m.setup({ api: call, esc, pep, me: () => ({ arc: arcMe }), acct: () => acct, loadParams: async () => (params ??= await get('/api/chainparams')), msg() {}, toast() {}, setBusy() {},
        confirmCard: (_box, title, lines, yes, opt) => confirm(title, [['Asked by', appInfo.name || 'this app'], ...lines], yes || 'Send', opt) });
      return m;
    })();
    AR.catch(() => { AR = null; });
  }
  const m = await AR;
  await m.poll();
  return m;
}
/** Eine Frage zur Zeit; Nein der Karte heisst fuer die App "declined" */
async function oneAsk(f) {
  if (sendBusy) throw new Error('busy: another question is open in this window');
  sendBusy = true;
  try {
    arcMe = await get('/api/arc/me');
    const v = await f();
    if (!v) throw new Error('declined');
    return v;
  } finally { sendBusy = false; }
}
async function contactsDoor(m) {
  if (m.op === 'list') {
    if (!account) return { contacts: [], people: [], why: 'guest' };
    if (!await allowed('contacts')) return { contacts: [], people: [], why: 'off' };
    const people = (await arcMod()).contactRows().filter((c) => c.address).map((c) => ({ address: c.address, tag: c.tag }));
    return { contacts: people, people };
  }
  if (m.op !== 'add' && m.op !== 'remove') throw new Error('contacts ops are list, add and remove');
  if (!account) throw new Error('sign in first');
  const who = String(m.address || '').trim(), isAddr = /^[A-Za-z0-9]{25,90}$/.test(who);
  if (!isAddr && !/^@?[A-Za-z0-9_]{1,24}$/.test(who)) throw new Error('not an address: give an address or an @tag');
  if (!await allowed('contacts')) throw new Error('off: you did not open your address book for this app');
  const a = await arcMod(), tag = isAddr ? '' : who.replace(/^@/, '').toLowerCase(), have = a.contactRows().find((c) => (tag ? c.tag === tag : c.address === who));
  if (m.op === 'remove') {
    if (!have) return { status: 'absent' };
    await oneAsk(() => a.contactDrop(null, have));
    return { status: 'removed' };
  }
  if (have) return { status: 'already' };
  // wer im Messenger steht, ist hier bekannt; sonst nennt die Box den Inhaber des @namens
  let p = a.find(who);
  if (!p) { try { p = await get(`/api/arc/profile?who=${encodeURIComponent(tag ? `@${tag}` : who)}`); } catch { p = null; } }
  if (!p || !p.address) throw new Error(tag ? `no name: nobody holds @${tag} on this chain` : 'not an ARCADE address');
  const name = typeof m.name === 'string' ? m.name.trim().slice(0, 60) : '';
  await oneAsk(() => a.contactSave(null, { name: name || (p.tag ? `@${p.tag}` : p.address), tag: p.tag, address: p.address, note: '' }));
  return { status: 'added' };
}
let groupSaid = 0;
async function groupsDoor(m) {
  if (m.op === 'save') return saveFile(m);
  if (!['list', 'read', 'send', 'leave', 'seal', 'open', 'people', 'add', 'remove', 'create'].includes(m.op)) throw new Error('groups ops are list, read, send, leave, seal, open, people, add, remove, create and save');
  if (!account) throw new Error('sign in first');
  if (!await allowed('groups')) throw new Error("off: turn on Group chats on this app's card");
  // der Raum einer Gruppe spricht im Takt des Spiels: dafuer nicht jedes Mal nachsehen
  const a = (m.op === 'seal' || m.op === 'open') && AR ? await AR : await arcMod();
  const shape = (g) => ({ id: g.id, root: g.root, admin: a.isAdmin(g), name: g.name, room: a.roomOf(g), members: g.members.filter((x) => !g.left.has(x.address)).map((x) => ({ tag: x.tag, address: x.address })) });
  const words = (l) => (Array.isArray(l) ? l : []).slice(0, 50).map((x) => (typeof x === 'string' ? x : x && x.tag ? `@${x.tag}` : x && x.address)).filter(Boolean).map(String);
  if (m.op === 'list') return { me: a.mine().address, groups: a.groups().map(shape) };
  if (m.op === 'people') return { people: a.contactRows().filter((c) => c.address).map((c) => ({ address: c.address, tag: c.tag })) };
  if (m.op === 'create') {
    const name = String(m.name || '').trim().slice(0, 60);
    if (!name) throw new Error('a group needs a name');
    return { group: shape(await oneAsk(() => a.groupCreate(null, name, words(m.members)))) };
  }
  const g = a.group(String(m.group || ''));
  switch (m.op) {
    case 'read': {
      const after = Number(m.after) || 0, now = Math.floor(Date.now() / 1000), me = a.mine().address;
      return { lines: a.groupLines(g).map((l) => ({ txid: l.id, when: l.t || now, height: Number.isFinite(l.h) ? l.h : null, mine: l.from === me, from: l.from, text: a.groupLine(l) }))
        .filter((l) => l.when > after).slice(0, Math.max(1, Math.min(1000, Math.floor(Number(m.limit) || 200)))) };
    }
    case 'send': {
      const text = String(m.text || '');
      if (!text.trim()) throw new Error('nothing to send');
      if (text.length > 2000) throw new Error('too long: at most 2000 characters');
      if (Date.now() - groupSaid < 400) throw new Error('busy: wait a moment');
      groupSaid = Date.now();
      const ids = await oneAsk(() => a.groupSay(null, g, text));
      return { txid: ids[0], fee: ids.fee };
    }
    case 'leave': await oneAsk(() => a.groupLeave(null, g)); return { left: g.root };
    case 'seal': return { sealed: a.sealLive(g, String(m.text || '').slice(0, 65536)) };
    case 'open': return { text: a.openLive(g, String(m.sealed || '').slice(0, 100000)) };
    case 'add': return { group: shape(await oneAsk(() => a.groupAdd(null, g, words(m.members)))) };
    default: {
      const who = words(m.members).map((w) => g.members.find((x) => x.address === w || (x.tag && `@${x.tag}` === `@${w.replace(/^@/, '').toLowerCase()}`))).filter(Boolean).map((x) => x.key);
      if (!who.length) throw new Error('nobody to remove');
      return { group: shape(await oneAsk(() => a.groupRemove(null, g, who))) };
    }
  }
}
/** Eine Datei der App als Download: der Rahmen selbst darf das nicht. `often`: arcade.files fragt nur beim ersten Mal */
async function saveFile(m, often) {
  const d = m.data, size = d instanceof ArrayBuffer ? d.byteLength : d instanceof Blob ? d.size : 0;
  if (!size) throw new Error('nothing to save');
  if (size > 128e6) throw new Error('too big: a saved file is at most 128 MB');
  // keine Pfade, keine Steuer- und Richtungszeichen: der Name in der Karte ist der Name der Datei
  const name = String(m.name || '').replace(/[\u0000-\u001f\u007f\u200e\u200f\u202a-\u202e\u2066-\u2069/\\:*?"<>|]/g, '_').replace(/^\.+/, '').trim().slice(0, 120) || 'file';
  if (often !== true && sendBusy) throw new Error('busy: another question is open in this window');
  if (often !== true) sendBusy = true;
  try {
    if (often !== true && !await card('Save a file?', [`${appInfo.name || 'This app'} wants to save “${name}” (${size < 1e6 ? `${Math.ceil(size / 1000)} kB` : `${(size / 1e6).toFixed(1)} MB`}) on this device.`, ...(often === false ? ['After a yes it may save more files until you close this window.'] : [])], 'Save', 'No')) throw new Error('declined');
  } finally { if (often !== true) sendBusy = false; }
  const url = URL.createObjectURL(new Blob([d], { type: 'application/octet-stream' })), l = document.createElement('a');
  l.href = url; l.download = name; l.click();
  setTimeout(() => URL.revokeObjectURL(url), 60000);
  return { saved: name };
}
async function socialDoor(m) {
  const target = (t) => {
    const chain = String((t || {}).chain || '').toLowerCase(), txid = String((t || {}).txid || '').toLowerCase();
    if (!/^[a-z0-9]{1,12}$/.test(chain)) throw new Error('target.chain: a chain key');
    if (!HEX64.test(txid)) throw new Error('target.txid: 64 hex');
    return { chain, txid };
  };
  switch (m.op) {
    case 'reactions': {
      const ts = Array.isArray(m.targets) ? m.targets.slice(0, 100).map(target) : [];
      if (!ts.length) throw new Error('targets: 1 to 100 {chain, txid}');
      return feedGet('a_reactions', { targets: ts });
    }
    case 'replies': return feedGet('a_replies', { target: target(m.target), offset: Math.max(0, Math.floor(Number(m.offset) || 0)), limit: Math.max(1, Math.min(200, Math.floor(Number(m.limit) || 50))) });
    case 'react':
      if (!['like', 'unlike', 'dislike', 'undislike'].includes(m.kind)) throw new Error('kind: like, unlike, dislike or undislike');
      return feedPut('a_react', { ...target(m.target), kind: m.kind });
    case 'reply': {
      const text = String(m.text || '').trim();
      if (!text || new TextEncoder().encode(text).length > 500) throw new Error('a reply is 1 to 500 bytes');
      return feedPut('a_reply', { ...target(m.target), text });
    }
    case 'tip': {
      const amount = Math.floor(Number(m.amount) || 0);
      if (!(amount > 0)) throw new Error('amount: sats of ARCADE');
      return feedPut('a_tip', { ...target(m.target), amount, to: String(m.to || '').slice(0, 80), memo: String(m.memo || '').slice(0, 100) });
    }
    case 'follow': return feedPut('a_follow', { tag: String(m.tag || '').replace(/^@/, '').slice(0, 80), on: m.on !== false });
    default: throw new Error('social ops are reactions, replies, react, reply, tip and follow');
  }
}

// ------------------------------------------------------------------ Tausch (arcade.swap.trade, trade.rs)
// Wie die Arcades: Angebot, Ja und Quittung laufen als versteckte Raum-Nachrichten ("\u001farcade-trade:" + JSON,
// {t: propose|propose-part|accept|decline|cancel|failed|leg|done, id, to}) in dem Raum, in dem beide Spieler sind.
// Wer zuerst signiert (iSign: wer die Inschrift gibt; bei einem Buendel, wer es anbietet), laesst seine Box die
// unsignierte Transaktion bauen, signiert im Browser NUR seine Inputs und schickt das Teilstueck VERSIEGELT an den
// Nachrichtenschluessel des anderen (crypto.js boxSeal), in Stuecken zu 360 Zeichen. Der andere oeffnet es im
// Browser, seine Box prueft es gegen die Absprache, er signiert seine Inputs, seine Box fuegt zusammen und sendet.
// Jeder sagt in SEINEM Fenster Ja (Karte, Passwort fuer den Tresor); die App hoert nur Zustaende. Eine Transaktion:
// beide Seiten bewegen sich oder keine. Nur Spieler mit @name-Nachweis im Raum, keine Gaeste; nur ARCADE (die Heimat).
// Das versiegelte Teilstueck ist unser eigenes Format ({kind: 'monos-trade'}): ein Spieler auf einer anderen
// Arcade kann es nicht lesen und bekommt 'failed'.
const TRADE = '\u001farcade-trade:', TRADE_PIECE = 360, TRADE_PIECES = 64, TRADE_WATCH = 30 * 60 * 1000;
const trades = {}, proposeParts = {};
let tradesOpen = false;   // sagt die Box mit der App-Liste
const CLOSED = 'Trades between players are not open on this arcade yet.';
const nftSide = (l) => !!(l && l.inscription);
function iSign(t) {
  if (t.bundle) return t.role === 'proposer';
  if (nftSide(t.give)) return t.role === 'proposer' || !nftSide(t.get);
  return !nftSide(t.get) && t.role === 'proposer';
}
const pause = (ms) => new Promise((ok) => setTimeout(ok, ms));
const whoIs = (p) => (p && p.tag ? `@${p.tag}` : 'the other player');
function roomWith(pid) { for (const [k, s] of Object.entries(seats)) if (s.live && s.members[pid]) return k; return ''; }
function tradeSay(t, status, extra) {
  t.status = status;
  if (frame) frame.contentWindow.postMessage({ arcade: 'swap', event: { type: 'trade', id: t.id, status, with: t.peer, give: t.give, get: t.get, role: t.role, ...(extra || {}) } }, '*');
}
async function tradeSend(t, msg) {
  const s = seats[t.room];
  if (!s || !s.live) throw new Error('you left the room this trade was in');
  const r = await post('/rt/send', { token: s.token, data: TRADE + JSON.stringify({ ...msg, id: t.id, to: t.peer.id }) });
  if (r && r.ok === false) throw new Error(r.error || 'the room did not take it');
}
function tradeFail(t, err, quiet) {
  const why = String((err && err.message) || err || 'failed');
  tradeSay(t, 'failed', { why });
  if (!quiet) tradeSend(t, { t: 'failed', why }).catch(() => {});
}
// Nur die Formen, die die Box kennt; Token mit klarer Meldung ablehnen (kein Token-Ledger)
function tradeSide(l, list) {
  const one = (x) => {
    if (!x || typeof x !== 'object') throw new Error('a side is {inscription: id} or {coins: "1.5"}');
    if (x.token != null) throw new Error('tokens cannot be traded on this arcade: it keeps no token ledger (trade an inscription or coins)');
    if (typeof x.inscription === 'string' && /^[0-9a-fA-F]{64}$/.test(x.inscription)) return { inscription: x.inscription.toLowerCase() };
    if (x.coins != null && /^\d{1,10}(\.\d{1,8})?$/.test(String(x.coins).trim()) && Number(x.coins) > 0) return { coins: String(x.coins).trim() };
    throw new Error('a side is {inscription: id} or {coins: "1.5"}');
  };
  if (!list) return one(l);
  const a = [].concat(l);
  if (a.length < 1 || a.length > 64) throw new Error('a bundle side is a list of 1 to 64 things');
  return a.map(one);
}
async function sideWords(l) {
  if (Array.isArray(l)) return (await Promise.all(l.map(sideWords))).join(', ');
  if (!l) return 'nothing';
  if (l.inscription) {
    try {
      const j = await get(`/r/inscription/${encodeURIComponent(l.inscription)}?v=${page}`);
      const nm = j.json && typeof j.json === 'object' && typeof j.json.name === 'string' ? ` (${j.json.name.slice(0, 40)})` : '';
      return `Inscription #${j.number}${nm}`;
    } catch { return `Inscription ${l.inscription.slice(0, 10)}…`; }
  }
  if (l.coins) return `${l.coins} tARC (Testnet)`;
  return 'something';
}
async function tradeWords(t) {
  const [g, r] = await Promise.all([sideWords(t.give), sideWords(t.get)]);
  return `You give ${g} and get ${r}, in a trade with ${whoIs(t.peer)}. One transaction: both sides move or neither does.`;
}
const pepSigned = (n) => { const v = BigInt(n); return (v < 0n ? '−' : '+') + pep(Number(v < 0n ? -v : v)); };

// Eine Karte in zwei Schritten: Bedingungen (+ Passwort, solange der Tresor zu ist) -> `prepare(acct)` prueft und
// liefert {lines, go}; erst das zweite Ja ruft go() (signieren, senden). Nein: false.
function tradeCard(title, lead, prepare, yesText) {
  return new Promise((done) => {
    const box = document.createElement('div'); box.className = 'ask';
    const c = document.createElement('div'); c.className = 'card';
    const add = (tag, text) => { const e = document.createElement(tag); e.textContent = text; c.append(e); return e; };
    add('h2', title);
    add('p', lead);
    const info = document.createElement('div'); c.append(info);
    const why = add('p', '');
    let pw = null;
    if (!acct) {
      pw = document.createElement('input'); pw.type = 'password'; pw.className = 'pw';
      pw.placeholder = 'Password of your Arcade tab'; pw.autocomplete = 'current-password';
      c.append(pw);
    }
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = 'No';
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = 'Next';
    row.append(bn, by); c.append(row); box.append(c);
    let ready = null;
    const end = (v) => { box.remove(); done(v); };
    bn.onclick = () => end(false);
    const step = async () => {
      by.disabled = bn.disabled = true;
      try {
        if (!ready) {
          why.textContent = 'Checking …';
          const a = await unlockWith(pw ? pw.value : '', why);
          if (pw) { pw.remove(); pw = null; }
          ready = await prepare(a);
          info.replaceChildren(...ready.lines.map((l) => { const p = document.createElement('p'); p.textContent = l; return p; }));
          why.textContent = '';
          by.textContent = yesText;
        } else {
          why.textContent = 'Signing …';
          await ready.go();
          end(true);
          return;
        }
      } catch (e) { why.textContent = String(e.message || e); }
      by.disabled = bn.disabled = false;
    };
    by.onclick = step;
    if (pw) pw.onkeydown = (e) => { if (e.key === 'Enter') step(); };
    $('#stage').append(box);
    (pw || by).focus();
    if (!pw) step();                                  // Tresor schon offen: gleich pruefen, das Ja bleibt beim Spieler
  });
}

function feeLine(r, t) {
  return `Network fee ${pep(r.fee)} tARC, paid by ${r.fee_by === 'you' ? 'you' : whoIs(t.peer)}. Your balance changes by ${pepSigned(r.net)} tARC.`;
}

// Zuerst signieren: bauen lassen, eigene Inputs signieren, versiegelt an den anderen. `before`: was vor den
// Stuecken gesagt wird (das Ja des Antwortenden)
async function tradeSign(t, title, before) {
  const s = seats[t.room];
  const ok = await tradeCard(title, await tradeWords(t), async (a) => {
    if (!s || a.address !== s.me.address) throw new Error('You are not playing as this account in this room.');
    const key = await get(`/api/key?to=${encodeURIComponent(t.peer.address)}`);
    if (!key.pubkey) throw new Error(`${whoIs(t.peer)} has not published a messaging key yet; without it the signed half cannot be sealed.`);
    const b = await post('/api/trades/build', { card: id, with: t.peer.address, give: t.give, get: t.get, coinpub: a.pub, chain: 'arctest' });
    const mine = '76a914' + C.bytesToHex(C.hash160(C.hexToBytes(a.pub))) + '88ac', ins = (b.tx && b.tx.inputs) || [];
    if (!ins.length || ins[0].script !== mine || ins.every((i) => i.script === mine)) throw new Error('The box built something unexpected - nothing signed.');
    return {
      lines: [feeLine(b, t), 'Only your half is signed; once the other player signs theirs, their arcade sends both together.'],
      go: async () => {
        const hex = C.signTxPart(b.tx, a);
        const body = new TextEncoder().encode(JSON.stringify({ v: 1, kind: 'monos-trade', id: t.id, a: a.address, b: t.peer.address, raw: hex }));
        const parts = b64(C.boxSeal(body, C.hexToBytes(key.pubkey))).match(new RegExp(`.{1,${TRADE_PIECE}}`, 'g')) || [];
        if (parts.length > TRADE_PIECES) throw new Error('This trade is too big for the room.');
        const end = K.begin('Trading …');
        try {
          if (before && !t.saidYes) { await before(); t.saidYes = true; }
          for (let i = 0; i < parts.length; i++) {
            await tradeSend(t, { t: 'leg', n: i, of: parts.length, part: parts[i] });
            await pause(300);                            // das Tempo des Raums
          }
        } finally { end(); }
      },
    };
  }, 'Yes, sign');
  if (!ok) return false;
  tradeSay(t, 'signed');
  return true;
}

// Als zweiter signieren: oeffnen, pruefen lassen, eigene Inputs signieren, die Box sendet beides zusammen
async function tradeFinish(t) {
  try {
    let txid = '';
    const s = seats[t.room];
    const ok = await tradeCard('Complete the trade?', await tradeWords(t), async (a) => {
      if (!s || a.address !== s.me.address) throw new Error('You are not playing as this account in this room.');
      let open;
      try { open = JSON.parse(new TextDecoder().decode(C.boxSealOpen(new Uint8Array(unb64(t.parts.join(''))), a.msg.secret, C.hexToBytes(a.msg.pubkey)))); }
      catch { throw new Error('The signed half cannot be opened with your key (a different key, or a format from another arcade).'); }
      if (!open || open.kind !== 'monos-trade' || open.id !== t.id || open.a !== t.peer.address || open.b !== a.address || typeof open.raw !== 'string') {
        throw new Error('This signed half does not belong to this trade with this player.');
      }
      const c = await post('/api/trades/check', { card: id, with: t.peer.address, give: t.give, get: t.get, raw: open.raw, chain: 'arctest' });
      return {
        lines: [feeLine(c, t), 'Your arcade checked: exactly this trade, only coins from the two of you, and its index moves both sides.'],
        go: async () => {
          const raw_b = C.signTxPart(c.tx, a), end = K.begin('Trading …');
          try {
            const got = await post('/api/trades/send', { card: id, with: t.peer.address, give: t.give, get: t.get, raw: open.raw, raw_b, chain: 'arctest' });
            if (got.unsure) await lookUp('arctest', got.txid);
            txid = got.txid;
          } finally { end(); }
        },
      };
    }, 'Yes, trade');
    if (!ok) throw new Error('the player said no');
    await tradeSend(t, { t: 'done', txid }).catch(() => {});
    tradeSay(t, 'broadcast', { txid });
    tradeWatch(t, txid);
  } catch (e) { tradeFail(t, e); }
}

// settled erst im Block, und nur wenn die Inschrift wirklich gewechselt hat
function tradeWatch(t, txid) {
  const until = Date.now() + TRADE_WATCH;
  const me = seats[t.room] ? seats[t.room].me.address : myAddress();
  const mine = [].concat(t.give).filter(nftSide)[0], theirs = [].concat(t.get).filter(nftSide)[0];
  const piece = mine ? mine.inscription : theirs ? theirs.inscription : '';
  const owner = mine ? t.peer.address : me;
  const tick = async () => {
    try {
      const j = await get(`/r/tx/${txid}?v=${page}`);
      if (!j.confirmed) { if (Date.now() < until) setTimeout(tick, 10000); return; }
      if (!piece) { tradeSay(t, 'settled', { txid }); return; }
      // der Index liest den Block etwas spaeter: noch einmal fragen, bevor es "nichts bewegt" heisst
      for (let i = 0; i < 6; i++) {
        const row = await get(`/r/inscription/${piece}?v=${page}`).catch(() => ({}));
        if (row.owner === owner) { tradeSay(t, 'settled', { txid }); return; }
        await pause(10000);
      }
      tradeFail(t, new Error('the block refused the trade; nothing moved'), true);
    } catch { if (Date.now() < until) setTimeout(tick, 10000); }
  };
  tick();
}

function tradeHeard(room, s, from, text) {
  let msg; try { msg = JSON.parse(text); } catch { return; }
  const me = s.me;
  if (!me || !msg || typeof msg !== 'object' || msg.to !== me.id || !from || from.id === me.id) return;
  const tid = String(msg.id || '').slice(0, 64);
  let t = trades[tid];
  if (msg.t === 'propose-part') {                    // ein grosses Buendel kommt in Stuecken
    if (t || me.guest || from.guest) return;
    const got = proposeParts[tid] || (proposeParts[tid] = []);
    const n = msg.n | 0, of = msg.of | 0;
    if (!(of > 0 && of <= TRADE_PIECES && n >= 0 && n < of)) return;
    got[n] = String(msg.part || '');
    for (let i = 0; i < of; i++) if (typeof got[i] !== 'string') return;
    delete proposeParts[tid];
    try { msg = { ...JSON.parse(got.join('')), id: tid, t: 'propose' }; } catch { return; }
  }
  if (msg.t === 'propose') {
    if (t || !tid || me.guest || from.guest || !from.address || !account) return;
    if (!tradesOpen) { const n = whoIs(from); notice(`${n[0].toUpperCase()}${n.slice(1)} offers you a trade. ${CLOSED}`); tradeSend({ id: tid, room, peer: from }, { t: 'decline', why: CLOSED }).catch(() => {}); return; }
    const bundle = Array.isArray(msg.give) || Array.isArray(msg.get);
    let give, getSide;
    try { give = tradeSide(msg.get, bundle); getSide = tradeSide(msg.give, bundle); } catch { return; }
    t = trades[tid] = { id: tid, role: 'responder', room, peer: from, give, get: getSide, parts: [], bundle };
    tradeSay(t, 'incoming');
    return;
  }
  if (!t || t.peer.id !== from.id) return;
  if (msg.t === 'accept' && t.role === 'proposer' && t.status === 'proposed') {
    tradeSay(t, 'accepted');
    if (iSign(t)) tradeSign(t, 'Sign your half of the trade?').then((ok) => { if (!ok) tradeFail(t, new Error('the player said no')); }).catch((e) => tradeFail(t, e));
  } else if (msg.t === 'decline') {
    if (!['broadcast', 'settled'].includes(t.status)) tradeSay(t, 'declined', { why: String(msg.why || '').slice(0, 200) });
  } else if (msg.t === 'cancel') {
    if (!['broadcast', 'settled'].includes(t.status)) tradeSay(t, 'cancelled');
  } else if (msg.t === 'failed') {
    if (!['broadcast', 'settled'].includes(t.status)) tradeSay(t, 'failed', { why: String(msg.why || '').slice(0, 200) });
  } else if (msg.t === 'leg' && !iSign(t) && !t.finishing && t.status === 'accepted') {
    const n = msg.n | 0, of = msg.of | 0;
    if (!(of > 0 && of <= TRADE_PIECES && n >= 0 && n < of)) return;
    t.parts[n] = String(msg.part || '');
    for (let i = 0; i < of; i++) if (typeof t.parts[i] !== 'string') return;
    t.finishing = true; t.parts.length = of;
    tradeFinish(t);
  } else if (msg.t === 'done' && iSign(t) && t.status === 'signed' && /^[0-9a-f]{64}$/.test(String(msg.txid || ''))) {
    tradeSay(t, 'broadcast', { txid: msg.txid });
    tradeWatch(t, msg.txid);
  }
}

async function swapDoor(m) {
  if (m.op === 'items') {
    const mine = myAddress();
    if (!mine) throw new Error('sign in first: items belong to an account');
    const pieces = await get(`/r/inscriptions/${encodeURIComponent(mine)}?limit=500&v=${page}`).catch(() => []);
    return { address: mine, inscriptions: pieces, balances: [] };
  }
  if (['shop', 'offer', 'accept', 'status', 'replies'].includes(m.op)) throw new Error('shops are not available on this arcade yet');
  if (m.op === 'trade' && !tradesOpen) { notice(CLOSED, true); throw new Error(CLOSED); }
  if (!account || !account.tag) throw new Error('trades are signed with your own key: sign in with your @name first');
  if (m.chain && !['arctest'].includes(String(m.chain))) throw new Error('only ARCADE: this arcade trades on its home chain only');
  if (m.op === 'trade') {
    const peerId = String(m.with || ''), room = roomWith(peerId);
    if (!room) throw new Error('that player is not in a room with you');
    const s = seats[room], peer = s.members[peerId];
    if (s.me.guest || !s.me.address) throw new Error('sign in to trade: you play as a guest in this room');
    if (peer.guest || !peer.address) throw new Error('that player is a guest and cannot trade');
    if (m.give == null || m.get == null) throw new Error('a trade needs something on each side');
    const bundle = Array.isArray(m.give) || Array.isArray(m.get);
    const t = { id: Math.random().toString(36).slice(2) + Date.now().toString(36), role: 'proposer', room, peer, parts: [], bundle,
      give: tradeSide(m.give, bundle), get: tradeSide(m.get, bundle) };
    if (![].concat(t.give, t.get).some(nftSide)) throw new Error('a trade needs an inscription on at least one side');
    if (!bundle && !nftSide(t.give) && !nftSide(t.get)) throw new Error('a trade needs an inscription on at least one side');
    // das signierte Teilstueck geht versiegelt an den, der als zweiter signiert: sein Schluessel muss bekannt sein
    const reader = iSign(t) ? peer : s.me;
    const key = await get(`/api/key?to=${encodeURIComponent(reader.address)}`).catch(() => ({}));
    if (!key.pubkey) throw new Error(`${reader === peer ? 'that player has' : 'you have'} not published a messaging key yet, so the signed half cannot reach ${reader === peer ? 'them' : 'you'}`);
    if (!(await card('Offer the trade?', [await tradeWords(t), 'Nothing is signed until both have said yes: each in their own window.'], 'Offer', 'No'))) throw new Error('cancelled');
    trades[t.id] = t;
    const said = JSON.stringify({ give: t.give, get: t.get });
    if (said.length <= 300) await tradeSend(t, { t: 'propose', give: t.give, get: t.get });
    else {
      const bits = said.match(/.{1,300}/g) || [];
      if (bits.length > TRADE_PIECES) throw new Error('this trade is too big for the room');
      for (let i = 0; i < bits.length; i++) { await tradeSend(t, { t: 'propose-part', n: i, of: bits.length, part: bits[i] }); await pause(300); }
    }
    tradeSay(t, 'proposed');
    return { id: t.id };
  }
  const t = trades[String(m.id || '')];
  if (!t) throw new Error('no such trade');
  if (m.op === 'answer') {
    if (t.role !== 'responder' || t.status !== 'incoming') throw new Error('nothing to answer');
    const no = async () => {
      await tradeSend(t, { t: 'decline', why: String(m.why || '').slice(0, 200) }).catch(() => {});
      tradeSay(t, 'declined');
      return { accepted: false };
    };
    if (!m.accept) return no();
    if (iSign(t)) {
      // Annehmen und die eigene Haelfte signieren: eine Karte, ein Ja
      let ok = false;
      try { ok = await tradeSign(t, 'Accept and sign the trade?', async () => { await tradeSend(t, { t: 'accept' }); tradeSay(t, 'accepted'); }); }
      catch (e) { tradeFail(t, e); throw e; }
      return ok ? { accepted: true } : no();
    }
    if (!(await card('Accept the trade?', [await tradeWords(t), `${whoIs(t.peer)} signs first; then this window asks you once more before you sign your half.`], 'Accept', 'No'))) return no();
    await tradeSend(t, { t: 'accept' });
    tradeSay(t, 'accepted');
    return { accepted: true };
  }
  if (m.op === 'cancel') {
    if (['broadcast', 'settled'].includes(t.status)) throw new Error('too late: it was sent');
    await tradeSend(t, { t: 'cancel' }).catch(() => {});
    tradeSay(t, 'cancelled');
    return {};
  }
  throw new Error('trade ops are trade, answer, cancel and items');
}

// ------------------------------------------------------------------ Dienste und der Rest (doors.js)
let me = null;             // /api/me mit den Adressen je App-Kette
const doors = makeDoors({
  get, post, card, keyCard, pep, b64, unb64, allowed, save: saveFile, begin: K.begin,
  app: () => appInfo || {}, page: () => page, account: () => account, sees: () => !!account && walletOn,
  crypto: async () => (C = C || await loadC()), arcade: () => arcMod(),
  send: (v) => { if (frame) frame.contentWindow.postMessage(v, '*'); },
  myAddress: () => { const a = (account && account.apps) || {}; return { peptest: a.test, arctest: a.arctest, kot: account && account.address }; },
  async one(f) {
    if (sendBusy) throw new Error('busy: another question is open in this window');
    sendBusy = true;
    try { return await f(); } finally { sendBusy = false; }
  },
  /** Der ARCADE-Schluessel des Spielers (m/44'/1'/0'/0/0), nach dem Ja der Karte schon offen */
  async arcadeKey() {
    if (!acct && !await this.one(() => keyCard('Unlock your words', [`${appInfo.name || 'This app'} asks a service in your name.`], 'Unlock', 'No'))) throw new Error('Cancelled.');
    const W = await import('../wallet.js?v=19');
    me ??= await get('/api/arc/me');
    return { C, key: W.keyFor(acct, { chain: 'arctest', testnet: true }, 'legacy'), address: me.address };
  },
  async payCredit(q) { await withWallet(); return sentOf((await post('/api/svcpay', { card: id, ...q })).id); },
  /** wie /r/send der Seite, mit derselben Karte; die Antwort kommt erst nach ihr */
  async ownerSend(q) {
    await withWallet();
    const r = await post(`/r/send?v=${encodeURIComponent(ticket)}`, q);
    try { const v = await sentOf(r.id); return { txid: v.txid, request: r.id, what: v.what || r.what || null, fee: v.fee ?? null }; }
    catch (e) { throw new Error(/said no/.test(e.message) ? 'declined' : e.message); }
  },
});

// ------------------------------------------------------------------ MoonBrix (Plan 2026-12-25, Paket 7)
// Token und NFTs des Spielers auf Kotia. Lesen braucht den Wallet-Zugriff, jedes Senden seine eigene Karte. Den Befehl
// kodiert dieses Fenster selbst; vor dem Signieren prueft es, dass die Transaktion genau ihn traegt und sonst nichts an andere zahlt.
const mbRead = (method, params) => post('/api/mb', { method, params }).then((r) => r.result);
async function moonbrixDoor(m) {
  if (ownNet()) throw new Error('arcade.moonbrix is for apps on MoonBrix chains');
  const ticker = String(m.ticker || '').toUpperCase(), int = (v, what) => { const n = Number(v); if (!Number.isSafeInteger(n) || n < 1) throw new Error(`${what}: a whole number from 1`); return n; };
  if (['nft', 'property', 'send', 'sendNfts'].includes(m.op) && !/^[A-Z0-9]{3,5}$/.test(ticker)) throw new Error('ticker: 3-5 letters or digits');
  if (m.op === 'nft') return mbRead('mb_nft', [ticker, int(m.id, 'id')]);
  if (m.op === 'property') return mbRead('mb_property', [ticker]);
  if (!['tokens', 'nfts', 'send', 'sendNfts'].includes(m.op)) throw new Error('moonbrix ops are tokens, nfts, nft, property, send and sendNfts');
  await withWallet();
  const me = account.address;
  if (m.op === 'tokens') return (await mbRead('mb_balances', [me])).filter((b) => b.kind !== 4);
  if (m.op === 'nfts') {
    const after = Array.isArray(m.after) ? [String(m.after[0]), int(m.after[1], 'after')] : null;
    return (await mbRead('mb_nfts', [me, ticker || null, after, 500])).map(({ ticker: t, from, to, state }) => ({ ticker: t, from, to, state }));
  }
  if (sendBusy) throw new Error('busy: another question is open in this window');
  sendBusy = true;
  try { return await moonbrixSend(m, ticker, int); } finally { sendBusy = false; }
}
async function moonbrixSend(m, ticker, int) {
  const MB = await import('../moonbrix.js?v=10');
  const p = await mbRead('mb_property', [ticker]);
  if (!p) throw new Error(`there is no ${ticker}`);
  const to = String(m.to || '').trim();
  let addr = to;
  if (/\./.test(to)) { const r = await get(`/api/payto?chain=kot&to=${encodeURIComponent(to)}`); if (r.error) throw new Error(r.error); addr = r.address || ''; }
  let cmd, what;
  if (m.op === 'send') {
    if (p.kind === 4) throw new Error(`${ticker} is an NFT property: use sendNfts`);
    if (!/^\d{1,20}$/.test(String(m.amount)) || BigInt(m.amount) < 1n) throw new Error('amount: a whole number of the smallest unit');
    cmd = { cmd: 'tokenSend', ticker, amount: BigInt(m.amount) }; what = `${MB.amount(m.amount, p.decimals)} ${ticker} (${p.name})`;
  } else {
    const from = int(m.from, 'from'), last = m.to_id == null ? from : int(m.to_id, 'to_id');
    if (p.kind !== 4 || last < from) throw new Error(p.kind !== 4 ? `${ticker} is no NFT property: use send` : 'to_id is before from');
    cmd = { cmd: 'nftSend', ticker, from, last }; what = `${ticker} ${from === last ? `#${from}` : `#${from} to #${last} (${last - from + 1} NFTs)`}`;
  }
  C = C || await loadC();
  const target = MB.p2pkh(C.sha256, addr, HOMEP.pkh);
  const title = `${(appInfo && appInfo.name) || 'This app'} wants to send your ${p.kind === 4 ? 'NFTs' : 'tokens'}`;
  const lines = [['What', what], ['To', `${to}${addr === to ? '' : ` (${addr})`}`]];
  const a = acct || await keyCard(title, [...plainLines(lines), 'The next step shows the exact network fee. Nothing is sent yet.'], 'Next', 'No');
  if (!a) throw new Error('declined');
  const own = `76a914${C.bytesToHex(C.hash160(C.hexToBytes(a.pub)))}88ac`;
  if (target === own) throw new Error('that is your own address');
  const payload = MB.encode({ ...cmd, to: target }), fee = {};
  for (let warn = ''; ;) {
    await K.feeFor('kot', fee);
    let o, hex;
    for (let n = 0, sats = 0; n < 5; n++) {
      o = await post('/api/mbtx', { payload: MB.hex(payload), pay: [], fee: sats });
      const ret = o.tx.outputs.filter((x) => x.script.startsWith('6a'));
      if (o.tx.chain !== 'kot' || o.tx.inputs.some((i) => i.script !== own) || ret.some((x) => x.value !== 0) || !MB.carries(ret.map((x) => x.script), payload)
        || o.tx.outputs.some((x) => !x.script.startsWith('6a') && x.script !== own)) throw new Error('The box offered another transaction. Nothing signed.');
      hex = C.signTx(o.tx, a);
      const least = Math.ceil((hex.length / 2) * fee.rate) + 1;
      if (sats >= least) break;
      sats = least;
    }
    const ok = await K.askFee(fee, (f) => confirm(title, [...lines, ['Fee', `${pep(o.tx.fee)} KOT`]], warn ? 'Try again' : 'Send', { chain: 'kot', warn, fee: f }));
    if (!ok) throw new Error('declined');
    if (ok === 'again') continue;
    try {
      const got = await K.sendTx('/api/chainsend', { offer: o.offer, hex }, { chain: 'kot', hex, log: { n: 0, kind: p.kind === 4 ? 'nft' : 'token', text: `${thisApp()}: send ${what}`, addr: to, fee: o.tx.fee } });
      notice(`Sent: ${what}. ${K.arrival(fee.rate, fee.level)}`);
      return { txid: got.txid };
    } catch (e) {
      if (e.unsure) { notice(e.message, true); throw e; }
      warn = e.message;   // nicht gesendet: die Karte kommt mit dem Grund wieder
    }
  }
}

async function answer(m) {
  if (Object.hasOwn(doors, m.arcade)) return doors[m.arcade](m);
  if (m.arcade === 'swap') return swapDoor(m);
  if (m.arcade === 'moonbrix') return { result: await moonbrixDoor(m) };
  if (m.arcade === 'storage') return storage(m);
  if (m.arcade === 'claim') return claimDoor(m);
  if (m.arcade === 'seed') return seedDoor(m);
  if (m.arcade === 'state') return stateDoor(m);
  if (m.arcade === 'feed') return { result: await feedDoor(m) };
  if (m.arcade === 'social') return { result: await socialDoor(m) };
  if (m.arcade === 'contacts') return contactsDoor(m);
  if (m.arcade === 'groups') return groupsDoor(m);
  if (m.arcade === 'app') return { state: 'open', timeout: null, closesAt: null, inShell: false };
  if (m.arcade === 'realtime') return realtime(m);
  if (m.arcade === 'access') {
    if (m.op === 'status') return { wallet: walletOn, signedIn: !!account, node: location.host, game: true, name: appInfo ? String(appInfo.name || '') : '' };
    if (m.op === 'wallet') return walletAsk();
    if (m.op === 'nodes') return { nodes: [] };
    throw new Error(m.op === 'move' ? 'moving to another arcade is not available on this arcade yet' : 'access: op is status, wallet, nodes or move');
  }
  throw new Error('not answered by this arcade yet');
}

window.addEventListener('message', async (e) => {
  if (!frame || e.source !== frame.contentWindow) return;          // nur der eigene Rahmen
  const m = e.data;
  if (!m || typeof m !== 'object' || typeof m.arcade !== 'string' || typeof m.seq !== 'number') return;
  // schnelle Spur: viele je Sekunde, nie beantwortet
  if (m.arcade === 'realtime' && m.op === 'fast') { const s = seats[String(m.room || '')]; if (s) fastSend(s, m); return; }
  // wie arcade-v1: die Seite erfaehrt sofort, dass jemand zuhoert - die Antwort kommt erst nach der Karte
  if (m.arcade === 'claim') frame.contentWindow.postMessage({ arcade: m.arcade, seq: m.seq, heard: true }, '*');
  let reply;
  try { reply = { ...(await answer(m)), ok: true }; } catch (err) { reply = { ok: false, error: String(err.message || err) }; }
  // die Seite hat keinen Ursprung (Sandbox): '*' ist der einzige Weg, und nur dieser Rahmen bekommt es
  frame.contentWindow.postMessage({ ...reply, arcade: m.arcade, seq: m.seq }, '*');
});

async function start() {
  let app;
  try {
    const all = await get('/api/apps');
    tradesOpen = all.trades === true;
    app = (all.apps || []).find((a) => a.card && (a.id === wanted || a.card === wanted))
      || (await get(`/api/apps?find=${encodeURIComponent(wanted)}`)).app;   // ein Link auf eine fruehere Version
    if (!app) { instead('This app is not enabled on this arcade.'); return; }
    // nur wer wirklich nicht angemeldet ist, spielt als Gast; schweigt die Box, waere der Stand sonst am falschen Platz
    try { account = await get('/api/me'); } catch (e) { if (e.status !== 401) throw e; account = null; }
  } catch (e) { instead(e.message, 'Try again', start); return; }
  id = app.card;
  page = app.page;
  appInfo = app;
  document.title = `${app.name} · LiteWorldsQuest monOS`;
  $('#name').textContent = app.name;
  $('#by').textContent = `by ${maker()}`;
  $('#who').textContent = account ? account.tag || `${account.address.slice(0, 6)}…${account.address.slice(-4)}` : 'Guest: progress saved only in this browser, wallet off';
  // Apps auf tPEP und tARC kennen einen unter seinem @namen (ARCADE), nicht unter dem Kotia-Namen
  if (account && ownNet()) get('/api/arc/me').then((m) => { if (m.tag) $('#who').textContent = `@${m.tag}`; }).catch(() => {});
  // Angemeldet: Zustimmung lesen und das Betrachter-Ticket fuer diese Seite holen (die Seite sieht damit nur etwas,
  // wenn der Nutzer zustimmt: /r/wallet prueft das jedes Mal)
  if (account) {
    try { walletOn = !!(await get(`/api/access/${id}`)).wallet; } catch { walletOn = false; }
    try { ticket = (await post('/api/viewer', { card: id })).ticket || ''; }
    catch (e) { ticket = ''; $('#who').textContent = String(e.message || e); }
    showWallet();
    setInterval(sendRequests, 2500);               // Bitten der App zu senden (nur mit Wallet-Zugriff)
    $('#revoke').onclick = async () => {
      try { await post(`/api/access/${id}`, { wallet: false }); await grantSet(false); walletOn = false; showWallet(); }
      catch (e) { notice(`The app still sees your wallet: ${e.message}`, true); }
    };
  }
  if (number && account && app.multiplayer === true) early = proof();
  const said = account ? await guestProgress() : '';
  frame = document.createElement('iframe');
  frame.setAttribute('sandbox', 'allow-scripts allow-pointer-lock');
  frame.setAttribute('allow', 'fullscreen');
  // ohne Ticket (Gast) nennt sich die Seite selbst: so weiss die Box, auf welcher Kette sie fragt
  frame.src = `/content/${page}?v=${encodeURIComponent(ticket || page)}`;
  $('#stage').replaceChildren(frame);
  if (said) notice(said, true);
}
start();
