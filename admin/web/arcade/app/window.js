// App-Fenster (LiteWorldsQuest monOS): oeffnet eine eingeschriebene App, die der Betreiber freigeschaltet hat, in
// einer Sandbox (eigener leerer Ursprung: kein Zugriff auf diese Seite, ihre Cookies oder den Browser-Speicher mit
// den Woertern) und beantwortet ihre Fragen - nur die aus genau diesem Rahmen:
//   storage  arcade.storage: angemeldet auf der Box (je Konto und Seite), als Gast nur in diesem Browser
//   app      arcade.app: Zustand (offen)
//   access   arcade.access: Status; wallet() fragt den angemeldeten Nutzer (Karte), Zustimmung je Konto und App
//   senden   POST /r/send der App: Karte mit Empfaenger, Betrag/Inschrift, Gebuehr; signiert nur nach dem Ja (hier)
//   realtime arcade.realtime: Raeume mit Spielern aller Arcades (Gast oder @name), schnelle Spur (WebRTC); ohne Medien
//   swap     arcade.swap.trade: Tausch zwischen zwei @name-Spielern im selben Raum, eine Transaktion (trade.rs)
const $ = (s) => document.querySelector(s);
const id = new URLSearchParams(location.search).get('id') || '';
let frame = null, page = '', account = null;

async function get(url) {
  const r = await fetch(url, { cache: 'no-store', credentials: 'same-origin' });
  if (!r.ok) throw Object.assign(new Error(`HTTP ${r.status}`), { status: r.status });
  return r.json();
}
// Krypto erst bei Bedarf, dann auf die Heimat-Chain der Arcade gestellt (Adressform, Signatur-Praefix: crypto.js setHome)
let HOMEP = null;   // /api/home (Kotia)
async function loadC() {
  const c = await import('../crypto.js?v=15');
  HOMEP = await get('/api/home').catch(() => null);
  c.setHome(HOMEP);
  return c;
}
async function post(url, body) {
  const r = await fetch(url, { method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}

// ------------------------------------------------------------------ Woerter und Zustimmungen (Plan 2026-12-16)
// Die Box hat keine Nutzerdatenbank: die 12 Woerter liegen versiegelt (Passwort des Arcade-Tabs) in diesem Browser.
// Dieses Fenster ist ein eigener Tab: es nimmt den Block aus seinem sessionStorage, sonst aus "Remember on this device"
// (IndexedDB), sonst fragt es den offenen Arcade-Tab ueber BroadcastChannel – im selben Browser, nie ueber das Netz.
const SEAL = 'arcade-sealed';
const idbGet = () => new Promise((res) => {
  try {
    const o = indexedDB.open('arcade', 1);
    o.onupgradeneeded = () => o.result.createObjectStore('kv');
    o.onerror = () => res(null);
    o.onsuccess = () => { try { const r = o.result.transaction('kv', 'readonly').objectStore('kv').get(SEAL); r.onsuccess = () => res(r.result || null); r.onerror = () => res(null); } catch { res(null); } };
  } catch { res(null); }
});
// Sicherheits-Fix 2026-12-21 (A-W03): der Arcade-Tab gibt den Block erst heraus, wenn man dort "Allow" klickt. Er meldet
// sich sofort mit "asking" (dann wartet dieses Fenster bis 2 Minuten); ohne Meldung in 1,5 s ist kein Arcade-Tab offen.
async function sealedBlob(note) {
  try { const b = JSON.parse(sessionStorage.getItem(SEAL) || 'null'); if (b) return b; } catch { /* weiter */ }
  const kept = await idbGet();
  if (kept) return kept;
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
// Zustimmungen fuehrt der Browser je Konto (Schluessel = Hash des Anmeldeschluessels, wie app.js localId)
async function grantsKey() {
  C = C || await loadC();
  return `arcade-grants:${C.bytesToHex(C.sha256(new TextEncoder().encode(`arcade-local:${account.pubkey}`))).slice(0, 24)}`;
}
async function grantSet(on) {
  const k = await grantsKey();
  let g = {};
  try { g = JSON.parse(localStorage.getItem(k) || '{}'); } catch { /* leer */ }
  if (on) g[id] = Math.floor(Date.now() / 1000); else delete g[id];
  try { localStorage.setItem(k, JSON.stringify(g)); } catch { /* egal */ }
}

// ------------------------------------------------------------------ Speicher
const localKey = () => `arcade-page:${page}`;
function localItems() { try { return JSON.parse(localStorage.getItem(localKey()) || '{}'); } catch { return {}; } }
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
const seats = {};   // Raumname der Seite -> Platz

function tell(name, ev) { if (frame) frame.contentWindow.postMessage({ arcade: 'realtime', event: { ...ev, room: name } }, '*'); }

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
function fastDrop(s, id) {
  const peer = s.fast && s.fast.peers[id];
  if (!peer) return;
  clearTimeout(peer.timer);
  try { if (peer.pc) peer.pc.close(); } catch {}
  delete s.fast.peers[id];
}
function fastMeet(name, s, p) {
  if (!s.fast || p.id === s.me.id || s.fast.peers[p.id] || !wantsLink(s, p.id)) return;
  if (Object.keys(s.fast.peers).length >= (s.fastMax || FAST_PEERS)) return;
  const peer = s.fast.peers[p.id] = { p, state: '', tries: 0, born: Date.now() };
  peerSay(name, s, p, 'connecting');
  if (s.me.id < p.id) fastOffer(name, s, peer);
  peer.timer = setTimeout(() => {
    if (s.fast && s.fast.peers[p.id] === peer && peer.state !== 'direct') { peerSay(name, s, p, 'room'); fastPump(name, s); }
  }, FAST_WAIT);
}
function fastPc(name, s, peer) {
  try { if (peer.pc) peer.pc.close(); } catch {}
  const pc = peer.pc = new RTCPeerConnection({ iceServers: ICE });
  peer.u = pc.createDataChannel('u', { negotiated: true, id: 0, ordered: false, maxRetransmits: 0 });
  peer.r = pc.createDataChannel('r', { negotiated: true, id: 1, ordered: true });
  for (const dc of [peer.u, peer.r]) {
    dc.binaryType = 'arraybuffer';
    dc.onopen = () => { if (peer.pc === pc) { clearTimeout(peer.timer); peerSay(name, s, peer.p, 'direct'); } };
    dc.onmessage = (ev) => tell(name, { type: 'fast', member: peer.p, data: ev.data });
  }
  pc.onconnectionstatechange = () => {
    if (peer.pc !== pc || !s.fast || s.fast.peers[peer.p.id] !== peer) return;
    if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
      peerSay(name, s, peer.p, 'room');
      fastPump(name, s);
      if (s.me.id < peer.p.id && peer.tries < 3) setTimeout(() => { if (s.fast && s.fast.peers[peer.p.id] === peer) fastOffer(name, s, peer); }, 2000 * peer.tries);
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
    const pc = fastPc(name, s, peer);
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
    const pc = fastPc(name, s, peer);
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
    if (peer && peer.state === 'direct') return;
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
  if (o.t === 'o') fastAnswer(name, s, p, o);
  else if (o.t === 'a') {
    const pr = s.fast.peers[p.id];
    if (pr && pr.pc && pr.pc.signalingState === 'have-local-offer') pr.pc.setRemoteDescription(sdpUnpack(o)).catch(() => {});
  }
}
// fast.send der App: direkt an jedes verbundene Gegenueber, ueber den Raum an die ohne Verbindung
function fastSend(s, m) {
  if (!s.fast) return;
  const bin = m.data instanceof ArrayBuffer;
  const data = bin ? m.data : String(m.data == null ? '' : m.data);
  if ((bin ? data.byteLength : data.length) > FAST_MAX) return;
  const to = Array.isArray(m.to) ? m.to.slice(0, FAST_TO_MAX).map(String) : null;
  let room = false;
  for (const [id, peer] of Object.entries(s.fast.peers)) {
    if (to && !to.includes(id)) continue;
    const dc = m.reliable ? peer.r : peer.u;
    if (peer.state === 'direct' && dc && dc.readyState === 'open') { try { dc.send(data); } catch {} }
    else if (peer.state === 'room') room = true;
  }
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
  if (typeof RTCPeerConnection !== 'function') return;     // kein WebRTC: der Raum traegt alles
  s.fast = { peers: {}, out: [], parts: {}, latest: null, reliable: [], k: 0, s: Math.random().toString(36).slice(2, 10) };
  for (const p of Object.values(s.members)) {
    fastMeet(name, s, p);
    if (s.fast.peers[p.id] && p.id < s.me.id) fastSignal(name, s, p.id, { t: 'h', s: s.fast.s });
  }
}
function fastStop(s) {
  if (!s || !s.fast) return;
  for (const id of Object.keys(s.fast.peers)) fastDrop(s, id);
  clearInterval(s.fast.pump);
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
      if (e.status === 404) { s.live = false; fastStop(s); tell(name, { type: 'closed', why: 'the arcade closed this seat' }); return; }
      await new Promise((ok) => setTimeout(ok, 3000));
    }
  }
}
async function fastRoutes(s) {
  const out = {};
  if (!s.fast) return out;
  await Promise.all(Object.entries(s.fast.peers).map(async ([id, peer]) => {
    if (peer.state !== 'direct' || !peer.pc) { out[id] = peer.state === 'room' ? 'none' : 'connecting'; return; }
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
async function realtime(m) {
  const name = String(m.room || '');
  if (m.op === 'join') {
    if (seats[name]) { const s = seats[name]; return { online: true, me: s.me, members: Object.values(s.members), fast: !!s.fast, media: false }; }
    const cert = await playerCert();
    const r = await post('/rt/join', { page, room: name, ...(cert || {}) });
    if (!r.online) return { online: false, why: r.why || 'offline', fast: false, media: false };
    const s = seats[name] = { token: r.token, me: r.me, members: {}, live: true, fast: null,
      link: Array.isArray(m.link) ? m.link.slice(0, FAST_PEERS_MAX).map(String) : null, fastMax: Math.max(1, Math.min(FAST_PEERS_MAX, (m.max | 0) || FAST_PEERS)) };
    for (const p of r.members || []) s.members[p.id] = p;
    if (m.fast) fastStart(name, s);
    pollSeat(name, s);
    return { online: true, me: r.me, members: r.members || [], fast: !!s.fast, media: false };
  }
  const s = seats[name];
  if (m.op === 'fast') { if (s) fastSend(s, m); return null; }       // viele je Sekunde: nie beantwortet
  if (!s) throw new Error('join the room first');
  if (m.op === 'send') { await post('/rt/send', { token: s.token, data: String(m.data || '') }); return {}; }
  if (m.op === 'leave') { s.live = false; fastStop(s); delete seats[name]; post('/rt/leave', { token: s.token }).catch(() => {}); return {}; }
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
window.addEventListener('pagehide', () => {
  for (const s of Object.values(seats)) {
    s.live = false;
    fastStop(s);
    try { navigator.sendBeacon('/rt/leave', new Blob([JSON.stringify({ token: s.token })], { type: 'application/json' })); } catch {}
  }
});

// ------------------------------------------------------------------ Wallet-Zugriff (arcade.access.wallet)
// Die Karte zeichnet DIESES Fenster ueber dem Rahmen, wo die App nicht hinkommt; die App bekommt nur die Antwort.
// Die Zustimmung fuehrt der Browser (grantSet) und gibt sie der Box (/api/access/<Karte>, dort nur im RAM der Sitzung);
// /r/wallet fragt sie bei jedem Aufruf,
// darum wirken Ja und Zuruecknehmen sofort, ohne die Seite neu zu laden (das Ticket hat der Rahmen schon).
let walletOn = false, asking = null, appInfo = null;

function showWallet() { $('#wallet').classList.toggle('on', walletOn); }

function card(title, text, yes, no) {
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
    by.onclick = () => end(true);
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
      `${name}${appInfo.by ? ` by ${appInfo.by}` : ''} wants to know who is playing: your ${chainWord()} address${ownNet() ? ' and @name' : account.tag ? ` and ${account.tag}` : ''}, your ${chainWord()} balance and how many inscriptions you own there.`,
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
// (arcade-realtime / Netz / Knoten / Adresse / Ablauf, wie signmessage). Wer das Passwort nicht eingeben will,
// spielt als Gast. Die Worte und der Schluessel bleiben hier; die Box prueft nur die Signatur.
let cert = null, asGuest = false, certAsking = null;

function certCard(who) {
  return new Promise((done) => {
    const box = document.createElement('div'); box.className = 'ask';
    const c = document.createElement('div'); c.className = 'card';
    const add = (tag, text) => { const e = document.createElement(tag); e.textContent = text; c.append(e); return e; };
    const name = (appInfo && appInfo.name) || 'This app';
    add('h2', `Play in ${name} as ${who.tag ? `@${who.tag}` : 'yourself'}?`);
    add('p', 'The other players then see your @name and your address instead of a guest name; trading only works this way. Your browser signs a proof for this once (valid for one day). Nobody can spend anything with it.');
    const why = add('p', '');
    let pw = null;
    if (!acct) {
      pw = document.createElement('input'); pw.type = 'password'; pw.className = 'pw';
      pw.placeholder = 'Password of your Arcade tab'; pw.autocomplete = 'current-password';
      c.append(pw);
    }
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = 'Play as guest';
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = 'Play as me';
    row.append(bn, by); c.append(row); box.append(c);
    const end = (v) => { box.remove(); done(v); };
    bn.onclick = () => end(null);
    const go = async () => {
      by.disabled = bn.disabled = true;
      try { end(await unlockWith(pw ? pw.value : '', why)); }
      catch (e) { why.textContent = String(e.message || e); by.disabled = bn.disabled = false; }
    };
    by.onclick = go;
    if (pw) pw.onkeydown = (e) => { if (e.key === 'Enter') go(); };
    $('#stage').append(box);
    (pw || by).focus();
  });
}

async function playerCert() {
  if (!account || asGuest) return null;
  if (cert && cert.expires > Date.now() / 1000 + 600) return cert;
  if (certAsking) return certAsking;
  certAsking = (async () => {
    let h;
    try { h = await get(`/rt/hello?page=${page}`); } catch { return null; }
    if (!h.online || !h.sign || !h.who || !h.who.address) return null;
    const a = acct || await certCard(h.who);
    if (!a) { asGuest = true; return null; }
    if (a.address !== h.who.address) return null;
    C = C || await loadC();
    cert = { address: a.address, expires: h.sign.expires, sig: C.signMessage(a.priv, h.sign.message) };
    return cert;
  })();
  try { return await certAsking; } finally { certAsking = null; }
}
const pep = (s) => (s / 1e8).toFixed(8).replace(/0+$/, '').replace(/\.$/, '');

async function unlockWith(pw, note) {
  if (acct) return acct;
  C = C || await loadC();
  const me = await get('/api/me');
  const blob = await sealedBlob(note);
  if (!blob) throw new Error('Open the Arcade page in this browser and sign in with your 12 words first (or unlock it there).');
  let words;
  try { words = await C.arcadeOpen(blob, pw); } catch { throw new Error('The password is wrong.'); }
  // das Kotia-Konto (wallet.js homeAccount, Nutzer 2026-12-19: Electrum-Pfad 44'/10')
  const W = await import('../wallet.js?v=13');
  let a = W.homeAccount(words, HOMEP.pkh);
  if (a.address !== me.address) throw new Error('These words do not belong to the signed-in account.');
  // eine App auf tPEP oder tARC: gespielt und gesendet wird mit dem Wallet ihrer Kette (44'/1', Nutzer 2026-12-22)
  if (ownNet()) {
    const k = W.keyFor(words, { chain: appInfo.chain, testnet: true }, 'legacy');
    a = { ...a, priv: k.priv, pub: k.pub, address: (me.apps || {})[appInfo.chain] || '' };
    if (!a.address) throw new Error('Reload the Arcade tab and sign in again: this app needs your wallet of its own chain.');
  }
  try { sessionStorage.setItem(SEAL, JSON.stringify(blob)); } catch { /* egal */ }
  acct = a;
  return acct;
}

// Gesendet wird auf der Kette der App (Nutzer 2026-12-22). Gebuehr wie bei jeder Zahlung (Nutzer 2026-12-01, ohne
// Schaetzung): nach dem Ja wird mit Gebuehr 0 gebaut und signiert, die Groesse abgelesen, mit vByte x Satz + 1 neu gebaut
// und signiert; erst dann zeigt die Karte die Gebuehr und "Send now". ARCADE (measure: false) legt die Gebuehr beim Bau fest.
const unitOf = (r) => r.unit;
// Was eine Bitte tut; die Einzelheiten stehen in ihren Worten (r.what, vom Ledger-Programm der Box)
const ASKS = { inscription: 'send an inscription', token: 'send tokens', market: 'trade on the token market', state: 'write its game state', repo: 'write to a repository' };
// Kosten einer Bitte: bei zweien nennt die Box die Gebuehr beider
const costsOf = (o) => (o.steps === 2 ? { fee: o.fee, total: o.fee } : costs(o.tx));
function costs(tx) {
  const inSum = tx.inputs.reduce((s, i) => s + i.amount, 0);
  const own = tx.outputs.filter((o) => o.script === tx.inputs[0].script).reduce((s, o) => s + o.value, 0);
  return { fee: inSum - tx.outputs.reduce((s, o) => s + o.value, 0), total: inSum - own };
}
function sendCard(r, offer) {
  return new Promise((done) => {
    const name = (appInfo && appInfo.name) || 'This app';
    const tx = offer && offer.tx;
    const box = document.createElement('div'); box.className = 'ask';
    const c = document.createElement('div'); c.className = 'card';
    const add = (tag, text, cls) => { const e = document.createElement(tag); e.textContent = text; if (cls) e.className = cls; c.append(e); return e; };
    add('h2', `${name} wants to ${ASKS[r.kind] || 'send coins'}`);
    if (['coins', 'inscription', 'token'].includes(r.kind)) add('p', `To: ${r.to_tag ? `${r.to_tag} (${r.to_address})` : r.to_address}`);
    if (r.what) add('p', `${r.kind === 'token' ? 'Tokens: ' : ''}${r.what}${r.testnet ? ` (${r.chain_name})` : ''}`);
    else add('p', r.kind === 'inscription' ? `Inscription: ${r.name || r.inscription}` : `Amount: ${pep(r.sats)} ${r.unit}${r.testnet ? ` (${r.chain_name}, test coins)` : ' (real money)'}`);
    if (r.steps === 2) add('p', 'Two transactions, one yes: the files or text first, then the entry that names them.');
    if (r.label || r.note) add('p', `The app says: ${[r.label, r.note].filter(Boolean).join(' – ')}`);
    const feeLine = tx ? add('p', offer.measure === false ? `Fee: ${pep(costsOf(offer).fee)} ${r.unit} · total ${pep(costsOf(offer).total)} ${r.unit}` : 'Fee: computed exactly after “Yes” (size × fee rate), shown before anything is sent') : null;
    const why = add('p', offer ? '' : 'The box could not build the transaction.');
    let pw = null;
    if (offer && !acct) {
      pw = document.createElement('input');
      pw.type = 'password'; pw.placeholder = 'Password of your Arcade tab'; pw.autocomplete = 'current-password';
      pw.className = 'pw';
      c.append(pw);
    }
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = 'No';
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = 'Yes, send';
    row.append(bn); if (offer) row.append(by);
    c.append(row); box.append(c);
    const end = (v) => { box.remove(); done(v); };
    bn.onclick = () => end(false);
    let ready = null;   // {offer, hex} nach dem Messen
    const go = async () => {
      by.disabled = bn.disabled = true;
      try {
        if (!ready) {
          why.textContent = 'Signing …';
          const a = await unlockWith(pw ? pw.value : '', why);
          let o = offer, hex = C.signTx(o.tx, a);
          if (offer.measure !== false) {
            const h = await get(`/api/feehint?chain=${r.net}`).catch(() => ({}));
            const rate = h.min || offer.min_rate || 10;
            for (let n = 0; n < 5; n++) {
              const want = Math.ceil((hex.length / 2) * rate) + 1;
              if (o.tx.fee >= want) break;
              o = await post(`/api/sendreqs/${r.id}/build`, { fee: want });
              hex = C.signTx(o.tx, a);
            }
          }
          ready = { offer: o, hex };
          const k = costsOf(o);
          if (feeLine) feeLine.textContent = `Fee: ${pep(k.fee)} ${unitOf(r)} (${hex.length / 2} bytes) · total ${pep(k.total)} ${unitOf(r)} from your balance`;
          if (pw) { pw.remove(); pw = null; }
          by.textContent = 'Send now';
          why.textContent = '';
          by.disabled = bn.disabled = false;
          return;
        }
        why.textContent = 'Sending …';
        const got = await post(`/api/sendreqs/${r.id}/send`, { offer: ready.offer.offer, hex: ready.hex });
        if (got.next) {
          // die erste liegt signiert bei der Box; gesendet wird erst, wenn auch die zweite signiert ist
          const o = await post(`/api/sendreqs/${r.id}/build`, {});
          ready = { offer: o, hex: C.signTx(o.tx, acct) };
          await post(`/api/sendreqs/${r.id}/send`, { offer: o.offer, hex: ready.hex });
        }
        end(true);
      } catch (e) {
        why.textContent = String(e.message || e);
        // nach einem Fehler beim Senden wird neu gebaut und signiert
        if (ready) { ready = null; by.textContent = 'Try again'; offer = await post(`/api/sendreqs/${r.id}/build`, {}).catch(() => offer); }
        by.disabled = bn.disabled = false;
      }
    };
    by.onclick = go;
    if (pw) pw.onkeydown = (e) => { if (e.key === 'Enter') go(); };
    $('#stage').append(box);
    (pw || by).focus();
    if (!offer) why.textContent = `Not possible: ${r.buildError}`;
  });
}

async function sendRequests() {
  if (!account || !walletOn || sendBusy) return;
  let list;
  try { list = (await get(`/api/sendreqs?card=${id}`)).requests || []; } catch { return; }
  if (!list.length) return;
  sendBusy = true;
  try {
    for (const r of list) {
      let offer = null;
      try { offer = await post(`/api/sendreqs/${r.id}/build`, {}); } catch (e) { r.buildError = e.message; }
      const sent = await sendCard(r, offer);
      if (!sent) await post(`/api/sendreqs/${r.id}/deny`, {}).catch(() => {});
    }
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
function claimCard(p) {
  return new Promise((done, no) => {
    const box = document.createElement('div'); box.className = 'ask';
    const c = document.createElement('div'); c.className = 'card';
    const add = (tag, text) => { const e = document.createElement(tag); e.textContent = text; c.append(e); return e; };
    add('h2', `Claim ${p.what}?`);
    add('p', `From prize pool #${p.number}${p.name ? ` “${p.name}”` : ''} of ${p.creator_tag ? `@${p.creator_tag}` : p.creator} (${p.chain_name}${p.testnet ? ', test coins' : ', real money'})`);
    add('p', p.pool_pays ? 'The pool pays the fee: this costs you nothing.' : `Price: ${pep(p.price)} ${p.unit} · fee ${pep(p.fee)} ${p.unit} · total ${pep(p.total)} ${p.unit}`);
    if (p.refereed) add('p', 'Its referee, another arcade, replays your run and learns your address of this chain. It pays only if the run holds.');
    const why = add('p', '');
    let pw = null;
    if (p.sign && !acct) {
      pw = document.createElement('input');
      pw.type = 'password'; pw.placeholder = 'Password of your Arcade tab'; pw.autocomplete = 'current-password'; pw.className = 'pw';
      c.append(pw);
    }
    const row = document.createElement('div'); row.className = 'row';
    const bn = document.createElement('button'); bn.type = 'button'; bn.textContent = 'No';
    const by = document.createElement('button'); by.type = 'button'; by.className = 'yes'; by.textContent = 'Claim it';
    row.append(bn, by); c.append(row); box.append(c);
    const go = async () => {
      by.disabled = bn.disabled = true;
      try {
        const q = { card: id, id: p.id };
        if (p.sign) { const a = await unlockWith(pw ? pw.value : '', why); q.hex = C.signTxPart(p.tx, a); }
        why.textContent = p.refereed ? 'The referee is checking the run …' : 'Claiming …';
        const got = await post('/api/claims/send', q);
        box.remove(); done({ txid: got.txid, piece: got.piece });
      } catch (e) {
        why.textContent = String(e.message || e);
        by.disabled = bn.disabled = false;
      }
    };
    bn.onclick = () => { box.remove(); no(new Error(why.textContent && !/ …$/.test(why.textContent) ? why.textContent : 'not claimed')); };
    by.onclick = go;
    if (pw) pw.onkeydown = (e) => { if (e.key === 'Enter') go(); };
    $('#stage').append(box);
    (pw || by).focus();
  });
}
async function claimDoor(m) {
  await withWallet();
  if (sendBusy) throw new Error('another question is open in this window');
  sendBusy = true;
  try { return await claimCard(await post('/api/claims/plan', { card: id, pool: m.pool, secret: String(m.secret || ''), lot: m.lot, replay: m.replay })); }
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
  sendRequests();
  for (;;) {
    await pause(1500);
    const v = await get(`/r/send/${encodeURIComponent(asked.id)}`).catch(() => ({ status: 'pending' }));
    if (v.status === 'sent') return { txids: [v.txid], updates: asked.updates };
    if (!['pending', 'approved'].includes(v.status)) throw new Error(v.error || v.status);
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
        if (before && !t.saidYes) { await before(); t.saidYes = true; }
        for (let i = 0; i < parts.length; i++) {
          await tradeSend(t, { t: 'leg', n: i, of: parts.length, part: parts[i] });
          await pause(300);                            // das Tempo des Raums
        }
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
          const raw_b = C.signTxPart(c.tx, a);
          txid = (await post('/api/trades/send', { card: id, with: t.peer.address, give: t.give, get: t.get, raw: open.raw, raw_b, chain: 'arctest' })).txid;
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
  if (['shop', 'offer', 'accept', 'status', 'replies'].includes(m.op)) throw new Error('shops are not available on this arcade yet: trades between players are');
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

async function answer(m) {
  if (m.arcade === 'swap') return swapDoor(m);
  if (m.arcade === 'storage') return storage(m);
  if (m.arcade === 'claim') return claimDoor(m);
  if (m.arcade === 'seed') return seedDoor(m);
  if (m.arcade === 'state') return stateDoor(m);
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
  let apps;
  try { apps = (await get('/api/apps')).apps || []; } catch (e) { $('#note').textContent = `The arcade does not answer (${e.message}).`; return; }
  const app = apps.find((a) => a.card === id);
  if (!app) { $('#note').textContent = 'This app is not enabled on this arcade.'; return; }
  try { account = await get('/api/me'); } catch { account = null; }
  page = app.page;
  document.title = `${app.name} · LiteWorldsQuest monOS`;
  $('#name').textContent = app.name;
  $('#by').textContent = app.by ? `by ${app.by}` : '';
  $('#who').textContent = account ? `${account.tag || account.guest || 'signed in'}` : 'Guest: progress saved only in this browser, wallet off';
  appInfo = app;
  // Angemeldet: Zustimmung lesen und das Betrachter-Ticket fuer diese Seite holen (die Seite sieht damit nur etwas,
  // wenn der Nutzer zustimmt: /r/wallet prueft das jedes Mal)
  let ticket = '';
  if (account) {
    try { walletOn = !!(await get(`/api/access/${id}`)).wallet; } catch { walletOn = false; }
    try { ticket = (await post('/api/viewer', { card: id })).ticket || ''; }
    catch (e) { ticket = ''; $('#who').textContent = String(e.message || e); }
    showWallet();
    setInterval(sendRequests, 2500);               // Bitten der App zu senden (nur mit Wallet-Zugriff)
    $('#revoke').onclick = async () => {
      try { await post(`/api/access/${id}`, { wallet: false }); await grantSet(false); walletOn = false; showWallet(); }
      catch (e) { alert(`Revoking failed: ${e.message}`); }
    };
  }
  frame = document.createElement('iframe');
  frame.setAttribute('sandbox', 'allow-scripts allow-pointer-lock');
  frame.setAttribute('allow', 'fullscreen');
  // ohne Ticket (Gast) nennt sich die Seite selbst: so weiss die Box, auf welcher Kette sie fragt
  frame.src = `/content/${page}?v=${encodeURIComponent(ticket || page)}`;
  $('#stage').replaceChildren(frame);
}
start();
