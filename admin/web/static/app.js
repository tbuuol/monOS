// monOS · Arcade einrichten. Schluessel und Woerter bleiben in diesem Browser; zur Box gehen nur
// oeffentlicher Schluessel, Adresse und fertige Signaturen. Assistent wie in den Arcades: Konto -> Guthaben -> @name -> fertig.
import * as C from './crypto.js';
import { LANGS, T, lang, locale, said, setLang } from './sprachen.js';

const API = 'api';
const VAULT = 'monos-admin-vault';
// Umbenennung ArcadeOS -> monOS (2026-12-19): der Tresor unter dem alten Namen wird einmal hierher kopiert.
// Sicherheits-Fix 2026-12-21 (A-W04): danach wird der alte geloescht (eine Kopie weniger im Browser).
(() => {
  const OLD = 'arcadeos-admin-vault';
  const v = localStorage.getItem(OLD);
  if (v === null) return;
  if (localStorage.getItem(VAULT) === null) localStorage.setItem(VAULT, v);
  if (localStorage.getItem(VAULT) !== null) localStorage.removeItem(OLD);
})();
const $ = (s) => document.querySelector(s);
const view = $('#view');
let S = null;          // letzter Status der Box
let acct = null;       // entsperrtes Konto (nur im Speicher dieses Tabs)
let draft = null;      // neue Woerter waehrend der Einrichtung
let timer = null;
let again = render;    // zeichnet die Ansicht neu, die gerade zu sehen ist (nach dem Sprachwechsel)
let tab = 'setup';     // Reiter: setup (Arcade), chains, apps, miner, faucet, packs

const esc = (v) => String(v ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const pep = (s) => (Number(s || 0) / 1e8).toLocaleString(locale(), { maximumFractionDigits: 8 });

async function api(path, body) {
  const r = await fetch(`${API}${path}`, body === undefined ? { cache: 'no-store' }
    : { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) });
  const j = await r.json().catch(() => ({ error: `HTTP ${r.status}` }));
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}

function steps(now) {
  document.querySelectorAll('#steps li').forEach((li, i) => { li.className = i < now ? 'done' : i === now ? 'now' : ''; });
}
function msg(el, text, cls = 'err') { const m = el.querySelector('.msg') || el.appendChild(document.createElement('p')); m.className = `msg ${cls}`; m.textContent = text; }

// ------------------------------------------------------------------ Woerter verschluesselt in diesem Browser
// (crypto.js: PBKDF2 + AES-GCM ohne WebCrypto, das es ueber http im LAN nicht gibt)
async function seal(words, password, address) {
  const sealed = await C.sealWords(words, password);
  localStorage.setItem(VAULT, JSON.stringify({ ...sealed, address }));
  // gleich wieder oeffnen: nur was sich entschluesseln laesst, gilt als gesichert
  if (await C.openWords(savedVault(), password) !== words) throw new Error(T('Speichern im Browser fehlgeschlagen.'));
}
async function unseal(password) {
  const v = savedVault();
  if (!v) throw new Error(T('In diesem Browser ist kein Konto gespeichert.'));
  return C.openWords(v, password);
}
// Kopieren: navigator.clipboard gibt es nur auf https-Seiten, sonst das alte execCommand
function copy(text) {
  if (navigator.clipboard && window.isSecureContext) return navigator.clipboard.writeText(text);
  const t = document.createElement('textarea'); t.value = text; t.style.position = 'fixed'; t.style.opacity = '0';
  document.body.appendChild(t); t.select();
  const ok = document.execCommand('copy'); t.remove();
  return ok ? Promise.resolve() : Promise.reject(new Error(T('Kopieren nicht möglich, bitte von Hand markieren.')));
}
const savedVault = () => { try { return JSON.parse(localStorage.getItem(VAULT) || 'null'); } catch { return null; } };

// ------------------------------------------------------------------ Ablauf
async function refresh() {
  try { S = await api('/status'); } catch (e) { view.innerHTML = `<div class="box"><p class="msg err">${T('Box nicht erreichbar: {0}', esc(said(e.message)))}</p></div>`; return; }
  C.setHome(S.home);   // Adressen und Signaturen in der Form der Heimat ARCADE (V1_SIGN_MAGIC wie arcade-v1)
  frame();
  render();
}

/** Alles um die Ansicht herum, in der gewaehlten Sprache */
function frame() {
  document.documentElement.lang = lang();
  document.title = `monOS · ${T('Arcade einrichten')}`;
  document.querySelectorAll('[data-t]').forEach((e) => { e.textContent = T(e.dataset.t); });
  if (!S) return;
  arcBanner();
  $('#foot').textContent = T('{0} · Knoten {1} · ARCADE Block {2}', S.version, S.node_id ? S.node_id.slice(0, 12) + '…' : '?', S.names && S.names.height != null ? S.names.height : '?');
}
$('#lang').innerHTML = LANGS.map(([k, name]) => `<option value="${k}" lang="${k}"${k === lang() ? ' selected' : ''}>${name}</option>`).join('');
$('#lang').onchange = async () => {
  setLang($('#lang').value);
  // was schon eingetragen oder umgelegt ist, bleibt
  const kept = [...view.querySelectorAll('input, textarea')].map((e) => [e.id ? `#${CSS.escape(e.id)}` : `[data-i="${e.dataset.i}"]`, e.value, e.checked]);
  frame();
  if (!S) return refresh();
  await again();
  for (const [q, value, checked] of kept) {
    const e = view.querySelector(q);
    if (!e || e.disabled) continue;
    if (e.type === 'checkbox') e.checked = checked; else if (e.value !== value) { e.value = value; e.dispatchEvent(new Event('input')); }
  }
};

function render() {
  clearInterval(timer);
  again = render;
  // Reiter Chains und Apps nur fuer den angemeldeten Betreiber (Aenderungen signiert sein Konto)
  const me = !!(S.operator && acct && acct.address === S.operator.address);
  $('#tabs').hidden = !me;
  $('#steps').hidden = me && tab !== 'setup';
  document.querySelectorAll('#tabs button').forEach((b) => { b.className = b.dataset.tab === tab ? 'on' : ''; });
  if (me && tab === 'chains') return chainsView();
  if (me && tab === 'apps') return appsView();
  if (me && tab === 'miner') return minerView();
  if (me && tab === 'faucet') return faucetView();
  if (me && tab === 'packs') return packsView();
  if (!S.operator) return draft ? confirmWords() : start();
  if (!acct) return unlock();
  if (acct.address !== S.operator.address) {
    steps(0);
    view.innerHTML = `<div class="box warnbox"><h2>${T('Nicht der Betreiber')}</h2><p>${T('Dieses Konto (<span class="addr">{0}</span>) ist nicht das Admin-Konto dieser Arcade.', esc(acct.address))}</p>
      <div class="row"><button class="alt" id="out">${T('Abmelden')}</button></div></div>`;
    $('#out').onclick = () => { acct = null; render(); };
    return;
  }
  if (S.tag && S.owner) return done();
  if (S.pending && !S.tag) return pending();
  return fundAndName();
}

function start() {
  steps(0);
  view.innerHTML = `<div class="box"><h2>${T('Admin-Konto anlegen')}</h2>
    <p>${T('Dein Admin-Konto sind <b>12 Wörter</b>. Sie entstehen hier im Browser und verlassen ihn nie. Mit denselben Wörtern ist es auch in jeder Arcade-Wallet dein Konto.')}</p>
    <label for="nm">${T('Name der Arcade (frei wählbar, z.B. „LiteWorlds Arcade“)')}</label><input id="nm" maxlength="60" placeholder="${T('optional')}">
    <div class="row"><button id="new">${T('Neues Konto erzeugen')}</button><button class="alt" id="have">${T('Ich habe schon 12 Wörter')}</button></div></div>`;
  $('#new').onclick = () => { draft = { words: C.newWords(), name: $('#nm').value.trim() }; render(); };
  $('#have').onclick = () => restore($('#nm').value.trim());
}

function confirmWords() {
  steps(0);
  const w = draft.words.split(' ');
  const ask = [2, 6, 10];   // Wort 3, 7, 11
  view.innerHTML = `<div class="box warnbox"><h2>${T('Schreib diese 12 Wörter auf')}</h2>
    <p>${T('Auf Papier, nicht als Foto, nicht in eine Cloud. Wer sie hat, hat dein Admin-Konto – und ohne sie kommst du nicht mehr hinein.')}</p>
    <div class="words">${w.map((x) => `<span>${esc(x)}</span>`).join('')}</div></div>
    <div class="box"><h2>${T('Kontrolle')}</h2>${ask.map((i) => `<label>${T('Wort {0}', i + 1)}</label><input data-i="${i}" autocomplete="off" autocapitalize="none" spellcheck="false">`).join('')}
    <label for="pw">${T('Passwort für diesen Browser (mindestens 10 Zeichen; damit meldest du dich hier wieder an)')}</label><input id="pw" type="password" autocomplete="new-password">
    <div class="row"><button id="ok">${T('Konto anlegen')}</button><button class="alt" id="back">${T('Zurück')}</button></div></div>`;
  $('#back').onclick = () => { draft = null; render(); };
  $('#ok').onclick = async () => {
    const box = $('#ok').closest('.box');
    for (const inp of view.querySelectorAll('input[data-i]')) if (inp.value.trim().toLowerCase() !== w[+inp.dataset.i]) return msg(box, T('Wort {0} stimmt nicht.', +inp.dataset.i + 1));
    if ($('#pw').value.length < 10) return msg(box, T('Das Passwort braucht mindestens 10 Zeichen.'));
    await createOperator(draft.words, $('#pw').value, draft.name, box);
  };
}

function restore(name) {
  again = () => restore(name);
  steps(0);
  view.innerHTML = `<div class="box"><h2>${T('Mit 12 Wörtern')}</h2><label for="wd">${T('Deine 12 Wörter')}</label><textarea id="wd" autocomplete="off" autocapitalize="none" spellcheck="false"></textarea>
    <label for="pw">${T('Passwort für diesen Browser (mindestens 10 Zeichen)')}</label><input id="pw" type="password" autocomplete="new-password">
    <div class="row"><button id="ok">${T('Weiter')}</button><button class="alt" id="back">${T('Zurück')}</button></div></div>`;
  $('#back').onclick = () => render();
  $('#ok').onclick = async () => {
    const box = $('#ok').closest('.box'), words = $('#wd').value;
    if (!C.validWords(words)) return msg(box, T('Diese Wörter ergeben kein gültiges Konto (Rechtschreibung oder Reihenfolge).'));
    if ($('#pw').value.length < 10) return msg(box, T('Das Passwort braucht mindestens 10 Zeichen.'));
    if (S.operator) {   // Anmelden auf einem neuen Browser
      const a = C.account(words);
      if (a.address !== S.operator.address) return msg(box, T('Das ist nicht das Admin-Konto dieser Arcade.'));
      await seal(words.trim().toLowerCase().split(/\s+/).join(' '), $('#pw').value, a.address);
      acct = a; return refresh();
    }
    await createOperator(words, $('#pw').value, name, box);
  };
}

async function createOperator(words, password, name, box) {
  try {
    msg(box, T('Richte ein …'), 'wait');
    const a = C.account(words);
    // erst im Browser sichern, dann die Box einrichten: scheitert das Sichern, ist auf der Box nichts passiert
    await seal(words.trim().toLowerCase().split(/\s+/).join(' '), password, a.address);
    const ch = await api('/challenge');
    try {
      await api('/setup', { pubkey: a.pub, address: a.address, nonce: ch.nonce, sig: C.signMessage(a.priv, ch.message), name });
    } catch (e) { localStorage.removeItem(VAULT); throw e; }
    acct = a; draft = null;
    await refresh();
  } catch (e) { msg(box, said(e.message)); }
}

function unlock() {
  steps(0);
  const v = savedVault();
  if (!v || v.address !== S.operator.address) return restore('');
  view.innerHTML = `<div class="box"><h2>${T('Anmelden')}</h2><p class="muted">${T('Admin-Konto')} <span class="addr">${esc(S.operator.address)}</span></p>
    <label for="pw">${T('Passwort')}</label><input id="pw" type="password" autocomplete="current-password">
    <div class="row"><button id="ok">${T('Entsperren')}</button><button class="alt" id="words">${T('Mit 12 Wörtern')}</button></div></div>`;
  const go = async () => {
    const box = $('#ok').closest('.box');
    try { acct = C.account(await unseal($('#pw').value)); refresh(); } catch (e) { msg(box, said(e.message)); }
  };
  $('#ok').onclick = go; $('#pw').onkeydown = (e) => { if (e.key === 'Enter') go(); };
  $('#words').onclick = () => restore('');
  $('#pw').focus();
}

function fundAndName() {
  steps(1);
  view.innerHTML = `<div class="box"><h2>${T('Guthaben (ARCADE)')}</h2>
      <p>${T('Ein @name wird mit einer kleinen Transaktion beansprucht. Schick dafür etwas tARC (0,01 reicht) an deine Admin-Adresse:')}</p>
      <p class="addr" id="ad">${esc(acct.address)}</p><div class="row"><button class="alt" id="cp">${T('Adresse kopieren')}</button></div>
      <div class="kv" style="margin-top:12px"><b>${T('Bestätigt')}</b><span id="bc">…</span><b>${T('Unterwegs')}</b><span id="bu">…</span></div></div>
    <div class="box"><h2>${T('Dein @name')}</h2>
      <p class="muted">${T('2–24 Zeichen: Kleinbuchstaben, Ziffern, _. Wer zuerst beansprucht, bekommt ihn.')}</p>
      <label for="tg">${T('@name')}</label><input id="tg" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="${T('z.B. liteworlds')}">
      <p class="msg muted" id="tm">${S.names_ready ? '' : T('Der Namens-Index wird noch aus der Chain aufgebaut …')}</p>
      <label for="nm">${T('Name der Arcade')}</label><input id="nm" maxlength="60" value="${esc(S.name || '')}">
      <div class="row"><button id="claim" disabled>${T('Beanspruchen &amp; veröffentlichen')}</button></div></div>`;
  $('#cp').onclick = () => copy(acct.address).then(() => { $('#cp').textContent = T('Kopiert'); }, (e) => { $('#cp').textContent = e.message; });
  let bal = 0, free = false, t = null;
  const upd = () => { $('#claim').disabled = !(free && bal > 0); };
  const loadBal = async () => {
    try { const b = await api('/balance'); bal = b.confirmed + b.unconfirmed; $('#bc').textContent = `${pep(b.confirmed)} tARC`; $('#bu').textContent = `${pep(b.unconfirmed)} tARC`; upd(); } catch (e) { $('#bc').textContent = said(e.message); }
  };
  loadBal(); timer = setInterval(loadBal, 10000);
  $('#tg').oninput = () => {
    clearTimeout(t); free = false; upd();
    const q = $('#tg').value.trim(); if (!q) { $('#tm').textContent = ''; return; }
    t = setTimeout(async () => {
      try {
        const r = await api(`/name?tag=${encodeURIComponent(q)}`);
        free = !!r.ok && !r.mine;
        $('#tm').className = `msg ${r.ok ? 'ok' : 'err'}`;
        $('#tm').textContent = r.tag ? `@${r.tag}: ${said(r.reason)}${r.by && !r.mine ? ` (${r.by})` : ''}` : said(r.reason);
        upd();
      } catch (e) { $('#tm').textContent = said(e.message); }
    }, 350);
  };
  $('#claim').onclick = async () => {
    const box = $('#claim').closest('.box');
    $('#claim').disabled = true;
    try {
      msg(box, T('Baue die Transaktion …'), 'wait');
      const offer = await api('/claim', { tag: $('#tg').value });
      if (offer.tx.chain !== 'arctest') throw new Error(T('Angebot nicht auf ARCADE - nichts gesendet'));
      if (!confirm(T('@{0} beanspruchen?\nKette: ARCADE (Namen gelten dort im ganzen Netz), bezahlt von {1}\nGebühr: {2} tARC (Testnet)', offer.tag, offer.tx.from, pep(offer.tx.fee)))) { msg(box, T('Abgebrochen.'), 'muted'); upd(); return; }
      const hex = C.signTx(offer.tx, acct);                 // signiert hier im Browser
      const sent = await api('/send', { offer: offer.offer, hex });
      await publishOwner($('#nm').value, offer.tag);
      msg(box, T('Gesendet: {0}', sent.txid), 'ok');
      await refresh();
    } catch (e) { msg(box, said(e.message)); upd(); }
  };
}

// Besitz-Nachweis (dogecoin-arcade owner.py): "arcade-owner\n<netz>\n<knoten>\n<adresse>\n<ablauf>", signiert wie signmessage
// Dazu der Beweis fuer andere Arcades (arcade-v1 handlegate.rs): der Schluessel des @namens unterschreibt diese Knoten-ID
async function publishOwner(name, tag) {
  const expires = Math.floor(Date.now() / 1000) + 400 * 86400 - 3600;
  const words = `arcade-owner\n${(S.home && S.home.net) || 'arctest'}\n${S.node_id}\n${acct.address}\n${expires}`;
  const t = String(tag || S.tag || '').trim().replace(/^@/, '').toLowerCase();
  const proof = t ? { proof_tag: t, proof_sig: C.signMessage(acct.priv, `arcade operator\nnode ${S.node_id}\nhandle @${t}\nchain peptest`) } : {};
  await api('/owner', { expires, sig: C.signMessage(acct.priv, words), name, ...proof });
}

function pending() {
  steps(2);
  view.innerHTML = `<div class="box"><h2>${T('@{0} ist unterwegs', esc(S.pending.tag))}</h2>
    <p>${T('Die Transaktion ist gesendet und wartet auf den nächsten Block (meist wenige Minuten).')}</p>
    <div class="kv"><b>${T('Transaktion')}</b><span>${esc(S.pending.txid)}</span></div>
    <p class="msg wait">${T('Warte auf Bestätigung …')}</p></div>`;
  timer = setInterval(refresh, 15000);
}

function done() {
  steps(4);
  const exp = new Date(S.owner.x * 1000).toLocaleDateString(locale());
  view.innerHTML = `<div class="box"><h2>${T('Fertig')}</h2><p class="big">@${esc(S.tag)}</p>
    <div class="kv"><b>${T('Arcade')}</b><span>${esc(S.name || '–')}</span><b>${T('Admin-Konto')}</b><span>${esc(S.operator.address)}</span>
      <b>${T('Knoten')}</b><span>${esc(S.node_id)}</span><b>${T('Besitz-Nachweis')}</b><span>${T('gültig bis {0}', esc(exp))}</span>
      <b>${T('Beweis für andere Arcades')}</b><span>${S.proof ? T('unterschrieben') : T('fehlt – bitte den Besitz-Nachweis erneuern')}</span></div>
    <p class="muted">${T('Die anderen Arcades sehen diese Arcade ab jetzt als <b>@{0}</b> (beim nächsten Austausch, spätestens nach einer Minute).', esc(S.tag))}</p>
    <div class="row"><button class="alt" id="ren">${T('Besitz-Nachweis erneuern')}</button><button class="alt" id="out">${T('Abmelden')}</button></div></div>`;
  $('#ren').onclick = async () => { try { await publishOwner(S.name); await refresh(); } catch (e) { msg($('#ren').closest('.box'), said(e.message)); } };
  $('#out').onclick = () => { acct = null; render(); };
}

// ------------------------------------------------------------------ Reiter: Chains (teilen, leihen) und Apps

document.querySelectorAll('#tabs button').forEach((b) => { b.onclick = () => { tab = b.dataset.tab; render(); }; });

const nf = (n) => Number(n || 0).toLocaleString(locale());

/** Eine signierte Aenderung: Zufallszahl der Box holen, die Nachricht (wie die Box sie nachbaut) signieren, senden */
async function signed(path, head, lines, body) {
  const ch = await api('/challenge');
  const text = `${head}\n${S.node_id}\n${ch.nonce}\n${lines.join('\n')}`;
  return api(path, { ...body, nonce: ch.nonce, sig: C.signMessage(acct.priv, text) });
}

function sw(id, on, disabled = false) {
  return `<label class="sw"><input type="checkbox" id="${esc(id)}" ${on ? 'checked' : ''} ${disabled ? 'disabled' : ''}><span></span></label>`;
}

// ARCADE (seit MoonBrix S5 geliehen): Banner ueber allem, wenn der Admin den Koepfen nicht folgen kann
function arcBanner() {
  const a = S.arcade || {};
  let h = '';
  if (a.error) h = `<div class="box warnbox"><p>${T('ARCADE: {0} – @name, ARCADE-Wallet und Apps warten darauf.', esc(said(a.error)))}</p></div>`;
  else if (a.headers == null) h = `<div class="box warnbox"><p>${T('ARCADE wird geliehen: Leihen von ARCADE Testnet einschalten (Chains), sonst kennt diese Box den @name nicht.')}</p></div>`;
  setHtml('arcban', h);
}

function nodeInfo(n) {
  if (!n || !n.running) return `<span class="bad">${T('kein Knoten hier erreichbar')}</span>`;
  // nur ARCADE (arcnode) nennt Arcades, Regel-Warnung und worauf ein Zweig wartet
  const peers = n.peers != null ? ` · ${n.peers === 1 ? T('{0} Arcade spricht ARCADE', nf(n.peers)) : T('{0} Arcades sprechen ARCADE', nf(n.peers))}` : '';
  const arc = n.rules_update ? ` · <span class="bad">${T('Regel-Update nötig: Version {0} ab Block {1}', nf(n.rules_update.version), nf(n.rules_update.from_block))}</span>` : '';
  const wait = n.waiting ? ` · <span class="warn">${T('wartet: {0}', esc(n.waiting))}</span>` : '';
  const more = `${peers}${arc}${wait}`;
  if (!n.synced) return `<span class="warn">${T('Knoten synchronisiert noch · Block {0} von {1}', nf(n.blocks), nf(n.headers))}</span>${more}`;
  return `<span class="ok">${T('Knoten läuft · synchron · Block {0}', nf(n.blocks))}</span>${more}`;
}

// Chains-Reiter: einmal aufbauen; danach frischt EIN Timer nur an Ort und Stelle auf (kein "Lade …", Schalter, Eingaben
// und Scroll-Position bleiben). Eine neue Chain wird unten angehaengt; eine, die der Box nicht mehr bekannt ist, bleibt
// stehen und sagt das. Speichern nimmt immer den neuesten Stand (dieselbe Liste und Reihenfolge, die die Box signiert
// sehen will), daher lassen sich angehaengte Chains ohne Neu laden an- und abwaehlen.
let chainsCur = null;
const sharePills = (x) => x.offered ? `<span class="pill on">${T('wird angeboten')}</span>` : '';
const borrowPills = (x, here) => `${x.borrow ? `<span class="pill on">${T('geliehen')}</span>` : ''}${here[x.net] ? `<span class="pill">${T('läuft hier')}</span>` : ''}`;
function borrowInfo(x) {
  const best = x.sharers[0];
  const agree = x.sharers_agree ? (x.sharers_agree.majority
    ? `<span class="ok">${x.sharers_agree.agree ? T('{0} Teiler einig bei Block {1}', Object.keys(x.sharers_agree.hashes).length, nf(x.sharers_agree.height)) : T('Mehrheit einig bei Block {0}', nf(x.sharers_agree.height))}</span>`
    : `<span class="bad">${T('Teiler uneinig bei Block {0}, keine Mehrheit', nf(x.sharers_agree.height))}</span>`) : '';
  const few = x.borrow && x.sharers.length && x.sharers.length < x.want_sharers ? ` · <span class="warn">${T('nur {0} von {1} Teilern', x.sharers.length, x.want_sharers)}</span>` : '';
  const out = (x.paused ? ` · <span class="bad">${T('ruht, bis sich eine Mehrheit einig ist')}</span>` : '')
    + (x.excluded ? ` · <span class="warn">${x.excluded > 1 ? T('{0} Arcades ausgeschlossen (anderer Block als die Mehrheit)', x.excluded) : T('{0} Arcade ausgeschlossen (anderer Block als die Mehrheit)', x.excluded)}</span>` : '');
  const who = x.sharers.length
    ? `${x.sharers.length > 1 ? T('{0} Arcades teilen sie', x.sharers.length) : T('{0} Arcade teilt sie', x.sharers.length)}${best && best.rtt_ms != null ? ` · ${T('schnellste {0} ms', nf(Math.round(best.rtt_ms)))}` : ''}`
    : `<span class="warn">${T('gerade teilt sie keine verbundene Arcade')}</span>`;
  return `${who}${few}${agree ? ' · ' + agree : ''}${out}${x.borrow && x.mempool ? ` · ${T('{0} Transaktionen im Mempool', nf(x.mempool))}` : ''}`;
}
const shareCount = (c) => `${T('Bisher {0} Antworten an andere Arcades, {1} abgelehnt, {2} Mempool-Transaktionen weitergegeben.', nf(c.answers), nf(c.refused), nf(c.mempool_pushed))}${c.mesh ? '' : ` <span style="color:var(--warn)">${T('meshd nicht verbunden.')}</span>`}`;
const netCount = (x) => T('{0} Anfragen anderer Arcades beantwortet (seit dem letzten Neustart des Dienstes)', nf(x.answers || 0));
const borrowCount = (c) => T('Bisher {0} Anfragen, {1} falsche Antworten abgewiesen.', nf(c.borrow.asked), nf(c.borrow.wrong_answers));
const setHtml = (id, html) => { const e = document.getElementById(id); if (e && e.innerHTML !== html) e.innerHTML = html; };
const shareRow = (x) => `<div class="chain" id="shr-${esc(x.net)}">
      <div class="name">${esc(x.name)}<span id="shp-${esc(x.net)}">${sharePills(x)}</span></div>${sw(`sh-${x.net}`, x.share, !(x.node && x.node.running) && !x.share)}
      <div class="info" id="shi-${esc(x.net)}">${nodeInfo(x.node)}</div>
      <div class="info" id="shc-${esc(x.net)}">${netCount(x)}</div>
      <div class="info" id="shn-${esc(x.net)}"></div>
      <input class="pay" id="pt-${esc(x.net)}" placeholder="${T('Zahladresse für den Anteil der Leiher (optional)')}" value="${esc(x.payto || '')}" autocomplete="off" spellcheck="false">
    </div>`;
// eine Kette aus chains.list, deren Knoten noch nicht geantwortet hat (sein Netz und damit sein Mesh-Name fehlen): ohne Schalter
const waitRow = (w) => `<div class="chain" id="shw-${esc(w.node)}">
      <div class="name">${esc(w.name)}</div>
      <div class="info"><span class="muted">${T('Knoten antwortet noch nicht – der Schalter erscheint, sobald er läuft.')}</span></div>
    </div>`;
const waitRows = (c) => (c.waiting || []).map(waitRow).join('');
// Leihen-Zeile. Die Liste kommt aus den Angeboten der verbundenen Arcades; eine Chain, deren Regeln diese Box nicht hat
// (checkable false), steht nur zur Ansicht da: ohne Schalter, mit Hinweis, warum.
const noRules = (x) => x.genesis
  ? T('Leihen geht hier noch nicht: ARCADE hat keinen Proof of Work, für die Prüfung ihrer Blöcke fehlt dieser Box noch der eigene Header-Check.')
  : T('Leihen geht hier nicht: diese Box kennt die Regeln dieser Chain nicht und könnte ihre Blöcke nicht prüfen.');
const borrowRow = (x, here) => `<div class="chain" id="brr-${esc(x.net)}">
      <div class="name">${esc(x.name)}<span id="brp-${esc(x.net)}">${borrowPills(x, here)}</span></div>${x.checkable ? sw(`br-${x.net}`, x.borrow) : ''}
      <div class="info" id="bri-${esc(x.net)}">${borrowInfo(x)}</div>
      <div class="info" id="brn-${esc(x.net)}">${x.checkable ? '' : `<span class="warn">${noRules(x)}</span>`}</div>
    </div>`;
// eine Zeile, die die Box nicht mehr fuehrt: Schalter aus und gesperrt, Hinweis in ihrer Box
// (kommt sie wieder: Sperre und Hinweis weg, der Schalter bleibt aus, bis du ihn waehlst)
function back(kind, net) {
  const s = document.getElementById(`${kind}-${net}`);
  if (s && s.dataset.gone) { s.disabled = false; delete s.dataset.gone; setHtml(`${kind}n-${net}`, ""); }
}
function gone(kind, net) {
  const s = document.getElementById(`${kind}-${net}`);
  if (s && !s.dataset.gone) { s.checked = false; s.disabled = true; s.dataset.gone = 1; }
  setHtml(`${kind}n-${net}`, `<span class="warn">${T('Nicht mehr in der Liste der Box – wird beim Speichern nicht mitgeschickt. Verschwindet mit „Neu laden“.')}</span>`);
}

async function chainsView(quiet = false) {
  if (!quiet) view.innerHTML = `<div class="box"><p class="muted">${T('Lade …')}</p></div>`;
  let c;
  try { c = await api('/chains'); } catch (e) { if (!quiet) view.innerHTML = `<div class="box"><p class="msg err">${esc(said(e.message))}</p></div>`; return; }
  if (tab !== 'chains') return;
  const here = Object.fromEntries(c.chains.map((x) => [x.net, x.node && x.node.running]));
  if (quiet && $('#save')) {
    // vorhandene Zeilen: nur Statuszeilen und Zaehler (Schalter und Zahladressen bleiben, wie sie sind); neue: anhaengen
    c.chains.forEach((x) => {
      if (!document.getElementById(`shr-${x.net}`)) $('#sh-list').insertAdjacentHTML('beforeend', shareRow(x));
      back("sh", x.net);       setHtml(`shp-${x.net}`, sharePills(x)); setHtml(`shi-${x.net}`, nodeInfo(x.node)); setHtml(`shc-${x.net}`, netCount(x));
    });
    c.borrow.chains.forEach((x) => {
      if (!document.getElementById(`brr-${x.net}`)) $('#br-list').insertAdjacentHTML('beforeend', borrowRow(x, here));
      back("br", x.net);
      // am Bildschirm der Box umgelegt, und hier noch nichts anderes gewaehlt: der Schalter zieht mit
      const was = chainsCur.borrow.chains.find((o) => o.net === x.net), sw_ = document.getElementById(`br-${x.net}`);
      if (was && sw_ && was.borrow !== x.borrow && sw_.checked === was.borrow) sw_.checked = x.borrow;
      setHtml(`brp-${x.net}`, borrowPills(x, here)); setHtml(`bri-${x.net}`, borrowInfo(x));
    });
    chainsCur.chains.filter((o) => !c.chains.some((x) => x.net === o.net)).forEach((o) => gone('sh', o.net));
    chainsCur.borrow.chains.filter((o) => !c.borrow.chains.some((x) => x.net === o.net)).forEach((o) => gone('br', o.net));
    setHtml('sh-wait', waitRows(c));
    setHtml('sh-count', shareCount(c)); setHtml('br-count', borrowCount(c));
    chainsCur = c;
    return;
  }
  chainsCur = c;
  view.innerHTML = `<div class="box"><h2>${T('Teilen')}</h2>
      <p class="muted">${T('Andere Arcades dürfen die Knoten dieser Box fragen: Blöcke, Transaktionen, Mempool und die Indizes (Coins einer Adresse, Omni, Ordinals/Runes, Token, Namen, MoonBrix) nur lesen und fertig signierte Transaktionen weitergeben – nie die Wallet. Angeboten wird eine Chain nur, wenn ihr Knoten synchron ist.')}</p>
      <div id="sh-list">${c.chains.map(shareRow).join('')}</div>
      <div id="sh-wait">${waitRows(c)}</div>
      <p class="muted" id="sh-count">${shareCount(c)}</p></div>
    <div class="box"><h2>${T('Leihen')}</h2>
      <p class="muted">${T('Chains, die verbundene Arcades gerade anbieten: eine, deren Knoten hier nicht läuft, bei einer Arcade lesen, die sie teilt. Blöcke und Transaktionen werden geprüft (Hash, Merkle-Wurzel, Arbeit, bei Kotia die Signatur); Höhe und Mempool sind das Wort des Teilers.')}</p>
      <div id="br-list">${c.borrow.chains.map((x) => borrowRow(x, here)).join('')}</div>
      <p class="muted" id="br-count">${borrowCount(c)}</p></div>
    <div class="box"><div class="row" style="margin-top:0"><button id="save">${T('Speichern')}</button><button class="alt" id="reload">${T('Neu laden')}</button></div>
      <p class="muted">${T('Speichern signiert die Einstellungen mit deinem Admin-Konto.')}</p></div>`;
  $('#reload').onclick = () => chainsView();
  $('#save').onclick = async () => {
    const box = $('#save').closest('.box');
    const cur = chainsCur;   // der neueste Stand: genau die Liste, die die Box jetzt fuehrt
    const on = (id) => { const e = document.getElementById(id); return !!(e && e.checked && !e.disabled); };
    const sh = {}, br = {}, pt = {};
    cur.chains.forEach((x) => { sh[x.net] = on(`sh-${x.net}`); const e = document.getElementById(`pt-${x.net}`); const a = e ? e.value.trim() : ''; if (a) pt[x.net] = a; });
    cur.borrow.chains.filter((x) => x.checkable).forEach((x) => { br[x.net] = on(`br-${x.net}`); });
    const brOn = Object.keys(br).filter((n) => br[n]).sort();
    const lines = [
      'share ' + cur.chains.map((x) => `${x.net}=${sh[x.net] ? 1 : 0}`).join(' '),
      'borrow ' + (brOn.length ? brOn.join(' ') : '-'),   // nur die eingeschalteten, sortiert (wie main.rs chains_message)
      'payto ' + cur.chains.map((x) => `${x.net}=${pt[x.net] || '-'}`).join(' '),
    ];
    try {
      msg(box, T('Signiere und speichere …'), 'wait');
      await signed('/chains', 'monos-chains', lines, { share: sh, borrow: br, payto: pt });
      msg(box, T('Gespeichert. Angebote ändern sich innerhalb von 20 Sekunden.'), 'ok');
      setTimeout(() => { if (tab === 'chains') chainsView(true); }, 1500);
    } catch (e) { msg(box, said(e.message)); }
  };
  // EIN Timer (der alte wird ersetzt, nicht vermehrt): Stand alle 30 s, leise
  clearInterval(timer);
  timer = setInterval(() => { if (tab === 'chains') chainsView(true); }, 30000);
}

async function appsView() {
  view.innerHTML = `<div class="box"><p class="muted">${T('Lade …')}</p></div>`;
  let a;
  try { a = await api('/apps'); } catch (e) { view.innerHTML = `<div class="box"><p class="msg err">${esc(said(e.message))}</p></div>`; return; }
  if (tab !== 'apps') return;
  const own = a.apps.filter((x) => x.builtin), chain = a.apps.filter((x) => !x.builtin);
  const flags = (x) => [x.wallet && T('nutzt die Wallet'), x.media && T('Kamera/Mikrofon'), x.multiplayer && T('Mehrspieler')].filter(Boolean).join(' · ');
  const row = (x) => `<div class="chain"><div class="name">${esc(x.name)}${x.version ? ` <span class="pill">${esc(x.version)}</span>` : ''}${x.builtin ? `<span class="pill">${T('von dieser Box')}</span>` : ''}</div>${sw(`ap-${x.id}`, x.on)}
      <div class="info">${x.builtin ? '' : `${T('von {0}', x.tag ? '@' + esc(x.tag) : esc(x.creator))}${x.genre ? ' · ' + esc(x.genre) : ''}${flags(x) ? ' · ' + flags(x) : ''}<br>`}${esc(x.builtin ? said(x.about) : x.about)}</div></div>`;
  // je Chain ein Kasten: Stand des Index (eigener Knoten / geliehen, bis Block, Fehler) und ihre Apps
  const chains = a.chains || [];
  const chainBox = (c) => {
    const list = chain.filter((x) => (x.chain || 'test') === c.chain);
    const upto = c.tip != null && c.height < c.tip ? T('{0} von {1}', nf(c.height), nf(c.tip)) : nf(c.height);
    return `<div class="box"><h2>${esc(c.name)} <span class="pill">${list.length}</span> <span class="pill">${c.source === 'own' ? T('eigener Knoten') : T('geliehen')}</span></h2>
      <p class="muted">${T('Gelesen bis Block {0}, {1} Inschriften.', upto, nf(c.inscriptions))}${c.error ? ` <span class="msg err">${esc(said(c.error))}</span>` : ''}</p>
      ${list.length ? list.map(row).join('') : `<p class="muted">${T('Noch keine Apps gefunden.')}</p>`}</div>`;
  };
  view.innerHTML = `<div class="box"><h2>${T('Apps dieser Box')}</h2>${own.map(row).join('')}</div>
    <div class="box"><h2>${T('Eingeschriebene Apps')} <span class="pill">${chain.length}</span></h2>
      <p class="muted">${T('Aus allen Chains gelesen: eigene Knoten und jede Chain, deren Leihen unter „Chains“ an ist. Jede App ist zuerst aus.')}</p></div>
    ${chains.map(chainBox).join('')}
    <div class="box"><div class="row" style="margin-top:0"><button id="save">${T('Speichern')}</button><button class="alt" id="reload">${T('Neu laden')}</button></div>
      <p class="muted">${T('Speichern signiert die Schalter mit deinem Admin-Konto.')}</p></div>`;
  $('#reload').onclick = () => appsView();
  $('#save').onclick = async () => {
    const box = $('#save').closest('.box');
    const on = {};
    a.apps.forEach((x) => { on[x.id] = $(`#ap-${CSS.escape(x.id)}`).checked; });
    const keys = Object.keys(on).sort();
    const sorted = Object.fromEntries(keys.map((k) => [k, on[k]]));
    try {
      msg(box, T('Signiere und speichere …'), 'wait');
      await signed('/apps', 'monos-apps', ['apps ' + keys.map((k) => `${k}=${on[k] ? 1 : 0}`).join(' ')], { apps: sorted });
      msg(box, T('Gespeichert.'), 'ok');
    } catch (e) { msg(box, said(e.message)); }
  };
}

// ------------------------------------------------------------------ Reiter: Miner (GPU: Hauptziel, Mitfahrer)
let mnDraft = null;   // geaenderte, noch nicht gespeicherte Auswahl; das Auffrischen alle 10 s laesst sie stehen
function since(t) {
  const s = Math.max(0, Math.floor(Date.now() / 1000) - t);
  return s < 120 ? T('vor {0} s', s) : s < 7200 ? T('vor {0} min', Math.round(s / 60)) : T('vor {0} h', Math.round(s / 3600));
}
/** mittlere Zeit bis zum naechsten eigenen Block */
function meanTime(s) {
  if (s == null) return '';
  const t = s < 120 ? T('{0} s', nf(s)) : s < 7200 ? T('{0} min', nf(Math.round(s / 60))) : s < 172800 ? T('{0} h', nf(Math.round(s / 3600)))
    : s < 63072000 ? T('{0} Tage', nf(Math.round(s / 86400))) : T('{0} Jahre', nf(Math.round(s / 31536000)));
  return T('im Mittel ein Block in {0}', t);
}
async function minerView(quiet) {
  if (!quiet) { mnDraft = null; view.innerHTML = `<div class="box"><p class="muted">${T('Lade …')}</p></div>`; }
  let a;
  try { a = await api('/miner'); } catch (e) { view.innerHTML = `<div class="box"><p class="msg err">${esc(said(e.message))}</p></div>`; return; }
  if (tab !== 'miner') return;
  const m = a.miner && a.miner.main ? a.miner : null, kept = a.choice, c = mnDraft || kept;
  const name = (k) => esc(([...a.mains, ...a.coins].find((x) => x.key === k) || { name: k }).name);
  const state = !a.watcher ? `<span class="bad">${T('Wächter läuft nicht – der Schalter wirkt erst, wenn er wieder läuft')}</span>`
    : a.running ? (m ? `<span class="ok">${T('läuft')}</span>` : `<span class="warn">${T('startet …')}</span>`) : a.switch ? `<span class="warn">${T('startet …')}</span>` : T('aus');
  const sent = (x) => [x.last ? T('letzter eigener {0}', `${nf(x.last.h)} (${since(x.last.t)})`) : '', x.inn && x.inn[1] ? T('{0} von {1} eigenen in der Kette', nf(x.inn[0]), nf(x.inn[1])) : ''];
  const line = (x, key, extra) => `<div class="chain"><div class="name">${name(key)}</div><div>${x.h ? T('Block {0}', nf(x.h + 1)) : `<span class="muted">${T('wartet')}</span>`}</div>
      <div class="info">${[...extra, meanTime(x.mean), x.tx != null ? T('{0} Transaktionen', nf(x.tx)) : T('noch keine Vorlage'), T('{0} Knoten', nf(x.peers)), ...sent(x)].filter(Boolean).join(' · ')}</div></div>`;
  let body = '';
  if (m) {
    const k = m.main, why = k.state === 'rule' ? [`<span class="warn">${T('wartet, bis Kotia wieder geminte Blöcke annimmt')}</span>`] : k.state === 'pause' ? [`<span class="warn">${T('Pause')}</span>`] : [];
    if (k.diff != null) why.push(T('Schwierigkeit {0}', Number(k.diff).toLocaleString(locale(), { maximumSignificantDigits: 4 })));
    if (k.lastmined) why.push(T('letzter geminter Block der Kette {0}', nf(k.lastmined)));
    body = `<div class="box"><h2>${T('Wird gerade gesucht')}</h2>${line(k, k.key, why)}${m.riders.map((r) => line(r, r.chain, [])).join('')}</div>`;
    if (m.hits.length) body += `<div class="box"><h2>${T('Eigene Treffer')} <span class="pill on">${nf(m.won)}</span></h2>${m.hits.slice().reverse().map((h) => `<div class="chain"><div class="name">${name(h.chain)}</div><div>${T('Block {0}', nf(h.h))}</div>
      <div class="info">${since(h.t)} · ${h.ok ? `<span class="ok">${T('in der Kette')}</span>` : h.ok === false ? `<span class="warn">${T('nicht in der Kette')}</span>` : T('wird geprüft')}</div></div>`).join('')}</div>`;
  }
  const solo = c.main === 'kot', off = solo || !c.merge;
  const info = (x, no) => `<div class="info">${[!x.have ? `<span class="warn">${no}</span>` : '', x.pay ? T('Auszahlung an {0}', esc(x.pay)) : `<span class="warn">${T('keine Auszahlungsadresse hinterlegt')}</span>`].filter(Boolean).join(' · ')}</div>`;
  const mains = a.mains.map((x) => `<label class="chain pick"><span class="name">${esc(x.name)}</span><input type="radio" name="mn-main" value="${esc(x.key)}" ${c.main === x.key ? 'checked' : ''} ${x.have && x.pay ? '' : 'disabled'}>${info(x, T('läuft hier nicht'))}</label>`).join('');
  const coins = a.coins.map((x) => `<div class="chain"><div class="name">${esc(x.name)}</div>${sw(`mn-${x.key}`, !off && x.have && c.coins.includes(x.key), off || !x.have || !x.pay)}${info(x, T('wird hier weder betrieben noch geliehen'))}</div>`).join('');
  const same = JSON.stringify(c) === JSON.stringify(kept);
  view.innerHTML = `<div class="box"><h2>${T('Miner')}</h2>
      <div class="chain"><div class="name">${T('Miner an')}</div>${sw('mn-on', a.switch, !a.watcher)}
        <div class="info">${state}${m ? ` · ${nf(m.rate)} H/s · ${T('gestartet {0}', since(m.start))}` : ''}<br>${T('Nach einem Neustart der Box ist er aus. Schalten signiert dein Admin-Konto.')}</div></div></div>
    <div class="box" id="mn-box"><h2>${T('Hauptziel')}</h2>${mains}
      <h2 style="margin-top:18px">${T('Merge-Mining')}</h2>
      <div class="chain"><div class="name">${T('Andere Coins mitschürfen')}</div>${sw('mn-merge', !solo && c.merge, solo)}
        <div class="info">${solo ? `<span class="warn">${T('Bei Kotia geht das nicht: Kotia kennt kein Merge-Mining, und kein anderer Coin kann einen Kotia-Block als Nachweis lesen.')}</span>` : T('Dieselbe Rechenarbeit zählt dann für alle gewählten Coins, das Hauptziel wird dadurch nicht langsamer.')}</div></div>
      ${coins}
      <div class="row"><button id="mn-save" ${same ? 'disabled' : ''}>${T('Speichern')}</button>${same ? '' : `<button class="alt" id="mn-undo">${T('Verwerfen')}</button>`}</div>
      <p class="muted">${T('Speichern signiert die Auswahl mit deinem Admin-Konto. Ein laufender Miner startet damit neu. Die Auswahl bleibt auch nach einem Neustart der Box.')}</p></div>${body}`;
  $('#mn-on').onchange = async (ev) => {
    const on = ev.target.checked, box = ev.target.closest('.box');
    try {
      msg(box, T('Signiere …'), 'wait');
      await signed('/miner', 'monos-miner', ['miner ' + (on ? 'on' : 'off')], { on });
      msg(box, on ? T('An – startet in wenigen Sekunden.') : T('Aus – stoppt in wenigen Sekunden.'), 'ok');
      setTimeout(() => { if (tab === 'miner') minerView(true); }, 5000);
    } catch (e) { ev.target.checked = !on; msg(box, said(e.message)); }
  };
  const box = $('#mn-box');
  box.onchange = () => {
    const main = box.querySelector('input[name="mn-main"]:checked').value;
    // bei Kotia sind die Schalter gesperrt und zeigen aus: die bisherige Wahl bleibt fuer spaeter stehen
    const on = (x) => off ? c.coins.includes(x.key) && x.have : $(`#mn-${x.key}`).checked;
    mnDraft = { main, merge: solo ? c.merge : $('#mn-merge').checked, coins: a.coins.filter(on).map((x) => x.key) };
    if (JSON.stringify(mnDraft) === JSON.stringify(kept)) mnDraft = null;
    minerView(true);
  };
  if (!same) $('#mn-undo').onclick = () => { mnDraft = null; minerView(true); };
  $('#mn-save').onclick = async () => {
    const coinsNow = a.coins.filter((x) => x.have && c.coins.includes(x.key)).map((x) => x.key), pick = { main: c.main, merge: c.merge, coins: coinsNow };
    try {
      msg(box, T('Signiere und speichere …'), 'wait');
      await signed('/miner', 'monos-miner', [`main ${pick.main}`, `merge ${pick.merge ? 'on' : 'off'}`, `coins ${pick.coins.join(',') || '-'}`], pick);
      mnDraft = null;
      await minerView(true);
      if (tab === 'miner') msg($('#mn-box'), a.switch ? T('Gespeichert. Der Miner startet mit der neuen Auswahl neu.') : T('Gespeichert.'), 'ok');
    } catch (e) { msg(box, said(e.message)); }
  };
  clearInterval(timer);
  timer = setInterval(() => { if (tab === 'miner' && !document.querySelector('.msg.wait')) minerView(true); }, 10000);
}

// ------------------------------------------------------------------ Reiter: Faucet (Adressen und Kontostaende)
/** Betrag in ganzen Coins, hoechstens 8 Stellen, ohne Nullen am Ende */
const coins = (v) => (v / 1e8).toLocaleString(locale(), { maximumFractionDigits: 8 });
async function faucetView(quiet) {
  if (!quiet) view.innerHTML = `<div class="box"><p class="muted">${T('Lade …')}</p></div>`;
  let a;
  try { a = await api('/faucet'); } catch (e) { if (tab === 'faucet') view.innerHTML = `<div class="box"><p class="msg err">${esc(said(e.message))}</p></div>`; return; }
  if (tab !== 'faucet') return;
  const pot = (p) => {
    const head = (r) => `<h2>${esc(p.name)} <span class="pill">${esc(p.unit)}</span></h2>${r}`;
    if (!p.address) return `<div class="box">${head(`<p class="msg err">${esc(p.off ? T('Noch nicht eingerichtet: für diesen Coin gibt es keinen Schlüssel.') : said(p.error))}</p>`)}</div>`;
    const known = p.balance != null, n = known ? Math.floor(p.balance / p.claim) : 0;
    const fill = p.most ? T('Füllt sich jeden Tag um 0:00 UTC auf: bis zu {0} {1} aus dem Staking, nie über {2}.', coins(p.a_day), esc(p.unit), coins(p.most)) : T('Füllt sich nicht von selbst: Schick Coins an diese Adresse.');
    return `<div class="box">${head('')}
      <p class="big">${known ? `${coins(p.balance)} ${esc(p.unit)}` : '–'}</p>
      ${known ? `<p class="${n ? 'muted' : 'msg err'}">${!n ? T('Leer: Eine Auszahlung braucht {0} {1}', coins(p.claim), esc(p.unit)) : n === 1 ? T('Reicht für {0} Auszahlung zu {1} {2}', 1, coins(p.claim), esc(p.unit)) : T('Reicht für {0} Auszahlungen zu {1} {2}', nf(n), coins(p.claim), esc(p.unit))} · ${T('{0} in den letzten 24 Stunden', nf(p.claims))}</p>`
        : `<p class="msg err">${T('Der Knoten antwortet gerade nicht, der Stand ist unbekannt.')}</p>`}
      ${p.waiting ? `<p class="msg wait">${T('+{0} {1} noch nicht nutzbar (unterwegs, noch nicht reif oder mit Inscription)', coins(p.waiting), esc(p.unit))}</p>` : ''}
      <label>${T('Adresse')}</label><div class="addr">${esc(p.address)}</div>
      <div class="row"><button type="button" class="alt" data-copy="${esc(p.address)}">${T('Adresse kopieren')}</button></div>
      <p class="muted">${fill}</p></div>`;
  };
  const html = a.pots.map(pot).join('') + `<div class="box"><h2>ARCADE Testnet <span class="pill">tARC</span></h2>
    <p>${T('Hier zahlt nicht deine Arcade: Andere Arcades füllen die Adresse eines Nutzers auf {0} tARC auf, wenn sie etwas übrig haben.', coins(a.network.target))}</p>
    <p class="muted">${T('{0} von höchstens {1} Anfragen in den letzten 24 Stunden.', nf(a.network.asks), nf(a.network.most))}</p></div>`;
  if (view._faucet !== html || !view.querySelector('[data-copy]')) {   // eine markierte Adresse bleibt markiert, solange sich nichts aendert
    view.innerHTML = html;
    view._faucet = html;
    view.querySelectorAll('[data-copy]').forEach((b) => { b.onclick = () => copy(b.dataset.copy).then(() => { b.textContent = T('Kopiert'); }, (e) => { b.textContent = e.message; }); });
  }
  clearInterval(timer);
  timer = setInterval(() => { if (tab === 'faucet') faucetView(true); }, 30000);
}

// ------------------------------------------------------------------ Reiter: Packs (Karten-Packs verkaufen, packs.rs)
/** "0,01" oder "0.01" -> kleinste Einheit; null: keine Zahl */
const sats = (t) => { const m = String(t).trim().replace(',', '.').match(/^(\d{1,8})(?:\.(\d{1,8}))?$/); return m ? Number(m[1] + (m[2] || '').padEnd(8, '0')) : null; };
async function packsView() {
  view.innerHTML = `<div class="box"><p class="muted">${T('Lade …')}</p></div>`;
  let a;
  try { a = await api('/packs'); } catch (e) { if (tab === 'packs') view.innerHTML = `<div class="box"><p class="msg err">${esc(said(e.message))}</p></div>`; return; }
  if (tab !== 'packs') return;
  if (!a.sales.length) { view.innerHTML = `<div class="box"><p class="muted">${T('Auf dieser Box ist noch kein Verkauf eingerichtet.')}</p></div>`; return; }
  const one = (p) => {
    const c = esc(p.chain), set = p.set, open = p.orders || [];
    const order = (o) => `<div class="chain"><div class="name">${o.number ? T('Pack {0}', nf(o.number)) : T('Neues Pack')}</div><div>${o.state === 'paid' ? T('wartet auf den Block der Zahlung') : T('gesendet, wartet auf seinen Block')}</div>
      <div class="info">${new Date(o.at * 1000).toLocaleString(locale())}${o.error ? ` · <span class="msg err">${esc(o.error)}</span>` : ''}</div></div>`;
    return `<div class="box" data-sale="${c}"><h2>${T('Karten-Packs')} <span class="pill">${esc(p.unit)}</span></h2>
      ${p.error ? `<p class="msg err">${esc(said(p.error))}</p>` : `<p class="big">${T('{0} von {1} verkauft', nf(p.sold), nf(p.packs))}</p>`}
      <div class="chain"><div class="name">${T('Verkauf an')}</div>${sw(`pk-on-${p.chain}`, set.on)}<div class="info">${T('Aus: Niemand kann kaufen. Bezahlte Packs gehen trotzdem hinaus.')}</div></div>
      <div class="chain"><div class="name">${T('Für alle sichtbar')}</div>${sw(`pk-all-${p.chain}`, set.all)}<div class="info">${T('Aus: Nur die Konten unten sehen die Packs.')}</div></div>
      <label for="pk-price-${c}">${T('Preis je Pack in {0}', esc(p.unit))}</label><input id="pk-price-${c}" inputmode="decimal" value="${esc(set.price != null ? (set.price / 1e8).toFixed(8).replace(/\.?0+$/, '') : '')}">
      <label for="pk-who-${c}">${T('Konten (Kotia-Adressen, eine je Zeile)')}</label><textarea id="pk-who-${c}" rows="4" spellcheck="false">${esc((set.who || []).join('\n'))}</textarea>
      <div class="row"><button type="button" data-save>${T('Speichern')}</button></div>
      <p class="muted">${T('Speichern signiert diese Angaben mit deinem Admin-Konto.')}</p>
      ${p.payout ? `<label>${T('Der Preis geht an')}</label><div class="addr">${esc(p.payout)}</div>` : ''}</div>
      ${open.length ? `<div class="box" data-open="${c}"><h2>${T('Unterwegs')} <span class="pill">${open.length}</span></h2>${open.map(order).join('')}
        <div class="row"><button type="button" class="alt" data-resend>${T('Noch einmal senden')}</button></div>
        <p class="muted">${T('Nur nötig, wenn ein gesendetes Pack lange keinen Block bekommt. Doppelt entsteht dabei nichts.')}</p></div>` : ''}`;
  };
  view.innerHTML = a.sales.map(one).join('');
  const change = async (box, line, body, ok) => {
    try {
      msg(box, T('Signiere …'), 'wait');
      const r = await signed('/packs', 'monos-packs', [line], body);
      msg(box, ok(r), 'ok');
    } catch (e) { msg(box, said(e.message)); }
  };
  view.querySelectorAll('[data-save]').forEach((b) => { b.onclick = () => {
    const box = b.closest('.box'), chain = box.dataset.sale, at = (k) => $(`#pk-${k}-${chain}`), price = sats(at('price').value), who = at('who').value.split(/[\s,]+/).filter(Boolean), on = at('on').checked, all = at('all').checked;
    if (price === null) { msg(box, T('Der Preis ist keine Zahl.')); return; }
    change(box, `packs ${chain} price=${price} on=${on ? 1 : 0} all=${all ? 1 : 0} who=${who.join(',')}`, { chain, price, on, all, who }, () => T('Gespeichert.'));
  }; });
  view.querySelectorAll('[data-resend]').forEach((b) => { b.onclick = () => { const box = b.closest('.box'), chain = box.dataset.open; change(box, `packs ${chain} resend`, { chain, resend: true }, (r) => T('{0} Packs noch einmal gesendet.', nf(r.again))); }; });
}

refresh();
