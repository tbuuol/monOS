// Die Masken der Anmeldung (Paket 4, Nutzer 2026-12-27): 12 Woerter eintippen, 12 neue bekommen und das Passwort waehlen. Dieselben
// stehen auf der Startseite und bei "+ Add wallet". Nichts davon wird gemerkt; mit der naechsten Maske sind die Woerter weg.
import * as C from './crypto.js?v=18';

let X = null;   // esc, msg
export function setup(x) { X = x; }
const e = (v) => X.esc(v);

const LIST = C.wordlist, KNOWN = new Set(LIST);
/** Getippt oder eingefuegt: nur die Woerter zaehlen. Nummern, Punkte, Kommas und Zeilen fallen heraus ("1. abandon, 2. ability") */
const parts = (t) => [...String(t).toLowerCase().matchAll(/[a-z]+/g)].map((m) => ({ w: m[0], at: m.index, end: m.index + m[0].length }));
const starts = (s) => LIST.filter((w) => w.startsWith(s));
/** Was mit einem Wort gemeint sein koennte, das es nicht gibt: erst gleicher Anfang (vier Buchstaben sind eindeutig), dann wenige Tippfehler */
function near(s) {
  const same = s.length >= 4 ? starts(s.slice(0, 4)) : [];
  const far = (a, b) => {   // Buchstaben tauschen, fehlen, zu viel
    let p = Array.from({ length: b.length + 1 }, (_, i) => i), pp = null;
    for (let i = 1; i <= a.length; i++) {
      const r = [i];
      for (let j = 1; j <= b.length; j++) {
        r[j] = Math.min(p[j] + 1, r[j - 1] + 1, p[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
        if (i > 1 && j > 1 && a[i - 1] === b[j - 2] && a[i - 2] === b[j - 1]) r[j] = Math.min(r[j], pp[j - 2] + 1);
      }
      pp = p; p = r;
    }
    return p[b.length];
  };
  return [...new Set([...same, ...LIST.map((w) => [far(s, w), w]).filter(([d]) => d <= 2).sort((a, b) => a[0] - b[0]).map(([, w]) => w)])].slice(0, 4);
}

/** 12 Woerter eintippen: nach zwei Buchstaben kommen Vorschlaege, ein Wort, das es nicht gibt, wird genannt, und wenn alles
 *  passt, geht es von selbst weiter. `text`: was beim Zurueckgehen schon dastand */
export function enter(el, { title = 'Your 12 words', text = '', back, got }) {
  el.innerHTML = `<div class="box signin"><h2>${e(title)}</h2>
    <label for="wd">Type or paste them. After two letters you get suggestions.</label>
    <textarea id="wd" rows="3" autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false" aria-describedby="wdm"></textarea>
    <p class="msg muted small" id="wdm" role="status"></p>
    <div class="chips wsug" id="wsug" aria-label="Suggestions"></div>
    <div class="row"><button type="button" id="go">Next</button><button type="button" class="alt" id="back">Back</button></div></div>`;
  const ta = el.querySelector('#wd'), sug = el.querySelector('#wsug'), out = el.querySelector('#wdm');
  let offer = null;   // {at, end, words}: was die Knoepfe ersetzen
  const words = () => parts(ta.value).map((x) => x.w), line = () => words().join(' ');
  const right = () => words().every((w) => KNOWN.has(w)) && C.validWords(line());
  const say = (t, cls = 'muted') => { if (out.textContent !== t) out.textContent = t; out.className = `msg ${cls} small`; };
  function look() {
    const ps = parts(ta.value), c = ta.selectionStart, n = ps.findIndex((x) => c > x.at && c <= x.end), cur = ps[n];
    // das Wort unter der Schreibmarke ist noch nicht fertig, solange eines so anfaengt
    const open = cur && c === cur.end && ta.selectionEnd === c && starts(cur.w).length > 0, bad = ps.findIndex((x, i) => !KNOWN.has(x.w) && !(open && i === n));
    offer = null;
    if (open && cur.w.length >= 2) {
      const l = starts(cur.w).slice(0, 6);
      if (!(l.length === 1 && l[0] === cur.w)) offer = { at: cur.at, end: cur.end, words: l };
    } else if (bad >= 0) offer = { at: ps[bad].at, end: ps[bad].end, words: near(ps[bad].w) };
    const html = (offer?.words || []).map((w) => `<button type="button" data-w="${w}">${w}</button>`).join('');
    if (sug.innerHTML !== html) sug.innerHTML = html;
    const done = ps.length - (open && !KNOWN.has(cur.w) ? 1 : 0), more = open && starts(cur.w).length > 1;   // more: es kann noch ein laengeres Wort werden
    if (bad >= 0) say(`Word ${bad + 1}, “${ps[bad].w}”, is not one of the possible words.${offer?.at === ps[bad].at && offer.words.length ? ' Did you mean:' : ''}`, 'err');
    else if (!ps.length) say('');
    else if (right()) say(`${ps.length} of ${ps.length} words ✓`, 'ok');
    else if (ps.length === 12 && !more && done === 12) say('These 12 words do not fit together. Check the order, and look for a similar word.', 'err');
    else say(ps.length > 12 ? `${done} words. An account has 12.` : `${done} of 12 words`);
  }
  /** Ein Wort einsetzen; danach steht die Schreibmarke dahinter */
  function put(w) {
    const { at, end } = offer, rest = ta.value.slice(end), gap = /^[^a-zA-Z]/.test(rest) ? '' : ' ';
    ta.value = ta.value.slice(0, at) + w + gap + rest;
    const c = at + w.length + 1;
    ta.focus(); ta.setSelectionRange(c, c);
    look(); on();
  }
  const on = () => { if (right()) { const l = line(); ta.value = ''; got(l); } };
  sug.onclick = (ev) => { const b = ev.target.closest('[data-w]'); if (b && offer) put(b.dataset.w); };
  sug.onpointerdown = (ev) => ev.preventDefault();   // die Tastatur am Handy bleibt offen
  ta.oninput = (ev) => {
    if (ev.inputType === 'insertFromPaste' || ev.inputType === 'insertFromDrop') { const l = line(); ta.value = l && `${l} `; }
    look();
    if (/[^a-zA-Z]$/.test(ta.value) && ta.selectionStart === ta.value.length) on();   // nie mitten im Wort: "act" ist auch der Anfang von "actor"
  };
  ta.onkeyup = ta.onclick = look;
  ta.onkeydown = (ev) => {
    const ps = parts(ta.value), c = ta.selectionStart, cur = ps.find((x) => c > x.at && c <= x.end), half = cur && !KNOWN.has(cur.w) && offer?.at === cur.at && offer.words.length;
    if (ev.key === 'Enter') { ev.preventDefault(); if (half) put(offer.words[0]); else next(); }
    else if (ev.key === 'Tab' && !ev.shiftKey && half) { ev.preventDefault(); put(offer.words[0]); }
    else if (ev.key === ' ' && half && offer.words.length === 1) { ev.preventDefault(); put(offer.words[0]); }
  };
  function next() {
    look();
    if (right()) return on();
    const bad = parts(ta.value).find((x) => !KNOWN.has(x.w));
    ta.focus();
    if (bad) ta.setSelectionRange(bad.at, bad.end);
    else if (!ta.value.trim()) say('Please enter your 12 words.', 'err');
  }
  el.querySelector('#go').onclick = next;
  el.querySelector('#back').onclick = back;
  ta.value = text ? `${text} ` : '';
  ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length);
  look();
}

const dice = (n) => { const u = new Uint32Array(1); crypto.getRandomValues(u); return u[0] % n; };
const mixed = (l) => { const a = [...l]; for (let i = a.length - 1; i > 0; i--) { const j = dice(i + 1); [a[i], a[j]] = [a[j], a[i]]; } return a; };
/** 12 neue Woerter: einmal zeigen, dann verschwinden sie und drei davon werden angetippt. `step(zurueck)` meldet den Schritt */
export function fresh(el, { words, back, got, step }) {
  const list = words.split(' ');
  const show = () => {
    el.innerHTML = `<div class="box warnbox signin"><h2>Write down these 12 words</h2>
      <p>On paper, in this order. They are your account at every arcade: wallet, name and messages. Whoever has them has your account, and without them it is gone.</p>
      <div class="words">${list.map((x) => `<span>${e(x)}</span>`).join('')}</div>
      <div class="row"><button type="button" id="wrote">I wrote them down</button><button type="button" class="alt" id="back">Back</button></div></div>`;
    el.querySelector('#wrote').onclick = () => { step(show); check(mixed(list.keys()).slice(0, 3), 0); };
    el.querySelector('#back').onclick = back;
  };
  const check = (places, n) => {
    if (n === places.length) return got(words);
    const at = places[n], others = [...new Set(mixed(list).filter((w) => w !== list[at]))].slice(0, 3);
    while (others.length < 3) { const w = LIST[dice(LIST.length)]; if (w !== list[at] && !others.includes(w)) others.push(w); }
    el.innerHTML = `<div class="box signin"><h2>Quick check <span class="hx">${n + 1} of ${places.length}</span></h2>
      <p>Look at your paper: which one is <b>word ${at + 1}</b>?</p>
      <div class="picks">${mixed([list[at], ...others]).map((w) => `<button type="button" class="alt" data-w="${e(w)}">${e(w)}</button>`).join('')}</div>
      <p class="msg err small" role="status"></p>
      <div class="row split"><button type="button" class="link" id="back">Show the words again</button></div></div>`;
    el.querySelectorAll('[data-w]').forEach((b) => {
      b.onclick = () => {
        if (b.dataset.w === list[at]) return check(places, n + 1);
        b.disabled = true;
        el.querySelector('.msg').textContent = `“${b.dataset.w}” is not word ${at + 1}. Look at your paper again.`;
      };
    });
    el.querySelector('#back').onclick = () => history.back();
  };
  show();
}

/** "Show" neben einem Passwortfeld */
export function showable(input, btn) {
  btn.onclick = () => { const on = input.type === 'password'; input.type = on ? 'text' : 'password'; btn.textContent = on ? 'Hide' : 'Show'; btn.setAttribute('aria-pressed', String(on)); input.focus(); };
}
export const tooShort = (pw) => ([...pw].length < C.MIN_PASSWORD ? `The password needs at least ${C.MIN_PASSWORD} characters.` : '');
/** Das Passwort, das die Woerter in diesem Browser versiegelt, und wie lange sie hier bleiben. `done(Passwort, merken, Kasten)`
 *  meldet an; wirft es, steht der Grund im Kasten und alles kann noch einmal versucht werden */
export function choose(el, { back, done }) {
  el.innerHTML = `<div class="box signin"><h2>Choose a password</h2>
    <p class="muted">It locks your 12 words in this browser. After a reload it opens the page again. If you forget it, your 12 words still work.</p>
    <label for="pw">Password (at least ${C.MIN_PASSWORD} characters, a few words in a row work well)</label>
    <div class="inrow"><input id="pw" type="password" autocomplete="new-password"><button type="button" class="alt sm" id="pwsee" aria-pressed="false">Show</button></div>
    <div class="stay"><div><button type="button" class="wide" id="go">Only this tab</button><p class="muted small">Close the tab and they are gone from here. Next time you enter your 12 words.</p></div>
      <div><button type="button" class="wide alt" id="gokeep">Remember on this device</button><p class="muted small">They stay here, locked. Next time the password is enough. Anyone at this device can try passwords, so take a strong one.</p></div></div>
    <div class="row split"><button type="button" class="link" id="back">Back</button></div></div>`;
  const box = el.querySelector('.box'), pw = el.querySelector('#pw'), all = ['#go', '#gokeep', '#back'].map((s) => el.querySelector(s));
  showable(pw, el.querySelector('#pwsee'));
  const go = async (keep) => {
    const short = tooShort(pw.value);
    if (short) { X.msg(box, short); pw.focus(); return; }
    all.forEach((b) => { b.disabled = true; });
    try { await done(pw.value, keep, box); } catch (err) { X.msg(box, err.message); } finally { all.forEach((b) => { b.disabled = false; }); }
  };
  all[0].onclick = () => go(false);
  all[1].onclick = () => go(true);
  all[2].onclick = back;
  pw.onkeydown = (ev) => { if (ev.key === 'Enter') { ev.preventDefault(); go(false); } };
  pw.focus();
}
