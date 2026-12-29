// Nachrichten beider Ebenen (Paket 7, Nutzer 2026-12-29): die Gespraeche, ein Suchfeld fuer Leute und Texte, das Schreibfeld mit seiner
// Gebuehr, die Meldungen und bis wohin gelesen ist. Was eine Ebene anders macht, sagt ihr Anschluss, arc.js (ARCADE: @name, Gruppen)
// oder mbmsg.js (Kotia: name.tld):
//   id, chain, unit               'a' oder 'k'; die Kette der Nachrichten und ihre Einheit
//   poll(), quick(), ready()      Neues holen (quick: nur, was wartet); ready: der erste Blick ist fertig
//   rows()                        alles, das Neueste zuerst: {in, id, peer, at, who, kind, text, file, h, t, old, to}. peer: das Gespraech; at: die Adresse
//                                 des anderen; who: in einer Gruppe, von wem; h: Block, Infinity = wartet; t: Unixzeit; old: von vor der Einladung
//   rooms()                       Gruppen: [{peer, name, by: {key, from, h, t}, own}]; own: von uns angelegt
//   label(peer, at), short(peer, at), who(peer, at)   Name, kurzer Name, die Person fuer ihre Karte (person.js) samt `no`: warum man ihr nicht schreiben kann
//   find(q), name(q), full(q)     Leute, die der Browser schon kennt; ist q ein ganzer Name; wer ist das -> {peer} oder {why}
//   why()                         warum gerade niemand schreiben kann, sonst ''
//   knows(adresse), state(), hint, rest(el)   steht jemand im Adressbuch; an oder aus; wie man jemandem Neuem schreibt; was beim Senden liegen blieb
//   quote(peer, text, rate)       -> {fee, about}
//   send(box, peer, text, {fee, ask}) -> true, wenn es hinausging
//   own(el), group(el, peer), make(el)   rechts der eigene Messenger oder die Gruppe; in der Mitte eine neue Gruppe; pick(peer): dort jemanden dazunehmen
// Gemerkt wird je Wallet und nur in diesem Browser, verschluesselt (kit.js marks): read (bis wohin gelesen), hide (wer ausgeblendet ist),
// ok (fremde Einladung angenommen), shut (Meldung weggeklickt). Auf einem neuen Geraet gilt alles als gelesen.
import * as K from './kit.js?v=6';
import * as N from './notify.js?v=9';

const MOST = 7000, NEAR = 6500;   // so viele Zeichen fasst das Feld; ab hier steht ein Zaehler daneben
const STEEP = 10;                 // mehr als das 10-Fache des Minimums der Kette: dann fragt die Karte
const isGroup = (p) => String(p || '').startsWith('g:');
const cut = (t, n) => ([...t].length > n ? `${[...t].slice(0, n).join('')}…` : t);
const flat = (t) => t.replace(/\s+/g, ' ').trim();
const tiny = (id) => String(id).slice(0, 16);
const $ = (s) => document.querySelector(s);

let X = null, L = null;           // Helfer aus app.js; der Anschluss der offenen Ebene
let conv = '', view = '';         // das offene Gespraech ('' = Inbox); 'group': das Formular einer neuen Gruppe, 'hidden': die Ausgeblendeten
let query = '', want = '';        // Suchtext; Panel, das ein Sprung von aussen zeigen soll
let told = null;                  // was dieser Tab schon kennt; null: noch kein Blick
let line = '', away = true;       // Nachricht, vor der "new" steht; weg gewesen: beim naechsten Zeichnen neu bestimmen
let mark = '';                    // Nachricht, zu der ein Treffer der Suche fuehrt
let guest = null;                 // jemand aus der offenen Gruppe, dessen Karte gerade rechts steht
let sending = false, fee = null, priceT = 0, priceN = 0;
const talks = new Map();          // Gespraech -> halb geschriebene Nachricht, nur in diesem Tab (E10)
const pics = new Map();           // Nachricht -> ihr Bild, seit es jemand sehen wollte

export function setup(x) {
  X = x;
  N.register('talk', {
    html: (i) => `<span class="nf-txt"><b>${X.esc(i.data.who)}</b>${i.data.n > 1 ? ` <b class="nf-rep">${i.data.n} new</b>` : ''}<br>${X.esc(i.data.text)}</span><div class="nf-acts"><button type="button" data-act="open">${isGroup(i.data.peer) ? 'Open' : 'Answer'}</button></div>`,
    short: (i) => `${i.data.who}: ${i.data.text}`,
    act: (i) => { if (L) open(i.data.peer); },
    closing: (i) => { K.marks.set('shut', `${i.data.l}:${i.data.peer}`, i.data.last); },
    hidden: (i) => i.data.l !== L?.id,
    passes: true,
  });
  document.addEventListener('visibilitychange', () => { if (document.hidden) away = true; else if (L?.ready()) { draw(); settle(); } });
}
/** Diese Ebene ist dran (nach jedem Start). Eine andere faengt leer an */
export function use(l) { if (L === l) return; forget(); L = l; X.unread(0); }
export function forget() {
  L = null; conv = view = query = want = line = mark = ''; guest = null; told = null; away = true; fee = null;
  clearTimeout(priceT); talks.clear(); pics.clear();
  document.querySelectorAll('#toasts [data-talk]').forEach((t) => t.remove());
}

// ------------------------------------------------------------------ Ausgeblendet (LW10), Einladungen von Fremden
const key = (what) => `${L.id}:${what}`;
/** Ist diese Adresse (oder "g:" + Gruppe) hier ausgeblendet? */
export const hidden = (what) => !!what && !!L && !!K.marks.get('hide', key(what));
export function hide(what, name, on = true) {
  K.marks.set('hide', key(what), on ? { name, t: Math.floor(Date.now() / 1000) } : null);
  if (on && conv && (conv === what || L.who(conv)?.address === what)) conv = '';
  settle(); draw();
}
const hiddenOnes = () => K.marks.all('hide').filter(([k]) => k.startsWith(`${L.id}:`)).map(([k, v]) => ({ what: k.slice(2), ...v })).sort((a, b) => b.t - a.t);
/** Gruppen, die nicht einfach da sind: {ask: Einladungen von Fremden, off: ausgeblendete}. Fremd ist, wer nicht im Adressbuch steht und nie angeschrieben wurde */
function doors(rows) {
  const ask = [], off = new Set(), base = K.marks.get('read', L.id), mine = new Set(rows.filter((r) => !r.in && (!r.kind || r.kind === 'line')).map((r) => r.peer));
  for (const g of L.rooms()) {
    if (hidden(g.peer)) { off.add(g.peer); continue; }
    if (g.own || mine.has(g.peer) || K.marks.get('ok', key(g.peer)) || !base || g.by.h < base.h) continue;
    const shut = K.marks.get('hide', key(g.by.from));
    if (shut && (!g.by.t || g.by.t >= shut.t)) off.add(g.peer);   // ohne Zeit (der Knoten startet noch) lieber still
    else if (!mine.has(g.by.key) && !L.knows(g.by.from)) { ask.push(g); off.add(g.peer); }
  }
  return { ask, off };
}
/** Was hier zu sehen ist: ohne Ausgeblendete und ohne Gruppen, zu denen erst eine Einladung steht */
function seenRows() {
  const all = L.rows(), d = doors(all), shut = new Set(hiddenOnes().map((x) => x.what));
  return { rows: all.filter((r) => !d.off.has(r.peer) && !shut.has(r.at)), ask: d.ask };
}

// ------------------------------------------------------------------ Gelesen (E5)
const counts = (r) => r.in && (!r.kind || r.kind === 'line' || r.kind === 'invite');
/** Gelesen ist alles vor dem gemerkten Block, darin und im Mempool nur, was dort steht: Blockzeiten koennen rueckwaerts gehen, Hoehen nicht */
const past = (m, r) => !!m && (r.h < m.h || (m.ids || []).includes(tiny(r.id)));
function isNew(r) {
  if (!counts(r) || r.old) return false;
  const base = K.marks.get('read', L.id);
  return !!base && !past(base, r) && !past(K.marks.get('read', key(r.peer)), r);
}
/** Das offene Gespraech ist zu sehen: ab jetzt gelesen. Die Linie "new" bleibt stehen, bis jemand weggeht oder antwortet */
function read(rows) {
  if (!conv || view || document.hidden || !X.P.M.getClientRects().length) return;
  const here = rows.filter((r) => r.peer === conv && r.in), news = here.filter(isNew);
  if (away) { line = news.at(-1)?.id || ''; away = false; }
  if (!news.length) return;
  const top = Math.max(0, ...here.filter((r) => r.h !== Infinity).map((r) => r.h));
  K.marks.set('read', key(conv), { h: top, ids: here.filter((r) => r.h === Infinity || r.h === top).map((r) => tiny(r.id)) });
}
/** Der erste Blick auf diesem Geraet: alles, was schon da ist, gilt als gelesen */
function firstTime() {
  if (K.marks.get('read', L.id)) return;
  const all = L.rows(), top = Math.max(-1, ...all.filter((r) => r.h !== Infinity).map((r) => r.h));
  K.marks.set('read', L.id, { h: top + 1, ids: all.filter((r) => r.h === Infinity).map((r) => tiny(r.id)) });
}

// ------------------------------------------------------------------ Zahl am Menue und Meldungen (E6): eine je Gespraech, bis es offen war
const said = (r) => (r.file && !r.text ? `[${r.file.name}]` : cut(flat(r.text), 90));
/** Von wem eine Zeile ist, so kurz es geht: in Gruppen steht es vor dem Text */
const from = (r) => (isGroup(r.peer) && r.who ? `${L.short(r.who, r.at)}: ` : '');
/** Auch von aussen, wenn ein anderer Tab etwas gelesen oder ausgeblendet hat */
export function settle() {
  if (!L?.ready()) return;
  const { rows } = seenRows(), by = new Map();
  for (const r of rows) if (isNew(r)) { const c = by.get(r.peer); if (c) c.n++; else by.set(r.peer, { n: 1, last: r }); }
  X.unread([...by.values()].reduce((a, c) => a + c.n, 0));
  for (const i of N.all('talk')) if (i.data.l === L.id && !by.has(i.data.peer)) N.remove(i.id);
  for (const [peer, c] of by) {
    const id = `talk:${key(peer)}`, old = N.get(id), last = tiny(c.last.id);
    const data = { l: L.id, peer, n: c.n, last, who: L.label(peer, c.last.at), text: `${from(c.last)}${said(c.last)}` };
    if (old?.data.last === last) { if (old.data.n !== c.n || old.data.who !== data.who) N.update(id, { data }); } else if (K.marks.get('shut', key(peer)) !== last && (c.last.t || c.last.h === Infinity)) N.add({ id, type: 'talk', kind: 'ok', text: '', data, t: c.last.h === Infinity ? 0 : Math.min(Date.now(), c.last.t * 1000) });
  }
  // was dieser Tab eben erst sah, meldet sich einmal; was kam, als er zu war, steht oben in den Meldungen
  if (told) for (const [peer, c] of by) { const n = rows.filter((r) => r.peer === peer && isNew(r) && !told.has(r.id)).length; if (n) call(peer, c.last, n); }
  told ??= new Set();
  L.rows().forEach((r) => told.add(r.id));
}
/** Jemand hat gerade geschrieben: wer und der Anfang des Textes, ein Klick oeffnet das Gespraech */
function call(peer, r, n) {
  const box = $('#toasts');
  if (!box) return;
  [...box.querySelectorAll('[data-talk]')].find((t) => t.dataset.talk === peer)?.remove();
  const t = document.createElement('div'), gone = () => { t.classList.add('out'); setTimeout(() => t.remove(), 300); };
  t.className = 'toast talk'; t.dataset.talk = peer; t.setAttribute('role', 'status');
  t.innerHTML = `<button type="button" class="tkgo"><b>${X.esc(L.label(peer, r.at))}</b>${n > 1 ? ` <span class="muted small">${n} new</span>` : ''}<br>${X.esc(`${from(r)}${said(r)}`)}</button><button type="button" class="sm">${isGroup(peer) ? 'Open' : 'Answer'}</button><button type="button" class="x" aria-label="Close">×</button>`;
  t.querySelectorAll('.tkgo, .sm').forEach((b) => { b.onclick = () => { t.remove(); open(peer); }; });
  t.querySelector('.x').onclick = gone;
  box.prepend(t);
  setTimeout(gone, 9000);
}

// ------------------------------------------------------------------ Neues holen
let polling = null;
/** Vom Takt der Seite und gleich nach dem Entsperren */
export function tick() {
  const l = L;
  if (!l) return Promise.resolve();
  return (polling ??= (async () => {
    await l.poll();
    if (L !== l || !l.ready()) return;
    firstTime(); draw(); settle();
  })().finally(() => { polling = null; }));
}
/** Bei offenem Messenger alle paar Sekunden: nur, was im Mempool wartet */
export async function quick() {
  const l = L;
  if (!l?.ready() || polling) return;
  if (await l.quick() && L === l) { draw(); settle(); }
}

// ------------------------------------------------------------------ Der Bereich
export async function area() {
  X.layout('msgs', ['Conversations', 'Chat', 'Person'], want || (conv || view ? 'M' : 'L'));
  const { P } = X, focus = want === 'M' && !view;
  want = ''; away = true; fee = null;
  P.L.innerHTML = `<div class="box"><h2>Conversations</h2>
      <input id="cq" type="search" autocapitalize="none" spellcheck="false" placeholder="Search people or messages" value="${X.esc(query)}" aria-label="Search people or messages">
      <div id="rest"></div>
      <div id="convs"><p class="muted">Looking for your messages …</p></div>
      <div id="invs"></div>
      <div class="row tight">${L.make ? '<button type="button" class="alt sm" id="newg">+ New group</button>' : ''}<button type="button" class="link hidden" id="hids"></button></div></div>`;
  P.M.innerHTML = `<div class="box chatbox"><h2 id="chath">Inbox</h2><div id="mform"></div><div id="mlist" class="chat"><p class="muted">Looking for your messages …</p></div></div>
    <div class="box composer hidden" id="msgbox">
      <div id="cwrite"><label for="tx" class="sr">Message</label><textarea id="tx" rows="3" maxlength="${MOST}" placeholder="Write a message …"></textarea>
        <div class="sendrow"><button type="button" id="snd">Send</button><div id="tfee"></div></div><p class="muted small hidden" id="tcount" role="status"></p></div>
      <p class="wait small note hidden" id="needs"></p></div>`;
  P.R.innerHTML = '<div id="peer"></div><div class="box" id="own"></div>';
  $('#cq').oninput = () => { query = $('#cq').value; drawList(seenRows()); };
  $('#cq').onkeydown = (e) => { if (e.key === 'Enter') { e.preventDefault(); $('#convs .hit')?.click(); } else if (e.key === 'Escape' && query) { e.preventDefault(); clearSearch(); } };
  // je Gespraech ein eigener Entwurf: was fuer A geschrieben ist, geht nie an B (E10)
  $('#tx').oninput = () => { const t = $('#tx'); if (t.value) talks.set(t.dataset.at || '', t.value); else talks.delete(t.dataset.at || ''); typed(); };
  $('#tx').onkeydown = (e) => { if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); $('#snd').click(); } };
  $('#snd').onclick = send;
  $('#ptabs').addEventListener('click', () => setTimeout(() => { draw(); settle(); }));   // am Handy ist gelesen, was man wirklich sieht
  if ($('#newg')) $('#newg').onclick = () => { conv = ''; view = 'group'; draw(); X.showPanel('M'); $('#gn')?.focus(); };
  $('#hids').onclick = () => { conv = ''; view = 'hidden'; draw(); X.showPanel('M'); };
  fee = K.feeLine($('#tfee'), { id: 'tfr', chain: L.chain, changed: () => price() });
  const list = $('#mlist');
  if (L.ready()) draw(); else L.own($('#own'));   // sofort, was der Tab schon weiss; das Neue kommt still dazu (E19)
  if (focus) $('#tx').focus();
  try { await tick(); } catch (e) { if (list.isConnected && !L?.ready()) { X.putHtml(list, `<p class="msg wait">${X.esc(e.message)}</p>`); X.putHtml($('#convs'), ''); } return; }
  if (focus && list.isConnected && document.activeElement === document.body) $('#tx')?.focus();
}
/** Ein Gespraech zeigen, von wo auch immer; `text` steht dann schon im Schreibfeld */
export function open(peer, text = '') {
  if (peer !== conv) away = true;
  conv = peer; view = ''; mark = ''; guest = null;
  if (text) talks.set(peer, text);
  document.querySelectorAll('#toasts [data-talk]').forEach((t) => { if (t.dataset.talk === peer) t.remove(); });
  if ($('#mlist')) { X.showPanel('M'); draw(); settle(); $('#tx')?.focus(); } else { want = 'M'; location.hash = 'msgs'; }
}
/** Die Karte zu diesem Gespraech zeigen (Links auf eine Person): am Handy das rechte Panel */
export function openCard(peer) {
  if (peer !== conv) away = true;
  conv = peer; view = ''; mark = ''; guest = null;
  if ($('#mlist')) { draw(); X.showPanel('R'); } else { want = 'R'; location.hash = 'msgs'; }
}
/** Rechts die Karte dieser Person aus der offenen Gruppe, mit einem Weg zurueck (E8) */
export function meet(p) { guest = p; if ($('#peer')) { draw(); X.showPanel('R'); } }

export function draw() {
  if (!$('#mlist') || !L?.ready()) return;
  const got = seenRows(), { rows } = got;
  if (isGroup(conv) && !rows.some((r) => r.peer === conv)) conv = '';   // ausgetreten oder ausgeblendet
  read(rows);
  drawList(got);
  drawChat(rows);
  side(rows);
  const all = new Set(rows.map((r) => r.peer)), news = rows.filter(isNew).length;
  X.stats([['Conversations', String(all.size), ''], ['Unread', String(news), ''], ['Messenger', L.state(), '']]);
}

// ------------------------------------------------------------------ Links: die Gespraeche, oder was die Suche findet
const when = (r, brief) => (r.h === Infinity && r.in ? 'just now' : r.t ? K.clock(r.t, brief) : r.h && r.h !== Infinity ? `block ${r.h.toLocaleString('en-US')}` : 'just now');
const item = (k, on, fresh, name, sub, tag) => `<button type="button" class="li conv${on ? ' on' : ''}${fresh ? ' new' : ''}" data-k="${X.esc(k)}"><span><b>${X.esc(name)}</b><span class="muted small">${X.esc(sub)}</span></span>${tag ? `<span class="tag">${X.esc(tag)}</span>` : ''}</button>`;
function drawList({ rows, ask }) {
  const cv = $('#convs'), q = query.trim();
  if (!cv) return;
  const n = hiddenOnes().length, hb = $('#hids');
  hb.textContent = `Hidden people (${n})`; hb.classList.toggle('hidden', !n && view !== 'hidden');
  if ($('#newg')) $('#newg').disabled = !!L.why();
  L.rest?.($('#rest'));
  if (q.length > 1) { X.putHtml($('#invs'), ''); return drawHits(cv, q, rows); }
  const by = new Map();
  if (conv && !rows.some((r) => r.peer === conv)) by.set(conv, { last: null, n: 0 });   // gerade erst angefangen
  for (const r of rows) { const c = by.get(r.peer) || { last: r, n: 0 }; c.n += isNew(r) ? 1 : 0; by.set(r.peer, c); }
  for (const p of talks.keys()) if (p && !by.has(p)) by.set(p, { last: null, n: 0 });
  if (X.putHtml(cv, by.size ? `<div class="list convs" data-keys>${item('', !conv && !view, false, 'Inbox', 'all messages, newest first', '')}${[...by].map(([p, c]) => {
    const r = c.last, d = talks.get(p), mine = r && !r.in && (!r.kind || r.kind === 'line');
    return item(p, p === conv && !view, c.n && p !== conv, L.label(p, r?.at), d && p !== conv ? `Draft: ${cut(flat(d), 40)}` : r ? `${mine ? 'You: ' : from(r)}${cut(said(r), 46)}` : 'nothing written yet', r ? `${c.n && p !== conv ? `${c.n} new · ` : ''}${when(r, true)}` : '');
  }).join('')}</div>` : `<div class="empty"><p class="muted">No conversations yet.</p><p class="muted small">${X.esc(L.hint)}</p></div>`)) cv.querySelectorAll('.conv').forEach((b) => { b.onclick = () => pickConv(b.dataset.k); });
  if (X.putHtml($('#invs'), ask.map((g) => `<p class="inv small"><b>${X.esc(L.label(g.by.key, g.by.from))}</b> invited you to the group “${X.esc(g.name)}”. <button type="button" class="link" data-yes="${X.esc(g.peer)}">Show</button> · <button type="button" class="link" data-no="${X.esc(g.peer)}">Hide</button></p>`).join(''))) {
    $('#invs').querySelectorAll('[data-yes]').forEach((b) => { b.onclick = () => { K.marks.set('ok', key(b.dataset.yes), 1); open(b.dataset.yes); }; });
    $('#invs').querySelectorAll('[data-no]').forEach((b) => { b.onclick = () => hide(b.dataset.no, L.label(b.dataset.no)); });
  }
}
function pickConv(p) {
  if (!p) { conv = view = mark = ''; X.showPanel('M'); draw(); return; }
  open(p);
}
function clearSearch() { query = ''; if ($('#cq')) $('#cq').value = ''; drawList(seenRows()); }
/** Leute und Texte aus dem, was der Browser schon hat; ein ganzer Name laesst sich immer tippen (E7, E23) */
function drawHits(cv, q, rows) {
  const grouping = view === 'group', low = q.toLowerCase(), people = L.find(low.replace(/^@/, '')).filter((p) => !hidden(p.address) && !hidden(p.peer) && !(grouping && isGroup(p.peer))), name = L.name(q);
  const texts = grouping ? [] : rows.filter((r) => (!r.kind || r.kind === 'line') && r.text.toLowerCase().includes(low)).slice(0, 30);
  const part = (t) => { const s = flat(t), i = s.toLowerCase().indexOf(low.replace(/\s+/g, ' ')), a = Math.max(0, i - 24); return i < 0 ? X.esc(cut(s, 60)) : `${a ? '…' : ''}${X.esc(s.slice(a, i))}<b>${X.esc(s.slice(i, i + low.length))}</b>${X.esc(cut(s.slice(i + low.length), 40))}`; };
  const whole = name && !people.some((p) => (p.full || p.name).toLowerCase() === name);
  X.putHtml(cv, `<div class="list convs">${people.length || whole ? '<p class="muted small sect">People</p>' : ''}${people.slice(0, 12).map((p) => `<button type="button" class="li conv hit" data-p="${X.esc(p.peer)}"><span><b>${X.esc(p.name)}</b><span class="muted small">${X.esc(p.sub)}</span></span>${grouping ? '<span class="tag">add</span>' : ''}</button>`).join('')}${people.length > 12 ? `<p class="muted small">${people.length - 12} more – keep typing.</p>` : ''}
    ${whole ? `<button type="button" class="li conv hit" data-full="${X.esc(name)}"><span><b>${X.esc(name)}</b><span class="muted small">${grouping ? 'add this person' : 'write to this person'}</span></span></button>` : ''}
    ${texts.length ? '<p class="muted small sect">Messages</p>' : ''}${texts.map((r) => `<button type="button" class="li conv hit" data-m="${X.esc(r.id)}" data-p="${X.esc(r.peer)}"><span><b>${X.esc(L.label(r.peer, r.at))}</b><span class="muted small">${r.in ? X.esc(from(r)) : 'You: '}${part(r.text)}</span></span><span class="tag">${X.esc(when(r, true))}</span></button>`).join('')}</div>
    ${people.length || whole || texts.length ? '' : `<p class="muted small">Nothing found for “${X.esc(q)}”. ${X.esc(L.hint)}</p>`}<p class="msg small" id="cqm" aria-live="polite"></p>`);
  cv.querySelectorAll('.hit').forEach((b) => {
    b.onclick = async () => {
      const { full, m, p } = b.dataset;
      if (m) { open(p); mark = m; draw(); return; }
      let peer = p;
      if (full) {
        const out = $('#cqm');
        out.className = 'msg wait small'; out.textContent = `Looking up ${full} …`;
        let r;
        try { r = await L.full(full); } catch (e) { r = { why: e.message }; }
        if (!out.isConnected || query.trim() !== q) return;
        if (r.why) { out.className = 'msg err small'; out.textContent = r.why; return; }
        peer = r.peer;
      }
      clearSearch();
      if (grouping) { L.pick(peer); X.showPanel('M'); } else open(peer);
    };
  });
}

// ------------------------------------------------------------------ Mitte: das Gespraech, das Schreibfeld
const typeOf = (f) => (f.bytes?.length ? K.picType(f.bytes) : '');
function fileHtml(r) {
  const f = r.file, about = `${f.name} · ${K.bytes(f.size)}`, src = pics.get(r.id);
  return src ? `<img class="mpic" src="${src}" alt="${X.esc(f.name)}">` : `<p class="small mfile">${typeOf(f) ? `<button type="button" class="link" data-pic="${X.esc(r.id)}">Show picture</button> ` : ''}<span class="muted">${X.esc(about)}</span></p>`;
}
const block = (r) => (r.h === Infinity ? '' : r.h ? `Block ${K.fmt(r.h)}` : 'sent from this browser');
function rowHtml(r, chat) {
  const act = r.kind && r.kind !== 'line', head = chat ? (isGroup(r.peer) && r.in && !act ? `<div class="mh"><button type="button" class="link who" data-w="${X.esc(r.who)}" data-at="${X.esc(r.at || '')}"><b>${X.esc(L.label(r.who, r.at))}</b></button></div>` : '')
    : `<div class="mh"><b>${X.esc(isGroup(r.peer) ? `${r.in ? `${L.label(r.who, r.at)} in ` : 'to the group '}${L.label(r.peer)}` : `${r.in ? 'from' : 'to'} ${L.label(r.peer, r.at)}${r.in && r.to ? ` to ${r.to}` : ''}`)}</b></div>`;
  const text = act ? `<i>${X.esc(`${r.in ? L.label(r.who, r.at) : 'You'} ${r.text}`)}</i>` : X.esc(chat ? r.text : cut(r.text, 240));
  return `<div class="m ${r.in ? 'in' : 'out'}${act ? ' mact' : ''}${!chat && isNew(r) ? ' mnews' : ''}" data-id="${X.esc(r.id)}">${head}<div class="mt">${text}${r.file ? fileHtml(r) : ''}</div>
    <div class="mw"><span title="${X.esc(block(r))}">${X.esc(when(r))}${r.h === Infinity ? ' · waiting for the block' : ''}</span>${chat ? '' : ` · <button type="button" class="link op" data-w="${X.esc(r.peer)}">${r.in && !isGroup(r.peer) ? 'Reply' : 'Open'}</button>`}</div></div>`;
}
function drawChat(rows) {
  const el = $('#mlist'), form = $('#mform'), chat = !!conv && !view, last = rows.find((r) => r.peer === conv);
  const top = view === 'group' ? 'New group' : view === 'hidden' ? 'Hidden people' : chat ? L.label(conv, last?.at) : 'Inbox';
  X.putHtml($('#chath'), chat && top.endsWith('…') ? `<span class="asis">${X.esc(top)}</span>` : X.esc(top));   // eine gekuerzte Adresse behaelt ihre Schreibweise
  el.classList.toggle('hidden', !!view);
  if (view === 'group') { if (!$('#gform')) L.make(form); } else if (view === 'hidden') hiddenList(form); else if (form.firstChild) { form.replaceChildren(); form._html = ''; }
  composer(chat, last);
  if (view) return;
  // ein neues Gespraech beginnt unten; wer weiter oben liest, bleibt dort (LW3)
  const { M: pane } = X.P, other = el.dataset.at !== conv, down = chat && (other || pane.scrollHeight - pane.scrollTop - pane.clientHeight < 80);
  el.dataset.at = conv;
  el.classList.toggle('thread', chat);
  const show = chat ? rows.filter((r) => r.peer === conv).reverse() : rows;
  const html = !show.length ? `<div class="empty"><p>${chat ? 'Nothing written yet.' : 'No messages yet.'}</p><p class="muted">${X.esc(chat ? `Write the first message to ${L.label(conv)} below.` : L.hint)}</p></div>`
    : show.map((r) => `${chat && r.id === line ? '<div class="mnew" role="separator"><span>new</span></div>' : ''}${rowHtml(r, chat)}`).join('');
  if (X.putHtml(el, html)) {
    el.querySelectorAll('.op').forEach((b) => { b.onclick = () => open(b.dataset.w); });
    el.querySelectorAll('.who').forEach((b) => { b.onclick = () => X.person(L.who(b.dataset.w, b.dataset.at)); });
    el.querySelectorAll('[data-pic]').forEach((b) => { b.onclick = async () => { const f = show.find((r) => r.id === b.dataset.pic)?.file; if (f) { pics.set(b.dataset.pic, await K.dataUrl(f.bytes, typeOf(f))); draw(); } }; });
  }
  if (mark) {
    const m = [...el.children].find((x) => x.dataset.id === mark);
    mark = '';
    if (m) { m.classList.add('found'); requestAnimationFrame(() => m.scrollIntoView({ block: 'center' })); return; }
  }
  const first = other && line && el.querySelector('.mnew');
  if (first) requestAnimationFrame(() => { pane.scrollTop = pane.scrollHeight; if (first.getBoundingClientRect().top < pane.getBoundingClientRect().top) first.scrollIntoView({ block: 'start' }); });
  else if (down) requestAnimationFrame(() => { pane.scrollTop = pane.scrollHeight; });
  else if (other) pane.scrollTop = 0;
}
/** Wem man hier schreiben kann, bekommt das Feld, sonst steht dort der Grund (PAE4) */
function composer(chat, last) {
  const box = $('#msgbox'), tx = $('#tx'), no = chat ? (isGroup(conv) ? '' : L.who(conv, last?.at)?.no) || '' : '', why = no || L.why();
  box.classList.toggle('hidden', !chat);
  $('#cwrite').classList.toggle('hidden', !!no);
  X.putHtml($('#needs'), K.way(why)); $('#needs').classList.toggle('hidden', !why);
  if (!sending) $('#snd').disabled = !!why;
  if (!chat || tx.dataset.at === conv) return;
  tx.dataset.at = conv; tx.value = talks.get(conv) || '';
  if (!box.querySelector('.ask')) X.msg(box, '', 'muted');   // der Satz von eben gehoerte zu einem anderen Gespraech
  typed();
}
function typed() {
  const n = $('#tx').value.length, c = $('#tcount');
  c.classList.toggle('hidden', n < NEAR);
  if (n >= NEAR) c.textContent = n >= MOST ? `${K.fmt(MOST)} characters – that is the most in one message.` : `${K.fmt(n)} of ${K.fmt(MOST)} characters`;
  price();
}
/** Was diese Nachricht gerade kosten wuerde, gebaut und gemessen, kurz nach dem letzten Tastendruck */
function price() {
  const n = ++priceN, at = conv, t = $('#tx')?.value.trim() || '';
  clearTimeout(priceT);
  if (!t || !at || !fee) { fee?.quote(''); return; }
  priceT = setTimeout(async () => {
    const ok = () => n === priceN && fee && !sending;
    let q = null;
    try { q = await L.quote(at, t, fee.rate()); } catch { /* beim Senden steht der Grund da */ }
    if (ok()) fee.quote(q ? `${q.about ? 'about ' : ''}${X.pep(q.fee)} ${L.unit}` : '');
  }, 700);
}
/** Eine Karte nur bei der ersten Nachricht an jemanden, wenn der Text geteilt werden muss oder bei einer sehr hohen Gebuehr (E11): der Anschluss
 *  fragt von sich aus, wenn etwas dazukommt (Messenger einschalten, kein eigener Name) */
async function send() {
  const box = $('#msgbox'), at = conv, tx = $('#tx'), text = tx.value.trim();
  if (sending || !at || tx.dataset.at !== at) return;
  if (!text) { X.msg(box, 'Please write a message.'); tx.focus(); return; }
  let f;
  try { f = { rate: fee.rate(), level: fee.level(), own: !!fee.own() }; } catch (e) { X.msg(box, e.message); return; }
  const first = !L.rows().some((r) => !r.in && r.peer === at && (!r.kind || r.kind === 'line'));
  sending = true; $('#snd').disabled = true; X.setBusy(true);
  try {
    if (!await L.send(box, at, text, { fee: f, ask: first || (!!f.level && f.rate > STEEP * f.level.min) })) return;
    // dieser Entwurf ist fertig; wer inzwischen woanders schreibt, behaelt dort seinen Text
    talks.delete(at); line = '';
    if (tx.isConnected && tx.dataset.at === at) { tx.value = ''; typed(); X.msg(box, '', 'muted'); }
    if (!$('#mlist') || conv !== at) X.toast(`Sent to ${L.label(at)}.`);
  } catch (e) { if (box.isConnected && conv === at) X.msg(box, e.message); else X.toast(e.message, 'err'); } finally {
    sending = false; X.setBusy(false);
    draw();
  }
}

// ------------------------------------------------------------------ Rechts: die Person oder die Gruppe; Mitte: die Ausgeblendeten
function side(rows) {
  const el = $('#peer'), last = rows.find((r) => r.peer === conv && r.in) || rows.find((r) => r.peer === conv);
  if (view || !conv) { if (el.firstChild) { el.replaceChildren(); el._html = ''; } } else if (isGroup(conv) && guest) X.card(el, guest, 'group', () => { guest = null; draw(); });
  else if (isGroup(conv)) L.group(el, conv); else X.card(el, L.who(conv, last?.at), 'msgs');
  L.own($('#own'), !!conv && !view);
}
function hiddenList(el) {
  const l = hiddenOnes();
  if (!X.putHtml(el, `${l.length ? `<div class="list">${l.map((x) => `<div class="li"><span>${isGroup(x.what) ? 'Group ' : ''}<b>${X.esc(x.name || x.what)}</b><span class="muted small"> · since ${X.esc(K.clock(x.t, true))}</span></span><button type="button" class="alt sm" data-back="${X.esc(x.what)}">Show again</button></div>`).join('')}</div>` : '<p class="muted">Nobody is hidden.</p>'}
    <p class="muted small">You do not see their messages, notices, invitations and calls. They are not told, and it is only remembered in this browser. Money from them still shows in your activity.</p><div class="row"><button type="button" class="alt" id="hback">Back</button></div>`)) return;
  el.querySelectorAll('[data-back]').forEach((b) => { b.onclick = () => hide(b.dataset.back, '', false); });
  $('#hback').onclick = () => { view = ''; draw(); };
}
/** Die neue Gruppe ist angelegt, oder jemand hat es sich anders ueberlegt */
export function made(peer) { view = ''; if (peer) open(peer); else draw(); }
/** Eine neue Gruppe anfangen, diese Person ist schon dabei (ihre Karte, person.js) */
export function startGroup(peer) {
  conv = mark = ''; view = 'group'; L.pick(peer);
  if ($('#mlist')) { X.showPanel('M'); draw(); $('#gn')?.focus(); } else { want = 'M'; location.hash = 'msgs'; }
}
