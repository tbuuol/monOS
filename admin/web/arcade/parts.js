// Bausteine der Reiter MoonBrix, Ordinals und Omnilayer (Paket 6, Plan /state/log/website-plan-2026-12-26.md).
//
// In der Mitte steht, was man hat, als Kacheln oder Zeilen; rechts das Angeklickte mit seinen Knoepfen, alles schon ausgefuellt. Ist nichts
// angeklickt, steht dort "New …". Halb Ausgefuelltes bleibt je Stelle liegen (Entwurf, nur in diesem Tab). Jedes Formular hat denselben Fuss:
// eine Gebuehrenzeile mit der Summe des ganzen Vorhabens, einen Knopf und eine Karte (steps.js).
import * as T from './ordtx.js?v=5';
import * as MB from './moonbrix.js?v=10';
import * as K from './kit.js?v=6';
import * as PY from './pay.js?v=7';
import * as ST from './steps.js?v=4';

// Helfer aus app.js: {api, esc, msg, toast, panel, unlock, loadParams, chainParams, acct, mb, splitName, p2pkhScript, txLink, nameOf(Adresse) -> "Account 2"}
let X = null;
export function setup(x) { X = x; }
const e = (v) => X.esc(v), at = (el, s) => el.querySelector(s);
const cpOf = (net) => (X.chainParams()?.chains || []).find((c) => c.chain === net) || null;
/** Mengen und Zahlen zum Lesen */
export const fmt = (v, dec = 0) => K.fmt(MB.amount(v, dec));
export const short = PY.short;

// ------------------------------------------------------------------ Was wo ausgewaehlt und halb ausgefuellt ist
const spots = new Map();
/** Eine Stelle (Kette, Adresse, Reiter): {sel: das Angeklickte, act: sein offener Knopf, more: so viele sind zu sehen, d: Entwuerfe} */
export function spot(key) { if (!spots.has(key)) spots.set(key, { sel: '', act: '', more: 0, d: {} }); return spots.get(key); }
/** Der Entwurf eines Formulars; gehoert er zu einem anderen Ding (`of`), faengt er neu an */
export function draft(s, form, of = '') { const d = s.d[form]; return d && d.of === of ? d : (s.d[form] = { of }); }
export function forget() { spots.clear(); shown.clear(); folds.clear(); }

// ------------------------------------------------------------------ Der Rahmen eines Reiters
/** Oben die Unterreiter mit kleinen Zahlen, darunter je Unterreiter zwei Kaesten: `v` (Mitte) und `a` (rechts). Sie bleiben je Kette und Adresse stehen, samt
 *  Getipptem: wer zurueckkommt, sieht sofort den letzten Stand (LW3), und getauscht wird nur, was anders ist. `o`: {id: des Kastens der Unterreiter, subs:
 *  [[Kennung, Name]], fn(): je Kennung async (v, a, still) -> zeichnet ihn und gibt zurueck, womit man etwas darin auswaehlt (picks), key(Kennung): wozu das
 *  Gezeichnete gehoert, who(): wozu die Zahlen gehoeren, spot(Kennung), stand(): Promise auf etwas, das mit neuen Daten anders ist, ready(): die eigene Adresse
 *  steht fest, note(Kennung): HTML ueber dem Unterreiter} */
export function frame(o) {
  const panes = new Map();    // key -> {v, a, h: der Stand, aus dem es stammt (0: noch nie, -1: veraltet), go: etwas darin auswaehlen, again: nach dem ersten Laden gleich noch einmal}
  const counts = new Map();   // who -> {Kennung: wie viel dort liegt}, aus dem, was ohnehin gelesen wurde (LW16)
  const touch = matchMedia('(pointer: coarse)');
  let sub = o.subs[0][0], cur = null, asking = false, queued = false, flows = 0, newsT = 0, againT = 0, todo = null;   // todo {k, sel, change}: das soll beim naechsten Zeichnen ausgewaehlt sein
  const text = (k, t) => { const n = counts.get(o.who())?.[k]; return `${t}${n ? ` <small>${K.fmt(n)}</small>` : ''}`; };
  /** Darf der offene Unterreiter gerade neu gezeichnet werden? Nicht, solange dort etwas laeuft oder gefragt wird, und am Handy nicht, solange die Tastatur offen ist */
  const free = (c) => {
    if (flows || ST.working() || [c.view, c.act].some((x) => x.querySelector('.ask'))) return false;
    const f = document.activeElement;
    return !(touch.matches && /^(INPUT|TEXTAREA)$/.test(f?.tagName || '') && (c.view.contains(f) || c.act.contains(f)));
  };
  /** Antwortet die Box nicht, bleibt der letzte Stand stehen, und das steht da */
  const old = (c, why) => {
    let p = at(c.p.v, ':scope > .ostale');
    if (!why) return p?.remove();
    if (!p) { p = document.createElement('p'); p.className = 'msg wait small ostale'; c.p.v.prepend(p); }
    p.textContent = `${K.say(why)} This is the last state.`;
  };
  /** Der Takt der Seite: gibt es Neues, holt der offene Unterreiter seine Daten und tauscht nur, was anders ist. `now`: auch ohne Neues (etwas ging gerade hinaus) */
  const retry = () => { clearTimeout(againT); againT = setTimeout(() => tick(true), 1000); };
  async function tick(now = false) {
    const c = cur;
    if (!c || !c.view.isConnected || c.view.classList.contains('hidden')) return;
    if (asking) { queued ||= now; return; }
    if (!c.p.h || !free(c)) { if (now && c.p.h) { c.p.h = -1; retry(); } return; }   // sobald es wieder geht
    asking = true;
    try {
      const h = await o.stand();
      if (cur !== c) return;
      if (!now && (h == null || h === c.p.h)) { old(c, ''); return; }
      let pick = null;
      const got = await K.renew([c.p.v, c.p.a], async (v, a) => { pick = await c.fn(v, a, true); }, () => cur === c && free(c));
      if (got) { if (got[0] !== c.p.v) c.p.go = pick; [c.p.v, c.p.a] = got; c.p.h = h || -1; old(c, ''); } else { c.p.h = -1; if (now && cur === c) retry(); }
    } catch (err) { c.p.h = -1; if (cur === c) old(c, err.message); } finally {
      asking = false;
      if (queued) { queued = false; tick(true); }
    }
  }
  function draw(view, act) {
    if (!o.ready()) {
      cur = null; act.innerHTML = '';
      if (!X.acct()) { view.innerHTML = '<p class="muted">Unlock the page first: your address here comes from your keys.</p>'; return; }
      const k = o.who();   // entsperrt, nur die Kettenparameter fehlen noch: laden und dann zeichnen
      view.innerHTML = '<p class="muted">Loading …</p>';
      X.loadParams().then(() => { if (view.isConnected && !cur && o.who() === k && o.ready()) draw(view, act); }, (err) => { if (view.isConnected && !cur) view.innerHTML = `<p class="msg err" role="alert">${e(K.say(err.message))}</p>`; });
      return;
    }
    const want = todo;
    todo = null;
    if (want) { const s = o.spot(want.k); s.sel = s.asked = want.sel; s.act = ''; want.change?.(s); sub = want.k; }
    view.innerHTML = `<div class="chips" id="${o.id}">${o.subs.map(([k, t]) => `<button type="button" data-s="${k}" class="${k === sub ? 'on' : ''}" aria-pressed="${k === sub}">${text(k, t)}</button>`).join('')}</div>${o.note?.(sub) || ''}`;
    view.querySelectorAll('[data-s]').forEach((b) => { b.onclick = () => { sub = b.dataset.s; draw(view, act); }; });
    const fn = o.fn()[sub], key = o.key(sub), was = panes.get(key)?.h ? panes.get(key) : null, p = was || { v: document.createElement('div'), a: document.createElement('div'), h: 0, go: null };
    p.a.dataset.pane = '';
    panes.set(key, p);
    cur = { view, act, p, fn };
    view.append(p.v);
    act.replaceChildren(p.a);
    if (was) {
      // schon einmal gezeichnet: gleich auswaehlen. Was dort noch nicht steht, kann seither dazugekommen sein: erst nachsehen (lost)
      const s = want && o.spot(sub);
      if (s) { s.late = true; s.miss = false; p.go?.(want.sel); s.late = false; }
      const anew = !!(s?.miss || want?.change);   // auch ein anderer Filter oder Ordner ist erst nach dem Neuzeichnen zu sehen
      if (anew) p.h = -1;
      tick(anew);
      return;
    }
    p.v.innerHTML = '<p class="muted">Loading …</p>'; p.a.innerHTML = '';
    const h = o.stand().then((x) => x || -1, () => -1);
    // antwortet die Box nicht, steht das da, und der Takt versucht es wieder
    fn(p.v, p.a, false).then((pick) => { p.go = pick; return h; }, (err) => { p.v.innerHTML = `<p class="msg err" role="alert">${e(K.say(err.message))}</p>`; p.a.innerHTML = ''; return -1; })
      .then((x) => { K.remember(p.v); K.remember(p.a); p.h = x; if (p.again) { p.again = false; if (cur?.p === p) tick(true); } });
  }
  /** Diese Unterreiter haben etwas Neues: der offene gleich, die anderen, sobald man sie ansieht */
  function redraw(...subs) {
    panes.forEach((p, k) => { if (p.h && subs.some((s) => k.endsWith(` ${s}`))) p.h = -1; });
    if (subs.includes(sub)) setTimeout(() => tick(true));
  }
  return { tick, draw, redraw,
    /** Beim Abmelden: nichts von diesem Konto bleibt */
    forget() { panes.clear(); counts.clear(); cur = null; clearTimeout(newsT); clearTimeout(againT); },
    /** Ein Vorgang, der in einem Kasten dieses Reiters laeuft (Rueckfrage, Senden, Meldungen): solange zeichnet ihn niemand neu */
    async busy(f) { flows += 1; try { return await f(); } finally { flows -= 1; } },
    /** Der offene Unterreiter zeigt gleich etwas anderes (ein Ordner, mehr Zeilen); laedt er gerade zum ersten Mal, danach */
    again() { if (cur?.p.h) tick(true); else if (cur) cur.p.again = true; },
    /** In der Activity hat sich etwas getan: steht hier noch etwas als "unterwegs", neu nachsehen */
    news() { if (cur?.p.h && [cur.p.v, cur.p.a].some((x) => x.querySelector('.going, .msg.wait'))) { clearTimeout(newsT); newsT = setTimeout(() => tick(true), 1500); } },
    count(x) {
      counts.set(o.who(), { ...counts.get(o.who()), ...x });
      cur?.view.querySelectorAll(`#${o.id} [data-s]`).forEach((b) => { b.innerHTML = text(b.dataset.s, o.subs.find((y) => y[0] === b.dataset.s)[1]); });
    },
    /** Einen Unterreiter oeffnen und dort etwas auswaehlen ('': "New …"); `change` stellt vorher etwas ein */
    go(k, sel = '', change = null) {
      if (!cur) return;
      todo = { k, sel, change };
      draw(cur.view, cur.act);
      X.panel('R');
    },
    /** Von aussen: beim naechsten Zeichnen steht dieser Unterreiter offen, mit `sel` auch dieses Ding darin */
    choose(k, sel = null, change = null) { sub = k; todo = sel === null ? null : { k, sel, change }; } };
}
/** Genau dieses Ding war verlangt (go, choose: ein Knopf oder ein Link aus dem Explorer), aber hier ist nichts zu zeigen: dann steht das da und nicht
 *  "New …". -> false: niemand hat danach gefragt */
export function lost(a, s, k, title, text) {
  if (s.asked !== k) return false;
  s.miss = true;
  a.innerHTML = `${head(title)}<p class="${s.late ? 'muted' : 'msg wait'}">${s.late ? 'Loading …' : e(text)}</p>`;
  return true;
}

/** Mitte und rechts verbinden. Jedes `[data-pick]` in `v` waehlt sein Ding aus; `show(Kennung, Daten)` zeichnet es in `a` (false: das gibt es
 *  nicht mehr). '' ist "New …". `load(Kennung)`: was rechts dafuer noch gebraucht wird, null: nichts; beim Auffrischen ist es vorher da, beim Anklicken steht
 *  solange "Loading …". -> waehlen(Kennung, false: am Handy nicht umschalten), dazu .mark() fuer nachgeladene Zeilen */
export async function picks(v, a, s, show, load = null) {
  const got = new Map(), here = (k) => s.sel === k && a.isConnected;
  const mark = () => v.querySelectorAll('[data-pick]').forEach((x) => { const on = x.dataset.pick === s.sel; x.classList.toggle('on', on); x.setAttribute('aria-pressed', String(on)); });
  const draw = () => {
    const k = s.sel, late = load && k && !got.has(k) ? load(k) : null;
    if (late) {
      a.innerHTML = `${head('…')}<p class="muted">Loading …</p>`;
      // kann die Box gerade nicht antworten, steht das da, und es geht von selbst weiter
      const m = at(a, 'p'), mine = () => here(k) && m.isConnected;
      const wait = (l, n) => l.then((x) => { got.set(k, x); if (mine()) draw(); }, (err) => {
        if (!mine()) return;
        m.className = 'msg err'; m.setAttribute('role', 'alert'); m.textContent = K.say(err.message);
        if (n < 8 && K.later(err)) setTimeout(() => { if (mine()) wait(load(k), n + 1); }, 2000 * n);
      });
      wait(late, 1);
    } else if (show(k, got.get(k)) === false) { s.sel = s.act = ''; show(''); }
    mark();
    const b = at(a, '[data-back]');
    if (b) b.onclick = () => X.panel('M');
  };
  const go = (k, move = true) => { if (s.sel !== k) s.act = ''; s.sel = k; got.delete(k); draw(); K.remember(a); if (move) { X.panel('R'); a.closest('.scroll')?.scrollTo({ top: 0 }); } };
  const pick = (ev) => { const x = ev.target.closest('[data-pick]'), b = ev.target.closest('a, button, input, select'); return x && !(b && x.contains(b)) ? x : null; };
  v.onclick = (ev) => { const x = pick(ev); if (x) go(x.dataset.pick); };
  v.onkeydown = (ev) => { if ((ev.key === 'Enter' || ev.key === ' ') && ev.target.matches?.('[data-pick]')) { ev.preventDefault(); go(ev.target.dataset.pick); } };
  // beim Auffrischen (die neue Fassung ist noch verdeckt) bleibt dann der letzte Stand stehen, mit allem, was schon eingetippt ist
  if (load && s.sel) await load(s.sel)?.then((x) => got.set(s.sel, x), (err) => { if (a.classList.contains('hidden') && K.later(err)) throw err; });
  draw();
  return Object.assign(go, { mark });
}
const PICK = 'role="button" tabindex="0"';
/** Kopf rechts: zurueck (nur am Handy), wie das Ding heisst, klein dahinter `sub` */
export const head = (title, sub = '') => `<button type="button" class="link back" data-back>‹ Back</button><h2>${e(title)}${sub ? ` <span class="hx">${e(sub)}</span>` : ''}</h2>`;
/** Der kleine Pfeil in den Explorer (neuer Tab) */
export const arrow = (href, what = 'Open in the explorer') => `<a class="xa" href="${e(href)}" target="_blank" rel="noopener" title="${e(what)}" aria-label="${e(what)}">↗</a>`;
/** Ganz vorn: "+ New …" */
export const plus = (title, sub = '', tile = false) => `<div class="${tile ? 'tile' : 'pick'} new" data-pick="" ${PICK}><span class="plus" aria-hidden="true">+</span><span class="pw"><b>${e(title)}</b>${sub ? `<small>${e(sub)}</small>` : ''}</span></div>`;
/** Eine Zeile: `key` Kennung, `title`, `sub` klein darunter, `num` rechts, `note` klein unter der Zahl, `side` HTML (Pfeil, Knopf), `thumb` */
export const row = ({ key, title, sub = '', num = '', note = '', side = '', thumb = '', cls = '' }) => `<div class="pick${cls ? ` ${cls}` : ''}" data-pick="${e(key)}" ${PICK}>${thumb ? `<span class="tp" data-thumb="${e(thumb)}"></span>` : ''}<span class="pw"><b>${e(title)}</b>${sub ? `<small>${sub}</small>` : ''}</span>${num || note ? `<span class="pnum">${num ? `<b>${e(num)}</b>` : ''}${note ? `<small>${note}</small>` : ''}</span>` : ''}${side}</div>`;
export const tile = ({ key, title, sub = '', thumb = '' }) => `<div class="tile" data-pick="${e(key)}" ${PICK}><span class="tp" data-thumb="${e(thumb)}"></span><b>${e(title)}</b>${sub ? `<small>${sub}</small>` : ''}</div>`;
/** Eine leere Liste: ein Satz und, was man als Erstes tun kann (LW17). `k`: data-do des Knopfs */
export const empty = (text, button = '', k = '') => `<div class="empty"><p>${e(text)}</p>${button ? `<div class="row"><button type="button" class="alt sm" data-do="${e(k)}">${e(button)}</button></div>` : ''}</div>`;
/** Etwas Neues, das noch auf seinen Block wartet: als Zeile oder Kachel, ohne Knopf */
export const coming = (title, { tile = false, thumb = '', note = 'sending …' } = {}) => (tile ? `<div class="tile going"><span class="tp" data-thumb="${e(thumb)}"></span><b>${e(title)}</b><small>${e(note)}</small></div>` : `<div class="pick going">${thumb ? `<span class="tp" data-thumb="${e(thumb)}"></span>` : ''}<span class="pw"><b>${e(title)}</b><small>${e(note)}</small></span></div>`);
/** Was mit einem Ding gerade geschieht (activity.js fate) als Satz: unterwegs, oder in welchem Block es ankam */
export function fateLine(net, f, what = '') {
  if (!f) return '';
  if (f.busy) return `<p class="msg wait small" data-fact>${e(f.text || what)} – on its way, ${e(K.nextBlock(net))}.</p>`;
  const u = X.txLink(net, f.txid);
  return `<p class="msg ok" data-fact>${e(what || f.text)}${f.to ? ` arrived at ${e(f.to)}` : ' is done'}${f.height ? ` in block ${e(K.fmt(f.height))}` : ''}.${u ? ` <a href="${e(u)}" target="_blank" rel="noopener">Look at it</a>` : ''}</p>`;
}
/** Das Angeklickte ist nicht mehr da: ging es eben hinaus, steht das noch einmal da. -> false: es gibt nichts zu sagen */
export function gone(a, net, f, title) {
  if (!f?.goes || Date.now() - f.at > 864e5) return false;
  a.innerHTML = `${head(title)}${fateLine(net, f, title)}`;
  return true;
}
/** Knoepfe `[data-do]` verdrahten */
export const does = (el, map) => el.querySelectorAll('[data-do]').forEach((b) => { const f = map[b.dataset.do]; if (f) b.onclick = () => f(b); });
/** "More" unter einer Liste, die schon da ist: `s.more` waechst um `n` */
export function more(el, s, n, draw) { const b = at(el, '[data-more]'); if (b) b.onclick = () => { s.more = (s.more || 0) + n; draw(); }; }
export const MORE = '<div class="row"><button type="button" class="link" data-more>Show more</button></div>';
/** Chips zum Filtern: [[Kennung, Text]]; `on` ist gewaehlt */
const wide = new Set();   // wo schon alle zu sehen sein sollen
/** `key`: es koennen sehr viele sein, dann stehen erst einmal acht da und der gewaehlte */
export const chips = (list, on, key = '') => {
  const out = (k, i) => key && list.length > 10 && !wide.has(key) && i > 7 && k !== on, n = list.filter(([k], i) => out(k, i)).length;
  return `<div class="chips"${key ? ` data-many="${e(key)}"` : ''}>${list.map(([k, t], i) => `<button type="button" data-chip="${e(k)}"${out(k, i) ? ' class="hidden"' : k === on ? ' class="on"' : ''} aria-pressed="${k === on}">${e(t)}</button>`).join('')}${n ? `<button type="button" data-rest>+${n} more</button>` : ''}</div>`;
};
export const onChip = (el, f) => {
  el.querySelectorAll('[data-chip]').forEach((b) => { b.onclick = () => f(b.dataset.chip); });
  el.querySelectorAll('[data-rest]').forEach((b) => { b.onclick = () => { const p = b.parentElement; wide.add(p.dataset.many); b.remove(); p.querySelectorAll('.hidden').forEach((x) => x.classList.remove('hidden')); }; });
};

/** Die Knoepfe eines Dings: der gewaehlte ist gefuellt, darunter steht sein Formular; gibt es nur eines, steht es gleich da. Ist das Gewaehlte eben
 *  erledigt und deshalb nicht mehr dabei, schiebt sich kein anderes Formular an seine Stelle. `list`: [{k, t, draw(el)} oder {k, t, run()}: tut es gleich; `main`: der wichtigste, solange kein Formular offen ist].
 *  `calm`: ein Formular steht erst da, wenn man seinen Knopf anklickt (Seltenes, das man nicht zuruecknehmen kann) */
export function deeds(el, s, list, calm = false) {
  const l = list.filter(Boolean), forms = l.filter((x) => x.draw), now = () => (s.act ? forms.find((x) => x.k === s.act) : calm ? null : forms[0]);
  el.innerHTML = `${l.length === 1 && !calm && now() ? '' : `<div class="deeds">${l.map((x) => `<button type="button" data-deed="${e(x.k)}">${e(x.t)}</button>`).join('')}</div>`}<div class="deed"></div>`;
  const body = at(el, '.deed'), show = () => {
    const cur = now();
    if (cur) s.act = cur.k;
    el.querySelectorAll('[data-deed]').forEach((b) => { const on = b.dataset.deed === cur?.k; b.classList.toggle('alt', !on && !(!cur && l.find((y) => y.k === b.dataset.deed).main)); b.setAttribute('aria-pressed', String(on)); });
    body.replaceChildren();
    cur?.draw(body);
    K.remember(body);
  };
  el.querySelectorAll('[data-deed]').forEach((b) => { b.onclick = () => { const x = l.find((y) => y.k === b.dataset.deed); if (x.run) return x.run(); s.act = x.k; show(); }; });
  if (l.length) show(); else el.innerHTML = '';
}
/** Zusaetzliches, zugeklappt */
export const extra = (html, open = false, title = 'More options') => `<details class="moreopt"${open ? ' open' : ''}><summary>${e(title)}</summary><div>${html}</div></details>`;
const folds = new Map();   // Kennung -> was unter "Details" zuletzt stand
/** "Details" in `el`: geholt wird erst beim Aufklappen, `load()` -> HTML; `ready(Kasten)` verdrahtet es. Beim Auffrischen steht bis dahin der letzte Stand
 *  da, und getauscht wird nur, was anders ist. `s.open` merkt sich, ob es offen ist, `key`: wozu es gehoert */
export function fold(el, s, key, load, ready = null) {
  el.innerHTML = extra('<div class="more"></div>', !!s.open, 'Details');
  const det = at(el, '.moreopt'), box = at(det, '.more'), put = (t) => { box.innerHTML = t; ready?.(box); };
  const show = async () => {
    const had = folds.get(key);
    if (had == null) box.innerHTML = '<p class="muted">Loading …</p>'; else put(had);
    try {
      const t = await load();
      if (folds.size > 300) folds.clear();
      folds.set(key, t);
      if (t !== had && box.isConnected && !at(box, '.ask')) put(t);
    } catch (err) { if (had == null) box.innerHTML = `<p class="msg err" role="alert">${e(K.say(err.message))}</p>`; }
  };
  det.ontoggle = () => { s.open = det.open; if (det.open && !box.firstChild) show(); };
  if (s.open) show();
}

// ------------------------------------------------------------------ Felder
const enter = (input, f) => { if (f) input.onkeydown = (ev) => { if (ev.key === 'Enter' && !ev.isComposing) { ev.preventDefault(); f(); } }; };
/** Ein Textfeld mit Pruefung beim Tippen. `o`: {id, label, d, f: Name im Entwurf, hint, unit: steht dahinter, rows: so viele Zeilen (sonst eine), attrs, note, lower/upper: so wird es gelesen,
 *  empty: Satz, wenn nichts dasteht (ohne ihn darf es leer sein), check(Wert) -> '' (gut), Satz (schlecht) oder {ok: Satz} (gut); darf dauern, changed, next}
 *  -> {input, value(), good(still): Promise auf den Wert oder ein Fehler, set(v), look()} */
export function field(el, o) {
  const f = o.f || o.id;
  el.innerHTML = `${o.label ? `<label for="${o.id}">${e(o.label)}</label>` : ''}${o.rows ? `<textarea id="${o.id}" rows="${o.rows}" placeholder="${e(o.hint || '')}" ${o.attrs || ''}></textarea>` : `<div class="inrow"><input id="${o.id}" autocomplete="off" autocapitalize="none" spellcheck="false" enterkeyhint="next" placeholder="${e(o.hint || '')}" ${o.attrs || ''}>${o.unit || ''}</div>`}<p class="msg small" id="${o.id}m" aria-live="polite" data-still></p>${o.note ? `<p class="muted small">${o.note}</p>` : ''}`;
  const input = at(el, 'input, textarea'), m = at(el, '.msg');
  let turn = 0, run = Promise.resolve(null), wake = null;
  const value = () => { const t = input.value.trim(); return o.lower ? t.toLowerCase() : o.upper ? t.toUpperCase() : t; };
  const tell = (r) => { const bad = typeof r === 'string' && r; m.className = `msg small ${bad ? 'err' : 'ok'}`; m.textContent = bad || r?.ok || ''; };
  /** null: noch nicht geprueft; '' oder {ok}: gut; ein Satz: schlecht */
  function look(wait = 350) {
    const n = ++turn, v = value();
    wake?.();
    if (!v || !o.check) { tell(''); run = Promise.resolve(''); return; }
    run = new Promise((ok) => { wake = ok; setTimeout(ok, wait); }).then(() => (n === turn ? o.check(v) : null)).catch((err) => err.message)
      .then((r) => { if (n === turn && input.isConnected) { tell(r); o.checked?.(v, r); } return r; });
  }
  input.value = o.d[f] || '';
  input.oninput = () => { o.d[f] = input.value; look(); o.changed?.(); };
  if (!o.rows) enter(input, o.next);
  if (input.value) look(0);
  return { input, value, set(v) { K.put(input, v); }, look,
    /** `still`: niemand hat gedrueckt, also nichts sagen und nirgends hinspringen */
    async good(still = false) {
      const no = (t) => { if (!still) input.focus(); throw Object.assign(new Error(t), { told: true }); };
      if (!value()) { if (!o.empty) return ''; if (!still) tell(o.empty); no(o.empty); }
      if (o.check && !still) look(0);   // frisch: inzwischen kann es vergeben sein
      let r;
      for (let w; w !== run;) { w = run; r = await w; }
      if (typeof r === 'string' && r) no(r);
      return value();
    } };
}
/** Eine Menge; darunter "of 884 · All". `o`: {id, label, unit, have: BigInt in der kleinsten Einheit oder null, dec, d, f, changed, next, hint, units: Text -> BigInt, wenn die
 *  Mengen groesser sein koennen als bei MoonBrix}
 *  -> {input, value(): BigInt oder ein Fehler, all(): ist es alles} */
export function amount(el, o) {
  const f = o.f || 'amount', dec = o.dec || 0, have = o.have ?? null, u = o.unit ? ` ${o.unit}` : '';
  el.innerHTML = `<label for="${o.id}">${e(o.label || 'Amount')}</label><div class="inrow"><input id="${o.id}" inputmode="decimal" autocomplete="off" enterkeyhint="next" placeholder="${e(o.hint || '')}"></div><p class="muted small amof" data-still></p>`;
  const input = at(el, 'input'), p = at(el, '.amof'), read = () => (o.units || ((t) => MB.units(t, dec)))(K.read(input));
  const value = () => {
    const v = read();
    if (have !== null && v > have) throw new Error(`More than you have: ${fmt(have, dec)}${u}.`);
    return v;
  };
  const line = () => {
    let over = false;
    if (have !== null) try { over = !!input.value.trim() && read() > have; } catch { /* das sagt der Knopf */ }
    p.innerHTML = have === null ? '' : `${over ? 'More than you have:' : 'of'} ${e(fmt(have, dec))}${e(u)}${have > 0n ? ' · <button type="button" class="link">All</button>' : ''}`;
    p.classList.toggle('bad', over); p.classList.toggle('muted', !over);
    const b = at(p, 'button');
    if (b) b.onclick = () => K.put(input, MB.amount(have, dec));
  };
  input.value = o.d[f] || '';
  input.oninput = () => { o.d[f] = input.value; line(); o.changed?.(); };
  enter(input, o.next);
  K.numLine(input, o.unit || '', { quiet: have !== null });
  line();
  return { input, value, all: () => { try { return have !== null && value() === have; } catch { return false; } } };
}

/** "Also the next ones": eine lueckenlose Reihe von NFTs ab diesem. `o`: {from, max: bis dahin reicht sie, say: der Satz darunter (HTML)} -> {value(): ihre letzte Nummer} */
export function series(el, d, { from, max, say }, changed) {
  const draw = () => {
    if (max <= from) { el.innerHTML = ''; return; }
    if (d.last == null) { el.innerHTML = '<p class="small"><button type="button" class="link">Also the next ones</button></p>'; at(el, 'button').onclick = () => { d.last = String(max); draw(); changed(); }; return; }
    el.innerHTML = `<label for="serl">From ${e(from)} up to number</label><div class="inrow"><input id="serl" type="number" min="${from}" max="${max}" value="${e(d.last)}"><button type="button" class="link">Only this one</button></div><p class="muted small">${say}</p>`;
    at(el, 'input').oninput = (ev) => { d.last = ev.target.value; changed(); };
    at(el, 'button').onclick = () => { d.last = null; draw(); changed(); };
  };
  draw();
  return { value() { const n = d.last == null ? from : Number(d.last); if (!Number.isInteger(n) || n < from || n > max) throw new Error(`A number from ${from} to ${max}.`); return n; } };
}

// ------------------------------------------------------------------ Wer bekommt es
const typeOf = (c, addr) => { const s = T.scriptOf(c, addr); return s.startsWith('0014') && s.length === 44 ? 'native' : s.startsWith('a914') ? 'nested' : s.startsWith('76a914') ? 'legacy' : ''; };
const bad = (why) => ({ why, bad: true });
/** Eine Adresse dieser Kette, sonst der Satz dazu */
function plain(net, r, { types, only, fits, odd } = {}) {
  const f = r.fits.find((x) => x.chain === net && !x.mweb);
  if (!f) return bad(r.fits.some((x) => x.mweb) ? 'This is an MWEB address: only coins can go there.' : `This is a ${r.fits.map((x) => x.name).join(' or ')} address. Here it must be one on ${ST.nameOf(net)}.`);
  const type = typeOf(cpOf(net), f.addr), mine = X.nameOf(f.addr);
  if (net === 'kot' && type !== 'legacy') return bad('MoonBrix things can only be on Classic addresses of Kotia (they begin with K). On this one nobody could use them.');
  if (types && !types.includes(type)) return bad(only);
  return { address: f.addr, type, say: mine ? `Your ${mine} ✓` : `Valid ${ST.nameOf(net)} address ✓`, fine: true, ...(net !== 'kot' && fits && !fits.includes(type) ? { warn: odd(mine) } : {}) };
}
const LINK = / has not linked /;
// Je Reiter: was als Empfaenger geht -> {seek(net) -> pay.js find, fits(net, an wen): als Vorschlag, hint, type}
const WHO = {
  /** MoonBrix: ein Name meint den Besitzer auf DIESER Kette; gehoert er auf Kotia jemand anderem, steht das da (D15) */
  mb: {
    hint: 'name.tld or address', type: (net) => (net === 'kot' ? 'legacy' : 'native'), names: true, fits: ['native'],
    odd: (mine) => (mine ? `This is an address of your ${mine}, but not the Native SegWit one. MoonBrix things lie there: on this one you could not use them here.` : 'MoonBrix things usually lie on Native SegWit addresses. Make sure that the recipient can use them on this one.'),
    async name(net, name) {
      if (net === 'kot') { const g = await PY.lookup('kot', name); return g.address ? { address: g.address, name, say: `name on Kotia · ${short(g.address)}` } : bad(g.error || `${name} cannot be read right now.`); }
      const n = X.splitName(name), ip = await X.mb('mb_ip', [n.tld, n.who], net), at = ST.nameOf(net);
      if (!ip?.owner) return bad(`${name} does not exist on ${at}. Names belong to their chain.`);
      const home = await PY.lookup(net, name).catch(() => ({})), r = { address: ip.owner, name, on: at, say: `on ${at}: ${short(ip.owner)}` };
      if (home.address === ip.owner || (!home.address && !LINK.test(home.error || ''))) return r;
      return { ...r, warn: home.address ? `Here ${name} means its owner on ${at}. On Kotia the same name belongs to someone else.`
        : `${name} means its owner on ${at}. On Kotia this name has not linked that address, so it can belong to someone else.` };
    },
  },
  /** Ordinals: Besitzer auf Kotia mit seiner verknuepften Adresse, wie bei Coins; nur Native SegWit (Nutzer 2026-12-22, Abweichung 1 vom 28.12.) */
  ord: {
    hint: 'name.tld or address', type: () => 'native', names: true, types: ['native'], only: 'Inscriptions and runes go only to Native SegWit addresses.',
    async name(net, name) {
      const g = await PY.lookup(net, name);
      if (!g.address) return bad(LINK.test(g.error || '') ? `${name} has not linked a ${ST.nameOf(net)} address yet.` : g.error || `${name} cannot be read right now.`);
      if (typeOf(cpOf(net), g.address) !== 'native') return bad(`${name} is linked to an address that is not Native SegWit: inscriptions and runes go only there.`);
      const warn = await PY.twins(net, name).catch(() => '');   // auf dieser Kette gehoert derselbe Name jemand anderem
      return { address: g.address, name, on: 'Kotia', say: `name on Kotia · ${short(g.address)}`, ...(warn ? { warn } : {}) };
    },
  },
  /** Omnilayer: nur Nested und Legacy; Namen fuehren zu Native-Adressen, dort kaemen die Tokens nicht an */
  omni: { hint: 'Nested SegWit or Legacy address', type: (_, t) => t || 'nested', types: ['nested', 'legacy'], only: 'Omnilayer tokens cannot go to this kind of address. Ask for a Nested SegWit or Legacy address.' },
};
/** Das Empfaengerfeld eines Formulars (pay.js toField). `o`: {id, net, mode, type, self: Adresse, an die es nicht gehen kann, d, f, label, changed, next, picked}
 *  -> {input, target(), need(still): der gepruefte Empfaenger oder ein Fehler} */
export function to(el, o) {
  const w = WHO[o.mode], f = o.f || 'to', c = o.net;
  const seek = async (r) => {
    if (r.kind === 'bad') return bad(r.kind === 'bad' && w.names ? r.why.replace(', an @name or', ' or') : w.only || r.why);
    if (r.kind === 'tag') return bad(w.names ? '@names are for coins on ARCADE. Enter a name like anna.lwq or an address.' : w.only);
    const t = r.kind === 'addr' ? plain(c, r, w) : w.names ? await w.name(c, r.t.toLowerCase()) : bad('Omnilayer tokens cannot go to a name: names lead to Native SegWit addresses. Ask for a Nested SegWit or Legacy address.');
    return t.address && t.address === o.self ? bad('This is the address it already lies on.') : t;
  };
  const fits = (to) => { if (to === o.self) return false; if (X.splitName(to)) return !!w.names; if (to.startsWith('@')) return false; try { return c === 'kot' ? !!plain(c, PY.read(to)).address : !(w.types || w.fits) || (w.types || w.fits).includes(typeOf(cpOf(c), to)); } catch { return false; } };
  const t = PY.toField(el, { k: o.id, chain: c, type: w.type(c, o.type), label: o.label, hint: w.hint, value: o.d[f] || '', seek, fits, typed: (v) => { o.d[f] = v; }, changed: o.changed, next: o.next, picked: o.picked });
  return { ...t, target: () => (t.target()?.address ? t.target() : null), async need(still = false) {
    const no = () => Object.assign(new Error('Who gets it? Enter a name or an address.'), { told: true });
    if (still) { const x = t.target(); if (!x?.address) throw no(); return x; }
    if (t.target()?.name) t.check(0);   // der Name kann inzwischen woandershin fuehren
    const x = await t.found();
    if (!x?.address) { t.missing('Who gets it? Enter a name or an address.'); throw no(); }
    return x;
  } };
}
/** Wie der Empfaenger auf der Karte steht, und was die Activity ueber ihn weiss */
export const toLine = (t) => ['To', t.name ? `${t.name} (${t.address})` : t.address];
export const toWarn = (t) => (t.warn ? [t.warn] : []);
export const toLog = (t) => ({ to: t.name || t.address, name: t.name || X.nameOf(t.address) || '', addr: t.address });
export const toName = (t) => t?.name || (t?.address ? X.nameOf(t.address) || short(t.address) : '');
/** Sein Skript, so steht er in einem MoonBrix-Befehl */
export async function scriptOf(net, addr) { if (net === 'kot') return X.p2pkhScript(addr); await X.loadParams(); return T.scriptOf(cpOf(net), addr); }

// ------------------------------------------------------------------ Bild oder Datei waehlen
const KINDS = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif', webp: 'image/webp', avif: 'image/avif', svg: 'image/svg+xml', html: 'text/html', htm: 'text/html', txt: 'text/plain;charset=utf-8', md: 'text/markdown', json: 'application/json',
  js: 'text/javascript', css: 'text/css', csv: 'text/csv', pdf: 'application/pdf', mp3: 'audio/mpeg', ogg: 'audio/ogg', wav: 'audio/wav', m4a: 'audio/mp4', flac: 'audio/flac', mp4: 'video/mp4', webm: 'video/webm', wasm: 'application/wasm', glb: 'model/gltf-binary' };
export const size = (n) => (n < 1000 ? `${n} bytes` : n < 1e6 ? `${(n / 1000).toFixed(1).replace(/\.0$/, '')} KB` : `${(n / 1e6).toFixed(2).replace(/\.?0+$/, '')} MB`);
/** Eine gewaehlte Datei -> {name, mime, data} */
export async function readFile(f) { return { name: f.name, mime: f.type || KINDS[f.name.split('.').at(-1).toLowerCase()] || 'application/octet-stream', data: new Uint8Array(await f.arrayBuffer()) }; }
const kindOf = (mime) => { const m = String(mime || '').split(';')[0].trim().toLowerCase(); return /^image\//.test(m) ? 'image' : /^audio\//.test(m) ? 'audio' : /^video\//.test(m) ? 'video' : m === 'text/html' || m === 'application/xhtml+xml' ? 'html' : /^text\/|json$|javascript$|xml$/.test(m) ? 'text' : ''; };
const SIGN = { audio: '♪', video: '▶', html: '&lt;/&gt;', text: 'Aa', '': '▣' };
const dataUrl = (c) => `data:${String(c.mime).split(';')[0]};base64,${ST.b64(c.data)}`;

/** Einen Inhalt gross zeigen. `c`: {mime, name, size} und `data` (noch auf diesem Rechner) oder `url` (auf der Chain). Eine Seite laeuft im
 *  Sandkasten und erst auf "Show": jeder kann einem ein NFT schicken, das auf eine zeigt (D25) */
export async function view(el, c) {
  const kind = kindOf(c.mime), box = document.createElement('div');
  box.className = 'dbig';
  if (kind === 'image' && (c.url || c.data.length < 6e6)) {
    const x = document.createElement('img');
    x.className = 'dimg'; x.alt = c.name || ''; x.src = c.url || dataUrl(c);
    x.onerror = () => { box.innerHTML = '<p class="muted">This picture cannot be shown.</p>'; };
    box.append(x);
  } else if ((kind === 'audio' || kind === 'video') && c.url) {
    const x = document.createElement(kind);
    x.className = 'dimg'; x.controls = true; x.src = c.url;
    box.append(x);
  } else if (kind === 'html' && c.url) {
    box.innerHTML = '<p class="muted">This is a web page with its own program.</p><button type="button" class="alt">Show</button>';
    at(box, 'button').onclick = () => {   // eigener leerer Ursprung: die Seite sieht weder diese hier noch ihre Schluessel
      const f = document.createElement('iframe');
      f.className = 'mbframe'; f.setAttribute('sandbox', 'allow-scripts'); f.referrerPolicy = 'no-referrer'; f.src = c.url; f.title = c.name || 'HTML';
      box.replaceChildren(f);
    };
  } else if (kind === 'text' && (c.data || c.size <= 300000)) {
    const p = document.createElement('pre');
    p.className = 'dtext'; p.textContent = c.data ? new TextDecoder().decode(c.data.subarray(0, 20000)) : await (await fetch(c.url)).text();
    box.append(p);
  } else box.innerHTML = kind === 'html' ? '<p class="muted">A web page. Once it is on the chain it runs here in a closed window.</p>' : `<p class="muted">${e(c.mime || 'This file')} ${c.url ? 'cannot be shown here' : 'has no preview here'}.</p>`;
  el.replaceChildren(box);
}

const shown = new Map();   // Kette und Kennung -> HTML der kleinen Vorschau
let eye = null;
/** Bis zu drei Buchstaben fuer etwas ohne Bild: die Anfaenge der Woerter, bei einem Wort seine ersten zwei */
export const letters = (name) => { const w = String(name || '').match(/[\p{L}\p{N}]+/gu) || []; return w.length > 1 ? w.slice(0, 3).map((x) => [...x][0].toUpperCase()).join('') : [...(w[0] || '?')].slice(0, 2).join('').toUpperCase(); };
const small = (c) => (!c ? '' : c.letters ? `<span class="ts" aria-hidden="true">${e(c.letters)}</span>` : c.pic ? `<img alt="" loading="lazy" decoding="async" src="${e(c.pic)}">` : c.text ? `<span class="tt">${e(c.text.slice(0, 120))}</span>` : `<span class="ts" title="${e(c.mime || '')}">${SIGN[kindOf(c.mime)]}</span>`);
/** Die kleinen Bilder (`[data-thumb]`) fuellen, jedes erst, wenn es zu sehen ist. `load(Kennung)` -> {mime, pic: Adresse eines Bildes, text} oder null.
 *  `of`: wozu die Kennungen gehoeren (Kette, Reiter) */
export function thumbs(root, of, load) {
  eye ??= new IntersectionObserver((l) => l.forEach((x) => { if (x.isIntersecting) { eye.unobserve(x.target); x.target._load?.(); } }), { rootMargin: '200px' });
  root.querySelectorAll('[data-thumb]').forEach((x) => {
    const k = x.dataset.thumb, key = `${of} ${k}`;
    if (!k) return;
    if (shown.has(key)) { x.innerHTML = shown.get(key); return; }
    x._load = async () => {
      let c = null;
      try { c = await load(k); } catch { return; }   // beim naechsten Zeichnen noch einmal
      if (shown.size > 2000) shown.clear();
      shown.set(key, small(c)); x.innerHTML = shown.get(key);
    };
    eye.observe(x);
  });
}
/** Die Vorschau eines Dings hat sich geaendert (sein Bild wurde neu gesetzt) */
export const stale = (of, k) => shown.delete(`${of} ${k}`);

/** Auf `el` lassen sich Dateien ziehen: `f(Dateien)` */
export function dropOn(el, f) {
  el.ondragover = (ev) => { ev.preventDefault(); el.classList.add('over'); };
  el.ondragleave = () => el.classList.remove('over');
  el.ondrop = (ev) => { ev.preventDefault(); el.classList.remove('over'); f([...(ev.dataTransfer?.files || [])]); };
}
/** Ein Bild oder eine Datei waehlen: hineinziehen, antippen oder eine eigene anklicken; die Vorschau steht sofort da. `o`: {id, d, f, label, title, only: 'image' oder 'html',
 *  accept, max: Bytes, mine(): Promise auf eigene [{id, name, mime, pic}], typed(Kennung): Promise auf {id, name, mime, url} (oder ein Fehler), note, changed, many: es
 *  duerfen mehrere sein, eine nach der anderen, file false: nur etwas, das schon auf der Kette ist}
 *  Im Entwurf steht danach {name, mime, data} oder {id, name, mime, url}; was noch folgt, unter `<f>More` */
export function picture(el, o) {
  const f = o.f || 'pic', get = () => o.d[f] || null, rest = () => (o.many && o.d[`${f}More`]) || [];
  const set = (p) => { o.d[f] = p; draw(); o.changed?.(p); };
  const all = (l) => { if (o.many) o.d[`${f}More`] = [...rest(), ...l.slice(1)]; return take(l[0]); };
  const say = (t) => { const m = at(el, '.picm'); if (m) m.textContent = t; };
  async function take(file) {
    if (!file) return;
    try {
      const p = await readFile(file);
      if (!p.data.length) throw new Error(`${p.name} is empty.`);
      if (o.only && kindOf(p.mime) !== o.only) throw new Error(`${p.name} is not ${o.only === 'html' ? 'a web page (HTML)' : 'a picture'}.`);
      if (o.max && p.data.length > o.max) throw new Error(`${p.name} has ${size(p.data.length)}: at most ${size(o.max)} are possible here.`);
      set(p);
    } catch (err) { say(err.message); }
  }
  function draw() {
    const p = get();
    if (p) {
      el.innerHTML = `${o.label ? `<p class="lbl">${e(o.label)}</p>` : ''}<div class="picked"><div class="pv" data-still></div><p class="small"><b class="brk">${e(p.name || 'without a name')}</b> <span class="muted">${p.data ? e(size(p.data.length)) : 'on the chain already'}</span> <button type="button" class="link" data-other>Take another</button>${rest().length ? `<br><span class="muted">${rest().length} more after this one</span>` : ''}</p></div>`;
      view(at(el, '.pv'), p).catch(() => {});
      at(el, '[data-other]').onclick = () => set(null);
      return;
    }
    el.innerHTML = `${o.label ? `<p class="lbl">${e(o.label)}</p>` : ''}${o.file === false ? '' : `<label class="drop" for="${o.id}"><span class="plus" aria-hidden="true">+</span><b>${e(o.title || 'Drop a picture here')}</b><small>or click to choose one</small></label><input id="${o.id}" class="vh" type="file"${o.accept ? ` accept="${e(o.accept)}"` : ''}${o.many ? ' multiple' : ''}>`}
      <p class="msg err small picm" aria-live="polite"></p>${o.mine ? '<div class="strip" data-still></div>' : ''}${o.typed ? '<p class="small" data-still><button type="button" class="link" data-byid>Use the number of an inscription</button></p>' : ''}${o.note ? `<p class="muted small">${o.note}</p>` : ''}`;
    const drop = at(el, '.drop'), input = at(el, '.vh');
    if (drop) { input.onchange = () => { const l = [...input.files]; input.value = ''; all(l); }; dropOn(drop, all); }
    if (o.mine) o.mine().then((l) => {
      const box = at(el, '.strip'), fit = l.filter((x) => !o.only || kindOf(x.mime) === o.only).slice(0, 12);
      if (!box || get() || !fit.length) return;
      box.innerHTML = `<small class="muted">${drop ? 'or take one of yours' : 'Take one of yours'}</small><div>${fit.map((x, i) => `<button type="button" class="tp" data-i="${i}" title="${e(x.name || x.id)}" aria-label="${e(x.name || x.id)}">${small(x)}</button>`).join('')}</div>`;
      box.querySelectorAll('[data-i]').forEach((b) => { b.onclick = () => set(fit[Number(b.dataset.i)]); });
    }, () => {});
    const by = at(el, '[data-byid]');
    if (by) by.onclick = () => {
      const p = by.parentNode;
      p.innerHTML = `<span class="inrow"><input id="${o.id}id" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="its number (64 characters)" aria-label="Number of the inscription"><button type="button" class="alt sm">Take it</button></span>`;
      const i = at(p, 'input'), go = () => { say(''); o.typed(i.value.trim().toLowerCase()).then(set, (err) => say(err.message)); };
      at(p, 'button').onclick = go; enter(i, go); i.focus();
    };
  }
  draw();
  if (!get() && rest().length) all(o.d[`${f}More`].splice(0));
  return { get, set, take, /** fehlt noch: der Satz steht am Feld */ missing(why) { say(why); return Object.assign(new Error(why), { told: true }); } };
}

// ------------------------------------------------------------------ Der Fuss: Gebuehr, Knopf, was daraus wurde
const tags = new WeakMap();
let tagN = 0;
const tagOf = (b) => { if (b.length <= 2000) return ST.b64(b); if (!tags.has(b)) tags.set(b, ++tagN); return `#${tags.get(b)}`; };
const keyOf = (w, rate, by) => JSON.stringify([w.steps, rate, w.parent || '', (w.by || by)?.n || 0], (_, v) => (typeof v === 'bigint' ? `${v}n` : v instanceof Uint8Array ? tagOf(v) : v));
/** Der Fuss eines Formulars. `o`: {id, net, d (merkt sich die eigene Gebuehr), by: Account, button(): Text des Knopfs, make(still) -> {steps, what, lines, warn, log, … (steps.js run)}:
 *  fehlt noch etwas, wirft es den Satz dazu (`told`: er steht schon am Feld), sent(r, w, Gebuehr): danach, it: was mit dem naechsten Block kommt,
 *  hush(Meldung): das Formular sagt es schon selbst}
 *  -> {changed(), go(): der Knopf, say} */
export function foot(el, o) {
  const { net, d } = o;
  el.classList.add('ffoot'); el.dataset.still = '';
  el.innerHTML = '<div class="ffee"></div><div class="row"><button type="button" class="go"></button></div><p class="msg muted small"></p>';
  const btn = at(el, '.go'), here = () => btn.isConnected, say = (t, c = 'muted') => X.msg(el, t, c);
  let timer = null, job = null, turn = 0;
  const fee = K.feeLine(at(el, '.ffee'), { id: `${o.id}fee`, chain: net, value: d.fee || '', changed: (v) => { d.fee = v; soon(); } });
  const rate = () => ({ rate: fee.rate(), level: fee.level(), own: !!fee.own() });
  // eine gekuerzte Adresse behaelt im Knopf ihre Gross- und Kleinschreibung
  const label = () => { const t = o.button(); if (btn.textContent !== t) btn.replaceChildren(...t.split(/(\S+…\S+)/).map((x, i) => (i % 2 ? Object.assign(document.createElement('span'), { className: 'asis', textContent: x }) : x))); };
  function soon(ms = 700) { clearTimeout(timer); timer = setTimeout(quote, ms); }
  /** Ist alles da, wird im Hintergrund gebaut: dann steht die genaue Summe schon in der Zeile, und der Knopf nimmt genau diesen Plan */
  async function quote() {
    if (!here()) return;
    if (el.closest('.hidden') || at(el, '.ask') || ST.working()) { soon(2500); return; }   // gerade unsichtbar (kit.js renew) oder besetzt
    const n = ++turn;
    let w = null, f = null;
    try { await X.loadParams(); w = await o.make(true); f = rate(); } catch { w = null; }
    if (n !== turn || !here()) return;
    if (!w) { job = null; fee.quote(''); return; }
    const key = keyOf(w, f.rate, o.by);
    if (job?.key === key && job.sends === K.sends() && Date.now() - job.at < 90e3) return;
    const j = job = { key, sends: K.sends(), at: Date.now(), f, run: ST.roughly(net, w.steps, { by: w.by || o.by, fee: f }).then((r) => (r ? { rough: r } : ST.plan(net, w.steps, { ...w, by: w.by || o.by, fee: f, stale: () => job !== j || !here() }))) };
    try {
      const p = await j.run;
      if (job !== j || !here()) return;
      fee.quote(p.rough ? `about ${ST.coins(net, p.rough.fee)}` : ST.coins(net, p.fee + (p.left ? p.left.most - p.left.pay : 0)));
      if (!at(el, '.ask')) say(p.rough ? `Too large for one transaction: it goes out in ${p.rough.parts} parts and takes at least 4 blocks.` : '');
    } catch (err) {
      if (job !== j) return;
      job = null; fee.quote('');
      if (here() && !err.stale && !at(el, '.ask') && !o.hush?.(err.message)) say(err.message, 'wait');
    }
  }
  function failed(err, w) {
    if (!err.told) say(err.message, 'err');
    if (!err.finish) return;
    const b = document.createElement('button');
    b.type = 'button'; b.className = 'alt sm'; b.textContent = 'Finish';
    b.onclick = () => { b.remove(); ST.finish(err.finish, el).then((r) => { if (r) done(r, w, rate()); }, (e2) => failed(e2, w)); };
    at(el, '.row').append(b);
  }
  function done(r, w, f) {
    say('', 'muted');
    const t = ST.titleOf(w.what);
    K.clear(el.closest('[data-pane]') || el.parentElement);   // sonst truege das naechste Zeichnen das Getippte wieder ein
    X.toast(r.parts ? `${t}: it goes out in ${r.parts} ${r.parts === 1 ? 'part' : 'parts'} now. Keep this tab open until it is done. The notices at the top show how far it is.` : r.later ? `${t}: the first part is out. The rest follows by itself after the ${K.nextBlock(net)}.` : `${t} – sent. ${K.arrival(f.rate, f.level, w.it || o.it || 'It counts')}`);
    o.sent?.(r, w, f);
  }
  async function go() {
    if (btn.disabled) return;
    btn.disabled = true; say(ST.working() ? 'One moment …' : '', 'wait'); clearTimeout(timer); turn += 1;
    let w = null;
    try {
      if (!await ST.free(10)) return say('Something else is still running. Please try again in a moment.', 'wait');
      if (!here()) return;
      say('', 'muted');
      if (!await X.unlock(el)) return;
      await X.loadParams();
      w = await o.make(false);
      if (!w) return;
      let f;
      try { f = rate(); } catch (err) { fee.open(); throw err; }
      const key = keyOf(w, f.rate, o.by), same = job?.key === key && Date.now() - job.at < 110e3 ? job : null, got = same ? await same.run.catch(() => null) : null, ready = got?.rough ? null : got;
      if (got) f = same.f;
      job = null;
      const r = await ST.run(net, el, w.steps, { ...w, by: w.by || o.by, fee: f, ready });
      if (r) done(r, w, f);
    } catch (err) { failed(err, w); if (!here() && !err.told) X.toast(err.message, 'err'); } finally { btn.disabled = false; if (here()) label(); }
  }
  btn.onclick = go;
  label(); soon(300);
  return { changed: () => { label(); say('', 'muted'); soon(); }, go, say, el };
}

// ------------------------------------------------------------------ Angebote, ueberall gleich (LW18)
/** Eine Angebotszeile: was, je Stueck, zusammen, Restzeit oder Frist, ein Knopf. `button`: HTML oder ''; `key` null: die Zeile selbst laesst sich nicht auswaehlen */
export const offer = ({ key, what, href = '', name = '', each = '', total, time = '', button = '', thumb = '' }) => `<div class="pick offer${key === null ? ' fix' : ''}"${key === null ? '' : ` data-pick="${e(key)}" ${PICK}`}>${thumb ? `<span class="tp" data-thumb="${e(thumb)}"></span>` : ''}<span class="pw"><b>${e(what)}</b>${name ? `<small>${e(name)}</small>` : ''}</span>
  <span class="pnum"><b>${e(total)}</b><small>${[each ? `${e(each)} each` : '', e(time)].filter(Boolean).join(' · ')}</small></span>${button}${href ? arrow(href) : ''}</div>`;
/** Je Stueck, als Text; "≈", wenn gerundet. `total` in sat fuer `amount` kleinste Einheiten */
export function each(total, amount, dec, unit) {
  const n = BigInt(total) * 10n ** BigInt(dec), a = BigInt(amount);
  return a ? `${n % a ? '≈ ' : ''}${fmt(n / a, 8)} ${unit}` : '';
}
/** Guenstigstes Stueck zuerst (Vergleich ohne Rundung) */
export const cheapest = (x, y) => { const a = BigInt(x.price) * BigInt(y.amount), b = BigInt(y.price) * BigInt(x.amount); return a < b ? -1 : a > b ? 1 : 0; };
