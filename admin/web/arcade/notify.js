// Bleibende Meldungen (Kopfzeile, Mitte; Plan 2026-12-20): Fehler und laufende Vorgaenge (z. B. ein vorsignierter
// Reveal) sammeln sich hier statt als Overlays ueber der Seite. Nur sichtbar, solange eine offen ist; Zahl rechts
// daneben; Liste klappt beim Darueberfahren auf (Handy: antippen).
// Gespeichert verschluesselt im Browser (localStorage, je Konto): AES-256-GCM mit einem Schluessel aus den 12 Woertern
// (SHA-256 ueber "arcade-notes-v1" + Woerter). Gesperrt (nach dem Neuladen, vor dem Passwort) ist nichts zu sehen,
// auch nicht die Zahl. Die Box bekommt davon nichts.

const MAX = 40;
let key = null, slot = '', list = [], save = Promise.resolve();
const types = {};        // type -> { html(item) -> String, act(item, name) }
let esc = (v) => String(v ?? '');
const te = new TextEncoder(), td = new TextDecoder();
const b64 = (u) => btoa(String.fromCharCode(...u));
const unb64 = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
const el = () => document.getElementById('notif');
// the list lives in <body> (the header clips everything inside it) and is placed under the field when it opens
let pinned = false, hideT = null;
function listEl() {
  let l = document.getElementById('notif-list');
  if (!l) {
    l = document.createElement('div'); l.id = 'notif-list'; l.className = 'nf-list'; l.setAttribute('role', 'list');
    l.onmouseenter = () => clearTimeout(hideT);
    l.onmouseleave = () => { if (!pinned) hideT = setTimeout(hide, 250); };
    document.body.appendChild(l);
  }
  return l;
}
function place() {
  const n = el(), l = listEl();
  if (!n || n.classList.contains('hidden')) return;
  const r = n.getBoundingClientRect(), w = Math.min(420, window.innerWidth - 24);
  l.style.width = `${w}px`;
  l.style.top = `${Math.round(r.bottom + 6)}px`;
  l.style.left = `${Math.round(Math.max(12, Math.min(window.innerWidth - w - 12, r.left + r.width / 2 - w / 2)))}px`;
}
function show() { clearTimeout(hideT); place(); listEl().classList.add('show'); }
function hide() { pinned = false; listEl().classList.remove('show'); }

/** setup: esc der Seite */
export function setup(o) { esc = o.esc || esc; }

/** Nach dem Entsperren: Schluessel aus den Woertern, Liste dieses Kontos laden */
export async function open(words, localId) {
  const raw = await crypto.subtle.digest('SHA-256', te.encode(`arcade-notes-v1\u0000${words}`));
  await save;   // a write still on its way (e.g. just before a lock) first
  key = await crypto.subtle.importKey('raw', raw, 'AES-GCM', false, ['encrypt', 'decrypt']);
  slot = `arcade-notes:${localId}`;
  list = [];
  try {
    const b = JSON.parse(localStorage.getItem(slot) || 'null');
    if (b) list = JSON.parse(td.decode(await crypto.subtle.decrypt({ name: 'AES-GCM', iv: unb64(b.iv) }, key, unb64(b.ct))));
  } catch { list = []; }
  if (!Array.isArray(list)) list = [];
  render();
  for (const i of list) types[i.type]?.opened?.(i);
}

/** Gesperrt / abgemeldet: nichts mehr im Speicher, Feld weg (die verschluesselte Liste bleibt) */
export function close() { key = null; slot = ''; list = []; render(); }

export const ready = () => !!key;
export const all = (type) => list.filter((i) => !type || i.type === type);
export const get = (id) => list.find((i) => i.id === id);

/** Eine Meldung: {id?, kind: err|wait|ok|info, text, type?, data?}. Gleicher Fehlertext: nur Zaehler + Zeit neu */
export function add(item) {
  if (!key) return null;
  const now = Date.now();
  let i = item.id ? get(item.id) : (!item.type && list.find((x) => !x.type && x.text === item.text && x.kind === item.kind));
  if (i) Object.assign(i, item, { t: now, n: (i.n || 1) + (item.id ? 0 : 1) });
  else { i = { id: item.id || `n${now.toString(36)}${Math.random().toString(36).slice(2, 6)}`, n: 1, ...item, t: now }; list.unshift(i); }
  list.sort((a, b) => b.t - a.t);
  while (list.length > MAX) { const k = list.findLastIndex((x) => !x.type); list.splice(k < 0 ? list.length - 1 : k, 1); }
  persist(); render(); ping();
  return i;
}

/** Eine Meldung aendern (ohne neue Zeit) */
export function update(id, patch) { const i = get(id); if (!i) return; Object.assign(i, patch); persist(); render(); }

export function remove(id) { const n = list.length; list = list.filter((i) => i.id !== id); if (list.length !== n) { persist(); render(); } }

/** Ein Meldungs-Typ mit eigener Darstellung und eigenen Knoepfen (data-act="name") */
export function register(type, h) { types[type] = h; render(); if (key) for (const i of all(type)) h.opened?.(i); }

function persist() {
  if (!key) return;
  const k = key, s = slot, data = te.encode(JSON.stringify(list));
  save = save.then(async () => {
    try {
      const iv = crypto.getRandomValues(new Uint8Array(12));
      const ct = new Uint8Array(await crypto.subtle.encrypt({ name: 'AES-GCM', iv }, k, data));
      localStorage.setItem(s, JSON.stringify({ iv: b64(iv), ct: b64(ct) }));   // encrypted: written even if locked meanwhile
    } catch { /* voll oder gesperrt: dann nur in diesem Tab */ }
  });
}

function ago(t) {
  const s = Math.max(0, Math.round((Date.now() - t) / 1000));
  return s < 60 ? 'now' : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} d`;
}

function body(i) {
  const h = i.type && types[i.type]?.html;
  return h ? h(i) : `<span class="nf-txt">${esc(i.text)}${i.n > 1 ? ` <b class="nf-rep">×${i.n}</b>` : ''}</span>`;
}

function render() {
  const n = el();
  if (!n) return;
  const l = listEl();
  if (!key || !list.length) { n.classList.add('hidden'); n.innerHTML = ''; l.innerHTML = ''; hide(); return; }
  const last = list[0], worst = list.some((i) => i.kind === 'err') ? 'err' : list.some((i) => i.kind === 'wait') ? 'wait' : 'ok';
  const short = last.type && types[last.type]?.short ? types[last.type].short(last) : last.text;
  n.classList.remove('hidden');
  n.className = `notif ${worst}${n.classList.contains('ping') ? ' ping' : ''}`;
  n.innerHTML = `<button type="button" class="nf-btn" aria-haspopup="true" aria-label="Notifications: ${list.length}"><i class="nf-dot"></i><span class="nf-last">${esc(short)}</span><b class="nf-n">${list.length}</b></button>`;
  l.innerHTML = `${list.map((i) => `<div class="nf-item ${esc(i.kind)}" role="listitem" data-id="${esc(i.id)}"><div class="nf-main">${body(i)}<span class="nf-t">${ago(i.t)}</span></div><button type="button" class="x" data-x aria-label="Close">×</button></div>`).join('')}
    ${list.length > 1 ? '<div class="nf-foot"><button type="button" class="link" data-clear>Close all</button></div>' : ''}`;
  n.querySelector('.nf-btn').onclick = (e) => { e.stopPropagation(); if (pinned) hide(); else { pinned = true; show(); } };
  n.onmouseenter = () => show();
  n.onmouseleave = () => { if (!pinned) hideT = setTimeout(hide, 250); };
  if (l.classList.contains('show')) place();
  l.querySelectorAll('.nf-item').forEach((r) => {
    const i = get(r.dataset.id);
    r.querySelector('[data-x]').onclick = (e) => { e.stopPropagation(); const h = i?.type && types[i.type]; if (h?.closing && h.closing(i, false) === false) return; remove(r.dataset.id); };
    r.querySelectorAll('[data-act]').forEach((b) => { b.onclick = (e) => { e.stopPropagation(); if (i) types[i.type]?.act?.(i, b.dataset.act); }; });
  });
  l.querySelector('[data-clear]')?.addEventListener('click', (e) => {
    e.stopPropagation();
    // laufende Vorgaenge (eigener Typ, der nein sagt) bleiben
    list = list.filter((i) => i.type && types[i.type]?.closing?.(i, true) === false);
    persist(); render();
  });
}

function ping() { const n = el(); if (!n) return; n.classList.remove('ping'); void n.offsetWidth; n.classList.add('ping'); }

// Handy/Klick: ausserhalb tippen klappt zu; die Zeiten frisch halten
document.addEventListener('click', (e) => { const n = el(), l = document.getElementById('notif-list'); if (n && !n.contains(e.target) && !l?.contains(e.target) && e.target.isConnected) hide(); });
window.addEventListener('resize', () => { if (document.getElementById('notif-list')?.classList.contains('show')) place(); });
setInterval(() => { if (key && list.length && !document.getElementById('notif-list')?.matches(':hover')) render(); }, 30_000);

/** for a test page: open the list as if clicked */
export function openList() { pinned = true; show(); }
