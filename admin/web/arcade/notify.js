// Bleibende Meldungen (Kopfzeile, Mitte; Plan 2026-12-20): Fehler und laufende Vorgaenge (z. B. ein vorsignierter
// Reveal) sammeln sich hier statt als Overlays ueber der Seite. Nur sichtbar, solange eine offen ist; Zahl rechts
// daneben; Liste klappt beim Darueberfahren auf (Handy: antippen).
// Gespeichert verschluesselt im Browser (localStorage, je Konto): AES-256-GCM mit einem Schluessel aus den 12 Woertern
// (SHA-256 ueber "arcade-notes-v1" + Woerter, kit.js safe). Gesperrt (nach dem Neuladen, vor dem Passwort) ist nichts zu
// sehen, auch nicht die Zahl. Die Box bekommt davon nichts. Zwei offene Tabs benutzen denselben Platz: jede Aenderung liest
// erst den Stand und aendert nur ihren Eintrag (PCD6, 2026-12-26) – vorher loeschten sie sich gegenseitig die Meldungen, und
// darin liegt auch der zweite Schritt einer Rune.
// Dazu Hinweise nur dieses Tabs (live): was gerade laeuft, eine neue Version. Nie gespeichert, auch gesperrt zu sehen.
import { safe } from './kit.js?v=6';

const MAX = 40;
const FRESH = 10 * 60e3; // so lange steht eine einfache Meldung in der Kopfzeile, danach nur noch in der Liste (B28)
const types = {};        // type -> { html(item) -> String, act(item, name), passes: sie veraltet wie eine einfache, hidden(item): gerade nicht zu zeigen }
const here = new Map();  // Hinweise nur dieses Tabs
let esc = (v) => String(v ?? ''), seen = new Set();
const newest = (a, b) => b.t - a.t;
const kept = safe({ prefix: 'arcade-notes:', label: 'arcade-notes-v1',
  unpack: (a) => new Map((Array.isArray(a) ? a : []).map((i) => [i.id, i])), pack: (m) => [...m.values()].sort(newest),
  changed: () => { render(); opened(); }, failed: full });
const list = () => [...kept.map().values()].sort(newest);
export function full() { live('full', { kind: 'err', text: 'This browser’s storage is full: new notices are lost when you reload.', close: true }); }
/** Was gerade dazukam (Entsperren, ein anderer Tab), bekommt sein Modul einmal zu sehen */
function opened() { for (const i of list()) if (!seen.has(i.id)) { seen.add(i.id); types[i.type]?.opened?.(i); } }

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
  await kept.open(words, localId);
  seen = new Set();
  render();
  opened();
}

/** Gesperrt / abgemeldet: nichts mehr im Speicher, Feld weg (die verschluesselte Liste bleibt) */
export function close() { kept.close(); seen = new Set(); render(); }

export const ready = () => kept.ready();
export const all = (type) => list().filter((i) => !type || i.type === type);
export const get = (id) => kept.map().get(id);
/** Alles Geschriebene liegt im Speicher, und der Stand anderer Tabs ist gelesen */
export const fresh = () => kept.fresh();

/** Laufende Vorgaenge (eigener Typ) fallen nie heraus, sonst zuerst die aelteste einfache Meldung */
function trim(m) {
  const plain = [...m.values()].filter((i) => !i.type).sort(newest);
  while (m.size > MAX && plain.length > 1) m.delete(plain.pop().id);
}

/** Eine Meldung: {id?, kind: err|wait|ok|info, text, type?, data?, t?}. Gleicher Fehlertext: nur Zaehler + Zeit neu. `t`: von wann sie ist, wenn
 *  nicht von jetzt (Nachrichten, die kamen, als die Seite zu war) */
export function add(item) {
  if (!ready()) return null;
  const now = Date.now(), old = item.id ? get(item.id) : (!item.type && list().find((x) => !x.type && x.text === item.text && x.kind === item.kind)) || null;
  const id = old?.id || item.id || `n${now.toString(36)}${Math.random().toString(36).slice(2, 6)}`;
  const i = old ? { ...old, ...item, id, t: item.t || now, n: (old.n || 1) + (item.id ? 0 : 1) } : { n: 1, ...item, id, t: item.t || now };
  seen.add(id);
  kept.change((m) => { m.set(id, i); trim(m); });
  render(); ping();
  return i;
}

/** Eine Meldung aendern (ohne neue Zeit); fertig, sobald es gespeichert ist */
export function update(id, patch) { if (!get(id)) return null; const p = kept.change((m) => { const i = m.get(id); if (i) m.set(id, { ...i, ...patch }); }); render(); return p; }

export function remove(id) { if (!get(id)) return null; const p = kept.change((m) => { m.delete(id); }); render(); return p; }

/** Ein Hinweis nur dieses Tabs: {kind, text, foot?, button?, act?, close?}; null nimmt ihn weg */
export function live(id, item) {
  const was = here.get(id);
  if (item) here.set(id, { t: was?.t || Date.now(), n: 1, ...item, id, live: true }); else here.delete(id);
  if (item || was) render();
  if (item && !was) ping();
}

/** Ein Meldungs-Typ mit eigener Darstellung und eigenen Knoepfen (data-act="name") */
export function register(type, h) { types[type] = h; render(); if (ready()) for (const i of all(type)) h.opened?.(i); }

function ago(t) {
  const s = Math.max(0, Math.round((Date.now() - t) / 1000));
  return s < 60 ? 'now' : s < 3600 ? `${Math.floor(s / 60)} min` : s < 86400 ? `${Math.floor(s / 3600)} h` : `${Math.floor(s / 86400)} d`;
}

function body(i) {
  const h = i.type && types[i.type]?.html;
  if (h) return h(i);
  return `<span class="nf-txt">${esc(i.text)}${i.n > 1 ? ` <b class="nf-rep">×${i.n}</b>` : ''}</span>${i.foot ? `<span class="nf-foot-t">${esc(i.foot)}</span>` : ''}${i.button ? `<div class="nf-acts"><button type="button" data-live>${esc(i.button)}</button></div>` : ''}`;
}

function render() {
  const n = el();
  if (!n) return;
  const l = listEl(), stored = list().filter((i) => !(i.type && types[i.type]?.hidden?.(i))), rows = [...[...here.values()].reverse(), ...stored];
  if (!rows.length) { n.classList.add('hidden'); n.innerHTML = ''; l.innerHTML = ''; hide(); return; }
  const now = rows.filter((i) => i.live || (i.type && !types[i.type]?.passes) || Date.now() - i.t < FRESH), last = now[0];
  const worst = now.some((i) => i.kind === 'err') ? 'err' : now.some((i) => i.kind === 'wait') ? 'wait' : 'ok';
  const short = !last ? `${rows.length} notice${rows.length === 1 ? '' : 's'}` : last.type && types[last.type]?.short ? types[last.type].short(last) : last.text;
  n.classList.remove('hidden');
  n.className = `notif ${worst}${n.classList.contains('ping') ? ' ping' : ''}`;
  n.innerHTML = `<button type="button" class="nf-btn" aria-haspopup="true" aria-label="Notifications: ${rows.length}"><i class="nf-dot"></i><span class="nf-last">${esc(short)}</span><b class="nf-n">${rows.length}</b></button>`;
  l.innerHTML = `${rows.map((i) => `<div class="nf-item ${esc(i.kind)}" role="listitem" data-id="${esc(i.id)}"${i.live ? ' data-live-item' : ''}><div class="nf-main">${body(i)}<span class="nf-t">${ago(i.t)}</span></div>${!i.live || i.close ? '<button type="button" class="x" data-x aria-label="Close">×</button>' : ''}</div>`).join('')}
    ${stored.length > 1 ? '<div class="nf-foot"><button type="button" class="link" data-clear>Close all</button></div>' : ''}`;
  n.querySelector('.nf-btn').onclick = (e) => { e.stopPropagation(); if (pinned) hide(); else { pinned = true; show(); } };
  n.onmouseenter = () => show();
  n.onmouseleave = () => { if (!pinned) hideT = setTimeout(hide, 250); };
  if (l.classList.contains('show')) place();
  l.querySelectorAll('.nf-item').forEach((r) => {
    const id = r.dataset.id;
    if (r.hasAttribute('data-live-item')) {
      const x = r.querySelector('[data-x]'), b = r.querySelector('[data-live]');
      if (x) x.onclick = (e) => { e.stopPropagation(); live(id, null); };
      if (b) b.onclick = (e) => { e.stopPropagation(); here.get(id)?.act?.(); };
      return;
    }
    r.querySelector('[data-x]').onclick = (e) => { e.stopPropagation(); const i = get(id), h = i?.type && types[i.type]; if (h?.closing && h.closing(i, false) === false) return; remove(id); };
    r.querySelectorAll('[data-act]').forEach((b) => { b.onclick = (e) => { e.stopPropagation(); const i = get(id); if (i) types[i.type]?.act?.(i, b.dataset.act); }; });
  });
  l.querySelector('[data-clear]')?.addEventListener('click', (e) => {
    e.stopPropagation();
    // laufende Vorgaenge (eigener Typ, der nein sagt) bleiben
    const gone = list().filter((i) => !(i.type && types[i.type]?.closing?.(i, true) === false)).map((i) => i.id);
    kept.change((m) => { gone.forEach((id) => m.delete(id)); });
    render();
  });
}

function ping() { const n = el(); if (!n) return; n.classList.remove('ping'); void n.offsetWidth; n.classList.add('ping'); }

// Handy/Klick: ausserhalb tippen klappt zu; die Zeiten frisch halten
document.addEventListener('click', (e) => { const n = el(), l = document.getElementById('notif-list'); if (n && !n.contains(e.target) && !l?.contains(e.target) && e.target.isConnected) hide(); });
window.addEventListener('resize', () => { if (document.getElementById('notif-list')?.classList.contains('show')) place(); });
setInterval(() => { if ((kept.map().size || here.size) && !document.getElementById('notif-list')?.matches(':hover')) render(); }, 30_000);

/** for a test page: open the list as if clicked */
export function openList() { pinned = true; show(); }
