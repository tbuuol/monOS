// Die Karte einer Person (Paket 7, E8): dieselbe ueberall, wo jemand einen Namen anklickt, in den Nachrichten rechts neben dem Gespraech.
// Oben, wer es ist, darunter, was man mit ihr tun kann; was davon ein Formular braucht (Geld, Adressbuch, Gruppe), geht an Ort und Stelle auf.
// Was die Ebene nicht hat, fehlt als Knopf: Adressbuch, Gruppen und Folgen gibt es nur auf ARCADE (arc.js). Adressen und Schluessel: "Details".
// Eine Person: {address, tag, name (@x oder x.tld, sonst ''), label (wie man sie hier nennt), key, self, no (warum man ihr nicht schreiben kann)}
import * as K from './kit.js?v=5';
import * as T from './talk.js?v=1';
import * as PY from './pay.js?v=5';

let X = null;   // aus app.js: esc, msg, toast, putHtml, copy, setBusy, isArc, arc() (arc.js), kot (mbmsg.js), message(person), apps() -> Liste oder null, showApps(name), chains(person) -> wo sie bezahlbar ist, unit(chain), why()
export function setup(x) { X = x; }
const deed = (name, text, cls = 'alt', more = '') => `<button type="button" class="${cls}" data-do="${name}"${more}>${X.esc(text)}</button>`;

/** Der Link auf eine Person: wer ihn oeffnet, sieht ihre Karte (nach dem Anmelden) */
export const link = (p) => `${location.origin}/#who/${encodeURIComponent(p.name || p.address)}`;
/** …/#who/<name> -> der Name, sonst '' */
export function fromLink(hash) {
  const m = /^#who\/([^/]{2,120})$/.exec(hash || '');
  try { const n = m ? decodeURIComponent(m[1]).trim() : ''; return /^@[a-z0-9_]{2,24}$/i.test(n) || /^[^\s.][^\s]*\.[^\s.]+$/.test(n) || /^[1-9A-HJ-NP-Za-km-z]{26,40}$/.test(n) ? n : ''; } catch { return ''; }
}

// ------------------------------------------------------------------ Webseiten: die oeffentliche Liste dieser Arcade, hoechstens alle 10 Minuten
let sites = null, sitesAt = 0;
function siteOf(p, then) {
  if (Date.now() - sitesAt > 600e3) {
    sitesAt = Date.now();
    fetch('/r/sites?limit=500').then((r) => (r.ok ? r.json() : null)).then((r) => { if (r) { sites = r.names || []; then(); } }, () => {});
  }
  const s = (sites || []).find((x) => x.name && x.chain && (x.holder === p.address || (p.tag && x.holder_tag === p.tag)));
  return s ? `/site/${encodeURIComponent(s.chain)}/${encodeURIComponent(s.name)}/` : '';
}

// ------------------------------------------------------------------ Die Karte
let shut = () => {};   // schliesst das offene Formular
/** `where`: 'msgs' (das Gespraech steht daneben), 'group' (jemand aus der offenen Gruppe, `back` fuehrt zu ihr zurueck) oder 'people' */
export function show(el, p, where, back = null) {
  if (!p) { el.replaceChildren(); el._html = el.dataset.who = ''; return; }
  const id = `${where} ${p.address || p.key || p.label}`;
  if (el.dataset.who !== id || !el.querySelector('.pdo')) {
    el.dataset.who = id; el._html = ''; el.dataset.g = '';
    el.innerHTML = `<div class="box pcard"><h2><span class="pwho"></span>${back ? '<button type="button" class="link hx" id="pback">Back to the group</button>' : ''}</h2><div class="phead"></div><div class="deeds"></div><div class="pdo"></div><div class="pdet"></div></div>`;
    shut = () => {};
    if (back) el.querySelector('#pback').onclick = back;
  }
  const q = (s) => el.querySelector(s), again = () => { if (el.isConnected && el.dataset.who === id && q('.pdo')) show(el, p, where, back); };
  const arc = X.isArc() ? X.arc() : null, a = p.address ? (arc || X.kot).about(p, again) : {}, v = a.profile || {}, book = arc && p.address ? arc.contactOf(p.address, p.tag) : null, off = T.hidden(p.address);
  const sub = [p.name && p.name !== p.label ? p.name : '', !p.name ? (arc ? 'no @name' : 'no name') : '', book ? 'in your address book' : '', a.names?.length > 1 ? `also ${a.names.filter((n) => n !== p.name).slice(0, 3).join(', ')}` : ''].filter(Boolean).join(' · ');
  const name = v.n || book?.name || p.name || '';
  X.putHtml(q('.pwho'), p.self ? 'How others see you' : name ? X.esc(name) : `<span class="asis">${X.esc(p.label)}</span>`);
  if (X.putHtml(q('.phead'), `<div class="facerow">${arc ? arc.face({ ...a, tag: p.tag, address: p.address }, true) : ''}<span><b class="name small-name">${X.esc(name || p.label)}</b>${sub ? `<br><span class="muted">${X.esc(sub)}</span>` : ''}</span></div>
    ${v.b ? `<p class="pbio">${X.esc(v.b)}</p>` : ''}${v.u ? `<p class="brk">${arc.link(v.u)}</p>` : ''}${book?.note ? `<p class="pbio muted">Your note: ${X.esc(book.note)}</p>` : ''}${off ? '<p class="msg wait small">You have hidden this person.</p>' : ''}${p.no && where !== 'msgs' ? `<p class="muted small">${X.esc(p.no)}</p>` : ''}`)) arc?.faces(el);
  // was gerade nicht geht, sagt der Knopf selbst
  const why = X.why(), dead = why ? ` disabled title="${X.esc(why)}"` : '', site = p.address ? siteOf(p, again) : '', apps = p.address ? X.apps(p, again) : 0, on = a.follows;
  const html = p.self ? (p.name ? deed('link', 'Copy link') : '') : off ? deed('back', 'Show again', '') : [
    where === 'msgs' ? '' : deed('talk', 'Message', '', p.no ? ` disabled title="${X.esc(p.no)}"` : ''),
    p.address ? deed('money', 'Send coins', where === 'msgs' ? '' : 'alt') : '',
    arc && p.address ? deed('book', book ? 'In address book' : 'Address book', 'alt', book?.wait ? ' disabled title="waits for the next block"' : '') : '',
    arc && p.key && p.tag ? deed('group', 'Add to group', 'alt', dead) : '',
    arc && p.tag && on !== null && on !== undefined ? (a.wait ? '<button type="button" class="alt" disabled title="waits for the next block">Follow …</button>' : deed('follow', on ? 'Unfollow' : 'Follow', on ? 'alt quiet' : 'alt', dead)) : '',
    apps ? deed('apps', `Apps (${apps})`) : '', site ? `<a class="btn alt" href="${X.esc(site)}" target="_blank" rel="noopener">Website</a>` : '',
    p.name ? deed('link', 'Copy link') : '', p.address ? deed('hide', 'Hide', 'alt quiet') : ''].join('');
  if (X.putHtml(q('.deeds'), html)) q('.deeds').querySelectorAll('[data-do]').forEach((b) => { b.onclick = () => act(el, p, where, b.dataset.do, b, again); });
  const kv = [p.address && ['Address', p.address], p.key && ['Messenger key', p.key], a.followers != null && ['Followers', String(a.followers)], a.following != null && ['Following', String(a.following)], a.height != null && ['Profile since', `block ${K.fmt(a.height)}`]].filter(Boolean);
  const open = !!q('.pdet details')?.open;
  if (X.putHtml(q('.pdet'), kv.length ? `<details class="askd"><summary>Details</summary><div class="kv">${kv.map(([k, x]) => `<b>${k}</b><span class="mono small brk">${X.esc(x)}</span>`).join('')}</div></details>` : '') && open) q('.pdet details').open = true;
}

const forms = { money, book, group };
function act(el, p, where, what, b, again) {
  const box = el.querySelector('.pcard'), pdo = el.querySelector('.pdo'), was = pdo.dataset.form;
  if (forms[what]) {
    shut();
    if (was === what) return;   // noch einmal gedrueckt: zu
    pdo.dataset.form = what; b.classList.add('on');
    shut = () => { shut = () => {}; pdo.replaceChildren(); delete pdo.dataset.form; el.querySelectorAll('.deeds .on').forEach((x) => x.classList.remove('on')); };
    forms[what](pdo, p, () => { shut(); again(); });
    return;
  }
  if (what === 'talk') return X.message(p);
  if (what === 'link') return X.copy(link(p), b);
  if (what === 'apps') return X.showApps(p);
  if (what === 'back') { T.hide(p.address, '', false); return again(); }
  if (what === 'hide') {
    T.hide(p.address, p.label);
    X.toast(`${p.label} is hidden: no messages, notices, invitations and calls. “Hidden people” in Messages brings them back.`);
    return again();
  }
  if (what === 'follow') return running(box, async () => { await X.arc().follow(box, { ...p, address: p.address }); again(); });
}
async function running(box, f) {
  X.setBusy(true);
  try { await f(); } catch (e) { X.msg(box, e.message); } finally { X.setBusy(false); }
}

// ------------------------------------------------------------------ Geld (E9): der Empfaenger steht fest, die Kette ist vorgewaehlt, es fehlt der Betrag
async function money(el, p, done) {
  let at = '';
  const l = await X.chains(p);
  if (el.dataset.form !== 'money') return;
  if (!l.length) { el.innerHTML = '<p class="msg wait small">This arcade cannot send coins to this person right now.</p>'; return; }
  const draw = (chain) => {
    at = chain;
    el.innerHTML = `<h3>Send to ${X.esc(p.label)}</h3>${l.length > 1 ? `<div class="chips pchains">${l.map((c) => `<button type="button" data-c="${c}" class="${c === chain ? 'on' : ''}" aria-pressed="${c === chain}">${X.esc(X.unit(c))}</button>`).join('')}</div>` : ''}<div class="pform"><p class="muted small">Looking up the address …</p></div>`;
    el.querySelectorAll('[data-c]').forEach((b) => { b.onclick = () => draw(b.dataset.c); });
    const f = el.querySelector('.pform');
    PY.personForm(f, { chain, to: p.name || p.address, owner: chain === l[0] ? p.address : '', label: p.name || p.label, box: el, done }).then(() => { if (at === chain) f.querySelector('input')?.focus(); }, (e) => { if (f.isConnected) f.innerHTML = `<p class="msg err small">${X.esc(e.message)}</p>`; });
  };
  draw(l[0]);
}

// ------------------------------------------------------------------ Adressbuch: Name und Notiz, nur fuer einen selbst
function book(el, p, done) {
  const A = X.arc(), c = A.contactOf(p.address, p.tag), why = X.why();
  el.innerHTML = `<h3>${c ? 'In your address book' : 'Add to your address book'}</h3><label for="cbn">Name</label><input id="cbn" maxlength="60" value="${X.esc(c?.name || A.nameOf({ ...A.about(p), ...p }))}"><label for="cbt">Note</label><textarea id="cbt" rows="2" maxlength="400" placeholder="Only you can read this">${X.esc(c?.note || '')}</textarea>
    <div class="row"><button type="button" id="cbs"${why ? ' disabled' : ''}>Save</button>${c ? `<button type="button" class="alt" id="cbd"${why ? ' disabled' : ''}>Remove</button>` : ''}<button type="button" class="link" id="cbx">Cancel</button></div>${why ? `<p class="wait small note">${K.way(why)}</p>` : ''}`;
  el.querySelector('#cbx').onclick = done;
  el.querySelector('#cbs').onclick = () => running(el, async () => {
    if (await A.contactSave(el, { id: c?.id, raw: c?.raw, name: el.querySelector('#cbn').value, note: el.querySelector('#cbt').value, tag: p.tag, address: p.address })) { X.toast('Saved – final with the next block.'); done(); }
  });
  if (c) el.querySelector('#cbd').onclick = () => running(el, async () => { if (await A.contactDrop(el, c)) { X.toast('Removed – final with the next block.'); done(); } });
  el.querySelector('#cbn').focus();
}

// ------------------------------------------------------------------ In eine meiner Gruppen holen
function group(el, p, done) {
  const A = X.arc(), l = A.groups().filter((g) => !T.hidden(`g:${g.root}`)).map((g) => ({ g, in: g.members.some((m) => m.key === p.key && !g.left.has(m.address)) }));
  el.innerHTML = `<h3>Add ${X.esc(p.label)} to a group</h3>${l.length ? `<div class="list">${l.map(({ g, in: has }, i) => `<div class="li"><span>${X.esc(g.name)}</span>${has ? '<span class="tag">already in it</span>' : `<button type="button" class="alt sm" data-g="${i}">Add</button>`}</div>`).join('')}</div>` : '<p class="muted">You are in no group yet.</p>'}
    <div class="row"><button type="button" class="alt" id="pgnew">New group with them</button><button type="button" class="link" id="pgno">Cancel</button></div>`;
  el.querySelector('#pgno').onclick = done;
  el.querySelector('#pgnew').onclick = () => T.startGroup(p.key);
  el.querySelectorAll('[data-g]').forEach((b) => {
    b.onclick = () => running(el, async () => { await A.poll(); const { g } = l[Number(b.dataset.g)]; if (await A.groupAdd(el, A.group(g.root), [p.address])) { X.toast(`Invited to “${g.name}” – they see it with the next block.`); done(); } });
  });
}
